# Editing together

Several people can edit one Word document, presentation or workbook at the same time. One person shares it. The others join with the six-digit code they get, from anywhere. This page is about how that works. What it looks like to use is in [features](../user/features.md#sharing).

```
 host's app                                         guest's app
 ┌─────────────────────────────┐                    ┌──────────────────────┐
 │ editor ─ engine (wasm)      │                    │ editor ─ engine      │
 │   │ collab/session.ts       │                    │   │ session.ts       │
 │   │ transport.ts            │                    │   │ transport.ts     │
 │ src-tauri/src/collab        │                    │ src-tauri collab     │
 │   client ── ws://127.0.0.1 ─┼─┐                  │   p2p.rs client      │
 │   server: relay             │◀┘                  │                      │
 │     ▲ p2p.rs (iroh QUIC) ◀──┼──── encrypted ─────┼───┘                  │
 └─────────────────────────────┘                    └──────────────────────┘
```

## Three parts

**The relay** (`src-tauri/src/collab/relay.rs`) puts changes in order. It gives each change the next sequence number and sends it to every copy, the sender included. It keeps the opening bytes and every change since, so someone joining late gets the bytes and then the changes. It never reads a change, so it doesn't need the engine.

**The engine** (`crates/office-engine/src/collab.rs`) keeps the copies the same. Every copy opens the same bytes (the host's tab reloads them too when sharing starts) and applies the changes in the relay's order. A change is a list of the layer's undo steps. Each step goes with a fingerprint of what it replaced and the new content: a range of paragraphs in Word, a slide or its notes in PowerPoint, cells or a sheet in Excel. A copy applies a step only if what's there now has the fingerprint. Two people who change the same paragraph, slide or cell at the same moment both send a step that replaced the old content. The relay orders them and the first applies. The second is merged with it where it can be (below), and otherwise every copy drops it, since every copy has the same document when the second's turn comes.

A change made here shows at once and stays pending until the relay sends it back. Each copy has one change out with the relay at a time. What it does meanwhile waits, and is written for sending only when the last change comes back, with that as its base. So every change the relay ordered between a change's base and the change itself came from other copies, one after another. When a change's turn comes, those waiting right behind it that carry on typing in the same place join it (`join_waiting`), so on a slow connection typing arrives as what was typed in each round trip, not one key per round trip. They join only then: while they wait, someone else's change costs only the keys it collides with. And only what keeps the joined change where the first was can join (`merge::carries_on`), so it collides with nothing the first wouldn't have: more typing in one place, or in a paragraph just split off, but not typing somewhere else in the paragraph or deleting older text. After a long time offline they join a batch at a time (`JOIN_STEPS`, `JOIN_BYTES`), so reconnecting doesn't hold the page up. When any change arrives, the engine takes the pending ones back, applies the arrival, and puts the pending ones on again. One that had stopped fitting and fits again, since what was in its way was undone, counts as an arrival for what was made here meanwhile. A pending change that no longer fits is dropped, and so is every change made here after it, since they were made on what's gone. What a dropped change added to the layer's own tables (below) is still sent. Undo goes through the same check, and [merges](#undo-while-sharing) with what others changed since.

Before checking, a step can move. A Word splice moves past each splice the relay ordered after its base: down by the blocks they added above it, in the same list or a list that holds it. If one of them replaced the same blocks, the splice merges with it or is dropped ([below](#when-two-changes-meet)). A PowerPoint slide step whose slide moved finds it by its fingerprint. Without this, typing on a line while someone presses Enter above it would be dropped.

Tracked changes in Word travel inside the paragraphs they mark: a run's insertion or deletion is part of the model, and a formatting change is in the run's markup, which goes whole when it's new. Accepting or rejecting a change is a splice of only the top-level blocks it changed, so two people resolving changes in different paragraphs at once both keep theirs. Turning tracking on or off goes as the change's extra (`{ "track": true }`), since it's a document setting outside the undo history.

**The page** (`src/collab/session.ts`) connects an editor's engine to a relay. It sends what `collabTake` returns after every change and passes what arrives to `collabReceive`. In the app every connection goes through Rust (`client.rs` to its own relay, `p2p.rs` to another computer's), because the page's content security policy doesn't allow sockets to other machines. The app's relay takes WebSockets from 127.0.0.1 only (`Server::start_app`), so another computer reaches it only through `p2p.rs`. In a browser the page opens the WebSocket itself.

### When two changes meet

When a step's content has changed since its base, the layer looks for what the step replaced among the steps it's being moved past, and merges three ways (`crates/office-engine/src/merge.rs`): what both started from, what's there now, and what the step makes of it. Every copy runs the same merge on the same content, so they still agree. Content counts as unchanged only when its origins are too, so a change kept only in markup the model doesn't read, such as a Word list or a slide paragraph's bullet, merges or loses like any other. Word paragraph ids are left out of that, since each copy may give them at a different time.

- **Word:** a step that replaced one paragraph with one paragraph merges with another copy's change to that paragraph. Each side's change is the stretch between what it left alone at the start and at the end. Changes in different places both count, and two insertions at the same place both go in, the first first. Changes that overlap, or that split or join paragraphs, don't merge. The paragraph's own formatting merges as a whole.
- **PowerPoint:** a slide's frames merge by id, so changes to different shapes both count. A frame changed by both merges only when both changed nothing but its text, without adding or removing paragraphs; then its paragraphs merge as Word's do. The list of slides merges by part name. While shared, a copy names each new slide's part when it adds it, from its client id and a number that only goes up (`new_part_seed`), so every copy knows the slide before it's saved, and no two are given the same name. It gives new frames ids from a range picked by its client id (`new_frame_id`), so two people adding shapes at once don't give them the same id; when they do anyway, the second's frame gets a new one.
- **Excel:** a cell holds one value, so cells don't merge. But rows and columns others inserted or deleted move what a change is about, and the change moves with them. Every step that changes a whole sheet or the workbook says which rows and columns it inserted and deleted, in order: in `shift` when that's all it did, or else in `moved`, such as when it puts deleted rows back or undoes an agent's edits. Nothing is worked out from what the sheet looks like. A step that doesn't say, or says something that can't be, makes everything on that sheet unclear, and others' simultaneous changes there are dropped with the note. A cell's change goes to where the cell is now, and formulas follow what they refer to. When that's gone, the change that wrote the formula is dropped with the note, so it never becomes `#REF!` unseen. So do merged cells, row heights, hidden rows, column widths, rules, filters, charts, names and new sheets (`take_markup`): what a change replaced is found in what others' changes replaced (`was`), and what it makes of that is moved by the code that moves the sheet itself (`moved_sheet`). Merged cells and rules that deleted rows bring back stay beside a merge or width changed before they were there (`with_returned`). Inserting or deleting rows or columns that others changed something around is done anew on the workbook as it is, with all that refers to them (`take_shift`), unless someone put something in a row it deletes or refers to one, or inserted or deleted some of the same. Rows deleted through a filter go the same way: a workbook step whose `moved` is only deletions did nothing else, and they're made anew one after another (`sent_shifts`). Cells someone merged don't stop it: what's left of them stays merged, and when that's one cell or none, whoever merged them gets the note even if the relay put theirs first (`taken_along`). A deletion that waited to be sent says which change it was made after (`made`), so that a merge that came meanwhile counts as unseen too. Deleted rows put back, or inserted ones redone, go first too, with the names, tables and formulas elsewhere that go with them after them. Each of those says how things were without the rows and how they are with them, so the two are moved past others' rows and columns apart (`moves_after`), as the undo history does (`past_entry`). A step that holds the whole sheet for another reason needs a sheet nobody has changed. A table's file part says where the table is, so a filter or sort on it is moved with those rows and columns too (`table_now`). It's dropped with the note when someone else changed the table itself, or the table, its header row or a column it's filtered by is gone. So is undoing the deletion of one of its columns whose filter someone else changed meanwhile, since the table without the column looks the same whichever filter it had (`returns_filtered`). If their filter came before the undo was made, the undo stays.

The page tells the engine which cell someone starts typing in (`typingStarted`), and the engine follows it, and the selection, the same way. `typingMoved` gives the page the cell's new place and the formula typed so far with its references moved. When the cell was deleted, nothing goes in, and a note offers the text to copy.

A change of this copy's that's dropped is kept as lost (`Replica::lost`, at most 20), with its steps as they were last applied here. The page reads them after each change (`collabLost`; a Word change that only took text out says so, and quotes what it took where the deletion left the caret there, noted as it was made (`Cuts`)) and shows a note in the corner (`src/collab/LostChanges.tsx`); an agent's copy hears of its own in the answer to the tool that made it. **Put back** (`collabRestore`) makes a new change of this copy's over what's there now, which goes to the others like any other change and which undo takes back: Word finds the paragraph by its Word id and puts in what this copy had written (as `restore_paragraph` does for version history), PowerPoint merges the lost change over the slide with its side winning every conflict, and Excel puts the cells' values back. A change that's gone where it was, such as a paragraph someone joined to another, can't be put back; for a Word paragraph, or cells that are gone or whose formulas refer to something that is, the text can be copied instead.

### Undo while sharing

A copy's undo history holds its own changes as it made them. `step_back` in each layer's `commands.rs` undoes the last through `collab::replay`: each step's inverse (`Shared::inverse`) is applied where its content is now (`Shared::take_back`), and what comes out is a new change of this copy's, which goes to the others. If the content is just as the step left it, it goes back whole. If not, the inverse merges with it as two changes at once do: what the step made is the base, what's there now is one side, and what was there before is the other.

- **Word** finds the paragraphs by their Word ids, and never by what they say: another paragraph can say the same. Headers, footers and notes work the same as the page's own text: paragraphs there that have no id get one when sharing starts, and a part nobody changes isn't saved again for that. A step whose paragraphs are gone stays. While shared, each copy makes ids of its own, so two people putting the same text in one place get two ids, and Enter in front of a paragraph's text leaves the id with the text. Undoing a split or join needs just the paragraphs it had, with none gone and none put between them, or text could go in twice. A change to tracked changes that leaves the text alone, such as accepting one, only goes back just as it was, since someone else's decision could be in it.
- **PowerPoint** finds a slide by its part, and never by what's on it: a copy can say the same.
- **Excel** undoes the cells of a change that are still as it made them, a cell's content and format each on its own. Inserted rows or columns go only while nobody has done anything to them, down to a style or a row's height, and nothing elsewhere refers to them (`left_behind`: formulas on other sheets, names, tables, charts, rules). Whatever others changed around them is kept. Deleted ones come back if only cells, row heights, column widths and merged cells have changed since (`put_rows_back`), unless something would end up hidden under merged cells or two merges would overlap. With charts, rules or validation on another sheet, the change holds the whole workbook (`CStep::Book`), as a deletion through a filter does. It's made anew for every sheet in the same way (`refit_book`), and what the other sheets say about the rows goes with them. Deleted rows then stay deleted once someone has inserted or deleted rows or columns on any sheet, unless the workbook is just as the deletion left it.

In Excel an entry also keeps the results of formulas Writan can't work out (`CStep::Results`), which are never sent. They stay with the entry when it's undone or redone while sharing, and go back in the cells once it's undone alone.

When others change something, the history's own places move with it (`Shared::history_past`): blocks down past paragraphs added above, cells past rows, columns and sheets.

What someone changed since stays. An entry none of which can go back is dropped from the history, and the same press goes on to the one before it. `undoStays` tells the page, which says so in the corner (`UndoNotes`). Undoing the undo of an agent's changes still needs everything just as it was. All this also holds once sharing stops, for changes made before someone else's last one (`History::is_mixed`).

### Undoing an agent's changes

Undo is each copy's own, and an agent works in a copy of its own, so a person's undo doesn't reach what an agent did. Their copy keeps what's needed instead (`crates/office-engine/src/trail.rs`): every change since an agent's first, whoever made it, as it was applied here. The page names the copies that are agents' (`collabWatch`), and nothing is kept in a document no agent has changed. The oldest go past 16 MB.

`collabUndo` takes back the changes of the copies it's given, from one of the relay's numbers on. Each layer (`view/agents.rs`) works out the document as it would be without them: it takes the kept changes back, then goes through them again, leaving out the agent's and merging everyone else's onto what's there without them. The difference from the document as it is becomes one ordinary change of this copy's, which goes to the others and which undo takes back. When someone changed what the agent wrote and the two can't be told apart, their version stays whole:

- **Word** follows each block. A paragraph merges as two changes at once do. Blocks an agent's change split or joined stay or go together, since text went between them. As a last check, a story is left as it is if undoing would take out a word the agent didn't put there.
- **PowerPoint** merges slides by part, shapes by id, and notes. A slide the agent added stays if someone changed it or wrote notes for it.
- **Excel** tells a cell's content and format apart, and moves addresses and formulas back past rows, columns and sheet names the agent changed. A row or column change says what it was in its step (`Shift`), for this. A sheet where that can't be worked out, such as one where someone filled in rows the agent inserted, stays as it is now, with the sheets whose references moved with it.

`agentEdits.ts` keeps which agents changed each tab's document, and when, so that changes close together, such as the cells one tool call writes, are one edit to undo. An undo of an agent's changes is marked with them, so that undoing it makes them the agent's again. The marked change also says so to the other copies (`undo`), because people's changes made before seeing it count for more, whichever the relay puts first:

- When the undo comes second, and takes away something such a change needs, every copy drops it (`undermines`): a slide someone just wrote notes for, or a sheet a new formula reads. It isn't offered to put back. What was made after it in its own copy goes on without it.
- When the undo comes first, a change that doesn't fit without what it took, or needs it, brings that back on every copy (`apply_over`). A change still waiting to be sent sends what it needs back as changes of its own, ahead of it.

`collabStop` keeps the changes and goes on with those made alone, so all this works after the agent has left. A new session starts from new bytes, and forgets them.

### Comments in Word

A comment is two things: what it says, and the text it's on. While a document isn't shared, the page keeps both (`src/editors/docx/Comments.tsx`), finding the text again after each edit by what it said. Copies that each did that could disagree, so once a document is shared its engine keeps the comments (`crates/office-word/src/view/comments.rs`) and the page shows what it says (`sharedComments.ts`). It stays that way after sharing stops.

**What travels.** Posting, answering, resolving, deleting and bringing back a comment each go as a change's extra, `{ "comment": { "do": "add", … } }`, in a change of their own with no steps. The relay's messages are as they were. A comment isn't in the document's text or its steps, so it can't conflict with typing, and typing can't make it a lost change. Its author and date go with it, and nobody else's copy signs it. Its id names the copy that made it and counts on from that copy's last one, whenever that was, since a comment with an id that's taken would be ignored. A copy starts from the comments in the opening bytes, so the file's own are shared too, by their ids.

**Keeping copies the same.** The engine has two tables. `settled` is what the relay's changes come to: each one moves the comments past its steps (`Shared::follow`) and then does what it says to them. It's worked out from the ordered changes and nothing else, so every copy has the same, someone who joins late or reconnects too. `now`, which is shown, is `settled` with this copy's pending changes on top, worked out again after each arrival.

**Staying on its text.** A comment's place is a start and an end in the document. A splice moves them by comparing the text it took out with the text it put in, across paragraphs, so splitting, joining and editing around or inside the text all keep it. Text typed right against either end isn't in the comment. A change that can be read two ways ("a b " put in before "a c") is read as the one that leaves the comment's words alone. A comment is sent with its paragraph's id and text, and the id of the paragraph after it. A copy whose paragraph changed meanwhile finds the place by comparing the two texts, over every paragraph it was split into since. The table notes which paragraphs a change split off which (the last 512), so a new paragraph that only repeats the words isn't taken for one. Only if it's gone, as when it was joined to another, is the text looked for. When a paragraph's commented words are replaced, the comment is on what replaced them.

When all of its text goes, the comment stays in the list with what it was on struck through, at the point where the text was. It goes back on its text when that comes back: by undo, or by being pasted or moved elsewhere. At the point where it was, other words can come back with it. Elsewhere, only the whole of what was pasted, or eight characters or more, counts, so typing a word somewhere doesn't take a comment.

**Two people at once.**

- **An answer and a delete:** both the comment and the answer stay, whichever the relay puts first. A delete names the answers its author had seen, and does nothing if there's another. An answer to a deleted comment brings it back, since its author can't have seen it go.
- **An answer and a resolve:** both count. The comment is resolved, with the answer in it.
- **Two resolves or reopenings:** the last the relay orders wins.
- **Two edits of what a comment says:** Writan can't edit a comment once it's posted. When it can, an edit should send the whole text, and the last wins.

**Undo** is each copy's own, as for text. It sends the opposite as a new change: undoing a comment deletes it, but only if nobody has answered it, and undoing a delete brings it back. Undoing an agent's changes doesn't touch comments.

**Saving.** The engine puts each comment's markers around its text as it writes, for the comments made while shared and any of the file's whose markers were edited away, and takes them out again (`mark_comments`). They aren't kept in the document because the engine counts each marker as a character. A comment whose text is gone is marked at the point where it was, since Word doesn't show a comment without a marker. The page then writes the parts as it does for a document that isn't shared (`writeComments`): `comments.xml` with everyone's names and dates, and `commentsExtended.xml` for which comment each answers and which are resolved. A comment gets a number for an id only in the file. A run can hold a comment's reference and text too, so only the reference is ever taken out of it (`unmark`). Markers in a text box, a content control or a footnote stay where they are, and an answer's go beside them (`answer`). One of the file's comments with no marker anywhere, because its text went before sharing started, is left alone until someone answers it, and then both are marked at the start of the document.

**Crash recovery** keeps a saved copy and the edits made since. The copy has the markers and the open document doesn't, so an edit to a paragraph that has one wouldn't fit it. Once sharing has stopped, such an edit asks for a new copy instead (`comments_made`), which on a 40-page document with 300 comments took 4 ms. Edits anywhere else are kept as before, and while sharing every copy is a full one anyway.

## What a change carries

Each model node keeps the markup the model doesn't read as its origin (see [the office compiler](office-compiler.md#the-model)). A paragraph without it would save without its unknown properties. The model's JSON leaves origins out, so a change is serialized inside `office_core::model::wire::encode`. That sends an origin that was already in the replaced content by its place there (`{"r": 3}`), and a new one as XML (`{"x": "<w:p…>"}`). The receiver collects the origins of its own replaced content in the same order and uses those, so an untouched paragraph keeps sharing its origin and saves as it was.

Some edits also add to a layer's own tables, outside the undo steps. Each layer sends those along as something to do again, and doing it again where it's been done changes nothing:

- **Word:** a new list's numbering, a built-in style used for the first time, a new header or footer, and [comments](#comments-in-word).
- **PowerPoint:** notes copied with a duplicated slide. New slide parts are named after the copy that made them, so two people adding slides at once don't pick the same name.
- **Excel:** a cell's style travels as its format, not its index in the style sheet, and the receiver finds or adds that format. Two people formatting cells at once would otherwise give different formats the same index.
- **Pictures:** a picture's bytes go with the first change that uses it, under an id that names the copy that added it.

## Messages

JSON text frames over WebSocket, at `/v1/<session>`. Each message's fields, limits and errors are the `*In` and `*Out` structs in `relay.rs`, and `Relay::handle` lists the messages a copy can send. What isn't obvious from them:

- The host's `hello` carries the opening bytes and the host key. The relay's `welcome` gives a newcomer those bytes and every change so far, and names those who left (`gone`), so old changes can be put to names.
- A `join` for someone already here (a `rename`) replaces what was known about them.
- `features` in `welcome` says what a relay does beyond version 1.
- Writan 1.1 and earlier let agents message each other, with `say` and `listen`. The relay ignores both, and a copy ignores a `say` or the `said` in a `welcome` from an older relay.

The relay's link is its address with the token as a query parameter: `ws://192.168.1.20:47811/v1/<session>?token=<token>`. The token is 192 random bits. In a browser, anyone with the link can edit while the host's tab is open, and the standalone relay (`src-tauri/relay`) takes it from anywhere. The app's relay takes it from the app's own pages only. Guests join with a code, which finds a `writan-p2p://` invite that holds no token: the host sends the token once it lets them in. The web build joins with a code too ([the web build](web.md#joining)).

## One engine for everyone

Every copy applies everyone's edits with its own engine, and nothing compares the results. Two engines that differ can end up with different documents, and nobody is told. Writan 1.1 drops an edit that later versions merge, for example. So a guest needs exactly the host's engine.

`scripts/engine-id.mjs` works out the engine's id: a hash of the source of the crates the editors are built from, with their `Cargo.lock`. It's a hash because a number raised by hand would be forgotten. Line endings don't count, so Windows and Linux builds of one commit have the same id, and so do the app and the web build. The app's version isn't in it, so two versions with the same engine can edit together. Any change to those crates makes a new id, even one that changes nothing an edit does. `scripts/engine.mjs` writes it to `engine-id.json` beside the modules it builds, and the page imports it from there, so a changed interface built with the installed app's modules has their id and not its checkout's.

The host puts its id and version in what a code finds: the directory's entry, or the answer on the local network (`Build` in `p2p.rs`). The guest's page compares them before it dials (`src/collab/version.ts`), so the host isn't asked about someone who can't join. An invite with no id is from a version before this. The guest is told which side is older and what to do:

- **Update**, when that can get them the host's version. A copy that follows stable releases isn't offered it for a nightly.
- **Open in browser**, when the host's version has a web build with the host's engine. The page looks for its `engine.json` first ([the web build](web.md#one-build-per-version)), since a copy someone built themselves has a version but no web build of its own.

The guest's first frame carries its id too, and the host turns away any other before asking to let them in (`check` in `p2p.rs`, error `version`). That's for guests from before this, whose app and web build show the host's message as it is. Links to the relay itself (`ws://`), which only browser builds for development join with, aren't checked.

## Over the internet

In the app, sharing puts the session in Writan's code directory, a Cloudflare Worker with one SQLite Durable Object (`worker/writan-join/`, reached through `src-tauri/src/collab/directory.rs`; `WRITAN_JOIN_URL` points the app at another). It keeps the host's iroh address, the session id and a key (below) under a six-digit code for a few minutes, and only the host can renew, replace or remove it. The host keeps renewing while the document is shared, so a code stops soon after the app does, crashed or asleep. Each request is one call to the Durable Object. Lookups are rate-limited per address, and wrong codes are counted in its memory, so they write nothing. The object's alarm deletes old rows, and it's set for when the oldest one may go, so the object wakes about once per batch of rooms that ran out a day before. The limits and timings are at the top of `worker/writan-join/src/index.js`. The directory never sees the token, a document or a change.

The host's app runs an [iroh](https://iroh.computer) endpoint while anything is shared this way (`p2p.rs`). It's QUIC, so it's encrypted, and iroh checks that whoever answers holds the key the address names. It connects directly when hole punching works, and otherwise through n0's public relays, which pass on packets they can't read. What the directory keeps under a code is the address, the session and a key of 128 random bits that's new with each code. A guest's `collab_find` asks the directory first and gets a `writan-p2p://` invite holding those, which `collab_connect_p2p` dials. The guest's first frame is `{ session, key, name, engine }`. The host checks the key, works out [two words](#two-words) with the guest, and the page pops up the name and the words with **Let in** and **Deny** in the top right corner (`src/collab/Arrivals.tsx`) for up to a minute, then `{ ok: true, token, seat }`, or `{ error, message }`: `denied` when the host said no, `timeout` when they didn't answer. A guest shows its own message for each `error` (`refusal` in `words.rs`), not the host's. Everyone waits to be let in: a code doesn't run out while it's shared, so it alone mustn't let anyone edit, and the host can't turn asking off. The seat is 128 random bits of the guest's own, which the host keeps with their name for as long as the session lasts (below). From then on each frame is one of the relay's messages, length-prefixed, into the host's relay as if it came over a WebSocket (`server::RelayBridge`), starting with the guest's hello.

The directory knows every code and key. It could hand out another address, which the two words show. Only someone who looked the current code up has its key, so guessing codes is the directory's to limit. The host limits the rest: it lets in only those it says yes to, and caps how many guests can be connecting or waiting at once (`p2p.rs`). **New code** asks the directory for a new code and key for the same room; the old code stops resolving and an invite from it is turned away. A welcome can be bigger than what the host takes from a guest in one frame, so a guest takes bigger frames from the host than it sends. Quitting ends what's shared and takes its codes out of the directory, waiting a few seconds at most.

When the host can't reach n0's relays or the directory, the code is for the local network instead (below). The two kinds don't overlap: the directory's codes are 100000 to 999999, and the local network's start with 0. So a guest's `collab_find` asks only the one the code belongs to: an internet code is never broadcast nearby, where it would still work after **New code**, and a local one never reaches the directory.

A browser joins the same way with the web build: it looks the code up in the directory and dials the host with this same client compiled to WebAssembly, so hosts need nothing new ([the web build](web.md)).

## Two words

A code only finds an address. A hacked directory could name another computer, and on the local network anyone who hears the search can answer first. That computer could dial the host as the guest and pass everything on, and iroh wouldn't notice, since each side does talk to the endpoint it dialed. So the host's request and the guest's waiting screen show the same two words, such as "lemon tornado". When someone is in between, they differ.

`crates/collab-wasm/src/words.rs` makes them. The app compiles that same file (`p2p.rs`), so a browser and the app can't disagree. After the guest's first frame:

| | Frame | What it is |
|---|---|---|
| Host to guest | `{ commit }` | SHA-256 of `ends`, `"commit"` and the host's random value |
| Guest to host | `{ value }` | the guest's random value |
| Host to guest | `{ waiting: true, value }` | the host's random value, sent after the host's page has been told to ask |

Each value is 256 random bits, new for each join. `ends` is a label with the exchange's version, the guest's endpoint id, the host's, and the session. The guest checks the host's value against `commit`. The words are the first two bytes of SHA-256 over `ends`, `"words"` and both values, each byte one of 256 words.

**The chance of getting past it.** Someone in between runs two exchanges, one with each side, with their own endpoint id in both. The commitment fixes the host's value before it sees the guest's, and the guest's is sent before the host's is known, so neither exchange can be steered to match the other. They match one time in 65,536, however much computing the attacker has. Words made from the ids alone would fall to someone trying keys.

**How often they can try.**

- *Towards the guest*, each try takes the guest's person pressing **Join** again. Nothing retries by itself after the guest's value is out, and a guest waits for one answer only, 75 seconds at most.
- *Towards the host*, an attacker can dial again and again. The host commits first so that its page is told to ask before the attacker knows the host's words. The other way round, they could compare first and hang up without a trace. A request whose guest hangs up at once may still be too quick to see, so the host asks about at most 10 people it didn't let in per document every 3 minutes (`MAX_TRIES`, `TRY_WINDOW`). Everyone after that gets `tries`, which says that joining is paused for a few minutes. That's longer than any of these requests can overlap one guest's words.
- So each time a guest presses **Join**, someone in between has at most 10 chances in 65,536, about 1 in 6,500. The price is that someone with the code can keep others out for a few minutes. They could anyway, by filling the 5 places that can wait.

**It can't be left out.** A guest without a seat stops unless the first answer has a commitment and the next one the right value, whatever else they say (`NO_WORDS`, `UNEXPECTED`), so a fake host can't let it in without words. A host never asks about a guest without a seat who hasn't sent its value. Versions from before the words are turned away sooner, by [the engine check](#one-engine-for-everyone). A nightly from before them with this same engine is refused by these rules.

**Nothing the other side writes is shown before the words are compared**, since it could be "your words are lemon tornado". That goes for refusals, for the reason a connection closed with, and for the relay's errors before its welcome. A guest's name is the exception: the host sees it, up to 64 characters.

**Who doesn't need them.** A seat only ever goes to a guest who was let in, and it's used with the endpoint they were let in by, which iroh checks. So coming back with a seat has no words. Neither do a person's AI agents, which join with that person's seat and endpoint. The host is still asked about each agent.

It all rests on the people comparing. A host who clicks **Let in** without asking is as open as before. An attacker can also let the guest in at once, to a document of the attacker's own. The guest then has no words to compare, and the host has a request whose words nobody can confirm.

The words are everyday nouns of 4 to 8 letters. Any two differ by at least three letters, and no two start with the same three or end with the same four. A test checks that. Changing the list, or anything the words are made from, needs a new number in the label.

## Shared with me

Home lists the documents others let this person into, so they can come back without a code (`src-tauri/src/collab/shared.rs`, `src/collab/shared.ts`, `src/components/SharedWithMe.tsx`). Only reading the list is part of what loads at launch (`src/state/sharedWithMe.ts`), and the rest comes once there's something in it. Only in the app: a browser has the link. The host does nothing for it.

Once a document joined with a code opens, the app puts it in `<app data>/collab/shared-with-me.json`: the invite it dialed, without the code's key, the seat the host gave, and the title, kind and host's name for showing. The file is only its owner's to read, and written so that a power cut leaves the old one or the new one. One that can't be read is left as it is. At most 200 documents are kept, and the one opened longest ago goes first. Home shows five, and **Show all** the rest. A document is known by its host's endpoint and its session, so one host can't take the place of another's document. The page gets the list without the seats, and one seat when its document is opened.

Opening one dials the invite with the seat and `resume`, as a copy that lost its connection does ([below](#when-the-connection-drops)), but as a new copy: it gets the whole document, in a new tab. One that's open here already, or on its way, is gone to instead. A copy knows which document it is from its invite (`sharedId`), not from its having been kept, which can take a while or fail. iroh checks the endpoint's id, so there are no words to compare. Nobody is asked anything before someone opens an entry, so the list doesn't say who's online.

When it doesn't open, the page says why in a sentence of its own for each `error` the host can answer (`JoinFailed.code`): `paused`, `no-session`, `removed`, `no-seat`, `version` or `busy`. No answer at all means the host is offline, closed, or shares nothing now, since the endpoint closes with the last shared document. A list that can't be read is said as that, before anyone is dialed. The entry stays until the person removes it. When that can't be written, the page says so, since what lets them back in is still in the file. It goes by itself when the host's `end` arrives while the document is open, or a copy that's reconnecting hears `no-session` or `removed`, because that sharing doesn't come back.

A session ends with the host's app today, so an entry is good for as long as that runs. `paused` is for when sessions outlast it ([what's left](collaboration-todo.md)). Then the list works across restarts without a change.

Whoever copies the file can open those documents as this person, while they're shared, without the host being asked. The host sees the name join.

Nothing of a document's text goes in the list. A guest's tab is an unsaved document to the rest of the app, though, so once the guest edits, crash recovery (`src/lib/recovery.ts`) keeps a copy of it until the tab closes. Pieces of that can stay in the web view's storage file until Writan quits.

## When the connection drops

A guest's copy comes back by itself, in the app and in a browser. The page shows that it's reconnecting, keeps the engine sharing, and stages what's typed one edit at a time. It dials the same invite with its seat and `resume`, so the host isn't asked again, first after 0.75 s and then less and less often, up to every 15 s (`lostTransport` and `reconnect` in `session.ts`). Its hello has the same client id, whose old connection the relay closes, and `since`, the last change it has. The relay answers with the changes after that. The copy applies them, sends the change that was out again if they don't include it, and then what was typed meanwhile.

The relay takes a change once. When a copy's change has the id of its last one, only that copy hears it, as it was the first time. A copy has one change out at a time, so its last is the only one it can send again.

Someone who sleeps or loses the network says nothing. iroh asks the other side for a sign of life every 5 seconds, and both sides give the other up after 12 seconds of nothing (`SILENCE` in `p2p.rs`). QUIC has a limit of its own, set to the same, but it starts again when iroh tries another way to the other side.

## The session on disk

While a document is shared from the app, its session is also kept in a file on the host's computer: the opening bytes, every change, and each save of the document (`store.rs`, [the format](collaboration-todo.md#what-the-host-keeps)). Nothing reads it yet. It's for resuming after Writan quits or crashes.

**Nobody hears of a change before it's on disk**, its sender included. `keep.rs` numbers what goes in the file, and whatever the relay answers waits for the last number there is by then, in order: a change for itself, and a caret or a newcomer's welcome for the changes before it. The file's own thread writes what's waiting, syncs once and says so, and `server.rs` then sends what waited. Nothing waits with the relay's lock held, so one document's disk doesn't hold up another's.

**Sharing never depends on it.** When the disk is full or fails, when a change has waited 2 seconds, when more than 128 MB waits, or when the file reaches 200 MB, everything waiting goes out, the file is deleted, and sharing goes on without one, as it did before there were any. It isn't tried again in that session. The host's page hears `unkept` with why, and keeps it in `Share.unkept`. Nothing shows it, since no session can be resumed yet.

**Saves.** Before the page writes the document's file, it waits up to a second for its own changes to come back (`beforeSaving`). At the moment it takes the document's bytes it reads the number of the last change in them. Right before each write over the document's file, once the file is known to be what the save expects, it sends `save` with that number and the SHA-256 of the new file and of the one it replaces. The relay answers `noted` once that's on disk. Then the page writes the file, and sends `saved`. It waits at most a second for `noted` too, for each save on its own. A save isn't noted when the bytes have a change the relay hasn't taken, or when it goes to another file (Save As, or Keep Both after a conflict): `head` names one file.

**It goes when sharing ends**, however that happens. What was still waiting then isn't sent any more, only the ending. The host never got those changes, so whoever made one is told it didn't arrive, and nobody who was just joining is given a copy that has it. After a crash the file is left, and the next launch deletes it (`clear_left`), since nothing can resume it. What the host hadn't saved is in crash recovery, as for any document. Files that another Writan has open or a later one wrote are left alone.

## When a guest quits or crashes

Coming back needs the guest's Writan to stay open. If it goes while something is unsent, [crash recovery](../../src/lib/recovery.ts) has their copy: the document as they had it, everyone's changes and their own unsent ones. At the next launch it opens as an unsaved document named “… (your copy)” (`guest` in `RecoveredDoc`). It isn't shared, and nothing merges it into the shared one.

- **After a crash** it's there by itself, up to about a second before.
- **When they quit**, Writan first waits up to 3 seconds for the changes to go. If they don't, it says what it keeps and what becomes of it, with **Quit** and **Cancel** (`guestCopies` in `App.tsx`). It looks again after the answer, and keeps nothing that has gone meanwhile. **Install and restart** does the same, and keeps no copy of a shared document that the person sharing has everything of (`leaveOut` in `recoveryQuit.ts`).
- **In a browser** nothing is kept. Closing the page while something is unsent brings up the browser's own question, and leaving anyway loses it.

Closing only the tab still asks whether to save a copy, and keeps nothing.

## Removing someone

The host removes a guest from the Share panel, whether they're connected or away. What goes is their seat: the secret they got when they were let in, which their copy comes back with and their agents join with. The host keeps only its SHA-256 (`hashed` in `relay.rs`), and so does the session's file.

**The relay decides, under its one lock.** It has every seat of a session, and which connection and client id came with which. `Relay::remove` marks the seat as removed, tells everyone connected with it (`{"t":"end","reason":"removed"}`), the guest's agents too, and closes them. The seat is checked again with each hello, so someone who was let through just before doesn't get in. A second removal does nothing. The host's page hears `removed` with the client ids, and takes them off its list.

The app calls `collab_remove`, which also turns away the guest's agents that still wait to be let in (`end_seat` in `mod.rs`), and changes the code: they know it. Its key stops working first, and with it everyone who asked to join with it and still waits, since that can be the same person asking twice (`change_key` in `p2p.rs`). The host's page hears that they stopped waiting. **New code** alone turns nobody away who already asked. When the directory can't give a new code, the old one stays dead and the panel says so. Everyone else's seats go on working.

A guest who dials with a removed seat gets the error `removed`, not `no-seat`. Their tab stays, as an unsaved copy with everything they typed, and the bar says whether some of it wasn't sent. To come back they need the new code and to be let in, which gives them another seat.

A client id is the guest's own choice, and so are the name and agent it shows. So the host's list says who someone says they are, and removing goes by the seat behind it. To tell two people with one name apart, the relay gives out colors against everyone with a seat, here or away, and the page numbers them as they join: “Lee”, “Lee (2)” (`numbered` in `state.ts`). An agent only says its person's name, so the relay adds that person's client id (`person`, from the seat it came with: `person_of` in `relay.rs`), and the page shows “Lee (2)’s Claude”. The seat itself is never sent. A relay in an older Writan doesn't say, and with two people of that name the question is then about “the person behind Lee’s Claude”.

## When sharing stops

The others' last changes are usually still on their way: a copy sends one at a time. So before the host stops sharing, closes the tab, quits or installs an update, its page gets them first (`collect` in `session.ts`):

1. The host sends `closing`, which the relay passes to everyone else. A guest's copy first puts what's still being typed in the document (`finishTyping`): an open cell, speaker notes, a name, a word being put together with an input method. A value that a cell's data validation refuses can't go in, so it stays in the cell, the copy isn't settled, and the guest is told when sharing stops. A copy they save then doesn't have it either, which they're told too (`sayLeftOut`). Once everything it made has come back from the relay it sends `settled`, which the relay passes to the host.
2. The host waits for all of them. It stops waiting for whoever leaves, when nobody has sent anything for 3 seconds (someone asleep, or on a version that doesn't answer), after 12 seconds, or when the person clicks **Don't Wait** in the dialog that says whose changes it waits for (`Collecting.tsx`).
3. The host sends `hold`. From then on the relay keeps everyone else's changes to itself, and answers `held` after every change it took before. What the host saves next has all the changes that count, and no guest is shown a change as taken that isn't in the file. The host's own last changes go out meanwhile, one at a time, for as long as they keep moving. 15 seconds after it began, it stops waiting for those too.
4. The document is saved, and `end` goes out. A copy that still has something unsent says that it didn't arrive, and to save a copy.

The host's own changes go out before `end` too, so the others' copies end with them. When some couldn't, because they took too long or the person clicked **Don't Wait**, `end` has `"missing": true` and the guests are told that the host's last changes aren't in their copy. The change that's out with the relay at that moment counts as one of them, since ending drops what still [waits for the disk](#the-session-on-disk). In the app, stopping also calls `collab_unshare`, which could overtake those last messages, so it waits up to a second for the session to end by them. Quitting doesn't say what's missing.

A guest who leaves waits up to 3 seconds for theirs to arrive, and is asked before leaving with something unsent. A change with no steps, only an `extra`, counts like any other, once it's queued (`flush` or `collabStage`).

Two things can stop the same tab at once, such as quitting while it closes. They wait for the same collecting, and the hold ends only when both are called off. The relay keeps one change for each connection meanwhile, and forgets it when the connection goes, since that copy sends it again.

When the host calls it off (Cancel in the question about unsaved changes, or an update that wasn't installed), it sends `hold` with `on: false`, and the relay takes the changes it kept in the order they came.

## On the local network

Without the internet, the session's code is for the local network, and starts with 0. The host's app runs a second iroh endpoint for it (`P2pHost::local` in `p2p.rs`): no relays and nothing asked of any server, on UDP port 47812 when it's free, so a firewall can allow it. Everything after the lookup is the same as over the internet: QUIC, encrypted, with iroh checking the endpoint's key; the `{ session, key, name, engine }` frame; the two words; **Let in** or **Deny** for every person and every agent; and a seat for the guest's agents.

The lookup takes the directory's place (`src-tauri/src/collab/codes.rs` describes it). The guest's app broadcasts `writan-join 2 <code>` over UDP and, at the same time, asks every address in its /24 networks for `GET /join/<code>` on the relay's port. Both run because some networks drop broadcasts and others are bigger than a /24. The host answers `{ session, key, id, port, engine, version }`: its endpoint's id and UDP port, a key that's new with each session, and [which engine it has](#one-engine-for-everyone). The guest dials that endpoint at the address the answer came from. The answer holds no token, so finding a code lets someone ask to join, not join. If the system refused to reach the network (macOS before it's allowed), the guest is told so. A host on Writan 1.1 or earlier answers with a token, and the guest says it has to be updated instead of joining it unencrypted.

A local code has a hundred thousand values, so each relay limits wrong guesses: 20 a minute from one address, after which it answers that address nothing until the minute is up. UDP lookups, whose sender can be faked, also stop for everyone after 60 misses a minute; HTTP lookups still work then. A guest's search reaches every Writan on the network, so a few misses per join are normal. A right guess only puts a request in front of the host, and at most 5 wait at once per session. A code ends with its session.

Nothing vouches for the answer. Someone on the network who hears a guest's search, which carries the code, can answer first. The [two words](#two-words) are what shows it.

AI agents never use a code. They reach documents through the MCP server, which only this computer and the person's tailnet can reach (below), and the page hands their copies the invite of the tab they join.

## Where everyone is

Each copy sends `presence` when its caret or selection moves, after each change it sends, and when someone joins (`session.ts`). What's in it is the editor's (`collab_presence` in each layer's view).

The receiving engine places it in its own document (`remote_overlay` in each layer's view): an end that isn't in this copy yet hides the caret, and an offset past a paragraph's end stops there. The sender sends again after its change, so the caret lands once both copies have it. The page draws them with `src/collab/cursors.tsx`. A person's color comes from the relay, which never gives two people the same one while there are free ones (`relay::COLORS`, the same list as `COLORS` in `src/collab/state.ts`). The color asked for comes from the name, so a person tends to keep theirs.

## AI agents

Agents join through Writan's MCP server (`src-tauri/src/collab/mcp.rs`). In the app it runs in a process of its own, `writan mcp` (`background.rs`, started by `command.rs`), on 127.0.0.1 and one port that stays the same, so every agent has the same address. The app starts it when agents are let in and holds an authenticated connection to `/control/<key>/attach` across page reloads. When the last app disconnects, MCP stops unless **Run MCP in the background** is on. This setting defaults to off even if an earlier version allowed agents to open Writan. The login item runs `writan mcp --login` for background MCP or folder sharing. An explicit `writan mcp` runs in the foreground. The same process serves files to the person's other computers, and passes their agents' calls to a page there ([files on other computers](remote-files.md)). An agent on a server reached with SSH gets the same tools from the app's helper there instead ([files on a server](servers.md#agents-on-the-server)). `writan status` asks the server for its health, the same check the app makes, and reads the app's process id from `app.pid` in the data folder. The address is `http://127.0.0.1:<port>/mcp`, with no secret in it: the server listens on 127.0.0.1 only, so only this computer and, through Tailscale Serve, the person's tailnet reach it. Writan 1.1 and earlier put a token after `/mcp/`. The server takes any path under `/mcp`, so those agents still connect, and `agents_sync` (`agents.rs`) rewrites their saved address when agents start. A request with an `Origin` header is refused, and so is one that Tailscale Funnel passed on from the internet (`Tailscale-Funnel-Request`), and one whose `Host` isn't 127.0.0.1, localhost, ::1 or this device's tailnet name, so a web page can't drive it, even one whose own name points at 127.0.0.1 (DNS rebinding). The page's bridge and the server's controls keep their secret key. The standalone relay serves the same MCP server on its own port, for the browser build. It listens on every interface, so its address keeps a token, `/mcp/<token>`, and it doesn't check `Host`. The tools run in the page (`src/collab/agents/tools.ts`), because the page has the engine; the server passes each call to it over the page's bridge and waits. With background MCP on, the server answers `tools/list` while Writan is closed with the list the page last sent. A tool call opens Writan and waits for its page.

**Share on Tailscale** runs `tailscale serve` (`tailnet.rs`), so devices on the person's tailnet reach `/mcp` at `https://<device>.<tailnet>.ts.net:<port>`. Tailscale passes on only `/mcp`, keeps the `Host` the agent sent, which is this device's name (`tailnet::is_this_device` looks it up), and adds `X-Forwarded-For`, which tells the server the agent isn't on this computer, so it can't have Writan read a file. An agent is known by the name its MCP client gives in `initialize`.

An agent works on a copy of its own, with no tab, that joins through the relay like a guest. Its edits are the editor's own commands, so they reach everyone as ops, and its caret as presence, like anyone's. Each app shows its own agents by their names ("Claude") and everyone else's with the owner's ("Yoav's Claude"; `peerOf` in `session.ts`).

An agent can join any document open in the app; `documents()` in `tools.ts` says how for each kind of tab. An agent on a guest's computer dials the host with that guest's seat, which still works after the code changes; an agent gets no seat of its own. The agents' logos are the companies' own marks, unchanged, shown only to say which agent is which.

`batch` runs a list of the editing tools on one document in order (`runBatch` in `tools.ts`). Each call goes through `runOn` as it would alone, so its change reaches the relay before the next starts and its answer is the same. The calls are checked before any runs. The first that fails stops the batch, and the error lists what the ones before it did. Reading, viewing, checking and waiting stay calls of their own, because nothing later in a batch can use what they answer.

An agent hears who came and went in the answer to its next call on the document, whatever the tool, because MCP has no way for a server to interrupt an agent that every client supports. `wait_for_changes` ends when someone edits, comes or goes, or at once if someone came or went since the last call.

In Word, each agent's copy keeps each paragraph's past (`History` in `word.ts`): who last changed its text and what its id became. It works this out from the paragraphs that differ after each change, so it's a good guess, not a record.

Paragraph ids are in `ids.ts`.

## Moving to a server

Only the relay's address would change. `relay.rs` uses no sockets and no Tauri, so a server can run it as it is. What a server would add is in [limits and what's left](collaboration-todo.md#for-a-cloud-server).

## Known gaps

Everything sharing doesn't do yet, including the rare cases where copies can disagree, is in [limits and what's left](collaboration-todo.md).

## Tests

`file_tests` in `server.rs` shares documents over disks that are slow, stuck, full or failing. `tests/stress/ui/collab-file.mjs` reads the session's file while two browsers share (`collab-relay --files <folder>`), and `tests/stress/perf/collab-latency.mjs` measures how long what one person types takes to reach the other. The comparison in CI has one page and no relay, so run that by hand when you change the relay: with a `VITE_TEST_HOOKS=1` build in `vite preview` and a release build of the relay from each side, `WRITAN_URL=<preview> RELAY_BIN=<relay> FILES=<folder on the disk> node tests/stress/perf/collab-latency.mjs 12`, in turns. Leave `FILES` out for a relay without files.

Each layer's `view/collab.rs` has a `Room`: copies of a document and a relay in memory, driven through concurrent edits. `tests/stress/ui/collab.mjs` shares documents between two browsers through the standalone relay (`src-tauri/relay`, a package that builds without Tauri from the app's own files). The tests that share documents each start a relay of their own; `cargo build -p collab-relay` in `src-tauri`, then `npm run test:browser -- --sharing`, runs them all, as CI does. `tests/stress/ui/collab-conflicts.mjs` holds one browser's changes back on their way to the relay, so both people change the same paragraph, slide or cell at once, and checks what merges and the note for what doesn't. `tests/stress/ui/collab-comments.mjs` has two people comment, answer, resolve, delete and undo, then checks what the host saves, in LibreOffice too. Word's `comments_tests.rs` makes random edits and comments in three copies, with delays, undo and someone joining late. `tests/stress/ui/agents-undo.mjs` undoes an agent's edits in each kind of document. `TestNet` puts copies on connections that take time, with a clock of its own: Word and PowerPoint each have a `random_edits_on_slow_connections_converge` on it, and Excel's has three copies that each get the changes in their own time and checks that everything stays with its own item: values, references, merged cells, rules, names, charts and row heights. In each layer, `random_undo_leaves_what_others_typed` undoes all of one person's changes among another's. Each layer also has a test that makes random changes as a person and an agent and checks that undoing the agent's keeps what the person typed; `ROUNDS` sets how many rounds it goes through.
