use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use esotereel_lib::dirs::Directories;
use esotereel_lib::plugin::NamespacedID;
use esotereel_lib::project::Project;
use esotereel_lib::project::Resolution;
use esotereel_lib::project::ids::{ClipId, LayerId, TimelineId};
use esotereel_lib::requests::Request;
use esotereel_lib::responses::Response;
use rkyv::ser::Serializer;
use rkyv::ser::serializers::AllocSerializer;
use rkyv::{AlignedVec, Deserialize, check_archived_root};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::time::timeout;
use esotereel_lib::project::TimelineConfig;

use crate::network::ServerNetworkHandler;
use crate::sync::on_project_event;
use tokio::sync::Notify;

use crate::permissions::SessionConfig;
use crate::state::ServerState;

/// テスト用 Local トークン。接続ヘルパーはこれで Host として挨拶する。
const TEST_LOCAL_TOKEN: &str = "test-local-token";

fn test_session_config() -> SessionConfig {
    SessionConfig {
        local_token: Some(TEST_LOCAL_TOKEN.to_string()),
        ..SessionConfig::default()
    }
}

/// A response frame must arrive within this long, otherwise the test
/// treats the server as unresponsive.
const RECV_TIMEOUT: Duration = Duration::from_secs(5);

/// Builds a `ServerState` backed by a fresh temporary directory.
///
/// The directory is returned so the caller can remove it when done.
fn test_server_state(tag: &str) -> (Arc<ServerState>, PathBuf) {
    let working_dir = std::env::temp_dir().join(format!(
        "esotereel-network-test-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&working_dir);
    let dirs = Directories::new(None, Some(working_dir.clone()));
    (
        Arc::new(ServerState::new(dirs, None).with_session_config(test_session_config())),
        working_dir,
    )
}

/// ephemeral ポートでサーバー起動、bind 済みアドレス返却
/// アドレスは `run()` 報告値（OS 実割当ポート）
async fn start_server(state: &Arc<ServerState>) -> String {
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let network = Arc::clone(&state.network);
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let _ = network
            .run(
                state,
                "127.0.0.1:0",
                Some(|ok, addr: &str| {
                    if ok {
                        let _ = tx.send(addr.to_string());
                    }
                }),
            )
            .await;
    });
    timeout(RECV_TIMEOUT, rx)
        .await
        .expect("server did not start")
        .expect("server did not report an address")
}

async fn connect_client(addr: &str) -> (OwnedWriteHalf, OwnedReadHalf) {
    let stream = TcpStream::connect(addr)
        .await
        .expect("connect to test server");
    let (reader, writer) = stream.into_split();
    (writer, reader)
}

/// Reads one length-prefixed frame from the server.
async fn read_frame(reader: &mut OwnedReadHalf) -> Vec<u8> {
    let mut len_buf = [0u8; 4];
    reader
        .read_exact(&mut len_buf)
        .await
        .expect("reading frame length");
    let len = u32::from_le_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .await
        .expect("reading frame payload");
    buf
}

/// フレーム到着まで `send` 繰り返し、到着フレーム返却
/// クライアント登録は `run()` の接続受付後、登録前の送信は破棄される。リトライで登録レースでなく配信を観測
async fn read_frame_after_send(send: impl Fn(), reader: &mut OwnedReadHalf) -> Vec<u8> {
    send();
    for _ in 0..50 {
        match timeout(Duration::from_millis(200), read_frame(reader)).await {
            Ok(frame) => return frame,
            Err(_) => send(),
        }
    }
    panic!("no frame arrived after 50 sends");
}

/// Decodes one frame the way a client does: `check_archived_root`
/// followed by `deserialize`.
fn decode_response(frame: &[u8]) -> Response {
    let archived =
        check_archived_root::<Response>(frame).expect("server frame must decode as a Response");
    archived
        .deserialize(&mut rkyv::Infallible)
        .expect("archived Response must deserialize")
}

/// サーバー送信レスポンスがワイヤ経由で同一レスポンスとして読み戻せる
/// issue #34 (RF-011): 実 TCP 上で両送信経路の `serialize_response` → `send` /
/// `send_to_many` → `check_archived_root` 往復固定
#[tokio::test]
async fn sent_response_reads_back_as_the_same_response() {
    let (state, dir) = test_server_state("round-trip");
    let addr = start_server(&state).await;
    let (_writer, mut reader) = connect_client(&addr).await;

    let frame = read_frame_after_send(|| state.network.send(0, &Response::Test), &mut reader).await;
    assert!(matches!(decode_response(&frame), Response::Test));

    let frame = read_frame_after_send(
        || state.network.send_to_many(&[0], &Response::Test),
        &mut reader,
    )
    .await;
    assert!(matches!(decode_response(&frame), Response::Test));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Serializes a request the way a client does: rkyv bytes behind a
/// 4-byte little-endian length prefix.
fn serialize_request(req: &Request) -> AlignedVec {
    let mut serializer = AllocSerializer::<8192>::default();
    serializer
        .serialize_value(req)
        .expect("request serialization must succeed");
    serializer.into_serializer().into_inner()
}

async fn send_request(writer: &mut OwnedWriteHalf, req: &Request) {
    let bytes = serialize_request(req);
    writer
        .write_all(&(bytes.len() as u32).to_le_bytes())
        .await
        .expect("send request length");
    writer
        .write_all(&bytes)
        .await
        .expect("send request payload");
    writer.flush().await.expect("flush request");
}

/// Connects and spawns a task forwarding length-prefixed frames into
/// a channel, like the smoke-test client does.
async fn connect_client_with_channel(
    addr: &str,
) -> (OwnedWriteHalf, mpsc::UnboundedReceiver<Vec<u8>>) {
    let stream = TcpStream::connect(addr)
        .await
        .expect("connect to test server");
    let (mut reader, mut writer) = stream.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(async move {
        let mut len_buf = [0u8; 4];
        while reader.read_exact(&mut len_buf).await.is_ok() {
            let len = u32::from_le_bytes(len_buf) as usize;
            let mut buf = vec![0u8; len];
            if reader.read_exact(&mut buf).await.is_err() {
                break;
            }
            if tx.send(buf).is_err() {
                break;
            }
        }
    });
    // 最初のフレームは Hello。トークン付きで Local＋Host になる
    send_request(
        &mut writer,
        &Request::Hello {
            local_token: Some(TEST_LOCAL_TOKEN.to_string()),
        },
    )
    .await;
    wait_for_response(&mut rx, |resp| matches!(resp, Response::HelloAck { .. })).await;
    (writer, rx)
}

/// Reads frames until one satisfies `pred`, then returns it.
/// Frames for other responses (kind/asset table syncs) are skipped.
async fn wait_for_response(
    rx: &mut mpsc::UnboundedReceiver<Vec<u8>>,
    mut pred: impl FnMut(&Response) -> bool,
) -> Response {
    timeout(RECV_TIMEOUT, async {
        while let Some(frame) = rx.recv().await {
            let decoded = decode_response(&frame);
            if pred(&decoded) {
                return decoded;
            }
        }
        panic!("connection closed while waiting for a response");
    })
    .await
    .expect("timed out waiting for a response")
}

/// Builds a project with one timeline, one layer, and one clip at
/// position 10 with duration 30.
fn project_with_one_clip() -> (Project, TimelineId, LayerId, ClipId) {
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(60.0, Resolution::new(1920, 1080)));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let kind_id = NamespacedID::new("test", "clip").unwrap();
    let clip_id = project
        .new_clip_in_timeline(timeline_id, layer_id, 10, 30, kind_id, HashMap::new())
        .expect("adding a clip");
    (project, timeline_id, layer_id, clip_id)
}

fn install_project(state: &Arc<ServerState>, project: Project) {
    let mut guard = state.project.write().expect("project write lock");
    *guard = Some(project);
}

/// 実 `FetchClipsInRange` で `timeline_id` を視聴登録、セットアップ中の変更を flush
/// 次の `on_project_event` がテスト対象の変更だけを配信するため
async fn watch_timeline_and_flush_setup(
    state: &Arc<ServerState>,
    writer: &mut OwnedWriteHalf,
    rx: &mut mpsc::UnboundedReceiver<Vec<u8>>,
    timeline_id: TimelineId,
) {
    send_request(
        writer,
        &Request::FetchClipsInRange {
            timeline_id,
            range: i64::MIN..i64::MAX,
        },
    )
    .await;
    wait_for_response(rx, |resp| matches!(resp, Response::UpdateClip { .. })).await;
    on_project_event(state)
        .await
        .expect("flushing setup changes");
    wait_for_response(rx, |resp| matches!(resp, Response::UpdateClip { .. })).await;
}

/// 追加クリップが視聴中クライアントへ当該クリップ入り `UpdateClip` で届く
/// issue #34 (RF-011): `clips_upserted` → `UpdateClip` 対応固定
#[tokio::test]
async fn added_clip_is_delivered_as_update_clip() {
    let (state, dir) = test_server_state("change-delivery-add");
    let (project, timeline_id, layer_id, _first_clip) = project_with_one_clip();
    install_project(&state, project);
    let addr = start_server(&state).await;
    let (mut writer, mut rx) = connect_client_with_channel(&addr).await;
    watch_timeline_and_flush_setup(&state, &mut writer, &mut rx, timeline_id).await;

    let kind_id = NamespacedID::new("test", "clip").unwrap();
    let new_clip_id = {
        let mut guard = state.project.write().expect("project write lock");
        let project = guard.as_mut().expect("project installed");
        project
            .new_clip_in_timeline(timeline_id, layer_id, 200, 40, kind_id, HashMap::new())
            .expect("adding a clip")
    };
    on_project_event(&state)
        .await
        .expect("dispatching the change");
    let delivered =
        wait_for_response(&mut rx, |resp| matches!(resp, Response::UpdateClip { .. })).await;
    match delivered {
        Response::UpdateClip {
            timeline_id: tid,
            clips,
        } => {
            assert_eq!(tid, timeline_id);
            assert!(
                clips.iter().any(|(layer, clip)| *layer == layer_id
                    && clip.id == new_clip_id
                    && clip.position == 200),
                "the added clip must be in the delivered UpdateClip"
            );
        }
        _ => panic!("expected UpdateClip"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// 削除クリップが視聴中クライアントへ当該クリップ id 入り `RemoveClip` で届く
/// issue #34 (RF-011): `clips_removed` → `RemoveClip` 対応固定
#[tokio::test]
async fn removed_clip_is_delivered_as_remove_clip() {
    let (state, dir) = test_server_state("change-delivery-remove");
    let (project, timeline_id, layer_id, clip_id) = project_with_one_clip();
    install_project(&state, project);
    let addr = start_server(&state).await;
    let (mut writer, mut rx) = connect_client_with_channel(&addr).await;
    watch_timeline_and_flush_setup(&state, &mut writer, &mut rx, timeline_id).await;

    {
        let mut guard = state.project.write().expect("project write lock");
        let project = guard.as_mut().expect("project installed");
        let timeline = project.timeline_mut(timeline_id).expect("timeline exists");
        timeline
            .remove_clip_by_id(clip_id)
            .expect("removing a clip");
    }
    on_project_event(&state)
        .await
        .expect("dispatching the change");
    let delivered =
        wait_for_response(&mut rx, |resp| matches!(resp, Response::RemoveClip { .. })).await;
    match delivered {
        Response::RemoveClip {
            timeline_id: tid,
            clip_ids,
        } => {
            assert_eq!(tid, timeline_id);
            assert!(
                clip_ids
                    .iter()
                    .any(|(layer, id)| *layer == layer_id && *id == clip_id),
                "the removed clip must be in the delivered RemoveClip"
            );
        }
        _ => panic!("expected RemoveClip"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

fn view_handler() -> ServerNetworkHandler {
    ServerNetworkHandler::new(Arc::new(Notify::new()))
}

/// 視界が範囲と重なるクライアントのみ返却
/// client 0: 0..100、client 1: 200..300（同一 timeline）、client 2: 別 timeline。
/// 端で接するだけは重なり扱いなし
/// issue #34 (RF-011): `FetchClipsInRange` → `update_client_view` →
/// `clients_watching_in` 対応の固定
#[test]
fn clients_watching_in_returns_only_overlapping_views() {
    let network = view_handler();
    network.update_client_view(0, 0, 0..100);
    network.update_client_view(1, 0, 200..300);
    network.update_client_view(2, 1, 0..100);

    let mut watching = network.clients_watching_in(0, &(50..150));
    watching.sort_unstable();
    assert_eq!(watching, vec![0]);

    let mut watching = network.clients_watching_in(0, &(150..250));
    watching.sort_unstable();
    assert_eq!(watching, vec![1]);

    assert!(network.clients_watching_in(0, &(300..400)).is_empty());
    assert_eq!(network.clients_watching_in(1, &(0..100)), vec![2]);
    assert!(
        network.clients_watching_in(0, &(100..200)).is_empty(),
        "ranges touching at an edge do not overlap"
    );
}

/// Re-registering a view replaces the previous range instead of
/// adding a second one.
#[test]
fn updating_a_view_replaces_the_previous_range() {
    let network = view_handler();
    network.update_client_view(0, 0, 0..100);
    assert_eq!(network.clients_watching_in(0, &(50..150)), vec![0]);

    network.update_client_view(0, 0, 200..300);
    assert!(network.clients_watching_in(0, &(50..150)).is_empty());
    assert_eq!(network.clients_watching_in(0, &(250..260)), vec![0]);
}

/// 切断クライアントの視界が残らない
/// 実 `FetchClipsInRange` で視界登録後に切断、サーバーが視界除去し `clients_watching_in` が空になる
#[tokio::test]
async fn view_is_gone_after_the_client_disconnects() {
    let (state, dir) = test_server_state("view-disconnect");
    let (project, timeline_id, _layer_id, _clip_id) = project_with_one_clip();
    install_project(&state, project);
    let addr = start_server(&state).await;
    let (mut writer, mut rx) = connect_client_with_channel(&addr).await;
    send_request(
        &mut writer,
        &Request::FetchClipsInRange {
            timeline_id,
            range: i64::MIN..i64::MAX,
        },
    )
    .await;
    wait_for_response(&mut rx, |resp| matches!(resp, Response::UpdateClip { .. })).await;
    assert_eq!(
        state.network.clients_watching_in(timeline_id, &(0..1000)),
        vec![0]
    );

    drop(writer);
    drop(rx);
    let gone = timeout(Duration::from_secs(5), async {
        loop {
            if state
                .network
                .clients_watching_in(timeline_id, &(0..1000))
                .is_empty()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        gone.is_ok(),
        "the disconnected client's view must be removed"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 外部素材登録＋クリップ追加（Add Clip / ドロップ経路）が `UpdateClip` で届き、2件目も追加可能
/// 回帰防止: fingerprint 後埋めがレジストリ Mutex を走査中に取り直して自己デッドロック、project read
/// ロック保持のまま差分配信・後続リクエスト全停止（素材だけ増えてクリップが出ない症状）
#[tokio::test]
async fn register_asset_reference_with_add_clip_delivers_update_clip_twice() {
    use esotereel_lib::plugin::PluginLoader;
    use esotereel_lib::project::ids::AssetRef;
    use esotereel_lib::requests::AddClipFromAsset;
    use std::sync::RwLock;

    // 4x4 の静止 PNG です。
    const STILL_PNG_HEX: &str = "89504e470d0a1a0a0000000d4948445200000004000000040802000000269309290000001049444154789c63fccf80004c0c44710033d101073a843eb80000000049454e44ae426082";
    let png_bytes: Vec<u8> = (0..STILL_PNG_HEX.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&STILL_PNG_HEX[index..index + 2], 16).unwrap())
        .collect();

    let working_dir = std::env::temp_dir().join(format!(
        "esotereel-network-test-{}-add-clip",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&working_dir);
    std::fs::create_dir_all(&working_dir).unwrap();

    let mut loader = PluginLoader::new();
    loader
        .load_additional_plugin(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../plugins/std"
        )))
        .unwrap();
    let loader = Arc::new(RwLock::new(loader));
    let dirs = Directories::new(None, Some(working_dir.clone()));

    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(crate::server_network_start(
                "127.0.0.1:0",
                Some(move |ok: bool, addr: &str| {
                    if ok {
                        let _ = tx.send(addr.to_string());
                    }
                }),
                dirs,
                Some(loader),
                test_session_config(),
            ));
    });
    let addr = timeout(RECV_TIMEOUT, rx)
        .await
        .expect("server did not start")
        .expect("server did not report an address");
    let (mut writer, mut rx) = connect_client_with_channel(&addr).await;

    send_request(&mut writer, &Request::NewProject {
        timeline: esotereel_lib::project::TimelineConfig::default(),
    }).await;
    let meta =
        wait_for_response(&mut rx, |resp| matches!(resp, Response::ProjectState(Some(_)))).await;
    let layer_ids: Vec<LayerId> = match meta {
        Response::ProjectState(Some(meta)) => {
            meta.timelines[0].layers.iter().map(|layer| layer.id).collect()
        }
        _ => unreachable!(),
    };
    send_request(
        &mut writer,
        &Request::FetchClipsInRange {
            timeline_id: 0,
            range: 0..10_000,
        },
    )
    .await;
    wait_for_response(&mut rx, |resp| matches!(resp, Response::UpdateClip { .. })).await;

    for (index, layer_id) in layer_ids.iter().take(2).enumerate() {
        let path = working_dir.join(format!("still-{index}.png"));
        std::fs::write(&path, &png_bytes).unwrap();
        send_request(
            &mut writer,
            &Request::RegisterAssetReference {
                asset_id: AssetRef::new_v4(),
                path: path.to_string_lossy().into_owned(),
                folder: String::new(),
                add_clip: Some(AddClipFromAsset {
                    timeline_id: 0,
                    layer_id: *layer_id,
                    position: 0,
                    duration: 50,
                    kind_id: None,
                    fit_to_screen: false,
                    kind_overrides: Vec::new(),
                    kind_order: Vec::new(),
                }),
            },
        )
        .await;
        let delivered = wait_for_response(&mut rx, |resp| match resp {
            Response::UpdateClip { clips, .. } => !clips.is_empty(),
            Response::Failed { .. } => true,
            _ => false,
        })
        .await;
        match delivered {
            Response::UpdateClip { clips, .. } => {
                assert_eq!(clips.len(), 1, "added clip must be delivered");
                assert_eq!(clips[0].0, *layer_id);
            }
            Response::Failed { error } => panic!("add clip failed: {error}"),
            _ => unreachable!(),
        }
    }

    let _ = std::fs::remove_dir_all(&working_dir);
}

/// 契約: Hello 前の接続は上限まで。超えた接続は即切断され、
/// 挨拶が済めば枠が空いて次の接続を受け付ける。
#[tokio::test]
async fn pending_connections_are_capped_before_hello() {
    let (state, dir) = test_server_state("pending-cap");
    let addr = start_server(&state).await;

    let mut pending = Vec::new();
    for _ in 0..crate::network::MAX_PENDING_CLIENTS {
        pending.push(connect_client(&addr).await);
    }
    // 受付完了を待つ（登録数＝pending 数）
    for _ in 0..100 {
        if state.sessions.read().unwrap().len() == crate::network::MAX_PENDING_CLIENTS {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        state.sessions.read().unwrap().len(),
        crate::network::MAX_PENDING_CLIENTS
    );

    // 上限超過は挨拶前に切断される
    let (_writer, mut reader) = connect_client(&addr).await;
    let mut buf = [0u8; 4];
    let read = timeout(RECV_TIMEOUT, reader.read_exact(&mut buf)).await;
    assert!(
        matches!(read, Ok(Err(_))),
        "over-cap connection must be closed, got {read:?}"
    );

    // 1件挨拶すれば枠が空く
    let (writer, reader) = &mut pending[0];
    send_request(writer, &Request::Hello { local_token: None }).await;
    let frame = timeout(RECV_TIMEOUT, read_frame(reader))
        .await
        .expect("HelloAck within timeout");
    assert!(matches!(decode_response(&frame), Response::HelloAck { .. }));

    let (mut writer, mut reader) = connect_client(&addr).await;
    send_request(&mut writer, &Request::Hello { local_token: None }).await;
    let frame = timeout(RECV_TIMEOUT, read_frame(&mut reader))
        .await
        .expect("HelloAck after a pending slot freed");
    assert!(matches!(decode_response(&frame), Response::HelloAck { .. }));

    let _ = std::fs::remove_dir_all(&dir);
}
