//! Documents shared from here that are paused: finding the one a file belongs to when it's opened,
//! going on with it, and clearing away what's too old (`store.rs` has the files).
//!
//! A document is known by its file's path. Opening that file goes on sharing it, unless something
//! else changed the file meanwhile. Then the person chooses between the two ([`Found::Changed`]),
//! and nothing is taken away before they have.
//!
//! No session goes away by itself with changes that may be nowhere else. At launch, one that hasn't
//! been used for 14 days is deleted if the document's file has everything in it, and the person is
//! asked about any other ([`at_launch`]).

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::server::Server;
use super::store::{self, Contents, Fate, Left, Note, OnDisk, OpenError, Record, Store};

/// Closing a document's tab writes the last of its session. Opening it again waits this long for
/// that.
const CLOSING: Duration = Duration::from_secs(3);

/// What `find` needs of a session's log, and the log it read that from: a log is read whole, which
/// is too much for each time a document is opened.
#[derive(Clone)]
struct Known {
    size: u64,
    used: SystemTime,
    /// The document's file. Empty for one that can't go on.
    paths: Vec<String>,
}

/// By the session's folder. Only of folders that are there, so there are as many as those.
static KNOWN: LazyLock<Mutex<HashMap<PathBuf, Known>>> = LazyLock::new(Default::default);

/// Whether a session goes on when its document is open again: only one that people could join. What
/// agents were in alone ended with them.
fn can_go_on(contents: &Contents) -> bool {
    let code = |r: &Record| matches!(r, Record::Note(Note::Code { .. }));
    contents.records.iter().any(code) && !contents.ended()
}

fn same_file(a: &str, b: &str) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// The session paused for the document at `path`, and that file as the session names it. Of
/// several, the one used last.
fn find(root: &Path, path: &str) -> io::Result<Option<(String, String)>> {
    let mut known = KNOWN.lock().unwrap();
    let before = std::mem::take(&mut *known);
    let mut best: Option<(SystemTime, String, String)> = None;
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        entries => entries?,
    };
    // Another folder's stay known: tests have more than one.
    known.extend(
        before
            .iter()
            .filter(|(dir, _)| dir.parent() != Some(root))
            .map(|(d, k)| (d.clone(), k.clone())),
    );
    for entry in entries {
        let dir = entry?.path();
        let name = dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let Some(session) = name.strip_prefix("host-").filter(|s| !s.ends_with(".bad")) else {
            continue;
        };
        let Ok(log) = fs::metadata(dir.join("log")) else {
            continue;
        };
        let (size, used) = (log.len(), log.modified()?);
        let read = before
            .get(&dir)
            .filter(|k| (k.size, k.used) == (size, used))
            .cloned();
        let read = match read {
            Some(read) => read,
            None => match store::peek(root, session) {
                Ok(contents) => {
                    let mut paths = contents.paths();
                    paths.retain(|_| can_go_on(&contents));
                    let paths = paths.into_iter().map(str::to_owned).collect();
                    Known { size, used, paths }
                }
                // Not remembered: it may be open only for a moment longer.
                Err(OpenError::Busy) => continue,
                Err(_) => Known {
                    size,
                    used,
                    paths: Vec::new(),
                },
            },
        };
        let own = read.paths.iter().find(|p| same_file(p, path)).cloned();
        if let Some(own) = own.filter(|_| best.as_ref().is_none_or(|(b, ..)| used > *b)) {
            best = Some((used, session.to_owned(), own));
        }
        known.insert(dir, read);
    }
    Ok(best.map(|(_, session, own)| (session, own)))
}

/// What to do about the file when it isn't as the session last knew it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Ask,
    /// Go on sharing, and leave the file until the next save replaces it.
    Shared,
}

/// What's paused for a document.
pub enum Found {
    Nothing,
    /// Something else changed the file since the session last knew it. Its name.
    Changed(String),
    Open(Box<Opened>),
}

/// A session to go on with.
pub struct Opened {
    pub store: Store,
    pub contents: Contents,
    /// The file has everything that's in the session.
    pub saved: bool,
}

/// Opens the session paused for the document at `path`. `sha` is what the file holds, for one that
/// can't be read from here.
pub fn open(
    root: &Path,
    path: &str,
    sha: Option<&str>,
    choice: Choice,
) -> Result<Found, OpenError> {
    let Some((store, mut contents, own)) = take(root, path)? else {
        return Ok(Found::Nothing);
    };
    // What's there now: the page may have read it a while ago, or opened what a crash left.
    let sha = digest(path).or(sha.map(str::to_owned));
    let sha = sha.as_deref();
    match contents.on_disk(&own, sha) {
        OnDisk::Holds(_) => {}
        // Said now, so that it's known after the next save too.
        OnDisk::Unnoted(_, note) => {
            // If it can't be written, the session's next change says so.
            let _ = store.write(&Record::Note(note.clone()));
            contents.records.push(Record::Note(note));
        }
        // It was shared with more than its file had, and that was never saved.
        OnDisk::Changed if !contents.had_a_save() => {}
        OnDisk::Changed if choice == Choice::Shared => {}
        OnDisk::Changed => {
            // Let go of before the person can answer.
            let _ = store.close().wait();
            return Ok(Found::Changed(contents.head.session));
        }
    }
    Ok(Found::Open(Box::new(Opened {
        saved: contents.all_saved(&own, sha),
        store,
        contents,
    })))
}

/// How the document goes on.
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum Resumed {
    Changed {
        session: String,
    },
    Open {
        session: String,
        token: String,
        host_key: String,
        /// For the host's own connection.
        local_url: String,
        /// Whether the file has everything the document has.
        saved: bool,
    },
}

/// Has `server` go on with a session. `None` when it has it already.
pub fn go_on(server: &Server, opened: Opened) -> Option<Resumed> {
    let head = &opened.contents.head;
    let (port, session) = (server.port(), &head.session);
    let resumed = Resumed::Open {
        local_url: format!("ws://127.0.0.1:{port}/v1/{session}"),
        session: session.clone(),
        token: head.token.clone(),
        host_key: head.host_key.clone().unwrap_or_default(),
        saved: opened.saved,
    };
    let gone_on = server.resume(opened.store, &opened.contents);
    gone_on.then_some(resumed)
}

/// Opens what `find` finds, once it's closed. `None` when nothing is there, or it's open here or in
/// another Writan.
fn take(root: &Path, path: &str) -> Result<Option<(Store, Contents, String)>, OpenError> {
    let until = Instant::now() + CLOSING;
    loop {
        // Before looking, so that one that has just closed is found.
        let wait = super::keep::closing() && Instant::now() < until;
        if let Some((session, own)) = find(root, path)? {
            match Store::open(root, &session) {
                Ok((store, contents)) => return Ok(Some((store, contents, own))),
                Err(OpenError::Busy) => {}
                Err(e) => return Err(e),
            }
        }
        if !wait {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A session the person has to decide about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Old {
    /// Its folder's name, for `store::forget` and `store::keep_longer`.
    pub folder: String,
    /// The document's title and file, if the session can be read.
    pub name: Option<String>,
    pub path: Option<String>,
}

fn digest(path: &str) -> Option<String> {
    let digest = Sha256::digest(fs::read(path).ok()?);
    Some(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// What a launch finds.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct AtLaunch {
    /// The files of the documents that go on when they're open again.
    pub paths: Vec<String>,
    pub old: Vec<Old>,
}

/// At launch: takes away sessions that ended, and those not used for 14 days whose documents have
/// everything in them. The person is asked about the others that old.
pub fn at_launch(root: &Path, now: SystemTime) -> io::Result<AtLaunch> {
    let mut found = AtLaunch::default();
    store::left(root, |left| {
        let (folder, used, contents) = match left {
            Left::Paused(contents, used) => {
                let folder = format!("host-{}", contents.head.session);
                (folder, used, Some(contents))
            }
            Left::Bad(folder, used) => (folder, used, None),
        };
        let paths = contents.iter().flat_map(|c| c.paths());
        let paths: Vec<String> = paths.map(str::to_owned).collect();
        // Reading the document is only for one that's old enough.
        let saved = || {
            let saved = |c: &Contents, p: &String| c.all_saved(p, digest(p).as_deref());
            let contents = contents.as_ref();
            contents.is_some_and(|c| paths.iter().any(|p| saved(c, p)))
        };
        match store::fate(saved, used, now) {
            Fate::Keep if contents.as_ref().is_some_and(|c| can_go_on(c)) => {
                found.paths.extend(paths);
            }
            Fate::Keep => {}
            Fate::Delete => drop(store::forget(root, &folder)),
            Fate::Ask => found.old.push(Old {
                folder,
                name: contents.map(|c| c.head.name),
                path: paths.into_iter().next(),
            }),
        }
    })?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collab::store::{chain, Head, Op, VERSION};

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    struct Desk {
        tmp: tempfile::TempDir,
        root: PathBuf,
    }

    fn desk() -> Desk {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("collab");
        Desk { tmp, root }
    }

    fn sha(text: &str) -> String {
        let digest = Sha256::digest(text);
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn change(seq: u64) -> Record {
        let entry =
            |seq| format!(r#"{{"seq":{seq},"client":"c","id":"c:{seq}","base":0,"steps":{{}}}}"#);
        let before = (1..seq).fold("e".to_owned(), |h, seq| chain(&h, &entry(seq)));
        Record::Op(Op::after(&before, &entry(seq)).unwrap())
    }

    fn code() -> Record {
        let (code, key) = ("012345".into(), "k".into());
        Record::Note(Note::Code {
            code,
            key,
            secret: None,
            url: None,
        })
    }

    impl Desk {
        /// A document's file, with that in it.
        fn file(&self, name: &str, text: &str) -> String {
            let path = self.tmp.path().join(name);
            fs::write(&path, text).unwrap();
            path.to_str().unwrap().to_owned()
        }

        /// A session of the document at `path`, shared when that had `opened` in it.
        fn session(&self, session: &str, path: &str, opened: Option<&str>, records: &[Record]) {
            let head = Head {
                v: VERSION,
                session: session.into(),
                epoch: "e".into(),
                seq: 0,
                engine: "an older one".into(),
                version: "1.2.0".into(),
                kind: "docx".into(),
                name: "Budget.docx".into(),
                token: "t".into(),
                client: "c".into(),
                client_key: "ck".into(),
                path: Some(path.into()),
                sha: opened.map(sha),
                host_key: Some("hk".into()),
            };
            let store = Store::create(&self.root, &head, b"opening").unwrap();
            for record in records {
                store.write(record).unwrap();
            }
            store.close().wait().unwrap();
        }

        /// The document is opened, with that in it: what was paused for it.
        fn opened(&self, path: &str, text: &str, choice: Choice) -> Found {
            fs::write(path, text).unwrap();
            open(&self.root, path, None, choice).unwrap()
        }

        fn folders(&self) -> Vec<String> {
            let all = fs::read_dir(&self.root).unwrap();
            let names = all.map(|e| e.unwrap().file_name().into_string().unwrap());
            let mut names: Vec<_> = names.filter(|n| n.starts_with("host-")).collect();
            names.sort();
            names
        }

        /// The session was last written that long ago.
        fn aged(&self, session: &str, age: Duration) {
            let log = self.root.join(format!("host-{session}")).join("log");
            let log = fs::File::options().write(true).open(log).unwrap();
            log.set_modified(SystemTime::now() - age).unwrap();
        }
    }

    /// What was found, and whether the document is all saved.
    fn seen(found: &Found) -> (&str, bool) {
        match found {
            Found::Nothing => ("nothing", false),
            Found::Changed(_) => ("changed", false),
            Found::Open(o) => ("open", o.saved),
        }
    }

    fn close(found: Found) {
        if let Found::Open(o) = found {
            o.store.close().wait().unwrap();
        }
    }

    #[test]
    fn a_crash_at_any_point_of_a_save_asks_nothing_and_loses_nothing() {
        let desk = desk();
        let path = desk.file("a.docx", "");
        let save = Note::Save {
            seq: 1,
            sha: sha("new"),
            old: Some(sha("old")),
            path: path.clone(),
        };
        let saved = Note::Saved {
            seq: 1,
            sha: sha("new"),
            path: path.clone(),
        };
        let (save, saved) = (Record::Note(save), Record::Note(saved));
        let steps: [(&str, Vec<Record>, &str, bool); 5] = [
            ("before it", vec![], "old", false),
            ("once it was noted", vec![save.clone()], "old", false),
            (
                "once the file was replaced",
                vec![save.clone()],
                "new",
                true,
            ),
            (
                "once that was noted",
                vec![save.clone(), saved.clone()],
                "new",
                true,
            ),
            (
                "and one more change",
                vec![save, saved, change(2)],
                "new",
                false,
            ),
        ];
        for (i, (when, rest, on_disk, all)) in steps.into_iter().enumerate() {
            let session = format!("s{i}");
            let records = [vec![code(), change(1)], rest].concat();
            desk.session(&session, &path, Some("old"), &records);
            let Found::Open(o) = desk.opened(&path, on_disk, Choice::Ask) else {
                panic!("{when}");
            };
            assert_eq!(o.saved, all, "{when}");
            assert_eq!(
                o.contents.last_seq(),
                records
                    .iter()
                    .filter(|r| matches!(r, Record::Op(_)))
                    .count() as u64
            );
            // A save that wasn't noted is now, so that it's known after the next one too.
            let last = o.contents.last_save();
            assert_eq!(last.is_some(), on_disk == "new", "{when}");
            o.store.close().wait().unwrap();
            assert_eq!(store::peek(&desk.root, &session).unwrap().last_save(), last);
            store::forget(&desk.root, &format!("host-{session}")).unwrap();
        }
    }

    #[test]
    fn a_file_changed_on_both_sides_is_the_persons_to_choose() {
        let desk = desk();
        let path = desk.file("a.docx", "");
        desk.session("doc", &path, Some("old"), &[code(), change(1)]);
        let before = fs::read(desk.root.join("host-doc/log")).unwrap();
        // However often it's opened before they have.
        for _ in 0..2 {
            let found = desk.opened(&path, "someone else's", Choice::Ask);
            assert!(matches!(&found, Found::Changed(s) if s == "doc"));
        }
        assert_eq!(fs::read(desk.root.join("host-doc/log")).unwrap(), before);
        // Back as it was, there's no question.
        let same = desk.opened(&path, "old", Choice::Ask);
        assert_eq!(seen(&same), ("open", false));
        close(same);
        let shared = desk.opened(&path, "someone else's", Choice::Shared);
        assert_eq!(seen(&shared), ("open", false));
        // It's open now, so another tab with the same file isn't it.
        assert_eq!(
            seen(&desk.opened(&path, "old", Choice::Ask)),
            ("nothing", false)
        );
        close(shared);
        store::forget(&desk.root, "host-doc").unwrap();
        assert_eq!(
            seen(&desk.opened(&path, "old", Choice::Ask)),
            ("nothing", false)
        );
    }

    #[test]
    fn only_a_document_people_could_join_goes_on() {
        let desk = desk();
        let path = desk.file("a.docx", "");
        // Its agents are gone.
        desk.session("agents", &path, Some("old"), &[change(1)]);
        assert_eq!(
            seen(&desk.opened(&path, "old", Choice::Ask)),
            ("nothing", false)
        );
        // It was shared with what wasn't saved, and never was: the file is as it was then.
        let unsaved = desk.file("b.docx", "");
        desk.session("unsaved", &unsaved, None, &[code()]);
        assert_eq!(
            seen(&desk.opened(&unsaved, "old", Choice::Ask)),
            ("open", false)
        );
        assert_eq!(
            seen(&desk.opened(&desk.file("c.docx", ""), "old", Choice::Ask)),
            ("nothing", false)
        );
        assert_eq!(desk.folders(), ["host-agents", "host-unsaved"]);
    }

    #[test]
    fn the_file_is_found_by_its_last_name_and_the_last_session_wins() {
        let desk = desk();
        let (a, b) = (desk.file("a.docx", ""), desk.file("b.docx", ""));
        // Saved as another file while it was shared.
        let to = |path: &str| Note::Save {
            seq: 0,
            sha: sha("copy"),
            old: None,
            path: path.into(),
        };
        let done = Note::Saved {
            seq: 0,
            sha: sha("copy"),
            path: b.clone(),
        };
        let records = [code(), Record::Note(to(&b)), Record::Note(done)];
        desk.session("moved", &a, Some("old"), &records);
        assert_eq!(
            seen(&desk.opened(&a, "old", Choice::Ask)),
            ("nothing", false)
        );
        desk.session("older", &b, Some("copy"), &[code(), change(1)]);
        desk.aged("older", DAY);
        let Found::Open(o) = desk.opened(&b, "copy", Choice::Ask) else {
            panic!()
        };
        assert_eq!((o.contents.head.session.as_str(), o.saved), ("moved", true));
        // The older one doesn't stand in for it while it's open.
        let twice = desk.opened(&b, "copy", Choice::Ask);
        assert_eq!(seen(&twice), ("nothing", false));
        o.store.close().wait().unwrap();
        store::forget(&desk.root, "host-moved").unwrap();
        // Through a link to it as well.
        #[cfg(unix)]
        {
            let link = desk.tmp.path().join("link.docx");
            std::os::unix::fs::symlink(&b, &link).unwrap();
            let found = desk.opened(link.to_str().unwrap(), "copy", Choice::Ask);
            assert!(matches!(found, Found::Open(o) if o.contents.head.session == "older"));
        }
    }

    #[test]
    fn a_session_thats_still_closing_is_waited_for() {
        let desk = desk();
        let path = desk.file("a.docx", "");
        desk.session("doc", &path, Some("old"), &[code()]);
        let (store, _) = Store::open(&desk.root, "doc").unwrap();
        crate::collab::keep::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            store.close().wait().unwrap();
        });
        assert_eq!(
            seen(&desk.opened(&path, "old", Choice::Ask)),
            ("open", true)
        );
    }

    /// No launch deletes changes that may be nowhere else, however old they are.
    #[test]
    fn a_launch_only_deletes_old_sessions_that_are_all_in_their_files() {
        let desk = desk();
        let saved = desk.file("saved.docx", "old");
        let changed = desk.file("changed.docx", "someone else's");
        let gone = desk
            .tmp
            .path()
            .join("gone.docx")
            .to_str()
            .unwrap()
            .to_owned();
        desk.session("saved", &saved, Some("old"), &[code()]);
        desk.session("unsaved", &saved, Some("old"), &[code(), change(1)]);
        desk.session("agents", &saved, Some("old"), &[change(1)]);
        desk.session("changed", &changed, Some("old"), &[code()]);
        desk.session("gone", &gone, Some("old"), &[code()]);
        desk.session("bad", &saved, Some("old"), &[code()]);
        let log = desk.root.join("host-bad/log");
        let mut bytes = fs::read(&log).unwrap();
        bytes[30] ^= 1;
        fs::write(&log, bytes).unwrap();
        let now = SystemTime::now();
        assert_eq!(at_launch(&desk.root, now + DAY * 13).unwrap().old, []);
        assert_eq!(desk.folders().len(), 6);
        let ask = || {
            let mut ask = at_launch(&desk.root, now + DAY * 15).unwrap().old;
            ask.sort_by(|a, b| a.folder.cmp(&b.folder));
            ask
        };
        // It asks again at the next launch, until it's answered.
        for _ in 0..2 {
            let folders: Vec<_> = ask().into_iter().map(|o| o.folder).collect();
            let want = [
                "host-agents",
                "host-bad.1.bad",
                "host-changed",
                "host-gone",
                "host-unsaved",
            ];
            assert_eq!(folders, want);
            assert_eq!(desk.folders(), want);
        }
        let all = ask();
        assert_eq!((&all[1].name, &all[1].path), (&None, &None));
        assert_eq!(all[3].name.as_deref(), Some("Budget.docx"));
        assert_eq!(all[3].path.as_ref(), Some(&gone));
        store::forget(&desk.root, &all[1].folder).unwrap();
        let later = now + DAY * 15;
        let log = desk.root.join("host-gone/log");
        fs::File::options()
            .write(true)
            .open(log)
            .unwrap()
            .set_modified(later)
            .unwrap();
        let folders: Vec<_> = ask().into_iter().map(|o| o.folder).collect();
        assert_eq!(folders, ["host-agents", "host-changed", "host-unsaved"]);
    }
}
