# Files on other computers

Writan opens a file on one of the person's other computers as if it were on this one. This page is about computers paired with a code. A server reached with SSH is in [servers.md](servers.md), and shares the paths, the protocol and `client.rs` with these. The code is in `src-tauri/src/remote/`, and the page's side is `src/lib/remote.ts`.

## Paths

A file on another computer has the path `remote:<id>:<path there>`, where `<id>` is the first 10 hex characters of that computer's host id. `files.rs` sends such a path to `remote/client.rs` from `read_file`, `write_file`, `path_info`, `list_dir` and `walk_dir`, so tabs, the folder sidebar, Find a file and autosave work on it unchanged. The page shows it as `bbb: ~/reports/a.md` (`displayPath`), and hides Show in Finder and version history for it.

## Transport

Every connection is iroh 1.5 QUIC, with n0's relays and address lookup (`presets::N0`). iroh checks that each side holds the secret key its id names. Each computer has two keys in `remote.json`, in Writan's data folder:

- The host key belongs to the server process, which answers requests (`host.rs`). iroh finds it by that id, and connects directly when it can.
- The client key belongs to the app, which dials (`client.rs`).

Access goes one way. Each computer in `remote.json` has `opens` (this one opens its files) and `letIn` (it opens this one's), and the server lets in only the client ids of those with `letIn`. A pairing from a nightly before 1.2 has neither field and still goes both ways, until it's removed and added again. Settings says so. Nothing is shared until the person adds a folder or chooses all folders (`allFolders`). With all folders shared, a path with a hidden part (a name starting with `.`), `~/Library`, `~/AppData` and Writan's data folder are left out (`Config::serves`), so a paired computer can't read this one's keys. Each request reloads `remote.json` and checks the connection's id and every path again, so **Forget** and removing a folder take effect at once. A path counts as inside a shared folder only after `canonicalize`, so a symlink can't lead out. A path that doesn't exist yet counts by its parent folder.

Requests are JSON frames, a 4-byte big-endian length and the bytes, one stream each (`proto.rs`): `hello`, `list`, `walk`, `documents`, `info`, `read`, `write` and `bridge`. A write carries the SHA-256 the app last read, and the host refuses it with the same conflict a local save gets when the file changed since. The page then asks what to keep (`saveOver` in `src/state/workspace.ts`). Replace sends `x-keep-current`, which `write_file` refuses for a `remote:` path, because the host can't put the current file into version history yet. A save whose answer was lost can still have reached the file, so the page remembers the digests of failed saves and doesn't take one it finds there for someone else's change. A request is at most 64 KB and a file at most 1 GiB.

## The server process

The same process that runs the MCP server for agents (`writan mcp`, `collab/background.rs`) serves files. Sharing a folder with at least one paired computer keeps this process running after quit and starts it at login. It serves MCP while the app is closed only if background MCP is on or the server was started manually. `reconcile` starts and stops the host as `remote.json` changes; the app tells it to reload through `/control/<key>/reload`.

`writan serve` runs the same process in the foreground, for servers paired with a nightly before servers were added over SSH, whose systemd service still runs it. It only goes on for computers already let in, and says how to add the server again. `writan pair` only says that. Remove both in the release after 1.2.

## Adding a computer with a code

The computer with the files shows the code (`pair.rs`), once it shares something. It runs a short-lived iroh endpoint and puts an invite under a six-digit code in the code directory that document sharing uses (`collab/directory.rs`). The invite holds that endpoint's address and a new 128-bit key, and is marked `pair: true` so a document's Join never takes it. The directory entry is renewed every 2 minutes while the dialog is open.

The other computer dials the invite and sends the key, compared in constant time, with its name and both ids. Then the two work out [two words](collaboration.md#two-words) as when joining a document, with the same code (`words.rs`), the computer that shows the code in the host's place and `pair computers` in the session's. The code directory could name a computer of an attacker's, which would then pass everything on and get at the files, and the words are what shows it.

A pairing lasts, so a person confirms the words at each computer, and nothing is kept before both have:

1. The first computer shows the words with **Allow** and **Deny**. The other asks "Do both computers show these words?", with **Yes, they match** and **No**.
2. After **Yes**, the other computer sends `{ agree: true }`. It doesn't take an answer from before that, since whoever is in between could say yes at once.
3. With both **Allow** and `agree`, the first computer saves the other as `letIn` and answers with its own name and ids.
4. The other saves it as `opens` and sends `{ saved: true }`, and only then does the first report it, so the first request never races the save. Without `saved`, the first takes the other out again.

The people have 2 minutes. Either one saying no, closing the dialog or going away ends it on both.

- **One code, one computer.** **Allow** takes the code for that request (`Showing.taken`). Another can't be allowed until that one is done, and gets its chance if it didn't work.
- **One showing at a time.** Each has an id from the page, checked under one lock wherever something is published, counted or stopped (`Shows`, `Show::with`). So a dialog closed while its code is being made doesn't leave the code up, and computers that dialed an earlier code can't use up or stop the next one. An attempt to enter a code has an id too, so a late **Yes** or **No** doesn't reach the next one. A stop can get here before its start, so it's kept until then (`Stops`).
- **Tries.** The person is asked about at most 5 computers for one code (`MAX_ASKS`), so someone in between has 5 chances in 65,536, about 1 in 13,000, until a new code is shown.
- **Refusals.** The computer entering a code shows its own message for one, never what the other wrote.

**Older versions.** Pairing with words is `writan/pair/2` in iroh. A nightly from before them only knows `writan/pair/1`. One that shows a code is never sent this computer's name or ids, which it could allow without words. The connection fails for want of a common name, and the person is told to update it. One that enters a code gets an `error` it shows as it is, which says to update. Computers paired before keep working: all of this is only about new pairings.

## Agents on the computer with the files

Agents on the computer with the files connect to its MCP server as usual. When its own Writan page isn't open, `collab/mcp.rs` passes their calls to the newest remote bridge: a `bridge` stream the app on another computer opened (`client.rs`) while the page has a tab from this computer. The page tells the app which computers it has tabs from (`remote_bridge_machines`), restored tabs included, and a bridge closes when its last tab does, so an app with nothing open from this computer doesn't take the calls. With several bridges, calls go to the one that opened last. Forgetting a computer closes its bridge at once. That page runs the call (`startRemoteBridge` in `src/collab/agents/bridge.ts`) in a session marked with the machine. The session lists only documents opened from that machine and documents it opened itself, and a path it gives in `open_document` or `save_document` becomes a `remote:` path on its machine. When a bridge closes, the calls it owed fail at once. With no bridge, a call gets an error that says to open a folder from this computer in Writan elsewhere.

## Testing between two computers

`src-tauri/examples/remote_peer.rs` plays both sides without a window. `share` shows a code and allows whoever enters it. `open` enters it, and then lists, reads, writes, checks a stale write, a hidden file and a path outside the shared folders, and answers the other computer's agents. On one computer, or two:

```sh
cd src-tauri && cargo build && cargo build --example remote_peer
mkdir -p /tmp/e2e/{S,D,docs} && echo '# Notes' > /tmp/e2e/docs/notes.md
HOME=/tmp/e2e/S XDG_DATA_HOME=/tmp/e2e/S target/debug/examples/remote_peer share /tmp/e2e/docs &   # prints a code
HOME=/tmp/e2e/D XDG_DATA_HOME=/tmp/e2e/D target/debug/examples/remote_peer open <code>
```

Once it's let in, `HOME=/tmp/e2e/S XDG_DATA_HOME=/tmp/e2e/S target/debug/writan serve` answers for the files. `HOME` and `XDG_DATA_HOME` keep each side's settings and login item apart from the app's. `tests/stress/ui/remote-files.mjs` covers the page with a fake backend.

## Known gaps

- A computer that drops off without closing its connection keeps its bridge until QUIC's idle timeout, about 30 seconds. Calls sent to it in that time fail after the timeout.
- With two apps that both have tabs from one computer, agents there reach only the one whose bridge opened last.
- A save from the computer with the files and one from another computer that land in the same moment can both pass the digest check, as two local apps saving one file can.
- Phones and the web build can't open files on other computers.
