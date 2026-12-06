#include "ClipPropertiesPanel.h"
#include "ffi/Assets.h"
#include "ffi/Requests.h"
#include "ffi/project/ClipProperty.h"
#include "ffi/project/Project.h"
#include "ffi/project/Timeline.h"
#include "window/dialog/property/CollapsibleSection.h"
#include "window/dialog/property/FieldControlFactory.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDoubleSpinBox>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QMap>
#include <QScrollArea>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QVBoxLayout>
#include <functional>

namespace esotereel::window {
namespace {

// タブページをスクロール可能にする。パネルを狭くしても行がはみ出して
// 操作不能にならず、横スクロールで全コントロールに届く。
QWidget *wrapInScrollArea(QWidget *page) {
    auto *scrollArea = new QScrollArea();
    scrollArea->setWidgetResizable(true);
    scrollArea->setFrameShape(QFrame::NoFrame);
    scrollArea->setWidget(page);
    return scrollArea;
}

// 行ラベル。狭いときは折り返して、コントロール側の幅を確保する。
QLabel *rowLabel(const QString &text) {
    auto *label = new QLabel(text);
    label->setWordWrap(true);
    return label;
}

} // namespace

ClipPropertiesPanel::ClipPropertiesPanel(ClientState *state, esotereel::CommandQueue &commandQueue, QWidget *parent)
    : QWidget(parent), state(state), commandQueue(commandQueue) {
    // 狭くしてもラベル＋コントロールが成立する下限。これ以下には潰れない。
    setMinimumWidth(220);
    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);

    topTabs = new QTabWidget();
    layout->addWidget(topTabs);
}

void ClipPropertiesPanel::setClips(const TimelineId timelineId, const std::vector<ClipId> &clipIds) {
    this->timelineId = timelineId;
    this->clipIds = clipIds;
    rebuild();
}

// フィールド1件分の行: ラベル(左) + コントロール(右)。
// 画像の「位置 X / 位置 Y」のようにフィールドが分かれている場合は、
// 今はそれぞれ独立した行として並ぶ(ペアで1行にまとめるのは将来の改善点)。
QWidget *ClipPropertiesPanel::buildRow(const ClipPropertySchema &field) {
    auto *row = new QWidget();
    // 配列（vec3 等）は成分を1行に並べる幅が要るので、ラベルを上段に置いて
    // コントロールを行の全幅に広げる。それ以外はラベル左＋コントロール右。
    const bool fullWidth = field.kindType == esotereel_gui_helper::SettingsFieldType::Array;
    QBoxLayout *rowLayout = fullWidth ? static_cast<QBoxLayout *>(new QVBoxLayout(row))
                                      : static_cast<QBoxLayout *>(new QHBoxLayout(row));
    rowLayout->setContentsMargins(0, 0, 0, 0);
    if (fullWidth) {
        rowLayout->setSpacing(2);
    }

    rowLayout->addWidget(rowLabel(field.label));
    if (!fullWidth) {
        rowLayout->addStretch();
    }

    const QString key = field.key;

    widget::FieldBinding binding;
    const auto shaderIt = shaderFields.find(key);
    if (shaderIt != shaderFields.end()) {
        const quint32 stackIndex = shaderIt->second.stackIndex;
        const QString localKey = shaderIt->second.localKey;
        binding.getValue = [this, stackIndex, localKey, defaultValue = field.defaultValue]() -> FieldValue {
            if (clipIds.empty()) {
                return defaultValue;
            }
            auto projectResult = state->getProject();
            if (projectResult.isError()) {
                auto err = projectResult.getError();
                qWarning() << "ClipPropertiesPanel: getProject failed in shader getValue:"
                           << QString::fromStdString(*err);
                return defaultValue;
            }
            Project project = std::move(projectResult.unwrap());
            Timeline timeline = project.timelineOf(timelineId);
            auto [clip, layerId] = timeline.findClipById(clipIds[0]);

            auto result = getShaderStackValue(clip, stackIndex, localKey);
            if (result.isError()) {
                auto err = result.getError();
                qWarning() << "ClipPropertiesPanel: getShaderStackValue failed:" << QString::fromStdString(*err);
                return defaultValue;
            }
            auto opt = result.unwrap();
            if (opt.has_value()) {
                return opt.value();
            }
            return defaultValue;
        };
        binding.setValue = [this, key, stackIndex, localKey](const FieldValue &value) {
            auto projectResult = state->getProject();
            if (projectResult.isError()) {
                auto err = projectResult.getError();
                qWarning() << "ClipPropertiesPanel: getProject failed in shader setValue:"
                           << QString::fromStdString(*err);
                return;
            }
            Project project = std::move(projectResult.unwrap());
            Timeline timeline = project.timelineOf(timelineId);
            for (const auto &clipId : clipIds) {
                auto [clip, layerId] = timeline.findClipById(clipId);
                auto result = setShaderStackValue(state, clip, commandQueue, timelineId, clipId, stackIndex,
                                                  localKey, value);
                if (result.isError()) {
                    auto err = result.getError();
                    qWarning() << "ClipPropertiesPanel: setShaderStackValue failed:"
                               << QString::fromStdString(*err);
                }
            }
            commandQueue.sendAll();
            pendingUpdates.insert(key);
        };

        QWidget *control = widget::FieldControlFactory::createControl(field, binding);
        rowLayout->addWidget(control);
        fieldControls[key] = control;
        return row;
    }

    binding.getValue = [this, key, defaultValue = field.defaultValue]() -> FieldValue {
        if (clipIds.empty()) {
            return defaultValue;
        }
        auto projectResult = state->getProject();
        if (projectResult.isError()) {
            auto err = projectResult.getError();
            qWarning() << "ClipPropertiesPanel: getProject failed in getValue:" << QString::fromStdString(*err);
            return defaultValue;
        }
        Project project = std::move(projectResult.unwrap());
        Timeline timeline = project.timelineOf(timelineId);
        auto [clip, layerId] = timeline.findClipById(clipIds[0]);

        auto result = getValue(clip, key);
        if (result.isError()) {
            auto err = result.getError();
            qWarning() << "ClipPropertiesPanel: getValue failed:" << QString::fromStdString(*err);
            return defaultValue;
        }
        auto opt = result.unwrap();
            if (opt.has_value() && opt->isStatic()) {
                return opt->asStatic();
            }
            // TODO(Keyframes): opt->isKeyframes() の場合は現在のプレイヘッド位置の値を評価して返す
        return defaultValue;
    };
    binding.setValue = [this, key](const FieldValue &value) {
        for (const auto &clipId : clipIds) {
            setValue(commandQueue, timelineId, clipId, key, ClipPropertyValue::fromStatic(value));
        }
        commandQueue.sendAll();
        pendingUpdates.insert(key);
    };
    // AssetRef 型フィールドのピッカー用: 同期済みアセット一覧と、
    // ファイルからの新規登録（登録経路はドロップと同じ RegisterAssetReference）。
    binding.listAssets = [this]() -> QVector<esotereel::AssetEntry> {
        auto result = esotereel::Assets::list(state);
        if (result.isError()) {
            auto err = result.getError();
            qWarning() << "ClipPropertiesPanel: listAssets failed:" << QString::fromStdString(*err);
            return {};
        }
        return result.unwrap();
    };
    binding.registerAssetFile = [this](const QString &path) -> std::optional<std::array<uint8_t, 16>> {
        return esotereel::Requests(state).registerAssetReference(path);
    };

    QWidget *control = widget::FieldControlFactory::createControl(field, binding);
    rowLayout->addWidget(control);

    // コントロールを登録
    fieldControls[key] = control;

    return row;
}

void ClipPropertiesPanel::rebuild() {
    topTabs->clear();
    fieldControls.clear();
    pendingUpdates.clear();
    shaderFields.clear();

    if (clipIds.empty()) {
        return;
    }

    auto projectResult = state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "ClipPropertiesPanel: getProject failed in rebuild:" << QString::fromStdString(*err);
        return;
    }
    Project project = std::move(projectResult.unwrap());
    Timeline timeline = project.timelineOf(timelineId);

    std::vector<Clip> clips;
    for (const auto &clipId : clipIds) {
        auto [clip, layerId] = timeline.findClipById(clipId);
        clips.push_back(std::move(clip));
    }

    auto fieldsResult = getCommonFields(state, clips);
    if (!fieldsResult.isOk()) {
        auto err = fieldsResult.getError();
        assert(err.has_value());
        qWarning() << "Failed to get common clip fields:" << QString::fromStdString(*err);
        return;
    }
    QVector<ClipPropertySchema> fields = fieldsResult.unwrap();

    // シェーダスタックの固有プロパティも同じスキーマ経路へ合流させる
    // （カテゴリ "Shader > <シェーダ名>" でタブ/セクション化される）。
    if (!clips.empty()) {
        auto shaderResult = getShaderStackFields(state, clips[0]);
        if (!shaderResult.isOk()) {
            auto err = shaderResult.getError();
            assert(err.has_value());
            qWarning() << "Failed to get shader stack fields:" << QString::fromStdString(*err);
        } else {
            for (const auto &shaderField : shaderResult.unwrap()) {
                shaderFields[shaderField.schema.key] = shaderField;
                fields.append(shaderField.schema);
            }
        }
    }

    // Map型もFieldControlFactoryで簡易表示（読み取り専用）に対応済みのため、
    // フィルタリングせずすべてのフィールドを編集パネルに表示する。
    QVector<ClipPropertySchema> editableFields = fields;

    qDebug() << "[ClipPropertiesPanel] rebuild:"
             << "timelineId =" << timelineId << "clipIds count =" << clipIds.size();

    qDebug() << "[ClipPropertiesPanel] fields =" << editableFields.size();

    // Rust projects typed groups into leaf fields with an ordered category path.
    // Keep that order and support arbitrary nesting instead of a fixed tab depth.
    const auto categoryPath = [](const ClipPropertySchema &field) {
        return field.category.split(" > ", Qt::SkipEmptyParts);
    };
    std::function<void(QVBoxLayout *, const QVector<ClipPropertySchema> &, qsizetype)> appendFields;
    appendFields = [&](QVBoxLayout *layout, const QVector<ClipPropertySchema> &items, qsizetype depth) {
        QStringList groups;
        for (const auto &field : items) {
            const auto path = categoryPath(field);
            if (path.size() <= depth) {
                if (field.kindType == esotereel_gui_helper::SettingsFieldType::Map) {
                    // Map型はツリー表示：見出しをコラプシブルセクションにし、
                    // メンバーを編集行として配置する（Transform > position/rotation/scale など）。
                    auto *section = new widget::CollapsibleSection(field.label);
                    if (auto mapValue = field.defaultValue.asMap()) {
                        for (const auto &[memberKey, memberValue] : *mapValue) {
                            ClipPropertySchema memberField;
                            memberField.key = field.key + "/" + QString::fromStdString(memberKey);
                            memberField.label = QString::fromStdString(memberKey);
                            memberField.category = field.category;

                            if (std::holds_alternative<FieldValue::Array>(memberValue.variant())) {
                                memberField.kindType = esotereel_gui_helper::SettingsFieldType::Array;
                            } else if (std::holds_alternative<double>(memberValue.variant())) {
                                memberField.kindType = esotereel_gui_helper::SettingsFieldType::Float;
                            } else if (std::holds_alternative<int64_t>(memberValue.variant())) {
                                memberField.kindType = esotereel_gui_helper::SettingsFieldType::Int;
                            } else if (std::holds_alternative<bool>(memberValue.variant())) {
                                memberField.kindType = esotereel_gui_helper::SettingsFieldType::Bool;
                            } else if (std::holds_alternative<RgbaColor>(memberValue.variant())) {
                                memberField.kindType = esotereel_gui_helper::SettingsFieldType::Color;
                            } else {
                                memberField.kindType = esotereel_gui_helper::SettingsFieldType::String;
                            }
                            memberField.defaultValue = memberValue;

                            section->contentLayout()->addWidget(buildRow(memberField));
                        }
                    }
                    layout->addWidget(section);
                } else {
                    layout->addWidget(buildRow(field));
                }
                continue;
            }
            const QString name = path[depth];
            if (groups.contains(name))
                continue;
            groups.append(name);
            QVector<ClipPropertySchema> children;
            for (const auto &candidate : items) {
                if (categoryPath(candidate).value(depth) == name)
                    children.append(candidate);
            }
            auto *section = new widget::CollapsibleSection(name);
            appendFields(section->contentLayout(), children, depth + 1);
            layout->addWidget(section);
        }
    };
    QStringList roots;
    for (const auto &field : editableFields) {
        const QString root = categoryPath(field).value(0, "General");
        if (roots.contains(root))
            continue;
        roots.append(root);
        QVector<ClipPropertySchema> children;
        for (const auto &candidate : editableFields) {
            if (categoryPath(candidate).value(0, "General") == root)
                children.append(candidate);
        }
        auto *page = new QWidget();
        auto *layout = new QVBoxLayout(page);
        layout->setContentsMargins(6, 6, 6, 6);
        appendFields(layout, children, 1);
        layout->addStretch();
        topTabs->addTab(wrapInScrollArea(page), root);
    }
    topTabs->addTab(wrapInScrollArea(buildShaderStackPage()), tr("Effects"));
}

void ClipPropertiesPanel::refreshChangedFields() {
    if (clipIds.empty() || pendingUpdates.empty()) {
        return;
    }

    auto projectResult = state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "ClipPropertiesPanel: getProject failed in refreshChangedFields:" << QString::fromStdString(*err);
        return;
    }
    Project project = std::move(projectResult.unwrap());
    Timeline timeline = project.timelineOf(timelineId);
    auto [clip, layerId] = timeline.findClipById(clipIds[0]);

    for (const QString &key : pendingUpdates) {
        FieldValue value;
        const auto shaderIt = shaderFields.find(key);
        if (shaderIt != shaderFields.end()) {
            auto result = getShaderStackValue(clip, shaderIt->second.stackIndex, shaderIt->second.localKey);
            if (result.isError()) {
                auto err = result.getError();
                qWarning() << "ClipPropertiesPanel: getShaderStackValue failed in refreshChangedFields:"
                           << QString::fromStdString(*err);
                continue;
            }
            auto opt = result.unwrap();
            if (!opt.has_value()) {
                continue;
            }
            value = opt.value();
        } else {
            auto result = getValue(clip, key);
            if (result.isError()) {
                auto err = result.getError();
                qWarning() << "ClipPropertiesPanel: getValue failed in refreshChangedFields:" << QString::fromStdString(*err);
                continue;
            }
            auto opt = result.unwrap();
            if (!opt.has_value() || !opt->isStatic()) {
                continue;
            }
            value = opt->asStatic();
        }
        auto it = fieldControls.find(key);
        if (it == fieldControls.end()) {
            continue;
        }

        QWidget *control = it->second;
        const QSignalBlocker blocker(control);

        // コントロールのタイプに応じて値を設定
        if (auto *spinBox = qobject_cast<QSpinBox *>(control)) {
            auto intValue = value.asInt();
            if (intValue.has_value()) {
                spinBox->setValue(intValue.value());
            }
        } else if (auto *doubleSpinBox = qobject_cast<QDoubleSpinBox *>(control)) {
            auto floatValue = value.asFloat();
            if (floatValue.has_value()) {
                doubleSpinBox->setValue(floatValue.value());
            }
        } else if (auto *checkBox = qobject_cast<QCheckBox *>(control)) {
            auto boolValue = value.asBool();
            if (boolValue.has_value()) {
                checkBox->setChecked(boolValue.value());
            }
        } else if (auto *comboBox = qobject_cast<QComboBox *>(control)) {
            auto qstringValue = value.asQString();
            if (qstringValue.has_value()) {
                comboBox->setCurrentText(qstringValue.value());
            }
        } else if (auto *lineEdit = qobject_cast<QLineEdit *>(control)) {
            auto qstringValue = value.asQString();
            if (qstringValue.has_value()) {
                lineEdit->setText(qstringValue.value());
            }
        } else if (auto *assetEditor = qobject_cast<widget::AssetRefEditorWidget *>(control)) {
            assetEditor->refreshFromBinding();
        } else if (const auto values = value.asArray()) {
            const auto components = control->findChildren<QDoubleSpinBox *>(QString(), Qt::FindDirectChildrenOnly);
            for (qsizetype index = 0; index < components.size() && index < static_cast<qsizetype>(values->size());
                 ++index) {
                const QSignalBlocker componentBlocker(components[index]);
                const auto &component = (*values)[index];
                if (auto number = component.asFloat())
                    components[index]->setValue(*number);
                else if (auto number = component.asInt())
                    components[index]->setValue(static_cast<double>(*number));
            }
        }
    }

    pendingUpdates.clear();
}


QWidget *ClipPropertiesPanel::buildShaderStackPage() {
    auto *page = new QWidget();
    auto *layout = new QVBoxLayout(page);
    layout->setContentsMargins(6, 6, 6, 6);

    auto projectResult = state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "ClipPropertiesPanel: getProject failed in buildShaderStackPage:"
                   << QString::fromStdString(*err);
        layout->addWidget(new QLabel(tr("Shader stack unavailable")));
        return page;
    }
    Project project = std::move(projectResult.unwrap());
    Timeline timeline = project.timelineOf(timelineId);
    auto [clip, layerId] = timeline.findClipById(clipIds[0]);

    shaderStack.clear();
    if (auto stackResult = getShaderStack(clip); stackResult.isOk()) {
        shaderStack = stackResult.unwrap();
    } else {
        auto err = stackResult.getError();
        qWarning() << "ClipPropertiesPanel: getShaderStack failed:" << QString::fromStdString(*err);
    }

    computeShaders.clear();
    if (auto shadersResult = getAvailableComputeShaders(state); shadersResult.isOk()) {
        computeShaders = shadersResult.unwrap();
    } else {
        auto err = shadersResult.getError();
        qWarning() << "ClipPropertiesPanel: getAvailableComputeShaders failed:"
                   << QString::fromStdString(*err);
    }

    stackList = new QListWidget();
    layout->addWidget(stackList);

    auto *addRow = new QHBoxLayout();
    auto *shaderCombo = new QComboBox();
    // 狭いときはコンボ側が縮み、Add ボタンが押し出されないようにする。
    shaderCombo->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    shaderCombo->setMinimumContentsLength(6);
    for (const auto &info : computeShaders) {
        shaderCombo->addItem(info.name.isEmpty() ? info.shaderId() : info.name, info.shaderId());
    }
    addRow->addWidget(shaderCombo);
    auto *addButton = new QPushButton(tr("Add"));
    addButton->setEnabled(!computeShaders.isEmpty());
    addRow->addWidget(addButton);
    layout->addLayout(addRow);

    auto *editRow = new QHBoxLayout();
    auto *removeButton = new QPushButton(tr("Remove"));
    auto *upButton = new QPushButton(tr("Up"));
    auto *downButton = new QPushButton(tr("Down"));
    editRow->addWidget(removeButton);
    editRow->addWidget(upButton);
    editRow->addWidget(downButton);
    editRow->addStretch();
    layout->addLayout(editRow);

    entryProperties = new QWidget();
    new QVBoxLayout(entryProperties);
    layout->addWidget(entryProperties);
    layout->addStretch();

    connect(addButton, &QPushButton::clicked, this, [this, shaderCombo]() {
        const int index = shaderCombo->currentIndex();
        if (index < 0 || index >= computeShaders.size()) {
            return;
        }
        const auto &info = computeShaders[index];
        ShaderStackEntryData entry;
        entry.pluginId = info.pluginId;
        entry.localId = info.localId;
        for (const auto &property : info.properties) {
            entry.properties[property.key.toStdString()] = property.defaultValue;
        }
        shaderStack.append(entry);
        submitShaderStack();
        refreshStackList(shaderStack.size() - 1);
    });
    connect(removeButton, &QPushButton::clicked, this, [this]() {
        const int row = stackList->currentRow();
        if (row < 0 || row >= shaderStack.size()) {
            return;
        }
        shaderStack.removeAt(row);
        submitShaderStack();
        refreshStackList(std::min(row, static_cast<int>(shaderStack.size()) - 1));
    });
    connect(upButton, &QPushButton::clicked, this, [this]() {
        const int row = stackList->currentRow();
        if (row <= 0 || row >= shaderStack.size()) {
            return;
        }
        shaderStack.swapItemsAt(row, row - 1);
        submitShaderStack();
        refreshStackList(row - 1);
    });
    connect(downButton, &QPushButton::clicked, this, [this]() {
        const int row = stackList->currentRow();
        if (row < 0 || row + 1 >= shaderStack.size()) {
            return;
        }
        shaderStack.swapItemsAt(row, row + 1);
        submitShaderStack();
        refreshStackList(row + 1);
    });
    connect(stackList, &QListWidget::currentRowChanged, this, [this](int) { rebuildEntryProperties(); });

    refreshStackList(shaderStack.isEmpty() ? -1 : 0);
    return page;
}

void ClipPropertiesPanel::refreshStackList(int selectIndex) {
    if (!stackList) {
        return;
    }
    const QSignalBlocker blocker(stackList);
    stackList->clear();
    for (const auto &entry : shaderStack) {
        QString label = entry.shaderId();
        for (const auto &info : computeShaders) {
            if (info.pluginId == entry.pluginId && info.localId == entry.localId) {
                label = info.name.isEmpty() ? label : info.name;
                break;
            }
        }
        stackList->addItem(label);
    }
    if (selectIndex >= 0 && selectIndex < stackList->count()) {
        stackList->setCurrentRow(selectIndex);
    }
    rebuildEntryProperties();
}

void ClipPropertiesPanel::rebuildEntryProperties() {
    if (!entryProperties) {
        return;
    }
    auto *layout = qobject_cast<QVBoxLayout *>(entryProperties->layout());
    if (!layout) {
        return;
    }
    QLayoutItem *item;
    while ((item = layout->takeAt(0)) != nullptr) {
        if (item->widget()) {
            item->widget()->deleteLater();
        }
        delete item;
    }

    const int row = stackList ? stackList->currentRow() : -1;
    if (row < 0 || row >= shaderStack.size()) {
        return;
    }
    const auto &entry = shaderStack[row];
    const ComputeShaderInfoData *info = nullptr;
    for (const auto &candidate : computeShaders) {
        if (candidate.pluginId == entry.pluginId && candidate.localId == entry.localId) {
            info = &candidate;
            break;
        }
    }
    if (!info) {
        layout->addWidget(new QLabel(tr("Shader not loaded: %1").arg(entry.shaderId())));
        return;
    }
    for (const auto &property : info->properties) {
        auto *rowWidget = new QWidget();
        // buildRow と同じく、配列はラベル上段＋コントロール全幅。
        const bool fullWidth = property.kindType == esotereel_gui_helper::SettingsFieldType::Array;
        QBoxLayout *rowLayout = fullWidth ? static_cast<QBoxLayout *>(new QVBoxLayout(rowWidget))
                                          : static_cast<QBoxLayout *>(new QHBoxLayout(rowWidget));
        rowLayout->setContentsMargins(0, 0, 0, 0);
        if (fullWidth) {
            rowLayout->setSpacing(2);
        }
        rowLayout->addWidget(rowLabel(property.label));
        if (!fullWidth) {
            rowLayout->addStretch();
        }

        const QString key = property.key;
        widget::FieldBinding binding;
        binding.getValue = [this, row, key, defaultValue = property.defaultValue]() -> FieldValue {
            if (row < 0 || row >= shaderStack.size()) {
                return defaultValue;
            }
            const auto it = shaderStack[row].properties.find(key.toStdString());
            return it != shaderStack[row].properties.end() ? it->second : defaultValue;
        };
        binding.setValue = [this, row, key](const FieldValue &value) {
            if (row < 0 || row >= shaderStack.size()) {
                return;
            }
            shaderStack[row].properties[key.toStdString()] = value;
            submitShaderStack();
        };
        rowLayout->addWidget(widget::FieldControlFactory::createControl(property, binding));
        layout->addWidget(rowWidget);
    }
}

void ClipPropertiesPanel::submitShaderStack() {
    for (const auto &clipId : clipIds) {
        auto result = setShaderStack(commandQueue, timelineId, clipId, shaderStack);
        if (result.isError()) {
            auto err = result.getError();
            qWarning() << "ClipPropertiesPanel: setShaderStack failed:"
                       << QString::fromStdString(err.value_or("unknown error"));
        }
    }
    commandQueue.sendAll();
}

} // namespace esotereel::window
