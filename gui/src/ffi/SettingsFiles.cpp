#include "SettingsFiles.h"
#include "ClientState.h"
#include "Logger.h"
#include "StringView.h"
#include "ffi/Option.h"

#include <QHash>

namespace esotereel {
namespace {

std::optional<FieldValue> convertValue(const FfiOption<CFieldValue> &ffi) {
    if (!ffi.has_value) {
        return std::nullopt;
    }
    return FieldValue::fromC(ffi.value.some);
}

} // namespace

SettingEntry::SettingEntry(esotereel_gui_helper::CSetting ffi)
    : key(OwnedString::toQString(ffi.key)), category(OwnedString::toQString(ffi.category)),
      label(OwnedString::toQString(ffi.label)), scope(ffi.scope),
      editableHere(ffi.editable_here), isSet(ffi.is_set),
      layerValue(convertValue(ffi.layer_value)),
      effectiveValue(convertValue(ffi.effective_value)),
      defaultValue(convertValue(ffi.default_value)), kindType(ffi.kind_type),
      minInt(Option::asOptional(ffi.min_int)), maxInt(Option::asOptional(ffi.max_int)),
      minFloat(Option::asOptional(ffi.min_float)), maxFloat(Option::asOptional(ffi.max_float)) {
    OwnedString::free(ffi.key);
    OwnedString::free(ffi.category);
    OwnedString::free(ffi.label);
}

Result<QVector<SettingEntry>> SettingsFiles::list(ClientState *state, uint8_t layer) {
    if (!state) {
        return Result<QVector<SettingEntry>>::err("State is null");
    }
    auto result = esotereel_gui_helper::settings_list(*state, layer);
    return Result<QVector<SettingEntry>>(
        result, [](const esotereel_gui_helper::CSetting &ffi) { return SettingEntry(ffi); });
}

Result<void> SettingsFiles::setValue(ClientState *state, uint8_t layer, const QString &key,
                                        const FieldValue &value) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray keyUtf8 = key.toUtf8();
    CFieldValue cValue = value.toC();
    auto result = esotereel_gui_helper::settings_set(
        *state, layer, StringView::fromQUtf8String(keyUtf8), cValue);
    // toC()で自前確保したバッファを解放（Rustが作るCFieldValueの解放とは別ルート）。
    FieldValue::freeC(cValue);
    if (result.is_ok) {
        // Qt側のログ設定はRust側と別に保持しているため、成功した変更を反映する。
        applyQtLogSettings(state);
    }
    return Result<void>(result);
}

Result<void> SettingsFiles::reset(ClientState *state, uint8_t layer, const QString &key) {
    if (!state) {
        return Result<void>::err("State is null");
    }
    QByteArray keyUtf8 = key.toUtf8();
    auto result =
        esotereel_gui_helper::settings_reset(*state, layer, StringView::fromQUtf8String(keyUtf8));
    if (result.is_ok) {
        // Qt側のログ設定はRust側と別に保持しているため、成功した変更を反映する。
        applyQtLogSettings(state);
    }
    return Result<void>(result);
}

Result<FieldValue> SettingsFiles::getValue(ClientState *state, const QString &key) {
    if (!state) {
        return Result<FieldValue>::err("State is null");
    }
    QByteArray keyUtf8 = key.toUtf8();
    auto result = esotereel_gui_helper::settings_get_value(
        *state, StringView::fromQUtf8String(keyUtf8));
    if (!result.is_ok) {
        return Result<FieldValue>::err(OwnedString::intoStdString(result.value.err));
    }
    if (Option::isNone(result.value.ok)) {
        return Result<FieldValue>::err("Setting not found");
    }
    return Result<FieldValue>::ok(FieldValue::fromC(Option::unwrap(result.value.ok)));
}

void SettingsFiles::applyQtLogSettings(ClientState *state) {
    QString defaultLevel = "Info";
    QHash<QString, QString> targetLevels;

    auto levelResult = getValue(state, "core:log.level");
    if (levelResult.isOk()) {
        auto level = levelResult.unwrap().asQString();
        if (level.has_value()) {
            defaultLevel = level.value();
        } else {
            qWarning() << "Settings: expected QString value for core:log.level but got different type";
        }
    }

    auto filtersResult = getValue(state, "core:log.filters");
    if (filtersResult.isOk()) {
        const auto filters = filtersResult.unwrap().asMap();
        if (filters.has_value()) {
            for (const auto &[target, value] : *filters) {
                auto str = value.asString();
                if (str.has_value()) {
                    targetLevels.insert(QString::fromStdString(target), QString::fromStdString(str.value()));
                } else {
                    qWarning() << "Settings: expected QString map value for log filter" << QString::fromStdString(target) << "but got different type";
                }
            }
        } else {
            qWarning() << "Settings: expected Map value for core:log.filters but got different type";
        }
    }

    setQtLogSettings(defaultLevel, targetLevels);
}

} // namespace esotereel
