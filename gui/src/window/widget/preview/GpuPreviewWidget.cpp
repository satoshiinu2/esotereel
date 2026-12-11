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
#include <QAction>
#include <QDebug>
#include <QMenu>
#include <QMetaObject>
#include <QPainter>
#include <QPalette>
#include <QThread>
#include <cmath>
#include <iterator>

namespace esotereel::window {
namespace {
constexpr int kRenderIntervalMs = 16;
constexpr qint64 kInitRetryIntervalMs = 1000; // 初期化失敗後、再試行までの待ち時間
constexpr qreal kZoomLevels[] = {0.10, 0.25, 0.50, 0.75, 1.00, 1.50, 2.00, 3.00, 4.00};
// ホイールズームが固定倍率の範囲外に出たときの拡縮の限界。Fit が固定倍率の
// 範囲外（小さい枠を大きなパネルで見る等）のとき、ホイールで何も起きない
// のを避けるためのフォールバックで使う。
constexpr qreal kMinZoomScale = 0.05;
constexpr qreal kMaxZoomScale = 8.00;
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
    if (m_initialized || !isVisible()) {
        return;
    }

    // 失敗直後に16ms周期で再試行し続けないようにする
    if (m_initFailTimer.isValid() && !m_initFailTimer.hasExpired(kInitRetryIntervalMs)) {
        return;
    }

    const QSize target = previewTargetSize();
    if (target.width() == 0 || target.height() == 0) {
        return;
    }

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
            if (w != 0 && h != 0) {
                return QSize(static_cast<int>(w), static_cast<int>(h));
            }
        }
    }

    const qreal dpr = devicePixelRatioF();
    return QSize(qRound(width() * dpr), qRound(height() * dpr));
}

// プレビュー描画サイズ: 基準サイズ（desiredRenderSize）にプレビュー倍率を
// 掛けたもの。エクスポートや最終出力には影響しない。
QSize GpuPreviewWidget::previewTargetSize() {
    const QSize base = desiredRenderSize();
    if (base.width() == 0 || base.height() == 0) {
        return QSize(0, 0);
    }
    return QSize(scaledPreviewDimension(base.width(), m_previewQualityPercent),
                 scaledPreviewDimension(base.height(), m_previewQualityPercent));
}

qreal GpuPreviewWidget::zoomScale() const {
    if (m_currentFrame.isNull()) {
        return 1.0;
    }

    if (m_zoomScale.has_value()) {
        return *m_zoomScale;
    }

    const QSize frameSize = displayFrameSize();
    if (frameSize.width() == 0 || frameSize.height() == 0) {
        return 1.0;
    }

    return std::min(static_cast<qreal>(width()) / frameSize.width(), static_cast<qreal>(height()) / frameSize.height());
}

QSize GpuPreviewWidget::displayFrameSize() const {
    if (m_logicalFrameSize.width() != 0 && m_logicalFrameSize.height() != 0) {
        return m_logicalFrameSize;
    }
    return m_currentFrame.size();
}

QRect GpuPreviewWidget::frameRect() const {
    if (m_currentFrame.isNull()) {
        return QRect();
    }
    const QSize frameSize = displayFrameSize();
    const qreal scale = zoomScale();
    const int w = qMax(1, qRound(frameSize.width() * scale));
    const int h = qMax(1, qRound(frameSize.height() * scale));
    const QPoint center = rect().center() + m_panOffset;
    return QRect(center.x() - w / 2, center.y() - h / 2, w, h);
}

void GpuPreviewWidget::setZoomScale(std::optional<qreal> scale) {
    m_zoomScale = scale;
    if (!scale.has_value()) {
        m_panOffset = QPoint(0, 0);
    }
    clampPan();
    update();
}

void GpuPreviewWidget::zoomStep(int direction) {
    const qreal current = zoomScale();
    std::optional<qreal> next;
    if (direction > 0) {
        for (const qreal level : kZoomLevels) {
            if (level > current) {
                next = level;
                break;
            }
        }
        // Fit の倍率が最大の固定倍率を超えているときは、固定倍率だけでは
        // ホイールで拡大できなくなるので、倍率を少しずつ上げる。
        if (!next.has_value()) {
            next = qMin(current * 1.25, kMaxZoomScale);
        }
    } else {
        for (int i = static_cast<int>(std::size(kZoomLevels)) - 1; i >= 0; --i) {
            if (kZoomLevels[i] < current) {
                next = kZoomLevels[i];
                break;
            }
        }
        // 拡大時と対称に、Fit の倍率が最小の固定倍率を下回っているときは
        // 倍率を少しずつ下げる。
        if (!next.has_value()) {
            next = qMax(current / 1.25, kMinZoomScale);
        }
    }
    if (!next.has_value() || *next == current) {
        return;
    }
    setZoomScale(next);
}

void GpuPreviewWidget::clampPan() {
    if (m_currentFrame.isNull()) {
        m_panOffset = QPoint(0, 0);
        return;
    }
    // 枠がウィジェットから完全に出ないよう、少なくとも 50px は重ねる。
    constexpr int kMinVisiblePx = 50;
    QRect frame = frameRect();
    QPoint offset = m_panOffset;
    if (frame.right() < kMinVisiblePx) {
        offset.rx() += kMinVisiblePx - frame.right();
    }
    if (frame.left() > width() - kMinVisiblePx) {
        offset.rx() -= frame.left() - (width() - kMinVisiblePx);
    }
    if (frame.bottom() < kMinVisiblePx) {
        offset.ry() += kMinVisiblePx - frame.bottom();
    }
    if (frame.top() > height() - kMinVisiblePx) {
        offset.ry() -= frame.top() - (height() - kMinVisiblePx);
    }
    m_panOffset = offset;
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
    clampPan();
    if (!m_initialized) {
        ensureInitialized();
    }
}

void GpuPreviewWidget::wheelEvent(QWheelEvent *event) {
    if (!(event->modifiers() & Qt::ControlModifier)) {
        event->ignore();
        return;
    }
    const int delta = event->angleDelta().y();
    if (delta == 0) {
        event->ignore();
        return;
    }
    zoomStep(delta > 0 ? 1 : -1);
    event->accept();
}

void GpuPreviewWidget::mousePressEvent(QMouseEvent *event) {
    if (event->button() == Qt::LeftButton) {
        // 仮の操作: 左ドラッグはパン専用。プレビュー上のクリップ操作は
        // まだ無いので、ハンドル等が入った時点で見直すこと。
        m_panning = true;
        m_panLastPos = event->pos();
        setCursor(Qt::ClosedHandCursor);
        event->accept();
        return;
    }
    QWidget::mousePressEvent(event);
}

void GpuPreviewWidget::mouseMoveEvent(QMouseEvent *event) {
    if (m_panning) {
        m_panOffset += event->pos() - m_panLastPos;
        m_panLastPos = event->pos();
        clampPan();
        update();
        event->accept();
        return;
    }
    QWidget::mouseMoveEvent(event);
}

void GpuPreviewWidget::mouseReleaseEvent(QMouseEvent *event) {
    if (event->button() == Qt::LeftButton && m_panning) {
        m_panning = false;
        unsetCursor();
        event->accept();
        return;
    }
    QWidget::mouseReleaseEvent(event);
}

void GpuPreviewWidget::mouseDoubleClickEvent(QMouseEvent *event) {
    if (event->button() == Qt::LeftButton) {
        setZoomScale(std::nullopt); // Fit に戻す
        event->accept();
        return;
    }
    QWidget::mouseDoubleClickEvent(event);
}

void GpuPreviewWidget::contextMenuEvent(QContextMenuEvent *event) {
    QMenu menu(this);
    QAction *fitAction = menu.addAction(QStringLiteral("Fit"));
    fitAction->setCheckable(true);
    fitAction->setChecked(!m_zoomScale.has_value());
    connect(fitAction, &QAction::triggered, this, [this] { setZoomScale(std::nullopt); });
    menu.addSeparator();
    for (const qreal scale : kZoomLevels) {
        QAction *action = menu.addAction(QStringLiteral("%1%").arg(qRound(scale * 100)));
        action->setCheckable(true);
        action->setChecked(m_zoomScale.has_value() && *m_zoomScale == scale);
        connect(action, &QAction::triggered, this, [this, scale] { setZoomScale(scale); });
    }
    menu.exec(event->globalPos());
}

void GpuPreviewWidget::refreshPreviewQuality() {
    reloadPreviewQuality();
    if (!m_initialized) {
        return;
    }
    const QSize target = previewTargetSize();
    if (target.width() == 0 || target.height() == 0 ||
        (target.width() == m_renderWidth && target.height() == m_renderHeight)) {
        return;
    }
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
    if (!isVisible()) {
        return; // 非表示中は描画しない
    }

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
        if (desired.width() == 0 || desired.height() == 0) {
            return;
        }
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
    if (m_currentFrame.isNull()) {
        painter.fillRect(rect(), Qt::black);
        return;
    }

    // 枠の外はペーストボード、枠の中だけがプロジェクト解像度の映像。
    // 描画ターゲットは解像度×画質倍率で、ここでは表示だけを拡縮する。
    // ペーストボードは固定の灰色ではなくウィジェットの背景色（palette の
    // Window）にして、周りの UI と馴染ませる。テーマが変わっても追従する。
    painter.fillRect(rect(), palette().color(QPalette::Window));
    painter.setRenderHint(QPainter::SmoothPixmapTransform);
    const QRect frame = frameRect();
    painter.drawImage(frame, m_currentFrame);
    painter.setPen(QPen(palette().color(QPalette::Mid), 1));
    painter.drawRect(frame.adjusted(0, 0, -1, -1));
}

void GpuPreviewWidget::onFrameReady(QImage img) {
    const bool sizeChanged = img.size() != m_currentFrame.size();
    m_currentFrame = img;
    // 枠の論理サイズ（プロジェクト解像度）を覚える。画質設定で描画サイズが
    // 小さくなっても、ズーム%の基準はプロジェクト解像度のままにする。
    const QSize logicalSize = desiredRenderSize();
    const bool logicalChanged = logicalSize != m_logicalFrameSize;
    m_logicalFrameSize = logicalSize;

    // 解像度が変わったらパンが枠を逃がしていないか直す
    if (sizeChanged || logicalChanged) {
        clampPan();
    }

    // paintEventをスケジュール
    update();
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
    // m_initializedはいじらない。単発失敗は次フレームで自然にリトライ
}
} // namespace esotereel::window
