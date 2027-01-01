use std::fmt;

use rkyv::{Archive, CheckBytes, bytecheck};

use crate::plugin::{NamespacedID, property::PropertyKey};

/// プロパティルート＋メンバー名列。ラベルは同一性に含まれない。
/// 文字列表現 `plugin:component#property/member...`
/// （例: `std:video_source#media/source`）
#[derive(
    PartialEq,
    Eq,
    Debug,
    Clone,
    Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    serde::Serialize,
    serde::Deserialize,
)]
#[archive_attr(derive(CheckBytes))]
pub struct PropertyPath {
    root: PropertyKey,
    members: Vec<String>,
}

impl PropertyPath {
    /// 絶対形アドレスのパース。相対形（`:#property/...`）は受理しない
    /// （所有者がある場所では `parse_in_context`）
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        Self::parse_with(text, None)
    }

    /// 文脈となる所有者を補ってアドレスをパースします。
    ///
    /// 所有者を省略した相対形（`:#property/...`）も受理します。
    pub fn parse_in_context(text: &str, owner: &NamespacedID) -> anyhow::Result<Self> {
        Self::parse_with(text, Some(owner))
    }

    fn parse_with(text: &str, owner: Option<&NamespacedID>) -> anyhow::Result<Self> {
        let mut parts = text.split('/');
        let root_text = parts.next().unwrap_or_default();
        let root = match owner {
            Some(owner) => PropertyKey::parse_in_context(root_text, owner)?,
            None => PropertyKey::parse(root_text)?,
        };
        let mut path = Self::from(root);
        for member in parts {
            path = path.child(member)?;
        }
        Ok(path)
    }

    pub fn child(&self, member: &str) -> anyhow::Result<Self> {
        NamespacedID::new("member", member)?;
        let mut result = self.clone();
        result.members.push(member.to_owned());
        Ok(result)
    }

    pub fn root(&self) -> &PropertyKey {
        &self.root
    }

    pub fn members(&self) -> &[String] {
        &self.members
    }
}

impl From<PropertyKey> for PropertyPath {
    fn from(root: PropertyKey) -> Self {
        Self {
            root,
            members: Vec::new(),
        }
    }
}

impl From<NamespacedID> for PropertyPath {
    fn from(root: NamespacedID) -> Self {
        Self::from(PropertyKey::from_namespaced(root))
    }
}

impl fmt::Display for PropertyPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.root)?;
        for member in &self.members {
            write!(f, "/{member}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/property/path_tests.rs"]
mod tests;
