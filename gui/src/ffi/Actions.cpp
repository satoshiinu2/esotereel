#include "Actions.h"
#include "ActionVocab.h"
#include "ClientState.h"
#include "StringView.h"

#include "esotereel_gui_helper.h"
#include "ffi/ClientState.h"

#include <QDebug>
#include <cstring>

namespace esotereel {
namespace {

using FfiActionInfo = esotereel_gui_helper::FfiActionInfo;
using FfiPanelInfo = esotereel_gui_helper::FfiPanelInfo;
using FfiHostEffect = esotereel_gui_helper::FfiHostEffect;

QString takeString(esotereel_gui_helper::FfiOwnedString raw) {
    return OwnedString::intoQString(raw);
}

ActionInfo convertAction(FfiActionInfo ffi) {
    ActionInfo info;
    info.id = takeString(ffi.id);
    info.label = takeString(ffi.label);
    info.tooltip = takeString(ffi.tooltip);
    info.icon = takeString(ffi.icon);
    info.actionType = takeString(ffi.action_type);
    const QString placements = takeString(ffi.placements);
    info.placements = placements.isEmpty() ? QStringList() : placements.split(",");
    info.category = takeString(ffi.category);
    info.defaultKey = takeString(ffi.default_key);
    info.key = takeString(ffi.key);
    info.defaultLabel = takeString(ffi.default_label);
    info.defaultCategory = takeString(ffi.default_category);
    info.defaultIcon = takeString(ffi.default_icon);
    const QString overridden = takeString(ffi.overridden_fields);
    info.overriddenFields = overridden.isEmpty() ? QStringList() : overridden.split(",");
    const QString entries = takeString(ffi.placement_entries);
    info.placementEntries = entries.isEmpty() ? QStringList() : entries.split(",");
    const QString defaultEntries = takeString(ffi.default_placement_entries);
    info.defaultPlacementEntries =
        defaultEntries.isEmpty() ? QStringList() : defaultEntries.split(",");
    info.group = takeString(ffi.group);
    return info;
}

ContainerInfo convertContainer(esotereel_gui_helper::FfiContainerInfo ffi) {
    ContainerInfo info;
    info.id = takeString(ffi.id);
    info.label = takeString(ffi.label);
    info.parent = takeString(ffi.parent);
    info.weight = ffi.weight;
    info.group = takeString(ffi.group);
    info.surfaceRoot = ffi.surface_root;
    return info;
}

ContainerChild convertChild(esotereel_gui_helper::FfiContainerChild ffi) {
    ContainerChild child;
    // 未知 kind はコンテナ扱いで空 id（呼び出し側で読み飛ばす）
    child.isContainer =
        ffi.kind != esotereel_gui_helper::FfiContainerChildKind::Action;
    child.container = convertContainer(ffi.container);
    child.action = convertAction(ffi.action);
    return child;
}

PanelInfo convertPanel(FfiPanelInfo ffi) {
    PanelInfo info;
    info.id = takeString(ffi.id);
    info.title = takeString(ffi.title);
    info.qmlPath = takeString(ffi.qml_path);
    info.kind = takeString(ffi.kind);
    info.dockPosition = takeString(ffi.dock_position);
    return info;
}

HostEffect convertEffect(FfiHostEffect ffi) {
    HostEffect effect;
    switch (ffi.kind) {
    case esotereel_gui_helper::FfiHostEffectKind::ZoomBy:
        effect.kind = HostEffect::Kind::ZoomBy;
        break;
    case esotereel_gui_helper::FfiHostEffectKind::TogglePlayback:
        effect.kind = HostEffect::Kind::TogglePlayback;
        break;
    case esotereel_gui_helper::FfiHostEffectKind::OpenPanel:
        effect.kind = HostEffect::Kind::OpenPanel;
        break;
    case esotereel_gui_helper::FfiHostEffectKind::AddClipFromFile:
        effect.kind = HostEffect::Kind::AddClipFromFile;
        break;
    case esotereel_gui_helper::FfiHostEffectKind::AssetPanelNav:
        effect.kind = HostEffect::Kind::AssetPanelNav;
        break;
    case esotereel_gui_helper::FfiHostEffectKind::HostCommand:
        effect.kind = HostEffect::Kind::HostCommand;
        break;
    case esotereel_gui_helper::FfiHostEffectKind::Panel:
        effect.kind = HostEffect::Kind::Panel;
        break;
    default:
        qWarning() << "Actions: unknown host effect kind" << static_cast<int>(ffi.kind);
        effect.kind = HostEffect::Kind::Invalid;
        break;
    }
    switch (ffi.operation) {
    case esotereel_gui_helper::FfiPanelOperation::Open:
        effect.operation = HostEffect::PanelOperation::Open;
        break;
    case esotereel_gui_helper::FfiPanelOperation::Close:
        effect.operation = HostEffect::PanelOperation::Close;
        break;
    case esotereel_gui_helper::FfiPanelOperation::Toggle:
        effect.operation = HostEffect::PanelOperation::Toggle;
        break;
    default:
        qWarning() << "Actions: unknown panel operation" << static_cast<int>(ffi.operation);
        effect.operation = HostEffect::PanelOperation::Invalid;
        break;
    }
    switch (ffi.command) {
    case esotereel_gui_helper::FfiHostCommand::OpenProject:
        effect.command = HostEffect::HostCommand::OpenProject;
        break;
    case esotereel_gui_helper::FfiHostCommand::SaveProject:
        effect.command = HostEffect::HostCommand::SaveProject;
        break;
    case esotereel_gui_helper::FfiHostCommand::SaveProjectAs:
        effect.command = HostEffect::HostCommand::SaveProjectAs;
        break;
    case esotereel_gui_helper::FfiHostCommand::AutosaveRecovery:
        effect.command = HostEffect::HostCommand::AutosaveRecovery;
        break;
    case esotereel_gui_helper::FfiHostCommand::OpenSettings:
        effect.command = HostEffect::HostCommand::OpenSettings;
        break;
    case esotereel_gui_helper::FfiHostCommand::ResetWindowLayout:
        effect.command = HostEffect::HostCommand::ResetWindowLayout;
        break;
    case esotereel_gui_helper::FfiHostCommand::NewWindow:
        effect.command = HostEffect::HostCommand::NewWindow;
        break;
    case esotereel_gui_helper::FfiHostCommand::About:
        effect.command = HostEffect::HostCommand::About;
        break;
    default:
        qWarning() << "Actions: unknown host command" << static_cast<int>(ffi.command);
        effect.command = HostEffect::HostCommand::Invalid;
        break;
    }
    switch (ffi.nav_kind) {
    case esotereel_gui_helper::FfiAssetNavKind::Back:
        effect.navKind = HostEffect::AssetNavKind::Back;
        break;
    case esotereel_gui_helper::FfiAssetNavKind::Forward:
        effect.navKind = HostEffect::AssetNavKind::Forward;
        break;
    case esotereel_gui_helper::FfiAssetNavKind::Up:
        effect.navKind = HostEffect::AssetNavKind::Up;
        break;
    case esotereel_gui_helper::FfiAssetNavKind::ToggleView:
        effect.navKind = HostEffect::AssetNavKind::ToggleView;
        break;
    default:
        qWarning() << "Actions: unknown asset nav kind" << static_cast<int>(ffi.nav_kind);
        effect.navKind = HostEffect::AssetNavKind::Invalid;
        break;
    }
    effect.value = ffi.value;
    effect.id = takeString(ffi.id);
    effect.timelineId = ffi.timeline_id;
    effect.layerId = ffi.layer_id;
    effect.position = ffi.position;
    return effect;
}

template <typename FfiArrayT, typename Convert>
auto convertArray(FfiArrayT &array, Convert convert) -> QVector<decltype(convert(array.ptr[0]))> {
    QVector<decltype(convert(array.ptr[0]))> out;
    out.reserve(static_cast<int>(array.len));
    for (std::size_t i = 0; i < array.len; ++i) {
        out.append(convert(array.ptr[i]));
    }
    array.free_fn(&array);
    return out;
}

// ActionInvocation → 名前と値の配列。文字列の実体はここで保持
struct InvocationArgs {
    QByteArray triggerUtf8;
    QVector<QByteArray> stringUtf8;
    QVector<esotereel_gui_helper::FfiActionArg> args;

    void addU64(const char *name, uint64_t value) {
        esotereel_gui_helper::FfiActionArg arg{};
        arg.name = nameView(name);
        arg.value.kind = esotereel_gui_helper::FfiArgValueKind::U64;
        arg.value.data.u64_value = value;
        args.append(arg);
    }
    void addI64(const char *name, int64_t value) {
        esotereel_gui_helper::FfiActionArg arg{};
        arg.name = nameView(name);
        arg.value.kind = esotereel_gui_helper::FfiArgValueKind::I64;
        arg.value.data.i64_value = value;
        args.append(arg);
    }
    void addBool(const char *name, bool value) {
        esotereel_gui_helper::FfiActionArg arg{};
        arg.name = nameView(name);
        arg.value.kind = esotereel_gui_helper::FfiArgValueKind::Bool;
        arg.value.data.bool_value = value;
        args.append(arg);
    }
    void addString(const char *name, const QString &value) {
        stringUtf8.append(value.toUtf8());
        esotereel_gui_helper::FfiActionArg arg{};
        arg.name = nameView(name);
        arg.value.kind = esotereel_gui_helper::FfiArgValueKind::String;
        arg.value.data.string_value = StringView::fromQUtf8String(stringUtf8.last());
        args.append(arg);
    }
    void addU64Array(const char *name, const std::vector<uint64_t> &values) {
        esotereel_gui_helper::FfiActionArg arg{};
        arg.name = nameView(name);
        arg.value.kind = esotereel_gui_helper::FfiArgValueKind::U64Array;
        arg.value.data.u64_array_value.ptr = values.data();
        arg.value.data.u64_array_value.len = values.size();
        args.append(arg);
    }
    void addAssetRef(const char *name, const std::array<uint8_t, 16> &value) {
        esotereel_gui_helper::FfiActionArg arg{};
        arg.name = nameView(name);
        arg.value.kind = esotereel_gui_helper::FfiArgValueKind::AssetRef;
        std::copy(value.begin(), value.end(),
                  std::begin(arg.value.data.asset_ref_value.bytes));
        args.append(arg);
    }

  private:
    static RawStringView nameView(const char *name) {
        return {reinterpret_cast<const uint8_t *>(name), std::strlen(name)};
    }
};

InvocationArgs packInvocation(const ActionInvocation &invocation) {
    InvocationArgs packed;
    packed.triggerUtf8 = invocation.trigger.toUtf8();
    if (invocation.tick.has_value()) {
        packed.addI64(vocab::kArgTime, *invocation.tick);
    }
    if (!invocation.clipIds.empty()) {
        packed.addU64Array(vocab::kArgClips, invocation.clipIds);
    }
    if (invocation.layerId.has_value()) {
        packed.addU64(vocab::kArgLayer, *invocation.layerId);
    }
    if (invocation.parentFolderId.has_value()) {
        packed.addU64(vocab::kInvocationParentFolder, *invocation.parentFolderId);
    }
    if (invocation.insertIndex.has_value()) {
        packed.addU64(vocab::kInvocationInsertIndex, *invocation.insertIndex);
    }
    if (invocation.name.has_value()) {
        packed.addString(vocab::kInvocationName, *invocation.name);
    }
    if (invocation.assetId.has_value()) {
        packed.addAssetRef(vocab::kArgAsset, *invocation.assetId);
    }
    if (invocation.assetFolder.has_value()) {
        packed.addString(vocab::kArgFolder, *invocation.assetFolder);
    }
    if (invocation.path.has_value()) {
        packed.addString(vocab::kInvocationPath, *invocation.path);
    }
    if (invocation.destFolder.has_value()) {
        packed.addString(vocab::kInvocationDestFolder, *invocation.destFolder);
    }
    if (invocation.includeAssets.has_value()) {
        packed.addBool(vocab::kInvocationIncludeAssets, *invocation.includeAssets);
    }
    return packed;
}

} // namespace

Result<QVector<ActionInfo>> Actions::list(ClientState *state, const QString &container,
                                          const QStringList &tags) {
    if (!state) {
        return Result<QVector<ActionInfo>>::err("State is null");
    }
    QByteArray containerUtf8 = container.toUtf8();
    QVector<QByteArray> tagUtf8;
    QVector<RawStringView> tagViews;
    for (const QString &tag : tags) {
        tagUtf8.append(tag.toUtf8());
    }
    for (const QByteArray &utf8 : tagUtf8) {
        tagViews.append(StringView::fromQUtf8String(utf8));
    }
    auto result = esotereel_gui_helper::actions_list(
        *state, StringView::fromQUtf8String(containerUtf8), tagViews.data(),
        static_cast<size_t>(tagViews.size()));
    if (!result.is_ok) {
        return Result<QVector<ActionInfo>>::err(OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    return Result<QVector<ActionInfo>>::ok(convertArray(array, convertAction));
}

Result<QVector<ActionInfo>> Actions::listSubtree(ClientState *state, const QString &container,
                                                 const QStringList &tags) {
    if (!state) {
        return Result<QVector<ActionInfo>>::err("State is null");
    }
    QByteArray containerUtf8 = container.toUtf8();
    QVector<QByteArray> tagUtf8;
    QVector<RawStringView> tagViews;
    for (const QString &tag : tags) {
        tagUtf8.append(tag.toUtf8());
    }
    for (const QByteArray &utf8 : tagUtf8) {
        tagViews.append(StringView::fromQUtf8String(utf8));
    }
    auto result = esotereel_gui_helper::actions_list_subtree(
        *state, StringView::fromQUtf8String(containerUtf8), tagViews.data(),
        static_cast<size_t>(tagViews.size()));
    if (!result.is_ok) {
        return Result<QVector<ActionInfo>>::err(OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    return Result<QVector<ActionInfo>>::ok(convertArray(array, convertAction));
}

Result<QVector<PanelInfo>> Actions::panels(ClientState *state) {
    if (!state) {
        return Result<QVector<PanelInfo>>::err("State is null");
    }
    auto result = esotereel_gui_helper::actions_panels(*state);
    if (!result.is_ok) {
        return Result<QVector<PanelInfo>>::err(OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    return Result<QVector<PanelInfo>>::ok(convertArray(array, convertPanel));
}

Result<QStringList> Actions::errors(ClientState *state) {
    if (!state) {
        return Result<QStringList>::err("State is null");
    }
    auto result = esotereel_gui_helper::actions_errors(*state);
    if (!result.is_ok) {
        return Result<QStringList>::err(OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    QStringList out;
    for (std::size_t i = 0; i < array.len; ++i) {
        out.append(takeString(array.ptr[i]));
    }
    array.free_fn(&array);
    return Result<QStringList>::ok(out);
}

Result<QVector<HostEffect>> Actions::execute(ClientState *state, const QString &actionId,
                                             const ActionInvocation &invocation) {
    if (!state) {
        return Result<QVector<HostEffect>>::err("State is null");
    }
    QByteArray idUtf8 = actionId.toUtf8();
    InvocationArgs args = packInvocation(invocation);
    auto result = esotereel_gui_helper::actions_execute(
        *state, StringView::fromQUtf8String(idUtf8), invocation.timelineId, args.args.data(),
        static_cast<size_t>(args.args.size()), StringView::fromQUtf8String(args.triggerUtf8));
    if (!result.is_ok) {
        return Result<QVector<HostEffect>>::err(OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    return Result<QVector<HostEffect>>::ok(convertArray(array, convertEffect));
}

Result<std::optional<QVector<HostEffect>>>
Actions::executeKey(ClientState *state, const QString &key, const ActionInvocation &invocation) {
    if (!state) {
        return Result<std::optional<QVector<HostEffect>>>::err("State is null");
    }
    QByteArray keyUtf8 = key.toUtf8();
    InvocationArgs args = packInvocation(invocation);
    auto result = esotereel_gui_helper::actions_execute_key(
        *state, StringView::fromQUtf8String(keyUtf8), invocation.timelineId, args.args.data(),
        static_cast<size_t>(args.args.size()), StringView::fromQUtf8String(args.triggerUtf8));
    if (!result.is_ok) {
        return Result<std::optional<QVector<HostEffect>>>::err(
            OwnedString::intoStdString(result.value.err));
    }
    auto execution = result.value.ok;
    auto effects = convertArray(execution.effects, convertEffect);
    if (!execution.handled) {
        return Result<std::optional<QVector<HostEffect>>>::ok(std::nullopt);
    }
    return Result<std::optional<QVector<HostEffect>>>::ok(effects);
}

Result<void> Actions::setLayout(ClientState *state, uint8_t layer, const QString &container,
                                const QStringList &orderedIds) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray containerUtf8 = container.toUtf8();
    QVector<QByteArray> idUtf8;
    QVector<RawStringView> views;
    for (const QString &id : orderedIds) {
        idUtf8.append(id.toUtf8());
    }
    for (const QByteArray &utf8 : idUtf8) {
        views.append(StringView::fromQUtf8String(utf8));
    }
    auto result = esotereel_gui_helper::actions_set_layout(
        *state, layer, StringView::fromQUtf8String(containerUtf8), views.data(),
        static_cast<size_t>(views.size()));
    return Result<void>(result);
}

Result<void> Actions::resetLayout(ClientState *state, uint8_t layer, const QString &container) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray containerUtf8 = container.toUtf8();
    auto result = esotereel_gui_helper::actions_reset_layout(
        *state, layer, StringView::fromQUtf8String(containerUtf8));
    return Result<void>(result);
}

Result<void> Actions::setKeybinding(ClientState *state, uint8_t layer, const QString &actionId,
                                    const QString &key) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray idUtf8 = actionId.toUtf8();
    QByteArray keyUtf8 = key.toUtf8();
    auto result = esotereel_gui_helper::actions_set_keybinding(
        *state, layer, StringView::fromQUtf8String(idUtf8), StringView::fromQUtf8String(keyUtf8));
    return Result<void>(result);
}

Result<void> Actions::resetKeybinding(ClientState *state, uint8_t layer, const QString &actionId) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray idUtf8 = actionId.toUtf8();
    auto result = esotereel_gui_helper::actions_reset_keybinding(
        *state, layer, StringView::fromQUtf8String(idUtf8));
    return Result<void>(result);
}

Result<QVector<ContainerInfo>> Actions::containers(ClientState *state) {
    if (!state) {
        return Result<QVector<ContainerInfo>>::err("State is null");
    }
    auto result = esotereel_gui_helper::actions_containers(*state);
    if (!result.is_ok) {
        return Result<QVector<ContainerInfo>>::err(OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    return Result<QVector<ContainerInfo>>::ok(convertArray(array, convertContainer));
}

Result<QVector<ContainerChild>> Actions::containerChildren(ClientState *state,
                                                           const QString &container,
                                                           const QStringList &tags) {
    if (!state) {
        return Result<QVector<ContainerChild>>::err("State is null");
    }
    QByteArray containerUtf8 = container.toUtf8();
    QVector<QByteArray> tagUtf8;
    QVector<RawStringView> tagViews;
    for (const QString &tag : tags) {
        tagUtf8.append(tag.toUtf8());
    }
    for (const QByteArray &utf8 : tagUtf8) {
        tagViews.append(StringView::fromQUtf8String(utf8));
    }
    auto result = esotereel_gui_helper::actions_container_children(
        *state, StringView::fromQUtf8String(containerUtf8), tagViews.data(),
        static_cast<size_t>(tagViews.size()));
    if (!result.is_ok) {
        return Result<QVector<ContainerChild>>::err(
            OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    return Result<QVector<ContainerChild>>::ok(convertArray(array, convertChild));
}

Result<void> Actions::setOverride(ClientState *state, uint8_t layer, const QString &actionId,
                                  const QString &field, const QString &value) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray idUtf8 = actionId.toUtf8();
    QByteArray fieldUtf8 = field.toUtf8();
    QByteArray valueUtf8 = value.toUtf8();
    auto result = esotereel_gui_helper::actions_set_override(
        *state, layer, StringView::fromQUtf8String(idUtf8),
        StringView::fromQUtf8String(fieldUtf8), StringView::fromQUtf8String(valueUtf8));
    return Result<void>(result);
}

Result<void> Actions::resetOverride(ClientState *state, uint8_t layer, const QString &actionId,
                                    const QString &field) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray idUtf8 = actionId.toUtf8();
    QByteArray fieldUtf8 = field.toUtf8();
    auto result = esotereel_gui_helper::actions_reset_override(
        *state, layer, StringView::fromQUtf8String(idUtf8),
        StringView::fromQUtf8String(fieldUtf8));
    return Result<void>(result);
}

Result<QVector<ActionDiagnostic>> Actions::diagnostics(ClientState *state,
                                                       const QStringList &tags) {
    if (!state) {
        return Result<QVector<ActionDiagnostic>>::err("State is null");
    }
    QVector<QByteArray> tagUtf8;
    QVector<RawStringView> tagViews;
    for (const QString &tag : tags) {
        tagUtf8.append(tag.toUtf8());
    }
    for (const QByteArray &utf8 : tagUtf8) {
        tagViews.append(StringView::fromQUtf8String(utf8));
    }
    auto result = esotereel_gui_helper::actions_diagnostics(
        *state, tagViews.data(), static_cast<size_t>(tagViews.size()));
    if (!result.is_ok) {
        return Result<QVector<ActionDiagnostic>>::err(
            OwnedString::intoStdString(result.value.err));
    }
    auto &array = result.value.ok;
    return Result<QVector<ActionDiagnostic>>::ok(convertArray(array, [](auto ffi) {
        ActionDiagnostic info;
        info.id = takeString(ffi.id);
        info.label = takeString(ffi.label);
        const QString visible = takeString(ffi.visible_in);
        info.visibleIn = visible.isEmpty() ? QStringList() : visible.split(",");
        const QString reasons = takeString(ffi.reasons);
        info.reasons = reasons.isEmpty() ? QStringList() : reasons.split("\n");
        return info;
    }));
}

} // namespace esotereel
