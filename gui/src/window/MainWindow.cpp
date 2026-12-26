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
namespace {

ads::DockWidgetArea panelArea(const QString &area) {
    if (area == QStringLiteral("left")) {
        return ads::LeftDockWidgetArea;
    }
    if (area == QStringLiteral("right")) {
        return ads::RightDockWidgetArea;
    }
    if (area == QStringLiteral("bottom")) {
        return ads::BottomDockWidgetArea;
    }
    return ads::TopDockWidgetArea;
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
    // Timeline は下段全幅。定義は gui-lib のパネルレジストリへ申告し、
    // dock 作成と Window メニューはレジストリを見て行います。
    // 中身（Qt ウィジェット）の対応表だけが GUI 側に残ります。
    const QVector<PanelDefinition> definitions = {
        {QStringLiteral("core:preview"), tr("Preview"), QString(),
         QStringLiteral("top"), true, true},
        {QStringLiteral("core:timeline"), tr("Timeline"), QString(),
         QStringLiteral("bottom"), true, true},
#if SHOW_DEBUG_STREAMS
        {QStringLiteral("core:debug_streams"), tr("Debug Streams"), QString(),
         QStringLiteral("right"), true, false},
#endif
        {QStringLiteral("core:clip_properties"), tr("Clip Properties"), QString(),
         QStringLiteral("right"), true, true},
        {QStringLiteral("core:assets"), tr("Assets"), QString(),
         QStringLiteral("left"), true, true},
    };
    auto vocabRegistered = Vocab::registerVocab(windowState.state);
    if (vocabRegistered.isError()) {
        qWarning() << "MainWindow: failed to register vocab:"
                   << QString::fromStdString(*vocabRegistered.getError());
    }
    auto registered = Panels::registerPanels(windowState.state, definitions);
    if (registered.isError()) {
        qWarning() << "MainWindow: failed to register panels:"
                   << QString::fromStdString(*registered.getError());
    }
    QVector<PanelDefinition> panels = definitions;
    auto listed = Panels::list(windowState.state);
    if (listed.isOk() && !listed.unwrap().isEmpty()) {
        panels = listed.unwrap();
    }

    this->commandQueue = new esotereel::CommandQueue(windowState.state);
    const QMap<QString, std::function<QWidget *()>> factories = {
        {QStringLiteral("core:preview"),
         [this]() -> QWidget * {
#ifdef ESOTEREEL_ENABLE_GPU_PREVIEW
             this->previewWidget = new GpuPreviewWidget(&windowState);
             return this->previewWidget;
#else
             return new QLabel(
                 tr("GPU preview is disabled.\nConfigure with "
                    "-DESOTEREEL_ENABLE_GPU_PREVIEW=ON to enable it."));
#endif
         }},
        {QStringLiteral("core:timeline"),
         [this]() -> QWidget * {
             this->timelineWidget = new TimelineWidget(windowState, 0);
             return this->timelineWidget;
         }},
#if SHOW_DEBUG_STREAMS
        {QStringLiteral("core:debug_streams"),
         [this]() -> QWidget * {
             this->debugStreamsWidget = new DebugStreamsWidget(&windowState);
             return this->debugStreamsWidget;
         }},
#endif
        {QStringLiteral("core:clip_properties"),
         [this]() -> QWidget * {
             this->clipPropertiesPanel =
                 new ClipPropertiesPanel(windowState.state, *this->commandQueue);
             return this->clipPropertiesPanel;
         }},
        {QStringLiteral("core:assets"),
         [this]() -> QWidget * {
             this->assetsPanel = new AssetsPanel(windowState);
             return this->assetsPanel;
         }},
    };

    for (const PanelDefinition &definition : panels) {
        auto factory = factories.value(definition.id);
        if (!factory) {
            continue;
        }
        const ads::DockWidgetArea area = panelArea(definition.defaultArea);
        // 左右パネルは Preview のエリアを基準に割ります。
        ads::CDockWidget *reference = nullptr;
        if (area == ads::LeftDockWidgetArea || area == ads::RightDockWidgetArea) {
            reference = widgetManager.getDock(QStringLiteral("core:preview"));
        }
        widgetManager.createDock(factory(), definition.id, definition.label, area,
                                 reference, definition.defaultVisible,
                                 definition.closable);
    }
    docks = widgetManager.docks();

    // 初期サイズ: Preview を大きく取り、左右パネルは控えめにする。
    // スプリッタの実サイズはウィンドウ表示後に確定するため、
    // イベントループ開始後に適用する。
    auto *previewDock = docks.value(QStringLiteral("core:preview"));
    auto *timelineDock = docks.value(QStringLiteral("core:timeline"));
    auto *propertiesDock = docks.value(QStringLiteral("core:clip_properties"));
    auto *assetsDock = docks.value(QStringLiteral("core:assets"));
    QTimer::singleShot(0, this, [previewDock, timelineDock, propertiesDock, assetsDock]() {
        applySplitterSizes(assetsDock, {{assetsDock->dockAreaWidget(), 260},
                                        {previewDock->dockAreaWidget(), 720},
                                        {propertiesDock->dockAreaWidget(), 300}});
        applySplitterSizes(timelineDock, {{timelineDock->dockAreaWidget(), 240}});
    });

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
        Actions::listMenu(windowState.state, menuId, {QString::fromLatin1(vocab::kTagEmpty)});
    if (actionsResult.isError()) {
        qWarning() << "MainWindow: failed to load menu actions for" << menuId << ":"
                   << QString::fromStdString(*actionsResult.getError());
        return;
    }
    // Window メニューのパネル項目はレジストリから自動生成します。
    bool hasPanelItems = false;
    if (menuId == QStringLiteral("window")) {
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
    QString previousGroup;
    bool first = true;
    for (const ActionInfo &action : actionsResult.unwrap()) {
        if (!first && action.menuGroup != previousGroup) {
            menu->addSeparator();
        }
        if (first && hasPanelItems) {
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

void MainWindow::applyPanelRequest(const QString &panelId,
                                   HostEffect::PanelOperation operation) {
    auto *dock = docks.value(panelId, nullptr);
    if (!dock) {
        qWarning() << "MainWindow: unknown panel:" << panelId;
        return;
    }
    switch (operation) {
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