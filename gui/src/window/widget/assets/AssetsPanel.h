#pragma once

#include <QPoint>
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

// フォルダ行のドラッグ（フォルダ移動）で使う MIME 型。
// ペイロードは assets/ からの相対パス（UTF-8）。
inline constexpr char kAssetFolderMimeType[] = "application/x-esotereel-asset-folder";

// サーバーから同期されたアセットフォルダツリーを表示するドックパネル。
// 実ディレクトリはサーバー機のプロジェクトフォルダ直下 assets/ にあり、
// このパネルは同期されたツリー（フォルダ所属・2D座標）を見るだけ。
// 変更（フォルダ作成・改名・移動・削除、アセット移動・座標変更・
// 再スキャン）は要求として送り、結果は次の同期で反映される。
//
// 表示はツリーと、デスクトップみたいな2Dビュー（自由配置＋スクロール）
// の切り替え。2Dビューの座標はプロジェクト保存で全クライアント共有。
// アセット／フォルダへの操作は右クリックメニューに集約し、ボタンは
// 新規フォルダと表示切り替えだけ残す。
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
    void contextMenuEvent(QContextMenuEvent *event) override;

  private:
    void rebuildTree();
    void rebuildCanvas();
    void updateButtonStates();
    // ドロップ／新規フォルダの対象フォルダ。選択中のフォルダ、
    // 選択中アセットの所属、2Dビューの現在フォルダの順で決める。
    QString targetFolder() const;
    void setCurrentFolder(const QString &folder);
    // 改名・移動・削除のあと、開いているフォルダ表示を追随させる。
    void followFolderRelocation(const QString &oldFolder, const QString &newFolder);
    bool anyMissing() const;

    void onNewFolderClicked();
    void onNewFolderIn(const QString &parent);
    void onViewToggled(bool canvasView);
    // 右クリックメニュー。対象に応じて項目を出し分ける。
    // assetIndex >= 0 ならアセット、folder が空でなければフォルダ、
    // どちらでもなければ空き領域のメニュー。
    void showContextMenu(int assetIndex, const QString &folder, const QPoint &globalPos);
    void renameAsset(const AssetEntry &entry);
    void removeAsset(const AssetEntry &entry);
    void relinkAsset(const AssetEntry &entry);
    void convertAsset(const AssetEntry &entry);
    void findMissing();
    void renameFolder(const QString &folder);
    void moveFolder(const QString &folder);
    void deleteFolder(const QString &folder);
    // 再発見検索の結果が届いていたら取り出して表示する。
    void consumeSearchResult();
    // ツリーのスキャン通知（UUID重複の振り直し等）を表示する。
    void consumeTreeNotices();

    // ドロップ処理の共通実装。パネル自身のアセット参照ドラッグは
    // フォルダへの移動として、フォルダドラッグはフォルダ移動として、
    // ローカルファイルの URL は対象フォルダへの登録として扱う。
    // allowFolderDrag はツリー上だけ真（パネル全体へのフォルダ
    // ドロップは移動先が曖昧なため受けない）。
    bool canRegisterDrop(const QMimeData *mimeData, bool allowFolderDrag) const;
    void handleDragEnter(QDragEnterEvent *event, bool allowFolderDrag);
    void handleDragMove(QDragMoveEvent *event, bool allowFolderDrag);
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
    QPushButton *viewToggleButton;
    QPushButton *upButton;
    bool dropHighlighted = false;
    bool showingSearchResult = false;
    bool showingTreeNotices = false;
};

} // namespace esotereel::window
