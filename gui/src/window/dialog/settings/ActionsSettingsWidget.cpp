#include "ActionVocab.h"
#include "ActionsSettingsWidget.h"
#include "ffi/Actions.h"
#include "window/MainWindow.h"

#include <QComboBox>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QKeySequenceEdit>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMessageBox>
#include <QPushButton>
#include <QMap>
#include <QSignalBlocker>
#include <QSplitter>
#include <QTabWidget>
#include <QTreeWidget>
#include <QTimer>
#include <QVBoxLayout>

namespace esotereel::window::dialog {
namespace {

// 編集フォームの1行（入力 + 上書きマーク + 項目リセット）
QHBoxLayout *fieldRow(QWidget *input, QLabel *mark, QPushButton *reset) {
    auto *row = new QHBoxLayout();
    row->addWidget(input, 1);
    row->addWidget(mark);
    row->addWidget(reset);
    return row;
}

} // namespace

ActionsSettingsWidget::ActionsSettingsWidget(WindowGState &windowState, QWidget *parent)
    : QWidget(parent), windowState(windowState) {
    auto *mainLayout = new QVBoxLayout(this);
    mainLayout->addWidget(new QLabel(
        tr("Action visibility, order and overrides per layer "
           "(defaults < user < project). Changes are saved immediately.")));

    auto *layerLayout = new QHBoxLayout();
    layerLayout->addWidget(new QLabel(tr("Layer:")));
    layerCombo = new QComboBox();
    layerCombo->addItem(tr("User"), 0);
    layerCombo->addItem(tr("Project"), 1);
    layerLayout->addWidget(layerCombo);
    layerLayout->addStretch(1);
    mainLayout->addLayout(layerLayout);

    auto *tabs = new QTabWidget();
    mainLayout->addWidget(tabs, 1);

    // --- Layout タブ（表示・並び順） ---
    auto *layoutTab = new QWidget();
    auto *layoutTabLayout = new QVBoxLayout(layoutTab);
    auto *placementLayout = new QHBoxLayout();
    placementLayout->addWidget(new QLabel(tr("Container:")));
    containerCombo = new QComboBox();
    placementLayout->addWidget(containerCombo);
    placementLayout->addStretch(1);
    layoutTabLayout->addLayout(placementLayout);

    layoutList = new QListWidget();
    layoutTabLayout->addWidget(layoutList);

    auto *layoutButtons = new QHBoxLayout();
    auto *upButton = new QPushButton(tr("Move Up"));
    auto *downButton = new QPushButton(tr("Move Down"));
    auto *resetLayoutButton = new QPushButton(tr("Reset Layout"));
    layoutButtons->addWidget(upButton);
    layoutButtons->addWidget(downButton);
    layoutButtons->addWidget(resetLayoutButton);
    layoutButtons->addStretch(1);
    layoutTabLayout->addLayout(layoutButtons);
    tabs->addTab(layoutTab, tr("Layout"));

    // --- Actions タブ（ツリー + 上書き編集） ---
    auto *actionsTab = new QWidget();
    auto *actionsLayout = new QHBoxLayout(actionsTab);
    actionTree = new QTreeWidget();
    actionTree->setColumnCount(3);
    actionTree->setHeaderLabels({tr("Action"), tr("Key"), tr("Overridden")});
    actionTree->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    actionTree->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    actionsLayout->addWidget(actionTree, 1);

    auto *editor = new QWidget();
    auto *editorLayout = new QVBoxLayout(editor);
    editorTitle = new QLabel(tr("Select an action"));
    editorLayout->addWidget(editorTitle);
    auto *form = new QFormLayout();
    labelEdit = new QLineEdit();
    categoryEdit = new QLineEdit();
    iconEdit = new QLineEdit();
    keyEdit = new QKeySequenceEdit();
    const struct {
        const char *field;
        const char *label;
        QWidget *input;
    } fields[] = {
        {"label", "Label", labelEdit},
        {"category", "Category", categoryEdit},
        {"icon", "Icon", iconEdit},
        {"key", "Key", keyEdit},
    };
    for (const auto &field : fields) {
        auto *mark = new QLabel();
        fieldMarks.insert(QString::fromLatin1(field.field), mark);
        auto *reset = new QPushButton(tr("Reset"));
        const QString fieldName = QString::fromLatin1(field.field);
        connect(reset, &QPushButton::clicked, this, [this, fieldName]() {
            if (editingActionId.isEmpty()) {
                return;
            }
            auto result =
                Actions::resetOverride(this->windowState.state, currentLayer(), editingActionId, fieldName);
            if (result.isError()) {
                showError(QString::fromStdString(*result.getError()));
            }
            reloadActions();
        });
        form->addRow(tr(field.label), fieldRow(field.input, mark, reset));
    }
    editorLayout->addLayout(form);

    auto *placementsHeader = new QHBoxLayout();
    placementsHeader->addWidget(new QLabel(tr("Placements:")));
    auto *placementsMark = new QLabel();
    fieldMarks.insert(QStringLiteral("placements"), placementsMark);
    placementsHeader->addWidget(placementsMark);
    placementsHeader->addStretch(1);
    auto *placementsReset = new QPushButton(tr("Reset"));
    connect(placementsReset, &QPushButton::clicked, this, [this]() {
        if (editingActionId.isEmpty()) {
            return;
        }
        auto result = Actions::resetOverride(this->windowState.state, currentLayer(), editingActionId,
                                             QStringLiteral("placements"));
        if (result.isError()) {
            showError(QString::fromStdString(*result.getError()));
        }
        reloadActions();
    });
    placementsHeader->addWidget(placementsReset);
    editorLayout->addLayout(placementsHeader);
    placementsList = new QListWidget();
    editorLayout->addWidget(placementsList, 1);
    auto *savePlacementsButton = new QPushButton(tr("Save Placements"));
    connect(savePlacementsButton, &QPushButton::clicked, this, [this]() {
        if (editingActionId.isEmpty()) {
            return;
        }
        QStringList entries;
        for (int i = 0; i < placementsList->count(); ++i) {
            QListWidgetItem *item = placementsList->item(i);
            if (item->checkState() == Qt::Checked) {
                entries.append(item->data(Qt::UserRole).toString());
            }
        }
        // 完全置換で保存（when 式は引き継がない）
        saveField(QStringLiteral("placements"), entries.join(QStringLiteral(",")));
    });
    editorLayout->addWidget(savePlacementsButton);
    auto *resetAllButton = new QPushButton(tr("Reset All Overrides"));
    connect(resetAllButton, &QPushButton::clicked, this, [this]() {
        if (editingActionId.isEmpty()) {
            return;
        }
        auto result =
            Actions::resetOverride(this->windowState.state, currentLayer(), editingActionId, QString());
        if (result.isError()) {
            showError(QString::fromStdString(*result.getError()));
        }
        reloadActions();
    });
    editorLayout->addWidget(resetAllButton);
    actionsLayout->addWidget(editor, 1);
    tabs->addTab(actionsTab, tr("Actions"));

    // --- Diagnostics タブ ---
    auto *diagnosticsTab = new QWidget();
    auto *diagnosticsLayout = new QVBoxLayout(diagnosticsTab);
    auto *diagnosticsHeader = new QHBoxLayout();
    diagnosticsHeader->addWidget(new QLabel(tr("Context:")));
    diagnosticsTagCombo = new QComboBox();
    diagnosticsTagCombo->addItem(tr("Empty"), QString::fromLatin1(vocab::kTagEmpty));
    diagnosticsTagCombo->addItem(tr("Clip"), QString::fromLatin1(vocab::kTagClip));
    diagnosticsTagCombo->addItem(tr("Layer"), QString::fromLatin1(vocab::kTagLayer));
    diagnosticsTagCombo->addItem(tr("Folder"), QString::fromLatin1(vocab::kTagFolder));
    diagnosticsTagCombo->addItem(tr("Asset"), QString::fromLatin1(vocab::kTagAsset));
    diagnosticsHeader->addWidget(diagnosticsTagCombo);
    auto *refreshDiagnostics = new QPushButton(tr("Refresh"));
    diagnosticsHeader->addWidget(refreshDiagnostics);
    diagnosticsHeader->addStretch(1);
    diagnosticsLayout->addLayout(diagnosticsHeader);
    diagnosticsTree = new QTreeWidget();
    diagnosticsTree->setColumnCount(3);
    diagnosticsTree->setHeaderLabels({tr("Action"), tr("Visible In"), tr("Reasons")});
    diagnosticsTree->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    diagnosticsTree->header()->setSectionResizeMode(2, QHeaderView::Stretch);
    diagnosticsLayout->addWidget(diagnosticsTree, 1);
    tabs->addTab(diagnosticsTab, tr("Diagnostics"));

    connect(layerCombo, &QComboBox::currentIndexChanged, this, [this]() { reload(); });
    connect(containerCombo, &QComboBox::currentIndexChanged, this, [this]() { reloadLayout(); });
    connect(layoutList, &QListWidget::itemChanged, this, [this](QListWidgetItem *) {
        if (!reloading) {
            saveLayout();
        }
    });
    connect(upButton, &QPushButton::clicked, this, [this]() {
        const int row = layoutList->currentRow();
        if (row <= 0) {
            return;
        }
        QListWidgetItem *item = layoutList->takeItem(row);
        layoutList->insertItem(row - 1, item);
        layoutList->setCurrentRow(row - 1);
        saveLayout();
    });
    connect(downButton, &QPushButton::clicked, this, [this]() {
        const int row = layoutList->currentRow();
        if (row < 0 || row + 1 >= layoutList->count()) {
            return;
        }
        QListWidgetItem *item = layoutList->takeItem(row);
        layoutList->insertItem(row + 1, item);
        layoutList->setCurrentRow(row + 1);
        saveLayout();
    });
    connect(resetLayoutButton, &QPushButton::clicked, this, [this]() {
        auto result = Actions::resetLayout(this->windowState.state, currentLayer(), currentContainer());
        if (result.isError()) {
            showError(QString::fromStdString(*result.getError()));
            return;
        }
        reloadLayout();
    });
    connect(actionTree, &QTreeWidget::currentItemChanged, this,
            [this](QTreeWidgetItem *item, QTreeWidgetItem *) {
                if (item) {
                    showEditorFor(item->data(0, Qt::UserRole).toString());
                }
            });
    connect(labelEdit, &QLineEdit::editingFinished, this,
            [this]() { saveField(QStringLiteral("label"), labelEdit->text()); });
    connect(categoryEdit, &QLineEdit::editingFinished, this,
            [this]() { saveField(QStringLiteral("category"), categoryEdit->text()); });
    connect(iconEdit, &QLineEdit::editingFinished, this,
            [this]() { saveField(QStringLiteral("icon"), iconEdit->text()); });
    connect(keyEdit, &QKeySequenceEdit::editingFinished, this, [this]() {
        saveField(QStringLiteral("key"),
                  keyEdit->keySequence().toString(QKeySequence::PortableText));
    });
    connect(diagnosticsTagCombo, &QComboBox::currentIndexChanged, this,
            [this]() { reloadDiagnostics(); });
    connect(refreshDiagnostics, &QPushButton::clicked, this, [this]() { reloadDiagnostics(); });
    connect(tabs, &QTabWidget::currentChanged, this, [this](int index) {
        if (index == 2) {
            reloadDiagnostics();
        }
    });

    reload();
}

uint8_t ActionsSettingsWidget::currentLayer() const {
    return static_cast<uint8_t>(layerCombo->currentData().toInt());
}

QString ActionsSettingsWidget::currentContainer() const {
    return containerCombo->currentData().toString();
}

void ActionsSettingsWidget::showError(const QString &message) {
    QMessageBox::warning(this, tr("Actions"), message);
}

void ActionsSettingsWidget::saveField(const QString &field, const QString &value) {
    if (editingActionId.isEmpty() || reloading) {
        return;
    }
    auto result =
        Actions::setOverride(windowState.state, currentLayer(), editingActionId, field, value);
    if (result.isError()) {
        showError(QString::fromStdString(*result.getError()));
    }
    QTimer::singleShot(0, this, [this]() { reloadActions(); });
}

void ActionsSettingsWidget::reload() {
    reloadLayout();
    reloadActions();
}

void ActionsSettingsWidget::reloadLayout() {
    reloading = true;
    // コンテナ一覧（ルート群 + 全コンテナ）。選択は保つ
    const bool firstLoad = containerCombo->count() == 0;
    const QString keepContainer =
        firstLoad ? QStringLiteral("timeline_toolbar") : currentContainer();
    {
        // 再構築中の currentIndexChanged で再入しない
        const QSignalBlocker blocker(containerCombo);
        containerCombo->clear();
        containerCombo->addItem(tr("(root)"), QString());
        auto containersResult = Actions::containers(windowState.state);
        if (containersResult.isOk()) {
            for (const ContainerInfo &container : containersResult.unwrap()) {
                containerCombo->addItem(
                    QStringLiteral("%1 (%2)").arg(container.label, container.id), container.id);
            }
        }
        const int keepIndex = containerCombo->findData(keepContainer);
        containerCombo->setCurrentIndex(keepIndex >= 0 ? keepIndex : 0);
    }

    layoutList->clear();
    auto all = Actions::list(windowState.state, QString());
    // レイアウト編集では when 条件によらず全件を見せるため全タグを渡す。
    auto children = Actions::containerChildren(windowState.state, currentContainer(),
                                               vocab::allTags());
    if (all.isError() || children.isError()) {
        showError(QString::fromStdString(
            all.isError() ? *all.getError() : *children.getError()));
        reloading = false;
        return;
    }
    QSet<QString> visibleIds;
    for (const ContainerChild &child : children.unwrap()) {
        if (child.isContainer) {
            if (child.container.id.isEmpty()) {
                continue;
            }
            auto *item = new QListWidgetItem(
                QStringLiteral("[%1]").arg(child.container.label), layoutList);
            item->setData(Qt::UserRole, QStringLiteral("container:%1").arg(child.container.id));
            item->setToolTip(child.container.id);
            continue;
        }
        visibleIds.insert(child.action.id);
        auto *item = new QListWidgetItem(child.action.label, layoutList);
        item->setData(Qt::UserRole, child.action.id);
        item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
        item->setCheckState(Qt::Checked);
    }
    for (const ActionInfo &info : all.unwrap()) {
        if (!info.placements.contains(currentContainer()) || visibleIds.contains(info.id)) {
            continue;
        }
        auto *item = new QListWidgetItem(info.label, layoutList);
        item->setData(Qt::UserRole, info.id);
        item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
        item->setCheckState(Qt::Unchecked);
    }
    reloading = false;
}

void ActionsSettingsWidget::saveLayout() {
    QStringList entries;
    for (int i = 0; i < layoutList->count(); ++i) {
        QListWidgetItem *item = layoutList->item(i);
        const QString entry = item->data(Qt::UserRole).toString();
        // 子コンテナは位置だけ保存。アクションはチェック分だけ
        if (entry.startsWith(QStringLiteral("container:")) ||
            item->checkState() == Qt::Checked) {
            entries.append(entry);
        }
    }
    auto result = Actions::setLayout(windowState.state, currentLayer(), currentContainer(), entries);
    if (result.isError()) {
        showError(QString::fromStdString(*result.getError()));
        reloadLayout();
    }
}

void ActionsSettingsWidget::reloadActions() {
    auto all = Actions::list(windowState.state, QString());
    if (all.isError()) {
        showError(QString::fromStdString(*all.getError()));
        return;
    }
    const auto actions = all.unwrap();
    actionsById.clear();
    for (const ActionInfo &info : actions) {
        actionsById.insert(info.id, info);
    }
    const QString keepSelection = editingActionId;
    actionTree->clear();
    // category（スラッシュ区切りパス）でツリー化する。登録順を保つため
    // カテゴリノードは初出順に作る。
    QMap<QString, QTreeWidgetItem *> categoryItems;
    auto categoryItem = [this, &categoryItems](const QString &category) {
        QTreeWidgetItem *parent = nullptr;
        QString path;
        for (const QString &segment : category.split(QLatin1Char('/'))) {
            path = path.isEmpty() ? segment : path + QLatin1Char('/') + segment;
            auto it = categoryItems.find(path);
            if (it == categoryItems.end()) {
                auto *item = parent ? new QTreeWidgetItem(parent, {segment})
                                    : new QTreeWidgetItem(actionTree, {segment});
                item->setFlags(Qt::ItemIsEnabled);
                it = categoryItems.insert(path, item);
            }
            parent = it.value();
        }
        return parent;
    };
    QTreeWidgetItem *reselect = nullptr;
    for (const ActionInfo &info : actions) {
        QTreeWidgetItem *parent = categoryItem(info.category);
        auto *item = new QTreeWidgetItem(
            parent, {info.label, info.key, info.overriddenFields.join(QStringLiteral(", "))});
        item->setFlags(Qt::ItemIsEnabled | Qt::ItemIsSelectable);
        item->setData(0, Qt::UserRole, info.id);
        item->setToolTip(0, info.id);
        if (info.id == keepSelection) {
            reselect = item;
        }
    }
    actionTree->expandAll();
    if (reselect) {
        actionTree->setCurrentItem(reselect);
        showEditorFor(keepSelection);
    } else if (!actions.isEmpty()) {
        // 最初のアクションを選んで編集フォームを埋める。
        QTreeWidgetItemIterator it(actionTree);
        while (*it) {
            if (!(*it)->data(0, Qt::UserRole).toString().isEmpty()) {
                actionTree->setCurrentItem(*it);
                break;
            }
            ++it;
        }
    }
}

void ActionsSettingsWidget::showEditorFor(const QString &actionId) {
    auto it = actionsById.find(actionId);
    if (it == actionsById.end()) {
        return;
    }
    const ActionInfo &info = it.value();
    editingActionId = actionId;
    reloading = true;
    editorTitle->setText(QStringLiteral("%1 (%2)").arg(info.label, info.id));
    labelEdit->setText(info.label);
    labelEdit->setPlaceholderText(info.defaultLabel);
    categoryEdit->setText(info.category);
    categoryEdit->setPlaceholderText(info.defaultCategory);
    iconEdit->setText(info.icon);
    iconEdit->setPlaceholderText(info.defaultIcon);
    keyEdit->setKeySequence(QKeySequence(info.key));
    for (auto markIt = fieldMarks.begin(); markIt != fieldMarks.end(); ++markIt) {
        const bool overridden = info.overriddenFields.contains(markIt.key());
        markIt.value()->setText(overridden ? tr("(overridden)") : QString());
    }
    placementsList->clear();
    QStringList candidates;
    auto containersResult = Actions::containers(windowState.state);
    if (containersResult.isOk()) {
        for (const ContainerInfo &container : containersResult.unwrap()) {
            candidates.append(container.id);
        }
    }
    for (const QString &candidate : candidates) {
        auto *item = new QListWidgetItem(candidate, placementsList);
        item->setData(Qt::UserRole, candidate);
        item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
        item->setCheckState(info.placementEntries.contains(candidate) ? Qt::Checked
                                                                       : Qt::Unchecked);
    }
    reloading = false;
}

void ActionsSettingsWidget::reloadDiagnostics() {
    const QString tag = diagnosticsTagCombo->currentData().toString();
    auto result = Actions::diagnostics(windowState.state, {tag});
    if (result.isError()) {
        showError(QString::fromStdString(*result.getError()));
        return;
    }
    diagnosticsTree->clear();
    for (const ActionDiagnostic &diagnostic : result.unwrap()) {
        auto *item = new QTreeWidgetItem(
            diagnosticsTree,
            {diagnostic.label, diagnostic.visibleIn.join(QStringLiteral(", ")),
             diagnostic.reasons.join(QStringLiteral("\n"))});
        item->setToolTip(0, diagnostic.id);
        item->setFlags(Qt::ItemIsEnabled);
    }
}

} // namespace esotereel::window::dialog
