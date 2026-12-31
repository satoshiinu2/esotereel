//! 接続権限の語彙。二軸分離の型だけ置く。
//!
//! 物理軸（Local か）は接続の事実で、ここには無い。権限軸は
//! [`Capability`] フラグで、[`PermissionLevel`] はそのプリセット。
//! 検査はサーバー（core）のディスパッチャが行う。

use std::fmt;
use std::ops::{BitAnd, BitOr, BitOrAssign};

use rkyv::{Archive, CheckBytes, Deserialize, Serialize, bytecheck};

use crate::project::ids::ClientId;

/// 接続に与える権限フラグ集合。必須 capability はリクエスト側が名指しする。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Archive, Deserialize, Serialize)]
#[archive_attr(derive(CheckBytes))]
pub struct Capability(pub u32);

impl Capability {
    pub const NONE: Capability = Capability(0);
    /// サーバー側任意パスを取る操作。Local 接続だけに与える。
    pub const LOCAL_FS: Capability = Capability(1 << 0);
    /// プロジェクトの保存・一覧・検査。現在のプロジェクトを
    /// 捨てる操作（新規・開く・復元）は `ADMIN` 側。
    pub const PROJECT_LIFECYCLE: Capability = Capability(1 << 1);
    /// タイムライン編集と自分の undo / redo。
    pub const EDIT: Capability = Capability(1 << 2);
    /// 素材アップロード。
    pub const UPLOAD: Capability = Capability(1 << 3);
    /// アセット台帳の操作（改名・削除・付け替え・移動・再スキャン等）。
    pub const ASSET_MANAGE: Capability = Capability(1 << 4);
    /// アセットフォルダの作成・改名・移動・削除。
    pub const FOLDER_MANAGE: Capability = Capability(1 << 5);
    /// 権限・認証設定の変更（昇格、参加時デフォルト）と、
    /// 現在のプロジェクトを捨てる操作（新規・開く・復元）。
    pub const ADMIN: Capability = Capability(1 << 6);
    pub const ALL: Capability = Capability(0b111_1111);

    /// `required` を全部含むか。
    pub fn contains(self, required: Capability) -> bool {
        self.0 & required.0 == required.0
    }

    /// `self` に無い分。拒否理由の表示用。
    pub fn missing(self, required: Capability) -> Capability {
        Capability(required.0 & !self.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// フラグ名の一覧。表示とログ用。
    pub fn names(self) -> Vec<&'static str> {
        const TABLE: [(Capability, &str); 7] = [
            (Capability::LOCAL_FS, "LOCAL_FS"),
            (Capability::PROJECT_LIFECYCLE, "PROJECT_LIFECYCLE"),
            (Capability::EDIT, "EDIT"),
            (Capability::UPLOAD, "UPLOAD"),
            (Capability::ASSET_MANAGE, "ASSET_MANAGE"),
            (Capability::FOLDER_MANAGE, "FOLDER_MANAGE"),
            (Capability::ADMIN, "ADMIN"),
        ];
        TABLE
            .iter()
            .filter(|(flag, _)| self.contains(*flag))
            .map(|(_, name)| *name)
            .collect()
    }
}

impl BitOr for Capability {
    type Output = Capability;

    fn bitor(self, rhs: Capability) -> Capability {
        Capability(self.0 | rhs.0)
    }
}

impl BitOrAssign for Capability {
    fn bitor_assign(&mut self, rhs: Capability) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for Capability {
    type Output = Capability;

    fn bitand(self, rhs: Capability) -> Capability {
        Capability(self.0 & rhs.0)
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self.names();
        if names.is_empty() {
            write!(f, "(none)")
        } else {
            write!(f, "{}", names.join("|"))
        }
    }
}

/// 権限レベルのプリセット。実体は [`Capability`] 集合。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Archive,
    Deserialize,
    Serialize,
    serde::Serialize,
    serde::Deserialize,
)]
#[archive_attr(derive(CheckBytes))]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    /// 閲覧のみ。
    Visitor,
    /// 編集＋アップロード＋自分の undo。
    Member,
    /// メンバー＋アセット／フォルダ管理＋プロジェクト保存・一覧。
    /// 現在のプロジェクトを捨てる操作はできない。
    Operator,
    /// 全部。Local 接続（ホスト）だけ。
    Host,
}

impl PermissionLevel {
    /// このレベルの capability 集合。
    pub fn capabilities(self) -> Capability {
        match self {
            PermissionLevel::Visitor => Capability::NONE,
            PermissionLevel::Member => Capability::EDIT | Capability::UPLOAD,
            PermissionLevel::Operator => {
                Capability::EDIT
                    | Capability::UPLOAD
                    | Capability::ASSET_MANAGE
                    | Capability::FOLDER_MANAGE
                    | Capability::PROJECT_LIFECYCLE
            }
            PermissionLevel::Host => Capability::ALL,
        }
    }

    /// 設定・環境変数向けの名前。内部名なので snake。
    pub fn as_str(self) -> &'static str {
        match self {
            PermissionLevel::Visitor => "visitor",
            PermissionLevel::Member => "member",
            PermissionLevel::Operator => "operator",
            PermissionLevel::Host => "host",
        }
    }

    /// [`Self::as_str`] の逆。未知の名前は `None`。
    pub fn parse(text: &str) -> Option<PermissionLevel> {
        match text.trim().to_ascii_lowercase().as_str() {
            "visitor" => Some(PermissionLevel::Visitor),
            "member" => Some(PermissionLevel::Member),
            "operator" => Some(PermissionLevel::Operator),
            "host" => Some(PermissionLevel::Host),
            _ => None,
        }
    }
}

impl fmt::Display for PermissionLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// 接続1件分の公開情報。昇格 UI と一覧配信用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Archive, Deserialize, Serialize)]
#[archive_attr(derive(CheckBytes))]
pub struct ClientInfo {
    pub client_id: ClientId,
    pub level: PermissionLevel,
    /// 同一プロセス内接続か（物理軸）。
    pub is_local: bool,
}
