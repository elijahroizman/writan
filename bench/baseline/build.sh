#!/usr/bin/env bash
# Build release binaries of main (Tauri + React) and the GPUI app for the baseline.
# Usage: bench/baseline/build.sh WORKDIR MAIN_REF GPUI_REF
# Writes WORKDIR/bin/main-<sha>/writan and WORKDIR/bin/gpui-<sha>/writan, and
# skips a build whose binary already exists. Build trees live in WORKDIR/src-*
# and WORKDIR/target-*; delete them with bench/baseline/clean.sh.
set -euo pipefail
# Build logs go to stderr; stdout gets only the two binary paths at the end.
exec 3>&1 1>&2
work=$(realpath -m "$1"); main_ref=$2; gpui_ref=$3
repo_url=${WRITAN_REPO:-https://github.com/elijahroizman/writan}
mkdir -p "$work/bin"
[[ -f ~/.cargo/env ]] && source ~/.cargo/env
if ! command -v node >/dev/null && [[ -s ~/.nvm/nvm.sh ]]; then source ~/.nvm/nvm.sh; nvm use 24 >/dev/null; fi

if [[ ! -d "$work/repo" ]]; then git clone --quiet --bare "$repo_url" "$work/repo"; fi
git -C "$work/repo" fetch --quiet origin '+refs/heads/*:refs/heads/*' '+refs/pull/*/head:refs/pull/*/head' 2>/dev/null \
  || git -C "$work/repo" fetch --quiet origin '+refs/heads/*:refs/heads/*'
resolve() { git -C "$work/repo" rev-parse --verify --quiet "${1#origin/}^{commit}" || { echo "Unknown ref $1" >&2; exit 1; }; }
main_sha=$(resolve "$main_ref"); gpui_sha=$(resolve "$gpui_ref")

checkout() { # name sha
  local dir="$work/src-$1"
  if [[ ! -d "$dir" ]]; then git -C "$work/repo" worktree add --quiet --detach "$dir" "$2"; fi
  git -C "$dir" checkout --quiet --detach --force "$2"
  echo "$dir"
}

out="$work/bin/main-${main_sha:0:10}"
if [[ ! -x "$out/writan" ]]; then
  src=$(checkout main "$main_sha")
  ( cd "$src"
    npm ci --no-audit --no-fund --loglevel=error
    # tauri build runs `npm run build` (engine WASM, licenses, typecheck, Vite) first.
    CARGO_TARGET_DIR="$work/target-main" npx tauri build --bundles deb --ci )
  mkdir -p "$out"
  cp "$work/target-main/release/writan" "$out/writan"
  cp "$work"/target-main/release/bundle/deb/*.deb "$out/" 2>/dev/null || true
  echo "$main_sha" > "$out/commit"
fi

out="$work/bin/gpui-${gpui_sha:0:10}"
if [[ ! -x "$out/writan" ]]; then
  src=$(checkout gpui "$gpui_sha")
  ( cd "$src/desktop/app" && CARGO_TARGET_DIR="$work/target-gpui" node ../../scripts/build-desktop.mjs )
  mkdir -p "$out"
  cp "$work/target-gpui/release/writan" "$out/writan"
  echo "$gpui_sha" > "$out/commit"
fi
echo "main=$work/bin/main-${main_sha:0:10}/writan" >&3
echo "gpui=$work/bin/gpui-${gpui_sha:0:10}/writan" >&3
