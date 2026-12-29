use super::*;
use std::{collections::BTreeMap, env, fs};

use crate::plugin::{CompiledScript, PluginLoader};

fn root_containers() -> Vec<ContainerSpec> {
    ContainerSpec::parse_toml(
        "[[containers]]\nid = \"timeline_toolbar\"\nlabel = \"Toolbar\"\n\
         [[containers]]\nid = \"timeline_context\"\nlabel = \"Context\"\n\
         [[containers]]\nid = \"assets_context\"\nlabel = \"Assets\"\n\
         [[containers]]\nid = \"assets_nav\"\nlabel = \"Nav\"\n",
        "std",
    )
    .unwrap()
    .containers
}

#[test]
fn parse_action_with_placements_and_default_key() {
    let text = r#"
[[actions]]
id = "play"
label = "Play"
entry = "play"
script = "actions/play.rhai"
placements = ["timeline_toolbar", "timeline_context"]
default_key = "ctrl+space"
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(parsed.actions.len(), 1);
    assert_eq!(parsed.actions[0].id.full(), "std:play");
    assert_eq!(parsed.actions[0].entry, "play");
    assert_eq!(
        parsed.actions[0].script.as_deref(),
        Some("actions/play.rhai")
    );
    assert_eq!(
        parsed.actions[0]
            .placements
            .iter()
            .map(|rule| rule.container.as_str())
            .collect::<Vec<_>>(),
        vec!["timeline_toolbar", "timeline_context"]
    );
    assert_eq!(parsed.actions[0].default_key.as_deref(), Some("Ctrl+Space"));
}

#[test]
fn invalid_actions_are_disabled_individually() {
    let text = r#"
[[actions]]
id = "ok"
label = "OK"
script = "actions/ok.rhai"
placements = ["timeline_toolbar"]

[[actions]]
id = "no_placements"
label = "No placements"
script = "actions/x.rhai"

[[actions]]
id = "bad_placement"
label = "Bad placement"
script = "actions/x.rhai"
placements = ["Nowhere!"]

[[actions]]
id = "key_only"
label = "Key only"
script = "actions/x.rhai"
placements = []
default_key = "Ctrl+K"

[[actions]]
id = "no_script"
label = "No script"
placements = ["timeline_toolbar"]

[[actions]]
id = "Bad Id!"
label = "Bad id"
script = "actions/x.rhai"
placements = ["timeline_toolbar"]
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    assert_eq!(parsed.actions.len(), 2);
    assert_eq!(parsed.actions[0].id.full(), "std:ok");
    // 空 placements はキー割り当て専用として有効。
    assert_eq!(parsed.actions[1].id.full(), "std:key_only");
    assert!(parsed.actions[1].placements.is_empty());
    assert_eq!(parsed.errors.len(), 4, "{:?}", parsed.errors);
    // 無効化されても元の id / label が残る。id 自体が不正な場合は
    // 書かれた文字列そのままを保持する。
    let identities: Vec<(&str, &str)> = parsed
        .errors
        .iter()
        .map(|error| (error.id.as_str(), error.label.as_str()))
        .collect();
    assert_eq!(
        identities,
        vec![
            ("std:no_placements", "No placements"),
            ("std:bad_placement", "Bad placement"),
            ("std:no_script", "No script"),
            ("Bad Id!", "Bad id"),
        ]
    );
}

#[test]
fn parse_open_panel_action() {
    let text = r#"
[[actions]]
id = "show_panel"
label = "Show panel"
action_type = "open_panel"
panel = "about"
placements = ["timeline_toolbar"]
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(parsed.actions[0].action_type, ActionType::OpenPanel);
    assert_eq!(
        parsed.actions[0].panel.as_ref().map(|id| id.full()),
        Some("std:about")
    );
}

fn registry_with_split_and_undo() -> ActionRegistry {
    let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/split.rhai"
placements = ["timeline_context"]
default_key = "S"

[[actions]]
id = "undo"
label = "Undo"
script = "actions/undo.rhai"
placements = ["timeline_toolbar"]
default_key = "Ctrl+Z"
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    ActionRegistry::from_plugin_actions_and_containers(
        parsed.actions,
        Vec::new(),
        root_containers(),
        Vec::new(),
    )
}

#[test]
fn keybindings_resolve_defaults_overrides_and_unbind() {
    let registry = registry_with_split_and_undo();
    let by_key = registry.resolve_keybindings(&BTreeMap::new()).unwrap();
    assert_eq!(by_key["S"].full(), "std:split");
    assert_eq!(by_key["Ctrl+Z"].full(), "std:undo");

    let mut overrides = BTreeMap::new();
    overrides.insert("std:split".to_string(), "b".to_string());
    overrides.insert("std:undo".to_string(), "".to_string());
    let by_key = registry.resolve_keybindings(&overrides).unwrap();
    assert_eq!(by_key["B"].full(), "std:split");
    assert!(!by_key.contains_key("Ctrl+Z"));
}

#[test]
fn keybinding_conflict_and_unknown_action_are_errors() {
    let registry = registry_with_split_and_undo();
    let mut overrides = BTreeMap::new();
    overrides.insert("std:undo".to_string(), "s".to_string());
    assert!(registry.resolve_keybindings(&overrides).is_err());

    let mut overrides = BTreeMap::new();
    overrides.insert("std:missing".to_string(), "x".to_string());
    assert!(registry.resolve_keybindings(&overrides).is_err());

    let mut overrides = BTreeMap::new();
    overrides.insert("std:undo".to_string(), "Ctrl+NoSuchKey".to_string());
    assert!(registry.resolve_keybindings(&overrides).is_err());
}

#[test]
fn layout_rejects_unknown_and_undeclared_container() {
    let text = r#"
[[actions]]
id = "a"
label = "A"
script = "actions/a.rhai"
placements = ["timeline_toolbar"]
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    let mut store = ActionStore::from_plugin_actions_and_containers(
        parsed.actions,
        Vec::new(),
        root_containers(),
        Vec::new(),
    );
    // 未設定は None（weight → 登録順）
    assert!(store.get_layout("timeline_toolbar").is_none());
    assert!(
        store
            .set_layout("timeline_context", vec!["std:a".to_string()])
            .is_err()
    );
    assert!(
        store
            .set_layout("timeline_toolbar", vec!["std:missing".to_string()])
            .is_err()
    );
    assert!(
        store
            .set_layout(
                "timeline_toolbar",
                vec!["container:timeline_context".to_string()]
            )
            .is_err()
    );
    store.set_layout("timeline_toolbar", Vec::new()).unwrap();
    assert_eq!(store.get_layout("timeline_toolbar"), Some(&[][..]));
    // ルートの layout には子コンテナを置ける
    store
        .set_layout(
            "",
            vec![
                "container:timeline_context".to_string(),
                "container:timeline_toolbar".to_string(),
            ],
        )
        .unwrap();
}

#[test]
fn action_script_loading_via_loader() {
    let dir = env::temp_dir().join("esotereel_action_script_test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("actions")).unwrap();
    fs::write(
        dir.join("manifest.toml"),
        "id = \"action-test\"\nname = \"Action Script Test\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    // グループ方式: 定義 actions/group.toml と同名の group.rhai。
    // script / entry 省略時は同名スクリプトとローカル ID 同名関数に解決される。
    fs::write(
        dir.join("actions").join("group.rhai"),
        "fn play(ctx) { return (); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("actions").join("group.toml"),
        "[[actions]]\nid = \"play\"\nlabel = \"Play\"\nplacements = [\"timeline_toolbar\"]\n\n[[actions]]\nid = \"missing_entry\"\nlabel = \"Missing\"\nplacements = [\"timeline_toolbar\"]\n",
    )
    .unwrap();

    let mut loader = PluginLoader::new();
    loader.load_additional_plugin(&dir).unwrap();
    let id = NamespacedID::new("action-test", "play").unwrap();
    let script: &CompiledScript = loader.get_action_script(&id).unwrap();
    let engine = rhai::Engine::new();
    let result: Result<(), _> = script.call::<()>(&engine, "play", ((),));
    assert!(
        result.is_ok(),
        "action script should be callable: {result:?}"
    );
    assert_eq!(loader.get_actions().len(), 1);
    // entry 関数が無いアクションだけ無効化され、理由が残る。
    assert_eq!(
        loader.action_errors().len(),
        1,
        "{:?}",
        loader.action_errors()
    );
    assert!(loader.action_errors()[0].message.contains("missing_entry"));
    // 無効化されても元の id / label が残り、診断で特定できる。
    assert_eq!(loader.action_errors()[0].id, "action-test:missing_entry");
    assert_eq!(loader.action_errors()[0].label, "Missing");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn std_actions_load_and_clip_split_script_enqueues_split() {
    use std::{
        collections::HashMap,
        path::PathBuf,
        sync::{Arc, RwLock},
    };

    use crate::{
        plugin::{
            NamespacedID,
            script::action::{ActionInvocation, PluginActionContext},
        },
        project::{Project, command::CommandRequest, size::Resolution},
        requests::Request,
    };

    let plugin_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plugins/std");
    let mut loader = PluginLoader::new();
    loader.load_additional_plugin(&plugin_dir).unwrap();
    assert!(
        loader.action_errors().is_empty(),
        "{:?}",
        loader.action_errors()
    );
    let ids: Vec<String> = loader
        .collect_all_actions()
        .iter()
        .map(|action| action.id.full().to_owned())
        .collect();
    for expected in [
        "std:undo",
        "std:redo",
        "std:add_layer",
        "std:add_folder",
        "std:add_clip",
        "std:clip_split",
        "std:zoom_in",
        "std:zoom_out",
        "std:toggle_playback",
    ] {
        assert!(
            ids.iter().any(|id| id == expected),
            "missing {expected}: {ids:?}"
        );
    }
    assert_eq!(loader.collect_all_panels().len(), 0);

    // 分割スクリプトを実プロジェクト文脈で実行し、分割コマンドが積まれること。
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = project
        .insert_layer_in_timeline(timeline_id, None, None, "Layer".to_owned())
        .unwrap();
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            0,
            60,
            NamespacedID::parse("std:video").unwrap(),
            HashMap::new(),
        )
        .unwrap();
    let context = PluginActionContext::new(
        Arc::new(RwLock::new(Some(project))),
        timeline_id,
        "std".to_owned(),
        false,
        false,
    )
    .with_invocation(ActionInvocation {
        timeline_id,
        tick: Some(25),
        clip_ids: vec![clip_id],
        ..ActionInvocation::default()
    });
    let script = loader
        .get_action_script(&NamespacedID::parse("std:clip_split").unwrap())
        .unwrap()
        .clone();
    let manifest = loader.plugin_manifest("std").unwrap().clone();
    let mut engine = crate::plugin::script::new_script_engine();
    crate::plugin::script::api::register_fn_for(&mut engine, &plugin_dir, &manifest);
    let arg = context.action_arg();
    script
        .call::<crate::plugin::script::Dynamic>(&engine, "clip_split", (context.clone(), arg))
        .unwrap();
    match context.take_packets().as_slice() {
        [Request::Command { commands }] => {
            let clips = match &commands[0].1 {
                CommandRequest::ClipsSplit { clips } => clips,
                other => panic!("unexpected command: {other:?}"),
            };
            assert_eq!(clips.len(), 1);
            assert_eq!(clips[0].clip_id, clip_id);
            assert_eq!(clips[0].split_position, 25);
        }
        other => panic!("unexpected packets: {other:?}"),
    }
}

#[test]
fn placement_condition_filters_by_target_tags() {
    let text = r##"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
placements = ["timeline_toolbar", { where = "timeline_context", when = "#clip" }]

[[actions]]
id = "add"
label = "Add"
script = "actions/group.rhai"
placements = [{ where = "timeline_context", when = "#layer OR #clip" }]

[[actions]]
id = "bad_tag"
label = "Bad"
script = "actions/group.rhai"
placements = [{ where = "timeline_context", when = "#clpi" }]
"##;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    // タグ語彙は開いているため、未知タグでも無効化されない
    // （GUI がそのタグを渡さない限り表示されないだけ）。
    assert_eq!(parsed.actions.len(), 3, "{:?}", parsed.errors);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);

    let split = &parsed.actions[0];
    let clip: HashSet<PlacementTag> = ["clip".to_string()].into_iter().collect();
    let layer: HashSet<PlacementTag> = ["layer".to_string()].into_iter().collect();
    assert!(split.visible_in("timeline_context", &clip));
    assert!(!split.visible_in("timeline_context", &layer));
    // 無条件の placement はタグによらず表示される。
    assert!(split.visible_in("timeline_toolbar", &HashSet::new()));

    let add = &parsed.actions[1];
    assert!(add.visible_in("timeline_context", &clip));
    assert!(add.visible_in("timeline_context", &layer));
    assert!(!add.visible_in(
        "timeline_context",
        &["empty".to_string()].into_iter().collect()
    ));

    // GUI が渡せば未知だったタグでも一致する。
    let bad_tag = &parsed.actions[2];
    assert!(!bad_tag.visible_in("timeline_context", &clip));
    assert!(bad_tag.visible_in(
        "timeline_context",
        &["clpi".to_string()].into_iter().collect()
    ));
}

#[test]
fn action_args_declaration_and_arg_map() {
    use std::sync::{Arc, RwLock};

    use crate::plugin::script::action::{ActionInvocation, PluginActionContext};

    let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
args = ["clip", "time"]
placements = ["timeline_context"]

[[actions]]
id = "bad"
label = "Bad"
script = "actions/group.rhai"
args = ["selection"]
placements = ["timeline_context"]
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    // 未知の引数名は読み込みエラーにしない（語彙は出す側の申告で、
    // 診断で「出す側に無い」と表示する）。
    assert_eq!(parsed.actions.len(), 2, "{:?}", parsed.errors);
    assert_eq!(parsed.actions[0].args, vec!["clip", "time"]);
    assert_eq!(parsed.actions[1].args, vec!["selection"]);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);

    // arg はプロパティ形式で読め、渡されなかったものは unit。
    // キーバインド経由では全引数が unit になる。
    let make_context = |trigger: &str| {
        PluginActionContext::new(
            Arc::new(RwLock::new(None)),
            0,
            "std".to_owned(),
            false,
            false,
        )
        .with_invocation(ActionInvocation {
            tick: Some(25),
            clip_ids: vec![7],
            trigger: trigger.to_string(),
            ..ActionInvocation::default()
        })
    };
    let arg = make_context("context_menu").action_arg();
    let map = arg.as_map_ref().unwrap();
    assert_eq!(map["clip"].as_int().unwrap(), 7);
    assert_eq!(map["time"].as_int().unwrap(), 25);
    assert!(map["asset"].is_unit());
    let arg = make_context("keybinding").action_arg();
    let map = arg.as_map_ref().unwrap();
    assert!(map["clip"].is_unit());
    assert!(map["time"].is_unit());
}

#[test]
fn action_category_explicit_and_default() {
    assert_eq!(category_from_file_stem("10-timeline"), "Timeline");
    assert_eq!(category_from_file_stem("30-assets"), "Assets");
    assert_eq!(category_from_file_stem("my-group_file"), "My Group File");
    assert_eq!(category_from_file_stem("10"), "General");

    let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
category = "Timeline / Clip"
placements = ["timeline_context"]

[[actions]]
id = "undo"
label = "Undo"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]

[[actions]]
id = "bad"
label = "Bad"
script = "actions/group.rhai"
category = "Timeline//Clip"
placements = ["timeline_toolbar"]
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, Some("Timeline")).unwrap();
    assert_eq!(parsed.actions.len(), 2, "{:?}", parsed.errors);
    // 明示指定が優先され、セグメントは trim される。
    assert_eq!(parsed.actions[0].category, "Timeline/Clip");
    // 省略時は定義ファイル由来の既定値。
    assert_eq!(parsed.actions[1].category, "Timeline");
    assert_eq!(parsed.errors.len(), 1, "{:?}", parsed.errors);
}

#[test]
fn container_hierarchy_rules_and_unknown_container_disables_action() {
    // トップレベルもサブメニューも同じノードで、std とプラグインの
    // 定義に区別はない。並びは weight の大きい順、同値は定義順。
    let std_containers = ContainerSpec::parse_toml(
        "[[containers]]\nid = \"file\"\nlabel = \"File\"\nweight = 500\n[[containers]]\nid = \"file/export\"\nlabel = \"Export\"\n",
        "std",
    )
    .unwrap();
    assert_eq!(
        std_containers.containers.len(),
        2,
        "{:?}",
        std_containers.errors
    );

    let plugin_containers = ContainerSpec::parse_toml(
        "[[containers]]\nid = \"tools\"\nlabel = \"Tools\"\nweight = 600\n\
         [[containers]]\nid = \"file/other\"\nlabel = \"Other\"\nweight = 10\n\
         [[containers]]\nid = \"file\"\nlabel = \"Duplicate File\"\n",
        "my-plugin",
    )
    .unwrap();
    assert_eq!(
        plugin_containers.containers.len(),
        3,
        "{:?}",
        plugin_containers.errors
    );
    assert!(
        plugin_containers.errors.is_empty(),
        "{:?}",
        plugin_containers.errors
    );

    // 存在しないメニューを指すアクションは無効化される。
    let text = r#"
[[actions]]
id = "export"
label = "Export"
script = "actions/group.rhai"
placements = [{ where = "file/export", group = "io", weight = 10 }]

[[actions]]
id = "lost"
label = "Lost"
script = "actions/group.rhai"
placements = [{ where = "file/nope" }]

[[actions]]
id = "no_menu_id"
label = "No Menu"
script = "actions/group.rhai"
placements = [{ where = "menu" }]
"#;
    let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
    assert_eq!(parsed.actions.len(), 3, "{:?}", parsed.errors);
    let mut all_containers = std_containers.containers;
    all_containers.extend(plugin_containers.containers);
    let registry = ActionRegistry::from_plugin_actions_and_containers(
        parsed.actions,
        Vec::new(),
        all_containers,
        Vec::new(),
    );
    assert_eq!(registry.actions().len(), 1, "{:?}", registry.errors);
    // プラグインのトップレベルが weight 順で先頭に来て、std の
    // file と衝突した後発定義だけが無効化される。
    let top_level: Vec<&str> = registry
        .containers()
        .iter()
        .filter(|c| c.parent_id().is_none())
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(top_level, ["tools", "file"]);
    let file_children: Vec<&str> = registry
        .containers()
        .iter()
        .filter(|c| c.parent_id() == Some("file"))
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(file_children, ["file/other", "file/export"]);
    // 未知メニューで無効化されたアクションと衝突したメニューは
    // id / label が残る。
    assert_eq!(registry.errors.len(), 3, "{:?}", registry.errors);
    assert!(
        registry
            .errors
            .iter()
            .any(|error| error.id == "file" && error.label == "Duplicate File")
    );
    assert!(
        registry
            .errors
            .iter()
            .any(|error| error.id == "std:lost" && error.label == "Lost")
    );
    assert_eq!(registry.actions()[0].id.local_id(), "export");
    assert_eq!(
        registry.actions()[0].placements[0].container.as_str(),
        "file/export"
    );
    assert_eq!(
        registry.actions()[0].placements[0].group.as_deref(),
        Some("io")
    );
    assert!(registry.has_container("file/export"));
    assert_eq!(registry.actions()[0].placements[0].weight, 10);
}
