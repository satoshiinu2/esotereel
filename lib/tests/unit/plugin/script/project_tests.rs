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
