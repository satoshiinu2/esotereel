//! 全プラグインの読み込み・インデックス構築・アクセスを管理します。

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use anyhow::Context;

use super::{
    NamespacedID, Plugin, PluginManifest, PluginPermission,
    action::{ActionSpec, MenuSpec, PanelSpec, RegistryError},
    clip::{
        ClipKindStore,
        component::{
            ComponentCapability, ComponentDefinition, ComponentRegistry, RuntimeDefinition,
        },
    },
    property::PropertySchema,
    script::CompiledScript,
    shader::{ShaderDefinition, ShaderKind, ShaderRegistry},
};
use crate::{
    dirs::Directories,
    plugin::clip::asset_candidate::KindSelection,
    project::clip::ClipKind,
    util::result::{EsotereelError, LockExt},
};

// 内部で使う読み込みのための結果
struct PluginLoadingResult {
    pub dir: PathBuf,
    pub result: anyhow::Result<Plugin>,
}

// 読み込みの結果を渡すための結果
pub struct PluginLoadedResult {
    pub dir: PathBuf,
    pub result: Result<PluginManifest, EsotereelError>,
}

/// 全プラグインの読み込み・インデックス構築・アクセスを管理するローダーです。
///
/// `load_from_disk` で全プラグインを並列読み込みし、`rebuild_indices` で
/// `clip_kinds`・`component_definitions`・スクリプト・スキーマ・アクションを
/// マージ・インデックス化します。
///
/// ## スレッドモデル
/// プラグインの読み込みは `spawn_blocking` で並列化されますが、構築後の
/// `PluginLoader` 自体は `Arc<RwLock<PluginLoader>>` として共有され、
/// 読み取りは `read`、書き込み（再読み込み・追加・削除）は `write` で保護されます。
pub struct PluginLoader {
    /// PluginId2Plugin
    plugins: HashMap<String, Plugin>,
    is_loaded: bool,
    clip_kinds: ClipKindStore,
    component_registry: ComponentRegistry,
    shader_registry: ShaderRegistry,

    /// 解決済み RuntimeDefinition のキャッシュ。レジストリ再構築時にクリアする。
    resolved_definitions: RwLock<HashMap<NamespacedID, Arc<RuntimeDefinition>>>,

    // インデックスで検索コストを最小化
    scripts_index: HashMap<String, CompiledScript>,
    component_scripts_index: HashMap<NamespacedID, CompiledScript>,
    shader_scripts_index: HashMap<NamespacedID, CompiledScript>,
    action_scripts_index: HashMap<NamespacedID, CompiledScript>,
    schemas_index: Vec<PropertySchema>,
    actions_index: Vec<ActionSpec>,
    panels_index: Vec<PanelSpec>,
    menus_index: Vec<MenuSpec>,
    action_errors_index: Vec<RegistryError>,
}

impl PluginLoader {
    pub fn new() -> Self {
        Self {
            plugins: HashMap::new(),
            is_loaded: false,
            clip_kinds: ClipKindStore::new(),
            component_registry: ComponentRegistry::default(),
            shader_registry: ShaderRegistry::default(),
            resolved_definitions: RwLock::new(HashMap::new()),
            scripts_index: HashMap::new(),
            component_scripts_index: HashMap::new(),
            shader_scripts_index: HashMap::new(),
            action_scripts_index: HashMap::new(),
            schemas_index: Vec::new(),
            actions_index: Vec::new(),
            panels_index: Vec::new(),
            menus_index: Vec::new(),
            action_errors_index: Vec::new(),
        }
    }

    fn discover_all_plugin_dirs(dirs_def: &Directories) -> anyhow::Result<Vec<PathBuf>> {
        let mut dirs: Vec<PathBuf> = Vec::new();

        // 1. アプリ同梱の組み込みプラグイン(実行ファイル隣接)
        let std_plugins = dirs_def.std_plugins_dir()?;
        if std_plugins.exists() {
            dirs.extend(Self::discover_plugins(&std_plugins)?);
        } else {
            std::fs::create_dir_all(&std_plugins)?;
        }

        // 2. ユーザーディレクトリのプラグイン
        let user_plugins = dirs_def.user_plugins_dir()?;
        if user_plugins.exists() {
            dirs.extend(Self::discover_plugins(&user_plugins)?);
        } else {
            std::fs::create_dir_all(&user_plugins)?;
        }

        Ok(dirs)
    }

    fn discover_plugins(plugins_root: &Path) -> anyhow::Result<Vec<PathBuf>> {
        let mut dirs = Vec::new();
        for entry in std::fs::read_dir(plugins_root).with_context(|| {
            format!(
                "failed to read plugins directory {}",
                plugins_root.display()
            )
        })? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                dirs.push(entry.path());
            }
        }
        Ok(dirs)
    }

    /// ディスクから全プラグインを読み込みます。
    ///
    /// 1 つのプラグインの失敗が全体を止めないよう、個別に `Result` を保持したまま返します。
    /// 既に読み込み済みの場合はキャッシュを返します。
    pub async fn load_from_disk(
        &mut self,
        dirs_def: &Directories,
    ) -> Result<Vec<PluginLoadedResult>, EsotereelError> {
        // 既に読み込み済みならキャッシュを返す
        // ScriptEnginesはClient/Server両方を持っているので共有OK
        if self.is_loaded {
            log::info!("Using cached plugins");
            let results = self
                .plugins
                .iter()
                .map(|(_, plugin)| PluginLoadedResult {
                    dir: plugin.dir.clone(),
                    result: Ok(plugin.manifest.as_ref().clone()),
                })
                .collect();
            return Ok(results);
        }

        log::info!("Starting plugin loading");
        let plugin_dirs = Self::discover_all_plugin_dirs(dirs_def)
            .map_err(|error| EsotereelError::from_anyhow(&error))?;
        log::info!("Discovered {} plugin directories", plugin_dirs.len());
        if plugin_dirs.is_empty() {
            log::warn!(
                "No plugin directories were discovered; no plugins will be loaded. \
                 Check the plugin directory configuration (e.g. ESOTEREEL_PLUGIN_DIR)"
            );
        }

        let mut tasks = vec![];
        for dir in plugin_dirs {
            let dir_clone = dir.clone();
            let task = tokio::task::spawn_blocking(move || {
                let result = Plugin::load(&dir_clone);
                PluginLoadingResult {
                    result,
                    dir: dir_clone,
                }
            });

            tasks.push(task);
        }

        let mut results = Vec::with_capacity(tasks.len());
        for task in tasks {
            results.push(task.await);
        }

        let successful_count = results
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .filter(|r| r.result.is_ok())
            .count();
        log::info!(
            "Loaded {}/{} plugins successfully",
            successful_count,
            results.len()
        );

        // 失敗したプラグインのログを出力
        for result in &results {
            match result {
                Ok(result) => {
                    if let Err(e) = &result.result {
                        log::error!("Failed to load plugin from {}: {}", result.dir.display(), e);
                    }
                }
                Err(e) => {
                    log::error!("Failed to join plugin loading task: {}", e);
                }
            }
        }

        self.plugins = results
            .into_iter()
            .filter_map(|r| r.ok())
            .filter_map(|r| r.result.ok())
            .map(|plugin| (plugin.manifest.id.clone(), plugin))
            .collect();

        self.rebuild_indices()
            .map_err(|error| EsotereelError::from_anyhow(&error))?;
        self.is_loaded = true;

        // 呼び出し側が個別の成否も見たい場合のために結果自体も返す
        // キャッシュ済みのプラグインからPluginLoadResultを再構築
        Ok(self
            .plugins
            .iter()
            .map(|(_, plugin)| PluginLoadedResult {
                dir: plugin.dir.clone(),
                result: Ok(plugin.manifest.as_ref().clone()),
            })
            .collect())
    }

    /// 全プラグインの `clip_kinds` と `component_definitions` をマージし、インデックスを再構築します。
    ///
    /// ID 衝突がある場合は先に読み込まれたプラグインを優先し、衝突したエントリだけを
    /// ログに残して落とします（1つの衝突で全プラグインが使えなくならないように）。
    /// 新しいインデックス一式はローカルに構築し、全部成功した場合にだけ現在の
    /// インデックスと差し替えます。失敗時は既存のインデックスが無傷で残ります。
    fn rebuild_indices(&mut self) -> anyhow::Result<()> {
        // 1段階目: 全プラグインのkindsをマージ
        // ID が衝突した場合は先勝ちとし、衝突した側だけを落とす。
        // 1つの衝突で全プラグインが使えなくなる事態を避けるため。
        let mut merged_kinds: Vec<(NamespacedID, ClipKind)> = Vec::new();
        for (_, plugin) in &self.plugins {
            for (id, kind) in &plugin.clip_kinds {
                if merged_kinds.iter().any(|(existing, _)| existing == id) {
                    log::error!(
                        "duplicate clip kind id `{id}` from plugin `{}`; keeping the first",
                        plugin.manifest.id
                    );
                    continue;
                }
                merged_kinds.push((id.clone(), kind.clone()));
            }
        }

        // 全プラグインのcomponent_definitionsをComponent Registry に登録する。
        // id 衝突があればエラーとし、どのプラグインがどのコンポーネントを
        // 所有するかを明確にする。
        let mut merged_components: HashMap<NamespacedID, ComponentDefinition> = HashMap::new();
        for (_, plugin) in &self.plugins {
            for (id, def) in &plugin.component_definitions {
                if merged_components.contains_key(id) {
                    log::error!(
                        "duplicate component definition id `{id}` from plugin `{}`; keeping the first",
                        plugin.manifest.id
                    );
                    continue;
                }
                merged_components.insert(id.clone(), def.clone());
            }
        }
        let mut component_registry = ComponentRegistry::default();
        component_registry.merge_component_definitions(merged_components)?;

        // 全プラグインのshader_definitionsをマージする。id 衝突があればエラー。
        let mut merged_shaders: HashMap<NamespacedID, Arc<ShaderDefinition>> = HashMap::new();
        for (_, plugin) in &self.plugins {
            for (id, def) in &plugin.shader_definitions {
                if merged_shaders.contains_key(id) {
                    log::error!(
                        "duplicate shader definition id `{id}` from plugin `{}`; keeping the first",
                        plugin.manifest.id
                    );
                    continue;
                }
                merged_shaders.insert(id.clone(), Arc::clone(def));
            }
        }
        let mut shader_registry = ShaderRegistry::default();
        shader_registry.merge_shader_definitions(merged_shaders)?;

        let mut clip_kinds = ClipKindStore::new();
        clip_kinds
            .merge_plugin_kinds(merged_kinds)
            .context("clip kind conflict during rebuild_indices")?;

        let mut scripts_index: HashMap<String, CompiledScript> = HashMap::new();
        let mut component_scripts_index: HashMap<NamespacedID, CompiledScript> = HashMap::new();
        let mut shader_scripts_index: HashMap<NamespacedID, CompiledScript> = HashMap::new();
        let mut action_scripts_index: HashMap<NamespacedID, CompiledScript> = HashMap::new();
        let mut schemas_index: Vec<PropertySchema> = Vec::new();
        let mut actions_index: Vec<ActionSpec> = Vec::new();
        let mut panels_index: Vec<PanelSpec> = Vec::new();
        let mut menus_index: Vec<MenuSpec> = Vec::new();
        let mut action_errors_index: Vec<RegistryError> = Vec::new();

        for (_, plugin) in &self.plugins {
            // scripts index (プラグイン共通 script.rhai)
            if let Some(script) = plugin.script.as_ref() {
                scripts_index.insert(plugin.manifest.id.clone(), script.clone());
            }
            // コンポーネントごとの個別スクリプト（定義側の先勝ちに合わせる）
            for (id, script) in &plugin.component_scripts {
                if !component_scripts_index.contains_key(id) {
                    component_scripts_index.insert(id.clone(), script.clone());
                }
            }
            // シェーダごとの変換スクリプト（定義側の先勝ちに合わせる）
            for (id, script) in &plugin.shader_scripts {
                if !shader_scripts_index.contains_key(id) {
                    shader_scripts_index.insert(id.clone(), script.clone());
                }
            }
            // アクションごとの個別スクリプト
            for (id, script) in &plugin.action_scripts {
                if !action_scripts_index.contains_key(id) {
                    action_scripts_index.insert(id.clone(), script.clone());
                }
            }

            // schemas index
            for schema in plugin.setting_schemas.iter() {
                schemas_index.push(schema.clone());
            }

            actions_index.extend(plugin.actions.iter().cloned());
            panels_index.extend(plugin.panels.iter().cloned());
            menus_index.extend(plugin.menus.iter().cloned());
            action_errors_index.extend(plugin.action_errors.iter().cloned());
        }

        // 全部成功した場合にだけ、現在のインデックスと差し替える
        self.clip_kinds = clip_kinds;
        self.component_registry = component_registry;
        self.shader_registry = shader_registry;
        self.scripts_index = scripts_index;
        self.component_scripts_index = component_scripts_index;
        self.shader_scripts_index = shader_scripts_index;
        self.action_scripts_index = action_scripts_index;
        self.schemas_index = schemas_index;
        self.actions_index = actions_index;
        self.panels_index = panels_index;
        self.menus_index = menus_index;
        self.action_errors_index = action_errors_index;
        if let Ok(mut cache) = self.resolved_definitions.write() {
            cache.clear();
        }

        log::info!(
            "Plugin indices rebuilt: clip_kinds={}, scripts={}, schemas={}, actions={}, shaders={}",
            self.clip_kinds.registry.iter().count(),
            self.scripts_index.len(),
            self.schemas_index.len(),
            self.actions_index.len(),
            self.shader_registry.len()
        );
        if self.clip_kinds.registry.iter().count() == 0 {
            log::warn!(
                "No clip kinds are registered; plugins may not have loaded correctly. \
                 Clips cannot be created until at least one plugin provides a clip kind"
            );
        }

        Ok(())
    }

    /// 追加のプラグインをディスクから読み込み、インデックスを再構築します。
    ///
    /// ホットロード（実行時追加）に使用します。
    pub fn load_additional_plugin(&mut self, dir: &Path) -> anyhow::Result<PluginManifest> {
        let plugin = Plugin::load(dir)
            .with_context(|| format!("Failed to load plugin at {}", dir.display()))?;
        let manifest = plugin.manifest.clone();
        self.plugins.insert(plugin.manifest.id.clone(), plugin);
        // 再構築に失敗したら追加を取り消し、plugins とインデックスの乖離を防ぐ
        if let Err(error) = self.rebuild_indices() {
            self.plugins.remove(&manifest.id);
            return Err(error);
        }
        log::info!("Loaded additional plugin '{}'", manifest.id);
        Ok(manifest.as_ref().clone())
    }

    /// 指定 ID のプラグインをディスクから再読み込み（ホットリロード）します。
    ///
    /// 他プラグインの pending properties が差し替え対象の kind を参照している
    /// 可能性があるため、必ず全プラグイン分を再解決します。
    pub fn reload_plugin_by_id(&mut self, plugin_id: &str) -> anyhow::Result<()> {
        // 対象プラグインのディレクトリを取得
        let dir = self
            .plugins
            .get(plugin_id)
            .map(|p| p.dir.clone())
            .ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::PluginNotFound(plugin_id.to_string()))
            })?;

        // ディレクトリから再度読み込み (マニフェスト・設定の再パース)
        let reloaded_plugin = Plugin::load(&dir)
            .with_context(|| format!("Failed to hot-reload plugin `{}`", plugin_id))?;

        // 成功したら古いインスタンスを差し替え
        let old_plugin = self.plugins.insert(plugin_id.to_string(), reloaded_plugin);
        // 他プラグインのpending propertiesが差し替え対象のkindを参照している
        // 可能性があるため、必ず全プラグイン分を再解決する
        if let Err(error) = self.rebuild_indices() {
            // 再構築に失敗したら元のインスタンスに戻す
            match old_plugin {
                Some(old) => {
                    self.plugins.insert(plugin_id.to_string(), old);
                }
                None => {
                    self.plugins.remove(plugin_id);
                }
            }
            return Err(error);
        }
        log::info!("Reloaded plugin '{}'", plugin_id);

        Ok(())
    }

    /// 指定 ID のプラグインをアンロードし、インデックスを再構築します。
    pub fn unload_plugin_by_id(&mut self, plugin_id: &str) -> anyhow::Result<()> {
        let Some(removed) = self.plugins.remove(plugin_id) else {
            anyhow::bail!(EsotereelError::PluginNotFound(plugin_id.to_string()));
        };
        // 再構築に失敗したら元に戻す
        if let Err(error) = self.rebuild_indices() {
            self.plugins.insert(plugin_id.to_string(), removed);
            return Err(error);
        }
        super::wasm::shared_pool().cancel_plugin(plugin_id);
        log::info!("Unloaded plugin '{}'", plugin_id);
        Ok(())
    }

    /// 全設定スキーマのコピーを返します。
    pub fn collect_all_schemas(&self) -> Vec<PropertySchema> {
        self.schemas_index.clone()
    }

    /// 全アクション仕様のコピーを返します。
    pub fn collect_all_actions(&self) -> Vec<ActionSpec> {
        self.actions_index.clone()
    }

    /// 全パネル仕様のコピーを返します。
    pub fn collect_all_panels(&self) -> Vec<PanelSpec> {
        self.panels_index.clone()
    }

    /// 無効化された action / panel の理由一覧を返します。
    pub fn action_errors(&self) -> &[RegistryError] {
        &self.action_errors_index
    }

    // ホットパス用の直接アクセスメソッド
    /// 指定 ID の `ClipKind` を返します。
    pub fn get_clip_kind(&self, id: &NamespacedID) -> Option<&ClipKind> {
        self.clip_kinds.get(id)
    }

    /// 指定 ID のクリップ種別が提供するプロパティスキーマを返します。
    ///
    /// プロパティはクリップ種別側ではなく、その種別を構成する各コンポーネントが
    /// 提供します。種別の宣言順にコンポーネントをたどり、スキーマを合成します。
    /// 種別が存在しない場合は `None` を返します。構成コンポーネントが見つからない
    /// 場合は、そのコンポーネントを警告ログに残してスキップし、解決できた分の
    /// スキーマを返します。
    pub fn get_clip_properties(&self, id: &NamespacedID) -> Option<Vec<PropertySchema>> {
        let kind = self.clip_kinds.get(id)?;
        let mut schemas = Vec::new();
        for component_id in &kind.components {
            match self.component_registry.get(component_id) {
                Some(component) => schemas.extend(component.properties.iter().cloned()),
                None => {
                    log::warn!(
                        "clip kind `{}` references missing component `{}`; skipping its properties",
                        id.full(),
                        component_id.full()
                    );
                }
            }
        }
        Some(schemas)
    }

    /// 指定 ID の `ComponentDefinition` を返します。
    pub fn get_component(&self, id: &NamespacedID) -> Option<&ComponentDefinition> {
        self.component_registry.get(id)
    }

    /// 指定 ID の `ShaderDefinition` を返します。
    pub fn get_shader(&self, id: &NamespacedID) -> Option<Arc<ShaderDefinition>> {
        self.shader_registry.get(id)
    }

    /// 登録済みの compute シェーダ定義を ID 順に返します。
    pub fn get_compute_shaders(&self) -> Vec<Arc<ShaderDefinition>> {
        let mut shaders: Vec<Arc<ShaderDefinition>> = self
            .shader_registry
            .iter()
            .filter(|(_, definition)| matches!(definition.kind, ShaderKind::Compute { .. }))
            .map(|(_, definition)| Arc::clone(definition))
            .collect();
        shaders.sort_by(|a, b| a.id.full().cmp(b.id.full()));
        shaders
    }

    /// クリップ種別 ID から、その種別が宣言するコンポーネント列を解決し、
    /// フラットな `RuntimeDefinition` を返します。
    ///
    /// 解決結果はキャッシュし、同じ種別への再解決では再構築しません。
    /// キャッシュはレジストリ再構築（`rebuild_indices`）時にクリアされます。
    pub fn resolve_component_definition(
        &self,
        kind_id: &NamespacedID,
    ) -> anyhow::Result<Arc<RuntimeDefinition>> {
        if let Ok(cache) = self.resolved_definitions.read() {
            if let Some(definition) = cache.get(kind_id) {
                return Ok(Arc::clone(definition));
            }
        }
        let kind = self
            .clip_kinds
            .get(kind_id)
            .with_context(|| format!("clip kind `{}` not found", kind_id.full()))?;
        let definition = Arc::new(
            self.component_registry
                .resolve_definition(kind_id, &kind.components)?,
        );
        if let Ok(mut cache) = self.resolved_definitions.write() {
            cache.insert(kind_id.clone(), Arc::clone(&definition));
        }
        Ok(definition)
    }

    /// 指定 `Capability` を提供する `ComponentDefinition` をすべて返します。
    ///
    /// レンダラー等はこのメソッドで能力からコンポーネントを逆引きし、
    /// ハードコードされた ID に依存しない設計とします（AGENTS.md 第9条）。
    pub fn get_components_by_capability(
        &self,
        capability: &ComponentCapability,
    ) -> Vec<&ComponentDefinition> {
        self.component_registry.by_capability(capability)
    }

    /// 素材の事実からクリップ種別を判別します。
    ///
    /// 各 kind の `asset_candidate` ルールを評価し、当たったルールの
    /// `weight` 最大値で競ります。同点は設定上の並び順（`kind_order`）、
    /// 次に登録順で決めます。ユーザー上書き（式文字列 → kind ID 文字列）は
    /// その前に評価します。どのルールにも当たらなければ `Ok(None)` で、
    /// 呼び出し側がユーザーへ kind 選択を求めます。上書きの不備は
    /// エラーです。
    pub fn select_clip_kind(
        &self,
        facts: &crate::plugin::clip::asset_candidate::AssetFacts,
        overrides: &[(String, String)],
        kind_order: &[String],
    ) -> anyhow::Result<Option<crate::plugin::clip::asset_candidate::KindSelection>> {
        crate::plugin::clip::asset_candidate::select_clip_kind(
            self.clip_kinds.iter(),
            facts,
            overrides,
            kind_order,
        )
    }

    /// 登録済み clip kind の ID を登録順で返します。判別に当たらなかった
    /// ときのユーザー選択候補に使います（`asset_candidate` の有無で絞りません。
    /// 判別はデフォルト補助であって kind の存在条件ではないためです）。
    pub fn clip_kind_ids(&self) -> Vec<NamespacedID> {
        self.clip_kinds.iter().map(|(id, _)| id.clone()).collect()
    }

    /// 全設定スキーマへのスライス参照を返します。
    pub fn get_settings_schemas(&self) -> &[PropertySchema] {
        &self.schemas_index
    }

    /// 全アクション仕様へのスライス参照を返します。
    pub fn get_actions(&self) -> &[ActionSpec] {
        &self.actions_index
    }

    /// 全パネル仕様へのスライス参照を返します。
    pub fn get_panels(&self) -> &[PanelSpec] {
        &self.panels_index
    }

    /// 全メニュー階層定義へのスライス参照を返します。
    pub fn get_menus(&self) -> &[MenuSpec] {
        &self.menus_index
    }

    /// プラグイン共通の Rhai スクリプトを返します。
    pub fn get_script(&self, plugin_id: &str) -> Option<&CompiledScript> {
        self.scripts_index.get(plugin_id)
    }

    /// コンポーネントごとの個別 Rhai スクリプトを返します。
    pub fn get_component_script(&self, id: &NamespacedID) -> Option<&CompiledScript> {
        self.component_scripts_index.get(id)
    }

    /// シェーダごとの変換 Rhai スクリプトを返します。
    pub fn get_shader_script(&self, id: &NamespacedID) -> Option<&CompiledScript> {
        self.shader_scripts_index.get(id)
    }

    /// アクションごとの個別 Rhai スクリプトを返します。
    pub fn get_action_script(&self, id: &NamespacedID) -> Option<&CompiledScript> {
        self.action_scripts_index.get(id)
    }

    /// プラグイン共通スクリプトの関数を呼び出します。
    ///
    /// プラグイン ID が見つからない場合はエラーを返します。
    pub fn call_script<R: Clone + Send + Sync + 'static>(
        &self,
        engine: &rhai::Engine,
        plugin_id: &str,
        fn_name: &str,
        args: impl rhai::FuncArgs,
    ) -> anyhow::Result<R> {
        let script = self.get_plugin_script(plugin_id).ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::PluginNotFound(plugin_id.to_string()))
        })?;

        script.call(engine, fn_name, args)
    }

    /// プラグイン共通スクリプトの複製を返します。
    ///
    /// 呼び出し側がローダーのガードを解放してから実行できるようにするための
    /// アクセサです（実行中に再読み込みが走ってもデッドロックしません）。
    pub fn get_plugin_script(&self, plugin_id: &str) -> Option<CompiledScript> {
        self.scripts_index.get(plugin_id).cloned()
    }

    /// プラグインのディレクトリを返します。
    pub fn plugin_dir(&self, plugin_id: &str) -> Option<PathBuf> {
        self.plugins.get(plugin_id).map(|plugin| plugin.dir.clone())
    }

    /// プラグインのマニフェストが宣言する権限を返します。
    pub fn plugin_manifest(&self, plugin_id: &str) -> Option<&Arc<PluginManifest>> {
        self.plugins.get(plugin_id).map(|plugin| &plugin.manifest)
    }

    /// プラグインのマニフェストが宣言する権限を返します。
    pub fn plugin_permissions(&self, plugin_id: &str) -> Option<&[PluginPermission]> {
        self.plugins
            .get(plugin_id)
            .map(|plugin| plugin.manifest.permissions.as_slice())
    }

    /// プラグイン専用の描画エンジンを返します。
    pub fn plugin_engine(&self, plugin_id: &str) -> Option<&rhai::Engine> {
        self.plugins.get(plugin_id).map(|plugin| &plugin.engine)
    }

    /// プラグインが指定した権限を宣言しているかを返します。
    pub fn plugin_allows(&self, plugin_id: &str, permission: PluginPermission) -> bool {
        self.plugins
            .get(plugin_id)
            .is_some_and(|plugin| plugin.manifest.has_permission(permission))
    }
}
