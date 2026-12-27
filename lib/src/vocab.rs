//! アクション文脈の語彙（タグ・引数）の定義型です。
//!
//! タグと引数は「出す側」が申告する語彙です。GUI が起動時に
//! 「自分が出せるタグ」と「渡せる arg」を gui-lib のレジストリへ
//! 申告し、診断や表示フィルタはレジストリを見て判定します。
//! 使う側（`when` 式や `args` 宣言）の未知の名前はエラーにせず、
//! 診断で「出す側に無い」と表示するだけです。
//!
//! 層分けはパネルレジストリに合わせます（lib は定義型だけ、
//! gui-lib がレジストリ本体、gui が申告）。将来プラグインが独自の
//! タグ／arg を申告できるよう、申告元（`source`）を持ちます。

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
    /// この引数を渡せる配置名（例: `timeline_context`）。
    /// 空なら配置では制限しません。タグと配置の両方が指定された
    /// 場合は、どちらか一方を満たせば渡せます。
    pub supplied_in_placements: Vec<String>,
}

impl ActionArgDefinition {
    /// 現在の文脈（対象タグ集合と配置名）でこの引数を渡せるかです。
    pub fn is_suppliable(&self, tags: &std::collections::HashSet<String>, placement: &str) -> bool {
        if self.supplied_when_tags.is_empty() && self.supplied_in_placements.is_empty() {
            return true;
        }
        self.supplied_when_tags.iter().any(|tag| tags.contains(tag))
            || self
                .supplied_in_placements
                .iter()
                .any(|name| name == placement)
    }
}
