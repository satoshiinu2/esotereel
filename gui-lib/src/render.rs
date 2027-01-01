use esotereel_lib::{
    project::ids::TimelineId,
    render::frame::request::request_stream_packets_for_time,
    render::snapshot::RenderSnapshot,
    render::wgpuutil::{OffscreenTarget, SubmissionIndex},
    render::{RenderContext, render_frame_offscreen},
    util::result::{EsotereelError, LockExt},
};

use crate::{error::TypedResult, state::ClientState};

/// C ABI 側が変換に使う型の再エクスポートです。
pub use esotereel_lib::{project::camera::CameraInfo, render::wgpuutil::WGpuUtil};

/// オフスクリーン描画用の WGpuUtil を生成します。
pub fn new_wgpu_util(width: u32, height: u32) -> WGpuUtil {
    log::debug!(
        "wgpu init (offscreen), width: {}, height: {}",
        width,
        height
    );
    WGpuUtil::new(width, height)
}

/// プレビュー描画ターゲット。ダブルバッファ＋非同期読み戻し
/// 描画と読み戻しを重ねる代わり、返るフレームは1つ前（初回は無し）
pub struct PreviewTarget {
    slots: [OffscreenTarget; 2],
    next_slot: usize,
    pending: Option<PendingFrame>,
    pub width: u32,
    pub height: u32,
}

struct PendingFrame {
    slot: usize,
    submission: SubmissionIndex,
}

/// プレビューターゲット生成
pub fn new_preview_target(util: &WGpuUtil, width: u32, height: u32) -> PreviewTarget {
    PreviewTarget {
        slots: [
            OffscreenTarget::new(&util.device, util.format, width, height),
            OffscreenTarget::new(&util.device, util.format, width, height),
        ],
        next_slot: 0,
        pending: None,
        width,
        height,
    }
}

/// readback 済みフレームです。
pub struct RenderedFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// フレーム描画＋前フレームの読み戻し完了
/// 戻り値は1つ前のフレーム（初回・リサイズ直後は None）
pub fn render_frame_to_bytes(
    wgpuutil: &mut WGpuUtil,
    target: &mut PreviewTarget,
    state: &ClientState,
    camera_info: &CameraInfo,
    timeline_id: TimelineId,
    current_frame: i64,
) -> Result<Option<RenderedFrame>, EsotereelError> {
    // 現フレームを空きスロットへ描画・submit、読み戻し開始だけして待たない
    let slot = target.next_slot;
    let submission = render_frame(
        wgpuutil,
        &target.slots[slot],
        state,
        camera_info,
        timeline_id,
        current_frame,
    )?;
    target.slots[slot].start_readback();
    target.next_slot = 1 - slot;
    let previous = target.pending.replace(PendingFrame { slot, submission });

    // 前フレームは描画間隔ぶん進んでいるはず。対象 submission だけ待つ
    let Some(previous) = previous else {
        return Ok(None);
    };
    finish_pending(wgpuutil, target, previous).map(Some)
}

/// 保留中フレームの読み戻し完了だけ行う（新規描画なし）
/// dirty スキップ時に最後の1枚を取り出す用。保留なしは None
pub fn flush_preview_target(
    wgpuutil: &mut WGpuUtil,
    target: &mut PreviewTarget,
) -> Result<Option<RenderedFrame>, EsotereelError> {
    let Some(pending) = target.pending.take() else {
        return Ok(None);
    };
    finish_pending(wgpuutil, target, pending).map(Some)
}

fn finish_pending(
    wgpuutil: &WGpuUtil,
    target: &mut PreviewTarget,
    pending: PendingFrame,
) -> Result<RenderedFrame, EsotereelError> {
    let bytes = target.slots[pending.slot]
        .finish_readback(&wgpuutil.device, pending.submission)
        .map_err(EsotereelError::RenderError)?;
    Ok(RenderedFrame {
        data: bytes,
        width: target.width,
        height: target.height,
    })
}

/// GPUレンダリング（コマンド記録+submit+ネットワーク送信）を実行。
/// Project の read ロックはスナップショット抽出の間だけ保持し、
/// 頂点構築・スクリプト実行・GPU コマンド記録はロック外で行う。
/// readbackは呼び出し側で実行する。
pub fn render_frame(
    wgpuutil: &mut WGpuUtil,
    offscreen: &OffscreenTarget,
    state: &ClientState,
    camera_info: &CameraInfo,
    timeline_id: TimelineId,
    current_frame: i64,
) -> Result<SubmissionIndex, EsotereelError> {
    let snapshot = {
        let project_guard = state.project.read_or_err().typed()?;

        let project = match project_guard.as_ref() {
            Some(project) => Ok(project),
            None => Err(EsotereelError::ProjectNotFound),
        }?;

        let timeline = match project.timeline_ref(timeline_id) {
            Some(tl) => Ok(tl),
            None => Err(EsotereelError::TimelineNotFound(timeline_id)),
        }?;

        RenderSnapshot::capture(project, timeline, current_frame)
    };

    let ctx = RenderContext {
        path_to_stream: &state.stream_state_map,
        streams: &state.stream_players,
        media_fetch_cache: &state.media_fetch_cache,
        text_cache: &state.text_cache,
        plugin_loader: &state.plugin_loader,
        snapshot: &snapshot,
        camera_info,
        current_frame,
    };

    let submission = render_frame_offscreen(wgpuutil, offscreen, &ctx).typed()?;

    // 一時停止プレビューでもメディア初期化/フェッチは実行。
    for request in request_stream_packets_for_time(
        &state.stream_state_map,
        &state.stream_players,
        &state.media_fetch_cache,
    ) {
        state.network.send(&request);
    }

    Ok(submission)
}
