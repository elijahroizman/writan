# Writan stress regression suite

Tests target data loss first, then malformed inputs and visual fidelity.

- `ui/` and `native/`: browser scripts against a test build. Most run in `npm run test:browser`; [native/README.md](native/README.md) covers the save and PDF ones.
- `samples/`: small committed reproductions, made by the generators in `gen/` (`hostile.py` writes the large malformed set).
- `harness/`: a native Rust driver for the office crates (`drive`, `fuzz`, `save-app`, `undoall`). Build it with `cargo build --release --manifest-path tests/stress/harness/Cargo.toml`; `run-drive.sh` and `fuzz-loop.sh` run it over many files with memory and time limits.
- `corpus/`: [real published documents](corpus/README.md), fetched by hash.
- `perf/`: the `npm run perf` corpus.

Small reproductions are committed under `samples/`. Environment-dependent cases create their own files in Rust tests or embed a fake filesystem in a browser script. Large or third-party samples have generator scripts or a URL and SHA-256 in `corpus/manifest.tsv`. The fetcher verifies those hashes.

## Run the checks

The native test workload runs locally. Keep it sequential on the smaller machine:

```sh
cargo test --manifest-path src-tauri/Cargo.toml -- --test-threads=1
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

The curated browser regressions run locally and in CI with pinned Playwright and headless Chromium. Install Node 22, Rust's `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.129 first:

```sh
npm ci
npx playwright install --with-deps chromium
VITE_TEST_HOOKS=1 npm run build
npm run test:browser
```

The runner owns a preview server on `127.0.0.1:4173`; leave that port free. It runs CSS-font safety, data safety, hidden sheets, malformed files, security, slide clipboard and save conflicts (among others) a few at a time, with a 180-second timeout per script and a nonzero exit on failure. The curated list and exclusion reasons live in `scripts/test-browser.mjs`. The external signed-PDF test (`native/pdf-unchanged.mjs`) stays manual; [native/README.md](native/README.md) has its steps.

CI checks changed components on pull requests, and everything on `main` or manual runs: Office formatting/Clippy/tests/WASM builds and LibreOffice samples, native Linux Clippy/tests, and the frontend build/typecheck/browser suite. Engine changes also trigger the frontend. Run `cargo test --workspace --all-features` in `crates/` for the Office tests locally.

The native browser scripts fake IPC for save behavior; the PDF script uses the real PDF worker. Opening without an exception is not a fidelity pass.

## Coverage limits

Chromium and WebKit tests exercise browser builds. They do not establish macOS Dock/logout behavior, Windows locks/file associations, actual cloud sync, physical display configurations, or an installer upgrade. Tests did not modify updater feeds or package repositories. Full-disk cleanup has a deterministic partial-write test; a real mounted-full-filesystem test remains ignored because this host disallows the required namespace mount. Unsupported rendering and crash recovery remain explicit findings, not passes.

When copying sources from a machine with an earlier clock, refresh Rust source mtimes on the build host before invoking Cargo. The engine script normally uses mtimes to skip builds, so use `--force` for the final regression build and verify Cargo actually recompiles the changed crates.

## Performance corpus

After `VITE_TEST_HOOKS=1 npm run build`, `npm run perf` generates a deterministic large Word document and spreadsheet under `tests/stress/perf/generated/`, starts the production preview, and reports startup bytes plus open, first-paint, typing and scrolling timings in Chromium. `node scripts/perf.mjs --webkit` runs the same corpus in WebKit when that Playwright runtime is installed. Optional budgets (`PERF_BUDGET_OPEN_MS`, `PERF_BUDGET_PAINT_MS`, `PERF_BUDGET_KEY_MS`, `PERF_BUDGET_STARTUP_BYTES`) make the script fail when a regression exceeds them; they are opt-in because browser timings remain machine-sensitive.
