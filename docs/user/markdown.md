# Markdown and plain text

Write notes in Markdown with a live preview beside them, and edit plain text files.

## Switch between reading and editing

The switch at the bottom has three views, and ⌘E goes to the next one:

| View | Shows |
| --- | --- |
| **Read** | The finished note. Typing does nothing here. |
| **Edit with preview** | The source and the finished note, side by side. |
| **Edit source** | Only the source. |

Existing notes open in **Read**, and new ones in **Edit with preview**. Switching keeps the part you're reading in view.

The sidebar lists the note's headings. In the finished note, links to other files Writan can open, such as `[Plan](plan.docx)`, open in a new tab.

## What the preview shows

Besides ordinary Markdown, the preview shows:

- tables, and task lists such as `- [ ] Call Sam`
- code blocks, colored for their language
- [equations](equations.md) in LaTeX, such as `$x^2$` in a line or `$$…$$` on lines of their own
- front matter, the block between `---` lines at the top of some notes, as a table

Task boxes can't be ticked in the preview. Change `[ ]` to `[x]` in the source.

## Add pictures

Copy a picture and paste it (⌘V) in one of the editing views. Writan saves it as a file and links it where your cursor is. Picture files dropped on the source are copied and linked the same way, where you drop them. A new note has to be saved first, and Writan asks.

The file goes in the first of these places that exists:

1. the folder inside the note's folder where its other pictures are
2. a folder beside the note named `attachments`, `images`, `assets`, `media` or `img`
3. the folder the note is in

A link to a picture can also be its full path, such as `/Users/ana/plan.png` or `C:\Users\Ana\plan.png`. One on a network, such as `//server/share/plan.png`, isn't shown unless the note is there too and the link starts from the note's folder: opening someone's note mustn't contact a server they chose.

If you copied text along with the picture, as from Word or a web page, only the text is pasted.

To edit a picture, right-click it in the preview and pick **Edit image**. It opens in the [Images editor](images.md), and saving changes the picture's file. A picture written into the note itself, as a long `data:` address, opens only from **Edit with preview**. Saving puts it back in the note.

## Share a note as PDF or Word

**File › Export as PDF** makes a PDF, and **Convert file…** in the tab's right-click menu can make a Word document. Both use Word's look, not the preview's. For a PDF that looks like the preview, use **Print or save as PDF…** in the inspector and pick PDF in the print panel. The inspector is hidden at first. Show it with ⌥⌘\\.

## Plain text files

Text files (`.txt`) open in a simple editor that wraps long lines. The files that go with a LaTeX document (`.bib`, `.sty` and `.cls`) open there too, without spell check. Writan keeps a text file's encoding and line endings when it saves.

## Limits

In the PDF and Word versions of a note:

- pictures from web addresses show only their description, because exporting never goes online
- Obsidian's `![[embeds]]` and `[[links]]` show as plain text
- a callout such as `> [!note]` shows as a quote that starts with `[!note]`
