use anyhow::{Context, Result};

use crate::plugin::toolbar::{RunOn, ToolbarAction};

/// ツールバーボタンの生 TOML デシリアライズ構造体です。
#[derive(Debug, serde::Deserialize)]
pub(super) struct ToolbarButtonRaw {
    pub(super) id: String,
    #[serde(default)]
    pub(super) target: Option<String>,
    pub(super) label: String,
    #[serde(default)]
    pub(super) tooltip: Option<String>,
    #[serde(default)]
    pub(super) icon: Option<String>,
    pub(super) action: toml::Value,
    pub(super) script: String,
}

impl ToolbarAction {
    /// TOML 値から `ToolbarAction` を構築します。
pub(super) fn from_toml_value(v: &toml::Value) -> Result<Self> {
        let table = v
            .as_table()
            .context("`action` must be a table (e.g. `action = { type = \"builtin\", command = \"zoom_in\" }`)")?;

        let action = ToolbarAction {
            func_name: get_string(table, "entry")?,
            run_on: get_run_on(table, "run_on")?,
        };

        Ok(action)
    }
}

fn get_string(table: &toml::value::Table, key: &str) -> Result<String> {
    table
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .with_context(|| format!("missing or invalid string field `{key}`"))
}

/// `run_on` の値を解決します。省略時は `client` です。
///
/// サーバー側でのツールバーアクション実行は廃止されたため、`"server"`
/// は読み込みエラーになります。未知の値も黙って `client` にはしません。
fn get_run_on(table: &toml::value::Table, key: &str) -> Result<RunOn> {
    match table.get(key).and_then(|v| v.as_str()) {
        None => Ok(RunOn::Client),
        Some(s) if s.eq_ignore_ascii_case("client") => Ok(RunOn::Client),
        Some(s) if s.eq_ignore_ascii_case("server") => {
            anyhow::bail!("`run_on = \"server\"` is no longer supported: server-side toolbar actions were abolished; toolbar actions always run on the client")
        }
        Some(s) => anyhow::bail!("unknown `run_on` value `{s}` (expected \"client\")"),
    }
}
