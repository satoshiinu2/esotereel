#include "GpuRenderWorker.h"
#include "ffi/Array.h"
#include "ffi/ClientState.h"
#include "ffi/Result.h"
#include "ffi/project/Timeline.h"
#include <QScopeGuard>

namespace esotereel::window {

using FrameRenderResult = esotereel_gui_helper::FrameRenderResult;

void GpuRenderWorker::releasePreviewTarget() {
    if (preview_target_ptr) {
        esotereel_gui_helper::preview_target_drop(preview_target_ptr);
        preview_target_ptr = nullptr;
    }
}

void GpuRenderWorker::releaseWgpu() {
    // PreviewTargetはWGpuUtilに依存するので先に落とす
    releasePreviewTarget();
    if (wgpuutil_ptr) {
        esotereel_gui_helper::wgpuutil_drop(wgpuutil_ptr);
        wgpuutil_ptr = nullptr;
    }
}

void GpuRenderWorker::initialize(int w, int h) {
    if (wgpuutil_ptr || w == 0 || h == 0)
        return;

    // Rust側 wgpuutil_new(width, height) -> *mut WGpuUtil のFFI呼び出し
    auto result = Result(esotereel_gui_helper::wgpuutil_new(w, h));
    if (!result.isOk()) {
        auto err = result.getError();
        qWarning() << "GpuRenderWorker: wgpuutil_new failed:" << QString::fromStdString(*err);
        emit initFailed("failed to init wgpuutil");
        return;
    }
    wgpuutil_ptr = result.unwrap();

    // PreviewTargetも同時に作る
    auto result2 = Result(esotereel_gui_helper::preview_target_new(wgpuutil_ptr, w, h));
    if (!result2.isOk()) {
        auto err = result2.getError();
        qWarning() << "GpuRenderWorker: preview_target_new failed:" << QString::fromStdString(*err);
        // 中途半端な状態を残さない。残すと再試行時に「wgpuutil_ptr有り」で
        // 早期returnしてしまい、preview targetが永久に作られなくなる。
        releaseWgpu();
        emit initFailed("failed to init preview target");
        return;
    }
    preview_target_ptr = result2.unwrap();
}

void GpuRenderWorker::resize(int w, int h) {
    if (!wgpuutil_ptr || w == 0 || h == 0)
        return;

    // PreviewTargetを作り直す(サイズ変更のたびに再生成)
    releasePreviewTarget();
    auto result = Result(esotereel_gui_helper::preview_target_new(wgpuutil_ptr, w, h));
    if (!result.isOk()) {
        auto err = result.getError();
        qWarning() << "GpuRenderWorker: preview_target_new failed on resize:" << QString::fromStdString(*err);
        emit frameFailed("failed to resize preview target");
        return;
    }
    preview_target_ptr = result.unwrap();
}

void GpuRenderWorker::renderFrame(TimelineId timelineId, CameraInfo camera, int64_t currentFrame) {
    // どの経路で抜けても必ず通知する(GUI側がin-flightフラグを下ろせるように)
    const auto finish = qScopeGuard([this] { emit renderFinished(); });

    if (!wgpuutil_ptr || !preview_target_ptr)
        return;

    if (!windowState->state || !windowState->state->isValid()) {
        emit frameFailed("invalid client state");
        return;
    }

    const esotereel_gui_helper::ClientStateHandle *raw_network = *windowState->state;

    auto result = Result(esotereel_gui_helper::wgpuutil_render_frame_offscreen(wgpuutil_ptr, preview_target_ptr, raw_network,
                                                                               &camera, timelineId, currentFrame));

    if (result.isOk()) {
        emitFrameResult(result.unwrap());
    } else {
        auto err = result.getError();
        qWarning() << "GpuRenderWorker: render frame failed:" << QString::fromStdString(*err);
        emit frameFailed(QString::fromStdString(*err));
    }
}

void GpuRenderWorker::flushFrame() {
    const auto finish = qScopeGuard([this] { emit renderFinished(); });

    if (!wgpuutil_ptr || !preview_target_ptr) {
        return;
    }

    auto result = Result(esotereel_gui_helper::preview_target_flush(wgpuutil_ptr, preview_target_ptr));
    if (result.isOk()) {
        emitFrameResult(result.unwrap());
    } else {
        auto err = result.getError();
        qWarning() << "GpuRenderWorker: flush failed:" << QString::fromStdString(*err);
        emit frameFailed(QString::fromStdString(*err));
    }
}

void GpuRenderWorker::emitFrameResult(FrameRenderResult unwrap) {
    // 非同期読み戻し: 前フレーム無し（初回・flush 済み）
    if (!unwrap.has_frame) {
        Array::free(unwrap.data);
        return;
    }
    // Defensive check: ensure the buffer size matches expected size
    const size_t expected_size = static_cast<size_t>(unwrap.width) * unwrap.height * 4;
    if (unwrap.data.ptr == nullptr || Array::size(unwrap.data) != expected_size) {
        Array::free(unwrap.data);
        emit frameFailed("invalid frame buffer dimensions");
        return;
    }
    // Rust バッファの所有権を QImage へ移転（全画素コピー回避）
    // 解放は QImage の cleanup で FfiArray の free_fn 経由
    auto *owned = new FfiArray<uint8_t>(unwrap.data);
    QImage img(owned->ptr, static_cast<int>(unwrap.width), static_cast<int>(unwrap.height),
               static_cast<int>(unwrap.width * 4), QImage::Format_RGBA8888,
               [](void *info) {
                   auto *array = static_cast<FfiArray<uint8_t> *>(info);
                   Array::free(*array);
                   delete array;
               },
               owned);
    emit frameReady(img);
}

void GpuRenderWorker::shutdown() {
    releaseWgpu();
}

GpuRenderWorker::~GpuRenderWorker() {
    releaseWgpu();
}

} // namespace esotereel::window