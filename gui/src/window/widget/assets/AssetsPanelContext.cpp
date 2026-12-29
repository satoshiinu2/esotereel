// Assets パネルの右クリックメニューと通知表示。

#include "window/widget/assets/AssetsPanelInternal.h"

#include <functional>

namespace esotereel::window {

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
    // 項目は actions レジストリ（assets_context 配置）から生成
    // 出し分けは placements の when 条件、ここは対象タグを渡すだけ
    // 有効・無効は std アクション id で判定
    const bool hasAsset = assetIndex >= 0 && assetIndex < entries.size();
    const bool hasFolder = !hasAsset && !folder.isEmpty();
    const QStringList targetTags = {hasAsset ? QString::fromLatin1(vocab::kTagAsset)
                                    : hasFolder ? QString::fromLatin1(vocab::kTagFolder)
                                                : QString::fromLatin1(vocab::kTagEmpty)};

    QMenu menu(this);
    // 子コンテナはサブメニュー、group 境界に区切り線
    // 有効・無効は std アクション id で判定
    std::function<void(const QString &, QMenu *)> populate =
        [&](const QString &containerId, QMenu *target) {
            auto childrenResult = Actions::containerChildren(state, containerId, targetTags);
            if (childrenResult.isError()) {
                qWarning() << "AssetsPanel: failed to load context actions:"
                           << QString::fromStdString(*childrenResult.getError());
                QAction *errorAction = target->addAction(tr("Actions unavailable"));
                errorAction->setEnabled(false);
                return;
            }
            QString previousGroup;
            bool first = true;
            for (const ContainerChild &child : childrenResult.unwrap()) {
                if (child.isContainer) {
                    auto subResult =
                        Actions::containerChildren(state, child.container.id, targetTags);
                    if (subResult.isError() || subResult.unwrap().isEmpty()) {
                        continue;
                    }
                }
                const QString group =
                    child.isContainer ? child.container.group : child.action.group;
                if (!first && group != previousGroup) {
                    target->addSeparator();
                }
                first = false;
                previousGroup = group;
                if (child.isContainer) {
                    if (child.container.id.isEmpty()) {
                        continue;
                    }
                    QMenu *sub = target->addMenu(child.container.label);
                    populate(child.container.id, sub);
                    continue;
                }
                const ActionInfo &action = child.action;
                QString label = action.label;
                if (!action.key.isEmpty()) {
                    label += QStringLiteral("\t%1").arg(action.key);
                }
                QAction *menuAction = target->addAction(label);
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
        };
    populate(QStringLiteral("assets_context"), &menu);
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
