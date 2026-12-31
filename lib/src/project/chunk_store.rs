//! `chunks/<n>.json` の読み書き（形式は保存形式と同じ `ChunkFile`）
//!
//! アンロード書き出し先は開いているフォルダのチャンクファイルそのもの。
//! 配置・マニフェストの正は配置側で、実体書き出しはどちらも変えないため
//! project.json 差し替えのコミットポイントと競合しない。書き出した実体は
//! 次の保存・オートセーブがそのまま取り込む

use std::fs;
use std::path::PathBuf;

use crate::project::chunk::{ChunkId, ChunkStore, chunk_start};
use crate::project::clip::Clip;
use crate::project::ids::LayerId;
use crate::project::save::{ChunkClip, ChunkFile, write_atomic};
use crate::util::result::{EsotereelError, EsotereelResult};

/// 1タイムライン分のフォルダチャンクストアです。
#[derive(Debug)]
pub struct FolderChunkStore {
    chunks_dir: PathBuf,
    chunk_ticks: i64,
}

impl FolderChunkStore {
    /// タイムラインのフォルダ（`timelines/<id>/`）を指定して作ります。
    pub fn new(timeline_dir: PathBuf, chunk_ticks: i64) -> Self {
        Self {
            chunks_dir: timeline_dir.join("chunks"),
            chunk_ticks,
        }
    }

    fn chunk_path(&self, chunk_id: ChunkId) -> PathBuf {
        self.chunks_dir.join(format!("{chunk_id}.json"))
    }
}

impl ChunkStore for FolderChunkStore {
    fn load_chunk(&mut self, chunk_id: ChunkId) -> EsotereelResult<Vec<(LayerId, Clip)>> {
        let path = self.chunk_path(chunk_id);
        let text = fs::read_to_string(&path)?;
        let file: ChunkFile = serde_json::from_str(&text)?;
        if file.index != chunk_id || Some(file.start) != chunk_start(chunk_id, self.chunk_ticks) {
            anyhow::bail!(EsotereelError::InvalidInput(format!("chunk file {} does not match chunk {chunk_id}",
                path.display())));
        }
        Ok(file
            .clips
            .into_iter()
            .map(|entry| (entry.layer, entry.clip))
            .collect())
    }

    fn store_chunk(
        &mut self,
        chunk_id: ChunkId,
        clips: &[(LayerId, Clip)],
    ) -> EsotereelResult<()> {
        fs::create_dir_all(&self.chunks_dir)?;
        let mut entries: Vec<ChunkClip> = clips
            .iter()
            .map(|(layer, clip)| ChunkClip {
                layer: *layer,
                clip: clip.clone(),
            })
            .collect();
        entries.sort_by_key(|entry| (entry.clip.position, entry.clip.id));
        let start = chunk_start(chunk_id, self.chunk_ticks).ok_or_else(|| {
            EsotereelError::InvalidInput(format!("chunk {chunk_id} start overflows"))
        })?;
        let file = ChunkFile {
            index: chunk_id,
            start,
            clips: entries,
        };
        write_atomic(
            &self.chunk_path(chunk_id),
            &serde_json::to_string_pretty(&file)?,
        )?;
        Ok(())
    }

    fn preserved_chunk_size(&self, chunk_id: ChunkId) -> Option<u64> {
        fs::metadata(self.chunk_path(chunk_id))
            .ok()
            .map(|metadata| metadata.len())
    }

    fn copy_preserved_chunk(
        &self,
        chunk_id: ChunkId,
        dest_path: &std::path::Path,
    ) -> Option<EsotereelResult<u64>> {
        let source = self.chunk_path(chunk_id);
        if source == dest_path {
            return Some(Ok(fs::metadata(&source).map(|m| m.len()).unwrap_or(0)));
        }
        Some((|| {
            // 保存先の一時ファイルへコピーしてからリネームし、途中で
            // 失敗しても中途半端なチャンクファイルが残らないようにする。
            let tmp_path = dest_path.with_extension("json.tmp");
            let copied = fs::copy(&source, &tmp_path)?;
            fs::rename(&tmp_path, dest_path)?;
            Ok(copied)
        })())
    }
}
