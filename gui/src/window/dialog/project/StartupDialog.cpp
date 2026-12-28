#include "StartupDialog.h"

#include "window/StartupHistory.h"

#include <QDateTime>
#include <QDir>
#include <QFileDialog>
#include <QFileInfo>
#include <QGroupBox>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMessageBox>
#include <QPushButton>
#include <QVBoxLayout>

namespace esotereel::window::dialog {
namespace {

constexpr int kPathRole = Qt::UserRole;
constexpr int kAddressRole = Qt::UserRole;
constexpr int kLabelRole = Qt::UserRole + 1;

QString projectText(const RecentProject &entry) {
    QString text = entry.name;
    if (entry.lastOpened.isValid()) {
        text += QStringLiteral("  —  ") +
                entry.lastOpened.toString(QStringLiteral("yyyy-MM-dd HH:mm"));
    }
    text += QStringLiteral("\n") + entry.path;
    return text;
}

QString connectionText(const ConnectionHistoryEntry &entry) {
    if (entry.label.isEmpty()) {
        return entry.address;
    }
    return entry.label + QStringLiteral("\n") + entry.address;
}

} // namespace

StartupDialog::StartupDialog(QWidget *parent) : QDialog(parent) {
    setWindowTitle(tr("Esotereel"));
    resize(820, 520);

    auto *mainLayout = new QVBoxLayout(this);
    auto *title = new QLabel(tr("Start locally or connect to a session"));
    QFont titleFont = title->font();
    titleFont.setPointSize(titleFont.pointSize() + 4);
    titleFont.setBold(true);
    title->setFont(titleFont);
    mainLayout->addWidget(title);

    auto *columns = new QHBoxLayout();
    mainLayout->addLayout(columns, 1);

    // 左: ローカル（新規／最近開いたプロジェクト）
    auto *localBox = new QGroupBox(tr("Local"));
    auto *localLayout = new QVBoxLayout(localBox);
    localLayout->addWidget(new QLabel(tr("Recent projects")));
    projectList = new QListWidget();
    localLayout->addWidget(projectList, 1);
    auto *projectButtons = new QHBoxLayout();
    openProjectButton = new QPushButton(tr("Open Selected"));
    auto *openFolderButton = new QPushButton(tr("Open Folder..."));
    removeProjectButton = new QPushButton(tr("Remove"));
    projectButtons->addWidget(openProjectButton);
    projectButtons->addWidget(openFolderButton);
    projectButtons->addWidget(removeProjectButton);
    localLayout->addLayout(projectButtons);
    auto *newProjectButton = new QPushButton(tr("New Project"));
    localLayout->addWidget(newProjectButton);
    columns->addWidget(localBox, 1);

    // 右: Remote（接続先履歴／手入力）
    auto *remoteBox = new QGroupBox(tr("Connect"));
    auto *remoteLayout = new QVBoxLayout(remoteBox);
    remoteLayout->addWidget(new QLabel(tr("Connection history")));
    connectionList = new QListWidget();
    remoteLayout->addWidget(connectionList, 1);
    remoteLayout->addWidget(new QLabel(tr("Address")));
    addressEdit = new QLineEdit();
    addressEdit->setPlaceholderText(tr("host:port"));
    remoteLayout->addWidget(addressEdit);
    remoteLayout->addWidget(new QLabel(tr("Label (optional)")));
    labelEdit = new QLineEdit();
    remoteLayout->addWidget(labelEdit);
    auto *connectionButtons = new QHBoxLayout();
    connectButton = new QPushButton(tr("Connect"));
    removeConnectionButton = new QPushButton(tr("Remove"));
    connectionButtons->addWidget(connectButton);
    connectionButtons->addWidget(removeConnectionButton);
    connectionButtons->addStretch();
    remoteLayout->addLayout(connectionButtons);
    columns->addWidget(remoteBox, 1);

    auto *bottomButtons = new QHBoxLayout();
    bottomButtons->addStretch();
    auto *cancelButton = new QPushButton(tr("Quit"));
    bottomButtons->addWidget(cancelButton);
    mainLayout->addLayout(bottomButtons);

    connect(newProjectButton, &QPushButton::clicked, this, &StartupDialog::chooseLocalNew);
    connect(openProjectButton, &QPushButton::clicked, this,
            &StartupDialog::chooseSelectedProject);
    connect(openFolderButton, &QPushButton::clicked, this,
            &StartupDialog::chooseProjectFolder);
    connect(removeProjectButton, &QPushButton::clicked, this,
            &StartupDialog::removeSelectedProject);
    connect(projectList, &QListWidget::itemDoubleClicked, this,
            [this](QListWidgetItem *) { chooseSelectedProject(); });
    connect(projectList, &QListWidget::itemSelectionChanged, this,
            &StartupDialog::updateButtons);

    connect(connectButton, &QPushButton::clicked, this, &StartupDialog::chooseRemote);
    connect(removeConnectionButton, &QPushButton::clicked, this,
            &StartupDialog::removeSelectedConnection);
    connect(connectionList, &QListWidget::itemDoubleClicked, this,
            [this](QListWidgetItem *) { chooseRemote(); });
    connect(connectionList, &QListWidget::itemSelectionChanged, this, [this]() {
        QListWidgetItem *item = connectionList->currentItem();
        if (item) {
            addressEdit->setText(item->data(kAddressRole).toString());
            labelEdit->setText(item->data(kLabelRole).toString());
        }
        updateButtons();
    });
    connect(addressEdit, &QLineEdit::textChanged, this, &StartupDialog::updateButtons);
    connect(addressEdit, &QLineEdit::returnPressed, this, &StartupDialog::chooseRemote);
    connect(cancelButton, &QPushButton::clicked, this, &QDialog::reject);

    reloadProjects();
    reloadConnections();
    updateButtons();
}

void StartupDialog::reloadProjects() {
    projectList->clear();
    const QVector<RecentProject> entries = StartupHistory::recentProjects();
    for (const RecentProject &entry : entries) {
        auto *item = new QListWidgetItem(projectText(entry), projectList);
        item->setData(kPathRole, entry.path);
        if (!QFileInfo::exists(entry.path)) {
            item->setForeground(Qt::gray);
            item->setToolTip(tr("Folder not found"));
        }
    }
    if (entries.isEmpty()) {
        auto *item = new QListWidgetItem(tr("(no recent projects)"), projectList);
        item->setFlags(Qt::NoItemFlags);
    } else {
        projectList->setCurrentRow(0);
    }
}

void StartupDialog::reloadConnections() {
    connectionList->clear();
    const QVector<ConnectionHistoryEntry> entries = StartupHistory::connections();
    for (const ConnectionHistoryEntry &entry : entries) {
        auto *item = new QListWidgetItem(connectionText(entry), connectionList);
        item->setData(kAddressRole, entry.address);
        item->setData(kLabelRole, entry.label);
    }
    if (entries.isEmpty()) {
        auto *item = new QListWidgetItem(tr("(no connection history)"), connectionList);
        item->setFlags(Qt::NoItemFlags);
    }
}

void StartupDialog::updateButtons() {
    const bool hasProject = projectList->currentItem() != nullptr &&
                            !projectList->currentItem()->data(kPathRole).toString().isEmpty();
    openProjectButton->setEnabled(hasProject);
    removeProjectButton->setEnabled(hasProject);
    connectButton->setEnabled(!addressEdit->text().trimmed().isEmpty());
    const bool hasConnection =
        connectionList->currentItem() != nullptr &&
        !connectionList->currentItem()->data(kAddressRole).toString().isEmpty();
    removeConnectionButton->setEnabled(hasConnection);
}

void StartupDialog::chooseLocalNew() {
    selected = StartupChoice{StartupChoiceKind::LocalNewProject, QString(), QString(),
                             QString()};
    accept();
}

void StartupDialog::chooseSelectedProject() {
    QListWidgetItem *item = projectList->currentItem();
    if (!item) {
        return;
    }
    const QString path = item->data(kPathRole).toString();
    if (path.isEmpty()) {
        return;
    }
    if (!QFileInfo::exists(path)) {
        QMessageBox::warning(this, tr("Project Not Found"),
                             tr("The project folder was not found:\n%1").arg(path));
        return;
    }
    selected = StartupChoice{StartupChoiceKind::LocalOpenProject, path, QString(), QString()};
    accept();
}

void StartupDialog::chooseProjectFolder() {
    const QString dir = QFileDialog::getExistingDirectory(this, tr("Open Project Folder"));
    if (dir.isEmpty()) {
        return;
    }
    selected = StartupChoice{StartupChoiceKind::LocalOpenProject, QDir::cleanPath(dir),
                             QString(), QString()};
    accept();
}

void StartupDialog::removeSelectedProject() {
    QListWidgetItem *item = projectList->currentItem();
    if (!item) {
        return;
    }
    StartupHistory::removeRecentProject(item->data(kPathRole).toString());
    reloadProjects();
    updateButtons();
}

void StartupDialog::chooseRemote() {
    const QString address = addressEdit->text().trimmed();
    if (address.isEmpty()) {
        return;
    }
    selected = StartupChoice{StartupChoiceKind::RemoteConnect, QString(), address,
                             labelEdit->text().trimmed()};
    accept();
}

void StartupDialog::removeSelectedConnection() {
    QListWidgetItem *item = connectionList->currentItem();
    if (!item) {
        return;
    }
    StartupHistory::removeConnection(item->data(kAddressRole).toString());
    reloadConnections();
    updateButtons();
}

} // namespace esotereel::window::dialog
