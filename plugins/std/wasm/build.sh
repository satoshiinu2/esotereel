#!/bin/sh
# Rebuild analyze.wasm from the sample crate in ./analyze.
# Developer-time only: the committed analyze.wasm is what ships and runs,
# so neither the runtime nor CI needs a wasm toolchain.
# Requires: rustup target add wasm32-unknown-unknown
set -eu
cd "$(dirname "$0")/analyze"
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/analyze.wasm ../analyze.wasm
