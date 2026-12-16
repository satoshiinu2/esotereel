use super::*;

use std::sync::{Arc, RwLock};

use crate::{
    plugin::{
        property::{PropertyPath, value::FieldValue},
        script::action::PluginActionContext,
    },
    project::{Project, clip::ClipBindingValue, command::CommandRequest},
    requests::Request,
};

/// request_undo / request_redo は新しい observable な契約（パケットの
/// 積み上げ）で、既存テストは `ctx.set_property` / `get_property` の
/// 直接操作しか検証していないため、ここで検証する。
fn context() -> PluginActionContext {
    context_with_cross(false)
}

fn context_with_cross(allow_cross_plugin: bool) -> PluginActionContext {
    PluginActionContext::new(
        Arc::new(RwLock::new(Some(Project::new()))),
        7,
        "test".to_owned(),
        allow_cross_plugin,
        false,
    )
}

#[test]
fn request_undo_enqueues_undo_for_context_timeline() {
    let context = context();
    context.project().request_undo().unwrap();
    assert!(matches!(
        context.take_packets().as_slice(),
        [Request::Undo { timeline_id: 7 }]
    ));
}

#[test]
fn request_undo_with_timeline_id_enqueues_that_timeline() {
    let context = context();
    context.project().request_undo_on(3).unwrap();
    assert!(matches!(
        context.take_packets().as_slice(),
        [Request::Undo { timeline_id: 3 }]
    ));
}

#[test]
fn request_undo_with_negative_timeline_id_is_an_error() {
    let context = context();
    let error = context.project().request_undo_on(-1).unwrap_err();
    assert!(error.to_string().contains("timeline_id"));
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_redo_enqueues_redo_for_context_timeline() {
    let context = context();
    context.project().request_redo().unwrap();
    assert!(matches!(
        context.take_packets().as_slice(),
        [Request::Redo { timeline_id: 7 }]
    ));
}

#[test]
fn request_redo_with_timeline_id_enqueues_that_timeline() {
    let context = context();
    context.project().request_redo_on(3).unwrap();
    assert!(matches!(
        context.take_packets().as_slice(),
        [Request::Redo { timeline_id: 3 }]
    ));
}

#[test]
fn request_set_clip_property_value_enqueues_command() {
    let context = context();
    context
        .project()
        .request_set_clip_property_value(5, "test:comp#volume", Dynamic::from(100_i64))
        .unwrap();
    let packets = context.take_packets();
    assert_eq!(packets.len(), 1);
    match &packets[0] {
        Request::Command { commands } => {
            assert_eq!(commands.len(), 1);
            let (timeline_id, command) = &commands[0];
            assert_eq!(*timeline_id, 7);
            match command {
                CommandRequest::SetClipPropertyValue {
                    clip_id,
                    key,
                    value,
                } => {
                    assert_eq!(*clip_id, 5);
                    assert_eq!(
                        key,
                        &PropertyPath::parse("test:comp#volume").unwrap()
                    );
                    assert!(matches!(
                        value,
                        ClipBindingValue::Static(FieldValue::Int(100))
                    ));
                }
                other => panic!("unexpected command: {other:?}"),
            }
        }
        other => panic!("unexpected packet: {other:?}"),
    }
}

#[test]
fn request_set_clip_property_value_denies_other_plugin_without_cross_plugin() {
    let context = context();
    let error = context
        .project()
        .request_set_clip_property_value(5, "other:comp#volume", Dynamic::from(1_i64))
        .unwrap_err();
    assert!(
        error.to_string().contains("cross_plugin"),
        "denial must name the missing permission: {error}"
    );
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_set_clip_property_value_allows_other_plugin_with_cross_plugin() {
    let context = context_with_cross(true);
    context
        .project()
        .request_set_clip_property_value(5, "other:comp#volume", Dynamic::from(1_i64))
        .unwrap();
    assert_eq!(context.take_packets().len(), 1);
}

#[test]
fn request_set_clip_property_value_rejects_invalid_path() {
    let context = context();
    let error = context
        .project()
        .request_set_clip_property_value(5, "not-a-path", Dynamic::from(1_i64))
        .unwrap_err();
    assert!(error.to_string().contains("invalid property path"));
    assert!(context.take_packets().is_empty());
}

fn move_map() -> rhai::Map {
    let mut map = rhai::Map::new();
    map.insert("clip_id".into(), Dynamic::from(1_i64));
    map.insert("base_position".into(), Dynamic::from(0_i64));
    map.insert("base_duration".into(), Dynamic::from(60_i64));
    map.insert("new_position".into(), Dynamic::from(120_i64));
    map.insert("new_duration".into(), Dynamic::from(60_i64));
    map.insert("new_layer_id".into(), Dynamic::from(2_i64));
    map
}

fn resize_map() -> rhai::Map {
    let mut map = rhai::Map::new();
    map.insert("clip_id".into(), Dynamic::from(1_i64));
    map.insert("left_edge".into(), Dynamic::from(true));
    map.insert("base_position".into(), Dynamic::from(0_i64));
    map.insert("base_duration".into(), Dynamic::from(60_i64));
    map.insert("new_position".into(), Dynamic::from(10_i64));
    map.insert("new_duration".into(), Dynamic::from(50_i64));
    map
}

fn command_of(packets: &[Request]) -> &CommandRequest {
    assert_eq!(packets.len(), 1);
    match &packets[0] {
        Request::Command { commands } => {
            assert_eq!(commands.len(), 1);
            assert_eq!(commands[0].0, 7);
            &commands[0].1
        }
        other => panic!("unexpected packet: {other:?}"),
    }
}

#[test]
fn request_clips_move_enqueues_command() {
    let context = context();
    context
        .project()
        .request_clips_move(vec![Dynamic::from_map(move_map())])
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::ClipsMove { clips } => {
            assert_eq!(clips.len(), 1);
            assert_eq!(clips[0].clip_id, 1);
            assert_eq!(clips[0].base_position, 0);
            assert_eq!(clips[0].base_duration, 60);
            assert_eq!(clips[0].new_position, 120);
            assert_eq!(clips[0].new_duration, 60);
            assert_eq!(clips[0].new_layer_id, 2);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_clips_resize_enqueues_command() {
    let context = context();
    context
        .project()
        .request_clips_resize(vec![Dynamic::from_map(resize_map())])
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::ClipsResize { clips } => {
            assert_eq!(clips.len(), 1);
            assert_eq!(clips[0].clip_id, 1);
            assert!(clips[0].left_edge);
            assert_eq!(clips[0].new_position, 10);
            assert_eq!(clips[0].new_duration, 50);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_clips_split_enqueues_command() {
    let context = context();
    let mut map = rhai::Map::new();
    map.insert("clip_id".into(), Dynamic::from(1_i64));
    map.insert("base_position".into(), Dynamic::from(0_i64));
    map.insert("base_duration".into(), Dynamic::from(60_i64));
    map.insert("split_position".into(), Dynamic::from(25_i64));
    context
        .project()
        .request_clips_split(vec![Dynamic::from_map(map)])
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::ClipsSplit { clips } => {
            assert_eq!(clips.len(), 1);
            assert_eq!(clips[0].clip_id, 1);
            assert_eq!(clips[0].base_position, 0);
            assert_eq!(clips[0].base_duration, 60);
            assert_eq!(clips[0].split_position, 25);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_clips_move_rejects_negative_clip_id() {
    let context = context();
    let mut map = move_map();
    map.insert("clip_id".into(), Dynamic::from(-1_i64));
    let error = context
        .project()
        .request_clips_move(vec![Dynamic::from_map(map)])
        .unwrap_err();
    assert!(error.to_string().contains("clip_id"));
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_clips_resize_rejects_missing_field() {
    let context = context();
    let mut map = resize_map();
    map.remove("left_edge");
    let error = context
        .project()
        .request_clips_resize(vec![Dynamic::from_map(map)])
        .unwrap_err();
    assert!(error.to_string().contains("left_edge"));
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_add_clip_enqueues_command() {
    let context = context();
    let mut properties = rhai::Map::new();
    properties.insert(
        "test:comp#volume".into(),
        Dynamic::from(7_i64),
    );
    context
        .project()
        .request_add_clip(2, 0, 60, "test:video", properties, Dynamic::UNIT)
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::AddClip {
            layer_id,
            position,
            duration,
            kind_id,
            properties,
            drop_source_path,
        } => {
            assert_eq!(*layer_id, 2);
            assert_eq!(*position, 0);
            assert_eq!(*duration, 60);
            assert_eq!(kind_id.full(), "test:video");
            assert_eq!(properties.len(), 1);
            assert!(matches!(
                properties
                    .get(&PropertyKey::parse("test:comp#volume").unwrap())
                    .unwrap(),
                ClipBindingValue::Static(FieldValue::Int(7))
            ));
            assert_eq!(*drop_source_path, None);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_add_clip_rejects_invalid_kind_id() {
    let context = context();
    let error = context
        .project()
        .request_add_clip(2, 0, 60, "no-colon", rhai::Map::new(), Dynamic::UNIT)
        .unwrap_err();
    assert!(error.to_string().contains("kind_id"));
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_add_clip_denies_other_plugin_property_without_cross_plugin() {
    let context = context();
    let mut properties = rhai::Map::new();
    properties.insert("other:comp#volume".into(), Dynamic::from(1_i64));
    let error = context
        .project()
        .request_add_clip(2, 0, 60, "test:video", properties, Dynamic::UNIT)
        .unwrap_err();
    assert!(
        error.to_string().contains("cross_plugin"),
        "denial must name the missing permission: {error}"
    );
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_add_clip_allows_other_plugin_property_with_cross_plugin() {
    let context = context_with_cross(true);
    let mut properties = rhai::Map::new();
    properties.insert("other:comp#volume".into(), Dynamic::from(1_i64));
    context
        .project()
        .request_add_clip(2, 0, 60, "test:video", properties, Dynamic::UNIT)
        .unwrap();
    assert_eq!(context.take_packets().len(), 1);
}

#[test]
fn request_add_layer_enqueues_command() {
    let context = context();
    context
        .project()
        .request_add_layer(Dynamic::UNIT, Dynamic::from(1_i64), "Video")
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::AddLayer {
            parent_folder_id,
            insert_index,
            name,
        } => {
            assert_eq!(*parent_folder_id, None);
            assert_eq!(*insert_index, Some(1));
            assert_eq!(name, "Video");
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_add_folder_enqueues_command() {
    let context = context();
    context
        .project()
        .request_add_folder(Dynamic::from(3_i64), Dynamic::UNIT, "Group")
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::AddFolder {
            parent_folder_id,
            insert_index,
            name,
        } => {
            assert_eq!(*parent_folder_id, Some(3));
            assert_eq!(*insert_index, None);
            assert_eq!(name, "Group");
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_set_shader_stack_property_value_enqueues_command() {
    let context = context();
    context
        .project()
        .request_set_shader_stack_property_value(5, 0, "amplitude", Dynamic::from(2.5))
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::SetShaderStackPropertyValue {
            clip_id,
            stack_index,
            key,
            value,
        } => {
            assert_eq!(*clip_id, 5);
            assert_eq!(*stack_index, 0);
            assert_eq!(key, "amplitude");
            assert!(matches!(value, FieldValue::Float(v) if *v == 2.5));
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_set_shader_stack_property_value_rejects_negative_index() {
    let context = context();
    let error = context
        .project()
        .request_set_shader_stack_property_value(5, -1, "amplitude", Dynamic::from(1_i64))
        .unwrap_err();
    assert!(error.to_string().contains("stack_index"));
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_set_clip_shader_stack_enqueues_command() {
    let context = context();
    let mut entry = rhai::Map::new();
    entry.insert("shader_id".into(), Dynamic::from("std:blur".to_string()));
    let mut properties = rhai::Map::new();
    properties.insert("radius".into(), Dynamic::from(3_i64));
    entry.insert("properties".into(), Dynamic::from_map(properties));
    let mut bare_entry = rhai::Map::new();
    bare_entry.insert("shader_id".into(), Dynamic::from("std:grade".to_string()));
    context
        .project()
        .request_set_clip_shader_stack(
            5,
            vec![
                Dynamic::from_map(entry),
                Dynamic::from_map(bare_entry),
            ],
        )
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::SetClipShaderStack { clip_id, stack } => {
            assert_eq!(*clip_id, 5);
            assert_eq!(stack.len(), 2);
            assert_eq!(stack[0].shader_id.full(), "std:blur");
            assert_eq!(stack[0].properties.len(), 1);
            assert!(matches!(
                stack[0].properties.get("radius").unwrap(),
                FieldValue::Int(3)
            ));
            assert_eq!(stack[1].shader_id.full(), "std:grade");
            assert!(stack[1].properties.is_empty());
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_set_clip_shader_stack_rejects_invalid_shader_id() {
    let context = context();
    let mut entry = rhai::Map::new();
    entry.insert("shader_id".into(), Dynamic::from("no-colon".to_string()));
    let error = context
        .project()
        .request_set_clip_shader_stack(5, vec![Dynamic::from_map(entry)])
        .unwrap_err();
    assert!(error.to_string().contains("shader_id"));
    assert!(context.take_packets().is_empty());
}

#[test]
fn request_set_timeline_resolution_enqueues_command() {
    let context = context();
    context
        .project()
        .request_set_timeline_resolution(1280, 720)
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::SetTimelineResolution { width, height } => {
            assert_eq!(*width, 1280);
            assert_eq!(*height, 720);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn request_set_timeline_resolution_rejects_zero_or_negative() {
    let context = context();
    for (width, height) in [(0, 720), (1280, 0), (-1, 720)] {
        let error = context
            .project()
            .request_set_timeline_resolution(width, height)
            .unwrap_err();
        assert!(!error.to_string().is_empty());
    }
    assert!(context.take_packets().is_empty());
}

/// 構造変更系の `request_*` は `edit` 権限がある場合だけエンジンへ
/// 登録される。権限なしではスクリプトからの呼び出しがエラーになり、
/// 権限ありではパケットが積まれる。
#[test]
fn structural_requests_are_registered_only_with_edit_permission() {
    fn manifest_with(permissions: Vec<PluginPermission>) -> PluginManifest {
        PluginManifest {
            id: "test".to_string(),
            name: "test".to_string(),
            version: "0.0.0".to_string(),
            permissions,
        }
    }
    fn probe(engine: &rhai::Engine) -> crate::plugin::script::CompiledScript {
        let ast = engine
            .compile("fn probe(ctx) { ctx.project.request_set_timeline_resolution(1920, 1080); }")
            .unwrap();
        crate::plugin::script::CompiledScript {
            ast,
            available_functions: vec!["probe".to_string()],
        }
    }

    // edit 権限なしでは呼び出しがエラーになる
    let mut denied_engine = rhai::Engine::new();
    crate::plugin::script::api::register_fn_for(
        &mut denied_engine,
        std::path::Path::new("."),
        &manifest_with(vec![]),
    );
    let script = probe(&denied_engine);
    let denied = script.call::<()>(&denied_engine, "probe", (context(),));
    assert!(
        denied.is_err(),
        "request_set_timeline_resolution must not be callable without the edit permission: {denied:?}"
    );

    // edit 権限があれば呼び出せてパケットが積まれる
    let mut allowed_engine = rhai::Engine::new();
    crate::plugin::script::api::register_fn_for(
        &mut allowed_engine,
        std::path::Path::new("."),
        &manifest_with(vec![PluginPermission::Edit]),
    );
    let script = probe(&allowed_engine);
    let context = context();
    script
        .call::<()>(&allowed_engine, "probe", (context.clone(),))
        .unwrap();
    match command_of(&context.take_packets()) {
        CommandRequest::SetTimelineResolution { width, height } => {
            assert_eq!(*width, 1920);
            assert_eq!(*height, 1080);
        }
        other => panic!("unexpected command: {other:?}"),
    }
}
