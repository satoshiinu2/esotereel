use super::{ClipDropMode, resolve_drop_mode};

#[test]
fn drop_mode_defaults_flip_at_project_boundary() {
    assert_eq!(
        resolve_drop_mode(true, false, false, false),
        ClipDropMode::Move
    );
    assert_eq!(
        resolve_drop_mode(false, false, false, false),
        ClipDropMode::Copy
    );
    assert_eq!(
        resolve_drop_mode(true, true, false, false),
        ClipDropMode::Copy
    );
    assert_eq!(
        resolve_drop_mode(false, false, true, false),
        ClipDropMode::Move
    );
    assert_eq!(
        resolve_drop_mode(true, false, false, true),
        ClipDropMode::Link
    );
    assert_eq!(
        resolve_drop_mode(false, true, true, true),
        ClipDropMode::Link
    );
}
