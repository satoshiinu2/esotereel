#include "TimelineCanvasWidget.h"
#include "ffi/ClientState.h"
#include "ffi/ClipDrag.h"
#include "ffi/Requests.h"
#include "ffi/project/Clip.h"
#include "ffi/project/CommandQueue.h"
#include "window/widget/assets/AssetsPanel.h"
#include <QMimeData>
#include <tuple>

namespace esotereel::window {
TimelineCanvasWidget::TimelineCanvasWidget(WindowGState &windowState, size_t timelineIdx, QWidget *parent = nullptr)
    : QWidget(parent), windowState(windowState), timelineId(timelineIdx),
      commandQueue(CommandQueue(windowState.state)) {
    hScrollBar = new QScrollBar(Qt::Horizontal, this);
    vScrollBar = new QScrollBar(Qt::Vertical, this);
    setMouseTracking(true); // ホバーでリサイズカーソルを出すため
    setAcceptDrops(true); // 外部ファイルのドラッグドロップを受け付ける
    dragBadge = new ClipDragBadge(this);

    connect(hScrollBar, &QScrollBar::valueChanged, [this](int val) {
        this->scroll.setX(val);
        update();
    });
    connect(vScrollBar, &QScrollBar::valueChanged, [this](int val) {
        this->scroll.setY(val);
        update();
    });

    // 再生用タイマーの設定
    playbackTimer = new QTimer(this);
    connect(playbackTimer, &QTimer::timeout, this, [this]() {
        if (!this->isPlaying)
            return;
        this->advancePlaybackFrame();
    });
}

void TimelineCanvasWidget::advancePlaybackFrame() {
    // TODO(FPS): プロジェクト設定から取得（現状 60 固定）
    const double fps = 60.0;

    // 再生開始時からの経過時間を取得 (ms)
    qint64 elapsedMs = this->playbackElapsedTimer.elapsed();

    // 現在のフレームを算出
    this->playhead = this->playbackStartFrame + static_cast<int64_t>(elapsedMs * fps / 1000.0);

    this->requestFrameFetch();
    update();
}

TimelineCanvasWidget::~TimelineCanvasWidget() = default;

// アセット参照のドロップ（Assets パネルからのドラッグ）を受け付けるか。
// ペイロードは CAssetRef の16バイトそのもの。
bool hasAssetRefDrop(const QMimeData *mimeData) {
    if (!mimeData->hasFormat(QString::fromLatin1(kAssetRefMimeType))) {
        return false;
    }
    return mimeData->data(QString::fromLatin1(kAssetRefMimeType)).size() == 16;
}

void TimelineCanvasWidget::dragEnterEvent(QDragEnterEvent *e) {
    if (clipDragPayloadFromMime(e->mimeData()).has_value()) {
        e->acceptProposedAction();
    } else if (e->mimeData()->hasUrls() || hasAssetRefDrop(e->mimeData())) {
        e->acceptProposedAction();
    } else {
        e->ignore();
    }
}

void TimelineCanvasWidget::dragMoveEvent(QDragMoveEvent *e) {
    if (auto payload = clipDragPayloadFromMime(e->mimeData())) {
        const QString ownProjectId = ClipDrag::projectId(windowState.state).unwrapOr(QString());
        const bool sameProject = !ownProjectId.isEmpty() && payload->projectId == ownProjectId;
        const ClipDropMode mode = ClipDrag::dropMode(
            sameProject, e->modifiers() & Qt::ControlModifier,
            e->modifiers() & Qt::ShiftModifier, e->modifiers() & Qt::AltModifier);
        // 境界反転バッジ: 既定が move→copy に反転する境界を文言で示す。
        dragBadge->showAt(e->position().toPoint(),
                          clipDragBadgeText(mode, sameProject,
                                            static_cast<int>(payload->clipIds.size())));
        if (mode == ClipDropMode::Link) {
            // ミラークリップは現行モデルで未対応（組成クリップの
            // Mirror のみ）。受け付けず、バッジで理由を示す。
            dragBadge->showAt(e->position().toPoint(),
                              QStringLiteral("Link (mirror) is not supported yet"));
            e->ignore();
            return;
        }
        e->setDropAction(mode == ClipDropMode::Move && !sameProject ? Qt::MoveAction
                                                                     : Qt::CopyAction);
        e->accept();
    } else if (e->mimeData()->hasUrls() || hasAssetRefDrop(e->mimeData())) {
        e->acceptProposedAction();
    } else {
        e->ignore();
    }
}

void TimelineCanvasWidget::dragLeaveEvent(QDragLeaveEvent *e) {
    dragBadge->hideBadge();
    QWidget::dragLeaveEvent(e);
}

void TimelineCanvasWidget::dropEvent(QDropEvent *e) {
    dragBadge->hideBadge();
    if (clipDragPayloadFromMime(e->mimeData()).has_value()) {
        if (handleClipDrop(this, e)) {
            // 送り側削除が要る場合（別プロジェクトへの移動強制）だけ
            // Move を返し、それ以外は Copy（送り側は何もしない）。
            const QString ownProjectId =
                ClipDrag::projectId(windowState.state).unwrapOr(QString());
            auto payload = clipDragPayloadFromMime(e->mimeData());
            const bool sameProject =
                payload && !ownProjectId.isEmpty() && payload->projectId == ownProjectId;
            const ClipDropMode mode = ClipDrag::dropMode(
                sameProject, e->modifiers() & Qt::ControlModifier,
                e->modifiers() & Qt::ShiftModifier, e->modifiers() & Qt::AltModifier);
            e->setDropAction(mode == ClipDropMode::Move && !sameProject ? Qt::MoveAction
                                                                         : Qt::CopyAction);
            e->accept();
        } else {
            e->ignore();
        }
    } else if (e->mimeData()->hasUrls()) {
        handleVideoFileDrop(this, e);
        e->acceptProposedAction();
    } else if (hasAssetRefDrop(e->mimeData())) {
        handleAssetDrop(this, e);
        e->acceptProposedAction();
    } else {
        e->ignore();
    }
}

void TimelineCanvasWidget::resizeEvent(QResizeEvent *event) {
    QWidget::resizeEvent(event);

    int sw = SCROLLBAR_SIZE;
    hScrollBar->setGeometry(0, height() - sw, width() - sw, sw);
    vScrollBar->setGeometry(width() - sw, 0, sw, height() - sw);
}

std::tuple<Clip, uint64_t> TimelineCanvasWidget::findClipAt(const Project &project, const QPoint &local) const {
    // 1. ルーラー領域、またはレイヤーラベル領域へのクリックは対象外
    if (local.x() < LABEL_WIDTH || local.y() < RULER_HEIGHT) {
        return std::make_tuple(Clip::Empty(), 0);
    }

    int64_t frame = this->XToFrame(local.x());
    size_t rowIdx = this->YToRow(local.y());

    // 2. 展開済みの階層行情報（RenderRows）を取得

    std::unique_ptr<RenderRows> &rr = this->cachedRows;
    if (!rr) {
        return std::make_tuple(Clip::Empty(), 0);
    }
    auto rows = rr->rows();

    // 範囲チェック（画面上の行インデックスが実際の行数を超えている場合）
    if (rowIdx >= rows.size()) {
        return std::make_tuple(Clip::Empty(), 0);
    }

    const FfiLayerRow &row = rows[rowIdx];
    auto clips = rr->clipsFor(row);

    // 3. 該当行の中にあるクリップから、クリックされたフレームに位置するものを探す
    for (const auto &clipInfo : clips) {
        int64_t clipStart = clipInfo.abs_frame;
        int64_t clipEnd = clipInfo.abs_frame + clipInfo.duration;

        if (frame >= clipStart && frame < clipEnd) {
            auto timeline = project.timelineOf(this->timelineId);
            auto [clip, layerId] = timeline.findClipById(clipInfo.clip_id);

            if (clip.isValid()) {
                return std::make_tuple(clip, layerId);
            }
        }
    }

    return std::make_tuple(Clip::Empty(), 0);
}

Timeline TimelineCanvasWidget::getTimeline(Project &project) {
    return project.isValid() ? project.timelineOf(this->timelineId) : Timeline(nullptr);
}

void TimelineCanvasWidget::togglePlayback() {
    if (isPlaying) {
        playbackTimer->stop();
        isPlaying = false;
    } else {
        this->playbackStartFrame = this->playhead;
        this->playbackElapsedTimer.start();
        this->playbackTimer->start(16); // 約60FPSでUI更新
        this->isPlaying = true;
    }
}

void TimelineCanvasWidget::postRender() {
    this->commandQueue.sendAll();
    this->updateSnapshot();
}

void TimelineCanvasWidget::updateSnapshot() const {
    if (!rowsDirty && cachedRows)
        return;

    // スコープ内でロックを取得し、RenderRowsを構築したら即座にロックを破棄
    {
        auto projectResult = windowState.state->getProject();
        if (projectResult.isError()) {
            auto err = projectResult.getError();
            qWarning() << "TimelineCanvasWidget: getProject failed in updateSnapshot:" << QString::fromStdString(*err);
            return;
        }
        auto project = std::move(projectResult.unwrap());

        cachedRows = std::make_unique<RenderRows>(project, timelineId, openCompositeIds, openFolderIds);
    } // <- ここで Project のデストラクタが走り ReadGuard 解放

    rowsDirty = false;
}

namespace {
// idがidsに含まれていれば取り除き、なければ追加する(開閉トグルの共通処理)。
void toggleId(std::vector<uint64_t> &ids, uint64_t id) {
    auto it = std::find(ids.begin(), ids.end(), id);
    if (it != ids.end()) {
        ids.erase(it);
    } else {
        ids.push_back(id);
    }
}
} // namespace

void TimelineCanvasWidget::toggleComposite(uint64_t clipId) {
    toggleId(openCompositeIds, clipId);
    rowsDirty = true;
    update();
}

void TimelineCanvasWidget::toggleFolder(uint64_t layerId) {
    toggleId(openFolderIds, layerId);
    rowsDirty = true;
    update();
}

// トグルではなく「必ず開く」。フォルダーに新規レイヤーを追加した直後、
// 追加先が見えるように呼ぶ。
void TimelineCanvasWidget::openFolder(uint64_t layerId) {
    if (std::find(openFolderIds.begin(), openFolderIds.end(), layerId) == openFolderIds.end()) {
        openFolderIds.push_back(layerId);
        rowsDirty = true;
        update();
    }
}

// ラベル領域(フォルダーの▶▼部分含む)がクリックされたときの開閉トグル。
// フォルダー行なら true を返し、呼び出し側はドラッグ開始等を行わない。
bool TimelineCanvasWidget::handleFolderLabelClick(const Project &project, const QPoint &local) {
    if (local.x() >= LABEL_WIDTH || local.y() < RULER_HEIGHT) {
        return false;
    }
    if (!project.isValid()) {
        return false;
    }

    std::unique_ptr<RenderRows> &rr = this->cachedRows;
    if (!rr) {
        return false;
    }

    const auto &rows = rr->rows();
    int rowIdx = this->YToRow(local.y());
    if (rowIdx < 0 || static_cast<size_t>(rowIdx) >= rows.size()) {
        return false;
    }

    const FfiLayerRow &row = rows[rowIdx];
    if (row.node_kind != FfiLayerRowKind::Folder) {
        return false;
    }

    this->toggleFolder(row.node_id);
    return true;
}

void TimelineCanvasWidget::markRowsDirty() {
    rowsDirty = true;
    update();
}

void TimelineCanvasWidget::requestFrameFetch() {
    this->fetchPending = true;

    QMetaObject::invokeMethod(this, &TimelineCanvasWidget::processPendingFetch, Qt::QueuedConnection);
}

void TimelineCanvasWidget::processPendingFetch() {
    if (!this->fetchPending) {
        return;
    }
    this->fetchPending = false;

    {
        auto projectResult = windowState.state->getProject();
        if (projectResult.isError())
            return;
    }

    // 可視領域のフレーム範囲を算出
    auto visible = getVisibleFrameRange();

    // Wrapper 経由で FFI (req_fetch_frame) を実行
    this->windowState.state->requests().fetchFrame(this->timelineId, this->playhead, visible);
}

std::pair<TimelineTick, TimelineTick> TimelineCanvasWidget::getVisibleFrameRange() const noexcept {
    const QRect r = getInnerRect();
    // ラベル分を除いた実際の描画開始x座標から終了x座標まで
    TimelineTick startFrame = XToFrame(r.left());
    TimelineTick endFrame = XToFrame(r.right());

    // 念のため下限をクランプ（負のフレームを送らないように）
    startFrame = std::max((TimelineTick)0, startFrame);
    endFrame = std::max(startFrame, endFrame);

    return {startFrame, endFrame};
}
} // namespace esotereel::window