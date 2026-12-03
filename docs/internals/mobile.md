# The iPhone, iPad and Android app

Writan runs on iPhone, iPad and Android from the same code as the desktop app. Tauri builds it for iOS and Android: the same Rust (`src-tauri/`), the same engine in WebAssembly and the same React frontend, in the system's web view. This page says what's different on a phone or tablet and how to build it.

## What's shared and what isn't

The editors, the engine, sharing, version history, autosave and the dialogs are the desktop's. A phone or tablet doesn't get the desktop's window chrome:

- `lib/platform.ts` has `isIOS`, `isAndroid` and `isMobile`. An iPad's web view says it's a Mac, so touch tells them apart.
- `main.tsx` sets `data-mobile` on the root element (`phone` or `tablet`), and every mobile style is scoped to it.
- `App.tsx` puts `mobile/MobileShell.tsx` around the editors in place of the title bar, tabs and Home. The shell is the breadcrumb that opens the side tabs, the side tabs, the floating pill and the start screen.
- `mobile/mobile.css` lays out the editors' sidebar and inspector as sheets, hides the desktop's floating bar and panel buttons, and turns dialogs into sheets.
- First launch shows `mobile/MobileWelcome.tsx`, which asks only for a name and usage data, in place of the desktop's onboarding.
- Editors expose `undo` and `redo` in their `actions`, which the pill calls. An editor with a phone view of its own (Word's Screen view, a PDF's Reading view) answers `viewMode('cycle')` and marks the view it shows on its stage (`data-docx-view`, `data-pdf-choice`), which the pill's More menu reads.
- Documents run under the pill to the bottom of the screen. What scrolls ends with `var(--m-bottom-exclusion)` of padding so its end can clear the pill; the shell shrinks it while the pill is gone (Find, the keyboard, a picture with its bars hidden).

The desktop-only Rust is behind `#[cfg(desktop)]` in `src-tauri/src/lib.rs`: menus, the command line, default apps, updates, window state, TeX, agents and the system spell checker. The capabilities are split the same way (`capabilities/default.json` for computers, `capabilities/mobile.json` for phones and tablets).

## Building

### Android

Needs JDK 17, the Android SDK and NDK, and Rust's Android targets. With `JAVA_HOME`, `ANDROID_HOME` and `NDK_HOME` set:

```sh
npx tauri android build --debug --target x86_64 --apk   # for the emulator
```

OpenSSL is built from source for Android (native TLS has no system OpenSSL there). The NDK ships `llvm-ar` and `llvm-ranlib` rather than target-prefixed tools, so point OpenSSL's build at them, for example `RANLIB_x86_64_linux_android=$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ranlib` and the same for `AR_…`. The Android project Tauri generated is in `src-tauri/gen/android`.

### iOS

Needs a Mac with Xcode. The `Mobile` workflow (`.github/workflows/mobile.yml`) builds the simulator app on every pull request that touches the app and uploads it as the `writan-ios-simulator` artifact. Until `src-tauri/gen/apple` is checked in, the workflow generates the Xcode project and links SystemConfiguration and libresolv, which sharing (iroh) needs.

The simulator app also runs on Linux in [agent-sim](https://github.com/Developing-Gamer/agent-sim): `agent-sim install Writan.app`, then `agent-sim launch com.eliroizman.writan`. The iPhone and iPad app is `com.eliroizman.writan` (src-tauri/tauri.ios.conf.json); the desktop keeps `com.eliroizman.workspace`, which existing installs depend on.

## Not done yet

- Open picks files through the web view, so a file opened this way saves as a copy. On iOS, saving it, or a new document, writes to the app's own Documents folder, named after the document (`pickSavePath` in lib/platform.ts): iOS has no save dialog that returns a path the app may write. A native picker (security-scoped on iOS, the Storage Access Framework on Android) will save back in place and open folders.
- The camera shows a viewfinder. Reading the handoff dots, and the native camera, come later.
- Word opens in Screen View on a phone: the engine lays the document out to the screen's width at a readable size (crates/office-word/src/view/screen.rs, src/engine/word/phone.ts). It's a view; the saved file keeps its pages. The pill's More menu (…) switches between Screen View and Page View, as it switches a PDF between Reading View and Page View. A PDF in Reading View says so on a line over its text, with Page View beside it.
- Native iOS code lives in src-tauri/ios: Native/WritanNative.m removes the bar above the keyboard and colours the views behind it, and Controls/ is a widget extension with Scan for Control Centre and the Action button (iOS 18), which opens writan://scan. scripts/ios-project.py adds both to the generated Xcode project.
- The share sheet extension and the iPhone Duo's vertical bars aren't built yet.
