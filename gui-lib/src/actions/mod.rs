//! アクション型付き API。レイアウト解決・キー割り当て解決・実行はここ、C ABI は C 構造体への詰め替えのみ
//! 実行はクライアントのみ、スクリプトのリクエストをサーバーへ送信
//! 分割: [`info`]（GUI へ返す型）、[`overrides`]（上書き解決・編集）、[`executor`]（実行器）、
//! [`diagnostics`]（診断）。一覧取得はここ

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

    /// 指定 placement のレイアウト順にアクション定義返却
    /// レイアウトは設定（プロジェクト層がユーザー層を上書き）、未設定なら登録順
    /// 未知 id／placement を宣言しなくなった action は警告して読み飛ばし（ツールバー全体を落とさないため）
    /// `tags`: メニュー対象タグ名（`clip` / `layer` / `folder` / `asset` / `empty`）。
    /// `when` 偽は返却なし、並び順とは直交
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
#[path = "../../tests/unit/actions/mod_tests.rs"]
mod tests;
