#include "GpuPreviewWidget.h"
#include "GpuRenderWorker.h"
#include "ffi/ClientState.h"
#include "ffi/Result.h"
#include "ffi/SettingsFiles.h"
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
#include <QMainWindow>
#include <QStatusBar>
#include <QPalette>
#include <QThread>
#include <QtGlobal>
#include <iterator>

namespace esotereel::window {
namespace {
constexpr int kRenderIntervalMs = 16;
constexpr qint64 kInitRetryIntervalMs = 1000; // 初期化失敗後、再試行までの待ち時間
constexpr qreal kZoomLevels[] = {0.10, 0.25, 0.50, 0.75, 1.00, 1.50, 2.00, 3.00, 4.00};
// ホイールズームの拡縮の限界。連続ズームではこの範囲でクランプする。
constexpr qreal kMinZoomScale = 0.05;
constexpr qreal kMaxZoomScale = 8.00;
// core:preview.quality（Full/Half/Quarter）対応の描画倍率 (%)
// 選択肢外は設定検証で弾かれる前提、未知値は nullopt
// 呼び出し元が警告して既定維持
std::optional<int> previewQualityPercent(const std::string &quality) {
    if (quality == "Full") {
        return 100;
    }
    if (quality == "Half") {
        return 50;
    }
    if (quality == "Quarter") {
        return 25;
    }
    return std::nullopt;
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
    connect(this, &GpuPreviewWidget::requestFlush, m_worker, &GpuRenderWorker::flushFrame, Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::frameReady, this, &GpuPreviewWidget::onFrameReady, Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::renderFinished, this, &GpuPreviewWidget::onRenderFinished,
            Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::initFailed, this, &GpuPreviewWidget::onInitFailed, Qt::QueuedConnection);
    connect(m_worker, &GpuRenderWorker::frameFailed, this, &GpuPreviewWidget::onFrameFailed, Qt::QueuedConnection);

    renderTimer = new QTimer(this);
    connect(renderTimer, &QTimer::timeout, this, &GpuPreviewWidget::triggerRenderFrame);
    renderTimer->start(kRenderIntervalMs);

    // 保存済みプレビュー設定を反映。以後の変更は refreshPreviewSettings()
    reloadPreviewSettings();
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

// プレビュー描画サイズ: 基準サイズ × min(画質倍率, 表示必要倍率)
// 表示より大きい画素は描いても捨てるだけ（読み戻し・コピー・paint の無駄）
// エクスポートや最終出力には影響しない
QSize GpuPreviewWidget::previewTargetSize() {
    const QSize base = desiredRenderSize();
    if (base.width() == 0 || base.height() == 0 || width() == 0 || height() == 0) {
        return QSize(0, 0);
    }

    // 表示必要倍率: Fit は収まる倍率、固定ズームはその倍率。DPR 込み
    const qreal displayScale = m_zoomScale.has_value()
                                   ? *m_zoomScale
                                   : std::min(static_cast<qreal>(width()) / base.width(),
                                              static_cast<qreal>(height()) / base.height());
    const qreal qualityScale = m_previewQualityPercent / 100.0;
    qreal scale = std::min(qualityScale, displayScale * devicePixelRatioF());

    // リサイズのたびにターゲットを作り直さないよう倍率を段階化
    // 段階化で画質倍率を超えた分は戻す
    constexpr qreal kScaleStep = 1.0 / 32.0;
    scale = std::min(qualityScale, qCeil(scale / kScaleStep) * kScaleStep);

    auto scaled = [scale](int v) { return qMax(2, qRound(v * scale) / 2 * 2); };
    return QSize(scaled(base.width()), scaled(base.height()));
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

void GpuPreviewWidget::zoomByFactor(qreal factor) {
    const qreal current = zoomScale();
    const qreal next = qBound(kMinZoomScale, current * factor, kMaxZoomScale);
    if (next == current) {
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
    // ターゲット寸法の追随は triggerRenderFrame の周期チェック側
    // ここでは未初期化なら初期化だけ試行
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
    // 1 ノッチ (120) で 1.1 倍。トラックパッドの細かい delta にも比例する
    // ので、固定倍率を一段ずつ跳ぶのではなく連続的にズームする。
    zoomByFactor(std::pow(1.1, delta / 120.0));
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

void GpuPreviewWidget::refreshPreviewSettings() {
    reloadPreviewSettings();
    m_dirty = true;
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

void GpuPreviewWidget::reloadPreviewSettings() {
    auto result = SettingsFiles::list(windowState->state, 0);
    if (result.isError()) {
        qWarning() << "GpuPreviewWidget: failed to read preview settings:" << QString::fromStdString(*result.getError());
        return;
    }
    for (const SettingEntry &entry : result.unwrap()) {
        const std::optional<FieldValue> value =
            entry.effectiveValue.has_value() ? entry.effectiveValue : entry.defaultValue;
        if (!value.has_value()) {
            continue;
        }
        if (entry.key == QStringLiteral("core:preview.quality")) {
            if (const auto quality = value->asEnum()) {
                if (const auto percent = previewQualityPercent(*quality)) {
                    m_previewQualityPercent = *percent;
                } else {
                    qWarning() << "GpuPreviewWidget: unknown preview quality:"
                               << QString::fromStdString(*quality);
                }
            }
        } else if (entry.key == QStringLiteral("core:preview.skip_unchanged_frames")) {
            if (const auto skip = value->asBool()) {
                m_skipUnchanged = *skip;
            }
        }
    }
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
        m_dirty = true;
        m_hasPendingFrame = false; // ターゲット再生成で保留は破棄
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
    const uint64_t generation = windowState->state->previewGeneration();
    const QByteArray cameraBytes(reinterpret_cast<const char *>(&camera),
                                 static_cast<qsizetype>(sizeof(camera)));

    // 変化なしスキップ（設定で無効化可。デバッグ・計測用）
    // キー: タイムライン・フレーム・変化世代・カメラ
    const bool unchanged = m_lastTimelineId.has_value() && *m_lastTimelineId == canvas->timelineId &&
                           m_lastFrame == currentFrame && m_lastGeneration == generation &&
                           m_lastCameraBytes == cameraBytes;
    if (m_skipUnchanged && !m_dirty && unchanged) {
        // 保留中の最後の1枚だけ取り出す
        if (m_hasPendingFrame) {
            m_hasPendingFrame = false;
            m_renderInFlight = true;
            emit requestFlush();
        }
        return;
    }

    m_dirty = false;
    m_lastTimelineId = canvas->timelineId;
    m_lastFrame = currentFrame;
    m_lastGeneration = generation;
    m_lastCameraBytes = cameraBytes;
    m_hasPendingFrame = true;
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

    // 枠外はペーストボード、枠内だけプロジェクト解像度の映像
    // 描画ターゲット寸法は previewTargetSize、ここは表示拡縮だけ
    // ペーストボード色は palette の Window（テーマ追随）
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
    m_dirty = true; // 次周期で再試行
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
