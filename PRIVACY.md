# Privacy

Writan works on your computer. Your documents stay there unless you share one, let an AI agent work on one, let another of your computers open one, or send one in a rendering report.

This page lists everything Writan sends over the internet and why. If something here is unclear or wrong, [open an issue](https://github.com/elijahroizman/writan/issues).

## Rendering reports

If a document looks wrong, you can send Writan's developer a copy of it and a screenshot of its document view, so the problem can be reproduced. Choose **This document looks wrong…** in a tab's right-click menu or the command palette, or **Looks wrong** when you edit a shared document in a browser. The report is private and isn't published anywhere.

**Nothing is sent until you choose Send report.** The dialog first prepares everything on your computer and shows what would go. Choosing **Cancel** sends nothing. This is separate from usage data: turning that on never sends documents.

A report has:

- the document as it is in Writan, with changes you haven't saved. If a Word, PowerPoint or Excel file has a password, the copy goes without it, and the dialog says so. A PDF you haven't changed goes with its password still on, so the developer can't open it
- the screenshot, without other people's cursors, selections, location dots and name tags
- the document's file name, type and size
- your note
- Writan's version, your system type and your language

Beyond what's in the document, its file name and your note, it doesn't include the document's folder path, other open documents or tabs, your or collaborators' names, or your usage data ID.

### Where a report goes

- **Report service:** Writan's service on [Cloudflare](https://www.cloudflare.com) stores the document and screenshot privately. Links to them stop working 30 days after they're sent, and the files are deleted within a day of that.
- **Issue tracker:** the service adds an entry to Writan's private tracker, [Linear](https://linear.app), with your note, the file name and size, Writan's version, your system type, and private links to the two files. The entry stays while the problem is worked on, also after the files are gone.
- **Fingerprint of the document:** the service keeps one for up to 30 days, to notice when the same document is reported again.
- **Your IP address:** it's used only to limit abuse, and isn't put in the report. The service never stores the address itself, only a fingerprint of it made with a secret key. That changes every day and is deleted the next day. Cloudflare's backups of the service's storage can keep those fingerprints for up to 30 days.

## Usage data

If you allow it, Writan sends anonymous usage data to [PostHog](https://posthog.com), an analytics service, on its US servers. It shows which file types and features people use, how fast documents open, what goes wrong, and which versions and systems are in use. It guides what gets fixed and built next.

You can turn it on or off at any time with **Help make Writan better** in **Settings › General**.

### What it records

- **Writan starting:** whether it's the first time on this computer, and how long it took.
- **Each day you use Writan**, once.
- **An update:** the version you had and the one you have now.
- **Opening a document:** its type, such as Word or PDF, its extension, its size in rough steps such as "1 to 10 MB", whether you opened it or Writan reopened it, how long it took to show, and whether Writan's document engine had to start for it.
- **A document that didn't open:** its type and extension, and the step that failed, such as reading the file.
- **Saving:** the document's type, and whether autosave saved it.
- **Exporting or converting:** from which type to which format, and whether the copy went to a new tab, a file or the clipboard.
- **Features you use**, from a fixed list, some with the document's type: split view, focus mode, typewriter scrolling, signing a PDF, filling in a PDF form, opening a PDF in Word, text recognition, version history, the command palette, find, find and replace, the theme editor, compiling LaTeX, presenting slides, printing, opening a folder, creating a document and combining files into one PDF.
- **Sharing a document:** its type, whether you shared it or joined, whether only AI agents were in it, the most people in it at once, and roughly how long it lasted.
- **An AI agent connecting:** which product it is, such as Claude Code or Codex, and whether it runs on this computer.
- **Turning LaTeX on or off.**
- **Finishing the welcome screen:** how many of its pages you saw, how many AI agents you connected there, whether LaTeX is on, whether you installed the `writan` command there, and whether this copy ran an earlier version of Writan.
- **An error:** which part of the app it happened in, how Writan noticed it, and the kind of error from a fixed list of standard names, such as "TypeError". Never the error's message.

Each of these also carries:

- the time it happened
- a random ID made for this install, which isn't linked to you, your account or your computer's hardware
- Writan's version and update channel
- whether your system is macOS, Windows or Linux, and its processor type
- the language your system is set to, such as en-US

### What usage data never records

- your documents or anything in them
- file names, folder names or paths
- what you type, search for or paste
- links in your documents
- your name, or the names of people you share with
- error messages
- your location

Like every server you connect to, PostHog receives your IP address. Writan asks PostHog not to work out a location from it, and Writan's PostHog project is set to discard IP addresses. Writan also tells PostHog not to build a profile for the install ID.

### When it's on

**In Europe it starts off.** That's the European Union, the European Economic Area, the United Kingdom, Switzerland and any other place with a European time zone. Writan sends nothing unless you turn it on. What happens before you choose waits in memory and goes only if you turn it on during that run. It's dropped if you leave it off or quit.

**Everywhere else it starts on.** Writan sends it from the first launch. The welcome screen shows the switch, and you can turn it off there or in Settings.

Writan works out which applies on your computer from its time zone, without looking anything up. If the time zone is set to UTC and so names no place, it goes by your language settings instead.

**Turning it off** deletes the install ID from your computer, drops what's waiting and sends nothing more. Only a request that's already on its way can still arrive. Events sent before can't be linked to you after that. If you turn it on again, Writan makes a new ID.

Copies built without Writan's analytics key, such as ones you build yourself, never send usage data. Neither does the browser version developers run with `npm run dev`.

### Editing in your browser

Someone who shares a document from Writan can send a link that opens it in a web browser, at an address ending in writan.pages.dev, which Cloudflare Pages serves. The first time, the page asks for your name and whether to send usage data, with the same default as the app.

It keeps both answers in cookies for a year, so it doesn't ask again. Like any cookie, your browser also sends them with each request for the page. Writan's pages there don't read or keep them on the server. Your name goes only to the people in the document, and usage data never includes it.

If you allow it, the page sends the same kind of usage data as the app, without your processor type and marked as coming from the browser. It also records:

- opening the page: whether the link had a code, and whether the page asked its first-time questions
- joining: the document's type, and how long it took to get in, waiting to be let in included
- not getting in, and why, from a fixed list such as "not let in" or "couldn't reach the person sharing"
- pressing **Download Writan**, and where on the page
- downloading a copy of the document: its type

The install ID is a cookie too. To change your answer, clear the cookies for writan.pages.dev in your browser and open the link again.

## Other connections

Writan connects to these services, and to no others.

### Updates

About 10 seconds after it starts, and every 4 hours after that, Writan asks GitHub whether there's a new version and reads the release notes. On a Mac or Windows PC a new version downloads from GitHub in the background and installs when you quit or choose to restart. On Linux, Writan's package comes from a repository on GitHub, and your system's package manager checks it on its own schedule. These requests carry nothing about you or your documents.

### Downloads you choose

- **Text recognition** for scanned PDFs and pictures has English built in. Other languages download from GitHub when you pick them in Settings, or when a scan needs one you picked that hasn't downloaded yet.
- **TeX for LaTeX** installs with Homebrew or from a CTAN mirror on a Mac, with winget or from a CTAN mirror on Windows, and with apt on Linux. On Windows, MiKTeX can download LaTeX packages a document needs while it compiles.
- **Adding a theme** from Settings searches Open VSX and downloads the theme from there.

### Sharing a document

Sharing sends the document, its name, every change and everyone's cursor to the people you let in. Your display name goes with it. All of it goes from computer to computer, encrypted end to end.

**On the same network,** the computers connect to each other directly. To find a session from its code, Writan asks the other computers on the network. Writan 1.1 and earlier didn't encrypt this connection, and can't join a newer Writan this way.

**Over the internet,** the computers connect directly when they can. When they can't, and always for someone in a browser, the traffic goes through relay servers run by n0, the company behind the networking library Writan uses. The relays can't read it. While a session is open, Writan also publishes a key and the address of its relay to n0's directory, so the other computers can find it.

**That key stays the same** from the first time you share or join a document, so people you let in can come back after you restart Writan. It's random and says nothing about you, but n0 could tell that two sessions came from the same computer. Opening a document whose sharing is paused connects to these services again, as sharing it did.

**If the person sharing closes the document, or their computer can't be reached any more, someone else in it can carry it on.** So that nobody waits long for this, the Writan of everyone who has it open can be reached through these services meanwhile. The others' computers then connect to theirs in the same way, also to ask each other whether they lost the person sharing too. So they learn each other's IP addresses, and get the names of everyone who was let in. Writan doesn't show the addresses. While someone has a document for someone else, or may have, both computers' Writan connects to these services as soon as it starts, even if you don't open the document. That's how the owner gets everyone's changes back.

**Documents others share with you stay on your computer too,** so you can open them while the other person is away. Writan deletes that copy when sharing ends, when you take the document off **Shared with me**, or 14 days after you last opened it, unless it has changes that never reached them. Then it asks you.

**The code directory** is a small service on Cloudflare, run by Writan's developer, that keeps the codes people type to join. It never receives the document, its name or anyone's name. It stores:

- **For each code:** how to reach the sharing computer, which includes its IP addresses, with a random key for that code and Writan's version. Writan renews the entry every two minutes, and it stops working 10 minutes after the last renewal, for example if Writan quits unexpectedly. It's deleted when you stop sharing or close the document, or about a day after it stops working.
- **The IP address of a computer that creates a code**, to limit abuse, for about 10 minutes.
- **The IP address of a computer that tries a wrong code**, to stop guessing, for about a minute.

Cloudflare's backups of the directory's storage can keep deleted entries for up to 30 days.

If the person sharing has another version of Writan, yours asks writan.pages.dev whether that version can open the document in a browser. That request has only the version in it.

### Files on your other computers

When you [let another computer open your files](docs/user/files-on-other-computers.md), the two connect as for sharing over the internet: directly when they can, otherwise through n0's relays, and always encrypted end to end. The files you open, your changes and the names of files and folders go between them.

- While you add a computer, its code is in the code directory, as described above. The two computers also send each other their names.
- As long as a computer can open your files, yours publishes a key and the address of its relay to n0's directory, also after you quit Writan.

[Files on a server](docs/user/files-on-servers.md) go over your own `ssh` connection, and through no service of Writan's.

### AI agents

**Let agents into your documents** in **Settings › AI agents** is on by default. Writan then listens for agents such as Claude Code and Codex on port 47815 of your computer, or another port if that one is taken.

**The address has no secret in it.** Any program on this computer can use it, including one run by another user account. It can read and change the Word documents, presentations and workbooks you have open, open and save others, put pictures from your disk in them, and take a picture of Writan's window.

If you choose **Share on Tailscale**, devices on your tailnet can also read and change the documents you have open. [Who can reach your documents](docs/user/ai-agents.md#who-can-reach-your-documents) has the details.

- By default, Writan stops listening when you quit. **Run MCP in the background** keeps the server running after you quit, starts it at login and lets agents open Writan.
- An agent on a server or another computer you open files from can work in the documents you have open from there, while agents are let in on this computer.
- **Ask at the caret** gives the provider you chose your request, the document's name and what you selected.
- **Naming new documents** gives the provider you chose the first 6,000 characters of a document you make, up to four times, until you save or rename it. It happens by itself, but only after you choose one under **Provider** in **Settings › AI agents**. **None** there stops it.
- Both go through the provider's own command on your computer, with your account there. Writan never sees your login there.
- A question about a name can't read files, run commands or open web pages. Antigravity can still search the web. Writan deletes the question from Antigravity's history on your computer, unless you quit Writan before the answer. Grok Build may keep it in its own.
- An agent can ask Writan to download a picture from a web address to put in a document.

Turn off **Let agents in** in the menu of a document's tab to keep agents and your provider out of that one. What it can't keep from them is in [Keep agents out of one document](docs/user/ai-agents.md#keep-agents-out-of-one-document).

What an agent does with your documents, including what it sends to its own provider, is up to the agent.

### Starring on GitHub

After you've saved three different documents, Writan asks once whether you'd like to star it on GitHub. To skip the question if you've starred it already, Writan asks GitHub with the account this computer is signed in to: a `GH_TOKEN` or `GITHUB_TOKEN` variable, or the GitHub CLI's login. If you choose **Star on GitHub**, Writan stars it with that account. Without one, it opens Writan's GitHub page in your browser. Writan doesn't keep the token or send it anywhere else.

### Videos and links

Inserting a YouTube video in a slide downloads its thumbnail from YouTube. Playing a video loads YouTube's or Vimeo's player, and those services can see that you played it. Links you click open in your web browser.

## Questions and deletion

Open an issue at [github.com/elijahroizman/writan/issues](https://github.com/elijahroizman/writan/issues). Your events can only be found by the install ID, and Writan doesn't show it anywhere, so turning usage data off is the surest way to cut the link between you and what was sent.
