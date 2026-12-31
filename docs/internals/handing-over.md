# Handing a shared document over

When the person sharing closes their document, someone else in it has the session until its owner opens it again. This page is about how it goes from one computer to another without anyone losing a change, and how everyone finds it afterwards. What a session is and how people reach it is in [connections](collaboration-connections.md).

- **Closing always hands over,** without a question or a setting. It goes to whoever joined first and has the app. Browsers and agents never have it, since only the app keeps a copy.
- **The owner gets it back by themselves** when they open the document.
- **A stand-in can't let anyone in, remove anyone or end it.**
- When nobody else can have it, it's [paused](collaboration-connections.md#pausing-and-going-on).
- After a crash or a lost connection nobody hands anything over, and the others may [go on without them](going-on.md).

## Turns

A session has a **turn**, a number that starts at 0 with its owner. One computer **holds** a turn, and only that one serves the session (`src-tauri/src/collab/turns.rs`):

1. The holder stops taking changes and **offers** the next turn to one person, with a **lock**: the hash of a random **pass** it keeps to itself.
2. Their Writan writes the session and the offer to disk. It's **ready** now, but serves nobody.
3. The holder writes down that it **passed** the turn. From here on it never serves an earlier one again.
4. Once that's on disk, everyone hears `moved`: the turn, the address, the pass, the [proof](#finding-it-again) and a seat of their own for there.
5. Whoever is ready holds the turn from the moment it sees the pass that fits its lock, with the proof, whoever brings them. It writes that down first.

**So no computer works out from what others do whether it has the session.** An earlier version did, from who came to it, who said they'd been told and what an address answered. For each of these there was an order of events in which two computers had it, or none. Now a computer's own file says it, also after a crash.

## While someone is asked

- **Everyone's changes wait,** the holder's too, since it can be a stand-in who goes on typing. A change that's only on one side would keep everyone who has it from following. The page's own `hold` is a second reason to wait, and each ends by itself.
- An offer is over when they can't have it, their connection goes, they come back on another one, or 8 seconds pass. They hear `void`. If the holder is leaving, the next one is asked. If the owner had asked for it back, it stays, and what waited is taken.
- **Whoever could be asked is reachable before that,** for as long as they're in the session (`listens` in `src-tauri/src/collab/mod.rs`). Getting online took a Mac over four seconds, so it often missed the 8. This isn't undone the moment they leave, since after a lost connection they're soon back.
- **A ready computer forgets an offer only on `void`, a newer offer, or being let into the session anywhere.** Never because time passed or someone can't be reached. An offer that never counted does no harm, because nobody ever says its pass.

## Finding it again

Computers stop at bad moments, and people are away when it moves. Two errands run in the background (`src-tauri/src/collab/errands.rs`), as long as it takes:

- **Whoever passed a turn brings its pass** to the one it's for, until they say they have it. So a holder that stops right after writing it down still delivers it. Quitting waits up to three seconds for that.
- **Whoever has someone else's document tells the owner's Writan,** also with the document closed.

Someone who missed `moved` asks where it was last and at the owner's in turn, and hears `moved` from whoever passed it on. They bring the pass along. A page asks its own Writan first, which may know more.

**The owner believes a holder only with proof.** Anyone who was let in could claim the session. So each computer that passes it on signs where to with the key of its own address, and the owner follows these from the address in its own file ([who believes what](going-on.md#who-believes-what)).

**Whoever brings a pass can't say anything else with it.** Every guest hears it, and one could name another address or leave out the proof. The new holder could then never convince the owner. So it takes its address from its own file, and a pass without the right signatures opens nothing (`Offer::held`).

## Nobody has it open

A stand-in's Writan can hold a session with no page in it: the tab closed just before the pass came, or Writan restarted. When someone comes who could have the session, it goes on for them. Unless this person opens it within 10 seconds, it's then handed on, as when a tab closes (`wake` in `src-tauri/src/collab/server.rs`).

**Writan is reachable from launch for this,** which is the only thing that puts it online unasked: the owner's while someone else has a document of theirs, and a stand-in's while it has one, was offered one, or still has a pass to bring. Other computers on the network can't look anything up there until this person shares a document of their own (`Server::start_here`). On Windows a firewall question would come out of nowhere otherwise.

## Seats and keys

- **The owner's seats never change.** They're what people have in their list, and someone can be away while the session goes to others and back. The owner keeps to its own list, whatever a stand-in says: nobody was let in or removed meanwhile.
- **A stand-in never learns them,** or it could come to the owner as anyone. Everyone gets another seat that's only good there, and the stand-in has the hashes. A computer that gets the session a second time still knows the ones from the first, as someone may have been away since.
- **A place without a seat is no help,** and a page doesn't go there, unless it already has one for whoever would [go on](going-on.md#what-everyone-has-beforehand) from that turn. Only the owner's own computer ever gets to see the seat they gave out.
- **A computer that knows a seat won't do says so** (`no-seat`), also with the document closed. Whoever comes with one from an earlier turn then takes the right one from someone else.
- **The owner's page is the host only once it's connected.** A save of its file just before couldn't be noted in the session, and would look like someone else's change the next time it's opened.
- **Whoever gets a session makes up its keys.** With the host key it would stay the last one's. Whoever comes in with a seat is a guest, whatever they say.
- **Guests don't believe `end`, `removed` or `no-session` from a stand-in.** They ask the owner. A holder that hears from the owner's Writan that there's no such session ends it, and everyone keeps their copy.

## What must always hold

1. One computer at most serves a turn. One that hears of a later turn, with the proof, never serves an earlier one again.
2. A change that someone heard was taken is in the latest turn exactly once, when whoever has it ran and reached the others, or somebody was told that it couldn't be merged.
3. Nobody lets go of a change before it's in the latest turn.
4. Nothing stays held once nobody is asked and the holder isn't closing.
5. When every Writan runs and they reach each other, everyone who has it open ends up in one session: the owner's if they have it open, or else the holder's.

`src-tauri/src/collab/simulation.rs` checks these. It has five computers with the app's own relays, files and errands, one of them a browser, and stops, disconnects and restarts them in random orders. Run more of them with `PROPTEST_CASES=5000`. Orders that chance seldom finds have a test of their own. Its pages are made up, so a change to what `session.ts` does when the session moves belongs there too.

## Limits


- Someone who missed `moved` waits while neither the owner's Writan nor the one that passed it on can be reached.
- On a network without internet, a computer with a new address isn't found.
- A computer whose `endpoint.key` can't be read is never given a session, since nobody would find it after a restart. Its owner then goes on as a guest in their own document.
