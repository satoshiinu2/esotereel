#pragma once

#include <QDropEvent>
#include <QMimeData>
#include <QPoint>
#include <QStringList>

namespace esotereel::window {

class TimelineCanvasWidget;

/// MIME データからドロップされたローカルファイルパスを抽出する。
QStringList extractDropFilePaths(const QMimeData *mimeData);

/// タイムライン上のドロップ位置にビデオクリップを追加する。
/// canvas のプライベートメンバー（project, cachedRows, commandQueue 等）にアクセスするため
/// TimelineCanvasWidget の friend 関数として宣言する。
bool handleVideoFileDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);

/// Assets パネルからドラッグされたアセット参照を、タイムライン上の
/// ドロップ位置にクリップとして追加する。
bool handleAssetDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);

/// クリップドラッグ（別タイムライン／別プロジェクト）のドロップ。
/// 戻り値は受け付けたかどうか。送り側削除が必要な場合（別プロジェクト
/// への移動強制）だけ dropAction が Move になるよう呼び出し側で扱う。
bool handleClipDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);

} // namespace esotereel::window
