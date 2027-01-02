# Saving and version history

Writan saves files as you work, keeps earlier versions of them, and brings unsaved work back after a crash.

## Make a new file

Press ⌘N, pick a kind and, if you like, type a name. Home has a button for each kind too. A new file isn't on your disk until you save it with ⌘S. If you've [chosen a provider](ai-agents.md#names-for-new-documents), Writan names it after its text.

New Word documents are US Letter in countries that use it, and A4 elsewhere.

## Let Writan save for you

Once a file has a place, Writan saves it there about 3 seconds after you stop editing, and at least every 30 seconds while you go on. **Settings › Autosave** changes the delay, leaves out some kinds of files, or turns it off.

The place can be a folder that iCloud Drive, Dropbox, OneDrive or another app syncs. That app does the uploading.

The top right of the window says how it's going:

- **Couldn't autosave. Will try again**: the disk or network isn't there. Writan keeps trying. Click the message to see why, or to try now.
- **Not autosaved**: autosave is off for this file, or the file is open in two tabs. Save it yourself with ⌘S.
- **Not saved. Choose a version**: the file changed somewhere else. See below.

## When the file changed somewhere else

If another app or a sync service changed the file since you opened it, Writan doesn't save over it. Click the message, or press ⌘S, and choose:

- **Keep both** saves yours beside it, as `Report (my version).docx`, and goes on in that file.
- **Compare** opens the other version in its own tab. Nothing is saved yet.
- **Replace** saves over the file. The version that was there goes into version history, even with version history off.
- **Cancel** changes nothing.

To drop your edits and take the file as it is on the disk, use **Reload from disk** (⌘R).

## What opens when Writan starts

- **After you quit**, Writan opens on Home. Your tabs and folder are closed, and **Recent** lists them. Before quitting, Writan saves what autosave covers and asks about the rest.
- **After a crash, a forced shutdown or an update's restart**, your tabs, folder and split view come back, with your unsaved edits. That includes files you never saved. Two things don't come back: a picture you were editing out of a document with a password, and a document made from a file on a server but not saved yet. See also [files on a server](files-on-servers.md#limits).

Writan copies unsaved edits about a second after you stop typing, and at least every 10 seconds while you type. The last moments before a crash can be missing.

## Go back to an earlier version

Writan keeps a copy each time a file is saved, and one of the file as it was before Writan first saved it.

Right-click the file's tab and choose **Version history…**. It's in the command palette too. Drag along the timeline, or press ← and →, to see the document at each point.

- **Restore** puts that version back. What you have now stays in the history, so you can undo it.
- Click a version's name to name it. Writan never thins out named versions.
- **⋯** opens a version as a copy, or deletes it.

### Find text you deleted

In a Word document's version history, type the words in **Find text in versions**. Writan marks each version on the timeline that has them, and goes to the newest one. From there, **Restore** the version, or open it as a copy and take what you need.

It matches the way [Find](find-and-replace.md) does, in the whole document: tables, headers, footers, notes and text boxes too.

## Bring back one paragraph, slide or range

Right-click a paragraph in Word, a slide in the slide list, or selected cells in Excel, and choose **History**. The panel lists only the versions where that part changed, and who changed it.

**Restore** changes that part and leaves the rest of the document alone. ⌘Z takes it back.

In Word, rest the pointer on a paragraph to see who last changed it and when.

## How long versions are kept

| Age | What's kept |
| --- | --- |
| Last hour | Every save. For big files, fewer once they come to 100 MB, but at least five |
| Last day | One every 10 minutes |
| Last month | One a day |
| Older | One a week |

At most 300 versions of a file are kept, and the oldest unnamed ones go first. **Name a version you can't afford to lose.**

Versions are on the computer the file is on, in Writan's own folder and not beside your files. **Settings › Version history** shows how much space they take, deletes them all, or turns version history off.

## Limits

- Searching versions only finds what's in a version Writan still has. Text that was only in ones [thinned out](#how-long-versions-are-kept) or deleted can't be found.
- Autosave, version history and **Restore** need a file that has been saved once.
- A file that's moved, or renamed outside Writan, starts a new history. [Rename it in Writan](tabs-and-windows.md#rename-a-document) to keep it.
- A slide whose chart, diagram or video changed since can't be restored on its own. Restore the whole version instead.
- Clearing Writan's data deletes the copies of your unsaved edits.
