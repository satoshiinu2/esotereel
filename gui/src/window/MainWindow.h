#pragma once
#include "ffi/Requests.h"
#include "ffi/Actions.h"
#include "ffi/project/CommandQueue.h"
#include <DockManager.h>
#include <QAction>
#include <QMainWindow>
#include <QMap>
#include <QMenu>
#include <QTimer>
#include <functional>
#include <cstddef>

namespace esotereel_gui_helper {
struct CameraInfo;
enum class Direction;
} // namespace esotereel_gui_helper

namespace esotereel {
class ClientState;
struct ProjectInspection;
struct ProjectOpened;
} // namespace esotereel

namespace esotereel::window {
using CameraInfo = esotereel_gui_helper::CameraInfo;
using Direction = esotereel_gui_helper::Direction;

class TimelineWidget;

class GpuPreviewWidget;

class DebugStreamsWidget;

class ClipPropertiesPanel;

class AssetsPanel;

class WidgetManager;

namespace dialog {
class SettingsDialog;
} // namespace dialog

struct WindowGState {
    ClientState *const state;
    TimelineWidget *focusedTimeline = nullptr;
    CameraInfo *camera{};
    // open_panel アクションの表示先（MainWindow が設定）
    std::function<void(const QString &)> openPanel;
    // ctx.host_command の適用先（MainWindow が設定）
    std::function<void(HostEffect::HostCommand)> hostCommand;
    // 型付きパネル操作要求の適用先（MainWindow が設定）
    std::function<void(const QString &, HostEffect::PanelOperation)> panelRequest;
};

class MainWindow : public QMainWindow {
    Q_OBJECT
  public:
    explicit MainWindow(ClientState &network, QWidget *parent = nullptr);
    ~MainWindow();

    void markDirtyTimeline(TimelineId timelineId);

    // アセット表の同期が届いたら Assets パネルを読み直す
    // （ネットワークスレッドから呼ばれるため、実処理はメインスレッドへキューする）。
    void refreshAssets();

    // 異常終了検知時に復旧一覧ダイアログを出す（main.cpp の接続時処理から）。
    // 復元／新規を選んだら true、閉じたら false
    bool showRecoveryDialog();

    // 指定フォルダのプロジェクトを開く（起動時選択・メニュー共通）
    void openProjectPath(const QString &path);

    // 起動時選択へ戻る要求（main.cpp が設定）。
    // 引数はセッション終了経由かどうか（閉じる操作は false）
    std::function<void(bool)> returnToStartup;

    // 新しいセッション用に編集無効化を解除する
    void resetForNewSession();

    // ツールバー・アセットナビバーをレジストリから作り直す
    // bootstrap スレッドからも呼ばれるためメインスレッドへキュー
    void reloadActionToolbars();

  protected:
    WindowGState windowState;

  private slots:
    void openSettingsDialog();
    void openProject();
    void saveProject();
    void saveProjectAs();
    void checkAsyncError();
    void checkKindSelectionPrompt();

  private:
    void pollForInspection(const QString &path, int attempts);
    void confirmAndOpenProject(const ProjectInspection &inspection);
    void openProjectAndPoll(const QString &path, bool backup);
    void pollForOpened(int attempts);
    void pollForSaved(int attempts);
    void confirmDesiredDefaultLevel(const ProjectOpened &opened);

  private:
    void setupWindowState();
    void setupDockManager();
    void setupWidgets(WidgetManager &widgetManager);
    void setupConnections();
    void setupMenus();
    void rebuildMenus();
    void populateMenu(const QString &menuId, QMenu *menu);
    void runHostCommand(HostEffect::HostCommand command);
    void applyPanelRequest(const QString &panelId, HostEffect::PanelOperation operation);
  public:
    // パネルレジストリ変更通知（メインスレッドへキューしてメニューを作り直す）。
    void reloadPanels();

  private:
    void setupActions();
    void openPanel(const QString &panelId);

    ads::CDockManager *dockManager;
    QMap<QString, ads::CDockWidget *> docks;
    QByteArray initialLayoutState;
    QTimer *asyncErrorTimer;
    GpuPreviewWidget *previewWidget = nullptr;
    TimelineWidget *timelineWidget;
    DebugStreamsWidget *debugStreamsWidget;
    ClipPropertiesPanel *clipPropertiesPanel;
    AssetsPanel *assetsPanel;
    esotereel::CommandQueue *commandQueue;
    // 開いている QML パネル（単一インスタンス、panel id -> widget）。
    QMap<QString, QWidget *> openPanels;
    bool kindPromptOpen = false;
    bool sessionEnded = false;
};

} // namespace esotereel::window
