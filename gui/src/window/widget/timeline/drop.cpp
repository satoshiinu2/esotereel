#include "drop.h"
#include "TimelineCanvasWidget.h"
#include "ffi/Actions.h"
#include "ffi/Assets.h"
#include "ffi/ClientState.h"
#include "ffi/ClipDrag.h"
#include "window/ActionHost.h"
#include "ffi/project/Project.h"
#include "ffi/project/RenderRows.h"
#include "window/widget/assets/AssetsPanel.h"

#include <QDropEvent>
#include <algorithm>
#include <array>

namespace esotereel::window {

QStringList extractDropFilePaths(const QMimeData *mimeData) {
    QStringList paths;
    if (mimeData && mimeData->hasUrls()) {
        for (const QUrl &url : mimeData->urls()) {
            if (url.isLocalFile()) {
                paths.append(url.toLocalFile());
            }
        }
    }
    return paths;
}

std::optional<std::pair<TimelineTick, LayerId>>
TimelineCanvasWidget::resolveDropTarget(const QPoint &localPos) {
    const int64_t frame = this->XToFrame(localPos.x());
    const int rowIdx = this->YToRow(localPos.y());

    // updateSnapshot() は内部で getProject() して自身のガードを取得・解放
    // する自己完結した関数なので、Project ガードを取得する前に呼ぶ。
    // ガード保持中に呼ぶと同一 RwLock の read を入れ子に取得することに
    // なり、間に write がキューされるとデッドロックする。
    // 行データは読み取りの前に最新化しておく必要があるため、この順序を保つ。
    this->updateSnapshot();

    auto projectResult = this->windowState.state->getProject();
    if (projectResult.isError()) {
        return std::nullopt;
    }
    auto project = std::move(projectResult.unwrap());

    auto rr = this->cachedRows.get();
    if (!rr) {
        return std::nullopt;
    }

    const auto &rows = rr->rows();
    if (rowIdx < 0 || static_cast<size_t>(rowIdx) >= rows.size()) {
        return std::nullopt;
    }
    const auto &row = rows[rowIdx];
    if (row.timeline_id != this->timelineId) {
        return std::nullopt;
    }
    return std::make_pair(frame, row.node_id);
}

bool handleVideoFileDrop(TimelineCanvasWidget *canvas, const QDropEvent *event) {
    if (!canvas || !event) {
        return false;
    }

    QStringList paths = extractDropFilePaths(event->mimeData());
    if (paths.isEmpty()) {
        return false;
    }

    QString filePath = paths.first();

    const auto target = canvas->resolveDropTarget(event->position().toPoint());
    if (!target) {
        return false;
    }

    auto addResult = canvas->commandQueue.addVideoClipAt(canvas->timelineId, target->first, target->second,
                                                         filePath.toStdString());
    if (addResult.isError()) {
        auto err = addResult.getError();
        qWarning() << "TimelineCanvasWidget: addVideoClipAt failed:" << QString::fromStdString(*err);
        return false;
    }
    canvas->markRowsDirty();
    canvas->update();
    return true;
}

bool handleAssetDrop(TimelineCanvasWidget *canvas, const QDropEvent *event) {
    if (!canvas || !event) {
        return false;
    }

    const QByteArray data = event->mimeData()->data(QString::fromLatin1(kAssetRefMimeType));
    if (data.size() != 16) {
        return false;
    }
    std::array<uint8_t, 16> assetId{};
    std::copy(data.begin(), data.end(), assetId.begin());

    const auto target = canvas->resolveDropTarget(event->position().toPoint());
    if (!target) {
        return false;
    }

    // テンプレートアセットはクリップ追加ではなく展開コピーになる。
    auto assetsResult = Assets::list(canvas->windowState.state);
    if (!assetsResult.isError()) {
        for (const AssetEntry &entry : assetsResult.unwrap()) {
            if (entry.id == assetId &&
                entry.treePath.endsWith(QStringLiteral(".esotemplate"), Qt::CaseInsensitive)) {
                ActionInvocation invocation;
                invocation.trigger = QStringLiteral("drop");
                invocation.timelineId = canvas->timelineId;
                invocation.tick = target->first;
                invocation.layerId = target->second;
                invocation.assetId = assetId;
                const bool executed = ActionHost::execute(
                    canvas->windowState, *canvas, QStringLiteral("std:expand_clip_template"),
                    invocation);
                return executed;
            }
        }
    }

    auto addResult = canvas->commandQueue.addClipFromAssetAt(canvas->timelineId, target->first, target->second,
                                                             assetId);
    if (addResult.isError()) {
        auto err = addResult.getError();
        qWarning() << "TimelineCanvasWidget: addClipFromAssetAt failed:" << QString::fromStdString(*err);
        return false;
    }
    canvas->markRowsDirty();
    canvas->update();
    return true;
}

std::optional<std::tuple<TimelineTick, LayerId, TimelineId>>
TimelineCanvasWidget::resolveClipDropTarget(const QPoint &localPos) {
    const int64_t frame = this->XToFrame(localPos.x());
    const int rowIdx = this->YToRow(localPos.y());
    this->updateSnapshot();
    auto projectResult = this->windowState.state->getProject();
    if (projectResult.isError()) {
        return std::nullopt;
    }
    auto project = std::move(projectResult.unwrap());
    auto rr = this->cachedRows.get();
    if (!rr) {
        return std::nullopt;
    }
    const auto &rows = rr->rows();
    if (rowIdx < 0 || static_cast<size_t>(rowIdx) >= rows.size()) {
        return std::nullopt;
    }
    const auto &row = rows[rowIdx];
    if (row.node_kind != FfiLayerRowKind::Layer) {
        return std::nullopt;
    }
    return std::make_tuple(frame, row.node_id, row.timeline_id);
}

bool handleClipDrop(TimelineCanvasWidget *canvas, const QDropEvent *event) {
    if (!canvas || !event) {
        return false;
    }
    auto payload = clipDragPayloadFromMime(event->mimeData());
    if (!payload) {
        return false;
    }
    const auto target = canvas->resolveClipDropTarget(event->position().toPoint());
    if (!target) {
        return false;
    }
    const auto [position, layerId, timelineId] = *target;
    const QString ownProjectId = ClipDrag::projectId(canvas->windowState.state).unwrapOr(QString());
    const bool sameProject = !ownProjectId.isEmpty() && payload->projectId == ownProjectId;
    const ClipDropMode mode = ClipDrag::dropMode(
        sameProject, event->modifiers() & Qt::ControlModifier,
        event->modifiers() & Qt::ShiftModifier, event->modifiers() & Qt::AltModifier);
    if (mode == ClipDropMode::Link) {
        return false;
    }
    Result<void> result = Result<void>::ok();
    if (sameProject) {
        // 参照経路。テンプレート JSON は生成されない。
        result = ClipDrag::transferClips(canvas->windowState.state, payload->timelineId,
                                         timelineId, payload->clipIds, layerId, position,
                                         mode == ClipDropMode::Move);
    } else {
        // テンプレート経路。ここで初めて遅延生成が走る。
        const QByteArray json =
            event->mimeData()->data(QString::fromLatin1(kClipTemplateMimeType));
        if (json.isEmpty()) {
            return false;
        }
        result = ClipDrag::expandTemplateData(canvas->windowState.state,
                                              QString::fromUtf8(json), timelineId, layerId,
                                              position);
    }
    if (result.isError()) {
        qWarning() << "TimelineCanvasWidget: clip drop failed:"
                   << QString::fromStdString(result.getError().value_or("unknown error"));
        return false;
    }
    canvas->markRowsDirty();
    canvas->update();
    return true;
}

} // namespace esotereel::window
