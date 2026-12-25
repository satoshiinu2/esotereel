#include "MainWindow.h"
#include "WidgetManager.h"
#include "ads_globals.h"
#include "dialog/project/RecoveryDialog.h"
#include "dialog/settings/SettingsDialog.h"
#include "esotereel_gui_helper.h"
#include "ActionHost.h"
#include "ffi/Actions.h"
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
namespace {

// 組み込みパネルの安定 ID です。表示名（label）や dock 登録名ではなく
// この ID で識別します（label 上書きで壊れないため）。
// dock 登録名 -> パネル ID
const QMap<QString, QString> &builtinPanelIds() {
    static const QMap<QString, QString> ids = {
        {QStringLiteral("Preview"), QStringLiteral("preview")},
        {QStringLiteral("Timeline"), QStringLiteral("timeline")},
        {QStringLiteral("Assets"), QStringLiteral("assets")},
        {QStringLiteral("Clip Properties"), QStringLiteral("clip_properties")},
        {QStringLiteral("DebugStreams"), QStringLiteral("debug_streams")},
    };
    return ids;
}

// パネル表示切替アクション ID -> パネル ID（チェック状態表示用）
const QMap<QString, QString> &togglePanelActionIds() {
    static const QMap<QString, QString> ids = {
        {QStringLiteral("std:toggle_preview_panel"), QStringLiteral("preview")},
        {QStringLiteral("std:toggle_timeline_panel"), QStringLiteral("timeline")},
        {QStringLiteral("std:toggle_assets_panel"), QStringLiteral("assets")},
        {QStringLiteral("std:toggle_clip_properties_panel"),
         QStringLiteral("clip_properties")},
        {QStringLiteral("std:toggle_debug_streams_panel"),
         QStringLiteral("debug_streams")},
    };
    return ids;
}

// anchor を含むスプリッタの各エリアへ希望サイズを割り当てる。
// 希望値の無いエリア（非表示の DebugStreams など）は現在のサイズを保つ。
void applySplitterSizes(ads::CDockWidget *anchor,
                        const QHash<ads::CDockAreaWidget *, int> &desiredSizes) {
    auto *area = anchor ? anchor->dockAreaWidget() : nullptr;
    auto *splitter = area ? area->parentSplitter() : nullptr;
    if (!splitter) {
        return;
    }
    const QList<int> currentSizes = splitter->sizes();
    QList<int> sizes;
    for (int i = 0; i < splitter->count(); ++i) {
        auto *widgetArea = qobject_cast<ads::CDockAreaWidget *>(splitter->widget(i));
        sizes.append(desiredSizes.value(widgetArea, currentSizes.value(i)));
    }
    splitter->setSizes(sizes);
}

} // namespace

void MainWindow::setupWindowState() {
    this->windowState.camera = new CameraInfo{};
    this->windowState.camera->position = QVector3D(0, 0, 0);
    this->windowState.camera->rotation = QVector3D(0, 0, 0);
    this->windowState.camera->is_orthographic = true;
    this->windowState.camera->orthographic_direction = Direction::Front;
    this->windowState.camera->scale_factor = 1.0;
    this->windowState.camera->fov = 60.0;
}

void MainWindow::setupDockManager() {
    ads::CDockManager::setConfigFlag(ads::CDockManager::AlwaysShowTabs, false);
    this->dockManager = new ads::CDockManager(this);
    setCentralWidget(this->dockManager);

    // タブの文字色をスタイルシートで設定
    this->dockManager->setStyleSheet(
        "ads--CDockWidgetTab { color: palette(mid); font-size: 11px; }" // 非アクティブ（中間色）
        "ads--CDockWidgetTab[activeTab=\"true\"] { color: palette(window-text); "
        "font-weight: bold; }" // アクティブ（標準の文字色）
    );
}

void MainWindow::setupWidgets(WidgetManager &widgetManager) {
    // 配置: 左 Assets / 中央 Preview（大きめ）/ 右 Clip Properties、
    // Timeline は下段全幅。
    // Preview widget（中央）
#ifdef ESOTEREEL_ENABLE_GPU_PREVIEW
    this->previewWidget =
        widgetManager.createWidget<GpuPreviewWidget>("Preview", ads::TopDockWidgetArea, &windowState);
#else
    auto *previewPlaceholder = new QLabel(
        tr("GPU preview is disabled.\nConfigure with -DESOTEREEL_ENABLE_GPU_PREVIEW=ON to enable it."));
    previewPlaceholder->setAlignment(Qt::AlignCenter);
    widgetManager.createDock(previewPlaceholder, "Preview", ads::TopDockWidgetArea);
#endif

    // Timeline widget
    this->timelineWidget =
        widgetManager.createWidget<TimelineWidget>("Timeline", ads::BottomDockWidgetArea, windowState, 0);

#if SHOW_DEBUG_STREAMS
    // Debug Streams widget (hidden by default)
    this->debugStreamsWidget = widgetManager.createWidgetWithReferenceAndVisible<DebugStreamsWidget>(
        "DebugStreams", ads::RightDockWidgetArea, widgetManager.getDock("Preview"), false, &windowState);
#endif

    // Clip Properties panel (requires CommandQueue)（右）
    this->commandQueue = new esotereel::CommandQueue(windowState.state);
    this->clipPropertiesPanel = new ClipPropertiesPanel(windowState.state, *this->commandQueue);
    widgetManager.createDock(clipPropertiesPanel, "Clip Properties", ads::RightDockWidgetArea,
                             widgetManager.getDock("Preview"));

    // Assets panel (synced asset table from the server)（左）
    this->assetsPanel = new AssetsPanel(windowState);
    widgetManager.createDock(assetsPanel, "Assets", ads::LeftDockWidgetArea,
                             widgetManager.getDock("Preview"));

    // 初期サイズ: Preview を大きく取り、左右パネルは控えめにする。
    // スプリッタの実サイズはウィンドウ表示後に確定するため、
    // イベントループ開始後に適用する。
    auto *previewDock = widgetManager.getDock("Preview");
    auto *timelineDock = widgetManager.getDock("Timeline");
    auto *propertiesDock = widgetManager.getDock("Clip Properties");
    auto *assetsDock = widgetManager.getDock("Assets");
    QTimer::singleShot(0, this, [previewDock, timelineDock, propertiesDock, assetsDock]() {
        applySplitterSizes(assetsDock, {{assetsDock->dockAreaWidget(), 260},
                                        {previewDock->dockAreaWidget(), 720},
                                        {propertiesDock->dockAreaWidget(), 300}});
        applySplitterSizes(timelineDock, {{timelineDock->dockAreaWidget(), 240}});
    });

    for (auto it = builtinPanelIds().constBegin(); it != builtinPanelIds().constEnd();
         ++it) {
        if (auto *dock = widgetManager.getDock(it.key())) {
            docks.insert(it.value(), dock);
        }
    }

    // default timeline
    this->windowState.focusedTimeline = timelineWidget;
}

void MainWindow::setupConnections() {
    // Connect timeline selection to clip properties panel
    connect(timelineWidget->canvas, &TimelineCanvasWidget::clipSelectionChanged, this,
            [this](TimelineId timelineId, const std::vector<ClipId> &clipIds) {
                clipPropertiesPanel->setClips(timelineId, clipIds);
            });
}

void MainWindow::setupMenus() {
    rebuildMenus();
}

void MainWindow::rebuildMenus() {
    menuBar()->clear();
    auto menusResult = Actions::menus(windowState.state);
    QVector<MenuInfo> menus;
    if (menusResult.isOk()) {
        menus = menusResult.unwrap();
    }
    if (menus.isEmpty()) {
        // プラグイン読み込み前。読み込み完了通知で作り直します。
        for (const QString &label :
             {tr("File"), tr("Edit"), tr("View"), tr("Window"), tr("Help")}) {
            menuBar()->addMenu(label);
        }
        return;
    }
    for (const MenuInfo &menu : menus) {
        if (!menu.parent.isEmpty()) {
            continue;
        }
        QMenu *top = menuBar()->addMenu(menu.label);
        const QString menuId = menu.id;
        connect(top, &QMenu::aboutToShow, this, [this, menuId, top]() {
            populateMenu(menuId, top);
        });
    }
}

void MainWindow::populateMenu(const QString &menuId, QMenu *menu) {
    menu->clear();
    // サブメニュー（階層定義から）。
    auto menusResult = Actions::menus(windowState.state);
    if (menusResult.isOk()) {
        for (const MenuInfo &child : menusResult.unwrap()) {
            if (child.parent != menuId) {
                continue;
            }
            QMenu *sub = menu->addMenu(child.label);
            const QString childId = child.id;
            connect(sub, &QMenu::aboutToShow, this, [this, childId, sub]() {
                populateMenu(childId, sub);
            });
        }
    }
    // メニュー項目（placements 経由）。文脈タグは対象なしとして
    // when / args フィルタを通します。
    auto actionsResult =
        Actions::listMenu(windowState.state, menuId, {QStringLiteral("empty")});
    if (actionsResult.isError()) {
        qWarning() << "MainWindow: failed to load menu actions for" << menuId << ":"
                   << QString::fromStdString(*actionsResult.getError());
        return;
    }
    QString previousGroup;
    bool first = true;
    for (const ActionInfo &action : actionsResult.unwrap()) {
        if (!first && action.menuGroup != previousGroup) {
            menu->addSeparator();
        }
        first = false;
        previousGroup = action.menuGroup;
        QString label = action.label;
        if (!action.key.isEmpty()) {
            label += QStringLiteral("\t%1").arg(action.key);
        }
        QAction *menuAction = menu->addAction(label);
        if (!action.icon.isEmpty()) {
            menuAction->setIcon(QIcon(action.icon));
        }
        menuAction->setToolTip(action.tooltip);
        // パネル表示切替はチェック状態を現在の表示に合わせます。
        // 識別は label ではなくアクション ID 経由のパネル ID です。
        const QString panelId = togglePanelActionIds().value(action.id);
        if (auto *dock = panelId.isEmpty() ? nullptr : docks.value(panelId, nullptr)) {
            menuAction->setCheckable(true);
            menuAction->setChecked(dock->isVisible());
        }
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

void MainWindow::runHostCommand(const QString &command) {
    if (command == QStringLiteral("open_project")) {
        openProject();
    } else if (command == QStringLiteral("save_project")) {
        saveProject();
    } else if (command == QStringLiteral("save_project_as")) {
        saveProjectAs();
    } else if (command == QStringLiteral("autosave_recovery")) {
        showRecoveryDialog();
    } else if (command == QStringLiteral("open_settings")) {
        openSettingsDialog();
    } else if (command.startsWith(QStringLiteral("toggle_panel:"))) {
        const QString panelId = command.mid(QStringLiteral("toggle_panel:").size());
        if (auto *dock = docks.value(panelId, nullptr)) {
            dock->toggleView(!dock->isVisible());
        } else {
            qWarning() << "MainWindow: unknown panel for toggle:" << panelId;
        }
    } else if (command == QStringLiteral("reset_window_layout")) {
        if (!initialLayoutState.isEmpty()) {
            dockManager->restoreState(initialLayoutState);
        }
    } else if (command == QStringLiteral("new_window")) {
        auto *window = new MainWindow(*windowState.state);
        window->setAttribute(Qt::WA_DeleteOnClose);
        window->show();
    } else if (command == QStringLiteral("about")) {
        QMessageBox::about(this, tr("About Esotereel"),
                           tr("Esotereel\nA collaborative video editor."));
    } else {
        qWarning() << "MainWindow: unknown host command:" << command;
    }
}

MainWindow::MainWindow(ClientState &network, QWidget *parent) : QMainWindow(parent), windowState{&network} {
    setupWindowState();
    resize(1280, 720);
    setWindowTitle("Esotereel");

    setupDockManager();

    WidgetManager widgetManager(dockManager);
    setupWidgets(widgetManager);
    setupActions();
    setupConnections();
    setupMenus();

    // バックグラウンドスレッドの非同期エラーを定期的に回収し、無言で
    // 失敗し続ける状態を避ける（checkAsyncError 参照）。
    asyncErrorTimer = new QTimer(this);
    connect(asyncErrorTimer, &QTimer::timeout, this, &MainWindow::checkAsyncError);
    asyncErrorTimer->start(1000);
}

MainWindow::~MainWindow() {
    delete commandQueue;
}

void MainWindow::markDirtyTimeline(TimelineId timelineId) {
    QTimer::singleShot(0, this, [this]() {
        timelineWidget->canvas->markRowsDirty();
        timelineWidget->canvas->update();
        clipPropertiesPanel->refreshChangedFields();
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
    // 画質設定が変わっていたらプレビューの描画サイズを作り直す。
    if (previewWidget) {
        previewWidget->refreshPreviewQuality();
    }
}

void MainWindow::showRecoveryDialog() {
    dialog::RecoveryDialog recoveryDialog(windowState, this);
    recoveryDialog.exec();
}

void MainWindow::openProject() {
    const QString dir = QFileDialog::getExistingDirectory(this, tr("Open Project Folder"));
    if (dir.isEmpty()) {
        return;
    }
    // まずバージョンだけ確認し、判定に応じて段階表示してから開く。
    windowState.state->requests().inspectProject(dir);
    pollForInspection(dir, 0);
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
        windowState.state->requests().openProject(inspection.path, false);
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
            windowState.state->requests().openProject(inspection.path, true);
        } else if (box.clickedButton() == openButton) {
            windowState.state->requests().openProject(inspection.path, false);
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
            windowState.state->requests().openProject(inspection.path, withBackup);
        }
        break;
    }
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
}

void MainWindow::setupActions() {
    windowState.openPanel = [this](const QString &panelId) { openPanel(panelId); };
    windowState.hostCommand = [this](const QString &command) { runHostCommand(command); };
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
        // 分類コード: 3 = セッション終了、4 = クライアント終了
        // （ErrorHandling の安定コード。文字列パースはしない）。
        const auto handling = result.getErrorHandling();
        if (handling == 3 && !sessionEnded) {
            sessionEnded = true;
            statusBar()->showMessage(message);
            // セッション終了後は操作を受け付けない。再接続は
            // アプリの再起動（新しいセッション）で行う。
            if (dockManager != nullptr) {
                dockManager->setEnabled(false);
            }
            menuBar()->setEnabled(false);
            QMessageBox::critical(
                this, tr("Session Ended"),
                tr("The session has ended and editing is disabled.\n%1\n"
                   "Restart the application to start a new session.")
                    .arg(message));
        } else if (handling == 4) {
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