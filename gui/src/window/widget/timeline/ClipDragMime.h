#pragma once

#include "ffi/ClipDrag.h"
#include <QLabel>
#include <QMimeData>
#include <QString>
#include <cstdint>
#include <functional>
#include <optional>
#include <vector>

namespace esotereel::window {

// クリップドラッグの MIME 形式。参照ペイロード（送り側プロジェクト
// ID＋クリップ参照）とテンプレート形式 JSON の2形式を持つハイブリッド
// で、受け側が同一プロジェクトかどうかで経路を決める。テンプレート
// JSON は遅延生成（retrieveData）で、同一プロジェクト内ドラッグでは
// 生成されない。
inline constexpr const char *kClipRefMimeType = "application/x-esotereel-clip-ref";
inline constexpr const char *kClipTemplateMimeType = "application/x-esotereel-clip-template";

struct ClipDragPayload {
    QString projectId;
    uint64_t timelineId = 0;
    std::vector<uint64_t> clipIds;
    QString name;
};

// 参照ペイロードを JSON で組み立てる／読む。壊れたペイロードは nullopt。
QByteArray clipDragPayloadToJson(const ClipDragPayload &payload);
std::optional<ClipDragPayload> clipDragPayloadFromJson(const QByteArray &data);
std::optional<ClipDragPayload> clipDragPayloadFromMime(const QMimeData *mimeData);

// テンプレート JSON を遅延生成する MIME データ。生成関数は受け側が
// テンプレート形式を要求したときにだけ呼ばれる。
class ClipDragMimeData : public QMimeData {
  public:
    ClipDragMimeData(ClipDragPayload payload, std::function<QString()> templateJsonFactory);

    QStringList formats() const override;

  protected:
    QVariant retrieveData(const QString &mimeType, QMetaType type) const override;

  private:
    ClipDragPayload payload_;
    std::function<QString()> templateJsonFactory_;
    mutable std::optional<QByteArray> templateJson_;
};

// 境界反転バッジ。ドラッグ中にカーソル近くへ「Move」「Copy to other
// project」等を表示し、プロジェクト境界で既定が反転する瞬間を明示する。
class ClipDragBadge : public QLabel {
  public:
    explicit ClipDragBadge(QWidget *parent);
    void showAt(const QPoint &parentPos, const QString &text);
    void hideBadge();
};

// バッジ文言。sameProject と操作種別から決める。
QString clipDragBadgeText(ClipDropMode mode, bool sameProject, int clipCount);

} // namespace esotereel::window
