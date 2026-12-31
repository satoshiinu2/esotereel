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
#include <cstdio>
#include <stdexcept>

using TimelineId = esotereel_gui_helper::TimelineId;
using namespace esotereel;

Q_LOGGING_CATEGORY(logRust, "lib")

void bootcore(QString corePath);
void startInternalServer();
void onServerStart(bool ok, esotereel_gui_helper::FfiStringView addr_ffi);
void onConnectedCallBack();
// 起動時選択を表示して接続する。Quit なら false
bool runStartupSelection(bool sessionEnded, bool initial);
// 選択内容で接続する
void connectStartupChoice(bool sessionEnded);

window::MainWindow *mainWindow;
ClientState *state;
QString addr;
// Remote 接続先。空なら内蔵サーバー（Local）
QString connectAddr;
// Remote 接続先ラベル（履歴用、空可）
QString connectLabel;
// 起動時に開くプロジェクト。空なら新規／復旧の従来フロー
QString startupProjectPath;
// --plugin-dir／--working-dir。空なら既定パス
QString stdPluginDir;
QString workingDir;
// 内蔵サーバーの実アドレスと再利用可否（閉じて Local へ戻るとき再接続）
QString internalServerAddr;
bool internalServerReusable = false;
// 現在 Remote 接続かどうか
bool currentIsRemote = false;
// 接続済みか（復旧ダイアログは初回だけ）
bool connectedOnce = false;
// 起動時選択の再入防止
bool startupSelectionOpen = false;

struct StartupArgs {
    QString connectAddr;
    bool startLocal = false;
    bool help = false;
};

const char *const kGuiUsage =
    "usage: esotereel_gui [options]\n"
    "  --connect <addr>       join a remote server (skips the startup dialog)\n"
    "  --local                start locally with a new project (skips the startup dialog)\n"
    "  --plugin-dir <path>    standard plugin directory\n"
    "  --working-dir <path>   working directory";

// 起動引数の解析。未知の引数・値不足・重複・競合はエラー
// （単体サーバー側と同じ流儀。無言でどちらかを勝たせない）
// Qt／OS の単一ダッシュ引数は素通し
bool parseStartupArgs(const QStringList &args, StartupArgs &out, QString &error) {
    for (int i = 1; i < args.size(); ++i) {
        const QString arg = args.at(i);
        QString *valueTarget = nullptr;
        if (arg == QStringLiteral("--connect")) {
            valueTarget = &out.connectAddr;
        } else if (arg == QStringLiteral("--plugin-dir")) {
            valueTarget = &stdPluginDir;
        } else if (arg == QStringLiteral("--working-dir")) {
            valueTarget = &workingDir;
        } else if (arg == QStringLiteral("--local")) {
            out.startLocal = true;
            continue;
        } else if (arg == QStringLiteral("--help") || arg == QStringLiteral("-h")) {
            out.help = true;
            continue;
        } else if (arg.startsWith(QLatin1Char('-')) && !arg.startsWith(QStringLiteral("--"))) {
            continue;
        } else {
            error = QStringLiteral("unknown argument: %1").arg(arg);
            return false;
        }
        if (!valueTarget->isEmpty()) {
            error = QStringLiteral("duplicate argument: %1").arg(arg);
            return false;
        }
        if (i + 1 >= args.size() || args.at(i + 1).trimmed().isEmpty()) {
            error = QStringLiteral("%1 requires a value").arg(arg);
            return false;
        }
        *valueTarget = args.at(++i).trimmed();
    }
    if (!out.connectAddr.isEmpty() && out.startLocal) {
        error = QStringLiteral("--connect and --local cannot be used together");
        return false;
    }
    return true;
}

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    // QSettings の保存先（起動時履歴は GUI 側のみ）
    QCoreApplication::setOrganizationName(QStringLiteral("Esotereel"));
    QCoreApplication::setApplicationName(QStringLiteral("Esotereel"));

    // 引数エラーは ClientState 構築前（セッションマーカー作成前）に弾く
    StartupArgs startupArgs;
    QString argError;
    if (!parseStartupArgs(app.arguments(), startupArgs, argError)) {
        std::fprintf(stderr, "%s\n%s\n", qPrintable(argError), kGuiUsage);
        return 2;
    }
    if (startupArgs.help) {
        std::fprintf(stdout, "%s\n", kGuiUsage);
        return 0;
    }
    connectAddr = startupArgs.connectAddr;
    const bool startLocal = startupArgs.startLocal;

    installQtMessageHandler();
    esotereel_gui_helper::init_rust_logger(qtLogCallback);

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

        // 起動時選択: --connect <addr> は Remote 参加、--local は
        // 新規プロジェクトで Local 開始。どちらも無ければ起動ダイアログ
        // （最近のプロジェクト／接続先履歴）
        // メインウィンドウを先に出し、起動ダイアログはその上に重ねる
        w.show();
        // セッション終了・プロジェクトを閉じたときも同じ選択へ戻る
        w.returnToStartup = [](bool sessionEnded) {
            QMetaObject::invokeMethod(
                qApp, [sessionEnded]() { runStartupSelection(sessionEnded, false); },
                Qt::QueuedConnection);
        };
        if (connectAddr.isEmpty() && !startLocal) {
            if (!runStartupSelection(false, true)) {
                return 0;
            }
        } else {
            currentIsRemote = !connectAddr.isEmpty();
            if (currentIsRemote) {
                state->run(connectAddr);
            } else {
                startInternalServer();
            }
        }

        return app.exec();
    } catch (const std::runtime_error &e) {
        qCWarning(logRust) << e.what();
        QMessageBox::critical(nullptr, "Critical error", e.what());
        return 1;
    }
}

void startInternalServer() {
    // 内蔵サーバーは loopback の空きポート固定（起動ごとに変わる）。
    // 実ポートはサーバーが報告しクライアントへ渡す。外部公開は
    // 単体サーバー側の起動引数で明示する
    addr = QStringLiteral("127.0.0.1:0");

    InternalServer::start(*state, addr, onServerStart, stdPluginDir, workingDir);
}

void onServerStart(bool ok, esotereel_gui_helper::FfiStringView addr_ffi) {
    if (ok) {
        internalServerAddr = StringView::toQString(addr_ffi);
        internalServerReusable = true;
        state->run(internalServerAddr);
    } else {
        internalServerReusable = false;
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
        connectedOnce = true;
        // Remote 参加。新規プロジェクトは作らず、既存の状態を取りに行く
        // （参加時デフォルトはビジター。昇格はホスト側が行う）
        state->requests().projectAll();
        return;
    }
    // 復旧ダイアログは初回接続だけ（再接続で出し直さない）
    if (connectedOnce) {
        if (!startupProjectPath.isEmpty()) {
            QMetaObject::invokeMethod(
                mainWindow, []() { mainWindow->openProjectPath(startupProjectPath); },
                Qt::QueuedConnection);
            return;
        }
        state->requests().newProject();
        return;
    }
    connectedOnce = true;
    // 異常終了時は復旧ダイアログが起動時選択より先
    // 復元／新規を選んだら起動時選択は捨てる（要求済みのため）。
    // 選ばず閉じた場合だけ起動時選択を実行する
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
                } else if (!handled) {
                    // 起動時選択が新規（--local／ダイアログ）の場合
                    state->requests().newProject();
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

bool runStartupSelection(bool sessionEnded, bool initial) {
    if (startupSelectionOpen) {
        return true;
    }
    startupSelectionOpen = true;
    window::dialog::StartupDialog startupDialog(mainWindow);
    const bool accepted = startupDialog.exec() == QDialog::Accepted;
    startupSelectionOpen = false;
    if (!accepted) {
        // Quit。exec 前（初回）は aboutToQuit が発火しないため
        // ここでマーカーを消す（次回の誤復旧防止）
        ProjectFiles::markCleanExit(state);
        if (!initial) {
            qApp->quit();
        }
        return false;
    }
    const window::dialog::StartupChoice choice = startupDialog.choice();
    connectAddr.clear();
    connectLabel.clear();
    startupProjectPath.clear();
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
    connectStartupChoice(sessionEnded);
    return true;
}

void connectStartupChoice(bool sessionEnded) {
    currentIsRemote = !connectAddr.isEmpty();
    // 意図的切断（セッション終了として報告されない）。
    // Remote へ繋ぐときは Local トークンを消す（提示は内蔵接続だけ）
    state->disconnect(currentIsRemote);
    mainWindow->resetForNewSession();
    if (currentIsRemote) {
        internalServerReusable = false;
        state->run(connectAddr);
        return;
    }
    // 閉じて Local へ戻る場合は内蔵サーバーへ再接続（旧サーバーを
    // 孤児化しない）。セッション終了経由はサーバー死亡の可能性が
    // あるため起動し直す
    if (!sessionEnded && internalServerReusable && !internalServerAddr.isEmpty()) {
        state->run(internalServerAddr);
        return;
    }
    startInternalServer();
}
