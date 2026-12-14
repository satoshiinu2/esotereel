//! GUI クライアント側の処理（純 Rust）。
//!
//! C ABI への変換は `esotereel_gui_lib_c` が担い、このクレートはポインターや
//! `extern "C"` 型を持たない。`unsafe` はここでは使わない。

#![forbid(unsafe_code)]

pub mod commands;
pub mod logger;
pub mod network;
pub mod render;
pub mod responces;
pub mod settings;
pub mod state;
