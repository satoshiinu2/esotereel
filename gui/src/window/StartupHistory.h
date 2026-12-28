#pragma once

#include <QDateTime>
#include <QString>
#include <QVector>

namespace esotereel::window {

// 最近開いたプロジェクト1件（GUI 側履歴）
struct RecentProject {
    QString path;
    // 表示名。プロジェクト名の仕組みが無いためフォルダ名
    QString name;
    QDateTime lastOpened;
};

// 接続先履歴1件（GUI 側履歴）
struct ConnectionHistoryEntry {
    QString address;
    // 表示名。未設定なら空
    QString label;
    QDateTime lastConnected;
};

// 起動時選択の履歴。保持は GUI 側のみ（QSettings）
// サーバー／プロジェクトファイルには入れない
class StartupHistory {
  public:
    static QVector<RecentProject> recentProjects();
    static void recordRecentProject(const QString &path);
    static void removeRecentProject(const QString &path);

    static QVector<ConnectionHistoryEntry> connections();
    // label 空なら既存ラベルを保持
    static void recordConnection(const QString &address, const QString &label);
    static void removeConnection(const QString &address);
};

} // namespace esotereel::window
