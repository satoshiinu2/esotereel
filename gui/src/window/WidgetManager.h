#pragma once
#include <DockManager.h>
#include <QMap>
#include <QString>

namespace esotereel::window {

/// パネルレジストリ定義から dock を作る側
/// 識別・レイアウト保存（ADS の objectName）は表示名でなく安定 ID 基準
class WidgetManager {
  public:
    explicit WidgetManager(ads::CDockManager *dockManager);

    ads::CDockWidget *createDock(QWidget *widget, const QString &panelId,
                                 const QString &label, ads::DockWidgetArea area,
                                 ads::CDockWidget *reference = nullptr,
                                 bool visible = true, bool closable = true);

    // 安定 ID で dock を取得
    ads::CDockWidget *getDock(const QString &panelId) const;

    const QMap<QString, ads::CDockWidget *> &docks() const {
        return docks_;
    }

  private:
    ads::CDockManager *dockManager_;
    QMap<QString, ads::CDockWidget *> docks_;
};

} // namespace esotereel::window
