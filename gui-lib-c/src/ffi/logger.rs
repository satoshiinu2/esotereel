use std::sync::Arc;

use esotereel_gui_lib::logger::LevelFilter;

use crate::ffi::stringview::FfiStringView;

pub type LogOutCStrFn = extern "C" fn(
    level: usize,
    target: FfiStringView,
    msg: FfiStringView,
);

#[repr(u8)]
pub enum CLogLevel {
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl From<CLogLevel> for LevelFilter {
    fn from(value: CLogLevel) -> Self {
        match value {
            CLogLevel::Off => LevelFilter::Off,
            CLogLevel::Error => LevelFilter::Error,
            CLogLevel::Warn => LevelFilter::Warn,
            CLogLevel::Info => LevelFilter::Info,
            CLogLevel::Debug => LevelFilter::Debug,
            CLogLevel::Trace => LevelFilter::Trace,
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn init_rust_logger(callback: LogOutCStrFn) {
    esotereel_gui_lib::logger::init_rust_logger(Arc::new(move |level, target, msg| {
        callback(level, target.into(), msg.into());
    }));
}

#[unsafe(no_mangle)]
pub extern "C" fn set_log_level(target: FfiStringView, level: CLogLevel) {
    if let Ok(target_str) = target.as_str() {
        esotereel_gui_lib::logger::set_log_level(target_str, level.into());
    }
}
