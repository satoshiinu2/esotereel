import "./source_drop" as drop;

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
    ctx.render_texture(tex, transform.as_mat4());
}

fn handle_file_drop(ctx) {
    let properties = drop::drop_properties(ctx);

    // 素材の長さが取れたらクリップ長に合わせる
    if ctx.duration != () {
        ctx.set_clip_duration(ctx.duration);
    }

    properties
}

fn on_clip_move_observable(props, delta_ticks) {
    // 左エッジ変更（トリム・分割）へ source_offset 追従
    // 全体移動では呼ばれない。props の値に delta_ticks 加算して返す
    let current_offset = props[":#media"].source_offset;
    let new_offset = current_offset + delta_ticks;
    #{
        ":#media/source_offset": new_offset,
    }
}
