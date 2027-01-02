# Editing together

Several people, and their AI agents, edit one Word document, presentation or workbook at once. This page is about how their copies stay the same. How they find and reach each other, and what happens when someone leaves, is in [connections](collaboration-connections.md).

Sharing covers `docx`, `pptx` and `xlsx` only (`SHAREABLE` in `src/collab/state.ts`). A document with a password can't be shared, because the session is kept in a file that has none.

## Three parts

- **The relay** (`src-tauri/src/collab/relay.rs`) puts changes in one order and sends each to every copy, its sender included. Of a change it only reads [what it's called](two-histories.md#what-a-change-is-called), so it needs no engine. It has no sockets and no Tauri either.
- **The engine** (`crates/office-engine/src/collab.rs`, and `view/collab.rs` in each of `crates/office-word`, `crates/office-slides` and `crates/office-sheets`) applies the changes. Every copy opens the same bytes, then applies the same changes in the same order. The host's tab reloads those bytes too when sharing starts.
- **The page** (`src/collab/session.ts`) carries changes between the two, and holds everything about joining, leaving and saving.

Nothing compares the copies' documents. If they drift apart, nobody is told, so most rules on this page exist to make that impossible.

## How a change travels

A change is a list of undo steps. Each step has a fingerprint of what it replaced and the new content. A copy applies a step only if that content is still there, so when two people change the same thing, the first in the relay's order counts. The second merges with it or is dropped, by every copy alike.

**One change is out at a time.** A copy sends its next change only when the last one has come back, with that as its `base`. So every change ordered between a change's base and the change itself came from other copies. Moving a step past them in order depends on this. So does sending a change again after a dropped connection: the relay finds the last change of each copy by its id, and answers where it went.

**Waiting changes stay apart until their turn.** Then those that only carry on typing in the same place join the first (`join_waiting`), as long as [their numbers follow each other](two-histories.md#what-a-change-is-called). Joining earlier would make one conflict cost everything typed since. For the same reason a copy that's offline stages each edit as it's made (`collabStage`).

**An arrival goes under what's pending.** The engine takes the pending changes back, applies the arrival, and puts them on again. When one no longer fits, every change made here after it goes as well, since it was made on what's gone and could land on something that only looks the same.

**After a long time offline, arrivals are taken in groups** (`collabReceiveAll`). What's pending goes past each arrival on its own while that's quick, since it merges best. But an hour of typing on both sides took minutes that way, with the window frozen. Then it goes past up to 256 of them at once. Every copy still ends up the same, and what no longer fits is still told, but it can be another change than it would have been.

**What a dropped change added to a layer's tables is still sent**, because later changes may refer to it.

## Rules for a new kind of edit

Any edit that can be made while sharing has to follow these:

- **Decide only from what every copy has:** the document at that point in the order, and the changes the sender hadn't seen. Never the clock, the selection, this copy's pending changes, or measurements.
- **Name new things after the copy that makes them** (`Replica::tag`, or a range of ids picked from it): pictures, slide parts, lists, headers, comments, frames. Two copies would otherwise pick the same name for different things.
- **Look things up by a lasting id**, never by what they say or where they were. Two paragraphs or slides can say the same.
- **Send table entries as content, not as an index.** An Excel cell's style or a rule's `dxfId` gets a different index on each copy, so a new one travels as its format.
- **Say it when a step moves rows or columns** (below).
- **Repeating it must do nothing**, for what goes in a change's `extra`.
- **Send small steps.** A whole sheet or slide as a step collides with everything others do there, and a long sheet is megabytes.

## When two changes meet

Before it's checked, a step moves past the changes its sender hadn't seen, and past the earlier steps of its own change. If its content has changed by then, the layer merges three ways (`crates/office-engine/src/merge.rs`): what both started from, what's there, and what the step makes of it. Two values count as equal only when their origins are too, so a change only in markup the model doesn't read still counts. Word paragraph ids are the exception, since copies can give them at different times.

### Word

- One paragraph changed by two people merges when the changed stretches don't overlap. Two insertions at one place both stay, the relay's first one first.
- **Enter and Backspace merge the same way.** Where a paragraph starts counts as one more letter of the text (`merge::blocks`). What's typed where someone else presses Enter stays in the paragraph it was typed in. What both take out counts once, except a whole paragraph with text: undo has to know whose deletion that was.
- **A step goes past the others' changes one at a time** (`crates/office-word/src/view/gaps.rs`). With only what they came to, a word typed both before and after another can't be told from it, and came out twice.
- **A paragraph's id is never used again while sharing.** Someone may still be typing in one that was made and taken out again, and the merge and undo go by ids.
- A paragraph's own formatting merges as a whole, and styles and list definitions merge setting by setting.
- A style in use, or one another style is based on, is never removed by a change that hadn't seen that use.
- Tracked changes are part of the paragraphs they mark. Accepting or rejecting must replace only the blocks it changes, or two people resolving different ones would collide.

### PowerPoint

- A slide merges by frame id, a table by cell, and text by paragraph. The list of slides merges by part name.
- Which section a slide is in, and adding, moving or deleting a layout or master, are steps of their own, so they never collide with a change to what's on a slide.
- Comments and animations are lists in the slide's markup that merge item by item.
- A new slide size is sent as only that, and every copy resizes the deck it has (`crates/office-slides/src/view/resize.rs`). Sending the resized slides would drop what someone typed meanwhile.

### Excel

- A cell has one value, so two changes to that never merge. A change to only its format merges with one to its value, and what someone types replaces a formula that came with a table's new row or column.
- **A table that grows is never lost,** since what its author typed next would be lost with it. Its change says what it's for (`CStep::Grow`), and every copy makes it anew from what's there (`take_growth`), which can come to nothing.
- **Every step that changes a whole sheet or the workbook has to say which rows and columns it inserted and deleted, in order:** in `shift` when that's all it did, else in `moved`. Nothing is worked out from what the sheet looks like. A step that doesn't say makes the place of everything on that sheet unknown, and others' simultaneous changes there are lost.
- When `shift` is the whole change, only that is sent, and every copy makes it anew (`take_shift`). Deleting rows never takes along something others put there meanwhile. The deletion is dropped instead.
- A formula follows what it refers to. If that's gone, the change that wrote the formula is dropped, so it never turns into `#REF!` without anyone hearing.
- What's about cells but not in them (names, rules, links, comments) follows cut cells in a step of its own, `CStep::Follow`, which can never stop the cells (`crates/office-sheets/src/view/follow.rs`).
- A formula's result isn't part of the fingerprint. Every copy works it out again. Results Writan can't work out stay with this copy's undo history and are never sent.

## Changes that are lost

A dropped change is kept with its steps as they were last applied here, at most 20 of them. The person sees a note with **Put back**, or **Copy text** when its place is gone (`src/collab/LostChanges.tsx`). An agent hears of its own in the answer to the tool that made it. **Put back** makes a new change over what's there now, which goes to everyone and which undo takes back.

It needs the changes since, and a copy keeps the last 512 (`RECENT`). After that, lost cells, notes and moved slides can't be put back.

A deletion can also cost someone a change that came first: merged cells of which a row deletion leaves one cell or none. Whoever merged them is told (`taken_along`).

## Undo while sharing

Undo takes back only this copy's own changes. Each step's inverse is applied where its content is now, and what comes out is a new change that goes to everyone. If someone changed the content since, the inverse merges with it like any two changes at once, and what can't merge stays. The page says so.

- **The history moves with others' changes** (`history_past`). A new kind of step needs a case there, or undo lands in the wrong place.
- **An entry none of which can go back is dropped**, and the same key press goes on to the one before it.
- **Inserted rows or columns** go only while nobody has used them and nothing elsewhere refers to them. Deleted ones come back if only cells, sizes and merged cells have changed since.
- **It still applies after sharing stops**, for changes made before someone else's last one.

### What was done before sharing started

The host's tab opens the session's bytes again, and a document that was saved says the same in other words: bold comes back as `bold` and `boldComplex`, a new slide has a part. The old steps would no longer find what they made. So the page takes the history out of the old engine and gives it to the new one (`historyOut` and `historyIn`), which goes through it from the last change back (`reopened.rs` in each view, and `crates/office-engine/src/reopened.rs`).

- **Each step is changed on both sides:** what it made to how the document now says that, and what it puts back to the same change made to that. The walk then goes on from what it puts back.
- **What someone changed since isn't in the step.** The parts they left alone follow the document, so undoing it still merges with theirs, as above.
- **Saving leaves out what nothing shows**, so undo can need what the file no longer has. Pictures, notes and comments come along. An entry that needs another part is marked `stuck` and passed over, never half done. The steps before it are changed as if what it can't bring back was never there.
- **Nobody gets what was deleted before they joined.** It's held here, and sent with the change that brings it back (`hold`, `hold_note` and `hold_comment`).
- **A mistake here can only make a wrong undo**, never copies that differ: what undo does still goes to everyone as an ordinary change.
- **Each such step is checked before it goes back**, also once sharing is over. Nothing else is then between it and the file (`from_before` in Excel's view, others' changes in the others).
- **Only what a step changed is converted.** Doing so for whole slides made joining six times slower.

A new kind of step needs a case there if it holds anything saving rewrites.

## Undoing an agent's changes

An agent works in a copy of its own, so a person's undo doesn't reach what it did. The person's copy keeps every change since an agent's first, whoever made it, up to 16 MB (`crates/office-engine/src/trail.rs`). Undoing works out the document without the agent's changes and sends the difference as one ordinary change.

People's changes count for more than this undo, whichever the relay puts first:

- Where the two can't be told apart, the person's version stays whole.
- An undo that takes away something a person's unseen change needs is dropped by every copy (`undermines`).
- If the undo came first, a person's change that needs what it took brings that back (`apply_over`).

For this the change is marked with `undo`. It never touches comments. A new session starts from new bytes and forgets the kept changes. Leaving or stopping doesn't.

## Comments

**In Excel and PowerPoint** a comment is an element in the sheet's or slide's markup that no file has there. So it goes past rows, cuts and undo like the rest of that markup, and merges field by field and reply by reply. The parts in the file are written from it on save.

**In Word** it's kept beside the document (`crates/office-word/src/view/comments.rs`) and travels as an `extra` with no steps, so it can never conflict with typing:

- `settled` is worked out only from the relay's ordered changes, so every copy has the same. `now` is that with this copy's pending ones on top.
- A comment whose text goes stays in the list, at the point where the text was. It goes back when the text does, by undo, or by a paste with enough of it that typing one word doesn't count.
- Markers aren't in the open document, because the engine would count each as a character. Saving puts them in and takes them out. Crash recovery's saved copy has them, so an edit to such a paragraph needs a new copy.

**Everywhere,** an answer beats a deletion that hadn't seen it, whichever came first. That's why a deletion in Word names the answers its author had seen.

## What a change carries

Each model node keeps the markup the model doesn't read as its origin ([the office compiler](office-compiler.md)). The model's JSON leaves origins out, so a change has to be serialized inside `encode` in `crates/office-core/src/model/wire.rs`. Without that, the receiver would save the paragraph without its unknown properties. An origin that was in the replaced content is sent as its place there, which works because the receiver has the same content.

A picture's bytes go with the first change that uses it. A change can be at most 64 MB. A bigger one is taken out of the copy that made it, and the person is told (`fitted` in `src/collab/session.ts`), since the relay would end the connection instead of answering.

## Messages

JSON text frames at `/v1/<session>`, and binary envelopes for the opening bytes. The `*In` structs and `Relay::handle` in `relay.rs` list them. What isn't obvious:

- The relay answers a message it doesn't know with `bad-message`, which a copy ignores. So a copy has to know beforehand what it can send: `features` in `welcome` says what a relay does beyond version 1.
- Only the host's page can send `end`, `pause`, `closing`, `hold`, `save` and `remove`.
- Every `op` and `welcome` has `h`, the name of the last change, which a copy [comes back with](collaboration-connections.md#when-the-connection-drops).
- A client id belongs to whoever used it first, by a `clientKey`. The relay keeps that after they leave, so nobody can take over a guest's name on old changes.
- A `join` for someone already here replaces what was known about them. That's how a rename travels.
- Writan 1.1 and earlier send `say` and `listen`. The relay ignores both, and has to go on doing so.

## One engine for everyone

Two engines that differ can end up with different documents, and nobody would know. Writan 1.1 drops an edit that later versions merge, for example. So a guest needs exactly the host's engine.

`scripts/engine-id.mjs` hashes the source of the crates the editors are built from. It's a hash because a number raised by hand would be forgotten. Any change to those crates makes a new id, also one that changes nothing about editing, so two nightlies often can't edit together. The app's version isn't in it, so two versions with one engine can.

The check happens twice:

1. **The guest's page compares the id a code finds before it dials** (`src/collab/version.ts`), so the host isn't asked about someone who can't join. It offers an update, or the host's version in a browser ([one build per version](web.md#one-build-per-version)).
2. **The host refuses any other id** before asking to let someone in (`check` in `src-tauri/src/collab/p2p.rs`), for guests from before the first check.

An id or version in an invite is whatever its maker wrote. Both are checked against a pattern before they go in a message or a link.

## Carets

A copy sends its caret when it moves, and again right behind each change, so that it moves with the text. While a change waits to go, the caret waits too: the others' documents don't have that text yet. The receiving engine places it in its own document and hides one that isn't there yet. The relay hands out colors, from a list that has to be the same in `relay.rs` and `src/collab/state.ts`.

## Known gaps

- A comment can move to the same word typed right before its own. A step says what a paragraph was and became, not where the typing was. Every copy still agrees.
- Two copies' id ranges match about once in 30,000 pairs. New shapes, lists or headers made at the same moment can then be taken for one another.
- A change with several Word steps can end up a little off near someone's split or join. The fingerprint keeps it off content that differs.
- Backspace into older text goes one change a key, so it's slow on a slow connection. Joined, those would collide with more of what others do.
- Changes after a lost one are dropped, not moved past it. Moving them would keep more typing, but could misplace it.
- Word draws others' carets in the body only, and PowerPoint only on the slide shown.
- Agents have no tool for comments in Word. In Excel and PowerPoint they do.
- The relay keeps every change since the opening bytes, and a late joiner applies them all. Replacing them with fresh bytes isn't safe: [a saved file gives other fingerprints](collaboration-connections.md#the-session-on-disk).

## Tests

- Each layer's `view/collab.rs` runs copies and a relay in memory. The `random_…` tests there look for copies that differ, and `ROUNDS` sets how many rounds they go through. Run them with more rounds after changing a merge.
- `npm run test:browser -- --sharing`, after `cargo build -p collab-relay` in `src-tauri`, runs the browser tests CI runs. `tests/stress/ui/collab-conflicts.mjs` holds changes back so that two people change one thing at once.
- CI's performance comparison has one page and no relay. After a change to the relay, run `tests/stress/perf/collab-latency.mjs` by hand. It says how at the top.
