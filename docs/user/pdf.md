# PDFs

Read, mark up and rearrange PDFs, and work with their comments, attached files and layers. To change the text itself, [turn the PDF into a Word document](pdf-to-word.md).

## Read and find your way

- **Pages** and **Outline** at the top of the sidebar switch between page thumbnails and the PDF's bookmarks.
- To go to a page, type its number in the bar at the bottom and press Return.
- In dark mode, pages turn dark too. The contrast button in the bottom bar brings back the real colors, and turning off **Dark PDF pages** in **Settings › Appearance** keeps PDFs white. See [Appearance](appearance.md).

A PDF with a password asks for it when it opens. If a file is damaged or was cut off during a download, Writan opens the pages it can recover and tells you what's missing.

## Select and copy text

Drag over text to select it. The selection follows reading order, down one column and then the next, and can run on to the next page. Copied text comes without the line breaks inside a paragraph. Right-click it to highlight it or comment on it.

**Find** (⌘F) searches the whole document. It also finds words on scanned pages, once Writan has [read them](text-recognition.md).

**Copy as Markdown** in the command palette (⌘K) copies the text of the whole PDF.

## Mark up a page

Pick a tool under **Annotate** in the inspector:

| Tool | What to do |
| --- | --- |
| **Highlight** | Select text. If some is already selected, it's highlighted at once. |
| **Add comment** | See [below](#comment-on-a-pdf). |
| **Text** | Click where the text goes, then type. |
| **Draw** | Draw freehand. Strokes you make without a pause become one drawing. |
| **Image** | Choose a picture. It lands in the middle of the page, ready to drag. You can also drop picture files on a page. |

With **Select**, click a drawing, text box or picture to drag it, resize it from its corner, or delete it with the Delete key. Highlights can only be deleted. Marks are saved as standard PDF annotations, so other PDF apps show them.

To put your signature or today's date on a page, see [Sign and fill in PDFs](pdf-sign-and-fill.md).

## Comment on a PDF

- **On text:** select it and press ⌥⌘A (Ctrl+Alt+M on Windows and Linux). The text is highlighted, with your comment on it.
- **On a place on the page:** press the same keys with nothing selected, or pick **Add comment**, and click where the note goes.

Write it and press ⌘↩. Clicking elsewhere keeps it too, and Escape drops it. Writan asks for the name to sign it with the first time. Other PDF apps, such as Acrobat and Preview, can show your comment and answer it.

## Read and answer comments

Click a note, highlight or other mark to read its comment and the replies. From the keyboard, press Tab to reach a mark with a comment and Return to open it.

- The pencil changes what a comment says.
- **Reply** answers it, signed with your name. ⌘↩ keeps what you wrote, and Escape drops it.
- The bin deletes it. Deleting the first comment deletes its replies too. A note then disappears from the page, but a highlight or drawing stays.

## Rearrange pages

Drag a thumbnail to move its page. Right-click it to:

- rotate, duplicate or delete the page
- insert a blank page after it
- insert the pages of one or more other PDFs after it, with **Insert pages from file…**
- save the page as a PDF of its own, with **Extract as PDF…**

The **Page** section of the inspector has most of the same actions for the page you're on. Undo takes back any change to the pages.

To join whole files, including Word documents and pictures, see [Join open files into one PDF](export-and-print.md#join-open-files-into-one-pdf).

## Open attached files

A PDF with files inside it, such as an invoice with its data as XML, gets an **Attached files** section in the inspector. Click a file to open it in a new tab. If Writan can't open that kind, it asks where to save it. The button beside each file always saves it.

## Show and hide layers

A PDF with layers, such as a map or a plan, gets a **Layers** section with a switch for each one. Some PDFs show only one of a set at a time, such as a language, so turning one on turns the others off.

The switches change what you see and print, not the file, and reset when you close the PDF.

## Limits

- Saving changes to a PDF with a certificate signature makes that signature invalid. Writan asks before the first save that would, and can save your changes as a copy instead. It doesn't autosave until you've answered.
- Comments that the PDF locks can only be read. Some PDFs don't allow new ones either.
- A comment on text that runs over several pages is on its first page. The others are only highlighted.
- On an unusual layout, such as boxes of text scattered over a page, text can be selected in a different order than you'd read it.
- When a PDF leaves out the font for some of its text, Writan uses one of its own or one from your computer. If none has the letters, it tells you, and that text doesn't show.
- Pictures that are part of a PDF's page can't be edited.
