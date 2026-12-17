use std::collections::HashMap;

use super::*;
use esotereel_lib::project::Resolution;
use crate::project::history::{HistoryStack, redo_command, undo_command};
use esotereel_lib::plugin::{
    NamespacedID, PluginLoader,
    property::{PropertyKey, PropertyPath, value::FieldValue},
};

#[test]
fn move_history_keeps_duration_on_undo_redo() {
    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let kind_id = NamespacedID::new("test", "clip").unwrap();
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            10,
            30,
            kind_id.clone(),
            HashMap::new(),
        )
        .unwrap();

    let mut history = HistoryStack::default();
    let command = CommandHistory::ClipsMove {
        clips: vec![ClipMoveHistoryCtx {
            clip_id,
            old_position: 10,
            old_duration: 30,
            old_layer_id: layer_id,
            new_position: 200,
            new_duration: 80,
            new_layer_id: layer_id,
        }],
    };

    let mut applied = command.clone();
    execute_command(&mut project, timeline_id, &mut applied, &loader).unwrap();
    history.push(command.clone());

    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.position, 200);
    assert_eq!(clip.duration, 80);

    undo_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.position, 10);
    assert_eq!(clip.duration, 30);

    redo_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.position, 200);
    assert_eq!(clip.duration, 80);
}

#[test]
fn nested_folder_move_history_survives_undo_redo() {
    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));

    let root_folder = project
        .insert_folder_in_timeline(timeline_id, None, None, "root".to_string())
        .unwrap();
    let nested_folder = project
        .insert_folder_in_timeline(timeline_id, Some(root_folder), None, "nested".to_string())
        .unwrap();

    let base_layer = project
        .insert_layer_in_timeline(timeline_id, None, None, "base".to_string())
        .unwrap();
    let nested_layer = project
        .insert_layer_in_timeline(timeline_id, Some(nested_folder), None, "deep".to_string())
        .unwrap();

    let kind_id = NamespacedID::new("test", "clip").unwrap();
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            base_layer,
            10,
            30,
            kind_id.clone(),
            HashMap::new(),
        )
        .unwrap();

    let mut history = HistoryStack::default();
    let command = CommandHistory::ClipsMove {
        clips: vec![ClipMoveHistoryCtx {
            clip_id,
            old_position: 10,
            old_duration: 30,
            old_layer_id: base_layer,
            new_position: 90,
            new_duration: 60,
            new_layer_id: nested_layer,
        }],
    };

    history.push(command.clone());
    let mut applied = command.clone();
    execute_command(&mut project, timeline_id, &mut applied, &loader).unwrap();

    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.position, 90);
    assert_eq!(clip.duration, 60);
    assert!(
        project
            .timeline_ref(timeline_id)
            .unwrap()
            .get_layer(nested_layer)
            .unwrap()
            .clips
            .values()
            .any(|&id| id == clip_id)
    );

    undo_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.position, 10);
    assert_eq!(clip.duration, 30);
    assert!(
        project
            .timeline_ref(timeline_id)
            .unwrap()
            .get_layer(base_layer)
            .unwrap()
            .clips
            .values()
            .any(|&id| id == clip_id)
    );

    redo_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.position, 90);
    assert_eq!(clip.duration, 60);
    assert!(
        project
            .timeline_ref(timeline_id)
            .unwrap()
            .get_layer(nested_layer)
            .unwrap()
            .clips
            .values()
            .any(|&id| id == clip_id)
    );
}

#[test]
fn add_then_move_undo_redo_maintains_move_target() {
    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let kind_id = NamespacedID::new("test", "clip").unwrap();

    let add_command = CommandHistory::AddClip {
        clip_id: None,
        layer_id,
        position: 10,
        duration: 30,
        kind_id: kind_id.clone(),
        properties: HashMap::new(),
        drop_source_path: None,
    };

    let mut add_history = add_command.clone();
    execute_command(&mut project, timeline_id, &mut add_history, &loader).unwrap();
    let clip_id = match &add_history {
        CommandHistory::AddClip { clip_id, .. } => clip_id.expect("clip id must exist"),
        _ => panic!("unexpected command"),
    };

    let move_command = CommandHistory::ClipsMove {
        clips: vec![ClipMoveHistoryCtx {
            clip_id,
            old_position: 10,
            old_duration: 30,
            old_layer_id: layer_id,
            new_position: 200,
            new_duration: 80,
            new_layer_id: layer_id,
        }],
    };

    let mut move_history = move_command.clone();
    execute_command(&mut project, timeline_id, &mut move_history, &loader).unwrap();

    let mut history = HistoryStack::default();
    history.push(add_history);
    history.push(move_command.clone());

    undo_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    undo_command(&mut project, timeline_id, &mut history, &loader).unwrap();

    redo_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    redo_command(&mut project, timeline_id, &mut history, &loader).unwrap();

    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.position, 200);
    assert_eq!(clip.duration, 80);
}
#[test]
fn nested_property_edits_preserve_siblings_and_undo_redo() {
    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let root = PropertyKey::from_namespaced(NamespacedID::new("test", "text").unwrap());
    let properties = HashMap::from([(
        root.clone(),
        ClipBindingValue::Static(FieldValue::Map(std::collections::BTreeMap::from([
            ("content".into(), FieldValue::String("Old".into())),
            ("font_size".into(), FieldValue::Float(24.0)),
        ]))),
    )]);
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            0,
            60,
            NamespacedID::new("test", "clip").unwrap(),
            properties,
        )
        .unwrap();
    let path = PropertyPath::parse("test:text/content").unwrap();
    let request = CommandRequest::SetClipPropertyValue {
        clip_id,
        key: path.clone(),
        value: ClipBindingValue::Static(FieldValue::String("New".into())),
    };
    let wire = esotereel_lib::requests::Request::Command {
        commands: std::collections::VecDeque::from([(timeline_id, request)]),
    };
    let bytes = rkyv::to_bytes::<_, 1024>(&wire).unwrap();
    let decoded = rkyv::from_bytes::<esotereel_lib::requests::Request>(&bytes).unwrap();
    let esotereel_lib::requests::Request::Command { mut commands } = decoded else {
        panic!("command")
    };
    let (_, request) = commands.pop_front().unwrap();
    let mut history = command_to_history(&mut project, timeline_id, request).unwrap();
    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    // A second editor changes a sibling after the first history entry was captured.
    project
        .timeline_mut(timeline_id)
        .unwrap()
        .get_clip_mut(clip_id)
        .unwrap()
        .set_property_path(
            &PropertyPath::parse("test:text/font_size").unwrap(),
            ClipBindingValue::Static(FieldValue::Float(36.0)),
        )
        .unwrap();
    execute_command_undo(&mut project, timeline_id, history.clone(), &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(
        clip.get_property_path(&path),
        Some(&FieldValue::String("Old".into()))
    );
    assert_eq!(
        clip.get_property_path(&PropertyPath::parse("test:text/font_size").unwrap()),
        Some(&FieldValue::Float(36.0))
    );
    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(
        clip.get_property_path(&path),
        Some(&FieldValue::String("New".into()))
    );
    assert_eq!(
        clip.get_property_path(&PropertyPath::parse("test:text/font_size").unwrap()),
        Some(&FieldValue::Float(36.0))
    );
    assert!(PropertyPath::parse("test:text//content").is_err());
}

#[test]
fn clip_add_rewrites_media_source_to_asset_ref() {
    use std::collections::BTreeMap;

    use esotereel_lib::plugin::property::value::FieldValue;

    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let kind_id = NamespacedID::new("std", "video").unwrap();

    let source_path = PropertyPath::parse("std:media#media/source").unwrap();
    let media_map = BTreeMap::from([(
        "source".to_string(),
        FieldValue::String("/tmp/movie.mp4".to_string()),
    )]);
    let properties = HashMap::from([(
        source_path.root().clone(),
        ClipBindingValue::Static(FieldValue::Map(media_map)),
    )]);
    let clip_id = clip_add_core(
        &mut project,
        timeline_id,
        layer_id,
        0,
        50,
        kind_id,
        properties,
        Some(&source_path),
        None,
    )
    .unwrap();

    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    let FieldValue::AssetRef(asset_ref) = clip.get_property_path(&source_path).unwrap() else {
        panic!("media source must be an asset reference value");
    };
    // 生パスではなく、レジストリで実パスへ解決できる参照になっていること。
    assert_eq!(
        project.assets().resolve(*asset_ref).unwrap(),
        std::path::Path::new("/tmp/movie.mp4")
    );
}

#[test]
fn shader_stack_property_edit_roundtrips_and_undo_restores_unset() {
    use esotereel_lib::project::clip::ShaderStackEntry;

    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            0,
            60,
            NamespacedID::new("test", "clip").unwrap(),
            HashMap::new(),
        )
        .unwrap();
    project
        .timeline_mut(timeline_id)
        .unwrap()
        .get_clip_mut(clip_id)
        .unwrap()
        .set_shader_stack(vec![ShaderStackEntry {
            shader_id: NamespacedID::new("std", "wave_compute").unwrap(),
            properties: HashMap::new(),
        }]);

    let request = CommandRequest::SetShaderStackPropertyValue {
        clip_id,
        stack_index: 0,
        key: "amplitude".to_string(),
        value: FieldValue::Float(25.0),
    };
    // 新しいコマンドバリアントがワイヤ形式を往復できること。
    let wire = esotereel_lib::requests::Request::Command {
        commands: std::collections::VecDeque::from([(timeline_id, request)]),
    };
    let bytes = rkyv::to_bytes::<_, 1024>(&wire).unwrap();
    let decoded = rkyv::from_bytes::<esotereel_lib::requests::Request>(&bytes).unwrap();
    let esotereel_lib::requests::Request::Command { mut commands } = decoded else {
        panic!("command")
    };
    let (_, request) = commands.pop_front().unwrap();

    let mut history = command_to_history(&mut project, timeline_id, request).unwrap();
    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(
        clip.shader_stack()[0].properties.get("amplitude"),
        Some(&FieldValue::Float(25.0))
    );

    // 未設定だったキーへの編集の undo は、値を消してデフォルトへ戻す。
    execute_command_undo(&mut project, timeline_id, history.clone(), &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert!(!clip.shader_stack()[0].properties.contains_key("amplitude"));

    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(
        clip.shader_stack()[0].properties.get("amplitude"),
        Some(&FieldValue::Float(25.0))
    );

    // core: パラメータは lib が供給するため編集対象にできない。
    let core_request = CommandRequest::SetShaderStackPropertyValue {
        clip_id,
        stack_index: 0,
        key: "core:time".to_string(),
        value: FieldValue::Float(1.0),
    };
    assert!(command_to_history(&mut project, timeline_id, core_request).is_err());
}

#[test]
fn shader_stack_replace_survives_wire_and_undo_redo() {
    use esotereel_lib::plugin::property::value::FieldValue;
    use esotereel_lib::project::clip::ShaderStackEntry;
    use std::collections::HashMap as StdHashMap;

    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            0,
            60,
            NamespacedID::new("test", "clip").unwrap(),
            HashMap::new(),
        )
        .unwrap();

    let entry = |local: &str, amplitude: f64| ShaderStackEntry {
        shader_id: NamespacedID::new("test", local).unwrap(),
        properties: StdHashMap::from([("amplitude".to_string(), FieldValue::Float(amplitude))]),
    };
    let new_stack = vec![entry("wave", 1.5), entry("blur", 2.5)];

    let request = CommandRequest::SetClipShaderStack {
        clip_id,
        stack: new_stack.clone(),
    };
    let wire = esotereel_lib::requests::Request::Command {
        commands: std::collections::VecDeque::from([(timeline_id, request)]),
    };
    let bytes = rkyv::to_bytes::<_, 1024>(&wire).unwrap();
    let decoded = rkyv::from_bytes::<esotereel_lib::requests::Request>(&bytes).unwrap();
    let esotereel_lib::requests::Request::Command { mut commands } = decoded else {
        panic!("command")
    };
    let (_, request) = commands.pop_front().unwrap();

    let mut history = command_to_history(&mut project, timeline_id, request).unwrap();
    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.shader_stack(), new_stack.as_slice());

    execute_command_undo(&mut project, timeline_id, history.clone(), &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert!(clip.shader_stack().is_empty());

    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(clip.shader_stack(), new_stack.as_slice());
}

#[test]
fn legacy_source_strings_convert_to_asset_ref_values() {
    use std::collections::BTreeMap;

    use esotereel_lib::plugin::property::value::FieldValue;

    // 旧形式（文字列）のメディア source を開くときの変換契約を、
    // 1クリップ分の変換処理（resolve_source_to_asset_ref）で検証する。
    let mut project = Project::new();
    let loader = PluginLoader::new();
    let registered_id = uuid::Uuid::new_v4();
    project
        .register_external_asset(registered_id, std::path::Path::new("/tmp/registered.mp4"))
        .unwrap();

    let source_path = PropertyPath::parse("std:media#media/source").unwrap();
    let properties_with = |source: FieldValue| {
        HashMap::from([(
            source_path.root().clone(),
            ClipBindingValue::Static(FieldValue::Map(BTreeMap::from([(
                "source".to_string(),
                source,
            )]))),
        )])
    };
    let source_of = |properties: &HashMap<PropertyKey, ClipBindingValue>| {
        let map = properties.get(source_path.root()).unwrap();
        let ClipBindingValue::Static(FieldValue::Map(map)) = map else {
            panic!("media property must be a map");
        };
        map.get("source").unwrap().clone()
    };

    // UUID 文字列（登録済み）→ その参照値になる。
    let mut properties = properties_with(FieldValue::String(registered_id.to_string()));
    assert!(crate::project::resolve_source_to_asset_ref(
        &mut project.assets_mut(),
        &mut properties,
        &source_path
    ));
    assert_eq!(
        source_of(&properties),
        FieldValue::AssetRef(registered_id)
    );

    // 生パス → 登録してから参照値になり、レジストリで実パスへ解決できる。
    let mut properties = properties_with(FieldValue::String("/tmp/legacy.mp4".to_string()));
    assert!(crate::project::resolve_source_to_asset_ref(
        &mut project.assets_mut(),
        &mut properties,
        &source_path
    ));
    let FieldValue::AssetRef(new_ref) = source_of(&properties) else {
        panic!("raw path source must become an asset reference value");
    };
    assert_eq!(
        project.assets().resolve(new_ref).unwrap(),
        std::path::Path::new("/tmp/legacy.mp4")
    );

    // 空文字列 → 未設定（nil UUID）になる。
    let mut properties = properties_with(FieldValue::String(String::new()));
    assert!(crate::project::resolve_source_to_asset_ref(
        &mut project.assets_mut(),
        &mut properties,
        &source_path
    ));
    assert_eq!(
        source_of(&properties),
        FieldValue::AssetRef(uuid::Uuid::nil())
    );

    // UUID 文字列（未登録）→ 参照値になる（解決できない参照として残る）。
    let unknown_id = uuid::Uuid::new_v4();
    let mut properties = properties_with(FieldValue::String(unknown_id.to_string()));
    assert!(crate::project::resolve_source_to_asset_ref(
        &mut project.assets_mut(),
        &mut properties,
        &source_path
    ));
    assert_eq!(source_of(&properties), FieldValue::AssetRef(unknown_id));

    // 既に AssetRef 値なら触らない。
    let mut properties = properties_with(FieldValue::AssetRef(registered_id));
    assert!(!crate::project::resolve_source_to_asset_ref(
        &mut project.assets_mut(),
        &mut properties,
        &source_path
    ));
    assert_eq!(
        source_of(&properties),
        FieldValue::AssetRef(registered_id)
    );
}

/// 遅延読み込み直後（実体未読み）のクリップでも、移動・リサイズ・
/// プロパティ設定の履歴構築と実行が ClipNotFound にならないこと。
#[test]
fn commands_work_on_unloaded_clips_after_lazy_load() {
    use esotereel_lib::project::{
        command::{ClipMoveCtx, ClipResizeCtx, CommandRequest},
        save::{load_project, save_project},
    };
    use std::collections::BTreeMap;

    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let key = PropertyKey::new(NamespacedID::new("test", "props").unwrap(), "props").unwrap();
    let properties = HashMap::from([(
        key,
        ClipBindingValue::Static(FieldValue::Map(BTreeMap::from([(
            "opacity".to_string(),
            FieldValue::Float(0.5),
        )]))),
    )]);
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            10,
            30,
            NamespacedID::new("test", "clip").unwrap(),
            properties,
        )
        .unwrap();

    let dir = std::env::temp_dir().join(format!(
        "esotereel-unloaded-commands-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    save_project(&project, &dir).unwrap();
    let mut project = load_project(&dir).unwrap().project;
    assert_eq!(
        project
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_clips()
            .count(),
        0
    );

    // 移動: 配置だけで履歴が作れ、実行で実体が読み込まれる。
    let mut history = command_to_history(
        &mut project,
        timeline_id,
        CommandRequest::ClipsMove {
            clips: vec![ClipMoveCtx {
                clip_id,
                base_position: 10,
                base_duration: 30,
                new_position: 100,
                new_duration: 30,
                new_layer_id: layer_id,
            }],
        },
    )
    .unwrap();
    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let placement = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_placement(clip_id)
        .unwrap();
    assert_eq!(placement.position, 100);

    // プロパティ設定: 旧値は実体を読み込んで捕捉する。
    let opacity = PropertyPath::parse("test:props#props/opacity").unwrap();
    let mut history = command_to_history(
        &mut project,
        timeline_id,
        CommandRequest::SetClipPropertyValue {
            clip_id,
            key: opacity.clone(),
            value: ClipBindingValue::Static(FieldValue::Float(0.9)),
        },
    )
    .unwrap();
    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let clip = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_clip(clip_id)
        .unwrap();
    assert_eq!(
        clip.get_property_path(&opacity),
        Some(&FieldValue::Float(0.9))
    );

    // リサイズも配置ベースで履歴が作れる。
    let mut history = command_to_history(
        &mut project,
        timeline_id,
        CommandRequest::ClipsResize {
            clips: vec![ClipResizeCtx {
                clip_id,
                left_edge: false,
                base_position: 100,
                base_duration: 30,
                new_position: 100,
                new_duration: 60,
            }],
        },
    )
    .unwrap();
    execute_command(&mut project, timeline_id, &mut history, &loader).unwrap();
    let placement = project
        .timeline_ref(timeline_id)
        .unwrap()
        .get_placement(clip_id)
        .unwrap();
    assert_eq!(placement.duration, 60);

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn undo_only_reverts_own_connection_operations() {
    use std::sync::Arc;

    use esotereel_lib::dirs::Directories;
    use esotereel_lib::project::command::ClipMoveCtx;
    use esotereel_lib::project::ids::ClientId;
    use esotereel_lib::requests::Request;

    use crate::requests::on_request_receive;
    use crate::state::ServerState;

    // 接続別履歴の契約: undo は自分の接続の操作だけを戻し、
    // 他接続の操作には触れない。
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let kind_id = NamespacedID::new("test", "clip").unwrap();
    let clip_a = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            10,
            30,
            kind_id.clone(),
            HashMap::new(),
        )
        .unwrap();
    let clip_b = project
        .new_clip_in_timeline(timeline_id, layer_id, 100, 30, kind_id, HashMap::new())
        .unwrap();

    let working_dir = std::env::temp_dir().join(format!(
        "esotereel-per-user-undo-test-{}",
        std::process::id()
    ));
    let state = Arc::new(ServerState::new(
        Directories::new(None, Some(working_dir)),
        None,
    ));
    *state.project.write().unwrap() = Some(project);

    let send = |client_id: ClientId, request: Request| {
        let bytes = rkyv::to_bytes::<_, 1024>(&request).unwrap();
        let archived = rkyv::check_archived_root::<Request>(&bytes).unwrap();
        on_request_receive(archived, client_id, &state).unwrap();
    };
    let move_clip = |clip_id, base_position, new_position| Request::Command {
        commands: std::collections::VecDeque::from([(
            timeline_id,
            CommandRequest::ClipsMove {
                clips: vec![ClipMoveCtx {
                    clip_id,
                    base_position,
                    base_duration: 30,
                    new_position,
                    new_duration: 30,
                    new_layer_id: layer_id,
                }],
            },
        )]),
    };
    let position_of = |clip_id| {
        state
            .project
            .read()
            .unwrap()
            .as_ref()
            .unwrap()
            .timeline_ref(timeline_id)
            .unwrap()
            .get_clip(clip_id)
            .unwrap()
            .position
    };

    // 接続1が clip_a を、接続2が clip_b を移動する。
    send(1, move_clip(clip_a, 10, 200));
    send(2, move_clip(clip_b, 100, 300));
    assert_eq!(position_of(clip_a), 200);
    assert_eq!(position_of(clip_b), 300);

    // 接続1の undo は clip_a だけを戻す。
    send(1, Request::Undo { timeline_id });
    assert_eq!(position_of(clip_a), 10);
    assert_eq!(position_of(clip_b), 300);

    // 接続1の履歴は空なので、もう一度 undo しても何も起きない
    // （接続2の操作を戻したりしない）。
    send(1, Request::Undo { timeline_id });
    assert_eq!(position_of(clip_a), 10);
    assert_eq!(position_of(clip_b), 300);

    // 接続2の undo は clip_b を戻す。
    send(2, Request::Undo { timeline_id });
    assert_eq!(position_of(clip_b), 100);
}

#[test]
fn undo_skips_entry_changed_by_other_connection() {
    use crate::project::history::execute_command_with_history;

    // 競合ポリシー: 自分の操作の後に対象が変更されていたら、その
    // エントリは捨てて次の候補へ進み、相手の変更は上書きしない。
    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let kind_id = NamespacedID::new("test", "clip").unwrap();
    let clip_a = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            10,
            30,
            kind_id.clone(),
            HashMap::new(),
        )
        .unwrap();
    let clip_b = project
        .new_clip_in_timeline(timeline_id, layer_id, 100, 30, kind_id, HashMap::new())
        .unwrap();

    let move_entry = |clip_id, old_position, new_position| CommandHistory::ClipsMove {
        clips: vec![ClipMoveHistoryCtx {
            clip_id,
            old_position,
            old_duration: 30,
            old_layer_id: layer_id,
            new_position,
            new_duration: 30,
            new_layer_id: layer_id,
        }],
    };

    // 接続A: clip_b を移動し、次に clip_a を移動する。
    let mut history_a = HistoryStack::default();
    execute_command_with_history(
        &mut project,
        timeline_id,
        move_entry(clip_b, 100, 300),
        &mut history_a,
        &loader,
    )
    .unwrap();
    execute_command_with_history(
        &mut project,
        timeline_id,
        move_entry(clip_a, 10, 200),
        &mut history_a,
        &loader,
    )
    .unwrap();

    // 接続B: clip_a をさらに別の場所へ移動する。
    let mut history_b = HistoryStack::default();
    execute_command_with_history(
        &mut project,
        timeline_id,
        move_entry(clip_a, 200, 500),
        &mut history_b,
        &loader,
    )
    .unwrap();

    let position_of = |project: &Project, clip_id| {
        project
            .timeline_ref(timeline_id)
            .unwrap()
            .get_clip(clip_id)
            .unwrap()
            .position
    };

    // A の undo は clip_a のエントリ（B が変更済み）を捨て、
    // その前の clip_b の移動を戻す。B の変更は残る。
    undo_command(&mut project, timeline_id, &mut history_a, &loader).unwrap();
    assert_eq!(position_of(&project, clip_a), 500);
    assert_eq!(position_of(&project, clip_b), 100);

    // 捨てたエントリは redo にも残らない。redo は clip_b の分だけ。
    redo_command(&mut project, timeline_id, &mut history_a, &loader).unwrap();
    assert_eq!(position_of(&project, clip_a), 500);
    assert_eq!(position_of(&project, clip_b), 300);
}

#[test]
fn add_layer_undo_skips_when_layer_gained_clips() {
    use crate::project::history::execute_command_with_history;

    // レイヤー追加の undo は、中身が増えていたら削除しない
    // （他接続のクリップ配置が孤立するため）。
    let mut project = Project::new();
    let loader = PluginLoader::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));

    let mut history_a = HistoryStack::default();
    execute_command_with_history(
        &mut project,
        timeline_id,
        CommandHistory::AddLayer {
            layer_id: None,
            parent_layer_id: None,
            insert_index: None,
            name: "added".to_string(),
        },
        &mut history_a,
        &loader,
    )
    .unwrap();
    let layer_id = project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .find(|(_, layer)| layer.name == "added")
        .map(|(id, _)| *id)
        .unwrap();

    // 他接続がそのレイヤーにクリップを置く。
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            10,
            30,
            NamespacedID::new("test", "clip").unwrap(),
            HashMap::new(),
        )
        .unwrap();

    undo_command(&mut project, timeline_id, &mut history_a, &loader).unwrap();
    let timeline = project.timeline_ref(timeline_id).unwrap();
    assert!(timeline.get_layer(layer_id).is_some());
    assert!(timeline.get_clip(clip_id).is_some());
    assert_eq!(timeline.layer_of_clip(clip_id), Some(layer_id));
}

/// 実体未読みのクリップに対する陳腐な移動・リサイズでも、拒否レスポンスが
/// 現在の配置（位置・長さ・レイヤー）を持って返ること。実体前提だと空になり、
/// クライアントが正しい状態へ再同期できない。
#[test]
fn stale_command_on_unloaded_clip_returns_current_placement() {
    use esotereel_lib::project::{
        command::{ClipMoveCtx, ClipResizeCtx, CommandRequest},
        save::{load_project, save_project},
    };
    use esotereel_lib::responces::Response;

    use crate::requests::build_command_rejected_responses;

    let mut project = Project::new();
    let timeline_id = project.insert_timeline(60.0, Resolution::new(1920, 1080));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let clip_id = project
        .new_clip_in_timeline(
            timeline_id,
            layer_id,
            10,
            30,
            NamespacedID::new("test", "clip").unwrap(),
            HashMap::new(),
        )
        .unwrap();

    let dir = std::env::temp_dir().join(format!(
        "esotereel-stale-rejected-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    save_project(&project, &dir).unwrap();
    let project = load_project(&dir).unwrap().project;
    assert_eq!(
        project
            .timeline_ref(timeline_id)
            .unwrap()
            .iter_clips()
            .count(),
        0
    );

    let commands = [
        CommandRequest::ClipsMove {
            clips: vec![ClipMoveCtx {
                clip_id,
                base_position: 999,
                base_duration: 30,
                new_position: 100,
                new_duration: 30,
                new_layer_id: layer_id,
            }],
        },
        CommandRequest::ClipsResize {
            clips: vec![ClipResizeCtx {
                clip_id,
                left_edge: false,
                base_position: 10,
                base_duration: 999,
                new_position: 10,
                new_duration: 60,
            }],
        },
    ];
    for command in &commands {
        let responses = build_command_rejected_responses(&project, timeline_id, 1, command);
        assert_eq!(responses.len(), 1);
        match &responses[0] {
            Response::CommandRejected {
                timeline_id: rejected_timeline,
                clip_id: rejected_clip,
                current_position,
                current_duration,
                current_layer_id,
            } => {
                assert_eq!(*rejected_timeline, timeline_id);
                assert_eq!(*rejected_clip, clip_id);
                assert_eq!(*current_position, 10);
                assert_eq!(*current_duration, 30);
                assert_eq!(*current_layer_id, layer_id);
            }
            _ => panic!("expected CommandRejected"),
        }
    }

    std::fs::remove_dir_all(&dir).unwrap();
}
