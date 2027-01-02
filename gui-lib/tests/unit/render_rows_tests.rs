use super::*;
use esotereel_lib::project::Resolution;

#[test]
fn build_layer_rows_preserves_insertion_order() {
    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(60.0, Resolution::new(1920, 1080)));

    let five = project
        .insert_layer_in_timeline(timeline_id, None, None, "five".into())
        .unwrap();
    let one = project
        .insert_layer_in_timeline(timeline_id, None, None, "one".into())
        .unwrap();
    let three = project
        .insert_layer_in_timeline(timeline_id, None, None, "three".into())
        .unwrap();

    let rows = {
        let timeline = project.timeline_ref(timeline_id).unwrap();
        build_render_rows(
            Some(&project),
            timeline,
            &HashSet::new(),
            &HashSet::new(),
        )
    };

    let ids: Vec<u64> = rows
        .iter()
        .filter_map(|row| match row.kind {
            LayerRowKind::Layer(id) => Some(id),
            LayerRowKind::Folder(_) => None,
        })
        .collect();

    // デフォルト4レイヤーの後ろに、insert順のままfive, one, threeが続く
    assert_eq!(&ids[ids.len() - 3..], &[five, one, three]);
}
