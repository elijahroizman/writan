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
- a few paragraphs in another font or size than the rest of their style
- fonts this computer doesn't have

**Workbooks**

- numbers stored as text, which sums and sorting skip
- formulas that refer to a deleted cell (`#REF!`)
- a number typed in where the cells on both sides have matching formulas
- charts on top of filled cells

A problem has no button when Writan can't know the right fix, such as which cell a broken formula should use.

## Use it from an agent

[AI agents](ai-agents.md) can run the check on the documents you have open.

## Limits

- The check uses this computer's fonts. Another computer can have other fonts, and other problems.
- In a workbook, hidden sheets aren't checked, and pictures over cells aren't reported.
- A typed number isn't reported when it's likely meant, such as a date, one of a row of inputs, or a number in a series where each formula uses the cell before it. Nor is it when too few formulas around it match.
