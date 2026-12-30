# Charts and sparklines in Excel

Turn cells into a chart that follows them, or put a small chart inside a cell. For charts on slides, see [Charts in PowerPoint](powerpoint-charts.md).

## Insert a chart

1. Select the cells. Include the names in the first row and column.
2. Click **Chart** under **Insert** in the inspector and pick a kind.

Drag the chart to move it, and its handles to resize it. Press Delete to remove it. Click the chart to change its type, title, data, colors, legend and axis titles in the inspector. To chart other cells, type them in **Data**.

Some kinds need their columns in a certain order:

| Chart | Columns |
| --- | --- |
| **Bubble** | x, y and size. Add more pairs of y and size for more series. |
| **Stock** | High, low and close. The opening price can come before them, and the volume before that. |
| **Combo**, **Surface** | At least two series. |

A chart made from a [PivotTable](excel-pivottables.md#make-a-chart-of-it) shows all of it.

## Mix columns and lines

Choose **Combo** to draw the last series as a line over columns. Under **Series**, pick a series and its **Type** to draw it as columns, a line, an area or dots.

Turn on **Second axis** when a series has much larger or smaller values than the others.

## Add a trendline or error bars

Click **+** beside **Trendlines** or **Error bars**.

- **Trendlines** can be straight, exponential, logarithmic, polynomial, power or a moving average. They can go on past the data, and show their equation and R². A stacked series can't have one.
- **Error bars** can be a fixed amount, a percentage, standard deviations, the standard error, or amounts from cells.

## Put a small chart in a cell

1. Select the data, one row for each sparkline.
2. Click **Chart** under **Insert** and pick **Sparklines…**.
3. Pick **Line**, **Column** or **Win/loss**, check the cells they go in, and click **Insert**.

Select a cell with a sparkline to change its type, data and colors, mark points such as the highest and lowest, or set its scale.

Sparklines made together change together. **Ungroup** lets the selected ones differ, and **Group** joins them again. Drag the fill handle of a cell with a sparkline to make more.

## Limits

- Newer kinds of charts, such as waterfall, treemap and histogram, don't show on a sheet.
- Axis limits, gridlines and data labels show as the file has them, but can't be changed.
- 3-D column, line, area and pie charts are drawn flat.
- In a pie of pie or bar of pie, you can't choose which slices go in the second plot.
- Text boxes inside a chart don't show.
- A sparkline's date axis and right-to-left order show, but can't be changed.
