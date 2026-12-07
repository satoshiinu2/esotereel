#pragma once

#include "GpuRenderWorker.h"
#include "window/MainWindow.h"
#include <QElapsedTimer>
#include <QImage>
#include <QResizeEvent>
#include <QShowEvent>
#include <QSize>
#include <QThread>
#include <QTimer>
#include <QWidget>

namespace esotereel::window {
class GpuPreviewWidget : public QWidget {
    Q_OBJECT
  public:
    explicit GpuPreviewWidget(WindowGState *windowState, QWidget *parent = nullptr);
    ~GpuPreviewWidget() override;

    // App Settings でプレビュー画質が変わった後に呼ぶ。設定を読み直し、
    // 倍率が変わっていればオフスクリーンターゲットを作り直す。
    void refreshPreviewQuality();

  protected:
    void paintEvent(QPaintEvent *event) override;
    void resizeEvent(QResizeEvent *event) override;
    void showEvent(QShowEvent *event) override;

  signals:
    void requestInit(int w, int h);
    void requestResize(int w, int h);
    void requestRender(TimelineId timelineId, CameraInfo camera, int64_t currentFrame);

  private slots:
    void onFrameReady(QImage img);
    void onRenderFinished();
    void onInitFailed(QString reason);
    void onFrameFailed(QString reason);

  private:
    void ensureInitialized();
    void triggerRenderFrame();
    // App Settings から preview.quality_percent の実効値を読み直す。
    void reloadPreviewQuality();
    // プレビュー描画サイズ: 基準サイズ（ウィジェット表示サイズ × DPR）に
    // プレビュー倍率を掛けたもの。基準サイズの取得口はここに集約し、
    // プロジェクト解像度が入れば基準サイズだけ差し替えられるようにする。
    QSize previewTargetSize() const;

    WindowGState *windowState;
    QThread *m_thread;
    GpuRenderWorker *m_worker;
    QTimer *renderTimer;
    QImage m_currentFrame;
    bool m_initialized = false;
    bool m_renderInFlight = false;  // GUIスレッドでのみ読み書きする
    QElapsedTimer m_initFailTimer;  // 初期化失敗後のリトライ間隔制御
    // 現在のオフスクリーンターゲットのサイズ（不要な作り直しを避ける）。
    QSize m_targetSize;
    // preview.quality_percent のキャッシュ（既定 100）。設定変更は
    // refreshPreviewQuality() で読み直す（毎フレームの読み込みはしない）。
    int m_previewQualityPercent = 100;
};
} // namespace esotereel::window
