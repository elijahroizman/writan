# The Word engine

What's particular to Word documents: pages, sections, and the markup that travels inside text. The view is in `crates/office-word/src/view`. Read [the office engine](office-engine.md) first.

## Text carries its own markup

Most of what Word has beyond text is kept as markup inside the paragraph it belongs to. Then undo, sharing, tracked changes and recovery need nothing for it. Look for a way to do the same before you add a new kind of step.

- **Drawings** are the markup of the run their anchor is in. A change to one is a change to that paragraph.
- **Text boxes** are edited as a story of their own (`StoryId::Box`), and written back into that markup after every change (`box_text.rs`).
- **Fields** are characters nothing shows, for their marks and code, with the result as text between them.
- **Content controls** in a line are two marks. One around blocks is noted in the origin of each block in it.
- **A section's settings** are in the paragraph that ends it.

Styles, sources for citations and the last section's settings aren't in any paragraph. They share one kind of step (`StyleStep`).

### Marks nothing shows

- An anchor can't be seen, so deleting the text around it must leave the drawing (`keep_floating`). Only a selection noted in `WordView::picked` means the drawing itself.
- Deleting text can take half of a field with it. Go through `with_whole_fields`.
- The caret skips marks (`past_marks`), and find reads over them.
- `mc:AlternateContent` has a drawing twice, for new and older versions of Word. A change to where it is goes into both (`places_in`). When its looks change, the older copy goes, as it wouldn't say the same.

## Sections and headers

Deleting a section break gives its text to the section after it. That section may have left its headers to the one that's gone, so every edit writes them into it first (`keep_sections`). Accepting and rejecting changes do so too.

Going into a page's header makes one if there's none. That isn't something to undo, so it's written into the steps that undo keeps as well (`give_header`).

Copies of a shared document make headers and notes in different orders. Send a story's name (`story_name`), never its index.

## Filling pages

`paginate.rs` fills pages from the units that `units.rs` hands it. Each section is one long flow, and a page is a stretch of it. Every line has one place in that flow, which drawing, clicking, find and selection all go by. That's why a table row that's cut has the rest moved down to where the next page starts (`crates/office-engine/src/cuts.rs`), rather than being two rows.

An edit starts from the last checkpoint before it, and stops once a page starts just as it did before. **Whatever a page depends on has to be in its checkpoint.** Otherwise the pages after an edit are kept when they shouldn't be. Headings that a header repeats (`STYLEREF`) are the example to follow: a header's height can depend on what's on its page.

### Lines as high as Word's

A little on every line is a line more or less on the page, and every page after it moves.

- **A line is as high as its font says, not rounded.** Browsers round a font's height to whole pixels, so Word's is measured at a large size (`wordHost` in `src/engine/host.ts`). Text is still drawn with the rounded ascent (`Metrics::drawn`), or it would be up to a pixel off its baseline.
- **Spacing of more than a single line goes under the text.** On a page's last line it doesn't have to fit (`Unit::spare`). The font's own line gap does.
- **A content control isn't there for spacing.** The paragraphs before, in and after it space as if they followed each other (`space_above` in `crates/office-engine/src/flow.rs`).

These come from comparing with files Word saved, which note where its pages started (`w:lastRenderedPageBreak`). Check a change to them the same way.

### Things that push each other

Text goes around a drawing, and the drawing is anchored to that text. So one can move the other back and forth forever. Pages are filled again with what was learned until nothing moves, and every such loop has a limit (`MOST_TRIES` and the ones beside it in `units.rs`). What still moves then stays where it was.

- Keep a limit on any new loop, and make its last answer one that doesn't cover text.
- Sections that share a page are filled one after the other. A drawing of a later one that lands on an earlier one's text makes the pages again from the start, on every edit that changes such a page.
- Headers, notes, table cells and text boxes aren't cut into pages. `settle` in `crates/office-engine/src/floats.rs` places everything in them in one go.

A text frame (`w:framePr`) is laid out as a floating table with one cell. Its first paragraph's block holds all of its text, and the others are `BlockBox::Empty`, so don't take an empty block for an empty paragraph. A drop cap isn't laid out that way.

### Rows and notes, as Word does them

- A row is cut only after a line of every cell that starts in it. One that can't split goes to the next page, and is cut only when it's taller than that.
- Footnotes go under their own column, unless the section has them across the page. Then the page is filled again with less text until its notes fit.
- Columns before a continuous section break end level. The document's last ones don't.

## Tables

The model has a cell for every column of a row. A file has none for those under a span across. What changes a table's shape works on the cells the file has (`take_apart`, then `put_together` in `crates/office-word/src/cells.rs`).

Word's format has no mark for a tracked merge with the cell before it. It's written as a deleted cell, and told from a real one by the cell before, which got that much wider in the same change (`crates/office-core/src/formats/docx/cells.rs`).

One change in the list of tracked changes can be many marks. `groups` in `crates/office-word/src/revisions.rs` puts together those that one author made at one time, and accepting or rejecting settles them all.

Which parts of a style a cell is in is worked out twice, in `cell_parts` (`resolve.rs`) and in `src/editors/docx/tableLooks.ts` for the inspector's pictures. Change both.

## What may be edited

Locked controls and restricted documents are checked the same way: the edit is made, looked at and taken back if it wasn't allowed (`refuse` in `commands.rs`). So typing, pasting, formatting and agents all follow one rule. Edits to text go through it when they're recorded (`record`). Steps that aren't edits to text have to ask `refuse_steps`.

Until the code that knows the rules has loaded, every change in a control or in a restricted document is refused. That code comes with a document that needs it.

- A control bound to data (`w:dataBinding`) lets go of it when its text changes, or Word would put the old data back.
- Putting a control in or taking it away isn't a tracked change. What fills it is.
- Exceptions for named people are kept in the file, and open nothing here.

## For screen readers

The pages are only drawn, so they're hidden from screen readers. The field that takes the keyboard (`.wp-input`) has the paragraphs around the caret instead, as real headings, lists, links and tables, and its selection follows the engine's. `reading.rs` gives the text and `src/engine/word/reading.ts` puts it there. So a screen reader treats the field like any other text, and Writan writes nothing for it to say.

- **The paragraph on each side of the caret is always there before the caret is.** Orca reads out text that's put in the field during ↑ or ↓, and misses a caret that goes from the start of one text to the start of another.
- **Elements that stay are kept,** and only what's different in a text changes. A screen reader follows the element the caret is in.
- **A line in the field is a line on the page.** Each is kept whole in a field too narrow for two words, and breaks at its own last space. WebKit takes the start of a line for the end of the one before when it breaks anywhere else.
- **The field is a copy.** Keys go to the engine, which changes the document, and then the field. What an input method or the system writes there is compared with what was there, sent to the engine, and made again.
- **WebKit needs some things done its way.** It tells a screen reader what's deleted only when the browser deletes it (`takeOut`), which can take out more than asked, so the field is checked and made again if it did. It scrolls to the field when it gets the keyboard, so use `engine.focus()`, not `focus()` (`src/lib/inPlace.ts`). It says the start of a line is the end of the one before, ahead of the space between them, so a typed letter goes where the selection is and not where the event says. On Linux it loses Orca in a table and after a picture, so there cells are paragraphs and pictures are words.
- **It has only some of the document,** so a long one costs no more than a short one. What a list says of how many items it has is how many of them are near.

Test a change with a real screen reader. A browser's accessibility tree was right in cases where Orca said the wrong thing. Orca's log (`orca --debug-file`) has all it says. Orca writes it in blocks, and some of what it says has line breaks in it.

## Where Word differs from its own documentation

- **Passwords on a restricted document:** Word hashes the older 32-bit key with the salt in front. [MS-OE376] says it comes after (`crates/office-crypt-wasm/src/restriction.rs`).
- **Art borders and table styles:** Word's files only name them. Writan draws its own art (`border_art.rs`), and has rules for the table styles (`table_looks.rs`). A table style goes into the document when it's first used, so other copies don't need that code.
- **Citations:** the rules in `crates/office-word/src/cite` were worked out from what Word writes. Don't take them from Word's style files, which are Microsoft's.
- **An index** has page numbers that aren't fields, so it's made again until they settle.

## Paragraph ids

Body paragraphs get a `w14:paraId` when a document opens, and new ones when they're made. Those in headers and notes get one when they're made, and all the rest when sharing starts. Undo, comments, agents and version history find paragraphs by them.

An id comes from the paragraph's text and place, so copies of a shared document give the same one. New paragraphs made while sharing use an id of the copy as well, since two people can type the same thing in one place.
