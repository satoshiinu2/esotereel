//! プラグインのマニフェスト（`manifest.toml`）と権限宣言です。

use super::action::PanelRaw;

/// プラグインが要求する権限。
///
/// `manifest.toml` の `permissions` で宣言し、未宣言の権限に属するスクリプト
/// API はそのプラグインのエンジンへ登録されない（デフォルト deny）。
/// 組み込みの `std` プラグインも例外なく宣言する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum PluginPermission {
    /// メディアファイルの読み取り（`get_texture` 等）。
    #[serde(rename = "media")]
    Media,
    /// プロパティの書き込み（`set_property`）。対象は自プラグインの
    /// コンポーネントが所有するプロパティに限る。
    #[serde(rename = "property_write")]
    PropertyWrite,
    /// プロジェクトの構造変更（クリップの移動・リサイズ・追加、レイヤー／
    /// フォルダーの追加、タイムライン解像度の設定）。
    #[serde(rename = "edit")]
    Edit,
    /// 他プラグインのプロパティの読み取り（`get_property`）。
    /// 自プラグインのプロパティの読み取りには不要。
    #[serde(rename = "property_read")]
    PropertyRead,
    /// 履歴操作（`undo` / `redo` パケットの発行）。
    #[serde(rename = "history")]
    History,
    /// 他プラグインへの干渉。`property_write` の対象を他プラグインの
    /// コンポーネントが所有するプロパティまで広げる。
    #[serde(rename = "cross_plugin")]
    CrossPlugin,
    /// Wasm ジョブの実行。プラグイン同梱の Wasm モジュールをワーカープールで
    /// 実行する（`wasm_submit` 等）。CPU／メモリ消費を伴うため専用の権限とする。
    #[serde(rename = "wasm")]
    Wasm,

    #[serde(rename = "render")]
    Render,
}

/// プラグインのマニフェスト（`manifest.toml` の内容）を表します。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PluginManifest {
    /// プラグイン識別子（例: `std`）。
    pub id: String,
    /// プラグインの表示名。
    pub name: String,
    /// プラグインのバージョン。
    pub version: String,
    /// 要求する権限。省略時は空（何も許可されない）。
    #[serde(default)]
    pub permissions: Vec<PluginPermission>,
    /// QML パネル宣言（`[[panels]]`）。
    #[serde(default)]
    pub panels: Vec<PanelRaw>,
}

impl PluginManifest {
    /// 指定した権限が宣言されているか（`*` は全てを許可する）。
    pub fn has_permission(&self, permission: PluginPermission) -> bool {
        self.permissions.contains(&permission)
    }
}
