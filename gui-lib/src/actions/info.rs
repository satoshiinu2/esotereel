//! GUI へ返すアクション情報の型です。

use esotereel_lib::{plugin::NamespacedID, project::ids::TimelineId};

use super::{AssetNavKind, HostCommand};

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
    /// 実効 placements の編集用表現（`timeline_toolbar` /
    /// `menu:file` 形式。when 式は含みません）。
    pub placement_entries: Vec<String>,
    pub default_placement_entries: Vec<String>,
    /// メニュー一覧取得時に、そのメニューでの区切りグループ。
    pub menu_group: String,
}

/// GUI へ返すメニュー階層定義です。
#[derive(Debug, Clone)]
pub struct MenuInfo {
    pub id: String,
    pub label: String,
    pub parent: String,
}

/// 診断表示の1行です。
#[derive(Debug, Clone)]
pub struct ActionDiagnostic {
    pub id: String,
    pub label: String,
    /// 現在の文脈で表示される配置（`menu:file` 形式含む）。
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

