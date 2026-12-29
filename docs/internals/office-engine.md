# The office engine

`crates/office-engine` lays out, draws and edits the documents that [the office compiler](office-compiler.md) reads. This page has what the formats share. What's particular to one is in [word-engine.md](word-engine.md), [slides-engine.md](slides-engine.md) and [sheets-engine.md](sheets-engine.md), and working on one document together is in [collaboration.md](collaboration.md).

Each format has a view in Rust (`crates/office-word`, `crates/office-slides`, `crates/office-sheets`), a WebAssembly crate with what the page can call (`crates/office-word-wasm` and the like), an engine object in `src/engine` and an editor in `src/editors`.

## Drawing

The engine never touches the page. It makes a display list (`crates/office-engine/src/display.rs`), and the same list becomes the page, thumbnails, the slideshow and PDFs. The app measures its text (`src/engine/host.ts`), so lines break to fit the fonts that are really there.

- **HTML is written in two places,** `crates/office-engine/src/html.rs` and `src/engine/paint.ts`. They have to match. `tests/properties/frontend.test.mjs` checks it.
- **Never refer to an element by id in that HTML.** A slide is in the page several times, and `url(#id)` finds the first, which draws nothing while its tab is hidden.
- **A picture's id may not be a picture's.** A recolored one is `recolor:<what's done>|<the picture's id>`. Whatever reads a picture's bytes by a display item's id goes through `pictureOf` (`src/engine/media.ts`).
- **A gradient is CSS.** Canvases, the layout check and PDFs read it back (`src/engine/gradient.ts`, `crates/office-pdf/src/color.rs`), but only in the forms that `fills.rs` in `office-slides` and `office-sheets` write. Teach the readers a new form too.
- **Effects are groups.** `Item::Layer` reaches the app as a `group` with extra fields. One with `tint` or `fade` is a copy of something, so code that counts what's on a slide skips it.
- **PDFs have no blur.** `src/lib/pdf/effects.ts` puts shadows and glows in as pictures.

### What web engines are slow at

- WebKit without a graphics card is slow at CSS and canvas blurs, and quick at pictures. There, the shadow of a box and of a Word page is a small PNG (`src/engine/shadows.ts`, `src/engine/word/pageShadow.ts`). The page's numbers are also in `pages.css`, so change both.
- WebKit draws every frame while a CSS animation runs, even one that rarely changes anything. Nothing that stays on screen may have an endless one. The caret blinks with a timer (`src/engine/caretBlink.ts`).

## Editing

Every change is a step, which says what it replaced and what's there now. One entry in the history is what one undo takes back. Sharing, crash recovery and undoing an agent's changes all use the same steps.

So prefer an existing kind of step to a new one. A new kind has to be sent, checked, merged with someone else's, and taken back after others changed the same thing (`Shared` in `crates/office-engine/src/collab.rs`). Most features avoid that by changing markup that already travels.

**Every copy has to come to the same document.** What a step does must not depend on fonts, on what has loaded, or on the computer it runs on.

## Colors, shapes and equations

- **Theme colors** are written as `#8FAADC@accent1+40` everywhere above the core: what it comes to, the theme's name, and the percent lighter or darker. The name counts when it's read back. Keep it, or a document stops following its theme. See `crates/office-core/src/drawing/color.rs` and `src/lib/themeColors.ts`.
- **Fills, lines and effects** are read and written for all formats by `crates/office-core/src/drawing/look.rs`. It changes only what's different, so what Writan doesn't show stays.
- **Shapes** in Word and Excel are drawn by `office-slides`. Presets, handles and the places lines attach come from ECMA-376's own table (`crates/office-engine/src/geometry.rs`).
- **Equations** in TeX and in Office's own markup become one tree, which `crates/office-math` lays out. It needs the math font, which loads only for a document that has equations. `office-math-wasm` is built apart with a smaller feature set. In one build with the others, Cargo would add `office-core` to it.

## WebAssembly memory

A module's memory never gets smaller. A large document leaves it that size until the module is dropped.

- **Hold the module.** Whatever makes a `WordDoc`, `SlidesDoc` or `SheetsDoc` calls `holdEngine(kind)` (`src/engine/load.ts`) first and lets go after freeing it. A module nobody holds for 30 seconds is replaced with a fresh one.
- **Keep what's big and brief out of the page's modules.** Older formats and passwords have workers that end a second after the last call. Pictures are unzipped straight into JavaScript's memory (`Package::read_part`).
- **The browser doesn't collect an old memory by itself,** as it sees only one small unused object. `collectMemory` in the same file prompts it. The `xlsx-close` scenario of `tests/stress/perf/bench.mjs` measures what's left (`closedMb`).

## Code that loads on demand

Every start downloads an editor's module when a recent file uses it. So what only some documents need is in a second file, for Word, PowerPoint, and Excel. `scripts/engine.mjs` splits it off after the build with Binaryen's `wasm-split`: whatever only the functions in a format's `on_demand!` list lead to. Both files run in one memory.

`crates/office-word/src/view/on_demand.rs`, `crates/office-slides/src/view/on_demand.rs`, and `crates/office-sheets/src/view/on_demand.rs` have the lists. To put code there:

1. Add a function to `on_demand!` and call it as `on_demand::name`. Call the code behind it from nowhere else, or it stays in the first file. So does a closure passed as `&dyn Fn`, with all it calls.
2. Give what it returns until the file is here, after `else`. For a drawing that's a box of the same size, so nothing moves later.
3. Have the page wait for `loadCommands` before it sends a command that needs it. Agents' tools have lists of their own in `src/collab/agents/tools.ts`, `src/collab/agents/word.ts`, and `src/collab/agents/slides.ts`.
4. For something Word or PowerPoint draws, have `needed` recognize the documents that have it. They open once the file is here, or after 8 seconds without it.
5. Name the code under `moved` in `scripts/engine.mjs`, so the build fails if it comes back. A table only that code reads can go along under `data`. Zeros are in its place until then.

**What a step does must never depend on this file.** Undo, saving and other people's changes have to work without it, or copies end up different. Only layout and drawing belong there, and commands that do nothing at all until it's here and make steps that don't need it.

### Traps with the split

- Only release builds with `wasm-opt` and `wasm-split` on `PATH` are split. Fast builds and `cargo test` have everything in one, so a mistake shows up in CI or in a release build. `WRITAN_REQUIRE_WASM_OPT=1` makes a missing tool an error.
- The split goes by function names. `checkSplit` in `scripts/wasm-tools.mjs` fails the build when a listed function is gone or moved code came back, but not when a renamed module leaves a name under `moved` or `noInline` that matches nothing.
- The two files have to be from one build. `src/engine/onDemand.ts` compares a stamp in both, since code from another build would read memory wrongly.

`noInline` also keeps rare code out of functions that run on every key. A browser optimizes a function as a whole, so its size decides how long that takes and how much memory.

## Caches

Every cache has a limit, and lets go of a document's entries when it closes. If you change what a drawing depends on, such as fonts or the theme, start a new generation instead of looking for entries to drop (`touch_all` in `crates/office-slides/src/view/mod.rs`).

## Adding a command

1. Write it as a method of the format's view, as one entry in the history. For Word, that's in `crates/office-word/src/view/commands.rs`.
2. Add it to `Cmd` in the format's WebAssembly crate. For Word, also add it to the list in the tests of `crates/office-word-wasm/src/command.rs`, with every field it can have. That file reads commands by hand, because serde's tagged enums added 110 KB.
3. Call it from `src/engine/word/engine.ts`, or the other format's.
4. In Excel, say what a protected sheet and a PivotTable make of it ([sheets-engine.md](sheets-engine.md#protection-is-checked-in-the-page)).
5. Test it on a document built in code: make the change, save, open the result and undo.

## Files with a password

A protected file is a compound file with the ordinary one encrypted inside. `crates/office-crypt-wasm` opens and writes them, in a worker. The engines never see a protected file.

A tab's `bytes` are the protected file until its password is typed, and the plain document from then on. **So whatever stores a tab's document, or edits to it, has to protect it** (`src/lib/protection.ts`):

- `protectDocument` for a whole document: saves, restored versions and recovery's snapshots.
- `sealNote` for one edit in recovery's log.
- What can't be protected isn't stored. There's no preview on Home, and sharing is refused, since a session keeps its document in a log.

A snapshot and the log on top of it need the same password. Recovery makes no copies while a password changes (`withoutCopies`), and starts over after. The password itself is never stored.

## The history of one part

Version history keeps whole files. The history of one paragraph, slide or range opens each version and looks for the part in it (`src/lib/partHistory.ts`, and `history.rs` in each view).

| Format | Found by | Watch out for |
| --- | --- | --- |
| Word | `w14:paraId` | Every new paragraph needs an id of its own. Text that's split or pasted must not share one. |
| PowerPoint | The slide's part name | A new slide never takes the name of one deleted in the same save. |
| Excel | Sheet name and address | Rows put in above move what's compared. |

- **A hash says what the part shows,** not how it's saved. How runs are split, ids of tracked changes and where pictures are stored don't count, or every save would look like a change.
- **A slide's or range's timeline stops at the newest version without it.** Before that, the same name or address may have meant something else. A paragraph's id is its own.
- **Restoring is one entry to undo.** A slide whose chart, SmartArt or video changed is refused, since its other parts wouldn't come along.
