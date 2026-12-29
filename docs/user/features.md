# What each editor can do

Every file opens as a tab across the top. Each kind of document gets its own sidebar on the left and an inspector on the right; ⌘\ and ⌥⌘\ hide them, and **Settings › Sidebars** reorders or hides each type's inspector blocks. The inspector starts with the blocks people use most; right-click it to show or hide any of them, such as **Page**, **Check** or **Page setup**.

| Type | Left sidebar | Inspector (right) |
| --- | --- | --- |
| Word | Heading outline, page and word count | Style, and [styles of your own](#styles-in-word); font, size, bold/italic/small caps/…, color, highlight, letter spacing, alignment, lists, [multilevel lists](#multilevel-lists-in-word) and numbered headings, line spacing, indents and space around paragraphs, [borders, shading and tab stops](#borders-shading-and-tab-stops-in-word), and keeping paragraphs together on a page; insert table, image, link, [shape or text box](#pictures-and-shapes-in-word), page break or [section break](#sections-and-columns-in-word); footnotes, endnotes, tables of contents, [captions, cross-references and bookmarks](#captions-and-cross-references-in-word), [indexes](#indexes-in-word), and [citations and bibliographies](#citations-and-bibliographies-in-word); header and footer with page numbers, [others for the first page and even pages](#headers-and-footers-in-word) included; [watermarks](#watermarks-in-word); comments with replies (rest the pointer on commented text to read one); ⌘-click a link to open it; image size and crop; text boxes, shapes and floating pictures: drag one to move it, drag its handles to size or turn it, nudge it with the arrow keys, cut, copy or delete it, click its text to edit it, and change [its look and how text goes around it](#pictures-and-shapes-in-word); table rows, columns, [merged cells, column widths and repeated header rows](#tables-in-word), shading, borders and [styles](#table-styles-in-word); page size and orientation (US Letter or A4 for new documents, by region), margins and [columns](#sections-and-columns-in-word), for the whole document, one section or the selected text; track changes: insertions underlined and deletions struck through in each author's color, a bar beside changed lines, shown or hidden, edits recorded as tracked changes Word reads (turn on in the inspector or the command palette), and each change accepted or rejected, or all of them; footnotes and endnotes, numbered in the order of the text and edited in place; LaTeX math; a linked range or chart from Excel |
| PowerPoint | Slide thumbnails (drag to reorder, shift- or ⌘-click to pick several, right-click for more), in [sections](#sections); speaker notes under the slide | Insert text boxes, [shapes](#shapes), tables, images, video links and slides; text formatting for one object or several; [tables](#tables-on-slides) and their styles; [fills, lines and effects](#fills-lines-and-effects); position, size, rotation, flip and layer order; crop; group and ungroup; links; align to each other or to the slide; slide layout; transitions; [slide size](#slide-size); [slide numbers, dates and footers](#slide-numbers-dates-and-footers); [layouts, masters and theme colors and fonts](#layouts-and-masters); [backgrounds](#backgrounds); nine design themes under **Design › Theme**; LaTeX math; [charts](#powerpoint-charts); [comments](#comments-on-slides); [animations](#animations) and motion paths; a linked range or chart from Excel; Present, with [presenter view](#presenter-view) |
| Excel | Sheets (add, rename, reorder, hide, show, delete) | Formula bar; typing `=` lists functions and shows what each takes, and clicking or dragging over cells puts their references in the formula (on other sheets too), Shift-click stretches the last one to a range and ⌘-click (Ctrl-click on Windows and Linux) adds another; Excel's functions, with LET and LAMBDA, and formulas such as `=SORT(A2:A50)` or `=A1:A9*2` that fill as many cells as they need and show `#SPILL!` when something is in the way; drag the selection's corner fill handle in any direction to autofill numbers, dates, times, weekdays, months, quarters, ordinals, numbered labels, patterns and shifted formulas, or double-click the handle to fill down beside an adjacent column; [charts](#charts-in-workbooks) made from the selected cells, moved and resized by dragging, with type, stacking, title, cells, colors and legend in the inspector; number format, font, size, bold/italic/underline/strikethrough, color, fill, alignment, wrap, borders; bold words, footnote marks and other formatting on part of a cell show and stay when its text is edited, though Writan formats only whole cells; insert and delete rows and columns, or hide them and show them again (right-click their headings, or **Rows and columns** in the inspector); group rows or columns to fold them away with the button beside their headings, one group inside another up to seven deep, with the totals above or below, left or right; make, change and refresh [PivotTables](#pivottables); [sparklines](#sparklines); pick what a table or a PivotTable shows with [slicers and timelines](#slicers-and-timelines); merge cells; sort rows by one column or several (**Sort and filter** in the inspector), with the header row kept on top; filter a list or a table by its values or by a condition, from the button on each header cell (or ⌥↓, Alt+↓ on Windows and Linux), after which copying, formatting, filling, clearing and deleting leave the hidden rows alone; conditional formatting (comparisons, text, blanks, duplicates, top and bottom, averages, formulas, color scales and data bars) added, changed and deleted in the inspector; sparklines (line, column and win/loss) show in their cells; data validation (lists with a drop-down arrow, whole numbers, decimals, dates, text length and formulas, with a message and an error alert); [comments and notes](#comments-in-workbooks) and [links](#links-in-workbooks) on cells; turn cells into a table with **Make table**, its first row as headers, and rename it, which renames it in every formula that uses it; copy and paste cells with their formats, merged cells, sparklines, conditional formatting and data validation, or only their values (**Paste values** when you right-click, or ⇧⌘V), and a copied block repeats to fill a larger selection; ⌘ and an arrow key goes to the edge of the data; the average, count and sum of the selected cells show under the grid; drag a column or row edge to resize, or double-click a column's edge to fit it to its contents; format whole columns and rows, which new cells in them take on; **Page setup** in the inspector: paper and direction, scale or fit to pages, margins, print area, rows and columns to repeat, page breaks at the selected cell, headers and footers with formatted text and pictures, gridlines, headings, centering, page order, black and white, draft quality, and how comments and errors print; dotted lines show where pages end once you've printed or changed the page setup (**Page breaks** hides them); freeze panes to keep the rows above and the columns left of the selected cell in view, or the top row or first column (**Rows and columns** in the inspector, or right-click a cell); set how many rows and columns a sheet has in the inspector (saved in the file); pinch or ⌘+ and ⌘− to zoom. CSV files open as one sheet and save as CSV. Amounts, dates and TRUE or FALSE open as numbers, dates and true or false, read as typing them would read them: `-62.30`, `$1,250.00`, `12.50 $`, `12%`, `3/15/2026`, and in a semicolon file from Europe `1.240,00 €`, `1 240,00` and `15.03.2026`. IDs that look like numbers, such as ZIP codes with a leading zero, card numbers and phone numbers with a country code, stay text. Unicode, Western European (Windows-1252) and Japanese (Shift-JIS) files open readable and save in the same encoding, or as Unicode if you type something it can't hold. If letters look wrong, pick another under **Text encoding** in the inspector. Saving writes every field you didn't change as the file had it, and dates as dates, including a formula's such as `=A2+30`. A formula that adds days to a date, or uses DATE, TODAY or EOMONTH, shows a date |
| PDF | Page thumbnails (drag to reorder) or the PDF's outline | Edit as a Word document; select text in reading order, across columns and onto the next page, and copy it without the line breaks; highlight, add text, draw, place images; sign with saved signatures and initials, add the date, a check mark or a cross; fill forms (how many fields are filled, jump to the next empty one); read comments and notes; open or save attached files; show and hide layers; save a flattened copy; rotate, move, duplicate, delete and extract pages, and insert pages from one or more PDFs at once, in the order picked (an inserted form keeps its own fields, even when another form in the file uses the same field names); document info |
| Markdown | Heading outline | Hidden by default. Read / Edit with preview / Edit source switch at the bottom (⌘E). Read doesn't take typing, so switch to an Edit view to change the note. Switching keeps the part you're reading in view. Front matter, such as an Agent Skill's name and description, shows as a table |
| Text | None | None |

### Macros, templates and slide shows

Besides `.docx`, `.pptx` and `.xlsx`, Writan opens macro-enabled files (`.docm`, `.pptm`, `.xlsm`), templates (`.dotx`, `.potx`, `.xltx`, and `.dotm`, `.potm`, `.xltm` with macros) and slide shows (`.ppsx`, `.ppsm`). Saving keeps the file's own type.

- **Macros never run in Writan.** Saving keeps them unchanged, so they still work in Office. **Save As** offers a file with macros only the types that can hold them.
- **A template opens as a new document**, as in Office. The first save asks where to put it, and the template stays as it was. To change a template, open it, make the changes, pick **Save As** and save over it.
- **A slide show opens for editing**, like a presentation.

### Older files, and files from other apps

Writan opens these by converting them, on your computer, to the format Office uses now:

| File | Opens as |
| --- | --- |
| Word 97–2003 `.doc`, Rich Text `.rtf`, OpenDocument `.odt` | `.docx` |
| Excel 97–2003 `.xls`, Excel binary `.xlsb`, OpenDocument `.ods` | `.xlsx` |
| PowerPoint 97–2003 `.ppt`, OpenDocument `.odp` | `.pptx` |

Opening one only shows it: nothing is written. Edit it and Writan saves a new file with the same name in the same folder, `Report.docx` beside `Report.doc`, without asking. The original stays as it was. If there's a `Report.docx` already, yours is `Report 2.docx`. If the folder can't be written to, saving asks for another place. The document's footer says which file it came from, and [what's left out](limitations.md) is listed with the other limits.

### Files with a password

**Password…** in the command palette (⌘K) gives a Word, PowerPoint or Excel file a password, or changes or removes the one it has. That saves the file, encrypted the way Office does it, and Office asks for the same password. If you forget it, nobody can open the file. When a file gets its first password, Writan offers to delete the versions it kept from before, which don't have one.

A `.docx`, `.pptx` or `.xlsx` protected with a password asks for it when it opens, and so do the macro-enabled files, templates and slide shows of the same apps. Saving keeps the password, also with **Save As** and autosave. The copies in its version history are protected with it too, and so is what crash recovery keeps of your unsaved changes: after a crash, type the password and they're back.

Home shows no picture of such a file. It can't be shared or opened to AI agents, because Writan would have to keep a copy without the password on your computer. **Convert File…** and **Export as PDF** make files without a password.

## Find and replace

⌘F finds text in the document in front of you. ⌃H (Ctrl+H on Windows and Linux) opens find with a **Replace with** field, or click the arrow at the left of the find box. **Replace** changes the highlighted match and moves to the next; **All** (⌘↩) changes every one. This works in Word documents, PowerPoint presentations, Excel workbooks, CSV files, Markdown and text files. PDFs can be searched but not replaced.

In Word, typing `- `, `* `, `1. ` or `1) ` at the start of a paragraph starts a bulleted or numbered list. ⌘Z takes it back.

**Indents and spacing** in the inspector (right-click the inspector to show it) sets a Word paragraph's indents, like Word's Paragraph dialog: from the left and right margins, and a special one for the first line (**First line**) or for every line after it (**Hanging**, for a list of works cited). **Before** and **After** set the space around it. The fields show what the paragraph gets from its style or list, and stay empty where the selected paragraphs differ.

**Contents** in a Word document's inspector, or **Insert table of contents** in the command palette, puts in a table of contents of the headings 1 to 3, with links and page numbers, that Word can update too. ⌘-click an entry (Ctrl-click on Windows and Linux) to go to its heading. Right-click a table of contents or of figures to update it, update only its page numbers, or remove it, and an index or a bibliography to update or remove it. As in Word, a table changes only when you update it, not while you type, save or make a PDF.

**Update fields**, under **References** in the inspector, brings the whole document up to date after headings, clauses or pages move: tables of contents and of figures, indexes, citations and bibliographies, caption numbers, and cross-references, in the text, headers, footers, notes and text boxes. An entry whose heading says the same keeps any formatting it was given. It's one change, which undo takes back. With **Track changes** on, new caption numbers and cross-references are tracked, and tables of contents and indexes aren't. A reference to something that's gone keeps its old text, and Writan says so and selects the first one.

**Footnote** in a Word document's inspector, or **Insert footnote** in the command palette, puts a footnote after the caret or the selected text. Type its text at the foot of the page, then press Esc to go back to where you were. Delete the number in the text to delete the footnote. **Endnote** does the same with notes at the end of the document. Text you copy takes its footnotes along, into another document too.

A new table in a Word document starts in the font and size of the text around it, and a new header or footer in the ones most of the text has.

## Alt text

Select a picture, shape, chart, table or group and describe it under **Alt text** in the sidebar, for people who can't see it. Turn on **Decorative** for something that's only there for its looks, so screen readers pass over it. In Word that works for pictures and anything drawn, in PowerPoint for everything on a slide, and in Excel for charts. A table in Word or Excel has it too: put the cursor in one of its cells. (Only PowerPoint's can be decorative.) Alt text from Office shows there, and Office shows Writan's, as the description where it has a title too.

## Format painter

Select something whose formatting you like and click the brush in the sidebar (under **Text** in Word and PowerPoint, and **Cells** in Excel), then select what should look the same. Double-click the brush to keep painting until you click it again or press Esc. ⌥⌘C and ⌥⌘V (Ctrl+Alt+C and Ctrl+Alt+V on Windows and Linux) copy and paste formatting without the brush, as often as you like. Both work between documents of the same kind, and each time is one change to undo.

- **Word:** with the caret in a paragraph, or a whole paragraph selected, its formatting, style and list go along with how its text looks. Part of a paragraph copies only how the text looks. Clicking a word gives it the text's look and its paragraph the paragraph's, and dragging over part of a paragraph changes only that text. In a table, the cell's shading, borders, margins and alignment go along too, with what the table's style gives it, unless you select only part of its text. A drawing gives others its fill, line and effects, and a picture its line and effects. With **Track changes** on, what changes in text, paragraphs and cells is tracked.
- **Excel:** cells take the number format, font, fill, borders and alignment of the ones you copied, with their merged cells and conditional formatting. As in Excel, cells that weren't merged take merged ones apart, and what's under merged cells stays. A block repeats over a selection it fits a whole number of times. Whole columns and rows take their width or height along.
- **PowerPoint:** a shape gives others its fill, outline, effects and text formatting. Drag on the slide to paint everything inside. A table gives another its style and its cells' fills, borders and text formatting. Copied from text being edited, only the text's formatting goes along, onto the word you click or what you drag over, and in a table the cell's look with it.

## Styles in Word

The **Style** list at the top of a Word document's inspector puts the selected paragraphs in a style. **⋯** beside it makes and changes styles:

- **New style…** starts with the selection's look and puts the selection in the new style. Pick **Paragraph** for whole paragraphs, or **Text** for words, whose style goes over their paragraph's. A style made in a list takes its bullets or numbers along. A style takes everything you don't change from the one it's based on.
- **Edit style…** changes the selection's style, one of Word's own too, and with it everything in that style.
- **Update to match selection** gives the style the selection's look, and the list it's in.
- **Delete style** is for styles someone made. Their paragraphs go back to Normal.

Undo takes each of these back. While a document is shared, two people can change one style at the same moment, and both changes count unless they're to the same setting. As in Word, Track Changes doesn't track changes to a style.

## Multilevel lists in Word

The **Multilevel list** button in a Word document's inspector numbers the selected paragraphs by their levels, such as 1., 1.1. and 1.1.1., or Article I and Section 1.01. **Increase indent** and **Decrease indent** move a paragraph between levels. In a list, picking another kind changes the whole list.

**1 Heading 1, 1.1 Heading 2** numbers a document's headings, so every heading gets its number from its style.

**New list…**, or **Edit list…** in a list, sets each of the nine levels: its kind of number or bullet, the text before and after it, where it starts, whether it includes the levels above, the number's font, size and color, and where the number and the text stand. **Picture** uses a picture of yours as the bullet. **For style** numbers every paragraph in a style at that level. As in Word, Track Changes doesn't track how a list is numbered.

Give the levels a name under **Name as a list style**, and the button's menu offers them for other paragraphs. Changing them in one place changes every list in that style. Clear the name to stop it being a style.

In a numbered list the menu also has **Restart at 1**, **Set number…** to go on from any number, and **Continue previous list**.

## Tables in Word

Drag over a table's cells to select them, or hold Shift and press the arrow keys. **Table** in the inspector then has:

- **Merge cells**, which makes the selected cells one with all their text.
- **Split cell**, which cuts a cell into the rows and columns you pick. A merged cell goes back to the cells it was made of when you pick as many as it covers.
- **Column width**, in inches, for the selected columns. You can also drag the line between two columns. Hold Shift as you drag to leave the next column as it is and change the table's width instead, and double-click the line to fit the column to its text.
- Buttons that make columns the same width, fit them to their text, or make the table as wide as the page's text.
- **Repeat header row on each page**, for a table that goes on for pages. To repeat more rows than the first, select them, starting with the first.

Delete empties the selected cells. Backspace does too, unless the whole table is selected, which it deletes.

With **Track changes** on, columns put in or taken out, merged and split cells, widths and header rows are tracked, and each is one change to accept or reject. Until then the cells it's about are shaded, as in Word: blue for new ones, pink for deleted ones and yellow for merged ones.

## Sections and columns in Word

A section is a part of a document with its own paper, margins, columns, headers and footers. **Section break** under **Insert** starts one at the caret, on a new page, the same page, or the next even or odd page.

**Page** in the inspector says which section the caret is in. **Apply to** picks what its settings change:

- **This section**.
- **Whole document**.
- **Selected text**, which gets a section of its own. Select a wide table and pick **Landscape** to turn only its page, or select some paragraphs and set **Columns** to 2 to put only those in columns.

With more than one column, set the space between them, a line between them, or each column's width. **Column break**, in the Section break menu (⇧⌘↩, or Ctrl+Shift+Enter), starts the next column.

**Section starts on** changes where a section starts, and **Remove section break** joins it to the one before. So do Backspace at its start and Delete at the end of the one before. The text then goes on in the section after the break, as in Word, and the headers it showed stay.

With **Track changes** on, a break put in or taken out and a section's settings are changes to accept or reject.

## Captions and cross-references in Word

**References** in a Word document's inspector has them, with footnotes, endnotes and the table of contents. They're Word's own, so Word can change and update what Writan makes, and Writan what Word made.

- **Caption** goes on the selected picture or equation, or the table the caret is in. Pick Figure, Table, Equation or a label of your own, type the words, and Writan numbers it and the ones after it. **Numbers** and **Chapter number** set how every caption with that label is numbered, such as Figure A or Figure 2-1. With the caret in a caption, **Caption** changes or removes that one.
- **Cross-reference** goes at the caret, to a heading, numbered item, bookmark, footnote, endnote or caption. **Show** picks what it says: the text, the number, the page, or "above" or "below". ⌘-click it (Ctrl-click on Windows and Linux) to go there. With the caret in a cross-reference, the same button changes or removes it.
- **Bookmark** gives the selected text a name to refer to or go to. Pick one that's there to go to it, move it to the selection or remove it.
- **Table of figures** lists the captions with a label, with or without their numbers, page numbers and links. With the caret in one, the same button changes or removes it.

Numbers in cross-references change when you use **Update fields**, as in Word. With **Track changes** on, new captions and cross-references are tracked.

## Citations and bibliographies in Word

**Citation**, under **References** in a Word document's inspector, cites a source at the caret, such as "(Baker, 2010)". Pick one or more from the list, or make a **New source**: a book, an article, a report, a website and so on. Type authors as "Baker, Anna; Jones, Mary". With the caret at a citation, the same button changes or removes it.

- **Style** sets how all the document's citations and its bibliography are written: APA, Chicago, GB7714, Harvard - Anglia, IEEE, either ISO 690, MLA or Turabian. They're written as Word writes them.
- **Pages** says where in the source, and **Leave out the author** suits a sentence that names them.
- **Edit source** changes a source everywhere it's cited. One that isn't cited can be deleted.

**Bibliography** lists the sources at the caret, with a title if you like. It changes along with the sources and style.

The sources are kept in the document where Word keeps them, so Word can go on with them, and Writan with Word's.

## Indexes in Word

**Index entry**, under **References** in a Word document's inspector, marks the selected text, or the caret's place, for an index. The mark is Word's own, and doesn't show in the text.

- **Subentry** goes below the entry. A colon starts another level below that.
- **Points to** sets what the index says: the page the mark is on, the pages a bookmark is on, or another entry, such as "See Harbor".
- To mark a word everywhere, select it and check **Mark … in every paragraph**. The first place in each paragraph is marked, where the capital letters are the same.
- Pick an entry in the list to change or remove it.

**Index** puts the index in at the caret, sorted, in up to 4 columns. It can have a letter above each group of entries, subentries on the line of their entry, and page numbers at the right after a line of dots. With the caret in an index, the same button changes or removes it. New entries go in when you use **Update fields**.

## Headers and footers in Word

While you edit a header or footer, **Header** or **Footer** in the inspector says which pages it's on and has:

- **Different first page**, for a cover without a header, or with one of its own.
- **Different odd and even pages**, for a document printed on both sides.
- **Same as previous section**. Untick it to change this section's header and leave the one before as it is.

## Watermarks in Word

**Watermark**, under **Page** in the inspector, puts words or a picture behind the text of every page. Words can be one of Word's, such as DRAFT, or your own, in any font, color and size, across the page or level. **Washout** makes a picture pale enough to read over. Word finds the watermark as its own and can change it, and Writan can change and remove one made in Word.

## Pictures and shapes in Word

**Shape** under **Insert** in the inspector has Office's lines and shapes, and **Text box** puts one in at the caret, ready to type in. Both are anchored to the paragraph the caret is in, and move with it.

Select a picture, shape or group to change it in the inspector:

- **Text wrapping:** in line with the text, square, tight around its outline, above and below, or behind or in front of the text. For square and tight, **Text goes on** has it go on both sides, one side or the wider one.
- **Fill & line** and **Effects:** the same settings as [in PowerPoint](#fills-lines-and-effects), but for filling a shape with a picture. A picture has an outline and effects.
- **Change shape** makes it another shape and keeps its text and look, and **Add text** puts text in one that has none.

A click selects a whole group, and another click picks one shape in it to change or delete.

## Table styles in Word

With the caret in a table, the button at the top of **Table** in a Word document's inspector names the table's style and opens the ones to pick: the document's own, and Word's Plain, Grid and List Tables in the document's colors. The checkboxes turn the looks of the header row, total row, first and last column and the row and column bands on or off for this table.

**⋯** beside the button makes and changes styles:

- **New table style…** starts from the table and puts it in the new style. Pick a part of the table, such as the header row or the odd rows, and set its shading, borders, font, color and alignment.
- **Edit table style…** changes the table's style, one of Word's own too, and with it every table in that style.
- **Delete table style** is for styles someone made. Their tables go in the one it was based on.

Picking a style takes off the borders and shading set on the table or its cells by hand. With Track Changes on, that shows as a formatting change that can be rejected. As in Word, changing or deleting a style isn't tracked.

## Borders, shading and tab stops in Word

Three buttons at the end of **Indents and spacing** in a Word document's inspector open what the selected paragraphs have:

- **Borders and shading** puts a line on any side of the paragraphs or between them, and a color behind them. The line can be any of Word's, such as double, dashed, wavy or thick and thin, and each side can have its own line, width and color, as far from the text as you like.
- **Tab stops** lists where Tab goes, in inches from the margin. Each stop lines text up on its left, center, right or decimal point, and can fill the space before it with dots, dashes or a line.
- **Keep together** keeps a paragraph on the same page as the next one, keeps its lines on one page, or starts it on a new page.

To give a whole style any of these, set them on a paragraph in it and pick **Update to match selection** under **⋯** beside the **Style** list.

## Right-to-left text

Hebrew, Arabic and other right-to-left text runs right to left in Word documents and PowerPoint presentations, mixed with English and numbers the way Word shows it. Right-to-left paragraphs start at the right, with their indents, tabs and list numbers on that side, and a right-to-left table's first column is at the right. In Word, the two paragraph buttons next to the indents make a paragraph left to right or right to left, and typing Hebrew or Arabic into an empty paragraph makes it right to left. The arrow keys move the way the text runs. In Excel, a right-to-left sheet has column A at the right, on screen and in an exported PDF, and the arrow keys, column resizing and frozen columns go the way its columns do. Word's separate size, bold and italic for Hebrew and Arabic text (and its font for them) show as Word shows them.

## Spelling

Misspelled words get a red wavy underline wherever you type: Word documents, PowerPoint slides and speaker notes, Excel cells, PDF form fields, Markdown, text files and LaTeX source. In LaTeX, commands, math, comments and names such as labels, citations and file names are left alone. An Excel cell is checked while you type in it, and a formula isn't checked. Right-click a word for corrections, **Ignore Spelling** (until Writan quits) or **Learn Spelling** (adds it to your dictionary). Writan uses your computer's spell checker in the language you've set: a Mac's (sharing the words you've taught other apps), Windows', or on Linux the Hunspell dictionaries installed (such as `hunspell-en-au`). On Windows and Linux, words in the Hebrew or Arabic alphabet are checked only when that's the language you've set. In Word the word you're typing is checked once you've moved on from it.

## PDF text without its font

A PDF's text shows even when the PDF doesn't include its font: Writan uses its own fonts for Arabic, Cyrillic, Greek, Hebrew and letters such as Č, and one from your computer for Chinese, Japanese, Korean and other scripts. If no font has the letters, Writan tells you which ones are missing, once for each PDF.

## Editing a PDF as a Word document

To change a PDF's text, click **Edit as Word document** at the top of its inspector, or choose **Edit PDF as Word document** in the command palette. As in Word, Writan rebuilds the PDF as a Word document in a new tab: the text in its fonts, sizes, colours and links, joined back into paragraphs; headings, bulleted and numbered lists, tables, equations, form fields, pictures and charts; and the PDF's page size and margins. Text in columns stays in columns, and lines and pages end where the PDF's do as far as possible. Equations in PDFs made with LaTeX become Word equations you can edit, read by a small AI model on your computer. Text typed on the PDF, stamps, signatures and drawings on top of it come along, where they were. Page numbers and headers repeated on every page are left out. Scanned pages are read with the offline text recognition below.

The PDF stays open and isn't changed. Save the Word copy where you like; **Export as PDF** turns it back into a PDF. It's meant for editing, so it may not look exactly like the PDF: fonts that don't come with Word are replaced with similar ones, and a long equation can come out wrong, so check those that matter.

Tables with few or no lines are hard to tell from other text. For better ones, turn on **AI tables in PDF to Word** in **Settings › Labs**. It's a beta. A small AI model on your computer works out each table's rows and columns, and nothing is sent anywhere.

## Signing PDFs and filling in forms

Pick **Sign** in a PDF's inspector. The first time, make a signature: draw it with the trackpad or mouse, type your name in a handwriting style, or use a picture of it (Writan can make the white paper see-through). Make initials the same way. They're kept on this computer only, and you can have a few of each.

Pick one and click on the page to place it; it's selected afterwards, so you can drag it into place or resize it from the corner. **Date** adds today's date as text, and the check mark and cross are for boxes that aren't real form fields. A PDF's own signature fields show **Sign here**: click one and your signature fills it.

PDFs with a form get a **Form** section: how many fields are filled, **Next empty** to jump to the next field you haven't filled in, and **Show fields** to tint every field. In a list that takes several answers, pick one to add it and pick it again to take it off. Names and answers in any alphabet show in the saved PDF, with the letters' font included; when your computer has no font for a letter, Writan tells you. **Save flattened copy…** writes a copy where the form's answers, your signature and any marks are part of the page, so whoever gets it can't change them. The PDF you're editing stays as it was. Duplicate a page with a form to fill it in again: the copy starts with the same answers, and changing them leaves the first page alone.

## Comments, attached files and layers in PDFs

Click a note, a highlight or another mark in a PDF to read its comment, who wrote it and when, with any replies under it. From the keyboard, press Tab to get to a mark with a comment and Return to open it.

The pencil changes what a comment says, and **Reply** answers it, signed with your name. ⌘↩ (Ctrl+Enter on Windows and Linux) keeps what you wrote and Escape drops it. The bin deletes a comment. Deleting the first one takes its replies along, and a note goes from the page, while a highlight or a drawing stays. Deleting a reply takes only that reply. Undo brings back anything you delete. Other PDF apps show your changes. A comment the PDF locks, or a PDF that doesn't allow comments to be changed, can only be read.

A PDF with files attached gets an **Attached files** section. That includes invoices with their data as XML, portfolios, and files pinned to a page. Click a file to open it in a new tab, or save it if Writan can't open that kind. The button beside it always saves. Clicking a pinned file's mark on the page offers both.

A PDF with layers, such as a map or a plan, gets a **Layers** section. Open it and use the switches to show and hide each one. Where the PDF groups layers that belong one at a time, such as languages, turning one on turns the others off, and a layer it locks can't be switched. That changes what you see and print, not the file, and lasts until you close the PDF. **Save flattened copy…** and **Edit as Word document** go by what you see too: the flattened copy opens with the same layers showing, though the hidden ones are still in it, switched off, and the Word copy leaves hidden layers out. A page you duplicate stays in the same layers, and pages you insert from another PDF bring theirs.

Placing a signature puts a picture of it on the page. It isn't a cryptographic (certificate) signature.

## Sections

Right-click a slide and pick **Add section** to start one there, and type its name. Its heading shows in the slide list. Click the heading to pick the section's slides, or the arrow beside it to fold them away. Drag the heading to move the section with its slides, or drag a slide under another heading to put it in that section. Right-click the heading to rename, move or remove the section. **Remove section** leaves its slides in the section before it.

## Comments in workbooks

A cell can have a comment, which people can answer and resolve, or a note, the older kind with neither. A colored corner marks both: purple for a comment and red for a note. Rest the pointer on the cell to read it. **Comments** in the inspector lists all of the sheet's. Click one to go to its cell.

To add one, pick a cell and press ⌥⌘A for a comment (Ctrl+Alt+M on Windows and Linux) or ⇧F2 for a note, or right-click the cell. Your name signs it. With its cell picked, you can answer a comment, change what you wrote, or change any note. Comments and notes go along when their cells are copied, sorted, cut and pasted, or moved by new or deleted rows and columns, and undo takes back any change to them. As in Excel, pasting cells replaces the comments and links where they go, and pasting only their values leaves those as they are.

A note can stay on the sheet all the time: turn on **Always show** under it in the inspector, or right-click its cell. Drag its box to move it, and its handles to resize it once its cell is picked. **Show all notes** does it for the whole sheet. The buttons under a note change its font, size and color, bold and the like, and the color of its box. Select some of its words first to change only those. **Convert to comment** in the cell's menu lets people answer it.

Files from Excel keep their comments, notes and the people who wrote them, and Excel shows yours the same way. Older versions of Excel show a comment as a note.

## Comments on slides

A comment can be on a slide, on a shape, on some of its words, or on a table's cell. To add one, select what it's about and press ⌥⌘A (Ctrl+Alt+M on Windows and Linux), or right-click and choose **Add comment**. With nothing selected it's on the slide. Your name signs it. **Comments** in the inspector lists the slide's, with their replies, to answer, resolve and delete. You can change what you wrote.

React to a comment or an answer with the smiley under it; click a reaction to add yours or take it back. **Assigned to** gives the comment to someone, with a day it's due and a box to tick when it's done. It works without an account: pick anyone who has commented, or type a name.

Each comment has a mark with its author's initials on the slide, which you can drag. Rest the pointer on it to read the comment, or click it to open it. Words with a comment are highlighted, and the comment stays on them as the text around them changes. A mark in the slide list shows which slides have open comments. Marks and highlights don't show in the slideshow, on paper or in a PDF. A copy of a slide starts without comments.

PowerPoint shows your comments the same way, and Writan keeps the ones it made. A presentation from an older version of PowerPoint keeps its older comments, which that version can read, until you resolve one or put one on a shape or its words. Then they're all saved as the newer kind, which PowerPoint has read since 2021.

## Animations

Select a text box, picture or any other object on a slide, and add an animation with **+** under **Animations** in the inspector: an **Entrance**, **Emphasis**, **Exit** or **Motion path**. With several selected, the others start with the first. It plays on the slide as you add it and whenever you change how it looks. **Play** shows them all; a click or a key stops it.

The list has the slide's animations in the order they play, with the number of the click each starts on. Drag one to change its place. Pick one to set:

- **Effect**, and its direction, size, turn or color if it has one.
- **Start**: on a click, with the one before it, after the one before it, or on a click on some other object.
- How long it **lasts**, its **delay**, and how often it **repeats**, such as until the next click.
- **Text**: all at once, by word or by letter. **By paragraph** brings a list in one point at a time.
- **Chart** or **Diagram**: a chart comes in all at once, by series, by category, or a point at a time, after its axes and legend. SmartArt comes in shape by shape, or level by level. A series or row you add to the chart's data later comes in the same way.
- **Afterwards**: the object stays as it is, changes color on the next click, hides at once, or hides on the next click.
- **Sound**: one that plays as it starts, from a WAV file or already in the presentation. A new sound stops the one before, and **Stop previous sound** stops it without another.

A motion path shows on the slide while its object is selected. Drag its points, or their round handles to bend it, or the line to move all of it. Double-click the line to add a point, and a point to remove it. **Draw a path** in the **+** menu makes one of your own: click for each point, or drag to draw, and double-click to finish. **Reverse path** runs it the other way.

A star in the slide list marks slides with animations. Copies of an object or a slide keep theirs. They're saved as PowerPoint writes them, and the ones it made stay as they are.

## Links in workbooks

⌘-click a cell with a link (Ctrl+click on Windows and Linux) to open it. Rest the pointer on the cell first to see where it goes. A link can go to a web page, an email address, a place in the workbook such as `Sheet2!A1` or a name, or another file, which opens in a tab. For a place in another workbook, put it after the file's name: `Budget.xlsx#Sheet2!A1`. A `HYPERLINK` formula's link opens too. Writan opens nothing else a file links to: not other apps, and not files on other computers.

To add a link, pick a cell and press ⇧⌘K (Ctrl+Shift+K), or right-click it. **Link** in the inspector changes or removes it, and **Tip** there is what shows when the pointer rests on the cell. An empty cell gets the address as its text.

Typing or pasting a web or email address in a cell makes it a link. Undo takes the link off and leaves the text. Links go along when their cells are copied or moved, and emptying a cell takes its link off. A link to a file beside the workbook still opens that file when its cell is copied to a workbook in another folder.

## PivotTables

**Make PivotTable…**, under **Table** in the inspector, sums a list up by the values in its columns. Select a cell of a list or a table first, whose first row holds the names of its columns. The PivotTable goes on a new sheet, or at a cell you give.

With a cell of a PivotTable selected, the inspector has everything about it, for the ones a file came with too:

- **Fields:** tick a field to use it, or drag it to **Filters**, **Columns**, **Rows** or **Values**. Drag fields in these to change their order, and out of them to take them out. The button beside a field does the same without dragging. Click one that's in use for its settings: its name, subtotals and layout, or for a value, how it's summarized (sum, count, average, max, min, product, standard deviation or variance), how it shows (such as a share of the total, a difference from the month before, a running total or a rank) and its number format.
- **Sorting and filtering:** the buttons on the PivotTable sort a field by name or by a value, and pick the items that show: by hand, by their names or dates, or the ones with the largest or smallest totals. **Sort A to Z** and **Sort Z to A** in the inspector sort by the selected label or value. To put items in an order of your own, right-click one and choose **Move up** or **Move down**.
- **Groups:** dates go in years, quarters, months, days, hours, minutes and seconds, and numbers in steps (**Group…** when you click the field or right-click an item). Select several items and choose **Group these items** to make a group of your own.
- **Calculated fields and items:** the calculator button beside **Fields** adds a field worked out from others, such as `Profit / Sales`. **Add a calculated item…**, when you click a field, does the same with its items.
- **Design and options:** all of Excel's styles and the workbook's own, compact, outline or tabular form, subtotals, totals, bands, repeated labels, blank rows, what empty cells and errors show, and whether it's refreshed when the workbook opens.

A PivotTable doesn't change with its data until you choose **Refresh**, or **Refresh all** for every one in the workbook. Double-click a value to list the rows it sums up on a new sheet, and double-click an item to fold it. Type over a label to rename it.

**Insert chart** with a cell of a PivotTable selected makes a PivotChart. It charts the whole table, and gets and loses series and rows as the table does.

## Slicers and timelines

A slicer has a button for each value of a column or field, and a timeline has a bar of years, quarters, months or days. Picking in one filters its table or PivotTables. The ones a file came with work the same.

- **Add:** select a cell of a table and choose **Insert slicers…**, or a cell of a PivotTable and choose **Slicers…**. Tick the fields you want one for. Timelines are for a PivotTable's fields that hold dates.
- **Pick:** click a button to show only its rows. ⌘-click (Ctrl-click on Windows and Linux) adds or takes out one, Shift-click takes all up to it, and the button with ticks makes every click do that. On a timeline, click a period or drag over several, and drag either end of the bar to make it longer or shorter. The funnel shows everything again.
- **Keyboard:** Tab goes into a slicer, the arrow keys move between its buttons, and Enter or Space picks.
- **Change:** click its caption to select it, then drag it, resize it by its handles, or press Delete to remove it. The inspector sets its caption, style, columns, button height and order, whether values without data show, and which PivotTables with the same data it filters.

## Slide size

With nothing selected on a slide, open **Slide size** in the inspector. Pick a size, turn the slides upright or sideways, or type a width and height and click **Resize slides**. It changes every slide. When the new shape could go either way, Writan asks what to do with what's on the slides, as PowerPoint does: **Fit** makes it smaller so all of it stays on the slide, and **Fill** keeps it larger, so some may run past the edges. Text, margins and lines are scaled along with everything else, and the layouts change too.

## Slide numbers, dates and footers

With nothing selected on a slide, **Footers** in the inspector shows or hides the slide's number, the date and a line of text along the bottom. Pick several slides to change them together, or click **Use on every slide**. A slide you add gets what all the others show. Turn off **On title slides** to keep them off title slides. A date in one of the listed formats is always today's. **Fixed date** keeps what you type. **First slide** sets the number the first slide has. To move one of them on a slide or change how it looks, select it like any other text.

## Layouts and masters

A slide gets its background, its title's and text's place and formatting, and anything drawn behind it from its layout, and a layout from its master. **Design › Edit layouts** opens the current slide's layout for editing, with every layout in the slide list under its master. Edit one as you would a slide. What you change shows on every slide that uses it, unless the slide has its own. Formatting the example text sets the formatting slides get: on the master, for all its layouts. **Insert › Placeholder** adds a place for a title, text, content, a picture, a table or a chart. With nothing selected, the inspector has the layout's name and background, and copies, moves or deletes it. A layout that slides use can't be deleted. **New layout** starts one with a title and footers. **Done** goes back to the slides.

Pick a master to rename, copy, move or delete it, or to add another with **New master**, which comes with layouts of its own. A presentation can have several, and each slide goes with the one its layout is on. When two masters have a layout of the same name, the list says which master each is on.

**Theme colors and fonts** in the inspector has the twelve colors and two fonts of the theme the slide or master is on. Changing one changes everything that uses it, such as headings, bullets and charts.

## Backgrounds

Slides, layouts and masters each have a **Background** in the inspector: a color, a gradient, a pattern or a picture, with the same settings as [a shape's fill](#fills-lines-and-effects). **Reset** goes back to the layout's or master's. Pick several slides to change them together. **Master's shapes** hides what the master draws behind a slide or layout, such as a logo.

## Shapes

**Insert › Shape** has the shapes of PowerPoint's own gallery: lines, rectangles, basic shapes, block arrows, equation shapes, flowchart shapes, stars and banners, callouts and action buttons. A new one goes in the middle of the slide.

Drag a shape's yellow handles to change how it looks, such as how round its corners are, how long an arrow's head is or where a speech bubble points. A line has a handle at each end. Drag one onto a shape, and the shape shows where a line can attach. Attached, its end is green and follows when the shape is moved, resized or turned. Drag the end or the line away to let go.

**Change shape** in the inspector makes it another shape and keeps its text, colors and place, and **Crop to shape** gives a picture a shape's outline.

**Link** in the inspector says what a click on a shape or picture does in a slideshow: open a web address, go to the next or previous slide, the first or last one, the one shown before or any other, or end the show. Action buttons start with one of these. A link to a slide follows it when it moves.

## Tables on slides

Drag across a table to select its cells. **Table** in the inspector then merges them into one, which keeps all their text, or cuts one cell into rows and columns. The border buttons turn single borders on and off around the cells and between them, and below those are their line, width and color. With the caret in a cell they're for that cell, and with the whole table selected for all of it. Delete empties the selected cells.

## Fills, lines and effects

Select shapes, lines or pictures to change them under **Fill & line** and **Effects** in the inspector:

- **Fill:** a color, a gradient, a pattern or a picture, each as clear as you like. Click a gradient to add a color, drag a color to move it, and press Delete to take it away. It goes straight across at any angle, or out from the center, a corner or the shape's own outline. A picture can be stretched or repeated in tiles.
- **Line:** a color, its width and its dashes, and arrowheads for lines, arcs, brackets and braces.
- **Effects:** the shadows and reflections of PowerPoint's own gallery, which you can then adjust, a glow and soft edges.

Colors from the deck's theme stay the theme's until you pick another. A group has its own effects, and its fill and line go on what's in it.

## How slides look

Slides look as PowerPoint draws them: gradients, patterns and picture fills, in shapes, table cells and text, arrowheads, pictures cropped to a shape or recolored, WordArt, shadows, glows, soft edges, reflections, bevels and shapes in 3-D, including the ones that come from the deck's theme. They look the same in the thumbnails, the slideshow and an exported PDF. A shape in 3-D shows flat while you type in it.

## Presenter view

**Presenter view** (Alt+F5, or **Present** in the inspector) starts the slideshow from this slide and shows you the slide, the next one, your speaker notes, the slide's number, a clock and a timer. The timer starts with the show. Pause it or start it over with the buttons beside it. The **A** buttons change the size of the notes, and Writan remembers it.

With a second screen or a projector, the slides fill that screen and presenter view stays in Writan's window. The slides go to the screen Writan isn't on, so move Writan's window first if they come up on the wrong one. The keys and clicks that turn slides work on both. If the second screen is unplugged, the show goes on in Writan's window.

With one screen, presenter view fills it, for practicing. Press S, or presenter view's own keys, to switch between it and only the slide at any time in a slideshow. The timer keeps its place. Going to another tab ends the show.

## Charts in workbooks

**Insert chart** charts the selected cells, with the names in their first row and column: as columns, bars, lines, areas, a pie, a doughnut, a scatter, bubble, stock, radar or surface chart, or a combo. Select a chart to change it in the inspector.

- **Combo** draws the last series as a line over columns. Under **Series**, pick a series to draw it as columns, a line, an area or dots, and turn on **Second axis** to measure it on the right.
- **Bubble** takes columns for x, y and size, with more pairs of y and size for more series.
- **Stock** takes columns for the high, low and closing price, in that order. The opening price can come before them, and the volume before that.
- **Radar** has lines, lines with markers or filled shapes. **Surface** is seen from the side or from above, filled or as lines.
- **Trendlines** fits a line to a series: straight, exponential, logarithmic, polynomial, power or a moving average. It can go on past the data, cross at a set point, and show its equation and R². A stacked series can't have one, as in Excel.
- **Error bars** reach a fixed amount, a percentage, some standard deviations or the standard error from each value, or amounts from cells. A scatter or bubble chart can have them along both axes. As in Excel, standard deviations are around the series' average.

## Sparklines

**Insert sparklines…** puts a small chart in each of some cells: a line, columns, or wins and losses, one for each row or column of the data. With one selected, the inspector changes its type, data, color and line weight, marks its high, low, first, last and negative points, shows an axis, sets the lowest and highest value, and says what an empty cell is. Sparklines made together look the same, so a change is for all of them. **Ungroup** has the selected ones change on their own, and **Group** puts them together. Drag the corner of a cell with a sparkline to fill more.

## PowerPoint charts

**Insert › Chart** puts a new chart on the slide, with some data to replace: columns and bars side by side, stacked or stacked to 100%, lines, areas, a pie, a doughnut or a scatter chart.

Select a chart on a PowerPoint slide and open **Chart** in the inspector. Choose a series to edit its name, color, category labels and values, and add or delete rows and series, in bubble charts, mixed ones and ones whose categories are in groups too. Waterfalls, funnels, treemaps, sunbursts, histograms, Pareto charts and maps show one series, so they take rows, and box and whisker charts take both. Data that's all over a workbook moves to a sheet of its own when it grows, and what was there stays. Cells copied from a spreadsheet can be pasted in on any field, and the chart grows to fit them. You can also change the kind of chart, its title, its axes' titles, where its legend goes, individual slice colors and bubble sizes. Changing the kind keeps the data, titles and series colors, and draws the rest anew. Press Enter or click outside a field to apply a change. Saving updates the chart and its embedded Excel data, which PowerPoint opens under **Edit Data**. Writan leaves external workbooks alone. Refreshing a link in PowerPoint can replace edits with values from that workbook.

Writan edits existing charts. It approximates 3D perspective. For a map without saved region boundaries, Writan shows the saved picture or a color key with the region values.

## Equations

**Insert LaTeX math** (⌥=, or Alt+= on Windows and Linux) puts an equation in a Word document or on a slide. Type it in LaTeX and a preview shows it as you go. It's saved as a native Office equation, so Word and PowerPoint can edit it too. To change it in Writan, double-click it in Word, or right-click it on a slide and pick **Edit equation**. Double-clicking an equation Word made opens it in the same editor, written out as LaTeX.

Equations are laid out as built-up math, with fractions stacked, limits above and below, and brackets that grow to fit, in Word documents, on slides and in Markdown notes. Markdown takes TeX between `$…$` or `\(…\)` in a line and between `$$…$$` or `\[…\]` on lines of their own. All of them use the same layout and the same font, Latin Modern Math, so an equation looks the same in each and in an exported PDF.

## Linked Excel

The **Excel** button in a Word document's or presentation's inspector puts in a range of cells or a chart from a workbook you have open, and keeps it linked. Each link has an **Auto-update** switch, on when you put the link in. While it's on, the link follows changes you make to the workbook while the workbook is open in Writan. Writan doesn't watch a workbook that isn't open, so use **Update now** after changing it elsewhere. The inspector's **Linked Excel** section has **Update now**, and buttons that open the workbook or unlink the range.

## Converting and exporting

**Convert file…**, in a tab's right-click menu and the command palette, turns the open document into a format made for what it holds. Open the result in a new tab or save it.

| From | To |
|---|---|
| Word | PDF |
| PowerPoint | PDF, a landscape page for each slide at the slide's size |
| Excel | PDF, or CSV |
| CSV | Excel |
| Markdown or text | PDF, or Word |
| PDF | Word (**Edit as Word document**, which reads scanned pages with OCR) |
| A picture | PDF, or JPG (PNG when it has see-through parts) |

**File › Export as PDF** makes a PDF of the document in front of you, or of a set of pictures opened together. Writan asks where to save it, starting in the document's folder, then opens it. **Copy as Markdown (for LLMs)** copies a document's headings, lists and tables as Markdown to paste into an AI chat. **Bundle open files into one PDF…** joins the open Word, PowerPoint, Excel, CSV, Markdown, text, image and PDF files into one PDF, in the order you pick. LaTeX files become PDFs when LaTeX is on.

## Images

A plain viewer for PNG, JPEG, HEIC, WebP, AVIF, GIF, BMP, TIFF, icons, SVG and Windows metafiles (EMF and WMF). Pinch or ⌘-scroll to zoom, double-click to switch between fitting the window and 100%, and drag to move around.

The toolbar has a few touch-ups: **highlight**, **draw**, **line**, **arrow**, **box**, **select** (to crop, or to copy part of the picture), and **turn** left or right. Hold Shift while highlighting or drawing for a straight line, or while drawing a line or arrow to keep it level, upright or at 45°. ⌘Z undoes, ⌘C copies the picture (or the selection). Changes save into the same file and format; a file you haven't changed is saved back exactly as it was. **⋯** has **Convert to JPG** for a PNG with no see-through parts, which opens a JPG copy in a new tab, and prints.

Only PNG and JPEG are saved back, so other kinds of picture open for viewing. **Convert to JPG** opens a JPG copy in a new tab to mark up and save. A picture with see-through parts, such as a logo, gets **Convert to PNG** instead, since JPG has none. A GIF shows its first frame. A TIFF with several pages shows its first. An SVG or metafile drawing smaller than 2048 pixels is drawn bigger, so it stays sharp when you zoom in.

Writan reads most pictures with the system's own web engine. A HEIC photo the web engine can't read is decoded by the system on macOS, and on Windows when the HEIF Image Extensions and HEVC Video Extensions from the Microsoft Store are installed. Either way the photo keeps its colors, such as an iPhone's Display P3. For what's left, Writan brings its own readers, each loaded the first time a picture needs it: [libheif](https://github.com/strukturag/libheif), under the LGPL-3.0, for HEIC on Linux and on Windows without those extensions, where it shows a photo's colors as sRGB; and a Rust WebAssembly decoder using [image-tiff](https://github.com/image-rs/image-tiff) (MIT) for TIFF outside Safari's engine, [metafile-rs](https://github.com/Dantusaikamal/metafile-rs) (Apache-2.0) for EMF and EMF+, and [wmf-rs](https://github.com/mythrnr/wmf-rs) (MIT) for WMF. AVIF needs a recent system: macOS 13 or later, Windows, or a Linux whose WebKitGTK reads it.

Word documents, presentations and workbooks show their EMF, WMF and TIFF pictures the same way. A HEIC, AVIF, TIFF, BMP or icon picture you put in one goes in as PNG, or as JPEG for an opaque photo, so Word and PowerPoint can show it too.

**Find** (⌘F, or Ctrl+F on Windows and Linux) finds words in the picture. Writan reads the picture's text on your computer the first time you search it, and highlights every match. **Show Recognized Text** in the **⋯** menu shows the text to copy, or saves it as a Word document or a searchable PDF.

## Several pictures at once

Open several pictures together, such as by selecting them in Finder or File Explorer and choosing **Open With › Writan**, dropping them on the window or picking them in **File › Open**, and they open in one tab. The sidebar shows each one; click one to work on it. Each picture stays its own file: marks, crops and turns go to that picture, and saving it saves that file. Drag a picture in the sidebar to change its place, and close one with the × on its thumbnail.

**Export as PDF…** at the bottom of the sidebar, or **File › Export as PDF**, makes one PDF with a page for each picture, in the sidebar's order, edits included. Writan asks where to save it, then opens it.

## Pictures in documents

To mark up, crop or turn a picture in a Word document, a slide or a Markdown file, double-click it, or select it and click **Edit** in the inspector. It opens in the Images editor in a tab of its own. Saving that tab (⌘S, or Ctrl+S on Windows and Linux) puts the edited picture back in the document, as one change that the document's undo takes back. The picture is never saved as a file of its own: **Save As** there saves a separate copy. A picture you cropped or turned keeps its width in the document and takes the new shape's height. In Markdown this works for a picture written into the text as a `data:` address; a picture file opens as itself, and saving it changes that file.

To put a picture in a Markdown note, copy it and paste it (⌘V, or Ctrl+V on Windows and Linux) in an Edit view. Writan saves it as a file and links it at the cursor. The file goes in the folder inside the note's folder that the note's pictures are already in, or else in one named `attachments`, `images`, `assets`, `media` or `img`, or else beside the note. Its name is the date and time, such as `pasted-2026-12-22-101112.png`, and it never replaces another file. A note that hasn't been saved yet asks to be saved first; if you cancel, the picture stays on the clipboard. For a note on [another computer](#files-on-your-other-computers), the picture is saved on that computer. When the clipboard has text as well as a picture, as when you copy from Word or a web page, the text is pasted.

## PDF export and offline text recognition (OCR)

Word documents, presentations, workbooks and Markdown notes export as vector PDFs. Their text can be selected and searched, their fonts are embedded (the document's own font where the computer has it, see [Fonts](#fonts)), equations and charts stay sharp at any zoom, and web and `mailto:` links work.

**File › Print…** (⌘P) prints the open sheet of a workbook, and a PDF has all the sheets that show. Both follow each sheet's page setup: paper size and direction, margins, scale or how many pages to fit on, page breaks, the rows and columns repeated on each page, page order, gridlines, row and column headings, and headers and footers with their page numbers, dates and pictures. Change it all under **Page setup** in the inspector. Page breaks show on the sheet as dashed lines. A sheet prints its print area if it has one, or else everything up to the last cell that shows something. Pages with nothing on them are left out.

A sheet with no page setup, and a CSV file, goes on upright pages if its columns fit across one, and otherwise on pages turned on their side, where they shrink to fit as long as most of the text stays at 4.5 points or more. A sheet wider than that goes on over more pages, all the rows of the first columns and then the next ones.

A Markdown note goes through Word first, for **Export as PDF** and for **Convert File… › Word**. Its front matter becomes a table of its properties at the top, as the Read view shows it. `---` becomes a thin rule, a code block a shaded box in a monospace font, and a task a checkbox. Pictures in the note's folder and `data:` pictures are put in at their size, no wider than the page.

Scanned PDFs work like any other PDF. When a page is a picture of text, Writan reads it in the background, on your computer, starting with the page you're on. Then **Find** (⌘F, or Ctrl+F on Windows and Linux) finds its words, and you can select, copy and highlight them. While it reads, the bottom of the page list says how far it has got. The file isn't changed. A scan with a line or two of real text, like a page number or a "downloaded from" footer, is still read.

To find and select a scan's text in other apps too, click **Save searchable copy…** in the inspector, or choose **Recognize text (OCR)…** in the command palette (`⌥⌘O` on a Mac, `Ctrl+Alt+O` on Windows and Linux). The copy looks the same and has the text Writan read, invisible over the picture. Your changes are in it, and the PDF you have open stays as it is. The copy of a password-protected PDF keeps its password. A PDF with a certificate signature asks first, because the copy can't keep the signature.

English is built in. If your scans are in other languages, choose them in **Settings › Scanned PDFs**. Each one downloads once, from a pinned release checked with SHA-256, the first time you choose it. Your documents are never sent anywhere.

**Edit as Word document** (above) and **Convert file…** read a scanned PDF's text into a Word document. Pictures open in the Images viewer ([Images](#images) lists the kinds), where **Find** (⌘F, or Ctrl+F on Windows and Linux) finds the words in the picture and highlights them. Writan reads its text, on your computer, the first time you search it, and the bottom of the window says "Reading the text…" meanwhile. Drawing on the picture keeps the matches; cropping or turning it reads it again. **Show Recognized Text** in the **⋯** menu, or **Recognize text (OCR)…** in the command palette, shows the text to copy, and **Save as Searchable PDF** saves the picture as a PDF whose text can be found and selected.

## Tabs

Open as many files as you like and switch with ⌘1–⌘9 or ⇧⌘[ / ⇧⌘]. Drag tabs to reorder them. Right-click a tab to duplicate it (⇧⌘D), for example to keep a textbook's questions and answers side by side. Quitting closes your tabs, so Writan opens on Home the next time. After a crash or an update's restart, the tabs you had open come back. A restored tab loads its document the first time you look at it.

The Home tab's **Recent** list has the files and folders you've opened. A file you open from the open folder doesn't get a card of its own there: the folder's card stands for it, and moves to the front. The filters show only Office files, notes (Markdown and text), PDFs, images or LaTeX, and those include the files you opened from a folder. Each drops off 30 days after you last opened it, unless you pick 1, 3 or 7 in **Settings › General**. A card previews the first page, slide or cells of a document, or the whole image. For LaTeX, it shows the first page of the compiled PDF. Writan draws the preview while you have the file open and keeps it on this computer until the file leaves the list.

## Small windows

Writan's layout follows the window's size on every system, down to its smallest, 480 by 360 pixels. When the window is too narrow for the document and both side panels, a panel gives way so the document keeps at least 560 pixels, the inspector first. Show a hidden panel with its button in the tab bar, and the other one gives way instead. Which panels are on for each kind of document doesn't change, so a wider window brings them back. Below 600 pixels wide, the tab in front keeps room for its name, and the autosave status hides (a tab's dot still shows unsaved changes). On Windows and Linux, File, View and Help also fold into one menu button. Settings takes the whole of a small window. In a window under 720 pixels tall, a presentation's speaker notes hide so the slide gets the room. Show them with the notes button under the slide.

## Command palette

⌘K opens a search box for everything: commands (with their shortcuts), open tabs and recent files. The menus have only the most used commands; the rest are here. Type a few letters of what you want (“dark”, “new markdown”, “zoom”) and press return. Commands that need a document, such as Find or Zoom in, are greyed out on Home. Start with `>` to search commands only. Commands for the document in front of you, such as Word's Add comment or PowerPoint's Play from start, are listed while that tab is active. It's also in the View menu.

## Focus mode and typewriter scrolling

**View › Focus Mode** (⌘.) hides the tabs, sidebars, inspector, speaker notes, formula bar and the bar at the bottom, leaving only the document. It works in every kind of file. Move the pointer to the top of the window to see the tabs and focus mode's controls; leave it with ⌘., Esc or **Exit**. In Word documents, Markdown and text files, every paragraph but the one you're writing fades (turn that off with **Dim**).

**Typewriter scrolling** (⌥⌘T) keeps the line you're typing at the same height on screen, a little above the middle, so your eyes stay put while the page moves. It works with or without focus mode, and Writan remembers whether it's on.

## Folders

**File › Open…** (⌘O) opens a folder as well as files: on a Mac, pick the folder in the panel; on Windows and Linux, go into it and click **Open Folder**. It opens in a sidebar to the left of everything, like a project in a code editor. It lists the folder's documents, with subfolders you can expand; click a file to open it in a tab. Files Writan can't open are hidden unless you pick **Show all files** from the sidebar's **⋯** menu. That shows hidden files and folders, such as `.agents`, too. `node_modules` and a few others like it are always left out.

Type in **Find a file** to search every document under the folder by name. ⇧⌘E hides and shows the sidebar. Quitting closes the folder too. Home's Recent list has the folders you've opened, under All. Dropping a folder on the window opens it too. The list refreshes when you come back to Writan from another app; the **⋯** menu also has **Refresh**, **Collapse all folders** and **Close folder**. Drag the sidebar's edge to make it wider.

## Files on a server

Writan opens files on a Linux computer you reach with `ssh` as if they were on this one. If `ssh bbb` works in a terminal, it works here too, also over Tailscale.

1. In **Settings › Other computers**, click **Add a server**.
2. Pick one of the hosts from your `~/.ssh/config`, or type what you'd type after `ssh`, such as `eli@example.com`.
3. If `ssh` needs a password, a passphrase or a code, or hasn't seen the server before, Writan shows its question. The answer goes to `ssh`, and Writan doesn't keep it.

**Open from another computer** then shows its documents. There's nothing to install or type on the server: Writan puts a small helper of its own in `~/.local/share/writan-server` there, which runs only while you're connected. The server can't open anything on your computer.

**Open from another computer**, on Home and in the command palette, is how you get back to it. You add a server once: Writan connects to it each time it starts, and again when you come back to the window or the network does. The name of one that can't be reached is dimmed. If a server needs a password, Writan asks when you pick it there, not before.

It lists what changed lately, and the folders that have documents. Folders of software, such as a cloned repository, a build or a toolchain, wait behind **Show all folders** with the hidden ones, and search leaves them out until you go into them. Type to find a document or one of the folders you're looking at. Click a document to open it in a tab, or go into a folder and click **Open this folder** to have it in the sidebar. The computers themselves and their home folders never go in the sidebar.

**The files stay on the server.** You edit the server's copy, and Writan doesn't put a copy on this computer, not even a temporary one or a preview. Autosave, **Find a file** and version history work as usual, and the versions are kept on the server. When another program or an agent on the server changes an open file, its tab shows the new version, unless you have unsaved edits. Then Writan [asks what to keep](#when-the-file-changed-somewhere-else) when it saves.

LaTeX is the exception: TeX runs on your computer and needs the file there, so a `.tex` file on a server can be edited but not made into a PDF. Save a copy on your computer for that.

**If the connection drops**, keep typing. Only your unsaved edits are kept on this computer, encrypted, so a crash can't lose them. Once the server has them, what was kept here can't be read any more. Writan connects again by itself, saves what's waiting, and goes on with a big file where it stopped. If the server wants a password again, it waits until you click **Retry**. A tab you close or quit with before the server has your changes doesn't lose them without asking, and after a restart they come back once the server can be reached.

**AI agents on the server**, such as Claude Code or Codex in an `ssh` session, can work in the documents you have open from it, as you watch. Once you've connected to the server from Writan, run one of these there, and start a new session in the agent:

```sh
claude mcp add --scope user writan -- ~/.local/share/writan-server/mcp   # Claude Code
codex mcp add writan -- ~/.local/share/writan-server/mcp                 # Codex
```

Do this once per server. Updating Writan doesn't change the command, and there's nothing else to install or keep running. If `XDG_DATA_HOME` is set on the server, `writan-server` is in that folder instead. The agent sees only the Word, PowerPoint and Excel files open in Writan from that server, never your computer's, and can open and save others there by path while you have a file from the server open. When none is open, or Writan isn't connected, its tools say so. With two computers connected, agents reach the one that opened a file from the server last.

**Remove** in **Settings › Other computers** takes a server off the list. To take Writan off the server too, delete `~/.local/share/writan-server` there, which also deletes the versions it kept.

The server needs Linux on an x86-64 or ARM64 processor. Your computer needs `ssh`, which Macs, Windows 10 and 11, and nearly every Linux have.

## Files on your other computers

For a computer you can't reach with `ssh`, such as another Mac or a Windows PC, use a code. Both computers need Writan, and it goes one way: the computer that enters the code can open the other one's files, and not the other way round.

1. On the computer with the files, open **Settings › Other computers**. Under **Let others open this computer's files**, click **Add folder…** and pick what to share, or choose **All folders** for your home folder without hidden folders like `~/.ssh` and the ones apps keep their settings in.
2. Click **Show a code**.
3. On the other computer, open **Settings › Other computers**, click **Enter a code** and type the six digits. Both computers show two words, such as "lemon tornado". If they're the same, click **Allow** on the first computer and **Yes, they match** on the other, in either order. If they aren't, click **Deny** or **No**: someone may be trying to get in between. Nothing is added unless you confirm on both.

The computer then appears in **Open from another computer**, with the documents in the folders it shares, as [a server](#files-on-a-server) does. Its files open in tabs, autosave works as usual, and the other computer saves each change to its own disk. If someone changed the file there since you opened it, Writan [asks what to keep](#when-the-file-changed-somewhere-else). **Replace** needs a Writan on that computer that's as new as yours, to keep the other version there. **Remove** in **Settings › Other computers**, on either computer, ends it at once, and so does the **×** next to a folder. Version history works for files on this computer and on servers, and **Show in Finder** only for files on this one.

The connection is encrypted end to end. It goes straight between the computers when it can, and otherwise through a relay that can't read it. The computer with the files keeps serving them after Writan quits and after a restart, even with background MCP turned off.

If you paired computers with a nightly build before 1.2, they can still open each other's files. Settings marks them. To make it one way, remove the computer and add it again. If you installed Writan on a server for this, [add the server](#files-on-a-server) instead. Then you can remove Writan there: `sudo systemctl disable --now writan`, delete `/etc/systemd/system/writan.service`, and uninstall the `writan` package.

Agents on the computer with the files use its MCP server as usual. With **Run MCP in the background** on, their calls while Writan is closed go to a Writan on another computer that has a folder from it open, and they can work only on documents opened from their own computer. A path an agent gives is a path on its own computer, inside the shared folders.

## Split view

**Split view** (⇧⌘\), in the command palette, shows two Word documents or PDFs side by side. It asks what goes beside the one in front: another open tab, a recent file, a file from the open folder, **Choose a file…**, or a second copy of the same document, so you can keep a textbook's questions on one side and its answers on the other. Right-click a tab and pick **Open to the side…** to put it beside the document you were looking at. Markdown and LaTeX have their own source-and-preview split instead (⌥⌘2), which ⇧⌘\ switches to.

Click in a pane to work in it: a blue line along its top shows which one, and Save, Find, Zoom and the other commands go to it. Clicking another Word or PDF tab in the tab bar puts it in that pane; any other tab goes back to one pane. Drag the line between the panes to resize them (double-click it for half and half). Each pane starts without its sidebar and inspector, to leave room for both documents; the buttons at its top corners show them in that pane. ⇧⌘\ again, or closing either tab, goes back to one pane, with the sidebars as they were. Split view comes back when Writan starts again.

## New files

⌘N asks which kind of file to make, from the types Writan opens. The Home tab has a button for each too. New Word documents are US Letter in the US, Canada, Mexico, the Philippines and the other countries that use Letter, and A4 elsewhere, as in Word. Writan reads the region from the system's region setting. Change a document's paper in the inspector's Page section.

## Autosave

A file you've already saved is written back to the same place a few seconds after you stop editing. That place can be any folder, including one iCloud Drive, Dropbox, OneDrive or another sync app watches; the sync app uploads it. Writan doesn't sign in to anything. A new document isn't saved until you use Save.

In **Settings › Autosave** you can turn it off, change the delay, or leave some file types on manual save. Saving doesn't move a PDF: it stays on the page you're reading. While you're typing into a PDF form field or a text box, or drawing, autosave waits until you finish.

If a save fails, because a network drive or another computer is away for example, the title bar says so and Writan tries again: after 2, 5, 15 and 30 seconds, then every minute until it works. It also tries as soon as you're back online. Click the message to see why it failed, or to try now.

### When the file changed somewhere else

If another app, another tab or a sync service changed the file since you opened it, autosave leaves it alone and the title bar says **Not saved. Choose a version**. Click that, or save, and pick:

- **Keep both** saves your version next to the file, under a name like *Report (my version).docx*, and goes on in that new file. The original isn't touched.
- **Compare** opens the version that's there now in a tab of its own, beside yours for Word documents and PDFs. Nothing is saved yet.
- **Replace** saves over the file and keeps the version that was there in its version history, even with version history off. If Writan can't keep it, it doesn't replace it.
- **Cancel** leaves both as they are.

If the file was moved or deleted, Writan asks before putting it back.

## Version history

Each time a file is saved, by you or by autosave, Writan keeps a copy of that version. Right-click a tab and pick **Version history…**, or find it in the command palette, to see a version as the document itself, with a timeline of every version along the bottom. Drag along the timeline, click it, or press ← and → to scrub through them. Word documents show their pages, presentations their slides, workbooks their sheets (switch sheets along the bottom; you can select and copy cells but not change them), PDFs their pages, Markdown as it reads, and text and LaTeX files as they are. Pictures show as they did, whatever their kind.

- **Restore** puts that version back. What the document was before is kept in the history too, so restoring can be undone.
- Click a version's name to name it. Named versions are always kept, and show as darker dots on the timeline.
- **⋯** opens the version as a copy in a new tab without touching the file, or deletes it.
- **Save version** appears when the document has unsaved changes, and saves it now.

### One paragraph, slide or range

Right-click a paragraph in a Word document, a slide in the slide list, or a selected range of cells and pick **History**. The right-hand panel shows that part as it was, with a timeline of only the saved versions where it changed. Drag along the timeline, click it, or press ← and → on it. In Word, words that come back on restore are highlighted and words that go are struck out. In a workbook, cells that differ from now are highlighted.

- **Restore** puts back only that part and leaves the rest of the document as it is now. It's an ordinary change, so undo takes it back. In Word, with **Track changes** on, the text it takes out and puts in is tracked.
- The panel says when the part changed and who changed it: you, another app, or the file as it was before Writan first saved it.
- In Word, rest the pointer on a paragraph to see who last changed it and when. While a document is shared, a change someone else or an agent made in this session shows their name.

Writan follows a paragraph by its Word paragraph id, and gives every paragraph one when it saves. A slide is followed by its place in the file, which stays the same from save to save. A range is followed by its sheet's name and the cells' addresses, so a row put in above the range since moves what's compared. A part that a version hasn't got is shown as not in that version, and can't be restored from it. A paragraph or slide that's new since the last save has no history yet. A slide with a chart, diagram or video that changed since can't be restored on its own: open the whole version from **Version History** instead.

Every save from the last hour is kept, then one per ten minutes for a day, one per day for a month and one per week after that. When the last hour's saves of a big file come to more than 100 MB, the older ones among them are already thinned to one per ten minutes. Identical versions are stored once. The copies live in Writan's own data folder on this computer, not next to your files. The first time Writan saves over a file, it also keeps the file as it was. **Settings › Version history** turns version history off (except for versions **Replace** keeps), shows how much space it takes, and can delete it all. A file that's moved or renamed outside Writan starts a new history.

## Your name

Writan asks for your name once, the first time something needs it: posting a comment, making your first tracked change in a Word document, or sharing or joining a document. It signs your comments and tracked changes, in the saved file too, and shows to the people you share with. Change it in **Settings › General › Your name**. The new name signs what you do from then on, and people you're sharing with see it straight away. A name you gave an earlier version is kept.

## Sharing

Several people can edit a Word document, presentation or workbook at the same time, from wherever they are. Click the people button at the right of the title bar (or **Share…** in the command palette or a tab's right-click menu), and press **Share**. The first time, Writan asks for [your name](#your-name), which the others see. A document that isn't saved yet is saved first (**Save and Share**), since everyone edits the file with you. On a Mac, macOS asks the first time whether Writan may find devices on your local network; choose **Allow**. The panel shows a six-digit code. Give it to the others. They click the people button on Home (or **Join a shared document…** in the command palette), type the code and press **Join**. The document opens in a new tab on their computer.

Nobody gets in by the code alone. A note pops up in the top right corner for each person who types it, and they join once you click **Let in**. The note shows two words, such as "lemon tornado", and the other person sees two words while they wait. Ask them which words they see. If they're not the same as yours, or they see none, click **Deny**: someone else may be trying to get in between you. What's sent between the computers is encrypted. A code works in one of two ways, and the panel's heading says which.

- **Shared**, over the internet. People can join from anywhere. The code works until you stop sharing or close the document. **New code** replaces it, and the old one stops working. Writan connects the two computers directly when it can, and otherwise through a relay on the internet that can't read what it passes on. Writan's code directory, on Cloudflare, keeps only which computer has which code.
- **Shared on your network**, when Writan can't reach the internet or sharing over it didn't start. The code works only for computers on your network, where Writan finds yours, and needs no internet. It keeps working for as long as you share. Some office and guest networks keep computers from seeing each other, and there the code can't find you.

Everyone's changes show on everyone's screen as they're made, and so does where everyone is: each person has a color, their caret and selection show in it with their name, and in a presentation or workbook the slide or sheet list has a dot in their color where they are. The name shows while they move and fades after a few seconds; point at the top of their caret to see it again. The person sharing keeps the file. Their tab saves and autosaves it as usual, with everyone's changes. Everyone else's tab shows **On <name>'s computer** where the save status usually is, and has nothing to save or lose when it closes. **Save As** keeps a copy of your own. When two people type in the same paragraph or change different shapes on one slide at the same moment, both changes count. When the changes can't both count, such as two values typed into one cell or two edits to the same words, the first counts. The second is undone, and a note in the top right corner tells the person who made it. **Put back** in the note puts their change in over the other one, and **Dismiss** leaves it. In a workbook, a value you're typing stays with its cell when someone inserts or deletes rows or columns around it. If they delete the cell itself, **Copy text** in the note copies what you typed. Undo takes back only your own changes, wherever they are now, and keeps what others changed around them. If someone has changed the same words, shape or cell since, that change of yours stays, a note in the corner says so, and undo takes back the one before it. An AI agent’s changes have [their own undo](#ai-agents).

Everyone needs the same version of Writan as the person sharing, because two versions can apply the same edit differently. Some versions work together, when nothing about editing changed between them. Someone with another version is told so when they type the code. They can update, or open the document in their browser, which uses the right version by itself. If yours is the older one, they're asked to have you update.

If someone's connection drops, or a computer goes to sleep, a bar above their document says so. They can keep editing. Their copy reconnects by itself, without asking you again, and their changes go then.

Comments in a Word document are shared too. A comment, a reply, and resolving, reopening or deleting one show for everyone straight away, each under the name of whoever wrote it, and the person sharing saves them all in the file. A comment stays on its text as others edit around it. If the text it's on is deleted, the comment stays in the list with that text struck through, and goes back on it if the text comes back. If someone replies to a comment while someone else deletes it, both the comment and the reply stay. A workbook's comments and notes are shared the same way, and stay with their cells. If two people comment on the same cell at the same moment, the second becomes a reply to the first. So are a presentation's, and a comment on some words stays on them as others type.

To come back to a document someone let you into, open Writan's Home. **Shared with me** lists those documents, with who shares each, the last opened first. **Show all** shows the rest of a long list. Click one and it opens again, without a code and without asking them, for as long as they share it. If it can't open, Writan says why, such as that their computer can't be reached. **Remove from list** in an entry's **More** menu takes it off. An entry also goes by itself when sharing stops while you're in the document.

To take someone out of the document, click the button beside their name in the panel (**Remove**), also when they aren't there at the moment. They stop seeing changes at once, and so do AI agents that joined through them. They're told, and their tab stays open as a copy of their own, with everything they typed. The code changes, so they can only come back if you give them the new one and let them in again. Anyone who asked to join with the old code and is still waiting has to ask again with the new one. If two people have the same name, the second is listed as “Lee (2)”, and the color beside it is the one on their caret.

**Stop sharing** in the same panel ends it for everyone, and so does closing the tab or quitting. Writan first gets the changes the others have just made, which takes a moment, and 15 seconds at most. When you have to wait, it says whose it's waiting for, and **Don't Wait** goes on without them. Anyone whose last changes came too late is told, and still has them in their own copy. If your own last changes didn't all reach the others, they're told that too. The others are told you stopped, in a bar above the document. Their tab stays open as an unsaved copy of their own, and **Save a Copy…** in the bar saves it. The panel lists who's in the document. Anyone with the code can join or ask to join while it works, so give it only to people you mean to. AI agents don't need the code. They join through Writan's MCP server, described below. An agent on the computer of someone who joined asks to join like a person does, and you let it in the same way, without words to compare.

People who don't have Writan can join in their browser. When a document is shared over the internet, **Copy link** in the panel copies a link to it. Whoever opens the link types their name, says whether Writan may send anonymous usage data, and asks to join like anyone with the code; you compare the two words and let them in the same way. They edit the document in the browser, with nothing to install, and can download a copy. The browser remembers their answers, so they're asked once. The link works for as long as the code does. AI agents can't join through a browser.

A note in the top right corner, under **Share**, says when someone joins or leaves. It stays a few seconds, and clicks go through it.

## AI agents

AI agents can join a Word document, presentation or workbook you have open, shared or not, and edit it with you, the way a person would: everyone sees the agent's caret, its changes, and its name and logo. You see your own agent as Claude; the people you share with see it as yours, like Ada's Claude, and you see theirs that way too. **Let agents into your documents** in **Settings › AI agents** is on unless you turn it off. The page gives the address agents connect to through MCP, `http://127.0.0.1:47815/mcp` unless another app had that port. Every agent uses the same address, and it stays the same.

By default, the desktop app stops its MCP server when you quit. Turn on **Run MCP in the background** in **Settings › AI agents** to keep the server running after you quit and start it at login. This also lets agents open Writan when they need it.

For an agent on this computer, **Connect** sets it up in Claude Code, Codex, Antigravity, Grok Build, Hermes Agent or Pi: it adds Writan's MCP server, which tells the agent how to work alongside people. Start a new session in the agent afterwards. An agent counts as installed when Writan finds its command (`claude`, `codex`, `agy`, `grok`, `hermes` or `pi`), on Writan's own PATH or on the one a new terminal gets. The welcome screen on first launch lists only installed agents and has no agents step when there are none. **Settings › AI agents** lists all six and says which aren't installed. It checks again when you come back to Writan, so an agent you install while Writan is open shows up. Writan keeps the address up to date itself after an update, so there's nothing to update by hand. An agent set up with an older address, which had a secret in it, still connects, and Writan changes it to the new address. Writan 1.1 and earlier also added a skill; Writan now takes its own copies back out, and leaves any other skill alone. Pi needs version 0.99 or later, which reads MCP servers itself; it finds Writan's tools with `tool_search` when a conversation needs them. Any other agent that takes a remote MCP server can use the address too, with nothing else to add. For an agent on your other devices, click **Share on Tailscale**. Writan asks Tailscale to serve the MCP address on your tailnet, at this computer's name, like `https://macbook.tail1234.ts.net:47815/mcp`, and shows the address to copy. The first time, Tailscale may open a page in your browser to turn on HTTPS for your tailnet. Tailscale keeps serving it after a restart, until you click **Turn off**. Only devices on your tailnet can reach it. An agent there can edit the documents you have open, but only an agent on this computer can open or save files by path.

Then ask the agent to work on a document. One that isn't shared stays between you and your agents, and the share button shows who's in it; sharing it later keeps them in. When the first agent joins a document, the document's undo history starts over, as it does when you share it. It works like another person in the document. It can read it, see slides and pages as pictures, see where everyone is, and wait for someone else's changes and see what they changed. In Word it can write, delete, style and format paragraphs, make lists and tables, start a paragraph on a new page, set the header and footer (with page numbers), put in, resize and crop pictures, and add captions, cross-references, bookmarks and tables of contents and bring them up to date. In presentations it can write and format text, move, resize, turn, crop and restack pictures and shapes, add text boxes, shapes, tables and pictures, add, copy, move, hide and delete slides, comment on slides and shapes, react to comments and assign them, add, change and order animations, add charts and change them, set a slide's background color, change layouts, masters and theme colors and fonts, set the slide number, date and footer, change sections, and change the slide size. In workbooks it can write and format cells, replace text, size, hide, group, insert and delete rows and columns, make, change and refresh PivotTables, add, change, use and remove slicers and timelines, add, change and delete sparklines, merge and unmerge cells, set up how a sheet prints, add, change, move, resize and delete charts, with each series' type, trendlines and error bars, and add, rename, move and delete sheets. It can find text, undo and redo its own changes, and each change tells it what it did. An agent can send up to 100 changes to one document in a single `batch` call, such as the slides of a new deck, which saves it a round trip per change. On this computer it can also open a file or a new document, and save one that isn't someone else's. An agent on another computer can only send pictures it has; only one on this computer can have Writan open a file or download a picture. It can only work on documents open in Writan, and it leaves a document when it's done without closing its tab. Any program on this computer can reach the MCP server, and so can every device on your tailnet once you share it there, so any of them can edit those documents.

An agent's edits aren't in your undo history. Once it has made some, an undo button appears in the title bar, and pressing ⌘Z (Ctrl+Z) with nothing of your own left to undo opens the same panel. **Last edit** takes back the agent's most recent edit, and **All edits** takes back everything it did. Your edits and everyone else's stay, including those made after the agent's. Where someone has since changed what the agent wrote, such as a word in its paragraph, that part stays as it is and the panel says so. ⌘Z brings the agent's edits back. This works after the agent leaves too, until you close the document or an agent joins it again.

Agents in the same document, yours and the agents of people you share with, see each other's edits, carets and names. An agent asks before deleting or rewriting a paragraph someone else wrote. In Word, agents name paragraphs by short ids like #k3f9x2, which stay the same while others add paragraphs above. An agent that joins later sees who wrote each paragraph, including people and agents who have left.

Agents look at their work. `view_document` gives the agent a picture of the slide, page or cells it asks for: a screenshot of just that part when all of it is on screen in Writan's window, as you see it, and otherwise a picture Writan draws with its own layout engine and the real fonts. Writan's MCP server tells agents to look after they change a document and to run the layout check (`check_document`) before they finish. `fix_problem` makes the same fixes as the Check block's buttons.

### Ask at the caret

In the Writan app, select something in a Word document, presentation or workbook and press ⌘J (Ctrl+J on Windows and Linux), or pick **Edit › Ask an Agent…**. A box opens at the selection. Type what you want, like "make this a table" or "fill this from Q3.xlsx in Finance", and press Enter. Writan starts your own Claude Code, Codex, Antigravity, Grok Build, Hermes Agent or Pi with no window, in the document's folder, and tells it which document and what you selected. The agent joins the document like any agent, and while it works its name stays over its caret with a pulsing dot and a stop button. While it starts, and whenever its caret is out of view, a note at the selection says it's working, with its own stop button. When the agent finishes, it leaves the document and its last reply shows at the selection for a few seconds. If it can't start or fails, the note says why. **Try again** in the note, or ⌘J, opens the box with what you typed, to change it or send it again.

The box offers the agents you connected in **Settings › AI agents** and starts with the one you picked last. Nothing is sent until you press Enter, and Esc closes the box. The agent runs signed in as you, with your own settings and permissions. Writan only lets it use Writan's own MCP tools for that run, so it doesn't stop to ask before each edit: Claude Code gets `--allowedTools mcp__writan`, Codex approves the `writan` server's tools, Antigravity gets `mcp(writan/*)` and Grok Build gets `MCPTool(writan__*)`. Pi asks before no tool, and Hermes Agent trusts an MCP server's tools unless the server is set to `trust: untrusted`, so they need nothing added. Anything else, like running a command or reading files outside the folder, follows your agent's own rules, and a step that would need your approval is refused, because a run with no window can't ask.

## Layout check

The **Check** block in the inspector of a presentation, Word document or workbook lists what's wrong with the layout. Right-click the inspector to show it. Click **Check layout** to start. Writan measures the text with the fonts this computer has and its own layout engine, the same ones that draw the document, so what it finds is what shows. After the first check, the list follows your changes. Click a problem to go to it. Its button fixes it, and undo takes the fix back. Hard-to-read text has no button when no single color would read on everything behind it, and the problem says so.

- **Presentations:** text that runs past its box, titles that sit somewhere else or look different than on the other slides with the same layout, shapes a few pixels off lining up with another, a few shapes in another font than the rest of the deck, titles in another size, text that's hard to read on what's behind it, and fonts this computer doesn't have.
- **Word documents:** a paragraph's first line alone at the bottom of a page or its last line alone at the top, empty headings, a few paragraphs in another font or size than the rest of their style, and fonts this computer doesn't have.
- **Workbooks:** numbers stored as text, which sums and sorting skip, formulas that refer to a deleted cell (`#REF!`), and charts on top of cells with something in them. Text with a leading zero, like an ID, counts as meant to be text. A broken formula has no fix button, since only you know which cell it should use.

Fonts with the same widths as Office's own, like Carlito for Calibri, don't count as missing, because the layout is the same. The same check runs for AI agents (`check_document`) and from a terminal (`writan check`), with the same results.

## Fonts

Word documents use open-licensed stand-ins for Calibri, Cambria, Arial, Arial Narrow, Times New Roman and Courier New, with the same widths, so lines break where Word breaks them. Where the computer has the real font, documents use it. Linux doesn't come with Microsoft's fonts, so unless you install them yourself the stand-ins always show: Liberation Sans, Serif and Mono for Arial, Times New Roman and Courier New, Writan Sans Narrow for Arial Narrow, and Carlito and Caladea for Calibri and Cambria.

An exported PDF holds the fonts the document shows in. When the computer has the document's font, such as Times New Roman or Calibri Light on Windows or Helvetica on a Mac, the PDF embeds that font. Otherwise it embeds the stand-in. Only the letters the document uses are embedded.

## Appearance

**Settings › Appearance** picks light, dark or the system's setting (⇧⌘L switches), and a color theme for each: click a theme's sun or moon to use it for just that appearance. **Change theme…** in the command palette (⌃⌘T on a Mac, Ctrl+Alt+A on Windows and Linux) picks one without opening Settings.

Besides Writan's own, five built-in themes each take one color: Clay, Saffron, Fern, Tide and Lilac. Each has a light and a dark version, which follows light or dark mode. **Add theme** brings in well-known ones like Tokyo Night, Dracula or Catppuccin. The older Iris, Rose, Grove, Ocean and Ember themes are gone. If you used one, Writan switches to its own theme.

Every theme stays readable, whether it's built in, imported or your own. Where a theme's text would be hard to read on a panel, field, menu or selection, Writan uses the nearest shade of the same color that reads: at least 7:1 contrast for text on the sidebars and blocks, and at least 4.5:1 for text everywhere else. The accent and the sidebars get the same treatment, so buttons stand out and the panels keep their layers. The Writan logo takes the theme's accent color.

### Dark pages

In dark mode, Word, PowerPoint, Excel and PDF documents show dark pages with light text. Colors the author picked are turned to the same hue at a lightness that reads on the dark page: a dark-blue heading becomes light blue, a black table border becomes a light line, and a pale cell fill becomes a dark one. An Excel chart turns dark too, and its bars and lines keep their colors. Pictures and charts on slides keep their real colors. A slide with a dark or picture background, and a scanned PDF page, stays as it is. In a PDF, a picture with see-through parts, like a logo, turns with the page, so a black logo stays readable.

The file never changes. Saving, printing, exporting, sharing and what others see in light mode all use the real colors. To check how a page prints, click the half-filled circle in the bar under the document to see the real white page, and click it again to go back. The choice is kept. **Dark pages in dark mode** in **Settings › Appearance**, and the command of that name in the command palette, switch it too, so pages can stay white in dark mode. To keep only PDFs white, like a textbook that looks wrong on a dark page, turn off **Dark PDF pages** under it. Word, PowerPoint and Excel pages stay dark. A theme sets the dark page's color with `page` in its dark colors, like `"variants": { "dark": { "page": "#202124" } }`.

### Omarchy

On [Omarchy](https://omarchy.org), Settings lists an **Omarchy** theme after the built-in ones. It takes the colors of the Omarchy theme in use from its `colors.toml`, Omarchy's monospace font, and Hyprland's corner radius. If you haven't picked a theme in Writan, Writan uses it. Switching theme in Omarchy changes Writan's colors at once. A change to the corners shows on the next theme switch or the next time Writan opens. On other systems the Omarchy theme isn't listed.

While Writan uses the Omarchy theme, its icon in Omarchy's launcher and dock is drawn like Omarchy's own apps. Under the Papercraft icon set it's the W on its own in the theme's colors, and under Arcade it's the W in pixels. With any other Writan theme, the launcher and dock show Writan's own icon. Switching theme in Writan swaps the icon straight away. For the Omarchy-style icon, Writan adds `~/.config/omarchy/icons/papercraft/writan.svg.tpl` and `~/.config/omarchy/icons/arcade/writan.svg.tpl`, and Omarchy draws them again on every theme switch. Another theme takes those files out again. Writan never changes or deletes a file there it didn't write. The Original icon set always shows Writan's own icon. To keep Writan's own icon under Papercraft or Arcade with the Omarchy theme too, delete that set's file, and Writan won't add it again. To draw your own, edit the file and delete the comment at its top, so Writan leaves it alone. Omarchy 3 has no icon sets and keeps Writan's own icon.

Hyprland tiles windows on Omarchy, so Writan draws no window buttons or title bar area there, and its window can be as small as 360 by 240 pixels. Close it with Hyprland's keys (Super+W by default). The layout fits any tile, as it fits any small window (see [Small windows](#small-windows)).

### Your own themes

**Create theme** opens the theme editor beside the app, starting from the theme you're using, and the whole window shows your changes as you make them. A theme is an accent and two tones, one for light and one for dark, that tint every panel, border and piece of text. Turn on **Every color** to set any single color for one appearance, like the sidebars or the selection. The pointer button picks a color from the app: click anything in Writan and the editor jumps to the color that paints it. **Custom CSS** changes what colors can't, after Writan's own styles. It can't load files: `@import`, `image-set()` and `url()` other than `data:` are left out, so a theme someone sends you can't send what's on your screen anywhere.

A theme's **⋯** menu edits, duplicates, exports (as a .json file) or deletes it.

### Adding themes

**Add theme** searches community color themes on [Open VSX](https://open-vsx.org), the open registry of VS Code extensions, and adds the ones with an open license. Writan takes their window colors: one with a light and a dark version becomes one theme with both. It also adds theme files: ones exported from Writan or [T3 Code](https://github.com/pingdotgg/t3code), and VS Code color themes.

### The themes folder and agents

Themes saved as `<name>.json` in the themes folder show up in Settings as you save them (**Show folder** opens it). A JPEG, PNG or WebP picture of up to 16 MB beside one, like `dusk.jpg` beside `dusk.json`, becomes its background, which its CSS shows with `var(--theme-background-image)`. A theme file looks like this:

```json
{
  "name": "Dusk",
  "accent": "#7aa2f7",
  "light": "#dfe3f5",
  "dark": "#1a1b26",
  "variants": { "dark": { "panel": "#16161e" } },
  "css": ".titlebar { border-bottom: 1px solid var(--accent); }"
}
```

An agent on this computer with Writan's MCP server can restyle Writan for you: ask it, for example, to "give Writan a solarized theme". It publishes a theme to the themes folder, switches Writan to it and looks at the window to check. Ask it to go back to Writan's own theme to undo it. A theme is for colors, a background picture and CSS. For anything else, the agent changes the interface itself, as the next section says.

This all follows [T3 Code](https://github.com/pingdotgg/t3code)'s themes.

**App icon** offers Dark (the default), Accent and Light, with the logo in the theme's accent color. On macOS, it updates the Dock icon and sets a custom icon on the app bundle so the choice stays in Finder and the Dock after you quit. When Writan is in the Dock, the Dock restarts once to drop the icon it cached, so it blinks for a moment. On Windows, it updates Writan's shortcuts in the Start menu, desktop and pinned taskbar, and Writan's taskbar button follows a few seconds later. A pinned button keeps the old picture until File Explorer restarts, as it does when you sign out and back in. On Linux, it updates the window icon and writes user overrides under `~/.local/share/icons/hicolor`. The choice is saved and applied again after updates.

### Changing the interface

Themes change colors. For anything else, an agent on this computer can change Writan's interface itself. Ask it to put the sidebar on the other side, below the document or floating over it, to square off the tabs, or to add a button. Writan's interface is open source, so the agent gets the source of your version, changes it, builds it and asks Writan to load the build. Only the interface changes. Opening and saving files, sharing and the agents' server stay as installed, and the agent builds with the Office engines of the Writan you have.

When an agent asks to load a changed interface, Writan asks you first, because one can do anything Writan's own can, including opening, changing and deleting your files. Allow it only if you asked for it. While it's in use, Writan reloads it each time the agent builds it again, and the agent looks at the window to check its work. Your settings, open tabs and unsaved changes carry over. A **Changed interface** badge sits in the window's corner.

To go back to Writan's own, click the badge, choose **View › Use Writan's Own Interface** on macOS, or click **Use default** under **Settings › Appearance › Interface**. If the changed interface hides those, hold Shift while Writan starts, or run `writan --default-frontend`. On a Mac, the command works when Writan isn't open, and a command line installed before this version needs installing again to know it. A changed interface that doesn't show anything within 20 seconds is replaced by Writan's own until the agent builds it again. It works only with the version of Writan it was built from, so after an update Writan starts with its own and says so, and the agent builds it again from the new version. To load a build yourself, click **Load…** under **Settings › Appearance › Interface** and pick the folder that `npm run frontend` wrote.

Agents keep the interfaces they change in Writan's interfaces folder, each in its own folder, and Writan doesn't load an agent's interface from anywhere else. **Load…** opens there, so you can go back to one you used before: pick the `dist-frontend` folder inside it. Delete an interface's folder to remove it. Agents read the steps from Writan's MCP server, in `read_app_frontend` with `guide: true`.

## Command line

Like `code` for VS Code, `writan` opens things from a terminal. The same command runs Writan's MCP server for AI agents and says what's running, on macOS, Windows and Linux:

```sh
writan .              # this folder, in the folder sidebar
writan notes.md       # a file; a new Markdown, text or LaTeX file is created empty
writan a.pdf b.docx   # several files, each in a tab
writan mcp            # the MCP server for AI agents, in the foreground
writan status         # whether Writan and its MCP server are running, and the server's address
writan status --json  # the same, for scripts and agents
writan check deck.pptx         # the layout check's problems, one a line
writan check deck.pptx --json  # the same, for scripts and agents
writan render deck.pptx        # each slide as deck-1.png, deck-2.png… in this folder
writan render report.docx --out pages --width 1600   # each page, 1600 pixels wide, in pages/
writan --as docx report.pdf # the PDF as a Word document, in a new tab
writan --default-frontend   # start with Writan's own interface, not a changed one
```

`writan check` and `writan render` read PowerPoint, Word and Excel files without opening a window, so agents that make documents with other tools can see and check them. They use Writan's own layout engine and this computer's fonts, which is what Writan shows. A workbook renders as one picture per sheet, named with the sheet's number and name, showing the cells in use up to 1,000 rows and 100 columns, at most four times their size. `writan check` exits with 1 when it finds problems, 0 when it finds none, and 2 when it can't read the file. They work while Writan is open and don't disturb it. On Linux they need a desktop session; on a server, run them under `xvfb-run` (and `dbus-run-session`, or each run waits for the missing session bus).

`writan mcp` runs the server in your terminal even with **Run MCP in the background** off. It needs **Settings › AI agents › Let agents into your documents** on, and it stops at once if the server is already running. To open a file or folder named `mcp`, `status`, `check` or `render`, write `writan ./mcp`.

On a Mac, install it from **Settings › General › Command line**, or with **Install the writan command in PATH** in the command palette. It goes in `/usr/local/bin`, which usually asks for your password. It runs the app it was installed from, and finds Writan by its app ID if you moved the app. A command installed by Writan 1.1 or older only opens files. Settings offers to update it. On Debian and Ubuntu the .deb puts `writan` on the PATH already. `/usr/bin/workspace` is a wrapper that runs `writan`, so an update started by the old command can restart the app. On Windows the installer adds `writan` to your PATH. Open a new terminal after installing. On Windows and Linux, running it while Writan is open hands the files to the open window instead of starting a second copy.

## Right-click a file or folder

Right-click a file or folder outside Writan and pick **Open in Writan**, or **Open as Word document in Writan** on a PDF. The PDF opens as a Word document the way **Edit as Word document** makes one. The PDF's tab shows the progress and closes when the Word copy opens, unless the PDF was already open. Both work while Writan is closed: they open it. Scripts get the same with `writan --as docx report.pdf`.

- **Mac:** in Finder, under **Quick Actions** or **Services**. If they don't show, open Writan from Applications once.
- **Windows:** in File Explorer. On Windows 11 they're under **Show more options**. **Open in Writan** is also on the empty part of a folder's window, for that folder.
- **Linux:** in Dolphin and Nemo. GNOME Files shows them when nautilus-python is installed (`python3-nautilus` on Debian and Ubuntu, `nautilus-python` on Fedora and Arch). In other file managers, use **Open With › Writan**.

**Open in Writan** shows on folders and on the file types Writan opens. On a Mac, in Dolphin and in Nemo it leaves out text files, because those menus would also show it on source code.

## Default apps

On a Mac or Windows, the onboarding on first launch asks which file types Writan should open, and **Settings › General › Default apps** can change that later. On Windows, each one is confirmed in Windows' own Default apps settings. Writan also appears in every Open With menu.
