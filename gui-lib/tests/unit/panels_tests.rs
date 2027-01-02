use super::*;
use esotereel_lib::panel::PanelArea;

fn definition(id: &str, label: &str) -> PanelDefinition {
    PanelDefinition {
        id: NamespacedID::parse(id).unwrap(),
        label: label.to_string(),
        icon: None,
        default_area: PanelArea::Right,
        closable: true,
        default_visible: true,
    }
}

#[test]
fn registry_registers_resolves_and_replaces_in_place() {
    let mut registry = PanelRegistry::default();
    registry.register(vec![
        definition("core:preview", "Preview"),
        definition("core:assets", "Assets"),
    ]);
    // 同じ ID の再登録は差し替えで、順序は変わらない。
    registry.register(vec![definition("core:preview", "Preview 2")]);

    let ids: Vec<String> = registry
        .list()
        .iter()
        .map(|definition| definition.id.full().to_string())
        .collect();
    assert_eq!(ids, ["core:preview", "core:assets"]);
    let preview = NamespacedID::parse("core:preview").unwrap();
    assert_eq!(registry.resolve(&preview).unwrap().label, "Preview 2");
    let missing = NamespacedID::parse("core:missing").unwrap();
    assert!(registry.resolve(&missing).is_none());
}

#[test]
fn registry_register_reports_change_only_when_definitions_change() {
    let mut registry = PanelRegistry::default();
    assert!(registry.register(vec![
        definition("core:preview", "Preview"),
        definition("core:assets", "Assets"),
    ]));
    // 同一再登録・空登録は無変化
    assert!(!registry.register(vec![
        definition("core:preview", "Preview"),
        definition("core:assets", "Assets"),
    ]));
    assert!(!registry.register(vec![]));
    // 既存 ID の入力順違いは登録順不変で無変化
    assert!(!registry.register(vec![
        definition("core:assets", "Assets"),
        definition("core:preview", "Preview"),
    ]));
    // 内容変化・追加（末尾の順序変化）は変化
    assert!(registry.register(vec![definition("core:preview", "Preview 2")]));
    assert!(registry.register(vec![definition("core:timeline", "Timeline")]));
    let ids: Vec<String> = registry
        .list()
        .iter()
        .map(|definition| definition.id.full().to_string())
        .collect();
    assert_eq!(ids, ["core:preview", "core:assets", "core:timeline"]);
}
