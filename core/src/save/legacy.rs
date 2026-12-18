//! 旧形式プロジェクトのレガシー変換です。
//!
//! 旧形式（文字列）のメディア source を `AssetRef` 値へ変換します。
//! 開くときの常駐クリップ一括変換と、遅延読み込みチャンクの
//! 読み込み時変換フックの両方をここに置きます。

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
};

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader,
        property::{PropertyPath, value::FieldValue},
    },
    project::{
        Project, chunk::ChunkBodyLoadHook, clip::get_property_path_from_map,
        ids::{ClipId, TimelineId},
    },
    util::result::LockExt,
};

use crate::assets::resolve_asset_ref_paths;

#[cfg(test)]
use crate::assets::asset_entries_with_in_use;

/// チャンク実体を読み込んだ直後に旧形式 source を変換するフックを作ります。
///
/// 判定はバージョン番号ではなくデータの形（文字列かどうか）で行い、
/// 読んだチャンク分だけ変換します。変換対象の葉は種別スキーマの
/// `asset-ref` 型宣言から
/// 解決し、プロジェクト開始時点で既知の kind は事前に解決しておきます
/// （読み込み経路で PluginLoader ロックを取り直さないため。未知の kind
/// はその場で解決します）。ロック順序は Project → PluginLoader →
/// AssetRegistry で、PluginLoader と AssetRegistry は同時には保持しません。
pub(super) fn legacy_conversion_hook(
    loader: Arc<RwLock<PluginLoader>>,
    project: &Project,
) -> ChunkBodyLoadHook {
    let assets = project.shared_asset_registry();
    let mut cache: HashMap<NamespacedID, Vec<PropertyPath>> = HashMap::new();

    if let Ok(loader) = loader.read_or_err() {
        for kind_id in project.kind_table().entries() {
            cache.insert(kind_id.clone(), resolve_asset_ref_paths(&loader, kind_id));
        }
    }
    let cache = Mutex::new(cache);
    ChunkBodyLoadHook::new(move |clips| {
        // 先に対象パスを解決する（PluginLoader ロックはここで手放す）。
        let mut paths: Vec<Vec<PropertyPath>> = Vec::with_capacity(clips.len());
        {
            let mut cache = cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for (_, clip) in clips.iter() {
                let path = match cache.get(&clip.kind_id) {
                    Some(path) => path.clone(),
                    None => {
                        let resolved = loader
                            .read_or_err()
                            .map(|loader| resolve_asset_ref_paths(&loader, &clip.kind_id))
                            .unwrap_or_default();
                        cache.insert(clip.kind_id.clone(), resolved.clone());
                        resolved
                    }
                };
                paths.push(path);
            }
        }
        let mut converted = 0;
        let mut assets = assets.lock();
        for ((_, clip), paths) in clips.iter_mut().zip(paths.iter()) {
            let mut clip_converted = false;
            for path in paths {
                if crate::project::resolve_source_to_asset_ref(
                    &mut assets,
                    &mut clip.properties,
                    path,
                ) {
                    converted += 1;
                    clip_converted = true;
                }
            }
            if clip_converted {
                log::info!(
                    "converted legacy string media source of clip {} to an asset reference",
                    clip.id
                );
            }
        }
        converted
    })
}

/// 旧形式（文字列）のメディア source を `AssetRef` 値へ変換します。
///
/// 形式 1.0.0 では source が文字列（UUID 文字列または生パス）で保存されて
/// いました。変換にはプラグイン定義からのパス解決が要るため、lib の
/// 読み込みではなく core で行います。対象は常駐しているクリップだけで、
/// 遅延読み込みで未読みのチャンクは読み込んだ時点でフック
/// （`legacy_conversion_hook`）が変換します。変換は冪等で、変換した
/// 件数を返します。個々の変換はログに残します。
pub fn convert_legacy_media_sources(project: &mut Project, loader: &PluginLoader) -> usize {
    let mut asset_ref_paths: HashMap<NamespacedID, Vec<PropertyPath>> = HashMap::new();
    let mut targets: Vec<(TimelineId, ClipId, PropertyPath)> = Vec::new();
    for (timeline_id, timeline) in project.iter_timelines() {
        for (clip_id, clip) in timeline.iter_clips() {
            let paths = asset_ref_paths
                .entry(clip.kind_id.clone())
                .or_insert_with(|| resolve_asset_ref_paths(loader, &clip.kind_id));
            for path in paths.iter() {
                if matches!(
                    get_property_path_from_map(&clip.properties, path),
                    Some(FieldValue::String(_))
                ) {
                    targets.push((*timeline_id, *clip_id, path.clone()));
                }
            }
        }
    }

    let mut converted = 0;
    for (timeline_id, clip_id, source_path) in targets {
        // 変換ではレジストリへの登録で project を借用するため、タイムラインの
        // 借用と重ねないようプロパティを取り出してから書き戻す。
        let mut properties = {
            let Some(timeline) = project.timeline_mut(timeline_id) else {
                continue;
            };
            let Some(clip) = timeline.get_clip_mut(clip_id) else {
                continue;
            };
            std::mem::take(&mut clip.properties)
        };
        if crate::project::resolve_source_to_asset_ref(
            &mut project.assets_mut(),
            &mut properties,
            &source_path,
        ) {
            converted += 1;
            log::info!(
                "converted legacy string media source of clip {clip_id} to an asset reference"
            );
        }
        let Some(timeline) = project.timeline_mut(timeline_id) else {
            continue;
        };
        if let Some(clip) = timeline.get_clip_mut(clip_id) {
            clip.properties = properties;
        }
    }
    converted
}

#[cfg(test)]
#[path = "../../tests/unit/project_files_tests.rs"]
mod tests;
