//! 内蔵サーバー（同一プロセス内 `esotereel_core`）起動
//! core 依存はこのモジュールのみ、`internal-server` feature で切替。無効時は gui-lib 単体で
//! core なしビルド可能

use std::{path::PathBuf, sync::Arc};

use esotereel_core::permissions::SessionConfig;
use esotereel_core::server_network_start;
use esotereel_lib::{dirs::Directories, project::ids::AssetRef, util::result::EsotereelError};

use crate::state::ClientState;

/// サーバー起動の成否通知です。引数は成功したかどうかとアドレスです。
pub type OnServerReady = Arc<dyn Fn(bool, &str) + Send + Sync>;

impl ClientState {
    /// 内蔵サーバーをバックグラウンドスレッドで起動。プラグインローダーはクライアントと共有
    /// runtime 作成失敗／スレッド panic 時は待ち続けさせないよう
    /// `on_server_ready(false, addr)` で GUI へ通知
    pub fn start_internal_server(
        self: &Arc<Self>,
        addr: String,
        on_server_ready: OnServerReady,
        std_plugin_dir: Option<PathBuf>,
        working_dir: Option<PathBuf>,
    ) {
        // Local 軸の証明トークンは起動ごとに生成し、同一プロセス内の
        // クライアントだけが知る。外部接続はこれを持てない
        let local_token = AssetRef::new_v4().to_string();
        self.set_local_token(Some(local_token.clone()));
        // セッション設定は既定値固定（ビジター参加、loopback のみ）
        let mut session_config = SessionConfig::default();
        session_config.local_token = Some(local_token);

        let plugin_loader = self.plugin_loader_arc();
        let state = Arc::clone(self);
        let dirs_def = Directories::new(std_plugin_dir, working_dir);

        let state_for_panic = Arc::clone(&state);
        std::thread::spawn(move || {
            let addr_for_panic = addr.clone();
            let on_server_ready_for_panic = Arc::clone(&on_server_ready);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let runtime = match tokio::runtime::Runtime::new() {
                    Ok(runtime) => runtime,
                    Err(e) => {
                        log::error!("Failed to create runtime: {e}");
                        state.end_session(EsotereelError::IoError {
                            kind: e.kind().into(),
                            message: format!("failed to create internal server runtime: {e}"),
                        });
                        on_server_ready(false, addr.as_str());
                        return;
                    }
                };

                runtime.block_on(async {
                    let on_ready = Arc::clone(&on_server_ready);
                    server_network_start(
                        addr.as_str(),
                        Some(move |result: bool, addr: &str| {
                            if !result {
                                state.end_session(EsotereelError::Unclassified(format!(
                                    "internal server failed to start on {addr}"
                                )));
                            }
                            on_ready(result, addr);
                        }),
                        dirs_def,
                        Some(plugin_loader),
                        session_config,
                    )
                    .await
                });
            }));

            if let Err(e) = result {
                log::error!("Server thread panicked: {:?}", e);
                state_for_panic.end_session(EsotereelError::Panic(format!(
                    "internal server thread panicked: {}",
                    esotereel_lib::util::result::format_panic_payload(&*e)
                )));
                on_server_ready_for_panic(false, addr_for_panic.as_str());
            }
        });
    }
}
