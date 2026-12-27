//! 読み込まれたプラグインの実体と、単体ディレクトリからの読み込みです。

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context;

use super::{
    NamespacedID, PluginManifest, PluginPermission,
    action::{
        ActionSpec, ActionType, MenuSpec, PanelKind, PanelSpec, ParsedActions, RegistryError,
    },
    clip::component::{ComponentDefinition, RuntimeDefinition, parse_component_definitions},
    property::PropertySchema,
    script::CompiledScript,
    shader::{
        ShaderDefinition, ShaderKind, compile_and_validate, module_path_for,
        parse_shader_definition,
    },
};
use crate::project::clip::ClipKind;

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
    pub(crate) fn load(dir: &Path) -> anyhow::Result<Self> {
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

        let mut engine = super::script::new_script_engine();
        if manifest.has_permission(PluginPermission::Render) {
            super::script::render::register_render_api(&mut engine, &manifest);
        }
        super::script::file_drop::register_file_drop_api(&mut engine);
        if manifest.has_permission(PluginPermission::Wasm) {
            super::wasm::register_wasm_api(&mut engine, &manifest, dir);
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
                .map(|stem| super::action::category_from_file_stem(&stem.to_string_lossy()));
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
