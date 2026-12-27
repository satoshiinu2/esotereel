#pragma once

#include "GpuRenderWorker.h"
#include "window/MainWindow.h"
#include <QContextMenuEvent>
#include <QElapsedTimer>
#include <QImage>
#include <QMouseEvent>
#include <QPoint>
#include <QResizeEvent>
#include <QShowEvent>
#include <QSize>
#include <QThread>
#include <QTimer>
#include <QWheelEvent>
#include <QWidget>
#include <cstdint>
#include <optional>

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
    void wheelEvent(QWheelEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void mouseDoubleClickEvent(QMouseEvent *event) override;
    void contextMenuEvent(QContextMenuEvent *event) override;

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
    /// 描画ターゲットサイズ。基準はフォーカス中タイムライン解像度、
    /// プロジェクト無しはウィジェットサイズへフォールバック
    /// 表示拡縮は paintEvent 側、ウィジェット寸法は無関係
    QSize desiredRenderSize();
    // SettingsStore から core:preview.quality の実効値を読み直す。
    void reloadPreviewQuality();
    // プレビュー描画サイズ: desiredRenderSize() にプレビュー倍率を掛けたもの。
    QSize previewTargetSize();
    /// m_currentFrame の描画矩形。アスペクト比維持、
    /// Fit は収まる最大、固定倍率はプロジェクト解像度のその割合
    /// 枠外はペーストボード、ターゲットは解像度×画質倍率
    QRect frameRect() const;
    /// 枠の論理サイズ（プロジェクト解像度）。ズーム%基準は
    /// 画質で描画が小さくなってもこちら。不明時は描画フレーム寸法
    QSize displayFrameSize() const;
    /// 現在のズーム倍率。Fit 時は収まる倍率
    qreal zoomScale() const;
    /// ズーム設定。std::nullopt は Fit、パンは中央へ
    void setZoomScale(std::optional<qreal> scale);
    /// ホイール量でズーム倍率を連続変更
    /// factor > 1 は拡大、< 1 は縮小
    void zoomByFactor(qreal factor);
    /// パン範囲制限（枠がウィジェット外へ逃げない範囲）
    void clampPan();

    WindowGState *windowState;
    QThread *m_thread;
    GpuRenderWorker *m_worker;
    QTimer *renderTimer;
    QImage m_currentFrame;
    bool m_initialized = false;
    bool m_renderInFlight = false;          // GUIスレッドでのみ読み書きする
    QElapsedTimer m_initFailTimer;          // 初期化失敗後のリトライ間隔制御
    uint32_t m_renderWidth = 0;             // ワーカーへ最後に要求したターゲット幅
    uint32_t m_renderHeight = 0;            // ワーカーへ最後に要求したターゲット高さ
    // core:preview.quality のキャッシュ（既定 100）。設定変更は
    // refreshPreviewQuality() で読み直す（毎フレームの読み込みはしない）。
    int m_previewQualityPercent = 100;
    // 描画失敗の表示抑制用（同じ失敗を毎フレーム出さない）。
    QElapsedTimer m_frameFailTimer;
    QString m_lastFrameFailure;
    std::optional<qreal> m_zoomScale; // 表示倍率。値なしは Fit
    QPoint m_panOffset;                     // 枠の中心の、ウィジェット中心からのずれ
    bool m_panning = false;                 // 左ドラッグでパンの最中
    QPoint m_panLastPos;                    // パン中の前回のマウス位置
    QSize m_logicalFrameSize; // 枠の論理サイズ（プロジェクト解像度）。空なら未取得
};
} // namespace esotereel::window
