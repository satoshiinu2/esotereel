#pragma once

#include "ffi/FieldValue.h"
#include "ffi/Option.h"
#include "ffi/StringView.h"

#include <cstdint>
#include <optional>

namespace esotereel {
using CClipBindingValueTag = esotereel_gui_helper::CClipBindingValueTag;
using CClipBindingValue = esotereel_gui_helper::CClipBindingValue;

// SettingsFieldTypeと同じCの型を共有
using ClipPropertyFieldType = esotereel_gui_helper::SettingsFieldType;

class ClipPropertySchema {
  public:
    QString key;
    QString category;
    QString label;
    ClipPropertyFieldType kindType;
    FieldValue defaultValue;
    // スキーマが宣言する min/max（未宣言は nullopt）。Int は minInt/maxInt、
    // Float は minFloat/maxFloat を使う。
    std::optional<std::int64_t> minInt;
    std::optional<std::int64_t> maxInt;
    std::optional<double> minFloat;
    std::optional<double> maxFloat;

    ClipPropertySchema() = default;

    ClipPropertySchema(esotereel_gui_helper::FfiPropertySchema ffi)
        : key(OwnedString::toQString(ffi.key)), category(OwnedString::toQString(ffi.category)),
          label(OwnedString::toQString(ffi.label)), kindType(ffi.kind_type),
          defaultValue(FieldValue::fromC(ffi.default_value)),
          minInt(Option::asOptional(ffi.min_int)), maxInt(Option::asOptional(ffi.max_int)),
          minFloat(Option::asOptional(ffi.min_float)), maxFloat(Option::asOptional(ffi.max_float)) {

        OwnedString::free(ffi.key);
        OwnedString::free(ffi.category);
        OwnedString::free(ffi.label);
    }
};

class ClipPropertyValue {
  public:
    static ClipPropertyValue fromStatic(const FieldValue &value) {
        ClipPropertyValue v;
        v.isStatic_ = true;
        v.staticValue = value;
        return v;
    }

    bool isStatic() const {
        return isStatic_;
    }
    const FieldValue &asStatic() const {
        return staticValue;
    }

    // TODO(Keyframes): isKeyframes() / keyframes() をここに追加し、
    // ClipPropertiesPanel側で「今どの表現かによって見せ方を変える」判断に使う。

    static ClipPropertyValue fromC(const CClipBindingValue &raw) {
        switch (raw.tag) {
        case CClipBindingValueTag::Static:
            return fromStatic(FieldValue::fromC(raw.data.static_value));
        // case CClipBindingValueTag::Keyframes: ...
        default:
            return fromStatic(FieldValue::fromBool(false)); // unreachable想定、要調整
        }
    }

    CClipBindingValue toC() const {
        CClipBindingValue out{};
        out.tag = CClipBindingValueTag::Static;
        out.data.static_value = staticValue.toC();
        return out;
    }

    static void freeC(CClipBindingValue &value) {
        if (value.tag == CClipBindingValueTag::Static) {
            FieldValue::freeC(value.data.static_value);
        }
    }

  private:
    bool isStatic_ = true;
    FieldValue staticValue;
};

} // namespace esotereel

Q_DECLARE_METATYPE(esotereel::ClipPropertySchema)
Q_DECLARE_METATYPE(esotereel::ClipPropertyValue)