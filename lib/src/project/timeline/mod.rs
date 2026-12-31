use rkyv::{CheckBytes, bytecheck};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Instant;

use crate::project::change::ChangeSet;
use crate::project::chunk::{Chunk, ChunkId, ChunkState, ChunkStore, DEFAULT_CHUNK_TICKS};
use crate::project::settings::NewTimelineDefaults;
use crate::project::ids::{ClipId, IdGenerator, LayerFolderId, LayerId};
use crate::project::kind_table::{KindId, SharedKindTable, new_shared_kind_table};
use crate::project::layer::{Layer, LayerMeta, LayerRemoveStrategy};
use crate::project::layer_outline::{LayerFolder, LayerOutline, OutlineNode};
use crate::project::size::Resolution;
use crate::util::result::{EsotereelError, EsotereelResult, MutexExt};

mod chunks;
mod clips;
mod sync;

pub use sync::TimelineMeta;

/// Composite / Script / Mirror の入れ子実行を無限ループさせないための上限。
pub const MAX_NESTED_DEPTH: u32 = 32;

/// チャンクごとのアクセス記録です。アンロード判定に使います。
#[derive(Debug, Clone, Copy)]
struct ChunkActivity {
    last_access: Instant,
    access_count: u64,
}

/// 配置層から見たクリップ1件分の配置情報です。
///
/// 実体（`Clip`）がアンロードされていてもこの情報は引けます。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipPlacement {
    pub layer_id: LayerId,
    pub position: i64,
    pub duration: i64,
    /// `KindTable` で intern した連番です。
    pub kind: KindId,
}

/// 保存判定に使うチャンクの状態です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChunkSaveInfo {
    /// 実体の読み込み状態です。
    pub state: ChunkState,
    /// 最後に読み込まれてから実体が変更されたかどうかです。
    pub is_dirty: bool,
    /// チャンク内のクリップ終了位置の最大値です。
    pub max_end: i64,
}

/// タイムライン実体。レイヤー・クリップ・アウトラインと変更セット管理
///
/// - 実体はチャンク所有、配置は常駐（アンロード後も残る）
/// - `locator` は `ClipId` → `ChunkId`。レイヤーも配置側から引くため
///   レイヤー横断スキャンなし
/// - `Layer.clips` は位置 → `ClipId` の順序索引
/// - `changes` は未同期差分、同期時に `drain_changes` で取り出し
#[derive(
    rkyv::Archive, rkyv::Deserialize, rkyv::Serialize, serde::Serialize, serde:: Deserialize, Debug,
)]
#[archive_attr(derive(CheckBytes))]
pub struct Timeline {
    pub id: u64,
    pub tps: f64,
    /// タイムライン解像度。`tps` と同じくタイムライン所有で、描画基準と
    /// ドロップ時の `ctx.canvas` になる。保存対象、旧ファイルは既定で補完
    pub resolution: Resolution,
    /// チャンク幅（tick）。作成時に決まり、以後変更不可。
    /// 変える場合は全クリップの再分割が要るため別操作。
    chunk_ticks: i64,
    layers: HashMap<LayerId, Layer>,

    /// クリップ実体と配置の所有者。開始位置が属するチャンクに分かれます。
    chunks: BTreeMap<ChunkId, Chunk>,

    /// `ClipId` → 所属チャンクのロケータ。
    locator: HashMap<ClipId, ChunkId>,

    /// kind 連番 intern テーブル（プロジェクト全体で共有）。
    /// 実行時状態のため保存・転送対象外
    #[with(rkyv::with::Skip)]
    #[serde(skip)]
    kind_table: SharedKindTable,

    /// チャンク実体の外部ストレージ。アンロード／再読み込みの行き先です。
    /// アンロードされたチャンクがある間は付け替えてはいけません
    /// （付け替えるとそのチャンクは読み込み直せなくなります）。
    #[with(rkyv::with::Skip)]
    #[serde(skip)]
    chunk_store: Option<Box<dyn ChunkStore>>,


    /// チャンクごとのアクセス記録。アンロード判定用で、保存対象外です。
    #[with(rkyv::with::Skip)]
    #[serde(skip)]
    chunk_activity: Mutex<HashMap<ChunkId, ChunkActivity>>,

    pub outline: LayerOutline,

    /// 未同期の差分。
    #[with(rkyv::with::Skip)]
    #[serde(skip)]
    changes: ChangeSet,
}

impl Clone for Timeline {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            tps: self.tps,
            resolution: self.resolution,
            chunk_ticks: self.chunk_ticks,
            layers: self.layers.clone(),
            outline: self.outline.clone(),
            chunks: self.chunks.clone(),
            locator: self.locator.clone(),
            // 共有ハンドルは複製先と共有せず、中身を複写した新しい表にする
            // （複製後の採番が互いに影響しないように）。
            kind_table: std::sync::Arc::new(Mutex::new(self.kind_table_snapshot())),
            // 実行時状態は持ち越さない。ストアは複製先で付け直す前提。
            chunk_store: None,
            chunk_activity: Mutex::new(HashMap::new()),
            changes: ChangeSet::default(),
        }
    }
}

impl Timeline {
    /// 新規タイムラインの既定解像度（フル HD）です。
    pub const DEFAULT_RESOLUTION: Resolution = Resolution {
        width: 1920,
        height: 1080,
    };

    /// 新しいタイムラインを作成し、デフォルトで 4 つのレイヤーを挿入します。
    /// 解像度は既定（1920x1080）です。既定以外で作る場合は
    /// `new_with_resolution` を使います。
    pub fn new(id: u64, fps: f64, ids: &mut IdGenerator) -> Self {
        Self::new_with_resolution(id, fps, Self::DEFAULT_RESOLUTION, ids)
    }

    /// 解像度を指定して新しいタイムラインを作成します。
    pub fn new_with_resolution(
        id: u64,
        fps: f64,
        resolution: Resolution,
        ids: &mut IdGenerator,
    ) -> Self {
        Self::new_with_defaults(
            id,
            NewTimelineDefaults {
                fps,
                resolution,
                chunk_ticks: DEFAULT_CHUNK_TICKS,
            },
            ids,
        )
    }

    /// 初期値（fps・解像度・チャンク幅）を指定して作成します。
    /// 無効なチャンク幅は既定幅に置き換えます。境界（リクエスト・
    /// ファイル読み込み）では事前に明示エラーにすること。
    pub fn new_with_defaults(
        id: u64,
        defaults: NewTimelineDefaults,
        ids: &mut IdGenerator,
    ) -> Self {
        let mut tl = Self {
            id,
            tps: defaults.fps,
            resolution: defaults.resolution.valid_or(Resolution::default()),
            chunk_ticks: valid_chunk_ticks(defaults.chunk_ticks),
            layers: HashMap::new(),
            chunks: BTreeMap::new(),
            locator: HashMap::new(),
            kind_table: new_shared_kind_table(),
            chunk_store: None,
            chunk_activity: Mutex::new(HashMap::new()),
            changes: ChangeSet::default(),
            outline: LayerOutline::default(),
        };

        for i in 0..4 {
            tl.insert_layer(ids, format!("Layer {}", i + 1), None, None)
                .expect("inserting a layer at the root cannot fail");
        }
        tl
    }

    /// 空のタイムラインを作成します（レイヤーなし）。
    pub fn new_empty(id: u64, tps: f64) -> Self {
        Self::new_empty_with_chunk_ticks(id, tps, DEFAULT_CHUNK_TICKS)
    }

    /// 空のタイムラインをチャンク幅指定で作成します（読み込み用）。
    pub fn new_empty_with_chunk_ticks(id: u64, tps: f64, chunk_ticks: i64) -> Self {
        Self {
            id,
            tps,
            resolution: Self::DEFAULT_RESOLUTION,
            chunk_ticks: valid_chunk_ticks(chunk_ticks),
            layers: HashMap::new(),
            outline: LayerOutline::default(),
            chunks: BTreeMap::new(),
            locator: HashMap::new(),
            kind_table: new_shared_kind_table(),
            chunk_store: None,
            chunk_activity: Mutex::new(HashMap::new()),
            changes: ChangeSet::default(),
        }
    }

    /// このタイムラインの解像度を返します。
    pub fn resolution(&self) -> Resolution {
        self.resolution
    }

    /// このタイムラインのチャンク幅（tick）を返します。
    pub fn chunk_ticks(&self) -> i64 {
        self.chunk_ticks
    }

    /// 開始位置が属するチャンクの連番を返します。
    pub fn chunk_of(&self, position: i64) -> ChunkId {
        crate::project::chunk::chunk_of(position, self.chunk_ticks)
    }

    /// 解像度を変更します。無効な寸法（幅・高さのどちらかが 0）は
    /// 既定解像度に置き換えます。変更は同期用の差分に記録します。
    pub fn set_resolution(&mut self, resolution: Resolution) {
        let resolution = resolution.valid_or(Resolution::default());
        if self.resolution != resolution {
            self.resolution = resolution;
            self.changes.mark_timeline_resolution_changed();
        }
    }

    // Layer

    pub fn insert_layer(
        &mut self,
        ids: &mut IdGenerator,
        name: String,
        parent: Option<LayerFolderId>,
        index: Option<usize>,
    ) -> EsotereelResult<LayerId> {
        // 親フォルダの存在を先に確認する。挿入後に失敗すると
        // layers と outline が不整合なまま残ってしまう。
        if let Some(folder_id) = parent {
            if !self.outline.has_folder(folder_id) {
                return Err(EsotereelError::LayerFolderNotFound(folder_id).into());
            }
        }
        let id = ids.next_layer_id();
        self.layers.insert(id, Layer::new(id, name));
        self.changes.mark_layer_upserted(id);

        self.outline.insert_layer(id, parent, index);
        self.changes.mark_outline_children_changed(parent);

        Ok(id)
    }

    /// ID を指定してレイヤーを挿入します（履歴の Redo や、後続操作が
    /// ID を参照する一括操作用）。
    pub fn insert_layer_with_id(
        &mut self,
        ids: &mut IdGenerator,
        id: LayerId,
        name: String,
        parent: Option<LayerFolderId>,
        index: Option<usize>,
    ) -> EsotereelResult<LayerId> {
        if let Some(folder_id) = parent {
            if !self.outline.has_folder(folder_id) {
                return Err(EsotereelError::LayerFolderNotFound(folder_id).into());
            }
        }
        if self.layers.contains_key(&id) {
            return Err(EsotereelError::DuplicateLayerId(id).into());
        }
        ids.observe_layer(id);
        self.layers.insert(id, Layer::new(id, name));
        self.changes.mark_layer_upserted(id);
        self.outline.insert_layer(id, parent, index);
        self.changes.mark_outline_children_changed(parent);
        Ok(id)
    }

    pub fn insert_folder(
        &mut self,
        ids: &mut IdGenerator,
        name: String,
        parent: Option<LayerFolderId>,
        index: Option<usize>,
    ) -> EsotereelResult<LayerFolderId> {
        if let Some(folder_id) = parent {
            if !self.outline.has_folder(folder_id) {
                return Err(EsotereelError::LayerFolderNotFound(folder_id).into());
            }
        }
        let id = ids.next_folder_id();
        self.outline.insert_folder(id, name, parent, index);
        self.changes.mark_outline_folder_upserted(id);
        self.changes.mark_outline_children_changed(parent);
        Ok(id)
    }

    pub fn remove_layer(&mut self, id: LayerId) -> Option<Layer> {
        let layer = self.layers.remove(&id)?;
        if let Some(parent) = self.outline.parent_of(&OutlineNode::Layer(id)) {
            self.outline.remove_layer(id);
            self.changes
                .mark_outline_children_changed(parent.to_option());
        }
        self.changes.mark_layer_removed(id);
        Some(layer)
    }

    pub fn remove_folder(
        &mut self,
        id: LayerFolderId,
        strategy: LayerRemoveStrategy,
    ) -> EsotereelResult<()> {
        let parent = self.outline.parent_of(&OutlineNode::Folder(id));
        let leftover = self.outline.remove_folder(id, strategy);
        self.changes.mark_outline_folder_removed(id);
        if let Some(parent) = parent {
            self.changes
                .mark_outline_children_changed(parent.to_option());
        }

        // Recursiveのときだけ、中身をTimelineから再帰的に本当に削除する
        for node in leftover {
            match node {
                OutlineNode::Layer(lid) => {
                    self.remove_layer(lid);
                }
                OutlineNode::Folder(fid) => {
                    self.remove_folder(fid, LayerRemoveStrategy::Recursive)?;
                }
            }
        }
        Ok(())
    }

    /// クライアント側のローカル反映用。親の `children` 書き換えは行いません。
    ///
    /// 親レイヤー自体は `UpdateLayer` で別途送られてくる前提です。
    pub fn remove_layer_local(&mut self, id: LayerId) -> Option<Layer> {
        self.layers.remove(&id)
    }

    pub fn move_node(
        &mut self,
        node: OutlineNode,
        new_parent: Option<LayerFolderId>,
        index: Option<usize>,
    ) -> EsotereelResult<()> {
        let old_parent = self.outline.parent_of(&node).ok_or_else(|| {
            EsotereelError::LayerNotFound(match node {
                OutlineNode::Layer(id) => id,
                OutlineNode::Folder(id) => id as LayerId,
            })
        })?;
        self.outline.move_node(node, new_parent, index)?;

        self.changes
            .mark_outline_children_changed(old_parent.to_option());
        self.changes.mark_outline_children_changed(new_parent);
        Ok(())
    }

    pub fn layers_len(&self) -> usize {
        self.layers.len()
    }

    pub fn get_layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.get(&id)
    }

    pub fn get_layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.get_mut(&id)
    }

    pub fn get_folder(&self, id: LayerFolderId) -> Option<&LayerFolder> {
        self.outline.get_folder(id)
    }
    pub fn get_folder_mut(&mut self, id: LayerFolderId) -> Option<&mut LayerFolder> {
        self.outline.get_folder_mut(id)
    }

    pub fn apply_layer_meta(&mut self, meta: LayerMeta) {
        let id = meta.id;
        match self.layers.get_mut(&id) {
            Some(existing) => {
                existing.name = meta.name;
                existing.enabled = meta.enabled;
            }
            None => {
                self.layers.insert(
                    id,
                    Layer {
                        id,
                        name: meta.name,
                        enabled: meta.enabled,
                        clips: BTreeMap::new(), // 新規なら空、clip自体は別Response経由で来る
                    },
                );
            }
        }
    }

    /// レンダリング・合成実行で使用する「実際の重ね合わせ順」でレイヤーを反復します。
    ///
    /// `iter_layers()` は `HashMap` 由来で順序不定ですが、こちらは常に決まった順序を返します。
    pub fn iter_execution_order(&self) -> impl Iterator<Item = &Layer> + '_ {
        self.outline
            .iter_execution_order()
            .filter_map(move |id| self.layers.get(&id))
    }
}

// テストが `super::*` 経由で参照する互換用。
#[cfg(test)]
use std::ops::Range;
#[cfg(test)]
use crate::project::clip::Clip;
#[cfg(test)]
#[path = "../../../tests/unit/project/timeline_tests.rs"]
mod tests;

/// 無効なチャンク幅を既定幅へ寄せる（内部構築用）。
pub(crate) fn valid_chunk_ticks(chunk_ticks: i64) -> i64 {
    if chunk_ticks > 0 {
        chunk_ticks
    } else {
        DEFAULT_CHUNK_TICKS
    }
}
