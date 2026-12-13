//! GUI クライアント側の処理（純 Rust）。
//!
//! C ABI への変換は `gui-lib-c` が担い、このクレートはポインターや
//! `extern "C"` 型を持たない。`unsafe` はここでは使わない。

#![forbid(unsafe_code)]

pub mod commands;
pub mod logger;
pub mod network;
pub mod render;
pub mod responces;
pub mod settings;
pub mod state;
