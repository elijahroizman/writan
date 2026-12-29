# CSV files

Writan opens `.csv` and `.tsv` files as a sheet and saves them in the same format. You can type, use [formulas](excel-formulas.md), sort, and find and replace, as in a [workbook](excel.md).

## What's kept when you save

A CSV file holds only values. Formulas are saved as their results. Colors, fonts and column widths are lost when you close the file.

To keep them, or to add charts, filters, comments or more sheets, make a workbook of it: pick **Convert file…** in the command palette (⌘K) and choose Excel.

Fields you don't change are saved exactly as the file had them, and the file keeps its separator and encoding.

## How values are read

Amounts, dates, percentages and TRUE or FALSE become values you can calculate with. Text that only looks like a number stays text:

| In the file | Becomes |
| --- | --- |
| `-62.30`, `$1,250.00`, `12%` | A number |
| `1.240,00 €` in a file with semicolons | A number |
| `3/15/2026`, `2026-03-15`, `15.03.2026` | A date |
| `00501`, card numbers, `+` and a phone number | Text |

Dates with slashes are read with the day first if one in the file can only be that, such as `31/01/2026`. Otherwise the month comes first.

## Fix letters that look wrong

If accents or other letters look wrong, the file was read in the wrong encoding. Choose another under **Text encoding** in the inspector: Unicode, Western European or Japanese. What you typed stays, but formulas become their results and you can't undo earlier changes. The file is saved in the encoding you pick.

If you type something the encoding can't hold, the file is saved as Unicode instead.

To send one as pages, choose **File › Export as PDF**.

## Turn a workbook into CSV

Open the workbook, pick **Convert file…** in the command palette and choose CSV. Only the first sheet that isn't hidden is converted.

## Limits

- Filters, tables, charts, pictures, comments and links aren't available in a CSV file.
- If every date with slashes could be read both ways, such as `03/04/2026`, they're all read with the month first. Check them before you calculate with them.
- Files in other encodings, such as older Chinese, Korean or Russian ones, show the wrong letters. Saving keeps the fields you don't edit.
- The encoding you pick is forgotten when you close the file.
