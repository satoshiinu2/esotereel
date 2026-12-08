#include "ClipProperty.h"

#include "ffi/ClientState.h"
#include "ffi/ClipPropertyValue.h"
#include "ffi/StringView.h"
#include "ffi/project/CommandQueue.h"
#include <vector>

namespace esotereel::window {

using RawOwnedString = esotereel_gui_helper::FfiOwnedString;
using FfiPropertySchema = esotereel_gui_helper::FfiPropertySchema;
using Clip = esotereel::Clip;
using ClipPropertyValue = esotereel::ClipPropertyValue;
using CClipBindingValue = esotereel_gui_helper::CClipBindingValue;

Result<QVector<ClipPropertySchema>> getAllFields(ClientState *state, const Clip &clip) {
    auto raw = esotereel_gui_helper::clip_get_all_fields(*state, clip);
    return Result<QVector<ClipPropertySchema>>(
        raw, [](const FfiPropertySchema &schema) { return ClipPropertySchema(schema); });
}

Result<QVector<ClipPropertySchema>> getCommonFields(ClientState *state, const std::vector<Clip> &clips) {
    if (clips.empty()) {
        return Result<QVector<ClipPropertySchema>>::ok(QVector<ClipPropertySchema>());
    }

    if (clips.empty()) {
        return Result<QVector<ClipPropertySchema>>::ok(QVector<ClipPropertySchema>());
    }

    // Convert Clip wrapper pointers to raw Clip pointers using operator const RawClip*()
    std::vector<const esotereel_gui_helper::Clip *> raw_clips;
    for (const auto &clip : clips) {
        raw_clips.push_back(clip); // Uses operator const RawClip*()
    }

    auto raw = esotereel_gui_helper::clip_get_common_fields(*state, raw_clips.data(), raw_clips.size());
    return Result<QVector<ClipPropertySchema>>(
        raw, [](const FfiPropertySchema &schema) { return ClipPropertySchema(schema); });
}

Result<QStringList> getCategories(ClientState *state, const Clip &clip) {
    auto raw = esotereel_gui_helper::clip_get_categories(*state, clip);
    return Result<QStringList>(raw,
                               [](const RawOwnedString &owned) { return esotereel::OwnedString::intoQString(owned); });
}

Result<std::optional<ClipPropertyValue>> getValue(const Clip &clip, const QString &key) {
    auto raw =
        esotereel_gui_helper::clip_get_property_value(clip, esotereel::StringView::fromStdString(key.toStdString()));
    return Result<std::optional<ClipPropertyValue>>(
        raw, [](const CClipBindingValue &value) { return ClipPropertyValue::fromC(value); });
}

void setValue(CommandQueue &queue, const TimelineId &timelineId, const ClipId &clipId, const QString &key,
              const ClipPropertyValue &value) {
    esotereel_gui_helper::clip_set_property_value(queue, timelineId, clipId,
                                                  esotereel::StringView::fromStdString(key.toStdString()), value.toC());
}

Result<QVector<ShaderStackField>> getShaderStackFields(ClientState *state, const Clip &clip) {
    auto raw = esotereel_gui_helper::clip_get_shader_stack_fields(*state, clip);
    return Result<QVector<ShaderStackField>>(
        raw, [](const esotereel_gui_helper::FfiShaderStackField &field) {
            return ShaderStackField{ClipPropertySchema(field.schema), field.stack_index,
                                    esotereel::OwnedString::intoQString(field.local_key), std::nullopt};
        });
}

Result<std::optional<FieldValue>> getShaderStackValue(const Clip &clip, quint32 stackIndex, const QString &localKey) {
    auto raw = esotereel_gui_helper::clip_get_shader_stack_property_value(
        clip, stackIndex, esotereel::StringView::fromStdString(localKey.toStdString()));
    return Result<std::optional<FieldValue>>(
        raw, [](const esotereel_gui_helper::CFieldValue &value) { return FieldValue::fromC(value); });
}

Result<void> setShaderStackValue(ClientState *state, const Clip &clip, CommandQueue &queue,
                                 const TimelineId &timelineId, const ClipId &clipId, quint32 stackIndex,
                                 const QString &localKey, const FieldValue &value) {
    esotereel_gui_helper::CFieldValue cValue = value.toC();
    auto raw = esotereel_gui_helper::clip_set_shader_stack_property_value(
        *state, clip, queue, timelineId, clipId, stackIndex,
        esotereel::StringView::fromStdString(localKey.toStdString()), cValue);
    FieldValue::freeC(cValue);
    return Result<void>(raw);
}

Result<ClipPropertiesSnapshot> getPropertiesSnapshot(ClientState *state, const TimelineId &timelineId,
                                                     const std::vector<ClipId> &clipIds) {
    auto raw = esotereel_gui_helper::clip_get_properties_snapshot(*state, timelineId, clipIds.data(), clipIds.size());
    return Result<ClipPropertiesSnapshot>(raw, [](esotereel_gui_helper::FfiClipPropertiesSnapshot snapshot) {
        ClipPropertiesSnapshot out;

        for (size_t i = 0; i < snapshot.fields.len; ++i) {
            const auto &field = snapshot.fields.ptr[i];
            ClipPropertyFieldSnapshot converted;
            converted.schema = ClipPropertySchema(field.schema);
            if (field.value.has_value) {
                converted.value = ClipPropertyValue::fromC(field.value.value.some);
            }
            out.fields.append(std::move(converted));
        }
        esotereel::Array::free(snapshot.fields);

        for (size_t i = 0; i < snapshot.shader_fields.len; ++i) {
            const auto &entry = snapshot.shader_fields.ptr[i];
            ShaderStackField converted;
            converted.schema = ClipPropertySchema(entry.field.schema);
            converted.stackIndex = entry.field.stack_index;
            converted.localKey = esotereel::OwnedString::intoQString(entry.field.local_key);
            if (entry.value.has_value) {
                converted.value = FieldValue::fromC(entry.value.value.some);
            }
            out.shaderFields.append(std::move(converted));
        }
        esotereel::Array::free(snapshot.shader_fields);

        for (size_t i = 0; i < snapshot.shader_stack.len; ++i) {
            out.shaderStack.append(convertShaderStackEntry(snapshot.shader_stack.ptr[i]));
        }
        esotereel::Array::free(snapshot.shader_stack);

        for (size_t i = 0; i < snapshot.compute_shaders.len; ++i) {
            auto &info = snapshot.compute_shaders.ptr[i];
            out.computeShaders.append(convertComputeShaderInfo(info));
            esotereel::Array::free(info.properties);
        }
        esotereel::Array::free(snapshot.compute_shaders);

        return out;
    });
}

Result<void> setShaderStackValueById(ClientState *state, CommandQueue &queue, const TimelineId &timelineId,
                                     const ClipId &clipId, quint32 stackIndex, const QString &localKey,
                                     const FieldValue &value) {
    esotereel_gui_helper::CFieldValue cValue = value.toC();
    auto raw = esotereel_gui_helper::clip_set_shader_stack_property_value_by_id(
        *state, queue, timelineId, clipId, stackIndex,
        esotereel::StringView::fromStdString(localKey.toStdString()), cValue);
    FieldValue::freeC(cValue);
    return Result<void>(raw);
}

} // namespace esotereel::window
