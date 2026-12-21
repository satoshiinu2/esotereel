#pragma once

#include <QDebug>
#include <QFile>
#include <QIcon>
#include <QPainter>
#include <QPalette>
#include <QSvgRenderer>
#include <QString>

namespace esotereel::window {

// 同梱 SVG（currentColor）をテーマ色で tint してアイコンにする。
// Light / Dark のどちらでも palette の文字色で見える形。
// SVG でない・読めないパスは QIcon にそのまま渡す。
inline QIcon tintedIcon(const QString &path, const QPalette &palette) {
    if (!path.endsWith(QStringLiteral(".svg"), Qt::CaseInsensitive)) {
        return QIcon(path);
    }
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly)) {
        qWarning() << "tintedIcon: icon not found:" << path;
        return QIcon();
    }
    const QString svg = QString::fromUtf8(file.readAll());
    auto render = [&svg](const QColor &color) {
        QString tinted = svg;
        tinted.replace(QStringLiteral("currentColor"), color.name());
        QSvgRenderer renderer(tinted.toUtf8());
        QPixmap pixmap(32, 32);
        pixmap.fill(Qt::transparent);
        QPainter painter(&pixmap);
        renderer.render(&painter);
        return pixmap;
    };
    QIcon icon;
    icon.addPixmap(render(palette.color(QPalette::Text)), QIcon::Normal);
    icon.addPixmap(render(palette.color(QPalette::Disabled, QPalette::Text)), QIcon::Disabled);
    return icon;
}

} // namespace esotereel::window
