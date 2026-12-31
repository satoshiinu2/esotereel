use std::{collections::HashMap, sync::Arc};

use crate::project::{Clip, Project, Timeline, TimelineTick, ids::AssetRef};

/// 1フレーム描画用の所有値スナップショット。ロック保持中に `capture` し、
/// 以降はロック外でこれだけ見る。対象は有効レイヤーのクリップのみ
/// （全体コピーなし）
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
    /// ロック保持中に呼ぶ抽出。選定規則は `build_vertices` と同じ
    /// （実行順・有効レイヤー・現在フレーム）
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

        let mut asset_refs = std::collections::HashSet::new();
        for clip in &clips {
            for value in clip.properties.values() {
                if let Some(value) = value.in_frame_of() {
                    value.collect_asset_refs(&mut asset_refs);
                }
            }
        }
        let mut asset_paths = HashMap::new();
        for asset_ref in asset_refs {
            if let Ok(path) = project.assets().resolve(asset_ref) {
                asset_paths.insert(asset_ref, path.to_string_lossy().into_owned());
            }
        }

        Self {
            tps: timeline.tps(),
            clips,
            asset_paths: Arc::new(asset_paths),
        }
    }

    /// アセット参照の解決済み実パスを返します。
    pub fn resolve_asset(&self, asset_ref: AssetRef) -> Option<&str> {
        self.asset_paths.get(&asset_ref).map(String::as_str)
    }
}
