# FAQ

## What does Writan cost?

Nothing. It's open source under the MIT license, with no account, ads or paid version. AI agents run on your own subscription with the company that makes them.

## Is it a replacement for Microsoft Office?

For many documents, yes. Writan edits Word, PowerPoint and Excel files themselves, so you can go back and forth between the two. It doesn't run macros, and [some other things](limitations.md) still need Office.

## Will my file still open in Office?

Yes. Writan saves the same formats, and what it doesn't edit in a file goes back in unchanged. If Office ever offers to repair a file Writan saved, that's a bug: please [report it](https://github.com/elijahroizman/writan/issues/new/choose).

## Can I open Google Docs, Sheets or Slides?

Not directly. In Google's app, choose **File › Download** and pick the Microsoft format, then open that file.

## Do my documents leave my computer?

Not by themselves. They do when you share one, let an agent work in one, open files from another of your computers, or send one in a report. [Privacy](../../PRIVACY.md) lists everything Writan sends.

## How do I turn off usage data?

Turn off **Help make Writan better** in **Settings › General**. In Europe it starts off.

## Do the others need Writan to edit with me?

No. **Copy link** in the Share panel gives them a link that opens the document in a browser. See [sharing](sharing.md).

## Can I edit with someone while my computer is off?

They can keep editing their own copy, but not see each other's changes. The document stays on your computer, so sharing pauses when you quit Writan. When you open the document again, everyone's changes come together. See [closing a document you share](sharing.md#close-a-document-you-share).

## Which AI agents work with it?

Claude Code, Codex, Antigravity, Grok Build, Hermes Agent and Pi connect with one click, and others can use the address in **Settings › AI agents**. Writan has no assistant of its own, only small models that run on your computer, such as the one that [names new documents](ai-agents.md#names-for-new-documents). See [AI agents](ai-agents.md).

## Can an agent wreck my document?

It can change anything in the Office documents you have open. An undo button in the title bar takes back the agent's edits and leaves yours, and [version history](saving.md) has the file as it was before.

## Why does Windows warn me about the installer?

It isn't code signed yet. Click **More info**, then **Run anyway**. Updates are signed, and Writan checks them.

## Something in the docs isn't in my Writan. Why?

These pages follow the newest code. New features reach [nightly builds](updating.md) first and stable releases later.

## Is there a phone app?

No. Writan runs on macOS, Windows and Linux.

## Where are my earlier versions?

Right-click the tab and choose **Version history…**. They're on your computer, in Writan's own folder. See [how long versions are kept](saving.md#how-long-versions-are-kept).
