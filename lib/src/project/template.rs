//! クリップテンプレートのファイル形式です。
//!
//! 複数クリップを `名前.esotemplate`（JSON）として `assets/` ツリーへ
//! 保存し、使うときにタイムラインへ展開コピーします（ネスト参照では
//! ありません）。テンプレート自体は管理下アセットとして登録される
//! ため、パネル表示・改名・移動・削除は通常のアセット操作に乗ります。
//!
//! 素材の持ち方は保存時に選びます。`embedded` は参照アセットの実体を
//! 付属ディレクトリ `名前.esotemplate.assets/` へコピーし、`reference`
//! は `.esoref` と同じく参照先パスを記録します。展開時に未登録の
//! アセットは元の UUID のまま登録し、クリップのプロパティは書き換え
//! ません。参照先が無ければ欠落として登録され、既存の relink 経路に
//! 乗ります。

use crate::util::result::EsotereelError;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::plugin::{NamespacedID, property::PropertyKey};
use crate::project::TimelineTick;
use crate::project::clip::{ClipBindingValue, ShaderStackEntry};
use crate::project::ids::AssetRef;

/// テンプレートファイルの拡張子です。
pub const TEMPLATE_EXTENSION: &str = "esotemplate";

/// 付属素材ディレクトリの接尾辞です（`名前.esotemplate.assets`）。
pub const TEMPLATE_ASSETS_SUFFIX: &str = ".esotemplate.assets";

const TEMPLATE_FORMAT: &str = "esotereel-template";
const TEMPLATE_VERSION: u32 = 1;

pub fn is_template_file_name(file_name: &str) -> bool {
    file_name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case(TEMPLATE_EXTENSION))
}

/// テンプレートファイル名から付属素材ディレクトリ名を作ります。
pub fn template_assets_dir_name(template_file_name: &str) -> String {
    format!("{template_file_name}.assets")
}

pub fn is_template_assets_dir_name(dir_name: &str) -> bool {
    dir_name
        .to_ascii_lowercase()
        .ends_with(TEMPLATE_ASSETS_SUFFIX)
}

/// テンプレート内のクリップ1件です。配置は保存時の選択範囲に対する
/// 相対値（レイヤー相対・時刻相対）です。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TemplateClip {
    /// 選択クリップのうち最も上のレイヤーを 0 とした相対レイヤー。
    pub layer_offset: u32,
    /// 選択クリップのうち最も早い開始位置を 0 とした相対位置。
    pub position: TimelineTick,
    pub duration: TimelineTick,
    pub kind_id: NamespacedID,
    pub properties: HashMap<PropertyKey, ClipBindingValue>,
    #[serde(default)]
    pub shader_stack: Vec<ShaderStackEntry>,
}

/// テンプレートが参照するアセット1件です。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TemplateAsset {
    pub id: AssetRef,
    pub name: String,
    pub mode: TemplateAssetMode,
    /// `reference` の参照先絶対パス。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// `reference` のプロジェクトフォルダからの相対パス。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<String>,
    /// `embedded` の付属ディレクトリ内ファイル名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// BLAKE3 ハッシュの hex。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateAssetMode {
    Reference,
    Embedded,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ClipTemplate {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub clips: Vec<TemplateClip>,
    #[serde(default)]
    pub assets: Vec<TemplateAsset>,
}

impl ClipTemplate {
    pub fn new(name: String, clips: Vec<TemplateClip>, assets: Vec<TemplateAsset>) -> Self {
        Self {
            format: TEMPLATE_FORMAT.to_string(),
            version: TEMPLATE_VERSION,
            name,
            clips,
            assets,
        }
    }

    pub fn write_to(&self, path: &Path) -> anyhow::Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        fs::write(path, text)?;
        Ok(())
    }

    /// 読み込んで検証します。未知の形式・バージョン、壊れた内容は
    /// エラーとして返し、黙って読み替えません。
    pub fn read_from(path: &Path) -> anyhow::Result<Self> {
        let text = fs::read_to_string(path)?;
        let template: Self = serde_json::from_str(&text)
            .map_err(|error| anyhow::anyhow!(EsotereelError::InvalidInput(format!("invalid template file {}: {error}", path.display()))))?;
        template.validate()?;
        Ok(template)
    }

    fn validate(&self) -> anyhow::Result<()> {
        if self.format != TEMPLATE_FORMAT {
            anyhow::bail!(EsotereelError::InvalidInput(format!("unknown template format `{}`", self.format)));
        }
        if self.version != TEMPLATE_VERSION {
            anyhow::bail!(EsotereelError::InvalidInput(format!("unsupported template version {} (this build supports {TEMPLATE_VERSION})",
                self.version)));
        }
        if self.clips.is_empty() {
            anyhow::bail!(EsotereelError::InvalidInput(format!("template `{}` contains no clips", self.name)));
        }
        for clip in &self.clips {
            if clip.duration <= 0 {
                anyhow::bail!(EsotereelError::InvalidInput(format!("template `{}` contains a clip with no duration", self.name)));
            }
            if clip.position < 0 {
                anyhow::bail!(EsotereelError::InvalidInput(format!("template `{}` contains a clip before the origin", self.name)));
            }
        }
        let mut seen: HashSet<AssetRef> = HashSet::new();
        for asset in &self.assets {
            if !seen.insert(asset.id) {
                anyhow::bail!(EsotereelError::InvalidInput(format!("template `{}` lists asset {} twice",
                    self.name,
                    asset.id)));
            }
            match asset.mode {
                TemplateAssetMode::Reference => {
                    if asset.target.is_none() {
                        anyhow::bail!(EsotereelError::InvalidInput(format!("template asset `{}` is a reference without a target",
                            asset.name)));
                    }
                }
                TemplateAssetMode::Embedded => {
                    let Some(file) = &asset.file else {
                        anyhow::bail!(EsotereelError::InvalidInput(format!("template asset `{}` is embedded without a file",
                            asset.name)));
                    };
                    if file.contains('/') || file.contains('\\') || file == "." || file == ".." {
                        anyhow::bail!(EsotereelError::InvalidPath(format!("template asset `{}` has an invalid embedded file name `{file}`",
                            asset.name)));
                    }
                }
            }
        }
        Ok(())
    }

    /// JSON 文字列へ直列化します（ドラッグペイロード用）。
    pub fn to_json(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    /// JSON 文字列から読み込んで検証します（ドラッグペイロード用）。
    pub fn from_json(text: &str) -> anyhow::Result<Self> {
        let template: Self = serde_json::from_str(text)
            .map_err(|error| anyhow::anyhow!(EsotereelError::InvalidInput(format!("invalid template payload: {error}"))))?;
        template.validate()?;
        Ok(template)
    }

    /// アセット参照を対応表で置き換えます。アセット記録側の ID も
    /// 合わせて書き換えます。
    pub fn remap_asset_refs(&mut self, map: &HashMap<AssetRef, AssetRef>) {
        for clip in &mut self.clips {
            for value in clip.properties.values_mut() {
                if let ClipBindingValue::Static(value) = value {
                    value.remap_asset_refs(map);
                }
            }
        }
        for asset in &mut self.assets {
            if let Some(new_id) = map.get(&asset.id) {
                asset.id = *new_id;
            }
        }
    }

    /// クリップのプロパティが参照しているアセットの集合です。
    pub fn referenced_asset_refs(&self) -> HashSet<AssetRef> {
        let mut refs = HashSet::new();
        for clip in &self.clips {
            for value in clip.properties.values() {
                if let Some(value) = value.in_frame_of() {
                    value.collect_asset_refs(&mut refs);
                }
            }
        }
        refs
    }
}

#[cfg(test)]
#[path = "../../tests/unit/project/template_tests.rs"]
mod tests;
