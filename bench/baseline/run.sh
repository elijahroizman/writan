#!/usr/bin/env bash
# Build main and the GPUI app, then measure both. One command:
#
#   bench/baseline/run.sh --main <ref> --gpui <ref> [--runs 7] [--cases a,b] [--work DIR] [--out DIR]
#                         [--cpus 0-5] [--x-cpu 6] [--tap-cpu 7]
#
# --work holds the bare clone, the source trees, the build trees and the
# binaries (default ~/gpui-baseline). --out gets raw.json, meta.json,
# report.md, report.html and the first run's screenshots (default
# WORK/results-<main>-<gpui>-<date>). Rerunning with the same --out resumes:
# finished runs are kept. Needs Linux with Xvfb, Openbox, xdotool, the
# XDamage/XTest/XShm headers, python3 with psutil and Pillow, and the build
# tools both apps need (see README.md).
set -euo pipefail
here=$(dirname "$(realpath "$0")")
main_ref=main gpui_ref= runs=7 cases= work=~/gpui-baseline out= cpus=0-5 x_cpu=6 tap_cpu=7
while [[ $# -gt 0 ]]; do
  case $1 in
    --main) main_ref=$2; shift 2 ;;
    --gpui) gpui_ref=$2; shift 2 ;;
    --runs) runs=$2; shift 2 ;;
    --cases) cases=$2; shift 2 ;;
    --work) work=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    --cpus) cpus=$2; shift 2 ;;
    --x-cpu) x_cpu=$2; shift 2 ;;
    --tap-cpu) tap_cpu=$2; shift 2 ;;
    *) echo "Unknown option $1" >&2; exit 2 ;;
  esac
done
[[ -n $gpui_ref ]] || { echo "Pass --gpui <ref>" >&2; exit 2; }
work=$(realpath -m "$work")
mkdir -p "$work"

built=$("$here/build.sh" "$work" "$main_ref" "$gpui_ref" | tail -2)
main_bin=$(sed -n 's/^main=//p' <<<"$built")
gpui_bin=$(sed -n 's/^gpui=//p' <<<"$built")
main_sha=$(cat "$(dirname "$main_bin")/commit")
gpui_sha=$(cat "$(dirname "$gpui_bin")/commit")
out=$(realpath -m "${out:-$work/results-${main_sha:0:8}-${gpui_sha:0:8}-$(date +%Y%m%d)}")
mkdir -p "$out"

gcc -O2 -Wall -o "$here/frametap" "$here/frametap.c" -lX11 -lXext -lXdamage -lXtst
python3 "$here/fixtures.py" "$work/src-gpui" "$work/fixtures"
"$here/display.sh" start 77
python3 "$here/seed.py" "$work/seeds" main "$main_bin"
python3 "$here/seed.py" "$work/seeds" gpui "$gpui_bin"
"$here/display.sh" stop 77

python3 - "$out/meta.json" "$main_sha" "$gpui_sha" "$runs" "$main_bin" "$gpui_bin" <<'PY'
import json, os, platform, sys, time
out, main, gpui, runs, mb, gb = sys.argv[1:]
cpu = next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), "?")
json.dump(dict(main=main[:10], gpui=gpui[:10], runs=int(runs), date=time.strftime("%Y-%m-%d"),
               host=f"{platform.node()}, {cpu}, {os.cpu_count()} CPUs, {platform.platform()}",
               mainBinaryBytes=os.path.getsize(mb), gpuiBinaryBytes=os.path.getsize(gb)), open(out, "w"), indent=1)
PY

python3 "$here/driver.py" "$out" --main "$main_bin" --gpui "$gpui_bin" --fixtures "$work/fixtures" \
  --seeds "$work/seeds" --runs "$runs" ${cases:+--cases "$cases"} --cpus "$cpus" --x-cpu "$x_cpu" --tap-cpu "$tap_cpu"
python3 "$here/report.py" "$out" "$out/report.md" "$out/report.html"
echo "Results in $out"
