# Tabs and windows

Everything in Writan opens as a tab in one window. This page is about finding your way around it.

## Start from Home

The tab with the Writan logo is Home (⌘T). It has a button for each kind of new file, and **Recent**, with the files and folders you opened.

- A file you open from the open folder has no card of its own under **All**. Its folder's card stands for it. Pick a filter such as **Office** or **PDF** to see the files themselves.
- Files leave **Recent** 30 days after you last opened them. **Settings › General › Keep recent files** changes that, and **Clear file history** empties the list.
- A card shows the start of the file as you last had it open: dark if [your pages are dark](appearance.md#keep-pages-white-in-dark-mode), white if they aren't. After you switch, a file you haven't opened since keeps its old colors until you open it.

## Work with tabs

- Switch with ⌘1 to ⌘9. ⌘1 is Home, and ⌘9 is always the last tab.
- Drag a tab to move it. ⇧⌘T reopens the last one you closed.
- Right-click a tab for more, such as **Duplicate tab**, **Version history…** and **Close other tabs**.

## Rename a document

Right-click its tab, or its card on Home, and choose **Rename…**. The file on your disk gets the new name, stays in its folder and keeps its extension and [version history](saving.md#go-back-to-an-earlier-version). A document you haven't saved yet takes the name in its tab, and **Save** suggests it.

If you share the document, the others see the new name the next time they open it. You can't rename a document someone else shares with you. A Word document [linked to a workbook](linked-excel.md) you rename has to be linked again.

Quitting closes your tabs. See [what opens when Writan starts](saving.md#what-opens-when-writan-starts).

## Find any command

⌘K opens the command palette. It searches commands, open tabs and recent files, and shows each command's shortcut. Start with `>` for commands only.

The menus have only the common commands. The palette has the rest, such as **Split view**, **Reload from disk**, **Convert file…**, **Password…** and **Typewriter scrolling**.

## Open a folder

Open a folder to have its documents in a sidebar at the far left:

- **Mac**: press ⌘O and pick the folder.
- **Windows and Linux**: press Ctrl+O, go into the folder and click **Open Folder**.
- **Any system**: drop the folder on the window, or choose **Open folder…** in the command palette.

**Find a file** searches every document under the folder by name. The **⋯** menu has **Show all files**, which adds hidden files and types Writan can't open. ⇧⌘E hides and shows the sidebar.

One folder is open at a time. For folders elsewhere, see [Files on servers](files-on-servers.md) and [Files on other computers](files-on-other-computers.md).

## Show and hide the sidebars

Most documents have a sidebar on the left, with headings, slides, sheets or pages, and an inspector on the right, with formatting. ⌘\ and ⌥⌘\ hide and show them. Drag a sidebar's inner edge to resize it, or double-click the edge to undo that.

The inspector is made of blocks, and starts with the ones people use most. **Right-click the inspector** to turn any block on or off. Under **Show when it applies** are the ones that need something first, such as a selected table. **Reorder…** in the same menu opens **Settings › Sidebars**. These start hidden:

| Document | Blocks to turn on |
| --- | --- |
| Word | **Indents and spacing**, **Page**, **Check**, **File** |
| PowerPoint | **Footers**, **Slide size**, **Present**, **Check** |
| Excel | **Conditional formatting**, **Data validation**, **Rows and columns**, **Page setup**, **Sheet**, **Check**, **File** |

Other blocks, such as **Table**, show only while you've selected something they apply to.

### Try the inspector with tabs

Turn on **Settings › Labs › Tabs in the inspector** to split the inspector of Word, PowerPoint and Excel in two. It's a beta, and the other pages here describe the inspector without it.

- **Edit** has formatting, everything to insert, and the settings of what you've selected.
- **Document** is about the document itself: its pages, theme or sheets, and checking its layout.

Some blocks have other names or places there. Right-click the inspector, or use the button beside the tabs, to turn on hidden ones. What you turn on or off there doesn't change the inspector without tabs.

### Try the smart inspector

Turn on **Settings › Labs › Smart inspector** to have the inspector of Word, PowerPoint and Excel show the blocks you're likely to need next, on one page that never scrolls. It's a beta, and the other pages here describe the inspector without it.

- **More**, at the bottom, has every block that isn't showing. Pick one to bring it up.
- The blocks change with what you select and do, but always keep the same order. While the pointer is over them, they wait until you select something else or one of them needs more room.
- A small AI model on your computer picks them from what you've selected and the kinds of things you just did, such as typing or adding a table. It knows that a heading or a number is selected, not what it says, and nothing is sent anywhere.

It picks its own blocks, so **Settings › Sidebars** and the inspector's right-click menu don't apply. If **Tabs in the inspector** is on too, this one is used.

## See two documents side by side

**Split view** (⇧⌘\\) puts two Word documents or PDFs next to each other. Pick what goes beside the one in front: an open tab, a recent file, **Choose a file…**, or a second copy of the same document.

Save, Find, Zoom and the other commands go to the side you clicked last. Drag the line between the two to resize them. Both start without their sidebars, and the buttons at the top right of the window show them for the side you're in. Press ⇧⌘\ again to go back to one.

In Markdown and LaTeX, ⇧⌘\ shows the source beside its preview instead.

## Write without distractions

- **Focus mode** (⌘.) hides everything but the document. Move the pointer to the top of the window for its controls, and press Esc to leave. In Word, Markdown and text files, every paragraph but yours fades. **Dim** turns that off.
- **Typewriter scrolling** (⌥⌘T) keeps the line you're typing at the same height on the screen. It works with or without focus mode.

## Use a small window

When both sidebars don't fit, one hides so the document keeps its room. Its button at the top right brings it back, and the other one hides instead. Your choice returns when the window is wide enough.

On Windows and Linux, **File**, **View** and **Help** become one menu button in a narrow window. In a low window, a presentation's speaker notes hide until you show them.

## Set your name

Writan asks for your name the first time something needs it, such as a comment, a tracked change or sharing. It's saved in the file with your comments and tracked changes. Change it in **Settings › General › Your name**. What you signed before keeps the old name.
