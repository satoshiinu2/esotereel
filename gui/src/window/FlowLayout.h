#pragma once

#include <QLayout>
#include <QList>

// 横に並べ、幅が足りなければ次の行へ折り返すレイアウト。
// パネルを狭くしてもボタン列がはみ出さないようにするために使う。
class FlowLayout : public QLayout {
  public:
    explicit FlowLayout(QWidget *parent = nullptr);
    ~FlowLayout() override;

    void addItem(QLayoutItem *item) override;
    int count() const override;
    QLayoutItem *itemAt(int index) const override;
    QLayoutItem *takeAt(int index) override;
    Qt::Orientations expandingDirections() const override;
    bool hasHeightForWidth() const override;
    int heightForWidth(int width) const override;
    void setGeometry(const QRect &rect) override;
    QSize sizeHint() const override;
    QSize minimumSize() const override;

  private:
    int doLayout(const QRect &rect, bool applyGeometry) const;

    QList<QLayoutItem *> items;
};
