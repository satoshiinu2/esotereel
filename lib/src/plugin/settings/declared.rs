use crate::{
    namespaced_id,
    plugin::{
        NamespacedID,
        property::value::{FieldTypeKind, FieldValue},
        settings::{SettingKeyInfo, SettingScope},
    },
    project::chunk::CHUNK_TICKS,
};

const CORE_NAMESPACE: &str = "core";
pub const CHUNK_DEFAULT_WIDTH_TICKS: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "chunk.default_width_ticks");

pub const CHUNK_WIDTH_TICKS: NamespacedID = namespaced_id!(CORE_NAMESPACE, "chunk.width_ticks");

pub const CHUNK_UNLOAD_AFTER_SECS: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "chunk.unload_after_secs");

pub const CHUNK_KEEP_FREQUENTLY_USED: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "chunk.keep_frequently_used");

pub const AUTOSAVE_INTERVAL_SECS: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "autosave.interval_secs");

pub const AUTOSAVE_GENERATIONS: NamespacedID = namespaced_id!(CORE_NAMESPACE, "autosave.generations");

pub const AUTOSAVE_MAX_TOTAL_BYTES: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "autosave.max_total_bytes");

pub const CLIP_CANVAS_WIDTH: NamespacedID = namespaced_id!(CORE_NAMESPACE, "clip.canvas_width");

pub const CLIP_CANVAS_HEIGHT: NamespacedID = namespaced_id!(CORE_NAMESPACE, "clip.canvas_height");

pub const PREVIEW_QUALITY: NamespacedID = namespaced_id!(CORE_NAMESPACE, "preview.quality");

pub const LOG_LEVEL: NamespacedID = namespaced_id!(CORE_NAMESPACE, "log.level");

pub const LOG_FILTERS: NamespacedID = namespaced_id!(CORE_NAMESPACE, "log.filters");

pub const UI_THEME: NamespacedID = namespaced_id!(CORE_NAMESPACE, "ui.theme");

pub const CLIP_DROP_FIT_TO_SCREEN: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "clip.drop_fit_to_screen");

pub const MEDIA_KIND_OVERRIDES: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "media.kind_overrides");

pub const MEDIA_KIND_ORDER: NamespacedID = namespaced_id!(CORE_NAMESPACE, "media.kind_order");

pub const ACTIONS_KEYBINDINGS: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "actions.keybindings");

pub const ACTIONS_LAYOUT_TIMELINE_TOOLBAR: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "actions.layout.timeline_toolbar");

pub const ACTIONS_LAYOUT_TOP_TOOLBAR: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "actions.layout.top_toolbar");

pub const ACTIONS_LAYOUT_TIMELINE_CONTEXT: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "actions.layout.timeline_context");

pub const ACTIONS_LAYOUT_ASSETS_CONTEXT: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "actions.layout.assets_context");

pub const ACTIONS_LAYOUT_ASSETS_NAV: NamespacedID =
    namespaced_id!(CORE_NAMESPACE, "actions.layout.assets_nav");

/// placement 名から `core:actions.layout.<placement>` キーを作ります。
pub fn actions_layout_key(placement: &str) -> NamespacedID {
    NamespacedID::new(CORE_NAMESPACE, &format!("actions.layout.{placement}"))
        .expect("placement names are valid id parts")
}

/// 宣言済みの全組み込みキーを返します。
pub fn declared_keys() -> Vec<SettingKeyInfo> {
    vec![
        SettingKeyInfo {
            key: CHUNK_DEFAULT_WIDTH_TICKS,
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: None,
                max: None,
            },
            default_value: Some(FieldValue::Int(CHUNK_TICKS)),
            category: vec!["Chunk".to_string()],
            label: "Default chunk width (ticks)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: CHUNK_WIDTH_TICKS,
            scope: SettingScope::ProjectOnly,
            kind: FieldTypeKind::Int {
                min: None,
                max: None,
            },
            default_value: None,
            category: vec!["Chunk".to_string()],
            label: "Chunk width for next save (ticks)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: CHUNK_UNLOAD_AFTER_SECS,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(600)),
            category: vec!["Chunk".to_string()],
            label: "Unload idle chunks after (seconds)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: CHUNK_KEEP_FREQUENTLY_USED,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Bool,
            default_value: Some(FieldValue::Bool(true)),
            category: vec!["Chunk".to_string()],
            label: "Keep frequently used chunks loaded".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: AUTOSAVE_INTERVAL_SECS,
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(300)),
            category: vec!["Autosave".to_string()],
            label: "Autosave interval (seconds)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: AUTOSAVE_GENERATIONS,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(5)),
            category: vec!["Autosave".to_string()],
            label: "Autosave generations kept".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: AUTOSAVE_MAX_TOTAL_BYTES,
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(1024 * 1024 * 1024)),
            category: vec!["Autosave".to_string()],
            label: "Autosave total size limit (bytes)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: CLIP_CANVAS_WIDTH,
            // プロジェクトごとの値で、設定は新規プロジェクト作成時の初期値だけに使う
            // （chunk.default_width_ticks と同じ位置づけ）。
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: Some(1),
                max: None,
            },
            default_value: Some(FieldValue::Int(1920)),
            category: vec!["Clip".to_string()],
            label: "Canvas width (pixels)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: CLIP_CANVAS_HEIGHT,
            // プロジェクトごとの値で、設定は新規プロジェクト作成時の初期値だけに使う
            // （chunk.default_width_ticks と同じ位置づけ）。
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: Some(1),
                max: None,
            },
            default_value: Some(FieldValue::Int(1080)),
            category: vec!["Clip".to_string()],
            label: "Canvas height (pixels)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: PREVIEW_QUALITY,
            // プレビュー専用の描画解像度（Full/Half/Quarter）。エクスポートや
            // 最終出力には影響しない。プレビュー表示専用なので UserOnly。
            scope: SettingScope::UserOnly,
            kind: preview_quality_kind(),
            default_value: Some(FieldValue::Enum("Full".to_string())),
            category: vec!["Preview".to_string()],
            label: "Preview quality".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: LOG_LEVEL,
            scope: SettingScope::UserOnly,
            kind: log_level_kind(),
            default_value: Some(FieldValue::Enum("Info".to_string())),
            category: vec!["Core".to_string(), "Logging".to_string()],
            label: "Default Log Level".to_string(),
            prebootstraped: true,
        },
        SettingKeyInfo {
            key: LOG_FILTERS,
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Map {
                value_kind: Box::new(log_level_kind()),
                known_keys: None,
            },
            default_value: Some(FieldValue::Map(Default::default())),
            category: vec!["Core".to_string(), "Logging".to_string()],
            label: "Log ID Filters".to_string(),
            prebootstraped: true,
        },
        SettingKeyInfo {
            // テーマ選択は起動前に読む必要があるため、層ファイルではなく
            // PreBootstrapSettings（prebootstrap.toml）で永続化する。
            key: UI_THEME,
            scope: SettingScope::UserOnly,
            kind: theme_kind(),
            default_value: Some(FieldValue::Enum("System".to_string())),
            category: vec!["Core".to_string(), "Appearance".to_string()],
            label: "Theme".to_string(),
            prebootstraped: true,
        },
        SettingKeyInfo {
            key: CLIP_DROP_FIT_TO_SCREEN,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Bool,
            default_value: Some(FieldValue::Bool(false)),
            category: vec!["Clip".to_string()],
            label: "Fit dropped clips to screen".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // 素材判別のユーザー上書き。式（accepts と同じ言語）→ kind ID。
            // 判別はサーバー（core）が行うため、core が読める組み込みキー
            // として宣言し、プロジェクト層でも効く Overridable にする。
            // GUI の設定ダイアログでは Map 型は読み取り専用表示のため、
            // 当面は settings.toml の手書きで設定する。
            key: MEDIA_KIND_OVERRIDES,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Map {
                value_kind: Box::new(FieldTypeKind::String),
                known_keys: None,
            },
            default_value: Some(FieldValue::Map(Default::default())),
            category: vec!["Clip".to_string()],
            label: "Media kind overrides".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // 判別同点時の kind の並び順（kind ID の配列、前に書いた方が優先）。
            // 設定に無い kind は設定にある kind の後ろで、さらに同点なら登録順。
            key: MEDIA_KIND_ORDER,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Clip".to_string()],
            label: "Media kind order".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // アクション id -> キー割り当て（空文字列で割り当て解除）。
            // 既定キーは actions.toml 側の default_key が持ち、ここは上書きだけ。
            key: ACTIONS_KEYBINDINGS,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Map {
                value_kind: Box::new(FieldTypeKind::String),
                known_keys: None,
            },
            default_value: Some(FieldValue::Map(Default::default())),
            category: vec!["Actions".to_string()],
            label: "Action keybindings (action id -> key)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            key: ACTIONS_LAYOUT_TIMELINE_TOOLBAR,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (timeline_toolbar)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            key: ACTIONS_LAYOUT_TOP_TOOLBAR,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (top_toolbar)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            key: ACTIONS_LAYOUT_TIMELINE_CONTEXT,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (timeline_context)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            key: ACTIONS_LAYOUT_ASSETS_CONTEXT,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (assets_context)".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            key: ACTIONS_LAYOUT_ASSETS_NAV,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (assets_nav)".to_string(),
            prebootstraped: false,
        },
    ]
}

fn preview_quality_kind() -> FieldTypeKind {
    FieldTypeKind::Enum {
        options: ["Full", "Half", "Quarter"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    }
}

fn theme_kind() -> FieldTypeKind {
    FieldTypeKind::Enum {
        options: ["Light", "Dark", "System"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    }
}

fn log_level_kind() -> FieldTypeKind {
    FieldTypeKind::Enum {
        options: ["Off", "Error", "Warn", "Info", "Debug", "Trace"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    }
}
