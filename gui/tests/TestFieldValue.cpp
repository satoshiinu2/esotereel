// FieldValue (C++ ラッパ) と CFieldValue (C ABI) の変換契約を検証する。
//
// 契約の根拠:
// - 文字列系 (String/Enum/Path/Map キー) は Rust 側ヒープの所有文字列として
//   境界を越え、fromC はそれを消費・解放して C++ 側の値に移す。
// - 色は Rust 側 RgbaColor の定義どおり各チャネル 0.0..=1.0 の f32 で、
//   両方向とも無変換で渡る (esotereel_gui_lib_c の wrap_ffi / unwrap_ffi も無変換)。
// - AssetRef は UUID の 16 バイトを文字列化せずそのまま保持し、全ゼロが未設定。
// - 型が合わないアクセサは nullopt を返し、未知のタグは例外で可視化される。

#include <QtTest/QtTest>

#include <algorithm>
#include <cmath>

#include "ffi/FieldValue.h"
#include "ffi/StringView.h"

using namespace esotereel;
using CFieldValue = esotereel_gui_helper::CFieldValue;
using CFieldValueTag = esotereel_gui_helper::CFieldValueTag;

namespace {

CFieldValue makeInt(std::int64_t v) {
    CFieldValue out{};
    out.tag = CFieldValueTag::Int;
    out.data.int_value = v;
    return out;
}

CFieldValue makeOwnedString(CFieldValueTag tag, const std::string &text) {
    CFieldValue out{};
    out.tag = tag;
    auto owned = OwnedString::fromStdString(text);
    if (tag == CFieldValueTag::Enum) {
        out.data.enum_value = owned;
    } else {
        out.data.string_value = owned;
    }
    return out;
}

bool colorNear(const RgbaColor &c, float r, float g, float b, float a) {
    const float eps = 1e-6f;
    return std::abs(c.r - r) < eps && std::abs(c.g - g) < eps && std::abs(c.b - b) < eps && std::abs(c.a - a) < eps;
}

} // namespace

class TestFieldValue : public QObject {
    Q_OBJECT

  private slots:
    void boolRoundTrip() {
        for (bool b : {true, false}) {
            CFieldValue c = FieldValue::fromBool(b).toC();
            QCOMPARE(c.tag, CFieldValueTag::Bool);
            QCOMPARE(c.data.bool_value, static_cast<uint8_t>(b ? 1 : 0));
            QCOMPARE(FieldValue::fromC(c).asBool(), std::optional<bool>(b));
        }
        // Rust 側が作る 0 は false として読めること
        CFieldValue zero{};
        zero.tag = CFieldValueTag::Bool;
        zero.data.bool_value = 0;
        QCOMPARE(FieldValue::fromC(zero).asBool(), std::optional<bool>(false));
    }

    void intRoundTrip() {
        CFieldValue c = FieldValue::fromInt(-42).toC();
        QCOMPARE(c.tag, CFieldValueTag::Int);
        QCOMPARE(c.data.int_value, -42);
        QCOMPARE(FieldValue::fromC(makeInt(1234567890123LL)).asInt(), std::optional<std::int64_t>(1234567890123LL));
    }

    void floatRoundTrip() {
        CFieldValue c = FieldValue::fromFloat(3.25).toC();
        QCOMPARE(c.tag, CFieldValueTag::Float);
        QCOMPARE(c.data.float_value, 3.25);
        QCOMPARE(FieldValue::fromC(c).asFloat(), std::optional<double>(3.25));
    }

    void stringFromCConsumesOwnedString() {
        auto value = FieldValue::fromC(makeOwnedString(CFieldValueTag::String, "hello"));
        QCOMPARE(value.asString(), std::optional<std::string>("hello"));
    }

    void stringToCKeepsText() {
        CFieldValue c = FieldValue::fromString(std::string("world")).toC();
        QCOMPARE(c.tag, CFieldValueTag::String);
        QCOMPARE(OwnedString::toStdString(c.data.string_value), std::string("world"));
        FieldValue::freeC(c);
    }

    void enumIsDistinctFromString() {
        auto value = FieldValue::fromC(makeOwnedString(CFieldValueTag::Enum, "Dark"));
        QCOMPARE(value.asEnum(), std::optional<std::string>("Dark"));
        // asString は Enum の中身も返す (ラッパの公開仕様)
        QCOMPARE(value.asString(), std::optional<std::string>("Dark"));

        CFieldValue c = FieldValue::fromEnum("Light").toC();
        QCOMPARE(c.tag, CFieldValueTag::Enum);
        FieldValue::freeC(c);
    }

    void colorFromCKeepsUnitRange() {
        CFieldValue c{};
        c.tag = CFieldValueTag::Color;
        c.data.color_value = esotereel_gui_helper::RgbaColor{0.25f, 0.5f, 0.75f, 1.0f};
        auto color = FieldValue::fromC(c).asColor();
        QVERIFY(color.has_value());
        QVERIFY2(colorNear(*color, 0.25f, 0.5f, 0.75f, 1.0f), "channels must pass through unscaled (0.0..=1.0)");
    }

    void colorToCKeepsUnitRange() {
        CFieldValue c = FieldValue::fromColor(RgbaColor{0.1f, 0.2f, 0.3f, 0.4f}).toC();
        QCOMPARE(c.tag, CFieldValueTag::Color);
        QVERIFY(colorNear(RgbaColor{c.data.color_value.r, c.data.color_value.g, c.data.color_value.b,
                                    c.data.color_value.a},
                          0.1f, 0.2f, 0.3f, 0.4f));
    }

    void pathToCAndFromC() {
        PathValue path;
        path.value = {"assets", "sub/clip.mp4"};
        CFieldValue c = FieldValue::fromPath(path).toC();
        QCOMPARE(c.tag, CFieldValueTag::Path);
        QCOMPARE(c.data.path_value.len, static_cast<uintptr_t>(2));
        QCOMPARE(OwnedString::toStdString(c.data.path_value.ptr[0]), std::string("assets"));
        QCOMPARE(OwnedString::toStdString(c.data.path_value.ptr[1]), std::string("sub/clip.mp4"));
        FieldValue::freeC(c);

        // Rust 側が組み立てた Path (所有文字列の配列) からも読めること。
        // fromC は各要素の文字列を解放するが、配列バッファ自体は呼び出し側の所有。
        auto *entries = new RawOwnedString[2];
        entries[0] = OwnedString::fromStdString("one");
        entries[1] = OwnedString::fromStdString("two");
        CFieldValue raw{};
        raw.tag = CFieldValueTag::Path;
        raw.data.path_value = esotereel_gui_helper::FfiOwnedStringArray{entries, 2, 2};
        auto parsed = FieldValue::fromC(raw).asPath();
        delete[] entries;
        QVERIFY(parsed.has_value());
        QCOMPARE(parsed->value.size(), static_cast<size_t>(2));
        QCOMPARE(parsed->value[0], std::string("one"));
        QCOMPARE(parsed->value[1], std::string("two"));
    }

    void arrayToCAndFromC() {
        CFieldValue c = FieldValue::fromArray({FieldValue::fromInt(1), FieldValue::fromFloat(2.5)}).toC();
        QCOMPARE(c.tag, CFieldValueTag::Array);
        QCOMPARE(c.data.array_value.len, static_cast<uintptr_t>(2));
        QCOMPARE(c.data.array_value.ptr[0].tag, CFieldValueTag::Int);
        QCOMPARE(c.data.array_value.ptr[1].data.float_value, 2.5);
        FieldValue::freeC(c);

        auto *buf = new CFieldValue[2]{makeInt(10), makeInt(20)};
        CFieldValue raw{};
        raw.tag = CFieldValueTag::Array;
        raw.data.array_value = esotereel_gui_helper::CFieldValueArray{buf, 2, 2};
        auto parsed = FieldValue::fromC(raw).asArray();
        delete[] buf;
        QVERIFY(parsed.has_value());
        QCOMPARE(parsed->size(), static_cast<size_t>(2));
        QCOMPARE((*parsed)[1].asInt(), std::optional<std::int64_t>(20));
    }

    void nestedArrayFromC() {
        auto *inner = new CFieldValue[1]{makeInt(7)};
        CFieldValue innerArray{};
        innerArray.tag = CFieldValueTag::Array;
        innerArray.data.array_value = esotereel_gui_helper::CFieldValueArray{inner, 1, 1};
        auto *outer = new CFieldValue[1]{innerArray};
        CFieldValue raw{};
        raw.tag = CFieldValueTag::Array;
        raw.data.array_value = esotereel_gui_helper::CFieldValueArray{outer, 1, 1};
        auto parsed = FieldValue::fromC(raw).asArray();
        delete[] outer;
        delete[] inner;
        QVERIFY(parsed.has_value());
        QCOMPARE(parsed->size(), static_cast<size_t>(1));
        auto nested = (*parsed)[0].asArray();
        QVERIFY(nested.has_value());
        QCOMPARE((*nested)[0].asInt(), std::optional<std::int64_t>(7));
    }

    void mapToCAndFromC() {
        FieldValue::Map map;
        map.emplace("count", FieldValue::fromInt(5));
        CFieldValue c = FieldValue::fromMap(map).toC();
        QCOMPARE(c.tag, CFieldValueTag::Map);
        QCOMPARE(c.data.map_value.len, static_cast<uintptr_t>(1));
        QCOMPARE(OwnedString::toStdString(c.data.map_value.ptr[0].key), std::string("count"));
        QCOMPARE(c.data.map_value.ptr[0].value.data.int_value, 5);
        FieldValue::freeC(c);

        auto *entries = new esotereel_gui_helper::CFieldValueMapEntry[1];
        entries[0].key = OwnedString::fromStdString("name");
        entries[0].value = makeOwnedString(CFieldValueTag::String, "abc");
        CFieldValue raw{};
        raw.tag = CFieldValueTag::Map;
        raw.data.map_value = esotereel_gui_helper::CFieldValueMap{entries, 1, 1};
        auto parsed = FieldValue::fromC(raw).asMap();
        delete[] entries;
        QVERIFY(parsed.has_value());
        QCOMPARE(parsed->at("name").asString(), std::optional<std::string>("abc"));
    }

    void assetRefRoundTripKeepsRawBytes() {
        std::array<uint8_t, 16> bytes{};
        for (size_t i = 0; i < bytes.size(); ++i) {
            bytes[i] = static_cast<uint8_t>(i * 7 + 1);
        }
        CFieldValue c = FieldValue::fromAssetRef(bytes).toC();
        QCOMPARE(c.tag, CFieldValueTag::AssetRef);
        QVERIFY(std::equal(bytes.begin(), bytes.end(), std::begin(c.data.asset_ref_value.bytes)));
        const std::optional<std::array<uint8_t, 16>> expectedBytes = bytes;
        QCOMPARE(FieldValue::fromC(c).asAssetRef(), expectedBytes);

        // 全ゼロは未設定 (nil UUID) として往復すること
        auto nil = FieldValue::fromC(FieldValue::fromAssetRef(std::array<uint8_t, 16>{}).toC()).asAssetRef();
        QVERIFY(nil.has_value());
        QVERIFY(std::all_of(nil->begin(), nil->end(), [](uint8_t b) { return b == 0; }));
    }

    void invalidTagThrows() {
        CFieldValue c{};
        c.tag = static_cast<CFieldValueTag>(999);
        QVERIFY_THROWS_EXCEPTION(std::runtime_error, FieldValue::fromC(c));
    }

    void mismatchedAccessorsReturnNullopt() {
        QVERIFY(!FieldValue::fromString(std::string("x")).asInt().has_value());
        QVERIFY(!FieldValue::fromInt(1).asBool().has_value());
        QVERIFY(!FieldValue::fromBool(true).asFloat().has_value());
        QVERIFY(!FieldValue::fromFloat(1.0).asColor().has_value());
        QVERIFY(!FieldValue::fromInt(1).asArray().has_value());
    }
};

QTEST_MAIN(TestFieldValue)
#include "TestFieldValue.moc"
