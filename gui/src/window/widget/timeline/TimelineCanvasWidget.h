#pragma once

#include <cmath>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <qpair.h>
#include <qpoint.h>
#include <qwidget.h>
#include <set>
#include <variant>
#include <vector>

#include <QBrush>
#include <QColor>
#include <QDragEnterEvent>
#include <QDragLeaveEvent>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QElapsedTimer>
#include <QEvent>
#include <QLine>
#include <QMenu>
#include <QPainter>
#include <QScrollBar>
#include <QTimer>
#include <QVariant>
#include <QWidget>

#include "ffi/project/Clip.h"
#include "ffi/project/CommandQueue.h"
#include "ffi/project/Layer.h"
#include "ffi/project/Project.h"
#include "ffi/project/RenderRows.h"
#include "ffi/project/Timeline.h"
#include "window/MainWindow.h"
#include "window/widget/timeline/ClipDragMime.h"
#include "window/widget/timeline/drag.h"
#include "window/widget/timeline/drop.h"
#include "window/widget/timeline/resize.h"

#include "esotereel_gui_helper.h"

namespace esotereel::window {
struct WindowGState;

constexpr qreal CLIP_ROUND_RADIUS = 3;
constexpr int RULER_STEP = 10;

constexpr float_t INDENT_WIDTH = 12.0;
constexpr float_t LAYER_HEIGHT = 32.0;
constexpr float_t RULER_HEIGHT = 24.0;
constexpr float_t LABEL_WIDTH = 80.0;
constexpr float_t SCROLLBAR_SIZE = 12.0;

constexpr double_t DEFAULT_FRAME_COUNT = 300;
constexpr double_t DEFAULT_LAYER_LEN = 1;

using TimelineId = esotereel_gui_helper::TimelineId;
using TimelineTick = esotereel_gui_helper::TimelineTick;
using LayerDelta = esotereel_gui_helper::LayerDelta;

class TimelineCanvasWidget : public QWidget {
    Q_OBJECT

  public:
    TimelineId timelineId;
    float_t zoom = 4;
    QPointF scroll = QPointF();
    int64_t playhead = 0;
    std::set<uint64_t> selectedClipIds; // clipid

    explicit TimelineCanvasWidget(WindowGState &windowState, size_t timelineIdx, QWidget *parent);
    ~TimelineCanvasWidget();

    double_t frameToX(int64_t frame) const noexcept {
        return frame * this->zoom - this->scroll.x() + LABEL_WIDTH;
    }

    int64_t XToFrame(double_t x) const noexcept {
        return std::floor((x - LABEL_WIDTH + this->scroll.x()) / this->zoom);
    }

    double_t rowToY(size_t rowIdx) const noexcept {
        return rowIdx * LAYER_HEIGHT + RULER_HEIGHT - this->scroll.y();
    }

    int YToRow(double_t y) const noexcept {
        return std::floor((y - RULER_HEIGHT + this->scroll.y()) / LAYER_HEIGHT);
    }

    void setScrollX(qreal x) {
        this->scroll.setX(x);
        hScrollBar->setValue(x);
    }
    void setScrollY(qreal y) {
        this->scroll.setY(y);
        vScrollBar->setValue(y);
    }

    Timeline getTimeline(Project &project);
    void markRowsDirty();

    // アクションのホスト効果から呼ぶための薄いラッパー。
    void zoomBy(float_t factor) {
        this->zoom = std::clamp(this->zoom * factor, 0.1f, 10.0f);
        update();
    }
    void togglePlaybackPublic() {
        this->togglePlayback();
    }
    Result<void> addClipFromFile(TimelineId timelineId, TimelineTick position, uint64_t layerId,
                                 const std::string &sourcePath) {
        return this->commandQueue.addVideoClipAt(timelineId, position, layerId, sourcePath);
    }

  signals:
    void clipSelectionChanged(TimelineId timelineId, const std::vector<ClipId> &clipIds);

  protected:
    void paintEvent(QPaintEvent *e) override;
    void resizeEvent(QResizeEvent *e) override;
    void mousePressEvent(QMouseEvent *e) override;
    void mouseReleaseEvent(QMouseEvent *e) override;
    void mouseMoveEvent(QMouseEvent *e) override;
    void wheelEvent(QWheelEvent *e) override;
    void mouseDoubleClickEvent(QMouseEvent *e) override;
    void contextMenuEvent(QContextMenuEvent *e) override;
    void keyPressEvent(QKeyEvent *e) override;
    bool event(QEvent *e) override;

    // ドラッグドロップ（外部ファイル→タイムライン）
    void dragEnterEvent(QDragEnterEvent *e) override;
    void dragMoveEvent(QDragMoveEvent *e) override;
    void dragLeaveEvent(QDragLeaveEvent *e) override;
    void dropEvent(QDropEvent *e) override;

    friend bool esotereel::window::handleVideoFileDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);
    friend bool esotereel::window::handleAssetDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);
    friend bool esotereel::window::handleClipDrop(TimelineCanvasWidget *canvas, const QDropEvent *event);

  private:
    // objects
    QScrollBar *hScrollBar;
    QScrollBar *vScrollBar;
    QTimer *playbackTimer;
    QElapsedTimer playbackElapsedTimer;

    // states
    DragState dragState = DragNone{};
    WindowGState &windowState;
    std::optional<QPoint> firstClickPos = std::nullopt;
    float_t last_pinch_dist = 0.0f;
    int64_t playbackStartFrame = 0;
    bool isPlaying = false;
    std::vector<uint64_t> openCompositeIds;
    std::vector<uint64_t> openFolderIds; // 開いているフォルダー(Layer)のid
    mutable std::unique_ptr<RenderRows> cachedRows;
    mutable bool rowsDirty = true;
    mutable bool fetchPending = false;
    // スナップ閾値(px)キャッシュ。ガード保持中の
    // SettingsFiles::getValue は State ロック逆順でデッドロック
    // ガード取得前に refreshSnapThreshold() で読み直して保持
    int snapThresholdPx = 12;
    CommandQueue commandQueue;
    // 境界反転バッジ（ドラッグ中だけ表示）。
    ClipDragBadge *dragBadge = nullptr;

    // functions
    QColor getLabelBgColor() const noexcept;
    QRect getInnerRect() const noexcept;
    std::tuple<Clip, uint64_t> findClipAt(const Project &project, const QPoint &local) const;
    void postRender();
    void updateSnapshot() const;

    // ドロップ位置から (frame, layerId) を解決する。置けない位置なら nullopt。
    // 内部で updateSnapshot() を呼ぶため、Project ガード保持中には呼ばないこと。
    std::optional<std::pair<TimelineTick, LayerId>> resolveDropTarget(const QPoint &localPos);
    // クリップドロップ用。別タイムラインの行も対象にし、行の
    // タイムライン ID も返す。
    std::optional<std::tuple<TimelineTick, LayerId, TimelineId>>
    resolveClipDropTarget(const QPoint &localPos);
    // クリップドラッグがウィジェット外へ出たら QDrag（パネル間・
    // ウィンドウ間）へ切り替える。
    void startExternalClipDrag(QMouseEvent *e);

    void drawLayers(const Project &project, QPainter &p, const QRect &r) const;
    QColor rowContentBackgroundColor(size_t rowIdx) const noexcept;
    void drawRowLabel(const Project &project, const FfiLayerRow &row, QPainter &p, const QRect &r, double_t y) const;
    void drawClip(const ClipRenderInfo &info, QPainter &p, const QRect &r, double_t y) const;
    void drawPlayhead(const int64_t playhead_frame, QPainter &p, const QRect &r) const;
    void drawRuler(QPainter &p, const QRect &r) const;
    void drawSelectionRect(QPainter &p, const QRect &r) const;
    void drawDragGhost(const Project &project, QPainter &p, const QRect &r) const;
    void drawResizeGhost(const Project &project, QPainter &p, const QRect &r) const;

    // clip resize (resize.cpp)
    std::optional<ClipResizeHit> findClipEdgeAt(const QPoint &local) const;
    std::set<uint64_t> resizeTargetIds(uint64_t grabbedClipId) const;
    bool canResizeClips(const Timeline &timeline, const DragClipResize &drag) const;
    std::optional<DragClipResize> handleClipResizeGrab(const QPoint &local, bool ctrl);
    void handleClipResizeContinue(const Project &project, const QPoint &local);
    void handleClipResizeDrop(const Project &project, const QPoint &local);

    // shared between drag.cpp and resize.cpp
    friend std::optional<size_t> rowIndexOfClip(const RenderRows &rows, TimelineId timelineId, ClipId clipId);

    // clip drag (drag.cpp)
    std::optional<DragClip> handleClipDragGrab(const Project &project, const QPoint &local, bool ctrl);
    void handleClipDragContinue(const Project &project, const QPoint &local);
    void handleClipDraggingDrop(const Project &project, const QPoint &local);

    // ガードを保持していないタイミングでスナップ閾値を読み直す
    void refreshSnapThreshold();
    TimelineTick snapFrameMoved(const Timeline &timeline, TimelineTick frameMoved, LayerDelta layerMoved,
                                std::set<ClipId> checkClips) const;
    // 全選択クリップを指定移動量(frameMoved/layerMoved)へ置けるか判定
    // handleClipDragContinue と drawDragGhost で共有
    bool canDropSelectedClipsAt(const Timeline &timeline, int64_t frameMoved, LayerDelta layerMoved) const;

    // selection (select.cpp)
    // 接続先 setClips -> rebuild は FFI 内で Project の read ロック取得
    // ガード保持中の直接 emit は同一 RwLock の入れ子 read になる
    // （Qt 同一スレッド接続は同期実行）ためイベントループへ遅延
    void emitClipSelectionChangedDeferred();
    bool handleSelectClip(const Project &project, const QPoint &mousePos, bool ctrl);
    std::optional<DragAreaSel> handleAreaSelStart(const QPoint &mousePos, bool ctrl);
    void handleAreaSelContinue(const QPoint &mousePos);
    void handleAreaSelEnd(const Project &project);

    // input (input.cpp)
    DragState onDragStarted(QMouseEvent *e, QPoint firstClickPos);
    void onDragContinue(QMouseEvent *e);
    void onDragEnd(QMouseEvent *e);
    // ガード保持済み呼び出し側用 overload
    // 同一 RwLock の入れ子 read 不可（write キュー時にデッドロック）
    // のため保持済み Project を渡す。handle*Drop 系と同じ形
    void onDragEnd(QMouseEvent *e, const Project &project);
    void handleCtrlPlayhead(const QPoint &mousePos);
    void checkEdgeScroll(const QPoint &mousePos, const QRect &r);

    // context menu (context.cpp)
    void setTimelineResolution();
    bool handleFolderLabelClick(const Project &project, const QPoint &local);

    // other functions (TimelineCanvasWidget.cpp)
    void togglePlayback();
    void toggleComposite(uint64_t clipId);
    void toggleFolder(uint64_t layerId);
    void openFolder(uint64_t layerId);
    void requestFrameFetch();
    void processPendingFetch();
    // 再生タイマーのtick毎に呼ばれる。経過時間からplayheadを進める。
    void advancePlaybackFrame();
    std::pair<TimelineTick, TimelineTick> getVisibleFrameRange() const noexcept;
};
} // namespace esotereel::window