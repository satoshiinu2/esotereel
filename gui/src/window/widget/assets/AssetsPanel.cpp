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
namespace {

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

QString stateText(const AssetEntry &entry) {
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

QString sizeText(const std::optional<uint64_t> &size) {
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

QString parentFolderOf(const QString &folder) {
    const int slash = folder.lastIndexOf(QLatin1Char('/'));
    if (slash < 0) {
        return QString();
    }
    return folder.left(slash);
}

QString folderLeafName(const QString &folder) {
    const int slash = folder.lastIndexOf(QLatin1Char('/'));
    if (slash < 0) {
        return folder;
    }
    return folder.mid(slash + 1);
}

} // namespace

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

AssetsPanel::AssetsPanel(WindowGState &windowState, QWidget *parent)
    : QWidget(parent), windowState(windowState), state(windowState.state) {
    setAcceptDrops(true);
    setMinimumWidth(220);

    auto *mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(4, 4, 4, 4);

    navLayout = new QHBoxLayout();
    navLayout->setSpacing(2);
    folderLabel = new QLabel(QStringLiteral("assets/"), this);
    navLayout->addWidget(folderLabel, 1);
    mainLayout->addLayout(navLayout);
    buildNavBar();

    viewStack = new QStackedWidget(this);

    auto *assetTree = new AssetTreeWidget(this);
    tree = assetTree;
    tree->setColumnCount(4);
    tree->setHeaderLabels({tr("Name"), tr("State"), tr("Size"), tr("Usage")});
    tree->setSelectionMode(QAbstractItemView::SingleSelection);
    tree->setEditTriggers(QAbstractItemView::NoEditTriggers);
    tree->setDragEnabled(true);
    tree->setAcceptDrops(true);
    tree->setDragDropMode(QAbstractItemView::DragDrop);
    tree->viewport()->setAcceptDrops(true);
    assetTree->dragEnterHandler = [this](QDragEnterEvent *event) {
        handleDragEnter(event, true);
    };
    assetTree->dragMoveHandler = [this](QDragMoveEvent *event) {
        handleDragMove(event, true);
    };
    assetTree->dragLeaveHandler = [this](QDragLeaveEvent *event) { handleDragLeave(event); };
    assetTree->dropHandler = [this](QDropEvent *event, QTreeWidgetItem *item) {
        handleDrop(event, item);
    };
    assetTree->assetRefForItem =
        [this](QTreeWidgetItem *item) -> std::optional<std::array<uint8_t, 16>> {
        if (!item || item->data(0, kRoleKind).toInt() != kKindAsset) {
            return std::nullopt;
        }
        const int index = item->data(0, kRoleAssetIndex).toInt();
        if (index < 0 || index >= entries.size()) {
            return std::nullopt;
        }
        return entries[index].id;
    };
    tree->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(tree, &QTreeWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        QTreeWidgetItem *item = tree->itemAt(pos);
        if (!item) {
            showContextMenu(-1, QString(), tree->viewport()->mapToGlobal(pos));
            return;
        }
        if (item->data(0, kRoleKind).toInt() == kKindFolder) {
            showContextMenu(-1, item->data(0, kRoleFolder).toString(),
                            tree->viewport()->mapToGlobal(pos));
        } else {
            showContextMenu(item->data(0, kRoleAssetIndex).toInt(), QString(),
                            tree->viewport()->mapToGlobal(pos));
        }
    });
    tree->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    for (int column = 1; column < tree->columnCount(); ++column) {
        tree->header()->setSectionResizeMode(column, QHeaderView::ResizeToContents);
    }
    viewStack->addWidget(tree);

    grid = new AssetIconGridWidget(this);
    gridScroll = new QScrollArea(this);
    gridScroll->setWidget(grid);
    gridScroll->setWidgetResizable(true);
    gridScroll->setAcceptDrops(true);
    viewStack->addWidget(gridScroll);
    mainLayout->addWidget(viewStack, 1);

    grid->assetSelected = [this](int assetIndex) {
        gridSelectedIndex = assetIndex;
        updateButtonStates();
    };
    grid->folderOpened = [this](const QString &folder) { navigateTo(folder); };
    grid->contextMenuRequested = [this](int assetIndex, const QString &folder,
                                        const QPoint &globalPos) {
        showContextMenu(assetIndex, folder, globalPos);
    };
    grid->assetRefForIndex =
        [this](int assetIndex) -> std::optional<std::array<uint8_t, 16>> {
        if (assetIndex < 0 || assetIndex >= entries.size()) {
            return std::nullopt;
        }
        return entries[assetIndex].id;
    };
    grid->assetRefDropped = [this](const QByteArray &payload, const QString &folder) {
        if (payload.size() != 16) {
            return;
        }
        std::array<uint8_t, 16> id{};
        std::copy(payload.begin(), payload.end(), id.begin());
        this->state->requests().moveAsset(id, folder.isEmpty() ? currentFolder : folder);
    };
    grid->filesDropped = [this](const QStringList &paths, const QString &folder) {
        registerDroppedFiles(paths, folder.isEmpty() ? currentFolder : folder);
    };
    grid->clipsDropped = [this](const ClipDragPayload &payload, const QString &folder) {
        saveDroppedClipsAsTemplate(payload, folder.isEmpty() ? currentFolder : folder);
    };

    emptyHintLabel = new QLabel(tr("Drop files here to register them as assets"), this);
    emptyHintLabel->setAlignment(Qt::AlignCenter);
    emptyHintLabel->setWordWrap(true);
    mainLayout->addWidget(emptyHintLabel);

    auto *buttonLayout = new FlowLayout();
    newFolderButton = new QPushButton(tr("New Folder"));
    buttonLayout->addWidget(newFolderButton);
    mainLayout->addLayout(buttonLayout);

    connect(tree, &QTreeWidget::itemSelectionChanged, this, &AssetsPanel::updateButtonStates);
    connect(tree, &QTreeWidget::itemClicked, this, [this](QTreeWidgetItem *item, int) {
        if (item && item->data(0, kRoleKind).toInt() == kKindFolder) {
            navigateTo(item->data(0, kRoleFolder).toString());
        }
    });
    connect(newFolderButton, &QPushButton::clicked, this, &AssetsPanel::onNewFolderClicked);

    updateButtonStates();
    reload();
}

void AssetsPanel::setCurrentFolder(const QString &folder) {
    currentFolder = folder;
    folderLabel->setText(folder.isEmpty() ? QStringLiteral("assets/")
                                          : QStringLiteral("assets/") + folder + QStringLiteral("/"));
    gridSelectedIndex = -1;
    rebuildGrid();
    updateButtonStates();
}

void AssetsPanel::navigateTo(const QString &folder) {
    if (folder == currentFolder) {
        return;
    }
    backStack.append(currentFolder);
    forwardStack.clear();
    setCurrentFolder(folder);
}

void AssetsPanel::applyNavEffect(const QString &kind) {
    if (kind == QStringLiteral("back")) {
        if (backStack.isEmpty()) {
            return;
        }
        forwardStack.append(currentFolder);
        setCurrentFolder(backStack.takeLast());
    } else if (kind == QStringLiteral("forward")) {
        if (forwardStack.isEmpty()) {
            return;
        }
        backStack.append(currentFolder);
        setCurrentFolder(forwardStack.takeLast());
    } else if (kind == QStringLiteral("up")) {
        navigateTo(parentFolderOf(currentFolder));
    } else if (kind == QStringLiteral("toggle_view")) {
        onViewToggled(viewStack->currentWidget() != gridScroll);
        refreshNavIcons();
    } else {
        qWarning() << "AssetsPanel: unknown navigation effect" << kind;
    }
}

bool AssetsPanel::executeAssetAction(const QString &actionId, ActionInvocation invocation) {
    return ActionHost::execute(windowState, this, actionId, invocation,
                               [this](const HostEffect &effect) {
                                   if (effect.kind == HostEffect::Kind::AssetPanelNav) {
                                       applyNavEffect(effect.id);
                                   } else if (effect.kind == HostEffect::Kind::HostCommand &&
                                              windowState.hostCommand) {
                                       windowState.hostCommand(effect.id);
                                   } else if (effect.kind == HostEffect::Kind::OpenPanel &&
                                              windowState.openPanel) {
                                       windowState.openPanel(effect.id);
                                   } else if (effect.kind == HostEffect::Kind::Panel &&
                                              windowState.panelRequest) {
                                       windowState.panelRequest(effect.id, effect.operation);
                                   } else {
                                       qWarning() << "AssetsPanel: unhandled host effect"
                                                  << static_cast<int>(effect.kind) << effect.id;
                                   }
                               });
}

void AssetsPanel::reload() {
    auto result = Assets::list(state);
    if (result.isError()) {
        return;
    }
    entries = result.unwrap();
    auto foldersResult = Assets::folders(state);
    if (!foldersResult.isError()) {
        folders = foldersResult.unwrap();
    }
    if (!folders.contains(QStringLiteral("imported"))) {
        folders.append(QStringLiteral("imported"));
    }
    folders.sort();
    // 開いているフォルダが改名・移動・削除（他クライアント含む）で
    // 消えていたら、実在する祖先まで戻す。
    while (!currentFolder.isEmpty() && !folders.contains(currentFolder)) {
        currentFolder = parentFolderOf(currentFolder);
    }
    folderLabel->setText(currentFolder.isEmpty()
                             ? QStringLiteral("assets/")
                             : QStringLiteral("assets/") + currentFolder + QStringLiteral("/"));
    emptyHintLabel->setVisible(entries.isEmpty());
    rebuildTree();
    rebuildGrid();
    updateButtonStates();
    consumeSearchResult();
    consumeTreeNotices();
}

void AssetsPanel::rebuildTree() {
    // 展開状態と選択を保ったまま作り直す。
    QSet<QString> expanded;
    std::function<void(QTreeWidgetItem *)> collect = [&](QTreeWidgetItem *item) {
        if (item->data(0, kRoleKind).toInt() == kKindFolder && item->isExpanded()) {
            expanded.insert(item->data(0, kRoleFolder).toString());
        }
        for (int i = 0; i < item->childCount(); ++i) {
            collect(item->child(i));
        }
    };
    for (int i = 0; i < tree->topLevelItemCount(); ++i) {
        collect(tree->topLevelItem(i));
    }
    const bool firstBuild = tree->topLevelItemCount() == 0;

    tree->clear();
    QMap<QString, QTreeWidgetItem *> folderItems;
    std::function<QTreeWidgetItem *(const QString &)> ensureFolderItem =
        [&](const QString &folder) -> QTreeWidgetItem * {
        if (folder.isEmpty()) {
            return nullptr;
        }
        const auto found = folderItems.find(folder);
        if (found != folderItems.end()) {
            return found.value();
        }
        auto *item = new QTreeWidgetItem({folderLeafName(folder)});
        item->setData(0, kRoleKind, kKindFolder);
        item->setData(0, kRoleFolder, folder);
        item->setToolTip(0, QStringLiteral("assets/") + folder);
        QTreeWidgetItem *parent = ensureFolderItem(parentFolderOf(folder));
        if (parent) {
            parent->addChild(item);
        } else {
            tree->addTopLevelItem(item);
        }
        folderItems.insert(folder, item);
        item->setExpanded(firstBuild || expanded.contains(folder));
        return item;
    };
    for (const QString &folder : folders) {
        ensureFolderItem(folder);
    }
    for (int index = 0; index < entries.size(); ++index) {
        const AssetEntry &entry = entries[index];
        auto *item = new QTreeWidgetItem(
            {entry.name, stateText(entry), sizeText(entry.fingerprintSize),
             entry.inUse ? QString() : tr("Unused")});
        item->setData(0, kRoleKind, kKindAsset);
        item->setData(0, kRoleFolder, entry.folder);
        item->setData(0, kRoleAssetIndex, index);
        item->setToolTip(0, entry.treePath.isEmpty()
                                ? entry.path
                                : QStringLiteral("assets/") + entry.treePath +
                                      QStringLiteral("\n") + entry.path);
        QTreeWidgetItem *parent = ensureFolderItem(entry.folder);
        if (parent) {
            parent->addChild(item);
        } else {
            tree->addTopLevelItem(item);
        }
    }
}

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

void AssetsPanel::dragEnterEvent(QDragEnterEvent *event) {
    handleDragEnter(event, false);
}

void AssetsPanel::dragMoveEvent(QDragMoveEvent *event) {
    handleDragMove(event, false);
}

void AssetsPanel::contextMenuEvent(QContextMenuEvent *event) {
    showContextMenu(-1, QString(), event->globalPos());
}

void AssetsPanel::dragLeaveEvent(QDragLeaveEvent *event) {
    handleDragLeave(event);
    QWidget::dragLeaveEvent(event);
}

void AssetsPanel::dropEvent(QDropEvent *event) {
    handleDrop(event, nullptr);
}

bool AssetsPanel::canRegisterDrop(const QMimeData *mimeData, bool allowFolderDrag) const {
    if (!mimeData) {
        return false;
    }
    if (clipDragPayloadFromMime(mimeData).has_value()) {
        return true;
    }
    if (mimeData->hasFormat(QString::fromLatin1(kAssetRefMimeType))) {
        return true;
    }
    if (allowFolderDrag && mimeData->hasFormat(QString::fromLatin1(kAssetFolderMimeType))) {
        return true;
    }
    return !extractDropFilePaths(mimeData).isEmpty();
}

void AssetsPanel::handleDragEnter(QDragEnterEvent *event, bool allowFolderDrag) {
    if (canRegisterDrop(event->mimeData(), allowFolderDrag)) {
        setDropHighlighted(true);
        event->acceptProposedAction();
    } else {
        event->ignore();
    }
}

void AssetsPanel::handleDragMove(QDragMoveEvent *event, bool allowFolderDrag) {
    if (canRegisterDrop(event->mimeData(), allowFolderDrag)) {
        setDropHighlighted(true);
        event->acceptProposedAction();
    } else {
        event->ignore();
    }
}

void AssetsPanel::handleDragLeave(QDragLeaveEvent *event) {
    Q_UNUSED(event);
    setDropHighlighted(false);
}

void AssetsPanel::handleDrop(QDropEvent *event, QTreeWidgetItem *targetItem) {
    setDropHighlighted(false);
    const QMimeData *mimeData = event->mimeData();
    if (!mimeData) {
        event->ignore();
        return;
    }
    QString folder = currentFolder;
    if (targetItem) {
        folder = targetItem->data(0, kRoleFolder).toString();
    }
    if (auto payload = clipDragPayloadFromMime(mimeData)) {
        event->acceptProposedAction();
        saveDroppedClipsAsTemplate(*payload, folder);
        return;
    }
    if (mimeData->hasFormat(QString::fromLatin1(kAssetFolderMimeType))) {
        // フォルダドラッグはツリー上だけ受ける。落とした先の
        // フォルダ（アセット行ならその所属、空き領域ならルート）が
        // 新しい親になる。
        if (!targetItem && viewStack->currentWidget() != tree) {
            event->ignore();
            return;
        }
        const QString dragged =
            QString::fromUtf8(mimeData->data(QString::fromLatin1(kAssetFolderMimeType)));
        const QString destParent = targetItem ? folder : QString();
        if (dragged.isEmpty() || destParent == dragged ||
            destParent.startsWith(dragged + QStringLiteral("/"))) {
            event->ignore();
            return;
        }
        event->acceptProposedAction();
        state->requests().moveAssetFolder(dragged, destParent);
        const QString leaf = folderLeafName(dragged);
        followFolderRelocation(
            dragged, destParent.isEmpty() ? leaf : destParent + QStringLiteral("/") + leaf);
        return;
    }
    if (mimeData->hasFormat(QString::fromLatin1(kAssetRefMimeType))) {
        // パネル内ドラッグはフォルダへの移動。実ファイル／参照
        // ファイルの移動を伴う。
        const QByteArray payload = mimeData->data(QString::fromLatin1(kAssetRefMimeType));
        if (payload.size() != 16) {
            event->ignore();
            return;
        }
        std::array<uint8_t, 16> id{};
        std::copy(payload.begin(), payload.end(), id.begin());
        event->acceptProposedAction();
        state->requests().moveAsset(id, folder);
        return;
    }
    const QStringList paths = extractDropFilePaths(mimeData);
    if (paths.isEmpty()) {
        event->ignore();
        return;
    }
    event->acceptProposedAction();
    registerDroppedFiles(paths, folder);
}

void AssetsPanel::saveDroppedClipsAsTemplate(const ClipDragPayload &payload,
                                             const QString &folder) {
    const QString ownProjectId = ClipDrag::projectId(state).unwrapOr(QString());
    if (ownProjectId.isEmpty() || payload.projectId != ownProjectId) {
        QMessageBox::information(
            this, tr("Save Template"),
            tr("Clips from another project cannot be saved as a template here yet. "
               "Drop them on a timeline instead."));
        return;
    }
    // 自動命名（後からリネーム可能）＋素材込み／参照の選択だけ聞く。
    const QString autoName = payload.name.isEmpty() ? QStringLiteral("Clip") : payload.name;
    QDialog dialog(this);
    dialog.setWindowTitle(tr("Save as Template"));
    auto *layout = new QVBoxLayout(&dialog);
    layout->addWidget(new QLabel(
        tr("Save as template \"%1\" in %2?").arg(autoName, folder.isEmpty() ? QStringLiteral("assets/") : folder),
        &dialog));
    auto *includeRadio = new QRadioButton(tr("Include asset files"), &dialog);
    auto *referenceRadio = new QRadioButton(tr("Reference assets only"), &dialog);
    referenceRadio->setChecked(true);
    layout->addWidget(includeRadio);
    layout->addWidget(referenceRadio);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel, &dialog);
    connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
    layout->addWidget(buttons);
    if (dialog.exec() != QDialog::Accepted) {
        return;
    }
    ActionInvocation invocation;
    invocation.trigger = QStringLiteral("drop");
    invocation.timelineId = payload.timelineId;
    invocation.clipIds = payload.clipIds;
    invocation.name = autoName;
    invocation.assetFolder = folder;
    invocation.includeAssets = includeRadio->isChecked();
    ActionHost::execute(windowState, this, QStringLiteral("std:save_clip_template"), invocation,
                        [](const HostEffect &) {});
}

void AssetsPanel::registerDroppedFiles(const QStringList &paths, const QString &folder) {
    // ルート直下への登録は既定フォルダ imported へ寄せる
    // （登録リクエストの空フォルダは imported の意味）。
    const QString target = folder.isEmpty() ? QStringLiteral("imported") : folder;
    QStringList failed;
    for (const QString &path : paths) {
        if (!state->requests().registerAssetReferenceInFolder(path, target).has_value()) {
            failed.append(path);
        }
    }
    if (!failed.isEmpty()) {
        QMessageBox::warning(
            this, tr("Register Asset"),
            tr("Failed to register the following files:\n%1").arg(failed.join(QStringLiteral("\n"))));
    }
}

void AssetsPanel::setDropHighlighted(bool highlighted) {
    if (dropHighlighted == highlighted) {
        return;
    }
    dropHighlighted = highlighted;
    if (highlighted) {
        const QString color = palette().color(QPalette::Highlight).name();
        tree->setStyleSheet(QStringLiteral("QTreeWidget { border: 2px solid %1; }").arg(color));
    } else {
        tree->setStyleSheet(QString());
    }
}

bool AssetsPanel::anyMissing() const {
    for (const AssetEntry &candidate : entries) {
        if (candidate.availability == 2) {
            return true;
        }
    }
    return false;
}

void AssetsPanel::followFolderRelocation(const QString &oldFolder, const QString &newFolder) {
    auto relocate = [&oldFolder, &newFolder](QString &folder) {
        if (folder == oldFolder) {
            folder = newFolder;
        } else if (folder.startsWith(oldFolder + QStringLiteral("/"))) {
            folder = newFolder + folder.mid(oldFolder.size());
        }
    };
    for (QString &folder : backStack) {
        relocate(folder);
    }
    for (QString &folder : forwardStack) {
        relocate(folder);
    }
    QString relocated = currentFolder;
    relocate(relocated);
    if (relocated != currentFolder) {
        setCurrentFolder(relocated);
    }
}

QString AssetsPanel::targetFolder() const {
    if (viewStack->currentWidget() == gridScroll) {
        return currentFolder;
    }
    QTreeWidgetItem *item = tree->currentItem();
    if (item) {
        return item->data(0, kRoleFolder).toString();
    }
    return currentFolder;
}

void AssetsPanel::updateButtonStates() {
    if (QPushButton *button = navButtons.value(QStringLiteral("std:assets_back"))) {
        button->setEnabled(!backStack.isEmpty());
    }
    if (QPushButton *button = navButtons.value(QStringLiteral("std:assets_forward"))) {
        button->setEnabled(!forwardStack.isEmpty());
    }
    if (QPushButton *button = navButtons.value(QStringLiteral("std:assets_up"))) {
        button->setEnabled(!currentFolder.isEmpty());
    }
}

void AssetsPanel::reloadNavBar() {
    buildNavBar();
    updateButtonStates();
}

void AssetsPanel::buildNavBar() {
    // ボタンは actions レジストリ（assets_nav 配置）のレイアウト順。
    // std アクションはアイコン、未知のものはラベルで出す。
    // フォルダラベルの前に並べるため、既存ボタンを消してから先頭へ挿す。
    for (QPushButton *button : navButtons) {
        navLayout->removeWidget(button);
        button->deleteLater();
    }
    navButtons.clear();
    auto actionsResult = Actions::list(state, QStringLiteral("assets_nav"));
    if (actionsResult.isError()) {
        qWarning() << "AssetsPanel: failed to load navigation actions:"
                   << QString::fromStdString(*actionsResult.getError());
        return;
    }
    int insertPos = 0;
    for (const ActionInfo &action : actionsResult.unwrap()) {
        auto *button = new QPushButton(this);
        button->setFlat(true);
        button->setIconSize(QSize(18, 18));
        QString tooltip = action.tooltip.isEmpty() ? action.label : action.tooltip;
        if (!action.key.isEmpty()) {
            tooltip += QStringLiteral(" (%1)").arg(action.key);
        }
        button->setToolTip(tooltip);
        const QString actionId = action.id;
        connect(button, &QPushButton::clicked, this,
                [this, actionId]() {
                    ActionInvocation invocation;
                    invocation.trigger = QStringLiteral("toolbar");
                    executeAssetAction(actionId, invocation);
                });
        navButtons.insert(actionId, button);
        navLayout->insertWidget(insertPos++, button);
    }
    refreshNavIcons();
}

void AssetsPanel::refreshNavIcons() {
    const bool gridView = viewStack && viewStack->currentWidget() == gridScroll;
    const QMap<QString, QString> iconPaths = {
        {QStringLiteral("std:assets_back"), QStringLiteral(":/icons/lucide/chevron-left.svg")},
        {QStringLiteral("std:assets_forward"),
         QStringLiteral(":/icons/lucide/chevron-right.svg")},
        {QStringLiteral("std:assets_up"), QStringLiteral(":/icons/lucide/chevron-up.svg")},
        {QStringLiteral("std:assets_toggle_view"),
         gridView ? QStringLiteral(":/icons/lucide/list.svg")
                    : QStringLiteral(":/icons/lucide/layout-grid.svg")},
    };
    for (auto it = navButtons.begin(); it != navButtons.end(); ++it) {
        const QString path = iconPaths.value(it.key());
        if (path.isEmpty()) {
            it.value()->setText(it.key().section(QLatin1Char(':'), 1));
        } else {
            it.value()->setIcon(tintedIcon(path, palette()));
        }
    }
}

void AssetsPanel::changeEvent(QEvent *event) {
    QWidget::changeEvent(event);
    if (event->type() == QEvent::PaletteChange) {
        refreshNavIcons();
        rebuildGrid();
    }
}

void AssetsPanel::onNewFolderClicked() {
    runContextAction(QStringLiteral("std:asset_folder_new"), -1, targetFolder());
}

void AssetsPanel::onNewFolderIn(const QString &parent) {
    runContextAction(QStringLiteral("std:asset_folder_new"), -1, parent);
}

void AssetsPanel::onViewToggled(bool gridView) {
    viewStack->setCurrentWidget(gridView ? static_cast<QWidget *>(gridScroll)
                                           : static_cast<QWidget *>(tree));
    if (gridView) {
        rebuildGrid();
    }
    updateButtonStates();
}

void AssetsPanel::showContextMenu(int assetIndex, const QString &folder,
                                  const QPoint &globalPos) {
    // 項目は actions レジストリ（assets_context 配置）から作る。
    // 対象（アセット／フォルダ／空き領域）での出し分けは placements の
    // when 条件が担い、ここでは対象タグを渡すだけ。有効・無効の判定は
    // 従来どおり std アクションの id で行う。
    const bool hasAsset = assetIndex >= 0 && assetIndex < entries.size();
    const bool hasFolder = !hasAsset && !folder.isEmpty();
    const QStringList targetTags = {hasAsset ? QString::fromLatin1(vocab::kTagAsset)
                                    : hasFolder ? QString::fromLatin1(vocab::kTagFolder)
                                                : QString::fromLatin1(vocab::kTagEmpty)};

    QMenu menu(this);
    auto actionsResult = Actions::list(state, QStringLiteral("assets_context"), targetTags);
    if (actionsResult.isError()) {
        qWarning() << "AssetsPanel: failed to load context actions:"
                   << QString::fromStdString(*actionsResult.getError());
        QAction *errorAction = menu.addAction(tr("Actions unavailable"));
        errorAction->setEnabled(false);
        menu.exec(globalPos);
        return;
    }
    bool separatorPending = false;
    for (const ActionInfo &action : actionsResult.unwrap()) {
        const bool globalGroup = action.id == QStringLiteral("std:assets_find_missing") ||
                                 action.id == QStringLiteral("std:assets_rescan");
        if (globalGroup && !menu.isEmpty() && !separatorPending) {
            menu.addSeparator();
            separatorPending = true;
        }
        QString label = action.label;
        if (!action.key.isEmpty()) {
            label += QStringLiteral("\t%1").arg(action.key);
        }
        QAction *menuAction = menu.addAction(label);
        if (action.id == QStringLiteral("std:asset_convert_to_managed") && hasAsset) {
            menuAction->setEnabled(entries[assetIndex].availability == 0);
        }
        if (action.id == QStringLiteral("std:assets_find_missing")) {
            menuAction->setEnabled(anyMissing());
        }
        if ((action.id == QStringLiteral("std:asset_folder_rename") ||
             action.id == QStringLiteral("std:asset_folder_move") ||
             action.id == QStringLiteral("std:asset_folder_delete")) &&
            folder == QStringLiteral("imported")) {
            menuAction->setEnabled(false);
        }
        const QString actionId = action.id;
        connect(menuAction, &QAction::triggered, this,
                [this, actionId, assetIndex, folder]() {
                    runContextAction(actionId, assetIndex, folder);
                });
    }
    menu.exec(globalPos);
}

void AssetsPanel::runContextAction(const QString &actionId, int assetIndex,
                                   const QString &folder) {
    const bool hasAsset = assetIndex >= 0 && assetIndex < entries.size();
    ActionInvocation invocation;
    invocation.trigger = QStringLiteral("context_menu");
    if (hasAsset) {
        invocation.assetId = entries[assetIndex].id;
        invocation.assetFolder = entries[assetIndex].folder;
    } else if (!folder.isEmpty()) {
        invocation.assetFolder = folder;
    }

    // 入力・確認が要る std アクションはここで受け付けてから実行する。
    // 未知のプラグインアクションは対象だけ渡してそのまま実行する。
    if (actionId == QStringLiteral("std:asset_rename") && hasAsset) {
        const AssetEntry entry = entries[assetIndex];
        bool ok = false;
        const QString name = QInputDialog::getText(this, tr("Rename Asset"), tr("Name:"),
                                                   QLineEdit::Normal, entry.name, &ok);
        if (!ok || name.isEmpty() || name == entry.name) {
            return;
        }
        invocation.name = name;
    } else if (actionId == QStringLiteral("std:asset_remove") && hasAsset) {
        const AssetEntry entry = entries[assetIndex];
        if (entry.inUse) {
            QMessageBox::warning(
                this, tr("Remove Asset"),
                tr("This asset is used by one or more clips and cannot be removed."));
            return;
        }
        const auto answer = QMessageBox::question(
            this, tr("Remove Asset"),
            tr("Remove \"%1\" from the project? Its file in the assets folder is deleted; "
               "an external source file itself is not.")
                .arg(entry.name),
            QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
        if (answer != QMessageBox::Yes) {
            return;
        }
    } else if (actionId == QStringLiteral("std:asset_relink") && hasAsset) {
        const AssetEntry entry = entries[assetIndex];
        const QString startDir = QFileInfo(entry.path).absolutePath();
        const QString title =
            entry.availability == 2 ? tr("Relink Asset") : tr("Replace Asset File");
        const QString path = QFileDialog::getOpenFileName(this, title, startDir);
        if (path.isEmpty()) {
            return;
        }
        invocation.path = path;
    } else if (actionId == QStringLiteral("std:asset_folder_new")) {
        const QString parent = folder.isEmpty() && !hasAsset ? targetFolder() : folder;
        bool ok = false;
        const QString name = QInputDialog::getText(
            this, tr("New Asset Folder"),
            tr("Folder name (created under assets/%1):")
                .arg(parent.isEmpty() ? QString() : parent + QStringLiteral("/")),
            QLineEdit::Normal, QString(), &ok);
        if (!ok || name.trimmed().isEmpty()) {
            return;
        }
        if (name.contains(QLatin1Char('/')) || name.contains(QLatin1Char('\\')) ||
            name == QStringLiteral(".") || name == QStringLiteral("..")) {
            QMessageBox::warning(this, tr("New Asset Folder"),
                                 tr("Folder name must not contain path separators."));
            return;
        }
        invocation.assetFolder = parent;
        invocation.name = name.trimmed();
    } else if (actionId == QStringLiteral("std:asset_folder_rename") && !folder.isEmpty()) {
        bool ok = false;
        const QString name = QInputDialog::getText(
            this, tr("Rename Asset Folder"), tr("Folder name:"), QLineEdit::Normal,
            folderLeafName(folder), &ok);
        const QString trimmed = name.trimmed();
        if (!ok || trimmed.isEmpty() || trimmed == folderLeafName(folder)) {
            return;
        }
        if (trimmed.contains(QLatin1Char('/')) || trimmed.contains(QLatin1Char('\\')) ||
            trimmed == QStringLiteral(".") || trimmed == QStringLiteral("..")) {
            QMessageBox::warning(this, tr("Rename Asset Folder"),
                                 tr("Folder name must not contain path separators."));
            return;
        }
        invocation.name = trimmed;
        if (!executeAssetAction(actionId, invocation)) {
            return;
        }
        const QString parent = parentFolderOf(folder);
        followFolderRelocation(
            folder, parent.isEmpty() ? trimmed : parent + QStringLiteral("/") + trimmed);
        return;
    } else if (actionId == QStringLiteral("std:asset_folder_move") && !folder.isEmpty()) {
        const QString currentParent = parentFolderOf(folder);
        QStringList labels;
        QStringList parents;
        if (!currentParent.isEmpty()) {
            labels.append(tr("(assets root)"));
            parents.append(QString());
        }
        for (const QString &candidate : folders) {
            if (candidate == folder || candidate.startsWith(folder + QStringLiteral("/")) ||
                candidate == currentParent) {
                continue;
            }
            labels.append(candidate);
            parents.append(candidate);
        }
        if (labels.isEmpty()) {
            QMessageBox::information(this, tr("Move Asset Folder"),
                                     tr("There is no folder to move \"%1\" into.").arg(folder));
            return;
        }
        bool ok = false;
        const QString chosen = QInputDialog::getItem(
            this, tr("Move Asset Folder"), tr("Move \"%1\" into:").arg(folder), labels, 0, false,
            &ok);
        if (!ok) {
            return;
        }
        const int index = labels.indexOf(chosen);
        if (index < 0) {
            return;
        }
        invocation.destFolder = parents[index];
        if (!executeAssetAction(actionId, invocation)) {
            return;
        }
        const QString leaf = folderLeafName(folder);
        followFolderRelocation(
            folder,
            parents[index].isEmpty() ? leaf : parents[index] + QStringLiteral("/") + leaf);
        return;
    } else if (actionId == QStringLiteral("std:asset_folder_delete") && !folder.isEmpty()) {
        int assetCount = 0;
        for (const AssetEntry &entry : entries) {
            if (entry.folder == folder || entry.folder.startsWith(folder + QStringLiteral("/"))) {
                ++assetCount;
            }
        }
        const auto answer = QMessageBox::question(
            this, tr("Delete Asset Folder"),
            tr("Delete folder \"%1\" and everything in it (%2 asset(s))? Files in the "
               "assets folder are deleted; external source files themselves are not. "
               "Assets still used by clips cannot be deleted.")
                .arg(folder)
                .arg(assetCount),
            QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
        if (answer != QMessageBox::Yes) {
            return;
        }
        if (!executeAssetAction(actionId, invocation)) {
            return;
        }
        if (currentFolder == folder || currentFolder.startsWith(folder + QStringLiteral("/"))) {
            setCurrentFolder(parentFolderOf(folder));
        }
        return;
    }
    executeAssetAction(actionId, invocation);
}

void AssetsPanel::consumeTreeNotices() {
    if (showingTreeNotices) {
        return;
    }
    auto result = Assets::takeTreeNotices(state);
    if (result.isError() || result.unwrap().isEmpty()) {
        return;
    }
    showingTreeNotices = true;
    QMessageBox::information(this, tr("Asset Folder"), result.unwrap().join(QStringLiteral("\n")));
    showingTreeNotices = false;
}

void AssetsPanel::consumeSearchResult() {
    if (showingSearchResult) {
        return;
    }
    auto result = Assets::takeSearchResult(state);
    if (result.isError() || !result.unwrap().has_value()) {
        return;
    }
    const QVector<AssetSearchOutcome> outcomes = result.unwrap().value();
    showingSearchResult = true;

    auto nameFor = [this](const std::array<uint8_t, 16> &id) {
        for (const AssetEntry &entry : entries) {
            if (entry.id == id) {
                return entry.name;
            }
        }
        return tr("(unknown asset)");
    };

    QStringList summary;
    for (const AssetSearchOutcome &outcome : outcomes) {
        if (outcome.status == 0) {
            summary.append(tr("%1: relinked to %2").arg(nameFor(outcome.id), outcome.path));
            for (const QString &also : outcome.alsoFound) {
                summary.append(tr("    identical copy also found: %1").arg(also));
            }
        } else if (outcome.status == 2) {
            summary.append(tr("%1: not found").arg(nameFor(outcome.id)));
        }
    }
    if (!summary.isEmpty()) {
        QMessageBox::information(this, tr("Find Missing Assets"), summary.join(QStringLiteral("\n")));
    }

    for (const AssetSearchOutcome &outcome : outcomes) {
        if (outcome.status != 1 || outcome.candidates.isEmpty()) {
            continue;
        }
        bool ok = false;
        const QString chosen = QInputDialog::getItem(
            this, tr("Relink Asset"),
            tr("Possible matches for %1 (not verified by hash):").arg(nameFor(outcome.id)),
            outcome.candidates, 0, false, &ok);
        if (ok && !chosen.isEmpty()) {
            state->requests().relinkAsset(outcome.id, chosen);
        }
    }
    showingSearchResult = false;
}

} // namespace esotereel::window
