use std::collections::HashMap;

use crate::{plugin::NamespacedID, project::clip::ClipKind};

pub mod component;
pub mod asset_candidate;
pub mod parse;

/// 複数プラグインから合成した「どんな `ClipKind` が存在しうるか」の一覧です。
/// `ActionRegistry` / `SchemaRegistry` と対になります。
///
/// 各プラグインが `clips/` ディレクトリ下の TOML でクリップ種別を宣言し、
/// ここで重複チェック付きでマージします。
#[derive(Debug, Default)]
pub struct ClipKindRegistry {
    entries: HashMap<NamespacedID, ClipKind>,
    /// 登録順（判別の同点時に使うため保持します）。
    order: Vec<NamespacedID>,
}

impl ClipKindRegistry {
    /// 指定 ID の `ClipKind` への参照を返します。存在しなければ `None`。
    pub fn get(&self, id: &NamespacedID) -> Option<&ClipKind> {
        self.entries.get(id)
    }

    /// 全エントリへのイテレータを登録順で返します。
    pub fn iter(&self) -> impl Iterator<Item = (&NamespacedID, &ClipKind)> {
        self.order
            .iter()
            .filter_map(|id| self.entries.get(id).map(|kind| (id, kind)))
    }

    /// 指定 ID のエントリが存在するかを返します。
    pub fn contains(&self, id: &NamespacedID) -> bool {
        self.entries.contains_key(id)
    }

    /// プラグインが宣言するクリップ種別を宣言順にマージします。
    /// ID 衝突があればエラーとなります。
    pub fn merge_plugin_kinds(
        &mut self,
        plugin_kinds: Vec<(NamespacedID, ClipKind)>,
    ) -> anyhow::Result<()> {
        for (id, _) in &plugin_kinds {
            if self.entries.contains_key(id) {
                anyhow::bail!("duplicate id `{id}`");
            }
        }
        for (id, kind) in plugin_kinds {
            self.order.push(id.clone());
            self.entries.insert(id, kind);
        }
        Ok(())
    }
}

/// `ClipKind` の実体を保持する層です。
///
/// 現在はレイアウト（並び順）などのユーザー設定を持たず、`ActionStore` と
/// 対になる位置づけとして分離しています。
#[derive(Debug, Default)]
pub struct ClipKindStore {
    pub registry: ClipKindRegistry,
}

impl ClipKindStore {
    pub fn new() -> Self {
        Self {
            registry: ClipKindRegistry::default(),
        }
    }

    /// プラグインが宣言するクリップ種別をマージします。
    pub fn merge_plugin_kinds(
        &mut self,
        plugin_kinds: Vec<(NamespacedID, ClipKind)>,
    ) -> anyhow::Result<()> {
        self.registry.merge_plugin_kinds(plugin_kinds)
    }

    /// 指定 ID の `ClipKind` への参照を返します。
    pub fn get(&self, id: &NamespacedID) -> Option<&ClipKind> {
        self.registry.get(id)
    }

    /// 全エントリへのイテレータを返します。
    pub fn iter(&self) -> impl Iterator<Item = (&NamespacedID, &ClipKind)> {
        self.registry.iter()
    }
}
