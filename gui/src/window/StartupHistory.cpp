#include "StartupHistory.h"

#include <QDir>
#include <QFileInfo>
#include <QSettings>
#include <algorithm>

namespace esotereel::window {
namespace {

// 履歴の保持件数
constexpr int kMaxEntries = 20;

QSettings settings() {
    // 組織名／アプリ名は main で設定。GUI 側だけの保存
    return QSettings();
}

QString normalizedPath(const QString &path) {
    return QDir::cleanPath(path.trimmed());
}

QString displayNameForPath(const QString &path) {
    const QString name = QFileInfo(path).fileName();
    return name.isEmpty() ? path : name;
}

void saveRecentProjects(const QVector<RecentProject> &entries) {
    QSettings store = settings();
    store.beginWriteArray(QStringLiteral("startup/recentProjects"),
                          static_cast<int>(entries.size()));
    for (int i = 0; i < entries.size(); ++i) {
        store.setArrayIndex(i);
        store.setValue(QStringLiteral("path"), entries.at(i).path);
        store.setValue(QStringLiteral("name"), entries.at(i).name);
        store.setValue(QStringLiteral("lastOpened"),
                       entries.at(i).lastOpened.toString(Qt::ISODate));
    }
    store.endArray();
    store.sync();
}

void saveConnections(const QVector<ConnectionHistoryEntry> &entries) {
    QSettings store = settings();
    store.beginWriteArray(QStringLiteral("startup/connections"),
                          static_cast<int>(entries.size()));
    for (int i = 0; i < entries.size(); ++i) {
        store.setArrayIndex(i);
        store.setValue(QStringLiteral("address"), entries.at(i).address);
        store.setValue(QStringLiteral("label"), entries.at(i).label);
        store.setValue(QStringLiteral("lastConnected"),
                       entries.at(i).lastConnected.toString(Qt::ISODate));
    }
    store.endArray();
    store.sync();
}

} // namespace

QVector<RecentProject> StartupHistory::recentProjects() {
    QSettings store = settings();
    QVector<RecentProject> entries;
    const int size = store.beginReadArray(QStringLiteral("startup/recentProjects"));
    for (int i = 0; i < size; ++i) {
        store.setArrayIndex(i);
        RecentProject entry;
        entry.path = normalizedPath(store.value(QStringLiteral("path")).toString());
        entry.name = store.value(QStringLiteral("name")).toString().trimmed();
        entry.lastOpened = QDateTime::fromString(
            store.value(QStringLiteral("lastOpened")).toString(), Qt::ISODate);
        if (entry.path.isEmpty()) {
            continue;
        }
        if (entry.name.isEmpty()) {
            entry.name = displayNameForPath(entry.path);
        }
        entries.push_back(entry);
    }
    store.endArray();
    std::sort(entries.begin(), entries.end(),
              [](const RecentProject &a, const RecentProject &b) {
                  return a.lastOpened > b.lastOpened;
              });
    return entries;
}

void StartupHistory::recordRecentProject(const QString &path) {
    const QString normalized = normalizedPath(path);
    if (normalized.isEmpty()) {
        return;
    }
    QVector<RecentProject> entries = recentProjects();
    entries.erase(std::remove_if(entries.begin(), entries.end(),
                                 [&normalized](const RecentProject &entry) {
                                     return entry.path == normalized;
                                 }),
                  entries.end());
    entries.prepend(RecentProject{normalized, displayNameForPath(normalized),
                                  QDateTime::currentDateTime()});
    if (entries.size() > kMaxEntries) {
        entries.resize(kMaxEntries);
    }
    saveRecentProjects(entries);
}

void StartupHistory::removeRecentProject(const QString &path) {
    const QString normalized = normalizedPath(path);
    QVector<RecentProject> entries = recentProjects();
    entries.erase(std::remove_if(entries.begin(), entries.end(),
                                 [&normalized](const RecentProject &entry) {
                                     return entry.path == normalized;
                                 }),
                  entries.end());
    saveRecentProjects(entries);
}

QVector<ConnectionHistoryEntry> StartupHistory::connections() {
    QSettings store = settings();
    QVector<ConnectionHistoryEntry> entries;
    const int size = store.beginReadArray(QStringLiteral("startup/connections"));
    for (int i = 0; i < size; ++i) {
        store.setArrayIndex(i);
        ConnectionHistoryEntry entry;
        entry.address = store.value(QStringLiteral("address")).toString().trimmed();
        entry.label = store.value(QStringLiteral("label")).toString().trimmed();
        entry.lastConnected = QDateTime::fromString(
            store.value(QStringLiteral("lastConnected")).toString(), Qt::ISODate);
        if (entry.address.isEmpty()) {
            continue;
        }
        entries.push_back(entry);
    }
    store.endArray();
    std::sort(entries.begin(), entries.end(),
              [](const ConnectionHistoryEntry &a, const ConnectionHistoryEntry &b) {
                  return a.lastConnected > b.lastConnected;
              });
    return entries;
}

void StartupHistory::recordConnection(const QString &address, const QString &label) {
    const QString trimmedAddress = address.trimmed();
    if (trimmedAddress.isEmpty()) {
        return;
    }
    QVector<ConnectionHistoryEntry> entries = connections();
    QString keptLabel = label.trimmed();
    for (const ConnectionHistoryEntry &entry : entries) {
        if (entry.address == trimmedAddress && keptLabel.isEmpty()) {
            keptLabel = entry.label;
        }
    }
    entries.erase(std::remove_if(entries.begin(), entries.end(),
                                 [&trimmedAddress](const ConnectionHistoryEntry &entry) {
                                     return entry.address == trimmedAddress;
                                 }),
                  entries.end());
    entries.prepend(ConnectionHistoryEntry{trimmedAddress, keptLabel,
                                           QDateTime::currentDateTime()});
    if (entries.size() > kMaxEntries) {
        entries.resize(kMaxEntries);
    }
    saveConnections(entries);
}

void StartupHistory::removeConnection(const QString &address) {
    const QString trimmedAddress = address.trimmed();
    QVector<ConnectionHistoryEntry> entries = connections();
    entries.erase(std::remove_if(entries.begin(), entries.end(),
                                 [&trimmedAddress](const ConnectionHistoryEntry &entry) {
                                     return entry.address == trimmedAddress;
                                 }),
                  entries.end());
    saveConnections(entries);
}

} // namespace esotereel::window
