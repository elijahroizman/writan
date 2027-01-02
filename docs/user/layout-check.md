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
- charts on top of filled cells
- conditional formatting that copying and inserting rows split into several rules

A problem has no button when Writan can't know the right fix, such as which cell a broken formula should use.

**Join** turns the pieces of a split rule back into one. No cell looks different after it.

## Use it from an agent

[AI agents](ai-agents.md) can run the check on the documents you have open.

## Limits

- The check uses this computer's fonts. Another computer can have other fonts, and other problems.
- In a workbook, hidden sheets aren't checked, and pictures over cells aren't reported.
- A split rule is listed only when its pieces are side by side and one rule is sure to look the same. Color scales, data bars, icons, top and bottom values, averages and duplicates never are, since they depend on all the cells of the rule.
