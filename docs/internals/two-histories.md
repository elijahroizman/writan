# Two versions of one session

A guest's copy can have changes that the person sharing doesn't have any more, as when an older backup of their files was put back. Then there are two histories of one session. This page is about how they become one again without anyone losing a change, or getting it twice. What a history is, and how a copy says which one it has, is in [connections](collaboration-connections.md#when-the-connection-drops).

**The relay's history stays. The copy goes back to the last change both have, and brings what it has beyond that.** Everything, also what others made: the copy can be the only one left that has it.

## What a change is called

A change is called after **the copy that made it, and its numbers there** (`own`): each change made in a copy gets the next number. Unlike its id, that stays the same after a restart. Whoever brings a change sends it as one of their own, with its name in `was` (`Name` in `crates/office-engine/src/collab.rs`, `src-tauri/src/collab/names.rs`).

- **The relay never takes a change of which it has any number.** So two people can bring the same one, or its author and someone else, or one copy again after a crash. It answers `known`. The sender has heard the change that's there by then, which took theirs out of what they still had to send.
- **So two different changes may never share a number,** or the relay drops something new. That's why typing is only joined into one change while its numbers follow each other: something that went on its own in between has a number too.
- **What's brought is never joined,** so that everyone who brings a change brings the same one.

## How a copy goes back

1. Its hello names the history up to its last change. The relay doesn't have that, and refuses with `resync-required` and the `names` of its own history at that number, and 1, 3, 7, 15, … before it, down to 0.
2. The copy's Writan finds the last of those in its log (`Guests::back`). It can be up to twice as far back as needed, which does no harm.
3. It writes the changes after that one to `unsent.json` (`brings`), under what was unsent anyway.
4. Then its log gets a `Back` record: the changes after that one don't count any more. Everything else in the log does, such as who was removed.
5. The tab opens again from the copy, and the engine makes those changes unsent ones of its own (`adopt`). It says hello from there and goes on like a copy that was offline.

**The order of 3 and 4 is what keeps them.** Stopped in between, the copy has them twice, by the same names, and does it all again.

## What the person notices

Nothing, usually. Undo starts over in that tab, as when the document is opened. A change that can't merge is [lost with a note](collaboration.md#changes-that-are-lost), as after time offline, and whoever brings it gets the note.

**Only half of a change can be there already.** Two letters went as one change, and their author crashed with only the first on disk, and sent that again. Whoever brings both can't, so they get the note too.

## Limits

- **Some copies can't go back:** one without a log (in a browser, or after the disk was full), one that Writan 1.2 or an earlier nightly began, whose changes may have no numbers, or when the histories have nothing in common. It stays as a document of the person's own, and the shared one opens beside it (`apart` in `src/collab/session.ts`).
- Brought changes go one at a time. With hundreds and a slow connection that takes a while, but in the background, and it goes on after a restart.
- Lost changes that weren't put back before aren't in the list any more.
