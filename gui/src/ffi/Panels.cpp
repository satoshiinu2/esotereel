#include "Panels.h"
#include "ClientState.h"
#include "StringView.h"

#include "esotereel_gui_helper.h"
#include "ffi/ClientState.h"

namespace esotereel {

Result<void> Panels::registerPanels(ClientState *state,
                                    const QVector<PanelDefinition> &definitions) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    struct Packed {
        QByteArray id;
        QByteArray label;
        QByteArray icon;
        QByteArray defaultArea;
    };
    QVector<Packed> packed;
    packed.reserve(definitions.size());
    for (const PanelDefinition &definition : definitions) {
        packed.append({definition.id.toUtf8(), definition.label.toUtf8(),
                       definition.icon.toUtf8(), definition.defaultArea.toUtf8()});
    }
    QVector<esotereel_gui_helper::FfiPanelDefinitionView> views;
    views.reserve(definitions.size());
    for (int i = 0; i < definitions.size(); ++i) {
        views.append({StringView::fromQUtf8String(packed[i].id),
                      StringView::fromQUtf8String(packed[i].label),
                      StringView::fromQUtf8String(packed[i].icon),
                      StringView::fromQUtf8String(packed[i].defaultArea),
                      definitions[i].closable, definitions[i].defaultVisible});
    }
    auto result = esotereel_gui_helper::panels_register(
        *state, views.data(), static_cast<size_t>(views.size()));
    if (!result.is_ok) {
        return Result<void>::err(OwnedString::intoStdString(result.err));
    }
    return Result<void>::ok();
}

Result<QVector<PanelDefinition>> Panels::list(ClientState *state) {
    if (!state) {
        return Result<QVector<PanelDefinition>>::err("State is null");
    }
    auto result = esotereel_gui_helper::panels_list(*state);
    if (!result.is_ok) {
        return Result<QVector<PanelDefinition>>::err(
            OwnedString::intoStdString(result.value.err));
    }
    QVector<PanelDefinition> out;
    auto array = result.value.ok;
    out.reserve(static_cast<int>(array.len));
    for (std::size_t i = 0; i < array.len; ++i) {
        PanelDefinition definition;
        definition.id = OwnedString::intoQString(array.ptr[i].id);
        definition.label = OwnedString::intoQString(array.ptr[i].label);
        definition.icon = OwnedString::intoQString(array.ptr[i].icon);
        definition.defaultArea = OwnedString::intoQString(array.ptr[i].default_area);
        definition.closable = array.ptr[i].closable;
        definition.defaultVisible = array.ptr[i].default_visible;
        out.append(definition);
    }
    array.free_fn(&array);
    return Result<QVector<PanelDefinition>>::ok(out);
}

} // namespace esotereel
