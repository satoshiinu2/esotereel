//! kind の intern テーブル。配置は文字列でなく連番 `KindId` のみ保持
//! （保存ファイルは文字列、連番は保存しない）
//!
//! セッション内 append-only、採番済み番号は再利用しない（欠番になる）

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use rkyv::{Archive, CheckBytes, bytecheck};

use crate::plugin::NamespacedID;

/// 実行時のクリップ種別 ID（数値連番）です。セッション内でのみ安定します。
pub type KindId = u32;

/// 共有 intern テーブル。採番単位はプロジェクト、core が権威で
/// クライアントはミラー
pub type SharedKindTable = Arc<Mutex<KindTable>>;

/// 空の共有テーブルを作ります。
pub fn new_shared_kind_table() -> SharedKindTable {
    Arc::new(Mutex::new(KindTable::default()))
}

/// 文字列の `kind_id` と `KindId` の相互変換テーブルです。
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
pub struct KindTable {
    /// 連番順の kind 一覧。インデックスがそのまま `KindId` です。
    order: Vec<NamespacedID>,
    /// kind → 連番の逆引きです。
    index: HashMap<NamespacedID, KindId>,
}

impl KindTable {
    /// intern して連番返却。未登録は末尾採番、登録済みは既存番号。
    /// 番号再利用なし
    pub fn intern(&mut self, kind_id: &NamespacedID) -> KindId {
        if let Some(&id) = self.index.get(kind_id) {
            return id;
        }
        let id = self.order.len() as KindId;
        self.order.push(kind_id.clone());
        self.index.insert(kind_id.clone(), id);
        id
    }

    /// 連番から kind を引きます。未採番なら `None`。
    pub fn resolve(&self, id: KindId) -> Option<&NamespacedID> {
        self.order.get(id as usize)
    }

    /// kind から連番を引きます。未登録なら `None`（採番はしません）。
    pub fn lookup(&self, kind_id: &NamespacedID) -> Option<KindId> {
        self.index.get(kind_id).copied()
    }

    /// 連番順の kind 一覧からテーブルを組み立てます（配信された表の復元用）。
    pub fn from_order(order: Vec<NamespacedID>) -> Self {
        let index = order
            .iter()
            .enumerate()
            .map(|(i, kind)| (kind.clone(), i as KindId))
            .collect();
        Self { order, index }
    }

    /// 連番順の kind 一覧を返します（インデックスがそのまま連番です）。
    pub fn entries(&self) -> &[NamespacedID] {
        &self.order
    }

    /// 配信された採番続きを `start` から追加。重なる範囲は番号と kind が
    /// 一致する場合のみ受理。欠け・食い違い・番号の溢れは表を変更せず `false`
    pub fn append_entries(&mut self, start: KindId, entries: &[NamespacedID]) -> bool {
        if entries.is_empty() {
            return true;
        }
        let Ok(last_offset) = KindId::try_from(entries.len() - 1) else {
            return false;
        };
        if start.checked_add(last_offset).is_none() {
            return false;
        }
        let Some(existing) = self.order.get(start as usize..) else {
            return false;
        };
        let (overlap, suffix) = entries.split_at(existing.len().min(entries.len()));
        if !existing.starts_with(overlap) {
            return false;
        }

        // 既存の番号と追記内の重複を、採番前に検査
        let mut seen = HashSet::with_capacity(suffix.len());
        for kind in suffix {
            if self.index.contains_key(kind) || !seen.insert(kind) {
                return false;
            }
        }
        for kind in suffix {
            self.intern(kind);
        }
        true
    }

    /// 採番済みの kind 数を返します。
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// 採番済みの kind が無いかどうかを返します。
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/project/kind_table_tests.rs"]
mod tests;
