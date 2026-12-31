// アクションのツールバー・パネル表示・非同期エラー確認。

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

void MainWindow::setupActions() {
    windowState.openPanel = [this](const QString &panelId) { openPanel(panelId); };
    windowState.hostCommand = [this](HostEffect::HostCommand command) { runHostCommand(command); };
    windowState.panelRequest = [this](const QString &panelId,
                                      HostEffect::PanelOperation operation) {
        applyPanelRequest(panelId, operation);
    };
    QTimer::singleShot(0, this, [this]() {
        initialLayoutState = dockManager->saveState();
    });
    auto errors = Actions::errors(windowState.state);
    if (errors.isOk()) {
        for (const QString &error : errors.unwrap()) {
            qWarning() << "MainWindow: disabled action/panel:" << error;
            statusBar()->showMessage(error, 10000);
        }
    }
}

void MainWindow::reloadActionToolbars() {
    QTimer::singleShot(0, this, [this]() {
        rebuildMenus();
        if (!timelineWidget) {
            return;
        }
        timelineWidget->toolbar->loadActions(windowState, QStringLiteral("timeline_toolbar"),
                                             *timelineWidget->canvas);
        if (assetsPanel) {
            assetsPanel->reloadNavBar();
        }
    });
}

void MainWindow::openPanel(const QString &panelId) {
    if (QWidget *existing = openPanels.value(panelId, nullptr)) {
        existing->show();
        existing->raise();
        existing->activateWindow();
        return;
    }
    auto panels = Actions::panels(windowState.state);
    if (panels.isError()) {
        qWarning() << "MainWindow: failed to list panels:"
                   << QString::fromStdString(*panels.getError());
        return;
    }
    for (const PanelInfo &panel : panels.unwrap()) {
        if (panel.id != panelId) {
            continue;
        }
        auto *quick = new QQuickWidget();
        quick->setResizeMode(QQuickWidget::SizeRootObjectToView);
        quick->setSource(QUrl::fromLocalFile(panel.qmlPath));
        if (quick->status() == QQuickWidget::Error) {
            qWarning() << "MainWindow: QML panel" << panelId << "failed to load:"
                       << quick->errors();
            delete quick;
            return;
        }
        if (panel.kind == QStringLiteral("dock")) {
            ads::DockWidgetArea area = ads::RightDockWidgetArea;
            if (panel.dockPosition == QStringLiteral("left")) {
                area = ads::LeftDockWidgetArea;
            } else if (panel.dockPosition == QStringLiteral("top")) {
                area = ads::TopDockWidgetArea;
            } else if (panel.dockPosition == QStringLiteral("bottom")) {
                area = ads::BottomDockWidgetArea;
            }
            auto *dock = new ads::CDockWidget(dockManager, panel.title);
            dock->setWidget(quick);
            dockManager->addDockWidget(area, dock);
            openPanels.insert(panelId, dock);
            connect(dock, &QObject::destroyed, this,
                    [this, panelId]() { openPanels.remove(panelId); });
        } else {
            auto *dialog = new QDialog(this);
            dialog->setWindowTitle(panel.title);
            auto *layout = new QVBoxLayout(dialog);
            layout->setContentsMargins(0, 0, 0, 0);
            layout->addWidget(quick);
            dialog->resize(420, 300);
            openPanels.insert(panelId, dialog);
            connect(dialog, &QObject::destroyed, this,
                    [this, panelId]() { openPanels.remove(panelId); });
            dialog->show();
        }
        return;
    }
    qWarning() << "MainWindow: panel not found:" << panelId;
}

void MainWindow::checkAsyncError() {
    auto result = windowState.state->takeAsyncError();
    if (result.isError()) {
        auto err = result.getError();
        const QString message = QString::fromStdString(*err);
        qWarning() << "MainWindow: async error:" << message;
        // 分類コード: 4 = セッション終了、5 = クライアント終了（0 = 成功）
        // （ErrorHandling の安定コード。文字列パースはしない）。
        const auto handling = result.getErrorHandling();
        if (handling == 4 && !sessionEnded) {
            sessionEnded = true;
            statusBar()->showMessage(message);
            // セッション終了後は操作を受け付けない。起動時選択へ戻して
            // 選び直せるようにする（再起動は不要）
            if (dockManager != nullptr) {
                dockManager->setEnabled(false);
            }
            menuBar()->setEnabled(false);
            QMessageBox::critical(
                this, tr("Session Ended"),
                tr("The session has ended and editing is disabled.\n%1").arg(message));
            if (returnToStartup) {
                returnToStartup(true);
            }
        } else if (handling == 5) {
            QMessageBox::critical(this, tr("Fatal Error"), message);
            close();
        } else {
            statusBar()->showMessage(message);
        }
    }
    if (!sessionEnded) {
        checkKindSelectionPrompt();
    }
}

void MainWindow::resetForNewSession() {
    sessionEnded = false;
    if (dockManager != nullptr) {
        dockManager->setEnabled(true);
    }
    menuBar()->setEnabled(true);
}

void MainWindow::checkKindSelectionPrompt() {
    if (kindPromptOpen) {
        return;
    }
    auto result = windowState.state->takeKindSelectionPrompt();
    if (result.isError()) {
        qWarning() << "MainWindow: takeKindSelectionPrompt failed:"
                   << QString::fromStdString(*result.getError());
        return;
    }
    const auto prompt = result.unwrap();
    if (!prompt.has_value()) {
        return;
    }
    kindPromptOpen = true;
    bool ok = false;
    const QString kindId = QInputDialog::getItem(
        this, tr("Select Clip Kind"),
        tr("No clip kind matched %1.\nSelect a kind to add it as:")
            .arg(QFileInfo(prompt->path).fileName()),
        prompt->candidates, 0, false, &ok);
    kindPromptOpen = false;
    if (!ok || kindId.isEmpty()) {
        return;
    }
    auto addResult = commandQueue->addClipFromAssetWithKindAt(
        prompt->timelineId, prompt->position, prompt->layerId, prompt->assetId,
        kindId.toStdString());
    if (addResult.isError()) {
        qWarning() << "MainWindow: addClipFromAssetWithKindAt failed:"
                   << QString::fromStdString(*addResult.getError());
        statusBar()->showMessage(QString::fromStdString(*addResult.getError()));
        return;
    }
    commandQueue->sendAll();
}

} // namespace esotereel::window
