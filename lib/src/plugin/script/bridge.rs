use rhai::{Dynamic, Map};

use crate::{plugin::property::value::FieldValue, project::clip::ClipBindingValue};

impl ClipBindingValue {
    /// `rhai::Dynamic` に変換し、スクリプトエンジンに渡せる形式にします。
    pub fn to_dynamic(&self) -> Dynamic {
        match self {
            Self::Static(fv) => fv.to_dynamic(),
            // 将来Keyframes等が増えたら、ここでmedia_time時点の値を評価して渡す
        }
    }
}

impl FieldValue {
    pub fn to_dynamic(&self) -> Dynamic {
        match self {
            FieldValue::Bool(b) => Dynamic::from(*b),
            FieldValue::Int(i) => Dynamic::from(*i),
            FieldValue::Float(f) => Dynamic::from(*f),
            FieldValue::Enum(s) | FieldValue::String(s) => Dynamic::from(s.clone()),
            // AssetRef は不透明な値としてそのまま渡す。文字列化して
            // ホスト側でパースし直す受け渡しはしない。
            FieldValue::AssetRef(asset_ref) => Dynamic::from(*asset_ref),
            FieldValue::Path(paths) => Dynamic::from_array(
                paths
                    .iter()
                    .map(|path| Dynamic::from(path.to_string_lossy().into_owned()))
                    .collect(),
            ),
            FieldValue::Color(c) => {
                let mut m = Map::new();
                m.insert("r".into(), Dynamic::from(c.r));
                m.insert("g".into(), Dynamic::from(c.g));
                m.insert("b".into(), Dynamic::from(c.b));
                m.insert("a".into(), Dynamic::from(c.a));
                Dynamic::from_map(m)
            }
            FieldValue::Array(arr) => {
                Dynamic::from_array(arr.iter().map(FieldValue::to_dynamic).collect())
            }
            FieldValue::Map(map) => {
                let m: Map = map
                    .iter()
                    .map(|(k, v)| (k.into(), v.to_dynamic()))
                    .collect();
                Dynamic::from_map(m)
            }
        }
    }
}
