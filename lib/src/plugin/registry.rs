use std::{borrow::Borrow, collections::HashMap, hash::Hash};

/// 定義（`ClipKind` 等）の ID 衝突チェック付き集約コンテナ。
/// 衝突時は `merge` がエラー（所有プラグインを明確化）
#[derive(Debug)]
pub struct PluginDefinitionRegistry<K, V> {
    entries: HashMap<K, V>,
}

impl<K: Hash + Eq + std::fmt::Display + Clone, V> Default for PluginDefinitionRegistry<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K: Hash + Eq + std::fmt::Display + Clone, V> PluginDefinitionRegistry<K, V> {
    /// 指定 ID のエントリへの参照を返します。存在しなければ `None`。
    pub fn get<Q: ?Sized + Hash + Eq>(&self, id: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.entries.get(id)
    }

    /// 指定 ID のエントリが存在するかを返します。
    pub fn contains<Q: ?Sized + Hash + Eq>(&self, id: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.entries.contains_key(id)
    }

    /// 全エントリへのイテレータを返します。
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter()
    }

    /// 入力をマージします。既存エントリと ID が衝突すればエラーを返します。
    pub fn merge(&mut self, incoming: HashMap<K, V>) -> anyhow::Result<()> {
        for id in incoming.keys() {
            if self.entries.contains_key(id) {
                anyhow::bail!("duplicate id `{}`", id);
            }
        }
        self.entries.extend(incoming);
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/plugin/registry_tests.rs"]
mod tests;
