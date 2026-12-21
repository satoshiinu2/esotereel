use std::collections::BTreeMap;

use crate::{plugin::clip::component::FieldValue, project::ids::AssetRef};

/// 文字列からの数値パースや int⇄float 相互変換などを行います。
/// スクリプト値の入れ子の深さの上限（スタック溢れの防止）。
const MAX_VALUE_DEPTH: usize = 64;

impl FieldValue {
    pub fn from_dynamic(value: rhai::Dynamic) -> Result<Self, Box<rhai::EvalAltResult>> {
        Self::from_dynamic_with_depth(value, 0)
    }

    fn from_dynamic_with_depth(
        value: rhai::Dynamic,
        depth: usize,
    ) -> Result<Self, Box<rhai::EvalAltResult>> {
        if depth > MAX_VALUE_DEPTH {
            return Err(Box::<rhai::EvalAltResult>::from(
                "value nested too deeply for property setting",
            ));
        }
        // まず現在の型をチェックし、そのまま変換できる場合はそのまま使う
        if let Some(b) = value.clone().try_cast::<bool>() {
            return Ok(FieldValue::Bool(b));
        }
        if let Some(i) = value.clone().try_cast::<i64>() {
            return Ok(FieldValue::Int(i));
        }
        if let Some(f) = value.clone().try_cast::<f64>() {
            return Ok(FieldValue::Float(f));
        }
        if let Some(asset_ref) = value.clone().try_cast::<AssetRef>() {
            return Ok(FieldValue::AssetRef(asset_ref));
        }
        if let Some(s) = value.clone().try_cast::<String>() {
            // 文字列の場合：bool / int / float のパースを試行し、すべて失敗したら String として扱う
            if let Ok(b) = s.parse::<bool>() {
                return Ok(FieldValue::Bool(b));
            }
            if let Ok(i) = s.parse::<i64>() {
                return Ok(FieldValue::Int(i));
            }
            if let Ok(f) = s.parse::<f64>() {
                return Ok(FieldValue::Float(f));
            }
            return Ok(FieldValue::String(s));
        }
        if let Some(arr) = value.clone().try_cast::<rhai::Array>() {
            let mut result = Vec::with_capacity(arr.len());
            for item in arr {
                result.push(Self::from_dynamic_with_depth(item, depth + 1)?);
            }
            return Ok(FieldValue::Array(result));
        }
        if let Some(map) = value.try_cast::<rhai::Map>() {
            let mut result = BTreeMap::new();
            for (k, v) in map {
                result.insert(k.to_string(), Self::from_dynamic_with_depth(v, depth + 1)?);
            }
            return Ok(FieldValue::Map(result));
        }

        Err(Box::<rhai::EvalAltResult>::from(
            "unsupported value type for property setting",
        ))
    }
}
