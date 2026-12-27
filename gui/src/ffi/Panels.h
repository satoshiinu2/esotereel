#pragma once

#include "ffi/Result.h"
#include <QString>
#include <QVector>

namespace esotereel {
class ClientState;

/// パネルレジストリへ申告する組み込みパネル定義
/// Qt ウィジェットとの対応表は GUI 側
struct PanelDefinition {
    /// 安定 ID（例: "core:clip_properties"）。レイアウト保存のキー。
    QString id;
    QString label;
    QString icon;
    /// "left" / "right" / "top" / "bottom"。
    QString defaultArea;
    bool closable = true;
    bool defaultVisible = true;
};

class Panels {
  public:
    // 使えるパネル一覧を gui-lib のレジストリへ申告
    static Result<void> registerPanels(ClientState *state,
                                       const QVector<PanelDefinition> &definitions);
    // 登録済みパネル定義、登録順
    static Result<QVector<PanelDefinition>> list(ClientState *state);
};

} // namespace esotereel
