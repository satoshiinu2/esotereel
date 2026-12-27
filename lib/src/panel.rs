//! パネル（ウィンドウ）定義の型です。
//!
//! パネルはアクションと同じくクライアントだけの概念で、サーバー側には
//! 持ちません。層分けは gui（Qt ウィジェットの実体）→ gui-lib
//! （レジストリ本体）→ lib（この定義型だけ）です。GUI が起動時に
//! 使えるパネルを gui-lib のレジストリへ申告し、Window メニューの
//! 項目やレイアウト保存は安定 ID（[`NamespacedID`]）基準で行います。

use crate::{plugin::NamespacedID, util::result::EsotereelError};

/// パネルの既定ドック位置です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelArea {
    Left,
    Right,
    Top,
    Bottom,
}

impl PanelArea {
    pub fn as_str(self) -> &'static str {
        match self {
            PanelArea::Left => "left",
            PanelArea::Right => "right",
            PanelArea::Top => "top",
            PanelArea::Bottom => "bottom",
        }
    }

    pub fn parse(text: &str) -> Result<Self, EsotereelError> {
        match text {
            "left" => Ok(PanelArea::Left),
            "right" => Ok(PanelArea::Right),
            "top" => Ok(PanelArea::Top),
            "bottom" => Ok(PanelArea::Bottom),
            other => Err(EsotereelError::InvalidInput(format!(
                "unknown panel area `{other}`: expected left, right, top or bottom"
            ))),
        }
    }
}

/// GUI がレジストリへ申告するパネル定義です。中身（Qt ウィジェット）
/// の対応表は GUI 側に残り、ここは識別と表示の情報だけを持ちます。
#[derive(Debug, Clone, PartialEq)]
pub struct PanelDefinition {
    /// 安定 ID（例: `core:clip_properties`）。表示名や label 上書きに
    /// 影響されず、レイアウト保存のキーにもなります。
    pub id: NamespacedID,
    pub label: String,
    pub icon: Option<String>,
    pub default_area: PanelArea,
    pub closable: bool,
    pub default_visible: bool,
}

/// パネル操作の種別です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelOperation {
    Open,
    Close,
    Toggle,
}

impl PanelOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            PanelOperation::Open => "open",
            PanelOperation::Close => "close",
            PanelOperation::Toggle => "toggle",
        }
    }

    pub fn parse(text: &str) -> Result<Self, EsotereelError> {
        match text {
            "open" => Ok(PanelOperation::Open),
            "close" => Ok(PanelOperation::Close),
            "toggle" => Ok(PanelOperation::Toggle),
            other => Err(EsotereelError::InvalidInput(format!(
                "unknown panel operation `{other}`: expected open, close or toggle"
            ))),
        }
    }
}

/// スクリプト等から GUI へ届ける型付きのパネル操作要求です。
/// `host_command` のような文字列ではなく、対象と操作を型で持ちます。
#[derive(Debug, Clone, PartialEq)]
pub struct PanelRequest {
    pub panel: NamespacedID,
    pub operation: PanelOperation,
}
