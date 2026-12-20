fn save_clip_template(ctx) {
    let name = ctx.name();
    let folder = ctx.asset_folder();
    let include_assets = ctx.include_assets();
    if name == () || folder == () || include_assets == () {
        throw "save_clip_template requires a name, a folder and include_assets";
    }
    ctx.assets.request_save_clip_template(name, folder, include_assets);
}
