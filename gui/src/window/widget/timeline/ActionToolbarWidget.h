#pragma once

#include <QHBoxLayout>
#include <QToolButton>
#include <QString>
#include <QWidget>
#include <vector>

namespace esotereel::window {

class TimelineCanvasWidget;
struct WindowGState;

// アクション配置（timeline_toolbar）のツールバー
// 種類・並び・キーは Rust 側レジストリと設定から取得
// 押下時は ActionHost の実行経路へ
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
