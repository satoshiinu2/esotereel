use super::*;

use std::collections::HashMap;

use esotereel_lib::dirs::Directories;
use esotereel_lib::permissions::PermissionLevel;
use esotereel_lib::plugin::NamespacedID;
use esotereel_lib::project::Resolution;
use esotereel_lib::project::template::TemplateAssetMode;
use esotereel_lib::requests::Request;

use crate::requests::on_request_receive;
use crate::state::ServerState;
use esotereel_lib::project::TimelineConfig;

/// 契約: 非 Local メンバーのテンプレートドロップは payload 内パスを
/// 読めない。コピーされず、欠落登録の参照先も空になる。
#[test]
fn remote_template_drop_cannot_read_server_path() {
    let root = std::env::temp_dir().join(format!(
        "esotereel-template-drop-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let project_dir = root.join("project");
    fs::create_dir_all(&project_dir).unwrap();
    let secret = root.join("secret.txt");
    fs::write(&secret, "secret").unwrap();

    let mut project = Project::new();
    let timeline_id = project.insert_timeline(TimelineConfig::new(60.0, Resolution::new(1920, 1080)));
    let layer_id = *project
        .timeline_ref(timeline_id)
        .unwrap()
        .iter_layers()
        .next()
        .unwrap()
        .0;
    let state = Arc::new(ServerState::new(
        Directories::new(None, Some(root.join("data"))),
        None,
    ));
    *state.project.write().unwrap() = Some(project);
    *state.project_folder.write().unwrap() = Some(project_dir.clone());
    state.admit_client(1, PermissionLevel::Member, false);

    let template = ClipTemplate::new(
        "drop".to_string(),
        vec![TemplateClip {
            layer_offset: 0,
            position: 0,
            duration: 30,
            kind_id: NamespacedID::new("test", "clip").unwrap(),
            properties: HashMap::new(),
            shader_stack: Vec::new(),
        }],
        vec![TemplateAsset {
            id: AssetRef::new_v4(),
            name: "secret.txt".to_string(),
            mode: TemplateAssetMode::Reference,
            target: Some(secret.to_string_lossy().into_owned()),
            relative: None,
            file: None,
            size: None,
            hash: None,
        }],
    );
    let request = Request::ExpandClipTemplateData {
        template_json: template.to_json().unwrap(),
        timeline_id,
        layer_id,
        position: 0,
    };
    let bytes = rkyv::to_bytes::<_, 4096>(&request).unwrap();
    let archived = rkyv::check_archived_root::<Request>(&bytes).unwrap();
    on_request_receive(archived, 1, &state).unwrap();

    // 実体はコピーされていない
    let imported = project_dir.join("assets").join("imported");
    let copied = fs::read_dir(&imported)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .any(|entry| entry.file_name() == "secret.txt")
        })
        .unwrap_or(false);
    assert!(!copied);

    // 登録は欠落で、参照先パスは残っていない
    let guard = state.project.read().unwrap();
    let project = guard.as_ref().unwrap();
    let source = project
        .assets()
        .iter()
        .find(|entry| entry.name == "secret.txt")
        .unwrap()
        .source
        .clone();
    assert!(matches!(
        &source,
        AssetAvailability::Missing { previous_path } if previous_path.as_os_str().is_empty()
    ));
    drop(guard);

    // 参照ファイルにもサーバー側パスが書かれていない
    for entry in fs::read_dir(&imported).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap_or_default();
        assert!(!text.contains(&secret.to_string_lossy().into_owned()));
    }
    let _ = fs::remove_dir_all(&root);
}

/// 契約: 区切り入りの素材名は登録されない。保存すると素材込み
/// テンプレート保存のコピー先が付属ディレクトリ外になるため。
#[test]
fn template_asset_with_separator_name_is_not_registered() {
    let root = std::env::temp_dir().join(format!(
        "esotereel-template-name-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let companion_dir = root.join("companion");
    fs::create_dir_all(&companion_dir).unwrap();
    fs::write(companion_dir.join("evil.txt"), "x").unwrap();

    for name in ["../evil.txt", "..\\evil.txt"] {
        let mut project = Project::new();
        let asset_id = AssetRef::new_v4();
        let template = ClipTemplate::new(
            "t".to_string(),
            Vec::new(),
            vec![TemplateAsset {
                id: asset_id,
                name: name.to_string(),
                mode: TemplateAssetMode::Embedded,
                target: None,
                relative: None,
                file: Some("evil.txt".to_string()),
                size: None,
                hash: None,
            }],
        );
        let result = register_template_assets(
            &mut project,
            &root,
            &template,
            "",
            &companion_dir,
            true,
        );
        assert!(result.is_err(), "name `{name}` must be rejected");
        assert!(project.assets().get(asset_id).is_none());
    }
    let _ = fs::remove_dir_all(&root);
}
