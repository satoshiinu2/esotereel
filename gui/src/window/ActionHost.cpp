#include "ActionHost.h"
#include "MainWindow.h"
#include "widget/timeline/TimelineCanvasWidget.h"

#include <QDebug>
#include <QFileDialog>
#include <QInputDialog>
#include <QLineEdit>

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

void ActionHost::applyTimelineEffect(WindowGState &windowState, TimelineCanvasWidget &canvas,
                                     const HostEffect &effect) {
        switch (effect.kind) {
        case HostEffect::Kind::ZoomBy:
            canvas.zoomBy(static_cast<float_t>(effect.value));
            break;
        case HostEffect::Kind::TogglePlayback:
            canvas.togglePlaybackPublic();
            break;
        case HostEffect::Kind::AddClipFromFile: {
            // 判別の正はサーバー側 accepts 式なので、フィルタは目安に
            // 留め、全ファイルも選べるようにします。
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
            qWarning() << "ActionHost: asset panel navigation from timeline:" << effect.id;
            break;
        }
}

bool ActionHost::execute(WindowGState &windowState, QWidget *parent, const QString &actionId,
                         ActionInvocation invocation, const EffectHandler &onEffect) {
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
    // 名前入力が要るアクションはキー経由でも同じ扱いにします。
    // 割り当て先が分からない段階では入力できないため、まず割り当てを
    // 引いてから実行する経路に寄せます。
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
