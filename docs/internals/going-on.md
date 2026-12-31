# Going on without whoever has it

A computer that has a shared document can be gone without a word: a crash, a dead battery, no network. This page is about how the others go on, and why nothing is lost when they do and it was still there. A session that's [handed over](handing-over.md) on purpose has nothing to do with this.

- **Someone else has it after a minute, if more than half of those who were in it lost whoever had it.** The smaller part keeps typing, and brings that later. With an even split, or only two people, nobody goes on.
- **The document's owner goes on alone.** It's theirs, and nobody can keep it from them.
- It goes to whoever joined first and has the app, as when a document is closed.

## Deciding wrong is allowed

Nobody can tell a computer that's off from one that's only out of reach. So whoever had it can still have it, with someone in it, and two computers serve one session at once. That can't be prevented without making everyone wait, so it's made harmless instead:

- **Each time is a later [turn](handing-over.md#turns), and the later one stays.** Whoever hears of it, with the proof, ends theirs and never serves it again. Only [the owner](#the-owner) has a say in that.
- **What the others don't have is brought there** by everyone who has it, as [two versions of one session](two-histories.md) become one.

So the votes, the minute and the last try below only keep it from happening needlessly. No change depends on them, and none of it has to be on disk.

**A turn is a number in three parts** (`turns.rs`): how often the owner took one of their own, how often others went on since then, and how often it was handed over since. So an owner's turn is always later than anything the others can have. The others' has a random part, so two groups never have the same.

## What everyone has beforehand

Once whoever had it is gone, nobody can ask them who was there. So their relay tells everyone each time someone comes or goes (`next`, in `src-tauri/src/collab/roster.rs`):

- **Who counts:** everyone whose Writan said where it can be reached (`at`), in the order they joined, and the one who has it. They sign the list. Each address signs that it's theirs, or someone could give another person's and push them off.
- **What someone needs to go on:** who was let in or removed, and whose copies those are.
- **A seat** with whoever goes on. It's worked out from the computer's own key, the document, the turn and the person (`Keys::seat_there`). So whoever once had a turn can tell anyone their seat for it, however long ago that was, and a seat that someone saw is worth nothing in another turn or document. The owner's would otherwise be the same in all of theirs.

**One person counts once,** by the seat the owner gave them. Someone can come with as many copies as they like and say of each that it's somewhere else, so that they'd be more than half by themselves. Nobody accepts a list with a seat in it twice.

**Someone whose connection was lost counts for a minute more.** With half the people cut off at once, the other half would otherwise think that they're all there are, and both halves would go on.

The app keeps the last one beside its copy (`next.json`). A page in a browser keeps its seat and the addresses.

## Going on

Each Writan does this for the documents it follows (`lost.rs` decides, `going_on.rs` does it):

1. After a minute without a connection it asks everyone who counts, every five seconds, and less often after a few minutes. Whoever had it is asked too. If they say that they have it, nobody goes on.
2. Whoever is asked and still has the connection says no. One who knows where it went says that. One who lost it too gives a vote.
3. With votes from more than half of who counts, itself included, it writes down the turn, with the votes as the proof, and serves its own copy.
4. It tells everyone who counted, and the owner, until they know. A page in a browser hears nothing, so it tries the addresses.

**In the first half minute people vote only for someone who joined before them, and then for whoever asks first,** and ask at random times. Whoever joined first may not reach enough of the others. **Whoever has just voted doesn't ask.** Lee asked right before Tom every time, so Kim's vote always went to Lee, and nobody ever had enough. Real computers showed that, while the simulated ones asked in order.

**A vote is only good for ten seconds.** A computer that wakes from sleep would otherwise go on with votes from hours ago. For the same reason the times are the wall clock's.

**Whoever had it but doesn't have it open isn't there.** After a crash and a restart their Writan answers, but the document is closed, and that's no different from closing it.

## Who believes what

A place comes with its proof: who passed it to whom, and who voted. `Known::check` in `turns.rs` is the only thing that judges one.

- **It starts from the owner's signature, or from someone the listener knows had it,** and every step from there to the place has to be right.
- **Only the steps that lead there are kept, used and passed on.** The first versions kept everything that came along. Then anyone could add a step to a true proof, and be believed later because of it.
- **What the connected computer says is checked as well** (`moved`, `next`). If it can't be, only the address is kept, and nobody else hears of it.
- **Removing someone gives the session a new turn of the owner's.** Whatever is older than the newest of those someone knows counts for nothing for them. A computer that once had a session has a key that counts for its old turn, and could sign another way out of it at any time. Now that's just old, and nobody has to ask who was removed. When the owner's computer can't be reached yet, it takes that turn as soon as it can.
- **Only who was in the session hears where it is,** since everyone's addresses are in that. They show it with a list that counts, or with a place and its proof. Someone who was turned away knows the session's id too.
- **Whoever has one from before the owner's newest turn shows nothing with that.** They hear it from the owner's Writan, as they tell it that they have the document, with the seat the owner gave them. It knows who was removed. Anyone else who had the document says where it went only to people whose seat there they know.
- **The owner's two addresses,** for the internet and the network, are signed as one pair. People who joined one way know them only by that one.

Someone who had it for the owner, and wasn't removed, can take it from another stand-in while the owner is away. They're allowed in anyway, and it ends when the owner is back. Someone who hasn't heard yet that a person was removed can still be led to them.

## The owner

- **With someone else in the document, the owner never gives way.** When they hear of a later turn they take one above it, and everyone there comes to them (`goes_above` in `roster.rs`). Everyone there hears that by errand.
- **Alone, they give way to more than half of their own last list.** After a night with the lid closed, they have little that the others don't, and the others would have thousands of changes to bring one at a time.
- **They hear it twice before they act.** Just after a computer wakes, those who left long ago still seem to be there.
- **When someone was removed, everyone who counted is told of the new turn.** Some can be connected to that person's computer, which went on before it knew.
- **They have it back after three minutes at most,** whatever whoever has it does or says.

## When they're back

- **Their tab stays open and follows the later turn** (`overtaken` in `src/collab/session.ts`). It brings what only they had.
- **An owner has it back once nothing is left to bring and the connection lasted a minute.** Right away would hand it to and fro on a bad network, and each time everyone's changes wait.
- **A document that nobody has open opens by itself when it has something to bring** (`Paused::bring_left`). Someone had it for the owner, worked on it alone, closed it and turned the computer off, and the owner went on without. Only a page can merge that. Until it has, that copy counts as having unsent changes, so it's never deleted without a question.
- **What others can lack is judged by the change they went on from** (`Place::lacks`), which is in the proof. What was changed since this computer got it says nothing: the owner can go on from a much older copy. When it isn't clear, the document opens, and what's there already isn't added twice.
- **That's looked at with each news and each start,** as Writan can stop between hearing it and the page bringing it. The session's file says when it's done, and passing it on from there isn't a new reason. A tab that has the document open without those changes can't take them, so it's looked at again once that's closed.
- **A computer that slept starts counting anew.** Its network isn't back right away either.

## Limits

- Someone let in just before may not be in any list that got out, and nobody has one in the first second after a session went from one computer to another. If it's lost just then, they wait until the owner or whoever had it is back.
- An owner can take 16,383 turns of their own in one session. Then it has to be shared again.
- When whoever went on is lost too before anyone reached them, nobody has a newer list. The others wait for them or the owner.
- People who joined over the internet and over the local network can't all reach each other, so together they may not be enough.

## Tests

`src-tauri/src/collab/simulation.rs` cuts networks, stops computers and lets time pass in random orders, and checks [what must always hold](handing-over.md#what-must-always-hold). `tests/stress/ui/collab-going-on.mjs` does it with four pages, each with a relay of its own.
