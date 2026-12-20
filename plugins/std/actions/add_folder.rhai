fn add_folder(ctx) {
    let name = ctx.name();
    if name == () {
        name = "Folder";
    }
    ctx.project.request_add_folder(ctx.parent_folder_id(), ctx.insert_index(), name);
}
