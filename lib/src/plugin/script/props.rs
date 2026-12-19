use std::collections::HashMap;

use anyhow::bail;
use rhai::{Dynamic, Engine, EvalAltResult, ImmutableString};

use crate::plugin::clip::component::{
    ClipInstance, ComponentDefinition, RequirementResolution, RuntimeDefinition,
};
use crate::plugin::property::PropertyKey;
use crate::plugin::NamespacedID;
use crate::project::{clip::ClipBindingValue, ids::AssetRef};

use super::bridge::binding_value_to_dynamic;

/// スクリプトへ渡す props のハンドル。
///
/// 事前に Map 化して配るのではなく、呼び出し時点のプロパティ値の
/// スナップショットを保持し、スクリプトからのキーアクセスのたびに解決する。
/// 見える名前は、`:#` 形式で引く自コンポーネントのプロパティと、裸の名前で
/// 引く `[[requires]]` で宣言した依存だけ（サンドボックス仕様）。
/// 宣言されていない名前へのアクセスは、黙って空を返さずキー名を含む
/// エラーにする。
#[derive(Clone)]
pub struct ComponentProps {
    component_id: NamespacedID,
    own: HashMap<String, Option<PropsValue>>,
    dependencies: HashMap<String, Dependency>,
}

/// アクセス時に Rhai の値へ変換する保持値。
#[derive(Clone)]
enum PropsValue {
    Binding(ClipBindingValue),
    /// 複数プロパティを持つ依存先の、プロパティ名から値への対応。
    Map(HashMap<String, PropsValue>),
}

impl PropsValue {
    fn to_dynamic(&self) -> Dynamic {
        match self {
            PropsValue::Binding(value) => binding_value_to_dynamic(value),
            PropsValue::Map(values) => {
                let mut map = rhai::Map::new();
                for (name, value) in values {
                    map.insert(name.into(), value.to_dynamic());
                }
                Dynamic::from_map(map)
            }
        }
    }
}

/// `[[requires]]` 依存の解決状態。
#[derive(Clone)]
enum Dependency {
    /// 依存先から渡す値がある。
    Value(PropsValue),
    /// 依存先がプロパティを持たない。満たされているが渡す値はない。
    DeclaredOnly,
    /// 任意依存が満たされていない（必須なら構築時にエラーになる）。
    Unsatisfied,
}

impl ComponentProps {
    /// `component` のスクリプトへ渡す props を構築する。
    ///
    /// 自コンポーネントのプロパティを `:#` 形式のローカル名で、`[[requires]]`
    /// で宣言した依存先はそのプロパティを依存名で解決できるようにする
    /// （依存先がプロパティを1つだけ持つ場合はその値、複数の場合は
    /// プロパティ名をキーとする Map が渡る）。
    /// 必須依存が満たせなければエラー。
    pub fn build(
        definition: &RuntimeDefinition,
        instance: &ClipInstance,
        component: &ComponentDefinition,
    ) -> anyhow::Result<Self> {
        Self::build_from_properties(definition, &instance.properties, component)
    }

    /// プロパティマップから直接構築する版。呼び出し側が `ClipInstance` を
    /// 介さずマップへの参照を持っている場合に使う。
    pub fn build_from_properties(
        definition: &RuntimeDefinition,
        properties: &HashMap<PropertyKey, ClipBindingValue>,
        component: &ComponentDefinition,
    ) -> anyhow::Result<Self> {
        let mut own = HashMap::new();
        for schema in &component.properties {
            let value = properties
                .get(&schema.key)
                .cloned()
                .map(PropsValue::Binding);
            own.insert(schema.key.name().to_owned(), value);
        }
        let mut dependencies = HashMap::new();
        for require in &component.requires {
            let dependency = match definition.resolve_requirement(component, require) {
                Some(RequirementResolution::Property { schema, .. }) => {
                    match properties.get(&schema.key) {
                        Some(value) => Dependency::Value(PropsValue::Binding(value.clone())),
                        None => Dependency::Unsatisfied,
                    }
                }
                Some(RequirementResolution::Properties { component: target }) => {
                    let values: HashMap<String, PropsValue> = target
                        .properties
                        .iter()
                        .filter_map(|schema| {
                            properties
                                .get(&schema.key)
                                .map(|value| {
                                    (
                                        schema.key.name().to_owned(),
                                        PropsValue::Binding(value.clone()),
                                    )
                                })
                        })
                        .collect();
                    if values.is_empty() {
                        Dependency::Unsatisfied
                    } else {
                        Dependency::Value(PropsValue::Map(values))
                    }
                }
                Some(RequirementResolution::DeclaredOnly { .. }) => Dependency::DeclaredOnly,
                None => {
                    if require.required {
                        bail!(
                            "component `{}` requires component `{}` as `{}` but it is not satisfied",
                            component.id.full(),
                            require.component.full(),
                            require.name
                        );
                    }
                    Dependency::Unsatisfied
                }
            };
            dependencies.insert(require.name.clone(), dependency);
        }
        Ok(Self {
            component_id: component.id.clone(),
            own,
            dependencies,
        })
    }

    /// キーアクセスを解決する。
    ///
    /// `:#name` 形式は自プロパティ専用で、裸の名前は `[[requires]]` の
    /// 依存名としてだけ解決する。自プロパティを裸の名前で引いた場合は、
    /// 黙って解決せず `:#name` 形式へ誘導するエラーにする。
    fn resolve(&self, name: &str) -> Result<Dynamic, Box<EvalAltResult>> {
        if let Some(own_name) = name.strip_prefix(":#") {
            return match self.own.get(own_name) {
                Some(value) => Ok(value.as_ref().map_or(Dynamic::UNIT, PropsValue::to_dynamic)),
                None => Err(self.not_own_property_error(name)),
            };
        }
        if self.own.contains_key(name) {
            return Err(self.self_needs_prefix_error(name));
        }
        match self.dependencies.get(name) {
            Some(Dependency::Value(value)) => Ok(value.to_dynamic()),
            Some(Dependency::DeclaredOnly | Dependency::Unsatisfied) => Ok(Dynamic::UNIT),
            None => Err(self.undeclared_error(name)),
        }
    }

    /// 宣言した名前が満たされているかを返す。任意依存の有無での分岐用。
    /// 名前の解釈はキーアクセスと同じ（自プロパティは `:#name` 形式のみ）。
    fn has(&self, name: &str) -> Result<bool, Box<EvalAltResult>> {
        if let Some(own_name) = name.strip_prefix(":#") {
            return match self.own.get(own_name) {
                Some(value) => Ok(value.is_some()),
                None => Err(self.not_own_property_error(name)),
            };
        }
        if self.own.contains_key(name) {
            return Err(self.self_needs_prefix_error(name));
        }
        match self.dependencies.get(name) {
            Some(Dependency::Value(_) | Dependency::DeclaredOnly) => Ok(true),
            Some(Dependency::Unsatisfied) => Ok(false),
            None => Err(self.undeclared_error(name)),
        }
    }

    fn undeclared_error(&self, name: &str) -> Box<EvalAltResult> {
        format!(
            "props of component `{}` has no property or [[requires]] dependency named `{name}`",
            self.component_id.full()
        )
        .into()
    }

    fn not_own_property_error(&self, name: &str) -> Box<EvalAltResult> {
        format!(
            "`{name}` is not a property of component `{}`",
            self.component_id.full()
        )
        .into()
    }

    fn self_needs_prefix_error(&self, name: &str) -> Box<EvalAltResult> {
        format!(
            "`{name}` is a property of component `{}`; access it as `:#{name}`",
            self.component_id.full()
        )
        .into()
    }
}

/// props ハンドルの型と、キーアクセス・存在確認の関数をエンジンへ登録する。
pub fn register_props_api(engine: &mut Engine) {
    engine.register_type_with_name::<ComponentProps>("ComponentProps");
    engine.register_type_with_name::<AssetRef>("AssetRef");
    engine.register_indexer_get(|props: &mut ComponentProps, name: ImmutableString| {
        props.resolve(&name)
    });
    engine.register_fn(
        "has",
        |props: &mut ComponentProps, name: ImmutableString| props.has(&name),
    );
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/script/props_tests.rs"]
mod tests;
