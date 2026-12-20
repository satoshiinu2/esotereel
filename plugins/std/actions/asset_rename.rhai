fn asset_rename(ctx) {
    let name = ctx.name();
    if name == () {
        throw "asset_rename requires a name";
    }
    ctx.assets.request_rename_asset(name);
}
