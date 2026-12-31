//! 変更セット・メタ情報・ネットワーク同期まわりです。

use rkyv::{CheckBytes, bytecheck};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::plugin::property::PropertyKey;
use crate::project::TimelineTick;
use crate::project::change::{ChangeSet, RemovedClipInfo};
use crate::project::clip::Clip;
use crate::project::clip::ClipBindingValue;
use crate::project::ids::{ClipId, IdGenerator, LayerFolderId, LayerId};
use crate::project::kind_table::new_shared_kind_table;
use crate::project::layer::{Layer, LayerMeta};
use crate::project::layer_outline::{LayerOutline, Meta, OutlineNode};
use crate::project::size::Resolution;
use crate::util::result::EsotereelResult;

use super::Timeline;

impl Timeline {
    pub fn touch_upsert(&mut self, id: ClipId) {
        self.changes.mark_clip_upserted(id);
    }

    /// クリップ全体（シェーダスタック等、プロパティキーで表せない変更を含む）を
    /// 変更済みとしてマークします。同期時はクリップ全体が再送されます。
    pub fn touch_clip_upserted(&mut self, clip_id: ClipId) {
        self.touch_upsert(clip_id);
    }

    pub fn touch_property_changed(
        &mut self,
        clip_id: ClipId,
        key: PropertyKey,
        value: ClipBindingValue,
    ) {
        self.changes.mark_clip_property_changed(clip_id, key, value);
    }

    pub(crate) fn touch_removed(&mut self, clip: &Clip, layer_id: LayerId) {
        self.changes.mark_clip_removed(
            clip.id,
            RemovedClipInfo {
                layer_id,
                position: clip.position,
                duration: clip.duration,
            },
        );
    }

    pub fn drain_changes(&mut self) -> ChangeSet {
        std::mem::take(&mut self.changes)
    }

    // Independent化(deep clone)

    pub fn deep_clone(&mut self, ids: &mut IdGenerator, new_id: u64) -> EsotereelResult<Self> {
        // アンロード済みチャンクの実体を取りこぼさないよう、先に全部
        // 読み込んでから複製します。
        self.ensure_all_chunks_loaded()?;
        let mut cloned = self.clone();
        cloned.id = new_id;
        ids.observe_timeline(new_id);
        for &lid in cloned.layers.keys() {
            ids.observe_layer(lid);
        }
        for &cid in cloned.locator.keys() {
            ids.observe_clip(cid);
        }
        Ok(cloned)
    }

    pub fn layers_meta(&self) -> Vec<LayerMeta> {
        self.layers.values().map(LayerMeta::from).collect()
    }

    // クライアント側: ネットワーク経由の構築/マージ

    /// ProjectState受信時、構造だけからTimelineの骨格を作る(Clip無し)。
    pub fn from_meta(meta: &TimelineMeta) -> Self {
        let layers = meta
            .layers
            .iter()
            .map(|lm| {
                (
                    lm.id,
                    Layer {
                        id: lm.id,
                        name: lm.name.clone(),
                        enabled: lm.enabled,
                        clips: std::collections::BTreeMap::new(),
                    },
                )
            })
            .collect();

        Self {
            id: meta.id,
            tps: meta.fps,
            resolution: meta.resolution,
            chunk_ticks: super::valid_chunk_ticks(meta.chunk_ticks),
            layers,
            outline: meta.outline.clone(),
            chunks: BTreeMap::new(),
            locator: HashMap::new(),
            kind_table: new_shared_kind_table(),
            chunk_store: None,
            chunk_activity: Mutex::new(HashMap::new()),
            changes: ChangeSet::default(),
        }
    }

    /// FetchClipsInRangeの結果をマージ。サーバーが確定させたClipをそのまま挿入するので
    /// IdGeneratorは触らない(new_clip_inとは別経路)。
    pub fn merge_fetched_clips(&mut self, entries: Vec<(LayerId, Clip)>) {
        for (layer_id, clip) in entries {
            // 登録先チャンクがアンロード中なら先に読み込む。失敗したら
            // このエントリは取り込まず、ログに残す。
            if let Err(e) = self.ensure_chunk_ready_for_insert(self.chunk_of(clip.position)) {
                log::error!("failed to load chunk for fetched clip {}: {e:#}", clip.id);
                continue;
            }
            // 既に保持しているクリップなら、旧所属側の参照と実体を先に外す
            // （チャンクをまたぐ移動で実体が二重にならないように）。
            if let Some(old) = self.get_placement(clip.id) {
                if let Some(old_layer) = self.layers.get_mut(&old.layer_id) {
                    old_layer.remove_clip(clip.id);
                }
                self.take_body(clip.id);
            }
            if let Some(layer) = self.layers.get_mut(&layer_id) {
                layer.clips.insert(clip.position, clip.id);
            }
            self.insert_body(layer_id, clip);
        }
    }

    /// ClipUpdates(差分同期)用: サーバー確定済みClipをupsertする。
    pub fn upsert_clip_from_network(&mut self, layer_id: LayerId, clip: Clip) {
        // 登録先チャンクがアンロード中なら先に読み込む。失敗したら
        // 取り込まず、ログに残す。
        if let Err(e) = self.ensure_chunk_ready_for_insert(self.chunk_of(clip.position)) {
            log::error!("failed to load chunk for upserted clip {}: {e:#}", clip.id);
            return;
        }
        // レイヤー跨ぎ移動に対応するため、旧所属レイヤーからこのClipIdの参照を消去する
        if let Some(old) = self.get_placement(clip.id) {
            if let Some(old_layer) = self.layers.get_mut(&old.layer_id) {
                old_layer.clips.retain(|_, &mut cid| cid != clip.id);
            }
            self.take_body(clip.id);
        }

        //  移動先のレイヤーへ配置する
        if let Some(layer) = self.layers.get_mut(&layer_id) {
            layer.clips.insert(clip.position, clip.id);
        }

        // Clip実体を更新・保持する
        self.insert_body(layer_id, clip);
    }

    pub fn apply_outline_folder_meta(&mut self, id: LayerFolderId, meta: Meta) {
        self.outline
            .upsert_folder_meta(id, meta.name, meta.opacity, meta.blend_mode);
    }

    pub fn apply_outline_children(
        &mut self,
        parent: Option<LayerFolderId>,
        children: Vec<OutlineNode>,
    ) {
        self.outline.set_children(parent, children);
    }

    pub fn remove_outline_folder_local(&mut self, id: LayerFolderId) {
        self.outline.remove_folder_entry_only(id);
    }

    pub fn sec_to_tick_round(&self, sec: f64) -> TimelineTick {
        (sec * self.tps).round() as TimelineTick
    }

    pub fn tick_to_sec(&self, tick: TimelineTick) -> f64 {
        tick as f64 / self.tps
    }
}

/// ProjectAll用の軽量版。Clip本体を含まない。
#[derive(
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
)]
#[archive_attr(derive(CheckBytes))]
pub struct TimelineMeta {
    pub id: u64,
    pub fps: f64,
    /// タイムラインの解像度（幅・高さ、ピクセル）。
    pub resolution: Resolution,
    /// チャンク幅（tick）。ミラーも同じ幅で分割する。
    pub chunk_ticks: i64,
    pub layers: Vec<LayerMeta>,
    pub outline: LayerOutline,
}

impl From<&Timeline> for TimelineMeta {
    fn from(tl: &Timeline) -> Self {
        Self {
            id: tl.id,
            fps: tl.tps,
            resolution: tl.resolution,
            chunk_ticks: tl.chunk_ticks(),
            layers: tl.layers_meta(),
            outline: tl.outline.clone(),
        }
    }
}

