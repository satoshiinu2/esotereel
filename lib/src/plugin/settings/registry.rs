//! 設定キーのレジストリです（宣言＋スコープ＋層）。
//!
//! 組み込みキー（`declared_keys`）とプラグインのキーを1つのレジストリに
//! 載せます。値の型はクリッププロパティと同じ `FieldValue` です。
//! プラグインのキーはスコープを明示的に宣言しなければなりません。
//!
//! 層解決は既定値（コード内蔵）＜ ユーザー設定 ＜ プロジェクト設定で、
//! スコープ外の層にある値は無視します。設定はクライアントだけのもので、
//! サーバー層はありません。
//!
//! キーはドットキー（`chunk.unload_after_secs`）と名前空間付きキー
//! （`core:clip.canvas_width`）の両方を扱います。

use crate::plugin::property::value::{FieldTypeKind, FieldValue};
use crate::project::chunk::CHUNK_TICKS;

/// キーがどのスコープで設定できるかの宣言です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingScope {
    /// ユーザー設定でのみ設定できます。プロジェクト側の値は無視します。
    UserOnly,
    /// プロジェクト設定でのみ設定できます。
    /// ユーザー側の値は無視します。
    ProjectOnly,
    /// どの層でも設定でき、後の層が前の層を上書きします。
    Overridable,
}

impl SettingScope {
    /// TOML に書く文字列（`user_only` 等）からパースします。
    pub fn from_str(text: &str) -> anyhow::Result<Self> {
        match text {
            "user_only" => Ok(SettingScope::UserOnly),
            "project_only" => Ok(SettingScope::ProjectOnly),
            "overridable" => Ok(SettingScope::Overridable),
            other => anyhow::bail!(
                "invalid setting scope `{other}`: expected user_only, project_only or overridable"
            ),
        }
    }
}

/// 層（どのファイルから読んだ値か）。設定はクライアントだけのものなので
/// ユーザー層とプロジェクト層の2層です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    User,
    Project,
}

impl SettingScope {
    /// この層がこのスコープのキーを設定できるかどうか。
    pub fn allows(self, layer: Layer) -> bool {
        match (self, layer) {
            (SettingScope::UserOnly, Layer::User) => true,
            (SettingScope::ProjectOnly, Layer::Project) => true,
            (SettingScope::Overridable, _) => true,
            _ => false,
        }
    }
}

/// 宣言済みキー1件の情報です（レジストリの1行）。
///
/// 組み込みキーは `declared_keys()` が宣言し、プラグインのキーは
/// `SettingsStore` が `PropertySchema` から変換して追加します。
#[derive(Debug, Clone)]
pub struct SettingKeyInfo {
    /// キー文字列。ドットキー（`chunk.unload_after_secs`）か
    /// 名前空間付きキー（`core:clip.canvas_width`）。
    pub key: String,
    /// このキーが設定できるスコープ。
    pub scope: SettingScope,
    /// 値の型。
    pub kind: FieldTypeKind,
    /// 既定値。`chunk.width_ticks` のように「未設定」が既定のキーは `None`。
    pub default_value: Option<FieldValue>,
    /// 表示用のカテゴリ（`SettingsDialog` が表示に使う）。
    pub category: Vec<String>,
    /// 表示用のラベル。
    pub label: String,
    /// `core:log.level` のように、層ファイルではなく別ファイル
    /// （PreBootstrapSettings）で永続化するキー。
    pub core_backed: bool,
}

impl SettingKeyInfo {
    /// 名前空間付きキー（`:` を含む）かどうか。
    pub fn is_namespaced(&self) -> bool {
        self.key.contains(':')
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

/// 宣言済みの全組み込みキーを返します。
pub fn declared_keys() -> Vec<SettingKeyInfo> {
    vec![
        SettingKeyInfo {
            key: "chunk.default_width_ticks".to_string(),
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: None,
                max: None,
            },
            default_value: Some(FieldValue::Int(CHUNK_TICKS)),
            category: vec!["Chunk".to_string()],
            label: "Default chunk width (ticks)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "chunk.width_ticks".to_string(),
            scope: SettingScope::ProjectOnly,
            kind: FieldTypeKind::Int {
                min: None,
                max: None,
            },
            default_value: None,
            category: vec!["Chunk".to_string()],
            label: "Chunk width for next save (ticks)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "chunk.unload_after_secs".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(600)),
            category: vec!["Chunk".to_string()],
            label: "Unload idle chunks after (seconds)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "chunk.keep_frequently_used".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Bool,
            default_value: Some(FieldValue::Bool(true)),
            category: vec!["Chunk".to_string()],
            label: "Keep frequently used chunks loaded".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "autosave.interval_secs".to_string(),
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(300)),
            category: vec!["Autosave".to_string()],
            label: "Autosave interval (seconds)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "autosave.generations".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(5)),
            category: vec!["Autosave".to_string()],
            label: "Autosave generations kept".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "autosave.max_total_bytes".to_string(),
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Int {
                min: Some(0),
                max: None,
            },
            default_value: Some(FieldValue::Int(1024 * 1024 * 1024)),
            category: vec!["Autosave".to_string()],
            label: "Autosave total size limit (bytes)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:clip.canvas_width".to_string(),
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
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:clip.canvas_height".to_string(),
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
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:preview.quality_percent".to_string(),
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
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:log.level".to_string(),
            scope: SettingScope::UserOnly,
            kind: log_level_kind(),
            default_value: Some(FieldValue::Enum("Info".to_string())),
            category: vec!["Core".to_string(), "Logging".to_string()],
            label: "Default Log Level".to_string(),
            core_backed: true,
        },
        SettingKeyInfo {
            key: "core:log.filters".to_string(),
            scope: SettingScope::UserOnly,
            kind: FieldTypeKind::Map {
                value_kind: Box::new(log_level_kind()),
                known_keys: None,
            },
            default_value: Some(FieldValue::Map(Default::default())),
            category: vec!["Core".to_string(), "Logging".to_string()],
            label: "Log ID Filters".to_string(),
            core_backed: true,
        },
        SettingKeyInfo {
            // 素材判別のユーザー上書き。式（accepts と同じ言語）→ kind ID。
            // 判別はサーバー（core）が行うため、core が読める組み込みキー
            // として宣言し、プロジェクト層でも効く Overridable にする。
            // GUI の設定ダイアログでは Map 型は読み取り専用表示のため、
            // 当面は settings.toml の手書きで設定する。
            key: "core:media.kind_overrides".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Map {
                value_kind: Box::new(FieldTypeKind::String),
                known_keys: None,
            },
            default_value: Some(FieldValue::Map(Default::default())),
            category: vec!["Clip".to_string()],
            label: "Media kind overrides".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            // 判別同点時の kind の並び順（kind ID の配列、前に書いた方が優先）。
            // 設定に無い kind は設定にある kind の後ろで、さらに同点なら登録順。
            key: "core:media.kind_order".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Clip".to_string()],
            label: "Media kind order".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "clip.drop_fit_to_screen".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Bool,
            default_value: Some(FieldValue::Bool(false)),
            category: vec!["Clip".to_string()],
            label: "Fit dropped clips to screen".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:actions.keybindings".to_string(),
            // アクション id -> キー割り当て（空文字列で割り当て解除）。
            // 既定キーは actions.toml 側の default_key が持ち、ここは上書きだけ。
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Map {
                value_kind: Box::new(FieldTypeKind::String),
                known_keys: None,
            },
            default_value: Some(FieldValue::Map(Default::default())),
            category: vec!["Actions".to_string()],
            label: "Action keybindings (action id -> key)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:actions.layout.timeline_toolbar".to_string(),
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (timeline_toolbar)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:actions.layout.top_toolbar".to_string(),
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (top_toolbar)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:actions.layout.timeline_context".to_string(),
            // 表示するアクション id の並び。未設定なら登録順で全部表示。
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (timeline_context)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:actions.layout.assets_context".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (assets_context)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "core:actions.layout.assets_nav".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Array {
                item_kind: Box::new(FieldTypeKind::String),
            },
            default_value: None,
            category: vec!["Actions".to_string()],
            label: "Action layout (assets_nav)".to_string(),
            core_backed: false,
        },
    ]
}
