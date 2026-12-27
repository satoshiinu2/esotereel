#include "Logger.h"
#include "esotereel_gui_helper.h"
#include "ffi/ClientState.h"
#include "ffi/InternalServer.h"
#include "ffi/ProjectFiles.h"
#include "ffi/Requests.h"
#include "ffi/SettingsFiles.h"
#include "ffi/StringView.h"
#include "network/boot.h"
#include "window/MainWindow.h"
#include <QApplication>
#include <QDebug>
#include <QLoggingCategory>
#include <QMessageBox>
#include <QMetaObject>
#include <QProcess>
#include <QRegularExpression>
#include <QTimer>
#include <QWidget>
#include <qcontainerfwd.h>
#include <qdebug.h>
#include <qglobal.h>
#include <stdexcept>

using TimelineId = esotereel_gui_helper::TimelineId;
using namespace esotereel;

Q_LOGGING_CATEGORY(logRust, "lib")

void bootcore(QString corePath);
void startInternalServer();
void onServerStart(bool ok, esotereel_gui_helper::FfiStringView addr_ffi);
void onConnectedCallBack();

window::MainWindow *mainWindow;
ClientState *state;
QString addr;

int main(int argc, char **argv) {
    QApplication app(argc, argv);

    installQtMessageHandler();
    esotereel_gui_helper::init_rust_logger(qtLogCallback);

    QString stdPluginDir = qEnvironmentVariable("ESOTEREEL_PLUGIN_DIR");
    QString workingDir = qEnvironmentVariable("ESOTEREEL_WORKING_DIR");

    esotereel_gui_helper::GuiCallbacks callbacks;

    callbacks.on_test = +[]() {};
    callbacks.mark_dirty_timeline = +[](TimelineId id) { mainWindow->markDirtyTimeline(id); };
    callbacks.on_connected = +[]() { onConnectedCallBack(); };
    callbacks.on_assets_changed = +[]() { mainWindow->refreshAssets(); };
    callbacks.on_actions_changed = +[]() {
        // bootstrap スレッドから呼ばれる。MainWindow 構築前に届いた分は
        // 構築直後の reloadActionToolbars で拾う。
        if (mainWindow) {
            mainWindow->reloadActionToolbars();
        }
    };
    callbacks.on_panels_changed = +[]() {
        if (mainWindow) {
            mainWindow->reloadPanels();
        }
    };

    // 初期化（ClientState 構築・bootstrap・MainWindow 構築）も含めて例外を拾う。
    // ここで投げられると terminate して理由が残らないため、exec だけを囲わない。
    try {
        ClientState n(callbacks, stdPluginDir, workingDir);
        state = &n;

        SettingsFiles::applyQtLogSettings(&n);
        n.logDirectoriesInfo();
        n.bootstrap();

        window::MainWindow w(n);
        mainWindow = &w;
        // bootstrap が先に終わっていた場合の取りこぼし防止。
        w.reloadActionToolbars();
        w.show();

        // 正常終了時にセッションマーカーを消す（異常終了検知用）。
        QObject::connect(&app, &QApplication::aboutToQuit, []() {
            if (state) {
                ProjectFiles::markCleanExit(state);
            }
        });

        startInternalServer();

        return app.exec();
    } catch (const std::runtime_error &e) {
        qCWarning(logRust) << e.what();
        QMessageBox::critical(nullptr, "Critical error", e.what());
        return 1;
    }
}

void startInternalServer() {
    // The internal server listens on ESOTEREEL_SERVER_ADDR when set.
    // Otherwise it binds an ephemeral port (127.0.0.1:0) so the port is
    // rotated on every launch instead of being fixed; the server reports
    // the port the OS actually assigned, and that address is passed back
    // to the client on startup. When setting ESOTEREEL_SERVER_ADDR, use a
    // connectable address (for example 127.0.0.1:23456).
    const QString envAddr = qEnvironmentVariable("ESOTEREEL_SERVER_ADDR").trimmed();
    addr = envAddr.isEmpty() ? QStringLiteral("127.0.0.1:0") : envAddr;
    QString stdPluginDir = qEnvironmentVariable("ESOTEREEL_PLUGIN_DIR");
    QString workingDir = qEnvironmentVariable("ESOTEREEL_WORKING_DIR");

    InternalServer::start(*state, addr, onServerStart, stdPluginDir, workingDir);
}

void onServerStart(bool ok, esotereel_gui_helper::FfiStringView addr_ffi) {
    if (ok) {
        state->run(StringView::toQString(addr_ffi));
    } else {
        qCWarning(logRust) << "Internal server failed to start";
        // このコールバックはサーバースレッドから呼ばれるため、ダイアログの
        // 表示はメインスレッドへキューする。
        QMetaObject::invokeMethod(
            qApp,
            []() {
                QMessageBox::critical(nullptr, "Server error",
                                      "Failed to start the internal server.");
            },
            Qt::QueuedConnection);
    }
}

void onConnectedCallBack() {
    // 前回セッションが異常終了していたら、復旧一覧を先に出す。
    // このコールバックはネットワークスレッドから呼ばれるため、ダイアログの
    // 表示はメインスレッドへキューする（GUI の生成はメインスレッドのみ）。
    auto abnormal = ProjectFiles::previousSessionAbnormal(state);
    if (abnormal.isOk() && abnormal.unwrap()) {
        QMetaObject::invokeMethod(mainWindow, &window::MainWindow::showRecoveryDialog,
                                  Qt::QueuedConnection);
        return;
    }
    state->requests().newProject();
}
