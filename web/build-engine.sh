#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo rustc --locked -p sideb-recommendations --features bridge --crate-type cdylib --target wasm32-unknown-unknown --release
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/sideb_recommendations.wasm" web/src/engine.generated.wasm
