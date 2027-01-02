# The Excel engine

What's particular to workbooks and CSV files. The view is in `crates/office-sheets/src/view`, and formulas are in `crates/office-sheets/src`. Read [the office engine](office-engine.md) first.

## Formulas

- **One list of functions** (`crates/office-sheets/src/functions.rs`) says how each takes its arguments, which marker it has in a file and whether it's volatile. `src/engine/sheets/functions.ts` repeats it for the formula bar, and a test compares the two.
- **What Writan can't work out keeps the file's result,** and so does every formula that reads it. The file then asks Excel to work everything out again. That goes for functions that need Microsoft's services, and for syntax that's new to Writan.
- **Results aren't part of the document.** Every copy works them out. Don't compare them or send them.

### Two kinds of formula

What someone types today works on whole ranges. A plain `<f>` in a file is from before dynamic arrays, where a range can stand for the one cell in the formula's row. The same text means two things, and Excel shows an `@` to tell them apart.

`settle` and `explicit` in `crates/office-sheets/src/formula/arrays.rs` go between the two. **Text that goes from one cell to another needs both:** read it with `typed_formula` and write it with `put_formula`.

### Results that spill

The formula is in one cell, and the ones it fills hold only values, marked `SheetCell::spilled` (`crates/office-sheets/src/spill.rs`).

- Undo, sharing and version history count a filled cell as empty (`blanked`).
- When two arrays want one cell, the one whose formula comes first in the sheet gets it, so copies agree.
- An array that reads a whole column reads as far as the column is used, not as far as the sheet goes. Otherwise its own result would make the sheet, and so itself, longer with every edit.
- One that Writan can't work out holds its values in its cell's markup, to fill the cells again after a move or an undo. That never goes in a file.

## Protection is checked in the page

The engine doesn't check what a protected sheet allows, since rows put in on one sheet have to move formulas in locked cells of another. `SheetsEngine.run` in `src/engine/sheets/engine.ts` asks before a command goes in, for people and agents alike.

**A new command that changes a sheet needs a line in `GUARDED` or `protectionRefuses`.** One that goes to the code loaded on demand needs one in `protectionStops`. Without it, the command works on a protected sheet. `pivotRefuses` is the same for commands that would write over a PivotTable's cells.

Protecting a sheet, or taking that off, clears what there was to undo. Undoing it could change what's locked.

## Rows and columns

- **A change to many rows is one step** (`CStep::Rows`), as there can be a million. Rows that end up alike share their markup.
- **A row's place isn't in its markup** when it's compared or sent. `r` and `spans` are left out.
- **Rows the file doesn't mention** can be hidden too (`zeroHeight`). An empty row that shows then has to be in the file, with a height.
- **A group isn't in the file.** Each line has a level, and `outline.rs` reads the runs. How deep they go is worked out on saving. If it were kept up to date, a row that someone else deletes would change it under an edit.
- **Right-to-left sheets** count from column A like any other. Only what's drawn is mirrored (`Grid::across` in Rust, `Geometry.left` in TypeScript).

A workbook has no property for its size, so rows and columns set in the inspector are in a hidden defined name, `Writan.SheetSize`. It holds a constant, which Excel keeps and which survives renaming a sheet.

## Names

A sheet's own name says which sheet by its place **in the file as it was opened**. Sheets move, so never compare that with where a sheet is now. `find_name` and `places` go between the two.

One made here counts from `NEW_SHEET` and follows its sheet. Whatever puts in, moves or takes out a sheet has to call `names_follow` (`names.rs`). New names reach the workbook's markup only on saving.

## Tables

Excel repairs a file where a column's name and its header cell disagree. `record_as` renames the column with every change to a header cell, whatever made it, along with the formulas, names and slicers that use it (`headers.rs`). Record changes to cells that way.

**A table grows in a change of its own,** right after the one that typed under it (`grow.rs`). So undo takes the growing back first, and a paste or typed text never depends on it.

**A total row that's further down shows at the bottom of the grid** (`Geometry.heldTotals`). It's drawn from the real cells, over its table's columns only, so what's beside the table isn't covered.

- Its place comes from `position: sticky`, so it doesn't lag behind scrolling. Never give something around it `overflow: hidden`.
- On a sheet with a total row, what belongs to one cell, such as its editor, is in a layer over the cells. Otherwise the total row would cover an editor that grows.
- While one of its cells is typed in, it stays where that began. Moving the editor to another part of the page would lose the caret and break an input method.

Table styles are only drawn, never written into cells. Excel names its built-in ones without saying what they look like, so `table_look.rs` does.

## PivotTables and slicers

Both are in the file that [loads on demand](office-engine.md#code-that-loads-on-demand), each behind one function that takes and gives JSON (`ask.rs`). So the page loads it first.

- **What a PivotTable shows is ordinary cells,** written again after each change. The change is made of ordinary steps, so undo, sharing and recovery need none of its code.
- **It's worked out from the cache's records,** not from the cells. `words.rs` is the exception. It takes the labels' words from the table, so one made in another language doesn't get English in it.
- **Its definition stays the markup it was read from.** Change that instead of making it anew, or what Writan doesn't know is lost.
- **A slicer is in several parts of the file.** Its frame is in the sheet's markup while the workbook is open, and goes back to the drawing on saving (`crates/office-core/src/formats/xlsx/frames.rs`).
- **A table's slicer has no state of its own.** What's picked is the table's filter.
- **Slicers mustn't shrink with the rows a filter hides.** `run` notes their sizes before a command and puts them back after.

`WRITAN_PIVOTS=<folder> cargo test -p office-sheets pivots_ -- --nocapture` compares Writan's results with workbooks that Excel wrote. Run it when you change how a PivotTable is worked out.

## Charts

The model says what a chart plots and how (`crates/office-core/src/model/chart.rs`). The rest of its look is only in its part.

- A changed chart is written over its old part. One with other kinds, axes or series has its plots made anew, with what fits of the old ones. **So anything you add to the model goes in both `new_space` and `replot`.**
- What's drawn is read from the part as it would be saved (`drawn_as`). That's why a chart looks the same before and after a save. Don't draw from the model alone.
- Excel lists the first pair of axes first. Nothing else says which is the second.

## Pictures, shapes and controls

- **One nobody changed** stays where the file has it. A changed one has its own markup, which names its pictures and links itself. Saving relates them again (`crates/office-core/src/formats/xlsx/shapes.rs`).
- **They're changed as slides are.** `shape_edit.rs` puts them on a slide of their own, runs PowerPoint's command and takes back what's different. To let a sheet's shapes do something new, call the slide's command there.
- **Sizes:** whatever changes rows or columns goes through `around_shapes`, or shapes that don't move with their cells change too.
- **Form controls** come from the sheet's legacy (VML) drawing, the one place where every version of Excel describes them. Excel keeps a control's place in the drawing and the sheet too, so a move is written to all three.
- **Nothing waits for the code that draws them.** The cells show first. An export does wait.

## Pages

Printing and both ways to a PDF take their pages from one place, `layoutSheet` in `src/engine/sheets/pages.ts`. What a page looks like is up to `src/lib/pdf/sheetPages.ts`, for both.

- A sheet that doesn't say its size prints at one that's easy to read, not at Excel's 100% on upright paper. The first change to its paper or scale writes down what it printed at, so nothing else moves (`src/engine/sheets/setPage.ts`).
- Fitting to pages ignores the breaks someone made in that direction, as LibreOffice does.
- What prints and what repeats are defined names of Excel's own (`_xlnm.`), so they follow the rules for names above.

## Smaller traps

- **Part of a cell's text:** each run has a font of its own that replaces all of the cell's, not only what's different.
- **Number formats:** Excel repairs a workbook with one it can't read. What's typed goes through `src/engine/sheets/formatCode.ts`, for agents too.
- **Theme colors:** Excel's tints are a hair off whole percents, so `fills.rs` rounds them.
- **Find** runs on every letter over every cell. Its fast reader (`numfmt::Reader`) has to say just what `numfmt::format` does.
- **The functions most formulas use** are kept apart from the rest in `eval.rs`. A browser optimizes a function as a whole, and every edit is slow until it has.
