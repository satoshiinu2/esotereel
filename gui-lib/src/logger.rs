use std::any::Any;

use esotereel_lib::util::result::{LockExt, format_any_error};
use log::{Log, Metadata, Record};

/// C ABI 側が変換に使う型の再エクスポートです。
pub use log::LevelFilter;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock, RwLock},
};

/// ログ出力先への通知（純 Rust）。引数はレベル（`log::Level` の判別値）、
/// target、メッセージ。C ABI の関数ポインタからは `esotereel_gui_lib_c` が変換する。
pub type LogCallback = Arc<dyn Fn(usize, &str, &str) + Send + Sync>;

static LOG_CALLBACK: OnceLock<LogCallback> = OnceLock::new();

struct GuiLogger {
    default_level: RwLock<LevelFilter>,
    filters: RwLock<HashMap<String, LevelFilter>>,
}

impl Default for GuiLogger {
    fn default() -> Self {
        Self {
            default_level: RwLock::new(LevelFilter::Info),
            filters: RwLock::new(HashMap::new()),
        }
    }
}

static LOGGER: LazyLock<GuiLogger> = LazyLock::new(GuiLogger::default);

pub fn level_filter_from_name(name: &str) -> Option<LevelFilter> {
    match name.to_ascii_lowercase().as_str() {
        "off" => Some(LevelFilter::Off),
        "error" => Some(LevelFilter::Error),
        "warn" | "warning" => Some(LevelFilter::Warn),
        "info" => Some(LevelFilter::Info),
        "debug" => Some(LevelFilter::Debug),
        "trace" => Some(LevelFilter::Trace),
        _ => None,
    }
}

pub fn set_default_log_level(level: LevelFilter) {
    if let Ok(mut guard) = LOGGER.default_level.write_or_err() {
        *guard = level;
    } else {
        log::warn!("gui logger: default_level write lock poisoned");
    }
}

pub fn replace_log_filters(filters: HashMap<String, LevelFilter>) {
    if let Ok(mut guard) = LOGGER.filters.write_or_err() {
        *guard = filters;
    } else {
        log::warn!("gui logger: filters write lock poisoned");
    }
}

pub fn init_rust_logger(callback: LogCallback) {
    LOG_CALLBACK.set(callback).ok();
    let _ = log::set_logger(&*LOGGER);
    log::set_max_level(LevelFilter::Trace);
}

pub fn set_log_level(target: &str, level: LevelFilter) {
    if let Ok(mut guard) = LOGGER.filters.write_or_err() {
        guard.insert(target.to_string(), level);
    } else {
        log::warn!("gui logger: filters write lock poisoned");
    }
}

impl Log for GuiLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        let target_filter = self
            .filters
            .read()
            .ok()
            .and_then(|g| g.get(metadata.target()).copied());
        let default_level = self
            .default_level
            .read()
            .ok()
            .map(|g| *g)
            .unwrap_or(LevelFilter::Info);
        let filter = target_filter.unwrap_or(default_level);

        metadata.level() <= filter
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }

        if let Some(log_cb) = LOG_CALLBACK.get() {
            let msg = format!("{}", record.args());

            log_cb(record.level() as usize, record.target(), &msg);
        }
    }

    fn flush(&self) {}
}

/// panic の内容をログへ残し、整形したメッセージを返します。
pub fn log_if_panicked<T>(
    result: Result<T, Box<dyn Any + Send>>,
    context: &str,
) -> Option<String> {
    if let Err(panic_info) = result {
        let msg = format_any_error(panic_info);

        log::error!("FFI: Panic occurred in {}! Message: {}", context, msg);
        Some(msg)
    } else {
        None
    }
}
