//! アクション型付き API。レイアウト解決・キー割り当て解決・実行はここ、C ABI は C 構造体への詰め替えのみ
//! 実行はクライアントのみ、スクリプトのリクエストをサーバーへ送信
//! 分割: [`info`]（GUI へ返す型）、[`overrides`]（上書き解決・編集）、[`executor`]（実行器）、
//! [`diagnostics`]（診断）。一覧取得はここ

mod diagnostics;
mod executor;
mod info;
mod overrides;

use esotereel_lib::util::result::EsotereelError;
use std::collections::{HashMap, HashSet};

use esotereel_lib::{
    plugin::{
        NamespacedID,
        action::{
            ActionRegistry, ActionSpec, ContainerSpec, GUI_SURFACE_ROOTS, PanelSpec, PlacementRule,
            normalize_container_id,
        },
        property::value::FieldValue,
        settings::declared,
    },
    util::result::LockExt,
};

use crate::{error::TypedResult, state::ClientState, vocab::VocabRegistry};

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::plugin::action::{
    ActionSpec as ActionSpecExport, PanelSpec as PanelSpecExport,
};
pub use esotereel_lib::plugin::script::action::ActionInvocation as ActionInvocationExport;
/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::plugin::script::action::{AssetNavKind, HostCommand};
pub use info::{ActionDiagnostic, ActionInfo, ContainerChild, ContainerInfo, GuiHostEffect};

use overrides::{ActionOverride, effective_placements};

/// コンテナパス検証。空文字列はルート（`allow_root` のときだけ）
pub(super) fn parse_container(text: &str, allow_root: bool) -> anyhow::Result<String> {
    if text.is_empty() && allow_root {
        return Ok(String::new());
    }
    normalize_container_id(text)
}

/// GUI が渡したタグ名の集合です。語彙は開いているため検証しません。
pub(super) fn placement_tag_set(tags: &[String]) -> HashSet<String> {
    tags.iter().cloned().collect()
}

pub(super) fn args_available(
    spec: &ActionSpec,
    container: &str,
    tags: &HashSet<String>,
    vocab: &VocabRegistry,
) -> bool {
    if tags.is_empty() {
        return true;
    }
    spec.args.iter().all(|arg| {
        vocab
            .resolve_arg(arg)
            .is_some_and(|definition| definition.is_suppliable(tags, container))
    })
}

#[cfg(test)]
pub(super) fn declares(rules: &[PlacementRule], container: &str) -> bool {
    rules.iter().any(|rule| rule.container == container)
}

pub(super) fn container_info(spec: &ContainerSpec) -> ContainerInfo {
    ContainerInfo {
        id: spec.id.clone(),
        label: spec.label.clone(),
        parent: spec.parent_id().unwrap_or_default().to_string(),
        weight: spec.weight,
        group: spec.group.clone().unwrap_or_default(),
        surface_root: spec.parent_id().is_none() && GUI_SURFACE_ROOTS.contains(&spec.id.as_str()),
    }
}

/// 順序解決前の子候補。`entry` は layout 要素表記
pub(super) struct ChildCandidate {
    pub(super) entry: String,
    pub(super) weight: i64,
    pub(super) is_container: bool,
    pub(super) registration: usize,
    pub(super) child: ContainerChild,
}

/// 子の並びを決める。保存 layout ＞ weight 降順 ＞ 登録順
/// layout があるとき、載っていないアクションは非表示
/// 載っていない子コンテナは後ろに weight 順で付く
pub(super) fn order_children(
    candidates: Vec<ChildCandidate>,
    layout: Option<&[String]>,
) -> Vec<ContainerChild> {
    let mut candidates = candidates;
    // 既定順: weight 降順、同値は子コンテナ先、登録順
    candidates.sort_by(|a, b| {
        b.weight
            .cmp(&a.weight)
            .then_with(|| b.is_container.cmp(&a.is_container))
            .then_with(|| a.registration.cmp(&b.registration))
    });
    let Some(layout) = layout else {
        return candidates.into_iter().map(|c| c.child).collect();
    };
    let mut ordered = Vec::new();
    let mut rest = candidates;
    for entry in layout {
        if let Some(pos) = rest.iter().position(|c| &c.entry == entry) {
            ordered.push(rest.remove(pos).child);
        }
    }
    // layout に無いアクションは隠す。子コンテナは残す
    ordered.extend(rest.into_iter().filter(|c| c.is_container).map(|c| c.child));
    ordered
}

impl ClientState {
    fn current_keys(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<std::collections::HashMap<NamespacedID, String>> {
        registry.keybinding_by_action(&self.keybinding_overrides(registry)?)
    }

    /// コンテナの保存 layout。未設定なら `None`
    /// 旧 `core:actions.layout.<root>` はルート分だけ読み替える
    pub(super) fn layout_entries(
        &self,
        container: &str,
    ) -> Result<Option<Vec<String>>, EsotereelError> {
        if let Some(FieldValue::Map(map)) = self.settings_get_value(&declared::ACTIONS_LAYOUTS)? {
            if let Some(value) = map.get(container) {
                return Ok(Some(parse_layout_value(value)?));
            }
        }
        let legacy = match container {
            "timeline_toolbar" => Some(&declared::ACTIONS_LAYOUT_TIMELINE_TOOLBAR),
            "timeline_context" => Some(&declared::ACTIONS_LAYOUT_TIMELINE_CONTEXT),
            "assets_context" => Some(&declared::ACTIONS_LAYOUT_ASSETS_CONTEXT),
            "assets_nav" => Some(&declared::ACTIONS_LAYOUT_ASSETS_NAV),
            _ => None,
        };
        if let Some(key) = legacy {
            if let Some(value) = self.settings_get_value(key)? {
                return Ok(Some(parse_layout_value(&value)?));
            }
        }
        Ok(None)
    }

    /// 全アクション定義（現在のキー割り当て付き）を返します。
    pub fn actions_all(&self) -> Result<Vec<ActionInfo>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let keys = self.current_keys(&store.registry).typed()?;
        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
        Ok(store
            .registry
            .actions()
            .iter()
            .map(|spec| {
                self.action_info(
                    spec,
                    effective_placements(spec, &overrides),
                    overrides.get(&spec.id),
                    &keys,
                )
            })
            .collect())
    }

    /// コンテナ直下の子（子コンテナ＋アクション）を順序解決して返す
    /// `container` 空文字列はルート群。`when` 偽・args 不足は除く
    pub fn actions_container_children(
        &self,
        container: &str,
        tags: &[String],
    ) -> Result<Vec<ContainerChild>, EsotereelError> {
        let container = parse_container(container, true).typed()?;
        let tags = placement_tag_set(tags);
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let keys = self.current_keys(&store.registry).typed()?;
        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
        let vocab = self.vocab.read_or_err().typed()?;
        let layout = self.layout_entries(&container)?;
        Ok(order_children(
            self.child_candidates(
                &store.registry,
                &container,
                &tags,
                &overrides,
                &keys,
                &vocab,
            ),
            layout.as_deref(),
        ))
    }

    fn child_candidates(
        &self,
        registry: &ActionRegistry,
        container: &str,
        tags: &HashSet<String>,
        overrides: &HashMap<NamespacedID, ActionOverride>,
        keys: &HashMap<NamespacedID, String>,
        vocab: &VocabRegistry,
    ) -> Vec<ChildCandidate> {
        let parent = if container.is_empty() {
            None
        } else {
            Some(container)
        };
        let mut candidates = Vec::new();
        for (index, spec) in registry.containers().iter().enumerate() {
            if spec.parent_id() != parent {
                continue;
            }
            candidates.push(ChildCandidate {
                entry: format!("container:{}", spec.id),
                weight: spec.weight,
                is_container: true,
                registration: index,
                child: ContainerChild::Container(container_info(spec)),
            });
        }
        if container.is_empty() {
            return candidates;
        }
        for (index, spec) in registry.actions().iter().enumerate() {
            let rules = effective_placements(spec, overrides);
            // 同じコンテナに複数ルールなら、一致した中で weight 最大を代表に
            let Some(rule) = rules
                .iter()
                .filter(|rule| rule.container == container && rule.matches(tags))
                .max_by_key(|rule| rule.weight)
            else {
                continue;
            };
            if !args_available(spec, container, tags, vocab) {
                continue;
            }
            let mut info = self.action_info(spec, rules, overrides.get(&spec.id), keys);
            info.group = rule.group.clone().unwrap_or_default();
            candidates.push(ChildCandidate {
                entry: spec.id.full().to_string(),
                weight: rule.weight,
                is_container: false,
                registration: index,
                child: ContainerChild::Action(info),
            });
        }
        candidates
    }

    /// 指定コンテナ直下のアクションを順序解決して返す
    pub fn actions_for_container(
        &self,
        container: &str,
        tags: &[String],
    ) -> Result<Vec<ActionInfo>, EsotereelError> {
        Ok(self
            .actions_container_children(container, tags)?
            .into_iter()
            .filter_map(|child| match child {
                ContainerChild::Action(info) => Some(info),
                ContainerChild::Container(_) => None,
            })
            .collect())
    }

    /// サブツリー全体のアクションを平らに返す（ツールバー／ナビバー用）
    pub fn actions_for_container_subtree(
        &self,
        container: &str,
        tags: &[String],
    ) -> Result<Vec<ActionInfo>, EsotereelError> {
        let container = parse_container(container, false).typed()?;
        let mut out = Vec::new();
        self.collect_subtree_actions(&container, tags, &mut out)?;
        Ok(out)
    }

    fn collect_subtree_actions(
        &self,
        container: &str,
        tags: &[String],
        out: &mut Vec<ActionInfo>,
    ) -> Result<(), EsotereelError> {
        for child in self.actions_container_children(container, tags)? {
            match child {
                ContainerChild::Action(info) => out.push(info),
                ContainerChild::Container(info) => {
                    self.collect_subtree_actions(&info.id, tags, out)?;
                }
            }
        }
        Ok(())
    }

    /// 全パネル定義を返します。
    pub fn actions_panels(&self) -> Result<Vec<PanelSpec>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        Ok(store.registry.panels().to_vec())
    }

    /// コンテナ定義を登録順（親ごと weight 順）に返します。
    pub fn actions_containers(&self) -> Result<Vec<ContainerInfo>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        Ok(store
            .registry
            .containers()
            .iter()
            .map(container_info)
            .collect())
    }

    /// 無効化された action / panel / container と、不正な上書きの理由一覧
    pub fn actions_errors(&self) -> Result<Vec<String>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let mut errors: Vec<String> = store
            .registry
            .errors
            .iter()
            .map(ToString::to_string)
            .collect();
        let (_, override_errors) = self.action_overrides(&store.registry).typed()?;
        errors.extend(override_errors.iter().map(ToString::to_string));
        Ok(errors)
    }
}

fn parse_layout_value(value: &FieldValue) -> Result<Vec<String>, EsotereelError> {
    let FieldValue::Array(items) = value else {
        return Err(EsotereelError::InvalidInput(
            "action layout must be an array of entry strings".to_string(),
        ));
    };
    let mut entries = Vec::new();
    for item in items {
        let FieldValue::String(text) = item else {
            return Err(EsotereelError::InvalidInput(
                "action layout must be an array of entry strings".to_string(),
            ));
        };
        entries.push(text.clone());
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::overrides::*;
    use super::*;
    use std::collections::BTreeMap;

    fn registry() -> ActionRegistry {
        let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]
"#;
        let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
        ActionRegistry::from_plugin_actions_and_containers(
            parsed.actions,
            Vec::new(),
            root_containers(),
            Vec::new(),
        )
    }

    fn root_containers() -> Vec<ContainerSpec> {
        ContainerSpec::parse_toml(
            "[[containers]]\nid = \"timeline_toolbar\"\nlabel = \"Toolbar\"\n\
             [[containers]]\nid = \"timeline_context\"\nlabel = \"Context\"\n\
             [[containers]]\nid = \"assets_context\"\nlabel = \"Assets\"\n\
             [[containers]]\nid = \"window\"\nlabel = \"Window\"\n",
            "std",
        )
        .unwrap()
        .containers
    }

    fn placements_field(value: FieldValue) -> FieldValue {
        FieldValue::Map(BTreeMap::from([("placements".to_string(), value)]))
    }

    fn override_value(entries: Vec<(&str, FieldValue)>) -> Option<FieldValue> {
        Some(FieldValue::Map(
            entries
                .into_iter()
                .map(|(id, value)| (id.to_string(), value))
                .collect(),
        ))
    }

    #[test]
    fn placements_override_replaces_and_empty_hides() {
        let registry = registry();
        let split = NamespacedID::parse("std:split").unwrap();

        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:split",
                placements_field(FieldValue::Array(vec![FieldValue::Map(
                    [
                        (
                            "where".to_string(),
                            FieldValue::String("timeline_context".into()),
                        ),
                        ("when".to_string(), FieldValue::String("#clip".into())),
                    ]
                    .into_iter()
                    .collect(),
                )])),
            )]),
            &registry,
        );
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].container, "timeline_context");
        assert!(rules[0].matches(&HashSet::from(["clip".to_string()])));
        assert!(!rules[0].matches(&HashSet::new()));

        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:split",
                placements_field(FieldValue::Array(Vec::new())),
            )]),
            &registry,
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(overrides[&split].placements.as_ref().unwrap().len(), 0);
    }

    #[test]
    fn invalid_placements_override_falls_back_with_error() {
        let registry = registry();
        let split = NamespacedID::parse("std:split").unwrap();
        for bad in [
            FieldValue::Array(vec![FieldValue::String("Nowhere!".into())]),
            FieldValue::String("timeline_context".into()),
        ] {
            let (overrides, errors) = resolve_action_overrides(
                override_value(vec![("std:split", placements_field(bad))]),
                &registry,
            );
            assert!(overrides[&split].placements.is_none(), "{overrides:?}");
            assert_eq!(errors.len(), 1, "{errors:?}");
        }

        // 存在しないアクションへの上書きは無視されるが、無言ではなく
        // 診断に出るようエラー一覧へ残る。
        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:missing",
                placements_field(FieldValue::Array(vec![FieldValue::String(
                    "timeline_toolbar".into(),
                )])),
            )]),
            &registry,
        );
        assert!(overrides.is_empty());
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(matches!(
            &errors[0],
            EsotereelError::ActionOverrideInvalid {
                action_id: Some(id),
                ..
            } if id.full() == "std:missing"
        ));
    }

    fn patch_value(entries: Vec<(&str, FieldValue)>) -> FieldValue {
        FieldValue::Map(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect(),
        )
    }

    fn rule_table(where_: &str, when: Option<&str>) -> FieldValue {
        let mut map =
            BTreeMap::from([("where".to_string(), FieldValue::String(where_.to_string()))]);
        if let Some(when) = when {
            map.insert("when".to_string(), FieldValue::String(when.to_string()));
        }
        FieldValue::Map(map)
    }

    #[test]
    fn placements_patch_add_remove_set() {
        // 定義側: timeline_context（#clip 条件付き）だけ。
        let text = r##"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
placements = [{ where = "timeline_context", when = "#clip" }]
"##;
        let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
        let registry = ActionRegistry::from_plugin_actions_and_containers(
            parsed.actions,
            Vec::new(),
            root_containers(),
            Vec::new(),
        );
        let split = NamespacedID::parse("std:split").unwrap();
        let resolve = |value: FieldValue| {
            resolve_action_overrides(
                override_value(vec![("std:split", placements_field(value))]),
                &registry,
            )
        };

        // add は既存の when を残したまま足す。同じ where の add は重複させない。
        let (overrides, errors) = resolve(patch_value(vec![(
            "add",
            FieldValue::Array(vec![
                FieldValue::String("timeline_toolbar".into()),
                rule_table("timeline_context", None),
            ]),
        )]));
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 2);
        assert!(rules.iter().any(|rule| {
            rule.container == "timeline_context"
                && rule.matches(&HashSet::from(["clip".to_string()]))
                && !rule.matches(&HashSet::new())
        }));

        // remove → set → add の順で適用される。
        let (overrides, errors) = resolve(patch_value(vec![
            (
                "remove",
                FieldValue::Array(vec![FieldValue::String("timeline_context".into())]),
            ),
            (
                "set",
                FieldValue::Array(vec![rule_table("assets_context", Some("#asset"))]),
            ),
            (
                "add",
                FieldValue::Array(vec![FieldValue::String("timeline_context".into())]),
            ),
        ]));
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 2);
        assert!(declares(rules, "assets_context"));
        assert!(
            rules.iter().any(|rule| {
                rule.container == "timeline_context" && rule.matches(&HashSet::new())
            })
        );

        // set は既存の where を差し替える（when の付け替え）。
        let (overrides, errors) = resolve(patch_value(vec![(
            "set",
            FieldValue::Array(vec![rule_table("timeline_context", Some("#layer"))]),
        )]));
        assert!(errors.is_empty(), "{errors:?}");
        let rules = overrides[&split].placements.as_ref().unwrap();
        assert_eq!(rules.len(), 1);
        assert!(!rules[0].matches(&HashSet::from(["clip".to_string()])));
        assert!(rules[0].matches(&HashSet::from(["layer".to_string()])));

        // 不正なパッチはそのアクションだけ無視される。
        for bad in [
            patch_value(vec![("append", FieldValue::Array(Vec::new()))]),
            patch_value(vec![(
                "remove",
                FieldValue::Array(vec![FieldValue::String("Nowhere!".into())]),
            )]),
            patch_value(vec![("add", FieldValue::String("timeline_toolbar".into()))]),
        ] {
            let (overrides, errors) = resolve(bad);
            assert!(overrides[&split].placements.is_none(), "{overrides:?}");
            assert_eq!(errors.len(), 1, "{errors:?}");
        }
    }

    #[test]
    fn args_declaration_filters_context_listing() {
        let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
args = ["clip", "time"]
placements = ["timeline_context"]
"#;
        let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
        let spec = &parsed.actions[0];
        // GUI の申告に相当する語彙レジストリを用意する。
        let mut vocab = VocabRegistry::default();
        vocab.register(
            Vec::new(),
            vec![
                crate::vocab::ActionArgDefinition {
                    name: "clip".to_string(),
                    source: "gui".to_string(),
                    supplied_when_tags: vec!["clip".to_string()],
                    supplied_in_containers: Vec::new(),
                },
                crate::vocab::ActionArgDefinition {
                    name: "time".to_string(),
                    source: "gui".to_string(),
                    supplied_when_tags: Vec::new(),
                    supplied_in_containers: vec![
                        "timeline_toolbar".to_string(),
                        "timeline_context".to_string(),
                    ],
                },
            ],
        );
        let clip_tags: HashSet<String> = ["clip".to_string()].into_iter().collect();
        let layer_tags: HashSet<String> = ["layer".to_string()].into_iter().collect();
        assert!(args_available(spec, "timeline_context", &clip_tags, &vocab));
        assert!(!args_available(
            spec,
            "timeline_context",
            &layer_tags,
            &vocab
        ));
        // サブコンテナでも供給先の配下として渡せる
        assert!(args_available(
            spec,
            "timeline_context/export",
            &clip_tags,
            &vocab
        ));
        // タグなし（ツールバー等の常設表示）ではフィルタしない。
        assert!(args_available(
            spec,
            "timeline_toolbar",
            &HashSet::new(),
            &vocab
        ));
    }

    #[test]
    fn action_overrides_unified_fields() {
        let registry = registry();
        let split = NamespacedID::parse("std:split").unwrap();
        let (overrides, errors) = resolve_action_overrides(
            override_value(vec![(
                "std:split",
                patch_value(vec![
                    ("key", FieldValue::String("Ctrl+Shift+S".into())),
                    ("category", FieldValue::String("My / Clips".into())),
                    ("label", FieldValue::String("Cut".into())),
                    ("icon", FieldValue::String(":/icons/cut.svg".into())),
                    // 不正フィールドはそのフィールドだけ無視される。
                    ("bogus", FieldValue::String("x".into())),
                ]),
            )]),
            &registry,
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        let over = &overrides[&split];
        assert_eq!(over.key.as_deref(), Some("Ctrl+Shift+S"));
        assert_eq!(over.category.as_deref(), Some("My/Clips"));
        assert_eq!(over.label.as_deref(), Some("Cut"));
        assert_eq!(over.icon.as_deref(), Some(":/icons/cut.svg"));
        assert!(over.placements.is_none());
    }

    #[test]
    fn override_error_detail_attributes_exact_action_id() {
        // ID が部分文字列関係（core:cut と core:cut_all）でも、
        // エラー詳細の action_id で正確に帰属できること。
        let text = r#"
[[actions]]
id = "cut"
label = "Cut"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]

[[actions]]
id = "cut_all"
label = "Cut All"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]
"#;
        let parsed = ActionSpec::parse_toml(text, "core", None, None).unwrap();
        let registry = ActionRegistry::from_plugin_actions_and_containers(
            parsed.actions,
            Vec::new(),
            root_containers(),
            Vec::new(),
        );
        let (_, errors) = resolve_action_overrides(
            override_value(vec![(
                "core:cut_all",
                placements_field(FieldValue::String("timeline_context".into())),
            )]),
            &registry,
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        let EsotereelError::ActionOverrideInvalid {
            action_id, field, ..
        } = &errors[0]
        else {
            panic!("expected ActionOverrideInvalid, got {:?}", errors[0]);
        };
        assert_eq!(
            action_id.as_ref().map(|id| id.full().to_string()),
            Some("core:cut_all".to_string())
        );
        assert_eq!(field.as_deref(), Some("placements"));
        assert!(
            errors[0]
                .to_string()
                .starts_with("action override `placements` for `core:cut_all` ignored: "),
            "{}",
            errors[0]
        );
    }

    #[test]
    fn placement_entries_override_keeps_when_group_and_weight() {
        let existing = vec![
            PlacementRule::parse_full("timeline_context", Some("#clip"), None, None, 5).unwrap(),
            PlacementRule::parse_full("menu", None, Some("window"), Some("panels"), 0).unwrap(),
            PlacementRule::parse("timeline_toolbar", None).unwrap(),
        ];
        // timeline_toolbar のチェックを外し、assets_context を新規追加。
        let items = placement_entries_override(
            &existing,
            &["timeline_context", "window", "assets_context"],
        )
        .unwrap();
        let rules = parse_override_rules(&items).unwrap();
        assert_eq!(rules.len(), 3);
        assert!(rules[0].matches(&HashSet::from(["clip".to_string()])));
        assert!(!rules[0].matches(&HashSet::new()));
        assert_eq!(rules[0].weight, 5);
        assert_eq!(rules[1].container, "window");
        assert_eq!(rules[1].group.as_deref(), Some("panels"));
        assert_eq!(rules[2].container, "assets_context");
        assert!(rules[2].when.is_none());
    }
    #[test]
    fn order_children_layout_beats_weight_beats_registration() {
        fn candidate(
            entry: &str,
            weight: i64,
            is_container: bool,
            registration: usize,
        ) -> ChildCandidate {
            let child = if is_container {
                ContainerChild::Container(ContainerInfo {
                    id: entry.trim_start_matches("container:").to_string(),
                    label: entry.to_string(),
                    parent: String::new(),
                    weight,
                    group: String::new(),
                    surface_root: false,
                })
            } else {
                ContainerChild::Action(ActionInfo {
                    id: entry.to_string(),
                    label: entry.to_string(),
                    tooltip: String::new(),
                    icon: String::new(),
                    action_type: String::new(),
                    placements: Vec::new(),
                    category: String::new(),
                    default_key: String::new(),
                    key: String::new(),
                    default_label: String::new(),
                    default_category: String::new(),
                    default_icon: String::new(),
                    overridden_fields: Vec::new(),
                    placement_entries: Vec::new(),
                    default_placement_entries: Vec::new(),
                    group: String::new(),
                })
            };
            ChildCandidate {
                entry: entry.to_string(),
                weight,
                is_container,
                registration,
                child,
            }
        }
        fn entries(children: &[ContainerChild]) -> Vec<String> {
            children
                .iter()
                .map(|child| match child {
                    ContainerChild::Container(info) => format!("container:{}", info.id),
                    ContainerChild::Action(info) => info.id.clone(),
                })
                .collect()
        }
        let make = || {
            vec![
                candidate("std:a", 0, false, 0),
                candidate("container:sub", 0, true, 0),
                candidate("std:b", 10, false, 1),
                candidate("std:c", 0, false, 2),
            ]
        };
        // weight 最大が先、同値は子コンテナ先・登録順
        assert_eq!(
            entries(&order_children(make(), None)),
            ["std:b", "container:sub", "std:a", "std:c"]
        );
        // 保存 layout が weight に勝ち、載っていないアクションは隠れる
        let layout = vec!["std:c".to_string(), "std:b".to_string()];
        assert_eq!(
            entries(&order_children(make(), Some(&layout))),
            ["std:c", "std:b", "container:sub"]
        );
    }

    #[test]
    fn placements_patch_remove_matches_subtree_and_legacy_menu() {
        let base = vec![
            PlacementRule::parse("timeline_context", None).unwrap(),
            PlacementRule::parse("timeline_context/export", None).unwrap(),
            PlacementRule::parse("file", None).unwrap(),
            PlacementRule::parse("timeline_toolbar", None).unwrap(),
        ];
        let patch = BTreeMap::from([(
            "remove".to_string(),
            FieldValue::Array(vec![FieldValue::String("timeline_context".into())]),
        )]);
        let rules = apply_placement_patch(&base, &patch).unwrap();
        assert_eq!(
            rules
                .iter()
                .map(|r| r.container.as_str())
                .collect::<Vec<_>>(),
            ["file", "timeline_toolbar"]
        );
        // 旧 remove = ["menu"] はメニュー側だけ外す
        let patch = BTreeMap::from([(
            "remove".to_string(),
            FieldValue::Array(vec![FieldValue::String("menu".into())]),
        )]);
        let rules = apply_placement_patch(&base, &patch).unwrap();
        assert!(rules.iter().all(|r| r.container != "file"));
        assert_eq!(rules.len(), 3);
    }
}
