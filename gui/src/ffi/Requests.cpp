#include "Requests.h"
#include "ClientState.h"
#include "StringView.h"
#include "esotereel_gui_helper.h"
#include "ffi/project/RenderRows.h"
#include <algorithm>

namespace esotereel {

Requests::Requests(const ClientState *network) : ptr_network(*network) {}

void Requests::newProject() {
    esotereel_gui_helper::req_new_project(ptr_network);
}

void Requests::projectAll() {
    esotereel_gui_helper::req_project_all(ptr_network);
}

void Requests::setClientLevel(uint32_t clientId, CPermissionLevel level) {
    esotereel_gui_helper::req_set_client_level(ptr_network, clientId, level);
}

void Requests::setDefaultLevel(CPermissionLevel level) {
    esotereel_gui_helper::req_set_default_level(ptr_network, level);
}

void Requests::inspectProject(const QString &path) {
    QByteArray pathUtf8 = path.toUtf8();
    esotereel_gui_helper::req_inspect_project(ptr_network, StringView::fromQUtf8String(pathUtf8));
}

void Requests::openProject(const QString &path, bool backup) {
    QByteArray pathUtf8 = path.toUtf8();
    esotereel_gui_helper::req_open_project(ptr_network, StringView::fromQUtf8String(pathUtf8), backup);
}

void Requests::saveProject(bool overwrite) {
    esotereel_gui_helper::req_save_project(ptr_network, overwrite);
}

void Requests::saveProjectAs(const QString &path, bool overwrite) {
    QByteArray pathUtf8 = path.toUtf8();
    esotereel_gui_helper::req_save_project_as(ptr_network, StringView::fromQUtf8String(pathUtf8), overwrite);
}

void Requests::listAutosaveGenerations() {
    esotereel_gui_helper::req_list_autosave_generations(ptr_network);
}

void Requests::restoreAutosaveGeneration(const QString &generationId) {
    QByteArray idUtf8 = generationId.toUtf8();
    esotereel_gui_helper::req_restore_autosave_generation(ptr_network, StringView::fromQUtf8String(idUtf8));
}

namespace {
esotereel_gui_helper::CAssetRef toCAssetRef(const std::array<uint8_t, 16> &assetId) {
    esotereel_gui_helper::CAssetRef ref{};
    std::copy(assetId.begin(), assetId.end(), std::begin(ref.bytes));
    return ref;
}
} // namespace

std::optional<std::array<uint8_t, 16>> Requests::registerAssetReference(const QString &path) {
    QByteArray pathUtf8 = path.toUtf8();
    auto result = esotereel_gui_helper::req_register_asset_reference(ptr_network,
                                                                     StringView::fromQUtf8String(pathUtf8));
    if (!result.is_ok) {
        // エラー文字列は Rust 側の所有なので、取り込んで解放する。
        (void)OwnedString::intoStdString(result.value.err);
        return std::nullopt;
    }
    std::array<uint8_t, 16> assetId{};
    std::copy(std::begin(result.value.ok.bytes), std::end(result.value.ok.bytes), assetId.begin());
    return assetId;
}

std::optional<std::array<uint8_t, 16>> Requests::registerAssetReferenceInFolder(
    const QString &path, const QString &folder) {
    QByteArray pathUtf8 = path.toUtf8();
    QByteArray folderUtf8 = folder.toUtf8();
    auto result = esotereel_gui_helper::req_register_asset_reference_in_folder(
        ptr_network, StringView::fromQUtf8String(pathUtf8),
        StringView::fromQUtf8String(folderUtf8));
    if (!result.is_ok) {
        (void)OwnedString::intoStdString(result.value.err);
        return std::nullopt;
    }
    std::array<uint8_t, 16> assetId{};
    std::copy(std::begin(result.value.ok.bytes), std::end(result.value.ok.bytes), assetId.begin());
    return assetId;
}

void Requests::createAssetFolder(const QString &folder) {
    QByteArray folderUtf8 = folder.toUtf8();
    esotereel_gui_helper::req_create_asset_folder(ptr_network,
                                                  StringView::fromQUtf8String(folderUtf8));
}

void Requests::renameAssetFolder(const QString &folder, const QString &newName) {
    QByteArray folderUtf8 = folder.toUtf8();
    QByteArray newNameUtf8 = newName.toUtf8();
    esotereel_gui_helper::req_rename_asset_folder(ptr_network,
                                                  StringView::fromQUtf8String(folderUtf8),
                                                  StringView::fromQUtf8String(newNameUtf8));
}

void Requests::moveAssetFolder(const QString &folder, const QString &destParent) {
    QByteArray folderUtf8 = folder.toUtf8();
    QByteArray destParentUtf8 = destParent.toUtf8();
    esotereel_gui_helper::req_move_asset_folder(ptr_network,
                                                StringView::fromQUtf8String(folderUtf8),
                                                StringView::fromQUtf8String(destParentUtf8));
}

void Requests::deleteAssetFolder(const QString &folder) {
    QByteArray folderUtf8 = folder.toUtf8();
    esotereel_gui_helper::req_delete_asset_folder(ptr_network,
                                                  StringView::fromQUtf8String(folderUtf8));
}

void Requests::moveAsset(const std::array<uint8_t, 16> &assetId, const QString &folder) {
    QByteArray folderUtf8 = folder.toUtf8();
    esotereel_gui_helper::req_move_asset(ptr_network, toCAssetRef(assetId),
                                         StringView::fromQUtf8String(folderUtf8));
}

void Requests::setAssetPosition(const std::array<uint8_t, 16> &assetId, double x, double y) {
    esotereel_gui_helper::req_set_asset_position(ptr_network, toCAssetRef(assetId), x, y);
}

void Requests::rescanAssetTree() {
    esotereel_gui_helper::req_rescan_asset_tree(ptr_network);
}

void Requests::renameAsset(const std::array<uint8_t, 16> &assetId, const QString &name) {
    QByteArray nameUtf8 = name.toUtf8();
    esotereel_gui_helper::req_rename_asset(ptr_network, toCAssetRef(assetId),
                                           StringView::fromQUtf8String(nameUtf8));
}

void Requests::removeAsset(const std::array<uint8_t, 16> &assetId) {
    esotereel_gui_helper::req_remove_asset(ptr_network, toCAssetRef(assetId));
}

void Requests::relinkAsset(const std::array<uint8_t, 16> &assetId, const QString &path) {
    QByteArray pathUtf8 = path.toUtf8();
    esotereel_gui_helper::req_relink_asset(ptr_network, toCAssetRef(assetId),
                                           StringView::fromQUtf8String(pathUtf8));
}

void Requests::convertAssetToManaged(const std::array<uint8_t, 16> &assetId) {
    esotereel_gui_helper::req_convert_asset_to_managed(ptr_network, toCAssetRef(assetId));
}

void Requests::searchMissingAssets(const QString &folder) {
    QByteArray folderUtf8 = folder.toUtf8();
    esotereel_gui_helper::req_search_missing_assets(ptr_network,
                                                   StringView::fromQUtf8String(folderUtf8));
}

void Requests::loadStream(QString path) noexcept {
    QByteArray pathUtf8 = path.toUtf8();
    auto pathView = StringView::fromQUtf8String(pathUtf8);

    esotereel_gui_helper::req_load_stream(ptr_network, pathView);
}

void Requests::fetchFrame(TimelineId timelineId, TimelineTick playhead,
                          std::pair<TimelineTick, TimelineTick> visible_range) noexcept {
    esotereel_gui_helper::req_fetch_frame(ptr_network, timelineId, playhead, visible_range.first, visible_range.second);
}

void Requests::debugProjectLog() noexcept {
    esotereel_gui_helper::req_project_log(ptr_network);
}
} // namespace esotereel