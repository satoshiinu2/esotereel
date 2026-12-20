fn expand_clip_template(ctx) {
    let layer_id = ctx.layer_id();
    let tick = ctx.tick();
    if layer_id == () || tick == () {
        throw "expand_clip_template requires a layer and a position";
    }
    ctx.assets.request_expand_clip_template(layer_id, tick);
}
