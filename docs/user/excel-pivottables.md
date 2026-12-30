# PivotTables, slicers and timelines

A PivotTable sums up a list by the values in its columns, such as sales by region and month. Slicers and timelines are buttons on the sheet that filter it.

## Make a PivotTable

1. Click a cell in a list or table. Every column needs a name in the first row.
2. Click **Make PivotTable…** under **Table** in the inspector.
3. Choose a new sheet or a cell, and click **Make**.
4. Tick the fields you want in the inspector. Numbers go to **Values** and everything else to **Rows**.

Drag fields between **Filters**, **Columns**, **Rows** and **Values** to rearrange them, or out of an area to remove them.

The inspector shows these sections whenever a cell of a PivotTable is selected, also for ones that came with a file.

## Update it when the data changes

A PivotTable doesn't follow its data by itself. Click **Refresh**, or **Refresh all** for every one in the workbook. To do it each time the workbook opens, turn on **Refresh when the workbook opens** under **Options**.

## Change how values are calculated

Click a value under **Values** and pick **Value settings…**.

- **Summarize by:** sum, count, average, max, min, product, standard deviation or variance.
- **Show:** the value itself, or a share of a total, a difference from another item, a running total or a rank.
- **Format:** the number format.

For a value worked out from other fields, such as `Sales / Units`, click the calculator button beside **Fields**. To combine items of one field, click the field under **Rows** or **Columns** and pick **Add a calculated item…**.

## Sort, filter and group

- **Sort or filter:** use the buttons on the PivotTable. You can sort by name or by a value, and show items you pick, items that match a condition, or the largest and smallest.
- **Order by hand:** right-click an item and pick **Move up** or **Move down**.
- **Group dates or numbers:** right-click an item and pick **Group…**. Dates go in years, quarters, months, days or smaller units, and numbers in steps.
- **Group items you choose:** select them, right-click and pick **Group these items**.

Double-click an item to fold or open it. Type over a label to rename it.

## See the rows behind a value

Double-click a value. The rows it sums up are listed on a new sheet.

## Change the look

**Design** has the styles, the form (**Compact**, **Outline** or **Tabular**), subtotals and totals. **Options** sets what empty cells and errors show.

## Make a chart of it

Select a cell of the PivotTable and click **Chart** under **Insert**. The chart shows the whole PivotTable and changes with it. Scatter, bubble and stock charts can't show a PivotTable.

## Filter with slicers and timelines

A slicer has a button for each value of a field. A timeline has a bar of years, quarters, months or days.

1. Select a cell of a table and click **Insert slicers…**, or a cell of a PivotTable and click **Slicers…**.
2. For dates in a PivotTable, you can choose **Timelines**.
3. Tick the fields and click **Insert**.

Click a button to show only its rows. ⌘-click adds or removes one, and ⇧-click picks all up to it. On a timeline, click a period or drag over several. The funnel button shows everything again.

Click the caption to select a slicer, then drag it, resize it or press Delete. Deleting it keeps the filter. The inspector changes its look. If several PivotTables use the same data, choose there which ones it filters.

## Limits

- PivotTables and slicers from a data model or an OLAP cube show, but can't be changed.
- A PivotTable whose data is outside the workbook can be rearranged, but only Excel can refresh it.
- A new PivotTable takes its data from the same workbook.
- You can't type over the values of a PivotTable.
- Timelines work only with PivotTables, not with tables.
