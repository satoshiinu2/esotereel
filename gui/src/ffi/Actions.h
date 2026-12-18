#pragma once

#include "esotereel_gui_helper.h"
#include "ffi/Result.h"
#include <QString>
#include <QStringList>
#include <QVector>
#include <cstdint>
#include <optional>
#include <vector>

namespace esotereel {
class ClientState;

using TimelineId = esotereel_gui_helper::TimelineId;

struct ActionInfo {
    QString id;
    QString label;
    QString tooltip;
    QString icon;
    QString actionType;
    QStringList placements;
    QString defaultKey;
    QString key;
};

struct PanelInfo {
    QString id;
    QString title;
    QString qmlPath;
    QString kind;
    QString dockPosition;
};

struct HostEffect {
    enum class Kind { ZoomBy, TogglePlayback, OpenPanel, AddClipFromFile };
    Kind kind;
    double value = 0.0;
    QString id;
    // AddClipFromFile の追加先（それ以外では未使用）。
    TimelineId timelineId = 0;
    uint64_t layerId = 0;
    int64_t position = 0;
};

struct ActionInvocation {
    TimelineId timelineId = 0;
    std::optional<int64_t> tick;
    std::vector<uint64_t> clipIds;
    std::optional<uint64_t> layerId;
    std::optional<uint64_t> parentFolderId;
    std::optional<uint64_t> insertIndex;
    std::optional<QString> name;
};

class Actions {
  public:
    // placement が空なら全アクション、そうでなければその配置のレイアウト順。
    static Result<QVector<ActionInfo>> list(ClientState *state, const QString &placement);
    static Result<QVector<PanelInfo>> panels(ClientState *state);
    static Result<QStringList> errors(ClientState *state);
    static Result<QVector<HostEffect>> execute(ClientState *state, const QString &actionId,
                                               const ActionInvocation &invocation);
    // 割り当てが無ければ nullopt。
    static Result<std::optional<QVector<HostEffect>>> executeKey(ClientState *state,
                                                                 const QString &key,
                                                                 const ActionInvocation &invocation);
    // layer: 0=User, 1=Project
    static Result<void> setLayout(ClientState *state, uint8_t layer, const QString &placement,
                                  const QStringList &orderedIds);
    static Result<void> resetLayout(ClientState *state, uint8_t layer, const QString &placement);
    static Result<void> setKeybinding(ClientState *state, uint8_t layer, const QString &actionId,
                                      const QString &key);
    static Result<void> resetKeybinding(ClientState *state, uint8_t layer,
                                        const QString &actionId);
};

} // namespace esotereel
