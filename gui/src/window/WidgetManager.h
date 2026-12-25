#pragma once
#include <DockManager.h>
#include <QMap>
#include <QString>

namespace esotereel::window {

/// パネルレジストリの定義から dock を作る側です。識別は表示名では
/// なく安定 ID で行い、レイアウト保存（ADS の objectName）も ID
/// 基準にします。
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
