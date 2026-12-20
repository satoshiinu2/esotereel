#pragma once

#include "ffi/Actions.h"
#include <QString>
#include <functional>

class QWidget;

namespace esotereel::window {
struct WindowGState;
class TimelineCanvasWidget;

// アクション実行の GUI 側入口です。キー・ツールバー・コンテキスト
// メニューは全部ここを通り、ホスト効果（ズーム・再生・パネル表示・
// アセットパネル移動）を呼び出し側のハンドラで適用します。
class ActionHost {
  public:
    using EffectHandler = std::function<void(const HostEffect &)>;

    // 実行できたら true。エラーは qWarning で可視化します。
    static bool execute(WindowGState &windowState, TimelineCanvasWidget &canvas,
                        const QString &actionId, ActionInvocation invocation);
    // キー割り当てがあれば実行して true、無ければ false。
    static bool executeKey(WindowGState &windowState, TimelineCanvasWidget &canvas,
                           const QString &key, ActionInvocation invocation);
    // タイムライン以外の場所（アセットパネル等）からの実行です。
    // ホスト効果は onEffect へ1件ずつ渡します。
    static bool execute(WindowGState &windowState, QWidget *parent, const QString &actionId,
                        ActionInvocation invocation, const EffectHandler &onEffect);

  private:
    static void applyTimelineEffect(WindowGState &windowState, TimelineCanvasWidget &canvas,
                                    const HostEffect &effect);
    // レイヤー/フォルダー追加は名前入力を GUI 側で受け付けます。
    static bool promptNameIfNeeded(QWidget *parent, const QString &actionId,
                                   ActionInvocation &invocation);
    // テンプレート保存の名前・フォルダ・素材込み選択を受け付けます。
    static bool promptSaveTemplate(WindowGState &windowState, QWidget *parent,
                                   ActionInvocation &invocation);
};

} // namespace esotereel::window
