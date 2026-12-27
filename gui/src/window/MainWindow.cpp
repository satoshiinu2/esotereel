// メインウィンドウ本体（構築・ドック・ウィジェット配置）。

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


} // namespace esotereel::window
