#include "ActionVocab.h"
#include "window/widget/timeline/context.h"
#include "TimelineCanvasWidget.h"
#include "ffi/ClientState.h"
#include "ffi/Actions.h"
#include "window/ActionHost.h"
#include "ffi/project/RenderRows.h"

using LayerId = esotereel_gui_helper::LayerId;

#include <QContextMenuEvent>
#include <QDialog>
#include <QDialogButtonBox>
#include <QEvent>
#include <QFileDialog>
#include <QFormLayout>
#include <QMenu>
#include <QSpinBox>
#include <functional>
#include <optional>
#include <span>
#include <stdexcept>

namespace esotereel::window {
// 親レイヤーを RenderRows の depth だけで逆算
// 開いたフォルダーの子が depth+1 に並ぶ構造を利用し、
// 1つ浅い depth の直近行（親フォルダー）を辿る。depth 0 は親なし
static std::optional<uint64_t> findParentLayerId(std::span<const FfiLayerRow> rows, int rowIdx) {
    if (rowIdx < 0 || static_cast<size_t>(rowIdx) >= rows.size()) {
        return std::nullopt;
    }
    uint32_t depth = rows[rowIdx].depth;
    if (depth == 0) {
        return std::nullopt;
    }
    for (int i = rowIdx - 1; i >= 0; --i) {
        if (rows[i].depth == depth - 1) {
            return rows[i].node_id;
        }
    }
    return std::nullopt;
}

// 兄弟内での順番(0-indexed)を depth だけで逆算
// 同 depth を数え、浅い行（親）で打ち切り、深い行（子孫）は読み飛ばし
// 前提: build_layer_row_recursive が兄弟を連続配置
static uint32_t siblingIndexOf(std::span<const FfiLayerRow> rows, int rowIdx) {
    uint32_t depth = rows[rowIdx].depth;
    uint32_t count = 0;
    for (int i = rowIdx - 1; i >= 0; --i) {
        if (rows[i].depth < depth) {
            break; // 親行に到達 → ここで打ち切り
        }
        if (rows[i].depth == depth) {
            count++;
        }
        // rows[i].depth > depth の行(子孫ブロック)はスキップしてそのまま遡る
    }
    return count;
}

void TimelineCanvasWidget::contextMenuEvent(QContextMenuEvent *e) {
    this->updateSnapshot();

    QPoint pos = e->pos();
    // placements の when 条件へ渡す対象タグ。既定は対象なし。
    QStringList targetTags = {QString::fromLatin1(vocab::kTagEmpty)};
    ActionInvocation invocation;
    invocation.trigger = QStringLiteral("context_menu");
    invocation.timelineId = this->timelineId;
    invocation.tick = this->playhead;
    invocation.clipIds.assign(this->selectedClipIds.begin(), this->selectedClipIds.end());

    {
        auto projectResult = windowState.state->getProject();
        if (projectResult.isError()) {
            qWarning() << "TimelineCanvasWidget: getProject failed in context menu:"
                       << QString::fromStdString(*projectResult.getError());
            return;
        }
        auto project = std::move(projectResult.unwrap());

        if (pos.x() < LABEL_WIDTH && pos.y() >= RULER_HEIGHT) {
            // ラベル領域: 行から親フォルダーと挿入位置を逆算する。
            if (this->cachedRows) {
                const auto &rows = this->cachedRows->rows();
                int rowIdx = this->YToRow(pos.y());
                if (rowIdx >= 0 && static_cast<size_t>(rowIdx) < rows.size()) {
                    const FfiLayerRow &row = rows[rowIdx];
                    if (row.timeline_id == this->timelineId) {
                        invocation.layerId = row.node_id;
                        targetTags = {row.node_kind == FfiLayerRowKind::Folder
                                          ? QString::fromLatin1(vocab::kTagFolder)
                                           : QString::fromLatin1(vocab::kTagLayer)};
                        if (row.node_kind == FfiLayerRowKind::Folder) {
                            invocation.parentFolderId = row.node_id;
                        } else if (row.node_kind == FfiLayerRowKind::Layer) {
                            invocation.parentFolderId = findParentLayerId(rows, rowIdx);
                            invocation.insertIndex = siblingIndexOf(rows, rowIdx) + 1;
                        }
                    }
                }
            }
        } else {
            auto [clip, layerId] = this->findClipAt(project, pos);
            if (clip.isValid()) {
                targetTags = {QString::fromLatin1(vocab::kTagClip)};
                invocation.layerId = layerId;
                if (!this->selectedClipIds.contains(clip.id())) {
                    invocation.clipIds = {clip.id()};
                }
            } else {
                invocation.tick = this->XToFrame(pos.x());
                if (this->cachedRows) {
                    const auto &rows = this->cachedRows->rows();
                    int rowIdx = this->YToRow(pos.y());
                    if (rowIdx >= 0 && static_cast<size_t>(rowIdx) < rows.size() &&
                        rows[rowIdx].timeline_id == this->timelineId) {
                        invocation.layerId = rows[rowIdx].node_id;
                        targetTags = {rows[rowIdx].node_kind == FfiLayerRowKind::Folder
                                          ? QString::fromLatin1(vocab::kTagFolder)
                                           : QString::fromLatin1(vocab::kTagLayer)};
                    }
                }
            }
        }
    }

    QMenu menu(this);
    // 子コンテナはサブメニュー、group 境界に区切り線
    std::function<void(const QString &, QMenu *)> populate =
        [&](const QString &containerId, QMenu *target) {
            auto childrenResult =
                Actions::containerChildren(windowState.state, containerId, targetTags);
            if (childrenResult.isError()) {
                qWarning() << "TimelineCanvasWidget: failed to load context actions:"
                           << QString::fromStdString(*childrenResult.getError());
                return;
            }
            QString previousGroup;
            bool first = true;
            for (const ContainerChild &child : childrenResult.unwrap()) {
                if (child.isContainer) {
                    auto subResult = Actions::containerChildren(windowState.state,
                                                                child.container.id, targetTags);
                    if (subResult.isError() || subResult.unwrap().isEmpty()) {
                        continue;
                    }
                }
                const QString group =
                    child.isContainer ? child.container.group : child.action.group;
                if (!first && group != previousGroup) {
                    target->addSeparator();
                }
                first = false;
                previousGroup = group;
                if (child.isContainer) {
                    if (child.container.id.isEmpty()) {
                        continue;
                    }
                    QMenu *sub = target->addMenu(child.container.label);
                    populate(child.container.id, sub);
                    continue;
                }
                const ActionInfo &action = child.action;
                QString label = action.label;
                if (!action.key.isEmpty()) {
                    label += QStringLiteral("\t%1").arg(action.key);
                }
                QAction *menuAction = target->addAction(label);
                const QString actionId = action.id;
                QObject::connect(menuAction, &QAction::triggered, this,
                                 [this, actionId, invocation]() {
                                     ActionHost::execute(windowState, *this, actionId, invocation);
                                     this->markRowsDirty();
                                     update();
                                 });
            }
        };
    populate(QStringLiteral("timeline_context"), &menu);
    menu.addSeparator();
    QAction *resolutionAction = menu.addAction("Timeline resolution...");
    QObject::connect(resolutionAction, &QAction::triggered, this,
                     [this]() { this->setTimelineResolution(); });

    menu.exec(e->globalPos());
}

void TimelineCanvasWidget::setTimelineResolution() {
    uint32_t currentWidth = 0;
    uint32_t currentHeight = 0;

    // 現在値をロック期間内に読む
    {
        auto projectResult = windowState.state->getProject();
        if (projectResult.isError())
            return;
        auto project = std::move(projectResult.unwrap());
        if (!project.isValid())
            return;
        auto timeline = project.timelineOf(this->timelineId);
        currentWidth = timeline.resolutionWidth();
        currentHeight = timeline.resolutionHeight();
    } // <-- ロック解放

    QDialog dialog(this);
    dialog.setWindowTitle("Timeline resolution");
    auto *layout = new QFormLayout(&dialog);
    auto *widthBox = new QSpinBox(&dialog);
    widthBox->setRange(1, 7680);
    widthBox->setValue(static_cast<int>(currentWidth));
    auto *heightBox = new QSpinBox(&dialog);
    heightBox->setRange(1, 4320);
    heightBox->setValue(static_cast<int>(currentHeight));
    layout->addRow("Width", widthBox);
    layout->addRow("Height", heightBox);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel, &dialog);
    QObject::connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    QObject::connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
    layout->addWidget(buttons);

    if (dialog.exec() != QDialog::Accepted)
        return;

    // ロックを持たない状態でネットワークへリクエスト
    auto result = commandQueue.setTimelineResolution(
        this->timelineId, static_cast<uint32_t>(widthBox->value()),
        static_cast<uint32_t>(heightBox->value()));
    if (result.isError()) {
        auto err = result.getError();
        qWarning() << "TimelineCanvasWidget: setTimelineResolution failed:" << QString::fromStdString(*err);
    }
}
} // namespace esotereel::window