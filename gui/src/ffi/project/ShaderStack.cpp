#include "ShaderStack.h"

#include "ffi/StringView.h"
#include <vector>

namespace esotereel::window {

using CShaderStackEntry = esotereel_gui_helper::CShaderStackEntry;
using CComputeShaderInfo = esotereel_gui_helper::CComputeShaderInfo;

ShaderStackEntryData convertShaderStackEntry(const CShaderStackEntry &entry) {
    ShaderStackEntryData data;
    data.pluginId = OwnedString::intoQString(entry.shader_id.plugin_id);
    data.localId = OwnedString::intoQString(entry.shader_id.local_id);
    if (auto map = FieldValue::fromC(entry.properties).asMap()) {
        data.properties = *map;
    }
    return data;
}

ComputeShaderInfoData convertComputeShaderInfo(const CComputeShaderInfo &info) {
    ComputeShaderInfoData data;
    data.pluginId = OwnedString::intoQString(info.shader_id.plugin_id);
    data.localId = OwnedString::intoQString(info.shader_id.local_id);
    data.name = OwnedString::intoQString(info.name);
    const auto &array = info.properties;
    for (size_t i = 0; i < array.len; ++i) {
        data.properties.append(ClipPropertySchema(array.ptr[i]));
    }
    return data;
}

Result<QVector<ShaderStackEntryData>> getShaderStack(const Clip &clip) {
    auto raw = esotereel_gui_helper::clip_get_shader_stack(clip);
    return Result<QVector<ShaderStackEntryData>>(
        raw, [](const CShaderStackEntry &entry) { return convertShaderStackEntry(entry); });
}

Result<QVector<ComputeShaderInfoData>> getAvailableComputeShaders(ClientState *state) {
    if (!state) {
        return Result<QVector<ComputeShaderInfoData>>::err("Network handler is null");
    }
    auto raw = esotereel_gui_helper::clip_get_available_compute_shaders(*state);
    return Result<QVector<ComputeShaderInfoData>>(
        raw, [](const CComputeShaderInfo &info) { return convertComputeShaderInfo(info); });
}

Result<void> setShaderStack(CommandQueue &queue, const TimelineId &timelineId, const ClipId &clipId,
                            const QVector<ShaderStackEntryData> &entries) {
    std::vector<CShaderStackEntry> raw;
    raw.reserve(entries.size());
    for (const auto &entry : entries) {
        CShaderStackEntry rawEntry{};
        rawEntry.shader_id.plugin_id = OwnedString::fromStdString(entry.pluginId.toStdString());
        rawEntry.shader_id.local_id = OwnedString::fromStdString(entry.localId.toStdString());
        rawEntry.properties = FieldValue::fromMap(entry.properties).toC();
        raw.push_back(rawEntry);
    }

    auto result = Result<void>(esotereel_gui_helper::clip_set_shader_stack(
        queue, timelineId, clipId, raw.empty() ? nullptr : raw.data(), raw.size()));

    for (auto &rawEntry : raw) {
        OwnedString::free(rawEntry.shader_id.plugin_id);
        OwnedString::free(rawEntry.shader_id.local_id);
        FieldValue::freeC(rawEntry.properties);
    }
    return result;
}

} // namespace esotereel::window
