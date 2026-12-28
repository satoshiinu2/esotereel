#pragma once

#include <QDialog>
#include <QString>

class QLineEdit;
class QListWidget;
class QPushButton;

namespace esotereel::window::dialog {

// 起動時の選択
enum class StartupChoiceKind {
    LocalNewProject,
    LocalOpenProject,
    RemoteConnect,
};

struct StartupChoice {
    StartupChoiceKind kind = StartupChoiceKind::LocalNewProject;
    // LocalOpenProject のときだけ
    QString projectPath;
    // RemoteConnect のときだけ
    QString address;
    QString label;
};

// 起動時ダイアログ。ローカル開始／最近のプロジェクト／接続先履歴
class StartupDialog : public QDialog {
    Q_OBJECT

  public:
    explicit StartupDialog(QWidget *parent = nullptr);
    ~StartupDialog() override = default;

    StartupChoice choice() const {
        return selected;
    }

  private:
    void reloadProjects();
    void reloadConnections();
    void chooseLocalNew();
    void chooseSelectedProject();
    void chooseProjectFolder();
    void removeSelectedProject();
    void chooseRemote();
    void removeSelectedConnection();
    void updateButtons();

    QListWidget *projectList;
    QListWidget *connectionList;
    QLineEdit *addressEdit;
    QLineEdit *labelEdit;
    QPushButton *openProjectButton;
    QPushButton *removeProjectButton;
    QPushButton *connectButton;
    QPushButton *removeConnectionButton;
    StartupChoice selected;
};

} // namespace esotereel::window::dialog
