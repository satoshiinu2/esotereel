#include "Assets.h"
#include "ClientState.h"
#include "Array.h"
#include "StringView.h"
#include <algorithm>

namespace esotereel {

AssetEntry::AssetEntry(esotereel_gui_helper::CAssetEntry ffi)
    : name(OwnedString::toQString(ffi.name)), availability(ffi.availability),
      path(OwnedString::toQString(ffi.path)), hasFingerprintHash(ffi.has_fingerprint_hash),
      inUse(ffi.in_use), sizeMismatch(ffi.size_mismatch),
      folder(OwnedString::toQString(ffi.folder)),
      treePath(OwnedString::toQString(ffi.tree_path)) {
    std::copy(std::begin(ffi.id.bytes), std::end(ffi.id.bytes), id.begin());
    if (ffi.fingerprint_size.has_value) {
        fingerprintSize = ffi.fingerprint_size.value.some;
    }
    if (ffi.has_position) {
        position = std::make_pair(ffi.position_x, ffi.position_y);
    }
    OwnedString::free(ffi.name);
    OwnedString::free(ffi.path);
    OwnedString::free(ffi.folder);
    OwnedString::free(ffi.tree_path);
}

Result<QVector<AssetEntry>> Assets::list(ClientState *state) {
    if (!state) {
        return Result<QVector<AssetEntry>>::err("State is null");
    }
    auto result = esotereel_gui_helper::client_synced_assets(*state);
    return Result<QVector<AssetEntry>>(
        result, [](const esotereel_gui_helper::CAssetEntry &ffi) { return AssetEntry(ffi); });
}

namespace {

QStringList takeOwnedStringArray(esotereel_gui_helper::FfiArray<esotereel_gui_helper::FfiOwnedString> array) {
    QStringList out;
    const auto *data = Array::data(array);
    for (size_t i = 0; i < Array::size(array); ++i) {
        out.append(OwnedString::toQString(data[i]));
        OwnedString::free(data[i]);
    }
    Array::free(array);
    return out;
}

} // namespace

AssetSearchOutcome::AssetSearchOutcome(esotereel_gui_helper::CAssetSearchOutcome ffi)
    : status(ffi.status), path(OwnedString::toQString(ffi.path)) {
    std::copy(std::begin(ffi.id.bytes), std::end(ffi.id.bytes), id.begin());
    OwnedString::free(ffi.path);
    candidates = takeOwnedStringArray(ffi.candidates);
    alsoFound = takeOwnedStringArray(ffi.also_found);
}

Result<std::optional<QVector<AssetSearchOutcome>>> Assets::takeSearchResult(ClientState *state) {
    if (!state) {
        return Result<std::optional<QVector<AssetSearchOutcome>>>::err("State is null");
    }
    auto result = esotereel_gui_helper::client_take_asset_search_result(*state);
    return Result<std::optional<QVector<AssetSearchOutcome>>>(
        result,
        [](const esotereel_gui_helper::FfiArray<esotereel_gui_helper::CAssetSearchOutcome> &ffi) {
            QVector<AssetSearchOutcome> out;
            const auto *data = Array::data(ffi);
            for (size_t i = 0; i < Array::size(ffi); ++i) {
                out.append(AssetSearchOutcome(data[i]));
            }
            auto array = ffi;
            Array::free(array);
            return out;
        });
}


Result<QStringList> Assets::folders(ClientState *state) {
    if (!state) {
        return Result<QStringList>::err("State is null");
    }
    auto result = esotereel_gui_helper::client_synced_asset_folders(*state);
    return Result<QStringList>(
        result, [](const esotereel_gui_helper::FfiOwnedString &owned) {
            return OwnedString::intoQString(owned);
        });
}

Result<QStringList> Assets::takeTreeNotices(ClientState *state) {
    if (!state) {
        return Result<QStringList>::err("State is null");
    }
    auto result = esotereel_gui_helper::client_take_asset_tree_notices(*state);
    return Result<QStringList>(
        result, [](const esotereel_gui_helper::FfiOwnedString &owned) {
            return OwnedString::intoQString(owned);
        });
}

QImage Assets::videoThumbnail(const QString &path, int maxDimension) {
    const QByteArray pathUtf8 = path.toUtf8();
    auto result = esotereel_gui_helper::asset_video_thumbnail_ffi(
        StringView::fromQUtf8String(pathUtf8), static_cast<uint32_t>(std::max(1, maxDimension)));
    if (!result.is_ok) {
        OwnedString::free(result.value.err);
        return QImage();
    }
    auto thumbnail = result.value.ok;
    QImage image;
    if (thumbnail.width > 0 && thumbnail.height > 0 &&
        Array::size(thumbnail.rgba) ==
            static_cast<size_t>(thumbnail.width) * thumbnail.height * 4) {
        image = QImage(Array::data(thumbnail.rgba), static_cast<int>(thumbnail.width),
                       static_cast<int>(thumbnail.height),
                       static_cast<qsizetype>(thumbnail.width) * 4, QImage::Format_RGBA8888)
                    .copy();
    }
    Array::free(thumbnail.rgba);
    return image;
}

} // namespace esotereel
