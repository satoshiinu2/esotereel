//! アクション診断です。開いたときだけ計算し、実行時の警告は
//! 増やしません。

use esotereel_lib::util::result::EsotereelError;
use std::collections::HashSet;

use std::collections::HashMap;

use esotereel_lib::{plugin::action::PERMANENT_ROOTS, util::result::LockExt};

use crate::{error::TypedResult, state::ClientState};

use super::{
    args_available,
    info::ActionDiagnostic,
    overrides::{effective_placements, placement_entry},
    placement_tag_set,
};

impl ClientState {
    /// 診断表示用に、各アクションが現在の文脈でどこに出て、なぜ
    /// 出ていないかを計算します。開いたときだけ呼ぶ想定で、実行時の
    /// 警告は増やしません。`tags` は文脈タグ（右クリック対象相当）です。
    pub fn actions_diagnostics(
        &self,
        tags: &[String],
    ) -> Result<Vec<ActionDiagnostic>, EsotereelError> {
        let tags = placement_tag_set(tags);
        let store = self.actions_arc();
        let store = store.read_or_err().typed()?;
        let (overrides, override_errors) = self.action_overrides(&store.registry).typed()?;
        // 出す側が申告した語彙（診断ビュー内でのみ未知判定に使います）。
        let vocab = self.vocab.read_or_err().typed()?;
        // 保存 layout の有無（weight が影になる判定用）
        let mut layout_known: HashMap<String, bool> = HashMap::new();
        let mut diagnostics = Vec::new();
        for spec in store.registry.actions() {
            let over = overrides.get(&spec.id);
            let rules = effective_placements(spec, &overrides);
            let mut reasons = Vec::new();
            let mut visible_in = Vec::new();
            if rules.is_empty() {
                if over.is_some_and(|over| over.placements.is_some()) {
                    reasons.push(
                        "placements is empty because of a user override (hidden everywhere)"
                            .to_string(),
                    );
                } else {
                    reasons.push(
                        "placements is empty in the definition (keybinding only)".to_string(),
                    );
                }
            }
            let empty_tags = HashSet::new();
            for rule in rules {
                let entry = placement_entry(rule);
                // 存在しないコンテナは fail-disabled。理由を出す
                if !store.registry.has_container(&rule.container) {
                    reasons.push(format!(
                        "hidden in {entry}: container `{}` does not exist",
                        rule.container
                    ));
                    continue;
                }
                // 保存 layout があると weight は順序に効かない
                if rule.weight != 0 {
                    let has_layout = match layout_known.get(&rule.container) {
                        Some(known) => *known,
                        None => {
                            let known = self
                                .layout_entries(&rule.container)
                                .map(|entries| entries.is_some())
                                .unwrap_or(false);
                            layout_known.insert(rule.container.clone(), known);
                            known
                        }
                    };
                    if has_layout {
                        reasons.push(format!(
                            "weight {} in {entry} is shadowed by the saved layout",
                            rule.weight
                        ));
                    }
                }
                // 常設配置（ツールバー／ナビバー）は文脈タグなしで列挙されるため、
                // when は空タグで、args フィルタは適用なしで判定します。
                let root = rule.container.split('/').next().unwrap_or_default();
                let permanent = PERMANENT_ROOTS.contains(&root);
                let rule_tags = if permanent { &empty_tags } else { &tags };
                if !rule.matches(rule_tags) {
                    if let Some(when) = &rule.when {
                        reasons.push(format!(
                            "hidden in {entry}: when `{}` is false for the current context",
                            when.source()
                        ));
                        for tag in when.tags() {
                            if !vocab.has_tag(&tag) {
                                reasons.push(format!(
                                    "when in {entry} uses tag `#{tag}`, which no supplier declares"
                                ));
                            }
                        }
                    }
                    continue;
                }
                if !permanent && !args_available(spec, &rule.container, &tags, &vocab) {
                    reasons.push(format!(
                        "hidden in {entry}: declared args [{}] cannot be supplied here",
                        spec.args.join(", ")
                    ));
                    for arg in &spec.args {
                        if vocab.resolve_arg(arg).is_none() {
                            reasons.push(format!(
                                "declared arg `{arg}` is not declared by any supplier"
                            ));
                        }
                    }
                    continue;
                }
                if !visible_in.contains(&entry) {
                    visible_in.push(entry);
                }
            }
            // 定義側にあった配置が上書きで消えたもの。
            if over.is_some_and(|over| over.placements.is_some()) {
                for rule in &spec.placements {
                    let entry = placement_entry(rule);
                    if !rules.iter().any(|r| placement_entry(r) == entry) {
                        reasons.push(format!("removed from {entry} by a user override"));
                    }
                }
            }
            for error in &override_errors {
                if let EsotereelError::ActionOverrideInvalid {
                    action_id: Some(action_id),
                    ..
                } = error
                {
                    if *action_id == spec.id {
                        reasons.push(format!("invalid override ignored: {error}"));
                    }
                }
            }
            diagnostics.push(ActionDiagnostic {
                id: spec.id.full().to_string(),
                label: over
                    .and_then(|over| over.label.clone())
                    .unwrap_or_else(|| spec.label.clone()),
                visible_in,
                reasons,
            });
        }
        // 無効化されたもの（entry 欠落・未知コンテナ・衝突・親不在等）も行として出す。
        // 元の id / label を保持し、どのアクションか特定できるようにします。
        for error in &store.registry.errors {
            diagnostics.push(ActionDiagnostic {
                id: error.id.clone(),
                label: if error.label.is_empty() {
                    "(disabled)".to_string()
                } else {
                    error.label.clone()
                },
                visible_in: Vec::new(),
                reasons: vec![error.message.clone()],
            });
        }
        // 対象アクションが無い上書き（未知 ID・不正 ID）も行として出す。
        for error in &override_errors {
            if let EsotereelError::ActionOverrideInvalid {
                action_id,
                action_id_text,
                ..
            } = error
            {
                let known = action_id
                    .as_ref()
                    .is_some_and(|id| store.registry.get(id).is_some());
                if !known {
                    diagnostics.push(ActionDiagnostic {
                        id: action_id_text.clone(),
                        label: "(unknown action)".to_string(),
                        visible_in: Vec::new(),
                        reasons: vec![format!("override ignored: {error}")],
                    });
                }
            }
        }
        Ok(diagnostics)
    }
}
