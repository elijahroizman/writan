# Development

AI agents: also read [AGENTS.md](../../AGENTS.md).

## Setup

You need [Node.js](https://nodejs.org) 20.19+ or 22.12+ (CI sets up Node 24), [Rust](https://rustup.rs), and your system's build tools:

- Mac: `xcode-select --install`
- Windows: [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++". WebView2 already comes with Windows 10 and 11.
- Debian, Ubuntu: `sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libxdo-dev patchelf`

Then, from the repository's root:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked
npm install
npm run dev        # UI in a browser at http://localhost:1420
npm run app:dev    # desktop app with hot reload
```

Release WebAssembly builds (`npm run build`) also run Binaryen's `wasm-opt` and `wasm-split` when they are on `PATH` (optional for local development; required in CI). Without `wasm-split`, Word's module is larger than a release's. Office WebAssembly modules compile with `+simd128`, which requires Safari 16.4 / macOS 13.3+, WebView2, Chromium 91+, Firefox 89+, or WebKitGTK 2.40+.

`scripts/engine.mjs` keeps the engine modules it builds in `~/.cache/writan-dev/engine` (`~/Library/Caches` on a Mac, `%LOCALAPPDATA%` on Windows), at most 500 MB, and copies them into any other checkout with exactly the same code and tools. `npm run engine` always builds. Set `WRITAN_ENGINE_CACHE` to use another folder, or to `0` to turn this off.

## Building an installer

To build an installer for your own machine:

```sh
npm run app:build                   # Mac: .app and .dmg
npx tauri build --bundles nsis      # Windows: setup .exe
npx tauri build --bundles deb       # Debian, Ubuntu: .deb
```

The output goes in `src-tauri/target/release/bundle/`. A copy you build yourself isn't signed and doesn't update itself. On a Mac, open it the first time by right-clicking it and choosing **Open**. Release builds are signed in GitHub Actions, and [releases and signing](releasing.md) lists every key.

## Trying a branch as an app

Writan Dev is a branch built as its own app, to try beside the installed Writan before merging. It has its own name, settings, data folder, MCP server and `writan-dev` command, and a burgundy accent. It never updates and sends no usage data. Push the branch, then:

```sh
node scripts/dev-app.mjs                              # this branch, for Macs with Apple silicon
node scripts/dev-app.mjs all --branch fix/some-branch # another branch, for every platform
```

That builds on GitHub (`.github/workflows/dev-app.yml`), saves each installer as soon as its platform is built, and prints where, with a link to download it in a browser. When a platform fails, it prints the errors. All of it takes about 10 minutes. Nothing is released. The platforms are `mac-arm64`, `mac-x64`, `windows-x64`, `windows-arm64`, `linux-x64` (.deb and .rpm) and `linux-arm64`. Without the script, start **Dev app** in the Actions tab and download the installers from its run, where they stay for 14 days. They aren't in a zip.

A branch without the workflow is merged with the one the workflow runs from, for that build only. If the two conflict, the build stops and names the files.

**Settings › General › Remove** deletes Writan Dev and everything it keeps, and leaves the installed Writan alone. From a terminal, quit it and run `writan-dev remove`; on a Mac the command is `"/Applications/Writan Dev.app/Contents/MacOS/writan-dev"` unless you installed it. The paths are in `src-tauri/src/dev_copy.rs`.

Anything new that the app keeps outside its own data folder, or registers with the system, needs a separate name for Writan Dev in `src-tauri/src/identity.rs`, and removing in `dev_copy.rs`.

## Commands

See `package.json` for npm scripts (`dev`, `app:dev`, `typecheck`, `build`, `build:web`). For Rust tests:

```sh
cd src-tauri && cargo test
cd crates && cargo test
```

`tests/office-validator` checks a file against Office's formats with Microsoft's Open XML SDK, which catches much of what makes Office offer to repair a file. The engines' `fit_offices_formats` tests run it on files they save, in CI and with `cargo test --lib -- --ignored fit_offices_formats` (it needs .NET 8 or newer). For any file: `dotnet run --project tests/office-validator -- file.xlsx`. It misses some things, such as the order of a workbook's lists of slicers, so open files in Office before a release.

Type checking uses [tsc-rs](https://github.com/pingdotgg/ts-rust) rather than `tsc` because it was fastest here on 8 cores in Nov 2026 (0.19 s vs 0.22 s `tsrs`, 0.23 s `tsc-ts`, 0.50 s TypeScript 7.1 beta). Version 0.9.0 cut the app check from 0.55 s to 0.23 s, and its peak memory from 380 MB to 193 MB, on 4 cores in Dec 2026. Its `--fast` flag made no difference here.

## Testing in a browser

In browser mode, `http://localhost:1420/?open=/dev-samples/File.pdf` opens a git-ignored file from `dev-samples/` without a dialog.

Build with test hooks (`window.__workspace`, `__texFake`, `__fsFake`; see `src/main.tsx`, `src/state/tex.ts`, `src/lib/platform.ts`) for Playwright:

```sh
npm run build:test
ln -s ../dev-samples dist/dev-samples
npx vite preview --port 1420
```

`build:test` builds the engine with less optimization, so it's ready sooner after a change to Rust, and keeps its overflow checks. Never measure performance or download size with it. For that, and to test exactly what CI tests, use `VITE_TEST_HOOKS=1 npm run build`.

Fake `window.__TAURI_INTERNALS__` in `addInitScript` to exercise native-only paths (saving, autosave).

## Fonts and screenshots on Linux

- Linux lacks Arial, Times New Roman, Courier New, Georgia, Verdana, and Trebuchet MS (falling back to Liberation or unrelated fonts); install `ttf-mscorefonts-installer` for accurate visual checks. Calibri and Cambria always map to Carlito and Caladea (same metrics; not a bug). Monospace falls back to Nimbus Mono without `fonts-dejavu-core`.
- Crop screenshots to the changed area and take them at 2x (`launch()` in `tests/stress/ui/harness.mjs` sets `deviceScaleFactor: 2` and `shot()` guards viewport clipping). Linux screenshots still differ slightly from macOS (FreeType weight and Inter vs San Francisco).

## CI and browser tests

See `.github/workflows/ci.yml` for what CI runs per component.

To run the browser regression suite locally (requires the Setup toolchain above; `--with-deps` installs Chromium's Linux packages):

```sh
npm ci
npx playwright install --with-deps chromium
npm run build:test
npm run test:browser
```

The tests of shared documents run apart, with the relay: `(cd src-tauri && cargo build -p collab-relay) && npm run test:browser -- --sharing`.

See `scripts/test-browser.mjs` for ports, concurrency, and test list, and [the stress suite](../../tests/stress/README.md) for coverage limits and extra tests.

## Native code

Mac and Windows build on case-insensitive file systems: never add two paths that differ only in case. A `.ts` beside a `.tsx` counts too (`Shapes.tsx` and `shapes.ts`), because imports leave the extension out.

## Where things are

Non-obvious locations and design docs:

- `src/editors/`: lazy-loaded built-in editors (`docx`, `xlsx`, `pptx`, `pdf`, `markdown`, `text`, `image`, `latex`).
- `src/components/ui.tsx`: design system; `src/lib/platform.ts`: native I/O with browser fallbacks.
- `src/state/shortcuts.ts`: every keyboard shortcut and the user's changes, as [TanStack Hotkeys](https://tanstack.com/hotkeys/latest/docs/overview) strings (`Mod+Shift+N`). `src/state/keyboard.ts` is the one keydown listener that runs them, in the app and the web build. `src/lib/keys.ts` turns keys into labels (`keyLabel`), and Settings records new keys with Hotkeys' recorder.
- `src-tauri/windows/hooks.nsh`: NSIS install/uninstall hooks; `src-tauri/linux/`: `.deb`/`.rpm`/Arch scripts and signing keys.
- `src-tauri/src/services.rs`: the right-click menus in Finder, File Explorer, Dolphin, Nemo and GNOME Files. [file-manager-menus.md](file-manager-menus.md) says how each one reaches the app.
- Design docs in this folder: [analytics.md](analytics.md), [render-reports.md](render-reports.md), [collaboration.md](collaboration.md), [web.md](web.md), [office-compiler.md](office-compiler.md), [office-engine.md](office-engine.md).

## The icon

`assets/app-icon.svg` is the source of the macOS icon. It puts the tile on Apple's icon grid, with a shadow. `assets/app-icon-full.svg` is the same mark for Windows and Linux, with the tile filling the canvas as taskbar icons there do. After changing either, regenerate only the desktop sizes (omit mobile/Windows Store outputs):

```sh
npx tauri icon assets/app-icon.svg -o /tmp/icons-mac
cp /tmp/icons-mac/icon.icns src-tauri/icons/
npx tauri icon assets/app-icon-full.svg -o /tmp/icons
cp /tmp/icons/{32x32.png,128x128.png,128x128@2x.png,icon.ico,icon.png} src-tauri/icons/
```

`public/favicon.svg` is the same mark, full bleed for small browser sizes.

After changing `Logo` in `src/components/ui.tsx`, run `node scripts/app-icons.mjs` to regenerate Writan Dev's icons in `src-tauri/icons/dev-app/` and the runtime icon variants: `src-tauri/icons/variants/*.png` for macOS and `src-tauri/icons/variants/full/*.png` for Windows and Linux.

## Windows installer hooks

On Linux with `makensis`, run `python3 scripts/check-windows-hooks.py` to compile-check `src-tauri/windows/hooks.nsh` (checks hook syntax/includes only, not a real Windows upgrade).
