fn zoom_in(ctx) {
    ctx.host_zoom_by(1.1);
}

fn zoom_out(ctx) {
    ctx.host_zoom_by(0.9);
}

fn toggle_playback(ctx) {
    ctx.host_toggle_playback();
}
