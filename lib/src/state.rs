use crate::util::result::EsotereelError;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use dashmap::DashMap;

use crate::dirs::Directories;
use crate::network::NetworkHandler;
use crate::plugin::script::api::register_fn_for;
use crate::plugin::script::new_script_engine;
use crate::plugin::{PluginLoadedResult, PluginLoader, PluginPermission};
use crate::project::Project;
use crate::util::result::LockExt;
use crate::{HostRole, StreamState};

/// アプリケーション共通のステートを保持する構造体です。
///
/// クライアント／サーバーの両ホストで共有されます。`project` と
/// `plugin_loader` は `Arc<RwLock<>>` で保護され、`stream_state_map` は
/// スレッドセーフな `DashMap` です。スクリプトエンジンはプラグインごとに
/// 分けられ、描画系はプラグイン側（`PluginLoader::plugin_engine`）、
/// アクション系は `script_engine_for` がホストごとにキャッシュします。
pub struct CommonState {
    /// プロジェクトモデル。`Arc<RwLock<>>` で保護され、読み取り／書き込みは
    /// `LockExt` によりエラー処理付きで取得します。
    pub project: Arc<RwLock<Option<Project>>>,

    /// ディレクトリパス解決用のインスタンス。
    pub dir: Directories,

    /// パス → ストリーム状態のマップ（`DashMap` でスレッドセーフ）。
    pub stream_state_map: Arc<DashMap<String, StreamState>>,

    /// プラグインローダー。内部サーバーで共有される `Arc<RwLock<>>`。
    pub plugin_loader: Arc<RwLock<PluginLoader>>,

    /// プラグインごとのアクション用エンジンのキャッシュ。
    /// 値は (構築時の権限スナップショット, エンジン) で、権限が変わって
    /// いたら再構築します。
    action_engines: ActionEngineCache,
}

/// アクション用エンジンのキャッシュです。`ctx.actions` の再帰実行器と
/// 共有できるよう `Arc` で持ちます。
pub type ActionEngineCache =
    Arc<RwLock<HashMap<String, (Vec<PluginPermission>, Arc<rhai::Engine>)>>>;

impl CommonState {
    /// 新しい `CommonState` を作成します。
    ///
    /// `shared_plugin_loader` が指定された場合はそれを再利用し、そうでなければ
    /// 新規の `PluginLoader` を作成します。
    pub fn new<T: HostState>(
        dirs_def: Directories,
        shared_plugin_loader: Option<Arc<RwLock<PluginLoader>>>,
    ) -> Self {
        let plugin_loader =
            shared_plugin_loader.unwrap_or(Arc::new(RwLock::new(PluginLoader::new())));

        Self {
            project: Arc::new(RwLock::new(None)),
            dir: dirs_def,
            stream_state_map: Arc::new(DashMap::new()),
            plugin_loader,
            action_engines: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// プラグイン専用のアクション用エンジンを返します。
    ///
    /// エンジンにはそのプラグインが宣言した権限の API だけを
    /// `register_fn_for` で登録します。プラグインが存在しなければエラー。
    pub fn script_engine_for<T: HostState>(
        &self,
        plugin_id: &str,
    ) -> anyhow::Result<Arc<rhai::Engine>> {
        Self::script_engine_from(&self.plugin_loader, &self.action_engines, plugin_id)
    }

    /// エンジンキャッシュの共有ハンドルを返します。
    pub fn action_engine_cache(&self) -> ActionEngineCache {
        Arc::clone(&self.action_engines)
    }

    /// ローダーとキャッシュだけからアクション用エンジンを解決します。
    /// `ctx.actions` の再帰実行器（状態全体を持てない）が使います。
    pub fn script_engine_from(
        plugin_loader: &Arc<RwLock<PluginLoader>>,
        action_engines: &ActionEngineCache,
        plugin_id: &str,
    ) -> anyhow::Result<Arc<rhai::Engine>> {
        let (manifest, plugin_dir) = {
            let loader = plugin_loader.read_or_err()?;
            let manifest = loader.plugin_manifest(plugin_id).cloned().ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::PluginNotFound(plugin_id.to_string()))
            })?;
            let plugin_dir = loader.plugin_dir(plugin_id).ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::PluginNotFound(plugin_id.to_string()))
            })?;
            drop(loader);
            (manifest, plugin_dir)
        };
        if let Some(engine) = action_engines
            .read_or_err()?
            .get(plugin_id)
            .filter(|(cached, _)| *cached == manifest.permissions)
            .map(|(_, engine)| Arc::clone(engine))
        {
            return Ok(engine);
        }
        let mut engine = new_script_engine();
        register_fn_for(&mut engine, &plugin_dir, &manifest);
        let engine = Arc::new(engine);
        action_engines.write_or_err()?.insert(
            plugin_id.to_string(),
            (manifest.permissions.clone(), Arc::clone(&engine)),
        );
        Ok(engine)
    }

    /// プラグイン共通スクリプトの関数を呼び出します。
    ///
    /// スクリプトは読み取りロック保持中に複製だけを取り出し、実行はガードを
    /// 解放してから行います。実行中にプラグインの再読み込み（書き込みロック）が
    /// 走ってもデッドロックしません。
    pub fn call_script<T: HostState, R: Clone + Send + Sync + 'static>(
        &self,
        plugin_id: &str,
        fn_name: &str,
        args: impl rhai::FuncArgs,
    ) -> anyhow::Result<R> {
        let script = {
            let loader = self.plugin_loader.read_or_err()?;
            loader.get_plugin_script(plugin_id).ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::PluginNotFound(plugin_id.to_string()))
            })?
        };
        let engine = self.script_engine_for::<T>(plugin_id)?;
        script.call::<R>(&engine, fn_name, args)
    }

    /// ディスクから全プラグインを非同期に読み込みます。
    ///
    /// `plugin_loader` の書き込みロックを取得し、`PluginLoader::load_from_disk` を実行します。
    pub async fn load_plugins(&self) -> Result<Vec<PluginLoadedResult>, EsotereelError> {
        let mut loader = self
            .plugin_loader
            .write_or_err()
            .map_err(|error| EsotereelError::from_anyhow(&error))?;
        loader.load_from_disk(&self.dir).await
    }
}

/// ホスト固有のステートを表すトレイトです。
///
/// `CommonState` を `Deref` して共有ステートにアクセスします。ホスト固有の
/// 可変状態は各フィールド側の内部同期（`Arc` / `RwLock` / `DashMap` 等）で
/// 保護し、ステート自体への `&mut` アクセスは要求しません。`Client` と
/// `Server` で `ROLE` 定数と `NetworkHandler` 型を分岐させます。
pub trait HostState: std::ops::Deref<Target = CommonState> {
    /// 使用するネットワークハンドラの型。
    type NetworkHandler: NetworkHandler;

    /// ホストの役割（`HostRole::Client` または `HostRole::Server`）。
    const ROLE: HostRole;

    /// 起動時にプラグイン読み込みと設定適用を行います。
    async fn boot_strap(&self) {
        if let Err(e) = self.load_plugins().await {
            log::error!("Failed to load plugins: {:?}", e);
        } else {
            log::info!("Plugins loaded successfully");
        }

        if let Err(e) = self.apply_plugin_fields() {
            log::error!("Failed to apply settings: {:?}", e);
        } else {
            log::info!("Settings applied successfully");
        }
    }

    /// クライアント／サーバー固有の追加フィールドを適用します。
    ///
    /// 何もしない場合はデフォルトのままとなります。サブトレイトでオーバーライド可能。
    fn apply_extra_plugin_fields(&self) -> anyhow::Result<()> {
        Ok(())
    }

    /// プラグインフィールドを適用します（デフォルトは `apply_extra_plugin_fields` のみ）。
    fn apply_plugin_fields(&self) -> anyhow::Result<()> {
        self.apply_extra_plugin_fields()
    }
}
