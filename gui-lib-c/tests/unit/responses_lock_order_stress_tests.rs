//! ロック順序回帰テスト（docs/architecture/lock-order.md）
//! 旧実装: ネットワーク側 State -> Project、GUI 側 Project read ガード保持のまま State 取得 FFI で
//! AB-BA デッドロック
//! そのパターンを API レベルで並行再現、制限時間内に全ワーカー完了が条件。タイムアウト＝デッドロックで失敗

use std::sync::Arc;

use crate::ffi::{
    requests::req_fetch_frame,
    settings::settings_get_value,
    state::{ClientStateHandle, client_state_project_lock_read, client_state_project_unlock_read},
    stringview::FfiStringView,
};
use esotereel_gui_lib::{
    Directories, LayerId, LayerMeta, Project, ProjectMeta, Resolution, Response, TimelineConfig, TimelineId,
    responses::on_responce_recveve,
    state::{ClientCallbacks, ClientState},
};
use rkyv::ser::{Serializer, serializers::AllocSerializer};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

static DIRTY_CALLS: AtomicUsize = AtomicUsize::new(0);

fn make_state() -> Arc<ClientState> {
    let callbacks = ClientCallbacks {
        on_test: Arc::new(|| {}),
        mark_dirty_timeline: Arc::new(|_id| {
            DIRTY_CALLS.fetch_add(1, Ordering::Relaxed);
        }),
        on_connected: Arc::new(|| {}),
        on_assets_changed: Arc::new(|| {}),
        on_actions_changed: Arc::new(|| {}),
        on_panels_changed: Arc::new(|| {}),
    };
    // ClientState::new はセッションマーカーを data_dir へ書くため、実データ
    // ディレクトリではなくプロセス専用の一時ワークディレクトリを使う。
    let working_dir = std::env::temp_dir().join(format!(
        "esotereel-gui-lib-lock-order-test-{}",
        std::process::id()
    ));
    Arc::new(ClientState::new(
        callbacks,
        Directories::new(None, Some(working_dir)),
    ))
}

/// 本番のネットワーク受信と同じ経路（rkyv シリアライズ -> archived ->
/// on_responce_recveve）でレスポンスを1件処理する。
fn handle_response(state: &Arc<ClientState>, resp: &Response) {
    let mut serializer = AllocSerializer::<8192>::default();
    serializer
        .serialize_value(resp)
        .expect("serialize response");
    let bytes = serializer.into_serializer().into_inner();
    let archived = rkyv::check_archived_root::<Response>(&bytes).expect("archive check");
    on_responce_recveve(archived, state).expect("response handling must succeed");
}

fn seed_project(state: &Arc<ClientState>) -> (TimelineId, LayerId) {
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(60.0, Resolution::new(1920, 1080)));
    let metas = project.timelines_meta();
    let layer_id = metas[0].layers[0].id;
    handle_response(
        state,
        &Response::ProjectState(Some(ProjectMeta {
            project_id: project.id().to_string(),
            settings: project.settings(),
            timelines: metas,
        })),
    );
    (timeline_id, layer_id)
}

#[test]
fn concurrent_response_handling_and_gui_pattern_do_not_deadlock() {
    let state = make_state();
    let (timeline_id, layer_id) = seed_project(&state);

    // C++ 側と同じ形の生ハンドル（Arc<ClientState> の into_raw）
    let raw_state = Arc::into_raw(Arc::clone(&state)) as *const ClientStateHandle;
    let raw_addr = raw_state as usize;

    let (done_tx, done_rx) = std::sync::mpsc::channel::<&'static str>();

    // ワーカーA: ネットワークスレッド役。
    // プロジェクトを変更するレスポンスを繰り返し適用する。
    // ProjectState は state.project のインプレース更新も発生させる。
    let a_state = Arc::clone(&state);
    let a_tx = done_tx.clone();
    std::thread::spawn(move || {
        for i in 0..150 {
            handle_response(
                &a_state,
                &Response::UpdateLayer {
                    timeline_id,
                    layers: vec![LayerMeta {
                        id: layer_id,
                        name: format!("layer-{i}"),
                        enabled: true,
                    }],
                },
            );
            if i % 25 == 24 {
                seed_project(&a_state);
            }
        }
        let _ = a_tx.send("responses");
    });

    // ワーカーB: GUI スレッド役。
    // Project の read ガードを保持したまま、State ロックを取る FFI
    // （設定取得）を呼ぶ。旧順序ではここでデッドロックした。
    let b_tx = done_tx.clone();
    std::thread::spawn(move || {
        let raw = raw_addr as *const ClientStateHandle;
        for _ in 0..150 {
            let result = unsafe { client_state_project_lock_read(raw) };
            assert!(result.is_ok, "project lock_read must succeed");
            let guard_ptr = unsafe { result.value.ok };
            assert!(!guard_ptr.is_null());

            // ガード保持中に State ロックを取る FFI を呼ぶ
            let key = "core:log.level";
            let value = unsafe { settings_get_value(raw, FfiStringView::from_str(key)) };
            assert!(value.is_ok, "settings_get_value must succeed");

            let unlock = unsafe { client_state_project_unlock_read(guard_ptr) };
            assert!(unlock.is_ok, "project unlock_read must succeed");
        }
        let _ = b_tx.send("gui-pattern");
    });

    // ワーカーC: req_fetch_frame 役（State + Project を取り、送信は
    // ロック解放後に行う経路）を繰り返す。
    let c_tx = done_tx.clone();
    std::thread::spawn(move || {
        let raw = raw_addr as *const ClientStateHandle;
        for _ in 0..100 {
            let result = unsafe { req_fetch_frame(raw, timeline_id, 0, 0, 1000) };
            assert!(result.is_ok, "req_fetch_frame must succeed");
        }
        let _ = c_tx.send("fetch-frame");
    });

    drop(done_tx);

    // 全ワーカーの完了を制限時間内に待つ。タイムアウトはデッドロック。
    let mut finished: Vec<&'static str> = Vec::new();
    for _ in 0..3 {
        match done_rx.recv_timeout(Duration::from_secs(60)) {
            Ok(name) => finished.push(name),
            Err(e) => panic!(
                "deadlock suspected: workers did not finish in time ({e}); finished: {finished:?}"
            ),
        }
    }
    assert_eq!(finished.len(), 3);
    assert!(DIRTY_CALLS.load(Ordering::Relaxed) > 0);

    // 生ハンドルの Arc を回収する
    unsafe {
        let _ = Arc::from_raw(raw_state as *const ClientState);
    }
}
