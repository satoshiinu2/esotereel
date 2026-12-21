use std::{
    any::Any,
    fmt,
    sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use anyhow::Result;
use rkyv::{Archive, CheckBytes, Deserialize, Serialize, bytecheck};

use crate::{
    plugin::NamespacedID,
    project::{
        TimelineTick,
        ids::{AssetRef, ClipId, LayerFolderId, LayerId, ResourceId, TimelineId},
    },
    requests::AddClipFromAsset,
    util::rkyv_with::UuidAsBytes,
};

// Esotereel コア全体で共通に使用するエラー型と結果型です。
//
// 各エラーは「何をしようとして失敗したか」を文脈付きで表現し、GUI やネットワーク
// 層へエラーとして伝播させます。本番コードでは `panic!`/`expect()`/`unwrap()` を避け、
// ここで定義された `EsotereelError` を返すか `anyhow::Result` で伝播することを原則とします
// （AGENTS.md 第9条：パニックの使用制限）。

// TODO: cow
#[derive(Archive, Deserialize, Serialize, Debug, Clone, thiserror::Error)]
#[archive_attr(derive(CheckBytes))]
pub enum EsotereelError {
    NullPointer(String),
    LockError(String),
    IoError(String),
    AccessError(String),
    DecodeError(String),
    RenderError(String),
    ProjectNotFound,
    TimelineNotFound(TimelineId),
    ClipNotFound(ClipId),
    ClipNotFoundAt(TimelineTick),
    ClipKindNotFound(NamespacedID),
    LayerNotFound(LayerId),
    DuplicateLayerId(LayerId),
    PluginNotFound(String),
    StreamNotFound(ResourceId),
    InvalidString(String),
    InvalidCommand,
    ClipOverlap,
    InvalidLayerMove,
    AssetNotFound(#[with(UuidAsBytes)] AssetRef),
    AssetAlreadyExists(#[with(UuidAsBytes)] AssetRef),
    UploadFailed(String),
    FileDropFailed(String),
    LayerFolderNotFound(LayerFolderId),
    CommandFailed(String),
    InvalidAssetId(String),
    /// 素材判別（`from_asset`）のどのルールにも当たらなかったため、
    /// ユーザーに kind を選んでもらう必要がある、という例外です。
    /// 失敗ではなくプロンプト分類（`ErrorHandling::Prompt`）で、
    /// クライアントは候補から選ばせ、明示指定で追加を再送します。
    /// `add_clip` は再送に必要な文脈（タイムライン・レイヤー・位置）を
    /// そのまま保持します。候補は登録済み全 kind です（判別は
    /// デフォルト補助であり、`from_asset` の有無で候補を絞りません）。
    ClipKindSelectionRequired {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        path: String,
        add_clip: AddClipFromAsset,
        candidates: Vec<NamespacedID>,
    },
}

/// エラーをユーザーへどう扱わせるかの分類です（5段階）。
///
/// 深刻さの順ではなく「次に何が起きるか」で分けます。下へ行くほど
/// 影響範囲が広くなります。
///
/// 1. `StatusBar`: 操作は失敗したが、ユーザーの入力なしに先へ進める。
///    下部（ステータスバー）に表示するだけ。
/// 2. `Prompt`: ユーザーの選択・入力で回復できる。プロンプトを出し、
///    選んだ内容で操作をやり直す。回復に必要な文脈はエラー側が持つ。
/// 3. `Resync`: サーバーとの不整合。再同期で取り返せる
///    （既存経路では `Response::CommandRejected` が現在値を送り、
///    クライアントがローカル状態を合わせ直す形がこれに当たる）。
/// 4. `EndSession`: 再同期でも取り返せない不整合など、セッション
///    （接続・プロジェクト）を終了する。アプリ全体の終了とは限らない。
///    ほとんど起きない想定。
/// 5. `EndClient`: クライアント自体を終了する最下段。GUI 起動失敗など、
///    プロセスが続行できない場面。
///
/// 現状、プロトコル（`Response::Failed`）で届くエラーは原則
/// `StatusBar` で、`Prompt` は `ClipKindSelectionRequired` のみです。
/// `Resync` は `CommandRejected` 応答として別経路で表現されており、
/// `EndSession` / `EndClient` はプロトコル上はまだ表現されていません
/// （`EndClient` 相当は GUI の `main` がローカルに処理しています）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorHandling {
    StatusBar,
    Prompt,
    Resync,
    EndSession,
    EndClient,
}

impl EsotereelError {
    /// このエラーの扱い分類です。
    pub fn handling(&self) -> ErrorHandling {
        match self {
            EsotereelError::ClipKindSelectionRequired { .. } => ErrorHandling::Prompt,
            _ => ErrorHandling::StatusBar,
        }
    }
}

impl fmt::Display for EsotereelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EsotereelError::NullPointer(msg) => write!(f, "Null pointer error: {}", msg),
            EsotereelError::LockError(msg) => write!(f, "Lock error: {}", msg),
            EsotereelError::IoError(msg) => write!(f, "IO error: {}", msg),
            EsotereelError::AccessError(msg) => write!(f, "Access error: {}", msg),
            EsotereelError::DecodeError(msg) => write!(f, "Decode error: {}", msg),
            EsotereelError::RenderError(msg) => write!(f, "Render error: {}", msg),
            EsotereelError::ProjectNotFound => write!(f, "Project not found"),
            EsotereelError::TimelineNotFound(id) => write!(f, "Timeline '{}' not found", id),
            EsotereelError::LayerNotFound(id) => write!(f, "Layer '{}' not found", id),
            EsotereelError::DuplicateLayerId(id) => write!(f, "Duplicate layer ID '{}'", id),
            EsotereelError::PluginNotFound(id) => write!(f, "Plugin '{}' not found", id),
            EsotereelError::ClipNotFound(id) => write!(f, "Clip '{}' not found", id),
            EsotereelError::ClipNotFoundAt(tick) => write!(f, "Clip not found at {tick}"),
            EsotereelError::ClipKindNotFound(id) => write!(f, "ClipKind '{}' not found", id),
            EsotereelError::StreamNotFound(id) => write!(f, "Stream '{}' not found", id),
            EsotereelError::InvalidString(name) => write!(f, "Invalid string: {}", name),
            EsotereelError::InvalidCommand => write!(f, "Invalid command"),
            EsotereelError::ClipOverlap => write!(f, "Clip overlap"),
            EsotereelError::InvalidLayerMove => write!(f, "Invalid layer move"),
            EsotereelError::AssetNotFound(id) => write!(f, "Asset '{}' not found", id),
            EsotereelError::AssetAlreadyExists(id) => write!(f, "Asset '{}' already exists", id),
            EsotereelError::UploadFailed(message) => write!(f, "Upload failed: {message}"),
            EsotereelError::FileDropFailed(message) => write!(f, "File drop failed: {message}"),
            EsotereelError::LayerFolderNotFound(id) => {
                write!(f, "Layer folder '{}' not found", id)
            }
            EsotereelError::CommandFailed(message) => write!(f, "Command failed: {message}"),
            EsotereelError::InvalidAssetId(id) => write!(f, "Invalid asset id '{}'", id),
            EsotereelError::ClipKindSelectionRequired { path, .. } => {
                write!(f, "no clip kind matched asset `{path}`; selection required")
            }
        }
    }
}

/// Esotereel の結果型の省略形です。現状は `anyhow::Result` の別名で、
/// `EsotereelError` への型付けは未実施です。
pub type EsotereelResult<T> = Result<T>;

/// スパン／スレッド境界で回収されたパニックペイロードを文字列に変換します。
///
/// `Box<dyn Any + Send>` は `std::panic::catch_unwind` 等で回収されたペイロードを想定し、
/// `&str` / `String` の場合はそのまま返し、それ以外は「Unknown panic or error payload」を返します。
pub fn format_any_error(error: Box<dyn Any + Send>) -> String {
    if let Some(s) = error.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = error.downcast_ref::<String>() {
        s.clone()
    } else {
        "Unknown panic or error payload".to_string()
    }
}

/// ロック取得時のミューテックスポイズン（スレッドがパニックを起こしながら
/// ロックを保持していた状態）から回復するための拡張トレイトです。
///
/// 毒性は「パニックしたスレッドがデータを不整合な状態で残したかもしれない」
/// という印であり、ロック機構自体の故障ではありません。そのため毒性時は
/// `into_inner` でガードを回復し、`log::error` に回復した事実を残して処理を
/// 継続します。毒性をエラーとして伝播させると、1 回のパニックでそのロックを
/// 使う全操作がプロセス終了まで恒久的に失敗してしまうため、それを避けます。
pub trait LockExt<T> {
    /// 書き込みロックを取得します。毒性時は回復してガードを返します。
    fn write_or_err(&self) -> Result<RwLockWriteGuard<'_, T>>;
    /// 読み取りロックを取得します。毒性時は回復してガードを返します。
    fn read_or_err(&self) -> Result<RwLockReadGuard<'_, T>>;
}

impl<T> LockExt<T> for RwLock<T> {
    fn write_or_err(&self) -> Result<RwLockWriteGuard<'_, T>> {
        Ok(match self.write() {
            Ok(guard) => guard,
            Err(poisoned) => {
                log::error!("RwLock write poisoned; recovering guard via into_inner");
                poisoned.into_inner()
            }
        })
    }

    fn read_or_err(&self) -> Result<RwLockReadGuard<'_, T>> {
        Ok(match self.read() {
            Ok(guard) => guard,
            Err(poisoned) => {
                log::error!("RwLock read poisoned; recovering guard via into_inner");
                poisoned.into_inner()
            }
        })
    }
}

/// `Mutex<T>` 版の毒性回復トレイトです。方針は `LockExt` と同じです。
pub trait MutexExt<T> {
    /// ロックを取得します。毒性時は回復してガードを返します。
    fn lock_or_err(&self) -> Result<MutexGuard<'_, T>>;
}

impl<T> MutexExt<T> for Mutex<T> {
    fn lock_or_err(&self) -> Result<MutexGuard<'_, T>> {
        Ok(match self.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                log::error!("Mutex poisoned; recovering guard via into_inner");
                poisoned.into_inner()
            }
        })
    }
}
