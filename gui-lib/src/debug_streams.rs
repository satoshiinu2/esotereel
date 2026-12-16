//! デバッグ表示用のストリーム状態スナップショットです。

use esotereel_lib::project::ids::ResourceId;

use crate::state::ClientState;

impl ClientState {
    /// ロード済みストリームのリソース ID 一覧を返します。
    pub fn debug_stream_resource_ids(&self) -> Vec<ResourceId> {
        self.stream_players.iter().map(|e| *e.key()).collect()
    }

    /// 指定リソースのロード済みフレーム秒一覧を返します。
    /// ストリームが無ければ `None` です。
    pub fn debug_loaded_stream_secs(&self, resource_id: ResourceId) -> Option<Vec<f64>> {
        let stream = self.stream_players.get(&resource_id)?;
        Some(stream.frames.keys().map(|key| key.0).collect())
    }
}
