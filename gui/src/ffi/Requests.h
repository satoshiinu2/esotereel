#pragma once

#include <QString>
#include <array>
#include <cstdint>
#include <optional>

#include "ClientState.h"
#include "esotereel_gui_helper.h"

namespace esotereel {
using TimelineId = esotereel_gui_helper::TimelineId;
using LayerId = esotereel_gui_helper::LayerId;
using LayerFolderId = esotereel_gui_helper::LayerFolderId;
using ClipId = esotereel_gui_helper::ClipId;
using TimelineTick = esotereel_gui_helper::TimelineTick;
using OptionProject = esotereel_gui_helper::OptionProject;
using CPermissionLevel = esotereel_gui_helper::CPermissionLevel;

class Requests {
    const esotereel_gui_helper::ClientStateHandle *ptr_network;

  public:
    explicit Requests(const ClientState *network);
    void newProject();
    // プロジェクト全体のメタ情報取得。Remote 参加時の初期同期用。
    void projectAll();
    // 接続のレベル変更（昇格・降格）。ADMIN のみ通る。
    void setClientLevel(uint32_t clientId, CPermissionLevel level);
    // 参加時デフォルトレベルの変更。ADMIN のみ通る。
    void setDefaultLevel(CPermissionLevel level);
    void inspectProject(const QString &path);
    void openProject(const QString &path, bool backup);
    void saveProject(bool overwrite);
    void saveProjectAs(const QString &path, bool overwrite);
    void listAutosaveGenerations();
    void restoreAutosaveGeneration(const QString &generationId);
    // アセット ID は UUID の16バイトを文字列化せずそのまま渡す。
    // ファイルを新規アセットとして登録し、採番された参照（UUID の16バイト）を返す。失敗時は nullopt。
    std::optional<std::array<uint8_t, 16>> registerAssetReference(const QString &path);
    // 指定フォルダ（assets/ からの相対パス）へ新規アセットとして登録する。
    std::optional<std::array<uint8_t, 16>> registerAssetReferenceInFolder(const QString &path,
                                                                          const QString &folder);
    void createAssetFolder(const QString &folder);
    void renameAssetFolder(const QString &folder, const QString &newName);
    // destParent が空ならルート直下へ移動する。
    void moveAssetFolder(const QString &folder, const QString &destParent);
    void deleteAssetFolder(const QString &folder);
    void moveAsset(const std::array<uint8_t, 16> &assetId, const QString &folder);
    void setAssetPosition(const std::array<uint8_t, 16> &assetId, double x, double y);
    void rescanAssetTree();
    void renameAsset(const std::array<uint8_t, 16> &assetId, const QString &name);
    void removeAsset(const std::array<uint8_t, 16> &assetId);
    void relinkAsset(const std::array<uint8_t, 16> &assetId, const QString &path);
    void convertAssetToManaged(const std::array<uint8_t, 16> &assetId);
    // 欠落アセットの再発見検索を要求する。folder が空なら既定
    // ルートだけを検索する。フォルダはサーバー側のパス。
    void searchMissingAssets(const QString &folder);
    void loadStream(QString path) noexcept;
    void fetchFrame(TimelineId timelineIdx, TimelineTick playhead,
                    std::pair<TimelineTick, TimelineTick> visible_range) noexcept;

    void debugProjectLog() noexcept;
};
} // namespace esotereel