//! パネルレジストリの FFI です。実装は `esotereel_gui_lib::panels`
//! にあり、ここは C 構造体への詰め替えだけを行います。

use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    EsotereelError, NamespacedID,
    panels::{PanelArea, PanelDefinition},
};

use crate::ffi::{
    array::FfiArray,
    result::{FfiResult, FfiResultVoid, TypedResult},
    state::ClientStateHandle,
    stringview::{FfiOwnedString, FfiStringView},
};

/// GUI が申告するパネル定義（入力用、文字列は借用）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiPanelDefinitionView {
    pub id: FfiStringView,
    pub label: FfiStringView,
    pub icon: FfiStringView,
    /// `left` / `right` / `top` / `bottom`。
    pub default_area: FfiStringView,
    pub closable: bool,
    pub default_visible: bool,
}

/// 登録済みパネル定義（出力用、文字列は所有）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiPanelDefinition {
    pub id: FfiOwnedString,
    pub label: FfiOwnedString,
    pub icon: FfiOwnedString,
    pub default_area: FfiOwnedString,
    pub closable: bool,
    pub default_visible: bool,
}

impl From<&PanelDefinition> for FfiPanelDefinition {
    fn from(definition: &PanelDefinition) -> Self {
        Self {
            id: FfiOwnedString::from_string(definition.id.full().to_string()),
            label: FfiOwnedString::from_string(definition.label.clone()),
            icon: FfiOwnedString::from_string(definition.icon.clone().unwrap_or_default()),
            default_area: FfiOwnedString::from_string(definition.default_area.as_str().to_string()),
            closable: definition.closable,
            default_visible: definition.default_visible,
        }
    }
}

/// GUI が使えるパネル一覧をレジストリへ申告します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn panels_register(
    ptr_state: *const ClientStateHandle,
    definitions: *const FfiPanelDefinitionView,
    definitions_len: usize,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        definitions: *const FfiPanelDefinitionView,
        definitions_len: usize,
    ) -> Result<(), EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let state = &*state;
        let views: &[FfiPanelDefinitionView] = if definitions.is_null() || definitions_len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(definitions, definitions_len) }
        };
        let mut parsed = Vec::new();
        for view in views {
            let icon = view.icon.as_str()?;
            parsed.push(PanelDefinition {
                id: NamespacedID::parse(view.id.as_str()?).typed()?,
                label: view.label.as_str()?.to_string(),
                icon: if icon.is_empty() {
                    None
                } else {
                    Some(icon.to_string())
                },
                default_area: PanelArea::parse(view.default_area.as_str()?).typed()?,
                closable: view.closable,
                default_visible: view.default_visible,
            });
        }
        state.panels_register(parsed)
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, definitions, definitions_len)
    })) {
        Ok(Ok(())) => FfiResultVoid::ok(),
        Ok(Err(e)) => FfiResultVoid::err(e),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

/// 登録済みパネル定義を登録順で返します。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn panels_list(
    ptr_state: *const ClientStateHandle,
) -> FfiResult<FfiArray<FfiPanelDefinition>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<FfiArray<FfiPanelDefinition>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let state = &*state;
        Ok(FfiArray::from_vec(
            state
                .panels_list()?
                .iter()
                .map(FfiPanelDefinition::from)
                .collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}
