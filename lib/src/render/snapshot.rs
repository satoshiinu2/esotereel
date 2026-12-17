use std::{collections::HashMap, sync::Arc};

use crate::{
    plugin::property::value::FieldValue,
    project::{Clip, Project, Timeline, TimelineTick, clip::ClipBindingValue, ids::AssetRef},
};

/// 1 フレームの描画に必要な Project データの所有値スナップショットです。
///
/// Project のロック保持中に `capture` で抽出し、頂点構築・スクリプト実行・
/// GPU コマンド記録はロック外でこのスナップショットだけを見て行います。
/// 抽出対象は現在フレームで有効なレイヤーに配置されたクリップのみで、
/// タイムライン全体やアセットレジストリ全体はコピーしません。
#[derive(Debug, Clone)]
pub struct RenderSnapshot {
    /// タイムラインの ticks per second。
    pub tps: f64,
    /// 実行順に並んだ、現在フレームで描画対象のクリップ。
    pub clips: Vec<Clip>,
    /// 対象クリップのプロパティが参照するアセットの解決済み実パス。
    /// 未登録・Missing の参照は含まれません。
    pub asset_paths: Arc<HashMap<AssetRef, String>>,
}

impl RenderSnapshot {
    /// Project のロック保持中に呼ぶことを想定した抽出です。
    ///
    /// クリップの選定は従来の `build_vertices` と同じ規則
    /// （実行順・有効レイヤー・現在フレーム位置のクリップ）で行います。
    pub fn capture(project: &Project, timeline: &Timeline, current_frame: TimelineTick) -> Self {
        let mut clips = Vec::new();
        for layer in timeline.iter_execution_order() {
            if !layer.enabled {
                continue;
            }
            let Some(clip_id) = layer.get_clip_id_at(current_frame) else {
                continue;
            };
            let Some(clip) = timeline.get_clip(clip_id) else {
                continue;
            };
            clips.push(clip.clone());
        }

        let mut asset_paths = HashMap::new();
        for clip in &clips {
            for value in clip.properties.values() {
                collect_asset_paths(value, project, &mut asset_paths);
            }
        }

        Self {
            tps: timeline.tps,
            clips,
            asset_paths: Arc::new(asset_paths),
        }
    }

    /// アセット参照の解決済み実パスを返します。
    pub fn resolve_asset(&self, asset_ref: AssetRef) -> Option<&str> {
        self.asset_paths.get(&asset_ref).map(String::as_str)
    }
}

fn collect_asset_paths(
    value: &ClipBindingValue,
    project: &Project,
    asset_paths: &mut HashMap<AssetRef, String>,
) {
    let Some(value) = value.in_frame_of() else {
        return;
    };
    collect_asset_paths_from_field(value, project, asset_paths);
}

fn collect_asset_paths_from_field(
    value: &FieldValue,
    project: &Project,
    asset_paths: &mut HashMap<AssetRef, String>,
) {
    match value {
        FieldValue::AssetRef(asset_ref) => {
            if !asset_ref.is_nil() && !asset_paths.contains_key(asset_ref) {
                if let Ok(path) = project.assets().resolve(*asset_ref) {
                    asset_paths.insert(*asset_ref, path.to_string_lossy().into_owned());
                }
            }
        }
        FieldValue::Array(values) => {
            for value in values {
                collect_asset_paths_from_field(value, project, asset_paths);
            }
        }
        FieldValue::Map(values) => {
            for value in values.values() {
                collect_asset_paths_from_field(value, project, asset_paths);
            }
        }
        _ => {}
    }
}
