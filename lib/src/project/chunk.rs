//! 時間範囲で区切ったクリップ所有単位（チャンク）。所有は開始位置のチャンク。
//! 幅はタイムライン作成時に決まり、保存形式の `chunk_ticks` と揃える
//!
//! 実体とは別に全クリップ分の配置（レイヤー・duration・kind 連番）を常駐。
//! アンロード後も残り、ズームアウト描画・範囲検索の候補列挙に使う。
//! 配置の正はここ

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use rkyv::{Archive, CheckBytes, bytecheck};

use crate::project::clip::Clip;
use crate::project::ids::{ClipId, LayerId};
use crate::project::kind_table::KindId;
use crate::util::result::EsotereelResult;

/// チャンクの連番です。開始 tick をそのタイムラインのチャンク幅で
/// 割った値です。
pub type ChunkId = i64;

/// 新規タイムラインの既定チャンク幅（tick）。
pub const DEFAULT_CHUNK_TICKS: i64 = 30_000;

/// 開始位置が属するチャンクの連番を返します。
/// `chunk_ticks` は正であること（作成時・読み込み時に検証する）。
pub fn chunk_of(position: i64, chunk_ticks: i64) -> ChunkId {
    debug_assert!(chunk_ticks > 0);
    position.div_euclid(chunk_ticks)
}

/// チャンク開始 tick。溢れる組み合わせは `None`。
pub fn chunk_start(chunk_id: ChunkId, chunk_ticks: i64) -> Option<i64> {
    chunk_id.checked_mul(chunk_ticks)
}

/// 読み込み状態。`Loading` は遷移状態のみ（完了で `Loaded`、失敗で
/// `Unloaded` へ戻る）。再入要求はこの状態で弾く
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
    Default,
)]
#[archive_attr(derive(CheckBytes))]
pub enum ChunkState {
    /// 実体がメモリ上にあります。
    #[default]
    Loaded,
    /// 実体を読み込み中です。
    Loading,
    /// 実体は外部（`ChunkStore`）にあり、配置だけが残っています。
    Unloaded,
}

/// 常駐配置。開始位置は保持側（`Chunk.placements`）のキー。
/// アンロード後も残る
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
pub struct ChunkPlacement {
    pub clip_id: ClipId,
    pub layer_id: LayerId,
    pub duration: i64,
    /// `KindTable` で intern した連番。文字列の kind は実体側が持ちます。
    pub kind: KindId,
}

impl ChunkPlacement {
    /// 配置の終了 tick（開始位置＋duration）を返します。
    pub fn end(&self, position: i64) -> i64 {
        position + self.duration
    }
}

/// クリップ実体と配置を所有するチャンクです。
#[derive(
    Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
    serde::Serialize,
    serde::Deserialize,
    Debug,
    Clone,
)]
#[archive_attr(derive(CheckBytes))]
pub struct Chunk {
    state: ChunkState,
    /// （開始位置, ClipId）→ 配置。全クリップ分が常駐します。
    /// 別レイヤーなら同じ開始位置に複数のクリップが存在できるため、
    /// キーは位置だけでは足りません。
    placements: BTreeMap<(i64, ClipId), ChunkPlacement>,
    /// `ClipId` → 開始位置の副索引。`placement_of` を配置数に依らず
    /// 引けるようにするためのもので、`placements` と常に同期させます。
    placement_positions: HashMap<ClipId, i64>,
    /// クリップ実体。`Loaded` のときだけ中身があります。
    clips: HashMap<ClipId, Clip>,
    /// このチャンク内のクリップの終了 tick の最大値です。
    /// チャンクをまたぐ長いクリップを範囲検索で拾うために使います。
    max_end: i64,
    /// 最後に読み込まれてから実体が変更されたかどうかです。
    dirty: bool,
    /// 外部ファイルに実体が残る削除済みクリップ ID。遅延読み込み時は
    /// 保存でマニフェストへ再出力し読み込みでフィルタするため常駐。
    /// 実体読み込み・書き出し時点で空になる
    #[serde(default)]
    deleted_clips: Vec<ClipId>,
}

impl Chunk {
    /// 空のチャンク（`Loaded`）を作成します。
    pub fn new() -> Self {
        Self {
            state: ChunkState::Loaded,
            placements: BTreeMap::new(),
            placement_positions: HashMap::new(),
            clips: HashMap::new(),
            max_end: i64::MIN,
            dirty: false,
            deleted_clips: Vec::new(),
        }
    }

    /// `Unloaded` チャンク作成（遅延読み込み用）。配置は後から登録、
    /// `deleted_clips` は外部ファイルに残る削除済み実体 ID
    pub(crate) fn new_unloaded(deleted_clips: Vec<ClipId>) -> Self {
        Self {
            state: ChunkState::Unloaded,
            placements: BTreeMap::new(),
            placement_positions: HashMap::new(),
            clips: HashMap::new(),
            max_end: i64::MIN,
            dirty: false,
            deleted_clips,
        }
    }

    /// 外部ファイルに残る削除済み実体の ID 一覧を返します。
    pub fn deleted_clips(&self) -> &[ClipId] {
        &self.deleted_clips
    }

    /// 削除済み実体の記録を消します（実体のフィルタ／書き出しで
    /// ファイル側が掃除済みになった時点で呼びます）。
    pub(crate) fn clear_deleted_clips(&mut self) {
        self.deleted_clips.clear();
    }

    /// 読み込み状態を返します。
    pub fn state(&self) -> ChunkState {
        self.state
    }

    /// 実体がメモリ上にあるかどうかを返します。
    pub fn is_loaded(&self) -> bool {
        self.state == ChunkState::Loaded
    }

    /// このチャンクに属するクリップ数（配置の数）を返します。
    pub fn clip_count(&self) -> usize {
        self.placements.len()
    }

    /// このチャンク内のクリップの終了 tick の最大値を返します。
    pub fn max_end(&self) -> i64 {
        self.max_end
    }

    /// 実体が最後の読み込み以降に変更されたかどうかを返します。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 配置を反復します（開始位置の昇順）。
    pub fn placements(&self) -> impl Iterator<Item = (i64, &ChunkPlacement)> {
        self.placements.iter().map(|(&(pos, _), p)| (pos, p))
    }

    /// クリップ ID から配置と開始位置を引きます。
    pub fn placement_of(&self, clip_id: ClipId) -> Option<(i64, &ChunkPlacement)> {
        let position = *self.placement_positions.get(&clip_id)?;
        self.placements
            .get(&(position, clip_id))
            .map(|placement| (position, placement))
    }

    /// 配置を登録し、副索引も同期させます。同 ID の旧配置が別の位置に
    /// あれば取り除きます。
    fn insert_placement_at(&mut self, placement: ChunkPlacement, position: i64) {
        if let Some(old_position) = self
            .placement_positions
            .insert(placement.clip_id, position)
        {
            if old_position != position {
                self.placements.remove(&(old_position, placement.clip_id));
            }
        }
        self.placements
            .insert((position, placement.clip_id), placement);
    }

    /// クリップ実体を引きます。アンロード中は `None` です。
    pub fn clip(&self, clip_id: ClipId) -> Option<&Clip> {
        self.clips.get(&clip_id)
    }

    /// クリップ実体を可変で引きます。アンロード中は `None` です。
    ///
    /// 実体を触る経路は変更ありとして dirty を立てます。
    pub fn clip_mut(&mut self, clip_id: ClipId) -> Option<&mut Clip> {
        if !self.is_loaded() {
            return None;
        }
        self.dirty = true;
        self.clips.get_mut(&clip_id)
    }

    /// 実体を反復します。アンロード中は空です。
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.clips.values()
    }

    /// 配置と実体を登録。前提: 配置の開始・duration が実体と一致
    /// （`Timeline` が保証）、チャンクは `Loaded`
    pub fn insert(&mut self, placement: ChunkPlacement, clip: Clip) {
        debug_assert!(self.is_loaded());
        let position = clip.position;
        debug_assert_eq!(placement.clip_id, clip.id);
        debug_assert_eq!(placement.duration, clip.duration);
        self.max_end = self.max_end.max(placement.end(position));
        self.insert_placement_at(placement, position);
        self.clips.insert(clip.id, clip);
        self.dirty = true;
    }

    /// 配置と実体を取り除き、（開始位置、配置、実体）を返します。
    ///
    /// アンロード中で実体が無い場合は配置だけを取り除き、実体は `None` です。
    pub fn remove(&mut self, clip_id: ClipId) -> Option<(i64, ChunkPlacement, Option<Clip>)> {
        let (position, placement) = self.placement_of(clip_id)?;
        let placement = *placement;
        self.placements.remove(&(position, clip_id));
        self.placement_positions.remove(&clip_id);
        if placement.end(position) >= self.max_end {
            self.recompute_max_end();
        }
        let clip = self.clips.remove(&clip_id);
        if clip.is_some() {
            self.dirty = true;
        }
        Some((position, placement, clip))
    }

    /// 配置だけを登録します（アンロード中のクリップの配置移動用）。
    ///
    /// 実体は外部にある前提で、配置と `max_end` だけを更新します。
    pub fn insert_placement(&mut self, placement: ChunkPlacement, position: i64) {
        self.max_end = self.max_end.max(placement.end(position));
        self.insert_placement_at(placement, position);
        self.dirty = true;
    }

    /// 配置だけ登録（構築用）。dirty なし（無編集初回保存で
    /// 全チャンク書き直し回避）
    pub(crate) fn insert_placement_clean(&mut self, placement: ChunkPlacement, position: i64) {
        self.max_end = self.max_end.max(placement.end(position));
        self.insert_placement_at(placement, position);
    }

    /// 配置だけを差し替えます（位置・duration・所属レイヤーの変更用）。
    ///
    /// 実体の `position` は呼び出し側が合わせて変更します。
    pub fn replace_placement(
        &mut self,
        clip_id: ClipId,
        new_position: i64,
        new_placement: ChunkPlacement,
    ) -> Option<()> {
        let (old_position, old) = self.placement_of(clip_id)?;
        let was_max = old.end(old_position) >= self.max_end;
        self.placements.remove(&(old_position, clip_id));
        self.insert_placement_at(new_placement, new_position);
        if was_max {
            self.recompute_max_end();
        } else {
            self.max_end = self.max_end.max(new_placement.end(new_position));
        }
        self.dirty = true;
        Some(())
    }

    fn recompute_max_end(&mut self) {
        self.max_end = self
            .placements
            .iter()
            .map(|(&(pos, _), p)| p.end(pos))
            .max()
            .unwrap_or(i64::MIN);
    }

    /// 配置が持つ kind 連番を対応表で振り直します（テーブル統合用）。
    /// 対応表に無い連番はそのまま残します（呼び出し側が完全な対応表を
    /// 渡す前提です）。
    pub(crate) fn remap_kinds(&mut self, map: &std::collections::HashMap<KindId, KindId>) {
        for placement in self.placements.values_mut() {
            if let Some(&new_kind) = map.get(&placement.kind) {
                placement.kind = new_kind;
            }
        }
    }
}

impl Default for Chunk {
    fn default() -> Self {
        Self::new()
    }
}

impl Chunk {
    /// 読み込み状態を切り替えます（`Timeline` の読み込み制御用）。
    pub(crate) fn set_state(&mut self, state: ChunkState) {
        self.state = state;
    }

    /// 実体をすべて取り出します（アンロード時の書き出し用）。
    pub(crate) fn take_clips(&mut self) -> Vec<Clip> {
        std::mem::take(&mut self.clips).into_values().collect()
    }

    /// 実体を丸ごと差し替えます（読み込み完了時の反映用）。
    pub(crate) fn set_clips(&mut self, clips: Vec<Clip>) {
        self.clips = clips.into_iter().map(|clip| (clip.id, clip)).collect();
    }

    /// dirty を下ろします（読み込み・書き出しが完了した時点で呼びます）。
    pub(crate) fn mark_clean(&mut self) {
        self.dirty = false;
    }

    /// dirty を立てます（ファイル側にだけ残る実体を次回保存で
    /// 書き直して掃除させたい場合などに呼びます）。
    pub(crate) fn mark_dirty(&mut self) {
        self.dirty = true;
    }
}

/// チャンク実体の外部ストレージ。アンロード先・再読み込み元の抽象化
/// （チャンク単位で出し入れできる実装想定）
pub trait ChunkStore: std::fmt::Debug + Send + Sync {
    /// 実体全読み込み。配置（レイヤー・位置・duration・kind）との一致は
    /// `Timeline` 側で検証
    fn load_chunk(&mut self, chunk_id: ChunkId) -> EsotereelResult<Vec<(LayerId, Clip)>>;

    /// チャンクの実体をすべて書き出します。
    fn store_chunk(
        &mut self,
        chunk_id: ChunkId,
        clips: &[(LayerId, Clip)],
    ) -> EsotereelResult<()>;

    /// 実体を読まず複製できる場合の複製バイト数（未読みチャンク引継ぎ用）。
    /// 複製不可は `None`、保存側は見える失敗にする
    fn preserved_chunk_size(&self, _chunk_id: ChunkId) -> Option<u64> {
        None
    }

    /// 実体を読まず `dest_path` へ複製しバイト数を返す。
    /// `preserved_chunk_size` が `Some` の場合のみ呼ばれる。
    /// 中途半端なファイルを残さない形（一時ファイル＋リネーム等）で
    fn copy_preserved_chunk(
        &self,
        _chunk_id: ChunkId,
        _dest_path: &std::path::Path,
    ) -> Option<EsotereelResult<u64>> {
        None
    }
}

/// チャンクのアンロード方針です。設定システムへの接続は別途行い、
/// ここでは差し替え可能な値として持ちます。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkResidencyConfig {
    /// 最後に使われてからこの時間を超えたチャンクをアンロード対象にします。
    pub idle_timeout: Duration,
    /// 累積アクセス数がこれ以上のチャンクは、時間が経っても保持します
    /// （頻繁に使われるチャンクを読み込み続けるため）。0 なら無効です。
    pub frequent_access_threshold: u64,
}

impl Default for ChunkResidencyConfig {
    fn default() -> Self {
        Self {
            // クリップ実体は動画フレームより軽いため、閾値は大目に取る。
            idle_timeout: Duration::from_secs(300),
            frequent_access_threshold: 16,
        }
    }
}
