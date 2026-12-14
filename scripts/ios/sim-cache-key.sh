#!/bin/bash
# Computes deterministic cache keys and change flags for the iOS Simulator app bundle so `ios`
# (saving on main/PR) and `perf-compare-ios` (restoring main on PR) always use the exact same key.
#
# Usage:
#   bash scripts/ios/sim-cache-key.sh <rev> <arch> <node_version> <web_rust_key> <core_rust_key>
set -euo pipefail

rev="$1"
arch="$2"
node_version="$3"
web_rust="$4"
core_rust="$5"

xcode="$(xcodebuild -version | tr '\n' '-' | tr -cs 'A-Za-z0-9._-' '-')"

tree_hash() {
  local target_rev="$1"
  shift
  git ls-tree "$target_rev" -- "$@" | git hash-object --stdin
}

app_inputs=(
  ios/App
  ios/core
  src
  src-tauri/src/remote/proto.rs
  src-tauri/icons/128x128.png
  crates
  .cargo
  plugins
  public
  assets/third-party
  scripts/engine.mjs
  scripts/wasm-tools.mjs
  scripts/licenses.mjs
  scripts/ios/resources.mjs
  scripts/ios/build-core.sh
  .github/actions/install-binaryen
  .github/workflows/ios.yml
  package.json
  package-lock.json
  index.html
  tsconfig.json
  vite.config.ts
)

native_inputs=(
  ios/App
  ios/core
  src-tauri/src/remote/proto.rs
  scripts/ios/build-core.sh
  .github/workflows/ios.yml
)

core_inputs=(
  ios/core
  src-tauri/src/remote/proto.rs
  scripts/ios/build-core.sh
)

app_tree="$(tree_hash "$rev" "${app_inputs[@]}")"
native_tree="$(tree_hash "$rev" "${native_inputs[@]}")"
core_tree="$(tree_hash "$rev" "${core_inputs[@]}")"
toolchain_hash="$(printf 'node=%s\nweb=%s\ncore=%s\napp=%s\n' "$node_version" "$web_rust" "$core_rust" "$app_tree" | git hash-object --stdin)"

echo "xcode=${xcode}"
echo "app-key=ios-sim-app-v2-${arch}-${xcode}-${toolchain_hash}"
echo "native-hash=${native_tree}"
echo "core-hash=${core_tree}"
