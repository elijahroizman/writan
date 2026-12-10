# Vector PDF Export and Offline OCR

Vector PDF export lives in `crates/office-pdf`, `crates/office-pdf-wasm`, and `src/lib/pdf/`. Offline OCR and PDF-to-Word live in `src/lib/ocr/`, `src-tauri/src/ocr.rs`, `src/editors/pdf/ocr.ts`, `src/lib/pdfToDocx.ts`, and `crates/office-convert-wasm/src/{ocr,pdf}_docx.rs`.

## Constraints and viewer quirks

- **Startup bundle isolation:** Startup bundles (`dist/assets/index-*.js`) must stay free of `office_pdf_wasm` and `tesseract-core`; both load lazily inside dedicated workers.
- **Excel page slicing:** Filter paginated Excel paint items by slice Y-bounds before exporting (`src/lib/pdf/exporter.ts`); text hidden only by a PDF page clip still appears in search and copy.
- **Non-BMP extraction in PDFium:** PDFium's `FPDFText` drops non-BMP surrogate pairs during extraction, while PyMuPDF and standard readers read `/ActualText` cleanly (`crates/office-pdf/src/fonts.rs`). The viewer reads them back: `withPageObjects` in `src/editors/pdf/engine/worker.ts` takes a text object's `/ActualText` through `FPDFPageObjMark_GetParamBlobValue` (the string form decodes UTF-16 as UTF-8 and loses bytes), puts its characters in place of the object's own, and search uses the page's reading-order text there.
- **RTL text streams:** RTL runs emit spec-faithful visual-LTR `TJ`/`Tj` streams rather than synthetic NBSP workarounds (`crates/office-pdf/src/fonts.rs`). In RTL-base paragraphs containing space-separated LTR words, PDFium geometrically reorders the LTR tokens (`2026 Hello`), whereas PyMuPDF extracts logical order (`Hello 2026`). The viewer doesn't use PDFium's order: it reads a mixed line's runs in the order the content stream draws them (one text object each), and a line drawn as one object by the bidirectional algorithm's levels. Pages with right-to-left text are searched in that order too.

## Selecting text in PDFs

The viewer selects, copies, highlights and searches from one model of each page's text, `src/editors/pdf/text/model.ts`, built from the glyph positions PDFium gives (`glyphs` in the worker) and any words recognized on a scan. The browser's own selection isn't used, and the pages hold no positioned text.

- **Lines.** Glyphs on one baseline join into a line. A new line starts where PDFium starts one, unless the next glyph goes on from the last one (a superscript drawn on its own). A gap wider than 1.2 line heights splits a line, so two columns or table cells don't run together.
- **Reading order.** Lines are cut into columns and bands (an XY cut): a gap down a whole region with running text on both sides makes columns, otherwise the widest gaps across it make bands. A table's columns of short cells are read row by row. Lines turned another way than most of the page (a stamp in the margin, an axis label) come after the page's main text.
- **Hit testing** walks the same tree, so a point beside a short line goes to that line, not to the next column.
- **Positions.** A caret is a page and a position in that page's reading order. Search matches and recognized words carry glyph ids (PDFium's character index, or `OCR_BASE` plus the place in the recognized text), which map to positions.
- **Copy** joins the lines of a paragraph with spaces, drops a hyphen PDFium marks as breaking a word at a line's end, and joins a sentence that runs on into the next column or page.
- **Highlights** are `/Highlight` annotations with one quad per line, around the selected glyphs' loose boxes. Quads are written top-left, top-right, bottom-left, bottom-right as the text reads, so other readers draw them on turned pages too.

`tests/stress/ui/pdf-selection.mjs` drives these in the app, and `tests/properties/frontend.test.mjs` checks the model.
