//! クリップテンプレート保存・展開
//! 保存: 選択クリップを相対配置で `.esotemplate` へ書き `assets/` ツリーのアセット登録。展開:
//! 相対配置保持でタイムラインへコピー、履歴1エントリ（Batch）

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::Ordering};

use esotereel_lib::project::asset::{
    AssetAvailability, AssetFingerprint, AssetLocation, validate_asset_folder,
};
use esotereel_lib::project::asset_tree::{
    assets_dir, create_reference_file, ensure_asset_tree, relative_path_string, scan_asset_tree,
    unique_file_name,
};
use esotereel_lib::project::command::CommandHistory;
use esotereel_lib::project::ids::{AssetRef, ClientId, LayerId, TimelineId};
use esotereel_lib::project::template::{
    ClipTemplate, TEMPLATE_EXTENSION, TemplateAsset, TemplateAssetMode, TemplateClip,
    is_template_file_name, template_assets_dir_name,
};
use esotereel_lib::project::{Project, TimelineTick};
use esotereel_lib::util::result::{EsotereelError, FailedOperation, LockExt, MutexExt};

use crate::assets::{broadcast_asset_tree_notices, broadcast_asset_updates, current_project_folder};
use crate::project::history::{HistoryStack, execute_command_with_history};
use crate::requests::send_failed;
use crate::state::ServerState;

fn validate_template_name(name: &str) -> anyhow::Result<String> {
    let name = name.trim();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name == "."
        || name == ".."
    {
        anyhow::bail!(EsotereelError::InvalidPath(format!("invalid template name `{name}`")));
    }
    Ok(name.to_string())
}

pub fn handle_save_clip_template(
    state: &Arc<ServerState>,
    client_id: ClientId,
    timeline_id: TimelineId,
    clip_ids: &[u64],
    name: &str,
    folder: &str,
    include_assets: bool,
) {
    let result = save_clip_template(state, timeline_id, clip_ids, name, folder, include_assets);
    match result {
        Ok(notices) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_tree_notices(state, &notices);
            broadcast_asset_updates(state);
        }
        Err(error) => send_failed(state, client_id, FailedOperation::SaveClipTemplate, &error),
    }
}

fn save_clip_template(
    state: &Arc<ServerState>,
    timeline_id: TimelineId,
    clip_ids: &[u64],
    name: &str,
    folder: &str,
    include_assets: bool,
) -> anyhow::Result<Vec<String>> {
    if clip_ids.is_empty() {
        anyhow::bail!(EsotereelError::InvalidInput("no clips selected for the template".to_string()));
    }
    let name = validate_template_name(name)?;
    let folder = validate_asset_folder(folder)?;
    let project_dir = current_project_folder(state)
        .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

    let mut project_guard = state.project.write_or_err()?;
    let project = project_guard
        .as_mut()
        .ok_or(EsotereelError::ProjectNotFound)?;

    // 選択クリップの相対配置を決める。基準は最も上のレイヤーと
    // 最も早い開始位置。
    let (mut template_clips, referenced) = {
        let timeline = project
            .timeline_mut(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        let layer_order: HashMap<LayerId, usize> = timeline
            .iter_execution_order()
            .enumerate()
            .map(|(index, layer)| (layer.id, index))
            .collect();
        let mut placements = Vec::new();
        for clip_id in clip_ids {
            let placement = timeline
                .get_placement(*clip_id)
                .ok_or(EsotereelError::ClipNotFound(*clip_id))?;
            timeline.ensure_clip_loaded(*clip_id)?;
            placements.push((*clip_id, placement));
        }
        let base_layer = placements
            .iter()
            .map(|(_, placement)| layer_order[&placement.layer_id])
            .min()
            .unwrap_or(0);
        let base_position = placements
            .iter()
            .map(|(_, placement)| placement.position)
            .min()
            .unwrap_or(0);
        let mut clips = Vec::new();
        let mut referenced: HashSet<AssetRef> = HashSet::new();
        for (clip_id, placement) in placements {
            let clip = timeline
                .get_clip(clip_id)
                .ok_or(EsotereelError::ClipNotFound(clip_id))?;
            for value in clip.properties.values() {
                if let Some(value) = value.in_frame_of() {
                    value.collect_asset_refs(&mut referenced);
                }
            }
            clips.push(TemplateClip {
                layer_offset: (layer_order[&placement.layer_id] - base_layer) as u32,
                position: placement.position - base_position,
                duration: placement.duration,
                kind_id: clip.kind_id.clone(),
                properties: clip.properties.clone(),
                shader_stack: clip.shader_stack().to_vec(),
            });
        }
        clips.sort_by_key(|clip| (clip.layer_offset, clip.position));
        (clips, referenced)
    };
    let _ = &mut template_clips;

    // 保存先ファイル名を先に決める（付属ディレクトリ名が従うため）。
    let root = ensure_asset_tree(&project_dir)?;
    let dir = if folder.is_empty() {
        root.clone()
    } else {
        root.join(&folder)
    };
    fs::create_dir_all(&dir)?;
    let file_name = unique_file_name(&dir, &format!("{name}.{TEMPLATE_EXTENSION}"));
    let companion_dir = dir.join(template_assets_dir_name(&file_name));

    // 参照アセットの記録を作る。素材込みでは実体を付属ディレクトリへ
    // コピーする。欠落アセットはコピーできないため失敗させる
    // （参照保存なら欠落のまま記録できる）。
    let mut template_assets = Vec::new();
    let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
    {
        let registry = project.assets();
        let mut referenced: Vec<AssetRef> = referenced.into_iter().collect();
        referenced.sort();
        for asset_id in referenced {
            let entry = registry
                .get(asset_id)
                .cloned()
                .ok_or(EsotereelError::AssetNotFound(asset_id))?;
            let (source_path, missing) = match &entry.source {
                AssetAvailability::Available(AssetLocation::External { path })
                | AssetAvailability::Available(AssetLocation::Managed { path }) => {
                    (path.clone(), false)
                }
                AssetAvailability::Missing { previous_path } => (previous_path.clone(), true),
            };
            let fingerprint = entry.fingerprint.clone();
            if include_assets {
                if missing || !source_path.is_file() {
                    anyhow::bail!(EsotereelError::InvalidInput(format!("asset `{}` is missing and cannot be embedded in the template",
                        entry.name)));
                }
                // 名前は登録経路によらず単一ファイル名だけ
                // （rename 等で区切り入りが残っていても外へ書かない）
                validate_asset_file_name(&entry.name)?;
                let embedded_name = unique_embedded_name(&copies, &entry.name);
                copies.push((source_path, companion_dir.join(&embedded_name)));
                template_assets.push(TemplateAsset {
                    id: asset_id,
                    name: entry.name.clone(),
                    mode: TemplateAssetMode::Embedded,
                    target: None,
                    relative: None,
                    file: Some(embedded_name),
                    size: fingerprint.as_ref().map(|fingerprint| fingerprint.size),
                    hash: fingerprint.as_ref().and_then(|f| f.hash_hex()),
                });
            } else {
                template_assets.push(TemplateAsset {
                    id: asset_id,
                    name: entry.name.clone(),
                    mode: TemplateAssetMode::Reference,
                    target: Some(source_path.to_string_lossy().into_owned()),
                    relative: relative_path_string(&project_dir, &source_path),
                    file: None,
                    size: fingerprint.as_ref().map(|fingerprint| fingerprint.size),
                    hash: fingerprint.as_ref().and_then(|f| f.hash_hex()),
                });
            }
        }
    }

    if !copies.is_empty() {
        fs::create_dir_all(&companion_dir)?;
        for (source, dest) in &copies {
            fs::copy(source, dest)?;
        }
    }
    let template = ClipTemplate::new(name, template_clips, template_assets);
    template.write_to(&dir.join(&file_name))?;

    // テンプレート自体をアセットとして登録する。
    let report = {
        let mut registry = project.assets_mut();
        scan_asset_tree(&project_dir, &mut registry)?
    };
    Ok(report.notices)
}

fn unique_embedded_name(copies: &[(PathBuf, PathBuf)], asset_name: &str) -> String {
    let taken: HashSet<String> = copies
        .iter()
        .filter_map(|(_, dest)| {
            dest.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    if !taken.contains(asset_name) {
        return asset_name.to_string();
    }
    let (stem, extension) = match asset_name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => {
            (stem.to_string(), format!(".{extension}"))
        }
        _ => (asset_name.to_string(), String::new()),
    };
    for number in 2.. {
        let candidate = format!("{stem} ({number}){extension}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("unique_embedded_name always finds a free name")
}

/// payload 内の名前は単一ファイル名だけ。区切り入りは
/// ツリー外へ書き出す経路になるため拒否
/// `\` は Unix では区切りでないため明示拒否（プロジェクト持ち越し対策）
fn validate_asset_file_name(name: &str) -> anyhow::Result<()> {
    let plain = !name.contains('/')
        && !name.contains('\\')
        && Path::new(name)
            .file_name()
            .and_then(|file_name| file_name.to_str())
            .is_some_and(|file_name| file_name == name);
    if !plain {
        anyhow::bail!(EsotereelError::InvalidPath(format!(
            "invalid asset name `{name}`"
        )));
    }
    Ok(())
}

pub fn handle_expand_clip_template(
    state: &Arc<ServerState>,
    client_id: ClientId,
    is_local: bool,
    asset_id: AssetRef,
    timeline_id: TimelineId,
    layer_id: LayerId,
    position: TimelineTick,
) {
    let result = expand_clip_template(state, client_id, is_local, asset_id, timeline_id, layer_id, position);
    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            state.network.notify_dirty();
        }
        Err(error) => send_failed(state, client_id, FailedOperation::ExpandClipTemplate, &error),
    }
}

fn expand_clip_template(
    state: &Arc<ServerState>,
    client_id: ClientId,
    is_local: bool,
    asset_id: AssetRef,
    timeline_id: TimelineId,
    layer_id: LayerId,
    position: TimelineTick,
) -> anyhow::Result<()> {
    let project_dir = current_project_folder(state)
        .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;

    let mut project_guard = state.project.write_or_err()?;
    let project = project_guard
        .as_mut()
        .ok_or(EsotereelError::ProjectNotFound)?;

    let (template, template_folder, companion_dir) = {
        let registry = project.assets();
        let entry = registry
            .get(asset_id)
            .cloned()
            .ok_or(EsotereelError::AssetNotFound(asset_id))?;
        let tree_path = entry
            .tree_path
            .clone()
            .ok_or_else(|| anyhow::anyhow!(EsotereelError::InvalidInput(format!("asset `{}` has no file in the assets tree", entry.name))))?;
        let file_name = Path::new(&tree_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        if !is_template_file_name(&file_name) {
            anyhow::bail!(EsotereelError::InvalidInput(format!("asset `{}` is not a clip template", entry.name)));
        }
        let path = assets_dir(&project_dir).join(&tree_path);
        let template = ClipTemplate::read_from(&path)?;
        let companion_dir = path.with_file_name(template_assets_dir_name(&file_name));
        (template, entry.folder.clone(), companion_dir)
    };

    register_template_assets(project, &project_dir, &template, &template_folder, &companion_dir, is_local)?;
    expand_template_clips(state, client_id, project, &template, timeline_id, layer_id, position)
}

/// テンプレートのクリップ群を相対配置のまま展開します。アセット登録は
/// 呼び出し側の責務で、重なりは全体失敗（部分展開しない）。
fn expand_template_clips(
    state: &Arc<ServerState>,
    client_id: ClientId,
    project: &mut Project,
    template: &ClipTemplate,
    timeline_id: TimelineId,
    layer_id: LayerId,
    position: TimelineTick,
) -> anyhow::Result<()> {
    // 展開先レイヤーを決める。相対レイヤーが既存範囲を超えたら
    // ルート末尾へレイヤーを足す（Batch の一部として undo できる）。
    let mut entries: Vec<CommandHistory> = Vec::new();
    let (layer_order, base_index, max_offset) = {
        let timeline = project
            .timeline_ref(timeline_id)
            .ok_or(EsotereelError::TimelineNotFound(timeline_id))?;
        let layer_order: Vec<LayerId> = timeline
            .iter_execution_order()
            .map(|layer| layer.id)
            .collect();
        let base_index = layer_order
            .iter()
            .position(|id| *id == layer_id)
            .ok_or(EsotereelError::LayerNotFound(layer_id))?;
        let max_offset = template
            .clips
            .iter()
            .map(|clip| clip.layer_offset)
            .max()
            .unwrap_or(0);
        // 重なりは実行前に全部確認し、部分展開を避ける。
        for clip in &template.clips {
            let index = base_index + clip.layer_offset as usize;
            if index < layer_order.len()
                && !timeline.can_place_clip_at(
                    layer_order[index],
                    position + clip.position,
                    clip.duration,
                    &[],
                )
            {
                anyhow::bail!(EsotereelError::InvalidInput(format!("template `{}` would overlap an existing clip",
                    template.name)));
            }
        }
        (layer_order, base_index, max_offset)
    };
    let mut target_layers: HashMap<u32, LayerId> = HashMap::new();
    for offset in 0..=max_offset {
        let index = base_index + offset as usize;
        if index < layer_order.len() {
            target_layers.insert(offset, layer_order[index]);
        } else {
            let new_layer_id = project.id_generator_mut().next_layer_id();
            entries.push(CommandHistory::AddLayer {
                layer_id: Some(new_layer_id),
                parent_layer_id: None,
                insert_index: None,
                name: "Layer".to_string(),
            });
            target_layers.insert(offset, new_layer_id);
        }
    }
    // テンプレート内クリップ同士の重なりも確認する。
    for (index, clip) in template.clips.iter().enumerate() {
        for other in &template.clips[index + 1..] {
            if clip.layer_offset == other.layer_offset
                && clip.position < other.position + other.duration
                && other.position < clip.position + clip.duration
            {
                anyhow::bail!(EsotereelError::InvalidInput(format!("template `{}` contains overlapping clips", template.name)));
            }
        }
    }

    for clip in &template.clips {
        entries.push(CommandHistory::AddClip {
            clip_id: None,
            layer_id: target_layers[&clip.layer_offset],
            position: position + clip.position,
            duration: clip.duration,
            kind_id: clip.kind_id.clone(),
            properties: clip.properties.clone(),
            shader_stack: clip.shader_stack.clone(),
            drop_source_path: None,
        });
    }

    let loader = state.common.plugin_loader.read_or_err()?;
    let mut histories = state.histories.lock_or_err()?;
    let history = histories
        .entry((client_id, timeline_id))
        .or_insert_with(HistoryStack::default);
    execute_command_with_history(
        project,
        timeline_id,
        CommandHistory::Batch { entries },
        history,
        &loader,
    )?;
    Ok(())
}

/// テンプレートが参照する未登録アセットを元の UUID で登録します。
/// 既に登録済みのものは触りません。
fn register_template_assets(
    project: &mut Project,
    project_dir: &Path,
    template: &ClipTemplate,
    template_folder: &str,
    companion_dir: &Path,
    is_local: bool,
) -> anyhow::Result<()> {
    for asset in &template.assets {
        if project.assets().get(asset.id).is_some() {
            continue;
        }
        // 名前も単一ファイル名だけ。区切り入りを保存すると
        // 素材込み保存のコピー先が付属ディレクトリ外になる
        validate_asset_file_name(&asset.name)?;
        let fingerprint = asset.size.map(|size| AssetFingerprint {
            size,
            hash: asset
                .hash
                .as_deref()
                .and_then(|hex| blake3::Hash::from_hex(hex).ok()),
        });
        match asset.mode {
            TemplateAssetMode::Embedded => {
                let file = asset
                    .file
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!(EsotereelError::InvalidInput(format!("embedded asset `{}` has no file", asset.name))))?;
                validate_asset_file_name(file)?;
                let path = companion_dir.join(file);
                if !path.is_file() {
                    anyhow::bail!(EsotereelError::InvalidInput(format!("embedded file for asset `{}` is missing: {}",
                        asset.name,
                        path.display())));
                }
                let mut registry = project.assets_mut();
                registry.add_managed(asset.id, asset.name.clone(), path)?;
                // 実配置は付属ディレクトリ内でありスキャン対象外のため
                // tree_path は持たせない。所属フォルダだけ合わせる。
                registry.set_entry_placement(asset.id, template_folder.to_string(), None)?;
            }
            TemplateAssetMode::Reference => {
                // payload 内パスは Local 軸限定。非 Local は参照先を
                // 落として欠落登録（プロジェクトへも書かない）
                let target = if is_local {
                    resolve_reference_target(project_dir, asset)
                } else {
                    PathBuf::new()
                };
                if target.is_file() {
                    let mut registry = project.assets_mut();
                    registry.add_external(asset.id, &target)?;
                } else {
                    let mut registry = project.assets_mut();
                    registry.add_missing(
                        asset.id,
                        asset.name.clone(),
                        target.clone(),
                        fingerprint.clone(),
                    )?;
                }
                // 参照ファイルを置き、開き直しても登録が残るようにする。
                let tree_path = create_reference_file(
                    project_dir,
                    template_folder,
                    asset.id,
                    &target,
                    fingerprint.as_ref(),
                )?;
                let mut registry = project.assets_mut();
                registry.set_entry_placement(
                    asset.id,
                    template_folder.to_string(),
                    Some(tree_path),
                )?;
            }
        }
    }
    Ok(())
}

fn resolve_reference_target(project_dir: &Path, asset: &TemplateAsset) -> PathBuf {
    if let Some(relative) = &asset.relative {
        let candidate = project_dir.join(relative);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(asset.target.as_deref().unwrap_or_default())
}

pub fn handle_expand_clip_template_data(
    state: &Arc<ServerState>,
    client_id: ClientId,
    is_local: bool,
    template_json: &str,
    timeline_id: TimelineId,
    layer_id: LayerId,
    position: TimelineTick,
) {
    let result = expand_clip_template_data(state, client_id, is_local, template_json, timeline_id, layer_id, position);
    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            broadcast_asset_updates(state);
            state.network.notify_dirty();
        }
        Err(error) => send_failed(state, client_id, FailedOperation::ExpandClipTemplate, &error),
    }
}

/// 別プロジェクトからのドロップ。参照アセットは copy-on-drop で
/// `assets/imported/` へコピーし、UUID は新規採番してクリップ側の
/// 参照も書き換える。実体が無い素材は欠落として登録し、既存の
/// relink 経路に乗せる。
fn expand_clip_template_data(
    state: &Arc<ServerState>,
    client_id: ClientId,
    is_local: bool,
    template_json: &str,
    timeline_id: TimelineId,
    layer_id: LayerId,
    position: TimelineTick,
) -> anyhow::Result<()> {
    let mut template = ClipTemplate::from_json(template_json)?;
    let project_dir = current_project_folder(state)
        .ok_or_else(|| anyhow::anyhow!(EsotereelError::ProjectFolderNotSet))?;
    let mut project_guard = state.project.write_or_err()?;
    let project = project_guard
        .as_mut()
        .ok_or(EsotereelError::ProjectNotFound)?;

    let imported_dir = assets_dir(&project_dir).join("imported");
    let mut remap: HashMap<AssetRef, AssetRef> = HashMap::new();
    for asset in &template.assets {
        let new_id = AssetRef::new_v4();
        remap.insert(asset.id, new_id);
        validate_asset_file_name(&asset.name)?;
        // payload 内パスは Local 軸限定。非 Local は参照先を落として
        // 欠落登録（コピーもプロジェクトへの書き込みもしない）
        let target = if is_local {
            PathBuf::from(asset.target.as_deref().unwrap_or_default())
        } else {
            PathBuf::new()
        };
        if target.is_file() {
            fs::create_dir_all(&imported_dir)?;
            let file_name = unique_file_name(&imported_dir, &asset.name);
            let dest = imported_dir.join(&file_name);
            fs::copy(&target, &dest)?;
            let mut registry = project.assets_mut();
            registry.add_managed(new_id, asset.name.clone(), dest)?;
            registry.set_entry_placement(
                new_id,
                "imported".to_string(),
                Some(format!("imported/{file_name}")),
            )?;
        } else {
            let fingerprint = asset.size.map(|size| AssetFingerprint {
                size,
                hash: asset
                    .hash
                    .as_deref()
                    .and_then(|hex| blake3::Hash::from_hex(hex).ok()),
            });
            {
                let mut registry = project.assets_mut();
                registry.add_missing(new_id, asset.name.clone(), target.clone(), fingerprint.clone())?;
            }
            let tree_path = create_reference_file(
                &project_dir,
                "imported",
                new_id,
                &target,
                fingerprint.as_ref(),
            )?;
            let mut registry = project.assets_mut();
            registry.set_entry_placement(new_id, "imported".to_string(), Some(tree_path))?;
        }
    }
    template.remap_asset_refs(&remap);
    expand_template_clips(state, client_id, project, &template, timeline_id, layer_id, position)
}

pub fn handle_transfer_clips(
    state: &Arc<ServerState>,
    client_id: ClientId,
    from_timeline_id: TimelineId,
    to_timeline_id: TimelineId,
    clip_ids: &[u64],
    layer_id: LayerId,
    position: TimelineTick,
    move_clips: bool,
) {
    let result = transfer_clips(
        state,
        client_id,
        from_timeline_id,
        to_timeline_id,
        clip_ids,
        layer_id,
        position,
        move_clips,
    );
    match result {
        Ok(()) => {
            state.project_dirty.store(true, Ordering::SeqCst);
            state.network.notify_dirty();
        }
        Err(error) => send_failed(state, client_id, FailedOperation::TransferClips, &error),
    }
}

/// 同一プロジェクト内のタイムライン間移動／複写。受け側の展開が
/// 成功してから送り側を消すため、重なり等の失敗でクリップは失われない。
fn transfer_clips(
    state: &Arc<ServerState>,
    client_id: ClientId,
    from_timeline_id: TimelineId,
    to_timeline_id: TimelineId,
    clip_ids: &[u64],
    layer_id: LayerId,
    position: TimelineTick,
    move_clips: bool,
) -> anyhow::Result<()> {
    let mut project_guard = state.project.write_or_err()?;
    let project = project_guard
        .as_mut()
        .ok_or(EsotereelError::ProjectNotFound)?;
    let template = project.clip_template(from_timeline_id, clip_ids, "transfer".to_string())?;
    expand_template_clips(state, client_id, project, &template, to_timeline_id, layer_id, position)?;
    if move_clips {
        // 送り側の削除も履歴1エントリ（Batch）にする。
        let mut entries = Vec::with_capacity(clip_ids.len());
        {
            let timeline = project
                .timeline_mut(from_timeline_id)
                .ok_or(EsotereelError::TimelineNotFound(from_timeline_id))?;
            for clip_id in clip_ids {
                let placement = timeline
                    .get_placement(*clip_id)
                    .ok_or(EsotereelError::ClipNotFound(*clip_id))?;
                timeline.ensure_clip_loaded(*clip_id)?;
                let clip = timeline
                    .get_clip(*clip_id)
                    .ok_or(EsotereelError::ClipNotFound(*clip_id))?;
                entries.push(CommandHistory::RemoveClip {
                    clip_id: *clip_id,
                    layer_id: placement.layer_id,
                    position: placement.position,
                    duration: placement.duration,
                    kind_id: clip.kind_id.clone(),
                    properties: clip.properties.clone(),
                    shader_stack: clip.shader_stack().to_vec(),
                });
            }
        }
        let loader = state.common.plugin_loader.read_or_err()?;
        let mut histories = state.histories.lock_or_err()?;
        let history = histories
            .entry((client_id, from_timeline_id))
            .or_insert_with(HistoryStack::default);
        execute_command_with_history(
            project,
            from_timeline_id,
            CommandHistory::Batch { entries },
            history,
            &loader,
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/templates_tests.rs"]
mod tests;
