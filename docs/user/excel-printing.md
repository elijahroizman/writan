# Print an Excel sheet

Press ⌘P to print the open sheet. **File › Export as PDF** makes a PDF of every sheet that isn't hidden. Both use the same page setup. See [Export and print](export-and-print.md) for PDFs in general.

The settings below are in **Page setup** on the inspector's **Document** tab. It's hidden at first: right-click the tab's blocks to show it. Each sheet has its own settings, saved in the file.

If you don't set anything, a sheet prints upright when its columns fit across the page. Otherwise it prints sideways and shrinks, as long as the text stays readable. A wider sheet continues on more pages.

## Make it fit

Choose one of these under the paper size and direction:

- **Fit all columns on one page** is the usual choice for a long list.
- **Fit sheet on one page** suits a small table.
- **Scale by percent** sets the size yourself.

You can also type how many pages wide and tall it should be.

## Print only some cells

Type the cells in **Print area**, for example `A1:F40`. Clear the field to print the whole sheet.

## Repeat headings on every page

Under **Repeat on each page**, type the rows, such as `1:1`, or columns, such as `A:A`.

## Choose where pages break

1. Select a cell in the row or column that should start a new page.
2. Click **Page breaks**, and pick a break above the row or left of the column.

Dotted lines on the sheet show where pages end. They appear once you've printed or changed the page setup. **Page breaks** can hide them. Adding a break turns off fitting to pages in that direction.

## Add a header or footer

Click **Header and footer…**. Each has a left, center and right part. Type in one, or use the buttons to add page numbers, dates, names or a picture. The first page, and odd and even pages, can have their own.

## Choose what else prints

Page setup also has switches for gridlines, row and column headings, and black and white. Gridlines don't print unless you turn them on.

**Comments** prints them at the end of the sheet, or prints the notes that always show in their places. **Errors** sets what cells with errors print.

## Limits

- On a Mac and on Linux, also choose the paper size and direction in the print panel. Writan can't set them there.
- To print several sheets at once, export a PDF and print that.
