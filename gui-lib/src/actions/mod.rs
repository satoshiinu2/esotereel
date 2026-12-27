//! アクションの型付き API です。
//!
//! レイアウト解決・キー割り当て解決・アクション実行はここに置き、
//! C ABI 側は定義を C 構造体へ詰めるだけにします。実行は
//! クライアントだけで行い、スクリプトが積んだリクエストを
//! サーバーへ送ります。
//!
//! 分割: [`info`]（GUI へ返す型）、[`overrides`]（上書き解決・
//! 編集）、[`executor`]（実行器）、[`diagnostics`]（診断）。
//! 一覧取得はこのモジュールに残します。

mod diagnostics;
mod executor;
mod info;
mod overrides;

use esotereel_lib::util::result::EsotereelError;
use std::{
    collections::HashSet,
    str::FromStr,
};

use esotereel_lib::{
    plugin::{
        NamespacedID,
        action::{
            ActionPlacement, ActionRegistry, ActionSpec, MenuSpec,
            PanelSpec, PlacementRule, VariantArray,
            normalize_menu_id,
        },
        property::value::FieldValue,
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
pub use info::{ActionDiagnostic, ActionInfo, GuiHostEffect, MenuInfo};

use overrides::effective_placements;

pub(super) fn parse_placement(text: &str) -> anyhow::Result<ActionPlacement> {
    ActionPlacement::from_str(text).map_err(|_| {
        anyhow::anyhow!(
            "unknown placement `{text}`: expected {}",
            ActionPlacement::VARIANTS
                .iter()
                .map(|variant| AsRef::<str>::as_ref(variant))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

/// GUI が渡したタグ名の集合です。語彙は開いているため検証しません。
pub(super) fn placement_tag_set(tags: &[String]) -> HashSet<String> {
    tags.iter().cloned().collect()
}

pub(super) fn args_available(
    spec: &ActionSpec,
    placement: ActionPlacement,
    tags: &HashSet<String>,
    vocab: &VocabRegistry,
) -> bool {
    if tags.is_empty() {
        return true;
    }
    spec.args.iter().all(|arg| {
        vocab.resolve_arg(arg).is_some_and(|definition| {
            definition.is_suppliable(tags, AsRef::<str>::as_ref(&placement))
        })
    })
}

pub(super) fn declares(rules: &[PlacementRule], placement: ActionPlacement) -> bool {
    rules.iter().any(|rule| rule.placement == placement)
}

/// パッチの一致判定です。メニュー配置はメニュー id まで含めて
/// 一致とみなします。

impl ClientState {
    fn current_keys(
        &self,
        registry: &ActionRegistry,
    ) -> anyhow::Result<std::collections::HashMap<NamespacedID, String>> {
        registry.keybinding_by_action(&self.keybinding_overrides(registry)?)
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

    /// 指定 placement のレイアウト順にアクション定義を返します。
    /// レイアウトは設定（プロジェクト層がユーザー層を上書き）で決まり、
    /// 未設定なら登録順です。保存済みレイアウトに残った未知の id や
    /// その placement を宣言しなくなった action は、警告を出して
    /// 読み飛ばします（配置が廃止されてもツールバー全体を落としません）。
    /// `tags` はメニュー対象のタグ名（`clip` / `layer` / `folder` /
    /// `asset` / `empty`）です。placements の `when` 条件が偽の
    /// アクションは返しません。レイアウト（並び順）とは直交します。
    pub fn actions_for_placement(
        &self,
        placement: &str,
        tags: &[String],
    ) -> Result<Vec<ActionInfo>, EsotereelError> {
        let placement = parse_placement(placement).typed()?;
        let tags = placement_tag_set(tags);
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let keys = self.current_keys(&store.registry).typed()?;
        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
        let vocab = self.vocab.read_or_err().typed()?;
        let ids = match self.settings_get_value(&placement.layout_key())? {
            Some(FieldValue::Array(items)) => {
                let mut ids = Vec::new();
                for item in items {
                    let FieldValue::String(text) = item else {
                        return Err(EsotereelError::InvalidInput(
                            "action layout must be an array of action id strings".to_string(),
                        ));
                    };
                    ids.push(NamespacedID::parse(&text)?);
                }
                ids.retain(|id| {
                    let keep = store.registry.get(id).is_some_and(|spec| {
                        declares(effective_placements(spec, &overrides), placement)
                    });
                    if !keep {
                        log::warn!(
                            "ignoring stale action `{id}` in {} layout",
                            AsRef::<str>::as_ref(&placement)
                        );
                    }
                    keep
                });
                ids
            }
            // 未設定なら登録順のうち、実効 placements がこの配置を含むもの全部。
            _ => store
                .registry
                .actions()
                .iter()
                .filter(|spec| declares(effective_placements(spec, &overrides), placement))
                .map(|spec| spec.id.clone())
                .collect(),
        };
        Ok(ids
            .iter()
            .filter_map(|id| store.registry.get(id))
            .filter(|spec| {
                args_available(spec, placement, &tags, &vocab)
                    && effective_placements(spec, &overrides)
                        .iter()
                        .any(|rule| rule.placement == placement && rule.matches(&tags))
            })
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

    /// 全パネル定義を返します。
    pub fn actions_panels(&self) -> Result<Vec<PanelSpec>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        Ok(store.registry.panels().to_vec())
    }

    /// メニュー階層定義を登録順に返します。
    pub fn actions_menus(&self) -> Result<Vec<MenuInfo>, EsotereelError> {
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        Ok(store
            .registry
            .menus()
            .iter()
            .map(|menu: &MenuSpec| MenuInfo {
                id: menu.id.clone(),
                label: menu.label.clone(),
                parent: menu.parent_id().unwrap_or_default().to_string(),
            })
            .collect())
    }

    /// 指定メニューに入るアクションを登録順に返します。when 条件と
    /// args 宣言の表示フィルタは文脈メニューと同じ規則です。
    /// 上書き（完全置換・パッチ）も効きます。
    pub fn actions_for_menu(
        &self,
        menu_id: &str,
        tags: &[String],
    ) -> Result<Vec<ActionInfo>, EsotereelError> {
        let menu_id = normalize_menu_id(menu_id).typed()?;
        let tags = placement_tag_set(tags);
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let keys = self.current_keys(&store.registry).typed()?;
        let (overrides, _) = self.action_overrides(&store.registry).typed()?;
        let vocab = self.vocab.read_or_err().typed()?;
        let mut infos = Vec::new();
        for spec in store.registry.actions() {
            let rules = effective_placements(spec, &overrides);
            let Some(rule) = rules.iter().find(|rule| {
                rule.placement == ActionPlacement::Menu
                    && rule.menu.as_deref() == Some(menu_id.as_str())
                    && rule.matches(&tags)
            }) else {
                continue;
            };
            if !args_available(spec, ActionPlacement::Menu, &tags, &vocab) {
                continue;
            }
            let mut info = self.action_info(spec, rules, overrides.get(&spec.id), &keys);
            info.menu_group = rule.group.clone().unwrap_or_default();
            infos.push(info);
        }
        Ok(infos)
    }

    /// 無効化された action / panel と、不正なアクション上書きの
    /// 理由一覧を返します。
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use super::overrides::*;
    use super::*;

    fn registry() -> ActionRegistry {
        let text = r#"
[[actions]]
id = "split"
label = "Split"
script = "actions/group.rhai"
placements = ["timeline_toolbar"]
"#;
        let parsed = ActionSpec::parse_toml(text, "std", None, None).unwrap();
        ActionRegistry::from_plugin_actions(parsed.actions, Vec::new(), Vec::new())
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
        assert_eq!(rules[0].placement, ActionPlacement::TimelineContext);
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
            FieldValue::Array(vec![FieldValue::String("nowhere".into())]),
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
        let registry = ActionRegistry::from_plugin_actions(parsed.actions, Vec::new(), Vec::new());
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
            rule.placement == ActionPlacement::TimelineContext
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
        assert!(declares(rules, ActionPlacement::AssetsContext));
        assert!(rules.iter().any(|rule| {
            rule.placement == ActionPlacement::TimelineContext && rule.matches(&HashSet::new())
        }));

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
                FieldValue::Array(vec![FieldValue::String("nowhere".into())]),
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
                    supplied_in_placements: Vec::new(),
                },
                crate::vocab::ActionArgDefinition {
                    name: "time".to_string(),
                    source: "gui".to_string(),
                    supplied_when_tags: Vec::new(),
                    supplied_in_placements: vec![
                        "timeline_toolbar".to_string(),
                        "timeline_context".to_string(),
                    ],
                },
            ],
        );
        let clip_tags: HashSet<String> = ["clip".to_string()].into_iter().collect();
        let layer_tags: HashSet<String> = ["layer".to_string()].into_iter().collect();
        assert!(args_available(
            spec,
            ActionPlacement::TimelineContext,
            &clip_tags,
            &vocab
        ));
        assert!(!args_available(
            spec,
            ActionPlacement::TimelineContext,
            &layer_tags,
            &vocab
        ));
        // タグなし（ツールバー等の常設表示）ではフィルタしない。
        assert!(args_available(
            spec,
            ActionPlacement::TimelineToolbar,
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
        let registry = ActionRegistry::from_plugin_actions(parsed.actions, Vec::new(), Vec::new());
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
    fn placement_entries_override_keeps_when_and_group() {
        let existing = vec![
            PlacementRule::parse_full("timeline_context", Some("#clip"), None, None).unwrap(),
            PlacementRule::parse_full("menu", None, Some("window"), Some("panels")).unwrap(),
            PlacementRule::parse("timeline_toolbar", None).unwrap(),
        ];
        // timeline_toolbar のチェックを外し、assets_context を新規追加。
        let items = placement_entries_override(
            &existing,
            &["timeline_context", "menu:window", "assets_context"],
        )
        .unwrap();
        let rules = parse_override_rules(&items).unwrap();
        assert_eq!(rules.len(), 3);
        assert!(rules[0].matches(&HashSet::from(["clip".to_string()])));
        assert!(!rules[0].matches(&HashSet::new()));
        assert_eq!(rules[1].menu.as_deref(), Some("window"));
        assert_eq!(rules[1].group.as_deref(), Some("panels"));
        assert_eq!(rules[2].placement, ActionPlacement::AssetsContext);
        assert!(rules[2].when.is_none());
    }
}
