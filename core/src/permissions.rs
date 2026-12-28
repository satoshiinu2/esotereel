//! 接続権限の検査。二軸（物理 Local 軸 × capability 軸）。
//!
//! - 物理軸: 同一プロセス内接続だけが Local。証明は起動時に決まる
//!   ローカル・トークンで、IP では判定しない
//! - 権限軸: [`Capability`] フラグ。レベルはプリセット
//! - 必須 capability は [`required_capabilities`] の表が名指しする。
//!   新リクエスト追加時はここに1行足す（漏れは match の網羅で出る）

use std::collections::HashMap;
use std::sync::RwLock;

use esotereel_lib::permissions::{Capability, ClientInfo, PermissionLevel};
use esotereel_lib::project::ids::ClientId;
use esotereel_lib::requests::ArchivedRequest;
use esotereel_lib::responses::Response;
use esotereel_lib::util::result::{EsotereelError, LockExt};

use crate::state::ServerState;

/// 接続単位アップロード・クォータ既定値（累計バイト）。
pub const DEFAULT_UPLOAD_QUOTA_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// セッション設定。サーバー起動時に決まる。プロジェクトファイルには
/// 保存しない（希望だけ保存し、起動時にホストが確認して採用する）。
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// 同一プロセス内接続の証明。`None` なら Local 接続は存在しない。
    pub local_token: Option<String>,
    /// Remote 参加時のデフォルトレベル。認証なしの信頼 LAN 前提なら
    /// `Member` にできる留保はここ（既定は `Visitor`）。
    pub default_level: PermissionLevel,
    /// 非 loopback bind の明示許可。無ければ起動を拒否する。
    pub allow_remote_bind: bool,
    /// 接続単位アップロード・クォータ（累計バイト）。
    pub upload_quota_bytes: u64,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            local_token: None,
            default_level: PermissionLevel::Visitor,
            allow_remote_bind: false,
            upload_quota_bytes: DEFAULT_UPLOAD_QUOTA_BYTES,
        }
    }
}

impl SessionConfig {
    /// 環境変数から読む。単体サーバーと内蔵サーバー共通の入口。
    /// トークンだけは内蔵サーバー側で生成値に差し替える。
    pub fn from_env() -> Self {
        let mut config = SessionConfig::default();
        if let Ok(token) = std::env::var("ESOTEREEL_LOCAL_TOKEN") {
            if !token.trim().is_empty() {
                config.local_token = Some(token.trim().to_string());
            }
        }
        if let Ok(level) = std::env::var("ESOTEREEL_DEFAULT_LEVEL") {
            match PermissionLevel::parse(&level) {
                Some(level) => config.default_level = level,
                None => log::warn!("ignoring unknown ESOTEREEL_DEFAULT_LEVEL: {level}"),
            }
        }
        if let Ok(flag) = std::env::var("ESOTEREEL_ALLOW_REMOTE_BIND") {
            config.allow_remote_bind = matches!(flag.trim(), "1" | "true" | "yes");
        }
        if let Ok(quota) = std::env::var("ESOTEREEL_UPLOAD_QUOTA_BYTES") {
            match quota.trim().parse::<u64>() {
                Ok(quota) => config.upload_quota_bytes = quota,
                Err(_) => log::warn!("ignoring invalid ESOTEREEL_UPLOAD_QUOTA_BYTES: {quota}"),
            }
        }
        config
    }

    /// Remote に与えてよいデフォルト。Host は Local 専用なので頭打ち。
    pub fn remote_default_level(&self) -> PermissionLevel {
        self.default_level.min(PermissionLevel::Operator)
    }
}

/// 接続1件分の確定状態。
#[derive(Debug, Clone, Copy)]
pub struct ClientSession {
    pub level: PermissionLevel,
    /// 物理軸。同一プロセス内接続だけ真。
    pub is_local: bool,
    /// `Hello` 済みか。済むまで他リクエストは受けない。
    pub greeted: bool,
}

impl ClientSession {
    pub fn capabilities(&self) -> Capability {
        self.level.capabilities()
    }

    pub fn info(&self, client_id: ClientId) -> ClientInfo {
        ClientInfo {
            client_id,
            level: self.level,
            is_local: self.is_local,
        }
    }
}

/// リクエストごとの必須 capability 表。検査漏れはここを見れば分かる。
///
/// 読み取り専用（閲覧）は `NONE`。サーバー側任意パスを取るものは
/// 全部 `LOCAL_FS` を含む。
/// 不変条件: payload 内にパスを持たせるリクエスト（テンプレート JSON 等）は
/// 表では捕まえられない。handler で Local 軸を検査し、非 Local では
/// パスを落とすこと。名前フィールドも単一ファイル名に限る。
pub fn required_capabilities(request: &ArchivedRequest) -> Capability {
    use Capability as C;
    match request {
        // 挨拶・接続テスト・閲覧。ビジターでも ProjectAll と
        // FetchStreamData まで読める（閲覧専用の意図。design.md 参照）
        ArchivedRequest::Hello { .. } => C::NONE,
        ArchivedRequest::Test => C::NONE,
        ArchivedRequest::ProjectAll => C::NONE,
        ArchivedRequest::FetchClipsInRange { .. } => C::NONE,
        ArchivedRequest::FetchStreamData { .. } => C::NONE,
        // プロジェクト操作
        ArchivedRequest::NewProject => C::PROJECT_LIFECYCLE,
        ArchivedRequest::SaveProject { .. } => C::PROJECT_LIFECYCLE,
        ArchivedRequest::ListAutosaveGenerations => C::PROJECT_LIFECYCLE,
        ArchivedRequest::RestoreAutosaveGeneration { .. } => C::PROJECT_LIFECYCLE,
        // パスを取るプロジェクト操作は Local 限定
        ArchivedRequest::InspectProject { .. } => C::LOCAL_FS | C::PROJECT_LIFECYCLE,
        ArchivedRequest::OpenProject { .. } => C::LOCAL_FS | C::PROJECT_LIFECYCLE,
        ArchivedRequest::SaveProjectAs { .. } => C::LOCAL_FS | C::PROJECT_LIFECYCLE,
        // 編集（undo / redo は自分の履歴だけ。所有権は履歴キーで担保）
        ArchivedRequest::Command { .. } => C::EDIT,
        ArchivedRequest::Undo { .. } => C::EDIT,
        ArchivedRequest::Redo { .. } => C::EDIT,
        ArchivedRequest::ExpandClipTemplate { .. } => C::EDIT,
        ArchivedRequest::ExpandClipTemplateData { .. } => C::EDIT,
        ArchivedRequest::TransferClips { .. } => C::EDIT,
        // パス参照登録は Local 限定。クリップ追加が付くなら EDIT も
        ArchivedRequest::RegisterAssetReference { add_clip, .. } => {
            let mut required = C::LOCAL_FS | C::ASSET_MANAGE;
            if add_clip.is_some() {
                required |= C::EDIT;
            }
            required
        }
        ArchivedRequest::RelinkAsset { .. } => C::LOCAL_FS | C::ASSET_MANAGE,
        // ストリーム初期化はサーバー側パスを取るので Local 限定
        ArchivedRequest::InitStream { .. } => C::LOCAL_FS,
        // アップロード。クリップ追加が付くなら EDIT も
        ArchivedRequest::BeginAssetUpload { .. } => C::UPLOAD,
        ArchivedRequest::AssetUploadChunk { .. } => C::UPLOAD,
        ArchivedRequest::FinishAssetUpload { add_clip, .. } => {
            let mut required = C::UPLOAD;
            if add_clip.is_some() {
                required |= C::EDIT;
            }
            required
        }
        // アセット管理
        ArchivedRequest::RenameAsset { .. } => C::ASSET_MANAGE,
        ArchivedRequest::RemoveAsset { .. } => C::ASSET_MANAGE,
        ArchivedRequest::ConvertAssetToManaged { .. } => C::ASSET_MANAGE,
        ArchivedRequest::MoveAsset { .. } => C::ASSET_MANAGE,
        ArchivedRequest::SetAssetPosition { .. } => C::ASSET_MANAGE,
        ArchivedRequest::RescanAssetTree => C::ASSET_MANAGE,
        ArchivedRequest::SaveClipTemplate { .. } => C::ASSET_MANAGE,
        // 再発見検索。検索ルート指定はサーバー側パスなので Local 限定
        ArchivedRequest::SearchMissingAssets { folder, .. } => {
            if folder.is_some() {
                C::LOCAL_FS | C::ASSET_MANAGE
            } else {
                C::ASSET_MANAGE
            }
        }
        // フォルダ管理
        ArchivedRequest::CreateAssetFolder { .. } => C::FOLDER_MANAGE,
        ArchivedRequest::RenameAssetFolder { .. } => C::FOLDER_MANAGE,
        ArchivedRequest::MoveAssetFolder { .. } => C::FOLDER_MANAGE,
        ArchivedRequest::DeleteAssetFolder { .. } => C::FOLDER_MANAGE,
        // デバッグ。リリースではハンドラ側でも外す
        ArchivedRequest::DebugFetchProjectStruct => C::ADMIN,
        // 権限・認証設定の変更
        ArchivedRequest::SetClientLevel { .. } => C::ADMIN,
        ArchivedRequest::SetDefaultLevel { .. } => C::ADMIN,
    }
}

/// 接続レジストリ。`ServerState` が持つ。
pub type ClientSessions = RwLock<HashMap<ClientId, ClientSession>>;

impl ServerState {
    /// 接続受付直後の未挨拶セッション登録。
    pub fn register_pending_client(&self, client_id: ClientId) {
        if let Ok(mut sessions) = self.sessions.write_or_err() {
            sessions.insert(
                client_id,
                ClientSession {
                    level: PermissionLevel::Visitor,
                    is_local: false,
                    greeted: false,
                },
            );
        }
    }

    /// 確定済みセッションの直接登録。テスト専用。
    /// 本番経路は `greet` だけ（任意レベル登録の誤用防止）
    #[cfg(test)]
    pub fn admit_client(&self, client_id: ClientId, level: PermissionLevel, is_local: bool) {
        if let Ok(mut sessions) = self.sessions.write_or_err() {
            sessions.insert(
                client_id,
                ClientSession {
                    level,
                    is_local,
                    greeted: true,
                },
            );
        }
    }

    pub fn remove_client_session(&self, client_id: ClientId) {
        if let Ok(mut sessions) = self.sessions.write_or_err() {
            sessions.remove(&client_id);
        }
        self.broadcast_client_list();
    }

    pub fn client_session(&self, client_id: ClientId) -> Option<ClientSession> {
        self.sessions.read_or_err().ok()?.get(&client_id).copied()
    }

    /// ADMIN 持ちへ接続一覧を送る。参加・離脱・レベル変更時。
    pub fn broadcast_client_list(&self) {
        let (clients, admins) = {
            let Ok(sessions) = self.sessions.read_or_err() else {
                return;
            };
            let mut clients: Vec<ClientInfo> = sessions
                .iter()
                .filter(|(_, session)| session.greeted)
                .map(|(id, session)| session.info(*id))
                .collect();
            clients.sort_by_key(|info| info.client_id);
            let admins: Vec<ClientId> = sessions
                .iter()
                .filter(|(_, session)| {
                    session.greeted && session.capabilities().contains(Capability::ADMIN)
                })
                .map(|(id, _)| *id)
                .collect();
            (clients, admins)
        };
        for admin in admins {
            self.network.send(
                admin,
                &Response::ClientList {
                    clients: clients.clone(),
                },
            );
        }
    }
}

/// `Hello` の処理。レベルと物理軸を確定する。
/// 失敗は全部 `AuthFailed`（セッション終了）。
pub fn greet(
    state: &ServerState,
    client_id: ClientId,
    local_token: Option<&str>,
) -> Result<ClientSession, EsotereelError> {
    let session = state
        .client_session(client_id)
        .ok_or_else(|| EsotereelError::AuthFailed("unknown connection".to_string()))?;
    if session.greeted {
        return Err(EsotereelError::AuthFailed("duplicate Hello".to_string()));
    }
    let config = state
        .session_config
        .read_or_err()
        .map_err(|_| EsotereelError::AuthFailed("session config unavailable".to_string()))?
        .clone();
    let greeted = match local_token {
        // トークン提示あり。合えば Local＋Host、合わなければ切断
        // （Remote へ黙って落とさない）
        Some(token) => {
            let matches = config
                .local_token
                .as_deref()
                .is_some_and(|expected| token_matches(expected, token));
            if !matches {
                return Err(EsotereelError::AuthFailed(
                    "invalid local token".to_string(),
                ));
            }
            ClientSession {
                level: PermissionLevel::Host,
                is_local: true,
                greeted: true,
            }
        }
        None => ClientSession {
            level: config.remote_default_level(),
            is_local: false,
            greeted: true,
        },
    };
    if let Ok(mut sessions) = state.sessions.write_or_err() {
        sessions.insert(client_id, greeted);
    }
    log::info!(
        "Client {client_id} greeted: level={} local={}",
        greeted.level,
        greeted.is_local
    );
    Ok(greeted)
}

/// ディスパッチャの両軸検査。`Hello` 自体は [`greet`] 側。
pub fn authorize(
    state: &ServerState,
    client_id: ClientId,
    request: &ArchivedRequest,
) -> Result<ClientSession, EsotereelError> {
    let session = state
        .client_session(client_id)
        .ok_or_else(|| EsotereelError::AuthFailed("unknown connection".to_string()))?;
    if !session.greeted {
        return Err(EsotereelError::AuthFailed(
            "request before Hello".to_string(),
        ));
    }
    let required = required_capabilities(request);
    // 物理軸。LOCAL_FS 必須は Local 接続だけ
    let local_missing = required.contains(Capability::LOCAL_FS) && !session.is_local;
    let missing = session.capabilities().missing(required);
    if local_missing || !missing.is_empty() {
        let mut missing = missing;
        if local_missing {
            missing |= Capability::LOCAL_FS;
        }
        log::warn!(
            "Client {client_id} (level={}, local={}) denied: missing {missing}",
            session.level,
            session.is_local
        );
        return Err(EsotereelError::PermissionDenied { missing });
    }
    Ok(session)
}

/// 長さと内容の早期終了を避けた比較。トークン照合用。
fn token_matches(expected: &str, given: &str) -> bool {
    let (expected, given) = (expected.as_bytes(), given.as_bytes());
    let mut diff = (expected.len() ^ given.len()) as u8;
    for i in 0..expected.len().max(given.len()) {
        let a = expected.get(i).copied().unwrap_or(0);
        let b = given.get(i).copied().unwrap_or(0);
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
#[path = "../tests/unit/permissions_tests.rs"]
mod tests;
