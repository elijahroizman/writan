//! The documents shared from this computer whose sharing is paused: their host closed them, quit
//! Writan or crashed. Opening one again goes on with its session (`Server::resume`), and until then
//! its folder waits here (`store.rs`). See `docs/internals/collaboration-connections.md` ("Pausing
//! and going on").
//!
//! **Nothing here deletes the only copy of someone's changes.** After 14 days a session goes by
//! itself only when the document's file has all of it. Otherwise the person is asked.
//!
//! The first question reads every session's log, which takes a moment, so ask from a thread that
//! may wait. Nothing here is asked with the relay's lock held but [`Paused::put_away`].

use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::errands::{went, Errand, What as Told, Whereabouts};
use super::keep;
use super::lost::Goes;
use super::p2p::id_of;
use super::relay::{known, passed_from, Offer, Passed, Ways};
use super::store::{
    self, Contents, Fate, Head, Left, Note, OnDisk, OpenError, Outline, Record, Store, Way,
};
use super::turns::{Keys, Known, Place, Step};

/// How long to wait for a session that was just paused to be on disk. The slowest disk a session
/// is kept on takes less (`keep::LIMIT`).
const SETTLE: Duration = Duration::from_secs(keep::LIMIT.as_secs() + 3);

/// How long one stays that was passed on, or offered to this computer and never its own. Someone may still come for it.
const PASSED: Duration = Duration::from_secs(60 * 24 * 60 * 60);
const OFFERED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

struct Session {
    outline: Box<Outline>,
    used: SystemTime,
    /// It's open, though this person didn't open it ([`Paused::take`]).
    alone: bool,
}

/// What happened to sessions since Writan started.
#[derive(Default)]
struct Recent {
    /// Those that were paused a moment ago, and are still being written.
    closing: HashSet<String>,
    /// Those that were open, and are to be read again.
    changed: HashSet<String>,
    /// Those that were ever open, or came here.
    here: HashSet<String>,
}

type Sessions = HashMap<String, Session>;

pub struct Paused {
    root: PathBuf,
    /// What this computer signs with, once it's known.
    keys: OnceLock<Keys>,
    /// Those read so far.
    sessions: Mutex<Sessions>,
    recent: Mutex<Recent>,
    closed: Condvar,
}

/// A paused session of the file a person opens.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// The file is as Writan left it: go on with this session.
    Same(String),
    /// Something else changed the file. The shared version is this session's.
    Changed(String),
    /// Someone else has the session (`handover.rs`).
    Moved(String, Place),
}

/// What's to be said about a paused session at launch.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Trouble {
    pub session: String,
    /// The document's name and kind, unless that can't be read.
    pub name: Option<String>,
    pub kind: Option<String>,
    /// Who has the session for this person now.
    pub at: Option<String>,
    pub what: What,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum What {
    /// The document's file isn't where it was.
    Moved,
    /// It never had a file.
    Unsaved,
    /// The session can't be read.
    Unreadable,
    /// It has been paused for long, and has changes the document's file doesn't, or may have.
    Old,
}

impl What {
    fn name(self) -> &'static str {
        match self {
            What::Moved => "moved",
            What::Unsaved => "unsaved",
            What::Unreadable => "unreadable",
            What::Old => "old",
        }
    }
}

/// Whether two paths are of one file, also when they're written in another way.
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

/// The SHA-256 of the file at `path`, or `None` when there's none.
fn sha_of(path: &Path) -> io::Result<Option<String>> {
    let mut file = match std::fs::File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let mut sha = Sha256::new();
    let mut part = vec![0; 64 << 10];
    loop {
        match file.read(&mut part)? {
            0 => break,
            n => sha.update(&part[..n]),
        }
    }
    let digest = sha.finalize();
    Ok(Some(digest.iter().map(|b| format!("{b:02x}")).collect()))
}

/// The turn a computer had someone else's session in, and where it is by now, when others went on without it and what it had
/// wasn't looked at yet.
fn left(outline: &store::Outline) -> Option<(u64, &Place)> {
    outline.head.guest.as_ref()?;
    let held = |n: &Note| matches!(n, Note::Turn(Step::Held(_)));
    let since = &outline.notes[outline.notes.iter().rposition(held)?..];
    let passed = |notes: &'_ [Note]| notes.iter().rposition(|n| matches!(n, Note::Passed(_)));
    let hop = |n: usize| match &since[n] {
        Note::Passed(passed) => passed.hop.as_ref().map(|hop| (hop, &passed.place)),
        _ => None,
    };
    let (went, place) = hop(passed(since)?)?;
    // It's told each time that goes to someone else from there, which changes nothing about it.
    let done = |n: &Note| matches!(n, Note::Turn(Step::Left));
    let seen = since
        .iter()
        .rposition(done)
        .and_then(|n| passed(&since[..n]));
    let is_seen = seen
        .and_then(hop)
        .is_some_and(|(before, _)| (before.turn, &before.to) == (went.turn, &went.to));
    (!is_seen).then_some((outline.last_held()?.turn, place))
}

impl Paused {
    pub fn new(root: PathBuf) -> Arc<Paused> {
        Arc::new(Paused {
            root,
            keys: OnceLock::new(),
            sessions: Mutex::default(),
            recent: Mutex::default(),
            closed: Condvar::new(),
        })
    }

    pub fn sign_with(&self, keys: Keys) {
        let _ = self.keys.set(keys);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The sessions, once those that were just paused are on disk. Reads those it hasn't yet, and
    /// deletes what nobody could need ([`Left::Nothing`]).
    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        let recent = self.recent.lock().unwrap();
        let waited = self
            .closed
            .wait_timeout_while(recent, SETTLE, |r| !r.closing.is_empty());
        let changed = waited.map_or_else(
            |_| HashSet::new(),
            |(mut recent, _)| std::mem::take(&mut recent.changed),
        );
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|id, _| !changed.contains(id));
        // Without the folder's list nothing is known to have gone, and nothing is deleted either.
        let Ok(there) = store::list(&self.root) else {
            return sessions;
        };
        sessions.retain(|id, _| there.contains(id));
        for id in there {
            if sessions.contains_key(&id) {
                continue;
            }
            match store::look(&self.root, &id) {
                Left::Session { outline, used } => {
                    let alone = false;
                    sessions.insert(
                        id,
                        Session {
                            outline,
                            used,
                            alone,
                        },
                    );
                }
                Left::Nothing => drop(store::delete(&self.root, &id)),
                Left::Unreadable { .. } | Left::NotOurs => {}
            }
        }
        sessions
    }

    /// Every session that isn't known to be over, the ones that can't be read now too: whoever was
    /// in one mustn't hear that it's gone for good.
    pub fn ids(&self) -> Vec<String> {
        let _sessions = self.sessions();
        store::list(&self.root).unwrap_or_default()
    }

    /// A session was just paused, and its `store` is let go of. Never waits, as the relay's lock is
    /// held.
    pub fn put_away(self: &Arc<Self>, session: &str, store: Store) {
        {
            let mut recent = self.recent.lock().unwrap();
            recent.closing.insert(session.to_owned());
            recent.changed.insert(session.to_owned());
            recent.here.insert(session.to_owned());
        }
        let (me, session) = (self.clone(), session.to_owned());
        keep::put_away(store.close(), move || {
            me.recent.lock().unwrap().closing.remove(&session);
            me.closed.notify_all();
        });
    }

    /// The paused session of the document at `path`, which now has the bytes `sha` is of. When the
    /// file could be several sessions', it's the one it still fits, or else the last one used.
    pub fn find(&self, path: &str, sha: &str) -> Option<Found> {
        let sessions = self.sessions();
        let is = |p: &str| same_file(Path::new(p), Path::new(path));
        let mut here: Vec<_> = sessions
            .iter()
            .filter(|(_, s)| s.outline.is_at(is))
            .collect();
        here.sort_by_key(|(_, s)| std::cmp::Reverse(s.used));
        let fits = |s: &Session| s.outline.on_disk(is, Some(sha)) != OnDisk::Changed;
        let elsewhere = |s: &Session| s.outline.turns().at().cloned();
        if let Some((id, s)) = here.first().filter(|(_, s)| fits(s)) {
            if let Some(at) = elsewhere(s) {
                return Some(Found::Moved((*id).clone(), at));
            }
        }
        let paused = |s: &Session| fits(s) && elsewhere(s).is_none();
        if let Some((id, _)) = here.iter().find(|(_, s)| paused(s)) {
            return Some(Found::Same((*id).clone()));
        }
        here.first().map(|(id, _)| Found::Changed((*id).clone()))
    }

    /// Whether any paused session is of the document at `path`.
    pub fn has(&self, path: &str) -> bool {
        let is = |p: &str| same_file(Path::new(p), Path::new(path));
        let sessions = self.sessions();
        let found = sessions.values().any(|s| s.outline.is_at(is));
        found
    }

    /// Where a session is that someone else has, as far as this computer knows.
    pub fn at(&self, session: &str) -> Option<Place> {
        self.sessions().get(session)?.outline.turns().at().cloned()
    }

    /// What's known here of where it was.
    pub fn knows(&self, session: &str) -> Known {
        let sessions = self.sessions();
        let session = sessions.get(session);
        session.map(|s| self.known_of(s)).unwrap_or_default()
    }

    fn known_of(&self, s: &Session) -> Known {
        let Some(keys) = self.keys.get() else {
            return Known::default();
        };
        let turns = s.outline.turns();
        let guest = s.outline.head.guest.as_ref();
        let home = guest.and_then(|g| g.home.as_ref());
        // (Without the way to its owner nobody counts as that.)
        let home = guest.map(|_| home.map_or("", |home| &*home.invite));
        let at = turns.holds().or(turns.at()).cloned().unwrap_or_default();
        known(home, &at, keys)
    }

    /// The same, also when that's here.
    pub fn where_now(&self, session: &str) -> Option<Place> {
        let turns = self.sessions().get(session)?.outline.turns();
        turns.holds().or(turns.at()).cloned()
    }

    /// Whether a session is on this computer, though not open: this person's `own`, or one they have for its owner.
    pub fn holds(&self, session: &str, own: bool) -> bool {
        let sessions = self.sessions();
        let is = |s: &Session| own == s.outline.head.guest.is_none();
        let s = sessions.get(session).filter(|s| is(s));
        s.is_some_and(|s| s.outline.turns().holds().is_some())
    }

    /// How people elsewhere had a way into a session.
    pub fn ways(&self, session: &str) -> Ways {
        let sessions = self.sessions();
        let s = sessions.get(session);
        s.map_or_else(Ways::default, |s| s.outline.ways())
    }

    /// One of [`Paused::passed`].
    pub fn passed_on(&self, session: &str) -> Option<Passed> {
        self.sessions().get(session)?.outline.passed().cloned()
    }

    /// The sessions this computer passed on, for whoever comes here for one ([`super::relay::Relay::moved_to`]).
    pub fn passed(&self) -> Vec<(String, Passed)> {
        let sessions = self.sessions();
        let passed = sessions
            .iter()
            .filter_map(|(id, s)| Some((id.clone(), s.outline.passed()?.clone())));
        passed.collect()
    }

    /// A paused session as its file has it, without going on with it.
    pub fn read(&self, session: &str) -> Result<Contents, OpenError> {
        let _sessions = self.sessions();
        let (store, contents) = Store::open(&self.root, session)?;
        let _ = store.close().wait();
        Ok(contents)
    }

    /// What this computer had of someone else's sessions when others went on without it, and they can lack something of that.
    /// Only a page can bring it to where it is now, so `keep` hands it to this person's own copy, which is on the disk after
    /// that.
    pub fn bring_left(&self, keep: impl Fn(Contents) -> Result<(), String>) {
        let mut sessions = self.sessions();
        for (id, s) in sessions.iter_mut().filter(|(_, s)| !s.alone) {
            let Some((turn, place)) = left(&s.outline) else {
                continue;
            };
            let done = Note::Turn(Step::Left);
            let failed = |e| format!("{e:?}");
            let opened = Store::open(&self.root, id).map_err(|e| format!("{e:?}"));
            let kept = opened.and_then(|(store, contents)| {
                let last = contents.ops().next_back().map(|op| (op.seq, op.h.clone()));
                let last = last.unwrap_or_else(|| (0, contents.head.epoch.clone()));
                let kept = match place.lacks(turn, &last) {
                    true => keep(contents),
                    false => Ok(()),
                };
                let written =
                    kept.and_then(|()| store.write(&Record::Note(done.clone())).map_err(failed));
                // Also when it can't: it may be looked at again right away.
                let closed = store.close().wait().map_err(failed);
                written.and(closed)
            });
            match kept {
                Ok(()) => s.outline.notes.push(done),
                // Again the next time.
                Err(e) => eprintln!("writan: couldn't bring what was left: {e}"),
            }
        }
    }

    /// The session of someone else's document, `id` in Shared with me, when it's on this computer.
    pub fn standing_in(&self, id: &str) -> Option<String> {
        let sessions = self.sessions();
        let holds = |s: &Session| {
            let theirs = s.outline.head.guest.as_ref().is_some_and(|g| g.id == id);
            theirs && s.outline.turns().holds().is_some()
        };
        let found = sessions.iter().find(|(_, s)| holds(s));
        found.map(|(session, _)| session.clone())
    }

    /// Adds a note to the file of a session that isn't open.
    fn note(&self, session: &str, s: &mut Session, note: Note) -> Result<(), OpenError> {
        let (store, _) = Store::open(&self.root, session)?;
        let written = store.write(&Record::Note(note.clone()));
        written
            .and(store.close().wait())
            .map_err(|e| OpenError::Io(io::Error::other(format!("{e:?}"))))?;
        s.outline.notes.push(note);
        s.used = SystemTime::now();
        Ok(())
    }

    /// Makes this computer ready for the turn it's offered (`turns.rs`), with this person's own `copy` of the session.
    /// `me` is this computer's address, and `home` the way to the session's owner, for someone else's.
    pub fn ready(
        &self,
        offer: Offer,
        copy: Contents,
        me: String,
        home: Option<Way>,
    ) -> Result<(), OpenError> {
        if !offer.fits(&copy) {
            return Err(OpenError::Unreadable);
        }
        let session = offer.session.clone();
        let notes = [Note::Offer(Box::new(offer.at_home(me)))];
        self.take_on(&session, copy, home, &notes)
    }

    /// Has a session that nobody passed to this computer: it goes on without whoever had it (`lost.rs`), from this
    /// person's own `copy`. `home` as in [`Paused::ready`].
    pub fn go_on(&self, goes: &Goes, copy: Contents, home: Option<Way>) -> Result<(), OpenError> {
        let client = copy.head.guest.as_ref().map(|g| g.client.clone());
        let last = copy.ops().next_back().map(|op| (op.seq, op.h.clone()));
        let last = last.unwrap_or_else(|| (0, copy.head.epoch.clone()));
        let offer = goes.offer(&client.ok_or(OpenError::None)?, last.clone());
        let offer = offer.map(|o| Note::Offer(Box::new(o.at_home(goes.place.to.clone()))));
        let mut place = goes.place.clone();
        if let Some(signed) = place.signed.pop() {
            place.signed.push(signed.after(last));
        }
        let held = Note::Turn(Step::Held(place));
        let notes: Vec<Note> = offer.into_iter().chain([held]).collect();
        self.take_on(&goes.session, copy, home, &notes)?;
        self.recent
            .lock()
            .unwrap()
            .here
            .insert(goes.session.clone());
        Ok(())
    }

    /// Brings the file of a session here to where this person's `copy` of it is, with `notes` after that. For someone else's
    /// document it's made when there's none.
    fn take_on(
        &self,
        session: &str,
        copy: Contents,
        home: Option<Way>,
        notes: &[Note],
    ) -> Result<(), OpenError> {
        let mut sessions = self.sessions();
        let owners = !notes
            .iter()
            .any(|n| matches!(n, Note::Offer(o) if !o.is_owners()));
        let (store, before) = if let Some(s) = sessions.get(session) {
            let turns = s.outline.turns();
            let old = |n: &Note| matches!(n, Note::Turn(Step::Held(at)) if !turns.is_news(at));
            if s.alone || turns.holds().is_some() || notes.iter().any(old) {
                return Err(OpenError::Busy);
            }
            let (store, before) = Store::open(&self.root, session)?;
            (store, before)
        } else {
            // The owner has one for as long as they share it.
            let guest = copy.head.guest.clone().filter(|_| !owners);
            let mut guest = guest.ok_or(OpenError::None)?;
            guest.home = home;
            let head = Head {
                v: store::VERSION,
                session: session.to_owned(),
                guest: Some(guest),
                ..copy.head.clone()
            };
            let store = Store::create(&self.root, &head, &copy.opening)?;
            let empty = Contents {
                head,
                opening: Vec::new(),
                records: Vec::new(),
                cut: 0,
            };
            (store, empty)
        };
        // It can have been here in a history that others didn't go on with (`docs/internals/two-histories.md`).
        let same = before.ops().zip(copy.ops()).take_while(|(a, b)| a.h == b.h);
        let both = same.count() as u64;
        let last = before.ops().next_back().map_or(0, |op| op.seq);
        let back = (both < last).then_some(Record::Note(Note::Back { to: both }));
        let later = copy
            .ops()
            .filter(|op| op.seq > both)
            .cloned()
            .map(Record::Op);
        let notes = notes.iter().cloned().map(Record::Note);
        let mut all = back.into_iter().chain(later).chain(notes);
        let written = all.try_for_each(|r| store.write(&r));
        let closed = written.and(store.close().wait());
        sessions.remove(session);
        closed.map_err(|e| OpenError::Io(io::Error::other(format!("{e:?}"))))?;
        let mut used = SystemTime::now();
        let outline = Box::new(store::outline(&self.root, session, &mut used)?);
        let s = Session {
            outline,
            used,
            alone: false,
        };
        sessions.insert(session.to_owned(), s);
        Ok(())
    }

    /// That offer never counted.
    pub fn forget(&self, session: &str, lock: &str) {
        let mut sessions = self.sessions();
        let Some(s) = sessions.get_mut(session) else {
            return;
        };
        if s.outline.turns().ready().is_none_or(|(_, l)| l != lock) {
            return;
        }
        let lock = lock.to_owned();
        // If that fails it does no harm: nobody ever says its pass.
        let _ = self.note(session, s, Note::Turn(Step::Forgot { lock }));
        if s.outline.is_idle() {
            sessions.remove(session);
        }
    }

    /// Someone says where a session is. With the pass this computer is ready for, it's here from now on. And its owner, or
    /// whoever once had it, goes by what whoever has it says themselves (`by_holder`), if they prove it. What's known of it
    /// then, and whether that was news.
    pub fn hear(&self, session: &str, place: &Place, by_holder: bool) -> (Whereabouts, bool) {
        let mut sessions = self.sessions();
        let Some(s) = sessions.get_mut(session) else {
            let gone = store::list(&self.root).is_ok_and(|all| !all.iter().any(|id| id == session));
            let known = match gone {
                true => Whereabouts::Unknown,
                false => Whereabouts::Unclear,
            };
            return (known, false);
        };
        let turns = s.outline.turns();
        let guest = s.outline.head.guest.as_ref();
        let home = guest.and_then(|g| g.home.as_ref());
        let owner = home.and_then(|home| id_of(&home.invite));
        let known = self.known_of(s);
        let proven = known.check(session, place, id_of).zip(self.keys.get());
        let passed = proven.map(|(place, keys)| {
            let passed = passed_from(&s.outline, &place, owner, keys);
            (place, passed)
        });
        // (The same turn can be reached in another way by now.)
        let is_news = |at: &Place| {
            // Or whoever has it says it with this person's seat, after someone else said it without.
            let differs = place.to != at.to || at.seat.is_empty() && !place.seat.is_empty();
            place.turn > at.turn || place.turn == at.turn && differs
        };
        // Then the pass is still to come, and this computer waits for that.
        let is_here = id_of(&place.to)
            .zip(self.keys.get())
            .is_some_and(|(to, keys)| keys.of(&to).is_some());
        let offer = s
            .outline
            .offered()
            .filter(|_| turns.opens(place.turn, &place.pass));
        let held = offer.and_then(|o| o.held(&place.pass, &place.signed, known.owners, id_of));
        let note = if let Some(held) = held {
            Some(Note::Turn(Step::Held(held)))
        } else if turns.holds().is_some_and(|here| place.turn > here.turn) {
            // Others went on without this computer.
            passed.map(|(_, passed)| Note::Passed(Box::new(passed)))
        } else if by_holder && !is_here && turns.at().is_some_and(is_news) {
            // When those went on from a turn of this computer's, whoever comes here goes there, and not to whom it passed it.
            passed.and_then(|(place, passed)| match passed.knows_seats() {
                true => Some(Note::Passed(Box::new(passed))),
                false => guest.is_none().then_some(Note::Turn(Step::Heard(place))),
            })
        } else {
            None
        };
        let news = note.is_some();
        if let Some(note) = note {
            let holds = matches!(note, Note::Turn(Step::Held(_)));
            if self.note(session, s, note).is_err() {
                return (Whereabouts::Unclear, false);
            }
            if holds {
                self.recent.lock().unwrap().here.insert(session.to_owned());
            }
        }
        let turns = s.outline.turns();
        let known = match (turns.holds(), turns.at()) {
            (Some(here), _) => Whereabouts::Here(here.turn),
            (_, Some(at)) => Whereabouts::There(at.turn),
            // It's only ready.
            _ => Whereabouts::Unclear,
        };
        (known, news)
    }

    /// Whoever this computer passed a turn to has it.
    pub fn is_known(&self, session: &str, turn: u64) {
        let mut sessions = self.sessions();
        if let Some(s) = sessions.get_mut(session) {
            if s.outline.turns().brings().is_some_and(|at| at.turn == turn) {
                // If that fails they're told again.
                let _ = self.note(session, s, Note::Turn(Step::Known));
            }
        }
    }

    /// Whether a session is on this computer that nobody has open, and that whoever has this seat (its hash) may want:
    /// one of someone else's, or one that just came.
    pub fn is_for(&self, session: &str, seat: &str) -> bool {
        let sessions = self.sessions();
        let recent = self.recent.lock().unwrap();
        sessions.get(session).is_some_and(|s| {
            let ours = s.outline.head.guest.is_none() && !recent.here.contains(session);
            let holds = s.outline.turns().holds().is_some();
            !s.alone && !ours && holds && s.outline.lets_in(seat)
        })
    }

    /// Whether a session of someone else's is on this computer, or was, and whoever has this seat (its hash) never gets in with
    /// it. Someone who missed a turn can come with one from before that.
    pub fn refuses(&self, session: &str, seat: &str) -> bool {
        let sessions = self.sessions();
        sessions.get(session).is_some_and(|s| {
            let theirs = s.outline.head.guest.is_some();
            let gets_in = match s.outline.passed() {
                Some(passed) => passed.for_seat(seat).is_some(),
                None => s.outline.turns().holds().is_none() || s.outline.lets_in(seat),
            };
            theirs && !gets_in
        })
    }

    /// How others have to be able to reach this computer because of a session that went from one to another: it has one of
    /// someone else's or could get one, or someone may come here for one of its own.
    pub fn listens(&self) -> Ways {
        let sessions = self.sessions();
        let recent = self.recent.lock().unwrap();
        let mut all = Ways::default();
        for (id, s) in &*sessions {
            let (turns, here) = (s.outline.turns(), recent.here.contains(id));
            let needed = match s.outline.head.guest {
                None => turns.at().is_some() || here && turns.holds().is_some_and(|at| at.turn > 0),
                Some(_) => here || turns.at().is_none() || turns.brings().is_some(),
            };
            if needed {
                let ways = s.outline.ways();
                all.internet |= ways.internet;
                all.nearby |= ways.nearby;
            }
        }
        all
    }

    /// What this computer has to tell others of the sessions that aren't open.
    pub fn errands(&self) -> Vec<Errand> {
        let sessions = self.sessions();
        let mut all = Vec::new();
        for (id, s) in sessions.iter().filter(|(_, s)| !s.alone) {
            let turns = s.outline.turns();
            if let Some(at) = turns.brings() {
                all.push(Errand {
                    session: id.clone(),
                    to: at.to.clone(),
                    what: Told::Passed,
                    place: Place {
                        seat: String::new(),
                        ..at.clone()
                    },
                    seat: String::new(),
                });
            }
            if let Some(at) = turns.holds() {
                let home = s.outline.head.guest.as_ref().and_then(|g| g.home.as_ref());
                let owner = home.and_then(|home| id_of(&home.invite));
                all.extend(
                    went(id, &at.signed, at)
                        .into_iter()
                        .filter(|e| owner.is_none() || id_of(&e.to) != owner),
                );
            }
            let home = s.outline.head.guest.as_ref().and_then(|g| g.home.as_ref());
            let offer = s.outline.offer();
            if let (Some(at), Some(home), Some(offer)) = (turns.holds(), home, offer) {
                all.push(Errand {
                    session: id.clone(),
                    to: home.invite.clone(),
                    what: Told::Has,
                    place: at.for_owner(&offer.host_key),
                    seat: home.seat.clone(),
                });
            }
        }
        all
    }

    /// This person opens a session now that went on without them. False if it didn't.
    pub fn is_opened(&self, session: &str) -> bool {
        let mut sessions = self.sessions();
        let alone = sessions.get(session).is_some_and(|s| s.alone);
        alone && sessions.remove(session).is_some()
    }

    /// Opens a session to go on with it, which this computer has to have. It isn't paused any more then. `alone`: this
    /// person didn't open it. When they do, it's still found here.
    pub fn take(&self, session: &str, alone: bool) -> Result<(Store, Contents), OpenError> {
        let mut sessions = self.sessions();
        let elsewhere = |s: &Session| s.outline.turns().holds().is_none();
        if sessions.get(session).is_some_and(elsewhere) {
            return Err(OpenError::Busy);
        }
        let (store, contents) = Store::open(&self.root, session)?;
        match sessions.get_mut(session).filter(|_| alone) {
            Some(s) => s.alone = true,
            None => drop(sessions.remove(session)),
        }
        Ok((store, contents))
    }

    /// At launch: deletes the sessions whose time is up and whose document has all of them, and
    /// says what the person has to hear about the others. `now` is the time.
    pub fn check(&self, now: SystemTime) -> Vec<Trouble> {
        let mut troubles = Vec::new();
        let mut sessions = self.sessions();
        sessions.retain(|id, s| {
            let trouble = |what| Trouble {
                session: id.clone(),
                name: Some(s.outline.name()),
                kind: Some(s.outline.head.kind.clone()),
                at: s.outline.turns().at().map(|at| at.name.clone()),
                what,
            };
            if s.alone {
                return true;
            }
            // One of someone else's is in Shared with me. While it's on this computer it never goes by itself.
            if s.outline.head.guest.is_some() {
                let turns = s.outline.turns();
                let age = now.duration_since(s.used).unwrap_or_default();
                let over = match turns.at() {
                    Some(_) => age > PASSED,
                    None => turns.holds().is_none() && age > OFFERED,
                };
                return !over || store::delete(&self.root, id).is_err();
            }
            // A file on another computer can't be looked at from here. It's never said to have
            // moved, and never known to have everything.
            let path = s.outline.path();
            let nowhere = path.is_none();
            let path = path.filter(|p| Path::new(p).is_absolute());
            let there = path.as_deref().map(|p| Path::new(p).try_exists());
            // There's no file to open it from, so it's offered each time until it's opened or deleted.
            if nowhere {
                troubles.push(trouble(What::Unsaved));
                return true;
            }
            let young = store::fate(true, s.used, now) == Fate::Keep;
            if young {
                let moved = matches!(there, Some(Ok(false)));
                if moved && self.first_time(id, What::Moved) {
                    troubles.push(trouble(What::Moved));
                }
                return true;
            }
            let sha = path.and_then(|p| sha_of(Path::new(&p)).ok().flatten());
            match store::fate(s.outline.all_saved(sha.as_deref()), s.used, now) {
                Fate::Delete => store::delete(&self.root, id).is_err(),
                Fate::Ask => {
                    troubles.push(trouble(What::Old));
                    true
                }
                Fate::Keep => true,
            }
        });
        for session in store::list(&self.root).unwrap_or_default() {
            if sessions.contains_key(&session) {
                continue;
            }
            let Left::Unreadable { used } = store::look(&self.root, &session) else {
                continue;
            };
            let what = match store::fate(false, used, now) {
                Fate::Ask => What::Old,
                _ if self.first_time(&session, What::Unreadable) => What::Unreadable,
                _ => continue,
            };
            troubles.push(Trouble {
                session,
                name: None,
                kind: None,
                at: None,
                what,
            });
        }
        troubles
    }

    /// Whether the person hasn't heard this yet. They do now.
    fn first_time(&self, session: &str, what: What) -> bool {
        store::tell(&self.root, session, what.name()).unwrap_or(true)
    }

    /// The person's answer about an old session: it goes, with everything in it, or stays for as
    /// long again.
    pub fn answer(&self, session: &str, delete: bool) -> Result<(), String> {
        let mut sessions = self.sessions();
        if delete {
            store::delete(&self.root, session)
                .map_err(|e| format!("Couldn't delete the shared version: {e:?}"))?;
            sessions.remove(session);
            return Ok(());
        }
        store::keep_longer(&self.root, session).map_err(|e| e.to_string())?;
        if let Some(s) = sessions.get_mut(session) {
            s.used = SystemTime::now();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::{Head, Note, Record, VERSION};
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    struct Files {
        tmp: tempfile::TempDir,
    }

    impl Files {
        fn new() -> Files {
            let tmp = tempfile::tempdir().unwrap();
            Files { tmp }
        }

        fn root(&self) -> PathBuf {
            self.tmp.path().join("collab")
        }

        /// As the next launch finds it.
        fn paused(&self) -> Arc<Paused> {
            Paused::new(self.root())
        }

        fn write(&self, name: &str, text: &str) -> (String, String) {
            let path = self.tmp.path().join(name);
            std::fs::write(&path, text).unwrap();
            let sha = sha_of(&path).unwrap().unwrap();
            (path.to_str().unwrap().to_owned(), sha)
        }

        /// Shares a file, makes `changes`, and saves the first `saved` of them.
        fn share(&self, session: &str, name: &str, changes: u64, saved: u64) -> String {
            self.share_as(session, name, changes, saved, true)
        }

        fn share_as(
            &self,
            session: &str,
            name: &str,
            changes: u64,
            saved: u64,
            has_file: bool,
        ) -> String {
            let (path, sha) = self.write(name, "as it was shared");
            let head = Head {
                v: VERSION,
                session: session.into(),
                epoch: "00112233aabbccdd".into(),
                engine: String::new(),
                version: String::new(),
                kind: "docx".into(),
                name: name.into(),
                token: "t".into(),
                host_key: "h".into(),
                path: has_file.then(|| path.clone()),
                sha: has_file.then_some(sha),
                unsaved: false,
                guest: None,
            };
            let store = Store::create(&self.root(), &head, b"opening").unwrap();
            let mut history = store::History::new(head.epoch);
            let note = |note| store.write(&Record::Note(note)).unwrap();
            note(Note::Way { internet: true });
            for seq in 1..=changes {
                let entry =
                    format!(r#"{{"seq":{seq},"client":"c","id":"c:{seq}","base":0,"steps":{{}}}}"#);
                let op = store::Op::named(&history.push(&entry), &entry).unwrap();
                store.write(&Record::Op(op)).unwrap();
            }
            if saved > 0 {
                let (_, sha) = self.write(name, &format!("{saved} changes"));
                let (seq, path, old) = (saved, None, None);
                let (begun, path_too) = (sha.clone(), path.clone());
                note(Note::Save {
                    seq,
                    sha: begun,
                    old,
                    path,
                });
                note(Note::Saved {
                    seq,
                    sha,
                    path: path_too,
                });
            }
            store.close().wait().unwrap();
            path
        }
    }

    fn after(days: u32) -> SystemTime {
        SystemTime::now() + DAY * days
    }

    fn whats(troubles: &[Trouble]) -> Vec<(&str, What)> {
        let mut all: Vec<_> = troubles
            .iter()
            .map(|t| (t.session.as_str(), t.what))
            .collect();
        all.sort_by_key(|(session, _)| *session);
        all
    }

    #[test]
    fn the_session_a_file_still_fits_is_the_one_that_goes_on() {
        let files = Files::new();
        let path = files.share("one", "a.docx", 2, 2);
        let sha = |path: &str| sha_of(Path::new(path)).unwrap().unwrap();
        let first = sha(&path);
        // It was shared again after something else had changed it.
        assert_eq!(files.share("two", "a.docx", 3, 1), path);
        let paused = files.paused();
        let found = |sha: &str| paused.find(&path, sha);
        assert_eq!(found(&sha(&path)), Some(Found::Same("two".into())));
        assert_eq!(found(&first), Some(Found::Same("one".into())));
        assert!(matches!(found("other"), Some(Found::Changed(_))));
        assert!(paused.has(&path));
        assert!(!paused.has("/elsewhere.docx"));
        assert_eq!(paused.find("/elsewhere.docx", &first), None);
        #[cfg(unix)]
        {
            let link = files.tmp.path().join("link.docx");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(paused.has(link.to_str().unwrap()));
        }
        // One that's open isn't paused.
        let (store, _) = paused.take("two", false).unwrap();
        assert!(matches!(found(&first), Some(Found::Same(s)) if s == "one"));
        paused.put_away("two", store);
        // Asked at once, before the disk is done with it.
        assert_eq!(found(&sha(&path)), Some(Found::Same("two".into())));
    }

    #[test]
    fn nothing_with_changes_of_its_own_goes_without_asking() {
        let files = Files::new();
        files.share("saved", "saved.docx", 2, 2);
        files.share("unsaved", "unsaved.docx", 2, 1);
        files.share("changed", "changed.docx", 2, 2);
        files.write("changed.docx", "something else");
        files.share("bad", "bad.docx", 1, 1);
        std::fs::write(files.root().join("host-bad").join("log"), "damaged").unwrap();
        // Up to 14 days, only what's wrong already is said, and once.
        let first = files.paused().check(after(13));
        assert_eq!(whats(&first), [("bad", What::Unreadable)]);
        assert_eq!(first[0].name, None);
        assert!(files.paused().check(after(13)).is_empty());
        // Then what's saved goes, and the rest is asked about.
        let old = files.paused().check(after(15));
        assert_eq!(
            whats(&old),
            [
                ("bad", What::Old),
                ("changed", What::Old),
                ("unsaved", What::Old)
            ]
        );
        let left = || {
            let mut left = store::list(&files.root()).unwrap();
            left.sort();
            left
        };
        assert_eq!(left(), ["bad", "changed", "unsaved"]);
        // Until they answer, they're asked again.
        let paused = files.paused();
        assert_eq!(paused.check(after(15)).len(), 3);
        paused.answer("unsaved", false).unwrap();
        paused.answer("bad", true).unwrap();
        assert_eq!(left(), ["changed", "unsaved"]);
        assert_eq!(paused.ids().len(), 2);
        // What stays has as long again.
        for session in left() {
            let log = files.root().join(format!("host-{session}")).join("log");
            let log = std::fs::File::options().write(true).open(log).unwrap();
            log.set_modified(SystemTime::now() - DAY * 15).unwrap();
        }
        let paused = files.paused();
        assert_eq!(paused.check(after(0)).len(), 2);
        paused.answer("unsaved", false).unwrap();
        for paused in [paused, files.paused()] {
            assert_eq!(whats(&paused.check(after(0))), [("changed", What::Old)]);
        }
    }

    #[test]
    fn a_moved_file_is_said_at_once_and_only_once() {
        let files = Files::new();
        let path = files.share("doc", "a.docx", 1, 1);
        assert!(files.paused().check(after(0)).is_empty());
        std::fs::rename(&path, files.tmp.path().join("b.docx")).unwrap();
        let told = files.paused().check(after(0));
        assert_eq!(whats(&told), [("doc", What::Moved)]);
        assert_eq!(told[0].name.as_deref(), Some("a.docx"));
        assert!(files.paused().check(after(1)).is_empty());
        // Its changes may be nowhere else now.
        assert_eq!(
            whats(&files.paused().check(after(20))),
            [("doc", What::Old)]
        );
    }

    #[test]
    fn one_that_never_had_a_file_is_offered_until_its_opened_or_deleted() {
        let files = Files::new();
        files.share_as("doc", "a.docx", 1, 0, false);
        for days in [0, 1, 20] {
            let told = files.paused().check(after(days));
            assert_eq!(whats(&told), [("doc", What::Unsaved)]);
        }
        let paused = files.paused();
        paused.check(after(20));
        paused.answer("doc", true).unwrap();
        assert!(files.paused().check(after(20)).is_empty());
    }
}
