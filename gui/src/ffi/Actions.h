#pragma once

#include "esotereel_gui_helper.h"
#include "ffi/Result.h"
#include <QString>
#include <QStringList>
#include <QVector>
#include <array>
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
    QString category;
    QString defaultKey;
    QString key;
    QString defaultLabel;
    QString defaultCategory;
    QString defaultIcon;
    QStringList overriddenFields;
    QStringList placementEntries;
    QStringList defaultPlacementEntries;
    QString menuGroup;
};

struct MenuInfo {
    QString id;
    QString label;
    QString parent;
};

struct ActionDiagnostic {
    QString id;
    QString label;
    QStringList visibleIn;
    QStringList reasons;
};

struct PanelInfo {
    QString id;
    QString title;
    QString qmlPath;
    QString kind;
    QString dockPosition;
};

struct HostEffect {
    enum class Kind {
        ZoomBy,
        TogglePlayback,
        OpenPanel,
        AddClipFromFile,
        AssetPanelNav,
        HostCommand,
        Panel
    };
    enum class PanelOperation { Open, Close, Toggle };
    // HostCommand 効果のコマンド種別。
    enum class HostCommand {
        OpenProject,
        SaveProject,
        SaveProjectAs,
        AutosaveRecovery,
        OpenSettings,
        ResetWindowLayout,
        NewWindow,
        About
    };
    // AssetPanelNav 効果の移動種別。
    enum class AssetNavKind { Back, Forward, Up, ToggleView };
    Kind kind;
    // Panel 効果の操作種別（id がパネル ID）。
    PanelOperation operation = PanelOperation::Toggle;
    HostCommand command = HostCommand::OpenProject;
    AssetNavKind navKind = AssetNavKind::Back;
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
    // アセットパネルの対象（UUID 16バイト / フォルダー相対パス）。
    std::optional<std::array<uint8_t, 16>> assetId;
    std::optional<QString> assetFolder;
    // GUI が選択を受け付けたファイルパス（relink 等）。
    std::optional<QString> path;
    // GUI が選択を受け付けた移動先フォルダー。
    std::optional<QString> destFolder;
    // テンプレート保存で素材を含めるかどうか。
    std::optional<bool> includeAssets;
    // 呼び出し経路（"toolbar" / "context_menu" / "keybinding" / "drop"）。
    QString trigger;
};

class Actions {
  public:
    // placement が空なら全アクション、そうでなければその配置のレイアウト順。
    // tags はメニュー対象のタグ名（"clip" / "layer" / "folder" / "asset" /
    // "empty"）で、placements の when 条件が偽のアクションは除かれる。
    static Result<QVector<ActionInfo>> list(ClientState *state, const QString &placement,
                                            const QStringList &tags = {});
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
    static Result<QVector<MenuInfo>> menus(ClientState *state);
    static Result<QVector<ActionInfo>> listMenu(ClientState *state, const QString &menuId,
                                                const QStringList &tags = {});
    // field: key / placements / category / label / icon。
    // placements の値はカンマ区切り配置名（menu:file 形式含む）で完全置換。
    // 残っている配置の when / group は既存ルールから引き継がれる。
    static Result<void> setOverride(ClientState *state, uint8_t layer, const QString &actionId,
                                    const QString &field, const QString &value);
    // field が空なら全フィールドを既定に戻す。
    static Result<void> resetOverride(ClientState *state, uint8_t layer, const QString &actionId,
                                      const QString &field);
    static Result<QVector<ActionDiagnostic>> diagnostics(ClientState *state,
                                                         const QStringList &tags);
};

} // namespace esotereel
