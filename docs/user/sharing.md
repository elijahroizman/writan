# Sharing a document

Edit a Word document, presentation or workbook with other people at the same time. You share it from your computer, they join with a code or a link, and everyone sees the changes as they're made.

## Share a document

1. Click **Share** in the title bar. You don't have to save the document first.
2. The first time, type the name the others will see. On a Mac, choose **Allow** if macOS asks about your local network.
3. Give people the six-digit code. For someone without Writan, use **Copy link** instead.
4. When someone asks to join, click **Let in**, or **Deny** if you don't know them. The code alone lets nobody in. If you're in another app, a notification tells you.

The code works while you have the document open. **New code** replaces it, and people who are already in stay.

## Join a document

- **In Writan:** on Home, click **Join a shared document…**, type the code and press **Join**. It's in the command palette (⌘K) too. The person sharing has a minute to let you in.
- **In a browser:** open the link, type your name and wait to be let in. You can edit without installing anything. **Download a copy** saves the document as it is on your screen.

The file stays with the person sharing, and Writan saves everyone's changes there. To keep one of your own, use **Save As…**.

**Shared with me** on Home lists the documents you've been let into from the app. One opens again without a code, also while the person sharing doesn't have it open.

## Edit together

- Everyone has a color. It marks their caret and selection, and the slide or sheet they're on.
- Undo takes back only your own changes. For an AI agent's edits, see [Undo an agent's edits](ai-agents.md#undo-an-agents-edits).
- [Comments](word-review.md) are shared, and each has the name of the person who wrote it.
- If two of you change the same thing at the same moment, such as one cell, the first change counts. The other person gets a note, usually with **Put back** to use theirs instead.

## Close a document you share

When you close the tab or quit Writan, the others can go on editing without you. Open the same file again and you get everything they did, and share it again yourself. The people you let in come along, and there's a new code for anyone else.

- The document goes to whoever joined first and has the app. They can't let anyone in, remove people or stop sharing: that stays yours.
- When nobody has the app, sharing pauses instead until you open the file again.
- If whoever has it can't be reached when you're back, you see your last version and can edit it. After a minute you share it again yourself. What they did comes in once their Writan is running, and the document opens there by itself for that.
- Writan first waits a few seconds for the others' last changes.
- If you choose **Don't save**, the file stays as it is. The shared version keeps the changes, so they're back when you open it.
- If something else changed the file meanwhile, it opens as it is now and isn't shared. **Open shared version** opens what the others have, in its own tab.
- If you moved the file, Writan offers the shared version the next time it starts. If you never saved the document, it does so each time, until you open or delete it.

Writan keeps a paused document for 14 days after you last had it open. Then it deletes it if your file has everything in it, and asks you if not.

## If you lose the person sharing

Keep editing. A bar above the document says whether they closed it or the connection dropped. Your changes go, and the others' arrive, once it's back. You don't have to be let in again.

**If their computer crashes or loses its network, the others go on without them after a minute.** That takes more than half of the people who had it open in the app, the person sharing included. If that's only the two of you, you wait for each other. Everything comes together once they're back, also what they did meanwhile, and they share it again.

You can close the document or quit Writan meanwhile, and a crash loses nothing either. Writan keeps your copy on your computer. After you quit with changes that haven't gone, it opens again by itself. Otherwise, open it from **Shared with me**.

Writan keeps that copy for 14 days after you last had it open, and asks before it deletes changes that never went. A browser keeps nothing after you close the page.

## Remove someone or stop

Both are in the **Share** panel:

- **Remove**, beside a name, takes that person and their AI agents out at once. The code changes too, so give the new one to anyone who still has to join.
- **Stop sharing** ends it for everyone, also for people who aren't there now.

In both cases they keep a copy as it was, and can save it. You can't take that back.

## Share without the internet

When Writan can't share over the internet, the panel says **Shared on your network**. That code works only for computers on the same network, and there's no browser link.

If the others can't find you:

- Allow Writan in your firewall. It uses port 47811 (TCP and UDP) and port 47812 (UDP).
- Try another network. Office and guest networks often keep computers from seeing each other.

## Change your name

Your name shows to people you share with, and signs your comments and tracked changes, also in the saved file. Change it in **Settings › General › Your name**. Comments and changes you already made keep the old one.

## Limits

- Each time you open the shared document again, your undo history starts over. Starting to share also ends undo [for a few deletions](ai-agents.md#limits).
- Everyone's changes go through one computer: that of the person sharing, or of whoever has the document for them. While nobody has it, you can't see each other's changes.
- Everyone needs a version of Writan that edits the same way, which usually means the same version. If yours doesn't match, Writan says what to do. The browser link always opens the right version.
- Documents with a password can't be shared.
- One change can be at most 67 MB. A bigger one, such as a huge picture, is taken out again.
- Carets don't show in a Word document's headers, footers and notes.
- Someone who breaks into Writan's code directory, or is on your local network, could get in between you and a person who's joining. Neither of you would notice.
- **Shared with me** keeps your copies, and what lets you back in, on your computer. Anyone who copies those files can read the documents, and open them as you while they're shared.
- Without the internet, people find your computer again only while it has the same address on the network.

[Privacy](../../PRIVACY.md#sharing-a-document) says what sharing sends, and where.
