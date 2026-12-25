fn asset_rename(ctx) {
    let name = ctx.name();
    if name == () {
        throw "asset_rename requires a name";
    }
    ctx.assets.request_rename_asset(name);
}

fn asset_remove(ctx) {
    ctx.assets.request_remove_asset();
}

fn asset_relink(ctx) {
    let path = ctx.path();
    if path == () {
        throw "asset_relink requires a path";
    }
    ctx.assets.request_relink_asset(path);
}

fn asset_convert_to_managed(ctx) {
    ctx.assets.request_convert_asset_to_managed();
}

fn assets_find_missing(ctx) {
    ctx.assets.request_find_missing_assets();
}

fn assets_rescan(ctx) {
    ctx.assets.request_rescan_asset_tree();
}

fn asset_folder_new(ctx) {
    let name = ctx.name();
    if name == () {
        throw "asset_folder_new requires a name";
    }
    ctx.assets.request_create_asset_folder(name);
}

fn asset_folder_rename(ctx) {
    let name = ctx.name();
    if name == () {
        throw "asset_folder_rename requires a name";
    }
    ctx.assets.request_rename_asset_folder(name);
}

fn asset_folder_move(ctx) {
    let dest = ctx.dest_folder();
    if dest == () {
        throw "asset_folder_move requires a destination folder";
    }
    ctx.assets.request_move_asset_folder(dest);
}

fn asset_folder_delete(ctx) {
    ctx.assets.request_delete_asset_folder();
}

fn assets_back(ctx) {
    ctx.host_asset_nav("back");
}

fn assets_forward(ctx) {
    ctx.host_asset_nav("forward");
}

fn assets_up(ctx) {
    ctx.host_asset_nav("up");
}

fn assets_toggle_view(ctx) {
    ctx.host_asset_nav("toggle_view");
}
