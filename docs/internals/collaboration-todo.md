# Editing together: limits and what's left

Everything sharing doesn't do yet, in one list: what people notice, the gaps in how copies stay the same, and the work a cloud server would need. How it works is in [editing together](collaboration.md). The short version for users is under **Sharing** in [what it doesn't do yet](../user/limitations.md).

## What people notice

- **Links work on the same network only.** Over the internet a guest needs the code, so a code that has stopped working means asking for a new one. An agent on a guest's computer can join a document from a host on Writan 0.14 only through the network, since that host gives no seat (`inviteOf`). On the network, a guest finds the sharer by its six-digit code, which reaches only computers on the guest's /24 and its broadcast domain (see [on the local network](collaboration.md#on-the-local-network)). Beyond those, a code for the network finds nobody, and the app no longer offers the link to send by hand instead.
- **Relays run by someone else.** When two computers can't connect directly, iroh goes through n0's free public relays, which can't read what they pass on but aren't Writan's. The code directory runs on one Cloudflare account's workers.dev address.
- **The sharer has to stay.** The session lives in the sharer's app. Closing the tab, stopping sharing, quitting or reloading ends it for everyone. The others are told, and their tabs close unless they keep an unsaved copy.
- **Firewalls and macOS's local network permission.** On the network, guests look codes up on TCP and UDP port 47811 (the relay's, or any free TCP port) and dial UDP port 47812 (or any free port). macOS and Windows ask the first time, and a firewall that says no stops guests from joining. macOS 15 and later also ask whether an app may reach the local network. Sharing and joining start with an empty mDNS query (`collab_local_network`), because that's something macOS checks and a connection to the router isn't, so the question comes right then. macOS can't be asked for the answer, so a guest whose connection fails with "no route to host" is shown what to do and tries again every second for a minute (`src/collab/network.ts`). Tried on macOS 27.3: the query brought up the question, and until it was answered connections to other machines failed in 2 ms with error 65.
- **The two words are only as good as the person comparing them.** Nothing makes the host compare before clicking **Let in**, and the guest's go away once they're in ([two words](collaboration.md#two-words)). Writan 1.1 and earlier shared on the network over plain `ws://` and can't join or be joined by this.
- **The host isn't told about a guest with another version.** The guest is, and what to do ([one engine for everyone](collaboration.md#one-engine-for-everyone)). The host sees nothing.
- **Coming back needs the host's Writan to have stayed open.** A guest's copy that loses the connection keeps trying, and goes on where it was once the host answers ([when the connection drops](collaboration.md#when-the-connection-drops)). If the host quit or crashed, the session is gone and nothing says so: the guest's copy keeps trying until they close it. A guest's agents don't come back by themselves; they join again.
- **Cursors only where they're cheap to place.** Word draws others' carets in the body only, not in headers, footers or notes. PowerPoint draws them on the slide shown, and only marks the others' slides in the list. A caret is placed from what the sender last said, so for a moment after someone else's change above it, it can sit a line off until the sender's next presence arrives.
- **Word comments don't travel.** Comments are kept by the page (`src/editors/docx/commentXml.ts`), outside the engine's undo steps. Ones added, answered or resolved while sharing stay on the copy they were made on. The host's file only gets the host's.
- **Conflicts that can't merge lose the second change.** Two changes to the same words in a paragraph, the same shape, or the same cell at the same moment can't both count. The second is undone on the copy that made it, and that copy shows a note with **Put back** ([merging](collaboration.md#when-two-changes-meet)). Anything that copy did after it, before hearing back, goes too, and shows as lost with it.
- **Deleting on a slow connection goes a key at a time.** What's typed while a change is on its way goes together, but Backspace into text that was there before is one change a key, each waiting for the last to come back. Joined, they'd collide with more of what others do, and lose more.
- **Putting back a paragraph needs its Word id.** A lost paragraph edit whose paragraph someone joined to another, or split, can only have its text copied. Putting back a change to sheets, names or charts in Excel isn't offered.
- **A waiting change to the list of slides after this copy's own slide edit** is lost, not merged, when someone else's change to the slides arrives first: its base can't be rebuilt from a slide edit that merged on the way. It shows as lost and can be put back.
- **Putting back needs recent history.** A copy keeps the last 512 changes; once the changes since a lost one are past that, **Put back** isn't offered for cells, slides moved since, or notes.
- **Two shapes added at the same moment can be one.** While shared, each copy gives new shapes ids from its own range. Two copies' ranges match about once in 32,000 pairs, and then identical new shapes merge into one, and different ones are given new ids.
- **Guests' copies are unsaved documents.** A guest can save their copy with Save As, but it isn't linked to the host's file.

## Gaps in keeping copies the same

These need two people to do the same rare thing within the time a change takes to reach the relay and back (milliseconds on a LAN, more through a server). The copies still agree with each other except where noted.

- **New Word lists at the same moment** can get the same numbering id on different copies. The copies then disagree about which list it is. A fix sends a list's definition with an identity of its own and maps it to a local id.
- **New headers or footers at the same moment** can get the same story index. Same fix: name the story by section and slot, not by index.
- **A change of several Word splices** moves each one past others' changes on its own, not past its own earlier splices too. Its intent can be off near structural edits; the fingerprint check stops it landing on content that differs.
- **Changes past a lost one are dropped, not rebased.** The reviewer suggested moving queued edits past the lost change instead. Dropping is simpler and can't misplace text; rebasing would keep more of what people typed.

## The relay and the connection

- **Compaction.** The relay keeps every change since the opening bytes, and a late joiner applies them all. Replacing them with fresh bytes needs every copy's document to equal what it reads back from those bytes, which hasn't been checked.
- **Message size.** The relay takes frames up to 64 MiB. A bigger change (a huge picture, a whole deck changed at once) is taken out of the copy that made it, and the person is told (`fitted` in `session.ts`).
- **Slow peers.** Each connection's outgoing queue has no limit, so a guest that stops reading grows the host's memory until a write times out (30 s).
- **Big welcomes.** In the desktop app, a late joiner's welcome is a JSON header that holds the change log, sent through a `tauri::ipc::Channel`. The opening bytes are base64 text in that header, unless the copy asks for `binary`. Then they follow the header as raw bytes. A long change log, or a copy without `binary`, still means a large JSON header.
- **Finding addresses.** A guest on the network dials the address the lookup's answer came from, over IPv4 only.
- **`wss://`** is compiled in (native TLS) but untested, since nothing serves it yet.

## Sharing that survives sleep, restarts and offline edits

The host writes the file while it shares ([the session on disk](collaboration.md#the-session-on-disk)). The rest isn't built yet, and this is the design to build from. The host still orders the edits and writes the document.

### What was measured

- **A saved file can't replace the log.** After 25 random edits to a Word document, saving and opening it again gave the same text in 60 of 60 runs, but the same fingerprints in 5 of 60 (bold comes back as `bold` and `boldComplex`, say). Copies opened from the saved file would reject the others' edits. So the log is kept whole while a session lasts.
- **The log is small.** A change in a 480-character paragraph is about 820 bytes. 5,000 of them are 4 MB and apply in 0.3 s.
- **Syncing is quick until the disk is busy.** Appending 2 KB with `fdatasync` on an NVMe disk took 1.2 ms (median) and 5.6 ms (95th percentile). While something else was writing it took up to 574 ms. macOS hasn't been measured.
- **A change sent twice can apply twice.** Typing doesn't, because its fingerprint no longer matches. A new paragraph does.

### What the host keeps

In `<app data>/collab/host-<session>/` (folder 0700, files 0600), never beside the document, where a synced folder would upload the secrets:

- `log`: the session, append-only.
- `lock`: an exclusive OS lock held while this app runs the session.
- `../lock`: held while a session's folder is made, opened, moved or deleted.
- `../endpoint.key`: the app's iroh secret key, made at the first share. The endpoint has a new identity at each start today, so a returning guest would have nobody to dial.

`log` is records of `[length: u32 BE][crc32 of the length and payload: u32 BE][payload]`. The payload is JSON, or for the first record a binary envelope (`encode_binary_envelope` in `relay.rs`) around the opening bytes:

```jsonc
{"r":"head","v":1,"role":"host","session":"…","epoch":"<16 hex>","seq":0,"engine":"…","version":"…",
 "kind":"docx","name":"…","path":"…","sha":"<the file on disk>","token":"…","hostKey":"…",
 "client":"…","clientKey":"…"}                                      // a guest's has "invite" and "seat", not path, sha, hostKey
{"r":"op","h":"<16 hex>","seq":41,"client":"…","id":"…:7","base":40,"steps":{…}}
{"r":"guest","seat":"<sha256 of the seat>","name":"…"}              // let in; later with "removed":true
{"r":"claim","client":"…","key":"<sha256 of clientKey>","seat":"<sha256>"}
{"r":"code","code":"…","secret":"…","url":"…"}                      // secret and url null on a network
{"r":"save","seq":41,"sha":"<the new file>","old":"<what it replaces>"}
{"r":"saved","seq":41,"sha":"<the new file>"}
{"r":"local","data":{"comments":[…],"deleted":[…]}}                 // the host's page only; the last counts
{"r":"end"}
```

- `h` is the first 16 hex digits of SHA-256 over the last `h` (for the first change, `epoch`) and the entry without `r` and `h`. The relay adds it to each `op` it sends, and guests repeat the last one they saw. It tells apart two histories with the same number.
- `sha` is left out when the opening bytes had anything the file didn't, as when agents join a document with unsaved edits. Whoever resumes the session has to tell that from a file that was changed.
- `epoch` is new whenever a session starts again from other opening bytes.
- A reader stops at the first record it can't read, so another kind of record needs another `v`. An older Writan then leaves the file alone.
- **A change is written and synced before anyone is sent it**, its sender included, so what any copy counts as accepted survives a power cut. One writer per session takes what's queued, syncs once, then lets those frames go, with presence in the same queue. Every record but `local` is waited for. A write or sync that fails is final: it isn't tried again, since the system may take the lost data as written. The file is closed, opened again, and what's missing after its last change is added.
- It's deleted when sharing stops, after `end` is written. Closing the tab, quitting or crashing pauses the session. Opening the document again resumes it, and the title bar says it's shared. One paused for 14 days is deleted at launch if everything in it was saved. Otherwise Writan asks, and it does for one it can't read.

### What a guest keeps

In `<app data>/collab/guest-<session>/`, or IndexedDB in a browser. `log` is the same format with the invite and the guest's own seat, so the document opens while the host is away. `pending.json` is replaced whole (temporary file, then rename), once the changes it builds on are synced in `log`, at most every 250 ms and always before a change is sent:

```jsonc
{"v":1,"epoch":"…","seq":40,"h":"…","count":7,
 "out":{"id":"…:7","base":38,"steps":{…}},   // sent and not heard back, or null
 "wait":[{…}]}                               // each on top of the one before
```

It's deleted when the session ends or the guest leaves with nothing pending. Otherwise it's kept until they save a copy or discard it. After 30 days Writan asks, and never deletes unsent changes by itself.

`pending.json` doesn't say yet which waiting changes undo an agent's edits, or only bring back what such an undo took (`undoes` and `back` in the engine's `Pending`). They have to come back as what they were, so it needs both before anything writes it.

### Coming back

A returning guest dials the endpoint's id with its seat and `resume`. Its hello adds `epoch`, `since` and `h`.

- When they match, the relay sends the changes after `since`. The guest applies them, sends `out` again, then `wait` one at a time.
- When they don't, the welcome has `"reset": true`, the opening bytes and every change. The guest opens that in the same tab, and what it hadn't sent shows as lost changes, with **Put back** where the paragraph can still be found and **Copy text** elsewhere. This replaces `resync-required`.
- After the guest's own restart, the page applies its `log` up to `seq`, then a new engine call (`collabResume`) puts `out` and `wait` back.

**Nothing applies twice.** An id is `client:count`, and `count` only goes up. The relay keeps each client's highest `count`, rebuilt from the log. It answers a change at or below it with the entry it already has. If the log holds a higher `count` of the guest's than `pending.json` knows of, what waits there may be in the document already, so it's shown as lost and not sent.

### When the host starts again

The document is the opening bytes and the whole log. The file on disk is only output. To save: wait for the host's own changes to come back, write `save`, write the file as today, write `saved`. At launch, with the file's hash as D:

| What's found | What it means |
|---|---|
| The last record is cut short or fails its checksum | Nobody was sent it. Cut it off; its sender sends it again. |
| D is the last `saved` | Unsaved if changes came after. |
| D is `old` in a `save` with no `saved` | The save never happened. The same. |
| D is `sha` in a `save` with no `saved` | It did. Write `saved`. |
| None of these, or no file | It was changed outside Writan. |

A file changed outside is never merged. Before guests can come back, the host picks **Keep the shared version** (the next save replaces the file, and version history keeps the other) or **Use the file on disk** (sharing ends).

If Writan was updated in between, the log's engine isn't this one. The host applies it here, starts a new `epoch` from the result, and guests come back through `reset`.

### What guests see

| The host | Guest's tab |
|---|---|
| Drops for a moment | Reconnecting. Editing goes on. |
| Sleeps, or has no network (nothing for 30 s) | "Sam's computer is offline or asleep. Keep editing. 3 changes will go when it's back." |
| Quits, or closes the document's tab (`{"t":"pause"}`) | "Sam closed the document. Keep editing; your changes will go when Sam opens it again." |
| Stops sharing | Today's bar, and how many changes didn't arrive. |
| Removed the guest (`removed`) | "Sam removed you from this document. This copy is yours now." |

### When things go wrong

- **Disk full:** sharing goes on in memory, as today, and the host is told it won't survive quitting. Writan tries again every 30 s. Quitting then ends the session.
- **A bad record in the log:** cut there. Guests who had more come back through `reset`. A bad `head` can't be resumed: the document opens from disk, and the folder is kept as `host-<session>.<number>.bad`. After 14 days Writan asks before deleting it, since it may hold the only copy of some changes.
- **Two hosts with one session:** on one computer, `lock` stops the second. On two (app data copied), `epoch` and `h` keep the histories apart.
- **A guest removed while offline:** the log says so, and `resume` always checks it.
- **A log over 200 MB:** no more is kept, with the same message as a full disk.

### In what order

1. The session file on its own, with tests that cut it at every byte (`store.rs`). Done.
2. Write it while sharing (`keep.rs`). Done. In a macOS virtual machine a sync took 5 to 8 ms (median) and 9 to 13 ms (95th percentile). It still has to be measured on a real Mac's drive: past 50 ms at the 95th percentile, use plain `fsync` there. It has the changes and saves so far. `guest`, `claim`, `code` and `local` come with what reads them. A disk that failed isn't tried again, and the file goes.
3. `epoch`, `h` and `reset`.
4. Resume on the host. Raise `VERSION` in `store.rs` with it: a Writan from before deletes every session of its own version at launch, and leaves a later one's alone. From then on no launch deletes a log with edits that aren't known to be in the document or in crash recovery, whose last second can be missing (`DELAY` in `src/lib/recovery.ts`). Save As while sharing gives the document another file, which the session has to name; until then such saves aren't noted. Check first that a restarted host can be dialed by its endpoint's id alone. Fix the two gaps where copies with one engine can disagree (new lists, new headers) before this, since longer sessions give them more time to happen.
5. The guest's file.
6. Removing a guest.

## Shared with me, and inviting by name

Not built yet. This is the design to build from. Once two people have compared [the two words](collaboration.md#two-words), Writan can remember that they know each other. Then a guest comes back to a document from a list, without a code, and the host invites someone again by clicking their name. No accounts, and no server of ours.

### Two keys

| Key | What it's for | Who learns its id | When it's on the network |
|---|---|---|---|
| `endpoint.key` ([above](#what-the-host-keeps)) | the documents this app shares | every guest, and the code directory | while something is shared or paused, with Writan open |
| `people.key` | who this person is, for invitations | only people they remember | while invitations are on, with Writan open |

They're separate because an iroh id is also a way to look someone up (below). Everyone who ever typed a code, and the directory, knows the first one. The second goes only to people this person chose to keep. Both are files in `<app data>/collab/` with mode 0600, as `remote.json` is today.

### What each side stores

`people.json` (0600), on both sides:

```jsonc
{"v":1,"on":true,"name":"Sam","people":[{"id":"<their people id>","name":"Lee","met":1766300000,"last":1766400000,
                  "blocked":false}]}
```

`shared-with-me.json` (0600), on the guest's:

```jsonc
{"v":1,"documents":[{"host":"<the host's endpoint id>","relay":"https://…","session":"…","seat":"…",
                     "title":"Budget","kind":"xlsx","person":"<their people id, if known>","name":"Sam",
                     "opened":1766400000}]}
```

The host stores nothing new for the list. The seat's hash is in the session's `log` already, and gains the guest's people id, so removing a person finds all their seats. The document's text isn't in the list. It's in the guest's own `log`, if [that](#what-a-guest-keeps) is built.

**Getting into each other's `people.json`.** Once a guest is let in, each app with invitations on sends the other `{ people, name, sig }` over that same connection, on a stream of its own. So it can also happen later, when someone answers the question below while they're still connected. `sig` is `people.key`'s signature over a label, which side is sending, both endpoint ids and the session, so nobody can pass off a third person's id, or the other's own, as theirs. A person is kept only when both sides have sent theirs, since an invitation needs both. People are remembered automatically this way, and **Remove** in Settings takes them out.

The host keeps the name it let in. The guest keeps the name that came with the id. A later change of name shows as "Lee (now Leah)" until it's accepted, so nobody can quietly become someone else.

### Coming back to a document

The guest's app dials the host's endpoint id with the seat and `resume`, as a dropped guest does today. iroh finds the address: the host's app publishes its id and relay with n0's address lookup every five minutes (`presets::N0` already does this), and the saved `relay` is tried at the same time. This works: a host that closed and started again with the same key was reached by its id alone in 1.4 s, on one computer through n0's lookup. Dialing one that's closed takes 30 s to fail, so Writan gives up after 10. On a network without internet, the last address is tried, then the code. iroh checks the id, so there are no words to compare again.

| The host | The guest sees |
|---|---|
| Shares it, with Writan open | The document opens. |
| Can't be reached | "Sam's computer is offline, or Writan is closed there." with **Try again**, and the guest's own copy, once guests keep one |
| Has Writan open, but not this document (`paused`) | "Sam doesn't have this document open right now." The entry stays. |
| Stopped sharing (`no-session`) | "Sam stopped sharing this." with **Remove from list** |
| Removed the guest (`removed`) | "Sam removed you from this document." with **Remove from list** |

Closing a shared document's tab pauses sharing. Only **Stop sharing** ends it. Opening the document again resumes it, and the title bar says so.

Writan checks only when someone opens an entry. The list doesn't show who's online, because finding out means dialing every host each time Home opens.

### Inviting by name

1. The host clicks a name in the Share panel. Their app makes a ticket: a seat for that person, not used yet, that ends after 10 minutes or with the session.
2. It dials that person's people id from its own, and sends `{ invite: { host, relay, session, seat, title, kind, engine, version } }`. iroh proves both ids, so nothing needs a signature or two words.
3. The other app looks the caller's id up in `people.json`. If it isn't there, or is blocked, it closes the connection without reading anything.
4. It answers `{ asked: true }` and shows **Sam invites you to "Budget"** in the corner, with **Open** and **Not now**. The host sees "Asked Lee".
5. **Open** dials the host with the ticket, which becomes Lee's seat. The host isn't asked again, since they did the inviting. A ticket works only from the people id it was made for, which signs the join as above. When it's used, the host's app checks again that the ticket wasn't cancelled, and that Lee is still in `people.json` and not blocked. All of that happens under the same lock that removing takes, so there's no moment between the check and the seat.

The version check comes first, as for a code. One invitation per person can wait at a time, and it goes away after 10 minutes or when sharing stops. If the other app can't be reached within 15 seconds, the host sees "Lee isn't in Writan right now. Send them the code instead." with the code beside it. Nothing is kept to be delivered later: nobody would be holding it.

**Removing and blocking.**

- *The host removes someone from a document:* three things end at once. Their seat stops working, also while they're away. An invitation to it they haven't opened is cancelled. Their open connections close, their agents' too, and they're told `removed`. They need a new invitation or code.
- *Either one removes a person:* the entry goes from `people.json`, and all of the above happens in every document this person shares, paused ones too. Their own invitations waiting here go away, and new ones are refused.
- *Blocking* does all of that and keeps the id, so letting them in with a code later doesn't add them back. It can't stop someone who makes a new identity: a code and **Let in** treat them as a stranger.
- *Turning invitations off* closes the endpoint. Nobody can invite this person, and the list and seats still work.

Someone removed is told so in the documents they're in, and when they next try one from their list. Blocking looks the same there. Nothing tells them their invitations are refused: their app shows "isn't in Writan right now" whether the call was refused or never answered. A removed person still knows the id, so they can still see when this person is online. **New identity** in Settings makes a new `people.key`, and everyone has to meet again with a code.

### What listening costs, and what it shows

An invitation can only reach an app that's connected, so with invitations on, Writan keeps an endpoint open the whole time it's open.

- **This computer:** an idle iroh 1.7 endpoint took 18 MB more memory, 0.05 s of processor time in 100 s, and 8 KB over its relay connection in those 100 s, which would be about 2.5 MB in an 8-hour day. That's one run on a Linux desktop, and it leaves out UDP. What it does to a laptop's battery wasn't measured.
- **n0's relay** sees this computer's IP address, the people id, and when Writan is open. When someone invites, it sees both ids and the time. It can't read the invitation.
- **n0's address lookup is public.** Anyone who has the id can see whether Writan is open, give or take a few minutes, and roughly where, from the nearest relay. It doesn't list IP addresses. Only people in `people.json` get the id.
- **People you've met** can tell the same.
- Today a copy of Writan that shares nothing and joins nothing has no such connection.

**Off until the person allows it, and asked once.** The first time someone is let in or lets someone in, a note asks: "Invite each other by name next time? This is for everyone you share with from now on, not only Sam. They can see when Writan is open." with **Allow** and **No thanks**. Allowing it covers everyone let in later, without asking again, so the question says so. **Settings › Sharing** changes it later. Shared with me needs no listening, so it's always there. The endpoint runs in the app only, never in the background MCP server, so closing Writan ends it.

### If a record is stolen or copied

| Someone copies | They can | It ends when |
|---|---|---|
| `shared-with-me.json` | open those documents as this person, while they're shared, without the host being asked. The host sees the name join. | the host removes that person, or stops sharing |
| `people.json` | see who this person shares with, and when they're online. They can't invite or be invited. | **New identity** on those people's side |
| `people.key` | be this person: invite their people to any document, and get invitations meant for them | **New identity**, and their people removing the old one |
| `endpoint.key` | pose as the host to returning guests, and get their seats and unsent changes | a new key: every guest needs a code again |
| the whole folder | all of this | all of the above |

Anyone who can read these files can already read the documents and the crash-recovery copies next to them. So they're kept as `remote.json` is, not in the system's keychain, which would ask for permission on some systems and is missing on others. A backup restored to a second computer gives two computers one identity. n0's relay then sends an invitation to whichever connected last.

### In what order

Each is a small PR that leaves main working.

| | PR | Needs sessions that survive restarts? |
|---|---|---|
| 1 | Remove a person from a document (`removed`): their seat, their open connections and their agents', with seats kept as hashes | No |
| 2 | `people.key` and `people.json`, exchanged after **Let in** when invitations are on. Nothing turns them on yet, so nothing shows. | No |
| 3 | The invitations endpoint, its setting, the note that asks, and the list in Settings that removes and blocks | No |
| 4 | Click a name in the Share panel to invite; the note with **Open** and **Not now**; cancelling a ticket, and checking it again when it's used | No |
| 5 | Shared with me on Home, for as long as the host's app runs | No: guests in the app reconnect already |
| 6 | Shared with me across restarts: `endpoint.key`, `paused`, dialing by id | Yes, steps 2 to 5 [above](#in-what-order) |
| 7 | Opening the guest's own copy from the list while the host is away | Yes, step 6 |

Browser guests get neither at first. A browser can keep a seat in IndexedDB, but not an endpoint that stays open to be invited, and the link already brings them back.

## For a cloud server

The relay core (`src-tauri/src/collab/relay.rs`) runs as it is; `Policy::Open` already lets the first hello with a snapshot create a session. A server would add:

- accounts and per-person invites in place of the shared token, and `wss://`;
- storage for the snapshot and changes, so a session outlives the person who started it, and a way to say whose copy is the file;
- compaction (above);
- moving the relay core into its own crate, out of `src-tauri`.

## Tests and tooling

- The Excel layer has no randomized convergence test like Word's and PowerPoint's `random_edits_on_slow_connections_converge`.
- The last two review fixes (dropping changes made after a lost one, and still sending what a dropped change added to the layer's tables) have tests but no second review.
