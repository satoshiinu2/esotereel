//! アプリ設定です。VS Code 式の階層設定です。
//!
//! 設定はクライアントだけのもので、サーバー層はありません。
//! 解決順は既定値（コード内蔵）＜ ユーザー設定 ＜ プロジェクト設定です。
//! 形式は TOML で、未知のキーは無視します（警告ログに残します）。
//!
//! - ユーザー設定: `config_dir` の `settings.toml`。
//! - プロジェクト設定: プロジェクトフォルダ内の `settings.toml`。
//!
//! キーはそれぞれ、どのスコープで設定できるかを宣言します
//! （`SettingScope` を参照）。スコープ外の層にある値は無視します。
//!
//! キーはドットキー（`chunk.unload_after_secs`）と名前空間付きキー
//! （`core:clip.canvas_width`）の両方を扱います。ドットキーは TOML 内で
//! `[section]`＋`leaf` として読み書きし、名前空間付きキーは引用符付き
//! フラットキー（`"core:clip.canvas_width" = 1920`）として読み書きします。
//! 名前空間付きキーをドットで割ってセクション化してはいけません
//! （`[core:clip]` は不正な TOML になるため）。
//!
//! 値の型はクリッププロパティと同じ `FieldValue` です。宣言済みキーの一覧
//! （`declared_keys`）がレジストリで、プラグインの設定スキーマもここに
//! 載ります（`SettingsStore` が `PropertySchema` から変換して追加する）。
//! プラグインのキーはスコープを明示的に宣言しなければなりません。
//!
//! 注意: チャンク幅のように保存形式に効く値は、正はプロジェクト側の
//! 記録（`timeline.json` の `chunk_ticks`）で、ユーザー設定の値は
//! 新規プロジェクト作成時の既定値としてだけ効きます。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::Context;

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

/// 解決済みのアプリ設定です（組み込みキーのみ）。
///
/// 設定はクライアントだけのもので、サーバー層はありません。
/// クライアント側の実行時ストアは `SettingsStore` で、こちらは組み込みキー
/// にプラグインのキーを加えた同じレジストリで解決します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettings {
    /// 新規プロジェクト作成時のチャンク幅の既定値（tick）。
    /// 既存プロジェクトの幅は `timeline.json` の記録が正です。
    pub chunk_default_width_ticks: i64,
    /// このプロジェクトが次回保存時に使うチャンク幅。
    /// `None` なら記録されている幅を維持します（再レイアウトしない）。
    pub chunk_width_ticks: Option<i64>,
    /// チャンクをアンロードするまでの未使用時間（秒）。
    pub chunk_unload_after_secs: u64,
    /// 頻繁に使われるチャンクをアンロード対象から外すかどうか。
    pub chunk_keep_frequently_used: bool,
    /// オートセーブの間隔（秒）。
    pub autosave_interval_secs: u64,
    /// プロジェクトごとに保持するオートセーブの世代数。
    pub autosave_generations: u32,
    /// オートセーブ全体の容量上限（バイト）。超えたら古い世代から削除します。
    pub autosave_max_total_bytes: u64,
    /// ファイルドロップ時にクリップを画面（キャンバス）いっぱいに
    /// 配置するかどうか。`false` なら素材のピクセル数の大きさで配置します。
    pub clip_drop_fit_to_screen: bool,
    /// 新規タイムラインの既定解像度の幅（ピクセル）。
    /// ドロップ時の `ctx.canvas` は各タイムラインが持つ解像度で、
    /// ここは新規作成時の初期値としてだけ使います。
    pub clip_canvas_width: u64,
    /// 新規タイムラインの既定解像度の高さ（ピクセル）。
    pub clip_canvas_height: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            chunk_default_width_ticks: CHUNK_TICKS,
            chunk_width_ticks: None,
            chunk_unload_after_secs: 600,
            chunk_keep_frequently_used: true,
            autosave_interval_secs: 300,
            autosave_generations: 5,
            autosave_max_total_bytes: 1024 * 1024 * 1024,
            clip_drop_fit_to_screen: false,
            clip_canvas_width: 1920,
            clip_canvas_height: 1080,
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
            key: "clip.drop_fit_to_screen".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Bool,
            default_value: Some(FieldValue::Bool(false)),
            category: vec!["Clip".to_string()],
            label: "Fit dropped clips to screen".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "clip.canvas_width".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Int {
                min: Some(1),
                max: None,
            },
            default_value: Some(FieldValue::Int(1920)),
            category: vec!["Clip".to_string()],
            label: "Clip canvas width (pixels)".to_string(),
            core_backed: false,
        },
        SettingKeyInfo {
            key: "clip.canvas_height".to_string(),
            scope: SettingScope::Overridable,
            kind: FieldTypeKind::Int {
                min: Some(1),
                max: None,
            },
            default_value: Some(FieldValue::Int(1080)),
            category: vec!["Clip".to_string()],
            label: "Clip canvas height (pixels)".to_string(),
            core_backed: false,
        },
    ]
}

/// 層ファイル1つ分の読み取り結果です。
#[derive(Debug, Default)]
pub struct LayerValues {
    /// 宣言済みキーの値（キー文字列 → 値）。
    pub values: HashMap<String, FieldValue>,
    /// 宣言済みキーに属さない最上位エントリ（キー文字列 → 生 TOML 値）。
    /// 書き込み時に保持します。`core:` で始まるキーはここに残ります
    /// （層ファイルでは読まず、PreBootstrapSettings が正です）。
    pub pending: HashMap<String, toml::Value>,
}

/// 層ファイル（`settings.toml`）を読みます。
///
/// ファイルが無ければ空です。宣言済みキーの型に合わない値は警告を残して
/// 除きます。ドットキーは `[section]`＋`leaf` から、名前空間付きキーは
/// 引用符付きフラットキーから読みます。
pub fn read_layer_file(path: &Path, registry: &[SettingKeyInfo]) -> anyhow::Result<LayerValues> {
    let mut out = LayerValues::default();
    if !path.exists() {
        return Ok(out);
    }
    let text = fs::read_to_string(path)
        .with_context(|| format!("failed to read settings file {}", path.display()))?;
    let value: toml::Value = toml::from_str(&text)
        .with_context(|| format!("failed to parse settings file {}", path.display()))?;
    let Some(table) = value.as_table() else {
        anyhow::bail!("settings file {} root is not a table", path.display());
    };

    // pending は最上位エントリをすべて引き継ぎ、宣言済みキーの分だけ削る。
    let mut pending: HashMap<String, toml::Value> =
        table.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

    for info in registry {
        if info.core_backed {
            // PreBootstrapSettings が正。層ファイルに書かれていても読まない。
            continue;
        }
        let raw = if info.is_namespaced() {
            table.get(&info.key)
        } else {
            let Some((section, leaf)) = info.key.split_once('.') else {
                continue;
            };
            table.get(section).and_then(|s| s.get(leaf))
        };
        let Some(raw) = raw else {
            continue;
        };
        match info.kind.parse_toml_to(raw) {
            Ok(parsed) => {
                out.values.insert(info.key.clone(), parsed);
                // pending から消費した分を削る。
                if info.is_namespaced() {
                    pending.remove(&info.key);
                } else if let Some((section, leaf)) = info.key.split_once('.') {
                    if let Some(toml::Value::Table(section_table)) = pending.get_mut(section) {
                        section_table.remove(leaf);
                        if section_table.is_empty() {
                            pending.remove(section);
                        }
                    }
                }
            }
            Err(error) => {
                log::warn!(
                    "ignoring setting `{}` in {}: {}",
                    info.key,
                    path.display(),
                    error
                );
            }
        }
    }

    out.pending = pending;
    Ok(out)
}

/// `FieldValue` が宣言された型に合うか検証します。
///
/// 型の不一致、Int／Float の範囲外、Enum の選択肢外はエラーです。
/// `FieldValue::String` は Enum の値としても受け付けます
/// （`field_value_to_toml` と同じ扱い）。
pub fn check_value_against_kind(kind: &FieldTypeKind, value: &FieldValue) -> anyhow::Result<()> {
    match (kind, value) {
        (FieldTypeKind::Bool, FieldValue::Bool(_)) => Ok(()),
        (FieldTypeKind::Int { min, max }, FieldValue::Int(v)) => check_int_range(*v, *min, *max),
        (FieldTypeKind::Float { min, max, .. }, FieldValue::Float(v)) => {
            check_float_range(*v, *min, *max)
        }
        (FieldTypeKind::Enum { options }, FieldValue::Enum(v))
        | (FieldTypeKind::Enum { options }, FieldValue::String(v)) => {
            if options.contains(v) {
                Ok(())
            } else {
                anyhow::bail!("value {v:?} is not one of the allowed options {options:?}")
            }
        }
        (FieldTypeKind::String, FieldValue::String(_)) => Ok(()),
        (FieldTypeKind::FilePath { .. }, FieldValue::String(_))
        | (FieldTypeKind::FilePath { .. }, FieldValue::Path(_)) => Ok(()),
        (FieldTypeKind::Color, FieldValue::Color(_))
        | (FieldTypeKind::Color, FieldValue::String(_)) => Ok(()),
        (FieldTypeKind::AssetRef, FieldValue::AssetRef(_)) => Ok(()),
        (FieldTypeKind::Array { item_kind }, FieldValue::Array(items)) => {
            for item in items {
                check_value_against_kind(item_kind, item)?;
            }
            Ok(())
        }
        (FieldTypeKind::Map { value_kind, .. }, FieldValue::Map(map)) => {
            for value in map.values() {
                check_value_against_kind(value_kind, value)?;
            }
            Ok(())
        }
        (FieldTypeKind::Group { fields }, FieldValue::Map(map)) => {
            for field in fields {
                if let Some(value) = map.get(field.key.local_name()) {
                    check_value_against_kind(&field.kind, value)?;
                }
            }
            Ok(())
        }
        _ => anyhow::bail!("value type does not match the declared setting kind"),
    }
}

fn check_int_range(value: i64, min: Option<i64>, max: Option<i64>) -> anyhow::Result<()> {
    if let Some(min) = min {
        if value < min {
            anyhow::bail!("value {value} is below the minimum {min}");
        }
    }
    if let Some(max) = max {
        if value > max {
            anyhow::bail!("value {value} is above the maximum {max}");
        }
    }
    Ok(())
}

fn check_float_range(value: f64, min: Option<f64>, max: Option<f64>) -> anyhow::Result<()> {
    if let Some(min) = min {
        if value < min {
            anyhow::bail!("value {value} is below the minimum {min}");
        }
    }
    if let Some(max) = max {
        if value > max {
            anyhow::bail!("value {value} is above the maximum {max}");
        }
    }
    Ok(())
}

/// `FieldValue` を TOML 値に変換します。
pub fn field_value_to_toml(
    kind: &FieldTypeKind,
    value: &FieldValue,
) -> anyhow::Result<toml::Value> {
    use crate::plugin::property::value::FieldTypeKind as Kind;

    let value = match (kind, value) {
        (Kind::Bool, FieldValue::Bool(value)) => toml::Value::Boolean(*value),
        (Kind::Int { .. }, FieldValue::Int(value)) => toml::Value::Integer(*value),
        (Kind::Float { .. }, FieldValue::Float(value)) => toml::Value::Float(*value),
        (Kind::Enum { .. }, FieldValue::Enum(value) | FieldValue::String(value))
        | (Kind::String, FieldValue::String(value))
        | (Kind::FilePath { .. }, FieldValue::String(value))
        | (Kind::Color, FieldValue::String(value)) => toml::Value::String(value.clone()),
        (Kind::AssetRef, FieldValue::AssetRef(value)) => toml::Value::String(value.to_string()),
        (Kind::FilePath { .. }, FieldValue::Path(paths)) => toml::Value::Array(
            paths
                .iter()
                .map(|path| toml::Value::String(path.to_string_lossy().into_owned()))
                .collect(),
        ),
        (Kind::Color, FieldValue::Color(color)) => toml::Value::String(format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            (color.r * 255.0) as u8,
            (color.g * 255.0) as u8,
            (color.b * 255.0) as u8,
            (color.a * 255.0) as u8
        )),
        (Kind::Array { item_kind }, FieldValue::Array(values)) => toml::Value::Array(
            values
                .iter()
                .map(|value| field_value_to_toml(item_kind, value))
                .collect::<anyhow::Result<Vec<_>>>()?,
        ),
        (Kind::Map { value_kind, .. }, FieldValue::Map(values)) => {
            let mut map = toml::map::Map::new();
            for (key, value) in values {
                map.insert(key.clone(), field_value_to_toml(value_kind, value)?);
            }
            toml::Value::Table(map)
        }
        (Kind::Group { fields }, FieldValue::Map(values)) => {
            let mut map = toml::map::Map::new();
            for field in fields {
                if let Some(value) = values.get(field.key.local_name()) {
                    map.insert(
                        field.key.local_name().to_string(),
                        field_value_to_toml(&field.kind, value)?,
                    );
                }
            }
            toml::Value::Table(map)
        }
        _ => anyhow::bail!("field value does not match its setting kind"),
    };
    Ok(value)
}

/// 層ファイルへキーを書き込みます（`None` でそのキーを削除＝既定値へ
/// リセット）。他のキー（未知のキーを含む）は保持します。
///
/// ドットキーは `[section]`＋`leaf` に、名前空間付きキーは引用符付き
/// フラットキーに書きます。値の型は `kind` で検証します。
pub fn write_layer_value(
    path: &Path,
    key: &str,
    kind: &FieldTypeKind,
    value: Option<&FieldValue>,
) -> anyhow::Result<()> {
    if let Some(value) = value {
        check_value_against_kind(kind, value)?;
    }
    let mut doc = if path.exists() {
        fs::read_to_string(path)?.parse::<toml_edit::DocumentMut>()?
    } else {
        toml_edit::DocumentMut::new()
    };
    match value {
        Some(value) => {
            let toml_value = field_value_to_toml(kind, value)?;
            let toml_value = toml_value_to_edit_value(toml_value);
            if key.contains(':') {
                doc[key] = toml_edit::Item::Value(toml_value);
            } else {
                let (section, leaf) = key
                    .split_once('.')
                    .ok_or_else(|| anyhow::anyhow!("invalid setting key `{key}`"))?;
                let table = doc
                    .entry(section)
                    .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
                    .as_table_mut()
                    .ok_or_else(|| {
                        anyhow::anyhow!("settings section `{section}` is not a table")
                    })?;
                table[leaf] = toml_edit::Item::Value(toml_value);
            }
        }
        None => {
            if key.contains(':') {
                doc.remove(key);
            } else if let Some((section, leaf)) = key.split_once('.') {
                if let Some(table) = doc.get_mut(section).and_then(|item| item.as_table_mut()) {
                    table.remove(leaf);
                }
            }
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, doc.to_string())?;
    Ok(())
}

fn toml_value_to_edit_value(value: toml::Value) -> toml_edit::Value {
    match value {
        toml::Value::String(v) => toml_edit::Value::from(v),
        toml::Value::Integer(v) => toml_edit::Value::from(v),
        toml::Value::Float(v) => toml_edit::Value::from(v),
        toml::Value::Boolean(v) => toml_edit::Value::from(v),
        toml::Value::Datetime(v) => toml_edit::Value::from(v.to_string()),
        toml::Value::Array(items) => {
            let items: Vec<toml_edit::Value> =
                items.into_iter().map(toml_value_to_edit_value).collect();
            toml_edit::Value::Array(toml_edit::Array::from_iter(items))
        }
        toml::Value::Table(map) => {
            let mut inline = toml_edit::InlineTable::new();
            for (k, v) in map {
                inline.insert(k, toml_value_to_edit_value(v));
            }
            toml_edit::Value::InlineTable(inline)
        }
    }
}

/// レジストリと層（適用順に並べたもの）から実効値を解決します。
///
/// 既定値の上に、スコープが許す層の値を順に重ねます。既定値が無く
/// どの層にも無いキーは結果に含まれません。
pub fn resolve_effective(
    registry: &[SettingKeyInfo],
    layers: &[(Layer, &LayerValues)],
) -> HashMap<String, FieldValue> {
    let mut out: HashMap<String, FieldValue> = HashMap::new();
    for info in registry {
        if let Some(default) = &info.default_value {
            out.insert(info.key.clone(), default.clone());
        }
    }
    for (layer, values) in layers {
        for info in registry {
            if !info.scope.allows(*layer) {
                continue;
            }
            if let Some(value) = values.values.get(&info.key) {
                out.insert(info.key.clone(), value.clone());
            }
        }
    }
    out
}

impl AppSettings {
    /// 既定値だけの設定を返します。
    pub fn new() -> Self {
        Self::default()
    }

    /// ユーザー・プロジェクトの設定ファイルを読み込み、
    /// 階層解決した設定を返します。
    ///
    /// 存在しないファイルは飛ばします。TOML のパースに失敗した場合は
    /// エラーを返します（黙って既定値に落ちません）。
    pub fn load(
        user_path: Option<&Path>,
        project_dir: Option<&Path>,
    ) -> anyhow::Result<Self> {
        let registry = declared_keys();
        let mut layers: Vec<(Layer, LayerValues)> = Vec::new();
        if let Some(path) = user_path {
            layers.push((Layer::User, read_layer_file(path, &registry)?));
        }
        if let Some(dir) = project_dir {
            layers.push((
                Layer::Project,
                read_layer_file(&dir.join("settings.toml"), &registry)?,
            ));
        }
        let resolved = resolve_effective(
            &registry,
            &layers.iter().map(|(l, v)| (*l, v)).collect::<Vec<_>>(),
        );
        Ok(Self::from_resolved(&resolved))
    }

    fn from_resolved(resolved: &HashMap<String, FieldValue>) -> Self {
        let int = |key: &str, fallback: i64| -> i64 {
            match resolved.get(key) {
                Some(FieldValue::Int(v)) => *v,
                _ => fallback,
            }
        };
        let defaults = Self::default();
        Self {
            chunk_default_width_ticks: int(
                "chunk.default_width_ticks",
                defaults.chunk_default_width_ticks,
            ),
            chunk_width_ticks: match resolved.get("chunk.width_ticks") {
                Some(FieldValue::Int(v)) => Some(*v),
                _ => None,
            },
            chunk_unload_after_secs: int(
                "chunk.unload_after_secs",
                defaults.chunk_unload_after_secs as i64,
            )
            .max(0) as u64,
            chunk_keep_frequently_used: match resolved.get("chunk.keep_frequently_used") {
                Some(FieldValue::Bool(v)) => *v,
                _ => defaults.chunk_keep_frequently_used,
            },
            autosave_interval_secs: int(
                "autosave.interval_secs",
                defaults.autosave_interval_secs as i64,
            )
            .max(0) as u64,
            autosave_generations: int("autosave.generations", defaults.autosave_generations as i64)
                .max(0) as u32,
            autosave_max_total_bytes: int(
                "autosave.max_total_bytes",
                defaults.autosave_max_total_bytes as i64,
            )
            .max(0) as u64,
            clip_drop_fit_to_screen: match resolved.get("clip.drop_fit_to_screen") {
                Some(FieldValue::Bool(v)) => *v,
                _ => defaults.clip_drop_fit_to_screen,
            },
            clip_canvas_width: int("clip.canvas_width", defaults.clip_canvas_width as i64)
                .max(0) as u64,
            clip_canvas_height: int("clip.canvas_height", defaults.clip_canvas_height as i64)
                .max(0) as u64,
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/settings_tests.rs"]
mod tests;
