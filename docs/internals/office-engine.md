# The office engine

Shared layout, drawing and editing engine (`crates/office-engine`) over the [office compiler](office-compiler.md). Per-format views live in `crates/office-{word,slides,sheets}`, WASM bindings in `crates/office-*-wasm`, host glue in `src/engine/`, and React editors in `src/editors/`. For shared collaboration state see [collaboration.md](collaboration.md).

## Design notes

- **Sheet size (`Writan.SheetSize`):** Excel has no sheet-size property, so `crates/office-sheets` stores inspector-set row and column counts in a hidden sheet-scoped defined name `Writan.SheetSize` holding a constant (such as `{500,52}`). Excel preserves unused names, and a constant survives sheet renames without rewriting.
- **Module lifetime (`holdEngine`):** Anything that creates WASM engine objects (`WordDoc`, `SlidesDoc`, `SheetsDoc`) must hold its format's module with `holdEngine(kind)` (`src/engine/load.ts`) until those objects are freed, so the 30-second idle reset cannot drop live memory.

## Adding a command

1. Add the method to the format's view (e.g. `crates/office-word/src/view/commands.rs`) as one `History` step so undo works.
2. Add a variant to `Cmd` in `crates/office-<format>-wasm/src/lib.rs`.
3. Call it from the editor through `src/engine/<format>/engine.ts`.
4. Add a round-trip test in the view's `tests.rs` on a document built in code.
