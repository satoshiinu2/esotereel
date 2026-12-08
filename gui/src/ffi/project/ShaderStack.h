#pragma once

#include <QString>
#include <QVector>

#include "Clip.h"
#include "CommandQueue.h"
#include "ffi/ClientState.h"
#include "ffi/ClipPropertyValue.h"
#include "ffi/FieldValue.h"

namespace esotereel::window {

struct ShaderStackEntryData {
    QString pluginId;
    QString localId;
    FieldValue::Map properties;

    QString shaderId() const {
        return pluginId + ":" + localId;
    }
};

struct ComputeShaderInfoData {
    QString pluginId;
    QString localId;
    QString name;
    QVector<ClipPropertySchema> properties;

    QString shaderId() const {
        return pluginId + ":" + localId;
    }
};

// FFI の所有値を C++ 側の値へ変換する（所有文字列は変換時に解放される）。
ShaderStackEntryData convertShaderStackEntry(const esotereel_gui_helper::CShaderStackEntry &entry);
ComputeShaderInfoData convertComputeShaderInfo(const esotereel_gui_helper::CComputeShaderInfo &info);

Result<QVector<ShaderStackEntryData>> getShaderStack(const Clip &clip);
Result<QVector<ComputeShaderInfoData>> getAvailableComputeShaders(ClientState *state);
Result<void> setShaderStack(CommandQueue &queue, const TimelineId &timelineId, const ClipId &clipId,
                            const QVector<ShaderStackEntryData> &entries);

} // namespace esotereel::window
