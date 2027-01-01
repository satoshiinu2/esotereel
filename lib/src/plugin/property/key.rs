use std::fmt;

use anyhow::Context;
use rkyv::{bytecheck, Archive, CheckBytes};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::plugin::NamespacedID;

/// プロパティ識別子。所有者＋ローカル名、正規形 `plugin:component#name`
/// （例: `std:video_source#media`）。ローカル名が空なら名前空間直下の識別子で
/// 文字列表現は所有者の `NamespacedID` そのもの（例: `core:log.level`）
#[derive(Debug, Clone, PartialEq, Eq, Hash, Archive, rkyv::Serialize, rkyv::Deserialize)]
#[archive_attr(derive(CheckBytes))]
pub struct PropertyKey {
    owner: NamespacedID,
    name: String,
}

impl PropertyKey {
    /// 所有者付きキー作成。`name` に区切り（`:` `#` `/`）は含められない
    pub fn new(owner: NamespacedID, name: &str) -> anyhow::Result<Self> {
        Self::validate_local_name(name)?;
        Ok(Self {
            owner,
            name: name.to_owned(),
        })
    }

    /// プラグイン名前空間直下の識別子（設定スキーマ等）をキーとして表します。
    pub fn from_namespaced(id: NamespacedID) -> Self {
        Self {
            owner: id,
            name: String::new(),
        }
    }

    /// アドレス文字列をパース。`#` で先に割ってから所有者を解釈
    ///
    /// 相対形（`:#name`）は受理しない（所有者 `:` が不正 ID でエラー）。
    /// 相対形は所有者を補う `parse_in_context` を使う
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        match text.split_once('#') {
            Some((owner, name)) => Self::new(
                NamespacedID::parse(owner)
                    .with_context(|| format!("invalid property key `{text}`"))?,
                name,
            ),
            None => Ok(Self::from_namespaced(NamespacedID::parse(text)?)),
        }
    }

    /// 所有者を補ってパース。相対形 `:#name` はここでのみ受理
    /// （先頭 `:` が省略の明示）。`#name` 形は受理しない
    pub fn parse_in_context(text: &str, owner: &NamespacedID) -> anyhow::Result<Self> {
        match text.strip_prefix(":#") {
            Some(name) => Self::new(owner.clone(), name),
            None => Self::parse(text),
        }
    }

    /// 所有者の ID を返します。
    pub fn owner(&self) -> &NamespacedID {
        &self.owner
    }

    /// 所有者内でのローカル名を返します。名前空間直下のキーでは空文字列です。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// ローカル名を返します。名前空間直下のキーでは所有者のローカル ID を返します。
    ///
    /// グループのメンバー名など、値マップ内での名前が必要な場面で使います。
    pub fn local_name(&self) -> &str {
        if self.name.is_empty() {
            self.owner.local_id()
        } else {
            &self.name
        }
    }

    /// 名前空間直下のキーであれば、その `NamespacedID` を返します。
    pub fn as_namespaced(&self) -> Option<&NamespacedID> {
        self.name.is_empty().then_some(&self.owner)
    }

    /// 正規形のアドレス文字列を返します。
    pub fn address(&self) -> String {
        if self.name.is_empty() {
            self.owner.full().to_owned()
        } else {
            format!("{}#{}", self.owner.full(), self.name)
        }
    }
}

impl PropertyKey {
    /// プロパティや依存のローカル名を検証します。
    ///
    /// アドレス文法の区切り（`:` `#` `/`）と衝突しない文字種のみを許可します。
    pub fn validate_local_name(name: &str) -> anyhow::Result<()> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            anyhow::bail!(
                "invalid local name `{name}`: use ASCII letters, digits, '.', '_' or '-'"
            );
        }
        Ok(())
    }
}

impl fmt::Display for PropertyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.address())
    }
}

// rkyv builds hash-map indices using the original key, then validates and looks up
// entries using the archived key. Both types must hash and compare the same fields.
impl PartialEq for ArchivedPropertyKey {
    fn eq(&self, other: &Self) -> bool {
        self.owner == other.owner && self.name == other.name
    }
}
impl Eq for ArchivedPropertyKey {}
impl std::hash::Hash for ArchivedPropertyKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.owner.hash(state);
        self.name.hash(state);
    }
}

impl Serialize for PropertyKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.address())
    }
}

impl<'de> Deserialize<'de> for PropertyKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/property/key_tests.rs"]
mod tests;
