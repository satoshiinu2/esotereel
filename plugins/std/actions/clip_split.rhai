fn clip_split(ctx) {
    let tick = ctx.tick();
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
