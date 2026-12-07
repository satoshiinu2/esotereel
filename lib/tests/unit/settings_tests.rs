use super::*;
use std::fs;
use std::path::PathBuf;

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

/// 既定値はドキュメント通りの値になること。
#[test]
fn defaults_match_documented_values() {
    let settings = AppSettings::default();
    assert_eq!(settings.chunk_default_width_ticks, CHUNK_TICKS);
    assert_eq!(settings.chunk_width_ticks, None);
    assert_eq!(settings.chunk_unload_after_secs, 600);
    assert!(settings.chunk_keep_frequently_used);
    assert_eq!(settings.autosave_interval_secs, 300);
    assert_eq!(settings.autosave_generations, 5);
    assert_eq!(settings.autosave_max_total_bytes, 1024 * 1024 * 1024);

    let registry = declared_keys();
    let resolved = resolve_effective(&registry, &[]);
    assert_eq!(
        resolved.get("core:clip.canvas_width"),
        Some(&FieldValue::Int(1920))
    );
    assert_eq!(
        resolved.get("core:clip.canvas_height"),
        Some(&FieldValue::Int(1080))
    );
}

/// 階層解決: 既定値＜ユーザー＜プロジェクト＜サーバーで後の層が勝つこと。
#[test]
fn later_layers_override_earlier_ones() {
    let dir = test_dir("layers");
    let user = dir.join("user.toml");
    let project_dir = dir.join("project");
    let server = dir.join("server.toml");
    write(
        &user,
        "[chunk]\nunload_after_secs = 100\n[autosave]\ngenerations = 2\n",
    );
    write(
        &project_dir.join("settings.toml"),
        "[chunk]\nunload_after_secs = 200\n",
    );
    write(&server, "[chunk]\nunload_after_secs = 300\n");

    let settings =
        AppSettings::load(Some(&user), Some(&project_dir), Some(&server)).unwrap();
    // Overridable なキーはサーバーが最終的に勝つ。
    assert_eq!(settings.chunk_unload_after_secs, 300);
    // ユーザーだけが指定したキーはユーザーの値が残る。
    assert_eq!(settings.autosave_generations, 2);

    fs::remove_dir_all(&dir).unwrap();
}

/// スコープ外の層にある値は無視されること。
///
/// `chunk.default_width_ticks` はユーザーオンリーなのでプロジェクト側の
/// 指定は無視され、`chunk.width_ticks` はプロジェクト／サーバーオンリー
/// なのでユーザー側の指定は無視される。
#[test]
fn values_outside_declared_scope_are_ignored() {
    let dir = test_dir("scope");
    let user = dir.join("user.toml");
    let project_dir = dir.join("project");
    write(&user, "[chunk]\nwidth_ticks = 60000\n");
    write(
        &project_dir.join("settings.toml"),
        "[chunk]\ndefault_width_ticks = 1000\nwidth_ticks = 45000\n",
    );

    let settings = AppSettings::load(Some(&user), Some(&project_dir), None).unwrap();
    assert_eq!(
        settings.chunk_default_width_ticks, CHUNK_TICKS,
        "プロジェクト側の default_width_ticks は無視されるべき"
    );
    assert_eq!(
        settings.chunk_width_ticks,
        Some(45000),
        "プロジェクト側の width_ticks は有効"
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
        "[chunk]\nunload_after_secs = 123\nunknown_key = true\n[future]\nsomething = 1\n",
    );

    let settings = AppSettings::load(Some(&user), None, None).unwrap();
    assert_eq!(settings.chunk_unload_after_secs, 123);

    fs::remove_dir_all(&dir).unwrap();
}

/// 存在しないファイルは飛ばされ、壊れた TOML は見える失敗になること。
#[test]
fn missing_files_are_skipped_and_broken_toml_fails() {
    let dir = test_dir("missing");
    let absent = dir.join("no-such-file.toml");
    let settings = AppSettings::load(Some(&absent), None, None).unwrap();
    assert_eq!(settings, AppSettings::default());

    let broken = dir.join("broken.toml");
    write(&broken, "[chunk\nunload_after_secs = ");
    assert!(
        AppSettings::load(Some(&broken), None, None).is_err(),
        "壊れた TOML は黙って既定値に落ちてはいけない"
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 名前空間付きキーは引用符付きフラットキーで読み書きでき、ドットキーと
/// 同居すること。bare キーで書いた `core:...` は TOML パースエラーになる
/// ため、書き込み側が引用符付きで出すことが契約。
#[test]
fn namespaced_keys_round_trip_as_quoted_flat_keys() {
    let dir = test_dir("namespaced");
    let user = dir.join("user.toml");
    write(
        &user,
        "\"core:clip.canvas_width\" = 1280\n[chunk]\nunload_after_secs = 123\n",
    );

    let registry = declared_keys();
    let layer = read_layer_file(&user, &registry).unwrap();
    assert_eq!(
        layer.values.get("core:clip.canvas_width"),
        Some(&FieldValue::Int(1280))
    );
    assert_eq!(
        layer.values.get("chunk.unload_after_secs"),
        Some(&FieldValue::Int(123))
    );

    // 書き込みも引用符付きで出て、再読み込みできること。
    let canvas = registry
        .iter()
        .find(|info| info.key == "core:clip.canvas_width")
        .unwrap();
    write_layer_value(
        &user,
        "core:clip.canvas_width",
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
    let layer = read_layer_file(&user, &registry).unwrap();
    assert_eq!(
        layer.values.get("core:clip.canvas_width"),
        Some(&FieldValue::Int(640))
    );
    // ドットキー側は消えていないこと。
    assert_eq!(
        layer.values.get("chunk.unload_after_secs"),
        Some(&FieldValue::Int(123))
    );

    // 削除（リセット）もできること。
    write_layer_value(&user, "core:clip.canvas_width", &canvas.kind, None).unwrap();
    let layer = read_layer_file(&user, &registry).unwrap();
    assert!(!layer.values.contains_key("core:clip.canvas_width"));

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
    let registry = declared_keys();
    let canvas_w = registry
        .iter()
        .find(|info| info.key == "core:clip.canvas_width")
        .unwrap();
    write_layer_value(&user, "core:clip.canvas_width", &canvas_w.kind, None).unwrap();
    let layer = read_layer_file(&user, &registry).unwrap();
    assert_eq!(
        layer.values.get("core:clip.canvas_height"),
        Some(&FieldValue::Int(600))
    );

    fs::remove_dir_all(&dir).unwrap();
}

/// 値の型チェック：範囲外・型違いはエラーになること。
#[test]
fn values_outside_declared_kind_are_rejected() {
    let registry = declared_keys();
    let unload = registry
        .iter()
        .find(|info| info.key == "chunk.unload_after_secs")
        .unwrap();
    assert!(check_value_against_kind(&unload.kind, &FieldValue::Int(10)).is_ok());
    assert!(check_value_against_kind(&unload.kind, &FieldValue::Int(-1)).is_err());
    assert!(check_value_against_kind(&unload.kind, &FieldValue::Bool(true)).is_err());

    let level = registry
        .iter()
        .find(|info| info.key == "core:log.level")
        .unwrap();
    assert!(check_value_against_kind(&level.kind, &FieldValue::Enum("Debug".to_string())).is_ok());
    assert!(check_value_against_kind(&level.kind, &FieldValue::Enum("Nope".to_string())).is_err());
}
