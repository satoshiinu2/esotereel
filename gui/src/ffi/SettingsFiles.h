#pragma once

#include "Result.h"
#include "esotereel_gui_helper.h"
#include "ffi/FieldValue.h"
#include <QString>
#include <QVector>
#include <cstdint>
#include <optional>

namespace esotereel {
class ClientState;

using CSettingScope = esotereel_gui_helper::CSettingScope;
using SettingsFieldType = esotereel_gui_helper::SettingsFieldType;

// 1フィールド分の編集用ビュー。FieldControlFactory が SettingsDialog と
// ClipProperty の両方から共通で使います（旧 gui/src/ffi/Settings.h から移動）。
struct SettingsField {
    QString key;
    QString category;
    QString label;
    SettingsFieldType kindType = SettingsFieldType::Int;
    FieldValue defaultValue;
    // スキーマが宣言する min/max（未宣言は nullopt）。Int は minInt/maxInt、
    // Float は minFloat/maxFloat を使う。
    std::optional<std::int64_t> minInt;
    std::optional<std::int64_t> maxInt;
    std::optional<double> minFloat;
    std::optional<double> maxFloat;
};

// 統一された設定の宣言済みキー1件分、ある層から見た状態。
// 値はクリッププロパティと同じ FieldValue で保持します（未設定は nullopt）。
struct SettingEntry {
    QString key;
    QString category;
    QString label;
    CSettingScope scope = CSettingScope::UserOnly;
    bool editableHere = false;
    bool isSet = false;
    std::optional<FieldValue> layerValue;
    std::optional<FieldValue> effectiveValue;
    std::optional<FieldValue> defaultValue;
    SettingsFieldType kindType = SettingsFieldType::Int;
    // スキーマが宣言する min/max（未宣言は nullopt）。Int は minInt/maxInt、
    // Float は minFloat/maxFloat を使う。
    std::optional<std::int64_t> minInt;
    std::optional<std::int64_t> maxInt;
    std::optional<double> minFloat;
    std::optional<double> maxFloat;

    SettingEntry() = default;
    explicit SettingEntry(esotereel_gui_helper::CSetting ffi);
};

class SettingsFiles {
  public:
    // layer: 0=ユーザー設定、1=プロジェクト設定。
    static Result<QVector<SettingEntry>> list(ClientState *state, uint8_t layer);
    static Result<void> setValue(ClientState *state, uint8_t layer, const QString &key,
                                 const FieldValue &value);
    static Result<void> reset(ClientState *state, uint8_t layer, const QString &key);
    // 実効値を1件だけ読みます。未宣言・未設定のキーはエラーです。
    static Result<FieldValue> getValue(ClientState *state, const QString &key);
    // Qt 側のログ設定へ core:log.* の実効値を反映します。
    static void applyQtLogSettings(ClientState *state);
};

} // namespace esotereel
