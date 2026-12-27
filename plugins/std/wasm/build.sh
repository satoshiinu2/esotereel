#!/bin/sh
# analyze.wasm 再生成（./analyze のサンプルクレートから）
# 開発時専用。配布・実行はコミット済み analyze.wasm のため
# ランタイム・CI に wasm ツールチェーン不要
# 要: rustup target add wasm32-unknown-unknown
set -eu
cd "$(dirname "$0")/analyze"
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/analyze.wasm ../analyze.wasm
