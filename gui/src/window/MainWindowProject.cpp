// プロジェクトの開く／保存・設定・復旧ダイアログ。

#include "MainWindow.h"
#include "WidgetManager.h"
#include "ads_globals.h"
#include "StartupHistory.h"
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

void MainWindow::markDirtyTimeline(TimelineId timelineId) {
    QTimer::singleShot(0, this, [this]() {
        timelineWidget->canvas->markRowsDirty();
        timelineWidget->canvas->update();
        clipPropertiesPanel->refreshChangedFields();
        if (previewWidget) {
            previewWidget->markDirty();
        }
    });
}

void MainWindow::refreshAssets() {
    QTimer::singleShot(0, this, [this]() {
        if (assetsPanel) {
            assetsPanel->reload();
        }
    });
}

void MainWindow::openSettingsDialog() {
    dialog::SettingsDialog settingsDialog(windowState, this);
    settingsDialog.exec();
    reloadActionToolbars();
    if (assetsPanel) {
        assetsPanel->reload();
    }
    // プレビュー設定（画質・スキップ）を読み直す
    if (previewWidget) {
        previewWidget->refreshPreviewSettings();
    }
}

bool MainWindow::showRecoveryDialog() {
    dialog::RecoveryDialog recoveryDialog(windowState, this);
    return recoveryDialog.exec() == QDialog::Accepted;
}

void MainWindow::openProject() {
    const QString dir = QFileDialog::getExistingDirectory(this, tr("Open Project Folder"));
    if (dir.isEmpty()) {
        return;
    }
    openProjectPath(dir);
}

void MainWindow::openProjectPath(const QString &path) {
    // まずバージョンだけ確認し、判定に応じて段階表示してから開く。
    windowState.state->requests().inspectProject(path);
    pollForInspection(path, 0);
}

void MainWindow::pollForInspection(const QString &path, int attempts) {
    auto result = ProjectFiles::takeInspection(windowState.state);
    if (result.isOk()) {
        auto inspection = result.unwrap();
        if (inspection.has_value() && inspection->path == path) {
            confirmAndOpenProject(*inspection);
            return;
        }
    }
    if (attempts >= 50) {
        statusBar()->showMessage(tr("Project inspection timed out: %1").arg(path));
        return;
    }
    QTimer::singleShot(100, this, [this, path, attempts]() { pollForInspection(path, attempts + 1); });
}

void MainWindow::confirmAndOpenProject(const ProjectInspection &inspection) {
    const QString version = tr("%1.%2.%3")
                                .arg(inspection.versionMajor)
                                .arg(inspection.versionMinor)
                                .arg(inspection.versionRevision);
    switch (inspection.status) {
    case CVersionStatus::Compatible:
    case CVersionStatus::NewerRevision: // そのまま開く
        openProjectAndPoll(inspection.path, false);
        break;
    case CVersionStatus::NewerMinor: { // 警告＋バックアップボタン
        QMessageBox box(this);
        box.setIcon(QMessageBox::Warning);
        box.setWindowTitle(tr("Newer Project Version"));
        box.setText(tr("This project was saved by a newer version (%1). "
                       "Opening it here may lose newer data when saved.")
                        .arg(version));
        auto *backupButton = box.addButton(tr("Create Backup and Open"), QMessageBox::AcceptRole);
        auto *openButton = box.addButton(tr("Open Without Backup"), QMessageBox::AcceptRole);
        box.addButton(QMessageBox::Cancel);
        box.exec();
        if (box.clickedButton() == backupButton) {
            openProjectAndPoll(inspection.path, true);
        } else if (box.clickedButton() == openButton) {
            openProjectAndPoll(inspection.path, false);
        }
        break;
    }
    case CVersionStatus::NewerMajor:
    default: { // チェックボックス確認付きの強い警告＋バックアップボタン
        QDialog dialog(this);
        dialog.setWindowTitle(tr("Much Newer Project Version"));
        auto *layout = new QVBoxLayout(&dialog);
        auto *label = new QLabel(tr("This project was saved by a much newer major version (%1). "
                                    "This build may not understand its format. "
                                    "Opening it is strongly discouraged.")
                                     .arg(version));
        label->setWordWrap(true);
        layout->addWidget(label);
        auto *acknowledge = new QCheckBox(tr("I understand the risk and want to open it anyway"));
        layout->addWidget(acknowledge);
        auto *buttons = new QHBoxLayout();
        auto *backupButton = new QPushButton(tr("Create Backup and Open"));
        auto *openButton = new QPushButton(tr("Open Without Backup"));
        auto *cancelButton = new QPushButton(tr("Cancel"));
        backupButton->setEnabled(false);
        openButton->setEnabled(false);
        connect(acknowledge, &QCheckBox::toggled, backupButton, &QPushButton::setEnabled);
        connect(acknowledge, &QCheckBox::toggled, openButton, &QPushButton::setEnabled);
        bool withBackup = true;
        connect(backupButton, &QPushButton::clicked, &dialog,
                [&dialog, &withBackup]() {
                    withBackup = true;
                    dialog.accept();
                });
        connect(openButton, &QPushButton::clicked, &dialog,
                [&dialog, &withBackup]() {
                    withBackup = false;
                    dialog.accept();
                });
        connect(cancelButton, &QPushButton::clicked, &dialog, &QDialog::reject);
        buttons->addWidget(backupButton);
        buttons->addWidget(openButton);
        buttons->addWidget(cancelButton);
        layout->addLayout(buttons);
        if (dialog.exec() == QDialog::Accepted) {
            openProjectAndPoll(inspection.path, withBackup);
        }
        break;
    }
    }
}

void MainWindow::openProjectAndPoll(const QString &path, bool backup) {
    windowState.state->requests().openProject(path, backup);
    pollForOpened(0);
}

void MainWindow::pollForOpened(int attempts) {
    auto result = ProjectFiles::takeOpened(windowState.state);
    if (result.isOk()) {
        auto opened = result.unwrap();
        if (opened.has_value()) {
            // 開けた分だけ最近開いたプロジェクトへ（GUI 側履歴）
            StartupHistory::recordRecentProject(opened->path);
            confirmDesiredDefaultLevel(*opened);
            return;
        }
    }
    if (attempts >= 50) {
        return;
    }
    QTimer::singleShot(100, this, [this, attempts]() { pollForOpened(attempts + 1); });
}

void MainWindow::pollForSaved(int attempts) {
    auto result = ProjectFiles::takeSaved(windowState.state);
    if (result.isOk()) {
        auto saved = result.unwrap();
        if (saved.has_value()) {
            // 保存できた分だけ最近開いたプロジェクトへ（GUI 側履歴）
            StartupHistory::recordRecentProject(*saved);
            return;
        }
    }
    if (attempts >= 50) {
        return;
    }
    QTimer::singleShot(100, this, [this, attempts]() { pollForSaved(attempts + 1); });
}

// プロジェクトの「希望」参加時デフォルトは自動採用しない。
// ホストが確認して初めてセッション設定へ入れる
void MainWindow::confirmDesiredDefaultLevel(const ProjectOpened &opened) {
    if (!opened.desiredDefaultLevel.has_value()) {
        return;
    }
    const CPermissionLevel level = *opened.desiredDefaultLevel;
    QString levelName;
    switch (level) {
    case CPermissionLevel::Visitor:
        levelName = tr("Visitor (view only)");
        break;
    case CPermissionLevel::Member:
        levelName = tr("Member (edit and upload)");
        break;
    case CPermissionLevel::Operator:
        levelName = tr("Operator (member plus asset and project management)");
        break;
    case CPermissionLevel::Host:
    default:
        return;
    }
    const auto answer = QMessageBox::question(
        this, tr("Join Permission"),
        tr("This project requests that new participants join as %1. "
           "Apply this to the current session?")
            .arg(levelName));
    if (answer == QMessageBox::Yes) {
        windowState.state->requests().setDefaultLevel(level);
    }
}

void MainWindow::saveProject() {
    windowState.state->requests().saveProject(false);
}

void MainWindow::saveProjectAs() {
    const QString dir = QFileDialog::getExistingDirectory(this, tr("Save Project As"));
    if (dir.isEmpty()) {
        return;
    }
    bool overwrite = false;
    const bool nonEmpty =
        !QDir(dir).entryList(QDir::AllEntries | QDir::NoDotAndDotDot).isEmpty();
    if (nonEmpty) {
        const auto answer = QMessageBox::question(
            this, tr("Folder Not Empty"),
            tr("The selected folder is not empty. Save anyway and overwrite its contents?"),
            QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
        if (answer != QMessageBox::Yes) {
            return;
        }
        overwrite = true;
    }
    windowState.state->requests().saveProjectAs(dir, overwrite);
    pollForSaved(0);
}


} // namespace esotereel::window
