//! Keeps a shared document's session on disk while it's shared (`store.rs`), and holds back what
//! the relay sends until what it rests on is there. So whatever any copy has seen counted as
//! taken survives a power cut.
//!
//! Every record has a number, and whatever the relay answers waits for the last one there is by
//! then, in order: a change for itself, and a caret, a newcomer's welcome or a goodbye for the
//! changes before it. The store's thread says when a record is on disk, and `server.rs` then
//! sends what waited for it. Nothing here waits, so nothing does with the relay's lock held.
//!
//! **Sharing never depends on the disk.** When it's full, fails, or takes longer than [`LIMIT`],
//! everything waiting goes out, the file goes away, and sharing goes on without one, as it did
//! before there were any. The host's page hears `unkept`, with why. It shows nothing yet, since no
//! session can be resumed yet either.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::value::RawValue;

use super::relay::Outgoing;
use super::store::{Op, Record, Store, StoreError};

/// The longest anything waits for the disk. The slowest sync measured on a busy one took 0.6 s,
/// and a host that stops waits 3 s for the relay (`QUIET` in `session.ts`).
pub const LIMIT: Duration = Duration::from_secs(2);

/// Who hears that a record is on disk, or isn't: see [`Store::append`].
pub type Done = Box<dyn FnOnce(Result<(), StoreError>) + Send>;

enum Phase {
    /// The file is being made. These go in it then, each with its number.
    Opening(Vec<(u64, Record)>),
    Keeping(Store),
    /// There's none any more.
    Off,
}

struct Waiting {
    /// Goes out once this record is on disk.
    record: u64,
    since: Instant,
    out: Vec<Outgoing>,
}

/// One session's file, and what waits for it.
pub struct Keeper {
    phase: Phase,
    /// The name of the changes so far (`store::chain`), and how many there are.
    h: String,
    entries: usize,
    /// The numbers of the last record, and of the last that's on disk. The head is 1.
    last: u64,
    kept: u64,
    waiting: VecDeque<Waiting>,
    /// Someone looks now and then whether what's waiting has waited too long.
    pub watched: bool,
}

impl Keeper {
    /// For a session whose file is being made, until [`Keeper::opened`].
    pub fn new(epoch: String) -> Keeper {
        Keeper {
            phase: Phase::Opening(Vec::new()),
            h: epoch,
            entries: 0,
            last: 1,
            kept: 0,
            waiting: VecDeque::new(),
            watched: false,
        }
    }

    /// How many of the session's changes it has.
    pub fn entries(&self) -> usize {
        self.entries
    }

    pub fn is_off(&self) -> bool {
        matches!(self.phase, Phase::Off)
    }

    pub fn is_opening(&self) -> bool {
        matches!(self.phase, Phase::Opening(_))
    }

    /// The file is there, with its head. `done` makes what hears of a record, from its number.
    pub fn opened(&mut self, store: Store, done: impl Fn(u64) -> Done) -> Result<(), StoreError> {
        let Phase::Opening(early) = std::mem::replace(&mut self.phase, Phase::Off) else {
            return Ok(());
        };
        let added = early
            .into_iter()
            .try_for_each(|(n, record)| store.append(&record, done(n)));
        self.phase = Phase::Keeping(store);
        added
    }

    /// Adds the relay's next change.
    pub fn change(
        &mut self,
        entry: &RawValue,
        done: impl Fn(u64) -> Done,
    ) -> Result<(), StoreError> {
        self.entries += 1;
        if self.is_off() {
            return Ok(());
        }
        let op = Op::after(&self.h, entry.get()).ok_or(StoreError::OutOfOrder)?;
        self.h = op.h().to_owned();
        self.add(Record::Op(op), done)
    }

    pub fn add(&mut self, record: Record, done: impl Fn(u64) -> Done) -> Result<(), StoreError> {
        let n = self.last + 1;
        match &mut self.phase {
            Phase::Opening(early) => early.push((n, record)),
            Phase::Keeping(store) => store.append(&record, done(n))?,
            Phase::Off => return Ok(()),
        }
        self.last = n;
        Ok(())
    }

    /// What of `out` may go now: all of it, or nothing until the last record is on disk.
    pub fn pass(&mut self, out: Vec<Outgoing>) -> Vec<Outgoing> {
        if out.is_empty() || self.is_off() || (self.kept == self.last && self.waiting.is_empty()) {
            return out;
        }
        self.waiting.push_back(Waiting {
            record: self.last,
            since: Instant::now(),
            out,
        });
        Vec::new()
    }

    /// Record `n` is on disk, and so are those before it. Returns what waited for them.
    pub fn kept(&mut self, n: u64) -> Vec<Outgoing> {
        self.kept = self.kept.max(n);
        let ready = self.waiting.iter().take_while(|w| w.record <= self.kept);
        let ready = ready.count();
        self.waiting.drain(..ready).flat_map(|w| w.out).collect()
    }

    /// How long the first has waited, if anything waits.
    pub fn waited(&self) -> Option<Duration> {
        self.waiting.front().map(|w| w.since.elapsed())
    }

    /// Goes on without a file: returns the one there was, and everything that waited.
    pub fn give_up(&mut self) -> (Option<Store>, Vec<Outgoing>) {
        let store = match std::mem::replace(&mut self.phase, Phase::Off) {
            Phase::Keeping(store) => Some(store),
            Phase::Opening(_) | Phase::Off => None,
        };
        (store, self.waiting.drain(..).flat_map(|w| w.out).collect())
    }
}

/// What still goes out of what waited when the session ends. Not the changes: neither the host nor
/// the one who made them has heard they were taken, so that copy is told they didn't arrive,
/// which is right, since they aren't in the host's file.
pub fn after_the_end(waited: Vec<Outgoing>) -> Vec<Outgoing> {
    let is_change =
        |o: &Outgoing| matches!(o, Outgoing::Send(_, text) if text.starts_with(r#"{"t":"op","#));
    waited.into_iter().filter(|o| !is_change(o)).collect()
}

/// Why there's no file any more, for the host's page.
pub fn why(e: &StoreError) -> &'static str {
    match e {
        StoreError::Full => "full",
        StoreError::TooBig => "big",
        StoreError::Slow => "slow",
        _ => "failed",
    }
}

/// Threads making or removing a file. Few: each ends with that.
static BUSY: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Does what waits for the disk on a thread of its own, which a disk that's stuck may keep.
pub fn spawn(job: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().name("collab-files".into());
    let mut busy = BUSY.lock().unwrap();
    busy.retain(|t| !t.is_finished());
    // Without a thread a file is never made, which counts as slow, or stays until the next launch.
    busy.extend(thread.spawn(job));
}

/// Takes a session's file away, if it had one.
pub fn remove(store: Option<Store>) {
    if let Some(store) = store {
        let closing = store.end();
        spawn(move || drop(closing.delete()));
    }
}

/// Before quitting: waits a moment for files to be gone. What isn't goes at the next launch
/// (`store::clear_left`).
pub fn settle(within: Duration) {
    let until = Instant::now() + within;
    let busy = std::mem::take(&mut *BUSY.lock().unwrap());
    while !busy.iter().all(JoinHandle::is_finished) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}
