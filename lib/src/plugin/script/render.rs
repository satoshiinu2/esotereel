use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
};

use dashmap::DashMap;
use glam::{EulerRot, Mat4, Quat, Vec3};

use crate::{
    StreamState,
    decode::streamplayer::StreamPlayer,
    plugin::{PluginManifest, PluginPermission},
    project::ids::{AssetRef, ClipId, ResourceId},
    render::{
        frame::{
            MediaFetchCache,
            builder::{TextureRef, VertexBatch},
        },
        text::{TextStyle, TextTextureHandle, cache::TextCache},
        vertex::Vertex,
    },
    util::result::MutexExt,
};

/// レンダリングコンテキスト。テクスチャ取得・変換設定・頂点バッチ生成 API。
/// `render_texture` 等で積み上げ、`into_parts` で回収
#[derive(Clone)]
pub struct PluginRenderContext {
    clip_id: ClipId,
    clip_time: f64,
    tps: f64,
    base_transform: Mat4,
    asset_paths: Arc<HashMap<AssetRef, String>>,

    batches: Arc<Mutex<Vec<VertexBatch>>>,
    /// 未ロードで申告されたpath
    requested_paths: Arc<Mutex<Vec<String>>>,

    path_to_stream: Arc<DashMap<String, StreamState>>,
    streams: Arc<DashMap<ResourceId, StreamPlayer>>,
    text_cache: Arc<Mutex<TextCache>>,
    plugin_cache: Arc<MediaFetchCache>,
}

impl PluginRenderContext {
    pub fn new(
        clip_id: ClipId,
        clip_time: f64,
        tps: f64,
        base_transform: Mat4,
        asset_paths: Arc<HashMap<AssetRef, String>>,
        path_to_stream: Arc<DashMap<String, StreamState>>,
        streams: Arc<DashMap<ResourceId, StreamPlayer>>,
        text_cache: Arc<Mutex<TextCache>>,
        plugin_cache: Arc<MediaFetchCache>,
    ) -> Self {
        Self {
            clip_id,
            clip_time,
            tps,
            base_transform,
            asset_paths,
            batches: Arc::new(Mutex::new(Vec::new())),
            requested_paths: Arc::new(Mutex::new(Vec::new())),
            path_to_stream,
            streams,
            text_cache,
            plugin_cache,
        }
    }

    /// クリップ内時刻（秒）。素材時刻への写像はコンポーネント側の仕事。
    pub fn clip_time(&self) -> f64 {
        self.clip_time
    }

    pub fn tps(&self) -> f64 {
        self.tps
    }

    /// アセット参照と素材時刻からテクスチャを取るプリミティブ。
    /// 未設定・未登録・Missing の参照は `-1`。
    pub fn get_texture(
        &mut self,
        asset_ref: AssetRef,
        start_seconds: f64,
        lookahead_seconds: f64,
    ) -> i64 {
        if asset_ref.is_nil() {
            return -1;
        }
        let Some(path) = self.asset_paths.get(&asset_ref).cloned() else {
            log::warn!(
                "asset `{asset_ref}` could not be resolved in the project asset registry, skipping"
            );
            return -1;
        };
        self.get_texture_at_path(&path, start_seconds, lookahead_seconds)
    }

    fn get_texture_at_path(
        &mut self,
        path: &str,
        start_seconds: f64,
        lookahead_seconds: f64,
    ) -> i64 {
        let range: Range<f64> = start_seconds..(start_seconds + lookahead_seconds.max(0.0));

        match self.path_to_stream.get(path).map(|s| *s) {
            Some(StreamState::Loaded(resource_id)) => {
                self.plugin_cache
                    .record(self.clip_id, path.to_string(), range);
                let has_frame = self
                    .streams
                    .get(&resource_id)
                    .map(|p| p.get_frame_at(start_seconds).is_some())
                    .unwrap_or(false);
                if has_frame { resource_id as i64 } else { -1 }
            }
            Some(StreamState::Loading) => -1,
            None => {
                self.path_to_stream
                    .insert(path.to_string(), StreamState::Loading);
                self.requested_paths
                    .lock_or_err()
                    .map(|mut g| g.push(path.to_string()))
                    .unwrap_or_else(|_| log::warn!("requested_paths lock poisoned"));
                -1
            }
        }
    }

    pub fn get_text_texture(
        &mut self,
        text: &str,
        style: TextStyle,
    ) -> Result<TextTextureHandle, Box<rhai::EvalAltResult>> {
        if text.is_empty() {
            return Ok(TextTextureHandle {
                id: style.cache_key(text),
                width: 0,
                height: 0,
            });
        }
        let mut cache = self
            .text_cache
            .lock_or_err()
            .map_err(|e| format!("text cache lock poisoned: {e}"))?;
        let (id, width, height) = cache.get_or_render(text, &style);
        Ok(TextTextureHandle { id, width, height })
    }

    pub fn set_transform(&mut self, transform: Mat4) {
        self.base_transform = transform;
    }

    pub fn apply_transform(&mut self, transform: Mat4) {
        self.base_transform *= transform;
    }

    fn is_texture_ref_drawable(&self, texture_ref: TextureRef) -> bool {
        match texture_ref {
            TextureRef::Stream(id) => self
                .streams
                .get(&id)
                .map(|player| player.dimensions())
                .is_some_and(|(w, h)| w > 0 && h > 0),
            TextureRef::Text(id) => self
                .text_cache
                .lock_or_err()
                .map(|cache| cache.dimensions(id).is_some_and(|(w, h)| w > 0 && h > 0))
                .unwrap_or(false),
        }
    }

    pub fn render_texture_with_transform(&mut self, texture_ref: TextureRef, transform: Mat4) {
        if !self.is_texture_ref_drawable(texture_ref) {
            return;
        }

        if let Ok(mut guard) = self.batches.lock_or_err() {
            guard.push(VertexBatch {
                vertices: Vertex::rect(0.0, 0.0, 1.0, 1.0, [1.0, 1.0, 1.0, 1.0]).to_vec(),
                texture_ref,
                transform: self.base_transform
                    * transform
                    * Mat4::from_translation(Vec3::new(-0.5, -0.5, 0.0)),
            });
        } else {
            log::warn!("batches lock poisoned");
        }
    }

    // 矩形指定。寸法チェックなし（従来挙動）
    pub fn render_texture_with_rect(
        &mut self,
        texture_ref: TextureRef,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) {
        if let Ok(mut guard) = self.batches.lock_or_err() {
            guard.push(VertexBatch {
                vertices: Vertex::rect(0.0, 0.0, 1.0, 1.0, [1.0, 1.0, 1.0, 1.0]).to_vec(),
                texture_ref,
                transform: self.base_transform
                    * Mat4::from_translation(Vec3::new(x as f32, y as f32, 0.0))
                    * Mat4::from_scale(Vec3::new(width as f32, height as f32, 1.0)),
            });
        } else {
            log::warn!("batches lock poisoned");
        }
    }

    pub fn into_parts(self) -> (Vec<VertexBatch>, Vec<String>) {
        // Rhai may retain a cloned context; drain shared output without requiring unique ownership.
        let batches = match self.batches.lock_or_err() {
            Ok(mut g) => std::mem::take(&mut *g),
            Err(error) => {
                log::error!("render batches lock poisoned, dropping output: {error}");
                Vec::new()
            }
        };
        let paths = match self.requested_paths.lock_or_err() {
            Ok(mut g) => std::mem::take(&mut *g),
            Err(error) => {
                log::error!("requested paths lock poisoned, dropping output: {error}");
                Vec::new()
            }
        };
        (batches, paths)
    }
}

pub(crate) fn transform_matrix(
    position: rhai::Array,
    rotation: rhai::Array,
    scale: rhai::Array,
) -> Result<Mat4, Box<rhai::EvalAltResult>> {
    fn vector(values: rhai::Array) -> Result<Vec3, Box<rhai::EvalAltResult>> {
        if values.len() != 3 {
            return Err("transform vectors must contain three numbers".into());
        }
        let mut result = [0.0; 3];
        for (out, value) in result.iter_mut().zip(values) {
            let number = value
                .clone()
                .try_cast::<f64>()
                .or_else(|| value.try_cast::<i64>().map(|v| v as f64))
                .ok_or_else(|| {
                    Box::<rhai::EvalAltResult>::from("transform vectors must contain numbers")
                })?;
            *out = number as f32;
            if !out.is_finite() {
                return Err("transform values must be finite".into());
            }
        }
        Ok(Vec3::from_array(result))
    }
    Ok(TransformValues {
        position: vector(position)?.to_array(),
        rotation: vector(rotation)?.to_array(),
        scale: vector(scale)?.to_array(),
    }
    .matrix())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformValues {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

impl TransformValues {
    pub fn matrix(self) -> Mat4 {
        let rotation = Vec3::from_array(self.rotation) * (std::f32::consts::PI / 180.0);
        Mat4::from_scale_rotation_translation(
            Vec3::from_array(self.scale),
            Quat::from_euler(EulerRot::XYZ, rotation.x, rotation.y, rotation.z),
            Vec3::from_array(self.position),
        )
    }
}

fn read_rhai_vector(fields: &rhai::Map, key: &str) -> Result<[f32; 3], Box<rhai::EvalAltResult>> {
    let values = fields
        .get(key)
        .cloned()
        .and_then(rhai::Dynamic::try_cast::<rhai::Array>)
        .ok_or_else(|| {
            Box::<rhai::EvalAltResult>::from(format!("transform property `{key}` must be an array"))
        })?;
    if values.len() != 3 {
        return Err(
            format!("transform property `{key}` must contain exactly three numbers").into(),
        );
    }

    let mut vector = [0.0; 3];
    for (output, value) in vector.iter_mut().zip(values) {
        let number = value
            .clone()
            .try_cast::<f64>()
            .or_else(|| value.try_cast::<i64>().map(|v| v as f64))
            .ok_or_else(|| {
                Box::<rhai::EvalAltResult>::from(format!(
                    "transform property `{key}` must contain numbers"
                ))
            })?;
        *output = number as f32;
        if !number.is_finite() || !output.is_finite() {
            return Err(format!("transform property `{key}` must contain finite numbers").into());
        }
    }
    Ok(vector)
}

// スカラー引数。int / float 混在可、非有限はエラー
fn mat4_scalar(value: rhai::Dynamic) -> Result<f32, Box<rhai::EvalAltResult>> {
    let number = value
        .clone()
        .try_cast::<f64>()
        .or_else(|| value.try_cast::<i64>().map(|v| v as f64))
        .ok_or_else(|| Box::<rhai::EvalAltResult>::from("mat4 arguments must be numbers"))?;
    let number = number as f32;
    if !number.is_finite() {
        return Err("mat4 arguments must be finite".into());
    }
    Ok(number)
}

fn mat4_vec3(
    x: rhai::Dynamic,
    y: rhai::Dynamic,
    z: rhai::Dynamic,
) -> Result<Vec3, Box<rhai::EvalAltResult>> {
    Ok(Vec3::new(mat4_scalar(x)?, mat4_scalar(y)?, mat4_scalar(z)?))
}

pub(crate) fn mat4_translation(
    x: rhai::Dynamic,
    y: rhai::Dynamic,
    z: rhai::Dynamic,
) -> Result<Mat4, Box<rhai::EvalAltResult>> {
    Ok(Mat4::from_translation(mat4_vec3(x, y, z)?))
}

pub(crate) fn mat4_scale(
    x: rhai::Dynamic,
    y: rhai::Dynamic,
    z: rhai::Dynamic,
) -> Result<Mat4, Box<rhai::EvalAltResult>> {
    Ok(Mat4::from_scale(mat4_vec3(x, y, z)?))
}

// 回転は度、XYZ順。transform プロパティと同じ規約
pub(crate) fn mat4_rotation(
    x: rhai::Dynamic,
    y: rhai::Dynamic,
    z: rhai::Dynamic,
) -> Result<Mat4, Box<rhai::EvalAltResult>> {
    let rotation = mat4_vec3(x, y, z)? * (std::f32::consts::PI / 180.0);
    Ok(Mat4::from_quat(Quat::from_euler(
        EulerRot::XYZ,
        rotation.x,
        rotation.y,
        rotation.z,
    )))
}

pub const DEFAULT_LOOKAHEAD_SECONDS: f64 = 1.0;

/// 描画系 API をエンジンへ登録する。
///
/// `get_texture` のメディア読み取りは `media` 権限がある場合だけ登録する。
/// それ以外（変換・描画・時刻）は描画の本体として常時登録する。
pub(crate) fn register_render_api(engine: &mut rhai::Engine, manifest: &PluginManifest) {
    super::props::register_props_api(engine);
    engine.register_type_with_name::<PluginRenderContext>("RenderContext");
    engine.register_type_with_name::<Mat4>("Mat4");
    engine.register_fn("mat4_trs", transform_matrix);
    engine.register_fn("mat4_translation", mat4_translation);
    engine.register_fn("mat4_scale", mat4_scale);
    engine.register_fn("mat4_rotation", mat4_rotation);
    // A * B は B を先に適用
    engine.register_fn("*", |a: Mat4, b: Mat4| a * b);
    engine.register_fn(
        "as_mat4",
        |fields: rhai::Map| -> Result<Mat4, Box<rhai::EvalAltResult>> {
            let position = read_rhai_vector(&fields, "position")?;
            let rotation = read_rhai_vector(&fields, "rotation")?;
            let scale = read_rhai_vector(&fields, "scale")?;
            Ok(TransformValues {
                position,
                rotation,
                scale,
            }
            .matrix())
        },
    );
    engine.register_fn(
        "set_transform",
        |ctx: &mut PluginRenderContext, matrix: Mat4| ctx.set_transform(matrix),
    );
    engine.register_fn(
        "apply_transform",
        |ctx: &mut PluginRenderContext, matrix: Mat4| ctx.apply_transform(matrix),
    );

    if manifest.has_permission(PluginPermission::Media) {
        engine.register_fn(
            "get_texture",
            |ctx: &mut PluginRenderContext, asset_ref: AssetRef, start: f64, lookahead: f64| {
                ctx.get_texture(asset_ref, start, lookahead)
            },
        );
        engine.register_fn(
            "get_texture",
            |ctx: &mut PluginRenderContext, asset_ref: AssetRef, start: f64| {
                ctx.get_texture(asset_ref, start, DEFAULT_LOOKAHEAD_SECONDS)
            },
        );
    }

    // i64 は get_texture の返り値。負は無効
    engine.register_fn(
        "render_texture",
        |ctx: &mut PluginRenderContext, tex: i64, transform: Mat4| {
            if let Ok(id) = u32::try_from(tex) {
                ctx.render_texture_with_transform(TextureRef::Stream(id), transform);
            }
        },
    );
    engine.register_fn(
        "render_texture",
        |ctx: &mut PluginRenderContext, tex: i64, x: f64, y: f64, w: f64, h: f64| {
            if let Ok(id) = u32::try_from(tex) {
                ctx.render_texture_with_rect(TextureRef::Stream(id), x, y, w, h);
            }
        },
    );

    engine.register_fn("clip_time", |ctx: &mut PluginRenderContext| ctx.clip_time());
    engine.register_fn("tps", |ctx: &mut PluginRenderContext| ctx.tps());
}
