//! Keeps a shared document's session on disk while it's shared (`store.rs`), and holds back what
//! the relay sends until what it rests on is there. So whatever any copy has seen counted as
//! taken survives a power cut.
//!
//! Every record has a number, and whatever the relay answers waits for the last one there is by
//! then, in order: a change for itself, and a caret, a newcomer's welcome or a goodbye for the
//! changes before it. The store's thread says when a record is on disk, and `server.rs` then
//! sends what waited for it. Nothing here waits, so nothing does with the relay's lock held.
//!
//! **Sharing never depends on the disk.** When it's full, fails, takes longer than [`LIMIT`], or
//! more than [`MOST`] waits for it, everything waiting goes out, the file goes away, and sharing goes on without one, as it did
//! before there were any. The host's page hears `unkept`, with why, and says so, since the session
//! then ends with Writan. A new file is tried every [`AGAIN`], which nothing waits for until it has
//! caught up. The page hears `kept` then.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::relay::{ConnId, Outgoing, MAX_FRAME};
use super::store::{Op, Record, Store, StoreError};

/// The longest anything waits for the disk. The slowest sync measured on a busy one took 0.6 s,
/// and a host that stops waits 3 s for the relay (`QUIET` in `session.ts`).
pub const LIMIT: Duration = Duration::from_secs(2);

/// How long after a file failed the next is tried.
pub const AGAIN: Duration = Duration::from_secs(30);

/// The most that waits, for all of a session's connections together. More counts as too slow.
pub const MOST: usize = 2 * MAX_FRAME;

/// Who hears that a record is on disk, or isn't: see [`Store::append`].
pub type Done = Box<dyn FnOnce(Result<(), StoreError>) + Send>;

enum Phase {
    /// The file is being made. These go in it then, each with its number.
    Opening(Vec<(u64, Record)>),
    Keeping(Store),
    /// There's none any more.
    Off,
    /// The same, and another is being made.
    Again,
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
    /// How many of the session's changes it has.
    changes: usize,
    /// The numbers of the last record, and of the last that's on disk. The head is 1.
    last: u64,
    kept: u64,
    waiting: VecDeque<Waiting>,
    /// How many bytes wait.
    bytes: usize,
    /// The file is behind: it's one made later, and nothing waits for it yet.
    behind: bool,
    /// Someone looks now and then whether what's waiting has waited too long.
    pub watched: bool,
}

impl Keeper {
    /// For a session whose file is being made, until [`Keeper::opened`].
    pub fn new() -> Keeper {
        Keeper {
            phase: Phase::Opening(Vec::new()),
            changes: 0,
            last: 1,
            kept: 0,
            waiting: VecDeque::new(),
            bytes: 0,
            behind: false,
            watched: false,
        }
    }

    /// For a session that goes on from its file, which has that many changes.
    pub fn resumed(store: Store, changes: usize) -> Keeper {
        Keeper {
            phase: Phase::Keeping(store),
            changes,
            kept: 1,
            ..Keeper::new()
        }
    }

    /// Another file is about to be made, after one failed. False when there's no need to.
    pub fn again(&mut self) -> bool {
        let off = matches!(self.phase, Phase::Off);
        if off {
            self.phase = Phase::Again;
        }
        off
    }

    pub fn is_again(&self) -> bool {
        matches!(self.phase, Phase::Again)
    }

    /// That file is there, with its head. Everything else still has to go in.
    pub fn catch_up(&mut self, store: Store) {
        *self = Keeper {
            behind: true,
            watched: self.watched,
            ..Keeper::resumed(store, 0)
        };
    }

    /// Whether the file has just caught up, so that what goes out waits for it again.
    pub fn caught_up(&mut self) -> bool {
        self.behind && self.kept == self.last && std::mem::replace(&mut self.behind, false)
    }

    /// How many of the session's changes it has.
    pub fn changes(&self) -> usize {
        self.changes
    }

    pub fn is_off(&self) -> bool {
        matches!(self.phase, Phase::Off | Phase::Again)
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
    pub fn change(&mut self, op: Op, done: impl Fn(u64) -> Done) -> Result<(), StoreError> {
        self.changes += 1;
        self.add(Record::Op(op), done)
    }

    pub fn add(&mut self, record: Record, done: impl Fn(u64) -> Done) -> Result<(), StoreError> {
        let n = self.last + 1;
        match &mut self.phase {
            Phase::Opening(early) => early.push((n, record)),
            Phase::Keeping(store) => store.append(&record, done(n))?,
            Phase::Off | Phase::Again => return Ok(()),
        }
        self.last = n;
        Ok(())
    }

    /// What of `out` may go now: all of it, or nothing until the last record is on disk.
    pub fn pass(&mut self, out: Vec<Outgoing>) -> Vec<Outgoing> {
        if out.is_empty()
            || self.is_off()
            || self.behind
            || (self.kept == self.last && self.waiting.is_empty())
        {
            return out;
        }
        // What waited for a connection that's closing now, as for one that came back on another,
        // isn't any use to it. A hello after it has all of that.
        for o in &out {
            if let Outgoing::Close(conn) = o {
                self.forget(*conn);
            }
        }
        self.bytes += out.iter().map(size).sum::<usize>();
        self.waiting.push_back(Waiting {
            record: self.last,
            since: Instant::now(),
            out,
        });
        Vec::new()
    }

    /// Drops what waits for a connection that's gone.
    pub fn forget(&mut self, conn: ConnId) {
        for w in &mut self.waiting {
            w.out.retain(|o| match o {
                Outgoing::Send(c, _) | Outgoing::SendBinary(c, _) => *c != conn,
                Outgoing::Close(_) | Outgoing::Note(_) => true,
            });
        }
        // What's left of it with nobody to hear it hasn't waited too long for anyone.
        self.waiting.retain(|w| !w.out.is_empty());
        self.count();
    }

    fn count(&mut self) {
        self.bytes = self.waiting.iter().flat_map(|w| &w.out).map(size).sum();
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The connections something waits for.
    #[cfg(test)]
    pub fn waits_for(&self) -> std::collections::BTreeSet<ConnId> {
        let all = self.waiting.iter().flat_map(|w| &w.out);
        all.filter_map(|o| match o {
            Outgoing::Send(c, _) | Outgoing::SendBinary(c, _) => Some(*c),
            Outgoing::Close(_) | Outgoing::Note(_) => None,
        })
        .collect()
    }

    /// Record `n` is on disk, and so are those before it. Returns what waited for them.
    pub fn kept(&mut self, n: u64) -> Vec<Outgoing> {
        self.kept = self.kept.max(n);
        let ready = self.waiting.iter().take_while(|w| w.record <= self.kept);
        let ready = ready.count();
        let ready: Vec<_> = self.waiting.drain(..ready).flat_map(|w| w.out).collect();
        self.bytes -= ready.iter().map(size).sum::<usize>();
        ready
    }

    /// How long the first has waited, if anything waits.
    pub fn waited(&self) -> Option<Duration> {
        self.waiting.front().map(|w| w.since.elapsed())
    }

    /// Goes on without a file: returns the one there was, and everything that waited.
    pub fn give_up(&mut self) -> (Option<Store>, Vec<Outgoing>) {
        let store = match std::mem::replace(&mut self.phase, Phase::Off) {
            Phase::Keeping(store) => Some(store),
            Phase::Opening(_) | Phase::Off | Phase::Again => None,
        };
        self.behind = false;
        self.bytes = 0;
        (store, self.waiting.drain(..).flat_map(|w| w.out).collect())
    }
}

fn size(o: &Outgoing) -> usize {
    match o {
        Outgoing::Send(_, text) => text.len(),
        Outgoing::SendBinary(_, data) => data.len(),
        Outgoing::Close(_) | Outgoing::Note(_) => 0,
    }
}

/// What still goes out of what waited when the session ends or pauses: only the goodbyes. A change that
/// waited is in no copy but its maker's, who is told it didn't arrive, which is right, since it
/// isn't in the host's file. A welcome could have one in it too, and so could anything else rest
/// on one.
pub fn after_the_end(waited: Vec<Outgoing>) -> Vec<Outgoing> {
    let mut waited = waited;
    waited.retain(|o| matches!(o, Outgoing::Close(_)));
    waited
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

/// Writes what's left for a paused session's file, and lets go of it. What waited for it isn't sent:
/// whoever made it sends it again when they come back.
pub fn pause(store: Option<Store>) {
    if let Some(store) = store {
        let closing = store.close();
        spawn(move || drop(closing.wait()));
    }
}

/// Whether a session's file is still being made, closed or removed.
pub fn closing() -> bool {
    BUSY.lock().unwrap().iter().any(|t| !t.is_finished())
}

/// Before quitting: waits a moment for files to be written, or gone. One that should be gone and
/// isn't goes at the next launch (`store::left`).
pub fn settle(within: Duration) {
    let until = Instant::now() + within;
    while closing() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waited_for_someone_whos_gone_doesnt_count_as_waiting() {
        let mut keeper = Keeper::new();
        let send = |conn| Outgoing::Send(conn, "{}".into());
        // The file is still being made, so everything waits.
        assert!(keeper.pass(vec![send(7)]).is_empty());
        std::thread::sleep(Duration::from_millis(20));
        assert!(keeper.pass(vec![send(7), send(8)]).is_empty());
        assert!(keeper.waited().unwrap() >= Duration::from_millis(20));
        keeper.forget(7);
        assert!(keeper.waited().unwrap() < Duration::from_millis(20));
        assert_eq!(keeper.kept(1), vec![send(8)]);
        assert!(keeper.pass(vec![send(8)]).len() == 1, "nothing waits now");
        keeper.forget(8);
        assert_eq!(keeper.waited(), None);
    }
}
