//! 設定キーのレジストリです（宣言＋スコープ＋層）。
//!
//! 組み込みキー（`declared_keys`）とプラグインのキーを1つのレジストリに
//! 載せます。値の型はクリッププロパティと同じ `FieldValue` です。
//! プラグインのキーはスコープを明示的に宣言しなければなりません。
//!
//! 層解決は既定値（コード内蔵）＜ ユーザー設定 ＜ プロジェクト設定で、
//! スコープ外の層にある値は無視します。設定はクライアントだけのもので、
//! サーバー層はありません。
//!
//! キーはドットキー（`chunk.unload_after_secs`）と名前空間付きキー
//! （`core:clip.canvas_width`）の両方を扱います。

use crate::plugin::NamespacedID;
use crate::plugin::property::value::{FieldTypeKind, FieldValue};
use crate::project::chunk::CHUNK_TICKS;

/// キーがどのスコープで設定できるかの宣言です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingScope {
    /// ユーザー設定でのみ設定できます。プロジェクト側の値は無視します。
    UserOnly,
    /// プロジェクト設定でのみ設定できます。
    /// ユーザー側の値は無視します。
    ProjectOnly,
    /// どの層でも設定でき、後の層が前の層を上書きします。
    Overridable,
}

impl SettingScope {
    /// TOML に書く文字列（`user_only` 等）からパースします。
    pub fn from_str(text: &str) -> anyhow::Result<Self> {
        match text {
            "user_only" => Ok(SettingScope::UserOnly),
            "project_only" => Ok(SettingScope::ProjectOnly),
            "overridable" => Ok(SettingScope::Overridable),
            other => anyhow::bail!(
                "invalid setting scope `{other}`: expected user_only, project_only or overridable"
            ),
        }
    }
}

/// 層（どのファイルから読んだ値か）。設定はクライアントだけのものなので
/// ユーザー層とプロジェクト層の2層です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    User,
    Project,
}

impl Layer {
    /// FFI の層番号（0 = ユーザー層、1 = プロジェクト層）から変換します。
    pub fn from_index(index: u8) -> anyhow::Result<Self> {
        match index {
            0 => Ok(Self::User),
            1 => Ok(Self::Project),
            other => anyhow::bail!(crate::util::result::EsotereelError::InvalidInput(format!(
                "invalid settings layer {other}: expected 0 (user) or 1 (project)"
            ))),
        }
    }
}

impl SettingScope {
    /// この層がこのスコープのキーを設定できるかどうか。
    pub fn allows(self, layer: Layer) -> bool {
        match (self, layer) {
            (SettingScope::UserOnly, Layer::User) => true,
            (SettingScope::ProjectOnly, Layer::Project) => true,
            (SettingScope::Overridable, _) => true,
            _ => false,
        }
    }
}

/// 宣言済みキー1件の情報です（レジストリの1行）。
///
/// 組み込みキーは `declared_keys()` が宣言し、プラグインのキーは
/// `SettingsStore` が `PropertySchema` から変換して追加します。
#[derive(Debug, Clone)]
pub struct SettingKeyInfo {
    /// 名前空間付きキー（`core:clip.canvas_width`）。
    pub key: NamespacedID,
    /// このキーが設定できるスコープ。
    pub scope: SettingScope,
    /// 値の型。
    pub kind: FieldTypeKind,
    /// 既定値。`chunk.width_ticks` のように「未設定」が既定のキーは `None`。
    pub default_value: Option<FieldValue>,
    /// 表示用のカテゴリ（`SettingsDialog` が表示に使う）。
    pub category: Vec<String>,
    /// 表示用のラベル。
    pub label: String,
    /// `core:log.level` のように、層ファイルではなく別ファイル
    /// （PreBootstrapSettings）で永続化するキー。
    pub prebootstraped: bool,
}
