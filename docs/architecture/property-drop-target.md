# プロパティのファイルドロップ設計

## 概要

ファイルドロップ時、GUI はパスを含む `AddClipFromFile` をサーバーへ送ります。サーバーはクリップ定義から `FileDropHandler` を持つコンポーネントを解決して `handle_file_drop(ctx)` を呼び出し、戻り値のプロパティを検証して初期値に適用します。`ctx` はパスだけでなく素材の寸法・長さと配置設定を持つコンテキストです（後述）。その後は通常の `AddClip` として処理します。

プロパティの初期値はプラグインが決め、検証・適用とクリップ作成はサーバーが担当します。プラグインは既存プロパティを直接変更しません。

## Handler の契約

Handler はプロパティ ID をキー、プロパティ値を値とする Rhai map を返します。キーはプロパティアドレスの正規形（`std:video_source#media`）で、Handler 自身のプロパティについては所有者を省略した相対形（`:#media`）でも書けます。値は `FieldValue` に変換可能な値で、グループ／マップの部分指定もできます。指定しなかったプロパティやメンバーはスキーマのデフォルト値を保ちます。

```rhai
fn handle_file_drop(ctx) {
    #{
        "std:video_source#media": #{
            source: ctx.asset_ref,
        },
    }
}
```

引数の `ctx`（FileDropContext）からは次が参照できます。素材の寸法・長さはサーバーがプローブして渡しますが、`media` 権限が無いプラグインやプローブに失敗した場合は `()` になります。

- `ctx.path`: ドロップされたファイルのパス
- `ctx.asset_ref`: 登録済みアセットへの参照（`AssetRef`）。`asset-ref` 型プロパティにはこちらを入れる
- `ctx.dropped`: 素材の寸法（`Size`、ピクセル）。取れなければ `()`
- `ctx.canvas`: ドロップ先タイムラインの解像度（`Size`、ピクセル）
- `ctx.duration`: 素材の長さ（秒）
- `ctx.fit_to_screen`: 配置設定 `clip.drop_fit_to_screen`（画面いっぱいに配置するか、素材のピクセル数で配置するか）
- `ctx.canvas`: ドロップ先タイムラインの解像度（`Size`、ピクセル）。新規タイムラインの初期解像度は設定 `clip.canvas_width` / `clip.canvas_height`（既定 1920×1080）から決まります

クリップの長さはプロパティではないため、戻り値のマップでは指定できません。代わりに `ctx.set_clip_duration(seconds)` で秒数を指定すると、サーバーがタイムラインの tps で tick に変換してクリップ長にします。指定しなかった場合はクライアントが送った長さのままです。標準の media ハンドラは、素材の長さが取れた場合にクリップ長を素材に合わせ、寸法が取れた場合に表示サイズ（`std:transform#transform` の `scale`）を設定に従ってセットします。

標準では video_source コンポーネントの定義で `file-drop-handler` を宣言し、`script` に対応するコンポーネントスクリプトを指定します。ソースメンバーは `asset-ref` 型で capability の宣言はなく、ドロップ時の書き込み先は Handler の戻り値のプロパティアドレスで決まります。描画時は video_source コンポーネントのスクリプトが `source` / `source_offset` を読んで素材時刻を計算し、`ctx.get_texture` を呼びます。本体は `asset-ref` 型プロパティの走査でアセット参照を検出して実パスへ解決します。

## サーバー側の検証

`Scheduler::file_drop_properties` は、コンポーネント階層内に Handler がちょうど一つあることを要求します。戻り値に含まれるプロパティ ID はクリップ定義で宣言済みでなければなりません。グループ／マップに未知のメンバーが含まれる場合や、戻り値の型がデフォルト値と合わない場合はエラーにします。空の戻り値も失敗として扱います。

これにより、`Droppable` のような書き込み先専用 capability は不要です。Handler が設定するプロパティと値を返すため、プラグインごとに異なる初期化ロジックを表現できます。

## 現在の制約

- `AddClipFromFile` はファイルパスをサーバーへ送ります。リモートクライアント向けには、参照登録（`RegisterAssetReference`）とアップロード（`BeginAssetUpload` 〜 `FinishAssetUpload`）のリクエストがあり、サーバー側でプロジェクトの `AssetRegistry` へ登録します。`add_clip` を伴う場合は登録後に同じ FileDropHandler でクリップを追加します。GUI からこれらを開始する導線はまだありません。
- `FieldValue::Color` や `FieldValue::Path` などの一部の値形式は、Rhai 戻り値との型変換を今後拡張する必要があります。
