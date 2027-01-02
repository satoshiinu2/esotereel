use super::*;
use std::collections::HashSet;

fn tag(name: &str) -> ContextTagDefinition {
    ContextTagDefinition {
        name: name.to_string(),
        source: "gui".to_string(),
    }
}

fn arg(name: &str, tags: &[&str]) -> ActionArgDefinition {
    ActionArgDefinition {
        name: name.to_string(),
        source: "gui".to_string(),
        supplied_when_tags: tags.iter().map(|tag| tag.to_string()).collect(),
        supplied_in_placements: Vec::new(),
    }
}

#[test]
fn registry_registers_and_replaces_in_place() {
    let mut registry = VocabRegistry::default();
    registry.register(
        vec![tag("clip"), tag("empty")],
        vec![arg("clip", &["clip"])],
    );
    // 同じ名前の再登録は差し替えで、順序は変わらない。
    registry.register(vec![tag("clip")], vec![arg("clip", &["clip", "layer"])]);

    let names: Vec<&str> = registry
        .tags()
        .iter()
        .map(|tag| tag.name.as_str())
        .collect();
    assert_eq!(names, ["clip", "empty"]);
    assert!(registry.has_tag("clip"));
    assert!(!registry.has_tag("clpi"));
    let clip = registry.resolve_arg("clip").unwrap();
    assert_eq!(clip.supplied_when_tags, ["clip", "layer"]);
    assert!(registry.resolve_arg("nope").is_none());
}

#[test]
fn arg_suppliable_follows_declared_tags_and_placements() {
    let clip = arg("clip", &["clip"]);
    let tags: HashSet<String> = ["clip".to_string()].into();
    assert!(clip.is_suppliable(&tags, "timeline_context"));
    assert!(!clip.is_suppliable(&HashSet::new(), "timeline_context"));

    let mut time = arg("time", &[]);
    time.supplied_in_placements = vec!["timeline_context".to_string()];
    assert!(time.is_suppliable(&HashSet::new(), "timeline_context"));
    assert!(!time.is_suppliable(&HashSet::new(), "assets_context"));
}
