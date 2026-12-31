#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
sdk=${1:-iphoneos}
case "$sdk" in
  iphoneos) target=aarch64-apple-ios ;;
  iphonesimulator) target=aarch64-apple-ios-sim ;;
  *) echo "Expected iphoneos or iphonesimulator" >&2; exit 1 ;;
esac
export IPHONEOS_DEPLOYMENT_TARGET=17.0
export CARGO_TARGET_DIR="$PWD/GuestBuild/target"
export PATH="$PWD/GuestBuild/tools/cmake/data/bin:$PATH"
cargo build --locked --manifest-path guest-rust/Cargo.toml --target "$target" --release
mkdir -p "GuestBuild/$sdk"
cp "$CARGO_TARGET_DIR/$target/release/libsideb_guest.a" "GuestBuild/$sdk/"
