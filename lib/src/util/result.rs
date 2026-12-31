use std::{
    any::Any,
    fmt,
    sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use anyhow::Result;
use rkyv::{Archive, CheckBytes, Deserialize, Serialize, bytecheck};

use crate::{
    permissions::Capability,
    plugin::{NamespacedID, property::PropertyKey},
    project::{
        TimelineTick,
        ids::{AssetRef, ClipId, LayerFolderId, LayerId, ResourceId, TimelineId},
    },
    requests::AddClipFromAsset,
    util::rkyv_with::UuidAsBytes,
};

// コア共通のエラー型・結果型
//
// 層を越える戻り値（lib → gui-lib → FFI、サーバー → クライアント）は
// `EsotereelError` で型のまま運び、層内で表示・ログで終わるものは
// `anyhow::Result`。anyhow → `EsotereelError` 変換は境界のみ、逆向きなし
// （CONTRIBUTING.md「Error handling」、AGENTS.md 第9条）

/// 失敗した操作の種別です。`OperationFailed` の文脈として型のまま運び、
/// 表示文字列は最後の表示段（`Display`）で生成します。
#[derive(Archive, Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[archive_attr(derive(CheckBytes))]
pub enum FailedOperation {
    Command,
    SearchMissingAssets,
    RenameAsset,
    RemoveAsset,
    RelinkAsset,
    ConvertAssetToManaged,
    CreateAssetFolder,
    MoveAsset,
    RenameAssetFolder,
    MoveAssetFolder,
    DeleteAssetFolder,
    SetAssetPosition,
    RescanAssetTree,
    FetchClipsInRange,
    ListAutosaveGenerations,
    RestoreAutosaveGeneration,
    InspectProject,
    OpenProject,
    SaveProject,
    SaveClipTemplate,
    ExpandClipTemplate,
    TransferClips,
    Autosave,
}

impl FailedOperation {
    /// 表示用の操作名です（従来の文脈文字列と同じ表記）。
    pub fn label(&self) -> &'static str {
        match self {
            FailedOperation::Command => "command",
            FailedOperation::SearchMissingAssets => "search missing assets",
            FailedOperation::RenameAsset => "rename asset",
            FailedOperation::RemoveAsset => "remove asset",
            FailedOperation::RelinkAsset => "relink asset",
            FailedOperation::ConvertAssetToManaged => "convert asset to managed",
            FailedOperation::CreateAssetFolder => "create asset folder",
            FailedOperation::MoveAsset => "move asset",
            FailedOperation::RenameAssetFolder => "rename asset folder",
            FailedOperation::MoveAssetFolder => "move asset folder",
            FailedOperation::DeleteAssetFolder => "delete asset folder",
            FailedOperation::SetAssetPosition => "set asset position",
            FailedOperation::RescanAssetTree => "rescan asset tree",
            FailedOperation::FetchClipsInRange => "fetch clips in range",
            FailedOperation::ListAutosaveGenerations => "list autosave generations",
            FailedOperation::RestoreAutosaveGeneration => "restore autosave generation",
            FailedOperation::InspectProject => "inspect project",
            FailedOperation::OpenProject => "open project",
            FailedOperation::SaveProject => "save project",
            FailedOperation::SaveClipTemplate => "save clip template",
            FailedOperation::ExpandClipTemplate => "expand clip template",
            FailedOperation::TransferClips => "transfer clips",
            FailedOperation::Autosave => "autosave",
        }
    }
}

/// IO 失敗の種別です。`std::io::ErrorKind` のうち呼び出し側が区別して
/// 扱う意味のあるものだけを型として持ち、詳細文は `message` に残します
/// （OS のエラー文は文字列しか存在しないため）。
#[derive(Archive, Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[archive_attr(derive(CheckBytes))]
pub enum IoFailureKind {
    NotFound,
    PermissionDenied,
    AlreadyExists,
    InvalidInput,
    InvalidData,
    Interrupted,
    TimedOut,
    Other,
}

impl From<std::io::ErrorKind> for IoFailureKind {
    fn from(kind: std::io::ErrorKind) -> Self {
        match kind {
            std::io::ErrorKind::NotFound => IoFailureKind::NotFound,
            std::io::ErrorKind::PermissionDenied => IoFailureKind::PermissionDenied,
            std::io::ErrorKind::AlreadyExists => IoFailureKind::AlreadyExists,
            std::io::ErrorKind::InvalidInput => IoFailureKind::InvalidInput,
            std::io::ErrorKind::InvalidData => IoFailureKind::InvalidData,
            std::io::ErrorKind::Interrupted => IoFailureKind::Interrupted,
            std::io::ErrorKind::TimedOut => IoFailureKind::TimedOut,
            _ => IoFailureKind::Other,
        }
    }
}

#[derive(Archive, Deserialize, Serialize, Debug, Clone, thiserror::Error)]
#[archive_attr(
    derive(CheckBytes),
    check_bytes(
        bound = "__C: rkyv::validation::ArchiveContext, <__C as rkyv::Fallible>::Error: std::error::Error"
    )
)]
#[archive(bound(
    serialize = "__S: rkyv::ser::Serializer + rkyv::ser::ScratchSpace",
    deserialize = "__D: rkyv::Fallible"
))]
pub enum EsotereelError {
    /// FFI 境界で null ポインターが渡された。文字列は引数名。
    NullPointer(String),
    IoError {
        kind: IoFailureKind,
        message: String,
    },
    /// 外部デコーダ（ffmpeg 等）の失敗。詳細は外部ライブラリの文しか無い。
    DecodeError(String),
    /// GPU / 描画基盤の失敗。詳細は外部ライブラリの文しか無い。
    RenderError(String),
    ProjectNotFound,
    TimelineNotFound(TimelineId),
    ClipNotFound(ClipId),
    ClipNotFoundAt(TimelineTick),
    ClipKindNotFound(NamespacedID),
    LayerNotFound(LayerId),
    DuplicateLayerId(LayerId),
    /// 文字列はプラグイン ID（レジストリのキーそのもの）。
    PluginNotFound(String),
    ShaderNotFound(NamespacedID),
    PropertyRootNotFound(PropertyKey),
    StreamNotFound(ResourceId),
    /// アセット名が空など、入力値そのものが不正。
    InvalidAssetName,
    InvalidCommand,
    ClipOverlap,
    InvalidLayerMove,
    AssetNotFound(#[with(UuidAsBytes)] AssetRef),
    AssetAlreadyExists(#[with(UuidAsBytes)] AssetRef),
    /// アセット取り込み（アップロード・外部参照登録）の失敗。
    /// 理由は型のまま入れ子で保持する。
    AssetImportFailed {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        #[omit_bounds]
        #[archive_attr(omit_bounds)]
        reason: Box<EsotereelError>,
    },
    LayerFolderNotFound(LayerFolderId),
    /// 操作の失敗。操作種別と理由を型のまま保持する。
    OperationFailed {
        operation: FailedOperation,
        #[omit_bounds]
        #[archive_attr(omit_bounds)]
        reason: Box<EsotereelError>,
    },
    InvalidAssetId(String),
    /// 型付けできていない失敗。外部ライブラリのエラー文やプラグイン
    /// スクリプトが投げた任意の文字列など、文字列しか残らないもの専用。
    /// 新しい失敗をここへ安易に足さず、意味のある単位でバリアントを作る。
    Unclassified(String),
    /// スレッドのパニックを回収したもの。ペイロードは文字列しか残らない。
    Panic(String),
    /// 判別不一致でユーザーに kind 選択が要る例外。失敗でなく Prompt 分類。
    /// `add_clip` は再送用文脈を保持。候補は全 kind（判別はデフォルト補助で
    /// `asset_candidate` 有無で絞らない）
    ClipKindSelectionRequired {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        path: String,
        add_clip: AddClipFromAsset,
        candidates: Vec<NamespacedID>,
    },
    /// セッション（接続・プロジェクト）を終了する。再同期でも
    /// 取り返せない不整合や接続断など、続けると状態を悪化させる
    /// 場合に使う。理由は型のまま入れ子で保持する。
    SessionEnded {
        #[omit_bounds]
        #[archive_attr(omit_bounds)]
        reason: Box<EsotereelError>,
    },
    /// 入力値・要求内容の検証失敗。詳細は検証メッセージ文字列だが、
    /// 種別としては型で区別できる（`Unclassified` との違い）。
    InvalidInput(String),
    ClipAlreadyExists(ClipId),
    /// プロパティパスが定義に無い。クライアントとサーバーの
    /// プラグイン定義の食い違いを示す。
    PropertyNotFound(String),
    /// プロジェクトフォルダが未設定で保存先が決まらない。
    ProjectFolderNotSet,
    AssetSourceNotFound(String),
    InvalidPath(String),
    /// ロック毒性。状態を信用できない。
    LockPoisoned(String),
    ActionNotFound(String),
    SettingScopeViolation(String),
    /// プラグイン定義（manifest 等）の検証失敗。
    PluginDefinitionInvalid(String),
    /// プロトコルのシリアライズ失敗。相手と話が合わない。
    SerializationFailed(String),
    /// 内部不変条件の破れ（プログラミングエラー）。
    InternalInvariant(String),
    /// クライアントの認識が古い（ステール）要求。再同期で取り返せる。
    StaleRequest(String),
    /// アクション上書き（`core:actions.overrides`）の不正。帰属判定を
    /// 表示文字列の照合に頼らないよう、対象アクションとフィールドを
    /// 型のまま保持する。`action_id` は ID 自体が不正な場合のみ `None`
    /// で、その場合も書かれた文字列を `action_id_text` に残す。
    ActionOverrideInvalid {
        action_id: Option<NamespacedID>,
        action_id_text: String,
        field: Option<String>,
        #[omit_bounds]
        #[archive_attr(omit_bounds)]
        reason: Box<EsotereelError>,
    },
    /// 権限不足。`missing` は足りない capability（Local 軸不足は
    /// `LOCAL_FS` として現れる）。状態は壊れていない。
    PermissionDenied {
        missing: Capability,
    },
    /// 認証失敗（合わない Local トークン、Hello 前のリクエスト等）。
    /// セッション終了。
    AuthFailed(String),
    /// アップロード規約違反（クォータ超過、offset 連鎖切れ、他人の
    /// セッションへの書き込み）。セッション終了。
    UploadViolation(String),
}

/// エラーの扱い分類（5段階）。深刻さでなく「次に何が起きるか」順
///
/// 1. `StatusBar`: 失敗したが入力なしで先へ進める。下部表示のみ
/// 2. `Prompt`: ユーザー選択・入力で回復。文脈はエラー側が持つ
/// 3. `Resync`: サーバーとの不整合。再同期で回復
///    （`Response::CommandRejected` の現在値合わせ、`Request::ProjectAll` 再取得）
/// 4. `EndSession`: 再同期でも不可。セッション終了（アプリ終了とは限らない）。
///    `Response::SessionEnded` で表現。ほとんど起きない想定
/// 5. `EndClient`: プロセス続行不可。GUI `main` 等がローカル処理
///
/// 割り当ては `EsotereelError::handling()` に集約
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorHandling {
    StatusBar,
    Prompt,
    Resync,
    EndSession,
    EndClient,
}

impl EsotereelError {
    /// このエラーの扱い分類です。入れ子（操作失敗・取り込み失敗）は
    /// 理由側の分類を引き継ぎます。
    pub fn handling(&self) -> ErrorHandling {
        match self {
            // ユーザーの選択で回復できる。
            EsotereelError::ClipKindSelectionRequired { .. } => ErrorHandling::Prompt,
            // 入れ子は理由側の分類を引き継ぐ（操作名は文脈であって
            // 深刻さを変えない）。
            EsotereelError::OperationFailed { reason, .. }
            | EsotereelError::AssetImportFailed { reason, .. } => reason.handling(),
            // サーバー（権威）とクライアントのミラーの不整合。
            // 対象が片側にしか無い・重複している類は、再同期で
            // 現在値を取り直せば取り返せる。
            EsotereelError::TimelineNotFound(_)
            | EsotereelError::ClipNotFound(_)
            | EsotereelError::ClipNotFoundAt(_)
            | EsotereelError::LayerNotFound(_)
            | EsotereelError::DuplicateLayerId(_)
            | EsotereelError::LayerFolderNotFound(_)
            | EsotereelError::AssetNotFound(_)
            | EsotereelError::ClipAlreadyExists(_)
            | EsotereelError::StaleRequest(_)
            | EsotereelError::StreamNotFound(_) => ErrorHandling::Resync,
            // プロジェクトやプラグイン定義そのものが相手と食い違う。
            // 再同期しても同じ定義で失敗し続けるため、セッションを
            // 終了して開き直し・再接続に委ねる。
            EsotereelError::SessionEnded { .. }
            | EsotereelError::ProjectNotFound
            | EsotereelError::PluginNotFound(_)
            | EsotereelError::ClipKindNotFound(_)
            | EsotereelError::ShaderNotFound(_)
            | EsotereelError::PropertyNotFound(_)
            | EsotereelError::SerializationFailed(_)
            | EsotereelError::InternalInvariant(_)
            | EsotereelError::PropertyRootNotFound(_)
            | EsotereelError::AuthFailed(_)
            | EsotereelError::UploadViolation(_) => ErrorHandling::EndSession,
            // FFI の null ポインターとパニックはプログラミングエラーで、
            // 状態を信用して続行できない。
            EsotereelError::NullPointer(_)
            | EsotereelError::Panic(_)
            | EsotereelError::LockPoisoned(_) => ErrorHandling::EndClient,
            // 操作の失敗だが状態は壊れていないもの。入力値の不正、
            // 配置規則違反、外部ライブラリ由来の失敗はここ。
            EsotereelError::IoError { .. }
            | EsotereelError::DecodeError(_)
            | EsotereelError::RenderError(_)
            | EsotereelError::InvalidAssetName
            | EsotereelError::InvalidCommand
            | EsotereelError::ClipOverlap
            | EsotereelError::InvalidLayerMove
            | EsotereelError::AssetAlreadyExists(_)
            | EsotereelError::InvalidAssetId(_)
            | EsotereelError::InvalidInput(_)
            | EsotereelError::ProjectFolderNotSet
            | EsotereelError::AssetSourceNotFound(_)
            | EsotereelError::InvalidPath(_)
            | EsotereelError::ActionNotFound(_)
            | EsotereelError::SettingScopeViolation(_)
            | EsotereelError::PluginDefinitionInvalid(_)
            | EsotereelError::ActionOverrideInvalid { .. }
            | EsotereelError::PermissionDenied { .. }
            | EsotereelError::Unclassified(_) => ErrorHandling::StatusBar,
        }
    }

    /// FFI 境界でエラー種別を文字列パースなしに伝えるための安定コードです。
    /// 既存の割り当ては変えず、新バリアントは末尾へ追加します。
    pub fn code(&self) -> u32 {
        match self {
            EsotereelError::NullPointer(_) => 1,
            EsotereelError::IoError { .. } => 2,
            EsotereelError::DecodeError(_) => 3,
            EsotereelError::RenderError(_) => 4,
            EsotereelError::ProjectNotFound => 5,
            EsotereelError::TimelineNotFound(_) => 6,
            EsotereelError::ClipNotFound(_) => 7,
            EsotereelError::ClipNotFoundAt(_) => 8,
            EsotereelError::ClipKindNotFound(_) => 9,
            EsotereelError::LayerNotFound(_) => 10,
            EsotereelError::DuplicateLayerId(_) => 11,
            EsotereelError::PluginNotFound(_) => 12,
            EsotereelError::ShaderNotFound(_) => 13,
            EsotereelError::PropertyRootNotFound(_) => 14,
            EsotereelError::StreamNotFound(_) => 15,
            EsotereelError::InvalidAssetName => 16,
            EsotereelError::InvalidCommand => 17,
            EsotereelError::ClipOverlap => 18,
            EsotereelError::InvalidLayerMove => 19,
            EsotereelError::AssetNotFound(_) => 20,
            EsotereelError::AssetAlreadyExists(_) => 21,
            EsotereelError::AssetImportFailed { .. } => 22,
            EsotereelError::LayerFolderNotFound(_) => 23,
            EsotereelError::OperationFailed { .. } => 24,
            EsotereelError::InvalidAssetId(_) => 25,
            EsotereelError::Unclassified(_) => 26,
            EsotereelError::Panic(_) => 27,
            EsotereelError::ClipKindSelectionRequired { .. } => 28,
            EsotereelError::SessionEnded { .. } => 29,
            EsotereelError::InvalidInput(_) => 30,
            EsotereelError::ClipAlreadyExists(_) => 31,
            EsotereelError::PropertyNotFound(_) => 32,
            EsotereelError::ProjectFolderNotSet => 33,
            EsotereelError::AssetSourceNotFound(_) => 34,
            EsotereelError::InvalidPath(_) => 35,
            EsotereelError::LockPoisoned(_) => 36,
            EsotereelError::ActionNotFound(_) => 37,
            EsotereelError::SettingScopeViolation(_) => 38,
            EsotereelError::PluginDefinitionInvalid(_) => 39,
            EsotereelError::SerializationFailed(_) => 40,
            EsotereelError::InternalInvariant(_) => 41,
            EsotereelError::StaleRequest(_) => 42,
            EsotereelError::ActionOverrideInvalid { .. } => 43,
            EsotereelError::PermissionDenied { .. } => 44,
            EsotereelError::AuthFailed(_) => 45,
            EsotereelError::UploadViolation(_) => 46,
        }
    }

    /// `anyhow` → 型付きエラー。チェーンに `EsotereelError` があればそのまま、
    /// `io::Error` は種別付き `IoError`、どちらも無ければ `Unclassified`
    pub fn from_anyhow(error: &anyhow::Error) -> Self {
        for cause in error.chain() {
            if let Some(typed) = cause.downcast_ref::<EsotereelError>() {
                return typed.clone();
            }
        }
        for cause in error.chain() {
            if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                return EsotereelError::IoError {
                    kind: io.kind().into(),
                    message: format!("{error:#}"),
                };
            }
        }
        EsotereelError::Unclassified(format!("{error:#}"))
    }

    /// 操作失敗として包みます。既に同じ操作の `OperationFailed` なら
    /// 二重に包みません。
    pub fn operation_failed(operation: FailedOperation, error: &anyhow::Error) -> Self {
        let reason = EsotereelError::from_anyhow(error);
        if let EsotereelError::OperationFailed {
            operation: existing,
            ..
        } = &reason
        {
            if *existing == operation {
                return reason;
            }
        }
        EsotereelError::OperationFailed {
            operation,
            reason: Box::new(reason),
        }
    }

    /// `std::io::Error` から種別付きの `IoError` を作ります。
    pub fn from_io(error: &std::io::Error) -> Self {
        EsotereelError::IoError {
            kind: error.kind().into(),
            message: error.to_string(),
        }
    }
}

impl ErrorHandling {
    /// FFI 安定コード。0 は成功（分類なし）用に空ける
    pub fn code(&self) -> u32 {
        match self {
            ErrorHandling::StatusBar => 1,
            ErrorHandling::Prompt => 2,
            ErrorHandling::Resync => 3,
            ErrorHandling::EndSession => 4,
            ErrorHandling::EndClient => 5,
        }
    }
}

impl fmt::Display for EsotereelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EsotereelError::NullPointer(name) => write!(f, "Null pointer error: {}", name),
            EsotereelError::IoError { message, .. } => write!(f, "IO error: {}", message),
            EsotereelError::DecodeError(msg) => write!(f, "Decode error: {}", msg),
            EsotereelError::RenderError(msg) => write!(f, "Render error: {}", msg),
            EsotereelError::ProjectNotFound => write!(f, "Project not found"),
            EsotereelError::TimelineNotFound(id) => write!(f, "Timeline '{}' not found", id),
            EsotereelError::LayerNotFound(id) => write!(f, "Layer '{}' not found", id),
            EsotereelError::DuplicateLayerId(id) => write!(f, "Duplicate layer ID '{}'", id),
            EsotereelError::PluginNotFound(id) => write!(f, "Plugin '{}' not found", id),
            EsotereelError::ShaderNotFound(id) => write!(f, "Shader '{}' not found", id),
            EsotereelError::PropertyRootNotFound(key) => {
                write!(f, "root value not found for key: {}", key)
            }
            EsotereelError::ClipNotFound(id) => write!(f, "Clip '{}' not found", id),
            EsotereelError::ClipNotFoundAt(tick) => write!(f, "Clip not found at {tick}"),
            EsotereelError::ClipKindNotFound(id) => write!(f, "ClipKind '{}' not found", id),
            EsotereelError::StreamNotFound(id) => write!(f, "Stream '{}' not found", id),
            EsotereelError::InvalidAssetName => write!(f, "asset name must not be empty"),
            EsotereelError::InvalidCommand => write!(f, "Invalid command"),
            EsotereelError::ClipOverlap => write!(f, "Clip overlap"),
            EsotereelError::InvalidLayerMove => write!(f, "Invalid layer move"),
            EsotereelError::AssetNotFound(id) => write!(f, "Asset '{}' not found", id),
            EsotereelError::AssetAlreadyExists(id) => write!(f, "Asset '{}' already exists", id),
            EsotereelError::AssetImportFailed { asset_id, reason } => {
                write!(f, "asset import `{asset_id}`: {reason}")
            }
            EsotereelError::LayerFolderNotFound(id) => {
                write!(f, "Layer folder '{}' not found", id)
            }
            EsotereelError::OperationFailed { operation, reason } => {
                write!(f, "{}: {reason}", operation.label())
            }
            EsotereelError::InvalidAssetId(id) => write!(f, "Invalid asset id '{}'", id),
            EsotereelError::Unclassified(message) => write!(f, "{message}"),
            EsotereelError::Panic(message) => write!(f, "panic: {message}"),
            EsotereelError::ClipKindSelectionRequired { path, .. } => {
                write!(f, "no clip kind matched asset `{path}`; selection required")
            }
            EsotereelError::SessionEnded { reason } => {
                write!(f, "session ended: {reason}")
            }
            EsotereelError::InvalidInput(message) => write!(f, "{message}"),
            EsotereelError::ClipAlreadyExists(id) => write!(f, "Clip '{}' already exists", id),
            EsotereelError::PropertyNotFound(path) => {
                write!(f, "property path `{path}` not found")
            }
            EsotereelError::ProjectFolderNotSet => {
                write!(f, "project has no folder yet; use save-as")
            }
            EsotereelError::AssetSourceNotFound(path) => {
                write!(f, "asset source `{path}` is not an existing file")
            }
            EsotereelError::InvalidPath(message) => write!(f, "{message}"),
            EsotereelError::LockPoisoned(name) => write!(f, "{name} lock poisoned"),
            EsotereelError::ActionNotFound(id) => write!(f, "action `{id}` not found"),
            EsotereelError::SettingScopeViolation(message) => write!(f, "{message}"),
            EsotereelError::PluginDefinitionInvalid(message) => write!(f, "{message}"),
            EsotereelError::SerializationFailed(message) => {
                write!(f, "serialization error: {message}")
            }
            EsotereelError::InternalInvariant(message) => {
                write!(f, "internal invariant violated: {message}")
            }
            EsotereelError::StaleRequest(message) => write!(f, "{message}"),
            EsotereelError::ActionOverrideInvalid {
                action_id_text,
                field,
                reason,
                ..
            } => match field {
                Some(field) => write!(
                    f,
                    "action override `{field}` for `{action_id_text}` ignored: {reason}"
                ),
                None => write!(
                    f,
                    "action override for `{action_id_text}` ignored: {reason}"
                ),
            },
            EsotereelError::PermissionDenied { missing } => {
                write!(f, "permission denied: missing {missing}")
            }
            EsotereelError::AuthFailed(message) => write!(f, "authentication failed: {message}"),
            EsotereelError::UploadViolation(message) => {
                write!(f, "upload violation: {message}")
            }
        }
    }
}

/// Esotereel の結果型の省略形です。現状は `anyhow::Result` の別名で、
/// 層境界の戻り値では使わず `Result<T, EsotereelError>` と書きます。
pub type EsotereelResult<T> = Result<T>;

/// パニックペイロード文字列化。`&str` / `String` はそのまま、
/// 他は固定文言
pub fn format_any_error(error: Box<dyn Any + Send>) -> String {
    format_panic_payload(&*error)
}

/// パニックペイロードへの参照から文字列を取り出します。
pub fn format_panic_payload(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "Unknown panic or error payload".to_string()
    }
}

/// ポイズン（パニック中にロック保持）からの回復用拡張トレイト
///
/// 毒性はデータ不整合の可能性の印でロック故障ではない。`into_inner` で
/// 回復し `log::error` に残して継続（伝播させると1回のパニックでその
/// ロックの全操作がプロセス終了まで恒久失敗するため）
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
