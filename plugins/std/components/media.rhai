// 素材時刻への写像はこのコンポーネントの仕事。クリップ内時刻に
// source_offset（tick）を加えて秒へ変換する。
fn source_time(ctx, props) {
    ctx.clip_time() + props[":#media"].source_offset.to_float() / ctx.tps()
}

fn prefetch(ctx, props) {
    ctx.get_texture(props[":#media"].source, source_time(ctx, props));
}

fn render_frame(ctx, props) {
    let tex = ctx.get_texture(props[":#media"].source, source_time(ctx, props));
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

    // 素材の長さが取れたらクリップ長に合わせる。
    if ctx.duration != () {
        ctx.set_clip_duration(ctx.duration);
    }

    properties
}

fn on_clip_move_observable(props, delta_ticks) {
    // クリップの移動・左エッジ変更に合わせて source_offset を追従させる。
    // props から自プロパティの source_offset を読み、delta_ticks を加算して返す。
    let current_offset = props[":#media"].source_offset;
    let new_offset = current_offset + delta_ticks;
    #{
        ":#media/source_offset": new_offset,
    }
}
