# Connections for editing together

How a guest finds the person sharing, how both know they've reached each other, and what happens when someone leaves, drops out, quits or crashes. How the copies stay the same is in [editing together](collaboration.md).

```
host's page ── ws://127.0.0.1 ──▶ host's relay ◀── iroh (QUIC, encrypted) ── guest's app or browser
                                      ▲
                        AI agents, through the MCP server and a page
```

The session lives in the host's app. While that's away, sharing is [paused](#pausing-and-going-on). The app's relay takes WebSockets from this computer only (`Server::start_app`). Everyone else comes in through `src-tauri/src/collab/p2p.rs`, which asks the host first.

## Over the internet

Sharing puts the host's iroh address, the session and a random key under a six-digit code in Writan's code directory (`worker/writan-join`). The guest looks the code up, dials the address and sends the key and a name. iroh connects directly when it can, and otherwise through n0's public relays, which pass on packets they can't read.

- **A code finds the host, and lets nobody in.** The host is asked about every person and every agent, and can't turn that off, because a code works for as long as the document is shared.
- **The host renews its code every two minutes**, and the directory keeps one for ten. So a code also stops soon after a crash.
- **The key is new with each code.** An invite from an earlier code is refused.
- **A session gets a new code each time it goes on.** The old one's entry was deleted, or ran out.
- **The host sends the relay's token only after letting someone in.** Neither an invite nor a lookup's answer has it.
- **Guessing codes is the directory's to limit**, by address. The host limits how many guests can connect and wait at once.

**The directory is trusted to name the right computer.** It never sees a document, a change or the token, but it knows every code and key. A hacked one could name another computer, which could dial the host as the guest and pass everything on. iroh wouldn't notice, since each side does talk to the endpoint it dialed. On a local network, whoever answers a lookup first could do the same. Writan 1.2 had both people compare two words against this. That's gone, because it was a step in every join that people had to do right for it to count. [Pairing computers](remote-files.md#two-words) still has it.

**Nothing a host writes is shown to someone who isn't in yet,** since it could say anything. Refusals are only codes, and the guest has its own text for them (`crates/collab-wasm/src/refusals.rs`). The host does see a guest's name.

## On the local network

When the host can't reach n0's relays or the directory, the code is for the local network. A second endpoint then runs without relays, and everything after the lookup is the same.

- **Local codes start with 0 and the directory's never do.** So a guest asks only the right one: an internet code is never broadcast nearby, and a local one never reaches the directory.
- **The lookup** is a UDP broadcast and, at the same time, a request to every address in the guest's /24 networks (`src-tauri/src/collab/codes.rs`). Some networks drop broadcasts, and others are bigger than a /24. It's IPv4 only.
- **Wrong guesses are limited** per address, and for UDP, whose sender can be faked, for everyone together. A guest's search reaches every Writan on the network, so a few misses are normal.
- **Ports:** 47811 (TCP and UDP) for lookups and 47812 (UDP) for the endpoint, or any free port. They're fixed so that a firewall can allow them.
- **macOS asks before an app may reach the local network.** Sharing and joining send an empty mDNS query so that it asks right then. It can't be asked for the answer, so a guest whose connection fails with "no route to host" tries again for a minute (`src/collab/network.ts`).

## Seats

A guest who is let in gets a seat: 128 random bits of their own, good for as long as the session lasts, pauses included. It lets them come back without being asked about, and their agents ask to join with it.

- It's only used with the endpoint it came from, which iroh checks.
- The host keeps only its hash, and never tells the others whose it is. An agent's person is sent as a client id instead.
- A seat outlives a new code.
- **The relay decides on seats, under its one lock, and checks again with each hello.** So someone who was let through just before being removed doesn't get in.

## Removing someone

Removing goes by the seat, since a guest chooses their own name and client id. The guest and their agents are told and disconnected, and their copy stays theirs.

The code changes too, because they know it. **Its key stops working first**, and everyone who asked with it and still waits is turned away, since that can be the same person asking twice. When the directory can't give a new code, the old one stays dead. **New code** alone turns away nobody who already asked.

## When the connection drops

iroh asks the other side for a sign of life every 5 seconds, and both give up after 12 seconds of nothing (`SILENCE`). A guest's copy then dials the same invite with its seat and `resume`, less and less often: up to every 15 seconds, and after ten minutes up to every minute, since the host may be away until tomorrow.

- Its hello has the same client id, whose old connection the relay closes, and `since` and `h`, the number and the name of the last change it has. The relay answers with only what came after.
- **The change that was out goes again first**, unless the answer has it. What was typed meanwhile follows. The relay recognizes a change sent twice by its id. Without that, a new paragraph would appear twice.
- An agent's copy doesn't come back by itself. The agent joins again.

**Every change has a name:** a hash of everything up to it (`History` in `src-tauri/src/collab/store.rs`). A number alone can't tell two histories apart. When the host doesn't have the change a copy names, as when an old backup of the host's files was put back, the relay refuses it with `resync-required`. The two can't go on together, so that copy stays as a document of the guest's own, and the host's opens beside it.

## Pausing and going on

When the host closes the tab, quits or crashes, the session is paused. Only **Stop sharing** ends it. The Share panel says so, since closing the tab used to end it.

**Pausing** has the same first steps as [stopping](#when-sharing-stops). Then `paused` goes out instead of `end`, and the session's file stays. The relay pauses as well when the host's page is gone without a word. Two kinds of session end instead: one only this computer's agents were in, and one [without a file](#the-session-on-disk), which couldn't go on.

**Going on** happens when the document is opened again, before anyone can type in it (`ensureTabLoaded` in `src/state/workspace.ts`, `goOn` in `src/collab/session.ts`):

1. The file's hash tells whether it's as Writan saved it.
2. The relay takes the document and every change from the session's file, with who was let in or removed.
3. The host's tab joins like a newcomer: it opens the first bytes and applies every change. The file on disk is only ever output.
4. The session gets a new code. Guests who were let in don't wait for it.

What must stay true:

- **The host is a new copy each time,** with a new client id. Its engine numbers changes from 1 again, and the relay would take those for old ones sent twice.
- **This computer's endpoints keep their keys** (`identity` in `p2p.rs`), or guests would have nobody to dial. There's one for the internet and one for the network, and a session goes on in each way it ever had a code for.
- **Nobody hears `no-session` about a session that still has a folder.** That answer takes the document off the guest's list for good. The answer is `paused`, also for a session that can't be read.
- **An update to Writan doesn't start another history.** The host and guests with the new engine all apply every change with it. Guests with the old one can't come back until they have it too. In the app their copy waits for that, and a browser's page is told to ask for a new link.
- **Nothing goes online by itself at launch.** So guests can't reach a host whose Writan runs without the document open, unless something else is shared.

### Handing over

When the host closes the document with people in it, one of them has the session until the owner is back. The relay that has it decides all of it, under its one lock (`src-tauri/src/collab/handover.rs`):

1. After [collecting](#when-sharing-stops), the page sends `hand-over` instead of `pause`. The relay asks whoever joined first with `stand-in`. Browsers and agents are never asked, since only the app keeps a copy.
2. That app opens the session from its own copy, if that has the last change, and answers `standing-in` with its address, or `cannot`. Then the next one is asked, and when nobody is left the session pauses.
3. The session's file notes where it went. Once that's on disk, everyone hears `moved` and dials there. Their engines go on as after a dropped connection, so undo stays.
4. The owner's app finds the note when the file is opened, follows the session there like a guest, and asks for it with `hand-over`. The owner always goes first.

What must stay true:

- **Never two sessions.** Whoever handed one over can't resume it (`Server::resume` refuses). The new one only counts from its last record (`Note::Given`), so after a crash it's all there or not at all.
- **Nothing changes while someone is asked.** The relay holds back everyone's changes, the host's too: a stand-in goes on typing while the owner takes it back. A change that's only on one side would keep everyone who has it from following. If the owner can't have it after all, the stand-in goes on with what was held.
- **Whoever gets a session makes up its keys.** With the host key it would stay theirs. And whoever came in with a seat is a guest, whatever they say.
- **The owner's app takes nobody in before it's certain.** It opens the session before the stand-in has let go, and a guest's old seat is good there. So guests say whether they were told to come (`told`), or only tried. Until someone was, or the owner's own page hears it, it still counts as elsewhere.
- **A stand-in never learns anyone's seat.** With it they could come to the owner as that person. Everyone gets another one that's only good there, and the stand-in has the hashes.
- **The owner's seats never change.** They're what people have in their list, and someone can be away while the session goes to others and back. So the owner's app keeps to its own list when it gets the session back, whatever the stand-in says: nobody was let in or removed meanwhile.
- **Only the owner can end it.** Guests don't believe `end` or `removed` from a stand-in. `no-session` from a stand-in means that they don't have it any more, not that it's over: guests go on asking the owner, and the owner's app takes it back from its own file.
- **A guest looks in two places,** first where the session was last and then at the owner's. Whoever handed it on answers `moved` for as long as they're there.

Going to someone else takes about four seconds over the internet, most of it their endpoint finding its relay. When Writan quits, its window goes first and that happens out of sight (`leave` in `src/App.tsx`). Opening Writan again in that time starts it over.

### What the file can be by then

| The file | What happens |
| --- | --- |
| Is what the last noted save wrote | It goes on. Later changes are unsaved. |
| Is what a save was about to write | It goes on. Writan stopped before it could note the save, and does now. |
| Is what that save was to replace | It goes on. The save never happened. |
| Is what it was when sharing started | It goes on, unsaved if there were unsaved edits then. |
| Is anything else | It opens as it is, not shared, with an offer to open the shared version in its own tab. |
| Is one of the first four, and someone else has the session | It opens as it was kept here, and follows the session there. |
| Is gone | Writan says so at the next launch, once, with the same offer. |
| Never was | Writan offers it at every launch until it's opened or deleted. There's no other way to it. |

A changed file is never merged or replaced. A Save As moves the session to the new file, which the note of that save names.

### How long it's kept

At launch, `Paused::check` deletes a session last used 14 days ago if the document's file has all of it, and otherwise asks. **No launch may delete a session that could have the only copy of someone's changes.** What can always go is a session that ended, never got a file, or only this computer's agents were in.

### With crash recovery

Both keep a shared document's last edits. The session's file has everything the relay took, and crash recovery is a second behind. So crash recovery notes when the session has all of its copy (`RecoveredDoc.session`), and that copy is dropped once the session goes on. A copy that had more opens beside the shared one. What was half typed in a cell is only in crash recovery, and is put back in the shared document.

## When sharing stops

The others' last changes are usually still on their way when the host stops, closes the tab, quits or updates. So the host collects them first (`collect` in `src/collab/session.ts`), and the order matters:

1. `closing` tells the others to finish. Each puts what's being typed in the document, sends everything, and answers `settled`.
2. The host waits for them, but not for someone who has gone quiet, and at most 12 seconds.
3. `hold` makes the relay keep the others' later changes to itself. From here on nobody is shown a change as taken that won't be in the file.
4. The document is saved, and `end` or `paused` goes out. After `end`, whoever still has something unsent is told that it didn't arrive. After `paused` it goes once the host is back.

If the host calls it off, `hold` is lifted and the kept changes count in the order they came. Two things can stop one tab at once, such as quitting while it closes. The hold ends only when both are called off.

## When a guest quits or crashes

The app keeps a guest's copy too, in `<app data>/collab/guests/` (`src-tauri/src/collab/guests.rs`), with a log like [a host's](#the-session-on-disk). So the document opens from [Shared with me](#shared-with-me) while the host is away, and unsent changes go once the host is back, whoever quit or crashed meanwhile.

- **Rust writes what the connection hears** before the page has it, on a thread of its own. Nobody waits for that, since the host has it all.
- **Unsent changes are a file beside the log,** written 0.7 seconds after an edit. They only fit the change they were made on, so the file names it (`Unsent`), and is written once the log has it on disk. They can't be in the log: each change from someone else moves them.
- **A copy that opens applies the log up to that change, then the unsent ones, then the rest,** so they meet the others' changes as they would have in the first run. The change that was out keeps its id, and the relay recognizes it if it had arrived.
- **The log can be ahead of the unsent changes** when Writan crashes: they went out, and came back, since those were last written. Each change says which of its copy's own it is (`own`), so what the log already has isn't made again.
- **The host is dialed only after that.** Its answer can be that this copy is the person's own now, and then crash recovery has to have it before the kept one goes.
- Joining with a new code opens the kept copy as well. Otherwise what's unsent would stay behind.

**When it can't be kept,** as on a full disk, crash recovery has the person's copy. It opens as an unsaved document of their own, "… (your copy)", and nothing merges it. The questions at quitting and closing say which of the two it will be. A copy that's damaged goes, and the person is told if it had something unsent.

At launch `Guests::check` deletes copies last opened 14 days ago, but asks about those with something unsent.

In a browser nothing is kept. Closing the page with something unsent brings up the browser's own question.

## The session on disk

The host's app keeps the session in `<app data>/collab/host-<session>/`: the opening bytes, every change, who was let in and removed, and each save. The format and its reasons are at the top of `src-tauri/src/collab/store.rs`.

- **Nobody hears of a change before it's on disk**, its sender included (`src-tauri/src/collab/keep.rs`). Presence and welcomes wait behind the changes they rest on. So whatever a copy saw as taken survives a power cut.
- **Sharing never depends on the disk.** When it's full, fails or takes over 2 seconds, or the file reaches 200 MB, everything waiting goes out and sharing goes on without a file. The Share panel says that this sharing ends when the document closes.
- **A disk that was only slow gets another file** once it answers, up to five times. A computer can be busy for two seconds just as sharing starts, and that shouldn't end what survives closing the document.
- **Nothing waits with the relay's lock held**, so one document's disk doesn't hold up another's.
- **A failed sync isn't tried again.** The system may count the lost data as written, and let the next one succeed.
- **A saved document can't take the place of the log.** Opened again it has the same content, but often other fingerprints: bold comes back as `bold` and `boldComplex`, say. The others' changes wouldn't fit it.
- **Raise `VERSION` with any change to the records.** An older Writan then leaves the file alone instead of reading half of it.
- **It holds the document and secrets**, so it's never beside the document, where a synced folder would upload it.

## Shared with me

Home lists the documents others let this person into (`src-tauri/src/collab/shared.rs`). Opening one opens [the copy kept here](#when-a-guest-quits-or-crashes), which goes on as the same client. Without one, it dials the host with the seat and `resume`, as a new copy.

- **`shared-with-me.json` lets anyone who copies it open those documents as this person** while they're shared, without the host being asked. It's readable by its owner only, and the page gets the list without the seats.
- A document is known by its host's endpoint and its session together. Otherwise one host could take the place of another's document.
- An entry goes by itself only on `end`, `no-session` or `removed`, after which that sharing can't come back. `paused` and no answer aren't among them.
- A list that can't be read is left as it is, because every document in it would need a new code.

## AI agents

An agent joins through Writan's MCP server and works on a copy of its own, without a tab, that follows the relay like a guest's. The tools run in the page (`src/collab/agents/tools.ts`), because the page has the engine. The server only passes calls on.

In the app the server is a process of its own, `writan mcp` (`src-tauri/src/collab/background.rs`), at `http://127.0.0.1:<port>/mcp`. The port stays the same, so an agent is set up once. It ends with the app unless **Run MCP in the background** is on. The same process serves [files to paired computers](remote-files.md).

**The address holds no secret, so these checks are all that protects it** (`src-tauri/src/collab/mcp.rs`):

- It listens on 127.0.0.1 only. The person's other devices come in through Tailscale Serve, which passes on `/mcp` and nothing else.
- A request with an `Origin` header is refused, and so is one whose `Host` isn't this computer. Otherwise a web page could drive it, also through a name that points at 127.0.0.1.
- A request that Tailscale Funnel passed on from the internet is refused.
- An agent on another device can't have Writan read a file on this one. `X-Forwarded-For` tells them apart.
- The page's bridge and the server's controls need a key.

The standalone relay listens on every interface, so there the address has a token instead. Writan 1.1 and earlier put a token in the app's address too, so any path under `/mcp` has to go on working.

An unshared document gets a session without a code, which only this computer's agents can join, until someone shares it. MCP clients can't be interrupted, so an agent hears who came and went in the answer to its next call.

## Browsers

A browser joins with the code like anyone else, through the guest's half of `p2p.rs` compiled to WebAssembly (`crates/collab-wasm`). It has no UDP, so it always goes through n0's relays, and it can't use a local network's code. See [the web build](web.md).

## Known gaps

- n0 runs the relays, and the directory is on one Cloudflare account. Neither has a replacement if it goes away.
- The host isn't told about a guest who was turned away for another version.
- Whoever copies `endpoint.key` in the host's app data can pose as the host to guests who come back.
- On a network without internet, a guest who comes back has only the host's last address to try.
- A guest who asks whether a paused session is back isn't told if they were removed meanwhile. They hear it once it's back.
- A connection's outgoing queue has no limit. A guest who stops reading grows the host's memory until a write times out after 30 seconds.
- A late joiner's welcome holds every change in one JSON header, which is slow after a long session.
- A guest's copy isn't linked to the host's file. They can only save a copy.

## Tests

- `cargo test --lib -- collab` in `src-tauri` covers the relay, joining, the lookups and the session's file on slow, full and failing disks.
- `src-tauri/relay` is the standalone relay, built from the app's own files without Tauri. With `--p2p` it shares over the internet and lets everyone in.
- `tests/stress/ui/collab-resume.mjs`, `collab-resume-file.mjs` and `collab-resume-copies.mjs` kill the host and start it again. `collab-resume-guest.mjs` and `collab-resume-list.mjs` do that to a guest. The pages in them do what the app's do, with a real relay and real files (`shareAsApp` and `joinAsApp` in `harness.mjs`).
- `tests/stress/ui/collab-reconnect.mjs`, `collab-stop.mjs`, `collab-remove.mjs`, `collab-guest-quit.mjs` and `shared-with-me.mjs` cover the page.
