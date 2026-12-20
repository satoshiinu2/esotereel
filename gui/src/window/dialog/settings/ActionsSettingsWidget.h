#pragma once

#include <QWidget>

class QComboBox;
class QListWidget;
class QTableWidget;

namespace esotereel::window {
struct WindowGState;
}

namespace esotereel::window::dialog {

// アクションの表示・並び替えとキー割り当てを編集するタブです。
// 層（User / Project）ごとに保存し、Project が User を上書きします。
class ActionsSettingsWidget : public QWidget {
    Q_OBJECT

  public:
    explicit ActionsSettingsWidget(WindowGState &windowState, QWidget *parent = nullptr);

  private:
    void reload();
    void reloadLayout();
    void reloadKeybindings();
    void saveLayout();
    uint8_t currentLayer() const;
    QString currentPlacement() const;
    void showError(const QString &message);

    WindowGState &windowState;
    QComboBox *layerCombo;
    QComboBox *placementCombo;
    QListWidget *layoutList;
    QTableWidget *keyTable;
    bool reloading = false;
};

} // namespace esotereel::window::dialog
