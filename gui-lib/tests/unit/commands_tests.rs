use super::*;
use esotereel_lib::project::{Resolution, TimelineConfig};

#[test]
fn move_rejects_the_entire_selection_before_enqueueing() {
    let mut project = Project::new();
    let timeline =
        project.insert_timeline(TimelineConfig::new(30.0, Resolution::new(1920, 1080)));
    let layers: Vec<_> = project
        .timeline_ref(timeline)
        .unwrap()
        .outline
        .iter_execution_order()
        .collect();
    let [first, last] = [layers[0], *layers.last().unwrap()].map(|layer| {
        project
            .new_clip_in_timeline(
                timeline,
                layer,
                0,
                30,
                NamespacedID::parse("std:video_source").unwrap(),
                Default::default(),
            )
            .unwrap()
    });
    let mut queue = CommandQueue::default();
    for (clips, delta) in [([first, last], 1), ([last, first], -1)] {
        assert!(matches!(
            queue.req_cmd_clip_move_mul(Some(&project), timeline, &clips, 0, 0, delta),
            Err(EsotereelError::InvalidLayerMove)
        ));
        assert!(queue.pending.is_empty());
    }
    assert!(matches!(
        queue.req_cmd_clip_move_mul(Some(&project), timeline, &[first, u64::MAX], 0, 0, 0),
        Err(EsotereelError::ClipNotFound(u64::MAX))
    ));
    assert!(queue.pending.is_empty());

    queue
        .req_cmd_clip_move_mul(Some(&project), timeline, &[first, last], 10, 0, 0)
        .unwrap();
    let Some(PendingRequest::Command((_, CommandRequest::ClipsMove { clips }))) =
        queue.pending.pop_front()
    else {
        panic!("expected a move command");
    };
    assert_eq!(clips.len(), 2);
    assert_eq!([clips[0].clip_id, clips[1].clip_id], [first, last]);
    assert!(clips.iter().all(|clip| clip.new_position == 10));
    assert!(queue.pending.is_empty());
}
