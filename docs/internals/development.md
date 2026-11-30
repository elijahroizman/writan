# Development

AI agents: also read [AGENTS.md](../../AGENTS.md). It has the rules for pull requests and explains why documents on Linux show look-alike fonts.

## Setup

You need [Node.js](https://nodejs.org) 20.19 or a later 20.x release, or 22.12 or newer, which is what Vite asks for. CI uses Node 22. You also need [Rust](https://rustup.rs) and your system's build tools:

- Mac: `xcode-select --install`
- Windows: [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++". WebView2 already comes with Windows 10 and 11.
- Debian, Ubuntu: `sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libxdo-dev patchelf`

Then, from the repository's root:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked
npm install
npm run dev        # the UI in your browser at http://localhost:1420
npm run app:dev    # the real app, with hot reload
```

Both `npm run dev` and `npm run build` compile the document engine to WebAssembly. The wasm-bindgen CLI version must match the one in `crates/office-wasm/Cargo.toml`.

The browser version uses file pickers and downloads in place of the native file dialogs, which is enough for most UI work.

## Building an installer

To build an installer for your own machine:

```sh
npm run app:build                   # Mac: .app and .dmg
npx tauri build --bundles nsis      # Windows: setup .exe
npx tauri build --bundles deb       # Debian, Ubuntu: .deb
```

The output goes in `src-tauri/target/release/bundle/`. A copy you build yourself isn't signed and doesn't update itself. On a Mac, open it the first time by right-clicking it and choosing **Open**. Release builds are signed in GitHub Actions, and [releases and signing](releasing.md) lists every key.

## Commands

```sh
npm run dev            # UI in a browser at http://localhost:1420
npm run app:dev        # the app, with hot reload
npm run typecheck      # tsc-rs, a Rust port of the TypeScript compiler
npm run build          # licenses, type check, production build into dist/
npm run build:web      # the web build for links to shared documents, into dist-web/ (needs clang; see web.md)
npm run plugins        # builds the optional plugins into plugins/<id>/dist
cd src-tauri && cargo test
cd crates && cargo test     # the office compiler
```

Type checking uses [tsc-rs](https://github.com/pingdotgg/ts-rust), not Microsoft's `tsc`. In November 2026 it was the fastest checker here on 8 cores: checking the app and the plugins took 0.19 s with tsc-rs 0.8.0, 0.22 s with [tsrs](https://github.com/oxc-project/tsrs), 0.23 s with [tsc-ts](https://github.com/vercel-labs/tsc-ts) and 0.50 s with TypeScript 7.1 beta. On 4 cores tsc-rs and tsrs tie, and on 2 cores tsrs is faster.

## Testing in a browser

In browser mode, `http://localhost:1420/?open=/dev-samples/File.pdf` opens a file from `dev-samples/` (git-ignored) without a dialog.

A production build is lighter than the dev server and exposes test hooks (`window.__workspace`, the store):

```sh
VITE_TEST_HOOKS=1 npx vite build
ln -s ../dev-samples dist/dev-samples
npx vite preview --port 1420
```

Playwright can drive that build. To test code that only runs in the app (saving, autosave), fake `window.__TAURI_INTERNALS__` in `addInitScript`. Test builds also accept `window.__texFake` in place of the system's TeX, and `window.__fsFake` (`{ list(path), isDir(path) }`) as the file system behind Open Folder.

## CI and browser tests

On a pull request, CI checks the parts that changed. The Office engine gets format, Clippy, tests, WebAssembly builds and LibreOffice samples. The native app gets Linux Clippy and tests. The frontend gets a build, a type check and regression tests in headless Chromium. An engine change checks the frontend too. Pushes to `main` and manual runs check everything. The `ci` check fails when any job fails or is cancelled, and passes when a part that didn't change skips its jobs.

To run the browser tests yourself, install Node 22, which CI uses, along with Rust's `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.129. `npm ci` installs Playwright, but its Chromium downloads separately. On Linux, `--with-deps` also installs the system packages Chromium needs. Then run:

```sh
npm ci
npx playwright install --with-deps chromium
VITE_TEST_HOOKS=1 npm run build
npm run test:browser
```

The runner starts and stops its own preview on `127.0.0.1:4173`, so leave that port free. It runs a chosen set of tests on local files a few at a time, and `BROWSER_TEST_JOBS=1` runs them one by one with live output. A test fails on a failed assertion or when it runs past its time limit. The tests use a fake native bridge, not the installed desktop app. [The stress suite](../../tests/stress/README.md) covers more, and says what it can't test.

## Native code

Rust lives in `src-tauri/`. `cargo check` there checks the code for the system you're on. Some tests reach the network or need TeX and are marked `#[ignore]`; run them with `cargo test -- --ignored`.

Mac and Windows build on case-insensitive file systems, so never add two paths that differ only in case.

## Where things are

```
src/
  App.tsx                 shell: tabs, menu commands, session restore, drag and drop
  state/                  open tabs and saving, settings, plugins, TeX
  platform/               where the app runs and what it can do there (`can`), and the one way to Rust (`native`); see platforms.md
  lib/platform.ts         files, dialogs, folders and the window, built on platform/ (browser fallbacks for dev)
  lib/dialogs.ts          the app's own questions and alerts (components/Dialogs.tsx)
  lib/updater.ts          update checks, the Tauri updater, and apt on Linux
  lib/analytics/          anonymous usage events and what they may contain (see analytics.md); the consent store is state/analytics.ts
  components/             title bar and tabs, Home, the onboarding (Setup.tsx), Settings, the three-pane workbench; ui.tsx is the design system the rest are built from
  editors/{docx,pptx,pdf,markdown,text}/   built-in editors, each loaded the first time it's needed
  collab/                 sharing a document for editing together (see collaboration.md)
  collab/agents/          AI agents in shared documents: their tools, the MCP bridge, names and logos, the skill
  web/                    the web build's shell, for guests who open a link (see web.md)
  plugins/catalog.ts      every plugin and the file types it opens
  plugins/api.ts          the contract an optional plugin's editor implements
plugins/<id>/             plugin bundles (Images ships in the app; LaTeX is downloaded)
scripts/licenses.mjs      collects license texts for Settings (runs in npm run build)
src-tauri/
  src/lib.rs              app setup, Open With handling
  src/plugins.rs          downloads, checks and serves optional plugins (wsplugin: scheme)
  src/tex.rs              finds, runs, installs and removes the system's TeX
  src/update.rs           the latest release's notes, Mac relaunch, apt updates on Linux
  src/analytics.rs        posts usage events to PostHog for the page
  windows/hooks.nsh       closes Writan before a Windows install or uninstall
  src/defaults.rs         makes Writan the default app for its file types
  src/collab/             the relay that orders shared documents' changes, its WebSocket server and client, and the MCP server for agents (mcp.rs)
  src/agents.rs           sets up Writan's MCP server and skill in Claude Code, Codex, Antigravity, Grok Build, Hermes and Pi
  src/files.rs            raw-bytes file reading and atomic saving
  src/menu.rs             the native menu bar
  linux/                  the .deb's install scripts and APT signing key
crates/collab-wasm/       iroh's guest side in WebAssembly, for the web build (see web.md)
crates/                   the office compiler and engine: Rust, compiled to WebAssembly for the Word, PowerPoint and Excel editors (see office-compiler.md and office-engine.md)
```

## The icon

`assets/app-icon.svg` is the source of every app icon. After changing it, regenerate the sizes the app uses (the command also makes mobile and Windows Store sizes; leave those out):

```sh
npx tauri icon assets/app-icon.svg -o /tmp/icons
cp /tmp/icons/{32x32.png,128x128.png,128x128@2x.png,icon.icns,icon.ico,icon.png} src-tauri/icons/
```

`public/favicon.svg` is the same mark, full bleed for small sizes, used by the browser version.

The runtime choices in Settings use `Logo` in `src/components/ui.tsx` as their source. After changing its artwork, run `node scripts/app-icons.mjs` to regenerate `src-tauri/icons/variants/*.png`. The script needs the npm dependencies; it renders with the Tauri CLI, as for the bundled icons, and puts each tile on the bundled icon's grid with its margin and shadow, so the Dock and taskbar show every choice at the same size. These variants change the running app's icon; the bundled icon stays the default.

## The onboarding's pictures

`src/components/tour/*.webp` are screenshots of the app, in light and dark, opened on the sample documents in `scripts/tour/`. The `collab` and `agents` pictures need the standalone relay with MCP on: a second window joins the shared document, and two MCP clients write in it as Claude Code and Codex. The `extras` picture compiles `scripts/tour/Orbits.tex` with this computer's pdflatex and needs the LaTeX plugin built with `npm run plugins`. After a change that shows in them, serve a test build and run the script (it uses Playwright, which `npm ci` installs; the first time, also run `npx playwright install chromium` to download the browser):

```sh
VITE_TEST_HOOKS=1 npx vite build && npx vite preview --port 1420
(cd src-tauri && cargo run --example collab_relay -- --port 47812 --mcp tour-token --bridge tour-key)
node scripts/tour-shots.mjs http://localhost:1420/                # every picture
node scripts/tour-shots.mjs http://localhost:1420/ collab agents  # just some
```

## Windows installer hooks

On Linux with `makensis` installed, run `python3 scripts/check-windows-hooks.py`. This compiles the installer and uninstaller hooks against NSIS's real Restart Manager, LogicLib and FileFunc includes. The harness substitutes Tauri's `CheckIfAppIsRunning` macro, which otherwise needs its Windows plugin DLL. It checks the hook code, not a complete installer or a running Windows upgrade.

Release outputs are `Writan.app`, `Writan_<version>_aarch64.dmg` (Apple silicon), `Writan_<version>_x64.dmg` (Intel Mac), `Writan_<version>_x64-setup.exe`, `Writan_<version>_amd64.deb`, `Writan_<version>_arm64.deb`, `Writan-<version>-1.x86_64.rpm`, `Writan-<version>-1.aarch64.rpm`, `writan-<version>-1-x86_64.pkg.tar.zst` and `writan-<version>-1-aarch64.pkg.tar.zst`. The Linux package name is `writan`. See [the rename upgrade paths](releasing.md#rename-to-writan-0100).
