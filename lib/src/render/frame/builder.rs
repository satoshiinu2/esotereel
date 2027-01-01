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
        clip::{ClipBindingValue, ShaderStackEntry},
        ids::ResourceId,
    },
    render::{RenderContext, text::TextTextureId, vertex::Vertex},
    util::result::LockExt,
};
use glam::Mat4;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TextureRef {
    Stream(ResourceId),
    Text(TextTextureId),
}

/// 1 つのテクスチャと変換行列をまとめた頂点バッチです。
///
/// `texture_id` でどのビデオテクスチャを使用するかを識別します。
pub struct VertexBatch {
    pub vertices: Vec<Vertex>,
    pub texture_ref: TextureRef,
    pub transform: Mat4,
}

/// `build_vertices` 結果。`deformations` はシェーダスタック持ちクリップの
/// バッチ範囲と変形入力（スタック空は現れず通常描画）
pub struct VertexBuildOutput<'a> {
    pub batches: Vec<VertexBatch>,
    pub deformations: Vec<ClipDeformation<'a>>,
}

/// クリップ1件分の変形入力。入力は常に当フレームの元頂点列のため
/// フレーム跨ぎ累積なし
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

/// 頂点バッチ構築。描画対象クリップ（実行順）ごとにスケジューラを実行し
/// プラグインからバッチ取得。シェーダスタック持ちはバッチ範囲とクリップ内
/// 時刻を `VertexBuildOutput::deformations` に記録
///
/// スクリプトへ渡す時刻はクリップ内時刻のみ。素材時刻への写像
/// （source_offset 等）は各コンポーネントが自プロパティから計算。実パス表は
/// スナップショットからそのまま渡し、読むアセットは `get_texture` で
/// コンポーネントが決める。能力（`frame-provider` 等）の標準関数は
/// フックタイミング順に呼ぶ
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

        let clip_time = clip.seconds_at(ctx.current_frame, ctx.snapshot.tps);

        let mut render_ctx = PluginRenderContext::new(
            clip.id,
            clip_time,
            ctx.snapshot.tps,
            Mat4::IDENTITY,
            Arc::clone(&ctx.snapshot.asset_paths),
            Arc::clone(ctx.path_to_stream),
            Arc::clone(ctx.streams),
            Arc::clone(ctx.text_cache),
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

#[cfg(test)]
#[path = "../../../tests/unit/render/video/builder_tests.rs"]
mod tests;
