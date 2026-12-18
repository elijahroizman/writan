# Writan desktop in GPUI

This crate is the desktop executable. It draws its window with GPUI and calls
the document engines in `crates/` directly, with no WebView. The React frontend
in `src/` still builds the web client that guests of a shared document open in
a browser. It no longer ships on the desktop.

## Build and run

You need stable Rust, Node and Python. On Linux, install the X11, font and
Vulkan packages that CI installs:

```sh
sudo apt-get install libssl-dev libxdo-dev libxkbcommon-x11-dev libfontconfig1-dev libxcb1-dev libvulkan1
```

From the repository root:

```sh
cd desktop/app
cargo run -- ../../README.md
node ../../scripts/build-desktop.mjs
./target/release/writan path/to/file.docx
```

`cargo run` makes a debug build. `scripts/build-desktop.mjs` makes the
shipping build: the `release` profile with fat LTO, one codegen unit,
`opt-level = "z"` and `panic = "abort"`, plus extra linker flags on Linux x64.
Pass several paths to open several tabs. On Windows the executable is
`writan.exe` and needs the Visual C++ runtime. macOS needs Metal. Linux needs
X11 and a Vulkan driver. Software Vulkan from Mesa works.

## Checks

Run these in `desktop/app` before you push:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --profile verification
```

The `verification` profile is the release profile without fat LTO, so tests run
optimized code and link in seconds. CI runs the same checks on every pull
request that touches `desktop/`, `crates/` or the bundled fonts:

- `Desktop app format and lint` and `Desktop app tests` on Linux. The tests
  job also runs the `desktop/history` and `desktop/spelling` tests.
- `Desktop app lint and tests` on macOS and Windows.
- `Desktop binary size` builds the Linux x64 release binary at the pull
  request's head and at its merge base, and fails when it grows by more than
  500 KB, or 2% for a binary under 25 MB.
- `Desktop performance against base` runs `bench/desktop.py` on those release
  builds on Linux x64 and Windows x64.

The size and performance jobs need a merge base that contains `desktop/app`.
While `main` still ships the Tauri app, a pull request against `main` skips
them with a notice. To compare two commits by hand, run the CI workflow from
the Actions tab with `desktop-base` set to the older commit.

## Benchmarks

`bench/desktop.py` compares two release builds on the normal Word workflow.
Each run starts a fresh process with `WRITAN_GPUI_PROBE` set. `src/probe.rs`
then opens the fixture, inserts text, scrolls to the middle, saves a DOCX copy
and exports plain text. The driver records each step and the peak resident
memory of the process tree, and alternates which build starts first.
A long single-section document opens its first 32 blocks, then lays out the
rest. The probe times that rest as `complete` and reads the page count after
it. It also times a crash-recovery copy written whole (`recoveryWhole`) and one
change appended to its journal (`recoveryChange`). These three are reported,
not gated.

```sh
python3 tests/stress/perf/generate.py
python3 -m pip install psutil
python3 desktop/app/bench/desktop.py out tests/stress/perf/generated/normal-document.docx old/writan new/writan --check
```

Run it on an idle desktop. On Linux CI it runs under Xvfb with Openbox and
Mesa's software Vulkan driver. `--check` fails when the head build is clearly
slower or heavier than the base build. The limits and their reasons are in
`THRESHOLDS` at the top of the script. Open, edit and scroll end at frame
callbacks, so they move in whole frames, and the gate needs a shift of at
least two frames before it fails. In A/A runs on CI, with one binary as both
builds, the medians never moved by more than one frame, 0.08 ms for save and
export, or 0.16 MiB for peak RSS.

A deck fixture runs the deck workflow instead: open, retype the first slide's
title, switch through ten slides with each one drawn, save a PPTX copy and
export a PDF.

```sh
python3 desktop/app/bench/desktop.py out tests/stress/perf/generated/normal-deck.pptx old/writan new/writan --check
```

A Markdown fixture runs the note workflow: open it to read, switch to split
view, type a marker with each key drawn until the preview shows it, scroll
both panes halfway, save, and convert to DOCX. CI runs it after the Word
workflow.

```sh
python3 desktop/app/bench/desktop.py out tests/stress/perf/generated/normal-notes.md old/writan new/writan --check
```

`bench/keyboard.py` measures key-to-screen latency on Windows. It types
letters and Backspace into fresh processes of two or more builds and times
each key from injection to the DXGI desktop timestamp of the first changed
frame. It needs an interactive 1280 × 800 desktop at 100% scaling with a US
layout, Python 3.13 and `dxcam==0.3.0`, and it drives the foreground window,
so run it on a disposable VM, not in CI. Use it to check Windows paint
scheduling, such as [GPUI issue 126](https://github.com/zed-industries/gpui/issues/126),
where a busy message queue can delay `WM_PAINT`.

```sh
python desktop/app/bench/keyboard.py keys normal-document.docx old\writan.exe new\writan.exe
```

`--cases held,drag,scroll,background,heldbg,flood,idle` runs sustained
input instead. Each case runs for 10 seconds:

- `held` holds a key at the system repeat rate.
- `drag` drag-selects and `scroll` turns the wheel, one event a millisecond.
- `background` types while a thread in the probe sends a change every
  `--tick-ms` and the workspace renders again for each
  (`WRITAN_GPUI_PROBE_TICK_MS`).
- `heldbg` holds a key with those changes.
- `flood` types while another thread posts `WM_NULL` to the window.
- `idle` records the CPU time of an idle window.

Each case records the longest stall from an input to the next visible update
and the time from each key to the next update. The script sets
`WRITAN_PAINT_LOG`, so the app also logs each `WM_PAINT`, which separates a
late paint from a late compositor. `--hog N` adds N busy processes.

```sh
python desktop/app/bench/keyboard.py stalls normal-document.docx old\writan.exe new\writan.exe --cases held,drag,scroll,background,heldbg,flood,idle --tick-ms 1 --rounds 3
```

`bench/workspace.py` is a smoke test for the workspace. It edits, checkpoints,
recovers, saves and reopens a sheet, a deck, Markdown, a PDF and a PNG through
`WRITAN_GPUI_CHECK`. It checks behavior, not speed.

## Architecture

- `src/main.rs` starts GPUI, restores preferences and opens the workspace
  window. On Windows, `src/frame_pump.rs` paints the window when a frame is
  overdue, because GPUI presents only from `WM_PAINT`, which a busy message
  queue holds back. The workspace owns the tabs. `src/file.rs` keeps each open file's
  model, selection and pictures with its tab.
- Word uses `WordView` from `crates/office-word` (`src/document.rs`,
  `src/input.rs`). `src/paint.rs` paints the engine's display list, and text
  is measured through GPUI's text system. A single-section document with more
  than 100 top-level blocks lays out its first 32, then the rest two frames
  later, as main's progressive open does.
- Word's own modules start with `word_`. `src/word_commands.rs` holds the
  typed `WordCommand`s. `src/word_inspector.rs` draws the inspector, whose
  sections people can reorder and hide. `src/equation.rs` is the
  equation editor with its preview, for Word and Slides, `src/word_composer.rs` the comment and
  reply boxes, and `src/word_history.rs` version history, one paragraph's
  history and the last-change tip. `src/word_print.rs` prints through the
  xdg print portal on Linux, `PrintDlgW` and GDI on Windows, and PDFKit on
  macOS. Shared documents send and draw each person's caret (`src/sharing.rs`).
- A Word or slide picture opens in the Images editor in a tab with no file
  (`src/word_picture.rs`). Saving that tab puts the picture back into the
  document through `replace_media`, as one change that undo takes back; on a
  deck, every slide that shows it changes. The tab finds its document by the
  address of its tab and checks the picture's bytes before it writes, so a
  closed or replaced document is never written to. Its autosave chip says
  "Save to <document>", or "In <document>" once saved.
- In dark mode, Word and PDF pages are drawn dark (`src/word_dark.rs`, a port
  of main's `pageColorMap.ts`). Only the painters map the colors, so print,
  PDF export, saving and sharing keep the real ones. The OS appearance decides
  dark mode, and the "Dark pages in dark mode" setting is `real_pages` in the
  preferences.
- Sheets use the view model in `crates/office-sheets`. Ctrl+Arrow stops at
  the end of a block of cells, as in Excel, where the Tauri app goes to the end
  of the used range. This difference is intended. `src/sheet.rs` holds
  the typed `SheetCmd` commands, keys, the pointer and scroll bars,
  `src/sheet_ui.rs` the grid, its overlays and the inspector,
  `src/sheet_formula.rs` formula suggestions and pointing, `src/sheet_ime.rs`
  typing through input methods and `src/sheet_pdf.rs` the PDF pages.
- `src/prompt.rs` draws questions and alerts in the window on every OS, as
  main's dialogs do, in place of the system's message boxes.
- Slides use the view model in `crates/office-slides`. `src/slides.rs` holds
  the typed `SlideCmd` commands and dialogs, `src/slides_canvas.rs` the
  canvas, handles, gestures and zoom, `src/slides_keys.rs` keys and input
  methods, `src/slides_ui.rs` the strip, inspector and menus, and
  `src/presentation.rs` with `src/slides_builds.rs` the slideshow. Cropping,
  spelling, per-slide history and the layout check each have a module of
  their own (`src/slides_crop.rs`, `src/slides_spelling.rs`,
  `src/slides_history.rs`, `src/slides_check.rs`).
- `src/paint_transform.rs` paints turned and flipped display groups through
  an affine map: glyphs turn with writan-gpui's `paint_glyph_transformed`,
  and a turned picture is drawn once on the CPU and kept in a cache of at
  most 32 MB.
- PDFs render with hayro. Edits are an operation list replayed over the
  original bytes with lopdf (`src/picture.rs`), which keeps encryption and
  rebuilds a broken cross-reference table. `src/annotation.rs` writes and
  moves annotations, `src/forms.rs` fills fields, `src/flatten.rs` flattens
  and `src/signatures.rs` keeps signatures. `src/pdf_view.rs` holds the tools
  and gestures, and `src/pdf_ui.rs` draws them over each page.
- Pictures replay their edits over the decoded pixels (`src/image_edit.rs`).
  `src/picture_ocr.rs` reads their words for Find and Recognize text.
  `Workspace::edit_picture_bytes` opens a Markdown note's picture and hands the
  edited bytes back. Linux decodes HEIC and AVIF with libheif when it is
  installed. Pictures opened together are one set (`src/image_set.rs`): one
  tab, a sidebar of thumbnails in the order Export as PDF puts them, and
  small copies of pictures over 1 MP, freed when they close.
- Sharing (`src/sharing.rs`, `src/share_ui.rs`) hosts a Word document,
  presentation or workbook through the relay in `desktop/services`, with the
  Share panel, the Join dialog, requests, arrivals and lost changes. AI agents
  (`src/agents.rs` and its `agent_*.rs` modules) answer the MCP server's tool
  calls natively, each agent editing its own copy through the same relay.
  `src/agent_ask.rs` is the Ask box, and `src/settings_ai.rs`,
  `src/settings_computers.rs` and `src/settings_latex.rs` are those Settings
  sections.
- `src/version_panel.rs` is version history for every kind but Word, drawn
  from each version's PDF export, and `src/range_history.rs` one range of
  cells' history in the workbook's inspector. `src/convert_dialog.rs` is the
  Convert and Bundle PDF dialogs, and `src/render_report.rs` the consented
  rendering report.
- Markdown, plain text and TeX source use the editor from `gpui-component`.
  `src/source.rs` reads and writes text files as main's `textcodec.ts` does:
  UTF-8 with or without a byte-order mark, UTF-16 and UTF-32 with one, and
  Windows-1252 for anything else, with each untouched line keeping its own
  line ending. Files over 256 KB open without line wrap, because the editor
  wraps every line before its first frame.
- The Markdown preview (`src/markdown.rs`) is gpui-base's `TextView`. It
  parses a copy of the source with main's markdown-it typography, `\(…\)` math
  and folded `<details>` (`src/markdown_text.rs`), and an offset map leads
  task boxes, the outline and split-view scrolling back to the source.
  `src/markdown_math.rs` draws TeX math with office-math and front matter as a
  Properties table. `src/source_highlight.rs` colors the Markdown source and
  fenced code in both panes. Spelling reaches the source editor as
  diagnostics, since its code-editor mode draws no misspellings otherwise.
- A LaTeX tab (`src/typeset.rs`) compiles with the system's TeX through
  `desktop/services` once on open and again after typing pauses, and shows
  the PDF in the viewer of `src/pages.rs`. `src/tex_log.rs` reads TeX's log
  for problems, `src/tex_outline.rs` the sections and engine,
  `src/tex_complete.rs` suggests commands, `src/tex_highlight.rs` colors the
  source, `src/tex_prose.rs` finds the prose to spell check, and
  `src/tex_ui.rs` draws the tab, the engine menu and the install offer.
- `desktop/services` holds platform integration: the command line, file
  dialogs, sharing and pairing, OCR, updates, themes and TeX.
  `desktop/history` stores file versions, and `desktop/spelling` wraps the
  platform spell checkers.
- Spelling: Word (`src/word_spelling.rs`), slides and their fields
  (`src/slides_spelling.rs`) and Markdown (`src/markdown.rs`) underline
  misspelled words once typing pauses. All of them split text into words with
  `word_spelling::words_in` and ask the checker through `src/spelling.rs`,
  which also holds View › Check spelling. Linux checks on a background
  thread, Windows on its checker's own thread and macOS on the UI thread.
- Themes come from the themes folder and, on Omarchy, its current palette
  (`src/appearance.rs`). Writan reads them again when its window comes to the
  front and the folder changed, and polls Omarchy's palette every 2 seconds.
- `src/folders.rs` is the folder sidebar. Its rows are built again only when
  the listing, the open folders or the filter's results change, and only the
  rows on screen are drawn. The filter walks the folder on a background
  thread.
- `src/recovery.rs` writes recovery copies of unsaved tabs two seconds after
  an edit and removes them when a tab closes clean. A Word tab writes its file
  whole once, then appends the engine's journal of changes beside it, and
  writes it whole again after 64 changes or 512 KiB.
- `src/autosave.rs` saves a dirty tab that has a file a few seconds after the
  last edit (Settings, 1 to 30 s) and at least every 30 s, as main's
  autosave does. Closing a tab or quitting saves what it covers first. The
  title bar shows where the tab saves, or why it doesn't. Settings ›
  Autosave can leave a kind of file to Save, as on main.

## Patched GPUI

`Cargo.toml` replaces gpui, gpui_platform_linux, gpui_renderer_wgpu and
cosmic-text with the commits in
[writan-gpui](https://github.com/elijahroizman/writan-gpui), pinned by `rev`.
That repository starts from the untouched crates.io releases and adds one
commit per patch, each with its reason. Most patches drop duplicate
dependencies or unused code from the binary. The others fix list scrolling,
variable font weights on Linux and first-frame time on software renderers, and one paints a glyph with a
transformation, for turned text on slides. Update the `rev` here when you add or
rebase a patch. Upstream GPUI publishes from
[zed-industries/gpui](https://github.com/zed-industries/gpui). Check whether a
new release fixes a patch before you carry it forward.

## Known gaps

The GPUI app does not yet match the Tauri app. Compare against the Tauri build
on `main` with real files before a release.

- Word: authorship, advanced object layout, complex scripts, IME and
  accessibility need wider coverage.
- Slides: video links play in the browser, since the app has no web view.
  Flip and cube transitions
  squeeze the slide flat rather than turning it in perspective, circle
  uncovers in strips and dissolve in squares.
- PDF: field and text-box text is Latin only (Helvetica). Multi-select list
  fields are not editable. Saving a signed PDF invalidates its signature.
  Extraction does not redact. Text recognition on Linux needs the `tesseract`
  command.
  PDF to Word keeps drawings out rather than turning them into pictures.
- Pictures: Copy picture reaches other apps on Windows and macOS. GPUI's X11
  clipboard writes text only. HEIC on Linux needs libheif's HEVC plugin.
- Markdown: preview tables always span the preview, where main sizes them to
  their columns; gpui-base has no setting for that. Copying from the preview
  gives plain text, because GPUI's clipboard carries no HTML. Source headings
  are bold but not larger, as the code editor has one font size.
- Sharing: pairing across networks, conflicts, reconnects and browser guests
  need testing. Agents' `view_document` draws the document from its PDF
  export with id labels, not a screenshot of the window, and the Ask box is
  one line.
- Rendering reports send a picture of the page drawn from its PDF export,
  since GPUI can't capture its own window.
- Installers, upgrades, keyboard behavior and accessibility need testing on
  real hardware for each platform.
- Excel links embed the workbook path, and refresh needs the source workbook to
  be open.
