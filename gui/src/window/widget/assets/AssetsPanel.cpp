#include "AssetsPanel.h"
#include "ffi/Actions.h"
#include "ffi/ClientState.h"
#include "ffi/Requests.h"
#include "window/ActionHost.h"
#include "window/MainWindow.h"
#include "window/FlowLayout.h"
#include "window/widget/timeline/drop.h"

#include <QContextMenuEvent>
#include <QDrag>
#include <QDebug>
#include <QDragEnterEvent>
#include <QDragLeaveEvent>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QFileDialog>
#include <QFileInfo>
#include <QHeaderView>
#include <QInputDialog>
#include <QLabel>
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

// 同梱 SVG（currentColor）をテーマ色で tint してアイコンにする。
// Light / Dark のどちらでも palette の文字色で見える形。
QIcon tintedIcon(const QString &resourcePath, const QPalette &palette) {
    QFile file(resourcePath);
    if (!file.open(QIODevice::ReadOnly)) {
        qWarning() << "AssetsPanel: icon not found:" << resourcePath;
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

// 2Dビュー（デスクトップみたいな自由配置）のキャンバス。
// フォルダとアセットを箱で描き、アセットはドラッグで自由に置ける。
// 離した位置が座標として保存され、フォルダの箱の上で離すと移動になる。
// フォルダのダブルクリックで中へ入る。スクロールは外側の
// QScrollArea が担い、キャンバス自体は中身の広がりに合わせて伸びる。
class AssetCanvasWidget : public QWidget {
  public:
    struct Box {
        bool isFolder = false;
        QString label;
        QString folderPath;
        int assetIndex = -1;
        bool missing = false;
        QPointF position;
    };

    explicit AssetCanvasWidget(QWidget *parent = nullptr) : QWidget(parent) {
        setMinimumSize(320, 240);
    }

    std::function<void(int assetIndex)> assetSelected;
    std::function<void(int assetIndex, double x, double y)> assetPositionChanged;
    std::function<void(int assetIndex, const QString &folder)> assetDroppedOnFolder;
    std::function<void(const QString &folder)> folderOpened;
    // 右クリック。アセットなら assetIndex、フォルダなら folder、
    // 空き領域なら assetIndex = -1 かつ folder 空。
    std::function<void(int assetIndex, const QString &folder, const QPoint &globalPos)>
        contextMenuRequested;
    // タイムラインへのドラッグ用。アセット ID と、ドラッグアウト判定に
    // 使うスクロール表示領域をパネル側から渡す。
    std::function<std::optional<std::array<uint8_t, 16>>(int assetIndex)> assetRefForIndex;
    QWidget *dragOutViewport = nullptr;

    void setBoxes(QVector<Box> newBoxes, int selectedIndex) {
        boxes = std::move(newBoxes);
        selectedAssetIndex = selectedIndex;
        resizeToContent();
        update();
    }

  protected:
    void paintEvent(QPaintEvent *event) override {
        Q_UNUSED(event);
        QPainter painter(this);
        painter.fillRect(rect(), palette().color(QPalette::Base));
        for (const Box &box : boxes) {
            const QRectF rect(box.position, QSizeF(kBoxWidth, kBoxHeight));
            const bool selected = !box.isFolder && box.assetIndex == selectedAssetIndex;
            painter.setPen(selected ? palette().color(QPalette::Highlight)
                                    : palette().color(QPalette::Mid));
            painter.setBrush(box.isFolder ? palette().color(QPalette::AlternateBase)
                                          : palette().color(QPalette::Button));
            painter.drawRoundedRect(rect, 6, 6);
            painter.setPen(box.missing ? palette().color(QPalette::Disabled, QPalette::Text)
                                       : palette().color(QPalette::Text));
            const QString title = box.isFolder ? box.label + QStringLiteral("/") : box.label;
            painter.drawText(rect.adjusted(8, 6, -8, -24), Qt::AlignLeft | Qt::AlignTop,
                             painter.fontMetrics().elidedText(title, Qt::ElideMiddle,
                                                              static_cast<int>(kBoxWidth) - 16));
            if (!box.isFolder) {
                painter.setPen(palette().color(QPalette::PlaceholderText));
                painter.drawText(rect.adjusted(8, 30, -8, -6), Qt::AlignLeft | Qt::AlignTop,
                                 box.missing ? tr("Missing") : QString());
            }
        }
        if (boxes.isEmpty()) {
            painter.setPen(palette().color(QPalette::PlaceholderText));
            painter.drawText(rect(), Qt::AlignCenter,
                             tr("Drop files here to register them as assets"));
        }
    }

    void mousePressEvent(QMouseEvent *event) override {
        if (event->button() != Qt::LeftButton) {
            return;
        }
        const int index = boxAt(event->pos());
        if (index < 0) {
            selectedAssetIndex = -1;
            if (assetSelected) {
                assetSelected(-1);
            }
            update();
            return;
        }
        const Box &box = boxes[index];
        if (!box.isFolder) {
            selectedAssetIndex = box.assetIndex;
            dragBoxIndex = index;
            dragOffset = event->position() - box.position;
            dragStart = event->position();
            dragStartBoxPosition = box.position;
            dragging = false;
            if (assetSelected) {
                assetSelected(box.assetIndex);
            }
            update();
        }
    }

    void mouseMoveEvent(QMouseEvent *event) override {
        if (dragBoxIndex < 0) {
            return;
        }
        if (!dragging && (event->position() - dragStart).manhattanLength() < 4) {
            return;
        }
        dragging = true;
        // 表示領域の外へ出たら、内部の自由配置ではなくタイムライン等
        // へのドラッグ（アセット参照 MIME）に切り替える。欠落アセット
        // はドラッグアウトしない（ツリーと同じ扱い）。
        const Box &dragBox = boxes[dragBoxIndex];
        if (dragOutViewport && assetRefForIndex && !dragBox.missing &&
            !dragOutViewport->rect().contains(
                dragOutViewport->mapFromGlobal(event->globalPosition().toPoint()))) {
            const auto ref = assetRefForIndex(dragBox.assetIndex);
            if (ref.has_value()) {
                auto *mime = new QMimeData;
                mime->setData(QString::fromLatin1(kAssetRefMimeType),
                              QByteArray(reinterpret_cast<const char *>(ref->data()),
                                         static_cast<qsizetype>(ref->size())));
                auto *drag = new QDrag(this);
                drag->setMimeData(mime);
                // 内部配置は保存せず元の位置へ戻す。
                boxes[dragBoxIndex].position = dragStartBoxPosition;
                dragBoxIndex = -1;
                dragging = false;
                resizeToContent();
                update();
                drag->exec(Qt::CopyAction);
                return;
            }
        }
        Box &box = boxes[dragBoxIndex];
        box.position = event->position() - dragOffset;
        box.position.setX(std::max(0.0, box.position.x()));
        box.position.setY(std::max(0.0, box.position.y()));
        resizeToContent();
        update();
    }

    void mouseReleaseEvent(QMouseEvent *event) override {
        if (event->button() != Qt::LeftButton || dragBoxIndex < 0) {
            return;
        }
        const Box box = boxes[dragBoxIndex];
        dragBoxIndex = -1;
        if (!dragging) {
            return;
        }
        dragging = false;
        const QPointF center = box.position + QPointF(kBoxWidth / 2, kBoxHeight / 2);
        for (const Box &candidate : boxes) {
            if (!candidate.isFolder) {
                continue;
            }
            const QRectF rect(candidate.position, QSizeF(kBoxWidth, kBoxHeight));
            if (rect.contains(center)) {
                if (assetDroppedOnFolder) {
                    assetDroppedOnFolder(box.assetIndex, candidate.folderPath);
                }
                return;
            }
        }
        if (assetPositionChanged) {
            assetPositionChanged(box.assetIndex, box.position.x(), box.position.y());
        }
    }

    void contextMenuEvent(QContextMenuEvent *event) override {
        if (!contextMenuRequested) {
            return;
        }
        const int index = boxAt(event->pos());
        if (index < 0) {
            contextMenuRequested(-1, QString(), event->globalPos());
            return;
        }
        const Box &box = boxes[index];
        if (box.isFolder) {
            contextMenuRequested(-1, box.folderPath, event->globalPos());
        } else {
            contextMenuRequested(box.assetIndex, QString(), event->globalPos());
        }
    }

    void mouseDoubleClickEvent(QMouseEvent *event) override {
        const int index = boxAt(event->pos());
        if (index < 0) {
            return;
        }
        const Box &box = boxes[index];
        if (box.isFolder && folderOpened) {
            folderOpened(box.folderPath);
        }
    }

  private:
    static constexpr double kBoxWidth = 132;
    static constexpr double kBoxHeight = 64;

    int boxAt(const QPointF &point) const {
        for (int i = static_cast<int>(boxes.size()) - 1; i >= 0; --i) {
            const QRectF rect(boxes[i].position, QSizeF(kBoxWidth, kBoxHeight));
            if (rect.contains(point)) {
                return i;
            }
        }
        return -1;
    }

    void resizeToContent() {
        double maxX = 320;
        double maxY = 240;
        for (const Box &box : boxes) {
            maxX = std::max(maxX, box.position.x() + kBoxWidth + 16);
            maxY = std::max(maxY, box.position.y() + kBoxHeight + 16);
        }
        setMinimumSize(static_cast<int>(maxX), static_cast<int>(maxY));
        resize(static_cast<int>(maxX), static_cast<int>(maxY));
    }

    QVector<Box> boxes;
    int selectedAssetIndex = -1;
    int dragBoxIndex = -1;
    bool dragging = false;
    QPointF dragOffset;
    QPointF dragStart;
    QPointF dragStartBoxPosition;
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

    canvas = new AssetCanvasWidget(this);
    canvasScroll = new QScrollArea(this);
    canvasScroll->setWidget(canvas);
    canvasScroll->setWidgetResizable(false);
    canvasScroll->setAcceptDrops(true);
    viewStack->addWidget(canvasScroll);
    mainLayout->addWidget(viewStack, 1);

    canvas->assetSelected = [this](int assetIndex) {
        canvasSelectedIndex = assetIndex;
        updateButtonStates();
    };
    canvas->assetPositionChanged = [this](int assetIndex, double x, double y) {
        if (assetIndex < 0 || assetIndex >= entries.size()) {
            return;
        }
        this->state->requests().setAssetPosition(entries[assetIndex].id, x, y);
    };
    canvas->assetDroppedOnFolder = [this](int assetIndex, const QString &folder) {
        if (assetIndex < 0 || assetIndex >= entries.size()) {
            return;
        }
        this->state->requests().moveAsset(entries[assetIndex].id, folder);
    };
    canvas->folderOpened = [this](const QString &folder) { navigateTo(folder); };
    canvas->contextMenuRequested = [this](int assetIndex, const QString &folder,
                                          const QPoint &globalPos) {
        showContextMenu(assetIndex, folder, globalPos);
    };
    canvas->dragOutViewport = canvasScroll->viewport();
    canvas->assetRefForIndex =
        [this](int assetIndex) -> std::optional<std::array<uint8_t, 16>> {
        if (assetIndex < 0 || assetIndex >= entries.size()) {
            return std::nullopt;
        }
        return entries[assetIndex].id;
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
    canvasSelectedIndex = -1;
    rebuildCanvas();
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
        onViewToggled(viewStack->currentWidget() != canvasScroll);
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
    rebuildCanvas();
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

void AssetsPanel::rebuildCanvas() {
    QVector<AssetCanvasWidget::Box> boxes;
    int autoIndex = 0;
    auto autoPosition = [&autoIndex]() {
        const QPointF position(16 + (autoIndex % 4) * 148, 16 + (autoIndex / 4) * 80);
        ++autoIndex;
        return position;
    };
    for (const QString &folder : folders) {
        if (parentFolderOf(folder) != currentFolder) {
            continue;
        }
        AssetCanvasWidget::Box box;
        box.isFolder = true;
        box.label = folderLeafName(folder);
        box.folderPath = folder;
        box.position = autoPosition();
        boxes.append(box);
    }
    for (int index = 0; index < entries.size(); ++index) {
        const AssetEntry &entry = entries[index];
        if (entry.folder != currentFolder) {
            continue;
        }
        AssetCanvasWidget::Box box;
        box.label = entry.name;
        box.folderPath = entry.folder;
        box.assetIndex = index;
        box.missing = entry.availability == 2;
        if (entry.position.has_value()) {
            box.position = QPointF(entry.position->first, entry.position->second);
        } else {
            box.position = autoPosition();
        }
        boxes.append(box);
    }
    canvas->setBoxes(boxes, canvasSelectedIndex);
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
    if (viewStack->currentWidget() == canvasScroll) {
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
                [this, actionId]() { executeAssetAction(actionId, ActionInvocation{}); });
        navButtons.insert(actionId, button);
        navLayout->insertWidget(insertPos++, button);
    }
    refreshNavIcons();
}

void AssetsPanel::refreshNavIcons() {
    const bool canvasView = viewStack && viewStack->currentWidget() == canvasScroll;
    const QMap<QString, QString> iconPaths = {
        {QStringLiteral("std:assets_back"), QStringLiteral(":/icons/lucide/chevron-left.svg")},
        {QStringLiteral("std:assets_forward"),
         QStringLiteral(":/icons/lucide/chevron-right.svg")},
        {QStringLiteral("std:assets_up"), QStringLiteral(":/icons/lucide/chevron-up.svg")},
        {QStringLiteral("std:assets_toggle_view"),
         canvasView ? QStringLiteral(":/icons/lucide/list.svg")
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
    }
}

void AssetsPanel::onNewFolderClicked() {
    runContextAction(QStringLiteral("std:asset_folder_new"), -1, targetFolder());
}

void AssetsPanel::onNewFolderIn(const QString &parent) {
    runContextAction(QStringLiteral("std:asset_folder_new"), -1, parent);
}

void AssetsPanel::onViewToggled(bool canvasView) {
    viewStack->setCurrentWidget(canvasView ? static_cast<QWidget *>(canvasScroll)
                                           : static_cast<QWidget *>(tree));
    if (canvasView) {
        rebuildCanvas();
    }
    updateButtonStates();
}

void AssetsPanel::showContextMenu(int assetIndex, const QString &folder,
                                  const QPoint &globalPos) {
    // 項目は actions レジストリ（assets_context 配置）から作る。
    // 対象（アセット／フォルダ／空き領域）での出し分けと有効・無効は
    // std アクションの id で判定し、未知のプラグインアクションは
    // どの対象でも出す。
    const bool hasAsset = assetIndex >= 0 && assetIndex < entries.size();
    const bool hasFolder = !hasAsset && !folder.isEmpty();
    auto appliesToTarget = [hasAsset, hasFolder](const QString &id) {
        if (id == QStringLiteral("std:asset_rename") || id == QStringLiteral("std:asset_remove") ||
            id == QStringLiteral("std:asset_relink") ||
            id == QStringLiteral("std:asset_convert_to_managed")) {
            return hasAsset;
        }
        if (id == QStringLiteral("std:expand_clip_template")) {
            // 展開先（レイヤー・位置）が要るため、入口はタイムライン
            // へのドロップだけにする。
            return false;
        }
        if (id == QStringLiteral("std:asset_folder_rename") ||
            id == QStringLiteral("std:asset_folder_move") ||
            id == QStringLiteral("std:asset_folder_delete")) {
            return hasFolder;
        }
        return true;
    };

    QMenu menu(this);
    auto actionsResult = Actions::list(state, QStringLiteral("assets_context"));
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
        if (!appliesToTarget(action.id)) {
            continue;
        }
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
