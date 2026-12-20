fn asset_folder_move(ctx) {
    let dest = ctx.dest_folder();
    if dest == () {
        throw "asset_folder_move requires a destination folder";
    }
    ctx.assets.request_move_asset_folder(dest);
}
