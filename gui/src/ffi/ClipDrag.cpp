#include "ClipDrag.h"
#include "StringView.h"

namespace esotereel {

ClipDropMode ClipDrag::dropMode(bool sameProject, bool ctrl, bool shift, bool alt) {
    return static_cast<ClipDropMode>(
        esotereel_gui_helper::clip_drop_mode(sameProject, ctrl, shift, alt));
}

Result<QString> ClipDrag::projectId(const ClientState *state) {
    if (!state) {
        return Result<QString>::err("State is null");
    }
    auto result = esotereel_gui_helper::project_id_ffi(*state);
    return Result<QString>(result, [](const esotereel_gui_helper::FfiOwnedString &ffi) {
        return OwnedString::intoQString(ffi);
    });
}

Result<QString> ClipDrag::templateJson(const ClientState *state, uint64_t timelineId,
                                       const std::vector<uint64_t> &clipIds, const QString &name) {
    if (!state) {
        return Result<QString>::err("State is null");
    }
    const QByteArray nameUtf8 = name.toUtf8();
    auto result = esotereel_gui_helper::clip_template_json_ffi(
        *state, timelineId, clipIds.data(), clipIds.size(),
        StringView::fromQUtf8String(nameUtf8));
    return Result<QString>(result, [](const esotereel_gui_helper::FfiOwnedString &ffi) {
        return OwnedString::intoQString(ffi);
    });
}

Result<void> ClipDrag::transferClips(const ClientState *state, uint64_t fromTimelineId,
                                     uint64_t toTimelineId,
                                     const std::vector<uint64_t> &clipIds, uint64_t layerId,
                                     int64_t position, bool moveClips) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    return Result<void>(esotereel_gui_helper::transfer_clips_ffi(
        *state, fromTimelineId, toTimelineId, clipIds.data(), clipIds.size(), layerId, position,
        moveClips));
}

Result<void> ClipDrag::expandTemplateData(const ClientState *state, const QString &templateJson,
                                          uint64_t timelineId, uint64_t layerId, int64_t position) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    const QByteArray jsonUtf8 = templateJson.toUtf8();
    return Result<void>(esotereel_gui_helper::expand_clip_template_data_ffi(
        *state, StringView::fromQUtf8String(jsonUtf8), timelineId, layerId, position));
}

Result<void> ClipDrag::removeClips(const ClientState *state, uint64_t timelineId,
                                   const std::vector<uint64_t> &clipIds) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    return Result<void>(esotereel_gui_helper::remove_clips_ffi(*state, timelineId, clipIds.data(),
                                                               clipIds.size()));
}

} // namespace esotereel
