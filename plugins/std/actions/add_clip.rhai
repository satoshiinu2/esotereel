fn add_clip(ctx) {
    let layer_id = ctx.layer_id();
    let tick = ctx.tick();
    if layer_id == () || tick == () {
        throw "add_clip requires a layer and a position";
    }
    ctx.host_add_clip_from_file(layer_id, tick);
}
