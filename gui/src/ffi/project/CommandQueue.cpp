#include "CommandQueue.h"
#include "esotereel_gui_helper.h"
#include "ffi/ClientState.h"
#include "ffi/Result.h"
#include "ffi/StringView.h"
#include "ffi/project/RenderRows.h"
#include <algorithm>
#include <array>
#include <cstdint>

namespace esotereel {

CommandQueue::CommandQueue(const ClientState *state) : ptr_state(*state) {
    ptr_queue = esotereel_gui_helper::command_queue_new();
}

void CommandQueue::sendAll() {
    esotereel_gui_helper::command_queue_send_all(ptr_queue, ptr_state);
}

void CommandQueue::moveClips(const Project &project, TimelineId timelineId, const std::vector<ClipId> &clipIds,
                             TimelineTick posMoved, TimelineTick durationMoved, int64_t layerMoved) noexcept {
    Result<void> result(esotereel_gui_helper::req_cmd_clip_move_mul(
        ptr_queue, project, timelineId, clipIds.data(), clipIds.size(), posMoved, durationMoved, layerMoved));
    if (result.isError()) {
        qWarning() << "CommandQueue: moveClips failed:"
                   << QString::fromStdString(result.getError().value_or("unknown error"));
    }
}

void CommandQueue::resizeClips(const Project &project, TimelineId timelineId, const std::vector<ClipId> &clipIds,
                               bool leftEdge, int64_t frameDelta) noexcept {
    esotereel_gui_helper::req_cmd_clip_resize_mul(ptr_queue, project, timelineId, clipIds.data(), clipIds.size(),
                                                  leftEdge, frameDelta);
}

Result<void> CommandQueue::addVideoClipAt(TimelineId timelineId, TimelineTick position, LayerId layerId,
                                          const std::string &sourcePath) noexcept {
    return Result<void>(esotereel_gui_helper::req_cmd_add_clip_with_source(
        ptr_queue, ptr_state, timelineId, position, layerId,
        StringView::fromStdString(sourcePath)));
}

Result<void> CommandQueue::addClipFromAssetAt(TimelineId timelineId, TimelineTick position, LayerId layerId,
                                              const std::array<uint8_t, 16> &assetId) noexcept {
    esotereel_gui_helper::CAssetRef ref{};
    std::copy(assetId.begin(), assetId.end(), std::begin(ref.bytes));
    return Result<void>(esotereel_gui_helper::req_cmd_add_clip_from_asset(ptr_queue, ptr_state, timelineId,
                                                                          position, layerId, ref));
}

Result<void> CommandQueue::addClipFromAssetWithKindAt(TimelineId timelineId, TimelineTick position,
                                                      LayerId layerId,
                                                      const std::array<uint8_t, 16> &assetId,
                                                      const std::string &kindId) noexcept {
    esotereel_gui_helper::CAssetRef ref{};
    std::copy(assetId.begin(), assetId.end(), std::begin(ref.bytes));
    return Result<void>(esotereel_gui_helper::req_cmd_add_clip_from_asset_with_kind(
        ptr_queue, ptr_state, timelineId, position, layerId, ref, StringView::fromStdString(kindId)));
}

void CommandQueue::addLayer(TimelineId timelineId, std::optional<uint64_t> parentLayerId,
                            std::optional<uint32_t> insertIndex, const std::string &name) noexcept {
    esotereel_gui_helper::req_cmd_add_layer(ptr_queue, timelineId, parentLayerId.has_value(), parentLayerId.value_or(0),
                                            insertIndex.has_value(), insertIndex.value_or(0),
                                            StringView::fromStdString(name));
}
void CommandQueue::addFolder(TimelineId timelineId, std::optional<uint64_t> parentLayerId,
                             std::optional<uint32_t> insertIndex, const std::string &name) noexcept {
    esotereel_gui_helper::req_cmd_add_folder(ptr_queue, timelineId, parentLayerId.has_value(),
                                             parentLayerId.value_or(0), insertIndex.has_value(),
                                             insertIndex.value_or(0), StringView::fromStdString(name));
}

Result<void> CommandQueue::setTimelineResolution(TimelineId timelineId, uint32_t width,
                                                 uint32_t height) noexcept {
    return Result<void>(
        esotereel_gui_helper::req_cmd_set_timeline_resolution(ptr_queue, timelineId, width, height));
}
} // namespace esotereel