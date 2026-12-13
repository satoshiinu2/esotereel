use crate::{
    plugin::{
        NamespacedID,
        property::value::{FieldTypeKind, FieldValue},
        settings::{SettingKeyInfo, SettingScope},
    },
    project::chunk::CHUNK_TICKS,
};

const CORE_NAMESPACE: &str = "core";
const CHUNK_DEFAULT_WIDTH_TICKS: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "chunk.default_width_ticks");

const CHUNK_WIDTH_TICKS: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "chunk.width_ticks");

const CHUNK_UNLOAD_AFTER_SECS: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "chunk.unload_after_secs");

const CHUNK_KEEP_FREQUENTLY_USED: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "chunk.keep_frequently_used");

const AUTOSAVE_INTERVAL_SECS: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "autosave.interval_secs");

const AUTOSAVE_GENERATIONS: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "autosave.generations");

const AUTOSAVE_MAX_TOTAL_BYTES: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "autosave.max_total_bytes");

const CLIP_CANVAS_WIDTH: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "clip.canvas_width");

const CLIP_CANVAS_HEIGHT: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "clip.canvas_height");

const PREVIEW_QUALITY_PERCENT: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "preview.quality_percent");

const LOG_LEVEL: NamespacedID = NamespacedID::new_or_panic(CORE_NAMESPACE, "log.level");

const LOG_FILTERS: NamespacedID = NamespacedID::new_or_panic(CORE_NAMESPACE, "log.filters");

const CLIP_DROP_FIT_TO_SCREEN: NamespacedID =
    NamespacedID::new_or_panic(CORE_NAMESPACE, "clip.drop_fit_to_screen");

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
            key: PREVIEW_QUALITY_PERCENT,
            // プレビュー専用の描画解像度倍率（%）。エクスポートや
            // 最終出力には影響しない。プレビュー表示専用なので UserOnly。
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: Some(1),
                max: Some(100),
            },
            default_value: Some(FieldValue::Int(100)),
            category: vec!["Preview".to_string()],
            label: "Preview quality (%)".to_string(),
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
            key: CLIP_DROP_FIT_TO_SCREEN,
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Bool,
            default_value: Some(FieldValue::Bool(false)),
            category: vec!["Clip".to_string()],
            label: "Fit dropped clips to screen".to_string(),
            prebootstraped: false,
        },
    ]
}

fn log_level_kind() -> FieldTypeKind {
    FieldTypeKind::Enum {
        options: ["Off", "Error", "Warn", "Info", "Debug", "Trace"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    }
}
