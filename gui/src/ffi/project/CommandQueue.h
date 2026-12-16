#pragma once

#include <QDebug>
#include <QString>
#include <array>
#include <cstdint>
#include <vector>

#include "esotereel_gui_helper.h"
#include "ffi/ClientState.h"

namespace esotereel {
using RawClientStateHandle = esotereel_gui_helper::ClientStateHandle;
using RawCommandQueue = esotereel_gui_helper::CommandQueue;
using TimelineId = esotereel_gui_helper::TimelineId;
using LayerId = esotereel_gui_helper::LayerId;
using LayerFolderId = esotereel_gui_helper::LayerFolderId;
using ClipId = esotereel_gui_helper::ClipId;
using TimelineTick = esotereel_gui_helper::TimelineTick;
using OptionProject = esotereel_gui_helper::OptionProject;

class CommandQueue {
    const RawClientStateHandle *ptr_state;
    RawCommandQueue *ptr_queue;

  public:
    explicit CommandQueue(const ClientState *network);

    ~CommandQueue() {
        // デストラクタから例外を投げると std::terminate になるため、
        // 失敗はログに留める
        auto result = Result<void>(esotereel_gui_helper::command_queue_drop(ptr_queue));
        if (result.isError()) {
            auto err = result.getError();
            qWarning() << "CommandQueue: command_queue_drop failed:"
                       << QString::fromStdString(err.value_or("unknown error"));
        }
    }

    operator RawCommandQueue *() const noexcept {
        return ptr_queue;
    }

    void sendAll();

    void moveClips(const Project &project, TimelineId timelineIdx, const std::vector<ClipId> &clipIds,
                   TimelineTick posMoved, TimelineTick durationMoved, int64_t layerMoved) noexcept;

    // leftEdge=true: 左端(position/duration を同時に変更)、false: 右端(duration のみ)
    void resizeClips(const Project &project, TimelineId timelineId, const std::vector<ClipId> &clipIds, bool leftEdge,
                     int64_t frameDelta) noexcept;

    // 選択中クリップのうち splitPosition を内側に含むものを分割する。
    // 対象が無い場合はエラー（呼び出し側でログに出す）。
    Result<void> splitClips(const Project &project, TimelineId timelineId, const std::vector<ClipId> &clipIds,
                            TimelineTick splitPosition) noexcept;

    Result<void> addClipAt(TimelineId timelineIdx, TimelineTick position, uint64_t layerId) noexcept;
    Result<void> addVideoClipAt(TimelineId timelineIdx, TimelineTick position, uint64_t layerId, const std::string &sourcePath) noexcept;
    Result<void> addClipFromAssetAt(TimelineId timelineIdx, TimelineTick position, uint64_t layerId,
                                    const std::array<uint8_t, 16> &assetId) noexcept;
    void addLayer(TimelineId timelineIdx, std::optional<uint64_t> parentLayerId, std::optional<uint32_t> insertIndex,
                  const std::string &name) noexcept;
    void addFolder(TimelineId timelineIdx, std::optional<uint64_t> parentLayerId, std::optional<uint32_t> insertIndex,
                   const std::string &name) noexcept;
    Result<void> setTimelineResolution(TimelineId timelineIdx, uint32_t width, uint32_t height) noexcept;
};
} // namespace esotereel