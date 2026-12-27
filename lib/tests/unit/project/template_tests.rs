use super::*;

fn sample_template() -> ClipTemplate {
    ClipTemplate::new(
        "intro".to_string(),
        vec![TemplateClip {
            layer_offset: 0,
            position: 0,
            duration: 60,
            kind_id: NamespacedID::new("std", "video").unwrap(),
            properties: HashMap::new(),
            shader_stack: Vec::new(),
        }],
        vec![TemplateAsset {
            id: AssetRef::new_v4(),
            name: "movie.mp4".to_string(),
            mode: TemplateAssetMode::Reference,
            target: Some("/tmp/movie.mp4".to_string()),
            relative: None,
            file: None,
            size: Some(123),
            hash: None,
        }],
    )
}

#[test]
fn template_roundtrip_through_file() {
    let dir = std::env::temp_dir().join(format!("esotereel-template-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("intro.esotemplate");
    sample_template().write_to(&path).unwrap();
    let loaded = ClipTemplate::read_from(&path).unwrap();
    assert_eq!(loaded.name, "intro");
    assert_eq!(loaded.clips.len(), 1);
    assert_eq!(loaded.assets.len(), 1);
    assert_eq!(loaded.assets[0].mode, TemplateAssetMode::Reference);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unknown_version_and_broken_files_are_errors() {
    let dir = std::env::temp_dir().join(format!("esotereel-template-test2-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();

    let mut future = sample_template();
    future.version = 999;
    let path = dir.join("future.esotemplate");
    future.write_to(&path).unwrap();
    let error = ClipTemplate::read_from(&path).unwrap_err();
    assert!(error.to_string().contains("unsupported template version"));

    let broken = dir.join("broken.esotemplate");
    fs::write(&broken, "{ not json").unwrap();
    assert!(ClipTemplate::read_from(&broken).is_err());

    let mut empty = sample_template();
    empty.clips.clear();
    let empty_path = dir.join("empty.esotemplate");
    empty.write_to(&empty_path).unwrap();
    assert!(ClipTemplate::read_from(&empty_path).is_err());

    let _ = fs::remove_dir_all(&dir);
}
