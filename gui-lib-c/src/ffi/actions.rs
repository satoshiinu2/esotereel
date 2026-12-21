//! アクションの FFI です。実装は `esotereel_gui_lib::actions` にあり、
//! ここは C 構造体への詰め替えだけを行います。

use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    EsotereelError, TimelineId,
    actions::{ActionInfo, GuiHostEffect},
    settings::Layer,
};

use crate::ffi::{
    array::FfiArray,
    project_files::CAssetRef,
    result::{FfiResult, FfiResultVoid},
    state::ClientStateHandle,
    stringview::{FfiOwnedString, FfiStringView},
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiActionInfo {
    pub id: FfiOwnedString,
    pub label: FfiOwnedString,
    pub tooltip: FfiOwnedString,
    pub icon: FfiOwnedString,
    pub action_type: FfiOwnedString,
    /// 表示場所のカンマ区切り。
    pub placements: FfiOwnedString,
    pub default_key: FfiOwnedString,
    /// 現在のキー割り当て。未割り当てなら空文字列。
    pub key: FfiOwnedString,
}

impl From<&ActionInfo> for FfiActionInfo {
    fn from(info: &ActionInfo) -> Self {
        Self {
            id: FfiOwnedString::from_string(info.id.clone()),
            label: FfiOwnedString::from_string(info.label.clone()),
            tooltip: FfiOwnedString::from_string(info.tooltip.clone()),
            icon: FfiOwnedString::from_string(info.icon.clone()),
            action_type: FfiOwnedString::from_string(info.action_type.clone()),
            placements: FfiOwnedString::from_string(info.placements.join(",")),
            default_key: FfiOwnedString::from_string(info.default_key.clone()),
            key: FfiOwnedString::from_string(info.key.clone()),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiPanelInfo {
    pub id: FfiOwnedString,
    pub title: FfiOwnedString,
    pub qml_path: FfiOwnedString,
    pub kind: FfiOwnedString,
    pub dock_position: FfiOwnedString,
}

/// ホスト効果の種別です。
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FfiHostEffectKind {
    ZoomBy = 0,
    TogglePlayback = 1,
    OpenPanel = 2,
    AddClipFromFile = 3,
    AssetPanelNav = 4,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiHostEffect {
    pub kind: FfiHostEffectKind,
    pub value: f64,
    pub id: FfiOwnedString,
    /// AddClipFromFile の追加先（それ以外では 0）。
    pub timeline_id: u64,
    pub layer_id: u64,
    pub position: i64,
}

impl From<&GuiHostEffect> for FfiHostEffect {
    fn from(effect: &GuiHostEffect) -> Self {
        match effect {
            GuiHostEffect::ZoomBy(factor) => Self {
                kind: FfiHostEffectKind::ZoomBy,
                value: *factor,
                id: FfiOwnedString::from_string(String::new()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
            },
            GuiHostEffect::TogglePlayback => Self {
                kind: FfiHostEffectKind::TogglePlayback,
                value: 0.0,
                id: FfiOwnedString::from_string(String::new()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
            },
            GuiHostEffect::OpenPanel(id) => Self {
                kind: FfiHostEffectKind::OpenPanel,
                value: 0.0,
                id: FfiOwnedString::from_string(id.clone()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
            },
            GuiHostEffect::AddClipFromFile {
                timeline_id,
                layer_id,
                position,
            } => Self {
                kind: FfiHostEffectKind::AddClipFromFile,
                value: 0.0,
                id: FfiOwnedString::from_string(String::new()),
                timeline_id: *timeline_id,
                layer_id: *layer_id,
                position: *position,
            },
            GuiHostEffect::AssetPanelNav(kind) => Self {
                kind: FfiHostEffectKind::AssetPanelNav,
                value: 0.0,
                id: FfiOwnedString::from_string(kind.clone()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
            },
        }
    }
}

/// キー実行の結果です。割り当てが無ければ `handled` が false です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiKeyExecution {
    pub handled: bool,
    pub effects: FfiArray<FfiHostEffect>,
}

fn layer_of(layer: u8) -> anyhow::Result<Layer> {
    match layer {
        0 => Ok(Layer::User),
        1 => Ok(Layer::Project),
        other => anyhow::bail!(EsotereelError::InvalidInput(format!("invalid settings layer {other}: expected 0 (user) or 1 (project)"))),
    }
}

fn state_of(
    ptr_state: *const ClientStateHandle,
) -> anyhow::Result<std::sync::Arc<esotereel_gui_lib::state::ClientState>> {
    if ptr_state.is_null() {
        return Err(EsotereelError::NullPointer("ptr_state".to_string()).into());
    }
    Ok(ClientStateHandle::from_ptr(ptr_state))
}

#[allow(clippy::too_many_arguments)]
fn invocation(
    timeline_id: TimelineId,
    tick: i64,
    has_tick: bool,
    clip_ids: *const u64,
    clip_ids_len: usize,
    layer_id: u64,
    has_layer_id: bool,
    parent_folder_id: u64,
    has_parent_folder_id: bool,
    insert_index: u64,
    has_insert_index: bool,
    name: FfiStringView,
    has_name: bool,
    asset_id: CAssetRef,
    has_asset_id: bool,
    asset_folder: FfiStringView,
    has_asset_folder: bool,
    path: FfiStringView,
    has_path: bool,
    dest_folder: FfiStringView,
    has_dest_folder: bool,
    include_assets: bool,
    has_include_assets: bool,
) -> anyhow::Result<esotereel_gui_lib::actions::ActionInvocationExport> {
    let clip_ids = if clip_ids.is_null() || clip_ids_len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(clip_ids, clip_ids_len) }.to_vec()
    };
    Ok(esotereel_gui_lib::actions::ActionInvocationExport {
        timeline_id,
        tick: has_tick.then_some(tick),
        clip_ids,
        layer_id: has_layer_id.then_some(layer_id),
        parent_folder_id: has_parent_folder_id.then_some(parent_folder_id),
        insert_index: has_insert_index.then_some(insert_index),
        name: if has_name {
            Some(name.as_str()?.to_string())
        } else {
            None
        },
        asset_id: has_asset_id.then(|| asset_id.into()),
        asset_folder: if has_asset_folder {
            Some(asset_folder.as_str()?.to_string())
        } else {
            None
        },
        path: if has_path {
            Some(path.as_str()?.to_string())
        } else {
            None
        },
        dest_folder: if has_dest_folder {
            Some(dest_folder.as_str()?.to_string())
        } else {
            None
        },
        include_assets: has_include_assets.then_some(include_assets),
    })
}

/// placement が空文字列なら全アクション、そうでなければその配置の
/// レイアウト順です。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_list(
    ptr_state: *const ClientStateHandle,
    placement: FfiStringView,
) -> FfiResult<FfiArray<FfiActionInfo>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        placement: FfiStringView,
    ) -> anyhow::Result<FfiArray<FfiActionInfo>> {
        let state = state_of(ptr_state)?;
        let state = &*state;
        let placement = placement.as_str()?;
        let infos = if placement.is_empty() {
            state.actions_all()?
        } else {
            state.actions_for_placement(placement)?
        };
        Ok(FfiArray::from_vec(
            infos.iter().map(FfiActionInfo::from).collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, placement))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_panels(
    ptr_state: *const ClientStateHandle,
) -> FfiResult<FfiArray<FfiPanelInfo>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> anyhow::Result<FfiArray<FfiPanelInfo>> {
        let state = state_of(ptr_state)?;
        let state = &*state;
        let panels = state.actions_panels()?;
        Ok(FfiArray::from_vec(
            panels
                .iter()
                .map(|panel| FfiPanelInfo {
                    id: FfiOwnedString::from_string(panel.id.full().to_string()),
                    title: FfiOwnedString::from_string(panel.title.clone()),
                    qml_path: FfiOwnedString::from_string(panel.qml.clone()),
                    kind: FfiOwnedString::from_string(panel.kind.as_str().to_string()),
                    dock_position: FfiOwnedString::from_string(
                        panel.dock_position.clone().unwrap_or_default(),
                    ),
                })
                .collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_errors(
    ptr_state: *const ClientStateHandle,
) -> FfiResult<FfiArray<FfiOwnedString>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> anyhow::Result<FfiArray<FfiOwnedString>> {
        let state = state_of(ptr_state)?;
        let state = &*state;
        Ok(FfiArray::from_vec(
            state
                .actions_errors()?
                .into_iter()
                .map(FfiOwnedString::from_string)
                .collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_execute(
    ptr_state: *const ClientStateHandle,
    action_id: FfiStringView,
    timeline_id: TimelineId,
    tick: i64,
    has_tick: bool,
    clip_ids: *const u64,
    clip_ids_len: usize,
    layer_id: u64,
    has_layer_id: bool,
    parent_folder_id: u64,
    has_parent_folder_id: bool,
    insert_index: u64,
    has_insert_index: bool,
    name: FfiStringView,
    has_name: bool,
    asset_id: CAssetRef,
    has_asset_id: bool,
    asset_folder: FfiStringView,
    has_asset_folder: bool,
    path: FfiStringView,
    has_path: bool,
    dest_folder: FfiStringView,
    has_dest_folder: bool,
    include_assets: bool,
    has_include_assets: bool,
) -> FfiResult<FfiArray<FfiHostEffect>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        action_id: FfiStringView,
        invocation: esotereel_gui_lib::actions::ActionInvocationExport,
    ) -> anyhow::Result<FfiArray<FfiHostEffect>> {
        let state = state_of(ptr_state)?;
        let state = &*state;
        let effects = state.actions_execute(action_id.as_str()?, invocation)?;
        Ok(FfiArray::from_vec(
            effects.iter().map(FfiHostEffect::from).collect(),
        ))
    }
    let invocation = match invocation(
        timeline_id,
        tick,
        has_tick,
        clip_ids,
        clip_ids_len,
        layer_id,
        has_layer_id,
        parent_folder_id,
        has_parent_folder_id,
        insert_index,
        has_insert_index,
        name,
        has_name,
        asset_id,
        has_asset_id,
        asset_folder,
        has_asset_folder,
        path,
        has_path,
        dest_folder,
        has_dest_folder,
        include_assets,
        has_include_assets,
    ) {
        Ok(invocation) => invocation,
        Err(e) => return FfiResult::err(e),
    };
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, action_id, invocation))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_execute_key(
    ptr_state: *const ClientStateHandle,
    key: FfiStringView,
    timeline_id: TimelineId,
    tick: i64,
    has_tick: bool,
    clip_ids: *const u64,
    clip_ids_len: usize,
    layer_id: u64,
    has_layer_id: bool,
    parent_folder_id: u64,
    has_parent_folder_id: bool,
    insert_index: u64,
    has_insert_index: bool,
    name: FfiStringView,
    has_name: bool,
    asset_id: CAssetRef,
    has_asset_id: bool,
    asset_folder: FfiStringView,
    has_asset_folder: bool,
    path: FfiStringView,
    has_path: bool,
    dest_folder: FfiStringView,
    has_dest_folder: bool,
    include_assets: bool,
    has_include_assets: bool,
) -> FfiResult<FfiKeyExecution> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        key: FfiStringView,
        invocation: esotereel_gui_lib::actions::ActionInvocationExport,
    ) -> anyhow::Result<FfiKeyExecution> {
        let state = state_of(ptr_state)?;
        let state = &*state;
        match state.actions_execute_key(key.as_str()?, invocation)? {
            Some(effects) => Ok(FfiKeyExecution {
                handled: true,
                effects: FfiArray::from_vec(effects.iter().map(FfiHostEffect::from).collect()),
            }),
            None => Ok(FfiKeyExecution {
                handled: false,
                effects: FfiArray::from_vec(Vec::new()),
            }),
        }
    }
    let invocation = match invocation(
        timeline_id,
        tick,
        has_tick,
        clip_ids,
        clip_ids_len,
        layer_id,
        has_layer_id,
        parent_folder_id,
        has_parent_folder_id,
        insert_index,
        has_insert_index,
        name,
        has_name,
        asset_id,
        has_asset_id,
        asset_folder,
        has_asset_folder,
        path,
        has_path,
        dest_folder,
        has_dest_folder,
        include_assets,
        has_include_assets,
    ) {
        Ok(invocation) => invocation,
        Err(e) => return FfiResult::err(e),
    };
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, key, invocation))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_set_layout(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    placement: FfiStringView,
    ids: *const FfiStringView,
    ids_len: usize,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        placement: FfiStringView,
        ids: *const FfiStringView,
        ids_len: usize,
    ) -> anyhow::Result<()> {
        let state = state_of(ptr_state)?;
        let state = &*state;
        let views: &[FfiStringView] = if ids.is_null() || ids_len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ids, ids_len) }
        };
        let ids = views
            .iter()
            .map(|view| view.as_str().map(str::to_string))
            .collect::<Result<Vec<_>, _>>()?;
        state.actions_set_layout(layer_of(layer)?, placement.as_str()?, ids)
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, layer, placement, ids, ids_len)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_reset_layout(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    placement: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        placement: FfiStringView,
    ) -> anyhow::Result<()> {
        state_of(ptr_state)?.actions_reset_layout(layer_of(layer)?, placement.as_str()?)
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer, placement))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_set_keybinding(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    action_id: FfiStringView,
    key: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        action_id: FfiStringView,
        key: FfiStringView,
    ) -> anyhow::Result<()> {
        state_of(ptr_state)?.actions_set_keybinding(
            layer_of(layer)?,
            action_id.as_str()?,
            key.as_str()?,
        )
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer, action_id, key))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_reset_keybinding(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    action_id: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        action_id: FfiStringView,
    ) -> anyhow::Result<()> {
        state_of(ptr_state)?.actions_reset_keybinding(layer_of(layer)?, action_id.as_str()?)
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer, action_id))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}
