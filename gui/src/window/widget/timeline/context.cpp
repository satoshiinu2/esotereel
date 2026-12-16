#include "window/widget/timeline/context.h"
#include "TimelineCanvasWidget.h"
#include "ffi/ClientState.h"
#include "ffi/Requests.h"
#include "ffi/project/RenderRows.h"

using LayerId = esotereel_gui_helper::LayerId;

#include <QContextMenuEvent>
#include <QDialog>
#include <QDialogButtonBox>
#include <QEvent>
#include <QFormLayout>
#include <QInputDialog>
#include <QLineEdit>
#include <QMenu>
#include <QSpinBox>
#include <optional>
#include <span>
#include <stdexcept>

namespace esotereel::window {
// rowIdx の行の「親レイヤー」を RenderRows の depth だけから逆算する。
// フォルダーが開いているときだけ子行がdepth+1で並ぶ構造を利用し、
// 自分より1つ浅いdepthの直近の行(=それを開いた親フォルダー)を辿る。
// ルート直下(depth == 0)なら親なし(nullopt)。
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

// rowIdx の行が、同じ親の子リスト(root_layersまたはLayer.children)の中で
// 何番目か(0-indexed)を、depthだけを見て逆算する。
// 自分と同じdepthの行を数え、depthが浅い行(=親)に当たったら打ち切り。
// depthが深い行(=子孫のFolder展開/Composite展開ブロック)はカウントせず読み飛ばす。
// これにより「兄弟」だけを正しく数えられる(build_layer_row_recursiveが
// 兄弟同士を必ず連続して並べる実装になっているため成立する)。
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
    QMenu menu(this);

    // ロック保持のスコープを限定
    {
        auto projectResult = windowState.state->getProject();
        if (projectResult.isError()) {
            auto err = projectResult.getError();
            qWarning() << "TimelineCanvasWidget: getProject failed in context menu:" << QString::fromStdString(*err);
            menu.exec(e->globalPos());
            return;
        }
        auto project = std::move(projectResult.unwrap());

        if (pos.x() < LABEL_WIDTH && pos.y() >= RULER_HEIGHT) {
            this->buildLayerContextMenu(project, menu, pos);
        } else {
            auto [clip, layerId] = this->findClipAt(project, pos);
            if (clip.isValid()) {
                const ClipId clickedClipId = clip.id();
                QAction *clipSplitAction = menu.addAction("Split at playhead (S)");
                QObject::connect(clipSplitAction, &QAction::triggered, this, [this, clickedClipId]() {
                    // 右クリックしたクリップが選択中なら選択全体、そうでなければ
                    // そのクリップだけを対象にする。
                    if (this->selectedClipIds.contains(clickedClipId)) {
                        std::vector<ClipId> clipIds(this->selectedClipIds.begin(), this->selectedClipIds.end());
                        this->splitClipsAtPlayhead(clipIds);
                    } else {
                        this->splitClipsAtPlayhead({clickedClipId});
                    }
                });

                QAction *clipCopyAction = menu.addAction("Copy");
                QObject::connect(clipCopyAction, &QAction::triggered, this, []() {});

                QAction *clipDeleteAction = menu.addAction("Delete");
                QObject::connect(clipDeleteAction, &QAction::triggered, this, []() {});
            } else {
                QAction *clipAddAction = menu.addAction("Add clip");
                QObject::connect(clipAddAction, &QAction::triggered, this, [pos, this]() { this->addClipAt(pos); });

                QAction *resolutionAction = menu.addAction("Timeline resolution...");
                QObject::connect(resolutionAction, &QAction::triggered, this,
                                 [this]() { this->setTimelineResolution(); });

                QAction *clipTestAction = menu.addAction("request test");
                QObject::connect(clipTestAction, &QAction::triggered, this, [this]() { this->debugProjectLog(); });
            }
        }
    } // <-- ここでProjectのデストラクタが呼ばれ、ロックが確実に解放される

    // ロックを解放してからメニューを表示
    if (!menu.actions().isEmpty()) {
        menu.exec(e->globalPos());
    }
}

// ラベル領域用: 右クリックした行に応じて「子として追加」か「兄弟として追加」かを決め、
// Add Layer / Add Folder のアクションを積む。
void TimelineCanvasWidget::buildLayerContextMenu(const Project &project, QMenu &menu, const QPoint &local) {
    if (!project.isValid()) {
        return;
    }

    std::unique_ptr<RenderRows> &rr = this->cachedRows;
    if (!rr) {
        return;
    }

    const auto &rows = rr->rows();
    int rowIdx = this->YToRow(local.y());

    std::optional<uint64_t> parentLayerId = std::nullopt;
    std::optional<uint32_t> insertIndex = std::nullopt;

    if (rowIdx >= 0 && static_cast<size_t>(rowIdx) < rows.size()) {
        const FfiLayerRow &row = rows[rowIdx];

        // Composite展開行(子Timeline)の上でのレイヤー追加は今回未対応。
        // ルートTimeline(このウィジェットが表示しているtimelineIdx)の行のみ許可。
        if (row.timeline_id != this->timelineId) {
            return;
        }

        if (row.node_kind == FfiLayerRowKind::Folder) {
            // フォルダー行 → その子として追加(末尾に追加。挿入位置は指定しない)
            parentLayerId = row.node_id;
            insertIndex = std::nullopt;
        } else if (row.node_kind == FfiLayerRowKind::Layer) {
            // 通常レイヤー行 → 同じ親(=兄弟)として、その行の直後に追加
            parentLayerId = findParentLayerId(rows, rowIdx);
            insertIndex = siblingIndexOf(rows, rowIdx) + 1;
        } else {
            throw std::runtime_error("invalid fiLayerRowKind");
        }
    }
    // rowIdx が範囲外(ラベル領域の空白部分)なら parentLayerId/insertIndex は
    // nullopt のまま → ルート直下(root_layers)の末尾に追加される

    QAction *addLayerAction = menu.addAction("Add Layer");
    QObject::connect(addLayerAction, &QAction::triggered, this,
                     [this, parentLayerId, insertIndex]() { this->addLayer(parentLayerId, insertIndex); });

    QAction *addFolderAction = menu.addAction("Add Folder");
    QObject::connect(addFolderAction, &QAction::triggered, this,
                     [this, parentLayerId, insertIndex]() { this->addFolder(parentLayerId, insertIndex); });
}

void TimelineCanvasWidget::addLayer(std::optional<LayerFolderId> parentFolderId, std::optional<uint32_t> insertIndex) {
    bool ok = false;
    const QString defaultName = "Layer";

    QString name = QInputDialog::getText(this, "Add Layer", "Name:", QLineEdit::Normal, defaultName, &ok);
    if (!ok || name.trimmed().isEmpty()) {
        return;
    }

    this->commandQueue.addLayer(this->timelineId, parentFolderId, insertIndex, name.toStdString());

    // 子として追加した場合は、追加直後にそのフォルダーが見えるようにしておく
    if (parentFolderId.has_value()) {
        this->openFolder(parentFolderId.value());
    }

    this->markRowsDirty();
    update();
}

void TimelineCanvasWidget::addFolder(std::optional<LayerFolderId> parentFolderId, std::optional<uint32_t> insertIndex) {
    bool ok = false;
    const QString defaultName = "Folder";

    QString name = QInputDialog::getText(this, "Add Layer", "Name:", QLineEdit::Normal, defaultName, &ok);
    if (!ok || name.trimmed().isEmpty()) {
        return;
    }

    this->commandQueue.addFolder(this->timelineId, parentFolderId, insertIndex, name.toStdString());

    // 子として追加した場合は、追加直後にそのフォルダーが見えるようにしておく
    if (parentFolderId.has_value()) {
        this->openFolder(parentFolderId.value());
    }

    this->markRowsDirty();
    update();
}

void TimelineCanvasWidget::addClipAt(const QPoint &local) {
    int64_t frame = 0;
    LayerId layerId = 0;
    bool canAdd = false;

    // スコープでロック期間を最小化
    {
        auto projectResult = windowState.state->getProject();
        if (projectResult.isError())
            return;
        auto project = std::move(projectResult.unwrap());
        if (!project.isValid())
            return;

        frame = this->XToFrame(local.x());
        int rowIdx = this->YToRow(local.y());

        std::unique_ptr<RenderRows> &rr = this->cachedRows;
        if (!rr) {
            return;
        }
        const auto &rows = rr->rows();
        if (rowIdx >= 0 && static_cast<size_t>(rowIdx) < rows.size()) {
            const auto &row = rows[rowIdx];
            if (row.timeline_id == this->timelineId) {
                layerId = row.node_id;
                canAdd = true;
            }
        }
    } // <-- ロック解放

    if (canAdd) {
        // ロックを持たない状態でネットワークへリクエスト
        auto addResult = commandQueue.addClipAt(this->timelineId, frame, layerId);
        if (addResult.isError()) {
            auto err = addResult.getError();
            qWarning() << "TimelineCanvasWidget: addClipAt failed:" << QString::fromStdString(*err);
            return;
        }
        this->markRowsDirty();
        update();
    }
}

void TimelineCanvasWidget::splitClipsAtPlayhead(const std::vector<ClipId> &clipIds) {
    auto projectResult = windowState.state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "TimelineCanvasWidget: getProject failed in splitClipsAtPlayhead:"
                   << QString::fromStdString(*err);
        return;
    }
    auto project = std::move(projectResult.unwrap());
    if (!project.isValid()) {
        return;
    }

    auto result = commandQueue.splitClips(project, this->timelineId, clipIds, this->playhead);
    if (result.isError()) {
        auto err = result.getError();
        qWarning() << "TimelineCanvasWidget: splitClips failed:" << QString::fromStdString(*err);
        return;
    }
    this->markRowsDirty();
    update();
}

void TimelineCanvasWidget::debugProjectLog() {
    this->windowState.state->requests().debugProjectLog();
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