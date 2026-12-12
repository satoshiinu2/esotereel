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
