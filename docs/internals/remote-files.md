# Files on other computers

Writan opens a file on one of the person's other computers as if it were on this one. This page is about computers paired with a code. [Servers reached with SSH](servers.md) share the paths, the protocol and `src-tauri/src/remote/client.rs` with them.

A file there has the path `remote:<id>:<path there>`. The ordinary file commands in `src-tauri/src/files.rs` send such a path on, so tabs, the folder sidebar and autosave work unchanged. New code that takes a path has to expect one: it isn't a file this computer can open, and links in a document lead to the document's own computer (`onSameMachine` in `src/lib/remote.ts`).

## Who may open what

Connections are iroh, which checks that each side holds the secret key its id names. A computer has two keys in `remote.json`, one for the server process and one for the app, because iroh can't have both online with one id.

- **Access goes one way.** Entering a code lets nobody into this computer. A pairing from a nightly before 1.2 goes both ways until it's removed and added again, and Settings says so.
- **Nothing is shared until the person adds a folder** or chooses all folders. With all folders, hidden ones, `~/Library`, `~/AppData` and Writan's data folder are left out, so nobody can read this computer's keys (`Private` in `src-tauri/src/remote/mod.rs`).
- **Every request reads `remote.json` again** and checks the connection's id and the path. So **Forget** and removing a folder take effect at once.
- **A path counts as inside a folder only with its links resolved**, so a symlink can't lead out.

A save whose answer was lost can still have reached the file. The page remembers the digests of failed saves, so it doesn't take its own change for someone else's.

## The server process

The process that runs the MCP server, `writan mcp`, serves files too. Sharing a folder with a paired computer keeps it running after quit and starts it at login. That alone doesn't let agents in while the app is closed.

`writan serve` stays for servers paired with a nightly before servers were added over SSH, whose systemd service still runs it. It lets in only computers already paired. `writan pair` only says what to do instead. Remove both in the release after 1.2.

## Adding a computer with a code

The computer with the files shows a code, which leads to its address and a key through the same directory as [sharing](collaboration-connections.md#over-the-internet). The entry is marked `pair`, so a document's Join never takes it. The steps are at the top of `src-tauri/src/remote/pair.rs`.

The directory could name an attacker's computer, which would get at the files. So both computers show [two words](#two-words), and since a pairing lasts, **a person confirms them at each computer, and neither keeps anything before both have**:

- The computer entering the code takes no answer from before its person said yes, since whoever is in between could say yes at once.
- The first computer reports the other only after hearing that it's saved there, and takes it out again if it doesn't hear.
- One code is good for one computer. While one is being allowed, no other can be.
- The person is asked about at most 5 computers for one code, so someone in between has about 1 chance in 13,000.
- A refusal shows this computer's own text, never what the other wrote.
- Each code shown and each attempt has an id. A late answer, or a dialog closed while its code was being made, can't touch the next one.

Pairing with words is `writan/pair/2` in iroh. A computer that only knows `writan/pair/1` is told to update, and is never sent this one's name or ids, which it could allow without words.

### Two words

Someone in between could dial the first computer as the second and pass everything on. iroh wouldn't notice, since each side does talk to the endpoint it dialed. So both computers show two words made from both endpoints' ids, which differ when someone is in between. The exchange is at the top of `src-tauri/src/remote/words.rs`. What must stay true:

- **The computer with the code commits to its random value before it sees the other's.** Words made from the ids alone would fall to someone trying keys. This way someone in between matches one time in 65,536, however much computing they have.
- **Its person is asked before its value goes out.** The other way round, an attacker could compare first and hang up unseen.
- **A change to the word list or to what's hashed needs a new number in the label** in `ends`. Otherwise the words of two versions would differ with nobody in between.

## Agents on the computer with the files

Agents there use that computer's own MCP server. While its own Writan page isn't open, calls go to an app elsewhere that has files open from it, over a `bridge` the app opened.

- A bridge exists only while the page has a tab from that computer and lets agents in. So an app with nothing open from there doesn't take the calls.
- With several, the one opened last gets them.
- The agent sees only documents opened from its own computer and those it opened itself. A path it gives means a path there.

## Known gaps

- A computer that drops off without a goodbye keeps its bridge until QUIC gives up, and calls sent to it meanwhile fail.
- A save there and one from here in the same moment can both pass the check, as with two apps on one computer.
- Version history isn't shown for these files. Versions of what's saved from elsewhere are kept there, in `remote-files/` in Writan's data folder. An older Writan there can't keep the current file, so **Replace** refuses.
- Phones and the web build can't open files on other computers.

- A paired computer whose Writan is older than `Rename` (`PROTO` 5) can't have its files renamed from here.

## Tests

`src-tauri/examples/remote_peer.rs` plays both sides without a window, on one computer or two, and says how at its top. Give each side its own `HOME` and `XDG_DATA_HOME`, or it uses your real settings. `tests/stress/ui/remote-files.mjs` covers the page with a fake backend.
