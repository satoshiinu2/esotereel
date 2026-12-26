#pragma once

// AssetsPanel の分割 cpp 間で共有する内部定義です。

#include "ActionVocab.h"
#include "AssetsPanel.h"
#include "ffi/Actions.h"
#include "ffi/ClipDrag.h"
#include "ffi/ClientState.h"
#include "ffi/Requests.h"
#include "ffi/SettingsFiles.h"
#include "window/ActionHost.h"
#include "window/MainWindow.h"
#include "window/FlowLayout.h"
#include "window/widget/TintedIcon.h"
#include "window/widget/timeline/ClipDragMime.h"
#include "window/widget/timeline/drop.h"

#include <QContextMenuEvent>
#include <QDrag>
#include <QDebug>
#include <QDragEnterEvent>
#include <QDragLeaveEvent>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QFileDialog>
#include <QFileIconProvider>
#include <QFileInfo>
#include <QImageReader>
#include <QHeaderView>
#include <QInputDialog>
#include <QDialog>
#include <QDialogButtonBox>
#include <QLabel>
#include <QRadioButton>
#include <QMenu>
#include <QMessageBox>
#include <QMimeData>
#include <QMouseEvent>
#include <QPainter>
#include <QPalette>
#include <QPushButton>
#include <QFile>
#include <QScrollArea>
#include <QSvgRenderer>
#include <QStackedWidget>
#include <QTreeWidget>
#include <QVBoxLayout>
#include <algorithm>
#include <array>
#include <functional>
#include <optional>


namespace esotereel::window {

constexpr int kRoleKind = Qt::UserRole;
constexpr int kRoleFolder = Qt::UserRole + 1;
constexpr int kRoleAssetIndex = Qt::UserRole + 2;
constexpr int kKindFolder = 0;
constexpr int kKindAsset = 1;

// ドラッグ専用のツリー。アセット行のドラッグでカスタム MIME 型に
// CAssetRef の16バイトを載せる（タイムラインへの追加と、フォルダへの
// 移動の両方に使う）。Missing の行はドラッグが始まらない。
class AssetTreeWidget : public QTreeWidget {
  public:
    using QTreeWidget::QTreeWidget;

    std::function<std::optional<std::array<uint8_t, 16>>(QTreeWidgetItem *item)> assetRefForItem;
    std::function<void(QDragEnterEvent *)> dragEnterHandler;
    std::function<void(QDragMoveEvent *)> dragMoveHandler;
    std::function<void(QDragLeaveEvent *)> dragLeaveHandler;
    std::function<void(QDropEvent *, QTreeWidgetItem *)> dropHandler;

    void dragEnterEvent(QDragEnterEvent *event) override {
        if (dragEnterHandler) {
            dragEnterHandler(event);
        } else {
            QTreeWidget::dragEnterEvent(event);
        }
    }

    void dragMoveEvent(QDragMoveEvent *event) override {
        if (dragMoveHandler) {
            dragMoveHandler(event);
        } else {
            QTreeWidget::dragMoveEvent(event);
        }
    }

    void dragLeaveEvent(QDragLeaveEvent *event) override {
        if (dragLeaveHandler) {
            dragLeaveHandler(event);
        } else {
            QTreeWidget::dragLeaveEvent(event);
        }
    }

    void dropEvent(QDropEvent *event) override {
        if (dropHandler) {
            dropHandler(event, itemAt(event->position().toPoint()));
        } else {
            QTreeWidget::dropEvent(event);
        }
    }

    QStringList mimeTypes() const override {
        return {QString::fromLatin1(kAssetRefMimeType),
                QString::fromLatin1(kAssetFolderMimeType)};
    }

    QMimeData *mimeData(const QList<QTreeWidgetItem *> &items) const override {
        if (items.isEmpty()) {
            return nullptr;
        }
        QTreeWidgetItem *item = items.first();
        if (item->data(0, kRoleKind).toInt() == kKindFolder) {
            const QString folder = item->data(0, kRoleFolder).toString();
            if (folder.isEmpty() || folder == QStringLiteral("imported")) {
                return nullptr;
            }
            auto *mime = new QMimeData;
            mime->setData(QString::fromLatin1(kAssetFolderMimeType), folder.toUtf8());
            return mime;
        }
        if (!assetRefForItem) {
            return nullptr;
        }
        const auto ref = assetRefForItem(item);
        if (!ref.has_value()) {
            return nullptr;
        }
        auto *mime = new QMimeData;
        mime->setData(QString::fromLatin1(kAssetRefMimeType),
                      QByteArray(reinterpret_cast<const char *>(ref->data()),
                                 static_cast<qsizetype>(ref->size())));
        return mime;
    }
};

inline QString stateText(const AssetEntry &entry) {
    QString text;
    switch (entry.availability) {
    case 1:
        text = QStringLiteral("Managed");
        break;
    case 2:
        text = QStringLiteral("Missing");
        break;
    default:
        text = QStringLiteral("External");
        break;
    }
    if (entry.sizeMismatch) {
        text += QStringLiteral(" (modified)");
    }
    return text;
}

inline QString sizeText(const std::optional<uint64_t> &size) {
    if (!size.has_value()) {
        return QStringLiteral("—");
    }
    const uint64_t bytes = *size;
    if (bytes < 1024) {
        return QStringLiteral("%1 B").arg(bytes);
    }
    double value = static_cast<double>(bytes);
    const char *units[] = {"KB", "MB", "GB", "TB"};
    size_t unit = 0;
    do {
        value /= 1024.0;
        ++unit;
    } while (value >= 1024.0 && unit < std::size(units));
    return QStringLiteral("%1 %2").arg(value, 0, 'f', 1).arg(units[unit - 1]);
}

inline QString parentFolderOf(const QString &folder) {
    const int slash = folder.lastIndexOf(QLatin1Char('/'));
    if (slash < 0) {
        return QString();
    }
    return folder.left(slash);
}

inline QString folderLeafName(const QString &folder) {
    const int slash = folder.lastIndexOf(QLatin1Char('/'));
    if (slash < 0) {
        return folder;
    }
    return folder.mid(slash + 1);
}


// アセットのアイコン表示（ファイルマネージャ風グリッド）。
// フォルダとアセットをアイコン／サムネイル＋名前（最大2行）で並べる。
// 選択、フォルダのダブルクリック移動、右クリックメニュー、アセットの
// ドラッグ（タイムラインへの追加とフォルダへの移動）に対応する。
// スクロールは外側の QScrollArea が担い、幅に合わせて列数が変わる。
class AssetIconGridWidget : public QWidget {
  public:
    struct Item {
        bool isFolder = false;
        QString label;
        QString folderPath;
        int assetIndex = -1;
        bool missing = false;
        QPixmap icon;
    };

    explicit AssetIconGridWidget(QWidget *parent = nullptr) : QWidget(parent) {
        setMinimumSize(220, 240);
        setAcceptDrops(true);
    }

    std::function<void(int assetIndex)> assetSelected;
    std::function<void(const QString &folder)> folderOpened;
    // 右クリック。アセットなら assetIndex、フォルダなら folder、
    // 空き領域なら assetIndex = -1 かつ folder 空。
    std::function<void(int assetIndex, const QString &folder, const QPoint &globalPos)>
        contextMenuRequested;
    // タイムラインへのドラッグ用のアセット ID。
    std::function<std::optional<std::array<uint8_t, 16>>(int assetIndex)> assetRefForIndex;
    // ドロップ。folder が空なら現在フォルダへのドロップ。
    std::function<void(const QByteArray &payload, const QString &folder)> assetRefDropped;
    std::function<void(const QStringList &paths, const QString &folder)> filesDropped;
    std::function<void(const ClipDragPayload &payload, const QString &folder)> clipsDropped;

    void setItems(QVector<Item> newItems, int selectedIndex) {
        items = std::move(newItems);
        selectedAssetIndex = selectedIndex;
        updateGeometryForWidth(width());
        update();
    }

  protected:
    void resizeEvent(QResizeEvent *event) override {
        QWidget::resizeEvent(event);
        updateGeometryForWidth(event->size().width());
    }

    void paintEvent(QPaintEvent *event) override {
        Q_UNUSED(event);
        QPainter painter(this);
        painter.fillRect(rect(), palette().color(QPalette::Base));
        if (items.isEmpty()) {
            painter.setPen(palette().color(QPalette::PlaceholderText));
            painter.drawText(rect(), Qt::AlignCenter,
                             tr("Drop files here to register them as assets"));
            return;
        }
        const int columns = columnCount(width());
        for (int i = 0; i < items.size(); ++i) {
            const Item &item = items[i];
            const QRect cell = cellRect(i, columns);
            const bool selected = !item.isFolder && item.assetIndex == selectedAssetIndex;
            if (selected) {
                QColor highlight = palette().color(QPalette::Highlight);
                highlight.setAlpha(64);
                painter.setPen(Qt::NoPen);
                painter.setBrush(highlight);
                painter.drawRoundedRect(cell.adjusted(2, 2, -2, -2), 8, 8);
            }
            if (!item.icon.isNull()) {
                const QSize iconSize = item.icon.size() / item.icon.devicePixelRatio();
                const QPoint iconPos(cell.x() + (cell.width() - iconSize.width()) / 2,
                                     cell.y() + kPadding + (kIconArea - iconSize.height()) / 2);
                painter.drawPixmap(iconPos, item.icon);
            }
            painter.setPen(item.missing ? palette().color(QPalette::Disabled, QPalette::Text)
                                        : palette().color(QPalette::Text));
            const QRect nameRect(cell.x() + 4, cell.y() + kPadding + kIconArea + 2,
                                 cell.width() - 8, kNameHeight);
            drawName(painter, nameRect, item.label);
            if (item.missing) {
                painter.setPen(palette().color(QPalette::PlaceholderText));
                painter.drawText(QRect(cell.x() + 4, nameRect.bottom() + 1, cell.width() - 8, 14),
                                 Qt::AlignHCenter | Qt::AlignTop, tr("Missing"));
            }
        }
    }

    void mousePressEvent(QMouseEvent *event) override {
        if (event->button() != Qt::LeftButton) {
            return;
        }
        const int index = itemAt(event->pos());
        dragItemIndex = -1;
        if (index < 0) {
            selectedAssetIndex = -1;
            if (assetSelected) {
                assetSelected(-1);
            }
            update();
            return;
        }
        const Item &item = items[index];
        if (!item.isFolder) {
            selectedAssetIndex = item.assetIndex;
            dragItemIndex = index;
            dragStart = event->position();
            if (assetSelected) {
                assetSelected(item.assetIndex);
            }
            update();
        }
    }

    void mouseMoveEvent(QMouseEvent *event) override {
        if (dragItemIndex < 0 || !(event->buttons() & Qt::LeftButton)) {
            return;
        }
        if ((event->position() - dragStart).manhattanLength() < 8) {
            return;
        }
        const Item item = items[dragItemIndex];
        dragItemIndex = -1;
        // 欠落アセットはドラッグしない（ツリーと同じ扱い）。
        if (item.missing || !assetRefForIndex) {
            return;
        }
        const auto ref = assetRefForIndex(item.assetIndex);
        if (!ref.has_value()) {
            return;
        }
        auto *mime = new QMimeData;
        mime->setData(QString::fromLatin1(kAssetRefMimeType),
                      QByteArray(reinterpret_cast<const char *>(ref->data()),
                                 static_cast<qsizetype>(ref->size())));
        auto *drag = new QDrag(this);
        drag->setMimeData(mime);
        if (!item.icon.isNull()) {
            drag->setPixmap(item.icon);
            drag->setHotSpot(QPoint(item.icon.width() / 2, item.icon.height() / 2));
        }
        drag->exec(Qt::CopyAction);
    }

    void mouseReleaseEvent(QMouseEvent *event) override {
        Q_UNUSED(event);
        dragItemIndex = -1;
    }

    void contextMenuEvent(QContextMenuEvent *event) override {
        if (!contextMenuRequested) {
            return;
        }
        const int index = itemAt(event->pos());
        if (index < 0) {
            contextMenuRequested(-1, QString(), event->globalPos());
            return;
        }
        const Item &item = items[index];
        if (item.isFolder) {
            contextMenuRequested(-1, item.folderPath, event->globalPos());
        } else {
            contextMenuRequested(item.assetIndex, QString(), event->globalPos());
        }
    }

    void mouseDoubleClickEvent(QMouseEvent *event) override {
        const int index = itemAt(event->pos());
        if (index < 0) {
            return;
        }
        const Item &item = items[index];
        if (item.isFolder && folderOpened) {
            folderOpened(item.folderPath);
        }
    }

    void dragEnterEvent(QDragEnterEvent *event) override {
        if (canDrop(event->mimeData())) {
            event->acceptProposedAction();
        } else {
            event->ignore();
        }
    }

    void dragMoveEvent(QDragMoveEvent *event) override {
        if (canDrop(event->mimeData())) {
            event->acceptProposedAction();
        } else {
            event->ignore();
        }
    }

    void dropEvent(QDropEvent *event) override {
        const QMimeData *mimeData = event->mimeData();
        if (!mimeData || !canDrop(mimeData)) {
            event->ignore();
            return;
        }
        QString folder;
        const int index = itemAt(event->position().toPoint());
        if (index >= 0 && items[index].isFolder) {
            folder = items[index].folderPath;
        }
        event->acceptProposedAction();
        if (auto payload = clipDragPayloadFromMime(mimeData)) {
            if (clipsDropped) {
                clipsDropped(*payload, folder);
            }
            return;
        }
        if (mimeData->hasFormat(QString::fromLatin1(kAssetRefMimeType))) {
            if (assetRefDropped) {
                assetRefDropped(mimeData->data(QString::fromLatin1(kAssetRefMimeType)), folder);
            }
            return;
        }
        if (filesDropped) {
            filesDropped(extractDropFilePaths(mimeData), folder);
        }
    }

  private:
    static constexpr int kCellWidth = 108;
    static constexpr int kCellHeight = 132;
    static constexpr int kPadding = 8;
    static constexpr int kIconArea = 76;
    static constexpr int kNameHeight = 32;

    static bool canDrop(const QMimeData *mimeData) {
        return mimeData &&
               (clipDragPayloadFromMime(mimeData).has_value() ||
                mimeData->hasFormat(QString::fromLatin1(kAssetRefMimeType)) ||
                !extractDropFilePaths(mimeData).isEmpty());
    }

    int columnCount(int widgetWidth) const {
        return std::max(1, widgetWidth / kCellWidth);
    }

    QRect cellRect(int index, int columns) const {
        return QRect((index % columns) * kCellWidth, (index / columns) * kCellHeight, kCellWidth,
                     kCellHeight);
    }

    int itemAt(const QPoint &point) const {
        const int columns = columnCount(width());
        const int column = point.x() / kCellWidth;
        const int row = point.y() / kCellHeight;
        if (column < 0 || column >= columns || row < 0) {
            return -1;
        }
        const int index = row * columns + column;
        return index < items.size() ? index : -1;
    }

    void updateGeometryForWidth(int widgetWidth) {
        const int columns = columnCount(widgetWidth);
        const int rows = items.isEmpty()
                             ? 1
                             : static_cast<int>((items.size() + columns - 1) / columns);
        setMinimumHeight(std::max(240, rows * kCellHeight + kPadding));
    }

    // 名前を最大2行で描く。2行目に入り切らない分は省略する。
    static void drawName(QPainter &painter, const QRect &rect, const QString &name) {
        const QFontMetrics metrics = painter.fontMetrics();
        const int lineHeight = metrics.lineSpacing();
        QString rest = name;
        for (int line = 0; line < 2 && !rest.isEmpty(); ++line) {
            const QRect lineRect(rect.x(), rect.y() + line * lineHeight, rect.width(), lineHeight);
            if (metrics.horizontalAdvance(rest) <= rect.width()) {
                painter.drawText(lineRect, Qt::AlignHCenter | Qt::AlignTop, rest);
                return;
            }
            if (line == 1) {
                painter.drawText(lineRect, Qt::AlignHCenter | Qt::AlignTop,
                                 metrics.elidedText(rest, Qt::ElideRight, rect.width()));
                return;
            }
            int fit = rest.size();
            while (fit > 0 && metrics.horizontalAdvance(rest.left(fit)) > rect.width()) {
                --fit;
            }
            painter.drawText(lineRect, Qt::AlignHCenter | Qt::AlignTop, rest.left(fit));
            rest = rest.mid(fit);
        }
    }

    QVector<Item> items;
    int selectedAssetIndex = -1;
    int dragItemIndex = -1;
    QPointF dragStart;
};

} // namespace esotereel::window
