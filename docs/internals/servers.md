# Files on a server, over SSH

Writan opens the files on a computer you reach with `ssh` as if they were on this one. Nothing is set up on the server: the app signs in with the system's own `ssh`, puts a small helper in the account's home folder, and talks to it over that connection. [Files on other computers](remote-files.md) is the older way in, a code, for computers without SSH.

## Rules

- **The server has the only copy.** The app holds a file in memory while its tab is open. It never writes the file, a preview or a thumbnail of it to this computer. Only unsaved edits are written here, encrypted, and their key is deleted once the server has them.
- **SSH means "my account".** `serve::Account` reaches whatever the account that signed in can, and only the helper's `main` makes one. A paired computer gets `Folders` (`remote/host.rs`), the folders someone chose. A person a document is shared with never speaks this protocol; that's `collab/`.
- **No secrets.** Passwords and keys belong to `ssh` and its agent. The app passes an answer to `ssh`'s question on, and neither stores nor logs it.
- **At every moment a file is either its old version or the whole new one**, and a save sent twice is one save.

## Pieces

| Where (`remote/` is in `src-tauri/src`) | What |
| --- | --- |
| `src-tauri/server` (`writan_server`) | What the app and the helper share: files, version history, the protocol, saving, answering requests |
| `src-tauri/server/src/main.rs` (`writan-server`) | The helper |
| `src-tauri/server/src/agents.rs` | Agents on the server: the helper's MCP server, and the bridge to the app |
| `src-tauri/server/src/mcp.rs` | What Writan says over MCP, there and on this computer (`collab/mcp.rs`) |
| `scripts/helper.mjs`, `src-tauri/build.rs` | Builds the helper and puts it inside the app |
| `remote/ssh.rs` | Runs `ssh`, installs and starts the helper |
| `remote/askpass.rs` | Shows `ssh`'s questions in the app |
| `remote/servers.rs` | The servers someone added (`servers.json`), and the hosts in `~/.ssh/config` |
| `remote/client.rs` | Requests, over SSH or iroh, and each connection's state |
| `remote/delta.rs`, `src/lib/recovery.ts`, `src/lib/serverEdits.ts`, `src/lib/recoveryQuit.ts` | Unsaved edits |
| `remote/keys.rs`, `src/lib/serverKeys.ts` | The keys they're encrypted with |

## The helper

A static binary for Linux on x86_64 and ARM64, about 1.4 MB, built once per release and embedded in every platform's app. It's linked with musl and is pure Rust, so it runs on any distribution and needs no C compiler to build. It opens no port, installs no service, reads no settings, and ends with the connection, or after five minutes without a request.

There's no version to compare. The app installs the helper it carries at `~/.local/share/writan-server/bin/<the binary's SHA-256>/writan-server` (or under `$XDG_DATA_HOME`), so an updated app finds its own missing and installs it, and two laptops with different versions each use theirs. What different versions do share is the folder's data, so `history/`, `uploads/` and `lock` have to stay readable by older helpers, and so do the messages on the sockets in `agents/`.

`writan-server/` holds:

- `bin/<sha256>/writan-server`
- `history/`: versions, in the app's own format (`history.rs`) but compressed with deflate, and `history/holds/`
- `uploads/<sha256>-<size>`: saves still arriving, thrown away after a week
- `lock`: held for each save and each change to history, since each connection has a helper of its own
- `mcp`: the command for agents
- `agents/`: a socket for each app that lets agents in, and `tools.json`, the tools the last one listed

## Starting it

One `ssh` process per server, used for everything:

```
ssh -T -a -x -o ClearAllForwardings=yes -o RemoteCommand=none -o PermitLocalCommand=no
    -o ServerAliveInterval=5 -o ServerAliveCountMax=3 -o ConnectTimeout=15 -- <host> <script>
```

- **The host** is an argument after `--`, never part of a shell command. It may have only letters, digits and `._%+@:[]-`, and may not start with `-` (`servers::checked`).
- **`ConnectTimeout`** is 0, none, for the `ssh` older than 9 that Windows 10 and the first Windows 11 came with. Those wait out all of it before they sign in, 15 seconds each time. `connect` keeps the time instead: a minute, unless `ssh` has asked something by then (`waits_out_timeout`).
- **The script** is a constant with only the helper's digest in it (64 hex characters). The account's login shell runs it as `sh -c '…'`, so that it works from fish and csh too it has no single quotes, backslashes, `!` or line breaks. **No path or file name ever goes into a command.** Those are JSON in the protocol.
- `XDG_DATA_HOME` counts there too. The script checks the installed helper's digest with `sha256sum`, `shasum` or `openssl` **every time before it runs it**. If it isn't right it prints `WRITAN-SERVER need <uname -s> <uname -m>`. The app answers on standard input with a line holding the packed size and then the gzipped helper. The script unpacks that to a temporary file, checks the digest, renames it into place and runs it. So installing needs no second connection, and no second password.
- The helper prints `WRITAN-SERVER ready`. The app skips everything before a `WRITAN-SERVER` line, since a login shell may print a greeting, but keeps the last lines to show if it never comes.
- `ssh`'s standard error is kept (the last 4 KB) and is what the person sees when it fails, with **Retry**.

`ssh` asks its questions (a password, a passphrase, a code, whether to trust a new host) through `SSH_ASKPASS`, with `SSH_ASKPASS_REQUIRE=force`. That's Writan's own binary, which passes the question to the running app over a loopback socket, with a token from its environment that works only until that connection is up or has failed, and prints the answer. Reconnecting by itself runs with `BatchMode=yes`, so nobody gets a password prompt out of nowhere: a server that needs one waits for **Retry**.

## Protocol

After `ready`, standard input and output carry [yamux](https://github.com/hashicorp/yamux/blob/master/spec.md) (`mux.rs`). Each request gets a stream, as over iroh. A frame is a 4-byte big-endian length and that many bytes. A request and its answer are a JSON frame each (`proto.rs` has every one), and a file's bytes are frames of up to 256 KB ended by an empty one.

- **`open`** answers the size and a stamp, sends the bytes, and ends with the whole file's digest and whether it changed meanwhile. After a dropped connection the app asks again from the byte it got to, with the stamp. A file that changed starts over. Requests for a file already on its way share it.
- **`save`** carries the new bytes' digest and the digest the file had when it was opened. Up to 1 MB goes along with the request. A bigger one is staged on the server and goes on from where it stopped. `save.rs` lists the steps. A file that already has the new digest counts as saved, which is what makes sending it again safe. A save with no expected digest (Save As over another file) isn't sent again by itself, since someone else may have saved in between.
- **`conflict`** is the answer when the file isn't what the app last saw, with its digest now. Replacing sends that digest as the expected one, with `keepCurrent`, so what's replaced is in the history first, or nothing is.
- **`hold`** keeps the version unsaved edits were made on, and **`base`** reads it back. `open` and `save` hold too, before they answer, so the version someone starts to edit is there however soon the connection drops. Each holds it under a name of its own, which the page's `hold` then replaces, so a tab that closes can't let go of what the next one has just opened.
- **`watch`** stays open and gives each named file's digest, first as it is now, which catches what changed while nobody was connected, and then each time it's saved, replaced or deleted. The page names the files its tabs have. A tab with no unsaved edits loads the new version, and one with some hears of it before its next save does.
- **`bridge`** stays open and carries agents' calls ([below](#agents-on-the-server)).
- **`ping`** goes every minute.

- **`documents`** answers the documents under a folder, nearest first, with when each changed. It stops after 3 seconds. Since `PROTO` 4, as is `hidden` in `list`.
- **`sameFile`** says whether two paths there lead to one file (a link, a hard link, another way of writing the name), for Save a copy of a signed PDF. Since `PROTO` 3.

`PROTO` in `Hello` matters only for paired computers, which may run an older Writan. Without it, the app uses `read` and `write`, before 4 it uses `walk` for `documents`, and before 3 it doesn't ask `sameFile` (Save a copy then compares contents, as before).

## Paths

`remote:<id>:<path there>`, as for paired computers. A server's id is `s` and the first nine hex characters of the SHA-256 of the host as typed, so removing a server and adding it again finds its recent files.

## In the page

What only servers need is loaded once someone has one, adds one, or has a file from one open (`state/servers.ts`), so it costs nobody else anything at startup: `components/Servers.tsx`, `lib/servers.ts`, `state/serverTabs.ts`, and crash recovery's part in `lib/serverEdits.ts` and `lib/serverHolds.ts`.

## Connection state

`client.rs` keeps one state per server and tells the page on each change:

```ts
type ServerState = { id: string; state: 'connecting' | 'online' | 'offline' | 'signIn'; error?: string }
```

Every server is connected when the app starts, with `BatchMode=yes`, and stays so while the app runs, so that opening something from it never waits. That's one `ssh` and one helper for each, and a `ping` a minute.

`offline` means it tries again after 1, 2, 5, 10 and then every 30 seconds while something from that server is open or unsaved, and at once when the window is focused or the network returns. `signIn` waits for the person. Going `online` runs waiting autosaves at once.

A read error says the server can't be reached. It never says the file is missing: a tab from a server that's asleep stays.

## What the page calls

`remote_documents({ root, extensions, limit })` finds the documents under a folder for Open from another computer, on a server and on a paired computer (`documents_sync` in `files.rs` says what it leaves out and why). `OpenFrom.tsx` shows them.

Servers are in the same list as paired computers, so `remote_status` gives each machine as `{ id, name, kind: 'ssh' | 'paired' }`, and `remote_folders`, `remote_forget`, `read_file`, `write_file`, `list_dir`, `walk_dir` and the `history_*` commands take a server's paths too. Besides those:

| Command | |
| --- | --- |
| `server_hosts()` | The hosts named in `~/.ssh/config`, without patterns |
| `server_add({ host })` | Signs in, installs the helper, and remembers the server once that worked. Returns its machine |
| `server_retry({ id })` | Connects now, and lets `ssh` ask |
| `server_answer({ question, answer })` | Answers one of `ssh`'s questions. `null` cancels |
| `remote_events({ events })` | A channel with the events below |
| `remote_wake()` | The app started, or the window or the network came back: check each connection, and connect every server that has none |
| `remote_watch({ paths })` | The files to hear changes of, replacing the last list |
| `unsaved_hold({ path, sha256 })`, `unsaved_release({ path, sha256 })` | Hold the version edits are made on, and let it go |
| `unsaved_base({ path, sha256 })` | That version's bytes, or an error starting `__WRITAN_GONE__` |
| `unsaved_diff` (raw body, `x-path` and `x-sha256` headers) | The document in the body as a delta on that version |
| `unsaved_apply` (raw body, the same headers) | The document again, from a delta in the body |
| `unsaved_forget({ path })` | The tab closed: free what `unsaved_diff` kept in memory |
| `unsaved_key_new()` | Makes a key and writes it to the disk. Returns its id (32 characters) and then its 32 bytes |
| `unsaved_key({ id })`, `unsaved_key_delete({ id })` | A key's bytes, or an error when it's gone. Deletes it |
| `unsaved_keys_keep({ ids })` | At launch: deletes every key but these |

```ts
type RemoteEvent =
  | { type: 'state'; id: string; state: 'connecting' | 'online' | 'offline' | 'signIn'; error?: string }
  | { type: 'question'; question: string; host: string; text: string; kind: 'secret' | 'yesNo' | 'notice' }
  | { type: 'questionGone'; question: string }
  | { type: 'progress'; path: string; done: number; total: number }
  | { type: 'changed'; path: string; sha256: string | null }
```

A command that fails because the server can't be reached rejects with `__WRITAN_OFFLINE__` and then what `ssh` said, so the page can tell that from a file that isn't there. `path_info` rejects like that too, for a server, instead of answering that nothing exists.

`write_file` with `x-keep-current` replaces the file with what's there now kept in history first. A conflict rejects with `__WRITAN_CONFLICT__` and, for a server, the digest of the file now (`__WRITAN_CONFLICT__:<sha256>`).

## Unsaved edits

Crash recovery (`src/lib/recovery.ts`) normally keeps a copy of the file as a base and the edits since. For a file on a server the base would be a copy of the file, so it keeps only:

- the path, and the digest of the version the edits were made on, which the server `hold`s for this computer from when the file is opened until its tab closes and nothing is unsaved
- the editor's own list of edits, for Word, Excel, PowerPoint and PDF
- otherwise a delta (`delta.rs`): which stretches of the base to copy, and the new bytes between them. For an Office file it's made over the unpacked parts, since a small edit changes a whole compressed part.

The app needs the base only to make a delta. It keeps hashes of the base's blocks in memory for that, not the base, made on another thread when the file is read and after each save. A file's table takes at most about 1 MB and all of them together 24 MB, and they're freed when the file's last tab closes. A file over 64 MB is hashed only when a delta needs it. Without hashes, the app gets the base from the server again. If it can't, no delta is made, what was stored before stays, and it tries again later. Nothing falls back to storing the whole document.

**What a delta can have of the file.** An unmatched stretch includes up to one block of unchanged text at each end: 16 bytes for up to 512 KB of text, and more for bigger files. An editor that writes a part differently than the program that made the file (its attributes in another order, a CSV's quotes) adds the stretches that differ. A picture or another compressed part that changed is in it whole. A delta has a checksum, and the digest of the document it has to make, so a damaged one is an error.

**Encrypted, and the key thrown away.** The webview's database can keep a deleted row in its files for a long time: on Windows, saved edits were still there after several restarts. So the delta and each entry of the op-log are encrypted (AES-256-GCM, a random nonce each) before they're handed to the database, and it's deleting the key that makes them unreadable. The path, the title and the digests stay readable. Each key is a file of its own in `unsaved-keys/` in the app's data folder, readable by its owner only, and holds nothing but 32 random bytes. The row names its key. It gets a new one when it moves to a new version of the file, since someone who keeps typing never has a moment with nothing unsaved.

- A key is on the disk before anything encrypted with it is stored. When it can't be written, nothing is stored, and the person is told once that the edits can't be kept. That can come up while they type, so a key answers it only once they've stopped (`unasked` in `src/lib/dialogs.ts`).
- When the edits are saved or discarded, the row is deleted first, on the disk itself, then the key, then the hold is released. A row that came back after a power cut without its key would look like lost edits.
- At launch, keys no row names are deleted, but only once the rows have been read.
- A key that's missing or damaged shows like a version the server no longer has: the tab says that the edits couldn't be put back, and they stay until the person discards them.
- A write waits its turn, and the tab can be saved, moved or discarded meanwhile. So right before anything is stored it's asked again whether it's still the same round of edits (`watchLetGo`), and for a file from here, whether it still is one (`mustBeHere`).
- When the op-log can't be read at launch, the rows that need it stay as they are and aren't opened, also for files from here. The person is told, and the next launch tries again.
- When only part of the op-log can be put back, an entry a newer Writan wrote say, the person is told. The tab isn't autosaved and its log and key stay until they've looked and saved it themselves (`replay.ts`), also for files from here. What they type until then isn't kept.
- A key that can't be deleted is tried again with the next one, and at the next launch, also when no server is left by then.
- Nothing decrypts a row to store it again: `adopt` moves it to its new tab's id as it is.

Two limits. A deleted key file can be recovered with forensic tools, or from a backup that has both the key and the database. And a document from this computer that Save As moves to a server was stored in the clear before that, as any file here is.

**When a save lands while newer edits exist**, the stored edits have to move to the new version. The order, which leaves edits next to the version they were made on wherever the app crashes, is at the top of `recovery.ts`. `serverHolds.ts` keeps a row for each hold, from before it's asked for until it's released, so one that couldn't be placed or released is once the server is back. Nothing is released before the last run's edits have been read.

After a crash the app asks the server for the base by its digest, puts the edits back on it and opens the tab unsaved. A save then compares against that base, so a file that changed meanwhile is a conflict like any other. That includes the app's own save, if the app crashed right after it landed. Meanwhile the tab is `waiting` (`WaitingTab.tsx`). If the server can't be reached it says so, and opens by itself when the server is back (`state/serverTabs.ts`). If the server no longer has the version, the person chooses to keep the edits, which offers them again at the next launch, or to discard them. Either way the file opens as it is now. Edits that are back are saved by autosave without anyone typing, also in a tab nobody has looked at. Stored edits are deleted when a save is confirmed or the person discards them, and then their key, and then the hold is released. A hold nobody releases lasts 180 days.

Restored tabs from a server never hold up the launch, and stay when it can't be reached.

Closing a tab with edits a server that can't be reached doesn't have asks: wait for the server, save a copy somewhere else, or discard. Quitting with some says that they're kept on this computer. When the server can be reached, both ask what they ask for any unsaved file.

**Not kept at all**, so a crash loses their edits: a picture opened out of a server's document, and a document made from a server's file that has no file yet (converted, or opened to compare). All of their content would be the file's.

## Agents on the server

An agent on the server (Claude Code or Codex over SSH, say) works in the documents the app has open from there. It starts `~/.local/share/writan-server/mcp`, a script that runs `writan-server mcp <that folder>`, which speaks MCP on standard input and output. Each `serve` rewrites the script in one step when it starts, so the command stays the same after an update, and with two versions of the app connected the one that started last wins. The folder is an argument because agents start their MCP servers without most of the environment.

- **The bridge** is the same as for [paired computers](remote-files.md#agents-on-the-computer-with-the-files). The app sends `bridge` to a server once the page has a tab from it (`remote_bridge_machines`), and again after each reconnect. The page gets each call with the id of the server whose connection it came on, whatever the message says, and the agent sees only the documents opened from there and those it opened itself.
- **The socket** `agents/<host>-<pid>-<n>.sock` exists while a bridge is open, so the newest one belongs to the app whose bridge opened last, and calls go there. `<host>` is from the computer's name: a home folder can be on several computers, and a socket from another one looks like one whose helper was killed. Those are removed when the next bridge opens.
- **`mcp` and `serve`** talk in frames: `{ id, session, client, params }` for a call, and `{ id, result }` or `{ id, error }` back. The session's name is made by `mcp`, so an agent keeps its place in its documents when the app reconnects. When the agent ends, `serve` tells the page.
- **The tools** are asked for as each bridge opens and kept in `agents/tools.json`. `tools/list` always answers from there, so it never waits for a laptop that's asleep. `mcp` tells the agent when the file changes.
- **Without a bridge** a call answers that Writan has no file from this server open. Calls on a bridge that closes fail at once.
- **Who gets in**: only processes of the same account. The folder is 0700 and the socket 0600, and both ends check the other's user id. The socket carries tool calls and nothing else, so an agent can't ask the helper for a file with it. A file the agent has the page open or save goes through the app's connection, as the account that agent runs as.

## Not done

- A laptop that goes to sleep with a file open keeps its bridge until its helper has heard nothing for five minutes, or the server's `sshd` notices. Calls sent to it meanwhile fail after two and a half minutes.
- An agent that ends while no app is connected stays listed in the document until its tab closes.
- Servers other than Linux on x86_64 and ARM64. Those can be paired with a code.
- Access control lists and extended attributes aren't copied to the new file. The owner, group and mode are, as far as the account may.
- Two programs saving within the same instant: the helper looks at the file again right before the rename, which leaves a gap of microseconds.
- A server's files can't be searched by their content, as local ones can't.
- **LaTeX.** TeX runs on this computer and reads files, so a `.tex` file on a server isn't compiled (`PluginEditor.tsx`). Its source can be edited.
- A question to an agent (**Ask**) can go to its command line in a temporary file, deleted when the agent is done. It has the text the question is about.

## Testing

`cargo test -p writan-server` runs the helper over a pipe, and an agent's `writan-server mcp` next to it. `cargo test --lib over_ssh -- --ignored --test-threads=1`, after `npm run helper` and `cargo build`, runs the real `ssh` against an `sshd` of the test's own with a temporary home folder: it pulls the plug during a save, damages the helper, answers a host key and a passphrase question, and passes an agent's call to the page. `tests/stress/ui/servers.mjs` covers the page. `tests/stress/ui/server-unsaved.mjs`, `server-unsaved-races.mjs` and `server-unsaved-kinds.mjs` cover unsaved edits: what's stored on this computer, crashes at each step of a save, a server that's away or no longer has the version, closing and quitting.
