# The office engine

Shared layout, drawing and editing engine (`crates/office-engine`) over the [office compiler](office-compiler.md). Per-format views live in `crates/office-{word,slides,sheets}`, WASM bindings in `crates/office-*-wasm`, host glue in `src/engine/`, and React editors in `src/editors/`. For shared collaboration state see [collaboration.md](collaboration.md).

## Design notes

- **Math (`crates/office-math`):** TeX (`tex.rs`, with `symbols.rs` and `mhchem.rs`) and Office Math (`omml.rs`, gated behind the `omml-read` feature so `office-math-wasm` and `office-slides` skip `office-core`) read into one tree (`node.rs`), which `layout.rs` lays out into a single primitive buffer with the OpenType MATH table's constants, variants and assemblies from Latin Modern Math (`src/engine/fonts/math`). `font.rs` stores glyph metrics and packed `u8`/`i16` outlines in a flat-indexed cache with ASCII fast paths. `render.rs` caches translation-invariant relative SVG path bytes per `(gid, scale)` and blits them into path items marked `ink` in Word and slides (so dark pages map them as text), or standalone SVG for Markdown and the equation editor (`crates/office-math-wasm`). The font loads only for documents with equations: an engine asks for it with `mathFontWanted()` and lays out again when `src/math/mathFont.ts` sends it, and until then Word shows an equation as linear text. Layout is linear in size, so each equation is laid out once at 100 px and scaled (`office-word/src/view/math.rs`), with bounded caches cleared when a document or Markdown view closes.

- **Sheet size (`Writan.SheetSize`):** Excel has no sheet-size property, so `crates/office-sheets` stores inspector-set row and column counts in a hidden sheet-scoped defined name `Writan.SheetSize` holding a constant (such as `{500,52}`). Excel preserves unused names, and a constant survives sheet renames without rewriting.
- **Module lifetime (`holdEngine`):** Anything that creates WASM engine objects (`WordDoc`, `SlidesDoc`, `SheetsDoc`) must hold its format's module with `holdEngine(kind)` (`src/engine/load.ts`) until those objects are freed, so the 30-second idle reset cannot drop live memory.

## Adding a command

1. Add the method to the format's view (e.g. `crates/office-word/src/view/commands.rs`) as one `History` step so undo works.
2. Add a variant to `Cmd` in `crates/office-<format>-wasm/src/lib.rs`.
3. Call it from the editor through `src/engine/<format>/engine.ts`.
4. Add a round-trip test in the view's `tests.rs` on a document built in code.
