# Agent-text audit — Shard 3

Audited 8 files (67,730 bytes total; ~58,379 bytes / 86.2% deletable after checks).

---

## 1. Per-file claim tables and byte estimates

### `docs/internals/office-compiler.md`
- **Bytes:** 19,277 total | **Deletable estimate:** ~15,718 bytes (81.5%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-3 | Shared core (`crates/office-core`) reads/writes four formats; editors run it via WASM. | RESTATES | `crates/office-core/src/lib.rs:1-5`, `crates/Cargo.toml:6-20` | Delete. |
| 2 | 5 | Replaced three separate JS Office parsers with one Rust library. | JUDGMENT | `package.json:24-58` | Keep 1 line: "Replaces separate JS Office parsers with one Rust library." |
| 3 | 7-17 | Pipeline: format front ends -> shared model -> layers -> back ends. | RESTATES | `crates/office-core/src/lib.rs:3-5` | Delete. |
| 4 | 19-21 | Goal: one shared model for text, tables, sheets, themes, colors, pictures, links. | JUDGMENT | `crates/office-core/src/model/mod.rs:1-6` | Keep shorter: "Model shared concepts once across formats." |
| 5 | 22 | Goal: lossless round trips—copy untouched parts, keep unknown XML raw in place. | JUDGMENT | `crates/office-core/src/model/mod.rs:3-6`, `crates/office-core/tests/write.rs` | Keep shorter: "Preserve untouched OPC parts byte-for-byte and unknown XML in place." |
| 6 | 23 | Format-only features live in layer crates; core never depends on layers. | ENFORCEABLE | `crates/office-core/Cargo.toml`, `crates/office-core/src/layer.rs:5-6` | Assert `office-core/Cargo.toml` excludes layer/engine crates in `ci.yml` `engine` (S); delete prose. |
| 7 | 24 | Core has no filesystem or platform code and builds to wasm32. | RESTATES | `.github/workflows/ci.yml:123` | Delete. |
| 8 | 25 | Shared model enables cross-format conversion between Word, slides, sheets, CSV. | RESTATES | `crates/office-core/src/convert.rs`, `crates/office-core/src/lib.rs:101-105` | Delete. |
| 9 | 27 | Core non-goals: rendering, layout, and UI belong in `office-engine`. | JUDGMENT | `crates/office-engine/src/lib.rs:3-7` | Keep shorter: "Keep layout, rendering, and UI out of `office-core`." |
| 10 | 29-36 | Design lessons from old JS engines: split model/view, flat `Frame`, shared theme/OPC. | JUDGMENT | `crates/office-core/src/model/mod.rs:1-6`, `crates/office-core/src/drawing/`, `crates/office-core/src/opc/` | Keep shorter (2 bullets on `Frame` and single theme/OPC layer) or drop. |
| 11 | 38-53 | Crate tree lists 10 crates in `crates/` workspace. | STALE | `crates/Cargo.toml:6-20` (omits `office-pdf`, `office-pdf-wasm`, `office-ppt-wasm`; also `crates/collab-wasm`) | Delete (`crates/Cargo.toml` is authoritative). |
| 12 | 55 | `scripts/engine.mjs` builds WASM to `src/engine/wasm`; `src-tauri` doesn't depend on `crates/`. | RESTATES | `scripts/engine.mjs:86-93`, `src-tauri/Cargo.toml:14-35` | Delete. |
| 13 | 57-60 | Views use `read_arc_as`/`write_as` so each editor WASM links only its own format. | STALE | `crates/office-word/Cargo.toml:12`, `scripts/engine.mjs:75-78` (`office-word-wasm` also links `office-slides` for SmartArt) | Delete (`office-core/src/lib.rs:79-111` documents `read_arc_as`/`write_as`). |
| 14 | 61-63 | `read_arc_as`/`write_as` match `read_arc`/`write`; CSV uses `read_bytes`/`is_zip`. | RESTATES | `crates/office-core/src/lib.rs:82-92,144-149,269-347`, `crates/office-sheets/src/view/mod.rs:206-210` | Delete. |
| 15 | 65-77 | Core module table (`xml`, `opc`, `units`, `drawing`, `model`, `formats`, `layer`, `convert`, `officec`). | RESTATES | `crates/office-core/src/lib.rs:16-24`, `crates/office-core/src/bin/officec.rs:1-9` | Delete. |
| 16 | 79-98 | `Document` and `Body` Rust struct/enum code snippets. | RESTATES | `crates/office-core/src/model/mod.rs:96-135` | Delete. |
| 17 | 100-102 | Shared model node details (`Block`, `Inline`, hyperlinks, tracked changes, `Frame`, `Raw`, `Origin`). | RESTATES | `crates/office-core/src/model/mod.rs:1-31,141-152,261-284` | Delete. |
| 18 | 104-115 | Lossless writing algorithm, fresh package defaults (A4/Calibri 11/8pt), JSON serde reachability. | RESTATES | `crates/office-core/src/formats/docx/write.rs:644-680`, `crates/office-core/src/model/mod.rs:392-424` | Delete. |
| 19 | 117-129 | `Layer` trait code block showing 5 methods. | STALE | `crates/office-core/src/layer.rs:12-50` (omits `edits_before_write`, `needs_before_write`) | Delete. |
| 20 | 131 | `Compiler::with_layer` runs hooks; `before_write` always works on a copy. | STALE | `crates/office-core/src/lib.rs:118-124` (clones via `Cow` only when `needs_before_write` is true) | Delete. |
| 21 | 133 | Word layer capabilities; claims fields, bookmarks, floating drawings are "Not yet". | STALE | `crates/office-word/src/view/mod.rs:1409-1412` (`paint_floating`), `crates/office-word/src/view/resolve.rs:334-341` (`fldChar`/`instrText`) | Delete. |
| 22 | 134 | PowerPoint layer capabilities (masters, layouts, notes, transitions; animations/comments untouched). | RESTATES | `crates/office-slides/Cargo.toml:3`, `crates/office-slides/src/lib.rs` | Delete. |
| 23 | 135 | Excel layer capabilities; claims "nearly eighty" formula functions. | STALE | `crates/office-sheets/src/eval.rs:753` (131 match arms / ~150 function names) | Delete. |
| 24 | 137-150 | Completed 8-step historical milestone checklist for building core and layers. | STALE | `crates/Cargo.toml:6-20` (historical build log, all done) | Delete. |
| 25 | 152-160 | Known core gaps: big-workbook streaming, `rPh`, page-break runs, `w:history`, `_xHHHH_`, conversion heuristics. | JUDGMENT | `crates/office-core/src/xml/stream.rs`, `crates/office-core/src/formats/review_tests.rs:42-51,387-405`, `crates/office-core/src/formats/xlsx/props.rs:89-151` | Keep shorter (5 terse bullets of intentional compromises). |
| 26 | 162-171 | Testing commands (`cargo test`, `samples.py`, `OFFICE_SAMPLES`, `other_apps`, `officec`). | RESTATES | `crates/samples.py:4-8`, `crates/office-core/tests/other_apps.rs:1-6`, `crates/office-core/src/bin/officec.rs:9`, `.github/workflows/ci.yml:158-165` | Delete. |
| 27 | 173 | "Nothing binary is checked in: tests build their documents in code." | STALE | 17 checked-in binaries: `crates/office-core/src/formats/test_data/*.{docx,pptx}` (6), `crates/office-sheets/tests/*.xlsx` (2), `crates/office-slides/assets/themes/*.pptx` (9) | Delete. |

---

### `docs/internals/office-engine.md`
- **Bytes:** 7,549 total | **Deletable estimate:** ~6,871 bytes (91.0%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-23 | Architecture overview and ASCII diagram from `office-core` to `src/editors`. | RESTATES | `crates/office-engine/src/lib.rs:1-12`, `crates/Cargo.toml:6-20` | Delete. |
| 2 | 25-36 | Lists 9 `office-engine` modules (`measure`, `para`, `flow`, `pos`, `edit`, `history`, `display`, `geometry`, `collab`). | STALE | `crates/office-engine/src/lib.rs:14-24` (omits `style` and `text`) | Delete. |
| 3 | 37-39 | `WordView` and `SlidesView` responsibilities. | RESTATES | `crates/office-word/src/view/mod.rs`, `crates/office-slides/src/view/mod.rs` | Delete. |
| 4 | 40 | `SheetsView` stores sheet size in hidden scoped defined name `Writan.SheetSize` (rename-safe). | JUDGMENT | `crates/office-sheets/src/lib.rs:187`, `crates/office-sheets/src/view/tests.rs:864` | Keep 1 sentence (why constant hidden name survives Excel round-trips/renames). |
| 5 | 40 | Sheet without `Writan.SheetSize` is 200 rows and 26 columns past what's in use. | STALE | `crates/office-sheets/src/view/mod.rs:500` (`content.1.max(26).saturating_add(26)` -> floor 52 cols) | Delete. |
| 6 | 41 | Format WASM crates wrap views; opening Word loads only Word's code. | STALE | `crates/office-word/Cargo.toml:12`, `scripts/engine.mjs:75-78` (links `office-slides` for SmartArt), `crates/office-wasm/src/lib.rs:5-8` | Delete. |
| 7 | 42 | `office-wasm` exports nothing; shares `Host`, byte/UTF-16 helpers, `impl_wasm_doc_common!`. | RESTATES | `crates/office-wasm/Cargo.toml:8-11`, `crates/office-wasm/src/lib.rs:1-168` | Delete. |
| 8 | 43 | `office-convert-wasm` runs in `src/lib/convertWorker.ts` and isn't loaded by editors. | RESTATES | `src/lib/convertWorker.ts:3`, `crates/office-convert-wasm/Cargo.toml:3`, `tests/stress/ui/bundle-loading.mjs:39,74,91` | Delete. |
| 9 | 45-47 | Host canvas measurement, DOM probe for line gap, bundled metric fonts, `fontsChanged`. | RESTATES | `src/engine/host.ts:1-3,37-48,126-133`, `src/engine/preload.ts:9-11`, `src/engine/fonts/` | Delete. |
| 10 | 49-51 | Display-list HTML painting (`src/engine/paint.ts`), CSS classes, baseline math, page hashing, overlays. | RESTATES | `src/engine/paint.ts:1-4,34-38,114-116,130-190` | Delete. |
| 11 | 53-55 | Caching, idle preloading of open/recent formats, 30s idle WASM reset, lossless save. | RESTATES | `src/App.tsx:121-147`, `src/engine/preload.ts:1-97`, `src/engine/load.ts:1-9,26,70-89` | Delete. |
| 12 | 55 | Anything creating engine objects must hold its module via `holdEngine(kind)` until freed. | ENFORCEABLE | `src/engine/load.ts:65-80`, `src/engine/{word,slides,sheets}/engine.ts` | Wrap `WordDoc`/`SlidesDoc`/`SheetsDoc` creation or lint direct `new *Doc(` in `tests/properties/frontend.test.mjs` (S); delete prose. |
| 13 | 57-62 | Four-step recipe for adding an editing command (view `History` step -> `Cmd` -> `engine.ts` -> `tests.rs`). | JUDGMENT | `crates/office-word/src/view/commands.rs:1074`, `crates/office-word-wasm/src/lib.rs`, `src/engine/word/engine.ts` | Keep shorter (4-line checklist). |
| 14 | 64-66 | Build flow (`scripts/engine.mjs`, `--experimental-reset-state-function`, `wasm-bindgen-cli 0.2.129`, `--force`, removing old `office_wasm`). | RESTATES | `package.json:7,9,12`, `scripts/engine.mjs:1-10,59,85-97,114-124`, `crates/Cargo.toml:59-61` | Delete. |

---

### `docs/internals/pdf-and-ocr.md`
- **Bytes:** 14,651 total | **Deletable estimate:** ~13,442 bytes (91.7%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-3 | Exports vector PDFs via Rust WASM and runs offline local OCR with zero remote requests. | RESTATES | `crates/office-pdf/`, `src/lib/ocr/worker.ts`, `tests/stress/ui/offline-ocr.mjs:937` | Delete. |
| 2 | 7-8 | `office-pdf` + `office-pdf-wasm` built to `src/lib/pdf/wasm/`, loaded lazily in `src/lib/pdf/worker.ts`. | RESTATES | `scripts/engine.mjs:91`, `src/lib/pdf/worker.ts`, `src/lib/pdf/client.ts` | Delete. |
| 3 | 8 | Startup bundles (`index-*.js`) contain zero references to `office_pdf_wasm`. | ENFORCEABLE | `tests/stress/ui/offline-ocr.mjs:18` (runtime only), `scripts/benchmark-pdf-ocr.mjs:43` (not in CI) | Assert `dist/assets/index-*.js` lacks `office_pdf_wasm`/`tesseract-core` in `tests/stress/ui/bundle-loading.mjs` (`ci.yml` `frontend`, S); delete prose. |
| 4 | 9-11 | Display-list PDF 1.7 writer: JPEG `/DCTDecode`+EXIF, PNG `/SMask`, image re-encode, EMF/WMF, SVG fallback. | RESTATES | `crates/office-pdf/src/writer.rs`, `crates/office-pdf/src/image_pdf.rs:71-77,166,421`, `src/lib/pdf/exporter.ts:212,827` | Delete. |
| 5 | 12 | Filter Excel paint items by slice Y-bounds; clipped text still appears in PDF search/copy. | JUDGMENT | `src/lib/pdf/exporter.ts` | Keep 1 sentence (non-obvious PDF clip vs search/copy hazard). |
| 6 | 13 | Clickable `/URI` links emitted only for `http://`, `https://`, `mailto:`. | RESTATES | `crates/office-pdf/src/writer.rs:432,713-723` | Delete. |
| 7 | 14-15 | `rustybuzz` shaping, `subsetter` `CIDFontType2`/`/Identity-H`, `/ToUnicode`, `/W`, `/ActualText`. | RESTATES | `crates/office-pdf/src/fonts.rs:11-12,572-608,842` | Delete. |
| 8 | 16 | Lazy Noto fallback fonts (`src/engine/fonts/pdf/`) and 4x raster overlay for `RASTER_TEXT_RE` scripts. | RESTATES | `src/engine/fonts/pdf/`, `src/lib/pdf/exporter.ts:438,507` | Delete. |
| 9 | 16 | Hazard: PDFium `FPDFText` drops non-BMP surrogate pairs while PyMuPDF reads `/ActualText`. | JUDGMENT | `crates/office-pdf/src/fonts.rs:842` (external viewer behavior) | Keep 1 sentence. |
| 10 | 17-18 | Visual-LTR RTL streams; PDFium reorders LTR words in RTL paragraphs; no synthetic NBSP hacks. | JUDGMENT | `crates/office-pdf/src/fonts.rs` (viewer quirk + deliberate spec choice) | Keep shorter (2 sentences). |
| 11 | 22-24 | OCR worker runs `tesseract.js-core@6.1.2` SIMD/scalar WASM, reuses contexts, 30s idle, `AbortController`, offline. | RESTATES | `package.json:54`, `src/lib/ocr/worker.ts:1-4`, `src/lib/ocr/client.ts:5`, `tests/stress/ui/offline-ocr.mjs:937` | Delete. |
| 12 | 25-26 | `src/lib/ocr/preprocess.ts` handles rotation, skew, grayscale/contrast, DPI scaling, bbox mapping. | RESTATES | `src/lib/ocr/preprocess.ts` | Delete. |
| 13 | 27-30 | Auto-OCR in PDF editor: `documentTextStats`, `isScannedPage`, 220 dpi, priority, `DocStore`, `searchPageText`, footer UI. | RESTATES | `src/editors/pdf/ocr.ts:16-18,37-55,109-123,160-162,173-220`, `src/editors/pdf/PdfEditor.tsx:1478` | Delete. |
| 14 | 31-34 | 12 `tessdata_fast` packs pinned at `87416418...` with SHA-256/size allowlist across TS and Rust. | ENFORCEABLE | `src/lib/ocr/catalog.ts:1-18`, `src-tauri/src/ocr.rs:12`, `.github/workflows/ci.yml:313-325` | Test in `tests/properties/frontend.test.mjs` verifying TS, Rust, and CI pack commit/sizes/SHA-256 match (S); delete prose. |
| 15 | 35-38 | Lossless OCR layer (`ocr_layer.rs`): `IncrementalDocument`, `3 Tr`, reject encrypted, `allow_signed` strips sigs, `persist_noclobber`. | RESTATES | `crates/office-pdf/src/ocr_layer.rs:372,448,471-498`, `src/lib/ocr/pdfOcr.ts:95`, `src-tauri/src/files.rs:70,431-438` | Delete. |
| 16 | 39-40 | OCR -> DOCX (`ocr_docx.rs`, `toDocx.ts`, `ocrToDocxOffThread`): columns, headings, `hebrew2`, tables, RTL, txt/md. | RESTATES | `crates/office-convert-wasm/src/ocr_docx.rs:486`, `src/lib/ocr/toDocx.ts:8,80,99`, `src/lib/convertClient.ts:34` | Delete. |
| 17 | 41-45 | Digital PDF -> Word (`pdfToDocx.ts`, PDF worker `layout`, `pdf_docx.rs`, `edit-as-word`): separate engine, layout, scan fallback. | RESTATES | `src/lib/pdfToDocx.ts:1-110`, `src/editors/pdf/engine/worker.ts:767,892,922,1110`, `crates/office-convert-wasm/src/pdf_docx.rs:24,707,1190`, `src/state/pdfToWord.ts` | Delete. |
| 18 | 46-47 | UI integrations: PDF editor, Images plugin, Settings, `ConvertDialog`, menus, palette, `shortcut()`. | RESTATES | `src/components/Settings.tsx:209-211`, `src/components/ConvertDialog.tsx`, `src/plugins/PluginEditor.tsx:28-44`, `src-tauri/src/menu.rs:140` | Delete. |
| 19 | 49-93 | Verified benchmark and accuracy tables (Windows bundle sizes, export ms, OCR ms, CER/WER). | STALE | `scripts/benchmark-pdf-ocr.mjs`, `tests/stress/ui/offline-ocr-accuracy.mjs:4-11`, `.github/workflows/ci.yml:330-345` (point-in-time numbers; CI enforces accuracy/perf budgets) | Delete tables. |

---

### `docs/internals/analytics.md`
- **Bytes:** 12,439 total | **Deletable estimate:** ~10,831 bytes (87.1%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-3 | Overview: anonymous PostHog events, never carry content; links `PRIVACY.md`. | RESTATES | `src/state/analytics.ts:1-13`, `PRIVACY.md:17-19` | Delete. |
| 2 | 5-14 | File map table of 6 analytics source files. | RESTATES | Doc comments in `src/lib/analytics/{events,documents,usage,launch}.ts`, `src/state/analytics.ts`, `src-tauri/src/analytics.rs` | Delete. |
| 3 | 13 | `src/lib/analytics/launch.ts` must be imported first in `src/main.tsx`. | ENFORCEABLE | `src/main.tsx:1-2`, `src/lib/analytics/launch.ts:1-2` | Assert first import in `src/main.tsx` is `./lib/analytics/launch` in `tests/properties/frontend.test.mjs` (S); delete prose. |
| 4 | 16-18 | Rust posts to keep CSP closed; queue cap 200, 30s flush, quit waits, retry, default props. | RESTATES | `src/state/analytics.ts:26-30,228-238,252-285,323-332`, `src-tauri/src/analytics.rs:1-4,70-72,116-121` | Delete. |
| 5 | 20-29 | Sending preconditions: `VITE_POSTHOG_KEY`, "release workflow" sets vars, non-dev, `choice === true`. | STALE | `.github/workflows/build.yml:189-190` & `web.yml:100-101` (not `release.yml`); `src/state/analytics.ts:139` (`choice === null` sends outside Europe) | Delete (`src/state/analytics.ts:37-45,139` is authoritative). |
| 6 | 31 | Default consent logic (EU/EEA/UK/CH off, timezone over language except placeless zones, off deletes ID). | RESTATES | `src/state/analytics.ts:95-118,145-173` (same rationale in code comment) | Delete. |
| 7 | 33-40 | Web build analytics: cookies on `writan.pages.dev`, `fetch` `text/plain`+`keepalive`, `surface: 'web'`, web events. | RESTATES | `src/web/cookies.ts:1-21`, `src/state/analytics.ts:288-316`, `src/lib/analytics/events.ts:156-174` | Delete. |
| 8 | 42-44 | Rendering reports are separate; never loosen analytics to carry document content. | JUDGMENT | `docs/internals/render-reports.md:3`, `PRIVACY.md:11` | Keep 1 sentence. |
| 9 | 46-57 | Forbidden data (paths, content, prompts, names, error messages, location) enforced by `Events` types. | ENFORCEABLE | `src/lib/analytics/events.ts:1-4,105-174` (missing compile-time ban on widening to `string`) | Add compile-time `AssertNoWideString<Events>` type check in `src/lib/analytics/events.ts` (`npm run typecheck`, S); delete prose. |
| 10 | 59 | `roundMs` step rounding and bucket helpers. | RESTATES | `src/lib/analytics/events.ts:194-220` | Delete. |
| 11 | 61-63 | Adding an event step 1: add to `Events` using unions, never widen to `string`. | ENFORCEABLE | `src/lib/analytics/events.ts:109-174` | Covered by `AssertNoWideString<Events>` check above (S); delete prose. |
| 12 | 64-65 | Track at shared store actions, not button clicks; count noisy actions once per doc/session. | JUDGMENT | `src/state/analytics.ts:226` | Keep 2 short bullets. |
| 13 | 66 | Adding an event step 4: update the event table below and `PRIVACY.md`. | ENFORCEABLE | `src/lib/analytics/events.ts:3-4`, `PRIVACY.md:23-83` | Delete table below; add PR check in `.github/workflows/pr-checks.yml` warning when `events.ts` changes without `PRIVACY.md` (S). |
| 14 | 68-74 | `track` TypeScript signature and no-properties call form. | RESTATES | `src/state/analytics.ts:220-226` | Delete. |
| 15 | 76-100 | Table of all 20 events, properties, and recording triggers. | RESTATES | `src/lib/analytics/events.ts:109-174`, `src/lib/analytics/{usage,documents}.ts`, `src/web/WebApp.tsx`, `src/components/Setup.tsx` | Delete. |
| 16 | 102-119 | Table of 18 `feature_used` values and call sites. | RESTATES | `src/lib/analytics/events.ts:37-55`, `src/` `track('feature_used', ...)` calls | Delete. |
| 17 | 121-130 | PostHog project console settings and GitHub Actions variables setup runbook. | HUMAN | External PostHog UI + repo Actions vars | Keep (out of scope). |
| 18 | 132-134 | Testing commands (`tests/stress/ui/analytics.mjs` via `npm run test:browser`, `cargo test analytics`). | RESTATES | `scripts/test-browser.mjs:22`, `tests/stress/ui/analytics.mjs:10-20`, `src-tauri/src/analytics.rs:124-176` | Delete. |

---

### `docs/internals/render-reports.md`
- **Bytes:** 6,948 total | **Deletable estimate:** ~6,002 bytes (86.4%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-3 | Consented rendering reports are separate from analytics and go privately to Linear, never GitHub. | JUDGMENT | `PRIVACY.md:7-15`, `src/lib/renderReport.ts:1-3` | Keep shorter (2 sentences). |
| 2 | 5-8 | Entry points: `report-render` in menus, palette, tab menu, and web **Looks wrong** opening `RenderReportDialog`. | RESTATES | `src/state/shortcuts.ts:53`, `src-tauri/src/menu.rs:137`, `src/components/TitleBar.tsx:159,381`, `src/web/WebApp.tsx:185-186` | Delete. |
| 3 | 9-14 | `lib/renderReport.ts` prepares preview (`prepareSave`, `getBytes`, 2x `html2canvas`), zips `STORE`, sends only on Send. | RESTATES | `src/lib/renderReport.ts:184-278`, `src/components/RenderReportDialog.tsx:70-128`, `tests/stress/ui/render-report.mjs` | Delete. |
| 4 | 16-18 | `report.json` fields, no path/ID/contact; 35 MB file cap, 45 MB zip cap. | RESTATES | `src/lib/renderReport.ts:12,241-252`, `src-tauri/src/render_report.rs:8`, `worker/writan-report/src/index.js:14,17` | Delete. |
| 5 | 22 | Separate worker from `writan-join` because join worker never carries document content. | JUDGMENT | `worker/writan-join/README.md:5`, `worker/writan-report/src/index.js:1-4` | Keep 1 sentence. |
| 6 | 22 | Worker validates zip, stores in private R2 under 256-bit key, serves `/files/<key>/...`. | RESTATES | `worker/writan-report/src/index.js:158-195,288-302,352-362`, `worker/writan-report/wrangler.toml:12-14` | Delete. |
| 7 | 24 | DO files to Linear (`WRI`), 30d SHA-256 dedup, pre-chosen UUID idempotency, 5/day HMAC rate limit. | RESTATES | `worker/writan-report/src/index.js:15,27,254-259,423-625`, `worker/writan-report/wrangler.toml:8` | Delete. |
| 8 | 24 | Screenshot is a link, not embedded, because Linear copies embedded images past retention. | JUDGMENT | `worker/writan-report/src/index.js:229-231` (external vendor hazard) | Keep 1 sentence (already in `index.js:229-230`; deduplicate from worker README). |
| 9 | 26 | Free-tier R2 caps: 5 GB stored, 100 bookings/day -> 503, no refund, DO-gated reads. | RESTATES | `worker/writan-report/src/index.js:19-25,354-358,481-495` | Delete. |
| 10 | 28 | Retention: `RETENTION_DAYS`, links stop 1h early, hourly cron, 30d bucket lifecycle, DO lifetimes. | RESTATES | `worker/writan-report/src/index.js:7-12,364-380,474-479`, `worker/writan-report/wrangler.toml:25-27` | Delete. |
| 11 | 30-32 | Desktop posts via `render_report.rs` (HTTPS/localhost); browser via CORS; `VITE_RENDER_REPORT_URL`; retry UX. | RESTATES | `src-tauri/src/render_report.rs:1-36`, `src/lib/renderReport.ts:14,39-41,260-278`, `src/components/RenderReportDialog.tsx:127` | Delete. |
| 12 | 34-38,41 | Privacy review checklist: align `PRIVACY.md`, dialog disclosure, and necessity of any new metadata. | JUDGMENT | `PRIVACY.md:7-15`, `src/components/RenderReportDialog.tsx:75-89` | Keep shorter (2 bullets). |
| 13 | 39 | `REPORT_RETENTION_DAYS` in `lib/renderReport.ts` must match worker's `RETENTION_DAYS`. | ENFORCEABLE | `src/lib/renderReport.ts:17`, `worker/writan-report/src/index.js:7` (uncross-checked in `test/index.test.js:208`) | Assert equality across `renderReport.ts`, `worker/writan-report/src/index.js`, and `PRIVACY.md` in `worker/writan-report/test/index.test.js` (`ci.yml` `workers`, S); delete prose. |
| 14 | 40 | `report.json`/zip must not gain paths, personal names, contact, analytics IDs; omit `.peer-*`. | ENFORCEABLE | `src/lib/renderReport.ts:210,241-252`, `tests/stress/ui/render-report.mjs` | Assert exact `report.json` key allowlist and `.peer-*` exclusion in `tests/stress/ui/render-report.mjs` (`ci.yml` `frontend`, S); delete prose. |

---

### `worker/writan-join/README.md`
- **Bytes:** 1,502 total | **Deletable estimate:** ~1,333 bytes (88.7%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-5 | Cloudflare Worker + SQLite DO maps 6-digit join codes to `iroh` `EndpointAddr`; no content/keys. | RESTATES | `worker/writan-join/src/index.js:1-8`, `worker/writan-join/wrangler.toml:1-12` | Delete. |
| 2 | 7-14 | HTTP endpoints (`/health`, `/rooms`, `/rotate`, `/renew`, `DELETE`), TTLs, rate limits, CORS, 2-min renew. | RESTATES | `worker/writan-join/src/index.js:13-18,206-359`, `src-tauri/src/collab/p2p.rs:63` | Delete. |
| 3 | 16-23 | Self-hosting/redeploying on Cloudflare Workers Free via `npx wrangler deploy`. | HUMAN | `worker/writan-join/wrangler.toml` | Keep (out of scope). |
| 4 | 25 | `WRITAN_JOIN_URL` points Writan at another directory. | STALE | `src-tauri/src/collab/directory.rs:20,26`, `src/collab/webJoin.ts:9` (omits `VITE_WRITAN_JOIN_URL` for web build) | Fix to include `VITE_WRITAN_JOIN_URL` (for self-hosters) or delete. |

---

### `worker/writan-report/README.md`
- **Bytes:** 4,342 total | **Deletable estimate:** ~3,518 bytes (81.0%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-3 | Receives consented rendering-report zip after preview; separate from anonymous analytics. | RESTATES | `worker/writan-report/src/index.js:1-4`, `src/lib/renderReport.ts:1-3` | Delete. |
| 2 | 5 | Private R2 storage under 256-bit key, Linear filing (`WRI`), links stop 1h before 30d, cron/lifecycle. | RESTATES | `worker/writan-report/src/index.js:7-12,27,288-362`, `worker/writan-report/wrangler.toml:8-27` | Delete (also duplicated in `docs/internals/render-reports.md`). |
| 3 | 5 | Links instead of embedded images so Linear doesn't copy screenshots past retention. | RESTATES | `worker/writan-report/src/index.js:229-230` (and `docs/internals/render-reports.md:24`) | Delete duplicate here (keep once in `index.js` / `render-reports.md`). |
| 4 | 7-9 | SQLite DO: counter, 30d SHA-256 dedup, 5/day HMAC IP rate limit, pre-chosen UUID, cleanup rules. | RESTATES | `worker/writan-report/src/index.js:15,249-275,316-325,423-625` | Delete (also duplicated in `docs/internals/render-reports.md`). |
| 5 | 11-17,20 | Free-tier R2 caps (5 GB stored, 100/day -> 503, no refund, DO-gated reads, lifecycle). | RESTATES | `worker/writan-report/src/index.js:19-25,354-358,481-495` | Delete (also duplicated in `docs/internals/render-reports.md`). |
| 6 | 18 | Cloudflare account has a $0.01 billing budget alert. | HUMAN | External Cloudflare console setting | Keep (out of scope). |
| 7 | 22-35 | Deployment runbook: live URL, Linear API key, R2 bucket/lifecycle/secrets/deploy commands, `LINEAR_TEAM_KEY`. | HUMAN | `worker/writan-report/wrangler.toml:7-14` | Keep (out of scope). |
| 8 | 37-39 | `node --test worker/writan-report/test/index.test.js` runs without installs using fakes. | RESTATES | `.github/workflows/ci.yml:414`, `worker/writan-report/test/index.test.js` | Delete. |

---

### `docs/README.md`
- **Bytes:** 1,022 total | **Deletable estimate:** ~664 bytes (65.0%)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-10 | "Using Writan" index of 6 end-user docs (`docs/user/*`, `PRIVACY.md`). | HUMAN | All 6 files exist (`docs/user/*.md`, `PRIVACY.md`) | Keep (out of scope). |
| 2 | 12-22 | "Working on Writan" index of internal docs. | STALE | Omits `docs/internals/analytics.md` and `docs/internals/render-reports.md` | Delete internals index (or update if kept). |
| 3 | 5-22 | Every relative Markdown link in docs must resolve to an existing file. | ENFORCEABLE | All 15 current links resolve, but nothing checks them in CI | Add `scripts/check-docs.mjs` verifying relative Markdown links in `ci.yml` (S); delete manual maintenance expectation. |

---

## 2. Byte summary

| File | Total bytes | Deletable bytes | % deletable |
|---|---:|---:|---:|
| `docs/internals/office-compiler.md` | 19,277 | 15,718 | 81.5% |
| `docs/internals/office-engine.md` | 7,549 | 6,871 | 91.0% |
| `docs/internals/pdf-and-ocr.md` | 14,651 | 13,442 | 91.7% |
| `docs/internals/analytics.md` | 12,439 | 10,831 | 87.1% |
| `docs/internals/render-reports.md` | 6,948 | 6,002 | 86.4% |
| `worker/writan-join/README.md` | 1,502 | 1,333 | 88.7% |
| `worker/writan-report/README.md` | 4,342 | 3,518 | 81.0% |
| `docs/README.md` | 1,022 | 664 | 65.0% |
| **Total** | **67,730** | **58,379** | **86.2%** |

---

## 3. Checks to write (ranked by value / effort)

1. **Compile-time ban on bare `string` in analytics `Events`** (Value: High, Effort: S)
   - `src/lib/analytics/events.ts`: add a compile-time type assertion failing if `string extends V` for any property `V` of `Events` (except branded `Version`). Runs automatically in `npm run typecheck` (`ci.yml` job `frontend`). Replaces `analytics.md:46-57,61-63`.
2. **Retention constant parity test** (Value: High, Effort: S)
   - `worker/writan-report/test/index.test.js` (or `tests/properties/frontend.test.mjs`): assert `RETENTION_DAYS` in `worker/writan-report/src/index.js` equals `REPORT_RETENTION_DAYS` in `src/lib/renderReport.ts` and the `<N> days` retention text in `PRIVACY.md`. Runs in `ci.yml` job `workers` / `properties`. Replaces `render-reports.md:39`.
3. **Render-report `report.json` key allowlist & `.peer-*` screenshot check** (Value: High, Effort: S)
   - `tests/stress/ui/render-report.mjs`: assert `Object.keys(reportJson).sort()` equals the exact allowed metadata key list (blocking accidental path/ID/email additions) and verify `.peer-caret`/`.peer-tags` elements are excluded from capture. Runs in `ci.yml` job `frontend` (`npm run test:browser`). Replaces `render-reports.md:40`.
4. **OCR pack catalog parity across TS, Rust, and CI** (Value: High, Effort: S)
   - `tests/properties/frontend.test.mjs`: parse `TESSDATA_COMMIT` and `OCR_PACK_CATALOG` from `src/lib/ocr/catalog.ts`, `BASE_URL`/entries from `src-tauri/src/ocr.rs`, and `verify_pack` lines from `.github/workflows/ci.yml`, failing on any commit/code/size/SHA-256 mismatch. Runs in `ci.yml` job `properties`. Replaces `pdf-and-ocr.md:31-34`.
5. **Startup bundle static isolation check for PDF/OCR WASM** (Value: High, Effort: S)
   - `tests/stress/ui/bundle-loading.mjs`: read `dist/assets/index-*.js` and fail if it contains `office_pdf_wasm` or `tesseract-core`. Runs in `ci.yml` job `frontend`. Replaces `pdf-and-ocr.md:8`.
6. **Enforce `holdEngine(kind)` on every engine doc allocation** (Value: Med-High, Effort: S)
   - `src/engine/load.ts` + `tests/properties/frontend.test.mjs`: encapsulate `new (Word|Slides|Sheets)Doc` behind a helper that acquires `holdEngine(kind)` (or assert no file constructs `new *Doc(` without calling `holdEngine`). Runs in `ci.yml` job `properties`. Replaces `office-engine.md:55`.
7. **Assert `launch.ts` is the first import in `src/main.tsx`** (Value: Med, Effort: S)
   - `tests/properties/frontend.test.mjs`: assert the first `import` statement in `src/main.tsx` is `import './lib/analytics/launch'`. Runs in `ci.yml` job `properties`. Replaces `analytics.md:13`.
8. **Relative Markdown link checker** (Value: Med, Effort: S)
   - `scripts/check-docs.mjs`: fail if any relative Markdown link in `*.md` does not resolve to an existing file (and, if `docs/README.md` keeps an internals section, verify every `docs/internals/*.md` is linked). Run in `ci.yml` job `properties` (or a new `docs` job). Replaces `docs/README.md` link-validity maintenance.
9. **Guard `office-core` against layer dependencies** (Value: Low-Med, Effort: S)
   - Unit test in `crates/office-core` (runs in `ci.yml` job `engine`): assert `crates/office-core/Cargo.toml` does not depend on `office-{word,slides,sheets,engine,wasm}`. Replaces `office-compiler.md:23`.
10. **PR reminder when `events.ts` changes without `PRIVACY.md`** (Value: Low-Med, Effort: S)
    - `.github/workflows/pr-checks.yml`: check when `src/lib/analytics/events.ts` changes `Events`/`Feature` without updating `PRIVACY.md`. Replaces `analytics.md:66` (after deleting the redundant event table).

---

## 4. Surprising findings (contradictions & duplication)

1. **Contradiction — Word floating drawings & fields:** `docs/internals/office-compiler.md:133` says fields, bookmarks, and floating drawings are "Not yet" in `office-word`, while `docs/internals/office-engine.md:38` says `WordView` places floating pictures — and `crates/office-word/src/view/mod.rs:1412` (`paint_floating`) and `resolve.rs:334` (`fldChar`/`instrText`) already render/resolve them.
2. **Contradiction — "only Word's code" in `office-word-wasm`:** Both `office-compiler.md:59` and `office-engine.md:41` state opening Word loads only Word's code, but `crates/office-word/Cargo.toml:12` depends on `office-slides` (for SmartArt diagrams, `scripts/engine.mjs:75-78`).
3. **Contradiction — "Nothing binary is checked in":** `office-compiler.md:173` claims no binary files are checked in, but 17 `.docx`/`.pptx`/`.xlsx` binaries are committed under `crates/office-core/src/formats/test_data/`, `crates/office-sheets/tests/`, and `crates/office-slides/assets/themes/`.
4. **Triple duplication of `writan-report` internals:** Nearly every sentence about R2 storage, 256-bit keys, Linear `WRI` filing, links vs embedded images, 30-day (-1h) retention, SHA-256 dedup, UUID idempotency, HMAC IP rate limiting, and 5 GB / 100-per-day free-tier caps is duplicated verbatim across `docs/internals/render-reports.md:22-28`, `worker/writan-report/README.md:5-20`, and comments in `worker/writan-report/src/index.js`.
5. **Internal self-contradiction in `analytics.md`:** Line 27 lists "`choice` in `workspace.analytics` is `true`" under "All of these must hold" to send events, then line 31 explains that when `choice` is `null` outside Europe, events send immediately (`src/state/analytics.ts:139`).
6. **Stale doc index:** `docs/README.md` omits `docs/internals/analytics.md` and `docs/internals/render-reports.md`, even though both exist in `docs/internals/` and are linked from `docs/internals/development.md:98-99`.
7. **Uncross-checked duplicated constants:** Both `REPORT_RETENTION_DAYS` (`src/lib/renderReport.ts:17`) vs `RETENTION_DAYS` (`worker/writan-report/src/index.js:7`) and the 12-pack `OCR_PACK_CATALOG` (`src/lib/ocr/catalog.ts` vs `src-tauri/src/ocr.rs` vs `.github/workflows/ci.yml:313-325`) are duplicated with comments saying they must match, yet no automated test checks parity.
