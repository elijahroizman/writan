# Layout check

Writan can look through a Word document, presentation or workbook for layout mistakes and fix most of them for you.

## Run it

1. Right-click the inspector and turn on **Check**.
2. Click **Check layout**.
3. Click a problem to go to it, or its button to fix it. ⌘Z takes a fix back.

After the first check, the list updates as you edit.

## What it finds

**Presentations**

- text that runs past its box
- text that's hard to read on its background
- titles in another place, size or font than on slides with the same layout
- shapes a few pixels off lining up
- a few shapes in another font than the rest
- fonts this computer doesn't have

**Word documents**

- one line of a paragraph alone at the top or bottom of a page
- empty headings
- blank pages, and pages with a large gap at the end
- a few paragraphs in another font or size than the rest of their style
- fonts this computer doesn't have

**Workbooks**

- numbers stored as text, which sums and sorting skip
- formulas that refer to a deleted cell (`#REF!`)
- charts on top of filled cells

A problem has no button when Writan can't know the right fix, such as which cell a broken formula should use.

## Find out why a page is blank

Right-click a blank page, or a large gap in a Word document. The menu says what causes it, such as an extra page break, a section that starts on an odd page, paragraphs set to **Keep with next**, or a picture that doesn't fit.

If Writan can close it without changing anything else, the menu has a button for that too. Otherwise **Go to it** takes you to the cause. Removing a section break also changes headers and margins, so that's left to you.

## Use it from an agent

[AI agents](ai-agents.md) can run the check on the documents you have open.

## Limits

- The check uses this computer's fonts. Another computer can have other fonts, and other problems.
- A gap is only explained when Writan is sure of the cause, so not in columns or beside pictures that text goes around. The end of a chapter isn't listed.
- There's no button while changes are tracked if the fix would delete something, or when something else would go too, such as a form control.
- In a workbook, hidden sheets aren't checked, and pictures over cells aren't reported.
