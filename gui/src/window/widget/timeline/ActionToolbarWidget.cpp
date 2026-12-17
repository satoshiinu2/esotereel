#include "ActionToolbarWidget.h"
#include "TimelineCanvasWidget.h"
#include "ffi/Actions.h"
#include "window/ActionHost.h"
#include "window/MainWindow.h"

#include <QDebug>
#include <QIcon>
#include <QToolButton>

namespace esotereel::window {

ActionToolbarWidget::ActionToolbarWidget(QWidget *parent) : QWidget(parent) {
    layout = new QHBoxLayout(this);
    layout->setContentsMargins(4, 2, 4, 2);
    layout->setSpacing(2);
    layout->addStretch(1);
}

void ActionToolbarWidget::loadActions(WindowGState &windowState, const QString &placement,
                                      TimelineCanvasWidget &canvasTarget) {
    for (auto *btn : currentButtons) {
        layout->removeWidget(btn);
        btn->deleteLater();
    }
    currentButtons.clear();

    auto result = Actions::list(windowState.state, placement);
    if (result.isError()) {
        qWarning() << "ActionToolbarWidget: failed to load actions for" << placement << ":"
                   << QString::fromStdString(*result.getError());
        return;
    }
    const auto actions = result.unwrap();

    int insertPos = 0;
    for (const ActionInfo &action : actions) {
        auto *btn = new QToolButton(this);
        btn->setText(action.label);
        QString tooltip = action.tooltip.isEmpty() ? action.label : action.tooltip;
        if (!action.key.isEmpty()) {
            tooltip += QStringLiteral(" (%1)").arg(action.key);
        }
        btn->setToolTip(tooltip);
        if (!action.icon.isEmpty()) {
            QIcon icon(action.icon);
            if (!icon.isNull()) {
                btn->setIcon(icon);
                btn->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
            }
        }
        const QString actionId = action.id;
        QObject::connect(btn, &QToolButton::clicked, this,
                         [&windowState, &canvasTarget, actionId]() {
                             ActionInvocation invocation;
                             invocation.timelineId = canvasTarget.timelineId;
                             invocation.tick = canvasTarget.playhead;
                             invocation.clipIds.assign(canvasTarget.selectedClipIds.begin(),
                                                       canvasTarget.selectedClipIds.end());
                             ActionHost::execute(windowState, canvasTarget, actionId, invocation);
                         });
        layout->insertWidget(insertPos++, btn);
        currentButtons.push_back(btn);
    }
}

} // namespace esotereel::window
