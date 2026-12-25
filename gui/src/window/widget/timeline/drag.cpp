#include "TimelineCanvasWidget.h"
#include "Utils.h"
#include "ffi/ClipDrag.h"
#include "ffi/SettingsFiles.h"
#include <QDrag>
#include <QPainter>
#include "ffi/project/Clip.h"
#include "ffi/project/CommandQueue.h"
#include "ffi/project/Timeline.h"

using ClipId = esotereel_gui_helper::ClipId;
using TimelineTick = esotereel_gui_helper::TimelineTick;
using LayerDelta = esotereel_gui_helper::LayerDelta;
using LayerId = esotereel_gui_helper::LayerId;

namespace esotereel::window {

std::optional<size_t> rowIndexOfClip(const RenderRows &rows, TimelineId timelineId, ClipId clipId) {
    size_t rowIdx = 0;
    for (const auto &row : rows.rows()) {
        if (row.timeline_id == timelineId && row.node_kind == FfiLayerRowKind::Layer) {
            for (const auto &clip : rows.clipsFor(row)) {
                if (clip.clip_id == clipId) {
                    return rowIdx;
                }
            }
        }
        rowIdx++;
    }
    return std::nullopt;
}

// ドラッグ移動量(frameMoved/layerMoved)を1クリップに適用した結果の移動先。
struct ClipDropTarget {
    size_t targetLayerIdx;
    LayerId targetLayerId;
    TimelineTick newPosition;
    TimelineTick duration;
};

// clipIdの移動先を計算する。クリップが見つからない場合はnullopt。
std::optional<ClipDropTarget> computeDropTarget(const Timeline &timeline, const RenderRows &rows, TimelineId timelineId,
                                                ClipId clipId, TimelineTick frameMoved, LayerDelta layerMoved) {
    auto clipAndLayer = timeline.findClipById(clipId);
    auto clip = std::get<0>(clipAndLayer);
    if (!clip.isValid()) {
        return std::nullopt;
    }

    auto currentRowIdx = rowIndexOfClip(rows, timelineId, clipId);
    if (!currentRowIdx) {
        return std::nullopt;
    }

    int64_t targetRowIdx = static_cast<int64_t>(*currentRowIdx) + layerMoved;
    if (targetRowIdx < 0 || static_cast<size_t>(targetRowIdx) >= rows.rows().size()) {
        return std::nullopt;
    }

    const auto &targetRow = rows.rows()[static_cast<size_t>(targetRowIdx)];
    if (targetRow.timeline_id != timelineId || targetRow.node_kind != FfiLayerRowKind::Layer) {
        return std::nullopt;
    }

    return ClipDropTarget{
        static_cast<size_t>(targetRowIdx),
        targetRow.node_id,
        clip.position() + frameMoved,
        clip.duration(),
    };
}

// 選択中の全クリップが、指定した移動量の位置に配置可能かどうかを判定する。
// handleClipDragContinue(ドラッグ中の可否表示)とdrawDragGhost(ゴーストの色分け)で共有。
bool TimelineCanvasWidget::canDropSelectedClipsAt(const Timeline &timeline, TimelineTick frameMoved,
                                                  LayerDelta layerMoved) const {
    if (!this->cachedRows) {
        return false;
    }
    for (ClipId clipId : this->selectedClipIds) {
        auto target = computeDropTarget(timeline, *this->cachedRows, this->timelineId, clipId, frameMoved, layerMoved);
        if (!target) {
            continue;
        }
        if (!timeline.canPlaceClipAt(target->targetLayerId, target->newPosition, target->duration,
                                     this->selectedClipIds)) {
            return false;
        }
    }
    return true;
}

std::optional<DragClip> TimelineCanvasWidget::handleClipDragGrab(const Project &project, const QPoint &mousePos,
                                                                 bool ctrl) {
    int64_t frame = this->XToFrame(mousePos.x());

    auto clipAndLayer = this->findClipAt(project, mousePos);
    auto clip = std::get<0>(clipAndLayer);
    if (!clip.isValid()) {
        return std::nullopt;
    }

    auto timeline = project.timelineOf(this->timelineId);
    if (!this->cachedRows) {
        return std::nullopt;
    }
    auto layerIdx = rowIndexOfClip(*this->cachedRows, this->timelineId, clip.id());
    if (!layerIdx) {
        return std::nullopt;
    }

    if (!contains(this->selectedClipIds, clip.id())) {
        if (!ctrl) {
            this->selectedClipIds.clear();
        }
        this->selectedClipIds.insert(clip.id());
    }

    update();

    return DragClip{*layerIdx, frame, *layerIdx, frame, mousePos, false};
}

void TimelineCanvasWidget::handleClipDragContinue(const Project &project, const QPoint &mousePos) {
    auto timeline = project.timelineOf(this->timelineId);

    auto *drag = std::get_if<DragClip>(&this->dragState);
    if (!drag) {
        return;
    }

    drag->curFrame = this->XToFrame(mousePos.x());
    drag->curLayerIdx = this->YToRow(mousePos.y());
    drag->ghostPos = mousePos;

    TimelineTick frameMoved = drag->curFrame - drag->srcFrame;
    LayerDelta layerMoved = drag->curLayerIdx - drag->srcLayerIdx;

    frameMoved = this->snapFrameMoved(timeline, frameMoved, layerMoved, this->selectedClipIds);

    drag->isWrong = !canDropSelectedClipsAt(timeline, frameMoved, layerMoved);

    update();
}

void TimelineCanvasWidget::handleClipDraggingDrop(const Project &project, const QPoint &mousePos) {
    auto timeline = project.timelineOf(this->timelineId);

    handleClipDragContinue(project, mousePos);

    auto *drag = std::get_if<DragClip>(&this->dragState);
    if (!drag) {
        return;
    }

    TimelineTick frameMoved = drag->curFrame - drag->srcFrame;
    LayerDelta layerMoved = drag->curLayerIdx - drag->srcLayerIdx;

    frameMoved = this->snapFrameMoved(timeline, frameMoved, layerMoved, this->selectedClipIds);
    // drag->isWrongでもバックエンドで弾いてるので多分大丈夫

    std::vector<ClipId> exclude_vec(this->selectedClipIds.begin(), this->selectedClipIds.end());

    // 別タイムラインの行へのドロップは参照経路の転送になる。
    if (this->cachedRows) {
        const int rowIdx = this->YToRow(mousePos.y());
        const auto &rows = this->cachedRows->rows();
        if (rowIdx >= 0 && static_cast<size_t>(rowIdx) < rows.size() &&
            rows[rowIdx].timeline_id != this->timelineId &&
            rows[rowIdx].node_kind == FfiLayerRowKind::Layer) {
            const bool moveClips = !(QGuiApplication::keyboardModifiers() & Qt::ControlModifier);
            auto result = ClipDrag::transferClips(
                this->windowState.state, this->timelineId, rows[rowIdx].timeline_id, exclude_vec,
                rows[rowIdx].node_id, this->XToFrame(mousePos.x()), moveClips);
            if (result.isError()) {
                qWarning() << "TimelineCanvasWidget: transferClips failed:"
                           << QString::fromStdString(result.getError().value_or("unknown error"));
            }
            this->markRowsDirty();
            update();
            return;
        }
    }

    this->commandQueue.moveClips(project, this->timelineId, exclude_vec, frameMoved, 0, layerMoved);

    this->markRowsDirty();
    update();
}

void TimelineCanvasWidget::drawDragGhost(const Project &project, QPainter &p, const QRect &r) const {
    auto timeline = project.timelineOf(this->timelineId);

    auto *drag = std::get_if<DragClip>(&this->dragState);
    if (!drag) {
        return;
    }

    TimelineTick frameMoved = drag->curFrame - drag->srcFrame;
    LayerDelta layerMoved = drag->curLayerIdx - drag->srcLayerIdx;

    frameMoved = this->snapFrameMoved(timeline, frameMoved, layerMoved, this->selectedClipIds);

    QColor bgColor = drag->isWrong ? QColor(180, 70, 70, 180) : QColor(70, 130, 180, 180);
    QColor strokeColor = drag->isWrong ? QColor(255, 120, 120) : QColor(150, 200, 255);

    for (ClipId clipId : this->selectedClipIds) {
        if (!this->cachedRows) {
            continue;
        }
        auto target = computeDropTarget(timeline, *this->cachedRows, this->timelineId, clipId, frameMoved, layerMoved);
        if (!target) {
            continue;
        }
        double_t w = target->duration * this->zoom;
        double_t x = r.left() + this->frameToX(target->newPosition);
        double_t y = r.top() + this->rowToY(target->targetLayerIdx);

        QRect ghostRect(x, y + 2.0, w, LAYER_HEIGHT - 4.0);

        p.setBrush(bgColor);
        p.setPen(QPen(strokeColor, 1));
        p.drawRoundedRect(ghostRect, CLIP_ROUND_RADIUS, CLIP_ROUND_RADIUS);
    }
}

/// スナップ閾値を設定から読み直してキャッシュする。
/// Project の read ガードを取得する前（mousePressEvent / paintEvent の
/// 先頭）でだけ呼ぶこと。ガード保持中に呼ぶと State ロックとの逆順取得に
/// なりデッドロックする。
void TimelineCanvasWidget::refreshSnapThreshold() {
    this->snapThresholdPx = SettingsFiles::getValue(windowState.state, "std:snap_threshold_px")
                                .map([](auto v) { return v.asInt(); })
                                .flatten()
                                .value_or(12);
}

/// ドラッグ位置を決めたあとに、重なっているクリップがあれば、その隣にぴったり付く位置へ補正する処理(スナップ)
TimelineTick TimelineCanvasWidget::snapFrameMoved(const Timeline &timeline, TimelineTick frameMoved, LayerDelta layerMoved,
                                                  std::set<ClipId> checkClips) const {
    if (!this->cachedRows) {
        return frameMoved;
    }
    const auto &rows = *this->cachedRows;
    // ここは呼び出し元が Project の read ガードを保持しているため、
    // SettingsFiles::getValue（State ロック取得）を直接呼んではいけない。
    // refreshSnapThreshold() で事前にキャッシュした値を使う。
    const TimelineTick threshold = XToFrame(this->snapThresholdPx);

    std::optional<TimelineTick> best;
    for (ClipId clipId : checkClips) {
        auto target = computeDropTarget(timeline, rows, this->timelineId, clipId, frameMoved, layerMoved);
        if (!target) {
            continue;
        }
        const TimelineTick start = target->newPosition;
        const TimelineTick end = start + target->duration;
        const auto &row = rows.rows()[target->targetLayerIdx];

        for (const auto &other : rows.clipsFor(row)) {
            if (contains(checkClips, other.clip_id)) {
                continue; // 一緒に動くクリップは無視
            }
            const TimelineTick os = other.abs_frame;
            const TimelineTick oe = os + other.duration;
            if (start >= oe || end <= os) {
                continue; // 重なっていない
            }
            const TimelineTick toLeft = os - end;    // 負: 相手の左隣に付ける
            const TimelineTick toRight = oe - start; // 正: 相手の右隣に付ける
            const TimelineTick adj = (-toLeft <= toRight) ? toLeft : toRight;
            if (std::abs(adj) > threshold) {
                continue; // 深く重なっている場合は補正しない
            }
            if (!best || std::abs(adj) < std::abs(*best)) {
                best = adj;
            }
        }
    }

    if (!best) {
        return frameMoved;
    }
    const TimelineTick snapped = frameMoved + *best;
    // 補正しても置けない(別のクリップにぶつかる等)なら元の位置のまま
    return this->canDropSelectedClipsAt(timeline, snapped, layerMoved) ? snapped : frameMoved;
}

void TimelineCanvasWidget::startExternalClipDrag(QMouseEvent *e) {
    if (this->selectedClipIds.empty()) {
        return;
    }
    std::vector<uint64_t> clipIds(this->selectedClipIds.begin(), this->selectedClipIds.end());
    const QString projectId = ClipDrag::projectId(windowState.state).unwrapOr(QString());
    if (projectId.isEmpty()) {
        return;
    }
    ClipDragPayload payload;
    payload.projectId = projectId;
    payload.timelineId = this->timelineId;
    payload.clipIds = clipIds;
    payload.name = clipIds.size() > 1
                       ? QStringLiteral("Clips (%1)").arg(clipIds.size())
                       : QStringLiteral("Clip");
    ClientState *state = windowState.state;
    const uint64_t timelineId = this->timelineId;
    const QString name = payload.name;
    auto *mime = new ClipDragMimeData(payload, [state, timelineId, clipIds, name]() {
        auto result = ClipDrag::templateJson(state, timelineId, clipIds, name);
        if (result.isError()) {
            qWarning() << "TimelineCanvasWidget: templateJson failed:"
                       << QString::fromStdString(result.getError().value_or("unknown error"));
            return QString();
        }
        return result.unwrap();
    });
    auto *drag = new QDrag(this);
    drag->setMimeData(mime);
    // バッジ付きドラッグ画像。境界反転は受け側バッジでも示す。
    QPixmap pixmap(180, 36);
    pixmap.fill(Qt::transparent);
    {
        QPainter painter(&pixmap);
        painter.setBrush(QColor(30, 30, 30, 220));
        painter.setPen(Qt::NoPen);
        painter.drawRoundedRect(pixmap.rect(), 6, 6);
        painter.setPen(Qt::white);
        painter.drawText(pixmap.rect(), Qt::AlignCenter,
                         QStringLiteral("Move %1").arg(payload.name));
    }
    drag->setPixmap(pixmap);
    drag->setHotSpot(QPoint(12, 18));
    const Qt::DropAction action =
        drag->exec(Qt::CopyAction | Qt::MoveAction, Qt::CopyAction);
    // Move が返るのは別プロジェクトへの移動強制だけ（受け側規約）。
    // 受け側コピーが受理された後に送り側を消す。
    if (action == Qt::MoveAction) {
        auto result = ClipDrag::removeClips(state, timelineId, clipIds);
        if (result.isError()) {
            qWarning() << "TimelineCanvasWidget: removeClips after move failed:"
                       << QString::fromStdString(result.getError().value_or("unknown error"));
        }
    }
    this->dragState = DragNone{};
    this->firstClickPos = std::nullopt;
    this->markRowsDirty();
    update();
    (void)e;
}

} // namespace esotereel::window
