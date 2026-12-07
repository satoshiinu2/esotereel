#pragma once

#include "ffi/AppSettingsFiles.h"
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

// 統一された設定ダイアログです。組み込みキーとプラグインの設定キーを
// 1つの一覧で表示し、User / Project の2タブで層ごとに編集します。
// 値の編集コントロールは FieldControlFactory が生成し、スコープ外の
// キーはそのタブで無効表示になり、既定値へのリセットもできます。
class SettingsDialog : public QDialog {
    Q_OBJECT

  public:
    explicit SettingsDialog(WindowGState &windowState, QWidget *parent = nullptr);
    ~SettingsDialog() override = default;

  private:
    void loadLayer(int layer);
    void commitFieldValue(int layer, const QString &key, const FieldValue &value);
    // コントロールを作り直さずに、実効値の表示とリセット可否だけを
    // 最新の状態へ合わせます（編集の最中に呼ばれても安全な範囲）。
    void refreshRowTexts(int layer);
    void resetKey(int layer, const QString &key);
    void applySearchFilter();

    WindowGState &windowState;
    QLineEdit *searchEdit;
    QTabWidget *tabs;
    QTableWidget *userTable;
    QTableWidget *projectTable;
    QVector<AppSettingEntry> entries;
    QVector<QPushButton *> resetButtons;
};

} // namespace esotereel::window::dialog
