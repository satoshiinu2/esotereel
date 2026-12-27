#include "ClipDragMime.h"

#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>

namespace esotereel::window {

QByteArray clipDragPayloadToJson(const ClipDragPayload &payload) {
    QJsonArray clipIds;
    for (uint64_t clipId : payload.clipIds) {
        clipIds.append(static_cast<double>(clipId));
    }
    const QJsonObject object{
        {QStringLiteral("version"), 1},
        {QStringLiteral("project_id"), payload.projectId},
        {QStringLiteral("timeline_id"), static_cast<double>(payload.timelineId)},
        {QStringLiteral("clip_ids"), clipIds},
        {QStringLiteral("name"), payload.name},
    };
    return QJsonDocument(object).toJson(QJsonDocument::Compact);
}

std::optional<ClipDragPayload> clipDragPayloadFromJson(const QByteArray &data) {
    const QJsonDocument document = QJsonDocument::fromJson(data);
    if (!document.isObject()) {
        return std::nullopt;
    }
    const QJsonObject object = document.object();
    if (object.value(QStringLiteral("version")).toInt() != 1) {
        return std::nullopt;
    }
    ClipDragPayload payload;
    payload.projectId = object.value(QStringLiteral("project_id")).toString();
    payload.timelineId =
        static_cast<uint64_t>(object.value(QStringLiteral("timeline_id")).toDouble());
    payload.name = object.value(QStringLiteral("name")).toString();
    for (const QJsonValue &value : object.value(QStringLiteral("clip_ids")).toArray()) {
        payload.clipIds.push_back(static_cast<uint64_t>(value.toDouble()));
    }
    if (payload.projectId.isEmpty() || payload.clipIds.empty()) {
        return std::nullopt;
    }
    return payload;
}

std::optional<ClipDragPayload> clipDragPayloadFromMime(const QMimeData *mimeData) {
    if (!mimeData || !mimeData->hasFormat(QString::fromLatin1(kClipRefMimeType))) {
        return std::nullopt;
    }
    return clipDragPayloadFromJson(mimeData->data(QString::fromLatin1(kClipRefMimeType)));
}

ClipDragMimeData::ClipDragMimeData(ClipDragPayload payload,
                                   std::function<QString()> templateJsonFactory)
    : payload_(std::move(payload)), templateJsonFactory_(std::move(templateJsonFactory)) {
    setData(QString::fromLatin1(kClipRefMimeType), clipDragPayloadToJson(payload_));
}

QStringList ClipDragMimeData::formats() const {
    QStringList formats = QMimeData::formats();
    if (!formats.contains(QString::fromLatin1(kClipTemplateMimeType))) {
        formats.append(QString::fromLatin1(kClipTemplateMimeType));
    }
    return formats;
}

QVariant ClipDragMimeData::retrieveData(const QString &mimeType, QMetaType type) const {
    if (mimeType == QString::fromLatin1(kClipTemplateMimeType)) {
        if (!templateJson_.has_value()) {
            const QString json = templateJsonFactory_ ? templateJsonFactory_() : QString();
            templateJson_ = json.toUtf8();
        }
        return QVariant::fromValue(*templateJson_);
    }
    return QMimeData::retrieveData(mimeType, type);
}

ClipDragBadge::ClipDragBadge(QWidget *parent) : QLabel(parent) {
    setAttribute(Qt::WA_TransparentForMouseEvents);
    setStyleSheet(QStringLiteral(
        "QLabel { background: rgba(30, 30, 30, 220); color: white; "
        "border-radius: 4px; padding: 3px 8px; font-weight: bold; }"));
    hide();
}

void ClipDragBadge::showAt(const QPoint &parentPos, const QString &text) {
    setText(text);
    adjustSize();
    move(parentPos + QPoint(14, 18));
    show();
    raise();
}

void ClipDragBadge::hideBadge() {
    hide();
}

QString clipDragBadgeText(ClipDropMode mode, bool sameProject, int clipCount) {
    const QString count =
        clipCount > 1 ? QStringLiteral(" (%1 clips)").arg(clipCount) : QString();
    switch (mode) {
    case ClipDropMode::Move:
        return (sameProject ? QStringLiteral("Move") : QStringLiteral("Move to other project")) +
               count;
    case ClipDropMode::Copy:
        return (sameProject ? QStringLiteral("Copy") : QStringLiteral("Copy to other project")) +
               count;
    case ClipDropMode::Link:
        return QStringLiteral("Link (mirror)") + count;
    }
    return QString();
}

} // namespace esotereel::window
