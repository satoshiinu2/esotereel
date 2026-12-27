#pragma once

#include <QDialog>
#include <QListWidget>
#include <QPushButton>
#include <QTimer>

namespace esotereel::window {
struct WindowGState;
}

namespace esotereel::window::dialog {

// オートセーブ世代から復元するダイアログ
// 異常終了検知時とメニューからの任意表示、両方で使用
class RecoveryDialog : public QDialog {
    Q_OBJECT

  public:
    explicit RecoveryDialog(WindowGState &windowState, QWidget *parent = nullptr);
    ~RecoveryDialog() override = default;

  private slots:
    void pollGenerations();
    void onRestoreClicked();
    void onNewProjectClicked();

  private:
    WindowGState &windowState;
    QListWidget *generationList;
    QPushButton *restoreButton;
    QTimer *pollTimer;
    int pollAttempts = 0;
};

} // namespace esotereel::window::dialog
