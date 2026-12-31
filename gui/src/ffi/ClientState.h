#pragma once

#include "Result.h"
#include "esotereel_gui_helper.h"
#include "ffi/project/Project.h"
#include <QStringList>
#include <QWidget>
#include <array>
#include <cstdint>
#include <optional>
#include <qcontainerfwd.h>
#include <qguiapplication_platform.h>
#include <qlogging.h>
#include <qwindowdefs.h>
#include <sys/types.h>

namespace esotereel_gui_helper {
struct ClientNetworkHandler;
}

namespace esotereel {
class Requests;

using RawClientStateHandle = esotereel_gui_helper::ClientStateHandle;
using GuiCallbacks = esotereel_gui_helper::GuiCallbacks;

// kind 判別に当たらず、ユーザー選択待ちのプロンプト1件分。
// 選んだ kind で明示指定の追加を再送するための文脈を持つ。
struct KindSelectionPrompt {
    std::array<uint8_t, 16> assetId{};
    QString path;
    uint64_t timelineId = 0;
    uint64_t layerId = 0;
    int64_t position = 0;
    int64_t duration = 0;
    QStringList candidates;
};

class ClientState {

  private:
    const RawClientStateHandle *network_ptr;
    bool isWayland;

  public:
    ClientState(GuiCallbacks callbacks, QString stdPluginDir, QString workingDir);
    ~ClientState();
    ClientState(const ClientState &) = delete;
    ClientState &operator=(const ClientState &) = delete;

    ClientState(ClientState &&other) noexcept;
    ClientState &operator=(ClientState &&other) noexcept;

    operator const RawClientStateHandle *() const noexcept {
        return network_ptr;
    }

    bool isValid() const {
        return network_ptr != nullptr;
    }

    bool run(QString addr);
    // 意図的切断。セッション終了エラーは報告されない。
    // clearLocalToken は Remote へ繋ぎ直すとき
    void disconnect(bool clearLocalToken);
    Result<Project> getProject() const;
    Result<void> bootstrap() const;
    Result<void> logDirectoriesInfo() const;
    // バックグラウンドスレッド（bootstrap / network）が記録した非同期エラーを取得・クリアする。
    // 記録されていた場合は、そのメッセージを保持する Error を返す。無ければ Ok。
    Result<void> takeAsyncError() const;
    // プレビュー変化世代（再描画判定用）
    uint64_t previewGeneration() const;
    // kind 選択プロンプトを1件取り出す。無ければ nullopt。
    Result<std::optional<KindSelectionPrompt>> takeKindSelectionPrompt() const;

    Requests requests() const;
};
} // namespace esotereel