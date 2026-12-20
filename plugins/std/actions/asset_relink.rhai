fn asset_relink(ctx) {
    let path = ctx.path();
    if path == () {
        throw "asset_relink requires a path";
    }
    ctx.assets.request_relink_asset(path);
}
