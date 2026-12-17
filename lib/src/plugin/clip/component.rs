use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Context, bail};
use rhai::Dynamic;
use serde::{Deserialize, Serialize};

use crate::decode::probe::probe_media;
use crate::plugin::property::path::PropertyPath;
pub use crate::plugin::property::{
    CapabilityCall, ComponentCapability, PropertyKey, PropertySchema,
    parse::PropertySchemaRaw,
    value::{FieldTypeKind, FieldValue},
};
use crate::plugin::script::file_drop::FileDropContext;
use crate::plugin::script::props::ComponentProps;
use crate::plugin::script::render::PluginRenderContext;
use crate::plugin::{NamespacedID, PluginLoader, PluginPermission};
use crate::project::clip::ClipBindingValue;
use crate::project::ids::parse_asset_ref;
use crate::project::{Resolution, TimelineTick};
use crate::util::rhai_type::dynamic_to_field_value;

/// コンポーネントが実行する処理のタイミング（フック）。
///
/// スケジューラ内部で実行順序を決定するために使用する。
/// `BTreeMap` のキーとして使うため `Ord` も実装している（宣言順 = 実行順）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ComponentHook {
    Prepare,
    Prefetch,
    Evaluate,
    Process,
    Finalize,
}

/// コンポーネントの定義。
///
/// プラグインが TOML で宣言し、Component Registry に登録される。
/// ネイティブ側では ID による種別判定より `capabilities` を通じた
/// 能力ベースのアクセスを原則とする。
/// コンポーネントは独立した部品であり、どのクリップ種別がどのコンポーネントで
/// 構成されるかはクリップ種別（`ClipKind`）側が宣言する。定義は Kind ごとに1つ、
/// 状態（Runtime State）は Clip Instance ごとに独立する。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentDefinition {
    pub id: NamespacedID,
    pub name: String,
    pub capabilities: BTreeSet<ComponentCapability>,
    pub editor: Option<String>,
    /// このコンポーネント専用の Rhai スクリプトファイルパス（プラグインディレクトリからの相対パス）。
    /// プラグイン共通の script.rhai ではなく、コンポーネントごとに個別のスクリプトを持つ。
    #[serde(default)]
    pub script: Option<String>,
    /// このコンポーネントが提供するプロパティスキーマの一覧。
    /// コンポーネントが自身のプロパティを宣言し、ClipInstance は各コンポーネントの
    /// プロパティを保持する。スケジューラがスクリプトへ渡す props は
    /// サンドボックス化されており、自コンポーネントのプロパティ（ローカル名）と、
    /// `[[requires]]` で宣言した依存先コンポーネントのプロパティだけが解決できる。
    #[serde(default)]
    pub properties: Vec<PropertySchema>,
    /// 他コンポーネントへの依存宣言（`[[requires]]`）。
    /// スクリプトへ渡る props では、自プロパティに加えて、ここで宣言した
    /// 依存先コンポーネントのプロパティが `name` で参照できる。
    #[serde(default)]
    pub requires: Vec<ComponentRequire>,
}

/// コンポーネントが他のコンポーネントへ宣言する依存。
///
/// 依存先は capability ではなくコンポーネント ID で直接指定する。
/// デフォルトは任意依存で、満たせない場合は props に現れない。
/// `required = true` の依存が kind の構成で満たせなければ定義解決時にエラーになる。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentRequire {
    /// 依存先の値を props に混ぜるときのローカル名
    /// （依存先コンポーネントのローカル ID）。
    pub name: String,
    /// 依存先コンポーネントの名前空間付き ID。
    pub component: NamespacedID,
    #[serde(default)]
    pub required: bool,
}

impl ComponentDefinition {
    /// `FrameProvider` 能力を持つプロパティのメンバーのうち、指定能力を
    /// 宣言するメンバーのキーを逆引きする。
    ///
    /// ハードコードされたメンバキー（`"source_offset"` 等）に依存せず、
    /// メンバー自身が宣言する能力から参照する（AGENTS.md 第9条）。
    pub fn member_key_by_capability(&self, capability: &ComponentCapability) -> Option<&str> {
        self.properties
            .iter()
            .find(|p| p.capability == Some(ComponentCapability::FrameProvider))
            .and_then(|p| p.member_key_by_capability(capability))
    }
}

/// 読み込み時に解決済みの実行時定義。
///
/// `resolve_definition` により、クリップ種別が宣言するコンポーネント列が
/// 実行リストに展開される。Scheduler はこのリストの順にフックを実行する。
#[derive(Debug, Clone)]
pub struct RuntimeDefinition {
    pub kind_id: NamespacedID,
    pub components: Vec<ComponentDefinition>,
    capability_index: CapabilityIndex,
}

/// 能力から構成内への逆引き索引。
///
/// `RuntimeDefinition` の構築時に一度だけ作り、ホットパスでの線形探索を
/// 避ける。宣言順の「最初の一致」を保持するため、各能力につき最初に現れた
/// 位置だけを記録する。線形探索版と同じ結果を返す。
#[derive(Debug, Clone, Default)]
struct CapabilityIndex {
    /// 能力を宣言するプロパティの最初の出現位置 (component, property)。
    property: HashMap<ComponentCapability, (usize, usize)>,
    /// `FrameProvider` プロパティのメンバーが宣言する能力の最初の出現位置
    /// (component, property, member)。
    member: HashMap<ComponentCapability, (usize, usize, usize)>,
    /// コンポーネント ID から構成内の位置への逆引き。
    component: HashMap<NamespacedID, usize>,
}

impl CapabilityIndex {
    fn build(components: &[ComponentDefinition]) -> Self {
        let mut index = Self::default();
        for (component_idx, component) in components.iter().enumerate() {
            index
                .component
                .entry(component.id.clone())
                .or_insert(component_idx);
            for (property_idx, property) in component.properties.iter().enumerate() {
                if let Some(capability) = &property.capability {
                    index
                        .property
                        .entry(capability.clone())
                        .or_insert((component_idx, property_idx));
                }
            }
            // `ComponentDefinition::member_key_by_capability` と同じく、
            // 最初の `FrameProvider` プロパティのメンバーだけを見る。
            if let Some((property_idx, property)) =
                component
                    .properties
                    .iter()
                    .enumerate()
                    .find(|(_, property)| {
                        property.capability.as_ref() == Some(&ComponentCapability::FrameProvider)
                    })
            {
                if let FieldTypeKind::Group { fields } = &property.kind {
                    for (member_idx, member) in fields.iter().enumerate() {
                        if let Some(capability) = &member.capability {
                            index.member.entry(capability.clone()).or_insert((
                                component_idx,
                                property_idx,
                                member_idx,
                            ));
                        }
                    }
                }
            }
        }
        index
    }
}

impl RuntimeDefinition {
    /// 実行時定義を作る。能力索引もここで一度だけ構築する。
    pub fn new(kind_id: NamespacedID, components: Vec<ComponentDefinition>) -> Self {
        let capability_index = CapabilityIndex::build(&components);
        Self {
            kind_id,
            components,
            capability_index,
        }
    }

    /// 指定された能力を持つプロパティのスキーマを、構成コンポーネント全体から
    /// 逆引きする。プロパティ ID のハードコードを避けるための解決経路（AGENTS.md §9）。
    pub fn property_by_capability(
        &self,
        capability: &ComponentCapability,
    ) -> Option<&PropertySchema> {
        let (component_idx, property_idx) = self.capability_index.property.get(capability)?;
        Some(&self.components[*component_idx].properties[*property_idx])
    }

    /// 構成全体から、指定メンバー能力を持つメンバーキーを逆引きする。
    pub fn member_key_by_capability(&self, capability: &ComponentCapability) -> Option<&str> {
        let (component_idx, property_idx, member_idx) =
            self.capability_index.member.get(capability)?;
        let property = &self.components[*component_idx].properties[*property_idx];
        let FieldTypeKind::Group { fields } = &property.kind else {
            return None;
        };
        Some(fields[*member_idx].key.local_name())
    }

    /// プロパティ能力とメンバー能力からプロパティパスを能力ベースで解決する。
    ///
    /// ルートは `property_capability` を持つプロパティのキー、メンバーはその
    /// プロパティのメンバーのうち `member_capability` を宣言するメンバー。
    /// どちらかの宣言が無ければ `None`。
    pub fn member_path(
        &self,
        property_capability: &ComponentCapability,
        member_capability: &ComponentCapability,
    ) -> Option<PropertyPath> {
        let property = self.property_by_capability(property_capability)?;
        let member = property.member_key_by_capability(member_capability)?;
        PropertyPath::from(property.key.clone()).child(member).ok()
    }

    /// 構成全体で `asset-ref` 型として宣言された葉プロパティのパス一覧。
    ///
    /// 文字列で渡されたアセット参照（ドロップハンドラの戻り値・旧形式）を
    /// 型付き値へ確定させる場所の特定に使う。どの葉がアセット参照かは
    /// スキーマの型が語るので、capability の目印は要らない。
    /// array / map の要素はパスで指せないため対象外（値の走査は
    /// `FieldValue::collect_asset_refs` が担う）。
    pub fn asset_ref_paths(&self) -> Vec<PropertyPath> {
        fn visit(schema: &PropertySchema, path: PropertyPath, out: &mut Vec<PropertyPath>) {
            match &schema.kind {
                FieldTypeKind::AssetRef => out.push(path),
                FieldTypeKind::Group { fields } => {
                    for field in fields {
                        if let Ok(child) = path.child(field.key.local_name()) {
                            visit(field, child, out);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut paths = Vec::new();
        for component in &self.components {
            for schema in &component.properties {
                visit(schema, PropertyPath::from(schema.key.clone()), &mut paths);
            }
        }
        paths
    }

    /// `[[requires]]` の依存先をコンポーネント ID で解決する単一の規則。
    ///
    /// 構成コンポーネントの中から、依存元自身を除いて、依存先 ID に一致する
    /// コンポーネントを探す。Scheduler の props 構築と、必須依存の検証
    /// （`resolve_definition`）はこの規則を共有する。満たせない場合は `None`。
    pub fn resolve_requirement<'a>(
        &'a self,
        owner: &ComponentDefinition,
        require: &ComponentRequire,
    ) -> Option<RequirementResolution<'a>> {
        let component_idx = self.capability_index.component.get(&require.component)?;
        let component = &self.components[*component_idx];
        if component.id == owner.id {
            return None;
        }
        Some(match component.properties.as_slice() {
            [] => RequirementResolution::DeclaredOnly { component },
            [schema] => RequirementResolution::Property { component, schema },
            _ => RequirementResolution::Properties { component },
        })
    }
}

/// `[[requires]]` の解決結果。依存先コンポーネントと、渡す値を示す。
pub enum RequirementResolution<'a> {
    /// 依存先がプロパティを1つだけ持つ。その値全体が依存先として渡る。
    Property {
        component: &'a ComponentDefinition,
        schema: &'a PropertySchema,
    },
    /// 依存先が複数のプロパティを持つ。プロパティキーを名前とする Map が渡る。
    Properties { component: &'a ComponentDefinition },
    /// 依存先がプロパティを持たない。渡す値はないが必須依存は満たす。
    DeclaredOnly { component: &'a ComponentDefinition },
}

/// コンポーネントの実行時インスタンス。
///
/// 定義（ComponentDefinition / RuntimeDefinition）は Kind ごとに1つ共有されるが、
/// 状態は Clip Instance ごとに独立する。ネットワーク経由で同期される
/// `crate::project::clip::Clip` とは別物（実行時のみの構造）。
#[derive(Debug, Clone)]
pub struct ClipInstance {
    pub kind_id: NamespacedID,
    pub properties: HashMap<PropertyKey, ClipBindingValue>,
    /// コンポーネントごとの実行時状態。キーはコンポーネント id。
    pub state: HashMap<NamespacedID, FieldValue>,
}

impl ClipInstance {
    /// 指定されたコンポーネント定義からプロパティのデフォルト値を展開して
    /// ClipInstance を作成する。
    pub fn new(kind_id: NamespacedID, components: &[ComponentDefinition]) -> Self {
        let mut schemas = Vec::new();
        for component in components {
            schemas.extend(component.properties.iter().cloned());
        }
        Self {
            kind_id,
            properties: ClipBindingValue::default_properties(&schemas),
            state: HashMap::new(),
        }
    }
}

/// コンポーネント定義の登録・検索・Capability 解決・定義解決を行う。
#[derive(Debug, Default)]
pub struct ComponentRegistry {
    inner: crate::plugin::registry::PluginDefinitionRegistry<NamespacedID, ComponentDefinition>,
}

impl ComponentRegistry {
    pub fn get(&self, id: &NamespacedID) -> Option<&ComponentDefinition> {
        self.inner.get(id)
    }

    pub fn contains(&self, id: &NamespacedID) -> bool {
        self.inner.contains(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&NamespacedID, &ComponentDefinition)> {
        self.inner.iter()
    }

    pub fn len(&self) -> usize {
        self.inner.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.iter().count() == 0
    }

    /// 既存定義と id 衝突があればエラーにして合流させる。
    pub fn merge_component_definitions(
        &mut self,
        definitions: HashMap<NamespacedID, ComponentDefinition>,
    ) -> anyhow::Result<()> {
        self.inner.merge(definitions)
    }

    /// 指定 Capability を提供するコンポーネント定義をすべて返す。
    pub fn by_capability(&self, capability: &ComponentCapability) -> Vec<&ComponentDefinition> {
        self.inner
            .iter()
            .filter(|(_, def)| def.capabilities.contains(capability))
            .map(|(_, def)| def)
            .collect()
    }

    /// 指定 Capability を提供するコンポーネントの id をすべて返す。
    pub fn ids_by_capability(&self, capability: &ComponentCapability) -> Vec<NamespacedID> {
        self.inner
            .iter()
            .filter(|(_, def)| def.capabilities.contains(capability))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// クリップ種別が宣言するコンポーネント列を `RuntimeDefinition` に解決する。
    ///
    /// 宣言順に展開し、同じコンポーネントは二度出さない。
    /// 未定義のコンポーネント参照はエラーとする。
    pub fn resolve_definition(
        &self,
        kind_id: &NamespacedID,
        component_ids: &[NamespacedID],
    ) -> anyhow::Result<RuntimeDefinition> {
        let mut components = Vec::new();
        let mut visited = HashSet::new();
        for id in component_ids {
            if !visited.insert(id.clone()) {
                continue;
            }
            let def = self
                .get(id)
                .with_context(|| format!("component definition `{}` not found", id.full()))?;
            components.push(def.clone());
        }
        let definition = RuntimeDefinition::new(kind_id.clone(), components);
        for component in &definition.components {
            for require in &component.requires {
                if require.required && definition.resolve_requirement(component, require).is_none()
                {
                    bail!(
                        "component `{}` requires component `{}` as `{}` but no component of kind `{}` provides it",
                        component.id.full(),
                        require.component.full(),
                        require.name,
                        kind_id.full()
                    );
                }
            }
        }
        Ok(definition)
    }
}

/// `plugin:local` 形式、またはプラグイン下のローカル ID を NamespacedID に解決する。
pub(crate) fn resolve_namespaced(value: &str, plugin_id: &str) -> anyhow::Result<NamespacedID> {
    if value.contains(':') {
        NamespacedID::parse(value)
    } else {
        NamespacedID::new(plugin_id, value)
    }
}

/// TOML からパースするための中間表現。
#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct ComponentDefinitionRaw {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub editor: Option<String>,
    #[serde(default)]
    pub script: Option<String>,
    #[serde(default)]
    pub properties: Vec<PropertySchemaRaw>,
    #[serde(default)]
    pub requires: Vec<ComponentRequireRaw>,
}

/// TOML の `[[requires]]` の中間表現。
///
/// `name` が依存先コンポーネントの ID そのもの（ローカル ID、または
/// `plugin:local` 形式の名前空間付き ID）で、props での参照名にもなる。
#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct ComponentRequireRaw {
    pub name: String,
    #[serde(default)]
    pub required: bool,
}

impl ComponentDefinitionRaw {
    pub fn resolve(self, plugin_id: &str) -> anyhow::Result<ComponentDefinition> {
        let id = NamespacedID::new(plugin_id, &self.id).with_context(|| {
            format!(
                "invalid component id `{}` in plugin `{}`",
                self.id, plugin_id
            )
        })?;
        let mut capabilities = BTreeSet::new();
        for cap in &self.capabilities {
            capabilities.insert(cap.parse().with_context(|| {
                format!("invalid component capability `{cap}` in `{}`", id.full())
            })?);
        }
        let mut properties = Vec::new();
        for raw in &self.properties {
            properties.push(PropertySchema::parse_for_component(raw.clone(), &id)?);
        }
        PropertySchema::validate_properties(&properties)
            .with_context(|| format!("invalid properties in component `{}`", id.full()))?;
        let mut requires = Vec::new();
        let mut require_names = HashSet::new();
        for raw in &self.requires {
            // `name` は依存先コンポーネントの ID（同一プラグイン内ならローカル
            // ID、他プラグインなら名前空間付き ID）。props での参照名はその
            // ローカル ID になる。
            let component = resolve_namespaced(&raw.name, plugin_id).with_context(|| {
                format!(
                    "invalid require component `{}` in `{}`",
                    raw.name,
                    id.full()
                )
            })?;
            let name = component.local_id().to_string();
            crate::plugin::property::validate_local_name(&name).with_context(|| {
                format!("invalid require name `{}` in `{}`", raw.name, id.full())
            })?;
            if properties.iter().any(|p| p.key.name() == name) {
                bail!(
                    "require name `{}` collides with a property of `{}`",
                    name,
                    id.full()
                );
            }
            if !require_names.insert(name.clone()) {
                bail!("duplicate require name `{}` in `{}`", name, id.full());
            }
            requires.push(ComponentRequire {
                name,
                component,
                required: raw.required,
            });
        }
        Ok(ComponentDefinition {
            id,
            name: self.name,
            capabilities,
            editor: self.editor,
            script: self.script,
            properties,
            requires,
        })
    }
}

/// TOML テキストから `[[components]]` 配列をパースし、プラグインごとの ComponentDefinition マップを返す。
pub fn parse_component_definitions(
    text: &str,
    plugin_id: &str,
) -> anyhow::Result<HashMap<NamespacedID, ComponentDefinition>> {
    #[derive(Debug, Deserialize, Default)]
    struct ComponentsFile {
        #[serde(default)]
        components: Vec<ComponentDefinitionRaw>,
    }

    let parsed: ComponentsFile = toml::from_str(text).map_err(|e| {
        anyhow::anyhow!(
            "failed to parse component definitions TOML in {}: {}",
            plugin_id,
            e
        )
    })?;

    let mut map = HashMap::new();
    for raw in parsed.components {
        let def = raw.resolve(plugin_id)?;
        let id_full = def.id.full().to_string();
        if map.insert(def.id.clone(), def).is_some() {
            anyhow::bail!("duplicate component definition id `{id_full}` in plugin `{plugin_id}`");
        }
    }
    Ok(map)
}

/// FileDropHandler の実行結果です。
#[derive(Debug, Default)]
pub struct FileDropOutcome {
    /// 初期プロパティ（既定値にハンドラの戻り値をマージ済み）。
    pub properties: HashMap<PropertyKey, ClipBindingValue>,
    /// ハンドラが `ctx.set_clip_duration` で指定したクリップ長（秒）。
    /// 未指定なら `None` で、呼び出し側が既定の長さを使います。
    pub clip_duration_seconds: Option<f64>,
}

/// コンポーネントの能力を順に実行するスケジューラ。
///
/// ComponentDefinition に登録された能力（frame-provider, prefetchable など）を、
/// プラグインの Rhai スクリプトの標準関数として呼び出す。
/// 各能力は標準関数名（render_frame, prefetch など）とフックタイミングを持ち、
/// フックタイミング順に実行される。
#[derive(Debug, Default)]
pub struct Scheduler;

impl Scheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// `definition` の各コンポーネントについて、能力に基づく標準関数をフックタイミング順に実行する。
    ///
    /// スクリプトはコンポーネントの所属プラグイン専用のエンジンで実行する。
    pub fn run_clip(
        &self,
        loader: &PluginLoader,
        instance: &ClipInstance,
        definition: &RuntimeDefinition,
        ctx: &mut PluginRenderContext,
    ) -> anyhow::Result<()> {
        self.run_clip_with_properties(loader, &instance.properties, definition, ctx)
    }

    /// `run_clip` のプロパティマップ直接渡し版。呼び出し側が既に
    /// プロパティマップへの参照を持っている場合に、`ClipInstance` を
    /// 構築（＝マップ全体の clone）せずに実行できる。
    pub fn run_clip_with_properties(
        &self,
        loader: &PluginLoader,
        properties: &HashMap<PropertyKey, ClipBindingValue>,
        definition: &RuntimeDefinition,
        ctx: &mut PluginRenderContext,
    ) -> anyhow::Result<()> {
        // 1コンポーネントの失敗で後続を巻き込まない。全コンポーネントを実行し、
        // 失敗はログに残したうえで最初のエラーを返す（呼び出し側の警告は維持する）。
        let mut first_error: Option<anyhow::Error> = None;
        for component in &definition.components {
            if let Err(error) = self.run_component(loader, properties, definition, component, ctx) {
                log::error!(
                    "component `{}` failed, continuing with the rest: {error:#}",
                    component.id
                );
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// クリップがタイムライン上で移動・左エッジ変更されたことを、対応能力を
    /// 持つコンポーネントに通知する。
    ///
    /// 各コンポーネントの関数は `(props, delta_ticks)` を受け取り、プロパティ
    /// パッチ（プロパティパス → 値）を返す。返されたパッチは呼び出し側が
    /// クリップにマージする。コア側はプロパティ ID をハードコードせず、
    /// プラグインが宣言する能力と返されるパスに従う（AGENTS.md 第9条）。
    pub fn notify_clip_move_observable(
        &self,
        loader: &PluginLoader,
        definition: &RuntimeDefinition,
        properties: &HashMap<PropertyKey, ClipBindingValue>,
        delta_ticks: TimelineTick,
    ) -> anyhow::Result<Vec<(PropertyPath, ClipBindingValue)>> {
        let mut patches: Vec<(PropertyPath, ClipBindingValue)> = Vec::new();

        for component in &definition.components {
            if !component
                .capabilities
                .contains(&ComponentCapability::ClipMoveObservable)
            {
                continue;
            }
            let CapabilityCall::ClipMoveObservable { fn_name } =
                ComponentCapability::ClipMoveObservable.call()
            else {
                continue;
            };
            let Some(script) = loader.get_component_script(&component.id) else {
                continue;
            };
            let Some(engine) = loader.plugin_engine(component.id.plugin_id()) else {
                log::warn!(
                    "plugin `{}` not found for clip-move-observable",
                    component.id.full()
                );
                continue;
            };

            let Ok(props) =
                ComponentProps::build_from_properties(definition, properties, component)
            else {
                log::warn!(
                    "failed to build props for component `{}`",
                    component.id.full()
                );
                continue;
            };

            let Ok(result) = script.call::<Dynamic>(engine, fn_name, (props.clone(), delta_ticks))
            else {
                log::warn!("clip-move-observable `{}` failed", component.id.full());
                continue;
            };

            let Some(returned) = result.try_cast::<rhai::Map>() else {
                log::warn!(
                    "clip-move-observable `{}` did not return a property map",
                    component.id.full()
                );
                continue;
            };

            for (address, value) in returned {
                let Ok(path) = PropertyPath::parse_in_context(&address.to_string(), &component.id)
                else {
                    log::warn!(
                        "invalid property address `{address}` returned by `{}`",
                        component.id.full()
                    );
                    continue;
                };
                let Ok(field_value) = dynamic_to_field_value(value) else {
                    log::warn!(
                        "invalid property value for `{address}` returned by `{}`",
                        component.id.full()
                    );
                    continue;
                };
                patches.push((path, ClipBindingValue::Static(field_value)));
            }
        }

        Ok(patches)
    }

    /// FileDropHandler を実行し、戻り値を初期プロパティとして適用します。
    ///
    /// ハンドラにはパスだけでなく素材の寸法・長さと配置設定を持つ
    /// `FileDropContext` を渡します。メディア情報のプローブは `media`
    /// 権限がある場合だけ行い、無い場合は寸法・長さが `()` になります。
    /// `canvas` はドロップ先タイムラインの解像度です。クリップ長は
    /// プロパティではないため、ハンドラが `ctx.set_clip_duration` で
    /// 指定した秒数を結果に含めて返します（tick への変換はタイムラインの
    /// tps を知る呼び出し側の責務です）。
    pub fn file_drop_properties(
        &self,
        loader: &PluginLoader,
        kind_id: &NamespacedID,
        source_path: &str,
        fit_to_screen: bool,
        canvas: Resolution,
    ) -> anyhow::Result<FileDropOutcome> {
        let definition = loader.resolve_component_definition(kind_id)?;
        let handlers: Vec<_> = definition
            .components
            .iter()
            .filter(|component| {
                component
                    .capabilities
                    .contains(&ComponentCapability::FileDropHandler)
            })
            .collect();
        let [handler] = handlers.as_slice() else {
            anyhow::bail!(
                "clip kind `{}` must define exactly one file-drop-handler capability",
                kind_id.full()
            );
        };

        let CapabilityCall::FileDrop { fn_name } = ComponentCapability::FileDropHandler.call()
        else {
            anyhow::bail!("file-drop-handler capability has no function mapping");
        };
        let script = loader.get_component_script(&handler.id).with_context(|| {
            format!(
                "file-drop-handler component `{}` has no script",
                handler.id.full()
            )
        })?;
        let engine = loader
            .plugin_engine(handler.id.plugin_id())
            .ok_or_else(|| anyhow::anyhow!("plugin `{}` not found", handler.id.plugin_id()))?;
        let media = if loader.plugin_allows(handler.id.plugin_id(), PluginPermission::Media) {
            let media = probe_media(std::path::Path::new(source_path));
            if media.is_none() {
                log::warn!(
                    "could not probe media info for dropped file `{source_path}`; \
                     size and duration will be unavailable to the handler"
                );
            }
            media
        } else {
            None
        };
        let context = FileDropContext::new(source_path.to_owned(), media, fit_to_screen, canvas);
        let result = script
            .call::<Dynamic>(engine, fn_name, (context.clone(),))
            .with_context(|| format!("file-drop-handler `{}` failed", handler.id.full()))?;
        let FieldValue::Map(returned_properties) = dynamic_to_field_value(result)? else {
            anyhow::bail!(
                "file-drop-handler `{}` must return a map of property IDs to values",
                handler.id.full()
            );
        };

        let schemas: HashMap<_, _> = definition
            .components
            .iter()
            .flat_map(|component| component.properties.iter())
            .map(|schema| (schema.key.clone(), schema))
            .collect();
        let mut properties = ClipBindingValue::default_properties(
            &schemas
                .values()
                .map(|schema| (*schema).clone())
                .collect::<Vec<_>>(),
        );
        if returned_properties.is_empty() {
            anyhow::bail!(
                "file-drop-handler `{}` returned no property values",
                handler.id.full()
            );
        }

        for (property_id, value) in returned_properties {
            // 戻り値のキーはプロパティアドレス。ハンドラ自身のプロパティは
            // 所有者を省略した相対形（`:#name`）でも書ける。
            let property_id = PropertyKey::parse_in_context(&property_id, &handler.id)
                .with_context(|| {
                    format!("invalid property ID returned by `{}`", handler.id.full())
                })?;
            let schema = schemas.get(&property_id).with_context(|| {
                format!(
                    "file-drop-handler `{}` returned undeclared property `{property_id}`",
                    handler.id.full()
                )
            })?;
            let Some(ClipBindingValue::Static(default_value)) = properties.get_mut(&property_id)
            else {
                anyhow::bail!(
                    "default value for property `{property_id}` is missing or unsupported"
                );
            };
            merge_field_value(default_value, value, &schema.key.to_string())?;
        }

        Ok(FileDropOutcome {
            properties,
            clip_duration_seconds: context.clip_duration_seconds(),
        })
    }

    fn run_component(
        &self,
        loader: &PluginLoader,
        properties: &HashMap<PropertyKey, ClipBindingValue>,
        definition: &RuntimeDefinition,
        component: &ComponentDefinition,
        ctx: &mut PluginRenderContext,
    ) -> anyhow::Result<()> {
        // スクリプトがないコンポーネントはスキップ（GUI 専用定義など）。
        let Some(script) = loader.get_component_script(&component.id) else {
            return Ok(());
        };
        let engine = loader
            .plugin_engine(component.id.plugin_id())
            .ok_or_else(|| anyhow::anyhow!("plugin `{}` not found", component.id.plugin_id()))?;

        // props はサンドボックス化する: 自プロパティと [[requires]] 宣言分の
        // 依存だけが解決できる（例: video の描画スクリプトは requires 経由で
        // transform の変換プロパティを読む）。
        let props = ComponentProps::build_from_properties(definition, properties, component)?;

        // Scheduler 呼び出しの性質を持つ能力だけを、フックタイミング順に呼び出す。
        // FileDrop や Marker の能力は呼び出し規約が異なるため、ここでは対象外。
        let mut calls: Vec<(ComponentHook, &str)> = Vec::new();
        for cap in &component.capabilities {
            if let CapabilityCall::Scheduler { fn_name, hook } = cap.call() {
                calls.push((hook, fn_name));
            }
        }
        calls.sort_by(|a, b| a.0.cmp(&b.0));

        // 最後の呼び出しへは props を move し、それ以外は clone を渡す。
        let last_call = calls.pop();
        for (_, fn_name) in &calls {
            let _ = script
                .call::<Dynamic>(engine, fn_name, (ctx.clone(), props.clone()))
                .with_context(|| {
                    format!(
                        "capability function `{fn_name}` of component `{}` failed",
                        component.id.full()
                    )
                })?;
        }
        if let Some((_, fn_name)) = last_call {
            let _ = script
                .call::<Dynamic>(engine, fn_name, (ctx.clone(), props))
                .with_context(|| {
                    format!(
                        "capability function `{fn_name}` of component `{}` failed",
                        component.id.full()
                    )
                })?;
        }
        Ok(())
    }
}

/// スクリプトが組み立てた値の入れ子の深さの上限。
/// これ以上深い値はスタックを溢れさせる前にエラーにする。
const MAX_VALUE_DEPTH: usize = 64;

fn merge_field_value(
    default: &mut FieldValue,
    returned: FieldValue,
    property_path: &str,
) -> anyhow::Result<()> {
    merge_field_value_with_depth(default, returned, property_path, 0)
}

fn merge_field_value_with_depth(
    default: &mut FieldValue,
    returned: FieldValue,
    property_path: &str,
    depth: usize,
) -> anyhow::Result<()> {
    if depth > MAX_VALUE_DEPTH {
        anyhow::bail!("handler returned a value nested too deeply at `{property_path}`");
    }
    // FileDropHandler はアセット参照を文字列（パスまたは UUID）でしか
    // 返せない。AssetRef スロットへの文字列は、UUID 形式なら参照として
    // 取り込む。生パスは登録を伴うため、作成経路（core の clip_add_core）が
    // 登録して AssetRef へ確定させる前提で、文字列のままスロットへ残す。
    if matches!(default, FieldValue::AssetRef(_)) {
        if let FieldValue::String(text) = &returned {
            let parsed = parse_asset_ref(text).ok();
            *default = match parsed {
                Some(id) => FieldValue::AssetRef(id),
                None => returned,
            };
            return Ok(());
        }
    }
    match (default, returned) {
        (FieldValue::Map(default_values), FieldValue::Map(returned_values)) => {
            for (key, returned_value) in returned_values {
                let default_value = default_values.get_mut(&key).with_context(|| {
                    format!("handler returned undeclared field `{property_path}/{key}`")
                })?;
                merge_field_value_with_depth(
                    default_value,
                    returned_value,
                    &format!("{property_path}/{key}"),
                    depth + 1,
                )?;
            }
        }
        (FieldValue::Array(default_values), FieldValue::Array(returned_values)) => {
            if let Some(default_item) = default_values.first() {
                for (index, returned_item) in returned_values.iter().cloned().enumerate() {
                    let mut expected_item = default_item.clone();
                    merge_field_value_with_depth(
                        &mut expected_item,
                        returned_item,
                        &format!("{property_path}/{index}"),
                        depth + 1,
                    )?;
                }
            }
            *default_values = returned_values;
        }
        (FieldValue::Bool(default_value), FieldValue::Bool(returned_value)) => {
            *default_value = returned_value;
        }
        (FieldValue::Int(default_value), FieldValue::Int(returned_value)) => {
            *default_value = returned_value;
        }
        (FieldValue::Float(default_value), FieldValue::Float(returned_value)) => {
            *default_value = returned_value;
        }
        (FieldValue::Enum(default_value), FieldValue::Enum(returned_value))
        | (FieldValue::String(default_value), FieldValue::String(returned_value)) => {
            *default_value = returned_value;
        }
        (FieldValue::Path(default_value), FieldValue::Path(returned_value)) => {
            *default_value = returned_value;
        }
        (FieldValue::AssetRef(default_value), FieldValue::AssetRef(returned_value)) => {
            *default_value = returned_value;
        }
        (FieldValue::Color(default_value), FieldValue::Color(returned_value)) => {
            *default_value = returned_value;
        }
        (default, returned) => anyhow::bail!(
            "handler returned incompatible value for `{property_path}`: expected {}, got {}",
            field_value_kind(default),
            field_value_kind(&returned)
        ),
    }
    Ok(())
}

fn field_value_kind(value: &FieldValue) -> &'static str {
    match value {
        FieldValue::Bool(_) => "bool",
        FieldValue::Int(_) => "int",
        FieldValue::Float(_) => "float",
        FieldValue::Enum(_) => "enum",
        FieldValue::String(_) => "string",
        FieldValue::Path(_) => "path",
        FieldValue::Color(_) => "color",
        FieldValue::Array(_) => "array",
        FieldValue::Map(_) => "map",
        FieldValue::AssetRef(_) => "asset-ref",
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/clip/component_tests.rs"]
mod tests;
