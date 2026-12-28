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
#include "window/StartupHistory.h"
#include "window/dialog/project/StartupDialog.h"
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
// Remote 接続先。空なら内蔵サーバー（Local）
QString connectAddr;
// Remote 接続先ラベル（履歴用、空可）
QString connectLabel;
// 起動時に開くプロジェクト。空なら新規／復旧の従来フロー
QString startupProjectPath;

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    // QSettings の保存先（起動時履歴は GUI 側のみ）
    QCoreApplication::setOrganizationName(QStringLiteral("Esotereel"));
    QCoreApplication::setApplicationName(QStringLiteral("Esotereel"));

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

        // 正常終了時にセッションマーカーを消す（異常終了検知用）。
        QObject::connect(&app, &QApplication::aboutToQuit, []() {
            if (state) {
                ProjectFiles::markCleanExit(state);
            }
        });

        // 起動時選択: --connect <addr>／ESOTEREEL_CONNECT_ADDR は
        // Remote 参加、--local は新規プロジェクトで Local 開始。
        // どちらも無ければ起動ダイアログ（最近のプロジェクト／接続先履歴）
        const QStringList args = app.arguments();
        const int connectIndex = args.indexOf(QStringLiteral("--connect"));
        if (connectIndex >= 0 && connectIndex + 1 < args.size()) {
            connectAddr = args.at(connectIndex + 1).trimmed();
        }
        if (connectAddr.isEmpty()) {
            connectAddr = qEnvironmentVariable("ESOTEREEL_CONNECT_ADDR").trimmed();
        }
        const bool startLocal = args.contains(QStringLiteral("--local"));
        // メインウィンドウを先に出し、起動ダイアログはその上に重ねる
        w.show();
        if (connectAddr.isEmpty() && !startLocal) {
            window::dialog::StartupDialog startupDialog(&w);
            if (startupDialog.exec() != QDialog::Accepted) {
                return 0;
            }
            const window::dialog::StartupChoice choice = startupDialog.choice();
            switch (choice.kind) {
            case window::dialog::StartupChoiceKind::LocalNewProject:
                break;
            case window::dialog::StartupChoiceKind::LocalOpenProject:
                startupProjectPath = choice.projectPath;
                break;
            case window::dialog::StartupChoiceKind::RemoteConnect:
                connectAddr = choice.address;
                connectLabel = choice.label;
                break;
            }
        }
        if (connectAddr.isEmpty()) {
            startInternalServer();
        } else {
            state->run(connectAddr);
        }

        return app.exec();
    } catch (const std::runtime_error &e) {
        qCWarning(logRust) << e.what();
        QMessageBox::critical(nullptr, "Critical error", e.what());
        return 1;
    }
}

void startInternalServer() {
    // ESOTEREEL_SERVER_ADDR 指定時はそのアドレス、無指定は
    // 127.0.0.1:0（起動ごとに変わる）。実ポートはサーバーが報告し
    // クライアントへ渡す。指定時は接続可能なアドレスにすること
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
    if (!connectAddr.isEmpty()) {
        // 繋がった分だけ接続先履歴へ（GUI 側履歴、メインスレッドで書く）
        QMetaObject::invokeMethod(
            qApp,
            []() { window::StartupHistory::recordConnection(connectAddr, connectLabel); },
            Qt::QueuedConnection);
        // Remote 参加。新規プロジェクトは作らず、既存の状態を取りに行く
        // （参加時デフォルトはビジター。昇格はホスト側が行う）
        state->requests().projectAll();
        return;
    }
    // 異常終了時は復旧一覧を先に出す
    // ネットワークスレッドから呼ばれるためメインスレッドへキュー
    // （GUI 生成はメインスレッドのみ）
    auto abnormal = ProjectFiles::previousSessionAbnormal(state);
    if (abnormal.isOk() && abnormal.unwrap()) {
        QMetaObject::invokeMethod(
            mainWindow,
            []() {
                const bool handled = mainWindow->showRecoveryDialog();
                if (!handled && !startupProjectPath.isEmpty()) {
                    mainWindow->openProjectPath(startupProjectPath);
                }
            },
            Qt::QueuedConnection);
        return;
    }
    if (!startupProjectPath.isEmpty()) {
        QMetaObject::invokeMethod(
            mainWindow, []() { mainWindow->openProjectPath(startupProjectPath); },
            Qt::QueuedConnection);
        return;
    }
    state->requests().newProject();
}
