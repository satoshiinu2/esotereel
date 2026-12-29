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
    pub(super) placements: Option<Vec<PlacementRaw>>,
    #[serde(default)]
    pub(super) action_type: Option<String>,
    #[serde(default)]
    pub(super) panel: Option<String>,
    #[serde(default)]
    pub(super) default_key: Option<String>,
    /// GUI から受け取る引数の宣言（`args = ["clip", "time"]`）。
    #[serde(default)]
    pub(super) args: Option<Vec<String>>,
    /// 階層カテゴリ（`category = "Timeline/Clip"`）。省略時は
    /// 定義ファイル名から自動決定します。
    #[serde(default)]
    pub(super) category: Option<String>,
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

/// `placements` の1要素です。文字列省略形（無条件）と
/// `{ where = "...", when = "#clip" }` のテーブル形を受け付けます。
/// テーブル形の未知キーはタイプミスとしてエラーにします。
#[derive(Debug)]
pub(super) enum PlacementRaw {
    Simple(String),
    Table {
        where_: String,
        when: Option<String>,
        menu: Option<String>,
        group: Option<String>,
        weight: i64,
    },
}

impl<'de> serde::Deserialize<'de> for PlacementRaw {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;

        let value = toml::Value::deserialize(deserializer)?;
        match value {
            toml::Value::String(text) => Ok(PlacementRaw::Simple(text)),
            toml::Value::Table(mut table) => {
                let where_ = match table.remove("where") {
                    Some(toml::Value::String(text)) => text,
                    Some(_) => return Err(D::Error::custom("placement `where` must be a string")),
                    None => return Err(D::Error::custom("placement table requires `where`")),
                };
                let when = match table.remove("when") {
                    Some(toml::Value::String(text)) => Some(text),
                    Some(_) => return Err(D::Error::custom("placement `when` must be a string")),
                    None => None,
                };
                let menu = match table.remove("menu") {
                    Some(toml::Value::String(text)) => Some(text),
                    Some(_) => return Err(D::Error::custom("placement `menu` must be a string")),
                    None => None,
                };
                let group = match table.remove("group") {
                    Some(toml::Value::String(text)) => Some(text),
                    Some(_) => return Err(D::Error::custom("placement `group` must be a string")),
                    None => None,
                };
                let weight = match table.remove("weight") {
                    Some(toml::Value::Integer(value)) => value,
                    Some(_) => {
                        return Err(D::Error::custom("placement `weight` must be an integer"));
                    }
                    None => 0,
                };
                if let Some(key) = table.keys().next() {
                    return Err(D::Error::custom(format!(
                        "unknown placement key `{key}`: expected `where`, `when`, `menu`, `group` or `weight`"
                    )));
                }
                Ok(PlacementRaw::Table {
                    where_,
                    when,
                    menu,
                    group,
                    weight,
                })
            }
            _ => Err(D::Error::custom(
                "placement must be a string or a `{ where, when }` table",
            )),
        }
    }
}
