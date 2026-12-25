#pragma once

#include "ffi/Result.h"
#include <QString>
#include <QVector>

namespace esotereel {
class ClientState;

/// パネルレジストリへ申告する組み込みパネル定義です。
/// 中身（Qt ウィジェット）の対応表は GUI 側に残ります。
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
    // GUI が使えるパネル一覧を gui-lib のレジストリへ申告します。
    static Result<void> registerPanels(ClientState *state,
                                       const QVector<PanelDefinition> &definitions);
    // 登録済みパネル定義を登録順で返します。
    static Result<QVector<PanelDefinition>> list(ClientState *state);
};

} // namespace esotereel
