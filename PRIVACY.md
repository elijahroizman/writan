# Privacy

Writan works on your computer. Your documents stay there unless you share one in a collaboration session, let an AI agent work on it, turn on Living Documents, or explicitly send one rendering report.

This page lists everything Writan sends over the internet and why. If something here is unclear or wrong, [open an issue](https://github.com/elijahroizman/writan/issues).

## Rendering reports

If a document looks wrong, **File → This Document Looks Wrong…** in the app, or **Looks wrong** when editing a shared document in a browser, can send Writan's developer a copy of that document and a screenshot of its document view so the problem can be reproduced. The report is private. It is not published anywhere.

A report is never sent automatically. The dialog first prepares everything on your computer and shows the screenshot, the document's file name and size, the small technical details that would be sent, and a place for your note. Nothing is uploaded unless you choose **Send report** in that dialog. Choosing Cancel sends nothing. This choice is separate from anonymous usage data; turning usage data off does not change it, and turning it on never sends documents.

The report goes to Writan's report service on [Cloudflare](https://www.cloudflare.com), which stores the document and screenshot privately. Their links stop working 30 days after they are sent, and the files are deleted within a day of that. The service files the report in Writan's private issue tracker, [Linear](https://linear.app), with your note, the file name and size, Writan's version and your system type, and private links to the document and screenshot that stop working when the files are deleted. That entry stays in the tracker while the problem is worked on.

Beyond the document's own contents, file name and your note, a report does not include the document's folder path, other open documents, other tabs, your or collaborators' names, or your usage-analytics identity. Live collaborator cursors, selections, location dots and name tags are left out of the screenshot. The report service uses the sender's IP address only to limit abuse. It never stores the address itself, only a fingerprint of it made with a secret key, which changes every day and is deleted the next day, and it does not put it in the report. Cloudflare's backups of the service's storage can keep those fingerprints for up to 30 days.

## Usage data

If you allow it, Writan sends anonymous usage data to [PostHog](https://posthog.com), an analytics service, on its US servers. The data shows which file types and features people use, how fast documents open, what goes wrong, and which versions and systems are in use. It guides what gets fixed and built next.

You can turn it on or off at any time in Settings › General › Help make Writan better.

### What it records

- When Writan starts: whether it's the first time on this computer, and how long it took.
- Each day you use Writan, once.
- An update: the version you had and the one you have now.
- Opening a document: its type, such as Word, PDF or Markdown, its extension, its size in rough steps such as "1 to 10 MB", and how long it took to show.
- A document that didn't open: its type and the step that failed, such as reading the file.
- Saving: the document's type, and whether autosave saved it.
- Exporting or converting: from which type to which format, and whether the copy went to a new tab, a file or the clipboard.
- Features you use, from a fixed list: split view, focus mode, typewriter scrolling, signing a PDF, filling in a PDF form, opening a PDF in Word, text recognition, version history, the command palette, find, find and replace, the theme editor, compiling LaTeX, presenting slides, printing, opening a folder, creating a document and combining files into one PDF.
- Sharing a document: its type, whether you shared it or joined, whether only AI agents were in it, the most people in it at once, and roughly how long it lasted.
- An AI agent connecting: which product it is, such as Claude Code or Codex, and whether it runs on this computer.
- Turning the LaTeX plugin on or off.
- Finishing the welcome screen: how many AI agents you connected there, whether LaTeX is on, whether you installed the `writan` command there, and whether this copy ran an earlier version of Writan.
- An error: which part of the app it happened in, and the kind of error from a fixed list of standard names, such as "TypeError". Never the error's message.

Each of these also carries:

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

Usage data is on by default everywhere except the European Union, the European Economic Area, the United Kingdom and Switzerland. Outside those places, Writan sends it from the first launch. The welcome screen shows the switch, and you can turn it off there or at any time in **Settings › General**.

In those European countries it starts off, and Writan sends nothing unless you turn it on. What happens before you choose waits in memory and goes only if you turn it on during that run. It's dropped if you leave it off or quit.

Writan works out which applies on your computer from its time zone, without looking anything up. If the time zone is set to UTC and so names no place, it goes by your language settings instead.

Turning it off stops sending at once, drops anything not yet sent and deletes the install ID from your computer. Events sent before can't be linked to you after that. If you turn it on again, Writan makes a new ID.

Copies built without Writan's analytics key, such as ones you build yourself, never send usage data. Neither does the browser version developers run with `npm run dev`.

### Editing in your browser

Someone who shares a document from Writan can send a link that opens it in a web browser, at writan.pages.dev, with nothing to install. The first time, the page asks for your name and whether to send usage data, with the same default as the app, and keeps both answers in cookies for writan.pages.dev, so it doesn't ask again. In the document, your name goes only to the people in it, as it does from the app, and usage data never includes it. Like any cookie, your browser also sends these with each request for the page to writan.pages.dev, which Cloudflare Pages serves; Writan's pages there don't read or keep them. Clearing the site's cookies makes the page ask again.

If you allow it, the page sends the same kind of anonymous usage data as the app, marked as coming from the browser. It also records:

- opening the page: whether the link had a code, and whether the page asked its first-time questions
- joining: the document's type, and how long it took to get in, waiting to be let in included
- not getting in, and why, from a fixed list such as "not let in" or "couldn't reach the person sharing"
- pressing Download Writan, and where on the page
- downloading a copy of the document: its type

The install ID is a cookie too. To change your answer, clear writan.pages.dev's cookies in your browser and open the link again.

## Other connections

Writan connects to these services, and to no others.

### Updates

About 10 seconds after it starts, and every 4 hours after that, Writan asks GitHub whether there's a new version and reads the release notes. On a Mac or Windows PC a new version downloads from GitHub in the background and installs when you choose. On Linux, Writan's package comes from a repository on GitHub, and your system's package manager checks it on its own schedule. These requests carry nothing about you or your documents.

### Downloads you choose

- The LaTeX plugin downloads from GitHub when you turn it on. If a newer Writan needs a newer plugin, Writan downloads it when it starts.
- Text recognition for scanned PDFs and pictures has English built in. Other languages download from GitHub when you pick them in Settings, or when a scan needs one you picked that hasn't downloaded yet.
- Installing TeX for the LaTeX plugin uses Homebrew or a CTAN mirror on a Mac, winget or a CTAN mirror on Windows, and your package manager on Linux. On Windows, MiKTeX can download LaTeX packages a document needs while it compiles.
- Adding a theme from Settings searches Open VSX and downloads the theme from there.

### Sharing a document

Sharing sends the document, its name, every change and everyone's cursor to the people you let in. Your display name goes with it.

On the same network, the computers connect to each other directly, and that connection is encrypted too. Writan 1.1 and earlier didn't encrypt it, and can't join a newer Writan this way. To find a session from its code, Writan asks the other computers on the network.

Over the internet, the code people type to join is kept by a small directory service on Cloudflare, run by Writan's developer. It stores the address the sharing computer can be reached at, which includes its IP addresses, for as long as you share. Writan renews the entry every two minutes, and it stops working 10 minutes after the last renewal, for example if Writan quits unexpectedly. The entry is deleted when you stop sharing, or within 24 hours after it stops working. The service also keeps the IP addresses of computers that create codes or type wrong ones for about 10 minutes, to stop guessing. It never receives the document, its name or anyone's name.

The document goes from computer to computer, encrypted end to end. When the computers can't reach each other directly, the traffic goes through relay servers run by n0, the company behind the networking library Writan uses. The relays can't read it. While a session is open, Writan also publishes a key and the address of its relay to n0's directory, so the other computers can find it.

### AI agents

When Settings › AI agents lets agents in, which is the default, Writan listens for agents such as Claude Code and Codex on port 47815, or another port if that one is taken. By default, the desktop app stops listening for agents when you quit. **Run MCP in the background** keeps the server running after you quit, starts it at login and lets agents open Writan. An agent needs the secret address Writan gives it when you set it up. An agent can read and change the Word documents, presentations and workbooks you have open. What it does with them, including what it sends to its own provider, is up to the agent.

An agent can also ask Writan to download a picture from a web address to put in a document.

### Living Documents

Off unless you turn it on in **Settings › Labs**. While it's on, Writan runs the Claude Code installed on your computer, signed in as you, to have Claude Haiku read files that are open from the same folder or in the same group, when there's a workbook among them. It sends the text of the Word documents and presentations, and the workbooks' numbers with their headings, cell addresses and file names. It sends them when the files open and again when their text or headings change. Anthropic handles them under the terms of your Claude account. Shared documents and files on other computers aren't sent.

### Starring on GitHub

After you've saved three different documents, Writan asks once whether you'd like to star it on GitHub. To skip the question if you've starred it already, Writan asks GitHub with the account this computer is signed in to: a `GH_TOKEN` or `GITHUB_TOKEN` variable, or the GitHub CLI's login. If you choose **Star on GitHub**, Writan stars it with that account. Without one, it opens Writan's GitHub page in your browser. Writan doesn't keep the token or send it anywhere else.

### Videos and links

Inserting a YouTube video in a slide downloads its thumbnail from YouTube. Playing a video loads YouTube's or Vimeo's player, and those services can see that you played it. Links you click open in your web browser.

## Questions and deletion

Open an issue at [github.com/elijahroizman/writan/issues](https://github.com/elijahroizman/writan/issues). Your events can only be found by the install ID, and Writan doesn't show it anywhere, so turning usage data off is the surest way to cut the link between you and what was sent.
