# プラグイン開発ガイド: スクリプト API リファレンス

## 概要

プラグインの振る舞いは Rhai スクリプトで実装します。このドキュメントでは、スクリプトの読み込まれ方と、スクリプトから呼び出せる API を解説します。

スクリプトには次の種類があります。

| 種類 | 置き場 | 呼ばれる場面 |
|------|--------|--------------|
| コンポーネントスクリプト | `components/` 配下（定義の `script` で指定） | 描画時に Scheduler が標準関数を呼ぶ |
| シェーダ変換スクリプト | `shaders/` 配下（定義の `script` で指定） | compute シェーダの入力組み立て時に `build_inputs(props)` が呼ばれる |
| アクションスクリプト | `actions/` 配下（定義の `script` で指定） | アクション実行時にエントリ関数が呼ばれる |

## 1. スクリプトのコンパイルと import

スクリプトは**ファイル単位**でコンパイルされます。他のファイルの関数は、明示的に `import` したものだけが見えます。ファイルが違えば同名・同引数の関数（`render_frame` など）をそれぞれ定義できます。同一ファイル内の同名・同引数の重複はコンパイルエラーで、引数の数が異なるオーバーロードは許されます。

```rhai
import "../components/corner_deform" as cd;

fn build_inputs(props) {
    let corners = cd::get_offsets(props.corner_deform);
    // ...
}
```

import パスの規則は次のとおりです。

- `./`・`../` で始まるパスと、接頭辞のないパスは、import するファイルからの相対パスです
- `/` で始まるパスは、プラグインルートからの相対パスです
- 拡張子は `.rhai` のみで、省略できます。それ以外の拡張子・ディレクトリ指定・`\` 区切りはエラーです
- 解決先は**自プラグインのディレクトリ内だけ**です。`../` やシンボリックリンクで外へ出る import、他プラグインへの import はエラーです
- 循環 import（自己 import を含む）はエラーで、解決中の連鎖がエラーに出ます
- 同じファイルを複数箇所から import しても、トップレベル文の評価はプラグイン単位で1回だけです。共有ヘルパーは関数だけを置く前提で、トップレベル変数は全呼び出しで共有されます

## 2. コンポーネントスクリプトと標準関数

コンポーネントが capability を宣言すると、Scheduler が対応する標準関数を `(ctx, props)` の 2 引数で呼び出します（capability と標準関数の対応は [コンポーネント定義リファレンス](components.md) を参照）。

標準プラグインの `components/video_source.rhai`（`std:video_source` コンポーネント、`render_frame`）:

```rhai
fn source_time(ctx, props) {
    ctx.clip_time() + props[":#media"].source_offset.to_float() / ctx.tps()
}

fn prefetch(ctx, props) {
    ctx.get_texture(props[":#media"].source, source_time(ctx, props));
}

fn render_frame(ctx, props) {
    let tex = ctx.get_texture(props[":#media"].source, source_time(ctx, props));
    let transform = props["transform"];
    ctx.render_texture(tex, transform.as_mat4());
}
```

素材側の標準関数（`prefetch`、`handle_file_drop`）も、video_source コンポーネントの `components/video_source.rhai` に定義されています。image_source コンポーネント（`std:image_source`）は `components/image_source.rhai` に自分の `render_frame`（素材時刻 0 固定）と `handle_file_drop` を持ち、ドロップ時の初期プロパティ構築だけ共通ヘルパー `components/source_drop.rhai` を import して video_source と共有します。クリップ長を素材に合わせる処理は video_source 側だけにあります。`handle_file_drop` だけは呼び出し規約が異なり、引数はファイルドロップ用コンテキスト（FileDropContext）1 つで、戻り値は初期プロパティのマップです。コンテキストからは `ctx.path`（パス）、`ctx.asset_ref`（登録済みアセットへの参照）、`ctx.dropped`（素材の寸法・`Size`、取れなければ `()`）、`ctx.canvas`（ドロップ先タイムラインの解像度・`Size`）、`ctx.duration`（素材の長さ・秒、取れなければ `()`）、配置設定 `ctx.fit_to_screen` が参照でき、`ctx.set_clip_duration(seconds)` でクリップ長を指定できます。`Size` は `width` / `height`（整数ピクセル）を持つ構造体です。詳細は [プロパティのファイルドロップ設計](../architecture/property-drop-target.md) を参照してください。

### 2.1 引数

- `ctx`: 描画コンテキスト（RenderContext、第 3 節）。描画はこのオブジェクトへのメソッド呼び出しで行います
- `props`: そのコンポーネントから見えるプロパティへのアクセス口。マップではなく、キーアクセスのたびに値が解決されます。キーの形式は参照先で決まります（自プロパティは `:#` 形式、依存は宣言名）

`props` で参照できるのは、自コンポーネントのプロパティと、`[[requires]]` で宣言した依存先コンポーネントのプロパティだけです。他コンポーネントの値が必要な場合は `[[requires]]` で依存を宣言してください（[コンポーネント定義リファレンス](components.md) 第 4.1 節）。上の例の `transform` は、video_source コンポーネントが transform コンポーネントへの依存を `name = "transform"` で宣言しているために見えています。

- 自コンポーネントのプロパティは、`props[":#media"]` のように `:#` を付けた形式でのみ参照できます。自プロパティを裸の名前で引くと、`:#` 形式へ誘導するエラーになります
- 依存は、`props["transform"]` のように宣言名（裸の名前）で参照します
- 宣言していない名前へアクセスすると、キー名を含むエラーになります
- 任意依存が満たされていない場合、その名前へのアクセスは `()` を返します。`props.has("name")` で有無を確認できます（満たされていれば `true`、任意依存が満たされていなければ `false`。プロパティを持たないコンポーネントへの依存は、参照できる値は無くても `true` です）。自プロパティの有無は `props.has(":#media")` のように `:#` 形式で確認します

### 2.2 props の値の型変換

プロパティ値は、アクセス時に Rhai の値に変換されて返されます。

| プロパティの型 | Rhai での表現 |
|----------------|---------------|
| `bool` | bool |
| `int` | 整数（i64） |
| `float` | 小数（f64） |
| `string` / `enum` | 文字列 |
| `filepath` | 文字列の配列 |
| `asset-ref` | 不透明な `AssetRef` 値（文字列ではありません。そのまま `ctx.get_texture` へ渡します。未設定は nil UUID） |
| `color` | `r`, `g`, `b`, `a` をキーに持つマップ |
| `array` | 配列 |
| `map` / `group` | マップ（キーはメンバー名） |

## 3. 描画コンテキスト（RenderContext）

コンポーネントスクリプトの `ctx` は描画専用コンテキストです。次のメソッドが使えます。`get_texture` はマニフェストの `media` 権限を宣言したプラグインでのみ使えます（[概要](overview.md) 第 3 節）。

| メソッド | 戻り値 | 説明 |
|----------|--------|------|
| `ctx.get_texture(asset_ref, start_seconds)` | 整数 | アセット参照（`AssetRef` 値）と素材時刻（秒）を指定してテクスチャ ID を取得します。先読み幅は既定の 1 秒です。参照が未設定・未解決の場合や、未読み込み・フレーム未到着の場合は `-1` |
| `ctx.get_texture(asset_ref, start_seconds, lookahead_seconds)` | 整数 | 先読み幅（秒）を明示する形式 |
| `ctx.render_texture(tex, mat4)` | ― | テクスチャを変換行列つきで描画します |
| `ctx.render_texture(tex, x, y, width, height)` | ― | テクスチャを指定位置・サイズで描画します |
| `ctx.set_transform(mat4)` | ― | ベース変換を置き換えます |
| `ctx.apply_transform(mat4)` | ― | ベース変換に行列を乗算します |
| `ctx.clip_time()` | 小数 | このクリップのクリップ内時刻（秒） |
| `ctx.tps()` | 小数 | タイムラインの ticks per second |

テクスチャ ID が `-1` の場合や、対象の映像の寸法が未確定の場合、`render_texture` は何も描画しません。未読み込みのアセットを `get_texture` に渡すと読み込みが要求され、その場では `-1` が返ります。

どのアセットを素材時刻何秒で読むかは、コンポーネント側の責務です。ホストはクリップ内時刻（`ctx.clip_time()`）と `ctx.tps()` を渡し、`asset-ref` 型プロパティの走査で解決した実パスを `get_texture` で引けるようにします。`source_offset` のような素材時刻への写像はスクリプトが自プロパティから計算します（上の `source_time` の例）。

### 3.1 変換行列（Mat4）

変換行列を作る方法は次のとおりです。

- マップに対する `as_mat4()` メソッド: `position`, `rotation`, `scale` の各キーに 3 要素の数値配列を持つマップから変換行列を生成します。transform コンポーネントの `transform` プロパティはこの形式です
- 関数 `mat4_trs(position, rotation, scale)`: 3 つの引数はいずれも 3 要素の数値配列です
- 関数 `mat4_translation(x, y, z)` / `mat4_scale(x, y, z)` / `mat4_rotation(x, y, z)`: 1 要素だけの行列をスカラー 3 つから生成します

行列同士は `*` で合成できます。`A * B` は B を先に適用し、次に A を適用します。

```rhai
let m = mat4_translation(100.0, 50.0, 0.0) * mat4_rotation(0.0, 0.0, 45.0);
ctx.render_texture(tex, m);
```

いずれも、回転は**度単位**で XYZ オイラー角として解釈されます。要素数が 3 でない、数値でない、有限でない値を含む場合はエラーになります。

## 4. アクションコンテキスト（ActionContext）

アクションスクリプトとプラグイン共通スクリプトでは、描画用とは別のコンテキストが渡されます。エントリ関数は `ctx` の 1 引数で呼ばれます（標準プラグインの `actions/10-timeline.rhai`）。

```rhai
fn undo(ctx) {
    ctx.project.request_undo();
}
```

呼び出し文脈は次のメソッドで取得できます（値が無い場合は `()`）。

| メソッド | 説明 |
|----------|------|
| `ctx.timeline_id()` | 対象タイムライン ID |
| `ctx.tick()` | 再生位置または右クリック位置（tick） |
| `ctx.clip_ids()` | 対象クリップ ID 群 |
| `ctx.clips()` | 対象クリップの配置（`clip_id` / `position` / `duration` / `layer_id` のマップ配列） |
| `ctx.layer_id()` | 対象レイヤー ID |
| `ctx.parent_folder_id()` / `ctx.insert_index()` | レイヤー追加先の親フォルダーと挿入位置 |
| `ctx.name()` | GUI が入力した名前 |
| `ctx.asset_folder()` / `ctx.path()` / `ctx.dest_folder()` / `ctx.include_assets()` | アセットパネル操作の対象フォルダー、GUI が選択したパス・移動先、テンプレート保存の素材込み選択 |
| `ctx.host_asset_nav(kind)` | アセットパネルの表示移動（`"back"` / `"forward"` / `"up"` / `"toggle_view"`）を GUI へ依頼します |
| `ctx.host_zoom_by(factor)` / `ctx.host_toggle_playback()` | タイムラインのズーム倍率変更／再生・停止の切り替えを GUI へ依頼します |
| `ctx.host_add_clip_from_file(layer_id, position)` | ファイル選択ダイアログ経由のクリップ追加を GUI へ依頼します |
| `ctx.host_command(name)` | GUI ローカル操作を依頼します（名前の一覧は第 5.3 節） |
| `ctx.host_panel(panel_id, operation)` | パネル操作を依頼します（第 5.3 節） |
| `ctx.host_open_panel(panel_id)` | QML パネルを開きます |
| `ctx.actions(id)` | 他アクション（組み込み含む）を ID で実行し、戻り値を返します。再帰には深さ上限があります。権限チェックは直接実行と同じです |

### 4.1 ctx.project

プロジェクトへの書き込みは `ctx.project.request_*` 経由で行います。発行されたリクエストはスクリプト終了後にホストが回収し、サーバーへ送信され、サーバー側でコマンド実行と履歴記録が行われます。`ctx.network` は廃止されました。

| メソッド | 権限 | 説明 |
|----------|------|------|
| `ctx.project.request_undo()` | `history` | 対象タイムラインの Undo リクエストを発行します |
| `ctx.project.request_undo(timeline_id)` | `history` | タイムライン ID（整数）を明示する形式。負の値はエラーになります |
| `ctx.project.request_redo()` | `history` | 対象タイムラインの Redo リクエストを発行します |
| `ctx.project.request_redo(timeline_id)` | `history` | タイムライン ID（整数）を明示する形式。負の値はエラーになります |
| `ctx.project.request_clips_move(clips)` | `edit` | 複数クリップの移動リクエストを発行します |
| `ctx.project.request_clips_resize(clips)` | `edit` | 複数クリップのリサイズリクエストを発行します |
| `ctx.project.request_clips_split(clips)` | `edit` | 複数クリップの分割リクエストを発行します |
| `ctx.project.request_add_clip(layer_id, position, duration, kind_id, properties, drop_source_path)` | `edit` | 新しいクリップの追加リクエストを発行します |
| `ctx.project.request_add_layer(parent_folder_id, insert_index, name)` | `edit` | 新しいレイヤーの追加リクエストを発行します |
| `ctx.project.request_add_folder(parent_folder_id, insert_index, name)` | `edit` | 新しいフォルダーの追加リクエストを発行します |
| `ctx.project.request_set_shader_stack_property_value(clip_id, stack_index, key, value)` | `property_write` | シェーダスタックエントリの固有プロパティの値を設定するリクエストを発行します |
| `ctx.project.request_set_clip_shader_stack(clip_id, stack)` | `property_write` | クリップのシェーダスタックを丸ごと差し替えるリクエストを発行します |
| `ctx.project.request_set_timeline_resolution(width, height)` | `edit` | タイムラインの解像度を設定するリクエストを発行します。幅・高さは両方とも 0 より大きい必要があります |

`request_clips_move` の各要素は `#{clip_id, base_position, base_duration, new_position, new_duration, new_layer_id}`、`request_clips_resize` の各要素は `#{clip_id, left_edge, base_position, base_duration, new_position, new_duration}`、`request_clips_split` の各要素は `#{clip_id, base_position, base_duration, split_position}` のマップです。`split_position` は分割位置（絶対ティック）で、クリップの内側でなければサーバー側で拒否されます。`base_*` はクライアントが認識している現在値で、サーバー側のステールネス検出に使います。`request_add_clip` の `properties` はプロパティキー（`"std:video_source#media"` 形式）から値へのマップ、`drop_source_path` は unit（なし）か文字列です。`request_add_layer` / `request_add_folder` の `parent_folder_id` と `insert_index` は unit（なし）か整数です。`request_set_clip_shader_stack` の各要素は `#{shader_id, properties}` のマップで、`properties` は省略すると空になります。

### 4.2 ctx.assets

アセット操作は `ctx.assets.request_*` 経由で発行します（`edit` 権限が必要）。対象アセット・フォルダーは実行文脈（右クリック対象等）から引き継ぎ、スクリプトへ ID そのものは渡しません。

| メソッド | 説明 |
|----------|------|
| `ctx.assets.request_rename_asset(name)` / `request_remove_asset()` / `request_relink_asset(path)` / `request_convert_asset_to_managed()` | 対象アセットの改名・削除・付け替え・Managed 化 |
| `ctx.assets.request_find_missing_assets()` / `request_rescan_asset_tree()` | 欠落アセットの再発見検索（対象アセット／フォルダーがあればその範囲）、ツリー再スキャン |
| `ctx.assets.request_create_asset_folder(name)` / `request_rename_asset_folder(new_name)` / `request_move_asset_folder(dest_parent)` / `request_delete_asset_folder()` | 対象フォルダー配下への作成、改名、移動、削除 |
| `ctx.assets.request_save_clip_template(name, folder, include_assets)` | 選択クリップをテンプレートとして保存 |
| `ctx.assets.request_expand_clip_template(layer_id, position)` | 対象アセット（テンプレート）を展開 |

### 4.3 ctx.project.request_set_clip_property_value

マニフェストの `property_write` 権限を宣言したプラグインでのみ使えます。書き込み対象は自プラグインのコンポーネントが所有するプロパティに限られ、他プラグインのプロパティを書くには `cross_plugin` 権限も必要です（権限が無い場合はエラーになります）。旧 `ctx.set_property` の直接書き込みは廃止され、このリクエスト経由でのみ書けます。実際の適用・履歴記録・変更通知はサーバー側のコマンド実行で行います。

```rhai
ctx.project.request_set_clip_property_value(clip_id, "std:video_source#media/source_offset", 100);
```

- 第 1 引数: クリップ ID（整数）
- 第 2 引数: プロパティパス。正規形 `plugin:component#property/member` で書きます
- 第 3 引数: 設定する値

値は次の規則でプロパティの値型に正規化されます。

- bool / 整数 / 小数はそのまま対応する型になります
- 文字列は bool → 整数 → 小数の順に解釈を試み、すべて失敗した場合は文字列として扱われます
- 配列とマップは要素ごとに再帰的に変換されます

### 4.4 権限とゲート（まとめ）

書き込みはすべて `ctx.project.request_*` 経由で、読み取り・描画・`wasm_submit` は直接の API のままです。ゲートの表は次のとおりです。

| 権限 | 登録される `request_*` |
|------|------------------------|
| なし（`ctx.project` 自体は常時登録） | （なし） |
| `edit` | `request_clips_move` / `request_clips_resize` / `request_clips_split` / `request_add_clip` / `request_add_layer` / `request_add_folder` / `request_set_timeline_resolution` |
| `history` | `request_undo` / `request_redo` |
| `property_write` | `request_set_clip_property_value` / `request_set_shader_stack_property_value` / `request_set_clip_shader_stack` |
| `cross_plugin` | `property_write` 系の対象を他プラグインのプロパティまで広げます（`request_set_clip_property_value` と `request_add_clip` の発行時に所有者を検査します） |

構造変更系は `edit` 権限でゲートします。GUI の同じ操作と等価でサーバー側でコマンド実行・ステールネス検出・履歴記録を通るとはいえ、プロジェクトの形を変える操作なので無宣言では使えません。`request_*` はスクリプト内では検証（パスの構文、ID の符号、値の型変換）だけを行い、クリップやレイヤーの存在、スキーマ、ステールネスはサーバー側のコマンド実行で検証されます。失敗したコマンドはサーバー側で拒否され、クライアントには `CommandRejected` などで通知されます。

実行の流れは次のとおりです。

1. スクリプトが `ctx.project.request_*` を呼ぶと、リクエストはコンテキスト内のパケット列に積まれます
2. スクリプト終了後、ホストがパケットを回収してサーバーへ送信します
3. サーバーは `Request::Command` / `Undo` / `Redo` として受け取り、コマンド実行と履歴記録を行って他のクライアントへ同期します

## 5. 設定とツールバーの定義

### 5.1 settings.toml

プラグインが提供する設定項目を `[[fields]]` で宣言します。形式はプロパティスキーマと同じです（[コンポーネント定義リファレンス](components.md) 第 5 節）。

```toml
[[fields]]
key = "test_int"
category = []
label = "Test Int"
default = 0
kind = { type = "int", min = 0, max = 100 }
scope = "user_only"
```

- `key` にはプラグイン ID が補われ、`std:test_int` のような名前空間付き ID になります
- `scope` は必須です。`user_only`（ユーザー層のみ）／`project_only`（クライアント側 project 層のみ）／`overridable`（どの層でも設定可）のいずれかを宣言します
- 設定値はクライアント側だけに保存されます。ユーザー層はクライアント設定ファイル、project 層はサーバーから届くプロジェクト ID ごとに分けたクライアント設定配下のファイルです。プロジェクトフォルダやサーバーには保存されません
- プラグインが読み込まれる前に設定ファイルに書かれていた値は保持され、プラグインの読み込み後に適用されます

### 5.2 actions/ と panels

アクションは `actions/` 配下の TOML ファイルに `[[actions]]` として宣言します（clips / components と同じ方式）。ファイルはファイル名順に読まれ、1 ファイルに何件書いても構いません。登録順（ファイル名順、ファイル内は宣言順）が配置の既定表示順になります。スクリプトは定義ファイルと同名の `.rhai` に関数としてまとめます（例: `actions/timeline.toml` + `actions/timeline.rhai`）。ツールバー・コンテキストメニュー・キー入力は、すべて同じアクション実行経路を通ります。実行場所は常にクライアントです。

```toml
# actions/timeline.toml
[[actions]]
id = "undo"
label = "Undo"
tooltip = "Undo"
placements = ["timeline_toolbar"]
default_key = "Ctrl+Z"
```

```rhai
// actions/timeline.rhai
fn undo(ctx) {
    ctx.project.request_undo();
}
```

```toml
[[actions]]
id = "about"
label = "About"
action_type = "open_panel"
panel = "about"
placements = ["timeline_context"]
```

| フィールド | 型 | 必須 | 説明 |
|------------|------|------|------|
| `id` | 文字列 | ○ | アクションのローカル ID（名前空間付き ID になります） |
| `label` | 文字列 | ○ | 表示ラベル |
| `action_type` | 文字列 | ― | `"run_script"`（既定）または `"open_panel"` |
| `entry` | 文字列 | ― | 呼ぶ関数名。省略時はローカル ID と同名 |
| `script` | 文字列 | ― | エントリ関数を持つスクリプト。省略時は定義ファイルと同名の `.rhai`。明示する場合はプラグインルートからの相対パス。同一プラグイン内の他 `.rhai` の関数は共通スクリプトとして呼べます |
| `panel` | 文字列 | open_panel 時 ○ | 開くパネルのローカル ID |
| `placements` | 配列 | ○ | 配置先。要素は文字列省略形 `"timeline_toolbar"`（無条件）か、`{ where = "timeline_context", when = "#clip" }` のテーブル形。`where` は `timeline_toolbar` / `timeline_context` / `assets_context`（アセットパネル右クリック）/ `assets_nav`（アセットパネル ナビゲーションバー）/ `menu`（メニューバー。下記）のいずれか。省略はエラー。空配列 `[]` はキー割り当て専用で、どこにも表示されません |
| `default_key` | 文字列 | ― | 既定キー（例: `"Ctrl+Z"`, `"S"`, `"Space"`） |
| `args` | 配列 | ― | GUI から受け取る引数の宣言（下記）。出す側に無い引数名は読み込みエラーにせず診断に表示 |
| `category` | 文字列 | ― | 階層カテゴリ（スラッシュ区切りパス。例: `"Timeline/Clip"`）。設定画面のツリー表示に使います。id とは独立で、省略時は定義ファイル名から自動決定します（下記） |
| `tooltip` | 文字列 | ― | ツールチップ。省略時は空 |
| `icon` | 文字列 | ― | アイコンのパス（任意）。SVG はテーマ色で tint されます。未指定ならテキストのみ表示 |

`when` は右クリック対象のタグに対する条件式で、偽のときその配置では表示されません（キー割り当てには適用されません）。式は `#タグ` を原子とし、`AND` / `OR` / `NOT` / 括弧が書けます（asset_candidate の `when` と同じパーサ）。タグは素の文字列で、語彙は開いています。プラグインは自由に新しいタグを書けますが、GUI がそのタグを事実として渡さない限り条件は真になりません。未知タグの警告やエラーはありません（タイプミスは静かに残ります）。タグと引数の語彙は出す側が申告します。GUI は起動時に「出せるタグ」と「渡せる arg」を gui-lib の語彙レジストリへ申告し（C++ 側の正は `gui/src/ActionVocab.h` の定数で、そこから登録します）、診断と表示フィルタはレジストリを見て判定します。将来プラグインが独自のタグ／arg を申告する入り口も同じ登録 API です（申告元 `source` で区別します）。GUI が現在申告するタグは次の通りです。

| タグ | 意味 |
|------|------|
| `#clip` | タイムライン上のクリップが対象 |
| `#layer` | タイムラインのレイヤー行が対象 |
| `#folder` | フォルダー（タイムラインのフォルダー行／アセットフォルダー）が対象 |
| `#asset` | アセットパネルのアセットが対象 |
| `#empty` | 特定の対象が無い（空き領域） |

同じ `where` の要素を複数書いた場合は、いずれかの条件が真なら表示されます。配置の並び順（レイアウト設定）とは直交し、`when` は表示可否のフィルタとしてだけ働きます。

不正なアクション（placements 省略・未知の配置・不正な `when` 式・スクリプト欠落・コンパイル失敗・entry 関数不在など）は、そのアクションだけが無効化され、エラーとして通知されます。プラグイン全体は読み込まれます。未知の引数名は無効化の対象ではなく、出す側に無いものとして診断に表示され、その引数を宣言したアクションは文脈表示から外れます。

`category` を省略した場合、定義ファイル名から自動決定されます。番号プレフィックス（`10-timeline.toml` の `10-`）を外し、`-` / `_` を空白に変えて各語の先頭を大文字にしたものがカテゴリです（`10-timeline.toml` → `"Timeline"`、`30-assets.toml` → `"Assets"`）。明示指定が自動決定より優先されます。空のセグメント（`"Timeline//Clip"` 等）はエラーです。

エントリ関数は `fn name(ctx)` と `fn name(ctx, arg)` の両方が書けます（両方あれば引数付きが優先されます）。第2引数 `arg` は GUI が渡す対象で、`arg.clip` のようにプロパティ形式で読みます。渡されなかった引数は unit（`()`）になり、アクセスしても落ちません。

| 引数 | 型 | 意味 |
|------|------|------|
| `arg.clip` | 整数 | 対象クリップ ID（複数対象の先頭） |
| `arg.clips` | 配列 | 対象クリップ ID の配列 |
| `arg.layer` | 整数 | 対象レイヤー ID |
| `arg.asset` | AssetRef | 対象アセット参照（型のまま渡ります） |
| `arg.folder` | 文字列 | 対象アセットフォルダー（プロジェクト相対パス） |
| `arg.time` | 整数 | 対象時刻（tick。右クリック位置または再生位置） |

`args = ["clip", "time"]` のように宣言すると、宣言した引数を GUI が渡せない文脈では、そのアクションは placements 経由の表示（右クリックメニュー）から外れます。ツールバー等の常設表示ではフィルタされません。宣言が無ければ引数不要として従来通り表示されます。

呼び出し経路は `ctx.trigger` で読めます。値は `"toolbar"`（ツールバー／アセットナビバー）/ `"context_menu"`（右クリックメニュー）/ `"keybinding"`（キー割り当て）/ `"menu"`（メニューバー）/ `"drop"`（ドロップ）/ `"script"`（`ctx.actions` 経由の入れ子呼び出し）です。キーバインド経由では引数は空で、`arg` の全プロパティが unit になります（選択状態からの補完はしません）。キーバインド自体は `args` 宣言があっても無効化されません。スクリプト側で `ctx.trigger` と unit 判定により分岐してください。

アクションのユーザー変更は、設定キー `core:actions.overrides` に1アクション単位で統合されています（旧 `core:actions.keybindings` / `core:actions.placements` は廃止）。定義側がデフォルトで、上書きテーブルのフィールド単位で置き換えます。User / Project 層ごとに保存でき、Project が User を上書きします（層単位でマップ全体が置き換わります）。解決は参照時で、設定変更は即時反映されます。

| フィールド | 型 | 意味 |
|------------|------|------|
| `key` | 文字列 | キーバインド上書き。空文字列で割り当て解除 |
| `placements` | 配列またはテーブル | 配置上書き（下記） |
| `category` | 文字列 | 階層カテゴリの上書き |
| `label` | 文字列 | 表示ラベルの上書き |
| `icon` | 文字列 | アイコンパスの上書き。空文字列でアイコンなし |

```toml
# settings.toml（ユーザー層／プロジェクト層）
"core:actions.overrides" = { "std:clip_split" = { key = "Ctrl+Shift+S", label = "Cut", placements = { add = ["timeline_toolbar"] } }, "std:undo" = { placements = [] } }
```

`placements` の要素形式は定義側と同じで、文字列省略形と `{ where, when, menu, group }` テーブル形の両方が書けます。値が配列の場合は完全置換です（空配列は「どこにも出さない」）。値がテーブルの場合は、定義側 placements へのパッチとして適用されます。完全置換は定義側の `when` 条件式も捨てるため、配置を足したり外したりするだけならパッチ形式を使ってください。

パッチのキーは `add` / `remove` / `set` で、併用できます。適用順序は `remove` → `set` → `add` です。`remove` は `where` が一致する要素を全て外します（要素は配置名の文字列。メニュー配置は `"menu:file"` 形式でそのメニューだけ、`"menu"` でメニュー配置全部を外せます）。`set` / `add` の一致判定はメニュー配置ではメニュー id まで含みます。`set` は一致する要素を全て差し替え、無ければ追加します。`add` は同じ配置が既にあれば何もしません（既存の `when` を残すため。条件を変えたいときは `set` を使ってください）。

不正な上書き（未知のフィールド、未知の `where`、不正な `when` 式、型違い、未知のパッチキー）は、そのフィールドだけ無視されて定義側に戻り、理由がエラーとして表示されます。存在しないアクション ID への上書きは無視されますが、設定からは消えません。キー割り当ての競合や不正なキー表記もエラーとして表示され、黙って上書きされません。

配置の表示・並び順（レイアウト）は placement ごとの順序でありアクション単位ではないため、統合せず設定キー `core:actions.layout.<placement>`（表示するアクション ID の順序付きリスト）のままです。メニュー配置にはレイアウト設定は無く、登録順に並びます。

設定ダイアログの Actions タブでは、Layout（表示・並び順）、Actions（category ツリーから1アクションを選んで key / placements / category / label / icon を編集。上書き中の項目には `(overridden)` と表示され、項目ごと・全部をデフォルトへ戻せます）、Diagnostics（後述）の3つを編集・確認できます。placements の編集は置き場所の一覧から選ぶ形で、完全置換として保存されます。残っている配置の `when` 式とメニューの `group` は既存の実効ルールから引き継がれるため、UI 保存で条件式が静かに消えることはありません（パッチ形式は手書き設定でのみ作れます）。

### 5.3 menus/ とメニューバー

メニューバー階層は `menus/` 配下の TOML に `[[menus]]` として宣言します（actions と同じ方式、ファイル名順）。メニューは階層ツリーで、トップレベルもサブメニューも同じノードです。トップレベルはルート直下の子というだけで、std が定義する `file` / `edit` / `view` / `window` / `help` にも特別扱いはありません。プラグインもトップレベルメニューを作れます。id はスラッシュパスで自由な名前が使えますが、プラグイン横断で共有される名前空間のため、同じ id が衝突したら後から登録された方だけが無効化されてエラーとして通知されます。

同じ親を持つメニュー同士の並びは `weight` で決まります。省略時は 0 で、`asset_candidate` の weight と同じく大きい方が先に並び、同値の場合は定義順です。std のトップレベルは File=500、Edit=400、View=300、Window=200、Help=100 なので、その間に割り込む weight を指定できます。

```toml
# menus/menus.toml
[[menus]]
id = "tools"
label = "Tools"
weight = 450

[[menus]]
id = "tools/export"
label = "Export"
```

アクションは placements の `{ where = "menu", menu = "tools/export", group = "io" }` で入るメニューを指します。`group` は区切りグループで、グループが変わる境界に区切り線が引かれます。存在しないメニューを指すアクション、親メニューが無いサブメニューは、そのものだけ無効化されてエラーとして通知されます（全プラグイン読み込み後に解決されます）。`when` 条件と `args` 宣言の表示フィルタは文脈メニューと同じ規則で、メニューバーでは対象なし（`#empty`）として評価されます。placements 上書き（完全置換・パッチ）もメニュー項目に効きます。

ウィンドウ管理（レイアウト リセット、新規ウィンドウ）やプロジェクトを開く／保存、設定を開くといった GUI ローカル操作は、特別扱いせず std アクションとして定義され、`ctx.host_command("open_project")` のようなホスト効果で GUI へ依頼します。コマンド名は境界で型付き enum（`HostCommand`、9種）へ変換され、未知の名前はスクリプト実行時のエラーになります。macOS のネイティブメニューバーでの振る舞いは Qt 標準の `QMenuBar` に任せており、実機未確認です。

組み込みパネルはパネルレジストリで管理します。層分けは gui（Qt ウィジェットの実体と対応表）→ gui-lib（レジストリ本体、登録・解決）→ lib（`PanelDefinition` 等の定義型だけ）で、アクションと同じくクライアントだけの概念です（サーバー側には持ちません）。GUI が起動時に使えるパネル定義（安定 ID、label、icon、既定ドック位置、closable、既定表示）を gui-lib へ一方向に申告し、変化通知は `on_panels_changed` コールバック1本（`on_actions_changed` と同じ形）です。dock 作成、Window メニューのパネル項目（チェック状態付き）、レイアウト保存・復元はすべてレジストリと安定 ID（`core:preview` / `core:timeline` / `core:assets` / `core:clip_properties` / `core:debug_streams`）基準で、表示名や label 上書きに影響されません。Window メニューのパネル項目は std アクションの手書き列挙ではなくレジストリから自動生成されます。

スクリプトからパネルを操作するときは、`host_command` ではなく型付き要求 `ctx.host_panel("core:assets", "toggle")`（操作は `open` / `close` / `toggle`）を使います。

`ctx.host_command(name)` で依頼できる GUI ローカル操作は次の9種です。未知の名前はスクリプト実行時のエラーになります。

| 名前 | 操作 |
|------|------|
| `open_project` | プロジェクトを開く |
| `save_project` | プロジェクトを保存 |
| `save_project_as` | 名前を付けて保存 |
| `autosave_recovery` | オートセーブ復旧ダイアログ |
| `open_settings` | 設定ダイアログ |
| `reset_window_layout` | ウィンドウレイアウトのリセット |
| `new_window` | 新規ウィンドウ |
| `about` | About ダイアログ |
| `close_project` | プロジェクトを閉じて起動時選択へ戻る |

`ctx.host_panel(panel_id, operation)` の `panel_id` は安定 ID（`core:preview` / `core:timeline` / `core:assets` / `core:clip_properties` / `core:debug_streams`）で、`operation` は `open` / `close` / `toggle` です。不正な ID 形式や操作名はスクリプト実行時のエラーになります。

### 5.4 診断表示

設定ダイアログ Actions タブの Diagnostics では、文脈（空き／クリップ／レイヤー／フォルダー／アセット）を選んで、各アクションがどこに表示され、なぜ出ていないか（placements が空、上書きで除去、`when` が偽、宣言した args を渡せない、不正な上書きでフォールバック中、出す側が申告していないタグを含む `when`、出す側に無い宣言 arg、無効化されたアクションの理由）を一覧できます。診断は開いたときだけ計算され、実行時の警告は増えません。未知タグ・未知 arg の警告を出さない方針はそのままで、診断ビュー内でのみ表示されます。

QML パネルは manifest.toml の `[[panels]]` で宣言します。

```toml
[[panels]]
id = "about"
title = "About Esotereel"
qml = "panels/about.qml"
kind = "window"
# kind = "dock" の場合は dock_position = "left" | "right" | "top" | "bottom"（既定 right）
```

パネルは単一インスタンスで、再度開くと前面化されます。スクリプトと QML の橋渡しは現時点では開く/閉じるまでです。
