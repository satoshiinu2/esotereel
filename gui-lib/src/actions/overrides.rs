//! アクション上書き（`core:actions.overrides`）の解決と編集です。
//! 定義側がデフォルトで、ユーザー上書きがフィールド単位で
//! 置き換えます。解決は参照時で、設定変更は即時反映されます。

use esotereel_lib::util::result::EsotereelError;
use std::collections::{BTreeMap, HashMap};

use esotereel_lib::{
    plugin::{
        NamespacedID,
        action::{
            ActionRegistry, ActionSpec, ActionStore, PlacementRule, container_from_entry,
            container_in_subtree, is_surface_container, normalize_category, normalize_key_binding,
        },
        property::value::FieldValue,
        settings::{Layer, declared},
    },
    util::result::LockExt,
};

use crate::{error::TypedResult, state::ClientState};

use super::{info::ActionInfo, parse_container};

pub(super) const OVERRIDES_KEY: &NamespacedID = &declared::ACTIONS_OVERRIDES;

/// 1アクション分のユーザー上書き（`core:actions.overrides`）です。
/// フィールド単位で定義側デフォルトを置き換えます。
#[derive(Debug, Default, Clone)]
pub(super) struct ActionOverride {
    /// キーバインド上書き。空文字列は割り当て解除。
    pub(super) key: Option<String>,
    pub(super) placements: Option<Vec<PlacementRule>>,
    pub(super) category: Option<String>,
    pub(super) label: Option<String>,
    pub(super) icon: Option<String>,
}

/// 上書きがあればそれ、無ければ定義側 placements です。
pub(super) fn effective_placements<'a>(
    spec: &'a ActionSpec,
    overrides: &'a HashMap<NamespacedID, ActionOverride>,
) -> &'a [PlacementRule] {
    overrides
        .get(&spec.id)
        .and_then(|over| over.placements.as_deref())
        .unwrap_or(&spec.placements)
}

/// パッチの一致判定。コンテナパス一致
pub(super) fn same_placement_target(a: &PlacementRule, b: &PlacementRule) -> bool {
    a.container == b.container
}

/// placements の編集・診断用表現（コンテナパス）
pub(super) fn placement_entry(rule: &PlacementRule) -> String {
    rule.container.clone()
}

/// ルールを上書き設定へ保存する値へ戻す
/// `when` / `group` / `weight` が無ければ文字列省略形
pub(super) fn rule_to_override_value(rule: &PlacementRule) -> FieldValue {
    if rule.when.is_none() && rule.group.is_none() && rule.weight == 0 {
        return FieldValue::String(rule.container.clone());
    }
    let mut map = BTreeMap::from([(
        "where".to_string(),
        FieldValue::String(rule.container.clone()),
    )]);
    if let Some(when) = &rule.when {
        map.insert(
            "when".to_string(),
            FieldValue::String(when.source().to_string()),
        );
    }
    if let Some(group) = &rule.group {
        map.insert("group".to_string(), FieldValue::String(group.clone()));
    }
    if rule.weight != 0 {
        map.insert("weight".to_string(), FieldValue::Int(rule.weight));
    }
    FieldValue::Map(map)
}

/// 編集 UI チェックリスト（コンテナパス列）を完全置換の上書き値へ変換
/// 既存実効ルールと同コンテナが残れば引き継ぎ、`when`／`group`／
/// `weight` を静かに落とさない。新規は条件なし追加
pub(super) fn placement_entries_override(
    existing: &[PlacementRule],
    entries: &[&str],
) -> anyhow::Result<Vec<FieldValue>> {
    let mut items = Vec::new();
    for entry in entries {
        let probe = PlacementRule::parse(&container_from_entry(entry)?, None)?;
        let kept: Vec<&PlacementRule> = existing
            .iter()
            .filter(|rule| same_placement_target(rule, &probe))
            .collect();
        if kept.is_empty() {
            items.push(rule_to_override_value(&probe));
        } else {
            items.extend(kept.into_iter().map(rule_to_override_value));
        }
    }
    Ok(items)
}

/// 上書き1要素（文字列省略形／テーブル形）を検証
/// 旧形式 `{ where = "menu", menu = "file" }` と `menu:file` も読む
pub(super) fn parse_override_rule(value: &FieldValue) -> anyhow::Result<PlacementRule> {
    match value {
        FieldValue::String(text) => PlacementRule::parse(&container_from_entry(text)?, None),
        FieldValue::Map(map) => {
            let where_ = match map.get("where") {
                Some(FieldValue::String(text)) => text,
                Some(_) => anyhow::bail!("placement `where` must be a string"),
                None => anyhow::bail!("placement table requires `where`"),
            };
            let when = match map.get("when") {
                Some(FieldValue::String(text)) => Some(text.as_str()),
                Some(_) => anyhow::bail!("placement `when` must be a string"),
                None => None,
            };
            let menu = match map.get("menu") {
                Some(FieldValue::String(text)) => Some(text.as_str()),
                Some(_) => anyhow::bail!("placement `menu` must be a string"),
                None => None,
            };
            let group = match map.get("group") {
                Some(FieldValue::String(text)) => Some(text.as_str()),
                Some(_) => anyhow::bail!("placement `group` must be a string"),
                None => None,
            };
            let weight = match map.get("weight") {
                Some(FieldValue::Int(value)) => *value,
                Some(_) => anyhow::bail!("placement `weight` must be an integer"),
                None => 0,
            };
            if let Some(key) = map
                .keys()
                .find(|key| !matches!(key.as_str(), "where" | "when" | "menu" | "group" | "weight"))
            {
                anyhow::bail!(
                    "unknown placement key `{key}`: expected `where`, `when`, `menu`, `group` or `weight`"
                );
            }
            PlacementRule::parse_full(where_, when, menu, group, weight)
        }
        _ => {
            anyhow::bail!(
                "placement must be a string or a `{{ where, when, group, weight }}` table"
            )
        }
    }
}

pub(super) fn parse_override_rules(items: &[FieldValue]) -> anyhow::Result<Vec<PlacementRule>> {
    items.iter().map(parse_override_rule).collect()
}

/// パッチ形式（`{ add, remove, set }`）を定義側 placements へ適用。順序は remove → set → add
/// `remove`: コンテナサブツリー一致を全除去。`set`: コンテナ一致を全差し替え、無ければ追加
/// `add`: 同じコンテナが既にあれば無操作（既存 `when` 保持のため、条件変更は `set`）
pub(super) fn apply_placement_patch(
    base: &[PlacementRule],
    patch: &BTreeMap<String, FieldValue>,
) -> anyhow::Result<Vec<PlacementRule>> {
    for key in patch.keys() {
        if key != "add" && key != "remove" && key != "set" {
            anyhow::bail!("unknown placements patch key `{key}`: expected add, remove or set");
        }
    }
    let mut rules = base.to_vec();
    if let Some(value) = patch.get("remove") {
        let FieldValue::Array(items) = value else {
            anyhow::bail!("placements patch `remove` must be an array of placement names");
        };
        for item in items {
            let FieldValue::String(text) = item else {
                anyhow::bail!("placements patch `remove` must be an array of placement names");
            };
            // 素の where はサブツリー前方一致。旧 `menu:file` は
            // `file` へ読み替え、旧 `menu` はメニュー側全部を外す
            if text == "menu" {
                rules.retain(|rule| is_surface_container(&rule.container));
            } else {
                let target = container_from_entry(text)?;
                rules.retain(|rule| !container_in_subtree(&rule.container, &target));
            }
        }
    }
    if let Some(value) = patch.get("set") {
        let FieldValue::Array(items) = value else {
            anyhow::bail!("placements patch `set` must be an array");
        };
        for rule in parse_override_rules(items)? {
            rules.retain(|existing| !same_placement_target(existing, &rule));
            rules.push(rule);
        }
    }
    if let Some(value) = patch.get("add") {
        let FieldValue::Array(items) = value else {
            anyhow::bail!("placements patch `add` must be an array");
        };
        for rule in parse_override_rules(items)? {
            if !rules
                .iter()
                .any(|existing| same_placement_target(existing, &rule))
            {
                rules.push(rule);
            }
        }
    }
    Ok(rules)
}

/// 設定値をアクション上書きへ解決
/// 不正フィールドはそのフィールドのみ無視して定義側へ、理由はエラー一覧へ。存在しないアクション ID への
/// 上書きは無視（設定からは消さない）がエラー一覧に残して診断へ
pub(super) fn resolve_action_overrides(
    value: Option<FieldValue>,
    registry: &ActionRegistry,
) -> (HashMap<NamespacedID, ActionOverride>, Vec<EsotereelError>) {
    let mut overrides = HashMap::new();
    let mut errors = Vec::new();
    let Some(FieldValue::Map(map)) = value else {
        return (overrides, errors);
    };
    for (id_text, value) in map {
        let id = match NamespacedID::parse(&id_text) {
            Ok(id) => id,
            Err(error) => {
                errors.push(EsotereelError::ActionOverrideInvalid {
                    action_id: None,
                    action_id_text: id_text,
                    field: None,
                    reason: Box::new(error),
                });
                continue;
            }
        };
        let Some(spec) = registry.get(&id) else {
            errors.push(EsotereelError::ActionOverrideInvalid {
                action_id: Some(id.clone()),
                action_id_text: id.full().to_string(),
                field: None,
                reason: Box::new(EsotereelError::InvalidInput(
                    "action does not exist; override is kept in settings but ignored".to_string(),
                )),
            });
            continue;
        };
        let FieldValue::Map(fields) = value else {
            errors.push(EsotereelError::ActionOverrideInvalid {
                action_id: Some(id.clone()),
                action_id_text: id.full().to_string(),
                field: None,
                reason: Box::new(EsotereelError::InvalidInput(
                    "value must be a table".to_string(),
                )),
            });
            continue;
        };
        let mut over = ActionOverride::default();
        for (field, value) in &fields {
            let result: anyhow::Result<()> = (|| {
                match field.as_str() {
                    "key" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`key` must be a string");
                        };
                        over.key = Some(text.clone());
                    }
                    "placements" => {
                        // 配列は完全置換、テーブルは定義側へのパッチ適用です。
                        over.placements = Some(match value {
                            FieldValue::Array(items) => parse_override_rules(items)?,
                            FieldValue::Map(patch) => {
                                apply_placement_patch(&spec.placements, patch)?
                            }
                            _ => anyhow::bail!(
                                "`placements` must be an array or a `{{ add, remove, set }}` table"
                            ),
                        });
                    }
                    "category" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`category` must be a string");
                        };
                        over.category =
                            Some(esotereel_lib::plugin::action::normalize_category(text)?);
                    }
                    "label" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`label` must be a string");
                        };
                        if text.trim().is_empty() {
                            anyhow::bail!("`label` must not be empty");
                        }
                        over.label = Some(text.clone());
                    }
                    "icon" => {
                        let FieldValue::String(text) = value else {
                            anyhow::bail!("`icon` must be a string");
                        };
                        over.icon = Some(text.clone());
                    }
                    other => anyhow::bail!(
                        "unknown override field `{other}`: expected key, placements, category, label or icon"
                    ),
                }
                Ok(())
            })();
            if let Err(error) = result {
                errors.push(EsotereelError::ActionOverrideInvalid {
                    action_id: Some(id.clone()),
                    action_id_text: id.full().to_string(),
                    field: Some(field.clone()),
                    reason: Box::new(EsotereelError::from_anyhow(&error)),
                });
            }
        }
        overrides.insert(id, over);
    }
    (overrides, errors)
}

impl ClientState {
    /// アクション上書き（`core:actions.overrides`）を解決します。
    /// 参照時に解決するので設定変更が即時反映されます。
    pub(super) fn action_overrides(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<(HashMap<NamespacedID, ActionOverride>, Vec<EsotereelError>)> {
        Ok(resolve_action_overrides(
            self.settings_get_value(OVERRIDES_KEY)?,
            registry,
        ))
    }

    pub(super) fn keybinding_overrides(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let (overrides, _) = self.action_overrides(registry)?;
        Ok(overrides
            .into_iter()
            .filter_map(|(id, over)| over.key.map(|key| (id.full().to_string(), key)))
            .collect())
    }

    pub(super) fn action_info(
        &self,
        spec: &ActionSpec,
        placements: &[PlacementRule],
        over: Option<&ActionOverride>,
        keys: &HashMap<NamespacedID, String>,
    ) -> ActionInfo {
        ActionInfo {
            id: spec.id.full().to_string(),
            label: over
                .and_then(|over| over.label.clone())
                .unwrap_or_else(|| spec.label.clone()),
            tooltip: spec.tooltip.clone(),
            icon: over
                .and_then(|over| over.icon.clone())
                .unwrap_or_else(|| spec.icon.clone().unwrap_or_default()),
            action_type: spec.action_type.as_str().to_string(),
            placements: {
                let mut names: Vec<String> = Vec::new();
                for rule in placements {
                    if !names.contains(&rule.container) {
                        names.push(rule.container.clone());
                    }
                }
                names
            },
            category: over
                .and_then(|over| over.category.clone())
                .unwrap_or_else(|| spec.category.clone()),
            default_key: spec.default_key.clone().unwrap_or_default(),
            key: keys.get(&spec.id).cloned().unwrap_or_default(),
            default_label: spec.label.clone(),
            default_category: spec.category.clone(),
            default_icon: spec.icon.clone().unwrap_or_default(),
            overridden_fields: {
                let mut fields = Vec::new();
                if let Some(over) = over {
                    if over.key.is_some() {
                        fields.push("key".to_string());
                    }
                    if over.placements.is_some() {
                        fields.push("placements".to_string());
                    }
                    if over.category.is_some() {
                        fields.push("category".to_string());
                    }
                    if over.label.is_some() {
                        fields.push("label".to_string());
                    }
                    if over.icon.is_some() {
                        fields.push("icon".to_string());
                    }
                }
                fields
            },
            placement_entries: placements.iter().map(placement_entry).collect(),
            default_placement_entries: spec.placements.iter().map(placement_entry).collect(),
            group: String::new(),
        }
    }
}

impl ClientState {
    /// 指定層でコンテナのレイアウトを設定（表示・順序）
    /// 要素は action id か `container:<path>`。ドラッグ並び替えの保存先
    /// （overrides へは書かない）
    pub fn actions_set_layout(
        &self,
        layer: Layer,
        container: &str,
        entries: Vec<String>,
    ) -> Result<(), EsotereelError> {
        let container = parse_container(container, true).typed()?;
        {
            let store = self.actions_arc();
            let store = store.read_or_err().typed()?;
            if !container.is_empty() && !store.registry.has_container(&container) {
                return Err(EsotereelError::InvalidInput(format!(
                    "container `{container}` does not exist"
                )));
            }
            let (overrides, _) = self.action_overrides(&store.registry).typed()?;
            let mut specs = store.registry.actions().to_vec();
            for spec in &mut specs {
                if let Some(rules) = overrides
                    .get(&spec.id)
                    .and_then(|over| over.placements.as_ref())
                {
                    spec.placements = rules.clone();
                }
            }
            let mut check = ActionStore::from_plugin_actions_and_containers(
                specs,
                store.registry.panels().to_vec(),
                store.registry.containers().to_vec(),
                Vec::new(),
            );
            check.set_layout(&container, entries.clone()).typed()?;
        }
        let mut map = self.layer_layouts(layer).typed()?;
        map.insert(
            container,
            FieldValue::Array(entries.into_iter().map(FieldValue::String).collect()),
        );
        self.settings_set(layer, &declared::ACTIONS_LAYOUTS, FieldValue::Map(map))
    }

    /// 指定層のレイアウト設定を消す（weight → 登録順に戻る）
    pub fn actions_reset_layout(
        &self,
        layer: Layer,
        container: &str,
    ) -> Result<(), EsotereelError> {
        let container = parse_container(container, true).typed()?;
        let mut map = self.layer_layouts(layer).typed()?;
        map.remove(&container);
        self.settings_set(layer, &declared::ACTIONS_LAYOUTS, FieldValue::Map(map))?;
        // 旧キー読み替えが復活しないよう、ルート分は旧キーも消す
        let legacy = match container.as_str() {
            "timeline_toolbar" => Some(&declared::ACTIONS_LAYOUT_TIMELINE_TOOLBAR),
            "timeline_context" => Some(&declared::ACTIONS_LAYOUT_TIMELINE_CONTEXT),
            "assets_context" => Some(&declared::ACTIONS_LAYOUT_ASSETS_CONTEXT),
            "assets_nav" => Some(&declared::ACTIONS_LAYOUT_ASSETS_NAV),
            _ => None,
        };
        if let Some(key) = legacy {
            self.settings_reset(layer, key)?;
        }
        Ok(())
    }

    fn layer_layouts(&self, layer: Layer) -> anyhow::Result<BTreeMap<String, FieldValue>> {
        let settings = self.settings_arc();
        let settings = settings.read_or_err()?;
        match settings.layer_value(layer, &declared::ACTIONS_LAYOUTS) {
            Some(FieldValue::Map(map)) => Ok(map),
            _ => Ok(BTreeMap::new()),
        }
    }

    /// 指定層の上書きマップ生値です（他フィールドを壊さずに
    /// key だけ書き換えるため）。
    pub(super) fn layer_overrides(
        &self,
        layer: Layer,
    ) -> anyhow::Result<BTreeMap<String, FieldValue>> {
        let settings = self.settings_arc();
        let settings = settings.read_or_err()?;
        match settings.layer_value(layer, OVERRIDES_KEY) {
            Some(FieldValue::Map(map)) => Ok(map),
            _ => Ok(BTreeMap::new()),
        }
    }

    pub(super) fn save_layer_overrides(
        &self,
        layer: Layer,
        map: BTreeMap<String, FieldValue>,
    ) -> Result<(), EsotereelError> {
        self.settings_set(layer, OVERRIDES_KEY, FieldValue::Map(map))
    }

    /// 指定層でアクションのキー割り当てを変更します。空文字列で
    /// 割り当て解除です。実効割り当てと競合する場合は保存せず
    /// エラーにします。
    pub fn actions_set_keybinding(
        &self,
        layer: Layer,
        action_id: &str,
        key: &str,
    ) -> Result<(), EsotereelError> {
        let id = NamespacedID::parse(action_id)?;
        let normalized = if key.trim().is_empty() {
            String::new()
        } else {
            normalize_key_binding(key).typed()?
        };
        // 実効割り当てへ仮適用して競合を検証する。
        {
            let store = self.actions_arc();
            let store = store.read_or_err().typed()?;
            let mut effective = self.keybinding_overrides(&store.registry).typed()?;
            effective.insert(id.full().to_string(), normalized.clone());
            store.registry.resolve_keybindings(&effective).typed()?;
        }
        let mut layer_map = self.layer_overrides(layer).typed()?;
        let entry = layer_map
            .entry(id.full().to_string())
            .or_insert_with(|| FieldValue::Map(BTreeMap::new()));
        if !matches!(entry, FieldValue::Map(_)) {
            *entry = FieldValue::Map(BTreeMap::new());
        }
        if let FieldValue::Map(fields) = entry {
            fields.insert("key".to_string(), FieldValue::String(normalized));
        }
        self.save_layer_overrides(layer, layer_map)
    }

    /// 指定層のキー割り当て上書きを1件消します（既定に戻ります）。
    pub fn actions_reset_keybinding(
        &self,
        layer: Layer,
        action_id: &str,
    ) -> Result<(), EsotereelError> {
        self.actions_reset_override(layer, action_id, "key")
    }

    /// 指定層でアクション上書き1フィールド変更。`field` は key / placements /
    /// category / label / icon
    /// placements 値はカンマ区切りコンテナパス列、完全置換で保存。
    /// 残る配置の `when` / `group` / `weight` は既存実効ルールから引き継ぎ
    /// 手書き設定のパッチ形式は編集 UI では作らない
    pub fn actions_set_override(
        &self,
        layer: Layer,
        action_id: &str,
        field: &str,
        value: &str,
    ) -> Result<(), EsotereelError> {
        let id = NamespacedID::parse(action_id)?;
        let stored = match field {
            "key" => {
                let normalized = if value.trim().is_empty() {
                    String::new()
                } else {
                    normalize_key_binding(value).typed()?
                };
                let store = self.actions_arc();
                let store = store.read_or_err().typed()?;
                let mut effective = self.keybinding_overrides(&store.registry).typed()?;
                effective.insert(id.full().to_string(), normalized.clone());
                store.registry.resolve_keybindings(&effective).typed()?;
                FieldValue::String(normalized)
            }
            "placements" => {
                let entries: Vec<&str> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|e| !e.is_empty())
                    .collect();
                let store = self.actions_arc();
                let store = store.read_or_err().typed()?;
                // 残っている配置は既存の実効ルールを引き継ぎ、
                // `when` / `group` を落としません。
                let existing = match store.registry.get(&id) {
                    Some(spec) => {
                        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
                        effective_placements(spec, &overrides).to_vec()
                    }
                    None => Vec::new(),
                };
                let items = placement_entries_override(&existing, &entries).typed()?;
                // 検証（未知コンテナは保存前に弾く）。
                let rules = parse_override_rules(&items).typed()?;
                for rule in &rules {
                    if !store.registry.has_container(&rule.container) {
                        return Err(EsotereelError::InvalidInput(format!(
                            "container `{}` does not exist",
                            rule.container
                        )));
                    }
                }
                FieldValue::Array(items)
            }
            "category" => FieldValue::String(normalize_category(value).typed()?),
            "label" => {
                if value.trim().is_empty() {
                    return Err(EsotereelError::InvalidInput(
                        "`label` must not be empty".to_string(),
                    ));
                }
                FieldValue::String(value.to_string())
            }
            "icon" => FieldValue::String(value.to_string()),
            other => {
                return Err(EsotereelError::InvalidInput(format!(
                    "unknown override field `{other}`: expected key, placements, category, label or icon"
                )));
            }
        };
        let mut layer_map = self.layer_overrides(layer).typed()?;
        let entry = layer_map
            .entry(id.full().to_string())
            .or_insert_with(|| FieldValue::Map(BTreeMap::new()));
        if !matches!(entry, FieldValue::Map(_)) {
            *entry = FieldValue::Map(BTreeMap::new());
        }
        if let FieldValue::Map(fields) = entry {
            fields.insert(field.to_string(), stored);
        }
        self.save_layer_overrides(layer, layer_map)
    }

    /// 指定層のアクション上書きを消します。`field` が空なら全フィールド、
    /// そうでなければそのフィールドだけ既定に戻します。
    pub fn actions_reset_override(
        &self,
        layer: Layer,
        action_id: &str,
        field: &str,
    ) -> Result<(), EsotereelError> {
        let id = NamespacedID::parse(action_id)?;
        let mut layer_map = self.layer_overrides(layer).typed()?;
        if field.is_empty() {
            layer_map.remove(id.full());
        } else if let Some(FieldValue::Map(fields)) = layer_map.get_mut(id.full()) {
            fields.remove(field);
            if fields.is_empty() {
                layer_map.remove(id.full());
            }
        }
        self.save_layer_overrides(layer, layer_map)
    }
}
