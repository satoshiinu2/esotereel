use anyhow::Context;

use crate::{
    plugin::{
        NamespacedID,
        clip::{
            asset_candidate::{AssetCandidateExpr, AssetCandidateRule},
        },
    },
    project::clip::ClipKind,
};

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipKindRaw {
    id: String,
    render_script: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    components: Vec<String>,
    /// 素材から追加されるときのデフォルト判別ルール。任意宣言で、
    /// 無い kind も明示指定・ユーザー選択では使えます。
    #[serde(default)]
    asset_candidate: Vec<AssetCandidateRuleRaw>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetCandidateRuleRaw {
    #[serde(default)]
    when: Vec<String>,
    #[serde(default)]
    weight: i64,
}

#[derive(Debug, serde::Deserialize, Default)]
struct ClipKindFile {
    #[serde(default)]
    kinds: Vec<ClipKindRaw>,
}

/// ClipKind の実体を TOML テキストからパースする。
///
/// この関数は `[[kinds]]` セクションのみを扱う。コンポーネント定義は
/// `components/` ディレクトリ下の別 TOML ファイルから `parse_component_definitions`
/// で個別に読み込む。クリップ側のプロパティ宣言（`[[properties]]`）は廃止され、
/// プロパティは各コンポーネントが自身のスキーマとして提供する。
impl ClipKind {
    /// 宣言順を保った列で返します（判別の同点時に登録順で決めるため）。
    pub fn parse_toml(
        text: &str,
        plugin_id: &str,
    ) -> anyhow::Result<Vec<(NamespacedID, ClipKind)>> {
        let parsed: ClipKindFile = toml::from_str(text).map_err(|e| {
            anyhow::anyhow!("failed to parse clip kinds TOML in {}: {}", plugin_id, e)
        })?;

        Self::parse_kinds(parsed.kinds, plugin_id)
    }

    fn parse_kinds(
        raw_kinds: Vec<ClipKindRaw>,
        plugin_id: &str,
    ) -> anyhow::Result<Vec<(NamespacedID, ClipKind)>> {
        let mut kinds: Vec<(NamespacedID, ClipKind)> = Vec::new();
        for raw in raw_kinds {
            let id = NamespacedID::new(plugin_id, &raw.id)?;
            let mut components = Vec::new();
            for component in &raw.components {
                components.push(crate::plugin::NamespacedID::resolve(component, plugin_id).with_context(|| {
                    format!(
                        "invalid component id `{component}` in clip kind `{}`",
                        id.full()
                    )
                })?);
            }
            let mut asset_candidate = Vec::new();
            for rule in &raw.asset_candidate {
                let mut when = Vec::new();
                for source in &rule.when {
                    when.push(AssetCandidateExpr::parse(source).with_context(|| {
                        format!("invalid asset_candidate expression in clip kind `{}`", id.full())
                    })?);
                }
                asset_candidate.push(AssetCandidateRule {
                    when,
                    weight: rule.weight,
                });
            }
            let kind = ClipKind {
                render_script: raw.render_script,
                tags: raw.tags.into_iter().collect(),
                asset_candidate,
                components,
            };
            if kinds.iter().any(|(existing, _)| existing == &id) {
                anyhow::bail!("duplicate clip kind id `{}`", id);
            }
            kinds.push((id, kind));
        }
        Ok(kinds)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/clip/parse_tests.rs"]
mod tests;
