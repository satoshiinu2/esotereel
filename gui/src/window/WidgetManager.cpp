#include "WidgetManager.h"

namespace esotereel::window {

WidgetManager::WidgetManager(ads::CDockManager *dockManager) : dockManager_(dockManager) {}

ads::CDockWidget *WidgetManager::createDock(QWidget *widget, const QString &panelId,
                                            const QString &label,
                                            ads::DockWidgetArea area,
                                            ads::CDockWidget *reference, bool visible,
                                            bool closable) {
    auto *dock = new ads::CDockWidget(dockManager_, label);
    // レイアウト保存・復元は表示名ではなく安定 ID 基準にします。
    dock->setObjectName(panelId);
    dock->setFeature(ads::CDockWidget::DockWidgetClosable, closable);
    dock->setWidget(widget);

    if (reference) {
        dockManager_->addDockWidget(area, dock, reference->dockAreaWidget());
    } else {
        dockManager_->addDockWidget(area, dock);
    }

    dock->toggleView(visible);
    docks_[panelId] = dock;
    return dock;
}

ads::CDockWidget *WidgetManager::getDock(const QString &panelId) const {
    return docks_.value(panelId, nullptr);
}

} // namespace esotereel::window
