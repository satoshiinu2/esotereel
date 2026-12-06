fn prefetch(ctx, props) {
    // TODO
}

fn render_frame(ctx, props) {
    let tex = ctx.get_video_texture();
    let transform = props["transform"];
    ctx.render_video(tex, transform.as_mat4());
}

fn handle_file_drop(ctx) {
    let properties = #{
        "std:media#media": #{
            source: ctx.path,
        },
    };

    // 素材の寸法が取れたら表示サイズをセットする。
    // fit_to_screen 設定時は縦横比を保ってキャンバスに収め、
    // そうでなければ素材のピクセル数のまま配置する。
    if ctx.width != () && ctx.height != () {
        let width = ctx.width.to_float();
        let height = ctx.height.to_float();
        if ctx.fit_to_screen {
            let scale_x = ctx.canvas_width.to_float() / width;
            let scale_y = ctx.canvas_height.to_float() / height;
            let scale = if scale_x < scale_y { scale_x } else { scale_y };
            width *= scale;
            height *= scale;
        }
        properties["std:transform#transform"] = #{
            scale: [width, height, 1.0],
        };
    }

    // 素材の長さが取れたらクリップ長に合わせる。
    if ctx.duration != () {
        ctx.set_clip_duration(ctx.duration);
    }

    properties
}
