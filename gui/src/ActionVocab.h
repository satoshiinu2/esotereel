#pragma once

#include <QString>
#include <QStringList>
#include <QVector>

namespace esotereel::vocab {

// アクション文脈の語彙（タグ・arg）の正はここ1箇所です。
// GUI コード内にタグ名・arg 名の文字列リテラルを散らさず、
// ここから参照し、起動時に gui-lib の語彙レジストリへ申告します
// （ffi/Vocab.h の registerVocab）。診断や表示フィルタは
// レジストリを見て判定します。

// 申告元。将来プラグインが申告する場合は "plugin:<id>" 形式です。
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

/// arg の供給条件です。suppliedWhenTags のいずれかが対象タグに
/// あれば渡せます。suppliedInPlacements は配置名での供給条件で、
/// どちらか一方を満たせば渡せます。
struct ArgDefinition {
    const char *name;
    QStringList suppliedWhenTags;
    QStringList suppliedInPlacements;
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
