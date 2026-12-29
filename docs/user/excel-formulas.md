# Formulas in Excel

Writan calculates formulas as you type, with all of Excel's functions except [a few that need something outside the workbook](#functions-writan-doesnt-calculate).

## Type a formula

1. Type `=` in a cell. A list of functions opens. Keep typing to narrow it, and press Tab to insert one.
2. Click or drag over cells to put them in the formula. To use cells on another sheet, click that sheet in the list first.
3. Press Enter.

While you point at cells, ⇧-click stretches the last reference to a range, and ⌘-click adds another. Inside a function, a hint shows what it takes next.

To copy a formula to other cells, [fill them](excel.md#fill-cells). References move along unless you fix them with `$`, as in `$A$1`.

## Use a table's columns by name

In a [table](excel-data.md#make-a-table), formulas can use column names, so they stay readable:

| Formula | Result |
| --- | --- |
| `=[@Bags]*[@Price]` | Multiplies the two columns in the same row. Works in a cell of the table. |
| `=SUM(Sales[Amount])` | Adds up the column **Amount** of the table **Sales**. Works anywhere in the workbook. |

Formulas follow when you rename the table or a column, and take in the rows you [add to the table](excel-data.md#add-rows-and-columns). A formula you type in an empty column of a table fills the column.

## Fill several cells from one formula

Some formulas give more than one value. Type them in one cell, and the results fill the cells below and to the right:

- `=SORT(A2:A50)` lists the values in order.
- `=UNIQUE(A2:A50)` lists each value once.
- `=A1:A9*2` doubles nine cells.

The filled area grows and shrinks with the data. If the formula is in C1, `C1#` means everything it fills, as in `=SUM(C1#)`. To change the results, change the formula in the first cell.

**`#SPILL!`** means the results don't fit. Something else is in one of the cells, some of them are merged, or the sheet ends there. Clear the cells and the results show.

## Name parts of a formula

`LET` gives a value a name, so you don't have to repeat it:

```
=LET(total, SUM(B2:B9), IF(total>1000, total*0.9, total))
```

`LAMBDA` makes a function of your own. Give it a [name](excel.md#name-a-range) to use it throughout the workbook. For example, name `=LAMBDA(price, price*1.2)` **WithTax**, then type `=WithTax(B2)`.

## Formulas that refer to another workbook

Writan can't read cells of another workbook from a formula.

- **In a file you open**, such a formula keeps the result Excel saved. It doesn't change when you edit the cells it uses.
- **A new one you type** shows an error in Writan. If the file already has a link to that workbook, as in `[1]Rates!$B$2`, Excel works it out when it opens the file. Otherwise, copy the values into this workbook.

To show cells of a workbook in a Word document or presentation, see [Linked Excel](linked-excel.md).

## Functions Writan doesn't calculate

- **Need an online service:** `DETECTLANGUAGE`, `FIELDVALUE`, `IMAGE`, `PY`, `STOCKHISTORY`, `TRANSLATE`, `WEBSERVICE`
- **Need a data cube:** `CUBEKPIMEMBER`, `CUBEMEMBER`, `CUBEMEMBERPROPERTY`, `CUBERANKEDMEMBER`, `CUBESET`, `CUBESETCOUNT`, `CUBEVALUE`
- **Need another program:** `CALL`, `REGISTER.ID`, `RTD`

A formula that came with the file keeps the result Excel saved, and so does every formula that depends on it. After an edit, a small gray mark in the top-left corner of the cell shows that it wasn't recalculated. When you save, Writan tells Excel to recalculate the workbook the next time it's opened there.

A new formula with one of these functions shows an error in Writan.

## Circular references

If a formula depends on its own cell, Writan warns you, and the formula shows 0. **Circular reference** below the sheet takes you to the cell.

## Limits

- Writan doesn't repeat calculations for workbooks with iterative calculation turned on. Circular formulas in them keep the results Excel saved.
- The `FORECAST.ETS` functions give results close to Excel's, but not the same.
- `CELL` can't tell where the workbook is saved, and `INFO` can't tell about the computer.
