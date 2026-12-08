#pragma once

#include <optional>
#include <vector>

#include <QString>
#include <QVector>

#include "Clip.h"
#include "CommandQueue.h"
#include "ffi/ClientState.h"
#include "ShaderStack.h"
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
    // 現在値。スナップショット経由でのみ入り、未設定なら std::nullopt。
    std::optional<FieldValue> value;
};

// 共通フィールド 1 件分の定義と、選択先頭クリップの現在値（未設定なら nullopt）。
struct ClipPropertyFieldSnapshot {
    ClipPropertySchema schema;
    std::optional<ClipPropertyValue> value;
};

// クリッププロパティパネル 1 回分の表示に必要な所有値スナップショット。
// GUI は Project の read ガードを保持せず、これだけでパネルを再構築できる。
struct ClipPropertiesSnapshot {
    QVector<ClipPropertyFieldSnapshot> fields;
    QVector<ShaderStackField> shaderFields;
    QVector<ShaderStackEntryData> shaderStack;
    QVector<ComputeShaderInfoData> computeShaders;
};

// clip_get_properties_snapshot のラッパー。timelineId 上の clipIds について
// 定義＋現在値を一度に取得する。ロックは Rust 側の関数内でのみ取る。
Result<ClipPropertiesSnapshot> getPropertiesSnapshot(ClientState *state, const TimelineId &timelineId,
                                                     const std::vector<ClipId> &clipIds);

// clip_get_shader_stack_fields のラッパー。
Result<QVector<ShaderStackField>> getShaderStackFields(ClientState *state, const Clip &clip);

// clip_get_shader_stack_property_value のラッパー。未設定(None)ならstd::nulloptを返す。
Result<std::optional<FieldValue>> getShaderStackValue(const Clip &clip, quint32 stackIndex, const QString &localKey);

// clip_set_shader_stack_property_value のラッパー。検証エラーはResultで返す。
Result<void> setShaderStackValue(ClientState *state, const Clip &clip, CommandQueue &queue,
                                 const TimelineId &timelineId, const ClipId &clipId, quint32 stackIndex,
                                 const QString &localKey, const FieldValue &value);

// clip_set_shader_stack_property_value_by_id のラッパー。クリップ実体ではなく
// timelineId + clipId で対象を指すため、Project ガード保持が要らない。
Result<void> setShaderStackValueById(ClientState *state, CommandQueue &queue, const TimelineId &timelineId,
                                     const ClipId &clipId, quint32 stackIndex, const QString &localKey,
                                     const FieldValue &value);

} // namespace esotereel::window
