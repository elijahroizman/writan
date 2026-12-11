# The office engine

Shared layout, drawing and editing engine (`crates/office-engine`) over the [office compiler](office-compiler.md). Per-format views live in `crates/office-{word,slides,sheets}`, WASM bindings in `crates/office-*-wasm`, host glue in `src/engine/`, and React editors in `src/editors/`. For shared collaboration state see [collaboration.md](collaboration.md).

## Design notes

- **Sheet size (`Writan.SheetSize`):** Excel has no sheet-size property, so `crates/office-sheets` stores inspector-set row and column counts in a hidden sheet-scoped defined name `Writan.SheetSize` holding a constant (such as `{500,52}`). Excel preserves unused names, and a constant survives sheet renames without rewriting.
- **Module lifetime (`holdEngine`):** Anything that creates WASM engine objects (`WordDoc`, `SlidesDoc`, `SheetsDoc`) must hold its format's module with `holdEngine(kind)` (`src/engine/load.ts`) until those objects are freed, so the 30-second idle reset cannot drop live memory.

## One part's history

Version history keeps whole files (`src-tauri/src/history.rs`). The history of one paragraph, slide or range (`src/components/PartHistory.tsx`, `src/lib/partHistory.ts`) reads each saved version and finds the part in it. Each format's view has a `history.rs` that does the finding, hashing and restoring:

- **Word** (`crates/office-word/src/view/history.rs`): a paragraph is found by its `w14:paraId`. A body paragraph gets an id when the document opens and when an edit makes it (`record` calls `give_new_paragraphs_ids`), so a split or pasted paragraph never shares an id and undo brings a paragraph back with its own. A new id is made from the paragraph's text and place, so shared copies agree. The writer declares `w14` on the root and lists it in `mc:Ignorable`, and picks another prefix when the file already uses `w14` for something else. `para_hash` sums up what a paragraph says without what a save can change: how runs are split, tracked-change ids, and where pictures are stored. It covers the paragraph's formatting and list too. `restore_paragraph` replaces only what differs between the two versions of the paragraph through the paste path, so tracking marks only that. It drops text the version had tracked as deleted, sets the version's formatting and list as one more change in the same undo step, and brings pictures the document no longer has from the version.
- **PowerPoint** (`crates/office-slides/src/view/history.rs`): a slide is found by its part (`ppt/slides/slide3.xml`), which `slide_id` also uses for presence. `slide_hash` replaces each picture's part name with a hash of its bytes, so a picture swapped under the same name counts as a change. `restore_slide` keeps frames that are unchanged with their markup and pictures, writes changed frames anew, and refuses a changed frame whose markup names other parts, such as a chart, SmartArt or a video. A save never gives a new slide the part name of a slide deleted in that save, so a part name always means one slide.
- **Excel** (`crates/office-sheets/src/view/history.rs`): a range is found by its sheet's name and addresses. The hash covers what's typed in each cell and its number format, not formula results. `restore_range` writes each cell's formula, value and number format from the version as one `change_cells` step, without the clipboard, so any size of range comes back whole. A shared formula whose first cell is in the range keeps working in the cells outside it, because those cells get their own formula first.

Restoring is one undo step in every format. `src/lib/partHistory.ts` keeps each version's results while the document is open, capped at 100,000 paragraph hashes and 2,000 slide or range entries a document, and drops the least recently used version past that and everything when the tab closes. A slide's or range's timeline stops at the newest version that doesn't have it, since a part name or address there may have meant something else. Who last changed a paragraph reads only as many versions as fit that cap. While a Word document is shared, `followSharedEdits` notes the paragraphs that changed around each op someone else sent (`onOthersChange` before it's applied, `onApplied` after), so who last changed a paragraph can name them for the session.

## Adding a command

1. Add the method to the format's view (e.g. `crates/office-word/src/view/commands.rs`) as one `History` step so undo works.
2. Add a variant to `Cmd` in `crates/office-<format>-wasm/src/lib.rs`.
3. Call it from the editor through `src/engine/<format>/engine.ts`.
4. Add a round-trip test in the view's `tests.rs` on a document built in code.
