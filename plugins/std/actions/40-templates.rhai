fn save_clip_template(ctx) {
    let name = ctx.name();
    let folder = ctx.asset_folder();
    let include_assets = ctx.include_assets();
    if name == () || folder == () || include_assets == () {
        throw "save_clip_template requires a name, a folder and include_assets";
    }
    ctx.assets.request_save_clip_template(name, folder, include_assets);
}

fn expand_clip_template(ctx) {
    let layer_id = ctx.layer_id();
    let tick = ctx.tick();
    if layer_id == () || tick == () {
        throw "expand_clip_template requires a layer and a position";
    }
    ctx.assets.request_expand_clip_template(layer_id, tick);
}
