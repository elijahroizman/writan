# Files on a server

Open and edit files on a Linux computer you reach with `ssh`, without copying them to yours first. If `ssh myserver` works in a terminal, it works here too, also over Tailscale.

For a Mac or a Windows PC, use [a code](files-on-other-computers.md) instead.

## Add a server

1. In **Settings › Other computers**, click **Add a server**.
2. Pick a host from your `~/.ssh/config`, or type what you'd type after `ssh`, such as `ada@example.com`.
3. If `ssh` asks for a password or a code, or whether to trust the server, answer in Writan. The answer goes to `ssh`, and Writan doesn't keep it.

Writan puts a small helper in `~/.local/share/writan-server` on the server. It runs only while you're connected, and there's nothing else to install.

## Open a file

Choose **Open from another computer…** on Home or in the command palette. It shows what changed lately and the folders that have documents.

- Type to find a document by name.
- **Show all folders** adds hidden folders and folders of software, such as cloned repositories. Search leaves those out until you go into them.
- **Open this folder** puts the folder you're in in the sidebar.

Writan connects to your servers each time it starts. If one needs a password, Writan asks when you pick it.

## Edit and save

You edit the server's own file. Autosave and [version history](saving.md) work as usual, and the versions are kept on the server. Writan never stores a copy of the file on your computer, only edits that aren't saved yet, and those are encrypted.

If another program changes the file, your tab shows the new version. If you have unsaved edits, Writan asks which version to keep.

## If the connection drops

Keep typing. Writan reconnects by itself and saves what's waiting. If the server needs a password again, click **Retry**.

You can also quit. Writan keeps your unsaved edits and brings them back once the server can be reached. Closing only the tab asks whether to wait for the server, save a copy or discard the edits.

## Let an agent on the server help

An AI agent you run on the server, for example in an `ssh` session, can work in the documents you have open from there while you watch. Connect to the server from Writan once, then run one of these on the server:

```sh
claude mcp add --scope user writan -- ~/.local/share/writan-server/mcp   # Claude Code
codex mcp add writan -- ~/.local/share/writan-server/mcp                 # Codex
```

Start a new session in the agent afterwards. You do this once per server.

The agent sees only Word, PowerPoint and Excel files from that server, never your computer's. While you have a file from the server open, it can also open and save others there. This works even when **Let agents into your documents** is off, because that switch is for [agents that connect to your computer](ai-agents.md#who-can-reach-your-documents).

## Remove a server

Click **Remove** beside it in **Settings › Other computers**. To take Writan off the server too, delete `~/.local/share/writan-server` there. That also deletes the versions it kept.

If `XDG_DATA_HOME` is set on the server, `writan-server` is in that folder instead.

## Limits

- The server needs Linux on an x86-64 or ARM64 processor, and your computer needs `ssh`.
- A `.tex` file on a server can be edited but not made into a PDF. Save a copy on your computer for that.
- After a crash, two things don't come back: a picture you were editing out of a server's document, and a converted copy you hadn't saved.
- If you have files from one server open on two computers, agents there reach the one where you opened a file from it last.
