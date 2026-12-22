# Files on other computers

Writan opens a file on one of the person's other computers as if it were on this one. This page is about computers paired with a code. A server reached with SSH is in [servers.md](servers.md), and shares the paths, the protocol and `client.rs` with these. The code is in `src-tauri/src/remote/`, and the page's side is `src/lib/remote.ts`.

## Paths

A file on another computer has the path `remote:<id>:<path there>`, where `<id>` is the first 10 hex characters of that computer's host id. `files.rs` sends such a path to `remote/client.rs` from `read_file`, `write_file`, `path_info`, `list_dir` and `walk_dir`, so tabs, the folder sidebar, Find a file and autosave work on it unchanged. The page shows it as `bbb: ~/reports/a.md` (`displayPath`), and hides Show in Finder and version history for it.

## Transport

Every connection is iroh 1.5 QUIC, with n0's relays and address lookup (`presets::N0`). iroh checks that each side holds the secret key its id names. Each computer has two keys in `remote.json`, in Writan's data folder:

- The host key belongs to the server process, which answers requests (`host.rs`). It listens on UDP port 47816 when that port is free, so a peer on the same tailnet or network can dial it directly.
- The client key belongs to the app, which dials (`client.rs`).

A computer lets in only the client ids of computers it paired with. It shares its home folder unless the person chose folders (`allFolders` in `remote.json`). A `remote.json` from before that choice keeps sharing its chosen folders, or nothing if it already had a paired computer and no folder. With all folders shared, a path with a hidden part (a name starting with `.`), `~/Library`, `~/AppData` and Writan's data folder are left out (`Config::serves`), so a paired computer can't read this one's keys. Each request reloads `remote.json` and checks the connection's id and every path again, so **Forget** and removing a folder take effect at once. A path counts as inside a shared folder only after `canonicalize`, so a symlink can't lead out. A path that doesn't exist yet counts by its parent folder.

Requests are JSON frames, a 4-byte big-endian length and the bytes, one stream each (`proto.rs`): `hello`, `list`, `walk`, `info`, `read`, `write` and `bridge`. A write carries the SHA-256 the app last read, and the host refuses it with the same conflict a local save gets when the file changed since. The page then asks what to keep (`saveOver` in `src/state/workspace.ts`). Replace sends `x-keep-current`, which `write_file` refuses for a `remote:` path, because the host can't put the current file into version history yet. A save whose answer was lost can still have reached the file, so the page remembers the digests of failed saves and doesn't take one it finds there for someone else's change. A request is at most 64 KB and a file at most 1 GiB.

## The server process

The same process that runs the MCP server for agents (`writan mcp`, `collab/background.rs`) serves files. Sharing a folder with at least one paired computer keeps this process running after quit and starts it at login. It serves MCP while the app is closed only if background MCP is on or the server was started manually. `reconcile` starts and stops the host as `remote.json` changes; the app tells it to reload through `/control/<key>/reload`.

`writan serve` shares what `remote.json` says, all folders by default. `writan serve <folder>` adds the folder and switches to chosen folders, and `writan serve --all` switches back. Either then runs the same process in the foreground, for a computer without the desktop app. `install.sh` at the top of the repository installs the package on a server with apt, dnf or pacman, and with `--systemd` adds `/etc/systemd/system/writan.service`, which runs `writan serve` as the person who ran it. It needs the .deb's libraries but no display: none of `src-tauri` it reaches opens a web view. The engine and the agent tools run only in the page, so a headless computer can't run tools itself.

## Pairing

Pairing happens once per pair of computers (`pair.rs`). The computer that shows a code runs a short-lived iroh endpoint and puts an invite under a six-digit code in the code directory that document sharing uses (`collab/directory.rs`). The invite holds that endpoint's address and a new 128-bit key, and is marked `pair: true` so a document's Join never takes it. The directory entry is renewed every 2 minutes while the dialog is open. On the tailnet, the same computer answers `GET /writan/pair` on TCP port 47817 with the invite, and the other computer lists those offers (`remote_tailnet_offers`), so the person can pair without typing.

The joining computer dials the invite and sends the key, compared in constant time, with its name and both ids. The showing computer's person has 60 seconds to allow it. On yes, the showing computer saves the joiner and answers with its own name and ids. The joiner saves them and acknowledges, and only then does the showing computer report it paired, so the first request after pairing never races the save. `writan pair <code>` is the joining side on a computer without the app. Pairing from a headless computer therefore always starts with the desktop showing the code, and the person allows it there.

## Agents on the computer with the files

Agents on the computer with the files connect to its MCP server as usual. When its own Writan page isn't open, `collab/mcp.rs` passes their calls to the newest remote bridge: a `bridge` stream the app on another computer opened (`client.rs`) while the page has a tab from this computer. The page tells the app which computers it has tabs from (`remote_bridge_machines`), restored tabs included, and a bridge closes when its last tab does, so an app with nothing open from this computer doesn't take the calls. With several bridges, calls go to the one that opened last. Forgetting a computer closes its bridge at once. That page runs the call (`startRemoteBridge` in `src/collab/agents/bridge.ts`) in a session marked with the machine. The session lists only documents opened from that machine and documents it opened itself, and a path it gives in `open_document` or `save_document` becomes a `remote:` path on its machine. When a bridge closes, the calls it owed fail at once. With no bridge, a call gets an error that says to open a folder from this computer in Writan elsewhere.

## Testing between two computers

`src-tauri/examples/remote_peer.rs` plays the app's side without a window. It shows a code, allows whoever enters it, and then lists, reads, writes, checks a stale write, a hidden file and a path outside the shared folders, and answers the other computer's agents. On one computer, or two:

```sh
cd src-tauri && cargo build && cargo build --example remote_peer
mkdir -p /tmp/e2e/docs && echo '# Notes' > /tmp/e2e/docs/notes.md
XDG_DATA_HOME=/tmp/e2e/S target/debug/writan serve /tmp/e2e/docs &
XDG_DATA_HOME=/tmp/e2e/D target/debug/examples/remote_peer   # prints a code
XDG_DATA_HOME=/tmp/e2e/S target/debug/writan pair <code>
```

Each `XDG_DATA_HOME` keeps that side's `remote.json` and `mcp.json` apart from the app's. Then an MCP client pointed at the address `writan serve` printed gets its `tools/list` and `tools/call` answered by `remote_peer`. `tests/stress/ui/remote-files.mjs` covers the page with a fake backend.

## Known gaps

- A computer without the app has no command to stop sharing a folder or forget a computer; that means editing `remote.json`.
- A computer that drops off without closing its connection keeps its bridge until QUIC's idle timeout, about 30 seconds. Calls sent to it in that time fail after the timeout.
- With two apps that both have tabs from one computer, agents there reach only the one whose bridge opened last.
- A save from the computer with the files and one from another computer that land in the same moment can both pass the digest check, as two local apps saving one file can.
- Phones and the web build can't open files on other computers.
