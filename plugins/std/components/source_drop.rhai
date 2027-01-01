// std:video_source / std:image_source 共通のドロップ初期プロパティ
// 自コンポーネントの media プロパティを相対形で参照
fn drop_properties(ctx) {
    let properties = #{
        ":#media": #{
            source: ctx.asset_ref,
        },
    };

    // 素材寸法が取れたら表示サイズ設定
    // fit_to_screen 時は縦横比維持でキャンバス内、それ以外は実ピクセル
    if ctx.dropped != () {
        let width = ctx.dropped.width.to_float();
        let height = ctx.dropped.height.to_float();
        if ctx.fit_to_screen {
            let scale_x = ctx.canvas.width.to_float() / width;
            let scale_y = ctx.canvas.height.to_float() / height;
            let scale = if scale_x < scale_y { scale_x } else { scale_y };
            width *= scale;
            height *= scale;
        }
        properties["std:transform#transform"] = #{
            scale: [width, height, 1.0],
        };
    }

    properties
}
