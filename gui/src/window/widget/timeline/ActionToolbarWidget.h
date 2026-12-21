#pragma once

#include <QHBoxLayout>
#include <QToolButton>
#include <QString>
#include <QWidget>
#include <vector>

namespace esotereel::window {

class TimelineCanvasWidget;
struct WindowGState;

// アクション配置（timeline_toolbar）を並べるツールバーです。
// ボタンの種類・並び順・キー割り当ては Rust 側のアクションレジストリと
// 設定から取得し、押されたら ActionHost の実行経路へ流します。
class ActionToolbarWidget : public QWidget {
    Q_OBJECT

  public:
    explicit ActionToolbarWidget(QWidget *parent = nullptr);

    void loadActions(WindowGState &windowState, const QString &placement,
                     TimelineCanvasWidget &canvasTarget);

  protected:
    void changeEvent(QEvent *event) override;

  private:
    void refreshIcons();

    QHBoxLayout *layout;
    std::vector<QToolButton *> currentButtons;
    std::vector<QString> currentIconPaths;
};

} // namespace esotereel::window
