#pragma once

#include <optional>
#include <vector>

#include <QString>
#include <QVector>

#include "Clip.h"
#include "CommandQueue.h"
#include "ffi/ClientState.h"
#include "ffi/ClipPropertyValue.h"

namespace esotereel::window {
using RawOwnedString = esotereel_gui_helper::FfiOwnedString;
using FfiPropertySchema = esotereel_gui_helper::FfiPropertySchema;

// clip_get_all_fields のラッパー。ClipPropertySchemaを使用
Result<QVector<ClipPropertySchema>> getAllFields(ClientState *state, const Clip &clip);

// clip_get_common_fields のラッパー。複数のクリップの共通プロパティを取得
Result<QVector<ClipPropertySchema>> getCommonFields(ClientState *state, const std::vector<Clip> &clips);

// clip_get_categories のラッパー。
Result<QStringList> getCategories(ClientState *state, const Clip &clip);

// clip_get_property_value のラッパー。未設定(None)ならstd::nulloptを返す。
Result<std::optional<ClipPropertyValue>> getValue(const Clip &clip, const QString &key);

// clip_set_property_value のラッパー。コマンドキューに積むだけなので同期エラーは通常起きない想定。
void setValue(CommandQueue &queue, const TimelineId &timelineId, const ClipId &clipId, const QString &key,
              const ClipPropertyValue &value);

// シェーダスタックエントリの固有プロパティ 1 件分。スキーマはコンポーネントと共通で、
// 対象エントリとローカルキーは構造的に保持する。
struct ShaderStackField {
    ClipPropertySchema schema;
    quint32 stackIndex;
    QString localKey;
};

// clip_get_shader_stack_fields のラッパー。
Result<QVector<ShaderStackField>> getShaderStackFields(ClientState *state, const Clip &clip);

// clip_get_shader_stack_property_value のラッパー。未設定(None)ならstd::nulloptを返す。
Result<std::optional<FieldValue>> getShaderStackValue(const Clip &clip, quint32 stackIndex, const QString &localKey);

// clip_set_shader_stack_property_value のラッパー。検証エラーはResultで返す。
Result<void> setShaderStackValue(ClientState *state, const Clip &clip, CommandQueue &queue,
                                 const TimelineId &timelineId, const ClipId &clipId, quint32 stackIndex,
                                 const QString &localKey, const FieldValue &value);

} // namespace esotereel::window
