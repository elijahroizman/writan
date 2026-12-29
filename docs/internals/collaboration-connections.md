# Connections for editing together

How a guest finds the person sharing, how both know they've reached each other, and what happens when someone leaves, drops out or crashes. How the copies stay the same is in [editing together](collaboration.md).

```
host's page ── ws://127.0.0.1 ──▶ host's relay ◀── iroh (QUIC, encrypted) ── guest's app or browser
                                      ▲
                        AI agents, through the MCP server and a page
```

The session lives in the host's app. When that goes, sharing is over. The app's relay takes WebSockets from this computer only (`Server::start_app`). Everyone else comes in through `src-tauri/src/collab/p2p.rs`, which asks the host first.

## Over the internet

Sharing puts the host's iroh address, the session and a random key under a six-digit code in Writan's code directory (`worker/writan-join`). The guest looks the code up, dials the address and sends the key and a name. iroh connects directly when it can, and otherwise through n0's public relays, which pass on packets they can't read.

- **A code finds the host, and lets nobody in.** The host is asked about every person and every agent, and can't turn that off, because a code works for as long as the document is shared.
- **The host renews its code every two minutes**, and the directory keeps one for ten. So a code also stops soon after a crash.
- **The key is new with each code.** An invite from an earlier code is refused.
- **The host sends the relay's token only after letting someone in.** Neither an invite nor a lookup's answer has it.
- **Guessing codes is the directory's to limit**, by address. The host limits how many guests can connect and wait at once.

The directory never sees a document, a change or the token. It does know every code and key, and could name another computer. That's what the two words are for.

## On the local network

When the host can't reach n0's relays or the directory, the code is for the local network. A second endpoint then runs without relays, and everything after the lookup is the same.

- **Local codes start with 0 and the directory's never do.** So a guest asks only the right one: an internet code is never broadcast nearby, and a local one never reaches the directory.
- **The lookup** is a UDP broadcast and, at the same time, a request to every address in the guest's /24 networks (`src-tauri/src/collab/codes.rs`). Some networks drop broadcasts, and others are bigger than a /24. It's IPv4 only.
- **Wrong guesses are limited** per address, and for UDP, whose sender can be faked, for everyone together. A guest's search reaches every Writan on the network, so a few misses are normal.
- **Ports:** 47811 (TCP and UDP) for lookups and 47812 (UDP) for the endpoint, or any free port. They're fixed so that a firewall can allow them.
- **macOS asks before an app may reach the local network.** Sharing and joining send an empty mDNS query so that it asks right then. It can't be asked for the answer, so a guest whose connection fails with "no route to host" tries again for a minute (`src/collab/network.ts`).

## Two words

A hacked directory could name another computer, and on a local network anyone who hears the search can answer first. That computer could dial the host as the guest and pass everything on. iroh wouldn't notice, since each side does talk to the endpoint it dialed. So both people see the same two words, and they differ when someone is in between.

The exchange is at the top of `crates/collab-wasm/src/words.rs`, which the app compiles too, so a browser and the app can't disagree. What must stay true:

- **The host commits to its random value before it sees the guest's.** Words made from the ids alone would fall to someone trying keys. This way someone in between matches one time in 65,536, however much computing they have.
- **The host's person is asked before the host's value goes out.** The other way round, an attacker could compare first and hang up unseen.
- **The host is asked about at most 10 people it didn't let in, in 3 minutes** (`MAX_TRIES`). That's longer than a guest's words can stay up, so each press of **Join** gives an attacker at most 10 chances. The price is that someone with the code can keep others out for a few minutes.
- **Nothing retries by itself** after the guest's value is out.
- **It can't be left out.** A guest without a seat stops unless it gets a commitment and then the right value, and a host never asks about one that skipped its part.
- **Nothing the other side writes is shown before the words are compared**, since it could be "your words are lemon tornado". Refusals are only codes, and each side has its own text for them (`refusal`). A guest's name is the exception.
- **A change to the word list or to what's hashed needs a new number in the label** in `ends`. Two versions with one engine can meet, and their words would differ with nobody in between.

It all rests on people comparing. Someone in between can also let the guest into a document of their own. Then the host sees a request whose words nobody can confirm.

[Pairing computers](remote-files.md#adding-a-computer-with-a-code) uses the same words.

## Seats

A guest who is let in gets a seat: 128 random bits of their own, good for as long as the session lasts. It lets them come back without being asked about, and their agents ask to join with it.

- A seat needs no words, because it only ever came over a connection whose words were compared, and it's used with that same endpoint.
- The host keeps only its hash, and never tells the others whose it is. An agent's person is sent as a client id instead.
- A seat outlives a new code.
- **The relay decides on seats, under its one lock, and checks again with each hello.** So someone who was let through just before being removed doesn't get in.

## Removing someone

Removing goes by the seat, since a guest chooses their own name and client id. The guest and their agents are told and disconnected, and their copy stays theirs.

The code changes too, because they know it. **Its key stops working first**, and everyone who asked with it and still waits is turned away, since that can be the same person asking twice. When the directory can't give a new code, the old one stays dead. **New code** alone turns away nobody who already asked.

## When the connection drops

iroh asks the other side for a sign of life every 5 seconds, and both give up after 12 seconds of nothing (`SILENCE`). A guest's copy then dials the same invite with its seat and `resume`, less and less often, up to every 15 seconds.

- Its hello has the same client id, whose old connection the relay closes, and `since`, the last change it has. The relay answers with only what came after.
- **The change that was out goes again first**, unless the answer has it. What was typed meanwhile follows. The relay recognizes a change sent twice by its id. Without that, a new paragraph would appear twice.
- An agent's copy doesn't come back by itself. The agent joins again.
- If the host's app crashed, nothing says so. The guest's copy keeps trying until they close it, because the host's endpoint gets a new identity at each start.

## When sharing stops

The others' last changes are usually still on their way when the host stops, closes the tab, quits or updates. So the host collects them first (`collect` in `src/collab/session.ts`), and the order matters:

1. `closing` tells the others to finish. Each puts what's being typed in the document, sends everything, and answers `settled`.
2. The host waits for them, but not for someone who has gone quiet, and at most 12 seconds.
3. `hold` makes the relay keep the others' later changes to itself. From here on nobody is shown a change as taken that won't be in the file.
4. The document is saved, and `end` goes out. Whoever still has something unsent is told that it didn't arrive.

If the host calls it off, `hold` is lifted and the kept changes count in the order they came. Two things can stop one tab at once, such as quitting while it closes. The hold ends only when both are called off.

## When a guest quits or crashes

Coming back needs the guest's Writan to stay open. If something was unsent, crash recovery keeps their copy, and the next launch opens it as an unsaved document named "… (your copy)". Nothing merges it into the shared one. When they quit, Writan first waits up to 3 seconds for the changes to go.

In a browser nothing is kept. Closing the page with something unsent brings up the browser's own question.

## The session on disk

The host's app also keeps the session in `<app data>/collab/host-<session>/`: the opening bytes, every change, and each save. The format and its reasons are at the top of `src-tauri/src/collab/store.rs`. **Nothing reads it yet.** It's there so that sharing can one day go on after a restart. Until then the next launch deletes what a crash left.

- **Nobody hears of a change before it's on disk**, its sender included (`src-tauri/src/collab/keep.rs`). Presence and welcomes wait behind the changes they rest on. So whatever a copy saw as taken survives a power cut.
- **Sharing never depends on the disk.** When it's full, fails or takes over 2 seconds, or the file reaches 200 MB, everything waiting goes out and sharing goes on without a file.
- **Nothing waits with the relay's lock held**, so one document's disk doesn't hold up another's.
- **A failed sync isn't tried again.** The system may count the lost data as written, and let the next one succeed.
- **Each save is noted before and after** the file is replaced, with the number of the last change in it. A save to another file isn't noted.
- **It holds the document and secrets**, so it's never beside the document, where a synced folder would upload it.

Whoever builds resuming has to know:

- **A saved file can't stand in for the changes.** In a test, a document saved and opened again had the same text every time but the same fingerprints in only 5 of 60 runs. Copies opened from it would reject the others' edits.
- **Raise `VERSION` in `store.rs` with it.** Today's Writan deletes every session of its own version at launch, and leaves a later one's alone. A new kind of record needs a new version too.
- **Once a session can resume, launch may delete its file only when everything in it is in the saved document or in crash recovery.** Until then nothing can use the files, so today's `clear_left` deletes them all.
- **The host's endpoint needs a key that lasts**, or a returning guest has nobody to dial.
- **Syncs haven't been measured on a real Mac's drive.** In a virtual machine, 95 of 100 took under 13 ms.

## Shared with me

Home lists the documents others let this person into (`src-tauri/src/collab/shared.rs`). Opening one dials the host with the seat and `resume`, as a new copy.

- **`shared-with-me.json` lets anyone who copies it open those documents as this person** while they're shared, without the host being asked. It's readable by its owner only, and the page gets the list without the seats.
- A document is known by its host's endpoint and its session together. Otherwise one host could take the place of another's document.
- An entry goes by itself only on `end`, `no-session` or `removed`, after which that sharing can't come back. No answer isn't one of them, since the host may only be offline.
- A list that can't be read is left as it is, because every document in it would need a new code.
- Guests know `paused` already, for hosts that will one day keep a session while the document is closed.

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
- A connection's outgoing queue has no limit. A guest who stops reading grows the host's memory until a write times out after 30 seconds.
- A late joiner's welcome holds every change in one JSON header, which is slow after a long session.
- A guest's copy isn't linked to the host's file. They can only save a copy.

## Tests

- `cargo test --lib -- collab` in `src-tauri` covers the relay, the words, the lookups and the session's file on slow, full and failing disks.
- `src-tauri/relay` is the standalone relay, built from the app's own files without Tauri. With `--p2p` it shares over the internet and lets everyone in.
- `tests/stress/ui/collab-reconnect.mjs`, `collab-stop.mjs`, `collab-remove.mjs`, `collab-guest-quit.mjs` and `shared-with-me.mjs` cover the page.
