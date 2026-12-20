fn asset_folder_rename(ctx) {
    let name = ctx.name();
    if name == () {
        throw "asset_folder_rename requires a name";
    }
    ctx.assets.request_rename_asset_folder(name);
}
