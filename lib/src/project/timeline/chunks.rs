//! チャンク実体の常駐管理（遅延読み込み／アンロード）です。

use std::ops::Range;
use std::time::Instant;

use crate::plugin::NamespacedID;
use crate::project::chunk::{
    Chunk, ChunkBodyLoadHook, ChunkId, ChunkPlacement, ChunkResidencyConfig, ChunkState,
    ChunkStore, chunk_of,
};
use crate::project::clip::Clip;
use crate::project::ids::{ClipId, LayerId};
use crate::util::result::{EsotereelError, EsotereelResult, MutexExt};

use super::{ChunkActivity, ChunkSaveInfo, Timeline};

impl Timeline {
    // Clip: チャンクの常駐管理（読み込み／アンロード）

    /// チャンク実体の外部ストレージを付け替えます。
    ///
    /// アンロード済みのチャンクがある間は付け替えないでください
    /// （そのチャンクの実体は前のストレージにしかありません）。
    pub fn set_chunk_store(&mut self, store: Option<Box<dyn ChunkStore>>) {
        self.chunk_store = store;
    }

    /// 付いているチャンクストアを返します（保存時の未読みチャンク
    /// 複製用）。
    pub(crate) fn chunk_store(&self) -> Option<&dyn ChunkStore> {
        self.chunk_store.as_deref()
    }

    /// チャンク実体を読み込んだ直後の変換フックを付け替えます。
    pub fn set_chunk_body_load_hook(&mut self, hook: Option<ChunkBodyLoadHook>) {
        self.chunk_body_load_hook = hook;
    }

    /// チャンクの読み込み状態を返します。チャンクが無ければ `None`。
    pub fn chunk_state(&self, chunk_id: ChunkId) -> Option<ChunkState> {
        self.chunks.get(&chunk_id).map(|chunk| chunk.state())
    }

    /// 保存判定に使うチャンクの状態を返します。チャンクが無ければ `None`。
    pub(crate) fn chunk_save_info(&self, chunk_id: ChunkId) -> Option<ChunkSaveInfo> {
        self.chunks.get(&chunk_id).map(|chunk| ChunkSaveInfo {
            state: chunk.state(),
            is_dirty: chunk.is_dirty(),
            max_end: chunk.max_end(),
        })
    }

    /// チャンクに変更ありのマークを付け、次回保存で書き直させます。
    pub(crate) fn mark_chunk_dirty(&mut self, chunk_id: ChunkId) {
        if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
            chunk.mark_dirty();
        }
    }

    /// チャンクの変更ありマークを下ろします（ロード構築用）。
    pub(crate) fn mark_chunk_clean(&mut self, chunk_id: ChunkId) {
        if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
            chunk.mark_clean();
        }
    }

    /// 実体未読みのチャンクを登録します（遅延読み込み用）。
    ///
    /// 配置は `insert_placement_only` で後から登録します。
    /// `deleted_clips` はチャンクファイルに残る削除済み実体の ID 一覧で、
    /// 読み込み時のフィルタと保存時の再出力のために常駐させます。
    pub(crate) fn add_unloaded_chunk(&mut self, chunk_id: ChunkId, deleted_clips: Vec<ClipId>) {
        self.chunks
            .insert(chunk_id, Chunk::new_unloaded(deleted_clips));
    }

    /// 配置だけを登録します（遅延読み込み用。実体は読み込みません）。
    ///
    /// レイヤーの順序索引とロケータも合わせて登録し、kind は
    /// overview の文字列から intern します。dirty も変更マークも
    /// 立てません。対象チャンクは `add_unloaded_chunk` で登録済みの
    /// 前提です。
    pub(crate) fn insert_placement_only(
        &mut self,
        layer_id: LayerId,
        clip_id: ClipId,
        position: i64,
        duration: i64,
        kind_id: &NamespacedID,
    ) {
        let kind = self
            .kind_table
            .lock_or_err()
            .expect("kind table lock poisoned")
            .intern(kind_id);
        let placement = ChunkPlacement {
            clip_id,
            layer_id,
            duration,
            kind,
        };
        let chunk_id = chunk_of(position);
        if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
            chunk.insert_placement_clean(placement, position);
        }
        self.locator.insert(clip_id, chunk_id);
        if let Some(layer) = self.layers.get_mut(&layer_id) {
            layer.clips.insert(position, clip_id);
        }
    }

    /// チャンクファイルに残る削除済み実体の ID 一覧を返します。
    pub(crate) fn deleted_clips_in_chunk(&self, chunk_id: ChunkId) -> &[ClipId] {
        self.chunks
            .get(&chunk_id)
            .map(|chunk| chunk.deleted_clips())
            .unwrap_or(&[])
    }

    /// 全チャンクの削除済み実体 ID を反復します（ID 採番の衝突回避用）。
    pub(crate) fn iter_deleted_clip_ids(&self) -> impl Iterator<Item = ClipId> + '_ {
        self.chunks
            .values()
            .flat_map(|chunk| chunk.deleted_clips().iter().copied())
    }

    /// クリップ実体が読み込まれているかどうかを返します。
    pub fn is_clip_loaded(&self, clip_id: ClipId) -> bool {
        self.locator
            .get(&clip_id)
            .and_then(|chunk_id| self.chunks.get(chunk_id))
            .is_some_and(|chunk| chunk.is_loaded())
    }

    /// チャンクへのアクセスを記録します（アンロード判定用）。
    pub(super) fn touch_chunk(&self, chunk_id: ChunkId) {
        let Ok(mut activity) = self.chunk_activity.lock_or_err() else {
            log::warn!("timeline: chunk_activity lock poisoned");
            return;
        };
        let entry = activity.entry(chunk_id).or_insert(ChunkActivity {
            last_access: Instant::now(),
            access_count: 0,
        });
        entry.last_access = Instant::now();
        entry.access_count += 1;
    }

    /// チャンクが読み込み済みであることを保証します。(副作用あり)
    ///
    /// アンロード中ならストレージから読み込みます。読み込み中は
    /// `ChunkState::Loading` に遷移させ、再入した要求は弾きます。
    /// チャンク自体が無ければ何もしません。
    pub fn ensure_chunk_loaded(&mut self, chunk_id: ChunkId) -> EsotereelResult<()> {
        let Some(chunk) = self.chunks.get(&chunk_id) else {
            return Ok(());
        };
        match chunk.state() {
            ChunkState::Loaded => {
                self.touch_chunk(chunk_id);
                Ok(())
            }
            ChunkState::Loading => {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "chunk {chunk_id} is already being loaded"
                )))
            }
            ChunkState::Unloaded => self.load_chunk(chunk_id),
        }
    }

    /// クリップ実体が読み込まれていることを保証します。(副作用あり)
    ///
    /// 配置が無ければ `ClipNotFound`、チャンク読み込みに失敗すればその
    /// エラーをそのまま返します（未読みクリップを「存在しない」と
    /// 誤報しないため）。
    pub fn ensure_clip_body_loaded(&self, clip_id: ClipId) -> anyhow::Result<()> {
        if self.get_placement(clip_id).is_none() {
            return Err(EsotereelError::ClipNotFound(clip_id).into());
        }
        self.ensure_clip_loaded(clip_id)?;
        Ok(())
    }

    /// クリップが属するチャンクが読み込み済みであることを保証します。(副作用あり)
    pub fn ensure_clip_loaded(&mut self, clip_id: ClipId) -> EsotereelResult<()> {
        let Some(&chunk_id) = self.locator.get(&clip_id) else {
            return Err(EsotereelError::ClipNotFound(clip_id).into());
        };
        self.ensure_chunk_loaded(chunk_id)
    }

    /// 範囲に触れるチャンクがすべて読み込み済みであることを保証します。(副作用あり)
    pub fn ensure_range_loaded(&mut self, range: Range<i64>) -> EsotereelResult<()> {
        for chunk_id in self.candidate_chunk_ids(&range) {
            self.ensure_chunk_loaded(chunk_id)?;
        }
        Ok(())
    }

    /// すべてのチャンクが読み込み済みであることを保証します。
    ///
    /// 保存や複製など、実体が全部必要な処理の前に呼びます。
    pub fn ensure_all_chunks_loaded(&mut self) -> EsotereelResult<()> {
        let chunk_ids: Vec<ChunkId> = self.chunks.keys().copied().collect();
        for chunk_id in chunk_ids {
            self.ensure_chunk_loaded(chunk_id)?;
        }
        Ok(())
    }

    /// アンロード済みのチャンクがあるかどうかを返します。
    pub fn has_unloaded_chunks(&self) -> bool {
        self.chunks
            .values()
            .any(|chunk| chunk.state() == ChunkState::Unloaded)
    }

    /// 実体の登録先チャンクが読み込み済みであることを保証します。
    pub(super) fn ensure_chunk_ready_for_insert(
        &mut self,
        chunk_id: ChunkId,
    ) -> EsotereelResult<()> {
        match self.chunk_state(chunk_id) {
            None | Some(ChunkState::Loaded) => Ok(()),
            _ => self.ensure_chunk_loaded(chunk_id),
        }
    }

    pub(super) fn load_chunk(&mut self, chunk_id: ChunkId) -> EsotereelResult<()> {
        if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
            chunk.set_state(ChunkState::Loading);
        }
        let result = match self.chunk_store.as_mut() {
            Some(store) => store.load_chunk(chunk_id),
            None => Err(anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                "no chunk store attached to load chunk {chunk_id}"
            )))),
        };
        match result {
            Ok(clips) => {
                // ファイルに残る削除済み実体は、配置解決より前に除く。
                // 残すと配置に無い実体として検証に失敗するか、削除した
                // クリップが復活してしまう。除いた場合は次回保存で
                // ファイルを書き直して掃除させるため dirty にする。
                let deleted: std::collections::HashSet<ClipId> = self
                    .chunks
                    .get(&chunk_id)
                    .map(|chunk| chunk.deleted_clips().iter().copied().collect())
                    .unwrap_or_default();
                let before = clips.len();
                let clips: Vec<(LayerId, Clip)> = clips
                    .into_iter()
                    .filter(|(_, clip)| !deleted.contains(&clip.id))
                    .collect();
                let filtered = clips.len() != before;
                let mut clips = clips;
                // レガシー変換フック: 読んだチャンク分だけ変換する。
                let converted = match &self.chunk_body_load_hook {
                    Some(hook) => hook.convert(&mut clips),
                    None => 0,
                };
                if let Err(e) = self.validate_loaded_bodies(chunk_id, &clips) {
                    if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
                        chunk.set_state(ChunkState::Unloaded);
                    }
                    return Err(e);
                }
                if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
                    chunk.set_clips(clips.into_iter().map(|(_, clip)| clip).collect());
                    chunk.set_state(ChunkState::Loaded);
                    // 実体はメモリ側が正になったので、削除済み記録は
                    // ここで消す（ファイル側の掃除は dirty 経由の
                    // 書き直し、またはアンロード時の書き出しで行う）。
                    chunk.clear_deleted_clips();
                    if filtered || converted > 0 {
                        chunk.mark_dirty();
                    } else {
                        chunk.mark_clean();
                    }
                }
                self.touch_chunk(chunk_id);
                Ok(())
            }
            Err(e) => {
                if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
                    chunk.set_state(ChunkState::Unloaded);
                }
                Err(e)
            }
        }
    }

    /// ストレージから返った実体が配置と一致するか検証します。
    ///
    /// 配置に無い実体、欠けている実体、レイヤー・位置・duration・kind が
    /// 配置と食い違う実体は、黙って取り込まずエラーにします。
    pub(super) fn validate_loaded_bodies(
        &self,
        chunk_id: ChunkId,
        clips: &[(LayerId, Clip)],
    ) -> EsotereelResult<()> {
        let Some(chunk) = self.chunks.get(&chunk_id) else {
            return Ok(());
        };
        if clips.len() != chunk.clip_count() {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "chunk store returned {} clips for chunk {chunk_id}, expected {}",
                clips.len(),
                chunk.clip_count()
            )));
        }
        let mut seen = std::collections::HashSet::new();
        for (layer_id, clip) in clips {
            if !seen.insert(clip.id) {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "chunk store returned duplicate clip {} for chunk {chunk_id}",
                    clip.id
                )));
            }
            let Some((position, placement)) = chunk.placement_of(clip.id) else {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "chunk store returned clip {} which has no placement in chunk {chunk_id}",
                    clip.id
                )));
            };
            if *layer_id != placement.layer_id {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "chunk store returned clip {} in layer {layer_id}, placement says {}",
                    clip.id, placement.layer_id
                )));
            }
            if clip.position != position || clip.duration != placement.duration {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "chunk store returned clip {} at ({}, {}), placement says ({position}, {})",
                    clip.id, clip.position, clip.duration, placement.duration
                )));
            }
            let resolved = self
                .kind_table
                .lock_or_err()
                .expect("kind table lock poisoned")
                .resolve(placement.kind)
                .map(|kind| kind.full().to_string());
            match resolved {
                Some(kind) if kind == clip.kind_id.full() => {}
                _ => {
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "chunk store returned clip {} with kind {}, placement says otherwise",
                        clip.id,
                        clip.kind_id.full()
                    )));
                }
            }
        }
        Ok(())
    }

    /// チャンクをアンロードします。
    ///
    /// 実体はストレージへ書き出してから落とします。書き出しに失敗したら
    /// 実体はメモリに戻し、`Loaded` のままエラーを返します。
    /// 既にアンロード済みなら何もしません。
    pub fn unload_chunk(&mut self, chunk_id: ChunkId) -> EsotereelResult<()> {
        let Some(chunk) = self.chunks.get(&chunk_id) else {
            return Ok(());
        };
        match chunk.state() {
            ChunkState::Unloaded => return Ok(()),
            ChunkState::Loading => {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "chunk {chunk_id} is being loaded"
                )))
            }
            ChunkState::Loaded => {}
        }
        // 書き出しには所属レイヤーが必要なので、実体を取り出す前に
        // 全実体へ配置が対応することを確認します。
        let layered: Vec<(LayerId, Clip)> = match self.chunks.get(&chunk_id) {
            Some(chunk) => {
                let mut layered = Vec::with_capacity(chunk.clip_count());
                for clip in chunk.clips() {
                    let Some((_, placement)) = chunk.placement_of(clip.id) else {
                        anyhow::bail!(EsotereelError::InvalidInput(format!(
                            "clip {} in chunk {chunk_id} has no placement to store with",
                            clip.id
                        )));
                    };
                    layered.push((placement.layer_id, clip.clone()));
                }
                layered
            }
            None => Vec::new(),
        };
        let Some(store) = self.chunk_store.as_mut() else {
            anyhow::bail!(EsotereelError::InvalidInput(format!(
                "no chunk store attached to unload chunk {chunk_id}"
            )));
        };
        let clips = self
            .chunks
            .get_mut(&chunk_id)
            .map(|chunk| chunk.take_clips())
            .unwrap_or_default();
        match store.store_chunk(chunk_id, &layered) {
            Ok(()) => {
                if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
                    chunk.set_state(ChunkState::Unloaded);
                    chunk.mark_clean();
                    // 書き出したファイルは常駐実体そのものなので、
                    // 削除済み実体の記録は不要になる。
                    chunk.clear_deleted_clips();
                }
                Ok(())
            }
            Err(e) => {
                if let Some(chunk) = self.chunks.get_mut(&chunk_id) {
                    chunk.set_clips(clips);
                }
                Err(e)
            }
        }
    }

    /// 長く使われていないチャンクをまとめてアンロードし、その数を返します。
    ///
    /// 判定は `ChunkResidencyConfig` に従います: 最終アクセスからの経過が
    /// `idle_timeout` を超え、かつ累積アクセス数が
    /// `frequent_access_threshold`（0 なら無効）未満のチャンクが対象です。
    pub fn unload_idle_chunks(&mut self, config: &ChunkResidencyConfig) -> EsotereelResult<usize> {
        let now = Instant::now();
        let candidates: Vec<ChunkId> = {
            let Ok(mut activity) = self.chunk_activity.lock_or_err() else {
                log::warn!("timeline: chunk_activity lock poisoned");
                return Ok(0);
            };
            // アクセス記録が無いチャンクは未使用ではなく未観測（複製された
            // タイムライン等）。この時点からアイドル計測を始める。
            for (&chunk_id, chunk) in self.chunks.iter() {
                if chunk.is_loaded() {
                    activity.entry(chunk_id).or_insert(ChunkActivity {
                        last_access: now,
                        access_count: 0,
                    });
                }
            }
            self.chunks
                .iter()
                .filter(|(_, chunk)| chunk.is_loaded())
                .filter(|entry| {
                    let chunk_id = *entry.0;
                    let Some(record) = activity.get(&chunk_id) else {
                        return false;
                    };
                    if now.duration_since(record.last_access) < config.idle_timeout {
                        return false;
                    }
                    config.frequent_access_threshold == 0
                        || record.access_count < config.frequent_access_threshold
                })
                .map(|entry| *entry.0)
                .collect()
        };
        let mut unloaded = 0;
        for chunk_id in candidates {
            self.unload_chunk(chunk_id)?;
            unloaded += 1;
        }
        Ok(unloaded)
    }
}
