# Reading and writing Office files

`crates/office-core` reads Word, PowerPoint, Excel and CSV files into one model and writes them back. It works on bytes: no file system, no layout, no interface. Layout and editing are in [the office engine](office-engine.md).

What only one format has (styles, templates, formulas) belongs in that format's crate, which plugs in through `crates/office-core/src/layer.rs`. The core never depends on it.

## The model

The model (`crates/office-core/src/model/mod.rs`) holds what Writan understands. Everything else in a file has to survive a save:

- **A part nobody changed** is copied into the new zip still compressed, so it stays the same byte for byte. Sheets and slides are compared with a fingerprint taken when they were read.
- **A node's origin** (`Origin`) is the markup it was read from, without what the model holds. The writer starts from it, so unknown attributes and elements stay.
- **A whole object Writan can't model** stays as a `Raw` node.

Two nodes with different origins still compare equal, and the model's JSON leaves origins out. To compare or send them, use `crates/office-core/src/model/wire.rs` and `same` in `crates/office-engine/src/merge.rs`. A change that's only in an origin, such as a picture's crop, is lost otherwise.

### Origins go by their place

A change that's sent to another copy, or kept for crash recovery, doesn't repeat an origin it replaced. It names it by its place among the origins of the old content (`{"r": 3}`). Whoever applies the change counts through their own copy.

So **never change which nodes have an origin when a file is read**, even for one that says nothing. Edits from a recovery file, or from someone on another version of Writan, would pick up the wrong markup. That's why Excel cells whose origin is empty in all but name still have one (`compact_origin` in `crates/office-core/src/formats/xlsx/read.rs`).

Those cells also share one origin between them. Don't look for a cell's address, style or value there.

### Markup that no file has

Some things live in an origin or in the text as elements of Writan's own, so that undo, sharing and recovery carry them without code for each:

- a sheet's comments, header pictures, and slicer and timeline frames
- the end of a content control in Word (`w:sdtEnd`), and each control's key
- a pasted picture's `media:<id>` where a relationship's id would be

The writer has to turn all of it back into what Office expects. What's read after a save must also say what memory said before it, or edits made since don't fit the saved file. So a header picture's id comes from its bytes, and its drawing always gets the same relationship id. What only saving can know, such as a sheet's `dimension`, is left out of the comparison (`by_saving` in `crates/office-sheets/src/view/collab.rs`).

## What files say another way

Some of what's in memory isn't what Office accepts in a file. The writer puts it right, also in files that Writan saved before it knew better.

| In memory | In the file | Otherwise |
| --- | --- | --- |
| `[@Amount]` in a table's formula | `Table1[[#This Row],[Amount]]` | Excel can't read the formula |
| `IFNA`, `LAMBDA` and other newer functions, in cells, names, rules and table totals | `_xlfn.IFNA`, with `_xlpm.` for a `LAMBDA`'s parameters | `#NAME?` |
| Lists of slicers in the order they were made | A PivotTable's before a table's | Excel repairs the file and drops the table's slicers |
| A slide's transition or animations before its content | Schema order | PowerPoint repairs the file |
| High ids for notes made while sharing, so two copies never pick the same | Renumbered from 1 | Word calls the file damaged above 32,767 |
| Tracked changes that share an id | An id each | Word wants each to have its own |
| A shape or table with an equation | Wrapped in `mc:AlternateContent` | PowerPoint won't open it |
| A new document | `compatibilityMode` 15 | Word opens it in Compatibility Mode |

When you add a repair:

- **Do it while writing, not while reading.** Recovery puts kept edits on top of the file as it was. If opening already changes the document, they no longer fit.
- **Make sure the writer gets there.** It skips parts nobody changed, and skips a layer's `before_write` when `needs_before_write` says no. Both checks have to recognize an old file that needs the repair.
- **Mind what recovery compares with.** Renumbered notes don't match the copy still in memory, so Word keeps whole documents instead of edits until the two agree (`recovery_start` in `crates/office-word/src/view/collab.rs`).
- **Leave other apps' files alone.** Only a document that Writan made gets a compatibility mode. Another app's file keeps the layout it asks for.

`fits_office` in `crates/office-engine/src/testing.rs` checks a saved file with Microsoft's Open XML SDK. It knows the schema, not all of Office's own rules: it accepts slicer lists in the wrong order. See [testing](testing.md#microsofts-validator).

## Macro files, templates and slide shows

`.docm`, `.potx` and the like are the same formats with another content type on the main part. Office refuses a file whose content type and extension disagree. The writers keep the type a file came with, and `src/lib/officeTypes.ts` changes it when someone saves under another extension. Macros are a part like any other. Writan never runs them.

## Limits of the core

- **Big workbooks** are read and written a row at a time (`crates/office-core/src/xml/stream.rs`). Don't build an XML tree of a whole sheet.
- **One XML part** may be 128 MB unpacked, and a whole file 4 GB. XML grows a lot as a tree, so it has the lower limit.
- **Phonetic guides** in Excel stay on text nobody edited, and go when it's edited.
- **Control characters** that XML can't hold are dropped in Word and PowerPoint. Excel has an escape for them (`_x000D_`), so they stay there.

## Older formats and other apps'

The core reads only the current formats. Everything else is converted to one of them first, in a worker that ends right after (`src/engine/import/client.ts`):

- `crates/office-ppt-wasm` converts `.ppt`, and `crates/office-import-wasm` converts `.doc`, `.rtf`, `.odt`, `.xls`, `.xlsb`, `.ods` and `.odp`.
- `crates/office-legacy` has what they share.

The converters write whole new files rather than the core's model, so they can carry over more than Writan can edit.

A file is known by what's in it, not by its extension (`src/engine/import/format.ts`). The original is never written over: the first save goes beside it, under a name no file has (`freeName` in `src/state/workspace.ts`).

Treat these files as hostile. Check every length before using it, and limit nesting and counts. A damaged file gives what can be read, or a message.

To see whether a change makes conversions better, run `tests/stress/convert/score.py` on a folder of real files, such as the test files of Apache POI and LibreOffice. It compares LibreOffice's drawing of the original with that of the converted file.
