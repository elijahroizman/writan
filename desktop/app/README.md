# Writan desktop in GPUI

The desktop executable uses GPUI, with platform integration in `desktop/services`.
The browser and guest client are separate. Keep the PR in draft while the
remaining editor, integration and performance gaps are measured and addressed.
Use disposable copies of documents during validation.

## Run the desktop app

From the repository root with a current stable Rust toolchain, Node, Python and a desktop supported by GPUI, run these commands.

```sh
python3 tests/stress/perf/generate.py
cd desktop/app
cargo test --locked
node ../../scripts/build-desktop.mjs
./target/release/writan ../../tests/stress/perf/generated/normal-document.docx
python3 bench/workspace.py target/release/writan ../../tests/stress/perf/generated
```

Pass multiple paths to open several tabs. On Windows use the executable with the .exe suffix and install the Visual C++ runtime. macOS needs Metal. Linux requires X11 and working graphics drivers. The hosted Linux jobs use an Xvfb display with Openbox and software graphics. The app keeps a separate profile. It can write files, record versions and leave recovery copies on disk.

## What works and where parity ends

| Area | Working paths | Gaps to verify or close |
| --- | --- | --- |
| Workspace | Tabs, folders, recents, file dialogs, macOS menus, panel preferences, restore to copy, recovery, guarded saves, CLI, update check and file associations | Home and dialogs differ. Verify upgrades and OS integration on installed builds. The command palette searches tabs, recent files, up to 5,000 folder documents and common actions. Keyboard shortcuts support conflict checks, remapping and reset. Verify macOS menu updates, editor-specific shortcuts and plugin management. |
| Sharing | Host or join a live session for Word, a sheet or a deck. Pair computers with approval, select shared folders, browse and save using a content hash. | Test pairing on separate networks, conflicts, reconnects, background service lifecycle and compatibility with browser guests. |
| Word | Existing Rust layout and editing engine, selection, keyboard, clipboard, styles, lists, tables, images, equations, page setup, headers and footers, comments, revision review, layout checks, spelling, live Find and Replace, PDF and text export | Authorship, comments, advanced object layout, complex scripts, IME and accessibility need broader coverage. |
| Sheets | Grid, formula input, cell editing, formatting, navigation, worksheet operations, conditional formatting, validation, autofill, chart editing and resizing, undo, save and delimited export | Inspector layout, validation, conditional formatting, charts, selection gestures and keyboard behavior need comparison. |
| Slides | Thumbnails, text and object edits, notes, transition settings, presentation mode, hidden-slide navigation, spelling and PDF export | Video opens an external link. Playback effects, chart tools, layout checks and presenter features are incomplete. |
| Excel links | Insert ranges and chart images from saved workbooks into Word or slides. Refresh, unlink or enable refresh on tab activation during this session. | The workbook path is embedded. Refresh requires the source to be open. Imported links need fresh approval for auto-refresh. Compare chart styling, especially for custom themes. |
| PDF and images | Continuous page previews, bookmarks, page text selection and copy, ink, highlighter, text, images, dates, initials, check, cross, handwritten marks, rotation, reordering, insertion, duplication, extraction, removal, text export, PDF to Word conversion, PDF bundling, flattened copies, AcroForm field editing and supported bitmap transformations | Form editing covers single-line Western text, checkboxes, radio buttons and single-choice fields with supported appearances. Protected, signed and XFA forms are excluded. Text marks use single-line Latin text. Inserting a form requires a flattened copy. Connected annotations, cross-page selection, OCR and full signing tools lack parity. Flattening requires appearance streams. PDF to Word approximates layout. Handwriting is a drawing. Extraction is unsuitable for redaction. Some image formats are read-only. |
| Markdown and source | Read, split and source modes for Markdown, heading navigation within the selected mode, editable task lists, basic fenced-code coloring, text and TeX source editing, engine selection, compile log, split PDF preview, SyncTeX jumps, line ending and BOM handling | Preview table widths, syntax highlighting, math, embedded HTML and TeX controls differ. Typesetting requires a local TeX installation. Test multi-file projects and each engine. |

Workspace history and platform spelling now live in shared Rust crates. Word, sheets and slides retain their own native editing and save models. Markdown and source tabs use the GPUI component editor. PDF and bitmap edits use an operation history on the original bytes. The Office undo stack is separate from saved file versions. Clean tabs remove their recovery copies on exit. A process crash can lose edits made since the last two-second checkpoint. Concurrent file changes after the final digest check remain possible.

The [draft and five screenshot pairs](https://github.com/elijahroizman/writan/pull/365) show the same normal files at 1320 × 860 and 2× scaling. Main uses the production build in the Chromium UI harness. GPUI uses the desktop window on X11. These light-theme captures show differences in control placement, inspector coverage, typography, tables, thumbnails, spacing and the caret. They do not establish visual parity on the other systems. A separate Windows 11 VM comparison at 1280 × 800 after the scripted edit and Ctrl+Home showed 87% zoom on main and 89% in GPUI. The first line appeared about 40 pixels higher in GPUI. The saved tab label and save status also differed.

## Paired release measurements

[Main control builds](https://github.com/elijahroizman/writan/actions/runs/49728746811) use `f45f01ff`. [Native build and paired desktop jobs](https://github.com/elijahroizman/writan/actions/runs/49832580093) use `64589489`. The [raw measurements](results/native-desktop.json) include host architecture, all five runs per app, file hashes, frame samples and executable sizes. Each row below compares medians on one machine, main → GPUI, in ms unless specified. Negative changes favor GPUI. The two desktop builds still do different amounts of work.

| Runner | Launch through export | Open | Edit | Scroll |
| --- | ---: | ---: | ---: | ---: |
| Windows x64 | 707.3 → 199.4 (-72%) | 173.7 → 31.8 (-82%) | 28.2 → 15.8 (-44%) | 47.2 → 16.0 (-66%) |
| Windows Arm64 | 892.5 → 195.5 (-78%) | 228.8 → 31.3 (-86%) | 30.1 → 16.8 (-44%) | 47.0 → 17.3 (-63%) |
| Linux x64 | 1217.6 → 405.9 (-67%) | 308.0 → 128.0 (-58%) | 63.0 → 32.0 (-49%) | 80.0 → 32.0 (-60%) |
| Linux Arm64 | 1470.4 → 673.6 (-54%) | 416.0 → 304.0 (-27%) | 82.0 → 48.0 (-41%) | 129.0 → 48.0 (-63%) |
| macOS Intel | 1976.3 → 755.8 (-62%) | 591.0 → 143.2 (-76%) | 68.0 → 33.2 (-51%) | 98.0 → 33.2 (-66%) |
| macOS Apple Silicon | 3998.2 → 917.8 (-77%) | 1270.0 → 123.3 (-90%) | 76.0 → 25.8 (-66%) | 69.0 → 18.2 (-74%) |

| Runner | Save DOCX | Export TXT | Peak RSS (MiB) | Executable (MiB) |
| --- | ---: | ---: | ---: | ---: |
| Windows x64 | 11.1 → 0.91 (-92%) | 5.40 → 0.15 (-97%) | 407.2 → 65.3 (-84%) | 30.9 → 29.1 (-6%) |
| Windows Arm64 | 19.5 → 0.93 (-95%) | 7.20 → 0.25 (-97%) | 414.2 → 64.7 (-84%) | 30.0 → 26.1 (-13%) |
| Linux x64 | 20.0 → 0.65 (-97%) | 4.00 → 0.03 (-99%) | 512.5 → 205.0 (-60%) | 38.3 → 41.3 (+8%) |
| Linux Arm64 | 26.0 → 1.06 (-96%) | 7.00 → 0.05 (-99%) | 510.2 → 207.2 (-59%) | 36.2 → 34.0 (-6%) |
| macOS Intel | 87.0 → 1.68 (-98%) | 20.0 → 0.66 (-97%) | 195.2 → 55.2 (-72%) | 35.8 → 28.6 (-20%) |
| macOS Apple Silicon | 17.0 → 2.84 (-83%) | 11.0 → 0.63 (-94%) | 286.7 → 100.4 (-65%) | 34.7 → 22.9 (-34%) |

Launch through export is wall time from process start until the external driver observes the completed result, including polling delay. Open starts later, inside the running app. The scripted edit bypasses real key input. Scroll jumps to the midpoint once. Frame callbacks measure scheduling as well as work and do not guarantee physical presentation. The firstCallback entries split the two waits without changing the timing endpoint. File operations save a copy and export plain text. The fixture, number of edited words, pagination and both saved outputs are checked on every host. All comparisons are within-host. See the methodology below for memory sampling and sources of uncertainty.

The earlier Linux Arm64 opening and Apple Silicon scrolling regressions did not recur on this build. Linux x64 still has a larger executable. On Windows the frame-based edit timing is a different metric from the independent keyboard test below. The comparison covers one seven-page Word workflow. Adding the remaining features could change these numbers.

### Independent Windows keyboard test

The [first VM series](results/native-keyboard-queued.json) used main, the earlier Word build `2d29d9df` and the workspace `6d0451b4`. Letter medians were 19.72, 18.93 and 21.59 ms. The workspace queued all Windows redraw requests to avoid losing an invalidation inside a paint callback. The [follow-up](results/native-keyboard.json) compares main, that workspace and `8440c095`, which immediately requests a paint when there is no pending update region. For pending paints it still coalesces requests on the foreground queue. The code uses the public window handle without forking GPUI.

| Key to visible frame | Main | Queued | Latest | Latest vs main |
| --- | ---: | ---: | ---: | ---: |
| Insert median | 19.01 ms | 18.21 ms | 18.69 ms | -1.7% |
| Insert p95 | 39.11 ms | 36.83 ms | 36.14 ms | -7.6% |
| Backspace median | 19.32 ms | 18.12 ms | 18.60 ms | -3.7% |
| Backspace p95 | 41.37 ms | 37.47 ms | 35.75 ms | -13.6% |

The latest letter and Backspace medians differ from main by less than one millisecond. That is not enough to claim a perceptible typing win. The queued version was slightly faster at the median in the follow-up. The latest build reduced both p95 times. Median observed updates during 30-character bursts were 29.5 on main, 25.5 on the queued build and 27.5 on the latest build. All saved prefixes matched. The Python capture library reported a COM release error at shutdown after all 18 results were recorded and saved. Treat the differences as preliminary.

The same Windows 11 x64 VM used the Microsoft Basic Render Driver. Each release ran in six fresh processes with launch order rotated through all permutations. Each process discarded two warm-ups and recorded 12 insertions and 12 deletions. The driver used randomized delays and desktop duplication timestamps for changes to the same text strip. P95 uses the nearest rank. Each run also sent 30 characters at 30 per second, saved and checked the prefix. Captured updates may coalesce. Small differences on this VM need confirmation on real hardware.

### Linux and larger documents

[Additional Linux x64 trials](results/native-linux.json) used the Actions releases at `6d0451b4` and `f45f01ff` locally under Xvfb and Openbox, five launches per build. The driver allowed the additional fixtures' own word and page counts. The saved DOCX and exported text matched byte for byte within each fixture. This table uses the earlier build throughout.

| Fixture | Pages | Launch through export | Open | Edit | Scroll | Save | Export | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Normal | 7 | 1008.89 → 466.87 | 196.00 → 208.00 | 46.00 → 32.02 | 65.00 → 32.02 | 14.00 → 0.46 | 3.00 → 0.01 | 529.85 → 214.56 |
| Large | 300 | 1113.92 → 496.51 | 281.00 → 240.01 | 48.00 → 32.00 | 64.00 → 32.03 | 22.00 → 8.65 | 4.00 → 0.34 | 602.54 → 235.16 |
| Image-heavy | 24 | 1130.92 → 473.50 | 270.00 → 208.01 | 48.00 → 47.99 | 64.00 → 32.02 | 25.00 → 4.14 | 3.00 → 0.04 | 577.75 → 227.52 |
| Normal with shared Mesa directory | 7 | 1015.33 → 254.99 | 194.00 → 32.01 | 41.00 → 32.05 | 65.00 → 31.98 | 13.00 → 0.59 | 4.00 → 0.02 | 534.08 → 194.15 |

The normal file opened in 208 ms in GPUI with a fresh home each time. Setting only `MESA_SHADER_CACHE_DIR` to the same initially empty folder during a second series gave native open times of 208, 32, 32, 32 and 48 ms across five fresh processes. This points to driver shader compilation on the local software renderer. It does not establish the same result on Arm. The hosted comparison retains fresh homes. Without a window manager GPUI reported an inactive window and much longer frame waits, so the focused and inactive measurements are kept separate.

## Reproduction and review

- The workflows build the pinned main control and native executable separately. GitHub expires build artifacts. If needed, rebuild the same pinned control and update the source run ID in the native workflow. Run `python bench/desktop.py NEW_OUTPUT NORMAL_DOCX MAIN GPUI` on each isolated desktop with psutil on Linux and Windows. The driver alternates which app starts first.
- Run `python bench/keyboard.py NEW_OUTPUT NORMAL_DOCX MAIN PREVIOUS GPUI` in an interactive 1280 × 800 Windows session at 100% scaling with Python 3.13, dxcam 0.3.0 and a US layout. The driver sends real input to foreground windows. Keep it isolated.
- The workspace smoke test edits, checkpoints, closes, recovers, saves and reopens spreadsheet, presentation, Markdown, PDF and PNG fixtures. It exercises linked tables, embedded Excel charts, automatic refresh after a workbook edit and undo. It does not measure editor speed. LibreOffice separately opened and exported the edited spreadsheet, 13-slide presentation, linked DOCX and linked PPTX from the Linux release.
- Manual Linux checks included a hard kill while typing, recovery with the original intact, clicking a spelling suggestion and verifying saved text, and drawing and reopening PDF ink. The repository checks and native test counts are in the draft.
- The VM CLI worked for file staging, interactive launches and captures. On Windows, `vm exec` could run shell commands but DXGI could not enumerate the display there. `vm open` on a script used the visible desktop. A copied file appeared under a directory named for the destination, and retrieving a guest file retained the guest subdirectories. The Intel Mac VM lacked Metal. The hosted Intel runner was a separate machine.
- On Linux, use the keyboard shortcut editor to attempt a duplicate binding. Verify the warning, record a new chord, restart and reset it. Open a folder, then search by name for a document two levels down.
- In a disposable two-page LaTeX project with pdfLaTeX and SyncTeX installed, compile, jump from a source line to the second page, click the rendered line to return and edit it. Check that a jump now requests a rebuild. Close the tab and verify that the temporary PDF disappears.
- For PDF tests, follow a nested bookmark and insert another document. Undo, redo, save, reopen and inspect page order. Try a date, initials, text and transparent image after rotation. Save a flattened copy and check it in a second viewer.
- Before any cutover, compare the unported workflows against main with real user files, check keyboard and accessibility behavior on supported hardware, repeat the latency and memory trials with matching services, and test installation and upgrades. The timed corpus covers Word. It cannot establish whole-app speed or reliability.

## Historical results from the earlier Word-only builds

The remainder records the earlier experiment. Its feature list, build hashes, timings and decisions apply only to those builds.

## Earlier Windows typing latency

GPUI 0.3 on Windows normally requests a paint at vertical sync. If a key arrives just after that request, the changed text can wait for the next one. The [new build](https://github.com/elijahroizman/writan/actions/runs/49725788188) asks Windows to queue a paint when the editor handles keyboard or IME input. Windows can combine pending requests. GPUI still draws and presents, with no new timer or render loop. The shipping app is unchanged.

### Key event to desktop frame

| Time (ms) | Main | GPUI before | GPUI after | Change in GPUI |
| --- | ---: | ---: | ---: | ---: |
| Letter median | 19.76 | 30.06 | 18.61 | -38.1% |
| Letter p95 | 43.87 | 52.95 | 34.69 | -34.5% |
| Backspace median | 18.36 | 32.97 | 19.38 | -41.2% |
| Backspace p95 | 43.94 | 47.85 | 34.59 | -27.7% |

[All keyboard samples](results/keyboard-windows.json) come from the same Windows 11 VM with the Microsoft Basic Render Driver. The releases were main at `f45f01ff`, GPUI at `d6606f1d` and GPUI at `2d29d9df`. Each of six rounds used a different launch order. Each fresh process opened a private copy of the normal DOCX and completed the original workload. The driver focused the editor and returned to the start of the document.

- Each run discarded two warm-up pairs, then timed 12 letter and Backspace pairs with randomized pauses. Each figure uses 72 samples. The p95 uses the nearest rank. Timing starts just before Windows key injection and ends at the DXGI desktop timestamp for the changed text. The driver checks the same two pixel patterns away from the caret. Capture can miss a frame. Physical keyboard, display and remote viewer delays are outside this test.
- Each run also sent 30 letters over about a second and used Ctrl+S. The saved XML contained all 30 in order in all 18 trials. This short burst does not establish behavior under prolonged overload. [GPUI issue 126](https://github.com/zed-industries/gpui/issues/126) describes a related case where a continually busy Windows queue can starve paints. An invalidation alone cannot guarantee fairness in that situation.
- Treat small differences from main cautiously. This test uses software graphics, one US keyboard layout, one editing location and a simple file. Test with real GPUs, active input methods, complex files and comparable background services before deciding on a broader port.

### Original workload repeated

Each cell gives the main and GPUI medians for five fresh processes. Times are in milliseconds. The two VM batches ran in sequence, each with its own main control. Hosted results are for the new build. [Raw trials and hashes](results/latency-desktop.json) include the extra Mac run. The DOCX and plain text matched within each batch.

| Main / GPUI | Open | Scripted edit | Scroll | Save | Export | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows VM, before | 227.8 / 47.84 | 22.3 / 46.28 | 47.2 / 33.4 | 14.7 / 1.05 | 10 / 0.76 | 399.03 / 71.48 |
| Windows VM, after | 221.4 / 46.94 | 27.6 / 34.46 | 46.9 / 45.34 | 13.7 / 0.95 | 10.1 / 0.73 | 392.71 / 71.61 |
| Windows hosted | 232.4 / 28.81 | 31.9 / 33.48 | 47 / 30.55 | 13.5 / 0.95 | 7.1 / 0.22 | 412.55 / 67.92 |
| Intel Mac hosted | 987 / 272.9 | 135 / 63.78 | 131 / 66.74 | 62 / 1.92 | 41 / 0.76 | 193.45 / 56.21 |
| Mac x86 on arm64 | 1417 / 237.44 | 67 / 34.54 | 86 / 124.65 | 25 / 20.29 | 12 / 2.03 | 231.3 / 54.61 |

The hosted Windows scripted edit still took slightly longer in GPUI. The Intel Mac showed faster medians in GPUI, although main logged a spelling-service timeout in one of its five trials. The separate run of x86 binaries on an arm64 Mac had a slower median scroll in GPUI. These frame timings vary across runs.

The original scripted edit inserts a string directly and waits for two frame callbacks. It skips the keyboard path changed here. On the updated Windows VM build, the insertion took 0.063 ms and the explicit layout call took 0.161 ms at the median. The remaining interval includes rendering and waiting for frame callbacks. GPUI executes its callbacks before drawing, so the second callback can count time after the text is already visible. Use the keyboard test for typing latency.

To reproduce, use a disposable interactive Windows desktop at 1280×800 and 100% scaling with the US layout. Dismiss notifications and keep it idle. Use the three instrumented release binaries and Python 3.13. The test sends keyboard input, clicks the app, saves private copies and terminates its own processes.

```sh
python -m pip install dxcam==0.3.0
python bench/keyboard.py keys normal-document.docx main.exe old.exe new.exe
```

## Original desktop comparison

The baseline is [main at f45f01ff](https://github.com/elijahroizman/writan/commit/f45f01ff8bc7fb66cf48898808b37408feb3d17c) with an opt-in benchmark entry point. [Build the baseline](https://github.com/elijahroizman/writan/actions/runs/49721000845) and [build and exercise the GPUI editor at d6606f1d](https://github.com/elijahroizman/writan/actions/runs/49723190606). The two workflows only run on this experiment branch. They do not produce release packages.

The table shows medians for five fresh processes per app on each machine. Parentheses show the full range. Negative changes mean less time or lower peak memory. Host metadata and per-run measurements are in [results](results/). Comparisons are within a single host. The extra Mac run exercised x86_64 binaries on an arm64 runner and is separate from the Intel result.

### What the data supports

- Opening the normal document and writing the two outputs were faster on every machine that ran both apps. The strongest repeatable result is the lower measured process footprint. Windows dropped from roughly 411 to 68 MiB on the hosted runner and from 418 to 72 MiB in the guest. The Intel runner went from 195 to 56 MiB.
- The original Windows scripted edit was slower. See the keyboard measurements above for the subsequent fix. The hosted insert took 46 ms against 25 ms on main. The guest took 49 ms against 29 ms. Windows scroll times improved on the hosted machine and were slightly worse in the guest. The Windows executable also grew by 8.2 MiB.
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
- Main uses its production desktop release build with the test hooks enabled and a startup driver added in a disposable checkout. GPUI uses a release binary with an opt-in environment variable. Both open a real window, lay out pages and run app code. Main includes the full workspace and loads its WebAssembly editor. GPUI links the Rust engine directly.
- **Open** starts inside the initialized app, excluding process launch and onboarding. **Edit** inserts “Unsaved draft ” once. **Scroll** jumps halfway down the document. These three end at frame callbacks, using the browser’s animation frames or GPUI’s next-frame events. These are approximations that include frame scheduling. They do not measure continuous typing, input-to-photon latency or scroll frame rate.
- **Save copy** writes a new DOCX. **Export text** writes plain text. Neither times a dialog, PDF rendering, a network destination or an in-place save. The app paths differ in serialization, IPC and filesystem handling. The harness checks pagination, 866 exported words and retention of the edit in both outputs. It hashes the files from all ten trials on each paired host. Fixture ZIP bytes can differ between host OSes.
- **Peak RSS** is the highest observed sum of resident process sizes, sampled from launch through roughly 300 ms after the operations. Windows includes the process tree. macOS includes descendants and newly started WebKit processes, since WebKit uses XPC. Sampling waits 20 ms plus process enumeration between reads. It may miss short peaks, double-count shared memory, include unrelated WebKit activity or omit GPU allocations. Treat it as a footprint indicator. Executable sizes below exclude runtime dependencies.
- Main and GPUI use different feature sets. A static text document favors the simpler prototype. The difference cannot be attributed to the rendering toolkit alone. The sample size and host variation make small changes particularly uncertain.

### Repeat the comparison

1. Use the historical baseline recipe (`git show 1fe79dae:.github/workflows/gpui-experiment.yml`) to build a disposable copy of the pinned main revision with `node ../probe/desktop/app/bench/instrument.mjs`, `VITE_TEST_HOOKS=1` and `npm run build`. Use the release baseline binary with the custom protocol. Do not run the instrumentation script on a working checkout.
2. Build the native binary with `cargo build --locked --release --target x86_64-apple-darwin` or `cargo build --locked --release --target x86_64-pc-windows-msvc` from the experiment. The comparison workflow downloads pinned main artifacts. If those expire, regenerate them and update its run ID.
3. Run `python bench/desktop.py results-new /path/to/normal-document.docx /path/to/writan /path/to/writan --runs 5` on an idle, interactive desktop. Use a new output directory. Install psutil on Windows and use the logged-in desktop session. Keep other WebKit apps closed on macOS. Inspect the JSON files, launch logs, saved documents and text exports.

### Validation and decision

- Local checks include `npm run test:repo` (78 passed), `cargo test --locked --manifest-path crates/Cargo.toml -p office-word` (222 passed, with the remaining LibreOffice test passing separately via `cargo test --locked --manifest-path crates/Cargo.toml -p office-word --test other_apps -- --ignored`) and, inside the experiment, `cargo clippy --locked --all-targets` and `cargo test --locked` (10 passed). The Word engine suite is shared by both apps.
- The native tests cover formatting, search, history, tables, page setup, comments, review actions, equations, font repairs, UTF-16 composition after an emoji, safe writes and live export. On the Windows 11 VM I entered bold text, verified its run properties in the saved DOCX and used undo until the original body text matched. A local window test selected a word, clicked Bold, saved and inspected the DOCX formatting. Separate window checks displayed the table, equation, image-heavy and mixed TIFF/EMF/WMF fixtures.
- Continue only with a focused Word feasibility pass. First compare sustained typing, selection, scrolling and recovery on real Windows and Intel Mac desktops, with equivalent services enabled. Require matching screenshots and behavior across themes, scale factors and complex files, verify round trips and accessibility, and decide how to handle unsupported graphics configurations before considering a broader rewrite.
