use super::*;
use crate::plugin::Plugin;
use crate::plugin::clip::component::{ClipInstance, RuntimeDefinition};
use crate::plugin::script::props::ComponentProps;
use crate::plugin::script::render::{PluginRenderContext, transform_matrix};
use crate::project::clip::ClipBindingValue;

#[test]
fn standard_video_script_uses_pixel_dimensions_from_transform_scale() {
    let plugin = Plugin::load(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../plugins/std"
    )))
    .unwrap();
    // プロパティはコンポーネントが提供する。クリップ種別 std:video を構成する
    // std:video_source と std:transform のスキーマを合成し、video_source / transform
    // プロパティを含むことを確認する。
    let media_component = plugin
        .component_definitions
        .get(&crate::plugin::NamespacedID::new("std", "video_source").unwrap())
        .unwrap();
    let transform_component = plugin
        .component_definitions
        .get(&crate::plugin::NamespacedID::new("std", "transform").unwrap())
        .unwrap();
    let fields: Vec<_> = media_component
        .properties
        .iter()
        .chain(transform_component.properties.iter())
        .cloned()
        .collect();
    let fields = &fields;
    let media = fields.iter().find(|f| f.key.name() == "media").unwrap();
    let transform = fields.iter().find(|f| f.key.name() == "transform").unwrap();
    let crate::plugin::property::value::FieldTypeKind::Group { .. } = &media.kind else {
        panic!("media property must be a group")
    };
    let crate::plugin::property::value::FieldTypeKind::Group { .. } = &transform.kind else {
        panic!("transform property must be a group")
    };
    assert!(
        !fields
            .iter()
            .any(|field| matches!(field.key.local_name(), "width" | "height"))
    );
    let leaves = crate::plugin::property::PropertySchema::leaf_fields(fields).unwrap();
    assert_eq!(
        leaves
            .iter()
            .map(|(path, _)| path.to_string())
            .collect::<Vec<_>>(),
        [
            "std:video_source#media/source",
            "std:video_source#media/source_offset",
            "std:transform#transform/position",
            "std:transform#transform/rotation",
            "std:transform#transform/scale"
        ]
    );
    let mut props = ClipBindingValue::default_properties(fields);
    // コンポーネントのプロパティは所有者付きのキー（std:video_source#media, std:transform#transform）で配置される。
    // transform デフォルト値をセット（as_mat4 は position/rotation/scale を全て要求する）
    let transform_value = props
        .get_mut(
            &crate::plugin::property::PropertyKey::new(
                crate::plugin::NamespacedID::new("std", "transform").unwrap(),
                "transform",
            )
            .unwrap(),
        )
        .unwrap();
    let ClipBindingValue::Static(crate::plugin::property::value::FieldValue::Map(transform_map)) =
        transform_value
    else {
        panic!("transform property must be a map")
    };
    let vec = |v: [f64; 3]| {
        crate::plugin::property::value::FieldValue::Array(
            v.into_iter()
                .map(crate::plugin::property::value::FieldValue::Float)
                .collect(),
        )
    };
    transform_map.insert("position".into(), vec([0.0, 0.0, 0.0]));
    transform_map.insert("rotation".into(), vec([0.0, 0.0, 0.0]));
    transform_map.insert("scale".into(), vec([1.0, 1.0, 1.0]));

    // Scheduler と同じ経路で props 構築（自プロパティ＋transform 依存が
    // ローカル名で解決可）。source の参照と素材時刻でテクスチャ取得、
    // 実パス解決はホスト側の表
    let asset_ref = uuid::Uuid::new_v4();
    let media_value = props
        .get_mut(
            &crate::plugin::property::PropertyKey::new(
                crate::plugin::NamespacedID::new("std", "video_source").unwrap(),
                "media",
            )
            .unwrap(),
        )
        .unwrap();
    let ClipBindingValue::Static(crate::plugin::property::value::FieldValue::Map(media_map)) =
        media_value
    else {
        panic!("media property must be a map")
    };
    media_map.insert(
        "source".into(),
        crate::plugin::property::value::FieldValue::AssetRef(asset_ref),
    );
    let asset_paths = Arc::new(std::collections::HashMap::from([(
        asset_ref,
        "test.mp4".to_string(),
    )]));

    let definition = RuntimeDefinition::new(
        crate::plugin::NamespacedID::new("std", "video").unwrap(),
        vec![
            media_component.clone(),
            transform_component.clone(),
        ],
    );
    let mut instance = ClipInstance {
        kind_id: definition.kind_id.clone(),
        properties: props,
        state: std::collections::HashMap::new(),
    };

    let cache = Arc::new(MediaFetchCache::default());
    let path_to_stream = Arc::new(DashMap::new());
    let streams = Arc::new(DashMap::new());
    let context = PluginRenderContext::new(
        1,
        2.0,
        60.0,
        Mat4::IDENTITY,
        Arc::clone(&asset_paths),
        Arc::clone(&path_to_stream),
        Arc::clone(&streams),
        Arc::new(std::sync::Mutex::new(
            crate::render::text::cache::TextCache::new(),
        )),
        Arc::clone(&cache),
    );
    let engine = &plugin.engine;
    let script = plugin
        .component_scripts
        .get(&crate::plugin::NamespacedID::new("std", "video_source").unwrap())
        .unwrap();
    script
        .call::<()>(
            &engine,
            "render_frame",
            (
                context.clone(),
                ComponentProps::build(&definition, &instance, media_component).unwrap(),
            ),
        )
        .unwrap();
    let (_, paths) = context.clone().into_parts();
    assert_eq!(paths, vec!["test.mp4"]);
    // Supply a decoded frame at the playhead; the script must request 2s, not 0s.
    let mut player =
        StreamPlayer::new_from_metadata(ffmpeg_next::codec::Id::H264, 32, 24, 1.0 / 30.0, &[])
            .unwrap();
    player.frames.insert(
        ordered_float::OrderedFloat(2.0),
        ffmpeg_next::util::frame::video::Video::new(ffmpeg_next::format::Pixel::RGBA, 32, 24),
    );
    path_to_stream.insert("test.mp4".into(), StreamState::Loaded(7));
    streams.insert(7, player);
    for factor in [1.0, 0.5, 2.0] {
        let transform_value = instance
            .properties
            .get_mut(
                &crate::plugin::property::PropertyKey::new(
                    crate::plugin::NamespacedID::new("std", "transform").unwrap(),
                    "transform",
                )
                .unwrap(),
            )
            .unwrap();
        let ClipBindingValue::Static(crate::plugin::property::value::FieldValue::Map(
            transform_map,
        )) = transform_value
        else {
            panic!("transform property must be a map")
        };
        transform_map.insert(
            "scale".into(),
            crate::plugin::property::value::FieldValue::Array(
                [32.0 * factor, 24.0 * factor, 1.0]
                    .into_iter()
                    .map(crate::plugin::property::value::FieldValue::Float)
                    .collect(),
            ),
        );
        let context = PluginRenderContext::new(
            1,
            2.0,
            60.0,
            Mat4::IDENTITY,
            Arc::clone(&asset_paths),
            Arc::clone(&path_to_stream),
            Arc::clone(&streams),
            Arc::new(std::sync::Mutex::new(
                crate::render::text::cache::TextCache::new(),
            )),
            Arc::clone(&cache),
        );
        script
            .call::<()>(
                &engine,
                "render_frame",
                (
                    context.clone(),
                    ComponentProps::build(&definition, &instance, media_component).unwrap(),
                ),
            )
            .unwrap();
        let (batches, _) = context.clone().into_parts();
        assert_eq!(batches.len(), 1);
        let model = batches[0].transform;
        assert_eq!(
            model.transform_point3(Vec3::ZERO),
            Vec3::new(-16.0 * factor as f32, -12.0 * factor as f32, 0.0)
        );
        assert_eq!(
            model.transform_point3(Vec3::new(1.0, 1.0, 0.0)),
            Vec3::new(16.0 * factor as f32, 12.0 * factor as f32, 0.0)
        );
    }

    // source_offset はスクリプト側で素材時刻へ写像される。
    // クリップ内時刻 1.0 秒 + offset 60 tick（60 tps で 1 秒）で
    // 素材時刻 2.0 秒のフレームが引けること（従来の core 計算と等価）。
    let media_value = instance
        .properties
        .get_mut(
            &crate::plugin::property::PropertyKey::new(
                crate::plugin::NamespacedID::new("std", "video_source").unwrap(),
                "media",
            )
            .unwrap(),
        )
        .unwrap();
    let ClipBindingValue::Static(crate::plugin::property::value::FieldValue::Map(media_map)) =
        media_value
    else {
        panic!("media property must be a map")
    };
    media_map.insert(
        "source_offset".into(),
        crate::plugin::property::value::FieldValue::Int(60),
    );
    let context = PluginRenderContext::new(
        1,
        1.0,
        60.0,
        Mat4::IDENTITY,
        Arc::clone(&asset_paths),
        Arc::clone(&path_to_stream),
        Arc::clone(&streams),
        Arc::new(std::sync::Mutex::new(
            crate::render::text::cache::TextCache::new(),
        )),
        Arc::clone(&cache),
    );
    script
        .call::<()>(
            &engine,
            "render_frame",
            (
                context.clone(),
                ComponentProps::build(&definition, &instance, media_component).unwrap(),
            ),
        )
        .unwrap();
    let (batches, _) = context.into_parts();
    assert_eq!(batches.len(), 1);
}

#[test]
fn media_api_is_registered_only_with_media_permission() {
    let make_context = || {
        PluginRenderContext::new(
            1,
            0.0,
            60.0,
            Mat4::IDENTITY,
            Arc::new(std::collections::HashMap::new()),
            Arc::new(DashMap::new()),
            Arc::new(DashMap::new()),
            Arc::new(std::sync::Mutex::new(
                crate::render::text::cache::TextCache::new(),
            )),
            Arc::new(MediaFetchCache::default()),
        )
    };
    let compile_probe = |engine: &rhai::Engine| {
        let ast = engine
            .compile("fn probe(ctx, asset) { ctx.get_texture(asset, 0.0) }")
            .unwrap();
        crate::plugin::script::CompiledScript::from_ast(ast)
    };

    // 権限なしでは get_texture が登録されず、呼び出しがエラーになる
    let mut denied_engine = rhai::Engine::new();
    let denied_manifest = PluginManifest {
        id: "test".to_string(),
        name: "test".to_string(),
        version: "0.0.0".to_string(),
        permissions: vec![],
        panels: Vec::new(),
    };
    register_render_api(&mut denied_engine, &denied_manifest);
    let script = compile_probe(&denied_engine);
    let denied = script.call::<i64>(&denied_engine, "probe", (make_context(), uuid::Uuid::nil()));
    assert!(
        denied.is_err(),
        "get_texture must not be callable without the media permission: {denied:?}"
    );

    // media 権限があれば呼び出せる（未解決の参照は -1）
    let mut allowed_engine = rhai::Engine::new();
    let allowed_manifest = PluginManifest {
        id: "test".to_string(),
        name: "test".to_string(),
        version: "0.0.0".to_string(),
        permissions: vec![PluginPermission::Media],
        panels: Vec::new(),
    };
    register_render_api(&mut allowed_engine, &allowed_manifest);
    let script = compile_probe(&allowed_engine);
    let allowed = script.call::<i64>(
        &allowed_engine,
        "probe",
        (make_context(), uuid::Uuid::nil()),
    );
    assert_eq!(allowed.unwrap(), -1);
}

#[test]
fn transform_uses_degrees_and_rejects_invalid_vectors() {
    fn array(v: &[f64]) -> rhai::Array {
        v.iter().map(|v| rhai::Dynamic::from(*v)).collect()
    }
    let matrix = transform_matrix(
        array(&[10.0, 20.0, 0.0]),
        array(&[0.0, 0.0, 90.0]),
        array(&[2.0, 3.0, 1.0]),
    )
    .unwrap();
    assert!((matrix.transform_point3(Vec3::X) - Vec3::new(10.0, 22.0, 0.0)).length() < 0.0001);
    assert!(transform_matrix(array(&[0.0]), array(&[0.0; 3]), array(&[1.0; 3])).is_err());
    assert!(transform_matrix(array(&[f64::NAN; 3]), array(&[0.0; 3]), array(&[1.0; 3])).is_err());
}

#[test]
fn mat4_helpers_compose_in_script_with_degrees() {
    let mut engine = rhai::Engine::new();
    let manifest = PluginManifest {
        id: "test".to_string(),
        name: "test".to_string(),
        version: "0.0.0".to_string(),
        permissions: vec![],
        panels: Vec::new(),
    };
    register_render_api(&mut engine, &manifest);

    // A * B は B 先行。回転 90 は度。int / float 混在可
    let matrix: Mat4 = engine
        .eval("mat4_translation(10, 0, 0) * mat4_rotation(0.0, 0.0, 90)")
        .unwrap();
    assert!((matrix.transform_point3(Vec3::X) - Vec3::new(10.0, 1.0, 0.0)).length() < 0.0001);

    let scaled: Mat4 = engine.eval("mat4_scale(2, 3, 1)").unwrap();
    assert_eq!(
        scaled.transform_point3(Vec3::new(1.0, 1.0, 0.0)),
        Vec3::new(2.0, 3.0, 0.0)
    );

    // 非有限はエラー
    let mut scope = rhai::Scope::new();
    scope.push("inf", f64::INFINITY);
    assert!(engine
        .eval_with_scope::<Mat4>(&mut scope, "mat4_translation(inf, 0, 0)")
        .is_err());
}

#[test]
fn standard_image_script_renders_frame_at_source_time_zero() {
    // std:image_source は source_offset を持たない。image_source.rhai の
    // render_frame が、クリップ内時刻によらず素材時刻 0 のフレームを
    // 引くこと（目印 capability なしで静止画が描けること）を確認する。
    let plugin = Plugin::load(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../plugins/std"
    )))
    .unwrap();
    let component = |name: &str| {
        plugin
            .component_definitions
            .get(&crate::plugin::NamespacedID::new("std", name).unwrap())
            .unwrap()
            .clone()
    };
    let image_component = component("image_source");
    let transform_component = component("transform");
    let fields: Vec<_> = image_component
        .properties
        .iter()
        .chain(transform_component.properties.iter())
        .cloned()
        .collect();
    let mut props = ClipBindingValue::default_properties(&fields);
    let asset_ref = uuid::Uuid::new_v4();
    let set_map =
        |props: &mut std::collections::HashMap<_, _>,
         owner: &str,
         key: &str,
         entries: Vec<(&str, crate::plugin::property::value::FieldValue)>| {
            let value = props
                .get_mut(
                    &crate::plugin::property::PropertyKey::new(
                        crate::plugin::NamespacedID::new("std", owner).unwrap(),
                        key,
                    )
                    .unwrap(),
                )
                .unwrap();
            let ClipBindingValue::Static(crate::plugin::property::value::FieldValue::Map(map)) =
                value
            else {
                panic!("{key} property must be a map")
            };
            for (name, entry) in entries {
                map.insert(name.into(), entry);
            }
        };
    use crate::plugin::property::value::FieldValue;
    set_map(
        &mut props,
        "image_source",
        "media",
        vec![("source", FieldValue::AssetRef(asset_ref))],
    );
    let vec = |v: [f64; 3]| FieldValue::Array(v.into_iter().map(FieldValue::Float).collect());
    set_map(
        &mut props,
        "transform",
        "transform",
        vec![
            ("position", vec([0.0, 0.0, 0.0])),
            ("rotation", vec([0.0, 0.0, 0.0])),
            ("scale", vec([32.0, 24.0, 1.0])),
        ],
    );
    let definition = RuntimeDefinition::new(
        crate::plugin::NamespacedID::new("std", "image").unwrap(),
        vec![image_component.clone(), transform_component],
    );
    let instance = ClipInstance {
        kind_id: definition.kind_id.clone(),
        properties: props,
        state: std::collections::HashMap::new(),
    };

    // フレームは素材時刻 0 にだけある。クリップ内時刻 5 秒でも引けること。
    let mut player =
        StreamPlayer::new_from_metadata(ffmpeg_next::codec::Id::PNG, 32, 24, 1.0, &[]).unwrap();
    player.frames.insert(
        ordered_float::OrderedFloat(0.0),
        ffmpeg_next::util::frame::video::Video::new(ffmpeg_next::format::Pixel::RGBA, 32, 24),
    );
    let path_to_stream = Arc::new(DashMap::new());
    path_to_stream.insert("still.png".into(), StreamState::Loaded(7));
    let streams = Arc::new(DashMap::new());
    streams.insert(7, player);
    let context = PluginRenderContext::new(
        1,
        5.0,
        60.0,
        Mat4::IDENTITY,
        Arc::new(std::collections::HashMap::from([(
            asset_ref,
            "still.png".to_string(),
        )])),
        path_to_stream,
        streams,
        Arc::new(std::sync::Mutex::new(
            crate::render::text::cache::TextCache::new(),
        )),
        Arc::new(MediaFetchCache::default()),
    );
    let script = plugin
        .component_scripts
        .get(&crate::plugin::NamespacedID::new("std", "image_source").unwrap())
        .unwrap();
    script
        .call::<()>(
            &plugin.engine,
            "render_frame",
            (
                context.clone(),
                ComponentProps::build(&definition, &instance, &image_component).unwrap(),
            ),
        )
        .unwrap();
    let (batches, _) = context.into_parts();
    assert_eq!(batches.len(), 1);
}
