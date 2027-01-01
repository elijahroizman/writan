# Edit a PDF as a Word document

To change the text of a PDF, turn it into a Word document. Writan rebuilds it in a new tab, and the PDF stays as it is.

## Convert a PDF

1. Open the PDF and click **Edit as Word document** under **Edit** in the inspector. **Edit PDF as Word document** in the command palette (⌘K) does the same.
2. Wait while it converts. The inspector shows how far it is, and **Cancel** stops it.
3. Edit the copy and save it where you like. **File › Export as PDF** makes a PDF of it again.

It all happens on your computer. Nothing is uploaded.

## What you get

Lines and pages end where the PDF's do as far as possible, and these become real Word content:

- **Text**, in its fonts, sizes, colors and links, joined into paragraphs, headings and lists.
- **Columns**, as Word columns. Text runs from one to the next as you edit.
- **Tables**, with their column widths, row heights, borders and shading. You can add rows and columns.
- **Form fields**, which you can still fill in.
- **Pictures and drawings**, in their places. The labels on a chart or drawing usually become text boxes over it.

Text typed on the PDF becomes text boxes. Stamps, signatures, drawings and highlights come along as pictures. [Layers](pdf.md#show-and-hide-layers) you've hidden are left out, and so are page numbers and headers that repeat on every page.

Scanned pages are read with [text recognition](text-recognition.md) first. Check that the right languages are chosen before you convert.

## Get better tables and formulas

Turn on **AI tables and formulas in PDF to Word** in **Settings › Labs**, then convert again. It uses two small AI models that run on your computer, and it's a beta:

- **Tables** with few or no lines are hard to tell from other text. One model works out each table's rows and columns.
- **Formulas** from PDFs made with LaTeX become [equations](equations.md) you can edit. Without the switch they come out as plain text, so fractions and roots lose their shape.

## Check the result

The copy is made for editing, so it won't match the PDF exactly. Before you rely on it, look at:

- **Formulas.** Without the Labs switch they're plain text. With it, long ones can come out wrong.
- **Tables without lines.** Cells can be split or joined in the wrong place.
- **Page ends.** Fonts that don't come with Word, or that your computer doesn't have, are replaced with similar ones, which can move a line to the next page.

## Limits

- Formulas become equations only from PDFs that use LaTeX's math fonts. In some old PDFs those fonts are pictures of letters, and symbols can go missing.
- A form field where several answers are picked becomes plain text, since Word's lists hold one.
- When every page is a scan, you get the text the recognition reads, not the pictures or the exact layout. Blank pages are left out.
