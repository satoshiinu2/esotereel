use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock, RwLockReadGuard,
        atomic::{AtomicU64, Ordering},
    },
};

use dashmap::DashMap;
use esotereel_lib::{
    HostRole,
    decode::streamplayer::StreamPlayer,
    dirs::Directories,
    permissions::{ClientInfo, PermissionLevel},
    plugin::{
        PluginLoader,
        action::ActionStore,
        property::value::FieldValue,
        settings::{SettingsStore, declared},
    },
    prebootstrap::PreBootstrapSettings,
    project::{
        MediaSec, Project, ProjectSettings, TimelineTick,
        asset::AssetEntry,
        autosave::AutosaveGeneration,
        ids::{AssetRef, ClientId, ResourceId, TimelineId},
        save::VersionStatus,
    },
    render::{frame::MediaFetchCache, text::cache::TextCache},
    state::{CommonState, HostState},
    util::result::{ErrorHandling, EsotereelError, LockExt, MutexExt, format_panic_payload},
};

use crate::{error::TypedResult, network::ClientNetworkHandler};

/// GUI 側への通知コールバック（純 Rust）。
///
/// C ABI の `GuiCallbacks` からは `esotereel_gui_lib_c` がこの形へ変換して渡す。
pub struct ClientCallbacks {
    pub on_test: Arc<dyn Fn() + Send + Sync>,
    pub mark_dirty_timeline: Arc<dyn Fn(TimelineId) + Send + Sync>,
    pub on_connected: Arc<dyn Fn() + Send + Sync>,
    pub on_assets_changed: Arc<dyn Fn() + Send + Sync>,
    /// プラグイン読み込みで actions レジストリが差し替わった通知。
    /// bootstrap スレッドから呼ばれるため、GUI 側でメインスレッドへ
    /// キューしてツールバー等を作り直す。
    pub on_actions_changed: Arc<dyn Fn() + Send + Sync>,
    /// パネルレジストリが差し替わった通知（`on_actions_changed` と
    /// 同じ形）。GUI 側でメインスレッドへキューして Window メニュー
    /// 等を作り直す。
    pub on_panels_changed: Arc<dyn Fn() + Send + Sync>,
}

pub struct ClientState {
    pub common: CommonState,

    pub network: Arc<ClientNetworkHandler>,

    pub stream_players: Arc<DashMap<ResourceId, StreamPlayer>>,

    /// 直前の FetchClipsInRange 要求: timeline_id => (start, end, 失敗時刻)。
    /// 同一タイムラインへの同一レンジの重複送信を抑制するために使用する。
    /// 失敗時刻が入っている場合は、一定時間後に同じレンジでも再試行する
    /// （失敗のたびに描画ごとに再送して洪水にならないよう間隔を空ける）。
    pub last_clips_fetch:
        DashMap<TimelineId, (TimelineTick, TimelineTick, Option<std::time::Instant>)>,

    /// 直前の FetchStreamData 要求: resource_id => 要求済みレンジのリスト。
    /// 同一リソースへの同一レンジの重複送信を抑制するために使用する。
    pub last_stream_fetch: DashMap<ResourceId, Vec<Range<MediaSec>>>,

    pub media_fetch_cache: Arc<MediaFetchCache>,

    /// テキストテクスチャの CPU キャッシュ。FontSystem 保持のため1つだけ
    pub text_cache: Arc<Mutex<TextCache>>,

    /// プレビューに影響しうる変化の世代。応答受信ごとに進む
    /// GUI は前回描画時の値と比較して再描画要否を決める
    pub preview_generation: AtomicU64,

    /// 設定ストア。読み取りが支配的で書き込みは設定変更時のみのため、
    /// ストア単位の `RwLock` で保護し、ClientState 全体のロックは持たない。
    pub settings: Arc<RwLock<SettingsStore>>,
    /// アクションストア。settings と同じくストア単位の `RwLock` で保護する。
    pub actions: Arc<RwLock<ActionStore>>,

    /// パネルレジストリ。GUI が起動時に申告し、Window メニュー生成や
    /// パネル解決が見る。クライアントだけの概念でサーバーには無い。
    pub panels: Arc<crate::panels::SharedPanelRegistry>,

    /// タグ／arg 語彙レジストリ。GUI が起動時に申告し、診断と
    /// 表示フィルタが見る。クライアントだけの概念でサーバーには無い。
    pub vocab: Arc<crate::vocab::SharedVocabRegistry>,

    pub gui_callbacks: ClientCallbacks,

    /// バックグラウンドスレッドや応答処理で発生した非同期エラーの列。
    /// C++ 側は `client_state_take_error` で1件ずつ取得する。単一
    /// スロットだと連続した失敗が上書きで消えるため列にし、同じ失敗の
    /// 連打は `report_async_error` 側で抑制する。
    pub async_error: Arc<Mutex<VecDeque<EsotereelError>>>,

    /// セッション状態。終了後は送信を止め、GUI は操作を受け付けない
    /// 状態にして理由を表示する。再接続は新しいセッションとして
    /// `network_run` を呼び直す形（既存の接続導線）で、`begin_session`
    /// が状態を戻す。
    session: Arc<Mutex<SessionState>>,

    /// 直近に報告したエラーのキーと時刻。描画ループ等から同じ失敗が
    /// 繰り返し報告されても、表示が連打にならないよう抑制に使う。
    reported_errors: Arc<Mutex<HashMap<String, std::time::Instant>>>,

    /// プロジェクトフォルダの事前確認（バージョン判定）結果。
    /// C++ 側は FFI で取り出して段階表示に使う。
    pub project_inspection: Arc<Mutex<Option<ProjectInspection>>>,

    /// プロジェクトを開いた結果。
    pub project_opened: Arc<Mutex<Option<ProjectOpenedInfo>>>,

    /// 最後に保存が完了したプロジェクトフォルダ。
    pub project_saved: Arc<Mutex<Option<String>>>,

    /// サーバーから届いたオートセーブ世代の一覧。
    pub autosave_generations: Arc<Mutex<Vec<AutosaveGeneration>>>,

    /// サーバーから同期されたアセット表（表示順）。全量配信で
    /// 置き換わり、増分配信で更新される。GUI のアセット一覧表示用。
    pub synced_assets: Arc<Mutex<Vec<AssetEntry>>>,

    /// 同期されたアセットのうち、クリップから使用中のものの ID 集合。
    /// 使用判定はサーバー側の走査結果が配信に同梱されるため、
    /// エントリ本体とは別に保持します。
    pub synced_assets_in_use: Arc<Mutex<HashSet<AssetRef>>>,

    /// 同期されたフォルダツリー（`assets/` からの相対パスの集合）。
    pub synced_asset_folders: Arc<Mutex<Vec<String>>>,

    /// kind 判別に当たらず、ユーザー選択待ちのプロンプト列。
    /// サーバーの `ClipKindSelectionRequired` 例外（プロンプト分類）を
    /// ここへ積み、GUI が取り出して選択ダイアログを出す。
    pub kind_selection_prompts: Arc<Mutex<VecDeque<KindSelectionPrompt>>>,

    /// サーバーから届いたアセットツリーの通知（UUID 重複の振り直し
    /// など）。GUI が取り出して表示する（取り出すと空になる）。
    pub asset_tree_notices: Arc<Mutex<Vec<String>>>,

    /// 欠落アセット再発見検索の直近の結果。GUI が取り出して
    /// 候補確認ダイアログに使う（取り出すと空になる）。
    pub asset_search_result: Arc<Mutex<Option<Vec<esotereel_lib::responses::AssetSearchOutcome>>>>,

    /// サーバーが現在開いているプロジェクトフォルダ（開く／保存の
    /// 応答で更新される）。プロジェクト設定タブの編集先に使う。
    pub current_project_folder: Arc<RwLock<Option<String>>>,

    /// サーバーが送る現在のプロジェクト識別子。クライアント側
    /// project 層設定の保持先を分けるために使う。
    pub current_project_id: Arc<RwLock<Option<String>>>,

    /// サーバー権威のプロジェクト設定の同期コピー。
    pub project_settings: Arc<RwLock<Option<ProjectSettings>>>,

    /// 内蔵サーバー接続の証明トークン。内蔵サーバー起動時に生成して
    /// ここへ置き、接続時の `Hello` で送る。Remote 接続では `None`。
    pub local_token: Arc<Mutex<Option<String>>>,

    /// サーバーが確定した自分の接続情報（`HelloAck` / `LevelChanged`）。
    pub connection: Arc<Mutex<ConnectionInfo>>,

    /// 接続一覧。ADMIN 持ちにだけ届く。昇格 UI 用。
    pub client_list: Arc<Mutex<Vec<ClientInfo>>>,

    /// 前回セッションが異常終了したかどうか（正常終了マーカー不在）。
    pub previous_session_abnormal: bool,

    /// 正常終了マーカーのパス。正常終了時に消す。
    session_marker: Option<std::path::PathBuf>,
}

/// サーバーが確定した自分の接続情報。
#[derive(Debug, Clone, Copy)]
pub struct ConnectionInfo {
    pub client_id: Option<ClientId>,
    pub level: PermissionLevel,
    pub is_local: bool,
}

impl Default for ConnectionInfo {
    fn default() -> Self {
        Self {
            client_id: None,
            level: PermissionLevel::Visitor,
            is_local: false,
        }
    }
}

/// クライアントのセッション状態です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Active,
    Ended { reason: String },
}

/// kind 選択プロンプト1件分です。選んだ kind で明示指定の追加を
/// 再送するために必要な文脈を持ちます。
#[derive(Debug, Clone)]
pub struct KindSelectionPrompt {
    pub asset_id: AssetRef,
    pub path: String,
    pub timeline_id: TimelineId,
    pub layer_id: esotereel_lib::project::ids::LayerId,
    pub position: TimelineTick,
    pub duration: TimelineTick,
    /// 候補 kind ID（登録済み全 kind、登録順）。
    pub candidates: Vec<String>,
}

/// プロジェクトフォルダの事前確認結果です。
#[derive(Debug, Clone)]
pub struct ProjectInspection {
    pub path: String,
    pub version_major: u32,
    pub version_minor: u32,
    pub version_revision: u32,
    pub status: VersionStatus,
    pub project_id: String,
}

/// プロジェクトを開いた結果です。
#[derive(Debug, Clone)]
pub struct ProjectOpenedInfo {
    pub path: String,
    pub version_major: u32,
    pub version_minor: u32,
    pub version_revision: u32,
    pub status: VersionStatus,
    /// セッション設定と違う「希望」参加時デフォルト。ホスト確認用。
    pub desired_default_level: Option<PermissionLevel>,
}

impl ClientState {
    pub fn new(gui_callbacks: ClientCallbacks, dirs_def: Directories) -> Self {
        let prebootstrap_settings = dirs_def
            .prebootstrap_settings_path()
            .and_then(|path| PreBootstrapSettings::load(&path))
            .unwrap_or_else(|error| {
                log::warn!("Failed to load prebootstrap settings: {error}");
                PreBootstrapSettings::default()
            });

        // 組み込みキーは SettingsStore::new() のレジストリに含まれる。
        // core:log.* の初期値は prebootstrap ファイルから入れる。
        let mut settings = SettingsStore::new();
        if let Err(error) = settings.set_memory_value(
            &declared::LOG_LEVEL,
            FieldValue::Enum(prebootstrap_settings.logging.level.as_name().to_owned()),
        ) {
            log::error!("failed to initialize built-in log level setting: {error}");
        }
        let log_filters = prebootstrap_settings
            .logging
            .filters
            .iter()
            .map(|(target, level)| (target.clone(), FieldValue::Enum(level.as_name().to_owned())))
            .collect();
        if let Err(error) =
            settings.set_memory_value(&declared::LOG_FILTERS, FieldValue::Map(log_filters))
        {
            log::error!("failed to initialize built-in log filters setting: {error}");
        }

        // 異常終了の検知: 正常終了マーカーが残っていれば前回は異常終了。
        // 検知したら今回分のマーカーを置き直す（正常終了時に消す）。
        let session_marker = dirs_def
            .data_dir()
            .ok()
            .map(|dir| dir.join("session.marker"));
        let previous_session_abnormal = session_marker
            .as_ref()
            .is_some_and(|marker| marker.exists());
        if previous_session_abnormal {
            log::warn!("previous session did not exit cleanly (session marker remained)");
        }
        if let Some(marker) = &session_marker {
            if let Some(parent) = marker.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(error) = std::fs::write(marker, b"running") {
                log::warn!(
                    "failed to write session marker {}: {error}",
                    marker.display()
                );
            }
        }

        let state = Self {
            common: CommonState::new::<ClientState>(dirs_def, None),
            network: Arc::new(ClientNetworkHandler::new()),
            stream_players: Arc::new(DashMap::new()),
            last_clips_fetch: DashMap::new(),
            last_stream_fetch: DashMap::new(),
            settings: Arc::new(RwLock::new(settings)),
            actions: Arc::new(RwLock::new(ActionStore::default())),
            panels: Arc::new(RwLock::new(crate::panels::PanelRegistry::default())),
            vocab: Arc::new(RwLock::new(crate::vocab::VocabRegistry::default())),
            media_fetch_cache: Arc::new(MediaFetchCache::default()),
            text_cache: Arc::new(Mutex::new(TextCache::new())),
            preview_generation: AtomicU64::new(0),
            gui_callbacks,
            async_error: Arc::new(Mutex::new(VecDeque::new())),
            reported_errors: Arc::new(Mutex::new(HashMap::new())),
            session: Arc::new(Mutex::new(SessionState::Active)),
            project_inspection: Arc::new(Mutex::new(None)),
            project_opened: Arc::new(Mutex::new(None)),
            project_saved: Arc::new(Mutex::new(None)),
            autosave_generations: Arc::new(Mutex::new(Vec::new())),
            synced_assets: Arc::new(Mutex::new(Vec::new())),
            synced_assets_in_use: Arc::new(Mutex::new(HashSet::new())),
            synced_asset_folders: Arc::new(Mutex::new(vec!["imported".to_string()])),
            kind_selection_prompts: Arc::new(Mutex::new(VecDeque::new())),
            asset_tree_notices: Arc::new(Mutex::new(Vec::new())),
            asset_search_result: Arc::new(Mutex::new(None)),
            current_project_folder: Arc::new(RwLock::new(None)),
            current_project_id: Arc::new(RwLock::new(None)),
            project_settings: Arc::new(RwLock::new(None)),
            local_token: Arc::new(Mutex::new(None)),
            connection: Arc::new(Mutex::new(ConnectionInfo::default())),
            client_list: Arc::new(Mutex::new(Vec::new())),
            previous_session_abnormal,
            session_marker,
        };
        state.apply_logging_settings();
        state
    }

    /// 正常終了を記録します（マーカーを消す）。次回起動時にマーカーが
    /// 残っていなければ異常終了とは判定されません。
    /// ディレクトリ指定（未指定は `None`）から生成します。
    pub fn create(
        gui_callbacks: ClientCallbacks,
        std_plugin_dir: Option<PathBuf>,
        working_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self::new(
            gui_callbacks,
            Directories::new(std_plugin_dir, working_dir),
        ))
    }

    /// プラグイン読み込みと設定・ツールバー適用をバックグラウンド
    /// スレッドで行います。失敗は `async_error` へ格納されます。
    pub fn bootstrap(self: &Arc<Self>) {
        let state = Arc::clone(self);
        let async_error = self.async_error_arc();

        std::thread::spawn(move || {
            let async_error_inner = Arc::clone(&async_error);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let runtime = match tokio::runtime::Runtime::new() {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = async_error_inner.lock_or_err().map(|mut g| {
                            g.push_back(EsotereelError::IoError {
                                kind: e.kind().into(),
                                message: format!("Failed to create tokio runtime: {e}"),
                            })
                        });
                        return;
                    }
                };
                let state_arc = Arc::clone(&state);

                // Phase 1: プラグインローダーとディレクトリを取得する
                // （ClientState 自体にロックは無く、メンバーは Arc で取り出す）
                let (plugin_loader, dir) = (
                    state_arc.plugin_loader_arc(),
                    Directories::new(
                        state_arc.common.dir.std_plugin_dir.clone(),
                        state_arc.common.dir.working_dir.clone(),
                    ),
                );

                runtime.block_on(async {
                    // Phase 2: プラグイン読み込みを非同期で実行
                    match plugin_loader.write_or_err() {
                        Ok(mut loader) => match loader.load_from_disk(&dir).await {
                            Ok(_) => log::info!("Plugins loaded successfully"),
                            Err(e) => {
                                log::error!("Failed to load plugins: {:?}", e);
                                state_arc.report_async_error(
                                    EsotereelError::PluginDefinitionInvalid(format!(
                                        "failed to load plugins: {e:#}"
                                    )),
                                );
                            }
                        },
                        Err(e) => {
                            log::error!("Failed to load plugins: {:?}", e);
                            state_arc.report_async_error(EsotereelError::from_anyhow(&e));
                        }
                    }

                    // Phase 3: プラグインフィールド適用（settings / actions の
                    // ストア単位ロックだけで行う）
                    if let Err(e) = state_arc.apply_extra_plugin_fields() {
                        log::error!("Failed to apply settings: {:?}", e);
                        state_arc.report_async_error(EsotereelError::from_anyhow(&e));
                    } else {
                        log::info!("Settings applied successfully");
                    }
                });
            }));

            if let Err(ref panic) = result {
                let _ = async_error.lock_or_err().map(|mut g| {
                    g.push_back(EsotereelError::Panic(format!(
                        "bootstrap thread panicked: {}",
                        format_panic_payload(&**panic)
                    )));
                });
            }
            crate::logger::log_if_panicked(result, "Client bootstrap thread");
        });
    }

    /// サーバーへの接続と送受信をバックグラウンドスレッドで開始します。
    /// 失敗は `async_error` へ格納されます。
    pub fn network_run(self: &Arc<Self>, addr: String) {
        self.begin_session();
        let state_clone = Arc::clone(self);
        let network = self.network_arc();
        let async_error = self.async_error_arc();

        std::thread::spawn(move || {
            let async_error_inner = Arc::clone(&async_error);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let runtime = match tokio::runtime::Runtime::new() {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = async_error_inner.lock_or_err().map(|mut g| {
                            g.push_back(EsotereelError::IoError {
                                kind: e.kind().into(),
                                message: format!("Failed to create tokio runtime: {e}"),
                            })
                        });
                        return;
                    }
                };
                runtime.block_on(async {
                    log::info!("Client worker thread started for: {}", addr);
                    if let Err(e) = network.run(Arc::clone(&state_clone), &addr).await {
                        state_clone.end_session(EsotereelError::Unclassified(format!(
                            "network run error: {e}"
                        )));
                    }
                });
            }));

            if let Err(ref panic) = result {
                let _ = async_error.lock_or_err().map(|mut g| {
                    g.push_back(EsotereelError::Panic(format!(
                        "network thread panicked: {}",
                        format_panic_payload(&**panic)
                    )));
                });
            }
            crate::logger::log_if_panicked(result, "Client worker thread");

            log::info!("Client worker thread exited");
        });
    }

    /// バックグラウンドスレッドで発生した非同期エラーを取得・クリアします。
    pub fn take_async_error(&self) -> Result<(), EsotereelError> {
        for error in self.network.take_send_errors() {
            self.report_async_error(error);
        }
        let mut queue = self.async_error.lock_or_err().typed()?;
        if let Some(error) = queue.pop_front() {
            return Err(error);
        }
        Ok(())
    }

    /// 非同期エラーを GUI 表示用に報告します。同じ失敗（種別＋文面）が
    /// 短時間に繰り返されても表示は連打にせず、一定間隔で抑制します。
    /// プロンプト・セッション終了・クライアント終了分類は抑制しません。
    pub fn report_async_error(&self, error: EsotereelError) {
        let key = format!("{}:{error}", error.code());
        if error.handling() == ErrorHandling::StatusBar || error.handling() == ErrorHandling::Resync
        {
            if let Ok(mut reported) = self.reported_errors.lock() {
                let now = std::time::Instant::now();
                if let Some(last) = reported.get(&key) {
                    if now.duration_since(*last) < std::time::Duration::from_secs(5) {
                        return;
                    }
                }
                reported.insert(key, now);
                // 古い記録を溜め込まない。
                reported
                    .retain(|_, at| now.duration_since(*at) < std::time::Duration::from_secs(60));
            }
        }
        if let Ok(mut queue) = self.async_error.lock() {
            // 列の中に同じ失敗が既にあれば重ねない。
            if queue.iter().any(|queued| {
                queued.code() == error.code() && queued.to_string() == error.to_string()
            }) {
                return;
            }
            queue.push_back(error);
        }
    }

    /// セッションを終了状態にし、理由を GUI へ報告します。
    /// 既に終了している場合は最初の理由を保ち、二重に報告しません。
    pub fn end_session(&self, error: EsotereelError) {
        let reason = error.to_string();
        if let Ok(mut session) = self.session.lock() {
            if matches!(*session, SessionState::Ended { .. }) {
                return;
            }
            *session = SessionState::Ended { reason };
        }
        self.network.set_session_active(false);
        let wrapped = match error {
            EsotereelError::SessionEnded { .. } => error,
            other => EsotereelError::SessionEnded {
                reason: Box::new(other),
            },
        };
        self.report_async_error(wrapped);
    }

    /// 新しいセッションを開始状態へ戻します（再接続時）。
    pub fn begin_session(&self) {
        if let Ok(mut session) = self.session.lock() {
            *session = SessionState::Active;
        }
        self.network.set_session_active(true);
    }

    /// 意図的切断。セッション終了エラーは報告しない。
    /// `clear_local_token` は Remote へ繋ぎ直すとき（トークン提示は
    /// 内蔵サーバー接続だけ。Remote へ送ると不一致で切断される）
    pub fn disconnect(&self, clear_local_token: bool) {
        self.network.disconnect();
        if clear_local_token {
            self.set_local_token(None);
        }
    }

    pub fn session_state(&self) -> SessionState {
        self.session
            .lock()
            .map(|session| session.clone())
            .unwrap_or(SessionState::Ended {
                reason: "session state lock poisoned".to_string(),
            })
    }

    pub fn is_session_active(&self) -> bool {
        matches!(self.session_state(), SessionState::Active)
    }

    /// kind 選択プロンプトを1件取り出します（無ければ `None`）。
    pub fn take_kind_selection_prompt(
        &self,
    ) -> Result<Option<KindSelectionPrompt>, EsotereelError> {
        let mut prompts = self.kind_selection_prompts.lock_or_err().typed()?;
        Ok(prompts.pop_front())
    }

    /// Project の read ロックを取得します。返り値の `Arc` は、ガードが
    /// 指す `RwLock` 本体を生かし続けるための所有権です（C ABI 側が
    /// ガードの寿命を延ばす場合に一緒に保持します）。
    pub fn project_read_lock(
        &self,
    ) -> Result<
        (
            Arc<RwLock<Option<Project>>>,
            RwLockReadGuard<'_, Option<Project>>,
        ),
        EsotereelError,
    > {
        let project_arc = self.project_arc();
        let guard = self.common.project.read_or_err().typed()?;
        Ok((project_arc, guard))
    }

    pub fn log_directories_info(&self) {
        self.dir.log_info();
    }

    pub fn mark_clean_exit(&self) {
        if let Some(marker) = &self.session_marker {
            if let Err(error) = std::fs::remove_file(marker) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log::warn!(
                        "failed to remove session marker {}: {error}",
                        marker.display()
                    );
                }
            }
        }
    }

    pub fn apply_logging_settings(&self) {
        let Ok(settings) = self.settings.read_or_err() else {
            return;
        };

        if let Some(FieldValue::Enum(level) | FieldValue::String(level)) =
            settings.effective_value(&declared::LOG_LEVEL).as_ref()
        {
            if let Some(level) = crate::logger::level_filter_from_name(level) {
                crate::logger::set_default_log_level(level);
            }
        }

        if let Some(FieldValue::Map(filters)) = settings.effective_value(&declared::LOG_FILTERS) {
            let filters = filters
                .iter()
                .filter_map(|(target, value)| {
                    let level = match value {
                        FieldValue::Enum(level) | FieldValue::String(level) => level,
                        _ => return None,
                    };
                    crate::logger::level_filter_from_name(level)
                        .map(|level| (target.clone(), level))
                })
                .collect();
            crate::logger::replace_log_filters(filters);
        }
    }

    pub fn save_prebootstrap_settings(&self) -> Result<(), EsotereelError> {
        let mut settings = PreBootstrapSettings::default();

        let store = self.settings.read_or_err().typed()?;

        if let Some(FieldValue::Enum(level) | FieldValue::String(level)) =
            store.effective_value(&declared::LOG_LEVEL).as_ref()
        {
            if let Some(level) = esotereel_lib::prebootstrap::LogLevel::parse(level) {
                settings.logging.level = level;
            }
        }
        if let Some(FieldValue::Map(filters)) = store.effective_value(&declared::LOG_FILTERS) {
            settings.logging.filters = filters
                .iter()
                .filter_map(|(target, value)| {
                    let name = match value {
                        FieldValue::Enum(name) | FieldValue::String(name) => name,
                        _ => return None,
                    };
                    esotereel_lib::prebootstrap::LogLevel::parse(name)
                        .map(|level| (target.clone(), level))
                })
                .collect();
        }

        let path = self.dir.prebootstrap_settings_path().typed()?;
        settings.save(&path).typed()
    }

    // メンバー取得アクセサ群。FFI やレスポンス処理は ClientState 全体を
    // ロックせず、必要なメンバーを `Arc` で取り出してから処理する。

    /// 内蔵サーバー用トークンの設定。接続前に呼ぶ。
    pub fn set_local_token(&self, token: Option<String>) {
        if let Ok(mut slot) = self.local_token.lock() {
            *slot = token;
        }
    }

    pub fn local_token(&self) -> Option<String> {
        self.local_token.lock().ok().and_then(|slot| slot.clone())
    }

    pub fn connection_info(&self) -> ConnectionInfo {
        self.connection.lock().map(|info| *info).unwrap_or_default()
    }

    pub fn project_arc(&self) -> Arc<RwLock<Option<Project>>> {
        Arc::clone(&self.common.project)
    }

    pub fn network_arc(&self) -> Arc<ClientNetworkHandler> {
        Arc::clone(&self.network)
    }

    pub fn plugin_loader_arc(&self) -> Arc<RwLock<PluginLoader>> {
        Arc::clone(&self.common.plugin_loader)
    }

    pub fn stream_players_arc(&self) -> Arc<DashMap<ResourceId, StreamPlayer>> {
        Arc::clone(&self.stream_players)
    }

    pub fn stream_state_map_arc(&self) -> Arc<DashMap<String, esotereel_lib::StreamState>> {
        Arc::clone(&self.common.stream_state_map)
    }

    pub fn media_fetch_cache_arc(&self) -> Arc<MediaFetchCache> {
        Arc::clone(&self.media_fetch_cache)
    }

    /// プレビュー変化世代を進める（応答受信時）
    pub fn bump_preview_generation(&self) {
        self.preview_generation.fetch_add(1, Ordering::Relaxed);
    }

    /// 現在のプレビュー変化世代
    pub fn preview_generation(&self) -> u64 {
        self.preview_generation.load(Ordering::Relaxed)
    }

    pub fn settings_arc(&self) -> Arc<RwLock<SettingsStore>> {
        Arc::clone(&self.settings)
    }

    pub fn actions_arc(&self) -> Arc<RwLock<ActionStore>> {
        Arc::clone(&self.actions)
    }

    pub fn async_error_arc(&self) -> Arc<Mutex<VecDeque<EsotereelError>>> {
        Arc::clone(&self.async_error)
    }
}

impl HostState for ClientState {
    const ROLE: HostRole = HostRole::Client;
    type NetworkHandler = ClientNetworkHandler;

    fn apply_extra_plugin_fields(&self) -> anyhow::Result<()> {
        let (schemas, plugin_actions, panels, menus, action_errors) = {
            let loader = self.plugin_loader.read_or_err()?;
            (
                loader.get_settings_schemas().to_vec(),
                loader.get_actions().to_vec(),
                loader.get_panels().to_vec(),
                loader.get_menus().to_vec(),
                loader.action_errors().to_vec(),
            )
        };

        // 先に層ファイルを読み込む。merge が失敗しても読み込みは
        // 継続し、アクションの構築も行う。merge の失敗は、設定の
        // 読み込みとアクションの構築が済んでから呼び出し側へ返す
        // （bootstrap がログに残す）。
        let merge_result = {
            let mut settings = self.settings.write_or_err()?;
            if let Ok(path) = self.dir.client_settings_path() {
                if let Err(error) = settings.load_user_layer(&path) {
                    log::warn!("Failed to load normal settings: {error}");
                }
            }
            let project_layer_file = self
                .current_project_id
                .read_or_err()
                .ok()
                .and_then(|guard| guard.clone())
                .and_then(|project_id| self.dir.project_settings_path(&project_id).ok());
            if let Err(error) = settings.sync_project_layer(project_layer_file.as_deref()) {
                log::warn!("Failed to load project layer settings: {error}");
            }
            settings.merge_fields(schemas)
        }; // settings の write ガードはここで解放（apply_logging_settings が read を取るため）
        self.apply_logging_settings();

        {
            let mut actions = self.actions.write_or_err()?;
            *actions = ActionStore::from_plugin_actions_and_menus(
                plugin_actions,
                panels,
                menus,
                action_errors,
            );
        }
        // GUI は bootstrap と並行して構築されるため、構築時点では
        // レジストリが空のことがある。差し替え後に通知して作り直させる。
        (self.gui_callbacks.on_actions_changed)();

        merge_result
    }
}

/// Provides transparent access to the shared host state.
impl std::ops::Deref for ClientState {
    type Target = CommonState;

    fn deref(&self) -> &Self::Target {
        &self.common
    }
}
