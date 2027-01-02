# AI agents

An AI agent such as Claude Code or Codex can work in the Word documents, presentations and workbooks you have open. It joins like another person: you see its name, its caret and each change as it makes it.

Agents are let in unless you turn that off. Read [who can reach your documents](#who-can-reach-your-documents) first, especially on a computer you share.

## Connect an agent

1. Open **Settings › AI agents** and click **Connect** beside Claude Code, Codex, Antigravity, Grok Build, Hermes Agent or Pi.
2. Start a new session in the agent.
3. Open a document in Writan and ask the agent to work on it.

For any other agent, click **Copy address** and add it as a remote MCP server. Pi needs version 0.99 or later.

**Remove** takes Writan back out of an agent. To let none in, turn off **Let agents into your documents**. To keep them out of one document only, see [below](#keep-agents-out-of-one-document).

## What an agent can do

- **Read and look:** the text, tables, formulas and comments, plus pictures of pages, slides and cells.
- **Edit:** most of what you can do yourself, such as writing, formatting, and changing tables, charts, slides and PivotTables.
- **Check:** run the [layout check](layout-check.md) and fix what it finds.
- **Files:** open a document, make a new one and save it. It can't save over another file that already exists.
- **Writan itself:** change the [theme](appearance.md). An agent can also build you a [changed interface](custom-interface.md), which Writan asks you about before it loads.

## Keep agents out of one document

Right-click the document's tab and click **Let agents in** to take the check mark away. From then on:

- Agents can't read, change, open or save it through Writan. One that's working in it leaves.
- Agents get no picture of Writan's window while it can show there.
- [Ask at the caret](#ask-at-the-caret) doesn't work in it, and it isn't [named](#names-for-new-documents) by your provider.
- If you share it, nobody else's agents can join it either, and the others can't let them in.

Writan remembers this on your computer, not in the file. It stays when you close the document, rename it in Writan or save it somewhere else. Copies and conversions you make from it in Writan start out the same way, and a [link to Excel](linked-excel.md) from it into a document that agents can read stops updating by itself. Click **Let agents in** again to undo it.

It only covers what goes through Writan:

- **An agent that can read your files can still read this one from the disk.** Don't give the agent access to its folder, or [set a password](file-types.md#passwords).
- What an agent has already read, it keeps.
- If you move or rename the file outside Writan, open it through a link that has another name, or open it on another computer, choose it again there.
- Agents can still see the document's name in the window.
- People you share it with have a copy of their own, which they can give to an agent in another app. If their Writan is from before this was added, it can still give agents what they select for [Ask at the caret](#ask-at-the-caret) and pictures of its window. While it [has the document for you](sharing.md#close-a-document-you-share), it can let its own agents in.
- A [changed interface](custom-interface.md) that an agent built can do anything Writan can, this included.

## Work beside an agent

You can keep typing while an agent works. Agents are told to stay out of where others are working, but nothing stops them from editing there. The faces in the title bar show who's in the document.

If you [share the document](sharing.md), everyone sees your agent as yours, such as "Ada's Claude". When a guest's agent wants to join, the person sharing is asked to let it in, unless they [keep agents out](#keep-agents-out-of-one-document).

## Undo an agent's edits

Your own undo doesn't touch an agent's edits. Once an agent has changed something, an undo button appears in the title bar:

- **Last edit** takes back its latest edit.
- **All edits** takes back everything it did, as far as Writan still remembers. After very many or very large edits, the oldest can't be taken back. Its comments stay, so delete those yourself.

What you and others did stays. If someone has since changed the same part, that part stays too, and Writan says so. ⌘Z brings the agent's edits back.

Do this before you close the document or the agent joins it again. After that, use [version history](saving.md).

## Choose a provider for Writan

Writan can do two things with AI by itself: [what you ask at the caret](#ask-at-the-caret), and [naming new documents](#names-for-new-documents). Choose who does them under **Provider** in **Settings › AI agents**: Claude Code, Codex, Antigravity or Grok Build, if it's installed on this computer. Until you do, Writan uses none.

Writan picks a fast model of that provider: Claude Sonnet, GPT Sol, Gemini Helium or Grok. It runs the provider's own command, signed in as you, so what it does counts toward your plan there. Choosing Antigravity or Grok Build also connects it.

## Names for new documents

Once you've chosen a provider, a new document gets a name after its text: at about 60 words, and a better one at about 250. Presentations and workbooks need fewer. The name shows in the tab, and **Save** suggests it.

It stops once you save the document or [rename it](tabs-and-windows.md#rename-a-document). The provider gets the first two pages of text and nothing else. To turn this off, choose **None** as the provider.

## Ask at the caret

1. Select something in a Word document, presentation or workbook, or put the caret there.
2. Press ⌘J, or choose **Ask an agent at the selection…** in the command palette (⌘K).
3. Type what you want, and press Enter.

Writan starts [the provider you chose](#choose-a-provider-for-writan) in the background, in the document's folder. It gets your request, the document's name and what you selected. A note shows that it's working, with a button to stop it, and later its reply. If it fails, **Try again** brings back what you typed.

It runs as you, with your own agent settings, and may use Writan's tools without asking. It can't ask you anything, so it can't do a step that needs your approval, such as running a command your settings don't allow.

## Let agents open Writan

Agents can reach Writan only while it's open. Turn on **Run MCP in the background** in **Settings › AI agents** to change that. The server then keeps running after you quit, starts when you log in, and opens Writan when an agent needs it.

## Use an agent on another device

With [Tailscale](https://tailscale.com) on both devices, click **Share on Tailscale** in **Settings › AI agents** and add the address it shows to the agent. Tailscale keeps sharing it, also after a restart, until you click **Turn off** or stop letting agents in.

For an agent on a server whose files you open in Writan, see [files on a server](files-on-servers.md#let-an-agent-on-the-server-help).

## Who can reach your documents

**The address has no secret in it.** Writan doesn't ask you before an agent connects, and can't tell an agent from any other program.

Any program on this computer, including one run by another user account, can do this, except with documents you [keep agents out of](#keep-agents-out-of-one-document):

- read and change every Word document, presentation and workbook you have open, shared or not
- open other ones by their path, if your account can, and save them
- put a picture from your disk or a web address in a document
- take a picture of Writan's window
- change Writan's theme

After **Share on Tailscale**, any device that can reach this computer on your tailnet can read and change the documents you have open, and make new ones. It can't open or save files, use pictures from your disk or the web, see the window or change the theme.

Web pages and the public internet can't reach the address. What an agent sends to the company behind it is up to that agent.

**Let agents into your documents** turns all of it off, also for an agent on [a server](files-on-servers.md#let-an-agent-on-the-server-help) or [another computer](files-on-other-computers.md#let-an-agent-help) you open files from. It stops sharing on Tailscale too, so click **Share on Tailscale** again if you want that after turning agents back on.

## Limits

- When the first agent joins a document, your own undo history starts over. You can't undo what you did before that.
- Agents can't edit PDFs, CSV, Markdown, text files or pictures, and can't join documents with a password.
- An agent in a container can't connect through a name such as `host.docker.internal`. It has to use `127.0.0.1`, `localhost` or the Tailscale address.
- Ask at the caret isn't in the browser version. At most 8 of these agents run at once, and quitting Writan stops them.
- With Antigravity and Grok Build, wait until it has joined a document before you ask there again. If you also use that agent there yourself, Writan can mix the two up, and the end of one takes the other out of the document.
