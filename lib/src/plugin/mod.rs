//! プラグインシステムのモジュールです。
//!
//! プラグインは `manifest.toml`、`settings.toml`、`clips/`、`components/`、`shaders/`、
//! `actions/`、`script.rhai` で構成され、`PluginLoader` によりディスクから読み込まれます。
//! 各プラグインは `ClipKind`（クリップ種別）、`ComponentDefinition`（コンポーネント定義）、
//! `PropertySchema`（プロパティスキーマ）、Rhai スクリプトを登録します。
//!
//! ## 設計上の注意
//! - プロパティ ID（`NamespacedID`）はハードコードせず、コンポーネントが宣言する
//!   能力（`ComponentCapability`）から解決して参照します（AGENTS.md 第9条）。
//! - プラグイン読み込みは `tokio::task::spawn_blocking` で並列実行され、
//!   1 つのプラグインの失敗が全体を止めません（`load_from_disk`）。

use crate::util::result::EsotereelError;
use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use anyhow::Context;
use log;
use rkyv::{Archive, CheckBytes, with::AsOwned};

use crate::{
    dirs::Directories,
    plugin::{
        action::{
            ActionSpec, ActionType, MenuSpec, PanelKind, PanelRaw, PanelSpec, ParsedActions,
            RegistryError,
        },
        clip::{
            ClipKindStore,
            component::{
                ComponentCapability, ComponentDefinition, ComponentRegistry, RuntimeDefinition,
                parse_component_definitions,
            },
        },
        property::PropertySchema,
        script::CompiledScript,
        shader::{
            ShaderDefinition, ShaderKind, ShaderRegistry, compile_and_validate, module_path_for,
            parse_shader_definition,
        },
    },
    project::clip::ClipKind,
};

pub mod action;
pub mod clip;
pub mod expr;
pub mod property;
pub mod registry;
pub mod script;
pub mod settings;
pub mod shader;
pub mod wasm;

/// プラグインスコープ下の識別子を表す名前空間付き ID です。
///
/// 形式は `plugin_id:local_id`（例: `std:video`）。プラグイン間で ID が衝突しないよう、
/// プラグイン ID とローカル ID の組み合わせで一意性を保証します。
///
/// プロパティ ID やコンポーネント ID など、システム内の識別子はすべてこの型を介して
/// 表現し、ハードコードされたリテラル ID を使用しないこと（AGENTS.md 第9条）。
#[derive(Archive, rkyv::Deserialize, rkyv::Serialize, serde::Serialize, Debug, Clone)]
pub struct NamespacedID {
    /// "plugin_id:local_id"
    #[with(AsOwned)]
    full: Cow<'static, str>,
    /// byte length of plugin_id（full[split] == ':'）
    split: u16,
}

impl NamespacedID {
    /// `plugin_id:local_id` 形式の新しい `NamespacedID` を作成します。
    ///
    /// case は Rust のクレート名の慣習に合わせます。`plugin_id` は
    /// パッケージ名相当で kebab-case（小文字・数字・`-`）、`local_id` は
    /// モジュールパス相当で snake_case（小文字・数字・`_`、階層は `.` と
    /// `:`）です。大文字は使えません。
    /// 不正な場合は panicになります
    pub const fn from_static(full: &'static str, split: usize) -> Self {
        if !Self::is_valid_full(full, split) {
            panic!("invalid NamespacedID");
        }
        Self {
            full: Cow::Borrowed(full),
            split: split as u16,
        }
    }

    /// `plugin_id:local_id` 形式の新しい `NamespacedID` を作成します。
    ///
    /// case の規則は `from_static` と同じです（`plugin_id` は kebab-case、
    /// `local_id` は snake_case、大文字不可）。
    /// 不正な場合は `InvalidInput` エラーを返します。
    pub fn new(plugin_id: &str, local_id: &str) -> Result<Self, EsotereelError> {
        let full = format!("{plugin_id}:{local_id}");
        if !Self::is_valid_full(&full, plugin_id.len()) {
            return Err(EsotereelError::InvalidInput(format!(
                "invalid id: {plugin_id}:{local_id} (plugin_id must be kebab-case, \
                 local_id must be snake_case, lowercase only)"
            )));
        }
        Ok(Self {
            full: Cow::Owned(full),
            split: plugin_id.len() as u16,
        })
    }

    /// パッケージ名相当の kebab-case（小文字・数字・`-`）。
    const fn is_valid_plugin_id(b: &[u8]) -> bool {
        const_regex::match_regex!(r"^[a-z0-9-]+$", b)
    }

    /// モジュールパス相当の snake_case（小文字・数字・`_`、階層は `.` と `:`）。
    const fn is_valid_local_id(b: &[u8]) -> bool {
        const_regex::match_regex!(r"^[a-z0-9_.:]+$", b)
    }

    const fn is_valid_full(full: &str, split: usize) -> bool {
        let b = full.as_bytes();
        if split > u16::MAX as usize || split >= b.len() || b[split] != b':' {
            return false;
        }
        let (plugin, rest) = b.split_at(split);
        let (_colon, local) = rest.split_at(1);
        Self::is_valid_plugin_id(plugin) && Self::is_valid_local_id(local)
    }

    /// `plugin_id:local_id` 形式の文字列をパースして `NamespacedID` を作成します。
    ///
    /// `:` 区切りがなければエラーとなります。各節は `new` と同じ検証を通る
    /// 必要があり、空の節や不正な文字を含む ID はエラーとなります。
    pub fn parse(full: &str) -> Result<Self, EsotereelError> {
        let (plugin_id, local_id) = full.split_once(':').ok_or_else(|| {
            EsotereelError::InvalidInput(format!("invalid namespaced id (missing ':'): {full}"))
        })?;
        Self::new(plugin_id, local_id).map_err(|error| {
            EsotereelError::InvalidInput(format!("invalid namespaced id: {full}: {error}"))
        })
    }

    /// `plugin:local` 形式、またはプラグイン下のローカル ID を解決します。
    pub fn resolve(value: &str, plugin_id: &str) -> Result<Self, EsotereelError> {
        if value.contains(':') {
            Self::parse(value)
        } else {
            Self::new(plugin_id, value)
        }
    }

    /// フル ID 文字列（`plugin_id:local_id`）を返します。
    pub fn full(&self) -> &str {
        &self.full
    }

    /// プラグイン識別子を返します。
    pub fn plugin_id(&self) -> &str {
        &self.full[..self.split as usize]
    }

    /// プラグイン内部のローカル識別子を返します。
    pub fn local_id(&self) -> &str {
        &self.full[self.split as usize + 1..]
    }
}

#[macro_export]
macro_rules! namespaced_id {
    ($namespace:expr, $local:expr) => {
        $crate::plugin::NamespacedID::from_static(
            const_format::concatcp!($namespace, ":", $local),
            $namespace.len(),
        )
    };
}

impl PartialEq for NamespacedID {
    fn eq(&self, other: &Self) -> bool {
        self.full == other.full
    }
}
impl Eq for NamespacedID {}
impl std::hash::Hash for NamespacedID {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.full.hash(state);
    }
}

// rkyv builds hash-map indices using the original key, then validates and looks up
// entries using the archived key. Both types must hash and compare the same fields.
impl PartialEq for ArchivedNamespacedID {
    fn eq(&self, other: &Self) -> bool {
        self.full == other.full
    }
}
impl Eq for ArchivedNamespacedID {}
impl std::hash::Hash for ArchivedNamespacedID {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.full.hash(state);
    }
}

impl std::fmt::Display for NamespacedID {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(&self.full)
    }
}

/// serde の保存形式（`full` + `split` の構造体）は変えず、
/// デシリアライズ時に case 規則を検証します。
impl<'de> serde::Deserialize<'de> for NamespacedID {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Repr {
            full: String,
            split: u16,
        }

        let repr = Repr::deserialize(deserializer)?;
        if !Self::is_valid_full(&repr.full, repr.split as usize) {
            return Err(serde::de::Error::custom(format!(
                "invalid namespaced id `{}` (plugin_id must be kebab-case, \
                 local_id must be snake_case, lowercase only)",
                repr.full
            )));
        }
        Ok(Self {
            full: Cow::Owned(repr.full),
            split: repr.split,
        })
    }
}

/// rkyv の検証で case 規則に反したときのエラーです。
#[derive(Debug)]
pub enum NamespacedIDCheckError<E> {
    /// `full` フィールド自体の検証エラーです。
    Full(E),
    /// case 規則（plugin は kebab、local は snake、小文字のみ）に反しています。
    InvalidCase,
}

impl<E: std::fmt::Display> std::fmt::Display for NamespacedIDCheckError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full(error) => write!(f, "{error}"),
            Self::InvalidCase => write!(
                f,
                "invalid namespaced id (plugin_id must be kebab-case, \
                 local_id must be snake_case, lowercase only)"
            ),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for NamespacedIDCheckError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Full(error) => Some(error),
            Self::InvalidCase => None,
        }
    }
}

/// derive の代わりに手書きし、フィールド検証の後に case 規則も強制します。
impl<C> CheckBytes<C> for ArchivedNamespacedID
where
    C: rkyv::validation::ArchiveContext + ?Sized,
    <C as rkyv::Fallible>::Error: std::error::Error,
{
    type Error = NamespacedIDCheckError<<rkyv::string::ArchivedString as CheckBytes<C>>::Error>;

    unsafe fn check_bytes<'a>(
        value: *const Self,
        context: &mut C,
    ) -> Result<&'a Self, Self::Error> {
        let full = unsafe {
            rkyv::string::ArchivedString::check_bytes(std::ptr::addr_of!((*value).full), context)
        }
        .map_err(NamespacedIDCheckError::Full)?;
        let split = unsafe { (*value).split } as usize;
        if !NamespacedID::is_valid_full(full.as_str(), split) {
            return Err(NamespacedIDCheckError::InvalidCase);
        }
        Ok(unsafe { &*value })
    }
}

/// プラグインが要求する権限。
///
/// `manifest.toml` の `permissions` で宣言し、未宣言の権限に属するスクリプト
/// API はそのプラグインのエンジンへ登録されない（デフォルト deny）。
/// 組み込みの `std` プラグインも例外なく宣言する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum PluginPermission {
    /// メディアファイルの読み取り（`get_texture` 等）。
    #[serde(rename = "media")]
    Media,
    /// プロパティの書き込み（`set_property`）。対象は自プラグインの
    /// コンポーネントが所有するプロパティに限る。
    #[serde(rename = "property_write")]
    PropertyWrite,
    /// プロジェクトの構造変更（クリップの移動・リサイズ・追加、レイヤー／
    /// フォルダーの追加、タイムライン解像度の設定）。
    #[serde(rename = "edit")]
    Edit,
    /// 他プラグインのプロパティの読み取り（`get_property`）。
    /// 自プラグインのプロパティの読み取りには不要。
    #[serde(rename = "property_read")]
    PropertyRead,
    /// 履歴操作（`undo` / `redo` パケットの発行）。
    #[serde(rename = "history")]
    History,
    /// 他プラグインへの干渉。`property_write` の対象を他プラグインの
    /// コンポーネントが所有するプロパティまで広げる。
    #[serde(rename = "cross_plugin")]
    CrossPlugin,
    /// Wasm ジョブの実行。プラグイン同梱の Wasm モジュールをワーカープールで
    /// 実行する（`wasm_submit` 等）。CPU／メモリ消費を伴うため専用の権限とする。
    #[serde(rename = "wasm")]
    Wasm,

    #[serde(rename = "render")]
    Render,
}

/// プラグインのマニフェスト（`manifest.toml` の内容）を表します。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PluginManifest {
    /// プラグイン識別子（例: `std`）。
    pub id: String,
    /// プラグインの表示名。
    pub name: String,
    /// プラグインのバージョン。
    pub version: String,
    /// 要求する権限。省略時は空（何も許可されない）。
    #[serde(default)]
    pub permissions: Vec<PluginPermission>,
    /// QML パネル宣言（`[[panels]]`）。
    #[serde(default)]
    pub panels: Vec<PanelRaw>,
}

impl PluginManifest {
    /// 指定した権限が宣言されているか（`*` は全てを許可する）。
    pub fn has_permission(&self, permission: PluginPermission) -> bool {
        self.permissions.contains(&permission)
    }
}

/// 読み込まれたプラグインの実体です。
///
/// プラグインディレクトリからマニフェスト・設定スキーマ・クリップ種別・
/// コンポーネント定義・シェーダ定義・アクション・スクリプトをすべて読み込み、保持します。
/// `PluginLoader` が所有し、他モジュールからは `PluginLoader` のアクセサ経由で
/// 間接的に参照することを前提とします。
pub struct Plugin {
    /// PluginLoaderのロック時間を減らすため　[`crate::state::script_engine_for`]　Arcで所有権の拡張
    pub manifest: Arc<PluginManifest>,
    pub setting_schemas: Vec<PropertySchema>,
    /// 宣言順（ファイル名順、ファイル内は宣言順）のクリップ種別です。
    pub clip_kinds: Vec<(NamespacedID, ClipKind)>,
    pub component_definitions: HashMap<NamespacedID, ComponentDefinition>,
    pub component_scripts: HashMap<NamespacedID, CompiledScript>,
    pub shader_definitions: HashMap<NamespacedID, Arc<ShaderDefinition>>,
    pub shader_scripts: HashMap<NamespacedID, CompiledScript>,
    pub actions: Vec<ActionSpec>,
    pub action_scripts: HashMap<NamespacedID, CompiledScript>,
    pub panels: Vec<PanelSpec>,
    pub menus: Vec<MenuSpec>,
    /// 無効化された action / panel / menu の理由です。
    pub action_errors: Vec<RegistryError>,
    pub script: Option<CompiledScript>,
    pub dir: PathBuf,
    pub engine: rhai::Engine,
}

impl Plugin {
    /// このプラグイン単体のディレクトリから `manifest.toml` + `settings.toml` などを読み込み、
    /// `Plugin` インスタンスを構築します。
    fn load(dir: &Path) -> anyhow::Result<Self> {
        let manifest = Self::load_manifest(&dir.join("manifest.toml"))?;

        let setting_schemas = Self::load_settings(&manifest, &dir.join("settings.toml"))?;
        let clip_kinds = Self::load_clip_kinds(&manifest, &dir.join("clips"))?;
        let (component_definitions, component_scripts) =
            Self::load_components(&manifest, &dir.join("components"))?;
        let (shader_definitions, shader_scripts) = Self::load_shaders(
            &manifest,
            &dir.join("shaders"),
            &component_definitions,
            &component_scripts,
        )?;
        let parsed_actions = Self::load_actions(&manifest, &dir.join("actions"));
        let mut action_errors = parsed_actions.errors;
        let mut actions = Vec::new();
        let mut action_scripts = HashMap::new();
        // 同じグループスクリプトを参照するアクションでコンパイル結果を共有する。
        let mut compiled_cache: HashMap<PathBuf, Result<CompiledScript, String>> = HashMap::new();
        for mut action in parsed_actions.actions {
            if action.action_type == ActionType::RunScript {
                let Some(script_rel) = &action.script else {
                    action_errors.push(RegistryError::with_identity(
                        action.id.full().to_string(),
                        action.label.clone(),
                        format!("action `{}` disabled: script is required", action.id),
                    ));
                    continue;
                };
                let path = dir.join(script_rel);
                let compiled = compiled_cache
                    .entry(path.clone())
                    .or_insert_with(|| {
                        CompiledScript::compile(dir, &path).map_err(|error| format!("{error:#}"))
                    })
                    .clone();
                let compiled = match compiled {
                    Ok(compiled) => compiled,
                    Err(error) => {
                        action_errors.push(RegistryError::with_identity(
                            action.id.full().to_string(),
                            action.label.clone(),
                            format!(
                                "action `{}` disabled: failed to compile script `{}`: {error}",
                                action.id,
                                path.display()
                            ),
                        ));
                        continue;
                    }
                };
                // `fn name(ctx)` と `fn name(ctx, arg)` の両方を受け付け、
                // 両方あれば引数付きを優先します。
                let entry_arity = [2, 1].into_iter().find(|arity| {
                    compiled
                        .ast
                        .iter_functions()
                        .any(|func| func.name == action.entry && func.params.len() == *arity)
                });
                let Some(entry_arity) = entry_arity else {
                    action_errors.push(RegistryError::with_identity(
                        action.id.full().to_string(),
                        action.label.clone(),
                        format!(
                            "action `{}` disabled: entry function `{}` not found in script `{}`",
                            action.id,
                            action.entry,
                            path.display()
                        ),
                    ));
                    continue;
                };
                action.entry_arity = entry_arity;
                action_scripts.insert(action.id.clone(), compiled);
            }
            actions.push(action);
        }
        let (panels, panel_errors) = Self::load_panels(&manifest, dir);
        action_errors.extend(panel_errors);
        let (menus, menu_errors) = Self::load_menus(&manifest, &dir.join("menus"));
        action_errors.extend(menu_errors);
        for error in &action_errors {
            log::error!("plugin `{}`: {error}", manifest.id);
        }
        let script = Self::load_script(&manifest, &dir, &dir.join("script.rhai"))?;

        let mut engine = script::new_script_engine();
        if manifest.has_permission(PluginPermission::Render) {
            script::render::register_render_api(&mut engine, &manifest);
        }
        script::file_drop::register_file_drop_api(&mut engine);
        if manifest.has_permission(PluginPermission::Wasm) {
            wasm::register_wasm_api(&mut engine, &manifest, dir);
        }

        Ok(Self {
            manifest: Arc::new(manifest),
            setting_schemas,
            clip_kinds,
            component_definitions,
            component_scripts,
            shader_definitions,
            shader_scripts,
            actions,
            action_scripts,
            panels,
            menus,
            action_errors,
            script,
            dir: dir.to_path_buf(),
            engine,
        })
    }

    fn load_manifest(manifest_path: &Path) -> anyhow::Result<PluginManifest> {
        let manifest_text = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("failed to read manifest at {}", manifest_path.display()))?;
        let manifest: PluginManifest = toml::from_str(&manifest_text)
            .with_context(|| format!("failed to parse manifest at {}", manifest_path.display()))?;

        Ok(manifest)
    }

    fn load_settings(
        manifest: &PluginManifest,
        settings_path: &Path,
    ) -> anyhow::Result<Vec<PropertySchema>> {
        let schema = if settings_path.exists() {
            let text = std::fs::read_to_string(&settings_path).with_context(|| {
                format!(
                    "failed to read settings schema at {}",
                    settings_path.display()
                )
            })?;
            PropertySchema::parse_toml(&text, &manifest.id)
                .with_context(|| format!("invalid settings schema for plugin `{}`", manifest.id))?
        } else {
            Vec::new()
        };

        Ok(schema)
    }

    /// actions/ 配下の全TOMLからアクション定義を集める。登録順は
    /// ファイル名順、ファイル内は宣言順です。壊れたファイルや重複 ID は
    /// その分だけ無効化してエラー一覧に残します。
    fn load_actions(manifest: &PluginManifest, actions_dir: &Path) -> ParsedActions {
        let mut out = ParsedActions::default();
        if !actions_dir.exists() {
            return out;
        }
        let entries = match std::fs::read_dir(actions_dir) {
            Ok(entries) => entries,
            Err(error) => {
                out.errors.push(RegistryError::new(format!(
                    "failed to read actions directory {}: {error}",
                    actions_dir.display()
                )));
                return out;
            }
        };
        let mut toml_paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        toml_paths.sort();

        for path in toml_paths {
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    out.errors.push(RegistryError::new(format!(
                        "failed to read action definitions at {}: {error}",
                        path.display()
                    )));
                    continue;
                }
            };
            // script 省略時は定義ファイルと同名の .rhai を使う。
            let default_script = path
                .file_stem()
                .map(|stem| format!("actions/{}.rhai", stem.to_string_lossy()));
            let default_category = path
                .file_stem()
                .map(|stem| action::category_from_file_stem(&stem.to_string_lossy()));
            let parsed = match ActionSpec::parse_toml(
                &text,
                &manifest.id,
                default_script.as_deref(),
                default_category.as_deref(),
            ) {
                Ok(parsed) => parsed,
                Err(error) => {
                    out.errors.push(RegistryError::new(format!(
                        "invalid action definitions in `{}` for plugin `{}`: {error:#}",
                        path.display(),
                        manifest.id
                    )));
                    continue;
                }
            };
            out.errors.extend(parsed.errors);
            for action in parsed.actions {
                if out.actions.iter().any(|existing| existing.id == action.id) {
                    out.errors.push(RegistryError::with_identity(
                        action.id.full().to_string(),
                        action.label.clone(),
                        format!("duplicate action id `{}` disabled", action.id),
                    ));
                    continue;
                }
                out.actions.push(action);
            }
        }
        out
    }

    /// menus/ 配下の全TOMLからメニュー階層定義を集める。登録順は
    /// ファイル名順、ファイル内は宣言順です。壊れたファイルや不正な
    /// メニューはその分だけ無効化してエラー一覧に残します。
    fn load_menus(
        manifest: &PluginManifest,
        menus_dir: &Path,
    ) -> (Vec<MenuSpec>, Vec<RegistryError>) {
        let mut menus = Vec::new();
        let mut errors = Vec::new();
        if !menus_dir.exists() {
            return (menus, errors);
        }
        let entries = match std::fs::read_dir(menus_dir) {
            Ok(entries) => entries,
            Err(error) => {
                errors.push(RegistryError::new(format!(
                    "failed to read menus directory {}: {error}",
                    menus_dir.display()
                )));
                return (menus, errors);
            }
        };
        let mut toml_paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        toml_paths.sort();
        for path in toml_paths {
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    errors.push(RegistryError::new(format!(
                        "failed to read menu definitions at {}: {error}",
                        path.display()
                    )));
                    continue;
                }
            };
            match MenuSpec::parse_toml(&text, &manifest.id) {
                Ok(parsed) => {
                    errors.extend(parsed.errors);
                    for menu in parsed.menus {
                        if menus
                            .iter()
                            .any(|existing: &MenuSpec| existing.id == menu.id)
                        {
                            errors.push(RegistryError::with_identity(
                                menu.id.clone(),
                                menu.label.clone(),
                                format!("duplicate menu id `{}` disabled", menu.id),
                            ));
                            continue;
                        }
                        menus.push(menu);
                    }
                }
                Err(error) => errors.push(RegistryError::new(format!(
                    "invalid menu definitions in `{}` for plugin `{}`: {error:#}",
                    path.display(),
                    manifest.id
                ))),
            }
        }
        (menus, errors)
    }

    /// manifest の `[[panels]]` を解決します。不正なパネルはその
    /// パネルだけ無効化し、理由をエラー一覧へ残します。
    fn load_panels(manifest: &PluginManifest, dir: &Path) -> (Vec<PanelSpec>, Vec<RegistryError>) {
        let mut panels = Vec::new();
        let mut errors = Vec::new();
        for raw in &manifest.panels {
            let resolved = (|| -> anyhow::Result<PanelSpec> {
                let id = NamespacedID::new(&manifest.id, &raw.id)?;
                let kind = PanelKind::parse(&raw.kind)?;
                if let Some(position) = &raw.dock_position {
                    if !matches!(position.as_str(), "left" | "right" | "top" | "bottom") {
                        anyhow::bail!("unknown dock_position `{position}`");
                    }
                }
                let qml_path = dir.join(&raw.qml);
                if !qml_path.exists() {
                    anyhow::bail!("qml file not found: {}", qml_path.display());
                }
                Ok(PanelSpec {
                    id,
                    title: raw.title.clone(),
                    qml: qml_path.to_string_lossy().into_owned(),
                    kind,
                    dock_position: raw.dock_position.clone(),
                })
            })();
            match resolved {
                Ok(panel) => panels.push(panel),
                Err(error) => errors.push(RegistryError::with_identity(
                    NamespacedID::new(&manifest.id, &raw.id)
                        .map(|id| id.full().to_string())
                        .unwrap_or_else(|_| raw.id.clone()),
                    raw.title.clone(),
                    format!("panel `{}` disabled: {error:#}", raw.id),
                )),
            }
        }
        (panels, errors)
    }

    fn load_script(
        _manifest: &PluginManifest,
        plugin_path: &Path,
        script_path: &Path,
    ) -> anyhow::Result<Option<CompiledScript>> {
        if script_path.exists() {
            // エンジンは ScriptEngines のプロセス共有キャッシュから取得する。
            let compiled = CompiledScript::compile(
                plugin_path, // モジュールの解決パス (プラグインのルートディレクトリ)
                &script_path.to_path_buf(),
            )?;
            Ok(Some(compiled))
        } else {
            Ok(None)
        }
    }

    /// clips/ 配下の全TOMLからkindsを集める。
    fn load_clip_kinds(
        manifest: &PluginManifest,
        clips_dir: &Path,
    ) -> anyhow::Result<Vec<(NamespacedID, ClipKind)>> {
        if !clips_dir.exists() {
            return Ok(Vec::new());
        }

        let mut toml_paths: Vec<PathBuf> = std::fs::read_dir(clips_dir)
            .with_context(|| format!("failed to read clips directory {}", clips_dir.display()))?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();

        toml_paths.sort();

        let mut all_kinds: Vec<(NamespacedID, ClipKind)> = Vec::new();
        for path in toml_paths {
            // 1ファイルの失敗でプラグイン全体を落とさない。壊れたファイルは
            // ログに残して読み飛ばす。
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    log::error!(
                        "failed to read clip kind file at {}: {error}",
                        path.display()
                    );
                    continue;
                }
            };
            let kinds = match ClipKind::parse_toml(&text, &manifest.id) {
                Ok(kinds) => kinds,
                Err(error) => {
                    log::error!(
                        "failed parse clip kinds in `{}` for plugin `{}`: {error:#}",
                        path.display(),
                        manifest.id
                    );
                    continue;
                }
            };

            for (id, kind) in kinds {
                if all_kinds.iter().any(|(existing, _)| existing == &id) {
                    log::error!(
                        "duplicate clip kind id `{id}` across files in `{}`; keeping the first",
                        manifest.id
                    );
                    continue;
                }
                all_kinds.push((id, kind));
            }
        }

        Ok(all_kinds)
    }

    /// components/ 配下の全TOMLからコンポーネント定義とそのスクリプトを集める。
    fn load_components(
        manifest: &PluginManifest,
        components_dir: &Path,
    ) -> anyhow::Result<(
        HashMap<NamespacedID, ComponentDefinition>,
        HashMap<NamespacedID, CompiledScript>,
    )> {
        if !components_dir.exists() {
            return Ok((HashMap::new(), HashMap::new()));
        }

        let mut toml_paths: Vec<PathBuf> = std::fs::read_dir(components_dir)
            .with_context(|| {
                format!(
                    "failed to read components directory {}",
                    components_dir.display()
                )
            })?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();

        toml_paths.sort();

        let mut all_components = HashMap::new();
        let mut all_scripts = HashMap::new();
        for path in toml_paths {
            // 1ファイルの失敗でプラグイン全体を落とさない（load_clip_kinds と同じ方針）。
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    log::error!(
                        "failed to read component file at {}: {error}",
                        path.display()
                    );
                    continue;
                }
            };
            let components = match parse_component_definitions(&text, &manifest.id) {
                Ok(components) => components,
                Err(error) => {
                    log::error!(
                        "failed parse components in `{}` for plugin `{}`: {error:#}",
                        path.display(),
                        manifest.id
                    );
                    continue;
                }
            };

            for (id, def) in &components {
                if all_components.contains_key(id) {
                    log::error!(
                        "duplicate component definition id `{id}` across files in `{}`; keeping the first",
                        manifest.id
                    );
                    continue;
                }
                all_components.insert(id.clone(), def.clone());
                if let Some(script_path) = &def.script {
                    let script_path = components_dir.join(script_path);
                    if script_path.exists() {
                        match CompiledScript::compile(components_dir, &script_path) {
                            Ok(compiled) => {
                                all_scripts.insert(id.clone(), compiled);
                            }
                            Err(error) => {
                                log::error!(
                                    "failed to compile component script `{}` for plugin `{}`: {error:#}",
                                    script_path.display(),
                                    manifest.id
                                );
                            }
                        }
                    }
                }
            }
        }

        Ok((all_components, all_scripts))
    }

    /// shaders/ 配下の全TOMLからシェーダ定義を集め、WGSLをコンパイルする。
    ///
    /// 定義が `script` を宣言している場合は変換スクリプトもコンパイルして
    /// 返します（コンポーネントのスクリプトと同じ方式）。`[[requires]]` を
    /// 宣言している場合は依存先コンポーネントの検証とスクリプトの合流まで
    /// 行い、検証に失敗したシェーダは登録しません。
    fn load_shaders(
        manifest: &PluginManifest,
        shaders_dir: &Path,
        component_definitions: &HashMap<NamespacedID, ComponentDefinition>,
        component_scripts: &HashMap<NamespacedID, CompiledScript>,
    ) -> anyhow::Result<(
        HashMap<NamespacedID, Arc<ShaderDefinition>>,
        HashMap<NamespacedID, CompiledScript>,
    )> {
        if !shaders_dir.exists() {
            return Ok((HashMap::new(), HashMap::new()));
        }

        // import 解決用に、配下の全 WGSL を package:: モジュールとして登録する。
        // 定義 TOML の無いファイルは import 専用のヘルパモジュールとして扱う。
        let mut module_files: Vec<PathBuf> = walkdir::WalkDir::new(shaders_dir)
            .into_iter()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| entry.path().to_path_buf())
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext == "wgsl" || ext == "wesl")
            })
            .collect();
        module_files.sort();

        let mut package_modules: Vec<(String, String)> = Vec::new();
        for path in &module_files {
            // モジュール1つの失敗は、そのモジュールを import するシェーダ側の
            // コンパイルエラーとして表面化する。ここでは読み飛ばす。
            let loaded = (|| -> anyhow::Result<(String, String)> {
                let relative = path.strip_prefix(shaders_dir).with_context(|| {
                    format!("failed to resolve shader module path {}", path.display())
                })?;
                let module_path = module_path_for(relative)
                    .with_context(|| format!("invalid shader module path {}", path.display()))?;
                let source = std::fs::read_to_string(path).with_context(|| {
                    format!("failed to read shader source at {}", path.display())
                })?;
                Ok((module_path, source))
            })();
            match loaded {
                Ok(module) => package_modules.push(module),
                Err(error) => {
                    log::error!("skipping shader module {}: {error:#}", path.display());
                }
            }
        }

        let mut toml_paths: Vec<PathBuf> = std::fs::read_dir(shaders_dir)
            .with_context(|| format!("failed to read shaders directory {}", shaders_dir.display()))?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        toml_paths.sort();

        let mut all_shaders = HashMap::new();
        let mut all_scripts = HashMap::new();
        for path in toml_paths {
            // 1ファイルの失敗でプラグイン全体を落とさない（load_clip_kinds と同じ方針）。
            let loaded = (|| -> anyhow::Result<ShaderDefinition> {
                let text = std::fs::read_to_string(&path)
                    .with_context(|| format!("failed to read shader file at {}", path.display()))?;
                let mut def = parse_shader_definition(&text, &manifest.id).with_context(|| {
                    format!(
                        "failed parse shader in `{}` for plugin `{}`",
                        path.display(),
                        manifest.id
                    )
                })?;

                let main_module = module_path_for(Path::new(&def.source)).with_context(|| {
                    format!(
                        "invalid shader source path `{}` for plugin `{}`",
                        def.source, manifest.id
                    )
                })?;
                def.compiled_wgsl = compile_and_validate(&main_module, &package_modules)
                    .with_context(|| {
                        format!(
                            "failed to compile shader `{}` for plugin `{}`",
                            def.id, manifest.id
                        )
                    })?;
                Ok(def)
            })();
            let def = match loaded {
                Ok(def) => def,
                Err(error) => {
                    log::error!("skipping shader file {}: {error:#}", path.display());
                    continue;
                }
            };

            let id = def.id.clone();
            if all_shaders.contains_key(&id) {
                log::error!(
                    "duplicate shader definition id `{id}` across files in `{}`; keeping the first",
                    manifest.id
                );
                continue;
            }
            // 変換スクリプトは shaders/ を解決ルートとしてコンパイルする
            // （コンポーネントが components/ をルートにするのと同じ方式）。
            let mut register = true;
            if let Some(script_rel) = &def.script {
                let script_path = shaders_dir.join(script_rel);
                if script_path.exists() {
                    match CompiledScript::compile(shaders_dir, &script_path) {
                        Ok(compiled) => {
                            // [[requires]] の依存先コンポーネントのスクリプトを合流させ、
                            // 変換スクリプトから依存先の関数を呼べるようにする。
                            // 依存の検証（同一プラグイン・実在・関数衝突）に失敗した
                            // シェーダは登録しない（見える失敗）。
                            match Self::merge_shader_dependencies(
                                manifest,
                                &def,
                                compiled,
                                component_definitions,
                                component_scripts,
                            ) {
                                Ok(merged) => {
                                    all_scripts.insert(id.clone(), merged);
                                }
                                Err(error) => {
                                    log::error!(
                                        "skipping shader `{}` in plugin `{}`: {error:#}",
                                        id.full(),
                                        manifest.id
                                    );
                                    register = false;
                                }
                            }
                        }
                        Err(error) => {
                            log::error!(
                                "failed to compile shader script `{}` for plugin `{}`: {error:#}",
                                script_path.display(),
                                manifest.id
                            );
                        }
                    }
                } else {
                    log::error!(
                        "shader script `{}` declared by `{}` not found in `{}`",
                        script_rel,
                        id.full(),
                        manifest.id
                    );
                }
            } else if !def.requires.is_empty() {
                // [[requires]] は変換スクリプトがあって初めて意味を持つ。
                log::warn!(
                    "shader `{}` declares [[requires]] but no conversion script; dependencies are ignored",
                    id.full()
                );
            }
            if register {
                all_shaders.insert(id.clone(), Arc::new(def));
            }
        }

        Ok((all_shaders, all_scripts))
    }

    /// シェーダの `[[requires]]` を検証し、依存先コンポーネントのスクリプトを
    /// 変換スクリプトへ合流させます。
    ///
    /// 依存先はシェーダと同じプラグインのコンポーネントに限ります。他プラグインの
    /// コンポーネントへの依存や、存在しないコンポーネントへの依存はエラーに
    /// します（AST 合流がプラグインのサンドボックスを壊さないための制限）。
    /// スクリプトを持たないコンポーネントへの依存はプロパティ読みだけに
    /// なるため、合流する対象はありません。
    fn merge_shader_dependencies(
        manifest: &PluginManifest,
        def: &ShaderDefinition,
        script: CompiledScript,
        component_definitions: &HashMap<NamespacedID, ComponentDefinition>,
        component_scripts: &HashMap<NamespacedID, CompiledScript>,
    ) -> anyhow::Result<CompiledScript> {
        let mut merged = script;
        for req in &def.requires {
            if req.component.plugin_id() != manifest.id {
                anyhow::bail!(
                    "shader `{}` requires component `{}` of another plugin; only same-plugin dependencies are supported",
                    def.id.full(),
                    req.component.full()
                );
            }
            if !component_definitions.contains_key(&req.component) {
                anyhow::bail!(
                    "shader `{}` requires unknown component `{}`",
                    def.id.full(),
                    req.component.full()
                );
            }
            if let Some(component_script) = component_scripts.get(&req.component) {
                merged = merged.merged_with(component_script).with_context(|| {
                    format!(
                        "failed to merge script of component `{}` into shader `{}`",
                        req.component.full(),
                        def.id.full()
                    )
                })?;
            }
        }
        Ok(merged)
    }
}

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
        wasm::shared_pool().cancel_plugin(plugin_id);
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

#[cfg(test)]
#[path = "../../tests/unit/plugin/archive_tests.rs"]
mod archive_tests;

#[cfg(test)]
#[path = "../../tests/unit/plugin/shader_loading_tests.rs"]
mod shader_loading_tests;

#[cfg(test)]
#[path = "../../tests/unit/plugin/manifest_tests.rs"]
mod manifest_tests;
