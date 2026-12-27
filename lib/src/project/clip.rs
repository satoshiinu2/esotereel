use crate::util::result::EsotereelError;
use rkyv::{bytecheck, Archive, CheckBytes};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{
    plugin::{
        clip::asset_candidate::AssetCandidateRule,
        property::{value::FieldValue, PropertyKey, PropertyPath, PropertySchema},
        NamespacedID,
    },
    project::{
        ids::{ClipId, TimelineId},
        TimelineTick,
    },
};

/// compute シェーダ1件分のスタックエントリ。`shader_id` で定義参照、
/// `properties` はシェーダ宣言のローカルキー→値（欠落は定義の `default`）。
/// lib 所有の汎用データで特定プラグインのプロパティ ID に依存しない
#[derive(
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
    PartialEq,
)]
#[archive_attr(derive(CheckBytes))]
pub struct ShaderStackEntry {
    pub shader_id: NamespacedID,
    pub properties: HashMap<String, FieldValue>,
}

/// クリップ実体。`position` / `duration` で配置、`kind_id` で種別参照、
/// プロパティ値は `properties` に `ClipBindingValue` で保持
///
/// `shader_stack` は描画時に先頭から順に頂点へ適用。実体はチャンク所有、
/// `Layer.clips` は位置 → `ClipId` の参照のみ
#[derive(
    Archive, rkyv::Deserialize, rkyv::Serialize, serde::Serialize, serde::Deserialize, Debug, Clone,
)]
#[archive_attr(derive(CheckBytes))]
pub struct Clip {
    pub id: ClipId,
    pub position: TimelineTick,
    pub duration: TimelineTick,

    pub kind_id: NamespacedID,
    // TOOD: to struct ClipProperties;
    pub properties: HashMap<PropertyKey, ClipBindingValue>,

    /// 適用する compute シェーダのスタック。空なら変形なし（従来どおり描画）。
    /// 旧形式の保存データには存在しないため、serde では空リストを既定とします。
    #[serde(default)]
    pub shader_stack: Vec<ShaderStackEntry>,
}

impl Clip {
    /// 新しい `Clip` を作成します。
    pub fn new(
        id: ClipId,
        position: TimelineTick,
        duration: TimelineTick,
        kind_id: NamespacedID,
        properties: HashMap<PropertyKey, ClipBindingValue>,
    ) -> Self {
        Self {
            id,
            position,
            duration,
            kind_id,
            properties,
            shader_stack: Vec::new(),
        }
    }

    /// シェーダスタック（適用順）への参照を返します。
    pub fn shader_stack(&self) -> &[ShaderStackEntry] {
        &self.shader_stack
    }

    /// シェーダスタックを丸ごと差し替えます。
    pub fn set_shader_stack(&mut self, stack: Vec<ShaderStackEntry>) {
        self.shader_stack = stack;
    }

    /// 配置開始位置（タイムラインティック）を返します。
    pub fn position(&self) -> i64 {
        self.position
    }

    /// 指定フレームにおけるクリップ内時刻（秒）です。開始前は 0 です。
    pub fn seconds_at(&self, current_frame: i64, tps: f64) -> f64 {
        let relative_frame = current_frame - self.position;
        if relative_frame < 0 {
            return 0.0;
        }
        relative_frame as f64 / tps
    }

    /// 開始位置変更。整合性のため通常は `Timeline::move_clip` 経由
    pub fn set_position(&mut self, new_pos: i64) {
        self.position = new_pos;
    }

    /// 指定キーのプロパティ値を返します。存在しなければ `None`。
    pub fn get_property_value(&self, key: &PropertyKey) -> Option<&ClipBindingValue> {
        self.properties.get(key)
    }

    /// パスを辿って値取得。辿れなければ `None`
    pub fn get_property_path(&self, path: &PropertyPath) -> Option<&FieldValue> {
        path.get_from(&self.properties)
    }

    /// パスを辿って値設定（グループはメンバー単位更新）。不正パスはエラー
    pub fn set_property_path(
        &mut self,
        path: &PropertyPath,
        value: ClipBindingValue,
    ) -> anyhow::Result<()> {
        path.set_in(&mut self.properties, value)
    }

    /// 指定キーのプロパティ値を設定（上書き）します。
    pub fn set_property_value(
        &mut self,
        key: PropertyKey,
        value: ClipBindingValue,
    ) -> anyhow::Result<()> {
        self.properties.insert(key, value);
        Ok(())
    }
}

/// クリップ種別定義。プラグインが `clips/` TOML で宣言し
/// `ClipKindRegistry` へ登録。`components` が初期構成を担保し、
/// コンポーネントは複数種別から再利用可
#[derive(Debug, Clone)]
pub struct ClipKind {
    pub render_script: String,
    pub tags: HashSet<String>,
    /// 素材から追加されるときのデフォルト判別ルール
    /// （`[[kinds.asset_candidate]]`）。空なら自動判別では選ばれませんが、
    /// 明示指定やユーザー選択では使える kind です。
    pub asset_candidate: Vec<AssetCandidateRule>,
    /// このクリップ種別を構成するコンポーネント（宣言順 = 実行順）。
    pub components: Vec<NamespacedID>,
}

/// プロパティ値。現在は `Static(FieldValue)` のみ
/// （キーフレーム追加予定）
#[derive(
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
    PartialEq,
)]
#[archive_attr(derive(CheckBytes))]
pub enum ClipBindingValue {
    Static(FieldValue),
    // 将来的に Keyframes(Vec<(TimelineTick, FieldValue)>) 等を追加予定
}

impl ClipBindingValue {
    /// `Static` の内部 `FieldValue` への参照を返します。
    ///
    /// 将来キーフレームを追加したら、ここもそれに応じて変更する予定です。
    pub fn in_frame_of(&self) -> Option<&FieldValue> {
        match self {
            ClipBindingValue::Static(v) => Some(v),
        }
    }

    /// スキーマ一覧からデフォルト値のプロパティマップを構築します。
    pub fn default_properties(schema: &[PropertySchema]) -> HashMap<PropertyKey, ClipBindingValue> {
        schema
            .iter()
            .map(|field| {
                (
                    field.key.clone(),
                    ClipBindingValue::Static(field.default.clone()),
                )
            })
            .collect()
    }
}

/// プロパティマップからパスを辿って取得（`Clip` 化前用、
/// 辿り方は `Clip::get_property_path` と同じ）
impl PropertyPath {
    pub fn get_from<'a>(
        &self,
        properties: &'a HashMap<PropertyKey, ClipBindingValue>,
    ) -> Option<&'a FieldValue> {
        let mut value = properties.get(self.root())?.in_frame_of()?;
        for member in self.members() {
            let FieldValue::Map(values) = value else {
                return None;
            };
            value = values.get(member)?;
        }
        Some(value)
    }

    /// プロパティマップへパス設定（`Clip` 化前用）。不正パスはエラー
    pub fn set_in(
        &self,
        properties: &mut HashMap<PropertyKey, ClipBindingValue>,
        value: ClipBindingValue,
    ) -> anyhow::Result<()> {
        if self.members().is_empty() {
            properties.insert(self.root().clone(), value);
            return Ok(());
        }
        let target = properties.get_mut(self.root()).ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "property group `{}` not found",
                self.root()
            )))
        })?;
        let ClipBindingValue::Static(target_value) = target;
        let mut current = target_value;
        for member in self.members() {
            let FieldValue::Map(values) = current else {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "property path `{self}` traverses a non-group"
                )));
            };
            current = values.get_mut(member).ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                    "property path `{self}` not found"
                )))
            })?;
        }
        let ClipBindingValue::Static(value) = value;
        *current = value;
        Ok(())
    }
}

/// タイムライン参照種別。`Mirror` は複数クリップで共有、
/// `Independent` は専用プライベートタイムライン
#[derive(
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
)]
#[archive_attr(derive(CheckBytes))]
pub enum CompositionRef {
    Mirror(TimelineId),
    Independent(TimelineId),
}

impl CompositionRef {
    /// 参照先の `TimelineId` を返します。
    pub fn timeline_id(&self) -> TimelineId {
        match self {
            CompositionRef::Mirror(id) | CompositionRef::Independent(id) => *id,
        }
    }
}

/// スクリプトに渡すパラメータです。現在はプレースホルダーです。
///
/// Rhai 等のスクリプトエンジンと連携する際に型を差し替える想定です。
#[derive(
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
    Default,
)]
#[archive_attr(derive(CheckBytes))]
pub struct ScriptParams(pub BTreeMap<String, String>);

impl PartialEq for Clip {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for Clip {}

impl PartialEq for ArchivedClip {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for ArchivedClip {}

#[cfg(test)]
#[path = "../../tests/unit/project/clip_tests.rs"]
mod tests;
