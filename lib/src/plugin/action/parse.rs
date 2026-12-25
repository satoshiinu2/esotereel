//! `actions/*.toml` の生 TOML デシリアライズ構造体です。

#[derive(Debug, serde::Deserialize)]
pub(super) struct ActionsFile {
    #[serde(default)]
    pub(super) actions: Vec<ActionRaw>,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct ActionRaw {
    pub(super) id: String,
    pub(super) label: String,
    #[serde(default)]
    pub(super) tooltip: Option<String>,
    #[serde(default)]
    pub(super) icon: Option<String>,
    /// エントリ関数名（素の文字列）。省略時はローカル ID と同名です。
    #[serde(default)]
    pub(super) entry: Option<String>,
    /// スクリプトのプラグインルート相対パス。省略時は定義ファイルと
    /// 同名（同 stem）の `.rhai` です。
    #[serde(default)]
    pub(super) script: Option<String>,
    /// 省略はエラー（action だけ無効化）なので Option で受けます。
    #[serde(default)]
    pub(super) placements: Option<Vec<String>>,
    #[serde(default)]
    pub(super) action_type: Option<String>,
    #[serde(default)]
    pub(super) panel: Option<String>,
    #[serde(default)]
    pub(super) default_key: Option<String>,
}

/// `manifest.toml` の `[[panels]]` 生構造体です。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PanelRaw {
    pub id: String,
    pub title: String,
    pub qml: String,
    pub kind: String,
    #[serde(default)]
    pub dock_position: Option<String>,
}
