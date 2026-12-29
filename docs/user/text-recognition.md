# Scans and text recognition (OCR)

Writan reads the text in scanned PDFs and pictures, so you can find, select and copy it. This happens on your computer. Your documents are never sent anywhere.

## Use the text in a scanned PDF

Open the PDF. When a page is a picture of text, Writan reads it in the background, starting with the page you're on. The bottom of the sidebar shows how many scans it has read.

Then **Find** (⌘F) finds words on those pages, and you can select, copy and highlight them. The file isn't changed, so Writan reads it again the next time you open it.

## Save a searchable copy

To make the text work in other apps too, save a copy that contains it:

1. Click **Save searchable copy…** under **Edit** in the inspector, or press ⌥⌘O (Ctrl+Alt+O on Windows and Linux).
2. Wait until every scan is read, then choose where the copy goes.

The copy looks the same, with the text invisible over the picture. It includes your changes, and a password-protected PDF keeps its password. The PDF you have open stays as it is.

If some pages couldn't be read, Writan tells you which.

## Get the text out of a picture

Open the picture, then choose from the **More** menu (⋯):

- **Show Recognized Text** shows the text, with **Copy Text** to copy it.
- **Save as Searchable PDF** saves the picture as a PDF whose text can be found and selected.

**Find** (⌘F) works in pictures too. The first search takes a moment, while Writan reads the text.

## Turn a scan into a Word document

**Edit as Word document** reads the scanned pages and builds a document from them. See [Edit a PDF as a Word document](pdf-to-word.md).

## Choose the languages

If words come out wrong, check **Settings › Scanned PDFs** and tick the languages your scans are in.

| System | Languages |
| --- | --- |
| macOS | Built into macOS, with nothing to download. Hebrew and Arabic aren't offered. |
| Windows | The ones Windows has text recognition for. Add more in Windows under **Settings › Time & language**. Arabic isn't offered. |
| Linux | English is built in. Each other language downloads once, when you tick it. |

Changing the languages reads the open PDF's scans again.

## Limits

- Windows reads each page in one language only, so a page that mixes two can have mistakes.
- Faint or low-resolution scans give worse results, most of all on Linux.
- Selecting part of a word on a scan can be off by a letter.
- A searchable copy can't keep a certificate signature. Writan asks before it leaves one out.
- Some protected PDFs can't have a searchable copy: ones that are also signed, and some with older password protection. Writan says so, and saves nothing.
