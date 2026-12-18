use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{EsotereelError, TimelineId, toolbar::ToolbarButtonSpec};

use crate::ffi::{
    array::FfiArray,
    result::{FfiResult, FfiResultVoid},
    state::ClientStateHandle,
    stringview::{FfiOwnedString, FfiStringView},
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiToolbarButton {
    pub id: FfiOwnedString,
    pub label: FfiOwnedString,
    pub tooltip: FfiOwnedString,
    /// アイコン未指定なら空文字列。
    pub icon: FfiOwnedString,
    pub action: FfiOwnedString,
}

impl FfiToolbarButton {
    fn from_spec(spec: &ToolbarButtonSpec) -> Self {
        Self {
            id: FfiOwnedString::from_string(spec.id.to_string()),
            label: FfiOwnedString::from_string(spec.label.clone()),
            tooltip: FfiOwnedString::from_string(spec.tooltip.clone()),
            icon: FfiOwnedString::from_string(spec.icon.clone().unwrap_or_default()),
            action: FfiOwnedString::from_string(spec.action.func_name.clone()),
        }
    }
}

/// 個数取得(toolbar_get_buttons_count)+バッファ書き込み(toolbar_get_buttons)の2関数ペアを、
/// FfiArrayを直接返す1関数に統合。呼び出し側(C++)はFfiArray::free_fnで解放する。
pub type FfiToolbarButtonArrayResult = FfiResult<FfiArray<FfiToolbarButton>>;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn toolbar_get_buttons(
    ptr_state: *const ClientStateHandle,
    target: FfiStringView,
) -> FfiToolbarButtonArrayResult {
    fn inner(
        ptr_state: *const ClientStateHandle,
        target: FfiStringView,
    ) -> anyhow::Result<FfiArray<FfiToolbarButton>> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        let buttons = ClientStateHandle::from_ptr(ptr_state).toolbar_buttons(target.as_str()?)?;
        Ok(FfiArray::from_vec(
            buttons.iter().map(FfiToolbarButton::from_spec).collect(),
        ))
    }

    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, target))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn toolbar_set_layout(
    ptr_state: *const ClientStateHandle,
    target: FfiStringView,
    ids_toml_array: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        target: FfiStringView,
        ids_toml_array: FfiStringView,
    ) -> anyhow::Result<()> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        ClientStateHandle::from_ptr(ptr_state)
            .toolbar_set_layout_toml(target.as_str()?, ids_toml_array.as_str()?)
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, target, ids_toml_array)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn toolbar_handle_action(
    ptr_state: *const ClientStateHandle,
    button_id: FfiStringView,
    timeline_id: TimelineId,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        button_id: FfiStringView,
        timeline_id: TimelineId,
    ) -> anyhow::Result<()> {
        if ptr_state.is_null() {
            return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
        }
        ClientStateHandle::from_ptr(ptr_state)
            .toolbar_handle_action(button_id.as_str()?, timeline_id)
    }

    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, button_id, timeline_id)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}
