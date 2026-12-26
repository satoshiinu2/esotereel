// Assets パネルのアイコン表示（グリッド）。

#include "window/widget/assets/AssetsPanelInternal.h"

namespace esotereel::window {

namespace {

// アイコン表示のアイコン辺（論理ピクセル）。
constexpr int kGridIconSize = 64;

enum class AssetIconKind { Folder, Image, Video, Audio, Template, File };

AssetIconKind iconKindForName(const QString &name) {
    const QString lower = name.toLower();
    if (lower.endsWith(QStringLiteral(".esotemplate"))) {
        return AssetIconKind::Template;
    }
    const QString suffix = QFileInfo(lower).suffix();
    static const QStringList imageSuffixes = {QStringLiteral("png"), QStringLiteral("jpg"),
                                              QStringLiteral("jpeg"), QStringLiteral("gif"),
                                              QStringLiteral("webp"), QStringLiteral("bmp")};
    static const QStringList videoSuffixes = {QStringLiteral("mp4"), QStringLiteral("mov"),
                                              QStringLiteral("mkv"), QStringLiteral("webm"),
                                              QStringLiteral("avi"), QStringLiteral("m4v")};
    static const QStringList audioSuffixes = {QStringLiteral("mp3"), QStringLiteral("wav"),
                                              QStringLiteral("flac"), QStringLiteral("ogg"),
                                              QStringLiteral("m4a"), QStringLiteral("aac")};
    if (imageSuffixes.contains(suffix)) {
        return AssetIconKind::Image;
    }
    if (videoSuffixes.contains(suffix)) {
        return AssetIconKind::Video;
    }
    if (audioSuffixes.contains(suffix)) {
        return AssetIconKind::Audio;
    }
    return AssetIconKind::File;
}

QString customIconPath(AssetIconKind kind) {
    switch (kind) {
    case AssetIconKind::Folder:
        return QStringLiteral(":/icons/lucide/folder.svg");
    case AssetIconKind::Image:
        return QStringLiteral(":/icons/lucide/image.svg");
    case AssetIconKind::Video:
        return QStringLiteral(":/icons/lucide/film.svg");
    case AssetIconKind::Audio:
        return QStringLiteral(":/icons/lucide/music.svg");
    case AssetIconKind::Template:
        return QStringLiteral(":/icons/lucide/layout-template.svg");
    case AssetIconKind::File:
        return QStringLiteral(":/icons/lucide/file.svg");
    }
    return QStringLiteral(":/icons/lucide/file.svg");
}

// 画像・GIF のサムネイル。読めなければ null。
QPixmap imageThumbnail(const QString &path) {
    QImageReader reader(path);
    reader.setAutoTransform(true);
    const QSize original = reader.size();
    if (original.isValid()) {
        reader.setScaledSize(original.scaled(kGridIconSize, kGridIconSize, Qt::KeepAspectRatio));
    }
    const QImage image = reader.read();
    if (image.isNull()) {
        return QPixmap();
    }
    return QPixmap::fromImage(image.scaled(kGridIconSize, kGridIconSize, Qt::KeepAspectRatio,
                                           Qt::SmoothTransformation));
}

} // namespace

void AssetsPanel::rebuildGrid() {
    // アイコン源は設定で切り替える。custom は同梱アイコン＋サムネイル、
    // native はフォルダ／種別アイコンを OS から取る（サムネイルは共通）。
    bool nativeIcons = false;
    if (auto source =
            SettingsFiles::getValue(state, QStringLiteral("std:assets.native_icon_source"));
        !source.isError()) {
        nativeIcons = source.unwrap().asEnum().value_or("custom") == "native";
    }
    QFileIconProvider iconProvider;

    auto kindIcon = [&](AssetIconKind kind, const QString &path) {
        if (nativeIcons) {
            const QIcon icon = kind == AssetIconKind::Folder
                                   ? iconProvider.icon(QFileIconProvider::Folder)
                                   : iconProvider.icon(QFileInfo(path));
            if (!icon.isNull()) {
                return icon.pixmap(kGridIconSize, kGridIconSize);
            }
        }
        return tintedIcon(customIconPath(kind), palette())
            .pixmap(kGridIconSize, kGridIconSize);
    };

    QVector<AssetIconGridWidget::Item> items;
    for (const QString &folder : folders) {
        if (parentFolderOf(folder) != currentFolder) {
            continue;
        }
        AssetIconGridWidget::Item item;
        item.isFolder = true;
        item.label = folderLeafName(folder);
        item.folderPath = folder;
        item.icon = kindIcon(AssetIconKind::Folder, QString());
        items.append(item);
    }
    for (int index = 0; index < entries.size(); ++index) {
        const AssetEntry &entry = entries[index];
        if (entry.folder != currentFolder) {
            continue;
        }
        AssetIconGridWidget::Item item;
        item.label = entry.name;
        item.folderPath = entry.folder;
        item.assetIndex = index;
        item.missing = entry.availability == 2;
        const AssetIconKind kind = iconKindForName(entry.name);
        // サムネイルはローカルで読める実ファイルだけ。欠落や
        // サーバー側にしか無い素材は種別アイコンへ落とす。
        QPixmap thumbnail;
        if (!item.missing && (kind == AssetIconKind::Image || kind == AssetIconKind::Video)) {
            const QString cacheKey =
                entry.path + QLatin1Char('|') +
                QString::number(entry.fingerprintSize.value_or(0));
            const auto cached = thumbnailCache.find(cacheKey);
            if (cached != thumbnailCache.end()) {
                thumbnail = cached.value();
            } else {
                thumbnail = kind == AssetIconKind::Image
                                ? imageThumbnail(entry.path)
                                : QPixmap::fromImage(
                                      Assets::videoThumbnail(entry.path, kGridIconSize));
                thumbnailCache.insert(cacheKey, thumbnail);
            }
        }
        item.icon = thumbnail.isNull() ? kindIcon(kind, entry.path) : thumbnail;
        items.append(item);
    }
    grid->setItems(items, gridSelectedIndex);
}


} // namespace esotereel::window
