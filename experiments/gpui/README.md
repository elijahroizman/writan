# Writan Word in GPUI

**Keep this as an experiment.** The native build opens a Word document in a GPUI window and drives Writan’s Rust Word engine directly. The production Tauri app is unchanged. Use disposable copies of documents while evaluating it.

The original question was whether the entire desktop frontend should move to GPUI. This test covers the Word editor first. It deliberately excludes the other editors and workspace services. That difference in scope affects every result.

## Try it

From the repository root, with a recent stable Rust toolchain, Python and a graphical desktop suitable for GPUI, run the following commands.

```sh
python3 tests/stress/perf/generate.py
cd experiments/gpui
cargo test --locked
cargo run --locked --release -- ../../tests/stress/perf/generated/normal-document.docx
```

Open several DOCX files as additional arguments, or open the app without arguments to create a document. On macOS the window needs a Metal device. The Windows binary needs the Visual C++ runtime. Running on Linux also needs the GPUI X11 build and runtime dependencies.

### What is implemented

- The Writan tab strip, outline, page viewport, status bar, zoom, inspector, window controls, file dialogs and macOS menus. GPUI paints the pages and hosts native text input. The app uses Writan’s fonts, icons, Word layout engine and display lists.
- Selection, keyboard navigation, clipboard, undo and redo, direct formatting, paragraph styles and lists, links, tables, images, equations, page setup, header and footer editing, comments on selected body text, revision review and layout checks with fixes.
- DOCX open, guarded save, Save As, plain text and PDF export. Save As and export require a new destination. The in-place save checks the original digest before replacing an existing file. Neither this check nor a temporary file provides full recovery from concurrent writes.

### Where the port still differs

- The matching screenshots cover one light-theme document at a single size. Window chrome, scrollbars, caret, text rasterization, color control, page setup states, menu geometry and spacing still differ. The Home page, recents and dialogs are simplified. The update action opens information about this build.
- Share and linked Excel data require the rest of Writan. There is no live collaboration, workspace search, persistent settings, version history, background recovery or parity with the other file formats. The standalone app opens DOCX only.
- Find and Replace uses simpler dialogs and replaces all matches. The local comment flow has limited authorship and anchoring, with no shared discussions. Spelling, keyboard conventions, accessibility, high contrast, dark appearance and real IME behavior still need work. The checks run on revision changes while visible, without main’s delay.
- Advanced drawing transforms, floating objects, charts, image editing, mixed-direction text, layout and PDF fidelity need testing against real documents. The inspector and renderer still do synchronous work including media conversion. Large-document responsiveness is unproven.
- The app has no installer, update path, file association registration or fallback for machines where GPUI cannot create a window. No OS support policy changed.

## Desktop comparison

The baseline is [main at f45f01ff](https://github.com/elijahroizman/writan/commit/f45f01ff8bc7fb66cf48898808b37408feb3d17c) with an opt-in benchmark entry point. [Build the baseline](https://github.com/elijahroizman/writan/actions/runs/49721000845) and [build and exercise the GPUI editor at d6606f1d](https://github.com/elijahroizman/writan/actions/runs/49723190606). The two workflows only run on this experiment branch. They do not produce release packages.

The table shows medians for five fresh processes per app on each machine. Parentheses show the full range. Negative changes mean less time or lower peak memory. Host metadata and per-run measurements are in [results](results/). Comparisons are within a single host. The extra Mac run exercised x86_64 binaries on an arm64 runner and is separate from the Intel result.

### What the data supports

- Opening the normal document and writing the two outputs were faster on every machine that ran both apps. The strongest repeatable result is the lower measured process footprint. Windows dropped from roughly 411 to 68 MiB on the hosted runner and from 418 to 72 MiB in the guest. The Intel runner went from 195 to 56 MiB.
- Windows input is a blocker. The hosted insert took 46 ms against 25 ms on main. The guest took 49 ms against 29 ms. Windows scroll times improved on the hosted machine and were slightly worse in the guest. The Windows executable also grew by 8.2 MiB.
- On the hosted Intel Mac the medians all favored GPUI, including the edit. Main’s edit alone ranged from 63 to 825 ms. Earlier [trial one](https://github.com/elijahroizman/writan/actions/runs/49721881393) and [trial two](https://github.com/elijahroizman/writan/actions/runs/49722809977) logged a spelling-service timeout on main. The final run had no such log. Treat the size of the Mac speedup as uncertain.
- The final paired runs produced byte-identical saved DOCX files and byte-identical plain text within each host. Across operating systems the ZIP bytes differed, but all extracted XML parts matched. LibreOffice converted a saved copy from each app on Windows and Intel macOS to PDF. All four had the same text on each of six pages, including the edit and all 866 words. Both Writan builds count a seventh page at the terminal break. This shared difference merits a separate pagination check.

### Windows x64 · GitHub Actions

[Windows-2025Server-10.0.26100-SP0](results/paired-windows-latest.json) · Release executable size in MiB, main 30.9, GPUI 39.1.

| Operation | Main | GPUI | Change |
| --- | ---: | ---: | ---: |
| Open (ms) | 170.1 (160.7–379.8) | 32.87 (30.79–61.76) | -80.7% |
| Insert text (ms) | 25.2 (23.8–33.4) | 45.99 (26.73–77.27) | +82.5% |
| Scroll (ms) | 47.6 (46.4–47.8) | 31.71 (31.44–47.36) | -33.4% |
| Save DOCX copy (ms) | 10.6 (10.4–12) | 0.84 (0.73–1.01) | -92.1% |
| Export text (ms) | 5.2 (5.1–6.5) | 0.16 (0.15–0.26) | -96.8% |
| Peak RSS (MiB) | 411.21 (400.22–416.32) | 67.93 (67.87–68.84) | -83.5% |

### Intel Mac · GitHub Actions

[macOS-15.8.3-x86_64-i386-64bit-Mach-O](results/paired-macos-15-intel.json) · Release executable size in MiB, main 35.8, GPUI 32.3.

| Operation | Main | GPUI | Change |
| --- | ---: | ---: | ---: |
| Open (ms) | 920 (610–1665) | 220.76 (181.59–315.76) | -76.0% |
| Insert text (ms) | 164 (63–825) | 68.18 (65.47–69.5) | -58.4% |
| Scroll (ms) | 376 (103–622) | 66.2 (62.96–68.88) | -82.4% |
| Save DOCX copy (ms) | 106 (53–174) | 1.43 (1.28–2.79) | -98.7% |
| Export text (ms) | 30 (26–166) | 0.54 (0.47–0.96) | -98.2% |
| Peak RSS (MiB) | 194.64 (191.5–290.67) | 56.06 (55.9–56.48) | -71.2% |

### Windows 11 x64 · VM CLI

[Windows-11-10.0.26300-SP0](results/vm-win.json) · Release executable size in MiB, main 30.9, GPUI 39.1.

| Operation | Main | GPUI | Change |
| --- | ---: | ---: | ---: |
| Open (ms) | 252.3 (240.7–260.5) | 34.6 (31.44–46.02) | -86.3% |
| Insert text (ms) | 29.4 (21.2–34) | 48.65 (32.27–62.11) | +65.5% |
| Scroll (ms) | 46.7 (45.5–47.6) | 48.78 (32.67–63.93) | +4.5% |
| Save DOCX copy (ms) | 18 (14.7–43.6) | 1.18 (0.99–1.27) | -93.4% |
| Export text (ms) | 28.6 (10.6–31.6) | 0.75 (0.63–1.07) | -97.4% |
| Peak RSS (MiB) | 417.97 (402.68–424.86) | 71.78 (71.47–83.5) | -82.8% |

### Intel Mac · VM CLI

[macOS-26.7.1-x86_64-i386-64bit](results/vm-intel.json) · Release executable size in MiB, main 35.8, GPUI 32.3.

| Operation | Main | GPUI | Change |
| --- | ---: | ---: | ---: |
| Open (ms) | 167 (163–205) | Unavailable | — |
| Insert text (ms) | 37 (27–87) | Unavailable | — |
| Scroll (ms) | 91 (84–111) | Unavailable | — |
| Save DOCX copy (ms) | 14 (12–16) | Unavailable | — |
| Export text (ms) | 13 (10–14) | Unavailable | — |
| Peak RSS (MiB) | 234.21 (231.74–235.53) | Unavailable | — |

The VM had no Metal device. The x86_64 GPUI executable failed when it attempted to create a window. Main completed all five runs. The separate hosted Intel Mac could run both applications.

### Supplementary Mac run · x86_64 binaries on arm64 · GitHub Actions

[macOS-26.7.3-arm64-arm-64bit-Mach-O](results/paired-macos-latest.json) · Release executable size in MiB, main 35.8, GPUI 32.3.

| Operation | Main | GPUI | Change |
| --- | ---: | ---: | ---: |
| Open (ms) | 665 (654–939) | 111.2 (91.95–229.96) | -83.3% |
| Insert text (ms) | 41 (36–81) | 33.22 (29.74–119.83) | -19.0% |
| Scroll (ms) | 51 (49–52) | 48.94 (30.18–83.7) | -4.0% |
| Save DOCX copy (ms) | 11 (9–19) | 1.8 (1.34–7.78) | -83.6% |
| Export text (ms) | 8 (6–13) | 0.17 (0.15–0.48) | -97.8% |
| Peak RSS (MiB) | 266.1 (265.81–273.87) | 55.76 (55.2–57.52) | -79.0% |

## What the measurements mean

- The normal fixture is generated by `tests/stress/perf/generate.py`. It contains 864 words across seven pages including the terminal page break. Each process receives a fresh copy and a separate profile directory. Main and GPUI alternate which app goes first. OS caches may still be warm.
- Main uses its production Tauri release build with the test hooks enabled and a startup driver added in a disposable checkout. GPUI uses a release binary with an opt-in environment variable. Both open a real window, lay out pages and run app code. Main includes the full workspace and loads its WebAssembly editor. GPUI links the Rust engine directly.
- **Open** starts inside the initialized app, excluding process launch and onboarding. **Edit** inserts “Unsaved draft ” once. **Scroll** jumps halfway down the document. These three end at presentation callbacks, using the browser’s animation frames or GPUI’s next-frame events. These are approximations that include frame scheduling. They do not measure continuous typing, input-to-photon latency or scroll frame rate.
- **Save copy** writes a new DOCX. **Export text** writes plain text. Neither times a dialog, PDF rendering, a network destination or an in-place save. The app paths differ in serialization, IPC and filesystem handling. The harness checks pagination, 866 exported words and retention of the edit in both outputs. It hashes the files from all ten trials on each paired host. Fixture ZIP bytes can differ between host OSes.
- **Peak RSS** is the highest observed sum of resident process sizes, sampled from launch through roughly 300 ms after the operations. Windows includes the process tree. macOS includes descendants and newly started WebKit processes, since WebKit uses XPC. Sampling waits 20 ms plus process enumeration between reads. It may miss short peaks, double-count shared memory, include unrelated WebKit activity or omit GPU allocations. Treat it as a footprint indicator. Executable sizes below exclude runtime dependencies.
- Main and GPUI use different feature sets. A static text document favors the simpler prototype. The difference cannot be attributed to the rendering toolkit alone. The sample size and host variation make small changes particularly uncertain.

### Repeat the comparison

1. Follow `.github/workflows/gpui-experiment.yml` to build a disposable copy of the pinned main revision with `node ../probe/experiments/gpui/bench/instrument.mjs`, `VITE_TEST_HOOKS=1` and `npm run build`. Use the release Tauri binary with the custom protocol. Do not run the instrumentation script on a working checkout.
2. Build the native binary with `cargo build --locked --release --target x86_64-apple-darwin` or `cargo build --locked --release --target x86_64-pc-windows-msvc` from the experiment. The comparison workflow downloads pinned main artifacts. If those expire, regenerate them and update its run ID.
3. Run `python bench/desktop.py results-new /path/to/normal-document.docx /path/to/writan /path/to/writan-gpui --runs 5` on an idle, interactive desktop. Use a new output directory. Install psutil on Windows and use the logged-in desktop session. Keep other WebKit apps closed on macOS. Inspect the JSON files, launch logs, saved documents and text exports.

### Validation and decision

- Local checks include `npm run test:repo` (78 passed), `cargo test --locked --manifest-path crates/Cargo.toml -p office-word` (222 passed, with the remaining LibreOffice test passing separately via `cargo test --locked --manifest-path crates/Cargo.toml -p office-word --test other_apps -- --ignored`) and, inside the experiment, `cargo clippy --locked --all-targets` and `cargo test --locked` (10 passed). The Word engine suite is shared by both apps.
- The native tests cover formatting, search, history, tables, page setup, comments, review actions, equations, font repairs, UTF-16 composition after an emoji, safe writes and live export. On the Windows 11 VM I entered bold text, verified its run properties in the saved DOCX and used undo until the original body text matched. A local window test selected a word, clicked Bold, saved and inspected the DOCX formatting. Separate window checks displayed the table, equation, image-heavy and mixed TIFF/EMF/WMF fixtures.
- Continue only with a focused Word feasibility pass. First compare sustained typing, selection, scrolling and recovery on real Windows and Intel Mac desktops, with equivalent services enabled. Require matching screenshots and behavior across themes, scale factors and complex files, verify round trips and accessibility, and decide how to handle unsupported graphics configurations before considering a broader rewrite.
