use esotereel_core::permissions::SessionConfig;
use esotereel_core::server_network_start;
use esotereel_lib::dirs::Directories;
use esotereel_lib::{prebootstrap::PreBootstrapSettings, util::logger::init_logger_with_settings};
use std::env;
use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let std_plugin_dir = env::var("ESOTEREEL_PLUGIN_DIR")
        .ok()
        .map(|s| PathBuf::from(s));

    let working_dir = env::var("ESOTEREEL_WORKING_DIR")
        .ok()
        .map(|s| PathBuf::from(s));

    let dirs_def = Directories::new(std_plugin_dir, working_dir);
    let prebootstrap_settings = dirs_def
        .prebootstrap_settings_path()
        .and_then(|path| PreBootstrapSettings::load(&path))
        .unwrap_or_else(|error| {
            eprintln!("Failed to load prebootstrap settings: {error}");
            PreBootstrapSettings::default()
        });

    init_logger_with_settings(log_out_callback, &prebootstrap_settings);

    let server_addr = resolve_server_addr(env::var("ESOTEREEL_SERVER_ADDR").ok().as_deref());
    // 認証設定はセッション設定。起動時に環境変数で決まる
    let session_config = SessionConfig::from_env();
    server_network_start(
        &server_addr,
        None::<fn(bool, &str)>,
        dirs_def,
        None,
        session_config,
    )
    .await;
}

/// The listen address used when `ESOTEREEL_SERVER_ADDR` is unset or blank.
const DEFAULT_SERVER_ADDR: &str = "127.0.0.1:12345";

/// `ESOTEREEL_SERVER_ADDR` からサーバー listen アドレス解決
/// 前後空白を除いてそのまま使用。未設定／空／空白のみは [`DEFAULT_SERVER_ADDR`]
fn resolve_server_addr(value: Option<&str>) -> String {
    match value.map(str::trim) {
        Some(addr) if !addr.is_empty() => addr.to_string(),
        _ => DEFAULT_SERVER_ADDR.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_server_addr_uses_env_value() {
        assert_eq!(
            resolve_server_addr(Some("127.0.0.1:23456")),
            "127.0.0.1:23456"
        );
    }

    #[test]
    fn resolve_server_addr_trims_surrounding_whitespace() {
        assert_eq!(
            resolve_server_addr(Some("  127.0.0.1:23456  ")),
            "127.0.0.1:23456"
        );
    }

    #[test]
    fn resolve_server_addr_falls_back_when_unset_or_blank() {
        assert_eq!(resolve_server_addr(None), DEFAULT_SERVER_ADDR);
        assert_eq!(resolve_server_addr(Some("")), DEFAULT_SERVER_ADDR);
        assert_eq!(resolve_server_addr(Some("   ")), DEFAULT_SERVER_ADDR);
    }
}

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
