//! Editing one document from several copies at once.
//!
//! Every copy opens the same bytes, then applies the same changes in the same order. A relay
//! (on the sharing person's computer now, a server later) puts the changes in order and sends
//! each one to every copy, the sender included. It never reads them, so it doesn't need the
//! engine.
//!
//! A change is the layer's undo steps (a paragraph replaced, a slide changed, cells changed),
//! each sent with a fingerprint of what it replaced and the new content. A copy applies a step
//! only if what's there now has that fingerprint. Otherwise someone changed the same thing first
//! and the step is dropped, by every copy alike, since they all have the same document when the
//! step's turn comes. Before checking, a layer may move a step to where earlier changes put its
//! content: a paragraph typed in after someone added one above it is one further down.
//!
//! Two changes to the same paragraph or slide at once merge where they can ([`crate::merge`]): a
//! layer that finds the step's content changed looks for what it replaced among the steps it's
//! moved past, and merges the two changes to it. Only changes that can't merge are dropped.
//!
//! Local changes show at once. Until the relay sends one back it's pending. When any change
//! arrives, the pending ones are taken back, the arrival is applied, and the pending ones are
//! put on again (or dropped, if they no longer fit). So every copy agrees once the pending
//! changes have come back.
//!
//! A change of this copy's that's dropped is kept as [`Lost`], so the person who made it is
//! told and can put it back: the layer makes a new change of it, over what's there now.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use office_core::model::{Document, MediaData};
use serde::Serialize;
use serde_json::{json, Value};

use crate::history::Step;
use crate::trail::{Trail, Undoes};

/// How many applied changes are kept for moving steps that were made without them.
const RECENT: usize = 512;

/// How much work it may be to put what waits here past others' changes one at a time: how many wait, times how many come.
/// That merges best, and this much takes a quarter of a second or so.
const ONE_BY_ONE: usize = 16_384;

/// How many lost changes are kept to put back.
const LOST_KEPT: usize = 20;

/// What a layer does to take part.
pub trait Shared {
    type Step: Step;
    /// Where the person is in the document (their selection), kept across others' changes.
    type Mark;

    fn replica(&mut self) -> &mut Option<Replica<Self::Step>>;
    fn journal(&mut self) -> &mut Option<Journal<Self::Step>>;
    /// The changes made since an agent's first, kept to undo the agent's (see [`crate::trail`]).
    fn trail(&mut self) -> &mut Option<Trail<Self::Step>>;
    /// A step as sent: where it applies, the fingerprint of what it replaced, the new content.
    fn send_step(&self, step: &Self::Step) -> Value;
    /// A step made here that still waits to be sent, for [`Self::take_step`] here past something of another
    /// copy's that just arrived.
    fn again(&self, step: &Self::Step) -> Value {
        self.send_step(step)
    }
    /// Applies a sent step if what it replaced is still there, moved past `since` in order:
    /// other copies' steps the sender hadn't seen (`false`). Steps marked `true` are this copy's
    /// own, made one after another before the step, from the document the others were applied
    /// to; each other copy's step is moved past them first. `None` is for undo, where what
    /// changed since isn't known: the layer may look for the content nearby. Returns the step
    /// as applied here. Neither records nor sends it.
    fn take_step(&mut self, step: &Value, since: Option<&[(bool, &Self::Step)]>) -> Option<Self::Step>;
    /// Undoes or redoes with `step`, which this copy's history kept, where what it changes is now.
    /// Someone may have changed that since: then the two merge, as two changes at once do, or with
    /// `whole` it stays.
    fn take_back(&mut self, step: &Self::Step, _whole: bool) -> Back<Self::Step> {
        let step = self.send_step(step);
        self.take_step(&step, None).map_or(Back::Stays, Back::Done)
    }
    /// Whether two steps of one entry in the history change different things, so that one can be
    /// undone where the other can't.
    fn apart(&self, _a: &Self::Step, _b: &Self::Step) -> bool {
        false
    }
    /// Moves where this copy's history says its steps are past `others`, steps just applied from
    /// another copy under `own`, those made here that are still on their way. `was` is those as they
    /// were before that, one for each unless an undo's changes came back among them.
    fn history_past(&mut self, _others: &[Self::Step], _own: &[Self::Step], _was: &[Self::Step]) {}
    /// The same for `lost`, steps made here that were just taken back for good.
    fn history_lost(&mut self, lost: &[Self::Step]) {
        let back: Vec<Self::Step> = lost.iter().rev().map(|s| self.inverse(s)).collect();
        self.history_past(&back, &[], &[]);
    }
    /// Takes back a step this copy applied, without recording or sending it.
    fn revert_step(&mut self, step: &Self::Step);
    fn doc(&mut self) -> &mut Document;
    fn mark(&self) -> Self::Mark;
    /// Puts the selection back, moved past `through`: steps just applied from another copy, after those that
    /// took back what was lost here.
    fn restore(&mut self, mark: Self::Mark, through: &[Self::Step]);
    /// What else a change needs sent along: a layer's own tables that steps refer into.
    fn send_extra(&mut self) -> Value {
        Value::Null
    }
    fn take_extra(&mut self, _extra: &Value) {}
    /// One of this copy's changes was put on again past what just arrived: `steps`, how many it had, are among
    /// the `true` ones in `since` from now on, and `now` is them as they are now, each in the place of the one
    /// it was. `None` when they aren't there any more. `back` are those that brought back what it needed first,
    /// which aren't in `since`. No steps at all is before the first and after
    /// the last.
    fn put_again(&mut self, _steps: usize, _now: Option<&[Self::Step]>, _back: &[Self::Step]) {}
    /// The change that's out with the relay is about to be put on again (or was, without `on`), past all that came
    /// since it was made. That's what it went past the last time and what just arrived, at the same addresses.
    fn put_out(&mut self, _on: bool) {}
    /// Follows a change once its steps are in the document (`back`, those that bring back what an
    /// undo took, each a change of its own to follow, then `steps`), for what a layer keeps beside it (a
    /// Word document's comments). `extra` is as sent. `settled` is a change of the relay's, or
    /// one that's dropped, which has no steps: it's put on what the changes before it came to,
    /// which every copy has. This copy's pending ones then follow in turn, not settled.
    fn follow(&mut self, _extra: &Value, _back: &[Self::Step], _steps: &[Self::Step], _settled: bool) {}
    /// Whether an undo of an agent's changes, just applied as `steps`, took away something that
    /// one of `others`, changes its copy hadn't seen, needs: notes on a slide it removes, or a
    /// formula that reads a sheet it removes. Then the undo is dropped, not their change.
    fn undermines(&self, _steps: &[Self::Step], _others: &[&Self::Step]) -> bool {
        false
    }
    /// The steps of `made`, a change of this copy's, that `arrived` took away without anything in its
    /// way: cells merged across a row it deletes. It's another copy's, made without having seen them, so
    /// they're lost, though they were first. `since` is what was applied between the two.
    fn taken_along(&self, _arrived: &[&Self::Step], _made: &[Self::Step], _since: &[&Self::Step]) -> Vec<Self::Step> {
        Vec::new()
    }
    /// The step that takes `step` back.
    fn inverse(&self, step: &Self::Step) -> Self::Step;
    /// Whether what was made on top of `step` points elsewhere without it (rows it moved).
    fn shifts(&self, _step: &Self::Step) -> bool {
        false
    }
}

/// What came of undoing or redoing one step (see [`Shared::take_back`]).
pub enum Back<S> {
    /// It's taken back, as this step.
    Done(S),
    /// Some of it is, as this step, and the rest stays.
    Part(S),
    /// Nothing of it was left.
    Gone,
    /// It stays, since someone changed the same thing after it.
    Stays,
}

/// What the last undo or redo left as it is, since someone else changed the same thing after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stays {
    #[default]
    Nothing,
    /// Some of the change it undid.
    Some,
    /// All of a change, so it went on to the one before.
    All,
    /// The same, but for what it needs, which isn't in the document since it was opened again.
    Unable,
}

/// What came of undoing or redoing an entry of the history.
pub struct Replayed<S> {
    /// The steps as applied, to send.
    pub done: Vec<S>,
    /// Some of it stays, since someone changed the same thing after it.
    pub stays: bool,
}

/// A change made here that the relay hasn't sent back yet. Only the first is ever out with the
/// relay at a time; the rest wait, and are written for sending only when their turn comes. So a
/// change always goes with the last change this copy had seen as its base, and every change the
/// relay ordered between that and it came from other copies, one after another: moving it past
/// them in order puts it where it belongs.
struct Pending<S> {
    id: String,
    base: u64,
    /// The last change from the relay when it was made, which can be before `base`: it may have waited.
    made: Option<u64>,
    /// As sent, once it's out with the relay.
    sent: Option<Value>,
    /// The layer's own changes that go with it (see [`Shared::send_extra`]).
    extra: Value,
    /// The steps as they're applied here, or `None` while they don't fit.
    applied: Option<Vec<S>>,
    /// The steps as they were last applied here, once they stopped fitting: what's lost. And
    /// the last change from the relay applied under them.
    last: Vec<S>,
    last_seq: u64,
    /// This copy's changes that were ahead of it, applied under `last` (by `serial`).
    ahead: Vec<u64>,
    /// See [`Lost::under`].
    under: Vec<S>,
    /// Which of this copy's changes it is, for [`Lost::ahead`].
    serial: u64,
    /// The last of those that were joined into it ([`join_waiting`]), or itself.
    upto: u64,
    /// The agents' changes it takes back, when it's an undo of theirs.
    undoes: Option<Undoes>,
    /// It only brings back what an undo took, for the change after it, which goes on without it.
    back: bool,
    /// It was in a history that isn't followed any more, and has to come into this one ([`adopt`]): what it's called.
    was: Option<Name>,
    cuts: Cuts,
}

/// What a change is called, whoever brings it: the copy that made it, and which of its changes are in it, from
/// [`Pending::serial`] to [`Pending::upto`]. Those are sent along (`own`), so it's the same after a restart. The relay never
/// takes one of which it has any (`relay.rs`), so two that aren't the same may never share a number.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Name {
    client: String,
    own: (u64, u64),
}

impl Name {
    /// That of a change as it's sent or in a log.
    pub(crate) fn of(op: &Value) -> Option<Name> {
        let (client, own) =
            if op["was"].is_object() { (&op["was"]["client"], &op["was"]["own"]) } else { (&op["client"], &op["steps"]["own"]) };
        Some(Name { client: client.as_str()?.to_string(), own: (own[0].as_u64()?, own[1].as_u64()?) })
    }

    /// Whether any of it is in `other`.
    pub(crate) fn meets(&self, other: &Name) -> bool {
        self.client == other.client && self.own.0 <= other.own.1 && other.own.0 <= self.own.1
    }

    /// Whether all of `other` is in it.
    fn holds(&self, other: &Name) -> bool {
        self.meets(other) && self.own.0 <= other.own.0 && other.own.1 <= self.own.1
    }

    fn send(&self) -> Value {
        json!({ "client": self.client, "own": [self.own.0, self.own.1] })
    }
}

impl<S> Pending<S> {
    fn new(steps: Vec<S>, extra: Value, serial: u64, undoes: Option<Undoes>) -> Pending<S> {
        Pending {
            id: String::new(),
            base: 0,
            made: None,
            sent: None,
            extra,
            applied: Some(steps),
            last: Vec::new(),
            last_seq: 0,
            ahead: Vec::new(),
            under: Vec::new(),
            serial,
            upto: serial,
            undoes,
            back: false,
            was: None,
            cuts: Cuts::default(),
        }
    }

    /// What it's called, in copy `client`.
    fn name(&self, client: &str) -> Name {
        self.was.clone().unwrap_or_else(|| Name { client: client.to_string(), own: (self.serial, self.upto) })
    }
}

/// A change made here that was dropped because another copy changed the same thing first: its
/// steps as they were last applied here, to tell the person and put it back.
pub struct Lost<S> {
    pub id: u64,
    pub steps: Vec<S>,
    /// The last change from the relay applied under the steps: what's been applied since
    /// ([`Replica::applied_since`]) moves where they were.
    pub seq: u64,
    /// This copy's own changes that were applied under the steps too, though the relay ordered
    /// them later.
    ahead: Vec<u64>,
    /// What takes back an undo of an agent's changes that it was made on, and that was dropped.
    pub under: Vec<S>,
    /// It was an undo of an agent's changes: it isn't put back over what someone changed since.
    pub undo: bool,
    pub cuts: Cuts,
    /// What the layer tells the person of it, worked out once: it's read after every key.
    pub quote: std::cell::OnceCell<Value>,
    /// Where the layer last found what it changed, for telling after every key whether it's still
    /// there to put back.
    pub found: std::cell::RefCell<Found>,
}

/// The paths of what a lost change changed, or none when it wasn't there, and how often blocks had been
/// put in by then.
pub type Found = Option<(Vec<crate::pos::Path>, u64)>;

/// What a step did to the text, for telling the person when it's lost.
pub enum Did {
    /// Nothing: a tracked paragraph mark, say.
    Nothing,
    /// Took `text` out of `place` (a paragraph), from `at` on.
    Cut { place: String, at: usize, text: String },
    /// Took text out, and it isn't certain which.
    CutSome,
    /// Something else.
    Else,
    /// It undid or redid something.
    Undid,
}

/// What a change did to the text: more of it than one says, whichever says the least of it counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Told {
    #[default]
    Nothing,
    /// It only took text out: `quotes`.
    Cuts,
    /// It only took text out, and it isn't certain which.
    CutSome,
    Else,
    Undid,
}

/// The first deletions of a change, noted as they're made: afterwards, from what's left, it can't be
/// told which words they were.
#[derive(Default)]
pub struct Cuts {
    pub told: Told,
    pub quotes: Vec<String>,
    /// How many there were after those.
    pub more: usize,
    /// Where the last one was, which the next may go on from.
    last: Option<(String, usize)>,
}

/// How many deletions are kept to quote, and the most bytes of each.
const QUOTES: usize = 3;
const QUOTE: usize = 200;

impl Cuts {
    fn note(&mut self, did: Did) {
        let told = match &did {
            Did::Nothing => return,
            Did::Cut { .. } => Told::Cuts,
            Did::CutSome => Told::CutSome,
            Did::Else => Told::Else,
            Did::Undid => Told::Undid,
        };
        self.told = self.told.max(told);
        let last = self.last.take();
        let Did::Cut { place, at, mut text } = did else { return };
        // Backspace goes on to the left of the last, and Delete to its right.
        let (left, right) = match &last {
            Some((p, l)) if *p == place => (at + text.len() == *l, at == *l),
            _ => (false, false),
        };
        self.last = Some((place, at));
        if (left || right) && self.more > 0 {
            return;
        }
        if let Some(quote) = self.quotes.last_mut().filter(|_| left || right) {
            text = if left { text + quote } else { std::mem::take(quote) + &text };
            self.quotes.pop();
        }
        if self.quotes.len() == QUOTES {
            self.more += 1;
            return;
        }
        while text.len() > QUOTE {
            text.pop();
        }
        self.quotes.push(text);
    }

    /// Another change goes with this one, joined ([`join_waiting`]) or lost with it: its deletions come
    /// after.
    fn extend(&mut self, other: Cuts) {
        self.told = self.told.max(other.told);
        self.more += other.more;
        for quote in other.quotes {
            if self.quotes.len() < QUOTES {
                self.quotes.push(quote);
            } else {
                self.more += 1;
            }
        }
        self.last = None;
    }
}

struct Applied<S> {
    seq: u64,
    client: String,
    steps: Arc<Vec<S>>,
    /// For this copy's own change, which (`Pending::serial`).
    serial: Option<u64>,
    /// It's an undo of an agent's changes, and for this copy's own, which.
    undo: bool,
    undoes: Option<Undoes>,
}

/// One copy's part in a shared document.
pub struct Replica<S> {
    client: String,
    /// The last change from the relay that's been applied.
    seq: u64,
    count: u64,
    /// Steps made here since the last [`take`], and what they deleted.
    outbox: Vec<S>,
    cuts: Cuts,
    pending: VecDeque<Pending<S>>,
    recent: VecDeque<Applied<S>>,
    /// Pictures every copy has.
    media: HashSet<String>,
    /// Pictures only the undo history shows (see [`crate::reopened`]), which go with a change that brings one back.
    held: HashSet<String>,
    /// Another copy's change was applied since [`Replica::take_changed_by_others`].
    others: bool,
    /// Changes made here that were dropped, oldest first.
    lost: VecDeque<Lost<S>>,
    lost_count: u64,
    /// Changes made here so far, to number them (`Pending::serial`).
    staged: u64,
    /// The last change from the relay that `recent` no longer keeps.
    forgotten: u64,
    /// The last lost change can take more: nothing made here has come back applied since. The
    /// changes made after one that's lost, lost to the same change, go with it as one.
    lost_open: bool,
    /// [`ONE_BY_ONE`], but less in tests.
    work: usize,
}

impl<S: Step> Replica<S> {
    pub fn new(client: &str, doc: &Document) -> Replica<S> {
        Replica {
            client: client.to_string(),
            seq: 0,
            count: 0,
            outbox: Vec::new(),
            cuts: Cuts::default(),
            pending: VecDeque::new(),
            recent: VecDeque::new(),
            media: doc.media.iter().map(|m| m.id.clone()).collect(),
            held: HashSet::new(),
            others: false,
            lost: VecDeque::new(),
            lost_count: 0,
            staged: 0,
            forgotten: 0,
            lost_open: false,
            work: ONE_BY_ONE,
        }
    }

    /// For tests: how much work it may be to take arrivals one at a time ([`receive`]).
    pub fn set_work(&mut self, work: usize) {
        self.work = work;
    }

    /// What's made here from now on has none of the numbers that a change this copy brings has ([`Name`]).
    fn keep_clear(&mut self, was: Option<&Name>) {
        if let Some(was) = was.filter(|w| w.client == self.client) {
            self.staged = self.staged.max(was.own.1);
        }
    }

    /// This run's numbers go on from `count`, past any another run used.
    fn go_on(&mut self, count: u64) {
        self.count = self.count.max(count);
        self.staged = self.staged.max(count);
    }

    /// Keeps pictures `ids` from going to the others before a change shows them.
    pub fn hold(&mut self, ids: impl IntoIterator<Item = String>) {
        self.held.extend(ids);
    }

    /// Notes steps made here, to send.
    pub fn made(&mut self, steps: impl IntoIterator<Item = S>) {
        self.made_with(steps.into_iter().map(|s| (s, Did::Else)));
    }

    /// [`Self::made`], with what each step did to the text.
    pub fn made_with(&mut self, steps: impl IntoIterator<Item = (S, Did)>) {
        for (s, did) in steps {
            self.cuts.note(did);
            if let Some(last) = self.outbox.last_mut() {
                if last.absorb(&s) {
                    continue;
                }
            }
            self.outbox.push(s);
        }
    }

    /// What was just made undid or redid something.
    pub fn undid(&mut self) {
        self.cuts.note(Did::Undid);
    }

    pub fn client(&self) -> &str {
        &self.client
    }

    /// A short form of this copy's id, for naming what it adds (pictures, parts) so another
    /// copy can't pick the same name.
    pub fn tag(&self) -> String {
        self.client.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect()
    }

    /// Whether another copy's change was applied since the last call. Their changes aren't in
    /// this copy's undo history, which is what tells a view it has unsaved changes, so the view
    /// keeps this itself.
    pub fn take_changed_by_others(&mut self) -> bool {
        std::mem::take(&mut self.others)
    }

    /// Whether a change made here is out with the relay.
    pub fn is_out(&self) -> bool {
        self.pending.iter().any(|p| p.sent.is_some())
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty() || !self.outbox.is_empty()
    }

    /// Changes made here that another copy's change beat, oldest first.
    pub fn lost(&self) -> impl Iterator<Item = &Lost<S>> {
        self.lost.iter()
    }

    /// Forgets a lost change.
    pub fn take_lost(&mut self, id: u64) -> Option<Lost<S>> {
        let at = self.lost.iter().position(|l| l.id == id)?;
        self.lost_open &= at + 1 < self.lost.len();
        self.lost.remove(at)
    }

    /// The steps applied here since a lost change's steps were, in order: what moved things
    /// since. `None` once this copy no longer keeps them all.
    pub fn applied_since<'a>(&'a self, lost: &'a Lost<S>) -> Option<Vec<&'a S>> {
        if self.forgotten > lost.seq {
            return None;
        }
        let since = self.recent.iter().filter(|a| a.seq > lost.seq && !a.serial.is_some_and(|n| lost.ahead.contains(&n)));
        // Then what was made here since, on its way or still to be sent.
        let made = self.pending.iter().filter(|p| !lost.ahead.contains(&p.serial)).flat_map(|p| p.applied.iter().flatten());
        Some(lost.under.iter().chain(since.flat_map(|a| a.steps.iter())).chain(made).chain(&self.outbox).collect())
    }

    fn note_lost(&mut self, steps: Vec<S>, seq: u64, ahead: Vec<u64>, under: Vec<S>, undo: bool, cuts: Cuts) {
        if steps.is_empty() {
            return;
        }
        if self.lost_open {
            if let Some(last) = self.lost.back_mut().filter(|l| l.seq == seq && l.undo == undo && l.under.is_empty() == under.is_empty()) {
                last.steps.extend(steps);
                last.ahead.extend(ahead);
                last.cuts.extend(cuts);
                last.quote.take();
                last.found.take();
                return;
            }
        }
        self.lost_open = true;
        self.lost_count += 1;
        self.lost.push_back(Lost {
            id: self.lost_count,
            steps,
            seq,
            ahead,
            under,
            undo,
            cuts,
            quote: Default::default(),
            found: Default::default(),
        });
        if self.lost.len() > LOST_KEPT {
            self.lost.pop_front();
        }
    }
}

/// The steps that brought back what an undo took, and a change's own.
type Brought<S> = (Vec<S>, Vec<S>);

/// Applies a change the relay ordered, or is to, made by `author` after change `base`. It goes past the last `kept` of
/// the `recent` ones: for one the relay ordered, as many as every copy has.
#[allow(clippy::too_many_arguments)]
fn apply_sent<V: Shared>(
    v: &mut V,
    body: &Value,
    media: &mut HashSet<String>,
    recent: &VecDeque<Applied<V::Step>>,
    kept: usize,
    base: u64,
    author: &str,
) -> Option<Brought<V::Step>> {
    let (mut since, mut without) = (Vec::new(), Vec::new());
    let mut undos: Vec<Undo<V::Step>> = Vec::new();
    for a in recent.range(recent.len().saturating_sub(kept)..).filter(|a| a.seq > base) {
        let others = a.client != author;
        if a.undo && others {
            undos.insert(0, (&a.steps, Vec::new()));
        }
        for s in a.steps.iter() {
            if others {
                since.push((false, s));
            }
            if !a.undo {
                undos.iter_mut().for_each(|(_, later)| later.push(s));
                if others {
                    without.push((false, s));
                }
            }
        }
    }
    apply_over(v, body, media, &since, &without, &undos)
}

/// An undo of an agent's changes, with what was applied after it.
type Undo<'a, S> = (&'a [S], Vec<&'a S>);

/// [`apply`] for a change whose copy hadn't seen `undos` of agents' changes. When it doesn't fit
/// without what they took back, or needs it (see [`Shared::undermines`]), that comes back first: a
/// person's change counts for more than the undo, whichever the relay put first. `without` is
/// `since` without the undos. Returns the steps that brought it back, and the change's.
fn apply_over<V: Shared>(
    v: &mut V,
    body: &Value,
    media: &mut HashSet<String>,
    since: &[(bool, &V::Step)],
    without: &[(bool, &V::Step)],
    undos: &[Undo<V::Step>],
) -> Option<Brought<V::Step>> {
    let plain = apply(v, body, media, Some(since));
    if undos.is_empty() || body["undo"] == true {
        return plain.map(|done| (Vec::new(), done));
    }
    if let Some(done) = &plain {
        let needs: Vec<&V::Step> = done.iter().collect();
        if !undos.iter().any(|(u, _)| v.undermines(u, &needs)) {
            return plain.map(|done| (Vec::new(), done));
        }
        done.iter().rev().for_each(|s| v.revert_step(s));
    }
    // Sheets moved since the undo: where `without` puts things isn't where they'd be with it back.
    let apart = undos.iter().any(|(u, later)| u.iter().any(|s| v.shifts(s)) && later.iter().any(|s| v.shifts(s)));
    if !apart {
        let mut back = Vec::new();
        for (u, later) in undos {
            // Nothing is left from the one before, which was made after it.
            v.take_extra(&Value::Null);
            let later: Vec<(bool, &V::Step)> = later.iter().map(|s| (false, *s)).collect();
            // Each on its own: what someone has changed since stays as they made it.
            for s in u.iter().rev() {
                let step = v.send_step(&v.inverse(s));
                back.extend(v.take_step(&step, Some(&later)));
            }
        }
        if let Some(done) = apply(v, body, media, Some(without)) {
            return Some((back, done));
        }
        back.iter().rev().for_each(|s| v.revert_step(s));
    }
    // It can't be brought back either: as it would go without an undo in the way.
    plain.and_then(|_| apply(v, body, media, Some(since))).map(|done| (Vec::new(), done))
}

/// Adds a picture to `doc` and returns its id. While shared, the id names this copy, so two
/// copies adding pictures at once don't pick the same one.
pub fn add_media<S: Step>(
    doc: &mut Document,
    replica: Option<&Replica<S>>,
    content_type: &str,
    bytes: impl Into<std::sync::Arc<[u8]>>,
) -> String {
    let Some(r) = replica else { return doc.add_media(content_type, bytes) };
    let tag = r.tag();
    let id = (1..).map(|n| format!("new-{tag}:{n}")).find(|id| doc.media(id).is_none()).unwrap();
    doc.media.push(office_core::model::Media {
        id: id.clone(),
        content_type: content_type.to_string(),
        data: MediaData::Bytes(bytes.into()),
    });
    id
}

/// The next change made here, for the relay: `{ id, base, steps }`. `None` when there's none, or
/// while the last one sent hasn't come back.
pub fn take<V: Shared>(v: &mut V) -> Option<Value> {
    let mut r = v.replica().take()?;
    stage_outbox(v, &mut r);
    let mut out = None;
    while let Some(p) = r.pending.front_mut() {
        if p.sent.is_some() {
            break;
        }
        // Changes that stopped fitting when others' arrived are dropped here, never sent. What
        // they added to the layer's own tables stays here, so it still goes, on its own.
        if p.applied.is_none() {
            let (lost, seq, ahead) = (std::mem::take(&mut p.last), p.last_seq, std::mem::take(&mut p.ahead));
            let (under, undo, noted) = (std::mem::take(&mut p.under), p.undoes.is_some(), !p.back);
            let cuts = std::mem::take(&mut p.cuts);
            if p.extra.is_null() {
                r.pending.pop_front();
            } else {
                p.applied = Some(Vec::new());
            }
            if noted {
                r.note_lost(lost, seq, ahead, under, undo, cuts);
            }
            continue;
        }
        join_waiting(&mut r.pending);
        let Some(p) = r.pending.front_mut() else { break };
        let steps = p.applied.as_deref().unwrap_or_default();
        let steps: Vec<Value> = steps.iter().map(|s| v.send_step(s)).collect();
        r.held = still_held(&r.held, steps.iter().chain([&p.extra]));
        r.media.extend(r.held.iter().cloned());
        let media = send_media(v.doc(), &mut r.media, None);
        r.media.retain(|id| !r.held.contains(id));
        r.count += 1;
        p.id = format!("{}:{}", r.client, r.count);
        p.base = r.seq;
        let mut body = json!({ "steps": steps, "media": media, "extra": std::mem::take(&mut p.extra), "own": [p.serial, p.upto] });
        if p.undoes.is_some() {
            body["undo"] = json!(true);
        }
        if let Some(made) = p.made.filter(|made| *made < p.base) {
            body["made"] = json!(made);
        }
        let mut change = json!({ "id": p.id, "base": p.base, "steps": body });
        if let Some(was) = &p.was {
            change["was"] = was.send();
        }
        out = Some(change);
        p.sent = Some(body);
        break;
    }
    *v.replica() = Some(r);
    out
}

/// The most changes that go out as one, and the most to look through for that, by
/// [`Step::approx_bytes`], before the rest wait for the next: after a long time offline there can be
/// thousands, and joining them all would hold the page up.
const JOIN_STEPS: usize = 256;
const JOIN_BYTES: usize = 1024 * 1024;

/// Joins what waits right behind the first change into it while it only carries on in the same
/// place ([`Step::follow`]): typing on a slow connection goes as what was typed since the last
/// change came back, not a key per round trip. They're joined only when their turn comes, so
/// until then someone else's change costs only the keys it collides with.
fn join_waiting<S: Step>(pending: &mut VecDeque<Pending<S>>) {
    let mut looked = 0;
    for _ in 1..JOIN_STEPS {
        let mut both = pending.iter_mut().take(2);
        let (Some(first), Some(next)) = (both.next(), both.next()) else { break };
        // Everyone who brings a change has to bring the same one.
        let apart = |p: &Pending<S>| p.undoes.is_some() || p.back || !p.under.is_empty() || p.was.is_some();
        // One that went on its own in between has a number of its own, which this mustn't take ([`Name`]).
        if apart(first) || apart(next) || !next.extra.is_null() || next.serial != first.upto + 1 {
            break;
        }
        let (Some([into]), Some([step])) = (first.applied.as_deref_mut(), next.applied.as_deref()) else { break };
        looked += into.approx_bytes() + step.approx_bytes();
        if looked > JOIN_BYTES || !into.follow(step) {
            break;
        }
        if let Some(next) = pending.remove(1) {
            pending[0].cuts.extend(next.cuts);
            pending[0].upto = next.upto;
        }
    }
}

/// Moves the changes made here into the pending queue without sending one yet. A copy whose
/// connection is down calls this as each edit happens, so a later conflicting edit doesn't
/// take unrelated edits down with it when they finally go out one at a time.
pub fn stage<V: Shared>(v: &mut V) {
    let Some(mut r) = v.replica().take() else { return };
    stage_outbox(v, &mut r);
    *v.replica() = Some(r);
}

/// The changes made here that haven't come back from the relay, in order, for another run of Writan to
/// go on with ([`put_back`]): each `{ steps, made, own }`, with `steps` as they'd be sent. The first has
/// its `id` and `base` too, once it's out with the relay. Of one that doesn't fit any more there's only
/// what it added to the layer's tables, as in [`take`].
pub fn unsent<V: Shared>(v: &mut V) -> Value {
    let Some(mut r) = v.replica().take() else { return json!([]) };
    stage_outbox(v, &mut r);
    // The pictures go with the first. Which ones every copy has is still for `take` to note.
    let mut known = r.media.clone();
    if !r.held.is_empty() {
        let waiting: Vec<Value> = r.pending.iter().flat_map(|p| p.applied.iter().flatten()).map(|s| v.send_step(s)).collect();
        known.extend(still_held(&r.held, waiting.iter().chain(r.pending.iter().map(|p| &p.extra))));
    }
    let mut media = send_media(v.doc(), &mut known, None);
    let mut out = Vec::new();
    for p in &r.pending {
        let mut change = json!({ "made": p.made, "back": p.back, "own": [p.serial, p.upto] });
        if let Some(was) = &p.was {
            change["was"] = was.send();
        }
        change["steps"] = match (&p.sent, &p.applied) {
            (Some(sent), _) => {
                change["id"] = json!(p.id);
                change["base"] = json!(p.base);
                sent.clone()
            }
            (None, None) if p.extra.is_null() => continue,
            (None, steps) => {
                let steps: Vec<Value> = steps.iter().flatten().map(|s| v.send_step(s)).collect();
                let mut body = json!({ "steps": steps, "media": media.take(), "extra": p.extra });
                if p.undoes.is_some() {
                    body["undo"] = json!(true);
                }
                body
            }
        };
        out.push(change);
    }
    *v.replica() = Some(r);
    Value::Array(out)
}

/// The change that's out with the relay, to send it again: as [`take`] gave it, or as it is by now when more has
/// come since than copies keep to move it past. (It goes by the same id, so the relay has it once.)
pub fn out<V: Shared>(v: &mut V) -> Option<Value> {
    let mut r = v.replica().take()?;
    let missed = |base| r.recent.iter().filter(|a| a.seq > base).count();
    let far = r.pending.front().is_some_and(|p| missed(p.base) >= RECENT);
    let seq = r.seq;
    let out = r.pending.front_mut().and_then(|p| {
        let sent = p.sent.as_mut()?;
        if let Some(steps) = p.applied.as_ref().filter(|_| far) {
            sent["steps"] = steps.iter().map(|s| v.send_step(s)).collect();
            p.base = seq;
            if let Some(made) = p.made {
                sent["made"] = json!(made);
            }
        }
        let mut change = json!({ "id": p.id, "base": p.base, "steps": sent });
        if let Some(was) = &p.was {
            change["was"] = was.send();
        }
        Some(change)
    });
    *v.replica() = Some(r);
    out
}

/// Makes `changes`, another run's [`unsent`], this copy's own, when it has just applied the relay's
/// changes up to the last that run had then. Those that come next can have some of them: they're not made
/// again ([`has`]). `count` is where this run's numbers go on from, past any that one
/// used. Returns how many of the changes it took: it stops at one that doesn't fit, since those
/// after it were made on that.
pub fn put_back<V: Shared>(v: &mut V, changes: &Value, count: u64) -> usize {
    let Some(mut r) = v.replica().take() else { return 0 };
    r.go_on(count);
    let mut taken = 0;
    for change in changes.as_array().map_or(&[][..], Vec::as_slice) {
        let body = &change["steps"];
        let sent = change["id"].as_str();
        // What's out with the relay goes past what came since it was sent, as when each of that arrived.
        // Those waiting are as they were on top of it all. One that's out can have stopped fitting here
        // and still fit once it's back.
        let applied = match change["base"].as_u64() {
            Some(base) => {
                let client = r.client.clone();
                apply_sent(v, body, &mut r.media, &r.recent, usize::MAX, base, &client).map(joined)
            }
            // No other copy has its pictures yet, so they still go with it.
            None => apply(v, body, &mut r.media.clone(), Some(&[])),
        };
        if applied.is_none() && sent.is_none() {
            break;
        }
        v.follow(&body["extra"], &[], applied.as_deref().unwrap_or_default(), false);
        let was = change["was"].is_object().then(|| Name::of(change)).flatten();
        r.keep_clear(was.as_ref());
        let (serial, upto) = own_of(change).unwrap_or((r.staged + 1, r.staged + 1));
        r.staged = r.staged.max(upto);
        r.pending.push_back(Pending {
            id: sent.unwrap_or_default().to_string(),
            base: change["base"].as_u64().unwrap_or(r.seq),
            made: change["made"].as_u64(),
            sent: sent.map(|_| body.clone()),
            applied,
            back: change["back"] == true,
            was,
            upto,
            ..Pending::new(Vec::new(), body["extra"].clone(), serial, (body["undo"] == true).then(Undoes::of_another_run))
        });
        taken += 1;
    }
    *v.replica() = Some(r);
    taken
}

/// Takes `ops`, the changes that came after this copy's last one in a history that isn't followed any more, as changes of
/// this copy's that still have to go, each by the name it had. In the history that is followed some of them may have come
/// already, or come from someone else who brings them: then they aren't made twice ([`receive`]). On top of them goes what
/// was `unsent` there. Returns how many of that it took, and `count` is as in [`put_back`].
pub fn adopt<V: Shared>(v: &mut V, ops: &[Value], unsent: &Value, count: u64) -> usize {
    let Some(mut r) = v.replica().take() else { return 0 };
    r.go_on(count);
    let mut unsent = unsent.as_array().cloned().unwrap_or_default();
    // What was out may be in that history without anyone having heard it.
    let out = unsent.first().is_some_and(|c| c["id"].is_string()).then(|| {
        let mut op = unsent.remove(0);
        op["client"] = json!(r.client);
        op
    });
    let mut all = std::mem::take(&mut r.recent);
    let there = all.len();
    let mut media = r.media.clone();
    for (seq, op) in (r.seq + 1..).zip(ops.iter().chain(&out)) {
        let client = op["client"].as_str().unwrap_or("").to_string();
        let (body, base) = (&op["steps"], op["base"].as_u64().unwrap_or(0));
        let applied = apply_sent(v, body, &mut media, &all, RECENT, base, &client);
        let (back, steps) = applied.unwrap_or_default();
        v.follow(&body["extra"], &back, &steps, false);
        let steps = joined((back, steps));
        let was = Name::of(op);
        r.keep_clear(was.as_ref());
        if steps.is_empty() && body["extra"].is_null() {
            continue;
        }
        let undo = body["undo"] == true;
        r.staged += 1;
        let of = Arc::new(steps.clone());
        all.push_back(Applied { seq, client, steps: of, serial: None, undo, undoes: None });
        r.pending.push_back(Pending {
            made: Some(r.seq),
            was,
            ..Pending::new(steps, body["extra"].clone(), r.staged, undo.then(Undoes::of_another_run))
        });
    }
    all.truncate(there);
    r.recent = all;
    *v.replica() = Some(r);
    usize::from(out.is_some()) + put_back(v, &Value::Array(unsent), count)
}

/// Which of its copy's changes a change is: the first and the last ([`Pending::upto`]).
fn own_of(change: &Value) -> Option<(u64, u64)> {
    Some((change["own"][0].as_u64()?, change["own"][1].as_u64()?))
}

/// Stops sharing: the copy goes on as an ordinary document. What's kept to undo agents' changes
/// stays, and goes on with the changes made here alone ([`made_alone`]).
pub fn stop<V: Shared>(v: &mut V) {
    stage(v);
    let Some(r) = v.replica().take() else { return };
    let Some(mut trail) = v.trail().take() else { return };
    for p in r.pending {
        trail.push(None, r.seq, &Arc::new(p.applied.unwrap_or_default()), p.undoes);
    }
    trail.undoing = None;
    *v.trail() = (!trail.is_empty()).then_some(trail);
}

/// Notes steps made in a copy that isn't shared any more, so agents' changes from when it was
/// can still be undone.
pub fn made_alone<V: Shared>(v: &mut V, steps: &[V::Step]) {
    if v.replica().is_some() {
        return;
    }
    if let Some(t) = v.trail().as_mut().filter(|t| !t.is_empty()) {
        let undoes = t.undoing.clone();
        t.push(None, u64::MAX, &Arc::new(steps.to_vec()), undoes);
    }
}

/// Runs `f`, whose change takes back the agents' changes `undoes` names (or puts them on again,
/// for an undo of that): it's kept apart from the changes around it and marked with them.
pub fn undoing<V: Shared, T>(v: &mut V, undoes: Option<Undoes>, f: impl FnOnce(&mut V) -> T) -> T {
    let marks = undoes.is_some();
    if marks {
        mark(v, undoes);
    }
    let out = f(v);
    if marks {
        mark(v, None);
    }
    out
}

/// Marks the changes made from here on as `undoes`, apart from those before.
fn mark<V: Shared>(v: &mut V, undoes: Option<Undoes>) {
    stage(v);
    if let Some(t) = v.trail() {
        t.undoing = undoes;
    }
}

/// The changes from `clients`' first one numbered `from` or later up to the document as it is
/// here now, in order: whether each is one of theirs to take back, and its steps.
pub fn trail_since<V: Shared>(v: &mut V, clients: &str, from: u64) -> Vec<(bool, Arc<Vec<V::Step>>)> {
    stage(v);
    let Some(trail) = v.trail().take() else { return Vec::new() };
    let mut out = trail.since(clients, from);
    *v.trail() = Some(trail);
    if let Some(r) = v.replica().as_ref().filter(|_| !out.is_empty()) {
        for p in &r.pending {
            if let Some(steps) = p.applied.as_ref().filter(|s| !s.is_empty()) {
                out.push((p.undoes.as_ref().is_some_and(|u| u.within(clients, from)), Arc::new(steps.clone())));
            }
        }
    }
    out
}

/// Makes the steps in the outbox one pending change, to send in its turn.
fn stage_outbox<V: Shared>(v: &mut V, r: &mut Replica<V::Step>) {
    // A change to the layer's own tables (a new header) can come before any step does.
    let extra = v.send_extra();
    if r.outbox.is_empty() && extra.is_null() {
        return;
    }
    let steps = std::mem::take(&mut r.outbox);
    let undoes = v.trail().as_mut().and_then(|t| t.undoing.clone()).filter(|_| !steps.is_empty());
    r.staged += 1;
    let serial = r.staged;
    let cuts = std::mem::take(&mut r.cuts);
    r.pending.push_back(Pending { cuts, made: Some(r.seq), ..Pending::new(steps, extra, serial, undoes) });
}

/// Applies changes from the relay, each `{ seq, client, id, base, steps }`. Returns whether the
/// document changed.
///
/// What waits here goes past each of them on its own. But a copy that comes back after an hour can have thousands
/// waiting, and hear of as many, which would take minutes. Then it goes past several of the others' changes at once: every
/// copy still ends up the same, but what waits may fit where it wouldn't have, or not where it would. What's lost to a group
/// can be put back for as long as all of it is in [`RECENT`], so none is bigger than half of that.
pub fn receive<V: Shared>(v: &mut V, ops: &[Value]) -> bool {
    let Some(r) = v.replica() else { return false };
    let client = r.client.clone();
    let groups = (r.work / (r.pending.len() + 1)).max(1);
    let most = ops.len().div_ceil(groups).clamp(1, RECENT / 2);
    let brought: Vec<Name> = r.pending.iter().filter_map(|p| p.was.clone()).collect();
    // Also what this copy made, or brings, and someone else brought first.
    let known = |n: Name| n.client == client || brought.iter().any(|b| b.meets(&n));
    let apart = |op: &Value| op["client"] == *client || op["steps"]["undo"] == true || Name::of(op).is_some_and(known);
    let mut changed = false;
    for run in ops.chunk_by(|a, b| !apart(a) && !apart(b)).flat_map(|run| run.chunks(most)) {
        if let Some((last, before)) = run.split_last() {
            changed |= receive_after(v, before, last);
        }
    }
    changed
}

/// Applies `op` after `earlier`, others' changes of which none undoes an agent's.
fn receive_after<V: Shared>(v: &mut V, earlier: &[Value], op: &Value) -> bool {
    let Some(mut r) = v.replica().take() else { return false };
    let seq = op["seq"].as_u64().unwrap_or(0);
    let changed = seq > r.seq
        && {
            let client = op["client"].as_str().unwrap_or("").to_string();
            let id = op["id"].as_str().unwrap_or("");
            let mark = v.mark();
            stage_outbox(v, &mut r);
            let mut before = Vec::with_capacity(r.pending.len());
            for p in r.pending.iter_mut().rev() {
                let steps = p.applied.take();
                for s in steps.iter().flatten().rev() {
                    v.revert_step(s);
                }
                before.push(steps);
            }
            before.reverse();
            let mine = client == r.client;
            let prev = r.seq;
            // What the earlier ones did.
            let mut moved: Vec<V::Step> = Vec::new();
            for op in earlier.iter().filter(|op| op["seq"].as_u64().unwrap_or(0) > prev) {
                let (applied, tag) = arrive(v, &mut r, op);
                note_taken_along(v, &mut r, op, applied.as_ref());
                let (back, steps) = applied.as_ref().map_or((&[][..], &[][..]), |(back, steps)| (back, steps));
                v.follow(&op["steps"]["extra"], back, steps, true);
                moved.extend(back.iter().chain(steps).cloned());
                settle(v, &mut r, op, applied, tag, None, None);
            }
            // This copy's own change, back from the relay: what it held here if it doesn't apply.
            let mut back: Option<(Vec<V::Step>, u64, Vec<u64>)> = None;
            // It had stopped fitting here. If it does fit now, since what was in its way is gone, it's
            // new to what was made here meanwhile, as another copy's change is.
            let mut gone = false;
            let mut serial = None;
            let mut undoes = None;
            let mut aside = false;
            let mut under = Vec::new();
            let mut cuts = Cuts::default();
            let name = Name::of(op);
            if let Some((_, upto)) = own_of(&op["steps"]).filter(|_| mine) {
                r.staged = r.staged.max(upto);
            }
            if let Some(name) = name.as_ref().filter(|n| n.client == r.client) {
                r.staged = r.staged.max(name.own.1);
            }
            // Also past those another run sent, whose clock may have been ahead.
            if let Some(Ok(n)) = id.rsplit_once(':').filter(|_| mine).map(|(_, n)| n.parse()) {
                r.count = r.count.max(n);
            }
            // This copy sent it, or it's one of those this copy made or brings, whoever sent it.
            let is =
                |p: &Pending<V::Step>| mine && p.sent.is_some() && p.id == id || name.as_ref().is_some_and(|n| n.meets(&p.name(&r.client)));
            // Those this copy made before it were dropped when their turn came.
            let last = r.pending.iter().rposition(|p| p.was.is_none() && is(p));
            let out = r.pending.iter().enumerate();
            let out = out.filter(|(i, p)| is(p) || p.was.is_none() && last.is_some_and(|last| *i <= last));
            let out: Vec<usize> = out.map(|(i, _)| i).collect();
            let first = out.first().copied();
            // Only a part of it came: it was joined when it first went, and whoever made it came back with the first half.
            // The rest can't go any more, since everyone has to bring the same.
            let mut partly: Option<Vec<V::Step>> = None;
            // What those that are in it now were here, for what was made after them.
            let mut replaced: Vec<V::Step> = Vec::new();
            let mut tell = false;
            for (n, at) in out.into_iter().enumerate() {
                let p = r.pending.remove(at - n).expect("a pending change");
                let steps = before.remove(at - n);
                replaced.extend(steps.iter().flatten().cloned());
                // Whoever brings what someone else made hears it when it doesn't fit.
                tell |= mine || p.was.is_none();
                if name.as_ref().is_some_and(|n| n.meets(&p.name(&r.client)) && !n.holds(&p.name(&r.client))) {
                    partly.get_or_insert_default().extend(steps.clone().unwrap_or_else(|| p.last.clone()));
                }
                if let Some((all, ..)) = &mut back {
                    all.extend(steps.unwrap_or(p.last));
                    cuts.extend(p.cuts);
                    continue;
                }
                serial = Some(p.serial);
                undoes = p.undoes;
                aside = p.back;
                under = p.under;
                cuts = p.cuts;
                back = Some(match steps {
                    Some(steps) => (steps, prev, Vec::new()),
                    None => {
                        gone = true;
                        (p.last, p.last_seq, p.ahead)
                    }
                });
            }
            // One an earlier run made, which this one never had, is as new here as someone else's.
            gone |= back.is_none();
            let undo = op["steps"]["undo"] == true;
            let (applied, tag) = arrive(v, &mut r, op);
            // An undo of this copy's that's dropped doesn't take what was made here after it along,
            // and nor does a change that only brought back what one took. This is what takes it back.
            let mut dropped: Option<Vec<V::Step>> = None;
            if let (None, Some((steps, ..))) = (&applied, &back) {
                if undoes.is_some() || aside {
                    dropped = Some(if aside { Vec::new() } else { inverses(v, steps) });
                }
            }
            match (&applied, back) {
                (_, Some((_, seq, ahead))) if partly.is_some() => {
                    r.note_lost(partly.unwrap_or_default(), seq, ahead, under, undoes.is_some(), cuts);
                }
                (None, Some(_)) if aside || !tell => {}
                (None, Some((steps, seq, ahead))) => r.note_lost(steps, seq, ahead, under, undoes.is_some(), cuts),
                (Some(_), Some(_)) => r.lost_open = false,
                _ => {}
            }
            if !mine {
                note_taken_along(v, &mut r, op, applied.as_ref());
            }
            let first = first.unwrap_or(0);
            // All of it is new to what was made before those it's in place of.
            let all = |(back, steps): &Brought<V::Step>| back.iter().chain(steps).cloned().collect::<Vec<V::Step>>();
            let mut whole = if first > 0 { moved.clone() } else { Vec::new() };
            whole.extend(applied.as_ref().filter(|_| first > 0).map(all).unwrap_or_default());
            moved.extend(match &applied {
                Some((back, _)) if !gone => back.clone(),
                Some(applied) => all(applied),
                None => Vec::new(),
            });
            let (brought, own) = applied.as_ref().map_or((&[][..], &[][..]), |(back, steps)| (back, steps));
            v.follow(&op["steps"]["extra"], brought, own, true);
            let applied_now = (first > 0).then(|| own.to_vec());
            settle(v, &mut r, op, applied, tag, serial, undoes);
            // The change out with the relay goes back on past what arrived since its base. Those
            // waiting were made after it, as it was before this arrival: they go past the arrival
            // moved past those earlier changes of this copy's (`true` in `since`).
            // A change made after one that no longer fits was made on what's gone: it goes too, so
            // it can't land on something that only looks like what it changed.
            let mut earlier: Vec<V::Step> = Vec::new();
            // Which of those are still applied.
            let mut kept: Vec<bool> = Vec::new();
            // As they're applied now.
            let mut now: Vec<V::Step> = Vec::new();
            let mut lost = false;
            // The change out with the relay, when it fits again now, or what it brings back that it needs: also new to
            // those waiting.
            let mut returned: Vec<V::Step> = Vec::new();
            // What stops fitting now. It isn't in the document any more, whatever was made on it.
            let mut taken: Vec<V::Step> = Vec::new();
            let serials: Vec<u64> = r.pending.iter().map(|p| p.serial).collect();
            v.put_again(0, None, &[]);
            for (i, old) in before.into_iter().enumerate() {
                // Around once: each goes back in at the end.
                let Some(mut p) = r.pending.pop_front() else { break };
                let moved: &[V::Step] = if i < first { &whole } else { &moved };
                if first > 0 && i == first && !replaced.is_empty() {
                    let now = applied_now.as_deref().filter(|now| now.len() == replaced.len());
                    v.put_again(replaced.len(), now, &[]);
                    earlier.append(&mut replaced);
                    kept.resize(earlier.len(), false);
                }
                let mut first = None;
                // How many of its steps, once it's out with the relay, bring back what it needs.
                let mut brought = 0;
                p.applied = match &p.sent {
                // Its steps are gone (now, or when an earlier arrival undid it), but what it
                // set (a setting turned back on) still holds here: it's still to be sent, on
                // its own.
                // A change of nothing but that never depends on what was lost.
                None if old.as_ref().is_some_and(|s| s.is_empty()) => {
                    v.take_extra(&p.extra);
                    Some(Vec::new())
                }
                None if lost || old.is_none() => {
                    v.take_extra(&p.extra);
                    None
                }
                _ if lost => None,
                Some(sent) => {
                    v.put_out(true);
                    let applied = apply_sent(v, sent, &mut r.media, &r.recent, usize::MAX, p.base, &r.client);
                    v.put_out(false);
                    applied.map(|(back, steps)| {
                        brought = back.len();
                        joined((back, steps))
                    })
                }
                // Its extra too, which was undone with it (a setting turned back on, say).
                None => old.as_ref().and_then(|steps| {
                    // Or with an undo dropped before it, when it may have to be just where it was.
                    let alone = dropped.is_some() || moved.is_empty() && returned.is_empty();
                    let send = |s: &V::Step| if alone { v.send_step(s) } else { v.again(s) };
                    let body = json!({ "steps": steps.iter().map(send).collect::<Vec<_>>(), "extra": p.extra.clone(), "undo": p.undoes.is_some() });
                    let gone = dropped.as_deref().unwrap_or_default();
                    let mut past: Vec<(bool, &V::Step)> = Vec::new();
                    for (own, steps) in [(false, gone), (false, moved), (false, &returned), (true, &earlier)] {
                        for s in steps {
                            past.push((own, s));
                        }
                    }
                    if dropped.is_some() {
                        // Made after the undo that's gone: moved past taking it back, or else
                        // looked for nearby, as undo does.
                        if gone.iter().any(|s| v.shifts(s)) {
                            return None;
                        }
                        return [Some(&past[..]), None].into_iter().find_map(|past| apply(v, &body, &mut r.media, past));
                    }
                    let undone = if undo && !mine { vec![(moved, now.iter().collect())] } else { Vec::new() };
                    let (back, done) = apply_over(v, &body, &mut r.media, &past, &past[moved.len()..], &undone)?;
                    if !back.is_empty() {
                        now.extend(back.iter().cloned());
                        first = Some(back);
                    }
                    Some(done)
                }),
            };
                // Only a change that stops fitting now takes those after it along: one that had
                // stopped before was gone when they were made.
                if p.applied.is_none() {
                    if let Some(steps) = &old {
                        taken.extend(steps.iter().cloned());
                        if p.undoes.is_some() || p.back {
                            let mut undo = if p.back { Vec::new() } else { inverses(v, steps) };
                            undo.extend(dropped.take().into_iter().flatten());
                            dropped = Some(undo);
                        } else {
                            lost = true;
                            p.under = dropped.iter().flatten().filter(|s| v.shifts(s)).cloned().collect();
                        }
                        p.last = steps.clone();
                        p.last_seq = prev;
                        p.ahead = serials[..i].to_vec();
                    }
                }
                let extra = p.sent.as_ref().map_or(&p.extra, |sent| &sent["extra"]);
                let (back, steps) = p.applied.as_deref().unwrap_or_default().split_at(brought);
                v.follow(extra, first.as_deref().unwrap_or(back), steps, false);
                now.extend(p.applied.iter().flatten().cloned());
                if old.is_none() && p.sent.is_some() {
                    returned.extend(p.applied.iter().flatten().cloned());
                } else {
                    returned.extend(back.iter().cloned());
                }
                if (p.undoes.is_none() && !p.back) || p.applied.is_some() {
                    // (One without steps, such as a comment, has none to put again.)
                    if let Some(old) = old.as_ref().filter(|old| !old.is_empty()) {
                        v.put_again(
                            old.len(),
                            Some(steps).filter(|now| p.applied.is_some() && now.len() == old.len()),
                            first.as_deref().unwrap_or_default(),
                        );
                    }
                    earlier.extend(old.into_iter().flatten());
                    kept.resize(earlier.len(), p.applied.is_some());
                }
                // What it needs brought back goes first, each step a change of its own.
                for step in first.into_iter().flatten() {
                    r.staged += 1;
                    r.pending.push_back(Pending { back: true, ..Pending::new(vec![step], Value::Null, r.staged, None) });
                }
                r.pending.push_back(p);
            }
            v.put_again(0, None, &[]);
            // It's the first of what's applied now.
            let own = &now[returned.len()..];
            let arrived = moved.len();
            moved.append(&mut returned);
            // The person was in the document as it was with what's lost now.
            let gone = inverses(v, &taken);
            let through = if gone.is_empty() { None } else { Some(gone.into_iter().chain(moved.iter().cloned()).collect::<Vec<_>>()) };
            v.restore(mark, through.as_deref().unwrap_or(&moved));
            let (arrived, returned) = moved.split_at(arrived);
            if !taken.is_empty() {
                v.history_lost(&taken);
            }
            let was: Vec<V::Step> = earlier.into_iter().zip(kept).filter_map(|(s, kept)| kept.then_some(s)).collect();
            for (steps, after, was) in [(arrived, own, was.as_slice()), (returned, own, own)] {
                if !steps.is_empty() {
                    v.history_past(steps, after, was);
                }
            }
            true
        };
    *v.replica() = Some(r);
    changed
}

/// Applies a change of the relay's. Also returns which agents' changes are back with it, when it needed something an undo
/// of this copy's took.
fn arrive<V: Shared>(v: &mut V, r: &mut Replica<V::Step>, op: &Value) -> (Option<Brought<V::Step>>, Option<Undoes>) {
    let (client, base) = (op["client"].as_str().unwrap_or(""), op["base"].as_u64().unwrap_or(0));
    // What was kept to put this copy's changes past the one before isn't for this one.
    v.put_again(0, None, &[]);
    let applied = apply_sent(v, &op["steps"], &mut r.media, &r.recent, RECENT, base, client);
    if applied.as_ref().is_none_or(|(back, _)| back.is_empty()) {
        return (applied, None);
    }
    // Whoever undid the agent's changes hears that they're back.
    let own = r.recent.iter().rev().find(|a| a.seq > base && a.undo && a.client == r.client);
    let tag = own.and_then(|a| a.undoes.clone());
    if let Some(steps) = own.map(|a| a.steps.to_vec()) {
        r.lost_open = false;
        r.note_lost(steps, op["seq"].as_u64().unwrap_or(0), Vec::new(), Vec::new(), true, Cuts::default());
        r.lost_open = false;
    }
    (applied, tag)
}

/// Tells the person what of theirs someone else's change, just applied, took along ([`Shared::taken_along`]).
fn note_taken_along<V: Shared>(v: &V, r: &mut Replica<V::Step>, op: &Value, applied: Option<&Brought<V::Step>>) {
    let Some((back, steps)) = applied else { return };
    let arrived: Vec<&V::Step> = back.iter().chain(steps).collect();
    // It may have moved past changes of this copy's before it was sent, unseen when it was made.
    let made = op["steps"]["made"].as_u64().or(op["base"].as_u64()).unwrap_or(0);
    let mut taken: Option<(u64, Vec<V::Step>)> = None;
    for (i, a) in r.recent.iter().enumerate().filter(|(_, a)| a.seq > made && a.client == r.client) {
        let since: Vec<&V::Step> = r.recent.iter().skip(i + 1).flat_map(|a| a.steps.iter()).collect();
        let steps = v.taken_along(&arrived, &a.steps, &since);
        if !steps.is_empty() {
            // Told as one, as changes lost to the same one are.
            taken.get_or_insert((a.seq, Vec::new())).1.extend(steps);
        }
    }
    if let Some((first, steps)) = taken {
        r.lost_open = false;
        r.note_lost(steps, first, Vec::new(), Vec::new(), false, Cuts::default());
        r.lost_open = false;
    }
}

/// Has seen a change of the relay's, and keeps it for those that come after it. Of this copy's own, `serial` and `undoes`
/// are as they were in [`Pending`].
fn settle<V: Shared>(
    v: &mut V,
    r: &mut Replica<V::Step>,
    op: &Value,
    applied: Option<Brought<V::Step>>,
    tag: Option<Undoes>,
    serial: Option<u64>,
    undoes: Option<Undoes>,
) {
    let (seq, client) = (op["seq"].as_u64().unwrap_or(0), op["client"].as_str().unwrap_or("").to_string());
    r.seq = seq;
    let Some((back, steps)) = applied else { return };
    r.others |= client != r.client && !steps.is_empty();
    // Someone else can bring a change whoever made it couldn't send any more.
    let by = op["was"]["client"].as_str().unwrap_or(&client);
    let by = (by != r.client).then_some(by);
    let steps = Arc::new(steps);
    if let Some(t) = v.trail() {
        if !back.is_empty() {
            t.push(by, seq, &Arc::new(back.clone()), tag);
        }
        t.push(by, seq, &steps, undoes.clone());
    }
    let steps = if back.is_empty() { steps } else { Arc::new(back.into_iter().chain(steps.iter().cloned()).collect()) };
    r.recent.push_back(Applied { seq, client, steps, serial, undo: op["steps"]["undo"] == true, undoes });
    // What's still out with the relay goes past all since it was made, however long that takes.
    let needed = r.pending.iter().find(|p| p.sent.is_some()).map_or(u64::MAX, |p| p.base);
    while r.recent.len() > RECENT && r.recent.front().is_some_and(|a| a.seq <= needed) {
        r.forgotten = r.recent.pop_front().map_or(r.forgotten, |gone| gone.seq);
    }
}

/// The steps that take `steps` back.
#[inline(never)]
fn inverses<V: Shared>(v: &V, steps: &[V::Step]) -> Vec<V::Step> {
    steps.iter().rev().map(|s| v.inverse(s)).collect()
}

fn joined<S>((mut back, steps): (Vec<S>, Vec<S>)) -> Vec<S> {
    back.extend(steps);
    back
}

/// Applies a change's steps, all or none.
fn apply<V: Shared>(v: &mut V, body: &Value, media: &mut HashSet<String>, since: Option<&[(bool, &V::Step)]>) -> Option<Vec<V::Step>> {
    take_media(v.doc(), &body["media"], media);
    v.take_extra(&body["extra"]);
    let mut done = Vec::new();
    for s in body["steps"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        match v.take_step(s, since) {
            Some(step) => done.push(step),
            None => {
                for s in done.iter().rev() {
                    v.revert_step(s);
                }
                return None;
            }
        }
    }
    if body["undo"] == true {
        let others: Vec<&V::Step> = since.unwrap_or(&[]).iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect();
        if v.undermines(&done, &others) {
            for s in done.iter().rev() {
                v.revert_step(s);
            }
            return None;
        }
    }
    Some(done)
}

/// Undoes or redoes `steps` (already reversed for undo) where the document is now, which other
/// copies may have changed. What someone changed since stays, with the steps that aren't
/// [apart](Shared::apart) from it. With `whole`, each step has to find what it changes just as it
/// was, and none applies unless all do.
pub fn replay<V: Shared>(v: &mut V, steps: &[V::Step], whole: bool) -> Replayed<V::Step> {
    let mut left: Vec<&V::Step> = steps.iter().collect();
    let mut stays = false;
    loop {
        let (mut done, mut stuck) = (Vec::new(), Vec::new());
        for (i, step) in left.iter().enumerate() {
            match v.take_back(step, whole) {
                Back::Done(step) => done.push(step),
                Back::Part(step) => {
                    stays = true;
                    done.push(step);
                    if left.iter().enumerate().any(|(k, other)| k != i && !v.apart(left[i], other)) {
                        stuck.push(i);
                    }
                }
                Back::Gone => {}
                Back::Stays => stuck.push(i),
            }
        }
        if stuck.is_empty() {
            return Replayed { done, stays };
        }
        stays = true;
        done.iter().rev().for_each(|s| v.revert_step(s));
        if whole {
            return Replayed { done: Vec::new(), stays };
        }
        // Again without what's stuck, and what goes with it.
        let mut at = 0;
        while let Some(&i) = stuck.get(at) {
            let with = (0..left.len()).filter(|k| !stuck.contains(k) && !v.apart(left[i], left[*k])).collect::<Vec<_>>();
            stuck.extend(with);
            at += 1;
        }
        left = left.into_iter().enumerate().filter(|(i, _)| !stuck.contains(i)).map(|(_, s)| s).collect();
    }
}

/// Local crash-recovery op journal, independent of live collaboration's [`Replica`].
/// Records sequential edit steps since the last base snapshot so crash recovery can append tiny
/// JSON deltas instead of re-serializing the full OOXML package on every edit pause.
pub struct Journal<S> {
    outbox: Vec<S>,
    extra: Vec<Value>,
    media: HashSet<String>,
    /// Pictures the snapshot has under another name, sent again (see [`Self::resend`]).
    resent: HashSet<String>,
    invalidated: bool,
}

/// Result of draining a [`Journal`] at a recovery checkpoint.
pub enum JournalTake {
    /// Journal is inactive or recorded an un-delta-able edit: caller must take a full snapshot.
    Invalidated,
    /// No edits since the last checkpoint.
    Empty,
    /// Serialized delta payload `{ steps, media, extra }` to append to the recovery WAL.
    Delta(Value),
}

impl<S: Step> Journal<S> {
    pub fn new(doc: &Document) -> Self {
        let media = doc.media.iter().map(|m| m.id.clone()).collect();
        Self { outbox: Vec::new(), extra: Vec::new(), media, resent: HashSet::new(), invalidated: false }
    }

    /// The steps recorded since the last take.
    pub fn steps(&self) -> &[S] {
        &self.outbox
    }

    /// Has the next delta bring picture `id`, once: the snapshot names one added since the file was opened
    /// after its part.
    pub fn resend(&mut self, id: &str) {
        // A new one goes along anyway.
        if !self.resent.contains(id) && self.media.remove(id) {
            self.resent.insert(id.to_string());
        }
    }

    pub fn made(&mut self, steps: impl IntoIterator<Item = S>) {
        if self.invalidated {
            return;
        }
        for s in steps {
            if let Some(last) = self.outbox.last_mut() {
                if last.absorb(&s) {
                    continue;
                }
            }
            self.outbox.push(s);
        }
    }

    pub fn push_extra(&mut self, extra: Value) {
        if !self.invalidated {
            self.extra.push(extra);
        }
    }

    pub fn invalidate(&mut self) {
        self.invalidated = true;
        self.outbox.clear();
        self.extra.clear();
    }
}

/// The most bytes of new pictures, videos and sounds that go in a recovery delta.
pub const MOST_LOGGED: usize = 16 << 20;

/// Drains pending local recovery steps as a self-contained delta, or reports `Invalidated` if
/// any step cannot be represented in the op log so the caller falls back to a full snapshot.
pub fn journal_take<V: Shared>(v: &mut V) -> JournalTake {
    let Some(mut j) = v.journal().take() else {
        return JournalTake::Invalidated;
    };
    if j.invalidated {
        *v.journal() = Some(j);
        return JournalTake::Invalidated;
    }
    if j.outbox.is_empty() && j.extra.is_empty() {
        *v.journal() = Some(j);
        return JournalTake::Empty;
    }
    // A video's bytes would be text here, a third longer: storing the whole document is less work.
    let new = |m: &&office_core::model::Media| !j.media.contains(&m.id) && !j.resent.contains(&m.id);
    let size = |m: &office_core::model::Media| if let office_core::model::MediaData::Bytes(b) = &m.data { b.len() } else { 0 };
    if v.doc().media.iter().filter(new).map(size).sum::<usize>() > MOST_LOGGED {
        j.invalidate();
        *v.journal() = Some(j);
        return JournalTake::Invalidated;
    }
    let raw_steps = std::mem::take(&mut j.outbox);
    let mut steps = Vec::with_capacity(raw_steps.len());
    for s in &raw_steps {
        let sent = v.send_step(s);
        if sent.is_null() {
            j.invalidate();
            *v.journal() = Some(j);
            return JournalTake::Invalidated;
        }
        steps.push(sent);
    }
    let media = send_media(v.doc(), &mut j.media, Some(&j.resent));
    let extra = if j.extra.is_empty() { Value::Null } else { Value::Array(std::mem::take(&mut j.extra)) };
    *v.journal() = Some(j);
    JournalTake::Delta(json!({ "steps": steps, "media": media, "extra": extra }))
}

/// Replays one sequential recovery delta onto `v`, all or none.
/// Keeps an active [`Journal`]'s known-media set in sync and invalidates the journal if replay fails.
pub fn journal_apply<V: Shared>(v: &mut V, body: &Value) -> bool {
    let mut media: HashSet<String> = v.doc().media.iter().map(|m| m.id.clone()).collect();
    let ok = apply(v, body, &mut media, None).is_some();
    if let Some(j) = v.journal().as_mut() {
        if ok {
            j.media = media;
        } else {
            j.invalidate();
        }
    }
    ok
}

/// A short fingerprint of a value's JSON (FNV-1a), to check two copies hold the same content.
pub fn fingerprint<T: Serialize + ?Sized>(v: &T) -> String {
    let mut h = crate::Fnv::default();
    let _ = serde_json::to_writer(&mut h, v);
    format!("{:016x}", h.0)
}

/// Serializes new content for sending, with its origins sent by place in `old` where they
/// came from there (see [`office_core::model::wire`]).
pub fn send_content<O: Serialize + ?Sized, N: Serialize + ?Sized>(old: &O, new: &N) -> Value {
    let (_, origins) = office_core::model::wire::collect(|| serde_json::to_writer(std::io::sink(), old));
    office_core::model::wire::encode(&origins, || serde_json::to_value(new).unwrap_or(Value::Null))
}

/// Reads content sent by [`send_content`], taking origins from `old`, this copy's own old content.
pub fn take_content<O: Serialize + ?Sized, N: serde::de::DeserializeOwned>(old: &O, new: &Value) -> Option<N> {
    let (_, origins) = office_core::model::wire::collect(|| serde_json::to_writer(std::io::sink(), old));
    office_core::model::wire::decode(origins, || serde_json::from_value(new.clone()).ok())
}

/// View methods needed by [`TestRoom`] to simulate a relay across multiple copies in tests.
pub trait TestPeer {
    fn collab_start(&mut self, client: &str);
    fn collab_take(&mut self) -> Option<Value>;
    fn collab_receive(&mut self, op: &Value) -> bool;
    fn collab_receive_all(&mut self, ops: &[Value]) -> bool;
    fn collab_unsent(&mut self) -> Value;
    fn collab_put_back(&mut self, changes: &Value, count: u64) -> usize;
    fn collab_adopt(&mut self, ops: &[Value], unsent: &Value, count: u64) -> usize;
}

/// Copies of one shared document and an in-memory relay that orders what they send (for tests).
pub struct TestRoom<V> {
    pub views: Vec<V>,
    pub seq: u64,
    pub queue: Vec<Value>,
    /// What every copy has had, for one that starts again.
    pub had: Vec<Value>,
}

impl<V: TestPeer> TestRoom<V> {
    pub fn from_views(mut views: Vec<V>) -> Self {
        for (i, v) in views.iter_mut().enumerate() {
            v.collab_start(&format!("c{i}"));
        }
        Self { views, seq: 0, queue: Vec::new(), had: Vec::new() }
    }

    /// Copy `i` quits, and goes on as `fresh`, the document as everyone opened it. Everything it kept
    /// goes through text, as on a disk.
    pub fn restart(&mut self, i: usize, fresh: V) {
        go_on(&mut self.views[i], i, fresh, &self.had, self.seq);
    }

    pub fn send(&mut self, i: usize) {
        while let Some(op) = self.views[i].collab_take() {
            self.seq += 1;
            let op = json!({ "seq": self.seq, "client": format!("c{i}"), "id": op["id"], "base": op["base"], "steps": op["steps"] });
            // The relay would take it for one it has.
            let twice = self.had.iter().chain(&self.queue).find(|o| Name::of(o).unwrap().meets(&Name::of(&op).unwrap()));
            assert!(twice.is_none(), "{op} has a number of {}", twice.unwrap());
            self.queue.push(op);
        }
    }

    pub fn deliver(&mut self) {
        for op in std::mem::take(&mut self.queue) {
            for v in &mut self.views {
                v.collab_receive(&op);
            }
            self.had.push(op);
        }
    }

    pub fn reorder(&mut self) {
        if let Some(last) = self.queue.pop() {
            self.queue.insert(0, last);
        }
        let first = self.seq + 1 - self.queue.len() as u64;
        for (n, op) in self.queue.iter_mut().enumerate() {
            op["seq"] = json!(first + n as u64);
        }
    }

    pub fn sync(&mut self) {
        loop {
            self.deliver();
            for i in 0..self.views.len() {
                self.send(i);
            }
            if self.queue.is_empty() {
                break;
            }
        }
    }
}

/// `was`, copy `i` of a document of which it `had` those changes, quits, and `fresh` takes its place.
/// `seq` only goes up, so no id comes twice.
pub fn go_on<V: TestPeer>(was: &mut V, i: usize, mut fresh: V, had: &[Value], seq: u64) {
    let unsent = was.collab_unsent().to_string();
    let unsent: Value = serde_json::from_str(&unsent).unwrap();
    fresh.collab_start(&format!("c{i}"));
    for op in had {
        fresh.collab_receive(op);
    }
    let taken = fresh.collab_put_back(&unsent, 1000 * (seq + 1));
    assert_eq!(taken, unsent.as_array().unwrap().len(), "copy {i} lost changes: {unsent}");
    *was = fresh;
}

/// Copy `i` crashed: `fresh` once it has the changes it `had`, with what was unsent as it was `noted` a
/// while before. `run` counts its crashes.
pub fn after_crash<V: TestPeer>(mut fresh: V, i: usize, had: &[Value], noted: &(usize, Value), run: u64) -> V {
    fresh.collab_start(&format!("c{i}"));
    for op in &had[..noted.0] {
        fresh.collab_receive(op);
    }
    // Another run's numbers are lower, as its time is.
    fresh.collab_put_back(&noted.1, 1_000_000 * run);
    fresh.collab_receive_all(&had[noted.0..]);
    fresh
}

/// A relay with a clock of its own and a connection to each copy that takes time, for tests of
/// what a slow connection does. Milliseconds. Copy 0 is the host's.
pub struct TestNet {
    pub now: f64,
    /// How long a message takes between each copy and the relay, one way.
    one_way: Vec<f64>,
    /// On the way to the relay: when it gets there, whose it is, and the change.
    up: VecDeque<(f64, usize, Value)>,
    /// On the way to a copy.
    down: Vec<VecDeque<(f64, Value)>>,
    /// How many changes each copy sent.
    pub sent: Vec<usize>,
    /// What each copy has had, for one that starts again.
    pub had: Vec<Vec<Value>>,
    /// A copy that isn't connected: what it makes waits.
    away: Option<usize>,
    /// How often one crashed.
    runs: u64,
}

impl TestNet {
    pub fn new(one_way: &[f64]) -> TestNet {
        let n = one_way.len();
        TestNet {
            now: 0.0,
            one_way: one_way.to_vec(),
            up: VecDeque::new(),
            down: vec![VecDeque::new(); n],
            sent: vec![0; n],
            had: vec![Vec::new(); n],
            away: None,
            runs: 0,
        }
    }

    /// The random rounds a test goes through: `usual` of them, or `ROUNDS` from `FIRST` on, to look
    /// for rare cases in parts that run at once.
    pub fn rounds(usual: u32) -> std::ops::Range<u32> {
        let set = |name| std::env::var(name).ok().and_then(|n| n.parse::<u32>().ok());
        let first = set("FIRST").unwrap_or(0);
        first..first + set("ROUNDS").unwrap_or(usual)
    }

    /// Sends what copy `i` has to send, as the page does after each edit and each arrival.
    pub fn flush<V: TestPeer + Shared>(&mut self, room: &mut TestRoom<V>, i: usize) {
        if self.away == Some(i) {
            return stage(&mut room.views[i]);
        }
        while let Some(op) = room.views[i].collab_take() {
            self.sent[i] += 1;
            let at = self.now + self.one_way[i];
            let place = self.up.iter().take_while(|u| u.0 <= at).count();
            self.up.insert(place, (at, i, op));
        }
    }

    /// Runs until `t`.
    pub fn until<V: TestPeer + Shared>(&mut self, room: &mut TestRoom<V>, t: f64) {
        loop {
            let up = self.up.front().map(|u| u.0);
            let here = self.down.iter().enumerate().filter(|(i, _)| self.away != Some(*i));
            let down = here.filter_map(|(i, q)| Some((q.front()?.0, i))).min_by(|a, b| a.0.total_cmp(&b.0));
            match (up, down) {
                (Some(at), d) if at <= t && d.is_none_or(|d| at <= d.0) => {
                    self.now = at;
                    let Some((_, from, op)) = self.up.pop_front() else { break };
                    room.seq += 1;
                    let op =
                        json!({ "seq": room.seq, "client": format!("c{from}"), "id": op["id"], "base": op["base"], "steps": op["steps"] });
                    for (i, q) in self.down.iter_mut().enumerate() {
                        q.push_back((at + self.one_way[i], op.clone()));
                    }
                }
                (_, Some((at, i))) if at <= t => {
                    self.now = at;
                    let Some((_, op)) = self.down[i].pop_front() else { break };
                    room.views[i].collab_receive(&op);
                    self.had[i].push(op);
                    self.flush(room, i);
                }
                _ => break,
            }
        }
        self.now = self.now.max(t);
    }

    /// Copy `i` quits, and goes on as `fresh`, the document as everyone opened it. What's on its way still
    /// gets there.
    pub fn restart<V: TestPeer + Shared>(&mut self, room: &mut TestRoom<V>, i: usize, fresh: V) {
        go_on(&mut room.views[i], i, fresh, &self.had[i], room.seq);
    }

    /// What copy `i` writes to its disk now and then: what's unsent, and on how many changes.
    pub fn note<V: TestPeer + Shared>(&self, room: &mut TestRoom<V>, i: usize) -> (usize, Value) {
        (self.had[i].len(), room.views[i].collab_unsent())
    }

    /// Copy `i` crashes. What it heard is all on its disk, but what's unsent is as it was `noted`. It goes
    /// on as `fresh`, not connected until [`Self::back`].
    pub fn crash<V: TestPeer + Shared>(&mut self, room: &mut TestRoom<V>, i: usize, fresh: V, noted: &(usize, Value)) {
        self.runs += 1;
        room.views[i] = after_crash(fresh, i, &self.had[i], noted, self.runs);
        self.away = Some(i);
    }

    /// Copy `i` loses its connection. What it makes waits until [`Self::back`].
    pub fn leave(&mut self, i: usize) {
        self.away = Some(i);
    }

    /// It's connected again: first it hears all the relay has at once, with what it sent before.
    pub fn back<V: TestPeer + Shared>(&mut self, room: &mut TestRoom<V>, i: usize) {
        while self.up.iter().any(|u| u.1 == i) {
            self.until(room, self.now + 1.0);
        }
        let ops: Vec<Value> = self.down[i].drain(..).map(|(_, op)| op).collect();
        // As after a long time every other time.
        if let Some(r) = room.views[i].replica() {
            r.set_work(if ops.len().is_multiple_of(2) { 0 } else { ONE_BY_ONE });
        }
        room.views[i].collab_receive_all(&ops);
        self.had[i].extend(ops);
        self.away = None;
        self.flush(room, i);
    }

    /// Runs until nothing is on its way, and returns how long that took.
    pub fn settle<V: TestPeer + Shared>(&mut self, room: &mut TestRoom<V>) -> f64 {
        let start = self.now;
        (0..room.views.len()).for_each(|i| self.flush(room, i));
        while !self.up.is_empty() || self.down.iter().any(|q| !q.is_empty()) {
            self.until(room, self.now + 1.0);
        }
        self.now - start
    }
}

/// Copies of one shared document whose relay is lost to some of them, who go on with another: two histories,
/// until those of the first come to the second and bring what it doesn't have.
pub struct TestSplit<V> {
    pub views: Vec<V>,
    /// What each relay has taken.
    pub lines: Vec<Vec<Value>>,
    /// Which relay each copy follows, and how much of it that has heard.
    pub on: Vec<usize>,
    pub got: Vec<usize>,
    /// On the way to the relay.
    up: Vec<Option<Value>>,
    /// What each has in its file of unsent changes, which can be from a while ago, and on how many of its relay's.
    noted: Vec<(usize, Value)>,
    /// How often one quit, and the changes that didn't fit and were gone then.
    runs: u64,
    pub told: Vec<String>,
}

/// Below this number.
pub type TestDice<'a> = &'a mut dyn FnMut(u32) -> u32;

impl<V: TestPeer + Shared> TestSplit<V> {
    /// Three to five copies of `fresh` split somewhere in between, and both sides go on, each with `edit`. Then those of
    /// the first come to the second in some order, and `came` hears which just did.
    pub fn story(
        next: TestDice,
        fresh: impl Fn() -> V,
        mut edit: impl FnMut(&mut V, usize, TestDice),
        mut came: impl FnMut(&mut Self, usize),
    ) -> Self {
        let n = 3 + next(3) as usize;
        // In some, copies quit in the middle of it all and go on where they were, or crash and go on from what's on disk.
        let (quits, crashes) = (next(2) == 0, next(3) == 0);
        let mut room = TestSplit::new((0..n).map(|_| fresh()).collect());
        let mut some = |room: &mut Self, steps: u32, next: TestDice| {
            for _ in 0..steps {
                let i = next(n as u32) as usize;
                if quits && next(12) == 0 {
                    room.quit(i, fresh());
                }
                if crashes && next(4) == 0 {
                    room.note(i);
                }
                if crashes && next(16) == 0 {
                    room.crash(i, fresh());
                }
                match next(6) {
                    0 | 1 => edit(&mut room.views[i], i, next),
                    2 => room.send(i),
                    3 => room.arrive(i),
                    4 => _ = room.hear(i, 1),
                    _ => _ = room.hear(i, 1 + next(8) as usize),
                }
            }
        };
        let steps = 20 + next(40);
        some(&mut room, steps, next);
        // The first is the holder that's lost.
        let gone = 1 + next(n as u32 / 2) as usize;
        room.split(&(gone..n).collect::<Vec<_>>());
        let steps = 20 + next(100);
        some(&mut room, steps, next);
        let mut order: Vec<usize> = (0..gone).collect();
        for k in (1..gone).rev() {
            order.swap(k, next(k as u32 + 1) as usize);
        }
        for i in order {
            room.over(i, fresh(), next(4) as usize);
            came(&mut room, i);
            let steps = next(30);
            some(&mut room, steps, next);
        }
        room.settle();
        room
    }

    pub fn new(mut views: Vec<V>) -> Self {
        let n = views.len();
        for (i, v) in views.iter_mut().enumerate() {
            v.collab_start(&format!("c{i}"));
        }
        TestSplit {
            views,
            lines: vec![Vec::new()],
            on: vec![0; n],
            got: vec![0; n],
            up: vec![None; n],
            noted: vec![(0, json!([])); n],
            runs: 0,
            told: Vec::new(),
        }
    }

    pub fn send(&mut self, i: usize) {
        if self.up[i].is_none() {
            self.up[i] = self.views[i].collab_take();
        }
    }

    /// What copy `i` sent gets to its relay, which never takes a change again of which it has any.
    pub fn arrive(&mut self, i: usize) {
        let Some(mut op) = self.up[i].take() else { return };
        let line = &mut self.lines[self.on[i]];
        op["seq"] = json!(line.len() + 1);
        op["client"] = json!(format!("c{i}"));
        let name = Name::of(&op).unwrap();
        if !line.iter().any(|o| Name::of(o).unwrap().meets(&name)) {
            line.push(op);
        }
    }

    /// Copy `i` hears the next changes of its relay, `most` of them at once.
    pub fn hear(&mut self, i: usize, most: usize) -> bool {
        let ops = &self.lines[self.on[i]][self.got[i]..];
        let ops = &ops[..most.min(ops.len())];
        self.got[i] += ops.len();
        // As after a long time every other time.
        if let Some(r) = self.views[i].replica().as_mut() {
            r.set_work(if ops.len().is_multiple_of(2) { 0 } else { ONE_BY_ONE });
        }
        match ops {
            [] => return false,
            [op] => self.views[i].collab_receive(op),
            _ => self.views[i].collab_receive_all(ops),
        };
        true
    }

    /// The copies of `side` go on with another relay, which has what any of them heard.
    pub fn split(&mut self, side: &[usize]) {
        let most = side.iter().map(|i| self.got[*i]).max().unwrap();
        self.lines.push(self.lines[0][..most].to_vec());
        for &i in side {
            self.on[i] = 1;
            // Whether it got to the old one or not, nobody here heard it.
            self.up[i] = None;
            self.resend(i);
        }
    }

    fn resend(&mut self, i: usize) {
        if self.views[i].collab_unsent()[0]["id"].is_string() {
            self.up[i] = out(&mut self.views[i]);
        }
    }

    /// Copy `i` of the first relay comes to the second. It starts over from what both have (or `back` changes
    /// before that), as `fresh`, the document as everyone opened it.
    pub fn over(&mut self, i: usize, mut fresh: V, back: usize) {
        let had = &self.lines[0][..self.got[i]];
        let both = had.iter().zip(&self.lines[1]).take_while(|(a, b)| a == b).count();
        self.on[i] = 1;
        self.up[i] = None;
        if both == had.len() {
            self.note(i);
            return self.resend(i);
        }
        let from = both.saturating_sub(back);
        let unsent = self.views[i].collab_unsent();
        fresh.collab_start(&format!("c{i}"));
        for op in &had[..from] {
            fresh.collab_receive(op);
        }
        self.runs += 1;
        fresh.collab_adopt(&had[from..], &unsent, 1000 * (self.runs + 1));
        self.views[i] = fresh;
        self.got[i] = from;
        // Its file has what it brings before its log goes back.
        self.note(i);
    }

    /// Copy `i` writes down what's unsent.
    pub fn note(&mut self, i: usize) {
        self.noted[i] = (self.got[i], self.views[i].collab_unsent());
    }

    /// Copy `i` crashes and goes on as `fresh`, the document as everyone opened it. All it heard is in its log, but what's
    /// unsent is as it was when it last wrote that down.
    pub fn crash(&mut self, i: usize, mut fresh: V) {
        self.runs += 1;
        self.forget(i);
        let had = &self.lines[self.on[i]][..self.got[i]];
        let (upto, unsent) = &self.noted[i];
        fresh.collab_start(&format!("c{i}"));
        fresh.collab_receive_all(&had[..*upto]);
        fresh.collab_put_back(unsent, 1000 * (self.runs + 1));
        fresh.collab_receive_all(&had[*upto..]);
        self.views[i] = fresh;
        self.up[i] = None;
        self.resend(i);
    }

    /// What didn't fit in copy `i` was told, or would have been in its turn.
    fn forget(&mut self, i: usize) {
        let r = self.views[i].replica().as_ref().unwrap();
        let unfit = r.lost.iter().map(|l| &l.steps).chain(r.pending.iter().filter(|p| p.applied.is_none()).map(|p| &p.last));
        let unfit: Vec<V::Step> = unfit.flatten().cloned().collect();
        self.told.extend(unfit.iter().map(|s| self.views[i].send_step(s).to_string()));
    }

    /// Copy `i` quits, also while it brings changes, and goes on as `fresh`, the document as everyone opened it.
    pub fn quit(&mut self, i: usize, fresh: V) {
        self.runs += 1;
        self.forget(i);
        let had = &self.lines[self.on[i]][..self.got[i]];
        go_on(&mut self.views[i], i, fresh, had, self.runs);
        self.up[i] = None;
        self.resend(i);
    }

    /// Until everyone has everything.
    pub fn settle(&mut self) {
        loop {
            let mut any = false;
            for i in 0..self.views.len() {
                any |= self.hear(i, usize::MAX);
                self.send(i);
                any |= self.up[i].is_some();
                self.arrive(i);
            }
            if !any {
                return;
            }
        }
    }
}

/// Tells a part from the others with the same size.
fn digest(bytes: &[u8]) -> String {
    let mut hash = std::hash::DefaultHasher::new();
    std::hash::Hasher::write(&mut hash, bytes);
    format!("{:016x}", std::hash::Hasher::finish(&hash))
}

/// The pictures `held` that nothing of what's `sent` shows.
fn still_held<'a>(held: &HashSet<String>, sent: impl Iterator<Item = &'a Value>) -> HashSet<String> {
    if held.is_empty() {
        return HashSet::new();
    }
    let sent: Vec<String> = sent.map(Value::to_string).collect();
    held.iter().filter(|id| !sent.iter().any(|s| s.contains(*id))).cloned().collect()
}

/// `there` are the ones the document this is for has, under another name: a big one only says which it is.
fn send_media(doc: &Document, known: &mut HashSet<String>, there: Option<&HashSet<String>>) -> Value {
    let mut out = Vec::new();
    for m in &doc.media {
        if known.contains(&m.id) {
            continue;
        }
        // Every copy has the file's own pictures, and gets the parts that changes add with those.
        if matches!(m.data, MediaData::InPackage) {
            out.push(json!({ "id": m.id, "type": m.content_type }));
        } else if let Ok(bytes) = doc.media_bytes(&m.id) {
            if bytes.len() > MOST_LOGGED && there.is_some_and(|t| t.contains(&m.id)) {
                out.push(json!({ "id": m.id, "type": m.content_type, "size": bytes.len(), "digest": digest(&bytes) }));
                known.insert(m.id.clone());
                continue;
            }
            out.push(json!({ "id": m.id, "type": m.content_type, "bytes": base64(&bytes) }));
        }
        known.insert(m.id.clone());
    }
    Value::Array(out)
}

fn take_media(doc: &mut Document, sent: &Value, known: &mut HashSet<String>) {
    for m in sent.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let (Some(id), Some(kind)) = (m["id"].as_str(), m["type"].as_str()) else { continue };
        if doc.media(id).is_some() {
            known.insert(id.to_string());
            continue;
        }
        let named = m["digest"].as_str().zip(m["size"].as_u64());
        let data = match m["bytes"].as_str() {
            _ if named.is_some() => {
                let is = |b: &std::sync::Arc<[u8]>| named.is_some_and(|(d, size)| b.len() as u64 == size && digest(b) == d);
                let pkg = doc.package.as_ref();
                let alike = pkg
                    .into_iter()
                    .flat_map(|p| p.part_names().filter(|n| p.content_type(n) == Some(kind)).filter_map(|n| p.part_arc(n).ok()));
                alike.into_iter().find(is).map(MediaData::Bytes)
            }
            Some(bytes) => unbase64(bytes).map(|b| MediaData::Bytes(b.into())),
            // Its part can still be on its way, in this change or one after it.
            None => Some(MediaData::InPackage),
        };
        let Some(data) = data else { continue };
        known.insert(id.to_string());
        doc.media.push(office_core::model::Media { id: id.to_string(), content_type: kind.to_string(), data });
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut table = [255u8; 256];
    for (i, &c) in B64.iter().enumerate() {
        table[c as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut n, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|&c| c != b'=') {
        let v = table[c as usize];
        if v == 255 {
            return None;
        }
        let v = v as u32;
        n = n << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for len in 0..10 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(unbase64(&base64(&bytes)).unwrap(), bytes);
        }
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
    }
}
