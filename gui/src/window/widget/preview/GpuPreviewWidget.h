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
    /// 描画ターゲットのサイズを返します。フォーカス中のタイムラインの
    /// 解像度が基準で、プロジェクトが無ければウィジェットサイズに
    /// フォールバックします。表示側の拡縮は paintEvent が行うため、
    /// ウィジェットの大きさ自体はターゲットサイズに影響しません。
    QSize desiredRenderSize();
    // SettingsStore から core:preview.quality_percent の実効値を読み直す。
    void reloadPreviewQuality();
    // プレビュー描画サイズ: desiredRenderSize() にプレビュー倍率を掛けたもの。
    QSize previewTargetSize();

    WindowGState *windowState;
    QThread *m_thread;
    GpuRenderWorker *m_worker;
    QTimer *renderTimer;
    QImage m_currentFrame;
    bool m_initialized = false;
    bool m_renderInFlight = false;  // GUIスレッドでのみ読み書きする
    QElapsedTimer m_initFailTimer;  // 初期化失敗後のリトライ間隔制御
    int m_renderWidth = 0;          // ワーカーへ最後に要求したターゲット幅
    int m_renderHeight = 0;         // ワーカーへ最後に要求したターゲット高さ
    // core:preview.quality_percent のキャッシュ（既定 100）。設定変更は
    // refreshPreviewQuality() で読み直す（毎フレームの読み込みはしない）。
    int m_previewQualityPercent = 100;
    // 描画失敗の表示抑制用（同じ失敗を毎フレーム出さない）。
    QElapsedTimer m_frameFailTimer;
    QString m_lastFrameFailure;
};
} // namespace esotereel::window
