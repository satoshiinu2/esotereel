use crate::{
    plugin::{
        NamespacedID,
        property::value::{FieldTypeKind, FieldValue},
        settings::{SettingKeyInfo, SettingScope},
    },
    project::chunk::CHUNK_TICKS,
};

/// 組み込み設定キーの識別子です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinSetting {
    ChunkDefaultWidthTicks,
    ChunkWidthTicks,
    ChunkUnloadAfterSecs,
    ChunkKeepFrequentlyUsed,
    AutosaveIntervalSecs,
    AutosaveGenerations,
    AutosaveMaxTotalBytes,
    ClipCanvasWidth,
    ClipCanvasHeight,
    PreviewQualityPercent,
    LogLevel,
    LogFilters,
    ClipDropFitToScreen,
}

impl BuiltinSetting {
    pub fn local_id(self) -> &'static str {
        match self {
            Self::ChunkDefaultWidthTicks => "chunk.default_width_ticks",
            Self::ChunkWidthTicks => "chunk.width_ticks",
            Self::ChunkUnloadAfterSecs => "chunk.unload_after_secs",
            Self::ChunkKeepFrequentlyUsed => "chunk.keep_frequently_used",
            Self::AutosaveIntervalSecs => "autosave.interval_secs",
            Self::AutosaveGenerations => "autosave.generations",
            Self::AutosaveMaxTotalBytes => "autosave.max_total_bytes",
            Self::ClipCanvasWidth => "clip.canvas_width",
            Self::ClipCanvasHeight => "clip.canvas_height",
            Self::PreviewQualityPercent => "preview.quality_percent",
            Self::LogLevel => "log.level",
            Self::LogFilters => "log.filters",
            Self::ClipDropFitToScreen => "clip.drop_fit_to_screen",
        }
    }
}

/// 宣言済みの全組み込みキーを返します。
pub fn declared_keys() -> Vec<SettingKeyInfo> {
    vec![
        SettingKeyInfo {
            key: NamespacedID::new("core", "chunk.default_width_ticks").unwrap(),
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
            key: NamespacedID::new("core", "chunk.width_ticks").unwrap(),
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
            key: NamespacedID::new("core", "chunk.unload_after_secs").unwrap(),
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
            key: NamespacedID::new("core", "chunk.keep_frequently_used").unwrap(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Bool,
            default_value: Some(FieldValue::Bool(true)),
            category: vec!["Chunk".to_string()],
            label: "Keep frequently used chunks loaded".to_string(),
            prebootstraped: false,
        },
        SettingKeyInfo {
            key: NamespacedID::new("core", "autosave.interval_secs").unwrap(),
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
            key: NamespacedID::new("core", "autosave.generations").unwrap(),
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
            key: NamespacedID::new("core", "autosave.max_total_bytes").unwrap(),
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
            key: NamespacedID::new("core", "clip.canvas_width").unwrap(),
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
            key: NamespacedID::new("core", "clip.canvas_height").unwrap(),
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
            key: NamespacedID::new("core", "preview.quality_percent").unwrap(),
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
            key: NamespacedID::new("core", "log.level").unwrap(),
            scope: SettingScope::UserOnly,
            kind: log_level_kind(),
            default_value: Some(FieldValue::Enum("Info".to_string())),
            category: vec!["Core".to_string(), "Logging".to_string()],
            label: "Default Log Level".to_string(),
            prebootstraped: true,
        },
        SettingKeyInfo {
            key: NamespacedID::new("core", "log.filters").unwrap(),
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
            key: NamespacedID::new("core", "clip.drop_fit_to_screen").unwrap(),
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
