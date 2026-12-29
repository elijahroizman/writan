# Export, convert and print

Make a PDF of what you're working on, turn a file into another type, or print it. Your original file stays as it is.

## Export as PDF

Choose **File › Export as PDF** and pick where to save it. The PDF then opens in a tab.

This works for Word, PowerPoint, Excel, Markdown and text files, and for pictures. The text in the PDF can be selected and searched, links to websites and email addresses work, and charts and equations stay sharp when you zoom in.

- **PowerPoint:** a page for each slide. Hidden slides are left out.
- **Excel:** every sheet that isn't hidden, following its [page setup](excel-printing.md).
- **Pictures opened together:** one PDF with [a page for each picture](images.md#work-on-several-pictures).
- **LaTeX:** use **Save PDF as…** in the sidebar instead. See [LaTeX](latex.md).

## Convert to another type

1. Right-click the file's tab and choose **Convert file…**. It's in the command palette (⌘K) too.
2. Choose **Open in tab** or **Save to disk** at the bottom.
3. Click the type you want.

| From | To |
| --- | --- |
| Word, PowerPoint | PDF |
| Excel | PDF or CSV |
| CSV | Excel |
| Markdown, text | PDF or Word |
| PDF | [Word](pdf-to-word.md) |
| Picture | PDF, or JPG (PNG if it has see-through parts) |

A CSV file can't be exported as PDF on its own. Convert it to Excel first, or join it with other files as below.

## Join open files into one PDF

1. Open everything you want in the PDF.
2. Choose **Bundle open files into one PDF…** in the command palette.
3. Untick what you don't want and put the rest in order.

This takes Word, PowerPoint, Excel, CSV, Markdown, text, picture and PDF files. For a LaTeX document, open its PDF in a tab first.

## Copy for an AI chat

**Copy as Markdown (for LLMs)** in the command palette copies a document's text, with its headings, lists and tables, ready to paste into a chat. It works for every type except pictures and LaTeX.

## Print

Press ⌘P, or choose **File › Print…**.

- **Excel** prints the sheet you're on, not the whole workbook. Export as PDF to get them all.
- **Markdown** prints the way the Read view looks. Export as PDF uses Word's look instead.
- **PDFs** print with the marks you've added and the [layers](pdf.md#show-and-hide-layers) you have showing.
- **LaTeX** documents don't print directly. Click **Open PDF in a new tab** in the sidebar and print that.

## Limits

A PDF uses the document's own fonts when they're on your computer, with a few exceptions. Writan puts in a similar font instead when:

- the font's license doesn't allow it to be embedded
- it's a PostScript-type font, as many `.otf` files are
- it's a variable font used at a weight other than its default

Bold or italic text in a font that has no bold or italic of its own can look regular in the PDF.
