// FFI 境界の小さなラッパ群 (StringView / OwnedString / Option / Result) と、
// C 構造体から C++ 表現への変換 (ClipPropertySchema / AssetEntry) の契約を検証する。
//
// 契約の根拠:
// - 空文字列・nullptr は「ゼロビュー」として扱われ、空として読める。
// - OwnedString は Rust 側ヒープの所有文字列で、into* は読み取りと解放を同時に行う。
// - Option の None は nullopt / fallback / 例外のいずれかで表され、黙って既定値に化けない。
// - Result のエラーは文字列として保持され、unwrap はその文言で例外を投げる。
// - スキーマとアセットの変換は、所有文字列をすべて消費し、値だけが C++ 側に残る。

#include <QtTest/QtTest>

#include "ffi/Array.h"
#include "ffi/Assets.h"
#include "ffi/ClipPropertyValue.h"
#include "ffi/Option.h"
#include "ffi/Result.h"
#include "ffi/StringView.h"

using namespace esotereel;

class TestFfiWrappers : public QObject {
    Q_OBJECT

  private slots:
    // ---- StringView ----

    void stringViewZeroIsEmpty() {
        auto zero = StringView::zero();
        QVERIFY(StringView::isZero(zero));
        QCOMPARE(StringView::toStdString(zero), std::string());
        QVERIFY(StringView::toQString(zero).isEmpty());
    }

    void stringViewRoundTrip() {
        const std::string text = "timeline";
        auto view = StringView::fromStdString(text);
        QVERIFY(!StringView::isZero(view));
        QCOMPARE(StringView::toStdString(view), text);
        QCOMPARE(StringView::toQString(view), QString("timeline"));
    }

    void stringViewEmptyIsZero() {
        // 空文字列は nullptr のゼロビューになる (境界で空を特別扱いしないための契約)
        QVERIFY(StringView::isZero(StringView::fromStdString("")));
    }

    void stringViewUtf8() {
        const QString text = QStringLiteral("タイムライン");
        const std::string utf8 = text.toStdString(); // ビューは借用なので実体を生かしておく
        auto view = StringView::fromStdString(utf8);
        QCOMPARE(StringView::toQString(view), text);
    }

    // ---- OwnedString ----

    void ownedStringRoundTripThroughRustHeap() {
        auto owned = OwnedString::fromStdString("owned");
        QVERIFY(!OwnedString::isNull(owned));
        QCOMPARE(OwnedString::toStdString(owned), std::string("owned"));
        OwnedString::free(owned);
    }

    void ownedStringIntoConsumes() {
        QCOMPARE(OwnedString::intoStdString(OwnedString::fromStdString("take")), std::string("take"));
        QCOMPARE(OwnedString::intoQString(OwnedString::fromStdString("take2")), QString("take2"));
    }

    void ownedStringEmptyIsNull() {
        auto owned = OwnedString::fromStdString("");
        QVERIFY(OwnedString::isNull(owned));
        QCOMPARE(OwnedString::toStdString(owned), std::string());
        OwnedString::free(owned);
    }

    // ---- Option ----

    void optionSome() {
        FfiOption<uint64_t> opt{};
        opt.has_value = true;
        opt.value.some = 42;
        QVERIFY(Option::isSome(opt));
        QCOMPARE(Option::asOptional(opt), std::optional<uint64_t>(42));
        QCOMPARE(Option::unwrap(opt), static_cast<uint64_t>(42));
        QCOMPARE(Option::unwrapOr(opt, static_cast<uint64_t>(7)), static_cast<uint64_t>(42));
    }

    void optionNone() {
        FfiOption<uint64_t> opt{};
        opt.has_value = false;
        QVERIFY(Option::isNone(opt));
        QVERIFY(!Option::asOptional(opt).has_value());
        QCOMPARE(Option::unwrapOr(opt, static_cast<uint64_t>(7)), static_cast<uint64_t>(7));
        QVERIFY_THROWS_EXCEPTION(std::runtime_error, Option::unwrap(opt));
    }

    // ---- Result ----

    void resultOkAndMap() {
        auto ok = Result<int>::ok(5);
        QVERIFY(ok.isOk());
        QVERIFY(!ok.getError().has_value());
        QCOMPARE(ok.unwrap(), 5);
        QCOMPARE(ok.unwrapOr(9), 5);
        auto mapped = ok.map([](const int &v) { return QString::number(v + 1); });
        QCOMPARE(mapped.unwrap(), QString("6"));
    }

    void resultErrCarriesMessage() {
        auto err = Result<int>::err("boom");
        QVERIFY(err.isError());
        QCOMPARE(err.getError(), std::optional<std::string>("boom"));
        QCOMPARE(err.unwrapOr(9), 9);
        try {
            err.unwrap();
            QFAIL("unwrap on an error Result must throw");
        } catch (const std::runtime_error &e) {
            QCOMPARE(std::string(e.what()), std::string("boom"));
        }
    }

    void resultFromFfiOk() {
        esotereel_gui_helper::FfiResult<int> raw{};
        raw.is_ok = true;
        raw.value.ok = 33;
        Result<int> result(raw);
        QVERIFY(result.isOk());
        QCOMPARE(result.unwrap(), 33);
    }

    void resultFromFfiErr() {
        esotereel_gui_helper::FfiResult<int> raw{};
        raw.is_ok = false;
        raw.value.err = OwnedString::fromStdString("ffi failure");
        Result<int> result(raw);
        QVERIFY(result.isError());
        QCOMPARE(result.getError(), std::optional<std::string>("ffi failure"));
    }

    void resultFromFfiArrayConvertsEachElement() {
        auto *data = new int[3]{1, 2, 3};
        FfiArray<int> array{data, 3, 3, [](FfiArray<int> *a) { delete[] a->ptr; }};
        esotereel_gui_helper::FfiResult<FfiArray<int>> raw{};
        raw.is_ok = true;
        raw.value.ok = array;
        Result<QVector<QString>> result(raw, [](const int &v) { return QString::number(v); });
        QCOMPARE(result.unwrap(), QVector<QString>({"1", "2", "3"}));
    }

    void resultFromFfiOptionNone() {
        esotereel_gui_helper::FfiResult<FfiOption<int>> raw{};
        raw.is_ok = true;
        raw.value.ok.has_value = false;
        Result<std::optional<QString>> result(raw, [](const int &v) { return QString::number(v); });
        QVERIFY(result.isOk());
        QVERIFY(!result.unwrap().has_value());
    }

    void resultVoidFromFfi() {
        esotereel_gui_helper::FfiResultVoid okRaw{};
        okRaw.is_ok = true;
        QVERIFY(Result<void>(okRaw).isOk());

        esotereel_gui_helper::FfiResultVoid errRaw{};
        errRaw.is_ok = false;
        errRaw.err = OwnedString::fromStdString("void failure");
        Result<void> err(errRaw);
        QVERIFY(err.isError());
        QCOMPARE(err.getError(), std::optional<std::string>("void failure"));
    }

    // ---- C 構造体 -> C++ 表現の変換 ----

    void clipPropertySchemaFromFfi() {
        esotereel_gui_helper::FfiPropertySchema ffi{};
        ffi.key = OwnedString::fromStdString("opacity");
        ffi.category = OwnedString::fromStdString("Basic > Appearance");
        ffi.label = OwnedString::fromStdString("Opacity");
        ffi.kind_type = esotereel_gui_helper::SettingsFieldType::Float;
        ffi.default_value.tag = CFieldValueTag::Float;
        ffi.default_value.data.float_value = 0.75;
        ffi.min_float.has_value = true;
        ffi.min_float.value.some = 0.0;
        ffi.max_float.has_value = true;
        ffi.max_float.value.some = 1.0;

        ClipPropertySchema schema(ffi);
        QCOMPARE(schema.key, QString("opacity"));
        QCOMPARE(schema.category, QString("Basic > Appearance"));
        QCOMPARE(schema.label, QString("Opacity"));
        QCOMPARE(schema.kindType, esotereel_gui_helper::SettingsFieldType::Float);
        QCOMPARE(schema.defaultValue.asFloat(), std::optional<double>(0.75));
        QCOMPARE(schema.minFloat, std::optional<double>(0.0));
        QCOMPARE(schema.maxFloat, std::optional<double>(1.0));
        QVERIFY(!schema.minInt.has_value());
        QVERIFY(!schema.maxInt.has_value());
    }

    void assetEntryFromFfi() {
        esotereel_gui_helper::CAssetEntry ffi{};
        for (size_t i = 0; i < 16; ++i) {
            ffi.id.bytes[i] = static_cast<uint8_t>(0xA0 + i);
        }
        ffi.name = OwnedString::fromStdString("clip.mp4");
        ffi.availability = 1;
        ffi.path = OwnedString::fromStdString("/data/assets/clip.mp4");
        ffi.fingerprint_size.has_value = true;
        ffi.fingerprint_size.value.some = 123456;
        ffi.has_fingerprint_hash = true;
        ffi.in_use = false;

        AssetEntry entry(ffi);
        QCOMPARE(entry.id[0], static_cast<uint8_t>(0xA0));
        QCOMPARE(entry.id[15], static_cast<uint8_t>(0xAF));
        QCOMPARE(entry.name, QString("clip.mp4"));
        QCOMPARE(entry.availability, static_cast<uint8_t>(1));
        QCOMPARE(entry.path, QString("/data/assets/clip.mp4"));
        QCOMPARE(entry.fingerprintSize, std::optional<uint64_t>(123456));
        QVERIFY(entry.hasFingerprintHash);
        QVERIFY(!entry.inUse);
    }

    void assetEntryWithoutFingerprint() {
        esotereel_gui_helper::CAssetEntry ffi{};
        ffi.name = OwnedString::fromStdString("unmeasured");
        ffi.availability = 2;
        ffi.path = OwnedString::fromStdString("/old/path");
        ffi.fingerprint_size.has_value = false;

        AssetEntry entry(ffi);
        QVERIFY(!entry.fingerprintSize.has_value());
        QCOMPARE(entry.availability, static_cast<uint8_t>(2));
    }
};

QTEST_MAIN(TestFfiWrappers)
#include "TestFfiWrappers.moc"
