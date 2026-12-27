//! アクション上書き（`core:actions.overrides`）の解決と編集です。
//! 定義側がデフォルトで、ユーザー上書きがフィールド単位で
//! 置き換えます。解決は参照時で、設定変更は即時反映されます。

use esotereel_lib::util::result::EsotereelError;
use std::collections::{BTreeMap, HashMap};

use esotereel_lib::{
    plugin::{
        NamespacedID,
        action::{
            ActionRegistry, ActionSpec, ActionStore, PlacementRule, normalize_category, normalize_key_binding,
            normalize_menu_id,
        },
        property::value::FieldValue,
        settings::{Layer, declared},
    },
    util::result::LockExt,
};

use crate::{error::TypedResult, state::ClientState};

use super::{info::ActionInfo, parse_placement};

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

/// パッチの一致判定です。メニュー配置はメニュー id まで含めて
/// 一致とみなします。
pub(super) fn same_placement_target(a: &PlacementRule, b: &PlacementRule) -> bool {
    a.placement == b.placement && a.menu == b.menu
}

/// placements の編集・診断用表現です（`menu:file` 形式）。
pub(super) fn placement_entry(rule: &PlacementRule) -> String {
    match &rule.menu {
        Some(menu) => format!("menu:{menu}"),
        None => AsRef::<str>::as_ref(&rule.placement).to_string(),
    }
}

/// ルールを上書き設定へ保存する値へ戻します。`when` / `menu` /
/// `group` が無ければ文字列省略形、あればテーブル形です。
pub(super) fn rule_to_override_value(rule: &PlacementRule) -> FieldValue {
    if rule.when.is_none() && rule.menu.is_none() && rule.group.is_none() {
        return FieldValue::String(AsRef::<str>::as_ref(&rule.placement).to_string());
    }
    let mut map = BTreeMap::from([(
        "where".to_string(),
        FieldValue::String(AsRef::<str>::as_ref(&rule.placement).to_string()),
    )]);
    if let Some(when) = &rule.when {
        map.insert(
            "when".to_string(),
            FieldValue::String(when.source().to_string()),
        );
    }
    if let Some(menu) = &rule.menu {
        map.insert("menu".to_string(), FieldValue::String(menu.clone()));
    }
    if let Some(group) = &rule.group {
        map.insert("group".to_string(), FieldValue::String(group.clone()));
    }
    FieldValue::Map(map)
}

/// 編集 UI のチェックリスト（配置名列）を完全置換の上書き値へ変換
/// します。既存の実効ルールと同じ配置先が残っている場合は、その
/// ルールをそのまま引き継ぎ、`when` 条件式やメニューの `group` を
/// 静かに落としません。新しく付けた配置は条件なしで追加します。
pub(super) fn placement_entries_override(
    existing: &[PlacementRule],
    entries: &[&str],
) -> anyhow::Result<Vec<FieldValue>> {
    let mut items = Vec::new();
    for entry in entries {
        let probe = if let Some(menu) = entry.strip_prefix("menu:") {
            PlacementRule::parse_full("menu", None, Some(menu), None)?
        } else {
            PlacementRule::parse(entry, None)?
        };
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

/// 上書き1要素（文字列省略形／`{ where, when }` テーブル形）を検証します。
pub(super) fn parse_override_rule(value: &FieldValue) -> anyhow::Result<PlacementRule> {
    match value {
        FieldValue::String(text) => PlacementRule::parse(text, None),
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
            if let Some(key) = map
                .keys()
                .find(|key| !matches!(key.as_str(), "where" | "when" | "menu" | "group"))
            {
                anyhow::bail!(
                    "unknown placement key `{key}`: expected `where`, `when`, `menu` or `group`"
                );
            }
            PlacementRule::parse_full(where_, when, menu, group)
        }
        _ => {
            anyhow::bail!("placement must be a string or a `{{ where, when, menu, group }}` table")
        }
    }
}

/// `ctx.actions(id)` の再帰実行器です。状態全体は持たず、実行に必要な
/// 共有ハンドルだけを持ちます。

pub(super) fn parse_override_rules(items: &[FieldValue]) -> anyhow::Result<Vec<PlacementRule>> {
    items.iter().map(parse_override_rule).collect()
}

/// パッチ形式（`{ add, remove, set }`）を定義側 placements へ適用します。
///
/// 適用順序は remove → set → add です。`remove` は where が一致する
/// ルールを全て外し、`set` は where が一致するルールを全て差し替え
/// （無ければ追加）、`add` は同じ where が既にあれば何もしません
/// （既存の `when` を残すため。条件を変えたいときは `set` を使います）。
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
            // `menu:file` 形式ならそのメニューだけ、`menu` なら
            // メニュー配置全部を外します。
            if let Some(menu) = text.strip_prefix("menu:") {
                let menu = normalize_menu_id(menu)?;
                rules.retain(|rule| rule.menu.as_deref() != Some(menu.as_str()));
            } else {
                let placement = parse_placement(text)?;
                rules.retain(|rule| rule.placement != placement);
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

/// 設定値をアクション上書きへ解決します。不正なフィールドはその
/// フィールドだけ無視して定義側へ戻し、理由をエラー一覧へ返します。
/// 存在しないアクション ID への上書きは無視します（設定からは
/// 消しません）が、無言にはせずエラー一覧へ残して診断に出します。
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
                    let name = AsRef::<str>::as_ref(&rule.placement).to_string();
                    if !names.contains(&name) {
                        names.push(name);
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
            menu_group: String::new(),
        }
    }

}

impl ClientState {
    /// 指定層のレイアウトを設定します（表示・順序）。
    pub fn actions_set_layout(
        &self,
        layer: Layer,
        placement: &str,
        ids: Vec<String>,
    ) -> Result<(), EsotereelError> {
        let placement = parse_placement(placement).typed()?;
        let parsed: Vec<NamespacedID> = ids
            .iter()
            .map(|text| NamespacedID::parse(text))
            .collect::<Result<_, _>>()?;
        {
            let store = self.actions_arc();
            let store = store.read_or_err().typed()?;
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
            let mut check = ActionStore::from_plugin_actions(
                specs,
                store.registry.panels().to_vec(),
                Vec::new(),
            );
            check.set_layout(placement, parsed).typed()?;
        }
        let value = FieldValue::Array(ids.into_iter().map(FieldValue::String).collect());
        self.settings_set(layer, &placement.layout_key(), value)
    }

    /// 指定層のレイアウト設定を消します（登録順に戻ります）。
    pub fn actions_reset_layout(
        &self,
        layer: Layer,
        placement: &str,
    ) -> Result<(), EsotereelError> {
        let placement = parse_placement(placement).typed()?;
        self.settings_reset(layer, &placement.layout_key())
    }

    /// 指定層の上書きマップ生値です（他フィールドを壊さずに
    /// key だけ書き換えるため）。
    pub(super) fn layer_overrides(&self, layer: Layer) -> anyhow::Result<BTreeMap<String, FieldValue>> {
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

    /// 指定層でアクション上書きの1フィールドを変更します。
    /// `field` は key / placements / category / label / icon です。
    /// placements の値はカンマ区切りの配置名列（`timeline_toolbar` /
    /// `menu:file` 形式）で、完全置換として保存します。残っている
    /// 配置の `when` 式とメニューの `group` は既存の実効ルールから
    /// 引き継ぎます（手書き設定のパッチ形式は編集 UI では作りません）。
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
                // 検証（未知メニュー等は保存前に弾く）。
                let rules = parse_override_rules(&items).typed()?;
                for rule in &rules {
                    if let Some(menu) = &rule.menu {
                        if !store.registry.has_menu(menu) {
                            return Err(EsotereelError::InvalidInput(format!(
                                "menu `{menu}` does not exist"
                            )));
                        }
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
