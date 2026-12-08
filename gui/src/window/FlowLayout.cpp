#include "FlowLayout.h"

#include <QWidget>
#include <algorithm>

FlowLayout::FlowLayout(QWidget *parent) : QLayout(parent) {
    setContentsMargins(0, 0, 0, 0);
}

FlowLayout::~FlowLayout() {
    QLayoutItem *item;
    while ((item = takeAt(0)) != nullptr) {
        delete item;
    }
}

void FlowLayout::addItem(QLayoutItem *item) {
    items.append(item);
}

int FlowLayout::count() const {
    return items.size();
}

QLayoutItem *FlowLayout::itemAt(int index) const {
    return items.value(index);
}

QLayoutItem *FlowLayout::takeAt(int index) {
    if (index < 0 || index >= items.size()) {
        return nullptr;
    }
    return items.takeAt(index);
}

Qt::Orientations FlowLayout::expandingDirections() const {
    return {};
}

bool FlowLayout::hasHeightForWidth() const {
    return true;
}

int FlowLayout::heightForWidth(int width) const {
    return doLayout(QRect(0, 0, width, 0), false);
}

void FlowLayout::setGeometry(const QRect &rect) {
    QLayout::setGeometry(rect);
    doLayout(rect, true);
}

QSize FlowLayout::sizeHint() const {
    return minimumSize();
}

QSize FlowLayout::minimumSize() const {
    QSize size;
    for (QLayoutItem *item : items) {
        size = size.expandedTo(item->minimumSize());
    }
    const QMargins margins = contentsMargins();
    size += QSize(margins.left() + margins.right(), margins.top() + margins.bottom());
    return size;
}

int FlowLayout::doLayout(const QRect &rect, bool applyGeometry) const {
    const QMargins margins = contentsMargins();
    const QRect area = rect.adjusted(margins.left(), margins.top(), -margins.right(), -margins.bottom());
    int x = area.x();
    int y = area.y();
    int lineHeight = 0;

    for (QLayoutItem *item : items) {
        const QSize itemSize = item->sizeHint();
        int nextX = x + itemSize.width() + spacing();
        if (nextX - spacing() > area.right() && lineHeight > 0) {
            x = area.x();
            y += lineHeight + spacing();
            nextX = x + itemSize.width() + spacing();
            lineHeight = 0;
        }
        if (applyGeometry) {
            item->setGeometry(QRect(QPoint(x, y), itemSize));
        }
        x = nextX;
        lineHeight = std::max(lineHeight, itemSize.height());
    }
    return y + lineHeight - rect.y() + margins.bottom();
}
