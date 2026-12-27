#pragma once

#include "ffi/Actions.h"
#include <QString>
#include <functional>

class QWidget;

namespace esotereel::window {
struct WindowGState;
class TimelineCanvasWidget;

// アクション実行の GUI 側入口。キー・ツールバー・メニューは全部ここ経由
// ホスト効果（ズーム・再生・パネル表示・アセットパネル移動）は
// 呼び出し側ハンドラで適用
class ActionHost {
  public:
    using EffectHandler = std::function<void(const HostEffect &)>;

    // 実行できたら true、エラーは qWarning で可視化
    static bool execute(WindowGState &windowState, TimelineCanvasWidget &canvas,
                        const QString &actionId, ActionInvocation invocation);
    // キー割り当てがあれば実行して true、無ければ false。
    static bool executeKey(WindowGState &windowState, TimelineCanvasWidget &canvas,
                           const QString &key, ActionInvocation invocation);
    // タイムライン以外（アセットパネル等）からの実行
    // ホスト効果は onEffect へ1件ずつ
    static bool execute(WindowGState &windowState, QWidget *parent, const QString &actionId,
                        ActionInvocation invocation, const EffectHandler &onEffect);

  private:
    static void applyTimelineEffect(WindowGState &windowState, TimelineCanvasWidget &canvas,
                                    const HostEffect &effect);
    // レイヤー/フォルダー追加の名前入力は GUI 側
    static bool promptNameIfNeeded(QWidget *parent, const QString &actionId,
                                   ActionInvocation &invocation);
    // テンプレート保存の名前・フォルダ・素材込み選択は GUI 側
    static bool promptSaveTemplate(WindowGState &windowState, QWidget *parent,
                                   ActionInvocation &invocation);
};

} // namespace esotereel::window
