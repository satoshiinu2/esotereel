use crate::plugin::property::{PropertyKey, PropertyPath, value::FieldValue};
use std::collections::HashMap;

use rkyv::{Archive, CheckBytes, Deserialize, Serialize, bytecheck};

use crate::{
    plugin::NamespacedID,
    project::{
        Resolution, TimelineTick,
        clip::{ClipBindingValue, ShaderStackEntry},
        ids::{ClipId, LayerFolderId, LayerId},
    },
};

/// クリップ移動のコンテキストです。
///
/// `base_position`/`base_duration` はクライアントが認識している現在の値で、
/// ステールネス（古い状態に基づく操作）検出に使用されます。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
#[archive_attr(derive(CheckBytes))]
pub struct ClipMoveCtx {
    pub clip_id: ClipId,
    /// クライアントが認識している現在位置（ステールネス検出用）
    pub base_position: TimelineTick,
    /// クライアントが認識している現在長さ（ステールネス検出用）
    pub base_duration: TimelineTick,
    pub new_position: TimelineTick,
    pub new_duration: TimelineTick,
    pub new_layer_id: LayerId,
}

/// クリップ移動の履歴コンテキストです。Undo/Redo で使用します。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
#[archive_attr(derive(CheckBytes))]
pub struct ClipMoveHistoryCtx {
    pub clip_id: ClipId,
    pub old_position: TimelineTick,
    pub old_duration: TimelineTick,
    pub old_layer_id: LayerId,
    pub new_position: TimelineTick,
    pub new_duration: TimelineTick,
    pub new_layer_id: LayerId,
}

/// クリップリサイズのコンテキストです。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
#[archive_attr(derive(CheckBytes))]
pub struct ClipResizeCtx {
    pub clip_id: ClipId,
    pub left_edge: bool,
    /// クライアントが認識している現在位置（ステールネス検出用）
    pub base_position: TimelineTick,
    /// クライアントが認識している現在長さ（ステールネス検出用）
    pub base_duration: TimelineTick,
    pub new_position: TimelineTick,
    pub new_duration: TimelineTick,
}

/// クリップリサイズの履歴コンテキストです。Undo/Redo で使用します。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
#[archive_attr(derive(CheckBytes))]
pub struct ClipResizeHistoryCtx {
    pub clip_id: ClipId,
    pub left_edge: bool,
    pub old_position: TimelineTick,
    pub old_duration: TimelineTick,
    pub new_position: TimelineTick,
    pub new_duration: TimelineTick,
    /// サーバーが計算した位置変化量（リモート適用・競合検出用）
    pub position_delta: TimelineTick,
    /// サーバーが計算した長さ変化量（リモート適用・競合検出用）
    pub duration_delta: TimelineTick,
}

/// クリップ分割のコンテキストです。
///
/// `split_position` は分割位置（絶対ティック）で、クリップの内側
/// （開始位置より後、終了位置より前）でなければなりません。
/// `base_position`/`base_duration` はステールネス検出用です。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
#[archive_attr(derive(CheckBytes))]
pub struct ClipSplitCtx {
    pub clip_id: ClipId,
    /// クライアントが認識している現在位置（ステールネス検出用）
    pub base_position: TimelineTick,
    /// クライアントが認識している現在長さ（ステールネス検出用）
    pub base_duration: TimelineTick,
    pub split_position: TimelineTick,
}

/// クリップ分割の履歴コンテキストです。Undo/Redo で使用します。
///
/// 左半分は元の `clip_id` のまま長さだけが縮み、右半分は新しい
/// `right_clip_id` で同じレイヤー・同じ種別として追加されます。
/// `right_properties` は実行時に確定します（移動通知で追随した
/// `source_offset` 等を含む最終値）。Redo ではこの値をそのまま
/// 再利用し、追随を二重に適用しません。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
#[archive_attr(derive(CheckBytes))]
pub struct ClipSplitHistoryCtx {
    pub clip_id: ClipId,
    /// 右半分の ID。実行時に確定し、Redo でも同じ ID を使います。
    pub right_clip_id: Option<ClipId>,
    pub layer_id: LayerId,
    pub old_position: TimelineTick,
    pub old_duration: TimelineTick,
    pub split_position: TimelineTick,
    pub kind_id: NamespacedID,
    /// 分割前のプロパティ。右半分の初期値の元になります。
    pub original_properties: HashMap<PropertyKey, ClipBindingValue>,
    /// 右半分の最終プロパティ。未実行の間は `None` です。
    pub right_properties: Option<HashMap<PropertyKey, ClipBindingValue>>,
    /// 左右で共有するシェーダスタック（分割前の値）。
    pub shader_stack: Vec<ShaderStackEntry>,
}

impl ClipSplitHistoryCtx {
    /// 分割後の左半分の長さを返します。
    pub fn left_duration(&self) -> TimelineTick {
        self.split_position - self.old_position
    }

    /// 分割後の右半分の長さを返します。
    pub fn right_duration(&self) -> TimelineTick {
        self.old_duration - self.left_duration()
    }

    /// 分割位置が元のクリップの内側にあるか検証します。
    pub fn validate_split_position(&self) -> anyhow::Result<()> {
        let end = self.old_position.checked_add(self.old_duration).ok_or_else(|| {
            anyhow::anyhow!(crate::util::result::EsotereelError::InvalidInput(format!(
                "clip {} end position overflows",
                self.clip_id
            )))
        })?;
        if self.split_position <= self.old_position || self.split_position >= end {
            anyhow::bail!(crate::util::result::EsotereelError::InvalidInput(format!(
                "split position {} is not inside clip {} ({}..{})",
                self.split_position, self.clip_id, self.old_position, end
            )));
        }
        Ok(())
    }
}

/// タイムライン操作のコマンドリクエストです。
///
/// クライアントからサーバーへ送られ、`Request::Command` でバッチ処理されます。
/// 各バリアントは「どのような編集を行うか」を表現し、サーバー側で
/// 重複チェックやステールネス検出を行った上で適用します。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
#[archive_attr(derive(CheckBytes))]
pub enum CommandRequest {
    /// 複数クリップを一括移動します。
    ClipsMove { clips: Vec<ClipMoveCtx> },
    /// 複数クリップを一括リサイズします。
    ClipsResize { clips: Vec<ClipResizeCtx> },
    /// 複数クリップをそれぞれの分割位置で一括分割します。
    /// GUI は選択中クリップだけを渡しますが、全レイヤー一括分割も
    /// 対象を列挙すれば同じコマンドで表現できます。
    ClipsSplit { clips: Vec<ClipSplitCtx> },
    /// 新しいクリップを追加します。
    AddClip {
        layer_id: LayerId,
        position: TimelineTick,
        duration: TimelineTick,

        kind_id: NamespacedID,
        properties: HashMap<PropertyKey, ClipBindingValue>,
        shader_stack: Vec<ShaderStackEntry>,
        drop_source_path: Option<String>,
    },
    /// 新しいレイヤーを追加します。
    AddLayer {
        parent_folder_id: Option<LayerFolderId>,
        insert_index: Option<usize>,
        name: String,
    },
    /// 新しいフォルダーを追加します。
    AddFolder {
        parent_folder_id: Option<LayerFolderId>,
        insert_index: Option<usize>,
        name: String,
    },
    /// クリッププロパティの値を設定します。
    SetClipPropertyValue {
        clip_id: ClipId,
        key: PropertyPath,
        value: ClipBindingValue,
    },
    /// シェーダスタックエントリの固有プロパティの値を設定します。
    /// `key` はシェーダ定義側で宣言されたローカルキーです。
    SetShaderStackPropertyValue {
        clip_id: ClipId,
        stack_index: u32,
        key: String,
        value: FieldValue,
    },
    /// クリップのシェーダスタックを丸ごと差し替えます。
    SetClipShaderStack {
        clip_id: ClipId,
        stack: Vec<ShaderStackEntry>,
    },
    /// タイムラインの解像度を設定します。
    SetTimelineResolution { width: u32, height: u32 },
    /// 複数クリップを削除します。
    RemoveClips { clip_ids: Vec<ClipId> },
}

/// コマンドの履歴エントリです。Undo/Redo で使用します。
#[derive(Archive, Deserialize, Serialize, Debug, Clone)]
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
pub enum CommandHistory {
    /// クリップ移動の履歴。
    ClipsMove { clips: Vec<ClipMoveHistoryCtx> },
    /// クリップリサイズの履歴。
    ClipsResize { clips: Vec<ClipResizeHistoryCtx> },
    /// クリップ分割の履歴。1エントリで左右両方の変更を戻します。
    ClipsSplit { clips: Vec<ClipSplitHistoryCtx> },
    /// クリップ追加の履歴。
    AddClip {
        clip_id: Option<ClipId>,
        layer_id: LayerId,
        position: TimelineTick,
        duration: TimelineTick,

        kind_id: NamespacedID,
        properties: HashMap<PropertyKey, ClipBindingValue>,
        shader_stack: Vec<ShaderStackEntry>,
        drop_source_path: Option<String>,
    },
    /// 複数操作を履歴1エントリにまとめたもの（テンプレート展開等）。
    /// 実行は先頭から、Undo は末尾から逆順に適用します。
    Batch {
        #[omit_bounds]
        #[archive_attr(omit_bounds)]
        entries: Vec<CommandHistory>,
    },
    /// レイヤー追加の履歴。
    AddLayer {
        layer_id: Option<LayerId>,
        parent_layer_id: Option<LayerId>,
        insert_index: Option<usize>,
        name: String,
    },
    /// フォルダー追加の履歴。
    AddFolder {
        folder_id: Option<LayerFolderId>,
        parent_layer_id: Option<LayerId>,
        insert_index: Option<usize>,
        name: String,
    },
    /// プロパティ値変更の履歴。
    SetClipPropertyValue {
        clip_id: ClipId,
        key: PropertyPath,
        old_value: ClipBindingValue,
        new_value: ClipBindingValue,
    },
    /// シェーダスタックプロパティ値変更の履歴。
    /// `old_value` が `None` の場合は未設定（= シェーダ定義のデフォルト）でした。
    SetShaderStackPropertyValue {
        clip_id: ClipId,
        stack_index: u32,
        key: String,
        old_value: Option<FieldValue>,
        new_value: FieldValue,
    },
    /// シェーダスタック差し替えの履歴。
    SetClipShaderStack {
        clip_id: ClipId,
        old_stack: Vec<ShaderStackEntry>,
        new_stack: Vec<ShaderStackEntry>,
    },
    /// クリップ削除の履歴。Undo で同じ ID・配置・内容へ戻します。
    RemoveClip {
        clip_id: ClipId,
        layer_id: LayerId,
        position: TimelineTick,
        duration: TimelineTick,
        kind_id: NamespacedID,
        properties: HashMap<PropertyKey, ClipBindingValue>,
        shader_stack: Vec<ShaderStackEntry>,
    },
    /// タイムライン解像度変更の履歴。
    SetTimelineResolution {
        old_resolution: Resolution,
        new_resolution: Resolution,
    },
}
