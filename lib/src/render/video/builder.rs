use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use crate::{
    plugin::{
        clip::component::{RuntimeDefinition, Scheduler},
        property::PropertyKey,
        script::render::PluginRenderContext,
    },
    project::{
        Clip,
        clip::{ClipBindingValue, ShaderStackEntry},
        ids::ResourceId,
    },
    render::{RenderContext, vertex::Vertex},
    util::result::LockExt,
};
use glam::Mat4;

/// 1 つのテクスチャと変換行列をまとめた頂点バッチです。
///
/// `texture_id` でどのビデオテクスチャを使用するかを識別します。
pub struct VertexBatch {
    pub vertices: Vec<Vertex>,
    pub texture_id: ResourceId,
    pub transform: Mat4,
}

/// `build_vertices` の結果です。
///
/// `batches` が描画対象の頂点バッチ列、`deformations` がそのうち
/// シェーダスタックを持つクリップのバッチ範囲と変形入力です。
/// スタックが空のクリップは `deformations` に現れず、従来どおり描画されます。
pub struct VertexBuildOutput<'a> {
    pub batches: Vec<VertexBatch>,
    pub deformations: Vec<ClipDeformation<'a>>,
}

/// クリップ 1 件分の頂点変形入力です。
///
/// `batch_range` は `VertexBuildOutput::batches` のうちこのクリップが
/// 生成した範囲を指します。変形は常にこのフレームで構築された元の
/// 頂点列を入力とするため、フレームをまたいだ累積は起きません。
pub struct ClipDeformation<'a> {
    pub batch_range: Range<usize>,
    /// クリップ内時刻（秒）。`core:time` の供給値です。
    pub clip_time: f64,
    /// クリップのシェーダスタック（適用順）。クリップ本体からの借用で、
    /// フレーム構築中だけ使われる。
    pub shader_stack: &'a [ShaderStackEntry],
    /// クリップのプロパティ（借用）。シェーダの `[[requires]]` 先コンポーネントの
    /// プロパティ Map の構築に使います。
    pub properties: &'a HashMap<PropertyKey, ClipBindingValue>,
    /// クリップ種別のコンポーネント構成。`[[requires]]` 先の解決に使います。
    pub runtime_def: Arc<RuntimeDefinition>,
}

/// レンダリングコンテキストから頂点バッチを構築します。
///
/// スナップショット内の描画対象クリップ（実行順）について
/// コンポーネントスケジューラを実行し、プラグインから頂点バッチを取得します。
/// シェーダスタックを持つクリップについては、そのバッチ範囲とクリップ内時刻を
/// `VertexBuildOutput::deformations` に記録し、描画側で compute 変形を適用します。
///
/// スクリプトへ渡す時刻はクリップ内時刻だけです。素材時刻への写像
/// （source_offset 等）は各コンポーネントのスクリプトが自分の
/// プロパティから計算します。アセット参照の実パス解決済み表は
/// スナップショットからそのまま渡し、どのアセットをいつ読むかは
/// コンポーネントが `get_texture` プリミティブで決めます。
///
/// # スケジューラ
///
/// コンポーネントが宣言する能力（`frame-provider`, `prefetchable` 等）に
/// 基づき、各標準関数（`render_frame`, `prefetch` …）をフックタイミング順に
/// 呼び出します。
pub fn build_vertices<'a>(ctx: &RenderContext<'a>) -> VertexBuildOutput<'a> {
    let mut batches = vec![];
    let mut deformations = vec![];

    for clip in &ctx.snapshot.clips {
        let Ok(loader) = ctx.plugin_loader.read_or_err() else {
            log::warn!("plugin_loader lock poisoned, skipping clip");
            continue;
        };

        let Ok(runtime_def) = loader.resolve_component_definition(&clip.kind_id) else {
            log::warn!(
                "no component definition for clip kind {}, skipping render",
                clip.kind_id.full()
            );
            continue;
        };

        let clip_time = compute_clip_seconds(clip, ctx.snapshot.tps, ctx.current_frame);

        let mut render_ctx = PluginRenderContext::new(
            clip.id,
            clip_time,
            ctx.snapshot.tps,
            Mat4::IDENTITY,
            Arc::clone(&ctx.snapshot.asset_paths),
            Arc::clone(ctx.path_to_stream),
            Arc::clone(ctx.streams),
            Arc::clone(ctx.media_fetch_cache),
        );

        let scheduler = Scheduler::new();
        if let Err(e) = scheduler.run_clip_with_properties(
            &*loader,
            &clip.properties,
            &runtime_def,
            &mut render_ctx,
        ) {
            log::warn!("component scheduler failed for clip {}: {e}", clip.id);
        }

        let batch_start = batches.len();
        let (plugin_batches, requested_paths) = render_ctx.into_parts();
        batches.extend(plugin_batches);
        for path in requested_paths {
            ctx.media_fetch_cache.record_init_request(path);
        }

        // シェーダスタックを持つクリップは、生成したバッチ範囲を
        // 変形対象として記録する。`[[requires]]` 解決のため、プロパティと
        // コンポーネント構成も一緒に渡す。
        if !clip.shader_stack.is_empty() && batches.len() > batch_start {
            deformations.push(ClipDeformation {
                batch_range: batch_start..batches.len(),
                clip_time,
                shader_stack: &clip.shader_stack,
                properties: &clip.properties,
                runtime_def: Arc::clone(&runtime_def),
            });
        }
    }
    VertexBuildOutput {
        batches,
        deformations,
    }
}

fn compute_clip_seconds(clip: &Clip, global_tps: f64, current_frame: i64) -> f64 {
    let relative_frame = current_frame - clip.position;
    if relative_frame < 0 {
        return 0.0;
    }
    relative_frame as f64 / global_tps
}

#[cfg(test)]
#[path = "../../../tests/unit/render/video/builder_tests.rs"]
mod tests;
