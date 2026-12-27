//! C ABI 薄ラッパー（cdylib）。処理は `esotereel_gui_lib`（純 Rust）、
//! ここはポインター変換＋`extern "C"` のみ、`unsafe` はこのクレート内
//! 生成ヘッダは `build/include/esotereel_gui_helper.h`、namespace は
//! `esotereel_gui_helper`

use std::sync::Arc;

use esotereel_gui_lib::state::ClientCallbacks;

pub use esotereel_gui_lib::{
    Clip, ClipId, Layer, LayerDelta, LayerFolder, LayerFolderId, LayerId, Project, ScriptId,
    StreamPlayer, Timeline, TimelineId,
};

pub mod ffi;

#[repr(C)]
pub struct GuiCallbacks {
    pub on_test: extern "C" fn(),
    pub mark_dirty_timeline: extern "C" fn(timeline_type: TimelineId),
    pub on_connected: extern "C" fn(),
    pub on_assets_changed: extern "C" fn(),
    pub on_actions_changed: extern "C" fn(),
    pub on_panels_changed: extern "C" fn(),
}

impl From<GuiCallbacks> for ClientCallbacks {
    fn from(callbacks: GuiCallbacks) -> Self {
        let on_test = callbacks.on_test;
        let mark_dirty_timeline = callbacks.mark_dirty_timeline;
        let on_connected = callbacks.on_connected;
        let on_assets_changed = callbacks.on_assets_changed;
        let on_actions_changed = callbacks.on_actions_changed;
        let on_panels_changed = callbacks.on_panels_changed;
        Self {
            on_test: Arc::new(move || on_test()),
            mark_dirty_timeline: Arc::new(move |timeline_id| {
                mark_dirty_timeline(timeline_id)
            }),
            on_connected: Arc::new(move || on_connected()),
            on_assets_changed: Arc::new(move || on_assets_changed()),
            on_actions_changed: Arc::new(move || on_actions_changed()),
            on_panels_changed: Arc::new(move || on_panels_changed()),
        }
    }
}

/// # Safety
///
/// `len > 0` かつ `ptr` 非 null の場合、`ptr` は初期化済み `T` が `len` 個以上連続する有効配列を指し、
/// 返却スライスの寿命中メモリが有効であること
pub unsafe fn slice_from_ptr_or_empty<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
    if len == 0 || ptr.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

#[cfg(test)]
#[path = "../tests/unit/responses_lock_order_stress_tests.rs"]
mod responses_lock_order_stress_tests;
