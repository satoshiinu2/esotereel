#pragma once

#include "Result.h"
#include "esotereel_gui_helper.h"
#include <QImage>
#include <QString>
#include <QStringList>
#include <QVector>
#include <array>
#include <cstdint>
#include <optional>

namespace esotereel {
class ClientState;

// サーバーから同期されたアセット1件。id は UUID の16バイトを
// 文字列化せずそのまま保持する。availability は
// 0=External、1=Managed、2=Missing（存在チェックで導出した欠落も
// 含む）。path は種別に応じたパス（Missing では以前のパス）。
// fingerprintSize は未計測なら空。sizeMismatch は実ファイルの
// サイズが fingerprint と食い違う警告状態。
struct AssetEntry {
    std::array<uint8_t, 16> id{};
    QString name;
    uint8_t availability = 0;
    QString path;
    std::optional<uint64_t> fingerprintSize;
    bool hasFingerprintHash = false;
    bool inUse = false;
    bool sizeMismatch = false;
    // 所属フォルダ（assets/ からの相対パス、ルート直下は空）と
    // 実配置の相対パス。position は2D配置座標（未配置は空）。
    QString folder;
    QString treePath;
    std::optional<std::pair<double, double>> position;

    AssetEntry() = default;
    explicit AssetEntry(esotereel_gui_helper::CAssetEntry ffi);
};

// 欠落アセット再発見検索の1件分の結果。status は
// 0=自動付け替え済み（path が新しい所在、alsoFound は同じ内容の
// 他のコピー）、1=候補あり（candidates からユーザーが選ぶ）、
// 2=見つからなかった。
struct AssetSearchOutcome {
    std::array<uint8_t, 16> id{};
    uint8_t status = 2;
    QString path;
    QStringList candidates;
    QStringList alsoFound;

    AssetSearchOutcome() = default;
    explicit AssetSearchOutcome(esotereel_gui_helper::CAssetSearchOutcome ffi);
};

class Assets {
  public:
    static Result<QVector<AssetEntry>> list(ClientState *state);
    // 同期されたフォルダツリー（相対パスの集合。空フォルダ含む）。
    static Result<QStringList> folders(ClientState *state);
    // アセットツリーの通知を取り出す（取り出すと空になる）。
    static Result<QStringList> takeTreeNotices(ClientState *state);
    // 再発見検索の結果を取り出す（取り出すと空になる）。
    // 結果がまだ無ければ nullopt。
    static Result<std::optional<QVector<AssetSearchOutcome>>> takeSearchResult(ClientState *state);
    // ローカルファイルとして読める動画の代表フレーム（長辺 maxDimension 以下）。
    // 読めなければ null の QImage。
    static QImage videoThumbnail(const QString &path, int maxDimension);
};

} // namespace esotereel
