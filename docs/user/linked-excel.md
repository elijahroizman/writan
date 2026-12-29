# Linked Excel

Show cells or a chart from a workbook in a Word document or PowerPoint presentation, and update them when the workbook changes.

## Add a link

1. Open the workbook in Writan, and save it if it's new.
2. Go to the document or presentation, and click **Excel** under **Insert** in the inspector.
3. Choose the workbook and sheet.
4. Choose **Cell range** and type the cells, or choose **Chart** and pick one.
5. Click **Insert Linked Range** or **Insert Linked Chart**.

Cells arrive as a table, and a chart as a picture.

## Keep it up to date

While the workbook is open in Writan, the link follows its changes. To stop that, select the linked table or chart and turn off **Auto-update** under **Linked Excel** in the inspector.

Writan doesn't watch a workbook that isn't open. If it changed in the meantime, open it, or click **Update now** beside the link. **Update all** does it for every link in the document.

## Open the workbook or remove the link

**Linked Excel** lists every link in the document. Each has buttons to update it, open its workbook and unlink it. **Unlink** keeps the table or picture as it is.

## Limits

- **A range can have at most 200 rows and 63 columns.** Writan leaves out the rest without saying so.
- **Updating replaces the table.** Changes you made to it in the document, such as bold text, are lost. Format the cells in the workbook instead.
- The table takes the text, bold, italic, colors, fill and alignment of the cells. Fonts, borders, merged cells and conditional formatting don't come along.
- The link always shows the same cells. If you add rows below or above them in the workbook, link the new range.
- A link stops updating, without a message, when you move or rename the workbook, rename the sheet, or change the title of a linked chart. Unlink it and add it again.
- A workbook with a [password](file-types.md#passwords) has to be open for its links to update.
- Only Writan updates these links. In Word and PowerPoint they're an ordinary table or picture.
