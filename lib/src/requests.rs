use std::{collections::VecDeque, ops::Range};

use rkyv::{Archive, CheckBytes, Deserialize, Serialize, bytecheck, with::Map};

use crate::permissions::PermissionLevel;
use crate::plugin::NamespacedID;
use crate::project::{
    MediaSec, NewTimelineDefaults, ProjectSettings, TimelineTick,
    command::CommandRequest,
    ids::{AssetRef, ClientId, LayerId, ResourceId, TimelineId},
};
use crate::util::rkyv_with::UuidAsBytes;

/// Asset を利用して新しいクリップを作成するための情報です。
#[derive(Debug, Clone, Archive, Deserialize, Serialize)]
#[archive_attr(derive(CheckBytes))]
pub struct AddClipFromAsset {
    pub timeline_id: TimelineId,
    pub layer_id: LayerId,
    pub position: TimelineTick,
    pub duration: TimelineTick,
    /// クリップ種別。`None` ならサーバーが素材を判別して決めます
    /// （kind の `asset_candidate` ルール＋クライアントが送る上書き）。
    /// 明示指定は判別を経由しない追加経路のために残します。
    pub kind_id: Option<NamespacedID>,
    /// 配置設定。クライアント設定の実効値を操作ごとに送る。
    pub fit_to_screen: bool,
    /// 素材判別の上書き（式 → kind ID）。クライアント設定の実効値。
    pub kind_overrides: Vec<(String, String)>,
    /// 素材判別の同点時順序。クライアント設定の実効値。
    pub kind_order: Vec<String>,
}

/// クライアント→サーバーのリクエスト。rkyv＋serde 両対応で転送され、
/// サーバー側でディスパッチ
#[derive(Debug, Archive, Deserialize, Serialize)]
#[archive_attr(derive(CheckBytes))]
pub enum Request {
    /// 接続テスト用リクエスト。
    Test,
    /// 新規プロジェクト作成。初期値はクライアント設定の実効値。
    NewProject { defaults: NewTimelineDefaults },
    /// プロジェクト全体のメタ情報取得。
    ProjectAll,
    /// 複数のコマンドをキュー付きで実行。
    Command {
        commands: VecDeque<(TimelineId, CommandRequest)>,
    },
    /// サーバー上にあるファイルを外部参照として登録します。
    RegisterAssetReference {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        path: String,
        /// 参照ファイル（`.esoref`）を置くアセットフォルダ
        /// （`assets/` からの相対パス）。空なら既定フォルダ
        /// `imported`。既に登録済みの ID では無視されます。
        folder: String,
        add_clip: Option<AddClipFromAsset>,
    },
    /// 管理対象 Asset のアップロードを開始します。
    BeginAssetUpload {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        file_name: String,
        total_size: u64,
        /// 実体を置くアセットフォルダ（`assets/` からの相対パス）。
        /// 空なら既定フォルダ `imported`。
        folder: String,
    },
    /// 管理対象 Asset の一部を送信します。
    AssetUploadChunk {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        offset: u64,
        data: Vec<u8>,
    },
    /// アップロードを完了し、必要ならその Asset からクリップを追加します。
    FinishAssetUpload {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        add_clip: Option<AddClipFromAsset>,
    },
    /// メディアストリームの初期化。
    InitStream { path: String },
    /// 指定範囲のストリームデータを取得。
    FetchStreamData {
        resource_id: ResourceId,
        ranges: Vec<Range<MediaSec>>,
    },
    /// 指定範囲内のクリップを取得。
    FetchClipsInRange {
        timeline_id: TimelineId,
        range: Range<TimelineTick>,
    },
    /// デバッグ用：プロジェクト構造を取得。
    DebugFetchProjectStruct,
    /// 操作を元に戻す（Undo）。
    Undo { timeline_id: TimelineId },
    /// 操作をやり直す（Redo）。
    Redo { timeline_id: TimelineId },
    /// プロジェクトフォルダを開かずにバージョンだけを確認。
    InspectProject { path: String },
    /// プロジェクトフォルダを開く。`backup` が真なら開く前に
    /// フォルダのバックアップ複製を作る。
    OpenProject { path: String, backup: bool },
    /// 現在のプロジェクトフォルダへ保存する。フォルダに別の
    /// プロジェクトが入っている場合は `overwrite` が無いと失敗する。
    SaveProject { overwrite: bool },
    /// 指定フォルダへ名前を付けて保存し、以降はそのフォルダを
    /// プロジェクトフォルダとする。空でないフォルダへは
    /// `overwrite` が無いと失敗する。
    SaveProjectAs { path: String, overwrite: bool },
    /// オートセーブ世代の一覧を取得（全プロジェクト分）。
    ListAutosaveGenerations,
    /// オートセーブ世代から復元して開く。
    RestoreAutosaveGeneration { generation_id: String },
    /// アセットの表示名を変更する。
    RenameAsset {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        name: String,
    },
    /// アセットをレジストリから削除する。クリップが参照している
    /// アセットは失敗する。
    RemoveAsset {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
    },
    /// アセットの参照先を別の外部ファイルへ付け替える。
    RelinkAsset {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        path: String,
    },
    /// 外部アセットの実ファイルを管理ストレージへコピーし、
    /// 所在を Managed へ切り替える。既に Managed のものと
    /// Missing のものは失敗する。
    ConvertAssetToManaged {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
    },
    /// 欠落アセット再発見検索。`asset_id` なしは欠落全件対象。検索ルートは
    /// 以前のパスのディレクトリ＋プロジェクトフォルダ（`folder` あれば配下も）。
    /// size＋hash 完全一致は自動付け替え、他は候補返し
    /// アセットフォルダ作成。`folder` は `assets/` 相対パス
    CreateAssetFolder { folder: String },
    /// アセットの実ファイル／参照ファイルを別フォルダへ移動する。
    MoveAsset {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        folder: String,
    },
    /// アセットの2Dビュー配置座標を更新する。全クライアントへ
    /// 同期され、プロジェクト保存に残ります。
    SetAssetPosition {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        x: f64,
        y: f64,
    },
    /// `assets/` を再スキャンし、ファイルマネージャー側の変更を
    /// 取り込む。
    RescanAssetTree,
    /// アセットフォルダを改名する。`folder` は現在の相対パス、
    /// `new_name` は区切りを含まない新しい名前。既定フォルダ
    /// `imported` とルートは対象外。
    RenameAssetFolder { folder: String, new_name: String },
    /// アセットフォルダを別の親フォルダ配下へ移動する。
    /// `dest_parent` が空ならルート直下。
    MoveAssetFolder { folder: String, dest_parent: String },
    /// アセットフォルダを中身ごと削除する。クリップが参照して
    /// いるアセットが配下にあれば失敗する。外部素材の参照先
    /// そのものは消さない。
    DeleteAssetFolder { folder: String },
    SearchMissingAssets {
        #[with(Map<UuidAsBytes>)]
        asset_id: Option<AssetRef>,
        folder: Option<String>,
    },
    /// 選択クリップをテンプレート（`.esotemplate`）として
    /// アセットフォルダへ保存する。`include_assets` が真なら参照
    /// アセットの実体を付属ディレクトリへコピーし、偽なら参照の
    /// まま記録する。
    SaveClipTemplate {
        timeline_id: TimelineId,
        clip_ids: Vec<u64>,
        name: String,
        folder: String,
        include_assets: bool,
    },
    /// テンプレートアセットをタイムラインへ展開コピーする。
    /// 相対配置（レイヤー相対・時刻相対）を保ち、`layer_id` /
    /// `position` を基準に置く。undo は履歴1エントリ。
    ExpandClipTemplate {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
        timeline_id: TimelineId,
        layer_id: LayerId,
        position: TimelineTick,
    },
    /// テンプレート形式のペイロード（JSON）をタイムラインへ展開する。
    /// 別プロジェクトからのクリップドラッグ用で、参照アセットは
    /// copy-on-drop（実体を `assets/imported/` へコピーし UUID を
    /// 新規採番）する。undo は履歴1エントリ。
    ExpandClipTemplateData {
        template_json: String,
        timeline_id: TimelineId,
        layer_id: LayerId,
        position: TimelineTick,
    },
    /// 同一プロジェクト内でクリップを別タイムラインへ移す／複写する。
    /// 相対配置を保ち、レイヤーが足りなければ自動追加する。
    /// `move_clips` が真なら送り側から削除する。undo は受け側で
    /// 履歴1エントリ（移動の場合は送り側の削除も別エントリ）。
    TransferClips {
        from_timeline_id: TimelineId,
        to_timeline_id: TimelineId,
        clip_ids: Vec<u64>,
        layer_id: LayerId,
        position: TimelineTick,
        move_clips: bool,
    },
    /// 接続直後の挨拶。最初のフレーム必須。これ以外が先に来たら切断。
    /// `local_token` は同一プロセス内接続の証明。合えば Local 軸＋Host、
    /// 無ければ Remote で参加時デフォルトレベル。合わないトークンは切断。
    Hello { local_token: Option<String> },
    /// 接続のレベル変更（昇格・降格）。ADMIN のみ。
    /// Host への変更と Local 接続の降格は不可。
    SetClientLevel {
        client_id: ClientId,
        level: PermissionLevel,
    },
    /// 参加時デフォルトレベルの変更。ADMIN のみ。
    /// セッション設定の変更で、現在のプロジェクトの「希望」にも書く。
    SetDefaultLevel { level: PermissionLevel },
    /// サーバー権威のプロジェクト設定変更。
    SetProjectSettings { settings: ProjectSettings },
}
