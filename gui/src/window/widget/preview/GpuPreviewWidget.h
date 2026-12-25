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
    /// 描画ターゲットのサイズを返します。フォーカス中のタイムラインの
    /// 解像度が基準で、プロジェクトが無ければウィジェットサイズに
    /// フォールバックします。表示側の拡縮は paintEvent が行うため、
    /// ウィジェットの大きさ自体はターゲットサイズに影響しません。
    QSize desiredRenderSize();
    // SettingsStore から core:preview.quality の実効値を読み直す。
    void reloadPreviewQuality();
    // プレビュー描画サイズ: desiredRenderSize() にプレビュー倍率を掛けたもの。
    QSize previewTargetSize();
    /// 現在のフレーム（m_currentFrame）をウィジェット内に描く矩形を返します。
    /// アスペクト比は維持し、ズームが Fit ならウィジェットに収まる最大、
    /// 固定倍率ならプロジェクト解像度のその割合の大きさになります。
    /// 枠外はペーストボードで、描画ターゲットは解像度×画質倍率です。
    QRect frameRect() const;
    /// 枠の論理サイズ（プロジェクト解像度）を返します。画質設定で描画
    /// サイズが小さくなっても、ズーム%の基準はプロジェクト解像度のままに
    /// するため、描画フレームのサイズではなくこちらを使います。まだ不明な
    /// ときは描画フレームのサイズにフォールバックします。
    QSize displayFrameSize() const;
    /// 現在のズーム倍率を返します。Fit ならウィジェットに収まる倍率です。
    qreal zoomScale() const;
    /// ズームを設定します。std::nullopt なら Fit で、パンを中央へ戻します。
    void setZoomScale(std::optional<qreal> scale);
    /// ホイールの回転量に応じてズーム倍率を連続的に変えます。
    /// factor > 1 が拡大、< 1 が縮小です。
    void zoomByFactor(qreal factor);
    /// パンが枠をウィジェット外へ逃がさないよう範囲を制限します。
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

    // 前回のレンダー入力。再生ヘッド・カメラ・タイムライン・描画サイズが
    // 前回と変わっていないアイドル時は、wgpu への無駄なフレーム提出を
    // スキップする。
    TimelineId m_lastTimelineId = 0;
    int64_t m_lastPlayhead = -1;
    QSize m_lastRenderSize;
    CameraInfo m_lastCamera{};
    bool m_hasRendered = false;
};
} // namespace esotereel::window
