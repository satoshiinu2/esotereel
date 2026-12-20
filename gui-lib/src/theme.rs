//! Theme file parsing.
//!
//! A theme file is TOML: `name` / `type` plus a `[colors]` table. Base
//! tokens sit directly under `[colors]`; semantic tokens nest in group
//! tables (`[colors.timeline]`), which flatten to dotted token names
//! (`timeline.clip`) here. Values stay raw strings (`"#rrggbb"`, `"auto"`);
//! resolving them into colors is the Qt GUI's job (`gui/src/theme/Theme.*`),
//! so no Qt or color logic lives on this side.

use toml::{Table, Value};

/// A parsed theme file: metadata plus flattened token/value pairs.
pub struct ThemeDefinition {
    pub name: Option<String>,
    pub theme_type: Option<String>,
    /// `(token, raw value)` pairs in file order, token names dotted.
    pub colors: Vec<(String, String)>,
    /// Non-fatal problems (non-string values, duplicate tokens) for the
    /// caller to log; the offending entries are skipped or overwritten.
    pub warnings: Vec<String>,
}

impl ThemeDefinition {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let root: Table = toml::from_str(text)?;
        let colors = root
            .get("colors")
            .and_then(Value::as_table)
            .ok_or_else(|| anyhow::anyhow!("missing or invalid \"colors\" table"))?;

        let mut definition = Self {
            name: root.get("name").and_then(Value::as_str).map(str::to_owned),
            theme_type: root.get("type").and_then(Value::as_str).map(str::to_owned),
            colors: Vec::new(),
            warnings: Vec::new(),
        };
        definition.flatten("", colors);
        Ok(definition)
    }

    fn flatten(&mut self, prefix: &str, table: &Table) {
        for (key, value) in table {
            let token = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match value {
                Value::String(raw) => {
                    if self.colors.iter().any(|(existing, _)| existing == &token) {
                        self.warnings
                            .push(format!("duplicate token {token}, using the last value"));
                    }
                    self.colors.push((token, raw.clone()));
                }
                Value::Table(group) => self.flatten(&token, group),
                _ => {
                    self.warnings
                        .push(format!("ignoring non-string color for token {token}"));
                }
            }
        }
    }
}
