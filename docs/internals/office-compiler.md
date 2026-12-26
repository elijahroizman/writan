# The office compiler

Replaces separate JS Office parsers with one Rust library (`crates/office-core`), with layout, rendering and editing above it in the [office engine](office-engine.md).

## Goals

- **Model shared concepts once** across Word, PowerPoint, Excel and CSV (rich text, tables, sheets, themes, colors, pictures, hyperlinks).
- **Lossless round trips:** preserve untouched OPC parts byte for byte and unknown XML in place (`Raw` nodes and `Origin` metadata).
- **Keep layout, rendering and UI out of `office-core`** — those belong in [office-engine.md](office-engine.md).
- **Single positioned-object and theme/OPC model:** use one flat `Frame` type for positioned objects across formats, one theme/color resolver (`drawing`), and one OPC package layer (`opc`).

## The model

See `crates/office-core/src/model/mod.rs` for `Document`, `Body`, `Raw` and `Origin`, `crates/office-core/src/layer.rs` for the `Layer` trait, and `crates/Cargo.toml` for the workspace crates.

## Older formats and other apps'

The core reads only the current formats. Everything else is converted to one of them first, in a worker and a WebAssembly module of its own that nothing loads until such a file is opened (`src/engine/import/`):

- `crates/office-ppt-wasm` converts `.ppt`, and `crates/office-import-wasm` converts `.doc`, `.rtf`, `.odt`, `.xls`, `.xlsb`, `.ods` and `.odp`. Both write whole new files, not the core's model, so what they can carry over isn't limited by what Writan edits.
- `crates/office-legacy` is what they share: the drawing records old Office files have in common, written as DrawingML, and the package writer.
- Word documents go through one model (`office-import-wasm/src/word/model.rs`), and workbooks through another, so each reader only has to fill it in. `odf/` reads OpenDocument's packages and styles for all three kinds.
- A file is known by what's in it (`src/engine/import/format.ts`), and saved beside the original under a name no file has (`freeName` in `src/state/workspace.ts`).
- Nothing in these files is trusted. A length is checked before it's used, nesting and counts have limits, and a damaged file gives what can be read or a message.

`tests/stress/convert/score.py` says how close conversions come: LibreOffice draws the original and the converted file, and it compares their words, page counts and pages. Give it a folder of real files, such as the test data of Apache POI and LibreOffice.

## Known gaps in the core

- **Big workbooks:** read and written a row at a time (`xml::stream`, `formats/xlsx`), skipping untouched sheets on save. Plain cells, Excel's row attributes and the shared string table's existing entries never become XML trees; a cell the model can't hold whole (a rich inline string, a shared formula) still does.
- **Excel phonetic guides (`rPh`):** preserved on unchanged strings, dropped when a string's text is edited.
- **Word runs and hyperlinks:** runs split by a page break write back as separate runs; edited hyperlinks keep their original wrapper, while new ones default to `w:history="1"`.
- **Characters XML can't hold:** control characters other than tab and line breaks are dropped in Word and PowerPoint text; Excel preserves them with `_xHHHH_`.
- **Cross-format conversion:** slides use estimated text heights (the core does no layout), and numbers in converted sheets show without number formats unless the Excel layer formats them.
