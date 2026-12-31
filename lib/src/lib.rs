//! Esotereel コア（Rust）。GUI は C++/Qt、境界は C ABI
//!
//! ドメインロジックは全てここ。FFI は境界のみ、コア内部を GUI へ持ち込まない。
//! 重い処理はワーカースレッド／非同期、UI 更新は GUI スレッドのみ。
//! 本番コードで `panic!` / `expect()` / `unwrap()` を多用しない。ID 未発見・
//! プロパティ不在はエラーで返す（AGENTS.md 第9条）

use crate::decode::{streamplayer::StreamPlayer, videostreamer::VideoStreamer};

pub mod decode;
pub mod dirs;
pub mod network;
pub mod panel;
pub mod permissions;
pub mod plugin;
pub mod prebootstrap;
pub mod project;
pub mod render;
pub mod requests;
pub mod responses;
pub mod state;
pub mod util;
pub mod vocab;

/// 読み込み状態。`Loaded(id)` の `id` はリソース／ストリーム ID
#[derive(Clone, Copy, Debug)]
pub enum StreamState {
    Loading,
    Loaded(u32),
}

impl StreamState {
    /// `Loaded(id)` の場合 `Some(id)` を、それ以外は `None` を返します。
    pub fn as_option(&self) -> Option<u32> {
        if let StreamState::Loaded(id) = self {
            Some(*id)
        } else {
            None
        }
    }
}

/// ホストの役割。`CommonState` / `HostState` で振る舞い分岐に使う
#[derive(Debug)]
pub enum HostRole {
    Client,
    Server,
}

/// スレッド間移動は安全、同時書き込みはしない前提。FFmpeg 内部状態は
/// 単一スレッドアクセスのため `Send` / `Sync` は unsafe 実装、排他は呼び出し側保証
unsafe impl Send for VideoStreamer {}
unsafe impl Sync for VideoStreamer {}

/// `StreamPlayer` はスレッド間移動自体は安全ですが、
/// 複数スレッドからの同時書き込みは行わないことを前提とします。
unsafe impl Send for StreamPlayer {}
unsafe impl Sync for StreamPlayer {}
