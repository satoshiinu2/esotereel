#pragma once

#include <QString>
#include <QStringList>
#include <QVector>

namespace esotereel::vocab {

// アクション文脈の語彙（タグ・arg）の正はここだけ
// 文字列リテラルを散らさずここから参照、起動時に registerVocab で申告
// 診断・表示フィルタはレジストリで判定

// 申告元。プラグイン申告時は "plugin:<id>" 形式
inline constexpr auto kSourceGui = "gui";

// 文脈タグ（placements の when 条件の原子）。
inline constexpr auto kTagClip = "clip";
inline constexpr auto kTagLayer = "layer";
inline constexpr auto kTagFolder = "folder";
inline constexpr auto kTagAsset = "asset";
inline constexpr auto kTagEmpty = "empty";

inline QStringList allTags() {
    return {QString::fromLatin1(kTagClip), QString::fromLatin1(kTagLayer),
            QString::fromLatin1(kTagFolder), QString::fromLatin1(kTagAsset),
            QString::fromLatin1(kTagEmpty)};
}

// アクション引数（args 宣言 / arg.<name>）。
inline constexpr auto kArgClip = "clip";
inline constexpr auto kArgClips = "clips";
inline constexpr auto kArgLayer = "layer";
inline constexpr auto kArgAsset = "asset";
inline constexpr auto kArgFolder = "folder";
inline constexpr auto kArgTime = "time";

// 実行文脈のみの名前（args 宣言の対象外、ctx.* で読む）
inline constexpr auto kInvocationParentFolder = "parent_folder";
inline constexpr auto kInvocationInsertIndex = "insert_index";
inline constexpr auto kInvocationName = "name";
inline constexpr auto kInvocationPath = "path";
inline constexpr auto kInvocationDestFolder = "dest_folder";
inline constexpr auto kInvocationIncludeAssets = "include_assets";

/// arg の供給条件。suppliedWhenTags（対象タグ）か
/// suppliedInContainers（配置名）のどちらかで渡せる
struct ArgDefinition {
    const char *name;
    QStringList suppliedWhenTags;
    QStringList suppliedInContainers;
};

inline QVector<ArgDefinition> argDefinitions() {
    const QString clip = QString::fromLatin1(kTagClip);
    const QString layer = QString::fromLatin1(kTagLayer);
    const QString folder = QString::fromLatin1(kTagFolder);
    const QString asset = QString::fromLatin1(kTagAsset);
    return {
        {kArgClip, {clip}, {}},
        {kArgClips, {clip}, {}},
        {kArgLayer, {layer, clip, folder}, {}},
        {kArgAsset, {asset}, {}},
        {kArgFolder, {folder, asset}, {}},
        {kArgTime, {}, {QStringLiteral("timeline_toolbar"),
                        QStringLiteral("timeline_context")}},
    };
}

} // namespace esotereel::vocab
