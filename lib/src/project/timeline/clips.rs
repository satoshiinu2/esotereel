//! クリップの配置・実体操作と範囲クエリです。

use std::collections::HashMap;
use std::ops::Range;

use crate::plugin::{NamespacedID, property::PropertyKey};
use crate::project::TimelineTick;
use crate::project::chunk::{ChunkId, ChunkPlacement, chunk_of};
use crate::project::clip::Clip;
use crate::project::clip::ClipBindingValue;
use crate::project::ids::{ClipId, IdGenerator, LayerId};
use crate::project::kind_table::{KindId, KindTable, SharedKindTable};
use crate::project::layer::Layer;
use crate::util::result::{EsotereelError, EsotereelResult, MutexExt};

use super::{ClipPlacement, Timeline};

impl Timeline {
    // Clip: 配置とロケータ

    /// クリップの配置を返します。実体がアンロードされていても引けます。
    pub fn get_placement(&self, clip_id: ClipId) -> Option<ClipPlacement> {
        let chunk = self.chunks.get(self.locator.get(&clip_id)?)?;
        let (position, placement) = chunk.placement_of(clip_id)?;
        Some(ClipPlacement {
            layer_id: placement.layer_id,
            position,
            duration: placement.duration,
            kind: placement.kind,
        })
    }

    /// クリップの所属レイヤーを返します。実体がアンロードされていても引けます。
    pub fn layer_of_clip(&self, clip_id: ClipId) -> Option<LayerId> {
        self.get_placement(clip_id).map(|p| p.layer_id)
    }

    /// kind の intern テーブルのスナップショットを返します。
    /// 配置が持つ連番の解決に使います。
    pub fn kind_table(&self) -> KindTable {
        self.kind_table_snapshot()
    }

    pub(super) fn kind_table_snapshot(&self) -> KindTable {
        self.kind_table
            .lock_or_err()
            .expect("kind table lock poisoned")
            .clone()
    }

    /// プロジェクト共有の intern テーブルへのハンドルを返します。
    pub fn shared_kind_table(&self) -> SharedKindTable {
        self.kind_table.clone()
    }

    /// intern テーブルを差し替えます（プロジェクト共有化・ミラー同期用）。
    ///
    /// 既存の配置が持つ連番は、差し替え先の表でも同じ kind を指す
    /// 前提で呼びます（ロード時の統合や、権威側からの全表配信）。
    pub fn set_shared_kind_table(&mut self, table: SharedKindTable) {
        self.kind_table = table;
    }

    /// 配置が持つ kind 連番を、対応表に従って振り直します（ロード時の
    /// タイムライン単位テーブル→プロジェクト単位テーブル統合用）。
    pub(crate) fn remap_kind_ids(&mut self, map: &HashMap<KindId, KindId>) {
        for chunk in self.chunks.values_mut() {
            chunk.remap_kinds(map);
        }
    }

    /// 全クリップの配置を反復します（チャンク順・開始位置順）。
    pub fn iter_placements(&self) -> impl Iterator<Item = (ClipId, ClipPlacement)> + '_ {
        self.chunks.values().flat_map(|chunk| {
            chunk.placements().map(|(position, placement)| {
                (
                    placement.clip_id,
                    ClipPlacement {
                        layer_id: placement.layer_id,
                        position,
                        duration: placement.duration,
                        kind: placement.kind,
                    },
                )
            })
        })
    }

    /// 実体と配置をチャンクへ登録します。レイヤーの順序索引は触りません。
    pub(super) fn insert_body(&mut self, layer_id: LayerId, clip: Clip) {
        let kind = self
            .kind_table
            .lock_or_err()
            .expect("kind table lock poisoned")
            .intern(&clip.kind_id);
        let placement = ChunkPlacement {
            clip_id: clip.id,
            layer_id,
            duration: clip.duration,
            kind,
        };
        let chunk_id = chunk_of(clip.position);
        self.chunks
            .entry(chunk_id)
            .or_default()
            .insert(placement, clip);
        self.locator.insert(placement.clip_id, chunk_id);
        self.touch_chunk(chunk_id);
    }

    /// 配置と実体を取り除きます。レイヤーの順序索引は触りません。
    ///
    /// 戻り値は（実体、開始位置、配置）。アンロード中で実体が無い場合は
    /// 実体が `None` です。
    pub(super) fn take_body(
        &mut self,
        clip_id: ClipId,
    ) -> Option<(Option<Clip>, i64, ChunkPlacement)> {
        let chunk_id = self.locator.remove(&clip_id)?;
        let (removed, empty) = {
            let chunk = self.chunks.get_mut(&chunk_id)?;
            let removed = chunk.remove(clip_id)?;
            let empty = chunk.clip_count() == 0;
            (removed, empty)
        };
        if empty {
            self.chunks.remove(&chunk_id);
        }
        let (position, placement, clip) = removed;
        Some((clip, position, placement))
    }

    // Clip: 作成・削除・配置

    pub fn new_clip_in(
        &mut self,
        layer_id: LayerId,
        ids: &mut IdGenerator,
        position: TimelineTick,
        duration: TimelineTick,
        kind_id: NamespacedID,
        properties: HashMap<PropertyKey, ClipBindingValue>,
    ) -> EsotereelResult<ClipId> {
        // 重複チェック(既存 try_insert 相当)
        {
            let layer = self
                .layers
                .get(&layer_id)
                .ok_or(EsotereelError::LayerNotFound(layer_id))?;
            let new_end = position + duration;
            for (&pos, &cid) in &layer.clips {
                let Some(existing) = self.get_placement(cid) else {
                    continue;
                };
                let existing_end = pos + existing.duration;
                if position < existing_end && new_end > pos {
                    anyhow::bail!(EsotereelError::ClipOverlap);
                }
            }
        }

        // 登録先チャンクがアンロード中なら、先に読み込んでから登録する
        // （実体の一部だけが載った状態で Loaded にしないため）。
        self.ensure_chunk_ready_for_insert(chunk_of(position))?;

        let clip_id = ids.next_clip_id();
        let clip = Clip::new(clip_id, position, duration, kind_id, properties);

        let layer = self
            .layers
            .get_mut(&layer_id)
            .ok_or(EsotereelError::LayerNotFound(layer_id))?;
        layer.clips.insert(position, clip_id);
        self.insert_body(layer_id, clip);

        self.touch_upsert(clip_id);

        Ok(clip_id)
    }

    pub fn remove_clip_by_id(&mut self, clip_id: ClipId) -> Option<(Clip, LayerId)> {
        let layer_id = self.layer_of_clip(clip_id)?;
        let clip = self.remove_clip_by_id_in(layer_id, clip_id)?;
        Some((clip, layer_id))
    }

    pub fn remove_clip_by_id_in(&mut self, layer_id: LayerId, clip_id: ClipId) -> Option<Clip> {
        // 配置が示す所属レイヤーと異なる場合は、そのレイヤーには存在しない。
        if self.layer_of_clip(clip_id) != Some(layer_id) {
            return None;
        }
        // 実体を返す経路なので、アンロード中なら先に読み込む。
        if !self.is_clip_loaded(clip_id) {
            if let Err(e) = self.ensure_clip_loaded(clip_id) {
                log::error!("failed to load chunk for clip {clip_id} before removal: {e:#}");
                return None;
            }
        }
        let layer = self.layers.get_mut(&layer_id)?;
        layer.remove_clip(clip_id)?;

        let (clip, _, _) = self.take_body(clip_id)?;
        let clip = clip?; // アンロード中の実体は呼び出し側へ返せない
        self.touch_removed(&clip, layer_id);

        Some(clip)
    }

    /// 既に ID 確定済みの `Clip` をそのままレイヤーに配置します。新規 ID は発行しません。
    ///
    /// Undo/Redo での復元や、位置変更・レイヤー移動を伴う再配置に使用します。
    /// 既に別の場所に存在する同 ID の場合は、まず参照を除去してから配置し直します。
    pub fn place_clip(&mut self, layer_id: LayerId, clip: Clip) -> EsotereelResult<()> {
        if !self.layers.contains_key(&layer_id) {
            return Err(EsotereelError::LayerNotFound(layer_id).into());
        }
        self.ensure_chunk_ready_for_insert(chunk_of(clip.position))?;
        let clip_id = clip.id;
        let position = clip.position;
        if self.locator.contains_key(&clip_id) {
            self.remove_clip_by_id(clip_id);
        }
        let layer = self
            .layers
            .get_mut(&layer_id)
            .ok_or(EsotereelError::LayerNotFound(layer_id))?;
        layer.clips.insert(position, clip_id);
        self.insert_body(layer_id, clip);

        self.touch_upsert(clip_id);

        Ok(())
    }

    pub fn get_clip(&self, id: ClipId) -> Option<&Clip> {
        let chunk_id = *self.locator.get(&id)?;
        let clip = self.chunks.get(&chunk_id)?.clip(id)?;
        self.touch_chunk(chunk_id);
        Some(clip)
    }

    /// Clipとその所属LayerIdを検索
    pub fn get_clip_and_layer(&self, clip_id: ClipId) -> Option<(&Clip, LayerId)> {
        let placement = self.get_placement(clip_id)?;
        let clip = self.get_clip(clip_id)?;
        Some((clip, placement.layer_id))
    }

    pub fn iter_clips(&self) -> impl Iterator<Item = (&ClipId, &Clip)> {
        self.chunks
            .values()
            .flat_map(|chunk| chunk.clips().map(|clip| (&clip.id, clip)))
    }

    /// 指定レイヤーの指定範囲にclipを置けるか(exclude_idsは自分自身などの除外用)。
    pub fn can_place_clip_at(
        &self,
        layer_id: LayerId,
        position: i64,
        duration: i64,
        exclude_ids: &[ClipId],
    ) -> bool {
        if position < 0 {
            return false;
        }
        let Some(layer) = self.layers.get(&layer_id) else {
            return false;
        };
        let new_end = position + duration;

        for (&pos, &cid) in &layer.clips {
            if exclude_ids.contains(&cid) {
                continue;
            }
            let Some(existing) = self.get_placement(cid) else {
                continue;
            };
            let existing_end = pos + existing.duration;
            if position < existing_end && new_end > pos {
                return false;
            }
        }
        true
    }

    /// 指定レイヤーの、その時刻に実際に存在する（`duration` を含めて判定）クリップを取得します。
    ///
    /// `Layer::get_clip_id_at` は開始位置しか見ていないため、範囲判定はここで行います。
    /// 判定は配置で行うため、実体がアンロードされていても範囲は判定できますが、
    /// 返せるのは読み込まれている実体だけです。
    pub fn get_clip_at(&self, layer_id: LayerId, pos: i64) -> Option<&Clip> {
        let layer = self.layers.get(&layer_id)?;
        let clip_id = layer.get_clip_id_at(pos)?;
        let placement = self.get_placement(clip_id)?;
        if pos >= placement.position + placement.duration {
            return None;
        }
        self.get_clip(clip_id)
    }

    pub fn iter_layers(&self) -> impl Iterator<Item = (&LayerId, &Layer)> {
        self.layers.iter()
    }

    pub fn iter_layers_mut(&mut self) -> impl Iterator<Item = (&LayerId, &mut Layer)> {
        self.layers.iter_mut()
    }

    pub fn get_clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        // clip内容の書き換えは配置に影響しない(position/durationを
        // 変える場合は move_clip / set_clip_placement 経由にすること)。
        // アンロード中なら先にチャンクを読み込んでから返す
        // （読み込みに失敗したらログに残して None）。
        let chunk_id = *self.locator.get(&id)?;
        if !self.is_clip_loaded(id) {
            if let Err(e) = self.ensure_chunk_loaded(chunk_id) {
                log::error!("failed to load chunk {chunk_id} for clip {id}: {e:#}");
                return None;
            }
        }
        self.touch_chunk(chunk_id);
        self.chunks.get_mut(&chunk_id)?.clip_mut(id)
    }

    /// クリップの `position` を変更します。
    ///
    /// レイヤーの順序索引・配置・チャンク所有の整合性を保つ唯一の経路です。
    /// 所属レイヤーは配置（ロケータ）から引くため線形スキャンは行いません。
    pub fn move_clip(&mut self, clip_id: ClipId, new_position: i64) -> EsotereelResult<()> {
        let placement = self.get_placement(clip_id).ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InvalidInput(
                "Clip not found in any layer".to_string()
            ))
        })?;
        // アンロード中のクリップは、読み込んでから操作を受け付ける
        // （外部の実体が古い配置のまま残るのを防ぐため）。
        self.ensure_clip_loaded(clip_id)?;
        let layer_id = placement.layer_id;

        let layer = self
            .layers
            .get_mut(&layer_id)
            .ok_or(EsotereelError::LayerNotFound(layer_id))?;
        layer
            .remove_clip(clip_id)
            .ok_or(EsotereelError::LayerNotFound(layer_id))?;
        layer.clips.insert(new_position, clip_id);

        self.move_body(clip_id, layer_id, new_position, placement.duration);

        self.touch_upsert(clip_id);

        Ok(())
    }

    /// 外部の正解値でクリップの配置（`position` / `duration`）を上書きします。
    ///
    /// サーバーからの拒否通知など、ローカルの実体を正しい配置へ寄せるための
    /// 経路です。順序索引・配置・チャンク所有をまとめて更新します。
    /// 対象が無ければ `false` を返します。
    pub fn set_clip_placement(
        &mut self,
        clip_id: ClipId,
        layer_id: LayerId,
        position: i64,
        duration: i64,
    ) -> bool {
        let Some(current) = self.get_placement(clip_id) else {
            return false;
        };
        // 移動先レイヤーがミラーに無ければ配置を寄せられない。
        // 中途半端に位置だけ変えず、再同期の失敗として呼び出し側へ返す。
        if !self.layers.contains_key(&layer_id) {
            return false;
        }
        if !self.is_clip_loaded(clip_id) {
            if let Err(e) = self.ensure_clip_loaded(clip_id) {
                log::error!("failed to load chunk for clip {clip_id}: {e:#}");
                return false;
            }
        }
        if current.layer_id != layer_id || current.position != position {
            if let Some(layer) = self.layers.get_mut(&current.layer_id) {
                layer.remove_clip(clip_id);
            }
            if let Some(layer) = self.layers.get_mut(&layer_id) {
                layer.clips.insert(position, clip_id);
            }
        }
        self.move_body(clip_id, layer_id, position, duration);
        true
    }

    /// 実体と配置を新しい位置・durationへ移します。
    ///
    /// チャンクをまたぐ場合は実体ごと所属チャンクを移し替えます。
    /// アンロード中のクリップは配置だけを移します。
    pub(super) fn move_body(
        &mut self,
        clip_id: ClipId,
        layer_id: LayerId,
        new_position: i64,
        new_duration: i64,
    ) {
        let Some(current) = self.get_placement(clip_id) else {
            return;
        };
        let new_placement = ChunkPlacement {
            clip_id,
            layer_id,
            duration: new_duration,
            kind: current.kind,
        };
        let old_chunk_id = chunk_of(current.position);
        let new_chunk_id = chunk_of(new_position);

        if old_chunk_id == new_chunk_id {
            if let Some(chunk) = self.chunks.get_mut(&old_chunk_id) {
                chunk.replace_placement(clip_id, new_position, new_placement);
                if let Some(clip) = chunk.clip_mut(clip_id) {
                    clip.set_position(new_position);
                    clip.duration = new_duration;
                }
            }
            return;
        }

        // チャンクをまたぐ場合は実体ごと移し替える。アンロード中は配置だけが移る
        // （実体は外部にあり、次回読み込み時に配置と突き合わせて検証される）。
        let taken = self
            .chunks
            .get_mut(&old_chunk_id)
            .and_then(|chunk| chunk.remove(clip_id));
        if self
            .chunks
            .get(&old_chunk_id)
            .is_some_and(|chunk| chunk.clip_count() == 0)
        {
            self.chunks.remove(&old_chunk_id);
        }
        let Some((_, _, clip)) = taken else {
            return;
        };
        match clip {
            Some(mut clip) => {
                clip.set_position(new_position);
                clip.duration = new_duration;
                self.chunks
                    .entry(new_chunk_id)
                    .or_default()
                    .insert(new_placement, clip);
            }
            None => {
                self.chunks
                    .entry(new_chunk_id)
                    .or_default()
                    .insert_placement(new_placement, new_position);
            }
        }
        self.locator.insert(clip_id, new_chunk_id);
    }

    /// 指定範囲に重なるクリップを検索します。
    ///
    /// 候補はチャンク単位で列挙し、開始が範囲より前のチャンクにある長い
    /// クリップも拾うため、各チャンクの `max_end` を見て遡ります。
    /// 実体がアンロードされているクリップは返りません（配置だけなら
    /// `query_placements` を使います）。
    pub fn query_range(&self, range: Range<i64>) -> Vec<(&Layer, &Clip)> {
        let mut out = Vec::new();
        for chunk_id in self.candidate_chunk_ids(&range) {
            let Some(chunk) = self.chunks.get(&chunk_id) else {
                continue;
            };
            if !chunk.is_loaded() {
                continue;
            }
            let before = out.len();
            for (position, placement) in chunk.placements() {
                if position >= range.end || placement.end(position) <= range.start {
                    continue;
                }
                let (Some(layer), Some(clip)) = (
                    self.layers.get(&placement.layer_id),
                    chunk.clip(placement.clip_id),
                ) else {
                    continue;
                };
                out.push((layer, clip));
            }
            if out.len() > before {
                self.touch_chunk(chunk_id);
            }
        }
        out
    }

    /// 指定範囲に重なるクリップの配置を検索します。
    ///
    /// 実体がアンロードされているクリップも含まれます。
    pub fn query_placements(&self, range: Range<i64>) -> Vec<(ClipId, ClipPlacement)> {
        let mut out = Vec::new();
        for chunk_id in self.candidate_chunk_ids(&range) {
            let Some(chunk) = self.chunks.get(&chunk_id) else {
                continue;
            };
            for (position, placement) in chunk.placements() {
                if position >= range.end || placement.end(position) <= range.start {
                    continue;
                }
                out.push((
                    placement.clip_id,
                    ClipPlacement {
                        layer_id: placement.layer_id,
                        position,
                        duration: placement.duration,
                        kind: placement.kind,
                    },
                ));
            }
        }
        out
    }

    /// 範囲に触れる可能性のあるチャンクの列を返します。
    ///
    /// 開始が範囲より前のチャンクにある長いクリップを取りこぼさないよう、
    /// `max_end` が範囲開始を超えるチャンクまで遡ります。
    pub(super) fn candidate_chunk_ids(&self, range: &Range<i64>) -> Vec<ChunkId> {
        let end_c = chunk_of(range.end.saturating_sub(1).max(range.start));
        let mut start_c = chunk_of(range.start);
        while let Some((&prev, chunk)) = self.chunks.range(..start_c).next_back() {
            if chunk.max_end() > range.start {
                start_c = prev;
            } else {
                break;
            }
        }
        self.chunks
            .range(start_c..=end_c)
            .map(|(&id, _)| id)
            .collect()
    }
}
