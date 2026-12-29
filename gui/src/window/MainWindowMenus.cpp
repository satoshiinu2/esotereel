// メニューバー生成とパネル操作。

#include "MainWindow.h"
#include "WidgetManager.h"
#include "ads_globals.h"
#include "dialog/project/RecoveryDialog.h"
#include "dialog/settings/SettingsDialog.h"
#include "esotereel_gui_helper.h"
#include "ActionHost.h"
#include "ffi/Actions.h"
#include "ActionVocab.h"
#include "ffi/Panels.h"
#include "ffi/Vocab.h"
#include "ffi/ProjectFiles.h"
#include "ffi/Requests.h"
#include "ffi/project/CommandQueue.h"
#include "widget/assets/AssetsPanel.h"
#include "widget/clip_property/ClipPropertiesPanel.h"
#ifdef ESOTEREEL_ENABLE_GPU_PREVIEW
#include "widget/preview/GpuPreviewWidget.h"
#endif
#include "widget/timeline/TimelineCanvasWidget.h"
#include "widget/timeline/TimelineWidget.h"
#include <DockAreaWidget.h>
#include <DockManager.h>
#include <DockSplitter.h>
#include <QAction>
#include <QCheckBox>
#include <QDir>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QFileInfo>
#include <QHash>
#include <QIcon>
#include <QInputDialog>
#include <QLabel>
#include <QMenuBar>
#include <QMessageBox>
#include <QPushButton>
#include <QQuickWidget>
#include <QUrl>
#include <QVBoxLayout>
#include <QStatusBar>
#include <QTimer>
#include <QVector3D>
#include <QWidget>

#define SHOW_DEBUG_STREAMS 1

#if SHOW_DEBUG_STREAMS
#include "widget/debug_streams/DebugStreamsWidget.h"
#endif

namespace esotereel::window {

void MainWindow::setupMenus() {
    rebuildMenus();
}

void MainWindow::rebuildMenus() {
    menuBar()->clear();
    // ルートコンテナのうち GUI 描画面でないものがメニューバー
    auto childrenResult = Actions::containerChildren(
        windowState.state, QString(), {QString::fromLatin1(vocab::kTagEmpty)});
    if (childrenResult.isError()) {
        return;
    }
    for (const ContainerChild &child : childrenResult.unwrap()) {
        if (!child.isContainer || child.container.surfaceRoot) {
            continue;
        }
        QMenu *top = menuBar()->addMenu(child.container.label);
        const QString containerId = child.container.id;
        connect(top, &QMenu::aboutToShow, this, [this, containerId, top]() {
            populateMenu(containerId, top);
        });
    }
}

void MainWindow::populateMenu(const QString &containerId, QMenu *menu) {
    menu->clear();
    // Window コンテナのパネル項目はレジストリから自動生成
    bool hasPanelItems = false;
    if (containerId == QStringLiteral("window")) {
        auto panelsResult = Panels::list(windowState.state);
        if (panelsResult.isOk()) {
            for (const PanelDefinition &definition : panelsResult.unwrap()) {
                auto *dock = docks.value(definition.id, nullptr);
                if (!dock) {
                    continue;
                }
                QAction *panelAction = menu->addAction(definition.label);
                if (!definition.icon.isEmpty()) {
                    panelAction->setIcon(QIcon(definition.icon));
                }
                panelAction->setCheckable(true);
                panelAction->setChecked(dock->isVisible());
                const QString panelId = definition.id;
                connect(panelAction, &QAction::triggered, this, [this, panelId]() {
                    applyPanelRequest(panelId, HostEffect::PanelOperation::Toggle);
                });
                hasPanelItems = true;
            }
        }
    }
    // 子コンテナとアクションを順序解決済みの並びで出す
    // 文脈タグは対象なしとして when / args フィルタへ
    auto childrenResult = Actions::containerChildren(
        windowState.state, containerId, {QString::fromLatin1(vocab::kTagEmpty)});
    if (childrenResult.isError()) {
        qWarning() << "MainWindow: failed to load menu actions for" << containerId << ":"
                   << QString::fromStdString(*childrenResult.getError());
        return;
    }
    QString previousGroup;
    bool first = true;
    for (const ContainerChild &child : childrenResult.unwrap()) {
        if (child.isContainer) {
            // 空のサブメニューは出さない
            auto subResult = Actions::containerChildren(
                windowState.state, child.container.id,
                {QString::fromLatin1(vocab::kTagEmpty)});
            if (subResult.isError() || subResult.unwrap().isEmpty()) {
                continue;
            }
        }
        const QString group = child.isContainer ? child.container.group : child.action.group;
        if (!first && group != previousGroup) {
            menu->addSeparator();
        }
        if (first && hasPanelItems) {
            menu->addSeparator();
        }
        first = false;
        previousGroup = group;
        if (child.isContainer) {
            if (child.container.id.isEmpty()) {
                continue;
            }
            QMenu *sub = menu->addMenu(child.container.label);
            const QString childId = child.container.id;
            connect(sub, &QMenu::aboutToShow, this, [this, childId, sub]() {
                populateMenu(childId, sub);
            });
            continue;
        }
        const ActionInfo &action = child.action;
        QString label = action.label;
        if (!action.key.isEmpty()) {
            label += QStringLiteral("\t%1").arg(action.key);
        }
        QAction *menuAction = menu->addAction(label);
        if (!action.icon.isEmpty()) {
            menuAction->setIcon(QIcon(action.icon));
        }
        menuAction->setToolTip(action.tooltip);
        const QString actionId = action.id;
        connect(menuAction, &QAction::triggered, this, [this, actionId]() {
            ActionInvocation invocation;
            invocation.trigger = QStringLiteral("menu");
            if (timelineWidget && timelineWidget->canvas) {
                invocation.timelineId = timelineWidget->canvas->timelineId;
                invocation.tick = timelineWidget->canvas->playhead;
                invocation.clipIds.assign(timelineWidget->canvas->selectedClipIds.begin(),
                                          timelineWidget->canvas->selectedClipIds.end());
            }
            if (timelineWidget && timelineWidget->canvas) {
                ActionHost::execute(windowState, *timelineWidget->canvas, actionId, invocation);
            }
        });
    }
    if (menu->isEmpty()) {
        QAction *empty = menu->addAction(tr("(empty)"));
        empty->setEnabled(false);
    }
}

void MainWindow::runHostCommand(HostEffect::HostCommand command) {
    switch (command) {
    case HostEffect::HostCommand::Invalid:
        qWarning() << "MainWindow: invalid host command ignored";
        break;
    case HostEffect::HostCommand::OpenProject:
        openProject();
        break;
    case HostEffect::HostCommand::SaveProject:
        saveProject();
        break;
    case HostEffect::HostCommand::SaveProjectAs:
        saveProjectAs();
        break;
    case HostEffect::HostCommand::AutosaveRecovery:
        showRecoveryDialog();
        break;
    case HostEffect::HostCommand::OpenSettings:
        openSettingsDialog();
        break;
    case HostEffect::HostCommand::ResetWindowLayout:
        if (!initialLayoutState.isEmpty()) {
            dockManager->restoreState(initialLayoutState);
        }
        break;
    case HostEffect::HostCommand::NewWindow: {
        auto *window = new MainWindow(*windowState.state);
        window->setAttribute(Qt::WA_DeleteOnClose);
        window->show();
        break;
    }
    case HostEffect::HostCommand::About:
        QMessageBox::about(this, tr("About Esotereel"),
                           tr("Esotereel\nA collaborative video editor."));
        break;
    }
}

void MainWindow::applyPanelRequest(const QString &panelId,
                                   HostEffect::PanelOperation operation) {
    auto *dock = docks.value(panelId, nullptr);
    if (!dock) {
        qWarning() << "MainWindow: unknown panel:" << panelId;
        return;
    }
    switch (operation) {
    case HostEffect::PanelOperation::Invalid:
        qWarning() << "MainWindow: invalid panel operation ignored:" << panelId;
        break;
    case HostEffect::PanelOperation::Open:
        dock->toggleView(true);
        break;
    case HostEffect::PanelOperation::Close:
        dock->toggleView(false);
        break;
    case HostEffect::PanelOperation::Toggle:
        dock->toggleView(!dock->isVisible());
        break;
    }
}

void MainWindow::reloadPanels() {
    QTimer::singleShot(0, this, [this]() { rebuildMenus(); });
}


} // namespace esotereel::window
