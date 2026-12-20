use super::*;
use std::fs;
use std::path::PathBuf;

use crate::plugin::NamespacedID;
use crate::plugin::property::PropertyKey;
use crate::plugin::property::value::FieldTypeKind;
use crate::project::chunk::CHUNK_TICKS;

fn key(full: &str) -> NamespacedID {
    NamespacedID::parse(full).unwrap()
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "esotereel-settings-test-{}-{tag}",
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn test_int_schema(scope: SettingScope) -> PropertySchema {
    PropertySchema {
        key: PropertyKey::from_namespaced(NamespacedID::new("std", "test_int").unwrap()),
        category: vec![],
        label: "Test Int".to_string(),
        kind: FieldTypeKind::Int {
            min: Some(0),
            max: Some(100),
        },
        default: FieldValue::Int(0),
        capability: None,
        settings_scope: Some(scope),
    }
}

/// 既定値はドキュメント通りの値になること。ドットキーの canvas は
/// 存在しないこと（B1: `core:clip.*` に統一）。
#[test]
fn defaults_match_documented_values() {
    let store = SettingsStore::new();
    assert_eq!(
        store.effective_value(&key("core:chunk.default_width_ticks")),
        Some(FieldValue::Int(CHUNK_TICKS))
    );
    assert_eq!(store.effective_value(&key("core:chunk.width_ticks")), None);
    assert_eq!(
        store.effective_value(&key("core:chunk.unload_after_secs")),
        Some(FieldValue::Int(600))
    );
    assert_eq!(
        store.effective_value(&key("core:chunk.keep_frequently_used")),
        Some(FieldValue::Bool(true))
    );
    assert_eq!(
        store.effective_value(&key("core:autosave.interval_secs")),
        Some(FieldValue::Int(300))
    );
    assert_eq!(
        store.effective_value(&key("core:autosave.generations")),
        Some(FieldValue::Int(5))
    );
    assert_eq!(
        store.effective_value(&key("core:autosave.max_total_bytes")),
        Some(FieldValue::Int(1024 * 1024 * 1024))
    );
    assert_eq!(
        store.effective_value(&key("core:clip.canvas_width")),
        Some(FieldValue::Int(1920))
    );
    assert_eq!(
        store.effective_value(&key("core:clip.canvas_height")),
        Some(FieldValue::Int(1080))
    );
    assert_eq!(
        store.effective_value(&key("core:preview.quality")),
        Some(FieldValue::Enum("Full".to_string()))
    );
    assert_eq!(
        store.effective_value(&key("core:clip.drop_fit_to_screen")),
        Some(FieldValue::Bool(false))
    );
    // 名前空間の違う canvas は未宣言として扱う。
    assert_eq!(store.effective_value(&key("clip:canvas_width")), None);
    assert_eq!(store.effective_value(&key("clip:canvas_height")), None);
}

/// 階層解決: 既定値＜ユーザー＜プロジェクトで後の層が勝つこと。
#[test]
fn later_layers_override_earlier_ones() {
    let dir = test_dir("layers");
    let user = dir.join("user.toml");
    let project_dir = dir.join("project");
    write(
        &user,
        "\"core:chunk.unload_after_secs\" = 100\n\"core:autosave.generations\" = 2\n",
    );
    write(
        &project_dir.join("settings.toml"),
        "\"core:chunk.unload_after_secs\" = 200\n",
    );

    let mut store = SettingsStore::new();
    store.load_user_layer(&user).unwrap();
    store.sync_project_layer(Some(&project_dir)).unwrap();
    // Overridable なキーはプロジェクトが最終的に勝つ。
    assert_eq!(
        store.effective_value(&key("core:chunk.unload_after_secs")),
        Some(FieldValue::Int(200))
    );
    // ユーザーだけが指定したキーはユーザーの値が残る。
    assert_eq!(
        store.effective_value(&key("core:autosave.generations")),
        Some(FieldValue::Int(2))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// スコープ外の層にある値は無視されること。
///
/// `chunk.default_width_ticks` はユーザーオンリーなのでプロジェクト側の
/// 指定は無視され、`chunk.width_ticks` はプロジェクトオンリー
/// なのでユーザー側の指定は無視される。
#[test]
fn values_outside_declared_scope_are_ignored() {
    let dir = test_dir("scope");
    let user = dir.join("user.toml");
    let project_dir = dir.join("project");
    write(&user, "\"core:chunk.width_ticks\" = 60000\n");
    write(
        &project_dir.join("settings.toml"),
        "\"core:chunk.default_width_ticks\" = 1000\n\"core:chunk.width_ticks\" = 45000\n",
    );

    let mut store = SettingsStore::new();
    store.load_user_layer(&user).unwrap();
    store.sync_project_layer(Some(&project_dir)).unwrap();
    assert_eq!(
        store.effective_value(&key("core:chunk.default_width_ticks")),
        Some(FieldValue::Int(CHUNK_TICKS)),
        "プロジェクト側の default_width_ticks は無視されるべき"
    );
    assert_eq!(
        store.effective_value(&key("core:chunk.width_ticks")),
        Some(FieldValue::Int(45000)),
        "プロジェクト側の width_ticks は有効"
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// プレビュー画質は UserOnly：ユーザー層の値が使われ、プロジェクト層の
/// 値は無視されること。
#[test]
fn preview_quality_is_user_only() {
    let dir = test_dir("preview-quality");
    let user = dir.join("user.toml");
    let project_dir = dir.join("project");
    write(&user, "\"core:preview.quality\" = \"Half\"\n");
    write(
        &project_dir.join("settings.toml"),
        "\"core:preview.quality\" = \"Quarter\"\n",
    );

    let mut store = SettingsStore::new();
    store.load_user_layer(&user).unwrap();
    store.sync_project_layer(Some(&project_dir)).unwrap();
    assert_eq!(
        store.effective_value(&key("core:preview.quality")),
        Some(FieldValue::Enum("Half".to_string())),
        "UserOnly なのでプロジェクト層の値は無視されるべき"
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 未知のキーは無視され、読み込みは成功すること。
#[test]
fn unknown_keys_are_ignored() {
    let dir = test_dir("unknown");
    let user = dir.join("user.toml");
    write(
        &user,
        "\"core:chunk.unload_after_secs\" = 123\nunknown_key = true\n[future]\nsomething = 1\n",
    );

    let mut store = SettingsStore::new();
    store.load_user_layer(&user).unwrap();
    assert_eq!(
        store.effective_value(&key("core:chunk.unload_after_secs")),
        Some(FieldValue::Int(123))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 存在しないファイルは飛ばされ、壊れた TOML は見える失敗になること。
#[test]
fn missing_files_are_skipped_and_broken_toml_fails() {
    let dir = test_dir("missing");
    let absent = dir.join("no-such-file.toml");
    let mut store = SettingsStore::new();
    store.load_user_layer(&absent).unwrap();
    assert_eq!(
        store.effective_value(&key("core:chunk.unload_after_secs")),
        Some(FieldValue::Int(600))
    );

    let broken = dir.join("broken.toml");
    write(&broken, "[chunk\nunload_after_secs = ");
    assert!(
        store.load_user_layer(&broken).is_err(),
        "壊れた TOML は黙って既定値に落ちてはいけない"
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 名前空間付きキーは引用符付きフラットキーで読み書きでき、他のキーと
/// 同居すること。bare キーで書いた `core:...` は TOML パースエラーになる
/// ため、書き込み側が引用符付きで出すことが契約。
#[test]
fn namespaced_keys_round_trip_as_quoted_flat_keys() {
    let dir = test_dir("namespaced");
    let user = dir.join("user.toml");
    write(
        &user,
        "\"core:clip.canvas_width\" = 1280\n\"core:chunk.unload_after_secs\" = 123\n",
    );

    let store = SettingsStore::new();
    let registry = store.registry();
    let layer = read_layer_file(&user, registry).unwrap();
    assert_eq!(
        layer.values.get(&key("core:clip.canvas_width")),
        Some(&FieldValue::Int(1280))
    );
    assert_eq!(
        layer.values.get(&key("core:chunk.unload_after_secs")),
        Some(&FieldValue::Int(123))
    );

    // 書き込みも引用符付きで出て、再読み込みできること。
    let canvas = registry
        .iter()
        .find(|info| info.key.full() == "core:clip.canvas_width")
        .unwrap();
    write_layer_value(
        &user,
        &key("core:clip.canvas_width"),
        &canvas.kind,
        Some(&FieldValue::Int(640)),
    )
    .unwrap();
    let text = fs::read_to_string(&user).unwrap();
    assert!(
        text.contains("\"core:clip.canvas_width\""),
        "namespaced key must be written quoted, got:\n{text}"
    );
    // 書き出したファイルが TOML として読めること（bare だとここで落ちる）。
    let layer = read_layer_file(&user, registry).unwrap();
    assert_eq!(
        layer.values.get(&key("core:clip.canvas_width")),
        Some(&FieldValue::Int(640))
    );
    // 他のキー側は消えていないこと。
    assert_eq!(
        layer.values.get(&key("core:chunk.unload_after_secs")),
        Some(&FieldValue::Int(123))
    );

    // 削除（リセット）もできること。
    write_layer_value(&user, &key("core:clip.canvas_width"), &canvas.kind, None).unwrap();
    let layer = read_layer_file(&user, registry).unwrap();
    assert!(!layer.values.contains_key(&key("core:clip.canvas_width")));

    fs::remove_dir_all(&dir).unwrap();
}

/// 名前空間付きキーの削除が他のキーを消さないこと。
#[test]
fn removing_a_namespaced_key_keeps_other_keys() {
    let dir = test_dir("ns-remove");
    let user = dir.join("user.toml");
    write(
        &user,
        "\"core:clip.canvas_width\" = 800\n\"core:clip.canvas_height\" = 600\n",
    );
    let store = SettingsStore::new();
    let registry = store.registry();
    let canvas_w = registry
        .iter()
        .find(|info| info.key.full() == "core:clip.canvas_width")
        .unwrap();
    write_layer_value(&user, &key("core:clip.canvas_width"), &canvas_w.kind, None).unwrap();
    let layer = read_layer_file(&user, registry).unwrap();
    assert_eq!(
        layer.values.get(&key("core:clip.canvas_height")),
        Some(&FieldValue::Int(600))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 値の型チェック：範囲外・型違いはエラーになること。
#[test]
fn values_outside_declared_kind_are_rejected() {
    let store = SettingsStore::new();
    let registry = store.registry();
    let unload = registry
        .iter()
        .find(|info| info.key.full() == "core:chunk.unload_after_secs")
        .unwrap();
    assert!(check_value_against_kind(&unload.kind, &FieldValue::Int(10)).is_ok());
    assert!(check_value_against_kind(&unload.kind, &FieldValue::Int(-1)).is_err());
    assert!(check_value_against_kind(&unload.kind, &FieldValue::Bool(true)).is_err());

    let level = registry
        .iter()
        .find(|info| info.key.full() == "core:log.level")
        .unwrap();
    assert!(check_value_against_kind(&level.kind, &FieldValue::Enum("Debug".to_string())).is_ok());
    assert!(check_value_against_kind(&level.kind, &FieldValue::Enum("Nope".to_string())).is_err());
}

/// B1: ドットキーの canvas は廃止され、古い `[clip] canvas_width` の
/// 記述が新規プロジェクトの初期解像度に漏れないこと。
#[test]
fn dot_canvas_keys_do_not_leak_into_initial_resolution() {
    let dir = test_dir("dot-canvas");
    let user = dir.join("user.toml");
    let project_dir = dir.join("project");
    write(&user, "[clip]\ncanvas_width = 800\ncanvas_height = 600\n");
    write(
        &project_dir.join("settings.toml"),
        "[clip]\ncanvas_width = 400\n",
    );

    let mut store = SettingsStore::new();
    assert!(store.info(&key("clip:canvas_width")).is_none());
    assert!(store.info(&key("clip:canvas_height")).is_none());
    store.load_user_layer(&user).unwrap();
    store.sync_project_layer(Some(&project_dir)).unwrap();
    // 実際に読まれるのは UserOnly の core:clip.* で、既定値のまま。
    assert_eq!(
        store.effective_value(&key("core:clip.canvas_width")),
        Some(FieldValue::Int(1920))
    );
    assert_eq!(
        store.effective_value(&key("core:clip.canvas_height")),
        Some(FieldValue::Int(1080))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// B2: merge_fields の失敗が、すでに読み込んだ設定を壊さないこと。
/// 失敗したバッチはレジストリに何も残さない（検証と登録の分離）。
#[test]
fn merge_failure_does_not_block_loaded_settings() {
    let dir = test_dir("merge-fail");
    let user = dir.join("user.toml");
    write(&user, "\"core:chunk.unload_after_secs\" = 123\n");

    let mut store = SettingsStore::new();
    store.load_user_layer(&user).unwrap();

    let mut good = test_int_schema(SettingScope::UserOnly);
    good.key = PropertyKey::from_namespaced(NamespacedID::new("std", "good_int").unwrap());
    let mut bad = test_int_schema(SettingScope::UserOnly);
    bad.settings_scope = None;
    assert!(store.merge_fields(vec![good, bad]).is_err());
    // 失敗したバッチの valid なフィールドも登録されていない。
    assert!(store.info(&key("std:good_int")).is_none());
    // 読み込み済みの組み込みキーは壊れていない。
    assert_eq!(
        store.effective_value(&key("core:chunk.unload_after_secs")),
        Some(FieldValue::Int(123))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 読み込みを先に行えば、スキーマ到着前にファイルに書かれていた
/// プラグインの値は pending から適用されること。
#[test]
fn pending_values_apply_when_schema_arrives_later() {
    let dir = test_dir("pending");
    let user = dir.join("user.toml");
    write(&user, "\"std:test_int\" = 42\n");

    let mut store = SettingsStore::new();
    store.load_user_layer(&user).unwrap();
    assert_eq!(store.effective_value(&key("std:test_int")), None);
    store
        .merge_fields(vec![test_int_schema(SettingScope::UserOnly)])
        .unwrap();
    assert_eq!(
        store.effective_value(&key("std:test_int")),
        Some(FieldValue::Int(42))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// core:ui.theme は SettingsStore のレジストリに prebootstraped キーとして
/// 宣言され、既定値は System であること。テーマ選択は起動前に読むため
/// prebootstrap.toml で永続化する（core:log.level と同じ形）。
#[test]
fn ui_theme_is_declared_as_prebootstraped_setting() {
    let store = SettingsStore::new();
    let theme = store
        .registry()
        .iter()
        .find(|info| info.key.full() == "core:ui.theme")
        .unwrap();
    assert_eq!(theme.scope, SettingScope::UserOnly);
    assert!(theme.prebootstraped);
    assert_eq!(
        theme.default_value,
        Some(FieldValue::Enum("System".to_string()))
    );
    assert!(matches!(
        theme.kind,
        FieldTypeKind::Enum { ref options }
            if options.iter().map(String::as_str).collect::<Vec<_>>()
                == vec!["Light", "Dark", "System"]
    ));
    assert!(check_value_against_kind(&theme.kind, &FieldValue::Enum("Dark".to_string())).is_ok());
    assert!(check_value_against_kind(&theme.kind, &FieldValue::Enum("Nope".to_string())).is_err());
    assert_eq!(
        store.effective_value(&key("core:ui.theme")),
        Some(FieldValue::Enum("System".to_string()))
    );
}
