# AI agents

An AI agent such as Claude Code or Codex can work in the Word documents, presentations and workbooks you have open. It joins like another person: you see its name, its caret and each change as it makes it.

Agents are let in unless you turn that off. Read [who can reach your documents](#who-can-reach-your-documents) first, especially on a computer you share.

## Connect an agent

1. Open **Settings › AI agents** and click **Connect** beside Claude Code, Codex, Antigravity, Grok Build, Hermes Agent or Pi.
2. Start a new session in the agent.
3. Open a document in Writan and ask the agent to work on it.

For any other agent, click **Copy address** and add it as a remote MCP server. Pi needs version 0.99 or later.

**Remove** takes Writan back out of an agent. To let none in, turn off **Let agents into your documents**.

## Turn AI off

**Use AI** in **Settings › AI agents** turns off everything Writan does with AI for you, and keeps your agents out. Turning it on again brings back what you had on. A guest's agent can still ask to join a document you share. Each feature also has its own switch there:

| Switch | At first |
| --- | --- |
| **Let agents into your documents** | On |
| **Run MCP in the background** | Off |
| **Ask at the caret** | On, once you choose a provider |
| **Name new documents** | Off |

**Ask at the caret** needs agents to be let in. Turning either off stops an agent you asked that's still working.

## What an agent can do

- **Read and look:** the text, tables, formulas and comments, plus pictures of pages, slides and cells.
- **Edit:** most of what you can do yourself, such as writing, formatting, and changing tables, charts, slides and PivotTables.
- **Check:** run the [layout check](layout-check.md) and fix what it finds.
- **Files:** open a document, make a new one and save it. It can't save over another file that already exists.
- **Writan itself:** change the [theme](appearance.md). An agent can also build you a [changed interface](custom-interface.md), which Writan asks you about before it loads.

## Work beside an agent

You can keep typing while an agent works. Agents are told to stay out of where others are working, but nothing stops them from editing there. The faces in the title bar show who's in the document.

If you [share the document](sharing.md), everyone sees your agent as yours, such as "Ada's Claude". When a guest's agent wants to join, the person sharing is asked to let it in.

## Undo an agent's edits

Your own undo doesn't touch an agent's edits. Once an agent has changed something, an undo button appears in the title bar:

- **Last edit** takes back its latest edit.
- **All edits** takes back everything it did, as far as Writan still remembers. After very many or very large edits, the oldest can't be taken back. Its comments stay, so delete those yourself.

What you and others did stays. If someone has since changed the same part, that part stays too, and Writan says so. ⌘Z brings the agent's edits back.

Do this before you close the document or the agent joins it again. After that, use [version history](saving.md).

## Choose a provider for Writan

An AI provider does what you [ask at the caret](#ask-at-the-caret). Choose which beside **Provider** in **Settings › AI agents**: Claude Code, Codex, Antigravity or Grok Build, if it's installed on this computer. Until you do, Writan uses none.

Writan picks a fast model of that provider: Claude Sonnet, GPT Sol, Gemini Helium or Grok. It runs the provider's own command, signed in as you, so what it does counts toward your plan there. Choosing Antigravity or Grok Build also connects it, unless **Ask at the caret** is off.

## Names for new documents

Turn on **Name new documents** in **Settings › AI agents**. A new document then gets a name from its text: at about 60 words, and perhaps a better one at about 250. Presentations and workbooks need fewer. The name shows in the tab, and **Save** suggests it.

A small model inside Writan picks a phrase from the first page. It needs no provider, and nothing leaves your computer. When no phrase is clearly a good name, the document stays untitled.

It stops once you save the document or [rename it](tabs-and-windows.md#rename-a-document).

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

Any program on this computer, including one run by another user account, can:

- read and change every Word document, presentation and workbook you have open, shared or not
- open other ones by their path, if your account can, and save them
- put a picture from your disk or a web address in a document
- take a picture of Writan's window, whatever is open in it
- change Writan's theme

After **Share on Tailscale**, any device that can reach this computer on your tailnet can read and change the documents you have open, and make new ones. It can't open or save files, use pictures from your disk or the web, see the window or change the theme.

Web pages and the public internet can't reach the address. What an agent sends to the company behind it is up to that agent.

**Let agents into your documents** turns all of it off, also for an agent on [a server](files-on-servers.md#let-an-agent-on-the-server-help) or [another computer](files-on-other-computers.md#let-an-agent-help) you open files from. So does **Use AI**. Both stop sharing on Tailscale too, so click **Share on Tailscale** again if you want that after turning agents back on.

## Limits

- When the first agent joins a document, your own undo history starts over. You can't undo what you did before that.
- Agents can't edit PDFs, CSV, Markdown, text files or pictures, and can't join documents with a password.
- An agent in a container can't connect through a name such as `host.docker.internal`. It has to use `127.0.0.1`, `localhost` or the Tailscale address.
- Names for new documents can only use words that are in the document, so many letters, notes and spreadsheets stay untitled.
- Ask at the caret and names for new documents aren't in the browser version. At most 8 agents asked at the caret run at once, and quitting Writan stops them.
- With Antigravity and Grok Build, wait until it has joined a document before you ask there again. If you also use that agent there yourself, Writan can mix the two up, and the end of one takes the other out of the document.
