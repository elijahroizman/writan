# Files on a server, over SSH

Writan opens the files on a computer you reach with `ssh` as if they were on this one. The app signs in with the system's own `ssh`, puts a small helper in the account's home folder, and talks to it over that connection. Computers without SSH are [paired with a code](remote-files.md) instead, and share the paths, the protocol and `src-tauri/src/remote/client.rs`.

## Rules

- **The server has the only copy.** The app holds a file in memory while its tab is open. It never writes the file, a preview or a thumbnail to this computer. Only unsaved edits are written here, encrypted.
- **SSH means "my account".** `Account` in `src-tauri/server/src/serve.rs` reaches whatever the account that signed in can, and only the helper's `main` makes one. A paired computer gets chosen folders (`src-tauri/src/remote/host.rs`). People a document is shared with never speak this protocol.
- **No secrets.** Passwords and keys belong to `ssh` and its agent. The app passes an answer on and neither stores nor logs it.
- **A file is always either its old version or the whole new one**, and a save sent twice is one save.
- **A file that can't be reached isn't missing.** A tab from a server that's asleep stays. Errors start with `__WRITAN_OFFLINE__`, so the page can tell the two apart.

## The helper

`src-tauri/server` is a static binary for Linux on x86_64 and ARM64, embedded in every platform's app (`scripts/helper.mjs`). It has to stay pure Rust with musl, so that it runs on any distribution and builds without a C compiler. That's why its version history is compressed with deflate and the app's with zstd (`src-tauri/server/src/codec.rs`). It opens no port, installs no service, and ends with the connection or after five minutes without a request.

It lives in `writan-server/` under `$XDG_DATA_HOME` or `~/.local/share`, in a folder named after its own SHA-256. So there's no version to compare: each app installs and starts exactly the helper it carries, and two laptops with different versions each use theirs.

**They share everything else there.** `history/`, `uploads/`, `lock`, and the messages on the sockets in `agents/` have to stay readable by older and newer helpers.

## Starting it

One `ssh` process per server does everything (`src-tauri/src/remote/ssh.rs`).

- **No path, file name or setting ever goes into a command.** The only thing that runs on the server is a constant script with the helpers' digests in it. Paths are JSON in the protocol.
- **The host is an argument after `--`**, and may have only a few characters and no leading `-` (`checked` in `src-tauri/src/remote/servers.rs`). A `ProxyCommand` in someone's settings could otherwise take it for part of a command.
- **The script has no single quotes, backslashes, `!` or line breaks**, because the account's login shell may be fish or csh.
- **It checks the helper's digest every time before running it.** If it's missing or damaged, the app sends it over the same connection, so nobody types a password twice.
- **Everything before a `WRITAN-SERVER` line is skipped**, since a login shell may print a greeting.
- **Nothing of this computer's goes along:** no agent forwarding, no display, no port forwards.
- **Windows' `ssh` older than 9 waits out all of `ConnectTimeout`** before signing in, so there the app keeps the time itself.

`ssh` asks its questions through `SSH_ASKPASS`, which is Writan's own binary passing them to the running app (`src-tauri/src/remote/askpass.rs`). Its token works only until that connection is up or has failed. Reconnecting by itself uses `BatchMode=yes`. A server that needs an answer then waits for the person, because knocking again could lock the account.

Every server is connected when the app starts, and stays so, so that opening something never waits.

## Protocol

Standard input and output carry yamux (`src-tauri/server/src/mux.rs`), with a stream for each request. `src-tauri/server/src/proto.rs` has every message. What matters when changing one:

- **`PROTO` goes up with every new request.** The helper always matches the app, but a paired computer may run an older Writan. The app has to do without the request there (`proto_of` in `client.rs`).
- **`open` goes on from where it stopped** after a drop. A stamp tells whether the file changed, and then it starts over.
- **`save` names the version it expects to replace.** The order of its steps is at the top of `src-tauri/server/src/save.rs`. A file that already has the new bytes counts as saved, which is what makes sending it again safe.
- **A save that expects nothing (Save As over a file) isn't sent again by itself.** Someone else may have saved in between.
- **Replacing after a conflict** names the version there now, and keeps that in version history first, or replaces nothing.
- **`watch` looks at files every 2 seconds** rather than asking the system, because network file systems don't say when another computer saves.

A server's id in paths starts with `s` and comes from the host as typed, so removing and adding a server again finds its recent files.

## Unsaved edits

Crash recovery normally keeps a copy of the file and the edits since. For a server's file that would be a copy of the file. So it keeps only the edits, and the digest of the version they were made on: the editor's own list of edits, or else a delta (`src-tauri/src/remote/delta.rs`). After a crash the app asks the server for that version and puts the edits back on it.

- **The server holds that version**, from when a file is opened and not only from the first edit. That edit may be made with the server away, and the file may change there before it's back. A hold nobody releases lasts 180 days.
- **When no delta can be made, what was stored before stays.** Nothing falls back to storing the whole document.
- **A delta can have a little of the file in it:** up to a block of unchanged text around each edit, and a changed picture whole.
- **Not kept at all:** a picture opened out of a server's document, and a document made from a server's file that has no file yet. All of their content would be the file's. A crash loses those edits.

### Encryption

The webview's database can keep deleted rows in its files for a long time. On Windows, saved edits were still there after several restarts. So edits are encrypted before they're stored, and deleting the key is what makes them unreadable (`src-tauri/src/remote/keys.rs`, `src/lib/serverKeys.ts`). Paths, titles and digests stay readable.

- **A key is on the disk before anything encrypted with it is stored.** If it can't be written, nothing is stored, and the person is told once.
- **When edits are saved or discarded: first the row, then the key, then the hold.** A row that came back after a power cut without its key would look like lost edits.
- **A row gets a new key when it moves to a new version**, since someone who keeps typing never has a moment with nothing unsaved.
- **At launch, keys no row names are deleted**, but only once the rows have been read.
- **After each wait, ask again whether it's still the same round of edits** (`watchLetGo`). The tab can be saved, moved or discarded meanwhile.

Two limits: a deleted key can be recovered with forensic tools, or from a backup that has both the key and the database. And a document that Save As moves from here to a server was stored in the clear before that.

### When a save lands while newer edits exist

The stored edits have to move to the new version. The order that leaves them next to the version they were made on, wherever the app crashes, is at the top of `src/lib/recovery.ts`. `src/lib/serverHolds.ts` keeps a row for each hold from before it's asked for until it's released, so one that failed is done later. Nothing is released before the last run's edits have been read.

If only part of the edits can be put back, the tab isn't autosaved, and what's stored stays until the person saves it themselves.

## Agents on the server

An agent there (Claude Code over SSH, say) works in the documents the app has open from that server. It starts `writan-server/mcp`, a script each helper rewrites when it starts, so the command survives updates. `writan-server mcp` passes calls over a socket to the helper on the app's connection, and that to the page (`src-tauri/server/src/agents.rs`).

- **Only processes of the same account get in.** The folder is 0700, the socket 0600, and both ends check the other's user id.
- **The socket carries tool calls and nothing else.** An agent can't ask the helper for a file.
- **The connection decides which server an agent is on**, whatever its message says. It sees only documents opened from there and those it opened itself.
- **`tools/list` is answered from a file**, so it never waits for a laptop that's asleep.
- **The app that opened its bridge last gets the calls.** Socket names have the computer's name in them, because a home folder can be on several computers.

## Known gaps

- A laptop that goes to sleep keeps its bridge for up to five minutes. Calls sent to it meanwhile fail after two and a half.
- Only Linux on x86_64 and ARM64. Other computers can be paired with a code.
- Access control lists and extended attributes aren't copied to a saved file. The owner, group and mode are, as far as the account may.
- Another program saving in the microseconds between the last look and the rename is overwritten.
- `.tex` files on a server can be edited but not compiled, because TeX reads files on this computer.
- **Ask** can put a question, with the text it's about, in a temporary file here for an agent's command line. It's deleted when the agent is done.

## Tests

- `cargo test -p writan-server` in `src-tauri` runs the helper over a pipe, with an agent beside it.
- `cargo test --lib over_ssh -- --ignored --test-threads=1`, after `npm run helper` and `cargo build`, uses the real `ssh` against a server of its own.
- `tests/stress/ui/servers.mjs` covers the page, and `server-unsaved.mjs` with its two siblings cover unsaved edits, with a crash at each step of a save.
