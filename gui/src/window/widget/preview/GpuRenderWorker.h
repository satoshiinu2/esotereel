#pragma once

#include "esotereel_gui_helper.h"
#include "window/MainWindow.h"
#include <QImage>
#include <QObject>
#include <QString>

namespace esotereel::window {
using WGpuUtil = esotereel_gui_helper::WGpuUtil;
using PreviewTarget = esotereel_gui_helper::PreviewTarget;

class GpuRenderWorker : public QObject {
    Q_OBJECT
  public:
    explicit GpuRenderWorker(WindowGState *windowState) : windowState(windowState) {}
    ~GpuRenderWorker() override;

  public slots:
    void initialize(int w, int h);
    void resize(int w, int h);
    // CameraInfoは値渡し(GUIスレッド側のポインタ先に依存しない)
    void renderFrame(TimelineId timelineId, CameraInfo camera, int64_t currentFrame);
    // 保留中フレームの取り出し（新規描画なし、dirty スキップ時用）
    void flushFrame();
    // wgpuリソースをワーカースレッド上で解放する。冪等。
    void shutdown();

  signals:
    void frameReady(QImage img);
    // renderFrameの成功/失敗/スキップに関わらず必ず1回emitされる(GUI側のin-flight解除用)
    void renderFinished();
    void initFailed(QString reason);
    void frameFailed(QString reason);

  private:
    void releasePreviewTarget();
    void releaseWgpu();
    // FrameRenderResult を frameReady / frameFailed へ変換
    void emitFrameResult(esotereel_gui_helper::FrameRenderResult result);

    WindowGState *windowState;
    WGpuUtil *wgpuutil_ptr = nullptr;
    PreviewTarget *preview_target_ptr = nullptr;
};
} // namespace esotereel::window
