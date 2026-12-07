#include "Timeline.h"
#include "Clip.h"
#include "Layer.h"
#include "LayerFolder.h"
#include "LayersIterator.h"
#include "esotereel_gui_helper.h"
#include "ffi/Requests.h"
#include "ffi/Result.h"
#include <QDebug>
#include <QString>
#include <cmath>
#include <cstdint>
#include <vector>

namespace esotereel {
Timeline::Timeline(const RawTimeline *p) noexcept : raw_ptr(p) {}

bool Timeline::isValid() const noexcept {
    return raw_ptr != nullptr;
}

size_t Timeline::layersCount() const noexcept {
    return esotereel_gui_helper::timeline_get_layers_count(raw_ptr);
}

LayersIterable Timeline::layers() const noexcept {
    return LayersIterable(raw_ptr);
}

Layer Timeline::layerById(LayerId layer_id) const noexcept {
    return Layer(esotereel_gui_helper::timeline_get_layer_by_id(raw_ptr, layer_id));
}

LayerFolder Timeline::folderById(LayerFolderId folder_id) const noexcept {
    return LayerFolder(esotereel_gui_helper::timeline_get_folder_by_id(raw_ptr, folder_id));
}

std::tuple<Clip, LayerId> Timeline::findClipById(ClipId id) const noexcept {
    uint64_t layerId = 0;

    Result<std::optional<const esotereel_gui_helper::Clip *>> result(
        esotereel_gui_helper::timeline_find_clip_by_id(raw_ptr, id, &layerId),
        [](const esotereel_gui_helper::Clip *clip) { return clip; });
    if (!result.isOk()) {
        qWarning() << "Failed to find clip:" << QString::fromStdString(result.getError().value_or("unknown error"));
        return std::make_tuple(Clip::Empty(), 0);
    }
    const auto &raw_clip = result.unwrap();
    if (!raw_clip) {
        return std::make_tuple(Clip::Empty(), 0);
    }
    return std::make_tuple(Clip(*raw_clip), layerId);
}

bool Timeline::canPlaceClipAt(uint64_t layer_id, int64_t position, int64_t duration,
                              const std::set<uint64_t> &exclude_set) const {
    if (!raw_ptr)
        return false;

    // そこまでsetは大きくないと信じてコピー
    std::vector<uint64_t> exclude_vec(exclude_set.begin(), exclude_set.end());

    return esotereel_gui_helper::timeline_can_place_clip_at(raw_ptr, layer_id, position, duration, exclude_vec.data(),
                                                            exclude_vec.size());
}

double_t Timeline::fps() const noexcept {
    return esotereel_gui_helper::timeline_get_fps(raw_ptr);
}

uint32_t Timeline::resolutionWidth() const noexcept {
    return esotereel_gui_helper::timeline_get_resolution_width(raw_ptr);
}

uint32_t Timeline::resolutionHeight() const noexcept {
    return esotereel_gui_helper::timeline_get_resolution_height(raw_ptr);
}
} // namespace esotereel