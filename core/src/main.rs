use esotereel_core::permissions::SessionConfig;
use esotereel_core::server_network_start;
use esotereel_lib::dirs::Directories;
use esotereel_lib::permissions::PermissionLevel;
use esotereel_lib::{prebootstrap::PreBootstrapSettings, util::logger::init_logger_with_settings};
use std::path::PathBuf;

/// `--addr` 未指定時の listen アドレス
const DEFAULT_SERVER_ADDR: &str = "127.0.0.1:12345";

/// 単体サーバーの起動引数。環境変数は使わない
#[derive(Debug)]
struct ServerArgs {
    addr: String,
    std_plugin_dir: Option<PathBuf>,
    working_dir: Option<PathBuf>,
    session_config: SessionConfig,
}

impl Default for ServerArgs {
    fn default() -> Self {
        Self {
            addr: DEFAULT_SERVER_ADDR.to_string(),
            std_plugin_dir: None,
            working_dir: None,
            session_config: SessionConfig::default(),
        }
    }
}

const USAGE: &str = "\
usage: esotereel_core [options]
  --addr <addr>                listen address (default 127.0.0.1:12345)
  --allow-remote-bind          allow a non-loopback listen address
  --default-level <level>      join level: visitor (default), member, operator
  --upload-quota-bytes <n>     per-connection upload quota (default 4 GiB)
  --local-token <token>        token proving the local (host) connection
  --plugin-dir <path>          standard plugin directory
  --working-dir <path>         working directory";

/// 起動引数の解析。未知の引数・値不足・不正値はエラー
fn parse_args<I: Iterator<Item = String>>(args: I) -> Result<ServerArgs, String> {
    let mut parsed = ServerArgs::default();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| format!("{name} requires a value"))
        };
        match arg.as_str() {
            "--addr" => parsed.addr = value("--addr")?.trim().to_string(),
            "--allow-remote-bind" => parsed.session_config.allow_remote_bind = true,
            "--default-level" => {
                let level = value("--default-level")?;
                parsed.session_config.default_level = PermissionLevel::parse(&level)
                    .ok_or_else(|| format!("unknown --default-level: {level}"))?;
            }
            "--upload-quota-bytes" => {
                let quota = value("--upload-quota-bytes")?;
                parsed.session_config.upload_quota_bytes = quota
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --upload-quota-bytes: {quota}"))?;
            }
            "--local-token" => {
                parsed.session_config.local_token = Some(value("--local-token")?);
            }
            "--plugin-dir" => parsed.std_plugin_dir = Some(PathBuf::from(value("--plugin-dir")?)),
            "--working-dir" => parsed.working_dir = Some(PathBuf::from(value("--working-dir")?)),
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument: {other}\n{USAGE}")),
        }
    }
    Ok(parsed)
}

#[tokio::main]
async fn main() {
    // 認証設定はセッション設定。起動引数で決まる
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };

    let dirs_def = Directories::new(args.std_plugin_dir, args.working_dir);
    let prebootstrap_settings = dirs_def
        .prebootstrap_settings_path()
        .and_then(|path| PreBootstrapSettings::load(&path))
        .unwrap_or_else(|error| {
            eprintln!("Failed to load prebootstrap settings: {error}");
            PreBootstrapSettings::default()
        });

    init_logger_with_settings(log_out_callback, &prebootstrap_settings);

    server_network_start(
        &args.addr,
        None::<fn(bool, &str)>,
        dirs_def,
        None,
        args.session_config,
    )
    .await;
}

#[cfg(test)]
#[path = "../tests/unit/main_tests.rs"]
mod tests;

fn log_out_callback(level: usize, msg: String) {
    let level_str = match level {
        1 => "ERROR",
        2 => "WARN",
        3 => "INFO",
        4 => "DEBUG",
        5 => "TRACE",
        _ => "LOG",
    };
    println!("[{}] {}", level_str, msg);
}
