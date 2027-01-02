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

While the workbook is open in Writan, the link follows its changes. If it can't, **Linked Excel** shows why under the link. To stop that, select the linked table or chart and turn off **Auto-update** under **Linked Excel** in the inspector.

Writan doesn't watch a workbook that isn't open. If it changed in the meantime, open it, or click **Update now** beside the link. **Update all** does it for every link in the document. If a link can't be updated, both say why.

You can rename, move or change a linked chart, and the link still finds it.

## Open the workbook or remove the link

**Linked Excel** lists every link in the document. Each has buttons to update it, open its workbook and unlink it. **Unlink** keeps the table or picture as it is.

## Limits

- **A range can have at most 200 rows and 63 columns.** The table shows the first ones, and **Linked Excel** says how many there are.
- **Updating replaces the table.** Changes you made to it in the document, such as bold text, are lost. Where it is on the page stays. Format the cells in the workbook instead.
- The table takes the text, bold, italic, colors, fill and alignment of the cells. Fonts, borders, merged cells and conditional formatting don't come along.
- The link always shows the same cells. If you add rows below or above them in the workbook, link the new range.
- A link stops updating when you move or rename the workbook, rename the sheet, or move the chart to another sheet. Unlink it and add it again. Saving the workbook in another app can do the same to a chart's link.
- Charts made in other apps, in an older Writan or in Excel 2013 or older can change so much that Writan isn't sure which one is linked. It then leaves the picture as it is. So does a link from an older Writan whose chart was renamed before the link updated.
- A link doesn't follow a workbook that you [keep agents out of](ai-agents.md#keep-agents-out-of-one-document) into a document that agents can read. **Update now** still updates it.
- A workbook with a [password](file-types.md#passwords) has to be open for its links to update.
- Only Writan updates these links. In Word and PowerPoint they're an ordinary table or picture.
