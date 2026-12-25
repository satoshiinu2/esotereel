#include "ActionsSettingsWidget.h"
#include "ffi/Actions.h"
#include "window/MainWindow.h"

#include <QComboBox>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QKeySequenceEdit>
#include <QLabel>
#include <QListWidget>
#include <QMessageBox>
#include <QPushButton>
#include <QMap>
#include <QTreeWidget>
#include <QTimer>
#include <QVBoxLayout>

namespace esotereel::window::dialog {

ActionsSettingsWidget::ActionsSettingsWidget(WindowGState &windowState, QWidget *parent)
    : QWidget(parent), windowState(windowState) {
    auto *mainLayout = new QVBoxLayout(this);
    mainLayout->addWidget(new QLabel(
        tr("Action visibility, order and keybindings per layer "
           "(defaults < user < project). Changes are saved immediately.")));

    auto *layerLayout = new QHBoxLayout();
    layerLayout->addWidget(new QLabel(tr("Layer:")));
    layerCombo = new QComboBox();
    layerCombo->addItem(tr("User"), 0);
    layerCombo->addItem(tr("Project"), 1);
    layerLayout->addWidget(layerCombo);
    layerLayout->addStretch(1);
    mainLayout->addLayout(layerLayout);

    auto *placementLayout = new QHBoxLayout();
    placementLayout->addWidget(new QLabel(tr("Placement:")));
    placementCombo = new QComboBox();
    placementCombo->addItem(tr("Timeline toolbar"), QStringLiteral("timeline_toolbar"));
    placementCombo->addItem(tr("Timeline context menu"), QStringLiteral("timeline_context"));
    placementCombo->addItem(tr("Assets context menu"), QStringLiteral("assets_context"));
    placementCombo->addItem(tr("Assets navigation bar"), QStringLiteral("assets_nav"));
    placementLayout->addWidget(placementCombo);
    placementLayout->addStretch(1);
    mainLayout->addLayout(placementLayout);

    layoutList = new QListWidget();
    mainLayout->addWidget(layoutList);

    auto *layoutButtons = new QHBoxLayout();
    auto *upButton = new QPushButton(tr("Move Up"));
    auto *downButton = new QPushButton(tr("Move Down"));
    auto *resetLayoutButton = new QPushButton(tr("Reset Layout"));
    layoutButtons->addWidget(upButton);
    layoutButtons->addWidget(downButton);
    layoutButtons->addWidget(resetLayoutButton);
    layoutButtons->addStretch(1);
    mainLayout->addLayout(layoutButtons);

    mainLayout->addWidget(new QLabel(tr("Keybindings:")));
    keyTree = new QTreeWidget();
    keyTree->setColumnCount(4);
    keyTree->setHeaderLabels({tr("Action"), tr("Key"), tr("Default"), tr("Reset")});
    keyTree->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    keyTree->header()->setSectionResizeMode(0, QHeaderView::Stretch);
    mainLayout->addWidget(keyTree);

    connect(layerCombo, &QComboBox::currentIndexChanged, this, [this]() { reload(); });
    connect(placementCombo, &QComboBox::currentIndexChanged, this, [this]() { reloadLayout(); });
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
        auto result = Actions::resetLayout(this->windowState.state, currentLayer(), currentPlacement());
        if (result.isError()) {
            showError(QString::fromStdString(*result.getError()));
            return;
        }
        reloadLayout();
    });

    reload();
}

uint8_t ActionsSettingsWidget::currentLayer() const {
    return static_cast<uint8_t>(layerCombo->currentData().toInt());
}

QString ActionsSettingsWidget::currentPlacement() const {
    return placementCombo->currentData().toString();
}

void ActionsSettingsWidget::showError(const QString &message) {
    QMessageBox::warning(this, tr("Actions"), message);
}

void ActionsSettingsWidget::reload() {
    reloadLayout();
    reloadKeybindings();
}

void ActionsSettingsWidget::reloadLayout() {
    reloading = true;
    layoutList->clear();
    auto all = Actions::list(windowState.state, QString());
    // レイアウト編集では when 条件によらず全件を見せるため全タグを渡す。
    auto placed = Actions::list(windowState.state, currentPlacement(),
                                {QStringLiteral("clip"), QStringLiteral("layer"),
                                 QStringLiteral("folder"), QStringLiteral("asset"),
                                 QStringLiteral("empty")});
    if (all.isError() || placed.isError()) {
        auto &failed = all.isError() ? all : placed;
        showError(QString::fromStdString(*failed.getError()));
        reloading = false;
        return;
    }
    QSet<QString> visibleIds;
    for (const ActionInfo &info : placed.unwrap()) {
        visibleIds.insert(info.id);
        auto *item = new QListWidgetItem(info.label, layoutList);
        item->setData(Qt::UserRole, info.id);
        item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
        item->setCheckState(Qt::Checked);
    }
    for (const ActionInfo &info : all.unwrap()) {
        if (!info.placements.contains(currentPlacement()) || visibleIds.contains(info.id)) {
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
    QStringList ids;
    for (int i = 0; i < layoutList->count(); ++i) {
        QListWidgetItem *item = layoutList->item(i);
        if (item->checkState() == Qt::Checked) {
            ids.append(item->data(Qt::UserRole).toString());
        }
    }
    auto result = Actions::setLayout(windowState.state, currentLayer(), currentPlacement(), ids);
    if (result.isError()) {
        showError(QString::fromStdString(*result.getError()));
        reloadLayout();
    }
}

void ActionsSettingsWidget::reloadKeybindings() {
    auto all = Actions::list(windowState.state, QString());
    if (all.isError()) {
        showError(QString::fromStdString(*all.getError()));
        return;
    }
    const auto actions = all.unwrap();
    keyTree->clear();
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
                                    : new QTreeWidgetItem(keyTree, {segment});
                item->setFlags(Qt::ItemIsEnabled);
                it = categoryItems.insert(path, item);
            }
            parent = it.value();
        }
        return parent;
    };
    for (const ActionInfo &info : actions) {
        QTreeWidgetItem *parent = categoryItem(info.category);
        auto *item = new QTreeWidgetItem(parent, {info.label, QString(), info.defaultKey});
        item->setFlags(Qt::ItemIsEnabled);
        item->setToolTip(0, info.id);

        auto *keyEdit = new QKeySequenceEdit(QKeySequence(info.key));
        const QString actionId = info.id;
        connect(keyEdit, &QKeySequenceEdit::editingFinished, this, [this, keyEdit, actionId]() {
            const QString key = keyEdit->keySequence().toString(QKeySequence::PortableText);
            auto result = Actions::setKeybinding(windowState.state, currentLayer(), actionId, key);
            if (result.isError()) {
                showError(QString::fromStdString(*result.getError()));
            }
            QTimer::singleShot(0, this, [this]() { reloadKeybindings(); });
        });
        keyTree->setItemWidget(item, 1, keyEdit);

        auto *resetButton = new QPushButton(tr("Reset"));
        connect(resetButton, &QPushButton::clicked, this, [this, actionId]() {
            auto result = Actions::resetKeybinding(windowState.state, currentLayer(), actionId);
            if (result.isError()) {
                showError(QString::fromStdString(*result.getError()));
            }
            QTimer::singleShot(0, this, [this]() { reloadKeybindings(); });
        });
        keyTree->setItemWidget(item, 3, resetButton);
    }
    keyTree->expandAll();
}

} // namespace esotereel::window::dialog
