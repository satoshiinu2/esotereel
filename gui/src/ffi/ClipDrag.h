#pragma once

#include "ffi/ClientState.h"
#include "ffi/Result.h"
#include <QString>
#include <cstdint>
#include <vector>

namespace esotereel {

// クリップのパネル間ドラッグ用 FFI ラッパー。判定ロジックの正は
// gui-lib 側（clip_drag::resolve_drop_mode）にあります。
enum class ClipDropMode { Move = 0, Copy = 1, Link = 2 };

class ClipDrag {
  public:
    static ClipDropMode dropMode(bool sameProject, bool ctrl, bool shift, bool alt);
    static Result<QString> projectId(const ClientState *state);
    // テンプレート形式 JSON の遅延生成。同一プロジェクト内ドラッグでは
    // 呼ばれない（MIME の retrieveData からだけ呼ぶ）。
    static Result<QString> templateJson(const ClientState *state, uint64_t timelineId,
                                        const std::vector<uint64_t> &clipIds,
                                        const QString &name);
    static Result<void> transferClips(const ClientState *state, uint64_t fromTimelineId,
                                      uint64_t toTimelineId,
                                      const std::vector<uint64_t> &clipIds, uint64_t layerId,
                                      int64_t position, bool moveClips);
    static Result<void> expandTemplateData(const ClientState *state, const QString &templateJson,
                                           uint64_t timelineId, uint64_t layerId,
                                           int64_t position);
    static Result<void> removeClips(const ClientState *state, uint64_t timelineId,
                                    const std::vector<uint64_t> &clipIds);
};

} // namespace esotereel
