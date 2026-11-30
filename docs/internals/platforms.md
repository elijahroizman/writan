# Platforms

Writan is one React app on one Rust document engine. The engine (`crates/`) is WebAssembly and runs in any web view, so every shell gets the same editors. What changes between shells is how the app reaches the computer: files, dialogs, menus, updates, sharing. All of that goes through two modules:

- `src/platform/index.ts` says where the app runs (`kind`, `os`, `touch`) and what it can do there (`can`). It also holds `native`, the only way to the shell's Rust side: `native.invoke`, `native.listen`, `native.channel`.
- `src/lib/platform.ts` has the services built on it: reading and saving files, version history, file and save dialogs, folders, opening links, the window.

Code anywhere else asks `can.*`, such as `can.reveal` before offering **Show in Finder**, and never which shell it is in. Nothing outside these two modules and `src/lib/updater.ts` imports `@tauri-apps/*`.

## The shells

| `kind` | What it is | Built with |
|---|---|---|
| `desktop` | The Tauri app on macOS, Windows and Linux | `npm run app:build` |
| `web` | The page guests of a shared document open from a link | `npm run build:web` |
| `browser` | The development build in a plain browser, which the browser tests drive | `npm run dev` |
| `mobile` | The Tauri app on iPadOS, iOS and Android | not shipped yet (below) |

`capabilities(kind, os)` in `src/platform/index.ts` is the table of what each one can do: files that save in place, folders, a menu bar, updates, TeX, AI agents, how sharing works and so on. Each capability says what it means in a comment.

## Adding a shell

1. Add its row in `capabilities`. Start with everything off and turn on what works.
2. Fill in the services in `src/lib/platform.ts` that it does differently, behind `native.available` or a capability. A shell without Rust (a full web app) falls back to the browser's own APIs, as `browser` does: file pickers and downloads now, and the File System Access API and IndexedDB are the places to grow saving in place and recent files.
3. Anything the UI can't do there disappears on its own, because the UI checks `can.*`.

### iPad and phone

The Tauri crate already builds for mobile targets in principle:

- `run()` is the mobile entry point (`#[cfg_attr(mobile, tauri::mobile_entry_point)]`).
- Desktop-only code is behind `#[cfg(desktop)]`: the menu bar, updates, TeX, default apps, AI agents, the app icon, the combined file-or-folder panel, the single-instance and window-state plugins, and their commands. Their dependencies are target-specific in `src-tauri/Cargo.toml`, and their permissions are in `capabilities/desktop.json`, which applies only to desktop platforms.
- On the TypeScript side, `kind` is `mobile` inside Tauri on iOS or Android, with files and sharing on and the desktop-only capabilities off. Open picks files (`can.openPanel` is off, since the combined file-or-folder panel is a desktop command), and there are no folders (`can.folders`): Tauri's mobile dialog can't pick one.

What's left, none of which has been tried yet:

- Run `npx tauri ios init` and `npx tauri android init`. They generate the Xcode and Gradle projects under `src-tauri/gen/`.
- TLS: `ureq` and `tungstenite` use `native-tls`, which on Android needs OpenSSL built for the NDK. Switch those two to `rustls`, or vendor OpenSSL.
- Files: on iOS, documents come from the document picker and live in the app's container. `files::read_file` and `write_file` work on paths there. Open-in from the Files app arrives through `RunEvent::Opened`, which is already wired for iOS.
- Spelling: `src-tauri/src/spelling.rs` checks spelling on macOS, Windows and Linux only, so `can.systemSpelling` is off on mobile. iOS has `UITextChecker` and Android has its spell checker service to wire up.
- Touch: the editors take pointer events. The title bar, tabs and side panels assume a window at least about 900 pixels wide; a phone needs a one-pane layout, which `touch` and a media query can switch to.

### A full web app

The `web` shell only joins shared documents. To make it a full editor, give it `files: true` in `capabilities` and teach the file services in `src/lib/platform.ts` to save through the File System Access API (Chromium), with the download fallback they already have, and keep recents and autosave in IndexedDB. Everything else is already in the build: the editors, the engine and the PDF tools.
