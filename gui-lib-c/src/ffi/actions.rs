//! アクションの FFI です。実装は `esotereel_gui_lib::actions` にあり、
//! ここは C 構造体への詰め替えだけを行います。

use std::panic::{AssertUnwindSafe, catch_unwind};

use esotereel_gui_lib::{
    EsotereelError, TimelineId,
    actions::{
        ActionDiagnostic, ActionInfo, AssetNavKind, ContainerChild, ContainerInfo, GuiHostEffect,
        HostCommand,
    },
    settings::Layer,
};

use crate::ffi::{
    array::FfiArray,
    project_files::CAssetRef,
    result::{FfiResult, FfiResultVoid, TypedResult},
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
    pub category: FfiOwnedString,
    pub default_key: FfiOwnedString,
    /// 現在のキー割り当て。未割り当てなら空文字列。
    pub key: FfiOwnedString,
    pub default_label: FfiOwnedString,
    pub default_category: FfiOwnedString,
    pub default_icon: FfiOwnedString,
    /// 上書き中フィールドのカンマ区切り。
    pub overridden_fields: FfiOwnedString,
    /// 実効 placements のカンマ区切り（コンテナパス）。
    pub placement_entries: FfiOwnedString,
    pub default_placement_entries: FfiOwnedString,
    pub group: FfiOwnedString,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiContainerInfo {
    pub id: FfiOwnedString,
    pub label: FfiOwnedString,
    pub parent: FfiOwnedString,
    pub weight: i64,
    pub group: FfiOwnedString,
    pub surface_root: bool,
}

impl From<&ContainerInfo> for FfiContainerInfo {
    fn from(info: &ContainerInfo) -> Self {
        Self {
            id: FfiOwnedString::from_string(info.id.clone()),
            label: FfiOwnedString::from_string(info.label.clone()),
            parent: FfiOwnedString::from_string(info.parent.clone()),
            weight: info.weight,
            group: FfiOwnedString::from_string(info.group.clone()),
            surface_root: info.surface_root,
        }
    }
}

impl FfiContainerInfo {
    fn empty() -> Self {
        Self {
            id: FfiOwnedString::from_string(String::new()),
            label: FfiOwnedString::from_string(String::new()),
            parent: FfiOwnedString::from_string(String::new()),
            weight: 0,
            group: FfiOwnedString::from_string(String::new()),
            surface_root: false,
        }
    }
}

/// コンテナ直下の子の種別
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FfiContainerChildKind {
    Container = 0,
    Action = 1,
}

/// コンテナ直下の子。読むフィールドは kind で決まる
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiContainerChild {
    pub kind: FfiContainerChildKind,
    pub container: FfiContainerInfo,
    pub action: FfiActionInfo,
}

impl From<&ContainerChild> for FfiContainerChild {
    fn from(child: &ContainerChild) -> Self {
        match child {
            ContainerChild::Container(info) => Self {
                kind: FfiContainerChildKind::Container,
                container: FfiContainerInfo::from(info),
                action: FfiActionInfo::empty(),
            },
            ContainerChild::Action(info) => Self {
                kind: FfiContainerChildKind::Action,
                container: FfiContainerInfo::empty(),
                action: FfiActionInfo::from(info),
            },
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiActionDiagnostic {
    pub id: FfiOwnedString,
    pub label: FfiOwnedString,
    /// 表示される配置のカンマ区切り。
    pub visible_in: FfiOwnedString,
    /// 理由の改行区切り。
    pub reasons: FfiOwnedString,
}

impl From<&ActionDiagnostic> for FfiActionDiagnostic {
    fn from(info: &ActionDiagnostic) -> Self {
        Self {
            id: FfiOwnedString::from_string(info.id.clone()),
            label: FfiOwnedString::from_string(info.label.clone()),
            visible_in: FfiOwnedString::from_string(info.visible_in.join(",")),
            reasons: FfiOwnedString::from_string(info.reasons.join("\n")),
        }
    }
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
            category: FfiOwnedString::from_string(info.category.clone()),
            default_key: FfiOwnedString::from_string(info.default_key.clone()),
            key: FfiOwnedString::from_string(info.key.clone()),
            default_label: FfiOwnedString::from_string(info.default_label.clone()),
            default_category: FfiOwnedString::from_string(info.default_category.clone()),
            default_icon: FfiOwnedString::from_string(info.default_icon.clone()),
            overridden_fields: FfiOwnedString::from_string(info.overridden_fields.join(",")),
            placement_entries: FfiOwnedString::from_string(info.placement_entries.join(",")),
            default_placement_entries: FfiOwnedString::from_string(
                info.default_placement_entries.join(","),
            ),
            group: FfiOwnedString::from_string(info.group.clone()),
        }
    }
}

impl FfiActionInfo {
    fn empty() -> Self {
        let empty = || FfiOwnedString::from_string(String::new());
        Self {
            id: empty(),
            label: empty(),
            tooltip: empty(),
            icon: empty(),
            action_type: empty(),
            placements: empty(),
            category: empty(),
            default_key: empty(),
            key: empty(),
            default_label: empty(),
            default_category: empty(),
            default_icon: empty(),
            overridden_fields: empty(),
            placement_entries: empty(),
            default_placement_entries: empty(),
            group: empty(),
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
    HostCommand = 5,
    Panel = 6,
}

/// パネル操作の種別です（`Panel` 効果でのみ意味を持ちます）。
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FfiPanelOperation {
    Open = 0,
    Close = 1,
    Toggle = 2,
}

impl From<esotereel_gui_lib::panels::PanelOperation> for FfiPanelOperation {
    fn from(operation: esotereel_gui_lib::panels::PanelOperation) -> Self {
        match operation {
            esotereel_gui_lib::panels::PanelOperation::Open => Self::Open,
            esotereel_gui_lib::panels::PanelOperation::Close => Self::Close,
            esotereel_gui_lib::panels::PanelOperation::Toggle => Self::Toggle,
        }
    }
}

/// ホストコマンドの種別です（`HostCommand` 効果でのみ意味を持ちます）。
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FfiHostCommand {
    OpenProject = 0,
    SaveProject = 1,
    SaveProjectAs = 2,
    AutosaveRecovery = 3,
    OpenSettings = 4,
    ResetWindowLayout = 5,
    NewWindow = 6,
    About = 7,
}

impl From<HostCommand> for FfiHostCommand {
    fn from(command: HostCommand) -> Self {
        match command {
            HostCommand::OpenProject => Self::OpenProject,
            HostCommand::SaveProject => Self::SaveProject,
            HostCommand::SaveProjectAs => Self::SaveProjectAs,
            HostCommand::AutosaveRecovery => Self::AutosaveRecovery,
            HostCommand::OpenSettings => Self::OpenSettings,
            HostCommand::ResetWindowLayout => Self::ResetWindowLayout,
            HostCommand::NewWindow => Self::NewWindow,
            HostCommand::About => Self::About,
        }
    }
}

/// アセットパネル表示移動の種別です（`AssetPanelNav` 効果でのみ
/// 意味を持ちます）。
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FfiAssetNavKind {
    Back = 0,
    Forward = 1,
    Up = 2,
    ToggleView = 3,
}

impl From<AssetNavKind> for FfiAssetNavKind {
    fn from(kind: AssetNavKind) -> Self {
        match kind {
            AssetNavKind::Back => Self::Back,
            AssetNavKind::Forward => Self::Forward,
            AssetNavKind::Up => Self::Up,
            AssetNavKind::ToggleView => Self::ToggleView,
        }
    }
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
    /// Panel 効果の操作種別（それ以外では Toggle）。
    pub operation: FfiPanelOperation,
    /// HostCommand 効果のコマンド種別（それ以外では OpenProject）。
    pub command: FfiHostCommand,
    /// AssetPanelNav 効果の移動種別（それ以外では Back）。
    pub nav_kind: FfiAssetNavKind,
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
                operation: FfiPanelOperation::Toggle,
                command: FfiHostCommand::OpenProject,
                nav_kind: FfiAssetNavKind::Back,
            },
            GuiHostEffect::TogglePlayback => Self {
                kind: FfiHostEffectKind::TogglePlayback,
                value: 0.0,
                id: FfiOwnedString::from_string(String::new()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
                operation: FfiPanelOperation::Toggle,
                command: FfiHostCommand::OpenProject,
                nav_kind: FfiAssetNavKind::Back,
            },
            GuiHostEffect::OpenPanel(id) => Self {
                kind: FfiHostEffectKind::OpenPanel,
                value: 0.0,
                id: FfiOwnedString::from_string(id.full().to_string()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
                operation: FfiPanelOperation::Toggle,
                command: FfiHostCommand::OpenProject,
                nav_kind: FfiAssetNavKind::Back,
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
                operation: FfiPanelOperation::Toggle,
                command: FfiHostCommand::OpenProject,
                nav_kind: FfiAssetNavKind::Back,
            },
            GuiHostEffect::AssetPanelNav(kind) => Self {
                kind: FfiHostEffectKind::AssetPanelNav,
                value: 0.0,
                id: FfiOwnedString::from_string(String::new()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
                operation: FfiPanelOperation::Toggle,
                command: FfiHostCommand::OpenProject,
                nav_kind: (*kind).into(),
            },
            GuiHostEffect::HostCommand(command) => Self {
                kind: FfiHostEffectKind::HostCommand,
                value: 0.0,
                id: FfiOwnedString::from_string(String::new()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
                operation: FfiPanelOperation::Toggle,
                command: (*command).into(),
                nav_kind: FfiAssetNavKind::Back,
            },
            GuiHostEffect::Panel {
                panel_id,
                operation,
            } => Self {
                kind: FfiHostEffectKind::Panel,
                value: 0.0,
                id: FfiOwnedString::from_string(panel_id.full().to_string()),
                timeline_id: 0,
                layer_id: 0,
                position: 0,
                operation: (*operation).into(),
                command: FfiHostCommand::OpenProject,
                nav_kind: FfiAssetNavKind::Back,
            },
        }
    }
}

/// アクション引数値の型タグ
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FfiArgValueKind {
    U64 = 0,
    I64 = 1,
    Bool = 2,
    String = 3,
    U64Array = 4,
    AssetRef = 5,
}

/// u64 配列の借用ビュー
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiU64ArrayView {
    pub ptr: *const u64,
    pub len: usize,
}

/// 引数値の中身。読むフィールドは kind で決まる
#[repr(C)]
#[derive(Clone, Copy)]
pub union FfiArgValueData {
    pub u64_value: u64,
    pub i64_value: i64,
    pub bool_value: bool,
    pub string_value: FfiStringView,
    pub u64_array_value: FfiU64ArrayView,
    pub asset_ref_value: CAssetRef,
}

/// 型タグ付き引数値。文字列へ潰さず型のまま運ぶ
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiArgValue {
    pub kind: FfiArgValueKind,
    pub data: FfiArgValueData,
}

/// 名前と値の組。配列で渡し、名前は語彙申告名と照合
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiActionArg {
    pub name: FfiStringView,
    pub value: FfiArgValue,
}

/// キー実行の結果です。割り当てが無ければ `handled` が false です。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FfiKeyExecution {
    pub handled: bool,
    pub effects: FfiArray<FfiHostEffect>,
}

fn arg_kind_error(name: &str) -> EsotereelError {
    EsotereelError::InvalidInput(format!("action arg `{name}` has wrong value kind"))
}

/// 名前と値の配列 → ActionInvocation。未知の名前・重複・型違いはエラー
fn invocation(
    timeline_id: TimelineId,
    args: *const FfiActionArg,
    args_len: usize,
    trigger: FfiStringView,
) -> Result<esotereel_gui_lib::actions::ActionInvocationExport, EsotereelError> {
    let args: &[FfiActionArg] = if args.is_null() || args_len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(args, args_len) }
    };
    let mut invocation = esotereel_gui_lib::actions::ActionInvocationExport {
        timeline_id,
        trigger: trigger.as_str()?.to_string(),
        ..Default::default()
    };
    let mut seen: Vec<&str> = Vec::new();
    for arg in args {
        let name = arg.name.as_str()?;
        if seen.contains(&name) {
            return Err(EsotereelError::InvalidInput(format!(
                "duplicate action arg `{name}`"
            )));
        }
        seen.push(name);
        let value = &arg.value;
        // SAFETY: kind に対応するフィールドだけ読む
        match name {
            "clip" => {
                if value.kind != FfiArgValueKind::U64 {
                    return Err(arg_kind_error(name));
                }
                if seen.contains(&"clips") {
                    return Err(EsotereelError::InvalidInput(
                        "action args `clip` and `clips` conflict".to_string(),
                    ));
                }
                invocation.clip_ids = vec![unsafe { value.data.u64_value }];
            }
            "clips" => {
                if value.kind != FfiArgValueKind::U64Array {
                    return Err(arg_kind_error(name));
                }
                if seen.contains(&"clip") {
                    return Err(EsotereelError::InvalidInput(
                        "action args `clip` and `clips` conflict".to_string(),
                    ));
                }
                let view = unsafe { value.data.u64_array_value };
                invocation.clip_ids = if view.ptr.is_null() || view.len == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(view.ptr, view.len) }.to_vec()
                };
            }
            "layer" => {
                if value.kind != FfiArgValueKind::U64 {
                    return Err(arg_kind_error(name));
                }
                invocation.layer_id = Some(unsafe { value.data.u64_value });
            }
            "parent_folder" => {
                if value.kind != FfiArgValueKind::U64 {
                    return Err(arg_kind_error(name));
                }
                invocation.parent_folder_id = Some(unsafe { value.data.u64_value });
            }
            "insert_index" => {
                if value.kind != FfiArgValueKind::U64 {
                    return Err(arg_kind_error(name));
                }
                invocation.insert_index = Some(unsafe { value.data.u64_value });
            }
            "time" => {
                if value.kind != FfiArgValueKind::I64 {
                    return Err(arg_kind_error(name));
                }
                invocation.tick = Some(unsafe { value.data.i64_value });
            }
            "asset" => {
                if value.kind != FfiArgValueKind::AssetRef {
                    return Err(arg_kind_error(name));
                }
                invocation.asset_id = Some(unsafe { value.data.asset_ref_value }.into());
            }
            "folder" => {
                if value.kind != FfiArgValueKind::String {
                    return Err(arg_kind_error(name));
                }
                invocation.asset_folder =
                    Some(unsafe { value.data.string_value }.as_str()?.to_string());
            }
            "name" => {
                if value.kind != FfiArgValueKind::String {
                    return Err(arg_kind_error(name));
                }
                invocation.name = Some(unsafe { value.data.string_value }.as_str()?.to_string());
            }
            "path" => {
                if value.kind != FfiArgValueKind::String {
                    return Err(arg_kind_error(name));
                }
                invocation.path = Some(unsafe { value.data.string_value }.as_str()?.to_string());
            }
            "dest_folder" => {
                if value.kind != FfiArgValueKind::String {
                    return Err(arg_kind_error(name));
                }
                invocation.dest_folder =
                    Some(unsafe { value.data.string_value }.as_str()?.to_string());
            }
            "include_assets" => {
                if value.kind != FfiArgValueKind::Bool {
                    return Err(arg_kind_error(name));
                }
                invocation.include_assets = Some(unsafe { value.data.bool_value });
            }
            other => {
                return Err(EsotereelError::InvalidInput(format!(
                    "unknown action arg `{other}`"
                )));
            }
        }
    }
    Ok(invocation)
}

/// container が空文字列なら全アクション、そうでなければその
/// コンテナ直下のアクションを順序解決して返す。`tags` は文脈タグ名列
#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_list(
    ptr_state: *const ClientStateHandle,
    container: FfiStringView,
    tags: *const FfiStringView,
    tags_len: usize,
) -> FfiResult<FfiArray<FfiActionInfo>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        container: FfiStringView,
        tags: *const FfiStringView,
        tags_len: usize,
    ) -> Result<FfiArray<FfiActionInfo>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let state = &*state;
        let container = container.as_str()?;
        let views: &[FfiStringView] = if tags.is_null() || tags_len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(tags, tags_len) }
        };
        let tags = views
            .iter()
            .map(|view| view.as_str().map(str::to_string))
            .collect::<Result<Vec<_>, _>>()?;
        let infos = if container.is_empty() {
            state.actions_all()?
        } else {
            state.actions_for_container(container, &tags)?
        };
        Ok(FfiArray::from_vec(
            infos.iter().map(FfiActionInfo::from).collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, container, tags, tags_len)
    })) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// サブツリー全体のアクションを平らに返す（ツールバー／ナビバー用）
#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_list_subtree(
    ptr_state: *const ClientStateHandle,
    container: FfiStringView,
    tags: *const FfiStringView,
    tags_len: usize,
) -> FfiResult<FfiArray<FfiActionInfo>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        container: FfiStringView,
        tags: *const FfiStringView,
        tags_len: usize,
    ) -> Result<FfiArray<FfiActionInfo>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let tags = string_views(tags, tags_len)?;
        Ok(FfiArray::from_vec(
            state
                .actions_for_container_subtree(container.as_str()?, &tags)?
                .iter()
                .map(FfiActionInfo::from)
                .collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, container, tags, tags_len)
    })) {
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
    ) -> Result<FfiArray<FfiPanelInfo>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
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
    ) -> Result<FfiArray<FfiOwnedString>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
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

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_execute(
    ptr_state: *const ClientStateHandle,
    action_id: FfiStringView,
    timeline_id: TimelineId,
    args: *const FfiActionArg,
    args_len: usize,
    trigger: FfiStringView,
) -> FfiResult<FfiArray<FfiHostEffect>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        action_id: FfiStringView,
        invocation: esotereel_gui_lib::actions::ActionInvocationExport,
    ) -> Result<FfiArray<FfiHostEffect>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let state = &*state;
        let effects = state.actions_execute(action_id.as_str()?, invocation)?;
        Ok(FfiArray::from_vec(
            effects.iter().map(FfiHostEffect::from).collect(),
        ))
    }
    let invocation = match invocation(timeline_id, args, args_len, trigger) {
        Ok(invocation) => invocation,
        Err(e) => return FfiResult::err(e),
    };
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, action_id, invocation))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_execute_key(
    ptr_state: *const ClientStateHandle,
    key: FfiStringView,
    timeline_id: TimelineId,
    args: *const FfiActionArg,
    args_len: usize,
    trigger: FfiStringView,
) -> FfiResult<FfiKeyExecution> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        key: FfiStringView,
        invocation: esotereel_gui_lib::actions::ActionInvocationExport,
    ) -> Result<FfiKeyExecution, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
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
    let invocation = match invocation(timeline_id, args, args_len, trigger) {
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
    container: FfiStringView,
    ids: *const FfiStringView,
    ids_len: usize,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        container: FfiStringView,
        ids: *const FfiStringView,
        ids_len: usize,
    ) -> Result<(), EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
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
        state.actions_set_layout(Layer::from_index(layer).typed()?, container.as_str()?, ids)
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, layer, container, ids, ids_len)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_reset_layout(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    container: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        container: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .actions_reset_layout(Layer::from_index(layer).typed()?, container.as_str()?)
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer, container))) {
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
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.actions_set_keybinding(
            Layer::from_index(layer).typed()?,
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
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?
            .actions_reset_keybinding(Layer::from_index(layer).typed()?, action_id.as_str()?)
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, layer, action_id))) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

fn string_views(
    tags: *const FfiStringView,
    tags_len: usize,
) -> Result<Vec<String>, EsotereelError> {
    let views: &[FfiStringView] = if tags.is_null() || tags_len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(tags, tags_len) }
    };
    views
        .iter()
        .map(|view| view.as_str().map(str::to_string))
        .collect()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_containers(
    ptr_state: *const ClientStateHandle,
) -> FfiResult<FfiArray<FfiContainerInfo>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
    ) -> Result<FfiArray<FfiContainerInfo>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        Ok(FfiArray::from_vec(
            state
                .actions_containers()?
                .iter()
                .map(FfiContainerInfo::from)
                .collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

/// コンテナ直下の子（子コンテナ＋アクション）。container 空はルート群
#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_container_children(
    ptr_state: *const ClientStateHandle,
    container: FfiStringView,
    tags: *const FfiStringView,
    tags_len: usize,
) -> FfiResult<FfiArray<FfiContainerChild>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        container: FfiStringView,
        tags: *const FfiStringView,
        tags_len: usize,
    ) -> Result<FfiArray<FfiContainerChild>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let tags = string_views(tags, tags_len)?;
        Ok(FfiArray::from_vec(
            state
                .actions_container_children(container.as_str()?, &tags)?
                .iter()
                .map(FfiContainerChild::from)
                .collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, container, tags, tags_len)
    })) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_set_override(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    action_id: FfiStringView,
    field: FfiStringView,
    value: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        action_id: FfiStringView,
        field: FfiStringView,
        value: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.actions_set_override(
            Layer::from_index(layer).typed()?,
            action_id.as_str()?,
            field.as_str()?,
            value.as_str()?,
        )
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, layer, action_id, field, value)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_reset_override(
    ptr_state: *const ClientStateHandle,
    layer: u8,
    action_id: FfiStringView,
    field: FfiStringView,
) -> FfiResultVoid {
    fn inner(
        ptr_state: *const ClientStateHandle,
        layer: u8,
        action_id: FfiStringView,
        field: FfiStringView,
    ) -> Result<(), EsotereelError> {
        ClientStateHandle::checked_from_ptr(ptr_state)?.actions_reset_override(
            Layer::from_index(layer).typed()?,
            action_id.as_str()?,
            field.as_str()?,
        )
    }
    match catch_unwind(AssertUnwindSafe(|| {
        inner(ptr_state, layer, action_id, field)
    })) {
        Ok(r) => FfiResultVoid::from_result(r),
        Err(panic) => FfiResultVoid::err_panic(panic),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn actions_diagnostics(
    ptr_state: *const ClientStateHandle,
    tags: *const FfiStringView,
    tags_len: usize,
) -> FfiResult<FfiArray<FfiActionDiagnostic>> {
    fn inner(
        ptr_state: *const ClientStateHandle,
        tags: *const FfiStringView,
        tags_len: usize,
    ) -> Result<FfiArray<FfiActionDiagnostic>, EsotereelError> {
        let state = ClientStateHandle::checked_from_ptr(ptr_state)?;
        let tags = string_views(tags, tags_len)?;
        Ok(FfiArray::from_vec(
            state
                .actions_diagnostics(&tags)?
                .iter()
                .map(FfiActionDiagnostic::from)
                .collect(),
        ))
    }
    match catch_unwind(AssertUnwindSafe(|| inner(ptr_state, tags, tags_len))) {
        Ok(Ok(v)) => FfiResult::ok(v),
        Ok(Err(e)) => FfiResult::err(e),
        Err(panic) => FfiResult::err_panic(panic),
    }
}
