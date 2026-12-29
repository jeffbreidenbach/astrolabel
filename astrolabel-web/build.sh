#!/bin/sh
# Builds the page's astrolabel.wasm beside it. Needs
# `rustup target add wasm32-unknown-unknown`.
set -e
cd "$(dirname "$0")"
RUSTFLAGS="-C target-feature=+simd128" cargo build --release -p astrolabel-web --target wasm32-unknown-unknown
cp ../target/wasm32-unknown-unknown/release/astrolabel_web.wasm astrolabel.wasm
