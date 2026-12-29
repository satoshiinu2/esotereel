#include "ActionToolbarWidget.h"
#include "TimelineCanvasWidget.h"
#include "ffi/Actions.h"
#include "window/ActionHost.h"
#include "window/MainWindow.h"
#include "window/widget/TintedIcon.h"

#include <QDebug>
#include <QEvent>
#include <QIcon>
#include <QToolButton>

namespace esotereel::window {

ActionToolbarWidget::ActionToolbarWidget(QWidget *parent) : QWidget(parent) {
    layout = new QHBoxLayout(this);
    layout->setContentsMargins(4, 2, 4, 2);
    layout->setSpacing(2);
    layout->addStretch(1);
}

void ActionToolbarWidget::loadActions(WindowGState &windowState, const QString &container,
                                      TimelineCanvasWidget &canvasTarget) {
    for (auto *btn : currentButtons) {
        layout->removeWidget(btn);
        btn->deleteLater();
    }
    currentButtons.clear();
    currentIconPaths.clear();

    auto result = Actions::listSubtree(windowState.state, container);
    if (result.isError()) {
        qWarning() << "ActionToolbarWidget: failed to load actions for" << container << ":"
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
            QIcon icon = tintedIcon(action.icon, palette());
            if (!icon.isNull()) {
                btn->setIcon(icon);
                btn->setIconSize(QSize(18, 18));
                btn->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
            }
        }
        const QString actionId = action.id;
        QObject::connect(btn, &QToolButton::clicked, this,
                         [&windowState, &canvasTarget, actionId]() {
                             ActionInvocation invocation;
                             invocation.trigger = QStringLiteral("toolbar");
                             invocation.timelineId = canvasTarget.timelineId;
                             invocation.tick = canvasTarget.playhead;
                             invocation.clipIds.assign(canvasTarget.selectedClipIds.begin(),
                                                       canvasTarget.selectedClipIds.end());
                             ActionHost::execute(windowState, canvasTarget, actionId, invocation);
                         });
        layout->insertWidget(insertPos++, btn);
        currentButtons.push_back(btn);
        currentIconPaths.push_back(action.icon);
    }
}

void ActionToolbarWidget::refreshIcons() {
    for (size_t i = 0; i < currentButtons.size() && i < currentIconPaths.size(); ++i) {
        if (!currentIconPaths[i].isEmpty()) {
            currentButtons[i]->setIcon(tintedIcon(currentIconPaths[i], palette()));
        }
    }
}

void ActionToolbarWidget::changeEvent(QEvent *event) {
    QWidget::changeEvent(event);
    if (event->type() == QEvent::PaletteChange) {
        refreshIcons();
    }
}

} // namespace esotereel::window
