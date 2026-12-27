#pragma once

#include "ffi/SettingsFiles.h"
#include <QDialog>
#include <QLineEdit>
#include <QTabWidget>
#include <QTableWidget>
#include <QVector>

class QPushButton;

namespace esotereel::window {
struct WindowGState;
}

namespace esotereel::window::dialog {

// 組み込みキーとプラグイン設定キーの統一ダイアログ
// User / Project の2タブで層ごとに編集、コントロールは
// FieldControlFactory 生成。スコープ外キーは無効表示、リセット可
class SettingsDialog : public QDialog {
    Q_OBJECT

  public:
    explicit SettingsDialog(WindowGState &windowState, QWidget *parent = nullptr);
    ~SettingsDialog() override = default;

  private:
    void loadLayer(int layer);
    void commitFieldValue(int layer, const QString &key, const FieldValue &value);
    // コントロールは作り直さず、実効値表示とリセット可否だけ追随
    // （編集中に呼ばれても安全な範囲）
    void refreshRowTexts(int layer);
    void resetKey(int layer, const QString &key);
    void applySearchFilter();

    WindowGState &windowState;
    QLineEdit *searchEdit;
    QTabWidget *tabs;
    QTableWidget *userTable;
    QTableWidget *projectTable;
    QVector<SettingEntry> entries;
    QVector<QPushButton *> resetButtons;
};

} // namespace esotereel::window::dialog
