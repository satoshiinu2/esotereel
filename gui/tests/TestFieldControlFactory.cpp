// FieldControlFactory の契約を検証する。
//
// 契約の根拠:
// - Factory は値の保存先を知らず、FieldBinding (getValue/setValue) だけに依存する。
//   ここではインメモリのバインディングに差し替えて、実 FFI を介さず検証する。
// - kind ごとに生成されるコントロールの型と初期状態は、バインディングの現在値を反映する。
// - ユーザー操作は setValue 経由で FieldValue として書き戻され、型が保持される。
// - 型が合わない値や未対応の値は、クラッシュではなく無効化された表示に落ちる。

#include <QtTest/QtTest>

#include <QCheckBox>
#include <QComboBox>
#include <QDoubleSpinBox>
#include <QLabel>
#include <QLineEdit>
#include <QSpinBox>
#include <limits>

#include "ffi/Assets.h"
#include "ffi/SettingsFiles.h"
#include "window/dialog/property/FieldControlFactory.h"

using namespace esotereel;
using namespace esotereel::window::widget;
using SettingsFieldType = esotereel_gui_helper::SettingsFieldType;

namespace {

// バインディングの実体。getValue/setValue がこの値を読み書きする。
struct BindingStore {
    FieldValue value;
    QVector<AssetEntry> assets;

    FieldBinding binding() {
        FieldBinding b;
        b.getValue = [this] { return value; };
        b.setValue = [this](const FieldValue &v) { value = v; };
        b.listAssets = [this] { return assets; };
        return b;
    }
};

SettingsField makeField(SettingsFieldType kind, const QString &key = "test.key") {
    SettingsField field;
    field.key = key;
    field.category = "Test";
    field.label = "Label";
    field.kindType = kind;
    return field;
}

} // namespace

class TestFieldControlFactory : public QObject {
    Q_OBJECT

  private slots:
    void boolControlReflectsAndWritesBack() {
        BindingStore store;
        store.value = FieldValue::fromBool(true);
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Bool), store.binding());
        auto *checkBox = qobject_cast<QCheckBox *>(control);
        QVERIFY(checkBox != nullptr);
        QVERIFY(checkBox->isChecked());

        checkBox->setChecked(false);
        QCOMPARE(store.value.asBool(), std::optional<bool>(false));
        delete control;
    }

    void intControlReflectsAndWritesBack() {
        BindingStore store;
        store.value = FieldValue::fromInt(42);
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Int), store.binding());
        auto *spinBox = qobject_cast<QSpinBox *>(control);
        QVERIFY(spinBox != nullptr);
        QCOMPARE(spinBox->value(), 42);

        spinBox->setValue(7);
        QCOMPARE(store.value.asInt(), std::optional<std::int64_t>(7));
        delete control;
    }

    void intControlUsesSchemaMinMax() {
        BindingStore store;
        store.value = FieldValue::fromInt(42);
        SettingsField field = makeField(SettingsFieldType::Int);
        field.minInt = 0;
        field.maxInt = 100;
        auto *control = FieldControlFactory::createControl(field, store.binding());
        auto *spinBox = qobject_cast<QSpinBox *>(control);
        QVERIFY(spinBox != nullptr);
        QCOMPARE(spinBox->minimum(), 0);
        QCOMPARE(spinBox->maximum(), 100);
        QCOMPARE(spinBox->value(), 42);
        delete control;
    }

    void intControlFallsBackToFullRangeWithoutSchemaMinMax() {
        BindingStore store;
        store.value = FieldValue::fromInt(42);
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Int), store.binding());
        auto *spinBox = qobject_cast<QSpinBox *>(control);
        QVERIFY(spinBox != nullptr);
        QCOMPARE(spinBox->minimum(), std::numeric_limits<int>::min());
        QCOMPARE(spinBox->maximum(), std::numeric_limits<int>::max());
        delete control;
    }

    void floatControlReflectsAndWritesBack() {
        BindingStore store;
        store.value = FieldValue::fromFloat(1.5);
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Float), store.binding());
        auto *spinBox = qobject_cast<QDoubleSpinBox *>(control);
        QVERIFY(spinBox != nullptr);
        QCOMPARE(spinBox->value(), 1.5);

        spinBox->setValue(2.25);
        QCOMPARE(store.value.asFloat(), std::optional<double>(2.25));
        delete control;
    }

    void floatControlUsesSchemaMinMax() {
        BindingStore store;
        store.value = FieldValue::fromFloat(0.5);
        SettingsField field = makeField(SettingsFieldType::Float);
        field.minFloat = 0.0;
        field.maxFloat = 1.0;
        auto *control = FieldControlFactory::createControl(field, store.binding());
        auto *spinBox = qobject_cast<QDoubleSpinBox *>(control);
        QVERIFY(spinBox != nullptr);
        QCOMPARE(spinBox->minimum(), 0.0);
        QCOMPARE(spinBox->maximum(), 1.0);
        QCOMPARE(spinBox->value(), 0.5);
        delete control;
    }

    void floatControlFallsBackWithoutSchemaMinMax() {
        BindingStore store;
        store.value = FieldValue::fromFloat(1.5);
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Float), store.binding());
        auto *spinBox = qobject_cast<QDoubleSpinBox *>(control);
        QVERIFY(spinBox != nullptr);
        QCOMPARE(spinBox->minimum(), -1.0e9);
        QCOMPARE(spinBox->maximum(), 1.0e9);
        delete control;
    }

    void stringControlReflectsAndWritesBack() {
        BindingStore store;
        store.value = FieldValue::fromString(std::string("hello"));
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::String), store.binding());
        auto *lineEdit = qobject_cast<QLineEdit *>(control);
        QVERIFY(lineEdit != nullptr);
        QCOMPARE(lineEdit->text(), QString("hello"));

        lineEdit->setText("world");
        QCOMPARE(store.value.asString(), std::optional<std::string>("world"));
        delete control;
    }

    void enumControlUsesGuessedOptionsForKnownKeys() {
        BindingStore store;
        store.value = FieldValue::fromEnum("Info");
        auto *control = FieldControlFactory::createControl(
            makeField(SettingsFieldType::Enum, "app.log_level"), store.binding());
        auto *comboBox = qobject_cast<QComboBox *>(control);
        QVERIFY(comboBox != nullptr);
        QCOMPARE(comboBox->count(), 6); // Off, Error, Warn, Info, Debug, Trace
        QCOMPARE(comboBox->currentText(), QString("Info"));

        comboBox->setCurrentText("Debug");
        QCOMPARE(store.value.asEnum(), std::optional<std::string>("Debug"));
        delete control;
    }

    void enumControlFallsBackToCurrentValueForUnknownKeys() {
        BindingStore store;
        store.value = FieldValue::fromEnum("Custom");
        auto *control = FieldControlFactory::createControl(
            makeField(SettingsFieldType::Enum, "misc.unknown"), store.binding());
        auto *comboBox = qobject_cast<QComboBox *>(control);
        QVERIFY(comboBox != nullptr);
        QCOMPARE(comboBox->count(), 1);
        QCOMPARE(comboBox->currentText(), QString("Custom"));
        delete control;
    }

    void arrayControlEditsElementsPreservingKinds() {
        BindingStore store;
        store.value = FieldValue::fromArray({FieldValue::fromInt(1), FieldValue::fromFloat(2.5)});
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Array), store.binding());
        QVERIFY(control != nullptr);
        auto spinBoxes = control->findChildren<QDoubleSpinBox *>();
        QCOMPARE(spinBoxes.size(), 2);
        QCOMPARE(spinBoxes[0]->value(), 1.0);
        QCOMPARE(spinBoxes[1]->value(), 2.5);

        spinBoxes[1]->setValue(3.5);
        auto written = store.value.asArray();
        QVERIFY(written.has_value());
        QCOMPARE(written->size(), static_cast<size_t>(2));
        // 編集していない要素の型と値は保持される
        QCOMPARE((*written)[0].asInt(), std::optional<std::int64_t>(1));
        QCOMPARE((*written)[1].asFloat(), std::optional<double>(3.5));
        delete control;
    }

    void unsupportedArrayShowsDisabledPlaceholder() {
        BindingStore store;
        store.value = FieldValue::fromArray({FieldValue::fromString(std::string("x"))});
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Array), store.binding());
        auto *lineEdit = qobject_cast<QLineEdit *>(control);
        QVERIFY(lineEdit != nullptr);
        QVERIFY(!lineEdit->isEnabled());
        QCOMPARE(lineEdit->text(), QString("Unsupported array"));
        delete control;
    }

    void mapControlShowsReadOnlySummary() {
        BindingStore store;
        FieldValue::Map map;
        map.emplace("name", FieldValue::fromString(std::string("abc")));
        map.emplace("x", FieldValue::fromInt(3));
        store.value = FieldValue::fromMap(map);
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Map), store.binding());
        auto *lineEdit = qobject_cast<QLineEdit *>(control);
        QVERIFY(lineEdit != nullptr);
        QVERIFY(!lineEdit->isEnabled());
        QCOMPARE(lineEdit->text(), QString("name: abc, x: 3"));
        delete control;
    }

    void assetRefNilShowsNoSelection() {
        BindingStore store;
        store.value = FieldValue::fromAssetRef(std::array<uint8_t, 16>{});
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::AssetRef), store.binding());
        QVERIFY(control != nullptr);
        auto *label = control->findChild<QLabel *>();
        QVERIFY(label != nullptr);
        QCOMPARE(label->text(), QString("(No asset selected)"));
        delete control;
    }

    void assetRefKnownAssetShowsNameAndAvailability() {
        BindingStore store;
        std::array<uint8_t, 16> id{};
        id[0] = 0x11;
        id[15] = 0x22;
        store.value = FieldValue::fromAssetRef(id);
        AssetEntry entry;
        entry.id = id;
        entry.name = "movie.mp4";
        entry.availability = 1; // Managed
        store.assets = {entry};

        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::AssetRef), store.binding());
        auto *label = control->findChild<QLabel *>();
        QVERIFY(label != nullptr);
        QCOMPARE(label->text(), QString("movie.mp4 (Managed)"));
        delete control;
    }

    void assetRefUnknownAssetShowsUnknown() {
        BindingStore store;
        std::array<uint8_t, 16> id{};
        id[0] = 0x33;
        store.value = FieldValue::fromAssetRef(id);
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::AssetRef), store.binding());
        auto *label = control->findChild<QLabel *>();
        QVERIFY(label != nullptr);
        QCOMPARE(label->text(), QString("Unknown asset"));
        delete control;
    }

    void clipSchemaOverloadCreatesSameKindOfControl() {
        BindingStore store;
        store.value = FieldValue::fromBool(false);
        ClipPropertySchema schema;
        schema.key = "test.flag";
        schema.category = "Test";
        schema.label = "Flag";
        schema.kindType = SettingsFieldType::Bool;
        auto *control = FieldControlFactory::createControl(schema, store.binding());
        QVERIFY(qobject_cast<QCheckBox *>(control) != nullptr);
        delete control;
    }

    void typeMismatchFallsBackToDefaultState() {
        // Bool フィールドに String 値が来ても、例外やクラッシュではなく
        // 未チェックのチェックボックスとして表示される (工場の縮退仕様)。
        BindingStore store;
        store.value = FieldValue::fromString(std::string("oops"));
        auto *control = FieldControlFactory::createControl(makeField(SettingsFieldType::Bool), store.binding());
        auto *checkBox = qobject_cast<QCheckBox *>(control);
        QVERIFY(checkBox != nullptr);
        QVERIFY(!checkBox->isChecked());
        delete control;
    }
};

QTEST_MAIN(TestFieldControlFactory)
#include "TestFieldControlFactory.moc"
