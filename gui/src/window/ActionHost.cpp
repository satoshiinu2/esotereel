#include "ActionHost.h"
#include "MainWindow.h"
#include "widget/timeline/TimelineCanvasWidget.h"

#include <QDebug>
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

void ActionHost::applyEffects(WindowGState &windowState, TimelineCanvasWidget &canvas,
                              const QVector<HostEffect> &effects) {
    for (const HostEffect &effect : effects) {
        switch (effect.kind) {
        case HostEffect::Kind::ZoomBy:
            canvas.zoomBy(static_cast<float_t>(effect.value));
            break;
        case HostEffect::Kind::TogglePlayback:
            canvas.togglePlaybackPublic();
            break;
        case HostEffect::Kind::OpenPanel:
            if (windowState.openPanel) {
                windowState.openPanel(effect.id);
            } else {
                qWarning() << "ActionHost: no panel host for" << effect.id;
            }
            break;
        }
    }
    canvas.markRowsDirty();
    canvas.update();
}

bool ActionHost::execute(WindowGState &windowState, TimelineCanvasWidget &canvas,
                         const QString &actionId, ActionInvocation invocation) {
    if (!promptNameIfNeeded(&canvas, actionId, invocation)) {
        return false;
    }
    auto result = Actions::execute(windowState.state, actionId, invocation);
    if (result.isError()) {
        qWarning() << "ActionHost: action" << actionId << "failed:"
                   << QString::fromStdString(*result.getError());
        return false;
    }
    applyEffects(windowState, canvas, result.unwrap());
    return true;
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
    applyEffects(windowState, canvas, *effects);
    return true;
}

} // namespace esotereel::window
