use std::collections::HashMap;

use anyhow::bail;
use rhai::{Dynamic, Engine, EvalAltResult, ImmutableString};

use crate::plugin::clip::component::{
    ClipInstance, ComponentDefinition, RequirementResolution, RuntimeDefinition,
};
use crate::plugin::property::PropertyKey;
use crate::plugin::NamespacedID;
use crate::project::{clip::ClipBindingValue, ids::AssetRef};


/// スクリプトへ渡す props。呼び出し時点のスナップショットを保持し
/// キーアクセスごとに解決（事前 Map 化しない）
///
/// 見える名前は自コンポーネント（`:#` 形式）と `[[requires]]` 宣言依存のみ。
/// 未宣言名は黙って空を返さずキー名入りエラー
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
            PropsValue::Binding(value) => value.to_dynamic(),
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
    /// props 構築。自プロパティは `:#` 形式、依存先は依存名で解決
    /// （プロパティ1つならその値、複数なら名前キーの Map）。
    /// 必須依存が満たせなければエラー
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

    /// キー解決。`:#name` は自プロパティ専用、裸の名前は依存名のみ。
    /// 自プロパティを裸で引いたら `:#name` へ誘導するエラー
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
