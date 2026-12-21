#include "GpuPreviewWidget.h"
#include "GpuRenderWorker.h"
#include "ffi/SettingsFiles.h"
#include "ffi/ClientState.h"
#include "ffi/Result.h"
#include "ffi/project/Project.h"
#include "ffi/project/Timeline.h"
#include "window/MainWindow.h"
#include "window/widget/timeline/TimelineCanvasWidget.h"
#include "window/widget/timeline/TimelineWidget.h"
#include <QDebug>
#include <QMetaObject>
#include <QPainter>
#include <QMainWindow>
#include <QStatusBar>
#include <QThread>
#include <cmath>

namespace esotereel::window {
namespace {
constexpr int kRenderIntervalMs = 16;
constexpr qint64 kInitRetryIntervalMs = 1000; // 初期化失敗後、再試行までの待ち時間
// preview.quality_percent が取りうる描画倍率。設定値は自由な整数だが、
// 描画サイズは 100% / 50% / 25% のいずれかに寄せる（中途半端な倍率は
// テクスチャ再生成のたびにサイズが変わるのを避けるため）。
constexpr int kPreviewQualityFull = 100;
constexpr int kPreviewQualityHalf = 50;
constexpr int kPreviewQualityQuarter = 25;

// 設定値を最も近い対応倍率に寄せる（範囲外は 1〜100 に丸める）。
int snappedPreviewQualityPercent(int percent) {
    const int clamped = qBound(1, percent, kPreviewQualityFull);
    if (clamped <= (kPreviewQualityQuarter + kPreviewQualityHalf) / 2) {
        return kPreviewQualityQuarter;
    }
    if (clamped <= (kPreviewQualityHalf + kPreviewQualityFull) / 2) {
        return kPreviewQualityHalf;
    }
    return kPreviewQualityFull;
}

int scaledPreviewDimension(int base, int percent) {
    const int snapped = snappedPreviewQualityPercent(percent);
    return qMax(1, (base * snapped + kPreviewQualityFull / 2) / kPreviewQualityFull);
}
} // namespace

GpuPreviewWidget::GpuPreviewWidget(WindowGState *windowState, QWidget *parent)
    : QWidget(parent), windowState(windowState) {
    m_thread = new QThread(this);
    m_worker = new GpuRenderWorker(windowState); // moveToThreadするので親は付けない
    m_worker->moveToThread(m_thread);
    connect(m_thread, &QThread::finished, m_worker, &QObject::deleteLater);
    m_thread->start();

    connect(this, &GpuPreviewWidget::requestInit, m_worker, &GpuRenderWorker::initialize, Qt::QueuedConnection);
    connect(this, &GpuPreviewWidget::requestResize, m_worker, &GpuRenderWorker::resize, Qt::QueuedConnection);
    connect(this, &GpuPreviewWidget::requestRender, m_worker, &GpuRenderWorker::renderFrame, Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::frameReady, this, &GpuPreviewWidget::onFrameReady, Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::renderFinished, this, &GpuPreviewWidget::onRenderFinished,
            Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::initFailed, this, &GpuPreviewWidget::onInitFailed, Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::frameFailed, this, &GpuPreviewWidget::onFrameFailed, Qt::QueuedConnection);

    renderTimer = new QTimer(this);
    connect(renderTimer, &QTimer::timeout, this, &GpuPreviewWidget::triggerRenderFrame);
    renderTimer->start(kRenderIntervalMs);

    // 初期化時の描画サイズに保存済みの画質設定を反映する。
    // 以後の変更は refreshPreviewQuality() で読み直す。
    reloadPreviewQuality();
}

GpuPreviewWidget::~GpuPreviewWidget() {
    renderTimer->stop();

    // 破棄中のウィジェットにワーカーからのシグナルが届かないよう双方向に切断
    disconnect(m_worker, nullptr, this, nullptr);
    disconnect(this, nullptr, m_worker, nullptr);

    // キュー済みの処理が終わった後、ワーカースレッド上でwgpuリソースを確実に解放する
    QMetaObject::invokeMethod(m_worker, &GpuRenderWorker::shutdown, Qt::BlockingQueuedConnection);

    m_thread->quit();
    m_thread->wait(); // finished -> m_worker->deleteLater() がワーカースレッド側で処理される
}

void GpuPreviewWidget::ensureInitialized() {
    if (m_initialized || !isVisible())
        return;

    // 失敗直後に16ms周期で再試行し続けないようにする
    if (m_initFailTimer.isValid() && !m_initFailTimer.hasExpired(kInitRetryIntervalMs))
        return;

    const QSize target = previewTargetSize();
    if (target.width() == 0 || target.height() == 0)
        return;

    m_initialized = true; // 楽観的にtrue、失敗したらonInitFailedで戻す
    m_renderWidth = target.width();
    m_renderHeight = target.height();
    emit requestInit(target.width(), target.height());
}

QSize GpuPreviewWidget::desiredRenderSize() {
    auto projectResult = windowState->state->getProject();
    if (projectResult.isOk()) {
        auto project = std::move(projectResult.unwrap());
        auto focusedTimelineWidget = windowState->focusedTimeline;
        if (project.isValid() && focusedTimelineWidget) {
            auto timeline = project.timelineOf(focusedTimelineWidget->canvas->timelineId);
            const uint32_t w = timeline.resolutionWidth();
            const uint32_t h = timeline.resolutionHeight();
            if (w != 0 && h != 0)
                return QSize(static_cast<int>(w), static_cast<int>(h));
        }
    }

    const qreal dpr = devicePixelRatioF();
    return QSize(qRound(width() * dpr), qRound(height() * dpr));
}

// プレビュー描画サイズ: 基準サイズ（desiredRenderSize）にプレビュー倍率を
// 掛けたもの。エクスポートや最終出力には影響しない。
QSize GpuPreviewWidget::previewTargetSize() {
    const QSize base = desiredRenderSize();
    if (base.width() == 0 || base.height() == 0)
        return QSize(0, 0);
    return QSize(scaledPreviewDimension(base.width(), m_previewQualityPercent),
                 scaledPreviewDimension(base.height(), m_previewQualityPercent));
}

void GpuPreviewWidget::showEvent(QShowEvent *event) {
    QWidget::showEvent(event);
    ensureInitialized();
}

void GpuPreviewWidget::resizeEvent(QResizeEvent *event) {
    QWidget::resizeEvent(event);
    // 描画ターゲットのサイズはタイムライン解像度で決まるため、
    // ウィジェットの大きさが変わっても作り直さない。表示側の拡縮は
    // paintEvent が行う。未初期化なら初期化だけ試みる。
    if (!m_initialized)
        ensureInitialized();
}

void GpuPreviewWidget::refreshPreviewQuality() {
    reloadPreviewQuality();
    if (!m_initialized)
        return;
    const QSize target = previewTargetSize();
    if (target.width() == 0 || target.height() == 0 || (target.width() == m_renderWidth && target.height() == m_renderHeight))
        return;
    m_renderWidth = target.width();
    m_renderHeight = target.height();
    emit requestResize(target.width(), target.height());
}

void GpuPreviewWidget::reloadPreviewQuality() {
    auto result = SettingsFiles::list(windowState->state, 0);
    if (result.isError()) {
        qWarning() << "GpuPreviewWidget: failed to read preview quality:"
                   << QString::fromStdString(*result.getError());
        return;
    }
    for (const SettingEntry &entry : result.unwrap()) {
        if (entry.key != QStringLiteral("core:preview.quality_percent")) {
            continue;
        }
        const std::optional<FieldValue> value =
            entry.effectiveValue.has_value() ? entry.effectiveValue : entry.defaultValue;
        if (value.has_value()) {
            if (const auto percent = value->asInt()) {
                m_previewQualityPercent = static_cast<int>(*percent);
            }
        }
        return;
    }
    qWarning() << "GpuPreviewWidget: core:preview.quality_percent is not declared";
}

void GpuPreviewWidget::triggerRenderFrame() {
    if (!isVisible())
        return; // 非表示中は描画しない

    ensureInitialized();
    if (!m_initialized) {
        return;
    }

    // ワーカーが前のフレームを処理中ならスキップ(キューに溜めない)
    if (m_renderInFlight) {
        return;
    }

    // タイムライン切替や解像度変更でターゲットサイズが変わっていたら
    // 作り直す。このフレームは描かず、次の周期で新しいターゲットで描く。
    const QSize desired = previewTargetSize();
    if (desired.width() != m_renderWidth || desired.height() != m_renderHeight) {
        if (desired.width() == 0 || desired.height() == 0)
            return;
        m_renderWidth = desired.width();
        m_renderHeight = desired.height();
        emit requestResize(desired.width(), desired.height());
        return;
    }

    auto projectResult = windowState->state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "GpuPreviewWidget: getProject failed:" << QString::fromStdString(*err);
        return;
    }
    auto project = std::move(projectResult.unwrap());
    auto focusedTimelineWidget = windowState->focusedTimeline;
    if (!project.isValid() || !focusedTimelineWidget) {
        return;
    }

    TimelineCanvasWidget *canvas = focusedTimelineWidget->canvas;
    if (!canvas || !windowState->camera) {
        return;
    }

    // カメラは値コピーして渡す。ポインタ渡しだとワーカー実行時に
    // 指す先が無効/書き換え中になっている可能性がある。
    const CameraInfo camera = *windowState->camera;
    const int64_t currentFrame = canvas->playhead;

    m_renderInFlight = true;
    emit requestRender(canvas->timelineId, camera, currentFrame);
}

void GpuPreviewWidget::paintEvent(QPaintEvent *event) {
    Q_UNUSED(event);
    QPainter painter(this);
    if (!m_currentFrame.isNull()) {
        painter.drawImage(rect(), m_currentFrame);
    } else {
        painter.fillRect(rect(), Qt::black);
    }
}

void GpuPreviewWidget::onFrameReady(QImage img) {
    m_currentFrame = img;
    update(); // paintEventをスケジュール
}

void GpuPreviewWidget::onRenderFinished() {
    m_renderInFlight = false;
}

void GpuPreviewWidget::onInitFailed(QString reason) {
    qWarning() << "GpuPreviewWidget: init failed:" << reason;
    m_initialized = false;
    m_renderWidth = 0;
    m_renderHeight = 0;
    m_initFailTimer.start(); // この時刻から kInitRetryIntervalMs 後に再試行
}

void GpuPreviewWidget::onFrameFailed(QString reason) {
    qWarning() << "GpuPreviewWidget: frame failed:" << reason;
    // m_initializedはいじらない。単発失敗は次フレームで自然にリトライ。
    // ただし無言にはせず、同じ失敗は5秒に1回だけステータスバーへ出す。
    const bool same = (reason == m_lastFrameFailure);
    if (same && m_frameFailTimer.isValid() && m_frameFailTimer.elapsed() < 5000) {
        return;
    }
    m_lastFrameFailure = reason;
    m_frameFailTimer.restart();
    if (auto *mainWindow = qobject_cast<QMainWindow *>(window())) {
        mainWindow->statusBar()->showMessage(tr("Preview render failed: %1").arg(reason), 5000);
    }
}
} // namespace esotereel::window
