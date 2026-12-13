#!/bin/bash
# Build the same Swift interface for both targets, with separate Rust archives.
set -eu
cd "$(dirname "$0")/../../ios/core"
export IPHONEOS_DEPLOYMENT_TARGET=16.0
target=${1:-aarch64-apple-ios-sim}
rustup target add "$target"
cargo build --locked --release --target "$target"
cargo run --quiet --locked --manifest-path bindings/Cargo.toml -- generate \
  "target/$target/release/libwritan_ios.a" --language swift --out-dir ../App/App --no-format
