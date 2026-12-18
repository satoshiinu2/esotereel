#pragma once

#include <QStringList>
#include <QVector>
#include <QWidget>

#include "ffi/Assets.h"

class QDragEnterEvent;
class QDragLeaveEvent;
class QDragMoveEvent;
class QDropEvent;
class QLabel;
class QMimeData;
class QPushButton;
class QScrollArea;
class QStackedWidget;
class QTreeWidget;
class QTreeWidgetItem;

namespace esotereel::window {

class AssetCanvasWidget;

// Assets パネルからタイムラインへのドラッグで使う MIME 型。
// ペイロードは CAssetRef の16バイトを文字列化せずそのまま載せる。
inline constexpr char kAssetRefMimeType[] = "application/x-esotereel-asset-ref";

// サーバーから同期されたアセットフォルダツリーを表示するドックパネル。
// 実ディレクトリはサーバー機のプロジェクトフォルダ直下 assets/ にあり、
// このパネルは同期されたツリー（フォルダ所属・2D座標）を見るだけ。
// 変更（フォルダ作成・アセット移動・座標変更・再スキャン）は要求として
// 送り、結果は次の同期で反映される。
//
// 表示はツリーと、デスクトップみたいな2Dビュー（自由配置＋スクロール）
// の切り替え。2Dビューの座標はプロジェクト保存で全クライアント共有。
class AssetsPanel : public QWidget {
    Q_OBJECT

  public:
    explicit AssetsPanel(ClientState *state, QWidget *parent = nullptr);

    // 同期済みアセット表とフォルダツリーを読み直して表示を更新する。
    void reload();

  protected:
    void dragEnterEvent(QDragEnterEvent *event) override;
    void dragMoveEvent(QDragMoveEvent *event) override;
    void dragLeaveEvent(QDragLeaveEvent *event) override;
    void dropEvent(QDropEvent *event) override;

  private:
    void rebuildTree();
    void rebuildCanvas();
    void updateButtonStates();
    const AssetEntry *selectedEntry() const;
    // ドロップ／新規フォルダの対象フォルダ。選択中のフォルダ、
    // 選択中アセットの所属、2Dビューの現在フォルダの順で決める。
    QString targetFolder() const;
    void setCurrentFolder(const QString &folder);

    void onNewFolderClicked();
    void onRescanClicked();
    void onViewToggled(bool canvasView);
    void onRenameClicked();
    void onRemoveClicked();
    void onRelinkClicked();
    void onConvertClicked();
    void onFindMissingClicked();
    // 再発見検索の結果が届いていたら取り出して表示する。
    void consumeSearchResult();
    // ツリーのスキャン通知（UUID重複の振り直し等）を表示する。
    void consumeTreeNotices();

    // ドロップ処理の共通実装。パネル自身のアセット参照ドラッグは
    // フォルダへの移動として、ローカルファイルの URL は対象フォルダ
    // への登録として扱う。
    bool canRegisterDrop(const QMimeData *mimeData) const;
    void handleDragEnter(QDragEnterEvent *event);
    void handleDragMove(QDragMoveEvent *event);
    void handleDragLeave(QDragLeaveEvent *event);
    void handleDrop(QDropEvent *event, QTreeWidgetItem *targetItem);
    void registerDroppedFiles(const QStringList &paths, const QString &folder);
    void setDropHighlighted(bool highlighted);

    ClientState *state;
    QVector<AssetEntry> entries;
    QStringList folders;
    // 2Dビューで開いているフォルダ（相対パス、ルートは空）。
    QString currentFolder;
    // 2Dビューで選択中のアセット（entries の添字、無ければ -1）。
    int canvasSelectedIndex = -1;

    QStackedWidget *viewStack;
    QTreeWidget *tree;
    QScrollArea *canvasScroll;
    AssetCanvasWidget *canvas;
    QLabel *folderLabel;
    QLabel *emptyHintLabel;
    QPushButton *newFolderButton;
    QPushButton *rescanButton;
    QPushButton *viewToggleButton;
    QPushButton *upButton;
    QPushButton *renameButton;
    QPushButton *removeButton;
    QPushButton *relinkButton;
    QPushButton *convertButton;
    QPushButton *findMissingButton;
    bool dropHighlighted = false;
    bool showingSearchResult = false;
    bool showingTreeNotices = false;
};

} // namespace esotereel::window
