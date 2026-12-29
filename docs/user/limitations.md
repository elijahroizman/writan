# What Writan can't do yet

The limits most likely to matter before you rely on Writan for something. Each page of the [user guide](README.md) ends with the smaller ones for its topic.

## Every Office file

- **Macros never run.** Saving a file keeps them, and buttons that start one do nothing. See [file types](file-types.md).
- **SmartArt and embedded objects** show and are kept, but can't be edited.
- **Older formats lose some things** when Writan converts them: animations and sounds from `.ppt` and `.odp`, and live PivotTables from `.xls`, `.xlsb` and `.ods`. See [file types](file-types.md).
- **Page breaks can differ a little.** A line or table row can land on a different page than in Word.

## Word

- You can't make an index or design a table style. Ones from Word show and are kept. See [references](word-references.md) and [tables](word-tables.md).
- Charts can't be edited in a Word document.
- Editing restrictions tell people what they may change. They aren't encryption. See [review and forms](word-review.md).

## PowerPoint

- Slides can be copied to another presentation in Writan, but not to or from PowerPoint. See [presentations](powerpoint.md#limits).
- Text copied from a slide or pasted into one loses its formatting.
- 3-D looks from PowerPoint show, but most can't be changed. See [shapes](powerpoint-shapes.md#limits).

## Excel

- Formulas can't read other workbooks, and 17 functions keep the result Excel last saved. See [formulas](excel-formulas.md#functions-writan-doesnt-calculate).
- Tables don't grow when you type below them. See [tables](excel-data.md#limits).
- PivotTables from a data model or OLAP cube, and form controls, show but can't be used. See [PivotTables](excel-pivottables.md#limits).

## PDF and pictures

- Saving changes to a PDF with a certificate signature makes the signature invalid. Writan asks first, and can't add one. See [sign and fill in](pdf-sign-and-fill.md).
- A PDF turned into a Word document isn't an exact copy. Check long formulas, and tables without lines. See [PDF to Word](pdf-to-word.md#check-the-result).
- You can answer comments in a PDF, but not start one.

## Sharing and agents

- Sharing works only while the person sharing has the document open, and everyone needs a version that edits the same way. See [sharing](sharing.md#limits).
- Starting to share clears your undo history, and so does the first agent that joins.
- Files with a password can't be shared or opened to agents.
- Any program on your computer can reach your open Office documents while agents are let in. See [who can reach your documents](ai-agents.md#who-can-reach-your-documents).
