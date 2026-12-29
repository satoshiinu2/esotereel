//! アクション文脈の語彙（タグ・引数）定義型
//!
//! 語彙は「出す側」が申告する。GUI が起動時に gui-lib レジストリへ申告し、
//! 診断・表示フィルタはそれで判定。未知の名前はエラーにせず診断表示のみ。
//! 層分けは lib＝定義型、gui-lib＝レジストリ、gui＝申告。将来のプラグイン
//! 申告に備え申告元（`source`）を持つ

/// 文脈タグ（`when = "#clip"` の原子）の定義です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextTagDefinition {
    /// タグ名（`#` なし。例: `clip`）。
    pub name: String,
    /// 申告元（例: `gui`、将来は `plugin:<id>`）。
    pub source: String,
}

/// アクション引数（`args = ["clip"]` / `arg.clip`）の定義です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionArgDefinition {
    /// 引数名（例: `clip`）。
    pub name: String,
    /// 申告元（例: `gui`、将来は `plugin:<id>`）。
    pub source: String,
    /// この引数を渡せる文脈タグ（いずれか1つでも対象にあれば渡せる）。
    /// 空ならタグでは制限しません。
    pub supplied_when_tags: Vec<String>,
    /// この引数を渡せるコンテナ（例: `timeline_context`、配下も含む）。
    /// 空ならコンテナでは制限しません。タグとコンテナの両方が指定
    /// された場合は、どちらか一方を満たせば渡せます。
    pub supplied_in_containers: Vec<String>,
}

impl ActionArgDefinition {
    /// 現在の文脈（対象タグ集合とコンテナ）でこの引数を渡せるかです。
    pub fn is_suppliable(&self, tags: &std::collections::HashSet<String>, container: &str) -> bool {
        if self.supplied_when_tags.is_empty() && self.supplied_in_containers.is_empty() {
            return true;
        }
        self.supplied_when_tags.iter().any(|tag| tags.contains(tag))
            || self
                .supplied_in_containers
                .iter()
                .any(|name| container == name || container.starts_with(&format!("{name}/")))
    }
}
