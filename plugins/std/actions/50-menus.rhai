fn open_project(ctx) {
    ctx.host_command("open_project");
}

fn save_project(ctx) {
    ctx.host_command("save_project");
}

fn save_project_as(ctx) {
    ctx.host_command("save_project_as");
}

fn autosave_recovery(ctx) {
    ctx.host_command("autosave_recovery");
}

fn open_settings(ctx) {
    ctx.host_command("open_settings");
}

fn toggle_preview_panel(ctx) {
    ctx.host_command("toggle_panel:preview");
}

fn toggle_timeline_panel(ctx) {
    ctx.host_command("toggle_panel:timeline");
}

fn toggle_assets_panel(ctx) {
    ctx.host_command("toggle_panel:assets");
}

fn toggle_clip_properties_panel(ctx) {
    ctx.host_command("toggle_panel:clip_properties");
}

fn toggle_debug_streams_panel(ctx) {
    ctx.host_command("toggle_panel:debug_streams");
}

fn reset_window_layout(ctx) {
    ctx.host_command("reset_window_layout");
}

fn new_window(ctx) {
    ctx.host_command("new_window");
}

fn about(ctx) {
    ctx.host_command("about");
}
