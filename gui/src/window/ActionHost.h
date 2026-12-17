#pragma once

#include "ffi/Actions.h"
#include <QString>

namespace esotereel::window {
struct WindowGState;
class TimelineCanvasWidget;

// アクション実行の GUI 側入口です。キー・ツールバー・コンテキスト
// メニューは全部ここを通り、ホスト効果（ズーム・再生・パネル表示）を
// ここで適用します。
class ActionHost {
  public:
    // 実行できたら true。エラーは qWarning で可視化します。
    static bool execute(WindowGState &windowState, TimelineCanvasWidget &canvas,
                        const QString &actionId, ActionInvocation invocation);
    // キー割り当てがあれば実行して true、無ければ false。
    static bool executeKey(WindowGState &windowState, TimelineCanvasWidget &canvas,
                           const QString &key, ActionInvocation invocation);

  private:
    static void applyEffects(WindowGState &windowState, TimelineCanvasWidget &canvas,
                             const QVector<HostEffect> &effects);
    // レイヤー/フォルダー追加は名前入力を GUI 側で受け付けます。
    static bool promptNameIfNeeded(QWidget *parent, const QString &actionId,
                                   ActionInvocation &invocation);
};

} // namespace esotereel::window
