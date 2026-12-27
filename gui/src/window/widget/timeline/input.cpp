#include "window/widget/timeline/input.h"
#include "TimelineCanvasWidget.h"
#include "TimelineWidget.h"
#include "ffi/Actions.h"
#include "ffi/ClientState.h"
#include "window/ActionHost.h"

#include <QKeySequence>

namespace esotereel::window {
void TimelineCanvasWidget::handleCtrlPlayhead(const QPoint &mousePos) {
    double_t mouseX = mousePos.x();
    mouseX = std::max((double_t)LABEL_WIDTH, mouseX);

    int64_t frame = this->XToFrame(mouseX);
    this->playhead = frame;

    this->requestFrameFetch();
    update();
}

bool isOnRuler(QPoint &mousePos) {
    return mousePos.y() <= RULER_HEIGHT;
}

void TimelineCanvasWidget::checkEdgeScroll(const QPoint &mousePos, const QRect &r) {
    const qreal edgeZone = 40.0; // エッジから何px以内でスクロールするか
    const qreal maxSpeed = 8.0;

    qreal oldX = this->scroll.x();
    qreal oldY = this->scroll.y();

    if (mousePos.x() < edgeZone) {
        qreal speed = (edgeZone - mousePos.x()) / edgeZone * maxSpeed;
        this->setScrollX(std::max(this->scroll.x() - speed, (qreal)0));
    }
    if (mousePos.x() > r.width() - edgeZone) {
        qreal speed = (mousePos.x() - (r.width() - edgeZone)) / edgeZone * maxSpeed;
        this->setScrollX(std::max(this->scroll.x() + speed, (qreal)0));
    }

    // 再描画
    if (this->scroll.x() != oldX || this->scroll.y() != oldY) {
        update();
        hScrollBar->setValue(this->scroll.x());
        vScrollBar->setValue(this->scroll.y());
    }
}

void TimelineCanvasWidget::mousePressEvent(QMouseEvent *e) {
    // Project ガード取得前にスナップ閾値をキャッシュする（デッドロック回避）
    this->refreshSnapThreshold();
    QWidget::mousePressEvent(e);
    auto mousePos = e->pos();

    if (e->button() & Qt::LeftButton) {
        // クリック時にこのウィジェットにフォーカスを移す
        this->setFocus();
        // update focused widget
        this->windowState.focusedTimeline = qobject_cast<TimelineWidget *>(this->parentWidget());

        if (isOnRuler(mousePos)) {
            this->handleCtrlPlayhead(mousePos);
        } else {
            // フォルダー行のラベル(▶▼)クリックは開閉トグルのみ行い、
            // ドラッグ選択/クリップドラッグは開始しない
            auto projectResult = windowState.state->getProject();
            if (!projectResult.isError()) {
                auto project = std::move(projectResult.unwrap());
                if (this->handleFolderLabelClick(project, mousePos)) {
                    return;
                }
            } else {
                auto err = projectResult.getError();
                qWarning() << "TimelineCanvasWidget: getProject failed in mousePressEvent:" << QString::fromStdString(*err);
            }
        }
        this->firstClickPos = mousePos;
        this->dragState = DragNone{};
    }
}

void TimelineCanvasWidget::mouseMoveEvent(QMouseEvent *e) {
    QWidget::mouseMoveEvent(e);

    // ホバー時にクリップ端でカーソルを変える
    if (!(e->buttons() & Qt::LeftButton)) {
        if (this->findClipEdgeAt(e->pos())) {
            setCursor(Qt::SizeHorCursor);
        } else {
            unsetCursor();
        }
    }

    if (e->buttons() & Qt::LeftButton && std::holds_alternative<DragNone>(this->dragState) &&
        this->firstClickPos.has_value()) {
        this->dragState = this->onDragStarted(e, this->firstClickPos.value());
    }

    if (std::holds_alternative<DragClip>(this->dragState) && !rect().contains(e->pos())) {
        // パネル外へ出たら QDrag（別パネル・別ウィンドウ）へ切り替える。
        this->startExternalClipDrag(e);
        return;
    }

    if (!std::holds_alternative<DragNone>(this->dragState)) {
        this->onDragContinue(e);
    }
}

void TimelineCanvasWidget::mouseReleaseEvent(QMouseEvent *e) {
    QWidget::mouseReleaseEvent(e);

    auto projectResult = windowState.state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "TimelineCanvasWidget: getProject failed in mouseReleaseEvent:" << QString::fromStdString(*err);
        return;
    }
    Project project = std::move(projectResult.unwrap());

    bool ctrl = e->modifiers() & Qt::ControlModifier;

    // ドラッグしていないなら１つセレクト
    if (!std::holds_alternative<DragClip>(this->dragState) &&
        !std::holds_alternative<DragClipResize>(this->dragState) && e->button() & Qt::LeftButton) {

        this->handleSelectClip(project, e->pos(), ctrl);
    }

    if (e->button() & Qt::LeftButton && !std::holds_alternative<DragNone>(this->dragState)) {
        // ここでは既に Project ガードを保持しているので、再取得する
        // onDragEnd(e) ではなく、保持済みの project を渡す overload を使う。
        // 入れ子の read 取得は、間に write がキューされるとデッドロックする。
        this->onDragEnd(e, project);
        this->dragState = DragNone{};
        update();
    }
}

DragState TimelineCanvasWidget::onDragStarted(QMouseEvent *e, QPoint firstClickPos) {
    bool ctrl = e->modifiers() & Qt::ControlModifier;

    auto projectResult = windowState.state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "TimelineCanvasWidget: getProject failed in onDragStarted:" << QString::fromStdString(*err);
        return DragOther{};
    }
    Project project = std::move(projectResult.unwrap());

    // 0. クリップの端を掴めるか(リサイズ)チェック。移動より優先
    auto resizeGrab = this->handleClipResizeGrab(firstClickPos, ctrl);
    if (resizeGrab.has_value()) {
        return resizeGrab.value();
    }

    // 1. クリップを掴めるかチェック
    auto clipGrabResult = this->handleClipDragGrab(project, firstClickPos, ctrl);
    if (clipGrabResult.has_value()) {
        return clipGrabResult.value();
    }

    // 2. ルーラー上なら再生ヘッド移動
    if (isOnRuler(firstClickPos)) {
        return DragPlayHead{};
    }

    // 3. 何もなければ範囲選択を開始
    auto areaSelResult = this->handleAreaSelStart(e->pos(), ctrl);
    if (areaSelResult.has_value()) {
        return areaSelResult.value();
    }

    return DragOther{};
}

void TimelineCanvasWidget::onDragContinue(QMouseEvent *e) {
    auto projectResult = windowState.state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "TimelineCanvasWidget: getProject failed in onDragContinue:" << QString::fromStdString(*err);
        return;
    }
    Project project = std::move(projectResult.unwrap());

    std::visit(
        [&](auto &&state) {
            using T = std::decay_t<decltype(state)>;

            // タイムラインないならセレクトだけする
            if (!project.isValid()) {
                this->handleAreaSelContinue(e->pos());
            } else if constexpr (std::is_same_v<T, DragAreaSel>) {
                this->handleAreaSelContinue(e->pos());
            } else if constexpr (std::is_same_v<T, DragPlayHead>) {
                this->handleCtrlPlayhead(e->pos());
            } else if constexpr (std::is_same_v<T, DragClip>) {
                this->handleClipDragContinue(project, e->pos());
                this->checkEdgeScroll(e->pos(), rect());
            } else if constexpr (std::is_same_v<T, DragClipResize>) {
                this->handleClipResizeContinue(project, e->pos());
                this->checkEdgeScroll(e->pos(), rect());
            }
        },
        this->dragState);
}

void TimelineCanvasWidget::onDragEnd(QMouseEvent *e) {
    auto projectResult = windowState.state->getProject();
    if (projectResult.isError()) {
        auto err = projectResult.getError();
        qWarning() << "TimelineCanvasWidget: getProject failed in onDragEnd:" << QString::fromStdString(*err);
        return;
    }
    Project project = std::move(projectResult.unwrap());

    this->onDragEnd(e, project);
}

void TimelineCanvasWidget::onDragEnd(QMouseEvent *e, const Project &project) {
    std::visit(
        [&](auto &&state) {
            using T = std::decay_t<decltype(state)>;

            if constexpr (std::is_same_v<T, DragAreaSel>) {
                this->handleAreaSelEnd(project);
            } else if constexpr (std::is_same_v<T, DragPlayHead>) {

            } else if constexpr (std::is_same_v<T, DragClip>) {
                this->handleClipDraggingDrop(project, e->pos());
            } else if constexpr (std::is_same_v<T, DragClipResize>) {
                this->handleClipResizeDrop(project, e->pos());
            }
        },
        this->dragState);
}

void TimelineCanvasWidget::wheelEvent(QWheelEvent *e) {
    QWidget::wheelEvent(e);

    QPoint delta = e->angleDelta(); // 1ノッチ = 120
    bool ctrl = e->modifiers() & Qt::ControlModifier;

    if (ctrl) {
        // Ctrl+ホイール → ズーム
        float_t factor = delta.y() > 0 ? 1.1f : 0.9f;
        this->zoom = std::clamp(this->zoom * factor, 0.1f, 10.0f);
    } else {
        // スクロール
        this->scroll.setX(std::max(0.0f, (float_t)this->scroll.x() - delta.x()));
        this->scroll.setY(std::max(0.0f, (float_t)this->scroll.y() - delta.y()));

        hScrollBar->setValue(this->scroll.x());
        vScrollBar->setValue(this->scroll.y());
    }

    update();
    e->accept();
}

bool TimelineCanvasWidget::event(QEvent *e) {
    if (e->type() == QEvent::NativeGesture) {
        auto *ge = static_cast<QNativeGestureEvent *>(e);
        if (ge->gestureType() == Qt::ZoomNativeGesture) {
            // ノートパソコンのピンチ操作（ズームジェスチャー）
            // プラットフォームによって ge->value() の意味が異なります：
            // - macOS: 1.0 を基準とした倍率（1.1 なら 110%）
            // - Windows: 0.0 を基準とした変化量（0.00390625 なら +0.39%）
            qreal value = ge->value();

            // 0付近の値（変化量）が送られてきた場合は 1.0 を足して倍率に変換する
            qreal factor = (std::abs(value) < 0.5) ? (1.0 + value) : value;

            if (factor > 0) {
                this->zoom = std::clamp(this->zoom * (float_t)factor, 0.1f, 10.0f);
                update();
                return true;
            }
        }
    }
    return QWidget::event(e);
}

void TimelineCanvasWidget::mouseDoubleClickEvent(QMouseEvent *e) {
    QWidget::mouseDoubleClickEvent(e);
}

void TimelineCanvasWidget::keyPressEvent(QKeyEvent *e) {
    // 修飾キー単体は対象外。
    if (e->key() == Qt::Key_Control || e->key() == Qt::Key_Alt || e->key() == Qt::Key_Shift ||
        e->key() == Qt::Key_Meta) {
        QWidget::keyPressEvent(e);
        return;
    }
    const QString key = QKeySequence(e->keyCombination()).toString(QKeySequence::PortableText);
    ActionInvocation invocation;
    invocation.timelineId = this->timelineId;
    invocation.tick = this->playhead;
    invocation.clipIds.assign(this->selectedClipIds.begin(), this->selectedClipIds.end());
    if (ActionHost::executeKey(windowState, *this, key, invocation)) {
        e->accept();
    } else {
        QWidget::keyPressEvent(e);
    }
}
} // namespace esotereel::window
