// Assets パネルのドラッグ＆ドロップ処理。

#include "window/widget/assets/AssetsPanelInternal.h"

namespace esotereel::window {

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


} // namespace esotereel::window
