# Development

How to set up, build and run Writan. [Testing](testing.md) says which checks a change needs, and [CONTRIBUTING.md](../../CONTRIBUTING.md) covers pull requests. AI agents also follow [AGENTS.md](../../AGENTS.md).

## Set up

1. Install [Node.js](https://nodejs.org) 20.19+ or 22.12+ (CI uses 24) and [Rust](https://rustup.rs).
2. Install your system's build tools:
   - **Mac:** `xcode-select --install`
   - **Windows:** [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++"
   - **Debian, Ubuntu:** `sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libxdo-dev patchelf`
3. From the repository's root:

   ```sh
   rustup target add wasm32-unknown-unknown
   cargo install wasm-bindgen-cli --version 0.2.129 --locked
   npm install
   ```

`wasm-bindgen-cli` has to be the exact version `crates/Cargo.toml` pins. Binaryen's `wasm-opt` and `wasm-split` are optional here and required in CI. Without `wasm-split`, Word's module is larger than a release's.

## Run it

```sh
npm run dev        # the interface in a browser, at http://localhost:1420
npm run app:dev    # the desktop app, which reloads as you edit
```

In the browser, `http://localhost:1420/?open=/dev-samples/File.pdf` opens a file without a dialog. Put files in `dev-samples/`, which git ignores.

After a change to Rust in `crates/`, run `npm run engine:fast`. It builds quickly and keeps overflow checks, so never measure speed or download size with it. `npm run build` makes the release engine.

Built engine modules are shared between checkouts on the same computer, in `~/.cache/writan-dev/engine` on Linux, up to 500 MB. Only a build of exactly the same code is reused. `npm run engine` always builds, and `WRITAN_ENGINE_CACHE=0` turns sharing off.

## Build an installer

```sh
npm run app:build                   # Mac: .app and .dmg
npx tauri build --bundles nsis      # Windows: setup .exe
npx tauri build --bundles deb       # Debian, Ubuntu: .deb
```

They go in `src-tauri/target/release/bundle/`. A copy you build isn't signed and doesn't update itself. On a Mac, right-click it and choose **Open** the first time. Signed builds come from [the release workflows](releasing.md).

## Try a branch as an app

Writan Dev is a branch built as an app of its own, to use beside the installed Writan before merging. It has its own name, settings, data and `writan-dev` command. It never updates and sends no usage data. Push the branch, then:

```sh
node scripts/dev-app.mjs                              # this branch, for Macs with Apple silicon
node scripts/dev-app.mjs all --branch fix/some-branch # another branch, for every platform
```

GitHub builds it in about 10 minutes, and the script prints where it saved each installer. The platforms are listed in `scripts/dev-app.mjs`. Without the script, start **Dev app** in the Actions tab.

To delete it with everything it keeps, use **Remove Writan Dev** in **Settings › General**, or quit it and run `writan-dev remove`.

**When you add something the app keeps outside its data folder, or registers with the system**, give it a separate name for Writan Dev in `src-tauri/src/identity.rs`, and remove it in `src-tauri/src/dev_copy.rs`. Otherwise the two apps overwrite each other.

## Traps

- **File names.** Macs and Windows ignore case in file names. Never add two paths that differ only in case, or a `.ts` beside a `.tsx` of the same name, since imports leave out the extension.
- **Fonts on Linux.** Linux has no Arial, Times New Roman or Georgia, so text there is drawn in a stand-in. Install `ttf-mscorefonts-installer` before you judge how a document looks. Calibri and Cambria always show as Carlito and Caladea, which have the same widths.
- **Browser versions.** The engines are built with WebAssembly SIMD, which needs Safari 16.4 (macOS 13.3), Chromium 91, Firefox 89 or WebKitGTK 2.40. Ask before raising that.
- **Type checking** runs `tsc-rs`, not `tsc`, because it was the fastest checker here. It needs the engine built first, since the engine's types come from that build.
- **Usage data.** Builds you make send nothing. Released and nightly builds do, so turn **Help make Writan better** off before you test with one.

## Icons

`assets/app-icon.svg` is the Mac icon, on Apple's grid with a shadow. `assets/app-icon-full.svg` is the same mark for Windows and Linux, where icons fill the canvas. After changing either, copy only these sizes:

```sh
npx tauri icon assets/app-icon.svg -o /tmp/icons-mac
cp /tmp/icons-mac/icon.icns src-tauri/icons/
npx tauri icon assets/app-icon-full.svg -o /tmp/icons
cp /tmp/icons/{32x32.png,128x128.png,128x128@2x.png,icon.ico,icon.png} src-tauri/icons/
```

`public/favicon.svg` is the same mark for browser tabs. After changing `Logo` in `src/components/ui.tsx`, run `node scripts/app-icons.mjs`, which draws Writan Dev's icons and the icon in each accent color.
