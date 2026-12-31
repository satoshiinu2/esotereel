use std::ops::Range;

use rkyv::{Archive, CheckBytes, Deserialize, Serialize, bytecheck};

use crate::permissions::{ClientInfo, PermissionLevel};
use crate::plugin::property::PropertyKey;
use crate::project::{
    Clip, ProjectSettings, TimelineTick,
    asset::AssetEntry,
    autosave::AutosaveGeneration,
    clip::ClipBindingValue,
    ids::{AssetRef, ClientId, ClipId, LayerFolderId, LayerId, ResourceId, TimelineId},
    layer::LayerMeta,
    layer_outline::{Meta, OutlineNode},
    save::{ProjectVersion, VersionStatus},
    timeline::TimelineMeta,
};
use crate::util::result::EsotereelError;
use crate::util::rkyv_with::UuidAsBytes;

/// 開いているプロジェクト全体のメタ情報。
/// `project_id` はクライアント側 project 層設定の識別子。
#[derive(Archive, Deserialize, Serialize, Clone)]
#[archive_attr(derive(CheckBytes))]
pub struct ProjectMeta {
    pub project_id: String,
    pub settings: ProjectSettings,
    pub timelines: Vec<TimelineMeta>,
}

/// サーバー→クライアントのレスポンス。rkyv＋serde 両対応
#[derive(Archive, Deserialize, Serialize)]
#[archive_attr(derive(CheckBytes))]
pub enum Response {
    /// 接続テスト用レスポンス。
    Test,
    /// 現在のプロジェクト状態。プロジェクト未開始なら `None`。
    ProjectState(Option<ProjectMeta>),
    /// サーバー権威のプロジェクト設定変更。
    ProjectSettingsChanged { settings: ProjectSettings },
    /// クリップの更新。
    UpdateClip {
        timeline_id: TimelineId,
        clips: Vec<(LayerId, Clip)>,
    },
    /// クリッププロパティの更新。
    UpdateClipProperty {
        timeline_id: TimelineId,
        clip_id: ClipId,
        key: PropertyKey,
        value: ClipBindingValue,
    },
    /// クリップの削除。
    RemoveClip {
        timeline_id: TimelineId,
        clip_ids: Vec<(LayerId, ClipId)>,
    },
    /// コマンドが拒否された場合の応答。現在のクリップ状態を含む。
    CommandRejected {
        timeline_id: TimelineId,
        clip_id: ClipId,
        current_position: TimelineTick,
        current_duration: TimelineTick,
        current_layer_id: LayerId,
    },
    /// Asset の参照登録またはアップロードが完了しました。
    AssetImported {
        #[with(UuidAsBytes)]
        asset_id: AssetRef,
    },
    /// 処理が失敗しました。
    Failed { error: EsotereelError },
    /// レイヤーの更新。
    UpdateLayer {
        timeline_id: TimelineId,
        layers: Vec<LayerMeta>,
    },
    /// タイムラインの解像度の更新。
    UpdateTimelineResolution {
        timeline_id: TimelineId,
        width: u32,
        height: u32,
    },
    /// レイヤーの削除。
    RemoveLayer {
        timeline_id: TimelineId,
        layer_ids: Vec<LayerId>,
    },
    /// アウトライン（レイヤーフォルダーと子ノード）の更新。
    UpdateOutline {
        timeline_id: TimelineId,
        folders: Vec<(LayerFolderId, Meta)>,
        children: Vec<(Option<LayerFolderId>, Vec<OutlineNode>)>, // コンテナごとの並びまるごと
    },
    /// フォルダーの削除。
    Removes {
        timeline_id: TimelineId,
        folder_ids: Vec<LayerFolderId>,
    },
    /// ストリームのメタデータ（コーデック、解像度、時間基準など）。
    StreamMetadata {
        path: String,
        resource_id: ResourceId,
        codec_id: u16,
        width: u32,
        height: u32,
        time_base: f64,
        extradata: Vec<u8>,
    },
    /// ストリームデータのチャンク（パケット）。
    StreamData {
        resource_id: ResourceId,
        data: Vec<u8>,
        pts: Option<i64>,
        dts: Option<i64>,
        is_key: bool,
        discontinuous: bool,
        generation: u64,
    },
    /// ストリームデータ取得の終了通知。
    StreamDataEnd {
        resource_id: ResourceId,
        fetched_ranges: Vec<Range<f64>>,
        generation: u64,
    },
    /// デバッグ用：プロジェクト構造（オプションの文字列）。
    DebugProjectStruct(Option<String>),
    /// プロジェクトフォルダの事前確認結果（バージョン判定）。
    ProjectInspected {
        path: String,
        version: ProjectVersion,
        status: VersionStatus,
        project_id: String,
    },
    /// プロジェクトフォルダを開いた結果。メタ情報と kind 表は
    /// 別途 `ProjectState` / `KindTableSync` で届く。
    ProjectOpened {
        path: String,
        version: ProjectVersion,
        status: VersionStatus,
        /// プロジェクトの「希望」参加時デフォルト。現在のセッション
        /// 設定と違う場合だけ入る。ホストが確認して採用するか決める。
        desired_default_level: Option<PermissionLevel>,
    },
    /// プロジェクトを保存した先のフォルダ。
    ProjectSaved { path: String },
    /// kind 表の全量配信（プロジェクト開始時）。インデックスが連番。
    KindTableSync { entries: Vec<String> },
    /// kind 表への追加採番の配信。`start` が先頭エントリの連番。
    KindTableAppended { start: u32, entries: Vec<String> },
    /// オートセーブ世代の一覧。
    AutosaveGenerations {
        generations: Vec<AutosaveGeneration>,
    },
    /// オートセーブ世代から復元して開いた通知。メタ情報と kind 表は
    /// 別途届く。
    AutosaveRestored { generation_id: String },
    /// アセット表全量配信（開始時、表示順そのまま）。`in_use` は参照中
    /// アセット ID 集合（走査が要るためエントリ本体と別載せ）
    AssetTableSync {
        entries: Vec<AssetEntry>,
        in_use: Vec<AssetRef>,
        /// フォルダツリー（`assets/` からの相対パスの集合）。
        /// 空フォルダも含みます。
        folders: Vec<String>,
    },
    /// アセット表への増分配信。`upserts` は新規・変更分、
    /// `in_use` は `upserts` のうち使用中のものの ID 集合、
    /// `removed` は削除されたアセット ID です。
    AssetTableUpdated {
        upserts: Vec<AssetEntry>,
        in_use: Vec<AssetRef>,
        removed: Vec<AssetRef>,
        /// フォルダツリーの全量です（差分ではなく置き換え）。
        folders: Vec<String>,
    },
    /// アセットツリーのスキャン・移行で起きた、ユーザーへ知らせる
    /// 出来事です（UUID 重複の振り直し、読めない参照ファイル、
    /// 再発見での付け替えなど）。全クライアントへ配ります。
    AssetTreeNotices { notices: Vec<String> },
    /// 欠落アセット再発見検索の結果（要求したクライアント宛て）。
    AssetSearchResult { outcomes: Vec<AssetSearchOutcome> },
    /// セッション終了。再同期不可の不整合・プロトコル違反時に送って切断。
    /// クライアントは操作不可にして理由表示
    SessionEnded { error: EsotereelError },
    /// `Hello` への応答。自分の接続 ID と確定したレベル。
    HelloAck {
        client_id: ClientId,
        level: PermissionLevel,
        is_local: bool,
    },
    /// 接続一覧。ADMIN 持ちへだけ送る（参加・離脱・レベル変更時）。
    ClientList { clients: Vec<ClientInfo> },
    /// 自分のレベルが変わった通知。昇格・降格された側へ送る。
    LevelChanged { level: PermissionLevel },
}

/// 再発見検索の1アセット分の結果です。
#[derive(Archive, Deserialize, Serialize)]
#[archive_attr(derive(CheckBytes))]
pub struct AssetSearchOutcome {
    pub asset_id: AssetRef,
    pub status: AssetSearchStatus,
}

#[derive(Archive, Deserialize, Serialize)]
#[archive_attr(derive(CheckBytes))]
pub enum AssetSearchStatus {
    /// size と hash の完全一致で自動付け替え済みです。
    /// `also_found` は同じ内容の他のコピー（複数一致した場合）。
    Relinked {
        path: String,
        also_found: Vec<String>,
    },
    /// 同一ファイルとは証明できない候補です。ユーザーが選んで
    /// 通常の Relink で付け替えます。
    Candidates { paths: Vec<String> },
    /// 候補が見つかりませんでした。
    NotFound,
}

#[cfg(test)]
#[path = "../tests/unit/responses_tests.rs"]
mod tests;
