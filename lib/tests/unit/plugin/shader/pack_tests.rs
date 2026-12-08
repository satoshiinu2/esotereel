use super::*;
use crate::plugin::{NamespacedID, shader::ShaderKind};

fn definition(wgsl: &str) -> ShaderDefinition {
    ShaderDefinition {
        id: NamespacedID::new("test", "pack").unwrap(),
        name: "pack".to_string(),
        kind: ShaderKind::Compute {
            entry_compute: "main".to_string(),
        },
        source: "pack.wgsl".to_string(),
        script: Some("pack.rhai".to_string()),
        requires: Vec::new(),
        properties: Vec::new(),
        compiled_wgsl: wgsl.to_string(),
    }
}

fn f32_at(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn packs_struct_members_by_name_using_wgsl_layout() {
    let def = definition(
        r#"
struct Params { a: f32, v: vec3<f32>, b: f32 }
@group(0) @binding(0) var<uniform> params: Params;
@compute @workgroup_size(1) fn main() {}
"#,
    );
    let mut params = rhai::Map::new();
    // 整数リテラルも Float として受ける（Rhai の 1 と 1.0 の書き分けを不要にする）。
    params.insert("a".into(), rhai::Dynamic::from(1i64));
    params.insert(
        "v".into(),
        rhai::Dynamic::from_array(vec![
            rhai::Dynamic::from(2.0f64),
            rhai::Dynamic::from(3.0f64),
            rhai::Dynamic::from(4.0f64),
        ]),
    );
    params.insert("b".into(), rhai::Dynamic::from(5.0f64));
    let mut values = rhai::Map::new();
    values.insert("params".into(), rhai::Dynamic::from_map(params));

    let bindings = pack_bindings(&def, &values).unwrap();
    assert_eq!(bindings.len(), 1);
    let binding = &bindings[0];
    assert_eq!((binding.group, binding.binding), (0, 0));
    assert_eq!(binding.kind, PackedBindingKind::Uniform);
    // vec3 は 16 バイトアライン: a=0, v=16..28, b=28、全体は 32 へ切り上げ。
    assert_eq!(binding.bytes.len(), 32);
    assert_eq!(f32_at(&binding.bytes, 0), 1.0);
    assert_eq!(f32_at(&binding.bytes, 16), 2.0);
    assert_eq!(f32_at(&binding.bytes, 20), 3.0);
    assert_eq!(f32_at(&binding.bytes, 24), 4.0);
    assert_eq!(f32_at(&binding.bytes, 28), 5.0);
}

#[test]
fn runtime_sized_array_size_comes_from_data_length() {
    let def = definition(
        r#"
@group(2) @binding(0) var<storage, read> clip_data: array<f32>;
@compute @workgroup_size(1) fn main() {}
"#,
    );
    let mut values = rhai::Map::new();
    values.insert(
        "clip_data".into(),
        rhai::Dynamic::from_array(vec![
            rhai::Dynamic::from(1.5f64),
            rhai::Dynamic::from(-2.5f64),
            rhai::Dynamic::from(3.0f64),
        ]),
    );

    let bindings = pack_bindings(&def, &values).unwrap();
    assert_eq!(bindings.len(), 1);
    let binding = &bindings[0];
    assert_eq!((binding.group, binding.binding), (2, 0));
    assert_eq!(
        binding.kind,
        PackedBindingKind::Storage { read_only: true }
    );
    assert_eq!(binding.bytes.len(), 12);
    assert_eq!(f32_at(&binding.bytes, 0), 1.5);
    assert_eq!(f32_at(&binding.bytes, 4), -2.5);
    assert_eq!(f32_at(&binding.bytes, 8), 3.0);
}

#[test]
fn missing_value_for_a_global_is_an_error() {
    let def = definition(
        r#"
@group(0) @binding(0) var<uniform> params: f32;
@compute @workgroup_size(1) fn main() {}
"#,
    );
    let values = rhai::Map::new();
    assert!(pack_bindings(&def, &values).is_err());
}
