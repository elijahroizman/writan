#!/usr/bin/env bash
# Delete the clone, source trees and build trees of a baseline work folder.
# Keeps the binaries (bin/), fixtures, seeds and results.
# Usage: bench/baseline/clean.sh WORK
set -euo pipefail
work=$(realpath "$1")
for m in $(grep -F "$work" /proc/mounts | cut -d' ' -f2); do fusermount3 -uz "$m" || true; done
rm -rf "$work"/src-* "$work"/target-* "$work"/repo
du -sh "$work"
