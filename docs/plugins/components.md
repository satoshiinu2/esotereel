# プラグイン開発ガイド: コンポーネント定義リファレンス

## 概要

コンポーネントは、クリップの描画・振る舞いとプロパティを定義する部品です。`components/` ディレクトリ配下の TOML ファイルに `[[components]]` として宣言し、あわせて Rhai スクリプトで振る舞いを実装します。1 ファイルに複数のコンポーネントを書くこともできますが、標準プラグインでは再利用しやすいよう 1 ファイル 1 コンポーネントに分割しています。

標準プラグインの `components/video_source.toml`、`components/transform.toml`、`components/video.toml` を例に、各要素を解説します。

```toml
# components/video_source.toml
[[components]]
id = "video_source"
name = "Video Source"
capabilities = ["prefetchable", "file-drop-handler", "frame-provider", "clip-move-observable"]
editor = "video"
script = "video_source.rhai"
properties = [
  { key = "media", label = "Video Source",
    kind = { type = "group" },
    fields = [
      { key = "source", label = "Source", kind = { type = "asset-ref" }, default = "" },
      { key = "source_offset", label = "Source Offset", kind = { type = "int" }, default = 0 },
    ],
    default = { source = "", source_offset = 0 } },
]

[[components.requires]]
name = "transform"
required = true

# components/transform.toml
[[components]]
id = "transform"
name = "Transform"
editor = "transform"
properties = [
  { key = "transform", label = "Transform",
    kind = { type = "group" },
    fields = [
      { key = "position", label = "Position", kind = { type = "array", item_kind = { type = "float", step = 0.1 } }, default = [0.0, 0.0, 0.0] },
      { key = "rotation", label = "Rotation", kind = { type = "array", item_kind = { type = "float", step = 0.1 } }, default = [0.0, 0.0, 0.0] },
      { key = "scale", label = "Scale", kind = { type = "array", item_kind = { type = "float", step = 0.1 } }, default = [1.0, 1.0, 1.0] },
    ],
    default = { position = [0.0, 0.0, 0.0], rotation = [0.0, 0.0, 0.0], scale = [1.0, 1.0, 1.0] } },
]

# components/video.toml
[[components]]
id = "video"
name = "Video"

[[components.requires]]
name = "video_source"
required = true

[[components.requires]]
name = "transform"
required = true
```

## 1. コンポーネント定義のフィールド

| フィールド | 型 | 必須 | 説明 |
|------------|------|------|------|
| `id` | 文字列 | ○ | コンポーネントのローカル ID。名前空間付き ID は `<plugin_id>:<id>` になります |
| `name` | 文字列 | ○ | コンポーネントの表示名 |
| `capabilities` | 文字列の配列 | ― | このコンポーネントが提供する能力の一覧（第 2 節）。省略時は空 |
| `editor` | 文字列 | ― | GUI 側でこのコンポーネントの編集に使うエディタの識別子 |
| `script` | 文字列 | ― | このコンポーネント専用の Rhai スクリプト。`components/` ディレクトリからの相対パスで指定します。省略したコンポーネントはスクリプト実行の対象外になります（GUI 専用定義など） |
| `properties` | スキーマの配列 | ― | このコンポーネントが提供するプロパティスキーマ（第 5 節）。省略時は空 |
| `requires` | テーブルの配列 | ― | 他コンポーネントへの依存宣言（第 4.1 節）。省略時は空 |

## 2. capability（能力）

capability は「コンポーネントが何を提供できるか」の宣言です。本体（レンダラーや GUI）は、コンポーネントの ID ではなく capability を見て連携します。

標準の capability は次のとおりです。文字列は TOML に書く小文字 kebab-case 表記です。

| 文字列 | 意味 | 標準関数 | フックタイミング |
|--------|------|----------|------------------|
| `frame-provider` | 時刻に対応する映像フレームを供給する | `render_frame` | Evaluate |
| `audio-provider` | 音声データを供給する | `render_audio` | Evaluate |
| `timeline-positionable` | タイムライン上での位置・長さ編集を提供する | `get_timeline_position` | Process |
| `prefetchable` | データの先読みを提供する | `prefetch` | Prefetch |
| `keyframeable` | キーフレーム編集を提供する | `get_keyframes` | Process |
| `file-drop-handler` | ファイルドロップ時に初期プロパティを返す | `handle_file_drop` | Prepare |
| `clip-move-observable` | クリップの左エッジ変更（トリム・分割）を通知する。クリップ全体の移動では呼ばれない | `on_clip_move_observable` | ―（左エッジ変更時） |

- **標準関数がある capability を宣言した場合、スクリプトに対応する関数を実装する必要があります**。未実装だとスケジューラの呼び出しがエラーになり、そのクリップは描画されません
- `file-drop-handler` と `clip-move-observable` は Scheduler のフックではなく、それぞれファイルドロップ時・左エッジ変更時に専用経路から呼ばれます
- 上記以外の文字列は書けません。未知の capability 文字列を指定すると、コンポーネント定義の読み込み時にエラーになります

## 3. フックと実行順序

コンポーネントの標準関数は、フックタイミングの順序で実行されます。順序は `ComponentHook` の宣言順で固定です。

```
Prepare → Prefetch → Evaluate → Process → Finalize
```

現在の実装で標準関数が割り当てられているのは Prefetch（`prefetch`）、Evaluate（`render_frame`、`render_audio`）、Process（`get_timeline_position`、`get_keyframes`）です。Prepare と Finalize に対応する capability は現時点では存在しません。

描画時の実行は `Scheduler`（`lib/src/plugin/clip/component.rs`）が行います。

1. クリップ種別が宣言するコンポーネント列を、宣言順に実行対象コンポーネントの一覧とする（第 4 節）
2. コンポーネントごとに、スクリプトへ渡す `props` を構築する。`props` はサンドボックス化されており、自コンポーネントのプロパティ（`:#` 形式で参照）と、`[[requires]]` で宣言した依存先コンポーネントのプロパティ（依存先のローカル ID で参照）だけが解決できます（第 4.1 節）。兄弟コンポーネントのプロパティは、依存を宣言しない限り参照できません
3. capability をフックタイミング順に並べ替え、対応する標準関数を順に呼び出す

> **注意**: 現在の Scheduler は標準関数の戻り値を破棄します。描画結果は、後述する描画コンテキスト（`ctx`）へのメソッド呼び出しという副作用で返してください（[スクリプト API リファレンス](script-api.md)）。

## 4. コンポーネント構成の解決

どのコンポーネントでクリップ種別を構成するかは、クリップ種別側の `components` フィールドが宣言します（第 6 節）。各要素には、ローカル ID または `plugin:local` 形式の名前空間付き ID を書けます。実行時には、宣言された順序のままフラットな実行リストに展開されます。

- 同じコンポーネントが複数回書かれても、実行リストには 1 回だけ現れます（最初の出現位置が優先されます）
- 存在しないコンポーネントを書いた場合、解決時にエラーになります

`plugins/std` の例では、クリップ種別 `video` が `components = ["video_source", "transform", "video"]` を宣言します。`video` コンポーネントは自プロパティを持たず、描画スクリプトと `frame-provider` 能力を持ち、`[[requires]]` で video_source と transform に依存します。`transform` コンポーネント自体はスクリプトを持たず、GUI エディタ（`transform`）の宣言と変換プロパティを提供します。コンポーネントは特定のクリップ種別に属さない独立した部品なので、他のクリップ種別からも同じコンポーネントを構成に含めて再利用できます。

### 4.1 依存宣言（`[[requires]]`）

コンポーネントのスクリプトが他コンポーネントのプロパティを必要とする場合、`[[requires]]` で依存を宣言します。依存先は capability ではなくコンポーネント ID で直接指定します。

```toml
[[components.requires]]
name = "transform"
required = true
```

| フィールド | 型 | 必須 | 説明 |
|------------|------|------|------|
| `name` | 文字列 | ○ | 依存先コンポーネントの ID。同一プラグイン内ならローカル ID、他プラグインなら `plugin:local` 形式の名前空間付き ID を書きます。依存先の値は `props` でこのローカル ID で参照します。自コンポーネントのプロパティ名と重なるとエラーになります。requires 同士の重複もエラーです |
| `required` | 真偽値 | ― | 既定は `false`（任意依存）。`true` の場合、kind の構成に依存先が含まれなければ定義の解決時にエラーになります。任意依存が満たせない場合は、その名前へのアクセスが `()` を返します（`props.has()` で有無を確認できます） |

`props` で参照できるのは依存先コンポーネントのプロパティです。依存先がプロパティを1つだけ持つ場合はその値全体が、複数持つ場合はプロパティ名をキーとする Map が、`name` で参照できます。依存先がプロパティを持たない場合は、参照できる値はありません（必須依存の充足だけが意味を持ちます）。

## 5. プロパティスキーマ

`properties` の各要素はプロパティスキーマで、クリップのプロパティ（GUI で編集され、スクリプトに渡される値）の型と既定値を宣言します。設定項目（`settings.toml`）も同じスキーマ形式を使います。

| フィールド | 型 | 必須 | 説明 |
|------------|------|------|------|
| `key` | 文字列 | ○ | プロパティのローカル名。プロパティは「所有コンポーネントの名前空間付き ID + ローカル名」で識別され、正規形のアドレスは `std:video_source#media` のようになります（第 5.3 節）。`:` `#` `/` は使えません |
| `label` | 文字列 | ○ | GUI に表示するラベル |
| `kind` | テーブル | ○ | 値の型（第 5.1 節） |
| `category` | 文字列の配列 | ― | GUI での分類。省略時は空 |
| `default` | 任意の TOML 値 | ― | 既定値。省略した場合は `kind` から導出されます（第 5.2 節） |
| `capability` | 文字列 | ― | このプロパティ（グループの場合はそのメンバー）が提供する能力 |
| `fields` | スキーマの配列 | ― | `group` 型の場合の子フィールド定義 |

同じ一覧内での `key` の重複はエラーになります。

### 5.1 kind の型一覧

`kind` は `{ type = "...", ... }` 形式のテーブルで書きます。

| `type` | 追加パラメータ | 値の形式 | 備考 |
|--------|----------------|----------|------|
| `bool` | ― | 真偽値 | |
| `int` | `min`, `max`（任意） | 整数 | 範囲外の値はエラー |
| `float` | `step`（必須）, `min`, `max`（任意） | 小数 | 整数を書いても float として解釈されます |
| `string` | ― | 文字列 | |
| `enum` | `options`（必須） | 選択肢のうち 1 つ（文字列） | `options` が空だとエラー |
| `filepath` | `extensions`（任意） | 文字列、または文字列の配列 | ファイルパス。値はパスの集合として保持されます |
| `asset-ref` | ― | UUID 文字列（空文字列は未設定） | アセットレジストリへの参照。値は文字列ではなく `AssetRef` 型として保持され、スクリプトへも不透明な `AssetRef` 値として渡されます。未設定は nil UUID で表されます |
| `color` | ― | `"#RRGGBB"` または `"#RRGGBBAA"` 文字列 | |
| `array` | `item_kind`（必須） | 要素の配列 | `item_kind` には任意の kind を再帰的に書けます |
| `map` | `value_kind`（必須）, `known_keys`（任意） | キー → 値のテーブル | `known_keys` を指定すると、それ以外のキーは既定値の変換時に読み飛ばされます |
| `group` | `fields` | 子フィールドをまとめたテーブル | グループはフィールド宣言だけで構成されます。宣言されていないメンバーを含む値はエラーになります |

### 5.2 既定値の導出

`default` を省略した場合、`kind` から次のように導出されます。

| 型 | 導出される既定値 |
|----|------------------|
| `bool` | `false` |
| `int` / `float` | `0`（範囲に収まらない場合は最も近い境界値） |
| `enum` | `options` の先頭 |
| `string` / `filepath` | 空文字列 |
| `asset-ref` | 未設定（nil UUID） |
| `color` | `#FFFFFF` |
| `array` | 空の配列 |
| `map` | 空のテーブル |
| `group` | 各子フィールドの既定値を集めたテーブル |

### 5.3 プロパティと capability

capability はコンポーネント側で宣言するのが基本で、本体は ID のハードコードではなく capability から対象コンポーネントを解決します。素材ソースや素材時刻への写像のようにコンポーネント自身のプロパティで完結するものは、capability で本体へ知らせるのではなく、コンポーネントのスクリプトが自プロパティを読んで処理します。

`plugins/std` の例（コンポーネントは第 4 節のとおり video_source / transform に分かれています）:

- video_source コンポーネントはコンポーネント側で `frame-provider` 等を宣言し、プロパティ `media`（group）のメンバー `source`（`asset-ref` 型）と `source_offset`（`int` 型、tick 単位）には capability を宣言しません
- `render_frame` / `prefetch` は `props[":#media"].source` と `source_offset` を読み、`ctx.clip_time() + source_offset / ctx.tps()` で素材時刻を計算して `ctx.get_texture(source, 素材時刻)` を呼びます（[スクリプト API リファレンス](script-api.md) 第 3 節）
- image_source コンポーネント（`std:image_source`）は `source_offset` を持たず、`clip-move-observable` も宣言しません。スクリプトは `components/image_source.rhai` で、`render_frame` は静止画として `ctx.get_texture(source, 0.0)` と素材時刻 0 固定で取ります。ドロップ時の初期プロパティ構築は video_source と共通ヘルパー（`components/source_drop.rhai`）を import して共有します。目印 capability は使いません

アセット参照の検出は capability ではなく `asset-ref` 型のプロパティの走査で行われ、値はアセットレジストリ経由で実パスへ解決されます。`source` が未設定・未解決の場合、`get_texture` は `-1` を返し、そのクリップは描画されません。

#### プロパティアドレス

プロパティを一意に指す正規形は `plugin:component#property/member` です（例: `std:video_source#media/source`）。区切りの役割は次のとおりです。

- `:` — 名前空間付き ID（プラグイン:コンポーネント）の区切り
- `#` — その ID の中身（プロパティ）を指す
- `/` — プロパティ内のメンバー
- `.` — プラグイン名前空間内のサブモジュール用に予約されており、プロパティ記法では使いません

所有者が文脈から明らかな場所では、所有者部分を省略した相対形 `:#property/member` も使えます（先頭の `:` が所有者の省略＝self を明示します。例: file-drop ハンドラの戻り値で自コンポーネントのプロパティを指す場合）。スクリプトの `request_set_clip_property_value` などでは正規形を使います（[スクリプト API リファレンス](script-api.md)）。

## 6. クリップ定義（clips/*.toml）

クリップ種別は `clips/` 配下の TOML に `[[kinds]]` として宣言します。

```toml
[[kinds]]
id = "video"
render_script = "render_clip_video"
tags = ["media"]
components = ["video_source", "transform", "video"]

[[kinds.asset_candidate]]
when = ["video/*", "#has-video-stream"]
weight = 1

[[kinds.asset_candidate]]
when = ["#animated"]
weight = 2
```

| フィールド | 型 | 必須 | 説明 |
|------------|------|------|------|
| `id` | 文字列 | ○ | クリップ種別のローカル ID |
| `components` | 文字列の配列 | ― | この種別を構成するコンポーネントの ID 列（第 4 節）。宣言順に実行され、プロパティは全コンポーネント分が合成されます。省略時は空で、その種別には描画もプロパティも提供されません |
| `render_script` | 文字列 | ○ | スクリプト名を保持するフィールド（下記の注意を参照） |
| `tags` | 文字列の配列 | ― | 種別の分類タグ。省略時は空 |
| `[[kinds.asset_candidate]]` | テーブル配列 | ― | 素材から追加されるときのデフォルト判別ルール（下記）。複数書けます。省略した kind も存在でき、明示指定やユーザー選択では使えます |

`[[kinds.asset_candidate]]` の各ルール:

| フィールド | 型 | 必須 | 説明 |
|------------|------|------|------|
| `when` | 文字列の配列 | ― | 素材の事実に対する条件式の列。要素同士は OR です。省略時は空で、そのルールは当たりません |
| `weight` | 整数 | ― | このルールが当たったときの重み。省略時は 0 |

### 素材判別（`asset_candidate`）

ファイルドロップやアセットパネルからクリップを追加するとき、サーバーが素材を判別して種別を決めます。これは追加しやすくするためのデフォルト判別であって、kind の存在条件ではありません。`asset_candidate` を書いていない kind も普通に存在でき、明示指定やユーザー選択では選べます。

各ルールの `when` の各要素が1つの式で、要素同士は OR です。式の中では `AND` / `OR` / `NOT` / 括弧が書けます。原子は3種類です。

- mime: `video/*`、`image/gif`（判定はマジックバイト優先、次に拡張子表）
- 拡張子: `.png`
- probe 由来タグ: `#animated`（複数フレーム）、`#has-video-stream`（表紙画像と静止画を除く映像ストリーム）、`#has-audio-stream`

タグの語彙は本体が決めており、未知のタグは読み込み時にエラーになります。複数の kind のルールが同時に当たった場合は、kind ごとに当たったルールの `weight`（省略時 0）の最大値を比べ、大きい方が勝ちます。重みはファイル定義だけで決まり、原子の種類（mime・タグ・拡張子）による重み付けはありません。同点は設定 `core:media.kind_order` の並び順（kind ID の配列で、前に書いた方が優先。設定に無い kind は後ろ）、さらに同点なら登録順（ファイル名順、ファイル内は宣言順）で決まります。選択理由はサーバーログに出ます。

どのルールにも当たらない素材は、エラーで終わらせず、GUI がプロンプトで kind を選ばせます。候補は登録済みの全 kind で（`asset_candidate` の有無では絞りません）、選んだ kind の明示指定で追加を再送します。キャンセルすれば何も追加されません。黙って別の kind にはなりません。

```toml
# std:video（アニメ GIF 等は image/* と #animated の両方に当たるため、
# #animated ルールの weight を高くして video を優先する）
[[kinds.asset_candidate]]
when = ["video/*", "#has-video-stream"]
weight = 1

[[kinds.asset_candidate]]
when = ["#animated"]
weight = 2

# std:image（weight 省略 = 0）
[[kinds.asset_candidate]]
when = ["image/*", ".png", ".jpg"]

# 音声 kind の例
[[kinds.asset_candidate]]
when = ["audio/*", "#has-audio-stream AND (NOT #has-video-stream)"]
```

ユーザーは設定 `core:media.kind_overrides`（式 → kind ID の表）で判別を上書きできます。上書きは `weight` 競合の前に評価され、当たれば確定します。複数の上書きが当たった場合は `core:media.kind_order` の順、次に上書きの順で決まります。設定ダイアログでは表型は読み取り専用のため、当面は `settings.toml` に手書きします。

```toml
"core:media.kind_overrides" = { "image/gif AND #animated" = "std:image" }
"core:media.kind_order" = ["std:image", "std:video"]
```

> **注意**: 現在の実装では、描画はコンポーネントの capability に基づくスケジューラ経由で行われ、`render_script` は描画には使用されません。ただし TOML のフィールド自体は必須です。

プロパティはクリップ種別側には書きません。プロパティは各コンポーネントが自身のスキーマとして提供します。
