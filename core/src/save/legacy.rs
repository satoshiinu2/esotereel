use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use esotereel_lib::{
    plugin::{
        NamespacedID, PluginLoader,
        clip::component::ComponentCapability,
        property::{PropertyPath, value::FieldValue},
        settings::SettingsStore,
    },
    project::{
        Project,
        asset::{AssetAvailability, AssetEntry, AssetLocation, hash_file_blake3},
        autosave::{AutosaveGeneration, list_autosave_generations, restore_autosave_generation},
        chunk::ChunkBodyLoadHook,
        clip::get_property_path_from_map,
        ids::{AssetRef, ClipId, TimelineId},
        save::{backup_project_folder, inspect_project, load_project, save_project},
    },
    responces::Response,
    util::result::{EsotereelError, LockExt, MutexExt},
};

use tokio::sync::Mutex;

use crate::save::resolve_source_path;

/// チャンク実体を読み込んだ直後に旧形式 source を変換するフックを作ります。
///
/// 判定はバージョン番号ではなくデータの形（文字列かどうか）で行い、
/// 読んだチャンク分だけ変換します。source パスは種別の能力宣言から
/// 解決し、プロジェクト開始時点で既知の kind は事前に解決しておきます
/// （読み込み経路で PluginLoader ロックを取り直さないため。未知の kind
/// はその場で解決します）。ロック順序は Project → PluginLoader →
/// AssetRegistry で、PluginLoader と AssetRegistry は同時には保持しません。
pub(super) fn legacy_conversion_hook(
    loader: Arc<RwLock<PluginLoader>>,
    project: &Project,
) -> ChunkBodyLoadHook {
    let assets = project.shared_asset_registry();
    let mut cache: HashMap<NamespacedID, Option<PropertyPath>> = HashMap::new();

    if let Ok(loader) = loader.read_or_err() {
        for kind_id in project.kind_table().entries() {
            cache.insert(kind_id.clone(), resolve_source_path(&loader, kind_id));
        }
    }
    let cache = Mutex::new(cache);
    ChunkBodyLoadHook::new(move |clips| {
        // 先に source パスを解決する（PluginLoader ロックはここで手放す）。
        let mut paths: Vec<Option<PropertyPath>> = Vec::with_capacity(clips.len());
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
                            .ok()
                            .and_then(|loader| resolve_source_path(&loader, &clip.kind_id));
                        cache.insert(clip.kind_id.clone(), resolved.clone());
                        resolved
                    }
                };
                paths.push(path);
            }
        }
        let mut converted = 0;
        let mut assets = assets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for ((_, clip), source_path) in clips.iter_mut().zip(paths.iter()) {
            let Some(source_path) = source_path else {
                continue;
            };
            if crate::project::resolve_source_to_asset_ref(
                &mut assets,
                &mut clip.properties,
                source_path,
            ) {
                converted += 1;
                log::info!(
                    "converted legacy string media source of clip {} to an asset reference",
                    clip.id
                );
            }
        }
        converted
    })
}
