#include "ActionsSettingsWidget.h"
#include "SettingsDialog.h"
#include "ffi/SettingsFiles.h"
#include "window/MainWindow.h"
#include "window/dialog/property/FieldControlFactory.h"

#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QMessageBox>
#include <QPushButton>
#include <QVBoxLayout>

namespace esotereel::window::dialog {

namespace {
constexpr int kLayerUser = 0;
constexpr int kLayerProject = 1;

QString scopeText(CSettingScope scope) {
    switch (scope) {
    case CSettingScope::UserOnly:
        return QStringLiteral("user only");
    case CSettingScope::ProjectOnly:
        return QStringLiteral("project only");
    case CSettingScope::Overridable:
        return QStringLiteral("overridable");
    }
    return QStringLiteral("overridable");
}

QString valueText(const FieldValue &value) {
    if (const auto b = value.asBool()) {
        return *b ? QStringLiteral("true") : QStringLiteral("false");
    }
    if (const auto i = value.asInt()) {
        return QString::number(*i);
    }
    if (const auto f = value.asFloat()) {
        return QString::number(*f);
    }
    if (const auto s = value.asQString()) {
        return *s;
    }
    if (const auto m = value.asMap()) {
        QStringList parts;
        for (const auto &[key, item] : *m) {
            parts.push_back(QString::fromStdString(key) + QStringLiteral(": ") + valueText(item));
        }
        return parts.join(QStringLiteral(", "));
    }
    return QStringLiteral("?");
}

QString valueText(const std::optional<FieldValue> &value) {
    if (!value.has_value()) {
        return QString();
    }
    return valueText(*value);
}
} // namespace

SettingsDialog::SettingsDialog(WindowGState &windowState, QWidget *parent)
    : QDialog(parent), windowState(windowState) {
    setWindowTitle(tr("Settings"));
    resize(900, 480);

    auto *mainLayout = new QVBoxLayout(this);
    mainLayout->addWidget(new QLabel(
        tr("Layered settings (defaults < user < project). Out-of-scope keys are "
           "disabled in that tab. Resetting a value clears the key in that layer.")));

    auto *searchLayout = new QHBoxLayout();
    searchLayout->addWidget(new QLabel(tr("Search:")));
    searchEdit = new QLineEdit();
    searchEdit->setPlaceholderText(tr("Search settings..."));
    connect(searchEdit, &QLineEdit::textChanged, this, &SettingsDialog::applySearchFilter);
    searchLayout->addWidget(searchEdit);
    mainLayout->addLayout(searchLayout);

    tabs = new QTabWidget();
    userTable = new QTableWidget();
    projectTable = new QTableWidget();
    tabs->addTab(userTable, tr("User"));
    tabs->addTab(projectTable, tr("Project"));
    tabs->addTab(new ActionsSettingsWidget(windowState, this), tr("Actions"));
    mainLayout->addWidget(tabs);

    auto *closeButton = new QPushButton(tr("Close"));
    connect(closeButton, &QPushButton::clicked, this, &QDialog::accept);
    mainLayout->addWidget(closeButton);

    connect(tabs, &QTabWidget::currentChanged, this, [this](int index) {
        if (index == 0 || index == 1) {
            loadLayer(index == 0 ? kLayerUser : kLayerProject);
        }
    });
    loadLayer(kLayerUser);
}

void SettingsDialog::loadLayer(int layer) {
    QTableWidget *table = layer == kLayerUser ? userTable : projectTable;
    table->clear();
    table->setColumnCount(6);
    table->setHorizontalHeaderLabels({tr("Setting"), tr("Category"), tr("Value"), tr("Effective"),
                                      tr("Default"), tr("Scope / Reset")});
    table->horizontalHeader()->setSectionResizeMode(QHeaderView::ResizeToContents);
    table->horizontalHeader()->setSectionResizeMode(0, QHeaderView::Stretch);
    entries.clear();
    resetButtons.clear();

    auto result = SettingsFiles::list(windowState.state, static_cast<uint8_t>(layer));
    if (result.isError()) {
        table->setRowCount(1);
        auto *item = new QTableWidgetItem(
            tr("Unavailable: %1").arg(QString::fromStdString(*result.getError())));
        table->setItem(0, 0, item);
        table->setSpan(0, 0, 1, 6);
        return;
    }

    entries = result.unwrap();
    table->setRowCount(entries.size());
    for (int row = 0; row < entries.size(); ++row) {
        const auto &entry = entries[row];
        auto *keyItem = new QTableWidgetItem(entry.label.isEmpty() ? entry.key : entry.label);
        keyItem->setFlags(Qt::ItemIsEnabled);
        keyItem->setToolTip(entry.key);
        if (!entry.isSet) {
            keyItem->setToolTip(entry.key + tr("\nNot set in this layer"));
        }
        table->setItem(row, 0, keyItem);

        auto *categoryItem = new QTableWidgetItem(entry.category);
        categoryItem->setFlags(Qt::ItemIsEnabled);
        table->setItem(row, 1, categoryItem);

        // 値の編集コントロールはクリッププロパティと共通の Factory で作る。
        // 表示する値は、この層の値 → 実効値 → 既定値の順で最初にあるもの。
        SettingsField field;
        field.key = entry.key;
        field.label = entry.label.isEmpty() ? entry.key : entry.label;
        field.category = entry.category;
        field.kindType = entry.kindType;
        field.minInt = entry.minInt;
        field.maxInt = entry.maxInt;
        field.minFloat = entry.minFloat;
        field.maxFloat = entry.maxFloat;
        if (entry.defaultValue.has_value()) {
            field.defaultValue = *entry.defaultValue;
        }
        widget::FieldBinding binding;
        binding.getValue = [this, row]() {
            const SettingEntry &current = entries[row];
            if (current.layerValue.has_value()) {
                return *current.layerValue;
            }
            if (current.effectiveValue.has_value()) {
                return *current.effectiveValue;
            }
            if (current.defaultValue.has_value()) {
                return *current.defaultValue;
            }
            return FieldValue::fromInt(0);
        };
        binding.setValue = [this, layer, key = entry.key](const FieldValue &value) {
            commitFieldValue(layer, key, value);
        };
        QWidget *control = widget::FieldControlFactory::createControl(field, binding);
        control->setEnabled(entry.editableHere);
        table->setCellWidget(row, 2, control);

        auto *effectiveItem = new QTableWidgetItem(valueText(entry.effectiveValue));
        effectiveItem->setFlags(Qt::ItemIsEnabled);
        table->setItem(row, 3, effectiveItem);
        auto *defaultItem = new QTableWidgetItem(valueText(entry.defaultValue));
        defaultItem->setFlags(Qt::ItemIsEnabled);
        table->setItem(row, 4, defaultItem);

        auto *resetButton = new QPushButton(tr("Reset"));
        resetButton->setEnabled(entry.editableHere && entry.isSet);
        resetButton->setToolTip(scopeText(entry.scope));
        connect(resetButton, &QPushButton::clicked, this,
                [this, layer, key = entry.key]() { resetKey(layer, key); });
        table->setCellWidget(row, 5, resetButton);
        resetButtons.push_back(resetButton);
    }
    applySearchFilter();
}

void SettingsDialog::applySearchFilter() {
    const QString text = searchEdit ? searchEdit->text() : QString();
    QTableWidget *table = tabs->currentWidget() == projectTable ? projectTable : userTable;
    if (tabs->currentWidget() != userTable && tabs->currentWidget() != projectTable) {
        return;
    }
    for (int row = 0; row < entries.size(); ++row) {
        const auto &entry = entries[row];
        bool visible = text.isEmpty() || entry.key.contains(text, Qt::CaseInsensitive) ||
                       entry.label.contains(text, Qt::CaseInsensitive) ||
                       entry.category.contains(text, Qt::CaseInsensitive);
        table->setRowHidden(row, !visible);
    }
}

void SettingsDialog::commitFieldValue(int layer, const QString &key, const FieldValue &value) {
    auto result =
        SettingsFiles::setValue(windowState.state, static_cast<uint8_t>(layer), key, value);
    if (result.isError()) {
        QMessageBox::warning(this, tr("Settings"),
                             QString::fromStdString(*result.getError()));
        loadLayer(layer);
        return;
    }
    refreshRowTexts(layer);
}

void SettingsDialog::refreshRowTexts(int layer) {
    auto result = SettingsFiles::list(windowState.state, static_cast<uint8_t>(layer));
    if (result.isError()) {
        return;
    }
    const auto fresh = result.unwrap();
    if (fresh.size() != entries.size()) {
        return;
    }
    entries = fresh;
    QTableWidget *table = layer == kLayerUser ? userTable : projectTable;
    for (int row = 0; row < entries.size(); ++row) {
        const auto &entry = entries[row];
        if (auto *keyItem = table->item(row, 0)) {
            keyItem->setToolTip(entry.isSet ? entry.key
                                            : entry.key + tr("\nNot set in this layer"));
        }
        if (auto *effectiveItem = table->item(row, 3)) {
            effectiveItem->setText(valueText(entry.effectiveValue));
        }
        if (row < resetButtons.size()) {
            resetButtons[row]->setEnabled(entry.editableHere && entry.isSet);
        }
    }
}

void SettingsDialog::resetKey(int layer, const QString &key) {
    auto result = SettingsFiles::reset(windowState.state, static_cast<uint8_t>(layer), key);
    if (result.isError()) {
        QMessageBox::warning(this, tr("Settings"),
                             QString::fromStdString(*result.getError()));
    }
    loadLayer(layer);
}

} // namespace esotereel::window::dialog
