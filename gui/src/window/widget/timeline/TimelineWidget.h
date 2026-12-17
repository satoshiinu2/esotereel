#pragma once

#include <QVBoxLayout>
#include <QWidget>

#include "TimelineCanvasWidget.h"
#include "ActionToolbarWidget.h"

namespace esotereel::window {
struct WindowGState;

class TimelineWidget : public QWidget {
    Q_OBJECT

  public:
    TimelineCanvasWidget *canvas;
    ActionToolbarWidget *toolbar;

    explicit TimelineWidget(WindowGState &windowState, size_t timelineIdx) {
        auto *vbox = new QVBoxLayout(this);
        vbox->setContentsMargins(0, 0, 0, 0);
        vbox->setSpacing(0);

        toolbar = new ActionToolbarWidget(this);
        canvas = new TimelineCanvasWidget(windowState, timelineIdx, this);

        vbox->addWidget(toolbar);
        vbox->addWidget(canvas, 1);

        toolbar->loadActions(windowState, "timeline_toolbar", *canvas);
    }
};
} // namespace esotereel::window