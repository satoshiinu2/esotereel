use std::collections::{HashMap, HashSet};

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader,
        clip::component::{ComponentCapability, Scheduler},
        property::{PropertyKey, PropertyPath, value::FieldValue},
    },
    project::{
        Clip, Project, Resolution, TimelineTick,
        clip::ClipBindingValue,
        command::{
            ClipMoveHistoryCtx, ClipResizeHistoryCtx, ClipSplitHistoryCtx, CommandHistory,
            CommandRequest,
        },
        ids::{ClipId, TimelineId},
        layer::LayerRemoveStrategy,
    },
    util::result::EsotereelError,
};

use crate::{
    assets::resolve_asset_ref_paths,
    project::{clip_add_core, clip_move_mul_core, clip_resize_core},
};

pub fn command_to_history(
    project: &mut Project,
    timeline_id: TimelineId,
    request: CommandRequest,
) -> anyhow::Result<CommandHistory> {
    let history = match request {
        CommandRequest::ClipsMove { clips } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            let entries: anyhow::Result<Vec<_>> = clips
                .into_iter()
                .map(|ctx| -> anyhow::Result<ClipMoveHistoryCtx> {
                    // 位置・長さ・レイヤーは配置側にあるため、実体を
                    // 読み込まなくても履歴が作れる（遅延読み込み対応）。
                    let placement = timeline
                        .get_placement(ctx.clip_id)
                        .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;

                    // ステールネス検出：クライアントが認識しているベース値とサーバー現在値を比較
                    if placement.position != ctx.base_position
                        || placement.duration != ctx.base_duration
                    {
                        anyhow::bail!(EsotereelError::StaleRequest(format!("stale move request for clip {}: client base ({}, {}) != server current ({}, {})",
                            ctx.clip_id, ctx.base_position, ctx.base_duration, placement.position, placement.duration)));
                    }

                    Ok(ClipMoveHistoryCtx {
                        clip_id: ctx.clip_id,
                        old_position: placement.position,
                        old_duration: placement.duration,
                        old_layer_id: placement.layer_id,
                        new_position: ctx.new_position,
                        new_duration: ctx.new_duration,
                        new_layer_id: ctx.new_layer_id,
                    })
                })
                .collect();
            CommandHistory::ClipsMove { clips: entries? }
        }
        CommandRequest::ClipsResize { clips } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            let entries: anyhow::Result<Vec<_>> = clips
                .into_iter()
                .map(|ctx| -> anyhow::Result<ClipResizeHistoryCtx> {
                    // 位置・長さは配置側にあるため、実体を読み込まなくても
                    // 履歴が作れる（遅延読み込み対応）。
                    let placement = timeline
                        .get_placement(ctx.clip_id)
                        .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;

                    // ステールネス検出：クライアントが認識しているベース値とサーバー現在値を比較
                    if placement.position != ctx.base_position
                        || placement.duration != ctx.base_duration
                    {
                        anyhow::bail!(EsotereelError::StaleRequest(format!("stale resize request for clip {}: client base ({}, {}) != server current ({}, {})",
                            ctx.clip_id, ctx.base_position, ctx.base_duration, placement.position, placement.duration)));
                    }

                    let position_delta = ctx.new_position - placement.position;
                    let duration_delta = ctx.new_duration - placement.duration;

                    Ok(ClipResizeHistoryCtx {
                        clip_id: ctx.clip_id,
                        left_edge: ctx.left_edge,
                        old_position: placement.position,
                        old_duration: placement.duration,
                        new_position: ctx.new_position,
                        new_duration: ctx.new_duration,
                        position_delta,
                        duration_delta,
                    })
                })
                .collect();
            CommandHistory::ClipsResize { clips: entries? }
        }
        CommandRequest::ClipsSplit { clips } => {
            if clips.is_empty() {
                anyhow::bail!(EsotereelError::InvalidInput(
                    "split request must contain at least one clip".to_string()
                ));
            }
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            let mut seen: HashSet<ClipId> = HashSet::new();
            let mut entries: Vec<ClipSplitHistoryCtx> = Vec::with_capacity(clips.len());
            for ctx in clips {
                if !seen.insert(ctx.clip_id) {
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "duplicate clip {} in split request",
                        ctx.clip_id
                    )));
                }
                let placement = timeline
                    .get_placement(ctx.clip_id)
                    .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;

                if placement.position != ctx.base_position
                    || placement.duration != ctx.base_duration
                {
                    anyhow::bail!(EsotereelError::StaleRequest(format!(
                        "stale split request for clip {}: client base ({}, {}) != server current ({}, {})",
                        ctx.clip_id,
                        ctx.base_position,
                        ctx.base_duration,
                        placement.position,
                        placement.duration
                    )));
                }

                let end = placement
                    .position
                    .checked_add(placement.duration)
                    .ok_or_else(|| {
                        anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                            "clip {} end position overflows",
                            ctx.clip_id
                        )))
                    })?;
                if ctx.split_position <= placement.position || ctx.split_position >= end {
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "split position {} is not inside clip {} ({}..{})",
                        ctx.split_position, ctx.clip_id, placement.position, end
                    )));
                }

                // 右半分へ引き継ぐ種別・プロパティ・シェーダスタックは
                // 実体側にあるため、未読みでも先に読み込む。
                timeline.ensure_clip_body_loaded(ctx.clip_id)?;
                let clip = timeline
                    .get_clip(ctx.clip_id)
                    .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;

                entries.push(ClipSplitHistoryCtx {
                    clip_id: ctx.clip_id,
                    right_clip_id: None,
                    layer_id: placement.layer_id,
                    old_position: placement.position,
                    old_duration: placement.duration,
                    split_position: ctx.split_position,
                    kind_id: clip.kind_id.clone(),
                    original_properties: clip.properties.clone(),
                    right_properties: None,
                    shader_stack: clip.shader_stack().to_vec(),
                });
            }
            CommandHistory::ClipsSplit { clips: entries }
        }
        CommandRequest::AddClip {
            layer_id,
            position,
            duration,
            kind_id,
            properties,
            shader_stack,
            drop_source_path,
        } => CommandHistory::AddClip {
            clip_id: None,
            layer_id,
            position,
            duration,
            kind_id,
            properties,
            shader_stack,
            drop_source_path,
        },
        CommandRequest::AddLayer {
            parent_folder_id: parent_layer_id,
            insert_index,
            name,
        } => {
            // AddLayerではIDが確定していないので、履歴にはIDを含めない
            // 実際のIDは実行時に確定する
            CommandHistory::AddLayer {
                layer_id: None,
                parent_layer_id,
                insert_index,
                name,
            }
        }
        CommandRequest::AddFolder {
            parent_folder_id: parent_layer_id,
            insert_index,
            name,
        } => {
            // AddFolderではIDが確定していないので、履歴にはIDを含めない
            // 実際のIDは実行時に確定する
            CommandHistory::AddFolder {
                folder_id: None,
                parent_layer_id,
                insert_index,
                name,
            }
        }
        CommandRequest::RemoveClips { clip_ids } => {
            if clip_ids.is_empty() {
                anyhow::bail!(EsotereelError::InvalidInput(
                    "remove request must contain at least one clip".to_string()
                ));
            }
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            let mut seen: HashSet<ClipId> = HashSet::new();
            let mut entries = Vec::with_capacity(clip_ids.len());
            for clip_id in clip_ids {
                if !seen.insert(clip_id) {
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "duplicate clip {clip_id} in remove request"
                    )));
                }
                let placement = timeline
                    .get_placement(clip_id)
                    .ok_or(EsotereelError::ClipNotFound(clip_id))?;
                timeline.ensure_clip_body_loaded(clip_id)?;
                let clip = timeline
                    .get_clip(clip_id)
                    .ok_or(EsotereelError::ClipNotFound(clip_id))?;
                entries.push(CommandHistory::RemoveClip {
                    clip_id,
                    layer_id: placement.layer_id,
                    position: placement.position,
                    duration: placement.duration,
                    kind_id: clip.kind_id.clone(),
                    properties: clip.properties.clone(),
                    shader_stack: clip.shader_stack().to_vec(),
                });
            }
            CommandHistory::Batch { entries }
        }
        CommandRequest::SetTimelineResolution { width, height } => {
            let timeline = project
                .timeline_ref(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            CommandHistory::SetTimelineResolution {
                old_resolution: timeline.resolution(),
                new_resolution: Resolution::new(width, height),
            }
        }
        CommandRequest::SetClipShaderStack { clip_id, stack } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            // 旧スタックは実体側にあるため、先に読み込む。
            timeline.ensure_clip_body_loaded(clip_id)?;

            let clip = timeline
                .get_clip(clip_id)
                .ok_or(EsotereelError::ClipNotFound(clip_id))?;

            CommandHistory::SetClipShaderStack {
                clip_id,
                old_stack: clip.shader_stack().to_vec(),
                new_stack: stack,
            }
        }
        CommandRequest::SetClipPropertyValue {
            clip_id,
            key,
            value,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            // 旧値は実体側にあるため、先に読み込む。
            timeline.ensure_clip_body_loaded(clip_id)?;

            let clip = timeline
                .get_clip(clip_id)
                .ok_or(EsotereelError::ClipNotFound(clip_id))?;

            // Capture the addressed leaf, so undo never overwrites sibling members.
            let old_value = clip
                .get_property_path(&key)
                .cloned()
                .map(ClipBindingValue::Static)
                .ok_or_else(|| {
                    anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                        "property path `{key}` not found"
                    )))
                })?;

            CommandHistory::SetClipPropertyValue {
                clip_id,
                key,
                old_value,
                new_value: value,
            }
        }
        CommandRequest::SetShaderStackPropertyValue {
            clip_id,
            stack_index,
            key,
            value,
        } => {
            if key.starts_with("core:") {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "core parameter `{key}` is supplied by lib and cannot be edited"
                )));
            }
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            // 旧値は実体側にあるため、先に読み込む。
            timeline.ensure_clip_body_loaded(clip_id)?;

            let clip = timeline
                .get_clip(clip_id)
                .ok_or(EsotereelError::ClipNotFound(clip_id))?;

            let entry = clip.shader_stack.get(stack_index as usize).ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                    "shader stack index {stack_index} out of range for clip {clip_id}"
                )))
            })?;

            CommandHistory::SetShaderStackPropertyValue {
                clip_id,
                stack_index,
                old_value: entry.properties.get(&key).cloned(),
                key,
                new_value: value,
            }
        }
    };

    Ok(history)
}

pub fn execute_command(
    project: &mut Project,
    timeline_id: TimelineId,
    command: &mut CommandHistory,
    loader: &PluginLoader,
) -> anyhow::Result<()> {
    match command {
        CommandHistory::ClipsMove { clips } => {
            // クリップ全体の移動では clip-move-observable を通知しない。
            // 通知は左エッジ変更（トリム・分割）専用で、素材の開始位置
            // （source_offset 等）を内容がずれないよう追随させるためのもの。
            // 移動でも追随させると、配置位置の分だけ素材時刻がずれる。
            clip_move_mul_core(project, timeline_id, clips.as_slice())?;
        }
        CommandHistory::ClipsResize { clips } => {
            let applied: std::collections::HashMap<ClipId, TimelineTick> =
                clip_resize_core(project, timeline_id, clips.as_slice())?
                    .into_iter()
                    .collect();
            for ctx in clips.iter() {
                if let Some(delta) = applied.get(&ctx.clip_id) {
                    if *delta != 0 {
                        apply_clip_move_notification(
                            project,
                            timeline_id,
                            loader,
                            ctx.clip_id,
                            *delta,
                        )?;
                    }
                }
            }
        }
        CommandHistory::ClipsSplit { clips } => {
            execute_clips_split(project, timeline_id, clips, loader)?;
        }
        CommandHistory::AddClip {
            clip_id,
            layer_id,
            position,
            duration,
            kind_id,
            properties,
            shader_stack,
            drop_source_path: _,
        } => {
            // 文字列で渡されたアセット参照を確定させる葉は、スキーマの
            // `asset-ref` 型宣言から解決する。定義が解決できなくても
            // クリップ追加自体は進める。
            let asset_ref_paths = resolve_asset_ref_paths(loader, kind_id);
            let actual_clip_id = clip_add_core(
                project,
                timeline_id,
                *layer_id,
                *position,
                *duration,
                kind_id.clone(),
                properties.clone(),
                shader_stack.clone(),
                &asset_ref_paths,
                *clip_id,
            )?;
            // 履歴のIDを実際のIDで更新
            *clip_id = Some(actual_clip_id);
        }
        CommandHistory::RemoveClip { clip_id, .. } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            if timeline.remove_clip_by_id(*clip_id).is_none() {
                return Err(EsotereelError::ClipNotFound(*clip_id).into());
            }
        }
        CommandHistory::Batch { entries } => {
            for entry in entries.iter_mut() {
                execute_command(project, timeline_id, entry, loader)?;
            }
        }
        CommandHistory::AddLayer {
            layer_id,
            parent_layer_id,
            insert_index,
            name,
        } => {
            let parent_layer_id = parent_layer_id.as_ref().copied();
            let insert_index = insert_index.as_ref().map(|x| *x as usize);

            // ID が確定済み（Redo・一括操作）ならその ID で再挿入する。
            let actual_layer_id = match *layer_id {
                Some(layer_id) => project.insert_layer_with_id_in_timeline(
                    timeline_id,
                    layer_id,
                    parent_layer_id,
                    insert_index,
                    name.to_string(),
                )?,
                None => project.insert_layer_in_timeline(
                    timeline_id,
                    parent_layer_id,
                    insert_index,
                    name.to_string(),
                )?,
            };
            // 履歴のIDを実際のIDで更新
            *layer_id = Some(actual_layer_id);
        }
        CommandHistory::AddFolder {
            folder_id,
            parent_layer_id,
            insert_index,
            name,
        } => {
            let parent_layer_id = parent_layer_id.as_ref().copied();
            let insert_index = insert_index.as_ref().map(|x| *x as usize);

            let actual_folder_id = project.insert_folder_in_timeline(
                timeline_id,
                parent_layer_id,
                insert_index,
                name.to_string(),
            )?;
            // 履歴のIDを実際のIDで更新
            *folder_id = Some(actual_folder_id);
        }
        CommandHistory::SetTimelineResolution {
            old_resolution: _,
            new_resolution,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.set_resolution(*new_resolution);
        }
        CommandHistory::SetClipShaderStack {
            clip_id,
            old_stack: _,
            new_stack,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.ensure_clip_body_loaded(*clip_id)?;
            let clip = timeline
                .get_clip_mut(*clip_id)
                .ok_or(EsotereelError::ClipNotFound(*clip_id))?;

            clip.set_shader_stack(new_stack.clone());
            timeline.touch_upsert(*clip_id);
        }
        CommandHistory::SetClipPropertyValue {
            clip_id,
            key,
            old_value: _,
            new_value: value,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.ensure_clip_body_loaded(*clip_id)?;
            let clip = timeline
                .get_clip_mut(*clip_id)
                .ok_or(EsotereelError::ClipNotFound(*clip_id))?;

            clip.set_property_path(key, value.clone())?;
            let root_value = clip
                .get_property_value(key.root())
                .ok_or_else(|| EsotereelError::PropertyRootNotFound(key.root().clone()))?
                .clone();
            timeline.touch_property_changed(*clip_id, key.root().clone(), root_value);
        }
        CommandHistory::SetShaderStackPropertyValue {
            clip_id,
            stack_index,
            key,
            old_value: _,
            new_value,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.ensure_clip_body_loaded(*clip_id)?;
            let clip = timeline
                .get_clip_mut(*clip_id)
                .ok_or(EsotereelError::ClipNotFound(*clip_id))?;

            let entry = clip
                .shader_stack
                .get_mut(*stack_index as usize)
                .ok_or_else(|| {
                    anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                        "shader stack index {stack_index} out of range for clip {clip_id}"
                    )))
                })?;
            entry.properties.insert(key.clone(), new_value.clone());
            timeline.touch_clip_upserted(*clip_id);
        }
    };
    Ok(())
}

pub fn execute_command_undo(
    project: &mut Project,
    timeline_id: TimelineId,
    command: CommandHistory,
    loader: &PluginLoader,
) -> anyhow::Result<()> {
    match command {
        CommandHistory::ClipsMove { clips } => {
            // クリップ移動のundoは、古い位置に戻すだけ（プロパティは動かない）。
            let undo_moves: Vec<_> = clips
                .iter()
                .map(|ctx| ClipMoveHistoryCtx {
                    clip_id: ctx.clip_id,
                    old_position: ctx.new_position,
                    old_duration: ctx.new_duration,
                    old_layer_id: ctx.new_layer_id,
                    new_position: ctx.old_position,
                    new_duration: ctx.old_duration,
                    new_layer_id: ctx.old_layer_id,
                })
                .collect();

            let mut undo_command = CommandHistory::ClipsMove { clips: undo_moves };
            execute_command(project, timeline_id, &mut undo_command, loader)?;
        }
        CommandHistory::ClipsResize { clips } => {
            // クリップリサイズのundoは、古い値に戻す（デルタも反転する）。
            let undo_resizes: Vec<_> = clips
                .iter()
                .map(|ctx| ClipResizeHistoryCtx {
                    clip_id: ctx.clip_id,
                    left_edge: ctx.left_edge,
                    old_position: ctx.new_position,
                    old_duration: ctx.new_duration,
                    new_position: ctx.old_position,
                    new_duration: ctx.old_duration,
                    position_delta: -ctx.position_delta,
                    duration_delta: -ctx.duration_delta,
                })
                .collect();

            let mut undo_command = CommandHistory::ClipsResize {
                clips: undo_resizes,
            };
            execute_command(project, timeline_id, &mut undo_command, loader)?;
        }
        CommandHistory::ClipsSplit { clips } => {
            undo_clips_split(project, timeline_id, &clips)?;
        }
        CommandHistory::AddClip { clip_id, .. } => {
            // クリップ追加のundoは、クリップを削除する
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            if let Some(id) = clip_id {
                timeline.remove_clip_by_id(id);
            }
        }
        CommandHistory::RemoveClip {
            clip_id,
            layer_id,
            position,
            duration,
            kind_id,
            properties,
            shader_stack,
        } => {
            let asset_ref_paths = resolve_asset_ref_paths(loader, &kind_id);
            clip_add_core(
                project,
                timeline_id,
                layer_id,
                position,
                duration,
                kind_id,
                properties,
                shader_stack,
                &asset_ref_paths,
                Some(clip_id),
            )?;
        }
        CommandHistory::Batch { entries } => {
            for entry in entries.into_iter().rev() {
                execute_command_undo(project, timeline_id, entry, loader)?;
            }
        }
        CommandHistory::AddLayer {
            layer_id,
            parent_layer_id: _,
            insert_index: _,
            name: _,
        } => {
            // レイヤー追加のundoは、レイヤーを削除する
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            if let Some(id) = layer_id {
                timeline.remove_layer(id);
            }
        }
        CommandHistory::AddFolder {
            folder_id,
            parent_layer_id: _,
            insert_index: _,
            name: _,
        } => {
            // フォルダー追加のundoは、フォルダーを削除する
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
            if let Some(id) = folder_id {
                timeline.remove_folder(id, LayerRemoveStrategy::Recursive)?;
            }
        }
        CommandHistory::SetTimelineResolution {
            old_resolution,
            new_resolution: _,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.set_resolution(old_resolution);
        }
        CommandHistory::SetClipShaderStack {
            clip_id,
            old_stack,
            new_stack: _,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.ensure_clip_body_loaded(clip_id)?;
            let clip = timeline
                .get_clip_mut(clip_id)
                .ok_or(EsotereelError::ClipNotFound(clip_id))?;

            clip.set_shader_stack(old_stack);
            timeline.touch_upsert(clip_id);
        }
        CommandHistory::SetClipPropertyValue {
            clip_id,
            key,
            old_value,
            new_value: _,
        } => {
            // プロパティ設定のundoは、古い値に戻す
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.ensure_clip_body_loaded(clip_id)?;
            let clip = timeline
                .get_clip_mut(clip_id)
                .ok_or(EsotereelError::ClipNotFound(clip_id))?;

            // 古い値を設定して通知
            clip.set_property_path(&key, old_value.clone())?;
            let root_value = clip
                .get_property_value(key.root())
                .ok_or_else(|| EsotereelError::PropertyRootNotFound(key.root().clone()))?
                .clone();
            timeline.touch_property_changed(clip_id, key.root().clone(), root_value);
        }
        CommandHistory::SetShaderStackPropertyValue {
            clip_id,
            stack_index,
            key,
            old_value,
            new_value: _,
        } => {
            let timeline = project
                .timeline_mut(timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;

            timeline.ensure_clip_body_loaded(clip_id)?;
            let clip = timeline
                .get_clip_mut(clip_id)
                .ok_or(EsotereelError::ClipNotFound(clip_id))?;

            let entry = clip
                .shader_stack
                .get_mut(stack_index as usize)
                .ok_or_else(|| {
                    anyhow::anyhow!(EsotereelError::InvalidInput(format!(
                        "shader stack index {stack_index} out of range for clip {clip_id}"
                    )))
                })?;
            match old_value {
                Some(value) => {
                    entry.properties.insert(key.clone(), value.clone());
                }
                // 未設定だった場合はキーを除去し、シェーダ定義のデフォルトへ戻す。
                None => {
                    entry.properties.remove(&key);
                }
            }
            timeline.touch_clip_upserted(clip_id);
        }
    }
    Ok(())
}

/// undo/redo の方向です。履歴エントリの照合で、現在値と比べる側
/// （新値か旧値か）を決めます。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HistoryDirection {
    Undo,
    Redo,
}

/// 履歴エントリが現在の状態に適用できるか照合します。
///
/// 接続別 undo の競合ポリシーです。自分の操作の後に他接続が対象を
/// 変更していたら、相手の作業を上書きせず、呼び出し側がエントリを
/// 捨てて次の候補へ進みます。照合は undo では「現在値 == エントリの
/// 新値」、redo では「現在値 == エントリの旧値」です。移動・リサイズ
/// では戻し先（進め先）に重なりが無いことも含めます。
///
/// 配置で判定できるものは配置（常駐）で判定し、実体が要るものだけ
/// チャンクを読み込みます。対象が無い・読み込みに失敗した場合は
/// 適用不可として扱います。
pub fn history_entry_applicable(
    project: &mut Project,
    timeline_id: TimelineId,
    command: &CommandHistory,
    direction: HistoryDirection,
    loader: &PluginLoader,
) -> bool {
    let undo = direction == HistoryDirection::Undo;
    match command {
        CommandHistory::ClipsMove { clips } => {
            let Some(timeline) = project.timeline_ref(timeline_id) else {
                return false;
            };
            let exclude_ids: Vec<ClipId> = clips.iter().map(|ctx| ctx.clip_id).collect();
            clips.iter().all(|ctx| {
                let (
                    position,
                    duration,
                    layer_id,
                    target_position,
                    target_duration,
                    target_layer_id,
                ) = if undo {
                    (
                        ctx.new_position,
                        ctx.new_duration,
                        ctx.new_layer_id,
                        ctx.old_position,
                        ctx.old_duration,
                        ctx.old_layer_id,
                    )
                } else {
                    (
                        ctx.old_position,
                        ctx.old_duration,
                        ctx.old_layer_id,
                        ctx.new_position,
                        ctx.new_duration,
                        ctx.new_layer_id,
                    )
                };
                timeline
                    .get_placement(ctx.clip_id)
                    .is_some_and(|placement| {
                        placement.position == position
                            && placement.duration == duration
                            && placement.layer_id == layer_id
                    })
                    && timeline.can_place_clip_at(
                        target_layer_id,
                        target_position,
                        target_duration,
                        &exclude_ids,
                    )
            })
        }
        CommandHistory::ClipsResize { clips } => {
            let Some(timeline) = project.timeline_ref(timeline_id) else {
                return false;
            };
            let exclude_ids: Vec<ClipId> = clips.iter().map(|ctx| ctx.clip_id).collect();
            clips.iter().all(|ctx| {
                let (position, duration, target_position, target_duration) = if undo {
                    (
                        ctx.new_position,
                        ctx.new_duration,
                        ctx.old_position,
                        ctx.old_duration,
                    )
                } else {
                    (
                        ctx.old_position,
                        ctx.old_duration,
                        ctx.new_position,
                        ctx.new_duration,
                    )
                };
                timeline
                    .get_placement(ctx.clip_id)
                    .is_some_and(|placement| {
                        placement.position == position
                            && placement.duration == duration
                            && timeline.can_place_clip_at(
                                placement.layer_id,
                                target_position,
                                target_duration,
                                &exclude_ids,
                            )
                    })
            })
        }
        CommandHistory::ClipsSplit { clips } => {
            split_history_applicable(project, timeline_id, clips, undo)
        }
        CommandHistory::AddClip {
            clip_id,
            layer_id,
            position,
            duration,
            kind_id,
            properties,
            shader_stack,
            ..
        } => {
            let Some(clip_id) = clip_id else {
                return false;
            };
            if !undo {
                // redo は再追加。同じ ID が既に居る・置き場所が塞がって
                // いる場合は触らない。
                let Some(timeline) = project.timeline_ref(timeline_id) else {
                    return false;
                };
                return timeline.get_placement(*clip_id).is_none()
                    && timeline.can_place_clip_at(*layer_id, *position, *duration, &[]);
            }
            // undo は削除。他接続が配置・プロパティ・シェーダスタックを
            // 変えていたら、その作業ごと消さないよう適用不可にする。
            {
                let Some(timeline) = project.timeline_ref(timeline_id) else {
                    return false;
                };
                let Some(placement) = timeline.get_placement(*clip_id) else {
                    return false;
                };
                if placement.layer_id != *layer_id
                    || placement.position != *position
                    || placement.duration != *duration
                {
                    return false;
                }
            }
            let Some(clip) = load_clip_body(project, timeline_id, *clip_id) else {
                return false;
            };
            if clip.kind_id != *kind_id || clip.shader_stack() != shader_stack.as_slice() {
                return false;
            }
            // 追加時にアセット参照の葉が文字列から AssetRef へ書き換わる
            // ため、その葉だけ比較から外す（execute_command と同じ
            // スキーマ型ベースの解決を使う）。
            let asset_ref_paths = resolve_asset_ref_paths(loader, kind_id);
            properties_unchanged(&clip.properties, properties, &asset_ref_paths)
        }
        CommandHistory::RemoveClip {
            clip_id,
            layer_id,
            position,
            duration,
            ..
        } => {
            let Some(timeline) = project.timeline_ref(timeline_id) else {
                return false;
            };
            if undo {
                timeline.get_placement(*clip_id).is_none()
                    && timeline.can_place_clip_at(*layer_id, *position, *duration, &[])
            } else {
                timeline.get_placement(*clip_id).is_some_and(|placement| {
                    placement.layer_id == *layer_id
                        && placement.position == *position
                        && placement.duration == *duration
                })
            }
        }
        CommandHistory::Batch { entries } => {
            batch_history_applicable(project, timeline_id, entries, direction, loader)
        }
        CommandHistory::AddLayer { layer_id, name, .. } => {
            let Some(layer_id) = layer_id else {
                return false;
            };
            let Some(timeline) = project.timeline_ref(timeline_id) else {
                return false;
            };
            if undo {
                // 中身が増えていたら削除しない。remove_layer は配置を
                // 孤立させるため、他接続のクリップを巻き込んでしまう。
                timeline
                    .get_layer(*layer_id)
                    .is_some_and(|layer| layer.clips.is_empty() && layer.name == *name)
            } else {
                timeline.get_layer(*layer_id).is_none()
            }
        }
        CommandHistory::AddFolder {
            folder_id, name, ..
        } => {
            let Some(folder_id) = folder_id else {
                return false;
            };
            let Some(timeline) = project.timeline_ref(timeline_id) else {
                return false;
            };
            if undo {
                // 中身が増えていたら再帰削除で巻き込まないよう適用不可。
                timeline
                    .get_folder(*folder_id)
                    .is_some_and(|folder| folder.children.is_empty() && folder.name == *name)
            } else {
                timeline.get_folder(*folder_id).is_none()
            }
        }
        CommandHistory::SetClipPropertyValue {
            clip_id,
            key,
            old_value,
            new_value,
        } => {
            let expected = if undo { new_value } else { old_value };
            load_clip_body(project, timeline_id, *clip_id)
                .is_some_and(|clip| clip.get_property_path(key) == expected.in_frame_of())
        }
        CommandHistory::SetShaderStackPropertyValue {
            clip_id,
            stack_index,
            key,
            old_value,
            new_value,
        } => {
            let expected: Option<&FieldValue> = if undo {
                Some(new_value)
            } else {
                old_value.as_ref()
            };
            load_clip_body(project, timeline_id, *clip_id).is_some_and(|clip| {
                clip.shader_stack
                    .get(*stack_index as usize)
                    .is_some_and(|entry| entry.properties.get(key) == expected)
            })
        }
        CommandHistory::SetClipShaderStack {
            clip_id,
            old_stack,
            new_stack,
        } => {
            let expected = if undo { new_stack } else { old_stack };
            load_clip_body(project, timeline_id, *clip_id)
                .is_some_and(|clip| clip.shader_stack() == expected.as_slice())
        }
        CommandHistory::SetTimelineResolution {
            old_resolution,
            new_resolution,
        } => {
            let expected = if undo { new_resolution } else { old_resolution };
            // set_resolution は無効寸法を既定解像度に置き換えるため、
            // 照合側も同じ正規化をして比べる。
            project.timeline_ref(timeline_id).is_some_and(|timeline| {
                timeline.resolution() == expected.valid_or(Resolution::default())
            })
        }
    }
}

/// Batch 履歴が現在の状態に適用できるか照合します。
///
/// 各エントリの照合に加え、Undo では Batch 自身が追加したレイヤーに
/// Batch 自身のクリップだけが入っている場合を許容します（単体の
/// AddLayer 照合では「中身が増えた」として弾かれるため）。
fn batch_history_applicable(
    project: &mut Project,
    timeline_id: TimelineId,
    entries: &[CommandHistory],
    direction: HistoryDirection,
    loader: &PluginLoader,
) -> bool {
    for entry in entries {
        if direction == HistoryDirection::Undo {
            if let CommandHistory::AddLayer {
                layer_id: Some(layer_id),
                name,
                ..
            } = entry
            {
                let batch_clip_ids: HashSet<ClipId> = entries
                    .iter()
                    .filter_map(|candidate| match candidate {
                        CommandHistory::AddClip {
                            clip_id: Some(clip_id),
                            layer_id: clip_layer_id,
                            ..
                        } if clip_layer_id == layer_id => Some(*clip_id),
                        _ => None,
                    })
                    .collect();
                let Some(timeline) = project.timeline_ref(timeline_id) else {
                    return false;
                };
                let Some(layer) = timeline.get_layer(*layer_id) else {
                    return false;
                };
                if layer.name != *name
                    || !layer
                        .clips
                        .values()
                        .all(|clip_id| batch_clip_ids.contains(clip_id))
                {
                    return false;
                }
                continue;
            }
        }
        if !history_entry_applicable(project, timeline_id, entry, direction, loader) {
            return false;
        }
    }
    true
}

/// 照合のためにクリップ実体を読み込んで返します。配置が無い・読み込みに
/// 失敗した場合は `None`（適用不可として扱われます）。
fn load_clip_body<'a>(
    project: &'a mut Project,
    timeline_id: TimelineId,
    clip_id: ClipId,
) -> Option<&'a Clip> {
    let timeline = project.timeline_mut(timeline_id)?;
    if let Err(e) = timeline.ensure_clip_loaded(clip_id) {
        log::warn!("history check: failed to load clip {clip_id}: {e:#}");
        return None;
    }
    timeline.get_clip(clip_id)
}

/// クリップ追加時のプロパティと現在値が同じかどうかを返します。
/// アセット参照の葉だけは追加時の書き換え（文字列 → AssetRef）を
/// 吸収するため、両側から取り除いて比べます。
fn properties_unchanged(
    current: &HashMap<PropertyKey, ClipBindingValue>,
    entry: &HashMap<PropertyKey, ClipBindingValue>,
    asset_ref_paths: &[PropertyPath],
) -> bool {
    if asset_ref_paths.is_empty() {
        return current == entry;
    }
    let mut current = current.clone();
    let mut entry = entry.clone();
    for path in asset_ref_paths {
        remove_property_leaf(&mut current, path);
        remove_property_leaf(&mut entry, path);
    }
    current == entry
}

fn remove_property_leaf(
    properties: &mut HashMap<PropertyKey, ClipBindingValue>,
    path: &PropertyPath,
) {
    let Some((last, parents)) = path.members().split_last() else {
        properties.remove(path.root());
        return;
    };
    let Some(ClipBindingValue::Static(value)) = properties.get_mut(path.root()) else {
        return;
    };
    let mut current = value;
    for member in parents {
        let FieldValue::Map(values) = current else {
            return;
        };
        let Some(next) = values.get_mut(member) else {
            return;
        };
        current = next;
    }
    if let FieldValue::Map(values) = current {
        values.remove(last);
    }
}

/// クリップ分割を実行します。左半分は元の ID のまま縮み、右半分は
/// 同じレイヤー・種別・プロパティ・シェーダスタックで追加されます。
///
/// 右半分の `source_offset` 等の追随は、左エッジリサイズと同じく
/// クリップ移動通知（`clip-move-observable`）でプラグインに任せます。
/// パッチは配置を変える前に計算し、最終プロパティを履歴へ確定させる
/// ため、Redo で追随が二重に適用されることはありません。
fn execute_clips_split(
    project: &mut Project,
    timeline_id: TimelineId,
    clips: &mut [ClipSplitHistoryCtx],
    loader: &PluginLoader,
) -> anyhow::Result<()> {
    if clips.is_empty() {
        anyhow::bail!(EsotereelError::InvalidInput(
            "split request must contain at least one clip".to_string()
        ));
    }

    // 変更前に全対象を検証し、途中で失敗して一部だけ分割される
    // 状態を避ける。
    {
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        let mut seen: HashSet<ClipId> = HashSet::new();
        for ctx in clips.iter() {
            ctx.validate_split_position()?;
            if !seen.insert(ctx.clip_id) {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "duplicate clip {} in split request",
                    ctx.clip_id
                )));
            }
            if let Some(right_clip_id) = ctx.right_clip_id {
                if !seen.insert(right_clip_id) {
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "duplicate clip {} in split request",
                        right_clip_id
                    )));
                }
                if timeline.get_placement(right_clip_id).is_some() {
                    anyhow::bail!(EsotereelError::InvalidInput(format!(
                        "right clip {} already exists",
                        right_clip_id
                    )));
                }
            }
            let placement = timeline
                .get_placement(ctx.clip_id)
                .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;
            if placement.layer_id != ctx.layer_id
                || placement.position != ctx.old_position
                || placement.duration != ctx.old_duration
            {
                anyhow::bail!(EsotereelError::StaleRequest(format!(
                    "stale split for clip {}: history base ({}, {}, layer {}) != server current ({}, {}, layer {})",
                    ctx.clip_id,
                    ctx.old_position,
                    ctx.old_duration,
                    ctx.layer_id,
                    placement.position,
                    placement.duration,
                    placement.layer_id
                )));
            }
        }
        // 右半分が他クリップと重ならないことも変更前に確認する
        // （place_clip 自体は重なりを検証しないため）。対象クリップ
        // 自身の元の範囲は除外する。
        let exclude_ids: Vec<ClipId> = clips.iter().map(|ctx| ctx.clip_id).collect();
        for ctx in clips.iter() {
            if !timeline.can_place_clip_at(
                ctx.layer_id,
                ctx.split_position,
                ctx.right_duration(),
                &exclude_ids,
            ) {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "split of clip {} would overlap another clip on layer {}",
                    ctx.clip_id, ctx.layer_id
                )));
            }
        }
    }

    // 右半分の最終プロパティを確定させる。Redo では履歴に確定済みの
    // 値をそのまま使い、移動通知を再適用しない。
    for ctx in clips.iter_mut() {
        if ctx.right_properties.is_none() {
            let patches = clip_move_patches(
                loader,
                &ctx.kind_id,
                &ctx.original_properties,
                ctx.left_duration(),
            )?;
            let mut properties = ctx.original_properties.clone();
            for (path, value) in patches {
                path.set_in(&mut properties, value)?;
            }
            ctx.right_properties = Some(properties);
        }
        match ctx.right_clip_id {
            Some(right_clip_id) => project.id_generator_mut().observe_clip(right_clip_id),
            None => ctx.right_clip_id = Some(project.id_generator_mut().next_clip_id()),
        }
    }

    let timeline = project
        .timeline_mut(timeline_id)
        .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
    // 実体と右半分の配置先チャンクを先に読み込む。
    for ctx in clips.iter() {
        timeline.ensure_clip_body_loaded(ctx.clip_id)?;
        timeline.ensure_range_loaded(ctx.split_position..ctx.split_position + 1)?;
    }

    for ctx in clips.iter() {
        let right_clip_id = ctx.right_clip_id.ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InternalInvariant(
                "right clip id was not assigned".to_string()
            ))
        })?;
        let right_properties = ctx.right_properties.clone().ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InternalInvariant(
                "right clip properties were not prepared".to_string()
            ))
        })?;

        let (mut left, layer_id) = timeline
            .remove_clip_by_id(ctx.clip_id)
            .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;
        left.duration = ctx.left_duration();
        timeline.place_clip(layer_id, left)?;

        let mut right = Clip::new(
            right_clip_id,
            ctx.split_position,
            ctx.right_duration(),
            ctx.kind_id.clone(),
            right_properties,
        );
        right.set_shader_stack(ctx.shader_stack.clone());
        timeline.place_clip(layer_id, right)?;
    }
    Ok(())
}

/// クリップ分割を戻します。右半分を削除し、左半分の長さを元に戻します。
/// 左半分の現在のプロパティ・シェーダスタックは保持します（分割後に
/// 左半分へ入った編集を巻き戻さないため）。
fn undo_clips_split(
    project: &mut Project,
    timeline_id: TimelineId,
    clips: &[ClipSplitHistoryCtx],
) -> anyhow::Result<()> {
    {
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        for ctx in clips {
            let right_clip_id = ctx.right_clip_id.ok_or_else(|| {
                anyhow::anyhow!(EsotereelError::InternalInvariant(
                    "split history has no right clip id".to_string()
                ))
            })?;
            let left = timeline
                .get_placement(ctx.clip_id)
                .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;
            let right = timeline
                .get_placement(right_clip_id)
                .ok_or(EsotereelError::ClipNotFound(right_clip_id))?;
            if left.layer_id != ctx.layer_id
                || left.position != ctx.old_position
                || left.duration != ctx.left_duration()
                || right.layer_id != ctx.layer_id
                || right.position != ctx.split_position
                || right.duration != ctx.right_duration()
            {
                anyhow::bail!(EsotereelError::StaleRequest(format!(
                    "split state of clip {} has changed",
                    ctx.clip_id
                )));
            }
        }
        let exclude_ids: Vec<ClipId> = clips
            .iter()
            .flat_map(|ctx| [Some(ctx.clip_id), ctx.right_clip_id])
            .flatten()
            .collect();
        for ctx in clips {
            if !timeline.can_place_clip_at(
                ctx.layer_id,
                ctx.old_position,
                ctx.old_duration,
                &exclude_ids,
            ) {
                anyhow::bail!(EsotereelError::InvalidInput(format!(
                    "undoing split of clip {} would overlap another clip on layer {}",
                    ctx.clip_id, ctx.layer_id
                )));
            }
        }
    }

    let timeline = project
        .timeline_mut(timeline_id)
        .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
    for ctx in clips {
        let right_clip_id = ctx.right_clip_id.ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InternalInvariant(
                "split history has no right clip id".to_string()
            ))
        })?;
        timeline.ensure_clip_body_loaded(ctx.clip_id)?;
        timeline.ensure_clip_body_loaded(right_clip_id)?;
    }
    for ctx in clips {
        let right_clip_id = ctx.right_clip_id.ok_or_else(|| {
            anyhow::anyhow!(EsotereelError::InternalInvariant(
                "split history has no right clip id".to_string()
            ))
        })?;
        timeline
            .remove_clip_by_id(right_clip_id)
            .ok_or(EsotereelError::ClipNotFound(right_clip_id))?;
        let (mut left, layer_id) = timeline
            .remove_clip_by_id(ctx.clip_id)
            .ok_or(EsotereelError::ClipNotFound(ctx.clip_id))?;
        left.duration = ctx.old_duration;
        timeline.place_clip(layer_id, left)?;
    }
    Ok(())
}

/// 分割履歴が現在の状態に適用できるか照合します。
///
/// Undo では右半分が分割直後のままであることまで確認します（他接続が
/// 右半分を編集していたら、その作業ごと消さないため）。左半分は
/// 配置だけを見ます。左半分へのプロパティ編集は Undo/Redo のどちらでも
/// 保持されるためです。
fn split_history_applicable(
    project: &mut Project,
    timeline_id: TimelineId,
    clips: &[ClipSplitHistoryCtx],
    undo: bool,
) -> bool {
    if clips.is_empty() {
        return false;
    }
    let exclude_ids: Vec<ClipId> = clips
        .iter()
        .flat_map(|ctx| [Some(ctx.clip_id), ctx.right_clip_id])
        .flatten()
        .collect();
    for ctx in clips {
        let (Some(right_clip_id), Some(right_properties)) =
            (ctx.right_clip_id, ctx.right_properties.as_ref())
        else {
            return false;
        };
        let Some(timeline) = project.timeline_ref(timeline_id) else {
            return false;
        };
        let Some(left) = timeline.get_placement(ctx.clip_id) else {
            return false;
        };
        if left.layer_id != ctx.layer_id || left.position != ctx.old_position {
            return false;
        }
        if undo {
            let Some(right) = timeline.get_placement(right_clip_id) else {
                return false;
            };
            if left.duration != ctx.left_duration()
                || right.layer_id != ctx.layer_id
                || right.position != ctx.split_position
                || right.duration != ctx.right_duration()
                || !timeline.can_place_clip_at(
                    ctx.layer_id,
                    ctx.old_position,
                    ctx.old_duration,
                    &exclude_ids,
                )
            {
                return false;
            }
            let Some(right_clip) = load_clip_body(project, timeline_id, right_clip_id) else {
                return false;
            };
            if right_clip.kind_id != ctx.kind_id
                || right_clip.properties != *right_properties
                || right_clip.shader_stack() != ctx.shader_stack.as_slice()
            {
                return false;
            }
        } else {
            if left.duration != ctx.old_duration
                || timeline.get_placement(right_clip_id).is_some()
                || !timeline.can_place_clip_at(
                    ctx.layer_id,
                    ctx.split_position,
                    ctx.right_duration(),
                    &exclude_ids,
                )
            {
                return false;
            }
        }
    }
    true
}

/// クリップ移動通知でプラグインが返すプロパティパッチを計算します。
///
/// 種別定義が解決できない場合は警告を残して空のパッチを返し、移動・
/// 分割自体を失敗させません（既存の左エッジリサイズと同じ扱い）。
fn clip_move_patches(
    loader: &PluginLoader,
    kind_id: &NamespacedID,
    properties: &HashMap<PropertyKey, ClipBindingValue>,
    delta_ticks: TimelineTick,
) -> anyhow::Result<Vec<(PropertyPath, ClipBindingValue)>> {
    let definition = match loader.resolve_component_definition(kind_id) {
        Ok(def) => def,
        Err(error) => {
            log::warn!("clip-move-observable: clip kind `{kind_id}` not found: {error:#}");
            return Ok(Vec::new());
        }
    };
    Scheduler::new().notify_clip_move_observable(loader, &definition, properties, delta_ticks)
}

/// クリップの左エッジ変更（トリム）をプラグインに通知し、返されたプロパティ
/// パッチをクリップに適用する。
///
/// `delta_ticks` は配置位置の変更量（ティック）。プラグインの
/// `clip-move-observable` 関数が返すパッチ（`source_offset` 等）をクリップ
/// プロパティにマージし、ルートプロパティごとに `touch_property_changed`
/// を発行して配信する。
///
/// コア側はプロパティ ID をハードコードせず、プラグインが宣言する能力と
/// 返されるパスに従う（AGENTS.md 第9条）。種別定義が解決できない場合は
/// 警告を残してスキップし、移動自体を失敗させない。
fn apply_clip_move_notification(
    project: &mut Project,
    timeline_id: TimelineId,
    loader: &PluginLoader,
    clip_id: ClipId,
    delta_ticks: TimelineTick,
) -> anyhow::Result<()> {
    let (kind_id, properties) = {
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        let clip = timeline
            .get_clip(clip_id)
            .ok_or(EsotereelError::ClipNotFound(clip_id))?;
        (clip.kind_id.clone(), clip.properties.clone())
    };

    let patches = clip_move_patches(loader, &kind_id, &properties, delta_ticks)?;

    let timeline = project
        .timeline_mut(timeline_id)
        .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
    let mut roots: Vec<(PropertyKey, ClipBindingValue)> = Vec::new();
    {
        let clip = timeline
            .get_clip_mut(clip_id)
            .ok_or(EsotereelError::ClipNotFound(clip_id))?;
        for (path, value) in patches {
            clip.set_property_path(&path, value.clone())?;
            if let Some(root_value) = clip.get_property_value(path.root()) {
                roots.push((path.root().clone(), root_value.clone()));
            }
        }
    }
    for (root, value) in roots {
        timeline.touch_property_changed(clip_id, root, value);
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/project/commands_tests.rs"]
mod tests;
