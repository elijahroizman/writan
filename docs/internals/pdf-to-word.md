# Converting PDFs to Word

**Edit as Word document** reads each page's layout with PDFium (`layout` in `src/editors/pdf/engine/worker.ts`) and rebuilds it as a `.docx` in `crates/office-convert-wasm/src/pdf_docx.rs`. `src/lib/pdfToDocx.ts` runs the steps in order. When every page is a scan, `src/lib/ocr/toDocx.ts` builds the document from the recognized text instead.

## What the result has to do

- **Lines stay where they were.** Each page's text breaks at the same words as in the PDF. A paragraph that comes out one line longer moves the rest of its page, so `fit_lines` spaces letters by fractions of a point rather than let a line run over. Scans flow freely, since their lines aren't in exact places.
- **Every PDF page ends in a page break**, so an error on one page can't move the next.
- **What floats can't push text.** Pictures, rules, boxes outside tables and turned text are anchored at their place on the page (`crates/office-convert-wasm/src/pdf_docx/floats.rs`).
- **Columns are real Word columns.** A stretch with other columns than the one above it becomes a section of its own (`crates/office-convert-wasm/src/pdf_docx/columns.rs`).
- **What's in one column never mixes with the next.** Gaps with running text on both sides (`of_prose`) split lines before tables are looked for. Otherwise a table takes in the text beside it, and the whole page comes apart.
- **What lies across some columns is placed**, such as a caption under a wide photo. In the text it would stop the columns beside it.

## Only what the page shows

A PDF can hold text that nobody sees: covered, cut off, see-through, or left in a field whose drawing says something else. Copying it into a Word document would reveal it, or put wrong answers in.

So the converter never trusts the file's commands. It draws the page with the words and without them, and words that change nothing are hidden (`seenIn` in the worker). Keep this for anything new that reads text from a PDF:

- Fields and notes give the words in their own drawing, not the value in the file.
- Marks whose words can't all be seen go in as a picture.
- Text nobody can see counts only when it's a scan's text layer, over a picture.
- Hidden layers are taken out before anything is read.

## Pictures and drawings

A drawing goes in without its labels, which become text boxes over it, so the words stay editable. A chart whose labels line up like a table must stay a figure, and a shaded table must stay text. Both decisions are in `layout`. If you change one, convert files of both kinds. An axis that counts up evenly from 0 marks a chart.

Every shape has to end up in some picture. One in a group that's too big or wordy for a figure is drawn behind the text. Leave it out, and it's gone from the copy without a trace.

## Tables

There are three sources, and the rules in the Word writer always run:

1. **Rules.** Drawn lines and aligned text (`find_ruled_tables` and `find_tables`).
2. **Row hints.** Tablextract suggests rows from PDFium's text and lines (`src/editors/pdf/engine/tableHints.ts`). It only settles where rows end. Text and formatting still come from PDFium.
3. **A network**, with **AI tables and formulas in PDF to Word** on in **Settings › Labs**. `best_tables` keeps the rules' reading only where it has all the same words and follows the drawn lines clearly better.

Tablextract keeps a lot of memory. It runs in a worker of its own, only on pages that may have a table, and ends before the document is written. The PDF engine closes before that step too, because writing takes the most memory.

`crates/office-convert-wasm/src/pdf_docx/look.rs` sets every table the same way, however its cells were found. Two traps:

- Word joins two tables that follow each other, so a hairline paragraph goes between them.
- Programs disagree on whether a row's height includes its border. The text's spacing fills the difference.

## Fonts

A Word document only names its fonts. `crates/office-convert-wasm/src/pdf_docx/fonts.rs` keeps fonts that come with Word and swaps any other for the closest common one, with letter spacing to match the PDF's widths. One that comes with Word is swapped too when this computer lacks it (`missingFonts`): drawn in something wider, every line would break elsewhere.

Embedding the PDF's own fonts, or training a network to redraw or pick them, isn't worth it:

- With the real fonts installed, pages of 28 public PDFs that had come apart still did. Their trouble is layout.
- By letter shapes, the rules already pick the closest of the five faces, or one about as close, for nearly every body font.
- Many fonts only allow printing and viewing, and a subset lacks the letters someone editing would type.

Condensed fonts are kept apart from the rest of their family (`textStyle` in the worker). Together, neither gets the right face or spacing.

Ligatures can lose letters or split words. PDFium doesn't know names such as `f_f_i`, so `scanFonts` reads them from the font's encoding. Ghostscript gives some ligatures only their last letter, so "The" reads as "he": the glyph's name and its width tell those. Some fonts also draw a space on top of a ligature, which the worker skips.

Some journals' fonts call signs by other letters, so a minus sign reads as `2`. `SIGNS` maps the ones seen on real pages. Add to it only from a page you've looked at.

## The two networks

Both are small, run on the person's computer, and load only when needed. One Labs switch, **AI tables and formulas in PDF to Word**, turns both on. It starts off. Without them, or without their files, conversion still works: tables come from the rules, and formulas come out as text.

**Formulas** (`src/lib/mathModel.bin`, read by `crates/office-convert-wasm/src/pdf_docx/math.rs`) load when the switch is on and a page has a math font.

- One part marks which characters are in a formula. The other writes the formula's structure by pointing at its symbols.
- It can't invent a symbol. `Grammar` lets each one be used once and holds the structure to the page: a numerator is above its line.
- What a symbol is comes from a table of TeX fonts' codes, never from the network. Math set in pictures of letters (Type 3 fonts) with no names can't be read.

**Tables** (`src/lib/tableModel.bin`, read by `crates/office-convert-wasm/src/pdf_docx/net.rs`) load when the switch is on.

- It sees where words and lines are, and how much of each word is digits, letters or capitals. It never sees the text.
- It takes 0.15 to 0.3 seconds a page on a laptop from 2017.

The networks' inputs are computed twice, in Rust and in the Python that trains them. If you change one, change the other and train again. The training code and steps are in [math-model](../../crates/office-convert-wasm/math-model/README.md) and [table-model](../../crates/office-convert-wasm/table-model/README.md).

## Measuring a change

`node scripts/compare-pdf-to-docx.mjs` converts a set of PDFs, draws the PDF and the Word pages, and reports how alike they look, how much text survived, whether page counts match, and the time. `--ai` turns the networks on, `--pdf <file>` adds your own, and `--save <folder>` keeps the pictures. It needs a build made with `VITE_TEST_HOOKS=1`.

Averages hide a page that comes apart, and one extra page moves all those after it. Also convert pages on their own and count those that run over.

Run it before and after, and look at the pictures: a better score on one kind of table often costs another. `tests/stress/ui/pdf-to-word.mjs` checks conversion in the app.
