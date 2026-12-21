//! 内蔵サーバー（同一プロセス内の `esotereel_core`）の起動です。
//!
//! core への依存はこのモジュールだけが持ち、`internal-server` feature
//! で切り分けます。feature を無効にすれば gui-lib 単体は core 無しで
//! ビルドできます。

use std::{path::PathBuf, sync::Arc};

use esotereel_core::server_network_start;
use esotereel_lib::{dirs::Directories, util::result::EsotereelError};

use crate::state::ClientState;

/// サーバー起動の成否通知です。引数は成功したかどうかとアドレスです。
pub type OnServerReady = Arc<dyn Fn(bool, &str) + Send + Sync>;

impl ClientState {
    /// 内蔵サーバーをバックグラウンドスレッドで起動します。
    ///
    /// プラグインローダーはクライアントと共有します。runtime 作成に
    /// 失敗した場合とスレッドが panic した場合は、待ち続けさせないよう
    /// `on_server_ready(false, addr)` で GUI 側へも伝えます。
    pub fn start_internal_server(
        self: &Arc<Self>,
        addr: String,
        on_server_ready: OnServerReady,
        std_plugin_dir: Option<PathBuf>,
        working_dir: Option<PathBuf>,
    ) {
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
