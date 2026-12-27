//! 層ファイル（`settings.toml`）の読み書きと実効値の解決です。
//!
//! 形式は TOML で、未知のキーは無視します（警告ログに残します）。
//!
//! - ユーザー設定: `config_dir` の `settings.toml`。
//! - プロジェクト設定: プロジェクトフォルダ内の `settings.toml`。
//!
//! ドットキー（`chunk.unload_after_secs`）は TOML 内で `[section]`＋
//! `leaf` として読み書きし、名前空間付きキー（`core:clip.canvas_width`）
//! は引用符付きフラットキー（`"core:clip.canvas_width" = 1920`）として
//! 読み書きします。名前空間付きキーをドットで割ってセクション化しては
//! いけません（`[core:clip]` は不正な TOML になるため）。
//!
//! 注意: チャンク幅のように保存形式に効く値は、正はプロジェクト側の
//! 記録（`timeline.json` の `chunk_ticks`）で、ユーザー設定の値は
//! 新規プロジェクト作成時の既定値としてだけ効きます。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::Context;

use crate::plugin::{
    NamespacedID,
    property::value::{FieldTypeKind, FieldValue},
};

use super::registry::{Layer, SettingKeyInfo};

/// 層ファイル1つ分の読み取り結果です。
#[derive(Debug, Default)]
pub struct LayerValues {
    /// 宣言済みキーの値（キー文字列 → 値）。
    pub values: HashMap<NamespacedID, FieldValue>,
    /// 宣言済みキーに属さない最上位エントリ（キー文字列 → 生 TOML 値）。
    /// 書き込み時に保持します。`core:` で始まるキーはここに残ります
    /// （層ファイルでは読まず、PreBootstrapSettings が正です）。
    pub pending: HashMap<NamespacedID, toml::Value>,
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
    let mut pending: HashMap<NamespacedID, toml::Value> = table
        .iter()
        .filter_map(|(k, v)| NamespacedID::parse(k).ok().map(|key| (key, v.clone())))
        .collect();

    for info in registry {
        if info.prebootstraped {
            // PreBootstrapSettings が正。層ファイルに書かれていても読まない。
            continue;
        }

        let Some(raw) = table.get(info.key.full()) else {
            continue;
        };

        match info.kind.parse_toml_to(raw) {
            Ok(parsed) => {
                out.values.insert(info.key.clone(), parsed);
                // pending から消費した分を削る。
                pending.remove(&info.key);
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
/// （`value_to_toml` と同じ扱い）。
impl FieldTypeKind {
    pub fn check_value(&self, value: &FieldValue) -> anyhow::Result<()> {
        match (self, value) {
            (FieldTypeKind::Bool, FieldValue::Bool(_)) => Ok(()),
            (FieldTypeKind::Int { min, max }, FieldValue::Int(v)) => {
                check_int_range(*v, *min, *max)
            }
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
                    item_kind.check_value(item)?;
                }
                Ok(())
            }
            (FieldTypeKind::Map { value_kind, .. }, FieldValue::Map(map)) => {
                for value in map.values() {
                    value_kind.check_value(value)?;
                }
                Ok(())
            }
            (FieldTypeKind::Group { fields }, FieldValue::Map(map)) => {
                for field in fields {
                    if let Some(value) = map.get(field.key.local_name()) {
                        field.kind.check_value(value)?;
                    }
                }
                Ok(())
            }
            (FieldTypeKind::Any, _) => Ok(()),
            _ => anyhow::bail!("value type does not match the declared setting kind"),
        }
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

impl FieldTypeKind {
    /// `FieldValue` を TOML 値に変換します。
    pub fn value_to_toml(&self, value: &FieldValue) -> anyhow::Result<toml::Value> {
        use crate::plugin::property::value::FieldTypeKind as Kind;

        let value = match (self, value) {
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
                    .map(|value| item_kind.value_to_toml(value))
                    .collect::<anyhow::Result<Vec<_>>>()?,
            ),
            (Kind::Map { value_kind, .. }, FieldValue::Map(values)) => {
                let mut map = toml::map::Map::new();
                for (key, value) in values {
                    map.insert(key.clone(), value_kind.value_to_toml(value)?);
                }
                toml::Value::Table(map)
            }
            (Kind::Group { fields }, FieldValue::Map(values)) => {
                let mut map = toml::map::Map::new();
                for field in fields {
                    if let Some(value) = values.get(field.key.local_name()) {
                        map.insert(
                            field.key.local_name().to_string(),
                            field.kind.value_to_toml(value)?,
                        );
                    }
                }
                toml::Value::Table(map)
            }
            (Kind::Any, value) => any_to_toml(value)?,
            _ => anyhow::bail!("field value does not match its setting kind"),
        };
        Ok(value)
    }
}

fn any_to_toml(value: &FieldValue) -> anyhow::Result<toml::Value> {
    Ok(match value {
        FieldValue::Bool(value) => toml::Value::Boolean(*value),
        FieldValue::Int(value) => toml::Value::Integer(*value),
        FieldValue::Float(value) => toml::Value::Float(*value),
        FieldValue::Enum(value) | FieldValue::String(value) => {
            toml::Value::String(value.clone())
        }
        FieldValue::Array(values) => toml::Value::Array(
            values
                .iter()
                .map(any_to_toml)
                .collect::<anyhow::Result<Vec<_>>>()?,
        ),
        FieldValue::Map(values) => {
            let mut map = toml::map::Map::new();
            for (key, value) in values {
                map.insert(key.clone(), any_to_toml(value)?);
            }
            toml::Value::Table(map)
        }
        _ => anyhow::bail!("field value cannot be written as a generic setting value"),
    })
}

/// 層ファイルへキーを書き込みます（`None` でそのキーを削除＝既定値へ
/// リセット）。他のキー（未知のキーを含む）は保持します。
///
/// ドットキーは `[section]`＋`leaf` に、名前空間付きキーは引用符付き
/// フラットキーに書きます。値の型は `kind` で検証します。
pub fn write_layer_value(
    path: &Path,
    key: &NamespacedID,
    kind: &FieldTypeKind,
    value: Option<&FieldValue>,
) -> anyhow::Result<()> {
    if let Some(value) = value {
        kind.check_value(value)?;
    }
    let mut doc = if path.exists() {
        fs::read_to_string(path)?.parse::<toml_edit::DocumentMut>()?
    } else {
        toml_edit::DocumentMut::new()
    };
    let key = key.full();
    match value {
        Some(value) => {
            let toml_value = kind.value_to_toml(value)?;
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
) -> HashMap<NamespacedID, FieldValue> {
    let mut out: HashMap<NamespacedID, FieldValue> = HashMap::new();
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
