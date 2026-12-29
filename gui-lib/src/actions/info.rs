//! GUI へ返すアクション情報の型です。

use esotereel_lib::{plugin::NamespacedID, project::ids::TimelineId};

use super::{AssetNavKind, HostCommand};

#[derive(Debug, Clone)]
pub struct ActionInfo {
    pub id: String,
    pub label: String,
    pub tooltip: String,
    pub icon: String,
    pub action_type: String,
    pub placements: Vec<String>,
    pub category: String,
    pub default_key: String,
    /// 現在のキー割り当て。未割り当てなら空文字列。
    pub key: String,
    /// 定義側デフォルト（編集 UI の差分表示用）。
    pub default_label: String,
    pub default_category: String,
    pub default_icon: String,
    /// 上書きされているフィールド名（key / placements / category /
    /// label / icon）。
    pub overridden_fields: Vec<String>,
    /// 実効 placements の編集用表現（コンテナパス。when 式は含みません）。
    pub placement_entries: Vec<String>,
    pub default_placement_entries: Vec<String>,
    /// 一覧取得時に、そのコンテナでの区切りグループ。
    pub group: String,
}

/// GUI へ返すコンテナ定義です。
#[derive(Debug, Clone)]
pub struct ContainerInfo {
    pub id: String,
    pub label: String,
    pub parent: String,
    pub weight: i64,
    pub group: String,
    /// GUI 描画面のルート（メニューバーには出さない）
    pub surface_root: bool,
}

/// コンテナ直下の子（子コンテナかアクション）。順序解決済み
#[derive(Debug, Clone)]
pub enum ContainerChild {
    Container(ContainerInfo),
    Action(ActionInfo),
}

/// 診断表示の1行です。
#[derive(Debug, Clone)]
pub struct ActionDiagnostic {
    pub id: String,
    pub label: String,
    /// 現在の文脈で表示されるコンテナパス。
    pub visible_in: Vec<String>,
    /// 出ていない理由・注意の一覧（空なら問題なし）。
    pub reasons: Vec<String>,
}

/// GUI が適用するホスト効果です。
#[derive(Debug, Clone, PartialEq)]
pub enum GuiHostEffect {
    ZoomBy(f64),
    TogglePlayback,
    OpenPanel(NamespacedID),
    AddClipFromFile {
        timeline_id: TimelineId,
        layer_id: u64,
        position: i64,
    },
    /// アセットパネルの表示移動。
    AssetPanelNav(AssetNavKind),
    HostCommand(HostCommand),
    /// 組み込みパネルの開く／閉じる／トグル要求（型付き）。
    Panel {
        panel_id: NamespacedID,
        operation: esotereel_lib::panel::PanelOperation,
    },
}
