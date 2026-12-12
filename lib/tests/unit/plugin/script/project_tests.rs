use super::*;

use std::sync::{Arc, RwLock};

use crate::{
    plugin::script::action::PluginActionContext, project::Project, requests::Request,
};

/// request_undo / request_redo は新しい observable な契約（パケットの
/// 積み上げ）で、既存テストは `ctx.set_property` / `get_property` の
/// 直接操作しか検証していないため、ここで検証する。
fn context() -> PluginActionContext {
    PluginActionContext::new(
        Arc::new(RwLock::new(Some(Project::new()))),
        7,
        "test".to_owned(),
        false,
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
