fn add_layer(ctx) {
    let name = ctx.name();
    if name == () {
        name = "Layer";
    }
    ctx.project.request_add_layer(ctx.parent_folder_id(), ctx.insert_index(), name);
}
