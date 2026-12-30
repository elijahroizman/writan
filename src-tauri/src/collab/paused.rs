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
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::keep;
use super::relay::{HandOver, Moved};
use super::store::{
    self, Contents, Fate, Head, Left, Note, OnDisk, OpenError, Outline, Record, Store,
};

/// How long to wait for a session that was just paused to be on disk. The slowest disk a session
/// is kept on takes less (`keep::LIMIT`).
const SETTLE: Duration = Duration::from_secs(5);

struct Session {
    outline: Box<Outline>,
    used: SystemTime,
}

type Sessions = HashMap<String, Session>;

pub struct Paused {
    root: PathBuf,
    /// Those read so far.
    sessions: Mutex<Sessions>,
    /// Those that were paused a moment ago, and are still being written.
    closing: Mutex<HashSet<String>>,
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
    Moved(String, Moved),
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

impl Paused {
    pub fn new(root: PathBuf) -> Arc<Paused> {
        Arc::new(Paused {
            root,
            sessions: Mutex::default(),
            closing: Mutex::default(),
            closed: Condvar::new(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The sessions, once those that were just paused are on disk. Reads those it hasn't yet, and
    /// deletes what nobody could need ([`Left::Nothing`]).
    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        let closing = self.closing.lock().unwrap();
        let waited = self
            .closed
            .wait_timeout_while(closing, SETTLE, |c| !c.is_empty());
        drop(waited);
        let mut sessions = self.sessions.lock().unwrap();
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
                    sessions.insert(id, Session { outline, used });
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
        self.closing.lock().unwrap().insert(session.to_owned());
        let (me, session) = (self.clone(), session.to_owned());
        keep::put_away(store.close(), move || {
            me.closing.lock().unwrap().remove(&session);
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
        if let Some((id, s)) = here.first().filter(|(_, s)| fits(s)) {
            if let Some(moved) = s.outline.moved() {
                return Some(Found::Moved((*id).clone(), moved.clone()));
            }
        }
        let paused = |s: &Session| fits(s) && s.outline.moved().is_none();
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

    /// The sessions here that someone else has, and where.
    pub fn moved(&self) -> Vec<(String, Moved)> {
        let sessions = self.sessions();
        let moved = sessions
            .iter()
            .filter_map(|(id, s)| Some((id.clone(), s.outline.moved()?.clone())));
        moved.collect()
    }

    /// Where a session is that someone else has.
    pub fn moved_to(&self, session: &str) -> Option<Moved> {
        self.sessions().get(session)?.outline.moved().cloned()
    }

    pub fn is_moved(&self, session: &str) -> bool {
        self.moved_to(session).is_some()
    }

    /// A paused session as its file has it, without going on with it.
    pub fn read(&self, session: &str) -> Result<Contents, OpenError> {
        let _sessions = self.sessions();
        let (store, contents) = Store::open(&self.root, session)?;
        let _ = store.close().wait();
        Ok(contents)
    }

    /// The session this person has for someone else, whose document is `id` in Shared with me.
    pub fn standing_in(&self, id: &str) -> Option<String> {
        let sessions = self.sessions();
        let theirs = |s: &Session| s.outline.head.guest.as_ref().is_some_and(|g| g.id == id);
        let found = sessions.iter().find(|(_, s)| theirs(s));
        found.map(|(session, _)| session.clone())
    }

    /// Makes a session that's handed over one of those here, from this person's own `copy` of it, to go on
    /// with. For the document's owner that's the one from before.
    pub fn take_over(&self, given: HandOver, copy: Contents) -> Result<(), OpenError> {
        if !given.fits(&copy) {
            return Err(OpenError::Unreadable);
        }
        let mut sessions = self.sessions();
        let session = given.session.clone();
        let (store, had) = if sessions.remove(&session).is_some() {
            let (store, before) = Store::open(&self.root, &session)?;
            if before.outline().moved().is_none() {
                return Err(OpenError::Busy);
            }
            (store, before.outline().last_seq)
        } else {
            let head = Head {
                session: session.clone(),
                ..copy.head.clone()
            };
            (Store::create(&self.root, &head, &copy.opening)?, 0)
        };
        let later = copy
            .records
            .iter()
            .filter(|r| matches!(r, Record::Op(op) if op.seq > had));
        let given = Record::Note(Note::Given(given.at_home()));
        let written = later.chain([&given]).try_for_each(|r| store.write(r));
        let closed = written.and(store.close().wait());
        closed.map_err(|e| OpenError::Io(std::io::Error::other(format!("{e:?}"))))?;
        // Known here now, and only now: at the next launch it's nothing, unless someone came to it.
        let mut used = SystemTime::now();
        let outline = Box::new(store::outline(&self.root, &session, &mut used)?);
        sessions.insert(session, Session { outline, used });
        Ok(())
    }

    /// Opens a session to go on with it. It isn't paused any more then.
    pub fn take(&self, session: &str) -> Result<(Store, store::Contents), OpenError> {
        let mut sessions = self.sessions();
        let opened = Store::open(&self.root, session)?;
        sessions.remove(session);
        Ok(opened)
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
                at: s.outline.moved().map(|moved| moved.name.clone()),
                what,
            };
            // A file on another computer can't be looked at from here. It's never said to have
            // moved, and never known to have everything.
            let path = s.outline.path();
            let nowhere = path.is_none();
            let path = path.filter(|p| Path::new(p).is_absolute());
            let there = path.as_deref().map(|p| Path::new(p).try_exists());
            // There's no file to open it from, so it's offered each time until it's opened or deleted.
            // (One that's someone else's is in Shared with me.)
            let theirs = s.outline.head.guest.is_some();
            if nowhere && !theirs {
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
        let (store, _) = paused.take("two").unwrap();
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
