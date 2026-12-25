#pragma once

#include "ffi/Actions.h"
#include <QMap>
#include <QWidget>

class QComboBox;
class QLabel;
class QLineEdit;
class QListWidget;
class QPushButton;
class QTreeWidget;
class QKeySequenceEdit;

namespace esotereel::window {
struct WindowGState;
}

namespace esotereel::window::dialog {

// アクションの表示・並び替え、上書き編集（key / placements /
// category / label / icon）、診断表示を行うタブです。
// 層（User / Project）ごとに保存し、Project が User を上書きします。
class ActionsSettingsWidget : public QWidget {
    Q_OBJECT

  public:
    explicit ActionsSettingsWidget(WindowGState &windowState, QWidget *parent = nullptr);

  private:
    void reload();
    void reloadLayout();
    void reloadActions();
    void reloadDiagnostics();
    void saveLayout();
    void showEditorFor(const QString &actionId);
    void saveField(const QString &field, const QString &value);
    uint8_t currentLayer() const;
    QString currentPlacement() const;
    void showError(const QString &message);

    WindowGState &windowState;
    QComboBox *layerCombo;
    QComboBox *placementCombo;
    QListWidget *layoutList;
    QTreeWidget *actionTree;
    QTreeWidget *diagnosticsTree;
    QComboBox *diagnosticsTagCombo;

    // 上書き編集フォーム。
    QLabel *editorTitle;
    QLineEdit *labelEdit;
    QLineEdit *categoryEdit;
    QLineEdit *iconEdit;
    QKeySequenceEdit *keyEdit;
    QListWidget *placementsList;
    QMap<QString, QLabel *> fieldMarks;
    QString editingActionId;
    QMap<QString, ActionInfo> actionsById;
    bool reloading = false;
};

} // namespace esotereel::window::dialog
