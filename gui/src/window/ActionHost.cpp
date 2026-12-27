#include "ActionHost.h"
#include "MainWindow.h"
#include "ffi/Assets.h"
#include "widget/timeline/TimelineCanvasWidget.h"

#include <QCheckBox>
#include <QComboBox>
#include <QDebug>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFileDialog>
#include <QFormLayout>
#include <QInputDialog>
#include <QLineEdit>
#include <QMessageBox>

namespace esotereel::window {

bool ActionHost::promptNameIfNeeded(QWidget *parent, const QString &actionId,
                                    ActionInvocation &invocation) {
    if (invocation.name.has_value()) {
        return true;
    }
    QString defaultName;
    if (actionId == QStringLiteral("std:add_layer")) {
        defaultName = QStringLiteral("Layer");
    } else if (actionId == QStringLiteral("std:add_folder")) {
        defaultName = QStringLiteral("Folder");
    } else {
        return true;
    }
    bool ok = false;
    const QString name = QInputDialog::getText(parent, QStringLiteral("Add"), QStringLiteral("Name:"),
                                               QLineEdit::Normal, defaultName, &ok);
    if (!ok || name.trimmed().isEmpty()) {
        return false;
    }
    invocation.name = name;
    return true;
}

bool ActionHost::promptSaveTemplate(WindowGState &windowState, QWidget *parent,
                                    ActionInvocation &invocation) {
    QDialog dialog(parent);
    dialog.setWindowTitle(QStringLiteral("Save Selected Clips as Template"));
    auto *layout = new QFormLayout(&dialog);
    auto *nameEdit = new QLineEdit(&dialog);
    layout->addRow(QStringLiteral("Name:"), nameEdit);
    auto *folderCombo = new QComboBox(&dialog);
    folderCombo->addItem(QStringLiteral("(assets root)"), QString());
    auto foldersResult = Assets::folders(windowState.state);
    if (!foldersResult.isError()) {
        for (const QString &folder : foldersResult.unwrap()) {
            folderCombo->addItem(folder, folder);
        }
    }
    const int importedIndex = folderCombo->findData(QStringLiteral("imported"));
    if (importedIndex >= 0) {
        folderCombo->setCurrentIndex(importedIndex);
    }
    layout->addRow(QStringLiteral("Folder:"), folderCombo);
    auto *includeCheck =
        new QCheckBox(QStringLiteral("Include asset files in the template"), &dialog);
    layout->addRow(QString(), includeCheck);
    auto *buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel, &dialog);
    QObject::connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    QObject::connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
    layout->addRow(buttons);
    if (dialog.exec() != QDialog::Accepted) {
        return false;
    }
    const QString name = nameEdit->text().trimmed();
    if (name.isEmpty() || name.contains(QLatin1Char('/')) || name.contains(QLatin1Char('\\'))) {
        QMessageBox::warning(parent, QStringLiteral("Save Template"),
                             QStringLiteral("Template name must not be empty or contain path "
                                            "separators."));
        return false;
    }
    invocation.name = name;
    invocation.assetFolder = folderCombo->currentData().toString();
    invocation.includeAssets = includeCheck->isChecked();
    return true;
}

void ActionHost::applyTimelineEffect(WindowGState &windowState, TimelineCanvasWidget &canvas,
                                     const HostEffect &effect) {
        switch (effect.kind) {
        case HostEffect::Kind::Invalid:
            qWarning() << "ActionHost: invalid host effect ignored";
            break;
        case HostEffect::Kind::ZoomBy:
            canvas.zoomBy(static_cast<float_t>(effect.value));
            break;
        case HostEffect::Kind::TogglePlayback:
            canvas.togglePlaybackPublic();
            break;
        case HostEffect::Kind::AddClipFromFile: {
            // 判別の正はサーバー側 accepts 式、フィルタは目安
            // 全ファイルも選択可
            const QString path = QFileDialog::getOpenFileName(
                &canvas, QStringLiteral("Add Clip from File"), QString(),
                QStringLiteral(
                    "Media files (*.mp4 *.mov *.mkv *.webm *.avi *.m4v *.mpg *.mpeg *.wmv "
                    "*.flv *.ts *.m2ts *.png *.jpg *.jpeg *.gif *.webp *.bmp *.tif *.tiff "
                    "*.avif *.mp3 *.wav *.flac *.ogg *.m4a *.aac *.opus);;All files (*)"));
            if (!path.isEmpty()) {
                auto addResult = canvas.addClipFromFile(
                    effect.timelineId, effect.position, effect.layerId, path.toStdString());
                if (addResult.isError()) {
                    qWarning() << "ActionHost: add clip from file failed:"
                               << QString::fromStdString(*addResult.getError());
                }
            }
            break;
        }
        case HostEffect::Kind::OpenPanel:
            if (windowState.openPanel) {
                windowState.openPanel(effect.id);
            } else {
                qWarning() << "ActionHost: no panel host for" << effect.id;
            }
            break;
        case HostEffect::Kind::AssetPanelNav:
            // アセットパネル側の効果。タイムライン経由では適用先が無い。
            qWarning() << "ActionHost: asset panel navigation from timeline";
            break;
        case HostEffect::Kind::Panel:
            if (windowState.panelRequest) {
                windowState.panelRequest(effect.id, effect.operation);
            } else {
                qWarning() << "ActionHost: no panel request handler for" << effect.id;
            }
            break;
        case HostEffect::Kind::HostCommand:
            if (windowState.hostCommand) {
                windowState.hostCommand(effect.command);
            } else {
                qWarning() << "ActionHost: no host command handler";
            }
            break;
        }
}

bool ActionHost::execute(WindowGState &windowState, QWidget *parent, const QString &actionId,
                         ActionInvocation invocation, const EffectHandler &onEffect) {
    if (actionId == QStringLiteral("std:save_clip_template") &&
        !invocation.name.has_value()) {
        if (invocation.clipIds.empty()) {
            QMessageBox::information(parent, QStringLiteral("Save Template"),
                                     QStringLiteral("Select clips to save as a template first."));
            return false;
        }
        if (!promptSaveTemplate(windowState, parent, invocation)) {
            return false;
        }
    }
    if (!promptNameIfNeeded(parent, actionId, invocation)) {
        return false;
    }
    auto result = Actions::execute(windowState.state, actionId, invocation);
    if (result.isError()) {
        qWarning() << "ActionHost: action" << actionId << "failed:"
                   << QString::fromStdString(*result.getError());
        return false;
    }
    for (const HostEffect &effect : result.unwrap()) {
        if (onEffect) {
            onEffect(effect);
        }
    }
    return true;
}

bool ActionHost::execute(WindowGState &windowState, TimelineCanvasWidget &canvas,
                         const QString &actionId, ActionInvocation invocation) {
    const bool executed = execute(
        windowState, &canvas, actionId, invocation,
        [&windowState, &canvas](const HostEffect &effect) {
            applyTimelineEffect(windowState, canvas, effect);
        });
    canvas.markRowsDirty();
    canvas.update();
    return executed;
}

bool ActionHost::executeKey(WindowGState &windowState, TimelineCanvasWidget &canvas,
                            const QString &key, ActionInvocation invocation) {
    invocation.trigger = QStringLiteral("keybinding");
    // 名前入力が要るアクションはキー経由でも同じ
    // 割り当て先が分かる前に実行できないため、割り当てを引いてから実行
    auto listed = Actions::list(windowState.state, QString());
    if (listed.isOk()) {
        for (const ActionInfo &info : listed.unwrap()) {
            if (info.key == key) {
                return execute(windowState, canvas, info.id, invocation);
            }
        }
        return false;
    }
    auto result = Actions::executeKey(windowState.state, key, invocation);
    if (result.isError()) {
        qWarning() << "ActionHost: key" << key << "failed:"
                   << QString::fromStdString(*result.getError());
        return false;
    }
    auto effects = result.unwrap();
    if (!effects.has_value()) {
        return false;
    }
    for (const HostEffect &effect : *effects) {
        applyTimelineEffect(windowState, canvas, effect);
    }
    canvas.markRowsDirty();
    canvas.update();
    return true;
}

} // namespace esotereel::window
