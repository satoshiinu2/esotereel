#include "AssetsPanel.h"
#include "ffi/ClientState.h"
#include "ffi/Requests.h"
#include "window/FlowLayout.h"
#include "window/widget/timeline/drop.h"

#include <QDragEnterEvent>
#include <QDragLeaveEvent>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QFileDialog>
#include <QFileInfo>
#include <QHeaderView>
#include <QInputDialog>
#include <QLabel>
#include <QMessageBox>
#include <QMimeData>
#include <QMouseEvent>
#include <QPainter>
#include <QPalette>
#include <QPushButton>
#include <QScrollArea>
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

    QStringList mimeTypes() const override { return {QString::fromLatin1(kAssetRefMimeType)}; }

    QMimeData *mimeData(const QList<QTreeWidgetItem *> &items) const override {
        if (items.isEmpty() || !assetRefForItem) {
            return nullptr;
        }
        const auto ref = assetRefForItem(items.first());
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
        const int index = boxAt(event->position());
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

    void mouseDoubleClickEvent(QMouseEvent *event) override {
        const int index = boxAt(event->position());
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
};

AssetsPanel::AssetsPanel(ClientState *state, QWidget *parent) : QWidget(parent), state(state) {
    setAcceptDrops(true);
    setMinimumWidth(220);

    auto *mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(4, 4, 4, 4);

    auto *folderRow = new QHBoxLayout();
    upButton = new QPushButton(tr("Up"), this);
    folderLabel = new QLabel(QStringLiteral("assets/"), this);
    folderRow->addWidget(upButton);
    folderRow->addWidget(folderLabel, 1);
    mainLayout->addLayout(folderRow);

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
    assetTree->dragEnterHandler = [this](QDragEnterEvent *event) { handleDragEnter(event); };
    assetTree->dragMoveHandler = [this](QDragMoveEvent *event) { handleDragMove(event); };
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
    canvas->folderOpened = [this](const QString &folder) { setCurrentFolder(folder); };

    emptyHintLabel = new QLabel(tr("Drop files here to register them as assets"), this);
    emptyHintLabel->setAlignment(Qt::AlignCenter);
    emptyHintLabel->setWordWrap(true);
    mainLayout->addWidget(emptyHintLabel);

    auto *buttonLayout = new FlowLayout();
    newFolderButton = new QPushButton(tr("New Folder"));
    rescanButton = new QPushButton(tr("Rescan"));
    viewToggleButton = new QPushButton(tr("2D View"));
    viewToggleButton->setCheckable(true);
    renameButton = new QPushButton(tr("Rename"));
    removeButton = new QPushButton(tr("Remove"));
    relinkButton = new QPushButton(tr("Relink..."));
    convertButton = new QPushButton(tr("Convert to Managed"));
    findMissingButton = new QPushButton(tr("Find Missing..."));
    buttonLayout->addWidget(newFolderButton);
    buttonLayout->addWidget(rescanButton);
    buttonLayout->addWidget(viewToggleButton);
    buttonLayout->addWidget(renameButton);
    buttonLayout->addWidget(removeButton);
    buttonLayout->addWidget(relinkButton);
    buttonLayout->addWidget(convertButton);
    buttonLayout->addWidget(findMissingButton);
    mainLayout->addLayout(buttonLayout);

    connect(tree, &QTreeWidget::itemSelectionChanged, this, &AssetsPanel::updateButtonStates);
    connect(tree, &QTreeWidget::itemClicked, this, [this](QTreeWidgetItem *item, int) {
        if (item && item->data(0, kRoleKind).toInt() == kKindFolder) {
            setCurrentFolder(item->data(0, kRoleFolder).toString());
        }
    });
    connect(upButton, &QPushButton::clicked, this,
            [this]() { setCurrentFolder(parentFolderOf(currentFolder)); });
    connect(newFolderButton, &QPushButton::clicked, this, &AssetsPanel::onNewFolderClicked);
    connect(rescanButton, &QPushButton::clicked, this, &AssetsPanel::onRescanClicked);
    connect(viewToggleButton, &QPushButton::toggled, this, &AssetsPanel::onViewToggled);
    connect(renameButton, &QPushButton::clicked, this, &AssetsPanel::onRenameClicked);
    connect(removeButton, &QPushButton::clicked, this, &AssetsPanel::onRemoveClicked);
    connect(relinkButton, &QPushButton::clicked, this, &AssetsPanel::onRelinkClicked);
    connect(convertButton, &QPushButton::clicked, this, &AssetsPanel::onConvertClicked);
    connect(findMissingButton, &QPushButton::clicked, this, &AssetsPanel::onFindMissingClicked);

    updateButtonStates();
    reload();
}

void AssetsPanel::setCurrentFolder(const QString &folder) {
    currentFolder = folder;
    folderLabel->setText(folder.isEmpty() ? QStringLiteral("assets/")
                                          : QStringLiteral("assets/") + folder + QStringLiteral("/"));
    upButton->setEnabled(!folder.isEmpty());
    canvasSelectedIndex = -1;
    rebuildCanvas();
    updateButtonStates();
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
    handleDragEnter(event);
}

void AssetsPanel::dragMoveEvent(QDragMoveEvent *event) {
    handleDragMove(event);
}

void AssetsPanel::dragLeaveEvent(QDragLeaveEvent *event) {
    handleDragLeave(event);
    QWidget::dragLeaveEvent(event);
}

void AssetsPanel::dropEvent(QDropEvent *event) {
    handleDrop(event, nullptr);
}

bool AssetsPanel::canRegisterDrop(const QMimeData *mimeData) const {
    if (!mimeData) {
        return false;
    }
    if (mimeData->hasFormat(QString::fromLatin1(kAssetRefMimeType))) {
        return true;
    }
    return !extractDropFilePaths(mimeData).isEmpty();
}

void AssetsPanel::handleDragEnter(QDragEnterEvent *event) {
    if (canRegisterDrop(event->mimeData())) {
        setDropHighlighted(true);
        event->acceptProposedAction();
    } else {
        event->ignore();
    }
}

void AssetsPanel::handleDragMove(QDragMoveEvent *event) {
    if (canRegisterDrop(event->mimeData())) {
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

const AssetEntry *AssetsPanel::selectedEntry() const {
    if (viewStack->currentWidget() == canvasScroll) {
        if (canvasSelectedIndex < 0 || canvasSelectedIndex >= entries.size()) {
            return nullptr;
        }
        return &entries[canvasSelectedIndex];
    }
    QTreeWidgetItem *item = tree->currentItem();
    if (!item || item->data(0, kRoleKind).toInt() != kKindAsset) {
        return nullptr;
    }
    const int index = item->data(0, kRoleAssetIndex).toInt();
    if (index < 0 || index >= entries.size()) {
        return nullptr;
    }
    return &entries[index];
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
    const AssetEntry *entry = selectedEntry();
    renameButton->setEnabled(entry != nullptr);
    removeButton->setEnabled(entry != nullptr);
    relinkButton->setEnabled(entry != nullptr);
    convertButton->setEnabled(entry != nullptr && entry->availability == 0);
    bool anyMissing = false;
    for (const AssetEntry &candidate : entries) {
        if (candidate.availability == 2) {
            anyMissing = true;
        }
    }
    findMissingButton->setEnabled(anyMissing);
    upButton->setEnabled(!currentFolder.isEmpty());
}

void AssetsPanel::onNewFolderClicked() {
    const QString parent = targetFolder();
    bool ok = false;
    const QString name = QInputDialog::getText(
        this, tr("New Asset Folder"),
        tr("Folder name (created under assets/%1):").arg(parent.isEmpty() ? QString() : parent + QStringLiteral("/")),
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
    const QString folder = parent.isEmpty() ? name.trimmed() : parent + QStringLiteral("/") + name.trimmed();
    state->requests().createAssetFolder(folder);
}

void AssetsPanel::onRescanClicked() {
    state->requests().rescanAssetTree();
}

void AssetsPanel::onViewToggled(bool canvasView) {
    viewStack->setCurrentWidget(canvasView ? static_cast<QWidget *>(canvasScroll)
                                           : static_cast<QWidget *>(tree));
    if (canvasView) {
        rebuildCanvas();
    }
    updateButtonStates();
}

void AssetsPanel::onRenameClicked() {
    const AssetEntry *entry = selectedEntry();
    if (!entry) {
        return;
    }
    bool ok = false;
    const QString name = QInputDialog::getText(this, tr("Rename Asset"), tr("Name:"),
                                               QLineEdit::Normal, entry->name, &ok);
    if (!ok || name.isEmpty() || name == entry->name) {
        return;
    }
    state->requests().renameAsset(entry->id, name);
}

void AssetsPanel::onRemoveClicked() {
    const AssetEntry *entry = selectedEntry();
    if (!entry) {
        return;
    }
    if (entry->inUse) {
        QMessageBox::warning(this, tr("Remove Asset"),
                             tr("This asset is used by one or more clips and cannot be removed."));
        return;
    }
    const auto answer = QMessageBox::question(
        this, tr("Remove Asset"),
        tr("Remove \"%1\" from the project? Its file in the assets folder is deleted; "
           "an external source file itself is not.")
            .arg(entry->name),
        QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
    if (answer != QMessageBox::Yes) {
        return;
    }
    state->requests().removeAsset(entry->id);
}

void AssetsPanel::onRelinkClicked() {
    const AssetEntry *entry = selectedEntry();
    if (!entry) {
        return;
    }
    const QString startDir = QFileInfo(entry->path).absolutePath();
    const QString title =
        entry->availability == 2 ? tr("Relink Asset") : tr("Replace Asset File");
    const QString path = QFileDialog::getOpenFileName(this, title, startDir);
    if (path.isEmpty()) {
        return;
    }
    state->requests().relinkAsset(entry->id, path);
}

void AssetsPanel::onConvertClicked() {
    const AssetEntry *entry = selectedEntry();
    if (!entry || entry->availability != 0) {
        return;
    }
    state->requests().convertAssetToManaged(entry->id);
}

void AssetsPanel::onFindMissingClicked() {
    QMessageBox box(this);
    box.setWindowTitle(tr("Find Missing Assets"));
    box.setText(tr("Search the server's filesystem for the missing asset files?\n"
                   "The folders the files used to be in and the project folder are "
                   "searched. Files whose size and hash match exactly are relinked "
                   "automatically."));
    QPushButton *searchButton = box.addButton(tr("Search"), QMessageBox::AcceptRole);
    QPushButton *folderButton = box.addButton(tr("Choose Folder..."), QMessageBox::ActionRole);
    box.addButton(QMessageBox::Cancel);
    box.exec();
    if (box.clickedButton() == searchButton) {
        state->requests().searchMissingAssets(QString());
    } else if (box.clickedButton() == folderButton) {
        const QString folder = QFileDialog::getExistingDirectory(
            this, tr("Folder to Search (on the Server)"));
        if (!folder.isEmpty()) {
            state->requests().searchMissingAssets(folder);
        }
    }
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
