# Tables, sorting and rules in Excel

Sort and filter a list, turn it into a table, fold rows away, highlight cells, and control what people can type.

**Conditional formatting**, **Data validation** and **Rows and columns** are hidden in the inspector at first. Right-click the inspector to show them.

## Make a table

1. Click a cell in your list. Its first row should have the column names.
2. Click **Make table** under **Table** in the inspector.

With a cell of the table selected, the same section changes its name and style, and turns the header row, total row and bands on or off. The total row starts with a total for the last column. Type a formula in its other cells to add more.

To rename a column, type over its header. Formulas can [use the columns by name](excel-formulas.md#use-a-tables-columns-by-name).

### Add rows and columns

Type or paste right under the last row, or right beside the last column, and the table takes that in. New rows get the formulas, formats and rules of the rows above. A formula you type in an empty column fills the whole column.

To keep what you typed but not in the table, undo once. The table goes back to its old size, or the formula to its one cell.

To add a row in the middle, right-click a cell and pick **Insert row above**.

On a [protected sheet](excel.md#protect-a-sheet) that allows **Insert rows**, press Tab in the table's last cell to add a row. Its formulas are filled in, and it's locked where the row above is.

## Sort

Click a cell in the column to sort by, then **Sort A to Z** or **Sort Z to A** under **Sort and filter**. Whole rows of the list move together. **Sort by…** sorts by several columns, and lets you say whether the first row is a header.

Rows that are hidden stay where they are.

## Filter

1. Click a cell in the list, then **Filter** under **Sort and filter**.
2. Click the button on a header cell, or press ⌥↓ with that cell selected.
3. Tick the values to show, or pick a condition such as **Contains** or **Between** from **Show**.
4. Click **Apply**.

**Show all** clears the filters, and **Reapply** filters again after you change cells. While a filter is on, copying, formatting, filling, clearing and deleting leave the hidden rows alone.

To filter a table with buttons on the sheet, add [slicers](excel-pivottables.md#filter-with-slicers-and-timelines).

## Group rows and columns

Groups let you fold details away and keep the totals in view.

1. Select the rows or columns by their headings.
2. Right-click them and pick the **Group** command, which names the rows or columns you selected.

A button beside the headings folds or opens the group. The numbered buttons open all groups down to that level. Groups can go inside one another, up to seven deep.

**Group** under **Rows and columns** also has **Clear outline**, and sets whether total rows go above or below their groups.

## Highlight cells with rules

1. Select the cells, then click **Add rule** under **Conditional formatting**.
2. Pick a rule: a comparison, text, blanks, duplicates, top or bottom values, averages, a formula, a color scale, a data bar or icons.
3. Type the value it needs. That can be a number, text, or a cell such as `=B1`.
4. Choose the format and click **Add**.

The section lists the rules on the selected cells, with buttons to edit and delete each one. For icons, you choose the set, where each icon starts, and whether the values show.

## Control what can be typed

1. Select the cells and open **Data validation**.
2. Pick what to allow: a list, a whole number, a decimal, a date, a text length or a formula.
3. For a list, type the choices with commas between them, or the cells that hold them, such as `=$A$1:$A$5`.
4. Choose whether a wrong value is refused (**Refuse**), asks first (**Warn**) or only shows a message (**Inform**).
5. Click **Apply**.

**Message** shows whenever someone selects the cell. The rule checks what people type, not what they paste or fill.

## Limits

- A table doesn't grow while it has a total row, a filter hides some of its rows, or something else is in the new row or column. On a protected sheet, only Tab in the last cell adds a row. Turn off **Total row** to add rows, or insert them inside the table.
- Formulas that say a table's cells by address, such as `=SUM(B2:B9)`, and charts of them don't grow with the table. Use the column's name in formulas, such as `=SUM(Sales[Amount])`.
- A table can't be turned back into plain cells.
- A sheet can have one filter besides those of its tables.
- Filters by color, icon, top 10 or a moving date such as "last month" can't be made. The ones in a file keep their rows hidden, and can be cleared or replaced.
- Date rules, such as "yesterday", and a few other kinds of conditional formatting can only be deleted. The order of rules can't be changed, and a new one goes first.
- Cells with merges can't be sorted or made into a table.
