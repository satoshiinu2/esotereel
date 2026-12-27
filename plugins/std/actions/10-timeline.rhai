fn undo(ctx) {
    ctx.project.request_undo();
}

fn redo(ctx) {
    ctx.project.request_redo();
}

fn add_layer(ctx) {
    let name = ctx.name();
    if name == () {
        name = "Layer";
    }
    ctx.project.request_add_layer(ctx.parent_folder_id(), ctx.insert_index(), name);
}

fn add_folder(ctx) {
    let name = ctx.name();
    if name == () {
        name = "Folder";
    }
    ctx.project.request_add_folder(ctx.parent_folder_id(), ctx.insert_index(), name);
}

fn add_clip(ctx, arg) {
    let layer_id = arg.layer;
    let tick = arg.time;
    if layer_id == () || tick == () {
        throw "add_clip requires a layer and a position";
    }
    ctx.host_add_clip_from_file(layer_id, tick);
}

fn clip_split(ctx, arg) {
    // キーバインド経由では arg が空なので ctx 側へフォールバックする。
    let tick = arg.time;
    if tick == () {
        tick = ctx.tick();
    }
    if tick == () {
        throw "clip_split requires a playhead position";
    }
    let entries = [];
    for clip in ctx.clips() {
        if tick > clip.position && tick < clip.position + clip.duration {
            entries.push(#{
                clip_id: clip.clip_id,
                base_position: clip.position,
                base_duration: clip.duration,
                split_position: tick,
            });
        }
    }
    if entries.len == 0 {
        throw "no selected clip contains the playhead";
    }
    ctx.project.request_clips_split(entries);
}
