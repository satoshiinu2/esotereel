use std::collections::HashMap;
use esotereel_lib::{
    plugin::{NamespacedID, property::PropertyKey},
    project::{
        Clip, Project, TimelineTick,
        clip::{ClipBindingValue, ShaderStackEntry},
        command::{ClipMoveHistoryCtx, ClipResizeHistoryCtx},
        ids::{ClipId, LayerId, TimelineId},
    },
    util::result::EsotereelError,
};

pub(crate) mod commands;
pub(crate) mod history;

/// クリップを一括移動する。重なりがある場合は全クリップを元に戻す。
///
/// 移動ではプロパティ（source_offset 等）を追随させない。追随は
/// 左エッジ変更（トリム・分割）のときだけ行う。
pub(crate) fn clip_move_mul_core(
    project: &mut Project,
    timeline_id: TimelineId,
    moved_clips: &[ClipMoveHistoryCtx],
) -> anyhow::Result<()> {
    // 移動先レイヤーの存在を、クリップを取り出す前に確認する。
    // 取り出し後に配置が失敗すると、クリップが行き場を失って消えてしまう。
    {
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        for ctx in moved_clips {
            if timeline.get_layer(ctx.new_layer_id).is_none() {
                return Err(EsotereelError::LayerNotFound(ctx.new_layer_id).into());
            }
        }
    }

    let extracted = {
        let timeline = project
            .timeline_mut(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

        // (src_layer_id, dest_layer_id, orig_pos, orig_dur, new_pos, new_dur, clip)
        let mut extracted: Vec<(LayerId, LayerId, i64, i64, i64, i64, Clip)> = Vec::new();

        // クリップの取り出し処理
        // remove_clip_by_id が所属レイヤーの検索・除去・Clip実体の取り出しを一括でやってくれる
        for ctx in moved_clips {
            // 未読みクリップの取り出し失敗（読み込みエラー）を
            // 「存在しない」として黙って飛ばさない。
            if timeline.get_placement(ctx.clip_id).is_none() {
                return Err(EsotereelError::ClipNotFound(ctx.clip_id).into());
            }
            timeline.ensure_clip_loaded(ctx.clip_id)?;
            if let Some((clip, src_layer_id)) = timeline.remove_clip_by_id(ctx.clip_id) {
                let original_position = clip.position();
                let original_duration = clip.duration;

                let dest_layer_id = ctx.new_layer_id;
                let new_position = ctx.new_position;
                let new_duration = ctx.new_duration;

                extracted.push((
                    src_layer_id,
                    dest_layer_id,
                    original_position,
                    original_duration,
                    new_position,
                    new_duration,
                    clip,
                ));
            }
        }
        extracted
    };

    // 重なり判定
    let timeline_ref = project
        .timeline_ref(timeline_id)
        .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

    let exclude_ids: Vec<_> = moved_clips.iter().map(|ctx| ctx.clip_id).collect();
    let has_overlap = extracted
        .iter()
        .any(|(_, dest_layer_id, _, _, new_pos, new_dur, _)| {
            !timeline_ref.can_place_clip_at(*dest_layer_id, *new_pos, *new_dur, &exclude_ids)
        });

    let timeline = project
        .timeline_mut(timeline_id)
        .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

    if has_overlap {
        // 重なりがある場合は元に戻す
        for (src_layer_id, _dest_layer_id, orig_pos, orig_dur, _new_pos, _new_dur, mut clip) in
            extracted
        {
            clip.set_position(orig_pos);
            clip.duration = orig_dur;
            timeline.place_clip(src_layer_id, clip)?;
        }
        return Ok(());
    }

    // 2. 移動先に配置
    for (
        _src_layer_id,
        dest_layer_id,
        _orig_pos,
        _orig_dur,
        new_pos,
        new_dur,
        mut clip,
    ) in extracted
    {
        clip.set_position(new_pos);
        clip.duration = new_dur;
        timeline.place_clip(dest_layer_id, clip)?;
    }

    Ok(())
}

/// クリップを一括リサイズし、実際に適用された `(clip_id, 位置デルタティック)` の
/// 一覧を返す。位置デルタは左エッジ変更時のみ含まれ、呼び出し側が
/// プラグインへの移動通知に使う。重なりにより適用されなかったクリップは
/// 含まれない。
pub(crate) fn clip_resize_core(
    project: &mut Project,
    timeline_id: TimelineId,
    resized_clips: &[ClipResizeHistoryCtx],
) -> anyhow::Result<Vec<(ClipId, TimelineTick)>> {
    // 重なり判定
    {
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        let exclude_ids: Vec<_> = resized_clips.iter().map(|c| c.clip_id).collect();
        for ctx in resized_clips {
            // レイヤーは配置側で分かるため、実体読み込みは不要。
            let layer_id = timeline
                .layer_of_clip(ctx.clip_id)
                .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;
            if !timeline.can_place_clip_at(
                layer_id,
                ctx.new_position,
                ctx.new_duration,
                &exclude_ids,
            ) {
                return Ok(Vec::new());
            }
        }
    }

    let timeline = project
        .timeline_mut(timeline_id)
        .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

    // クリップの取り出し処理
    let mut extracted = Vec::new();
    for ctx in resized_clips {
        // 読み込み失敗を ClipNotFound と誤報しない。
        timeline.ensure_clip_loaded(ctx.clip_id)?;
        let (clip, layer_id) = timeline
            .remove_clip_by_id(ctx.clip_id)
            .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;
        extracted.push((layer_id, ctx, clip));
    }

    // 新しい位置・長さで同じレイヤーに置き直す。
    // オフセット（source_offset 等）の追随はコアでは行わず、
    // クリップ移動通知（clip-move-observable）を通じてプラグイン側で行う。
    let mut applied: Vec<(ClipId, TimelineTick)> = Vec::new();
    for (layer_id, ctx, mut clip) in extracted {
        clip.set_position(ctx.new_position);
        clip.duration = ctx.new_duration;
        let clip_id = clip.id;
        timeline.place_clip(layer_id, clip)?;

        if ctx.left_edge && ctx.position_delta != 0 {
            applied.push((clip_id, ctx.position_delta));
        }
    }

    Ok(applied)
}

pub(crate) fn clip_add_core(
    project: &mut Project,
    timeline_id: TimelineId,
    layer_id: LayerId,
    position: TimelineTick,
    duration: TimelineTick,
    kind_id: NamespacedID,
    properties: HashMap<PropertyKey, ClipBindingValue>,
    shader_stack: Vec<ShaderStackEntry>,
    preferred_clip_id: Option<ClipId>,
) -> anyhow::Result<ClipId> {
    if let Some(existing) = preferred_clip_id {
        project.id_generator_mut().observe_clip(existing);
        let timeline = project
            .timeline_mut(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        let mut clip = Clip::new(existing, position, duration, kind_id, properties);
        clip.set_shader_stack(shader_stack);
        timeline.place_clip(layer_id, clip)?;
        return Ok(existing);
    }

    let clip_id = project.new_clip_in_timeline(
        timeline_id,
        layer_id,
        position,
        duration,
        kind_id,
        properties,
    )?;
    if !shader_stack.is_empty() {
        let timeline = project
            .timeline_mut(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        timeline.ensure_clip_loaded(clip_id)?;
        let clip = timeline
            .get_clip_mut(clip_id)
            .ok_or(EsotereelError::ClipNotFound(clip_id))?;
        clip.set_shader_stack(shader_stack);
        timeline.touch_upsert(clip_id);
    }

    Ok(clip_id)
}
