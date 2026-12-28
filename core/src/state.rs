use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use dashmap::DashMap;
use esotereel_lib::{
    HostRole,
    decode::videostreamer::VideoStreamer,
    dirs::Directories,
    plugin::PluginLoader,
    project::asset::AssetEntry,
    project::ids::ResourceId,
    project::ids::TimelineId,
    project::ids::{AssetRef, ClientId},
    state::{CommonState, HostState},
};
use tokio::sync::Notify;

use crate::assets::UploadManager;
use crate::network::ServerNetworkHandler;
use crate::permissions::{ClientSessions, SessionConfig};
use crate::project::history::HistoryStack;

pub struct ServerState {
    pub common: CommonState,

    pub network: Arc<ServerNetworkHandler>,

    pub streams: DashMap<ResourceId, VideoStreamer>,

    /// undo/redo 履歴です。接続（client_id）とタイムラインの組ごとに持ち、
    /// undo は自分の接続の操作だけを戻します。
    pub histories: Arc<Mutex<HashMap<(ClientId, TimelineId), HistoryStack>>>,

    pub next_resource_id: AtomicU32,

    pub dirty_signal: Arc<Notify>,

    pub uploads: Arc<Mutex<UploadManager>>,

    /// 現在開いているプロジェクトフォルダです。新規プロジェクトは
    /// `data_dir/temp/<プロジェクト ID>` の仮フォルダ、名前付き保存後は
    /// 実フォルダになります。
    pub project_folder: Arc<RwLock<Option<PathBuf>>>,

    /// オートセーブすべき変更が溜まっているかどうかです。
    /// 変更イベント（`on_project_event`）で立て、世代を書けたら下ろします。
    pub project_dirty: Arc<AtomicBool>,

    /// クライアントへ配信済みの kind 表の長さです。新規採番分だけを
    /// `KindTableAppended` で配るために使います。
    pub kind_sync_len: Arc<Mutex<usize>>,

    /// 配信済みアセット表（アセット ID → エントリ＋使用中フラグ）
    /// 現在のレジストリとの差分のみ `AssetTableUpdated` 配信用。プロジェクト差し替え時は全量配信側で再作成
    pub asset_sync_snapshot: Arc<Mutex<(HashMap<AssetRef, (AssetEntry, bool)>, Vec<String>)>>,

    /// 欠落アセットの再発見検索が実行中かどうかです。同時実行を
    /// 1件に制限します（走査とハッシュは重いため）。
    pub asset_search_running: AtomicBool,

    /// セッション設定。起動時に決まり、参加時デフォルトだけ
    /// ADMIN が変更できる。
    pub session_config: RwLock<SessionConfig>,

    /// 接続ごとの確定レベルと物理軸。
    pub sessions: ClientSessions,
}

impl ServerState {
    pub fn new(
        dirs_def: Directories,
        shared_plugin_loader: Option<Arc<RwLock<PluginLoader>>>,
    ) -> Self {
        let dirty_signal = Arc::new(Notify::new());

        Self {
            common: CommonState::new::<ServerState>(dirs_def.clone(), shared_plugin_loader),
            network: Arc::new(ServerNetworkHandler::new(Arc::clone(&dirty_signal))),
            streams: DashMap::new(),
            histories: Arc::new(Mutex::new(HashMap::new())),
            next_resource_id: AtomicU32::new(0),
            dirty_signal,
            uploads: Arc::new(Mutex::new(UploadManager::new(&dirs_def))),
            project_folder: Arc::new(RwLock::new(None)),
            project_dirty: Arc::new(AtomicBool::new(false)),
            kind_sync_len: Arc::new(Mutex::new(0)),
            asset_sync_snapshot: Arc::new(Mutex::new((HashMap::new(), Vec::new()))),
            asset_search_running: AtomicBool::new(false),
            session_config: RwLock::new(SessionConfig::default()),
            sessions: RwLock::new(HashMap::new()),
        }
    }

    /// 起動時セッション設定の適用。アップロード・クォータもここで渡す。
    pub fn with_session_config(mut self, config: SessionConfig) -> Self {
        if let Ok(mut uploads) = self.uploads.lock() {
            uploads.set_quota_bytes(config.upload_quota_bytes);
        }
        self.session_config = RwLock::new(config);
        self
    }

    pub fn get_or_create_resource_id(&self, path: &str) -> u32 {
        self.stream_state_map
            .get(path)
            .and_then(|s| s.as_option())
            .unwrap_or_else(|| self.next_resource_id.fetch_add(1, Ordering::SeqCst))
    }
}

impl HostState for ServerState {
    type NetworkHandler = ServerNetworkHandler;
    const ROLE: HostRole = HostRole::Server;

    fn apply_extra_plugin_fields(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Provides transparent access to the shared host state.
impl std::ops::Deref for ServerState {
    type Target = CommonState;

    fn deref(&self) -> &Self::Target {
        &self.common
    }
}
