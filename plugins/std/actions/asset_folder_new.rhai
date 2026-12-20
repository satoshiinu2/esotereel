fn asset_folder_new(ctx) {
    let name = ctx.name();
    if name == () {
        throw "asset_folder_new requires a name";
    }
    ctx.assets.request_create_asset_folder(name);
}
