# Writan stress regression suite

Tests target data loss first, then malformed inputs and visual fidelity.

- `ui/` and `native/`: browser regressions (`npm run test:browser`; see [native/README.md](native/README.md) for manual PDF/native checks).
- `samples/` and `gen/`: small committed reproductions and generators (`hostile.py` builds the large malformed set).
- `harness/`: native Rust driver outside the `crates/` workspace (`cargo build --release --manifest-path tests/stress/harness/Cargo.toml`; run via `run-drive.sh`, `fuzz-loop.sh`).
- `corpus/`: [real published documents](corpus/README.md), fetched by SHA-256.
- `perf/`: `npm run perf` corpus.
- `convert/`: [`score.py`](convert/score.py) compares converted files with the originals, both drawn by LibreOffice.

Commit only small reproductions under `samples/`. Generate large cases on demand or list third-party URLs and hashes in `corpus/manifest.tsv`.

## Run the checks

See [docs/internals/development.md](../../docs/internals/development.md#ci-and-browser-tests) for browser test setup and running `npm run test:browser`, and `scripts/test-browser.mjs` for the curated list. The signed-PDF check (`native/pdf-unchanged.mjs`) is manual; see [native/README.md](native/README.md).

To see what a browser test does on a busy computer, slow its page down instead of loading yours: `SLOWDOWN=6 node tests/stress/ui/<test>.mjs` (Chromium only).

Native browser scripts fake Tauri IPC for saves; PDF scripts use the real PDF worker. Opening without an exception is not a fidelity pass.

## Coverage limits

Browser tests do not cover macOS Dock/logout behavior, Windows file locks/associations, real cloud sync, physical displays, installer upgrades, or live updater feeds/package repositories. Full-disk cleanup has a deterministic partial-write unit test; real mounted-ENOSPC tests stay `#[ignore]`d because they need user-namespace mounts. Unsupported rendering and crash recovery are findings, not passes.

When copying sources from a machine with an earlier clock, refresh Rust source mtimes before building; `scripts/engine.mjs` skips rebuilds by mtime, so pass `--force` (`npm run engine`) for final regression builds.

## Performance corpus

After `VITE_TEST_HOOKS=1 npm run build`, run `npm run perf` (or `node scripts/perf.mjs --webkit`) — see `scripts/perf.mjs`. `PERF_BUDGET_*` thresholds are opt-in because browser timings are machine-sensitive.

To compare two builds, build each with `VITE_TEST_HOOKS=1`, then run `node scripts/perf-compare.mjs <main's dist> <this dist>`. It runs each scenario in alternating pairs on both builds on the same machine and reports what got slower, introduced main-thread stalls, or uses more retained or peak memory. Add `--webkit` to run WebKit instead of Chromium, or `--shard=k/n` to run one balanced shard. CI runs it on every pull request that changes the app, split across Chromium and WebKit jobs, all on Linux.

A scenario that loads only files that are the same code in both builds runs once, to see that it still works, and isn't compared; `--all` compares it anyway.
