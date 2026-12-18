# Baseline: main against the GPUI rewrite

These scripts measure main's desktop app (Tauri + React in WebKitGTK) and the
GPUI app with the same external driver, so neither app's own probe decides
the numbers. Eli merges the GPUI rewrite only if it is clearly faster and
lighter than main. The proposed criteria are:

- Memory at least 50% lower.
- Open at least 30% faster.
- Typing and scrolling no slower.
- Binary at most 10% larger than main's.

`report.py` checks each criterion and writes the result at the top of the
report.

## Run it

On a Linux x64 machine with the build tools of both apps (see
`.github/workflows/gpui-baseline.yml` for the packages), run:

```sh
bench/baseline/run.sh --main main --gpui d0e55986c6
```

This builds both release binaries into `~/gpui-baseline`, which is skipped
when a binary for that commit exists. It writes the fixtures and the seed
profiles, then runs 7 rounds of every workflow and writes `report.md`,
`report.html` and `raw.json`. Options: `--runs`, `--cases`, `--work`, `--out`,
`--cpus` (the app's CPUs), `--x-cpu` and `--tap-cpu`. Pass the same `--out`
again to resume a stopped run. `clean.sh WORK` deletes the build trees and
keeps the binaries and results.

On GitHub Actions, change `ci-request.json` on `t3/gpui-baseline` and push,
or start "GPUI baseline" from the Actions tab once the workflow is on the
default branch. The results are the `gpui-baseline-results` artifact, and
the job summary shows the report.

Sizes come from CI artifacts and the main nightly release. This step only
downloads files:

```sh
python3 bench/baseline/sizes.py results/sizes.json --main-release <nightly tag> \
  --main-run <Nightly run id> --gpui-run <gpui-native.yml run id> --main-linux-binary <main binary>
```

## Setup of every run

- Each run starts a new Xvfb display at 1320 x 860 with 24-bit color and
  Openbox with no window frames. Both apps open a 1320 x 860 window, so
  the window fills the screen. Software rendering is used for both: Mesa's
  lavapipe Vulkan for GPUI and llvmpipe GL for WebKitGTK.
- Each run gets a new D-Bus session and a new HOME. HOME holds only the
  seed profile, which `seed.py` makes by clicking through each app's
  onboarding: main's WebKit localStorage, or GPUI's `workspace.json`, with
  analytics off. No caches are carried over between runs. The OS page cache
  is warm, because dropping it needs root, so "cold start" means a new
  process and profile, not a cold disk.
- The fixture is copied into a new folder and passed as the only argument.
- The app runs under `taskset` on `--cpus`. Xvfb with Openbox, and frametap,
  each have their own CPU. Before each run the driver waits up to 20 s for
  those CPUs to stop running normal-priority work. Work under `nice 19` is
  recorded in `niceBefore` but not waited for.
- Runs alternate: main then GPUI in even rounds, GPUI then main in odd rounds.

## How each number is taken

`frametap.c` listens for XDamage on the root window. On each damage event it
records `CLOCK_MONOTONIC`, copies the screen with MIT-SHM and keeps the frame
only if its pixels changed. It also sends all input through XTest. Screen
comparisons use the mean luma of each 8 x 8 block. A block counts as
different when its luma differs by more than 6 of 255.

| Metric | Definition |
| --- | --- |
| First paint | Launch to the first frame where more than 1% of sampled pixels differ from the most common color, so a blank window doesn't count. |
| Open (ready) | Launch to the first frame after which every frame stays within 1% of the final frame's blocks. The final frame is the screen after 2.5 s with no frame changing more than 0.1% of blocks. The 1% tolerance leaves out a fading overlay scrollbar, the caret and a word count that arrives late. |
| Fully visually complete | The same with a 0.2% tolerance. |
| Typing | The driver clicks into the text, presses End and types 20 letters, 120 to 220 ms apart. Each key is timed from the XTest key press to the first frame whose changed pixels span at least 4 x 4 px and 10 px. A caret blink is 1 to 2 px wide and never counts. The report gives the median and 95th percentile per run, and all keys pooled. |
| Scroll | With the pointer over the document, 30 wheel clicks 33 ms apart. "First" is the first click to the first frame that changes more than 0.1% of blocks. "Per click" is the median over clicks of the time to the next such frame. "Longest gap" is the longest time between changed frames while clicks are arriving. Frames per second counts changed frames. The apps scroll a different distance per click and may animate it differently, so frames per second isn't a criterion. |
| Ctrl+End | Key press to ready, as for open. PDFs use End after a click on the page, because Ctrl+End does nothing in either PDF view. |
| Next slide | Click the first slide in the strip, then press Down five times. Each press is timed to ready. |
| Save | Ctrl+S after typing, to the document file's inode, size or mtime changing and then staying the same for 150 ms. |
| Export to PDF | Ctrl+K, type "export pdf", Enter. GPUI opens a GTK save dialog, and the driver presses Enter there and times from that Enter to a complete PDF on disk. Main converts and opens the PDF in a new, unsaved tab without writing a file, and is timed from the palette's Enter to that tab being ready. These are different amounts of work, so no criterion uses export. |
| Peak RSS | Highest sum of RSS over the app's process and all its descendants, sampled every 50 ms, for opening only and for the whole workflow. For main that includes WebKitWebProcess and WebKitNetworkProcess. For GPUI it includes the `writan mcp` helper. |
| Settled RSS | The same sum 10 s after open was ready, with no input. |
| PSS | Proportional set size from `/proc/PID/smaps_rollup`, summed over the tree every 250 ms. Shared libraries count once across processes, so PSS is fairer than RSS for a multi-process app. |
| X server growth | Xvfb's RSS after open minus before launch. Pixmaps and SHM images an app asks the X server to keep live there, not in the app. |
| Idle CPU | CPU time of the tree during 8 s with no input, 2 s after open was ready, as a percent of one CPU. |

D-Bus, xdg-desktop-portal and its document portal are started by the D-Bus
session, not by the app, so neither tree counts them.

## Files

- `run.sh` is the one command. `build.sh` builds release binaries:
  `npx tauri build --bundles deb` for main, and
  `scripts/build-desktop.mjs` for GPUI. These are the same builds that each
  app ships.
- `fixtures.py` writes the fixtures from `tests/stress/perf/generate.py` and
  `desktop/app/bench/pdf_fixtures.py`, plus a 12 MP JPEG.
- `seed.py`, `display.sh`, `openbox-rc.xml`, `frametap.c` and `driver.py`
  run the measurements. `report.py` writes the report and the chart.
  `sizes.py` collects binary and installer sizes.
