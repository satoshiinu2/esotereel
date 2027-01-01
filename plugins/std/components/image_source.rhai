import "./source_drop" as drop;

fn render_frame(ctx, props) {
    // 静止画は素材時刻 0 のフレーム固定
    let tex = ctx.get_texture(props[":#media"].source, 0.0);
    let transform = props["transform"];
    ctx.render_texture(tex, transform.as_mat4());
}

fn handle_file_drop(ctx) {
    // クリップ長は既定長のまま
    drop::drop_properties(ctx)
}
