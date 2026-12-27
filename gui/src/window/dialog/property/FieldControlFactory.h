#pragma once

#include <QString>
#include <QVector>
#include <QWidget>
#include <array>
#include <cstdint>
#include <functional>
#include <optional>

#include "ffi/SettingsFiles.h"
#include "ffi/Assets.h"
#include "ffi/project/ClipProperty.h"

class QLabel;

namespace esotereel::window::widget {

// 値の読み書きの抽象化。Settings は SettingsFiles::getValue/setValue、
// Clip プロパティは ClipProperty::getValue/setValue（変換込み）へ束縛
// Factory は保存先を知らない
struct FieldBinding {
    std::function<esotereel::FieldValue()> getValue;
    std::function<void(const esotereel::FieldValue &)> setValue;
    // AssetRef 型用（任意）。同期済み一覧の取得とファイルからの新規登録
    // 未設定時（設定ダイアログ等）は空一覧、登録ボタンなし
    std::function<QVector<esotereel::AssetEntry>()> listAssets;
    std::function<std::optional<std::array<uint8_t, 16>>(const QString &path)> registerAssetFile;
};

// AssetRef 型フィールドのエディタ。現在の参照先（名前と状態）を表示し、
// ボタンでピッカーを開く。値の再読み込みは refreshFromBinding()。
class AssetRefEditorWidget : public QWidget {
    Q_OBJECT
  public:
    AssetRefEditorWidget(const FieldBinding &binding, QWidget *parent = nullptr);

    void refreshFromBinding();

  private:
    void openPicker();

    FieldBinding binding_;
    QLabel *label_ = nullptr;
};

// SettingsDialog::createControlForField から切り出した「1フィールド分のコントロールを作る」部分。
// ラベルは含まない(呼び出し側がレイアウトに応じて自由に配置する)。
class FieldControlFactory {
  public:
    static QWidget *createControl(const SettingsField &field, const FieldBinding &binding);
    static QWidget *createControl(const ClipPropertySchema &field, const FieldBinding &binding);

  private:
    // TODO(schema): options 追加後はキー名推測を廃止（現状 schema に選択肢なし）
    static QStringList guessEnumOptions(const QString &key, const QString &currentValue);
};

} // namespace esotereel::window::widget
