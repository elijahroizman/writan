# Sharing a document

Edit a Word document, presentation or workbook with other people at the same time. You share it from your computer, they join with a code or a link, and everyone sees the changes as they're made.

## Share a document

1. Click **Share** in the title bar, then **Share** in the panel. A document with unsaved changes says **Save and Share**, because everyone edits the saved file with you.
2. The first time, type the name the others will see. On a Mac, choose **Allow** if macOS asks about your local network.
3. Give people the six-digit code. For someone without Writan, use **Copy link** instead.
4. When someone asks to join, a note shows two words, such as "lemon tornado". Ask them which words they see, then click **Let in**.

If their words are different, or they see none, click **Deny**. Someone else may be trying to get in between you. The code alone lets nobody in.

The code works until you stop sharing. **New code** replaces it, and people who are already in stay.

## Join a document

- **In Writan:** on Home, click **Join a shared document…**, type the code and press **Join**. It's in the command palette (⌘K) too. Compare the two words with the person sharing while you wait. They have a minute to let you in.
- **In a browser:** open the link, type your name and compare the words. You can edit without installing anything. **Download a copy** saves the document as it is on your screen.

The file stays with the person sharing, and Writan saves everyone's changes there. To keep one of your own, use **Save As…**.

**Shared with me** on Home lists the documents you've been let into from the app. While someone still shares one, it opens again without a code.

## Edit together

- Everyone has a color. It marks their caret and selection, and the slide or sheet they're on.
- Undo takes back only your own changes. For an AI agent's edits, see [Undo an agent's edits](ai-agents.md#undo-an-agents-edits).
- [Comments](word-review.md) are shared, and each has the name of the person who wrote it.
- If two of you change the same thing at the same moment, such as one cell, the first change counts. The other person gets a note, usually with **Put back** to use theirs instead.

## If the connection drops

Keep editing. A bar above the document says Writan is reconnecting, and your changes go once it's back. You don't have to be let in again.

If you quit Writan before then, your copy opens next time as an unsaved document of your own. What you typed in it isn't added to the shared one. A browser keeps nothing after you close the page.

## Remove someone or stop

Both are in the **Share** panel:

- **Remove**, beside a name, takes that person and their AI agents out at once. The code changes too, so give the new one to anyone who still has to join.
- **Stop sharing** ends it for everyone. Closing the tab or quitting Writan does the same. Writan first waits a few seconds for the others' last changes.

In both cases they keep a copy as it was, and can save it. You can't take that back.

## Share without the internet

When Writan can't share over the internet, the panel says **Shared on your network**. That code works only for computers on the same network, and there's no browser link.

If the others can't find you:

- Allow Writan in your firewall. It uses port 47811 (TCP and UDP) and port 47812 (UDP).
- Try another network. Office and guest networks often keep computers from seeing each other.

## Change your name

Your name shows to people you share with, and signs your comments and tracked changes, also in the saved file. Change it in **Settings › General › Your name**. Comments and changes you already made keep the old one.

## Limits

- When you start sharing, your undo history starts over. You can't undo what you did before that.
- Sharing works only while the person sharing has the document open. Once they stop or quit, you need a new code.
- Everyone needs a version of Writan that edits the same way, which usually means the same version. If yours doesn't match, Writan says what to do. The browser link always opens the right version.
- Documents with a password can't be shared.
- One change can be at most 67 MB. A bigger one, such as a huge picture, is taken out again.
- Carets don't show in a Word document's headers, footers and notes.
- Writan can't check that you compared the two words. Without that, someone who breaks into Writan's code directory, or is on your local network, could get in between.
- **Shared with me** keeps what lets you back in on your computer. Anyone who copies that file can open those documents as you while they're shared.

[Privacy](../../PRIVACY.md#sharing-a-document) says what sharing sends, and where.
