# Vector PDF Export and Offline OCR

Vector PDF export lives in `crates/office-pdf`, `crates/office-pdf-wasm`, and `src/lib/pdf/`. Offline OCR and PDF-to-Word live in `src/lib/ocr/`, `src-tauri/src/ocr.rs`, `src/editors/pdf/ocr.ts`, `src/lib/pdfToDocx.ts`, and `crates/office-convert-wasm/src/{ocr,pdf}_docx.rs`.

## Constraints and viewer quirks

- **Startup bundle isolation:** Startup bundles (`dist/assets/index-*.js`) must stay free of `office_pdf_wasm` and `tesseract-core`; both load lazily inside dedicated workers.
- **Excel page slicing:** Filter paginated Excel paint items by slice Y-bounds before exporting (`src/lib/pdf/exporter.ts`); text hidden only by a PDF page clip still appears in search and copy.
- **Non-BMP extraction in PDFium:** PDFium's `FPDFText` drops non-BMP surrogate pairs during extraction, while PyMuPDF and standard readers read `/ActualText` cleanly (`crates/office-pdf/src/fonts.rs`).
- **RTL text streams:** RTL runs emit spec-faithful visual-LTR `TJ`/`Tj` streams rather than synthetic NBSP workarounds (`crates/office-pdf/src/fonts.rs`). In RTL-base paragraphs containing space-separated LTR words, PDFium geometrically reorders the LTR tokens (`2026 Hello`), whereas PyMuPDF extracts logical order (`Hello 2026`).
