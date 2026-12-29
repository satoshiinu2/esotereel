// Assets パネル本体（構築・ナビゲーション・ツリー表示）。

#include "window/widget/assets/AssetsPanelInternal.h"

namespace esotereel::window {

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

void AssetsPanel::applyNavEffect(HostEffect::AssetNavKind kind) {
    switch (kind) {
    case HostEffect::AssetNavKind::Invalid:
        qWarning() << "AssetsPanel: invalid nav kind ignored";
        break;
    case HostEffect::AssetNavKind::Back:
        if (backStack.isEmpty()) {
            return;
        }
        forwardStack.append(currentFolder);
        setCurrentFolder(backStack.takeLast());
        break;
    case HostEffect::AssetNavKind::Forward:
        if (forwardStack.isEmpty()) {
            return;
        }
        backStack.append(currentFolder);
        setCurrentFolder(forwardStack.takeLast());
        break;
    case HostEffect::AssetNavKind::Up:
        navigateTo(parentFolderOf(currentFolder));
        break;
    case HostEffect::AssetNavKind::ToggleView:
        onViewToggled(viewStack->currentWidget() != gridScroll);
        refreshNavIcons();
        break;
    }
}

bool AssetsPanel::executeAssetAction(const QString &actionId, ActionInvocation invocation) {
    return ActionHost::execute(windowState, this, actionId, invocation,
                               [this](const HostEffect &effect) {
                                   if (effect.kind == HostEffect::Kind::AssetPanelNav) {
                                       applyNavEffect(effect.navKind);
                                   } else if (effect.kind == HostEffect::Kind::HostCommand &&
                                              windowState.hostCommand) {
                                       windowState.hostCommand(effect.command);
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


void AssetsPanel::reloadNavBar() {
    buildNavBar();
    updateButtonStates();
}

void AssetsPanel::buildNavBar() {
    // ボタンは assets_nav サブツリーを平らに並べた順（flyout なし）
    // std はアイコン、未知はラベル表示
    // フォルダラベル前に並べるため既存を消して先頭へ挿入
    for (QPushButton *button : navButtons) {
        navLayout->removeWidget(button);
        button->deleteLater();
    }
    navButtons.clear();
    auto actionsResult = Actions::listSubtree(state, QStringLiteral("assets_nav"));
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


} // namespace esotereel::window
