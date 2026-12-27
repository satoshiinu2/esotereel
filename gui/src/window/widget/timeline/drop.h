#pragma once

#include <QDropEvent>
#include <QMimeData>
#include <QPoint>
#include <QStringList>

namespace esotereel::window {

class TimelineCanvasWidget;

/// MIME データからドロップされたローカルファイルパスを抽出する。
QStringList extractDropFilePaths(const QMimeData *mimeData);

/// ドロップ位置へビデオクリップ追加
/// canvas の private（project, cachedRows, commandQueue 等）へ
/// 触るため TimelineCanvasWidget の friend 宣言
bool handleVideoFileDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);

/// Assets パネルからドラッグされたアセット参照を、タイムライン上の
/// ドロップ位置にクリップとして追加する。
bool handleAssetDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);

/// クリップドラッグ（別タイムライン／別プロジェクト）のドロップ
/// 戻り値は受付可否。送り側削除が要る場合だけ dropAction が
/// Move になるよう呼び出し側で調整
bool handleClipDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);

} // namespace esotereel::window
