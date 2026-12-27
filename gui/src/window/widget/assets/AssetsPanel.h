#pragma once

#include <QMap>
#include <QPixmap>
#include <QPoint>
#include <QStringList>
#include <QVector>
#include <QWidget>

#include "ffi/Actions.h"
#include "ffi/Assets.h"

class QDragEnterEvent;
class QHBoxLayout;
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

namespace esotereel {
struct ActionInvocation;
} // namespace esotereel

namespace esotereel::window {

class AssetIconGridWidget;
struct WindowGState;
struct ClipDragPayload;

// Assets パネルからタイムラインへのドラッグで使う MIME 型。
// ペイロードは CAssetRef の16バイトを文字列化せずそのまま載せる。
inline constexpr char kAssetRefMimeType[] = "application/x-esotereel-asset-ref";

// フォルダ行のドラッグ（フォルダ移動）で使う MIME 型。
// ペイロードは assets/ からの相対パス（UTF-8）。
inline constexpr char kAssetFolderMimeType[] = "application/x-esotereel-asset-folder";

// サーバーから同期されたアセットフォルダツリーを表示するドックパネル。
// 実ディレクトリはサーバー機のプロジェクトフォルダ直下 assets/ にあり、
// このパネルは同期されたツリー（フォルダ所属）を見るだけ。
// 変更（フォルダ作成・改名・移動・削除、アセット移動・再スキャン）は
// 要求として送り、結果は次の同期で反映される。
//
// 表示はツリーと、ファイルマネージャ風のアイコン表示（グリッド＋
// スクロール）の切り替え。旧2D自由配置の座標データは保存側に残るが
// 表示には使わない。アセット／フォルダへの操作は右クリックメニューに
// 集約し、ボタンは新規フォルダと表示切り替えだけ残す。
class AssetsPanel : public QWidget {
    Q_OBJECT

  public:
    explicit AssetsPanel(WindowGState &windowState, QWidget *parent = nullptr);

    // 同期済みアセット表とフォルダツリーを読み直して表示を更新する。
    void reload();
    // ナビゲーションバーのボタンを actions レジストリから作り直す。
    // 起動直後はレジストリが空のことがあるため、後から呼べる形にする。
    void reloadNavBar();

  protected:
    void dragEnterEvent(QDragEnterEvent *event) override;
    void dragMoveEvent(QDragMoveEvent *event) override;
    void dragLeaveEvent(QDragLeaveEvent *event) override;
    void dropEvent(QDropEvent *event) override;
    void contextMenuEvent(QContextMenuEvent *event) override;
    void changeEvent(QEvent *event) override;

  private:
    void rebuildTree();
    void rebuildGrid();
    void updateButtonStates();
    // ナビゲーションバー（assets_nav 配置のアクションから作る）。
    void buildNavBar();
    void refreshNavIcons();
    // ドロップ／新規フォルダの対象フォルダ。選択中のフォルダ、
    // 選択中アセットの所属、アイコン表示の現在フォルダの順で決める。
    QString targetFolder() const;
    void setCurrentFolder(const QString &folder);
    // フォルダ移動（履歴に積む）。戻る・進む・上へは applyNavEffect。
    void navigateTo(const QString &folder);
    void applyNavEffect(HostEffect::AssetNavKind kind);
    // actions レジストリ経由でアセット操作を実行する。
    bool executeAssetAction(const QString &actionId, ActionInvocation invocation);
    // 改名・移動・削除のあと、開いているフォルダ表示を追随させる。
    void followFolderRelocation(const QString &oldFolder, const QString &newFolder);
    bool anyMissing() const;

    void onNewFolderClicked();
    void onNewFolderIn(const QString &parent);
    void onViewToggled(bool gridView);
    // 右クリックメニュー。対象に応じて項目を出し分ける。
    // assetIndex >= 0 ならアセット、folder が空でなければフォルダ、
    // どちらでもなければ空き領域のメニュー。
    void showContextMenu(int assetIndex, const QString &folder, const QPoint &globalPos);
    // メニュー項目の実行前に入力（名前・パス・確認等）を受け付け、
    // invocation を組み立ててアクションを実行する。
    void runContextAction(const QString &actionId, int assetIndex, const QString &folder);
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
    // クリップドロップをテンプレートとして保存する（自動命名＋素材込み選択）。
    void saveDroppedClipsAsTemplate(const ClipDragPayload &payload, const QString &folder);
    void setDropHighlighted(bool highlighted);

    WindowGState &windowState;
    ClientState *state;
    QVector<AssetEntry> entries;
    QStringList folders;
    // アイコン表示で開いているフォルダ（相対パス、ルートは空）。
    QString currentFolder;
    // フォルダ移動の履歴（GUI ローカル状態、プロジェクト同期しない）。
    QStringList backStack;
    QStringList forwardStack;
    // アイコン表示で選択中のアセット（entries の添字、無ければ -1）。
    int gridSelectedIndex = -1;
    // サムネイルのキャッシュ（パス＋サイズ → 画像。null は取得失敗）。
    QMap<QString, QPixmap> thumbnailCache;

    QStackedWidget *viewStack = nullptr;
    QTreeWidget *tree;
    QScrollArea *gridScroll;
    AssetIconGridWidget *grid;
    QLabel *folderLabel;
    QLabel *emptyHintLabel;
    QPushButton *newFolderButton;
    QHBoxLayout *navLayout = nullptr;
    QMap<QString, QPushButton *> navButtons;
    bool dropHighlighted = false;
    bool showingSearchResult = false;
    bool showingTreeNotices = false;
};

} // namespace esotereel::window
