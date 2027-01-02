# Excel

Writan opens and edits Excel workbooks (`.xlsx`), and saves them in the same format. The sheets are listed on the left, the formula bar is above the cells, and the inspector is on the right. See [File types](file-types.md) for older workbooks, templates and files with macros, and [CSV files](csv.md) for those.

Some sections of the inspector are hidden at first: **Conditional formatting**, **Data validation**, **Rows and columns**, **Page setup**, **Sheet**, **Check** and **File**. Right-click the inspector to show them.

## Work with sheets

Click **+** above the list to add a sheet, and double-click a name to change it. Right-click a sheet to move it up or down, hide it, show a hidden one or delete it.

## Type in cells

Type to replace what's in a cell. Double-click it or press F2 to change what's there. Esc cancels, and ⌥↩ starts a new line in the cell.

Amounts, dates and percentages such as `$1,250.00`, `3/15/2026` and `12%` become numbers with that format. In a cell formatted as **Text**, everything stays as you typed it. For formulas, see [Formulas](excel-formulas.md).

⌘ with an arrow key goes to the edge of the data. Select several cells to see their average, count and sum below the sheet.

## Fill cells

Drag the small square at the corner of the selection over the cells to fill. Writan continues numbers, dates, weekdays, months, quarters and labels such as `Item 1`, and copies anything else. Double-click the square to fill down as far as the column beside it goes.

## Format cells

**Cells** in the inspector has the number format, font, colors and fill. **Alignment** has text position, **Merge**, **Wrap**, **Shrink** and **Borders**.

- **Number format of your own:** pick **Custom…**, type it and press Enter, for example `0 kg`.
- **Part of a cell's text:** double-click the cell, select some letters, then format them. **Superscript** and **Subscript** show while letters are selected.
- **Whole rows and columns:** click their headings first. New cells in them take the format.
- **Copy a format:** use the [format painter](format-painter.md).

Merging keeps only the content of the top-left cell. Writan asks first when other cells have something in them, and undo brings it back.

## Change rows and columns

Right-click a heading to insert, delete, hide or [group](excel-data.md#group-rows-and-columns) rows or columns. Select several first to insert as many. A double line between headings marks hidden ones. To show them, select the headings on both sides, right-click them and pick **Show hidden rows** or **Show hidden columns**.

Drag the edge of a heading to resize it. Double-click a column's edge to fit it to its contents.

## Keep headings in view

Right-click the first cell that should scroll, such as B2, and pick **Freeze panes at B2**. The rows above it and the columns to its left stay in view. **Freeze panes** under **Rows and columns** can also freeze only the top row or first column.

## Copy and paste

Copied cells keep their formulas, formats, merged cells, links, comments, sparklines, conditional formatting and data validation. A copied block repeats to fill a larger selection.

⇧⌘V pastes only the values. When you cut cells and paste them, formulas, names and charts that use them follow.

In a [filtered list](excel-data.md#filter), copied rows go on the rows that show, one after another. Cut cells can't skip hidden rows, so click **Show all** before you paste them there, or copy them instead.

## Comments and notes

People can answer and resolve a comment. A note is plain text on a cell. A purple corner marks a comment and a red one a note. Rest the pointer on the cell to read it.

- **Add a comment:** press ⌥⌘A (Ctrl+Alt+M on Windows and Linux).
- **Add a note:** press ⇧F2.
- **Keep a note in view:** right-click its cell and pick **Always show note**. You can then drag and resize it.
- **Let people answer a note:** right-click its cell and pick **Convert to comment**.

**Comments** in the inspector lists all of them on the sheet. Anyone can change a note, but only the person who wrote a comment can change its text.

## Links

Press ⇧⌘K to link the selected cell. Type one of these:

- a web page or email address
- a place in the workbook, such as `Sheet2!A1` or a name
- a file, such as `Budget.xlsx`, or a place in it, such as `Budget.xlsx#Sheet2!A1`

⌘-click a cell to open its link. A web or email address you type in a cell becomes a link by itself. Undo removes the link and keeps the text.

## Name a range

1. Select the cells.
2. Click **Names…** under **Sheet** in the inspector, then **Add name**.
3. Type a name, such as `Sales`, and click **Done**.

You can then write `=SUM(Sales)`. A name can also stand for a formula. Formulas follow when you rename it.

## Protect a sheet

1. Select the cells people may still change, and untick **Lock the selected cells** under **Sheet** in the inspector. All cells are locked to begin with.
2. Click **Protect sheet…**.
3. Tick what people can still do, and type a password if you want one.

Protecting a sheet, or unprotecting it, clears the undo history. It doesn't encrypt the file. To do that, [give the file a password](file-types.md#passwords).

## Right-to-left sheets

Turn on **Right to left** under **Sheet** to put column A at the right.

## Limits

- You can select only one block of cells at a time.
- Protecting a workbook's structure isn't followed, so sheets can still be added, moved and deleted. A range with its own password stays locked.
- You can't mention people in a comment. Mentions already in a file are kept.
- **Paste** in the right-click menu brings only text once you've been in another app. Paste with ⌘V to get formulas and formats too.
- Frozen rows and columns that don't leave room for the rest scroll with it until the window is bigger or zoomed out.
- One fill stops at 100,000 cells.
