//! クリップのパネル間ドラッグに関する純粋ロジックと型付き API です。
//!
//! ペイロードはハイブリッドです。送り側プロジェクト ID＋クリップ参照
//! （同一プロジェクトなら参照経路）と、テンプレート形式 JSON
//! （別プロジェクトなら展開経路）を両方持ち、受け側が判断します。
//! テンプレート JSON の生成は GUI 側の MIME 遅延生成から呼ばれ、
//! 同一プロジェクト内ドラッグでは走りません。

use esotereel_lib::{
    project::{
        TimelineTick,
        command::CommandRequest,
        ids::{LayerId, TimelineId},
    },
    requests::Request,
    util::result::{EsotereelError, LockExt},
};

use crate::{error::TypedResult, state::ClientState};

/// ドロップ時の操作種別です。Windows Explorer 方式で決まります。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipDropMode {
    Move,
    Copy,
    Link,
}

/// 修飾キーとプロジェクト境界から操作種別を決めます。
///
/// 既定は同一プロジェクト内が移動、別プロジェクトへはコピーです
/// （境界で反転します）。Ctrl はコピー強制、Shift は移動強制、
/// Alt はリンクです。複数同時押しは Alt > Ctrl > Shift の順で優先します。
pub fn resolve_drop_mode(same_project: bool, ctrl: bool, shift: bool, alt: bool) -> ClipDropMode {
    if alt {
        ClipDropMode::Link
    } else if ctrl {
        ClipDropMode::Copy
    } else if shift {
        ClipDropMode::Move
    } else if same_project {
        ClipDropMode::Move
    } else {
        ClipDropMode::Copy
    }
}

impl ClientState {
    /// 現在のプロジェクト ID（UUID 文字列）。プロジェクトが無ければ空です。
    pub fn project_id(&self) -> Result<String, EsotereelError> {
        let guard = self.common.project.read_or_err().typed()?;
        Ok(guard
            .as_ref()
            .map(|project| project.id().to_string())
            .unwrap_or_default())
    }

    /// 選択クリップをテンプレート形式 JSON へ直列化します。
    /// ドラッグペイロードの遅延生成からだけ呼ばれる想定です。
    pub fn clip_template_json(
        &self,
        timeline_id: TimelineId,
        clip_ids: &[u64],
        name: String,
    ) -> Result<String, EsotereelError> {
        let mut guard = self.common.project.write_or_err().typed()?;
        let project = guard.as_mut().ok_or(EsotereelError::ProjectNotFound)?;
        project
            .clip_template(timeline_id, clip_ids, name)
            .typed()?
            .to_json()
            .typed()
    }

    /// 同一プロジェクト内のタイムライン間移動／複写を要求します。
    pub fn req_transfer_clips(
        &self,
        from_timeline_id: TimelineId,
        to_timeline_id: TimelineId,
        clip_ids: Vec<u64>,
        layer_id: LayerId,
        position: TimelineTick,
        move_clips: bool,
    ) {
        self.network.send(&Request::TransferClips {
            from_timeline_id,
            to_timeline_id,
            clip_ids,
            layer_id,
            position,
            move_clips,
        });
    }

    /// テンプレート形式ペイロードの展開を要求します（copy-on-drop）。
    pub fn req_expand_clip_template_data(
        &self,
        template_json: String,
        timeline_id: TimelineId,
        layer_id: LayerId,
        position: TimelineTick,
    ) {
        self.network.send(&Request::ExpandClipTemplateData {
            template_json,
            timeline_id,
            layer_id,
            position,
        });
    }

    /// クリップ削除を要求します（別プロジェクトへの移動強制で、
    /// 受け側コピー成功後に送り側が消すために使います）。
    pub fn req_remove_clips(&self, timeline_id: TimelineId, clip_ids: Vec<u64>) {
        let mut commands = std::collections::VecDeque::new();
        commands.push_back((timeline_id, CommandRequest::RemoveClips { clip_ids }));
        self.network.send(&Request::Command { commands });
    }
}

#[cfg(test)]
mod tests {
    use super::{ClipDropMode, resolve_drop_mode};

    #[test]
    fn drop_mode_defaults_flip_at_project_boundary() {
        assert_eq!(
            resolve_drop_mode(true, false, false, false),
            ClipDropMode::Move
        );
        assert_eq!(
            resolve_drop_mode(false, false, false, false),
            ClipDropMode::Copy
        );
        assert_eq!(
            resolve_drop_mode(true, true, false, false),
            ClipDropMode::Copy
        );
        assert_eq!(
            resolve_drop_mode(false, false, true, false),
            ClipDropMode::Move
        );
        assert_eq!(
            resolve_drop_mode(true, false, false, true),
            ClipDropMode::Link
        );
        assert_eq!(
            resolve_drop_mode(false, true, true, true),
            ClipDropMode::Link
        );
    }
}
