//! The copies of documents others share with this person, kept so that they can open one while its
//! host is away, and so that what they typed still arrives after they quit. See
//! `docs/internals/collaboration-connections.md` ("When a guest quits or crashes").
//!
//! `<app data>/collab/guests/host-<id>/` has the same `log` as a host's session (`store.rs`): the
//! document as everyone opened it, and every change this copy heard. Beside it, `unsent.json` has
//! the person's changes that the host hasn't sent back, as the engine gave them (`collabUnsent`).
//! Both are secrets, like a host's.
//!
//! **Everything happens on one thread**, in the order it's asked: a change that's heard is in the log
//! before the unsent changes that were made on top of it are written. Nobody who's typing or
//! listening waits for the disk.
//!
//! **Losing any of this never disturbs the document that's open.** A copy that can't be kept is
//! forgotten, and the page then does what it did before there were any: crash recovery keeps the
//! person's copy as a document of their own.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::names::Name;
use super::paused::Paused;
use super::relay::{decode_binary_envelope, encode_binary_envelope, Bytes, Next, NEXT};
use super::store::{
    self, AsGuest, Contents, Fate, Head, History, Note, Op, OpenError, Record, Store, VERSION,
};

const UNSENT: &str = "unsent.json";
/// Who counts when whoever has the session is lost, as the copy heard it last.
const NEXT_FILE: &str = "next.json";
/// `true` while it has changes the others lack, though none of them is unsent: they were taken while the session was on this
/// computer, and others went on without it.
const LEFT_FILE: &str = "left.json";

/// Which copy a connection is for.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Who {
    /// The document's id in Shared with me (`shared.rs`).
    pub id: String,
    pub client: String,
    pub client_key: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub version: String,
}

/// The person's changes that the host hasn't sent back, made on top of change `seq`, named `h`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Unsent {
    pub seq: u64,
    pub h: String,
    /// Changes that came after that one in a history that isn't followed any more, anyone's, which this copy has to bring
    /// to the one that is: the relay's entries with U+001E between them, which is in no JSON ([`Guests::back`]). The person's own are on top.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub brings: String,
    /// The engine's JSON, as text: JavaScript can't hold all its numbers.
    pub changes: String,
}

impl Unsent {
    fn is_empty(&self) -> bool {
        self.brings.is_empty() && self.changes.trim() == "[]"
    }
}

/// A copy whose person hasn't opened it for long, with changes that never arrived.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Waiting {
    pub id: String,
    pub name: String,
}

/// What a connection hears.
pub enum Heard {
    Text(String),
    Binary(Vec<u8>),
}

/// A welcome, as far as it's kept.
#[derive(Deserialize)]
struct Welcome<'a> {
    #[serde(default)]
    epoch: Option<String>,
    #[serde(default)]
    h: Option<String>,
    session: Session,
    #[serde(borrow)]
    ops: Vec<&'a RawValue>,
}

#[derive(Serialize, Deserialize)]
struct Session {
    name: String,
    kind: String,
}

/// A kept copy, for the page, with the document's bytes after it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct KeptOut<'a> {
    t: &'static str,
    session: Session,
    seq: u64,
    h: &'a str,
    client: &'a str,
    client_key: &'a str,
    ops: Vec<Box<RawValue>>,
    unsent: Option<Unsent>,
}

/// One that's open here.
struct Copy {
    store: Store,
    history: History,
}

type Job = Box<dyn FnOnce(&mut Copies) + Send>;

struct Copies {
    root: PathBuf,
    open: HashMap<String, Copy>,
}

/// The kept copies. Each call only hands its job to their thread.
pub struct Guests {
    jobs: Mutex<Sender<Job>>,
}

/// The folder's name for a document's id, which has other computers' text in it.
fn key(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

impl Guests {
    pub fn new(root: PathBuf) -> Arc<Guests> {
        let (jobs, todo) = channel::<Job>();
        let thread = std::thread::Builder::new().name("collab-guests".into());
        // Without a thread every job is dropped, and so is who waits for its answer.
        let _ = thread.spawn(move || {
            let mut copies = Copies {
                root,
                open: HashMap::new(),
            };
            for job in todo {
                job(&mut copies);
            }
        });
        Arc::new(Guests {
            jobs: Mutex::new(jobs),
        })
    }

    fn ask(&self, job: impl FnOnce(&mut Copies) + Send + 'static) {
        let _ = self.jobs.lock().unwrap().send(Box::new(job));
    }

    /// Asks and waits. Not where that can't wait for the disk.
    fn wait<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Copies) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (tell, told) = channel();
        self.ask(move |copies| drop(tell.send(job(copies))));
        told.recv()
            .map_err(|_| "Writan can't keep copies of shared documents.".to_owned())?
    }

    /// The relay said something to a copy, before the page hears it.
    pub fn hear(&self, who: &Who, heard: Heard) {
        let wanted = match &heard {
            Heard::Text(text) => [OP, WELCOME, NEXT].iter().any(|t| text.starts_with(t)),
            Heard::Binary(_) => true,
        };
        if wanted {
            let who = who.clone();
            self.ask(move |copies| copies.hear(&who, &heard));
        }
    }

    /// Keeps the person's unsent changes in place of those from before. Returns once they're on
    /// disk.
    pub fn keep_unsent(&self, id: &str, unsent: Unsent) -> Result<(), String> {
        let (tell, told) = channel();
        let id = id.to_owned();
        self.ask(move |copies| {
            let failed = tell.clone();
            let done = move |kept: Result<(), String>| drop(tell.send(kept));
            if let Err(e) = copies.keep_unsent(&id, &unsent, done) {
                let _ = failed.send(Err(e));
            }
        });
        told.recv().unwrap_or(Err(GONE.to_owned()))
    }

    /// Opens a kept copy for the page to go on with: a binary envelope like a welcome's. `None`
    /// when there's none, and an error for the person when changes of theirs went with it.
    pub fn open(&self, id: &str) -> Result<Option<Bytes>, String> {
        let id = id.to_owned();
        self.wait(move |copies| copies.open(&id))
    }

    /// The relay has another history, of which these are some of the `names`, with their numbers. The copy goes back to the
    /// last change both have, and what it had after that becomes unsent ([`Unsent::brings`]), so that nothing is lost. Then
    /// it opens as with [`Guests::open`]. `None` when they have nothing in common.
    pub fn back(&self, id: &str, names: Vec<(u64, String)>) -> Result<Option<Bytes>, String> {
        let id = id.to_owned();
        self.wait(move |copies| copies.back(&id, &names))
    }

    /// A copy as it's kept, with everything it heard so far, to go on with as its host.
    pub fn contents(&self, id: &str) -> Result<Contents, String> {
        let id = id.to_owned();
        self.wait(move |copies| copies.contents(&id))
    }

    /// Keeps a copy of a session that was this person's, and someone else has now, as `who`, and has it open. One that's here
    /// already stays, unless it's from an earlier time and has nothing that the session doesn't.
    pub fn follow(&self, who: Who, session: Contents) -> Result<(), String> {
        self.wait(move |copies| copies.follow(&who, &session, false).map(drop))
    }

    /// Others went on without this computer, which had this `session` for its owner. This person's copy of it has to bring
    /// what's in it, also when Writan stops before that.
    pub fn leave(&self, session: Contents) -> Result<(), String> {
        let guest = session.head.guest.clone().ok_or(GONE)?;
        let who = Who {
            id: guest.id,
            client: guest.client,
            client_key: guest.client_key,
            engine: session.head.engine.clone(),
            version: session.head.version.clone(),
        };
        self.wait(move |copies| {
            let was_open = copies.open.contains_key(&who.id);
            let left = copies.leave(&who, session, was_open);
            if !was_open {
                copies.close(&who.id);
            }
            left
        })
    }

    /// Does that for every session it's due for ([`Paused::bring_left`]). The copies that have everything now, by their ids.
    pub fn bring_left(&self, paused: &Paused) -> Vec<String> {
        let ids = RefCell::new(Vec::new());
        paused.bring_left(|session| {
            let id = session.head.guest.as_ref().map(|g| g.id.clone());
            self.leave(session)?;
            ids.borrow_mut().extend(id);
            Ok(())
        });
        ids.into_inner()
    }

    /// The copies that still have to do that, by their ids.
    pub fn left(&self) -> Vec<String> {
        let left = self.wait(|copies| {
            let all = store::list(&copies.root).unwrap_or_default().into_iter();
            let id = |folder: String| {
                let outline = store::outline(&copies.root, &folder, &mut SystemTime::now()).ok()?;
                Some(outline.head.guest?.id)
            };
            let left = all.filter(|folder| copies.is_marked(folder));
            Ok(left.filter_map(id).collect())
        });
        left.unwrap_or_default()
    }

    /// Whether the person has changes to it that never arrived.
    pub fn has_unsent(&self, id: &str) -> bool {
        let id = id.to_owned();
        let has = self.wait(move |copies| Ok(copies.dir(&id).exists() && copies.has_unsent(&id)));
        has.unwrap_or(false)
    }

    /// Who counts when whoever has the session is lost (`lost.rs`), as this copy heard it last.
    pub fn next(&self, id: &str) -> Option<Next> {
        let id = id.to_owned();
        let next = self.wait(move |copies| {
            let next = store::read_beside(&copies.root, &key(&id), NEXT_FILE);
            next.map_err(|e| e.to_string())
        });
        Next::read(std::str::from_utf8(&next.ok()??).ok()?)
    }

    /// The document's tab closed. What's kept stays.
    pub fn close(&self, id: &str) {
        let id = id.to_owned();
        self.ask(move |copies| copies.close(&id));
    }

    /// Its sharing is over for this person, or they left: nothing of it stays.
    pub fn forget(&self, id: &str) {
        let id = id.to_owned();
        self.ask(move |copies| copies.forget(&id));
    }

    /// At launch: deletes the copies nobody opened for 14 days, but for those with changes that never
    /// arrived, which the person is asked about.
    pub fn check(&self, now: SystemTime) -> Vec<Waiting> {
        let waiting = self.wait(move |copies| Ok(copies.check(now)));
        waiting.unwrap_or_default()
    }

    /// Counts one as opened now.
    pub fn keep_longer(&self, id: &str) {
        let id = id.to_owned();
        self.ask(move |copies| drop(store::keep_longer(&copies.root, &key(&id))));
    }

    /// Before quitting: what was asked so far is done, and on disk.
    pub fn settle(&self) {
        let _ = self.wait(|copies| {
            for (_, copy) in copies.open.drain() {
                let _ = copy.store.close().wait();
            }
            Ok(())
        });
    }
}

const GONE: &str = "This copy isn't kept any more.";
const LOST: &str = "The copy Writan kept of this document can't be read, so the last changes you made in it are lost.";
/// How the relay's changes and its welcome start.
const OP: &str = r#"{"t":"op","h":""#;
const WELCOME: &str = r#"{"t":"welcome""#;

impl Copies {
    fn dir(&self, id: &str) -> PathBuf {
        self.root.join(format!("host-{}", key(id)))
    }

    fn hear(&mut self, who: &Who, heard: &Heard) {
        let kept = match heard {
            // Its tab closed, and the connection does next.
            Heard::Text(_) if !self.open.contains_key(&who.id) => return,
            Heard::Text(text) if text.starts_with(NEXT) => {
                let store = &self.open[&who.id].store;
                // Without it, it's told anew once it's connected.
                let _ = store.replace(NEXT_FILE, text.clone().into_bytes(), |_| {});
                return;
            }
            Heard::Text(text) => match text.strip_prefix(OP) {
                Some(rest) => op(rest).map_or(Err(GONE.to_owned()), |(h, entry)| {
                    self.add(&who.id, h, &entry)
                }),
                None => self.welcome(who, text, None),
            },
            Heard::Binary(frame) => match decode_binary_envelope(frame) {
                Some((header, opening)) => self.welcome(who, header, Some(opening)),
                None => return,
            },
        };
        // It goes on without, and what's there of it isn't the document any more. The person's
        // changes stay, if there are any.
        if kept.is_err() && !self.has_unsent(&who.id) {
            self.forget(&who.id);
        }
    }

    fn welcome(&mut self, who: &Who, header: &str, opening: Option<&[u8]>) -> Result<(), String> {
        let welcome: Welcome = serde_json::from_str(header).map_err(|e| e.to_string())?;
        // A host from before changes had names.
        let (Some(epoch), Some(h)) = (welcome.epoch, welcome.h) else {
            return Ok(());
        };
        if let Some(opening) = opening {
            // Someone joined anew what they have changes to that never arrived. Those stay.
            if !self.open.contains_key(&who.id) && self.has_unsent(&who.id) {
                return Ok(());
            }
            self.forget(&who.id);
            let head = Head {
                v: VERSION,
                session: key(&who.id),
                epoch: epoch.clone(),
                engine: who.engine.clone(),
                version: who.version.clone(),
                kind: welcome.session.kind,
                name: welcome.session.name,
                token: String::new(),
                host_key: String::new(),
                path: None,
                sha: None,
                unsaved: false,
                guest: Some(AsGuest {
                    id: who.id.clone(),
                    client: who.client.clone(),
                    client_key: who.client_key.clone(),
                    home: None,
                }),
            };
            let store = Store::create(&self.root, &head, opening).map_err(|e| format!("{e:?}"))?;
            let history = History::new(epoch);
            self.open.insert(who.id.clone(), Copy { store, history });
        }
        let copy = self.open.get_mut(&who.id).ok_or(GONE)?;
        for entry in welcome.ops {
            copy.add(None, entry.get())?;
        }
        // It's the same history as the host's, to the last change.
        if copy.history.name(copy.history.last()) == Some(h) {
            if self.is_left(&who.id) {
                let store = &self.open[&who.id].store;
                let _ = store.replace(LEFT_FILE, b"false".to_vec(), |_| {});
            }
            Ok(())
        } else {
            Err(GONE.into())
        }
    }

    fn add(&mut self, id: &str, h: &str, entry: &str) -> Result<(), String> {
        let copy = self.open.get_mut(id).ok_or(GONE)?;
        copy.add(Some(h), entry)
    }

    fn keep_unsent(
        &mut self,
        id: &str,
        unsent: &Unsent,
        done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> Result<(), String> {
        let copy = self.open.get(id).ok_or(GONE)?;
        // They'd be put on another document than they were made on.
        if copy.history.name(unsent.seq).as_ref() != Some(&unsent.h) {
            return Err(GONE.into());
        }
        let json = serde_json::to_vec(unsent).map_err(|e| e.to_string())?;
        let told = move |kept: Result<(), _>| done(kept.map_err(|e| format!("{e:?}")));
        let asked = copy.store.replace(UNSENT, json, told);
        asked.map_err(|e| format!("{e:?}"))
    }

    fn back(&mut self, id: &str, names: &[(u64, String)]) -> Result<Option<Bytes>, String> {
        let history = &self.open.get(id).ok_or(GONE)?.history;
        let both = |(seq, h): &&(u64, String)| history.name(*seq).as_ref() == Some(h);
        let Some((to, h)) = names.iter().filter(both).max_by_key(|n| n.0) else {
            return Ok(None);
        };
        let unsent = self.unsent(id).map_err(|e| e.to_string())?;
        let last = history.last();
        // The page has just written it, on top of all there is.
        let changes = match unsent {
            None => "[]".to_owned(),
            Some(u) if u.seq == last && u.brings.is_empty() => u.changes,
            Some(_) => return Err(GONE.into()),
        };
        let kept = self.contents(id)?;
        // An older Writan would cut off one of its own files at the record for that, and lose the rest.
        if kept.head.v < VERSION {
            return Ok(None);
        }
        let beyond = kept.records.into_iter();
        let beyond: Vec<String> = beyond
            .filter_map(|r| match r {
                Record::Op(op) if op.seq > *to => Some(op.into_entry()),
                _ => None,
            })
            .collect();
        // One without a name would be there once for everyone who brings it.
        if !beyond.iter().all(|entry| Name::of(entry).is_some()) {
            return Ok(None);
        }
        let unsent = Unsent {
            seq: *to,
            h: h.clone(),
            brings: beyond.join("\u{1e}"),
            changes,
        };
        let json = serde_json::to_vec(&unsent).map_err(|e| e.to_string())?;
        let store = &self.open.get(id).ok_or(GONE)?.store;
        // In this order: stopped in between, it has all of it twice, by the same names, and does this again.
        let (tell, told) = channel();
        let too = tell.clone();
        let failed = |e| format!("{e:?}");
        let kept = store.replace(UNSENT, json, move |kept| drop(tell.send(kept)));
        kept.map_err(failed)?;
        told.recv().map_err(|_| GONE)?.map_err(failed)?;
        let back = Record::Note(Note::Back { to: *to });
        let kept = store.append(&back, move |kept| drop(too.send(kept)));
        kept.map_err(failed)?;
        told.recv().map_err(|_| GONE)?.map_err(failed)?;
        self.open(id)
    }

    fn contents(&mut self, id: &str) -> Result<Contents, String> {
        // What waits is written before the store lets go.
        if let Some(copy) = self.open.remove(id) {
            copy.store.close().wait().map_err(|e| format!("{e:?}"))?;
        }
        let (store, contents) = Store::open(&self.root, &key(id)).map_err(|e| format!("{e:?}"))?;
        let mut history = History::new(contents.head.epoch.clone());
        for op in contents.ops() {
            history.push(&op.clone().into_entry());
        }
        self.open.insert(id.to_owned(), Copy { store, history });
        Ok(contents)
    }

    /// See [`Guests::leave`].
    fn leave(&mut self, who: &Who, session: Contents, is_open: bool) -> Result<(), String> {
        let last = session.ops().next_back().map(|op| (op.seq, op.h.clone()));
        if is_open || self.contents(&who.id).is_ok() {
            let history = &self.open.get(&who.id).ok_or(GONE)?.history;
            let is_there = last.is_some_and(|(seq, h)| history.name(seq) == Some(h));
            // It can have been brought already, by a tab or someone else. A tab can be about to.
            if !is_there && self.has_all(&who.id, &session, is_open)? {
                return Ok(());
            }
            // Or it never had it, and then it's looked at again once that's closed.
            if !is_there && is_open {
                return Err("a tab has it open without that".into());
            }
        }
        let has_it = is_open || self.follow(who, &session, true)?;
        let copy = self.open.get(&who.id).ok_or(GONE)?;
        let (tell, told) = channel();
        let kept = copy
            .store
            .replace(LEFT_FILE, b"true".to_vec(), move |kept| {
                drop(tell.send(kept));
            });
        kept.map_err(|e| format!("{e:?}"))?;
        let kept = told.recv().map_err(|_| GONE)?;
        kept.map_err(|e| format!("{e:?}"))?;
        // It opens, so that this goes first.
        let has_it = has_it.then_some(());
        has_it.ok_or_else(|| "its copy has something else unsent".into())
    }

    /// Whether the copy has everything of the session then. With `all`, one that has something else goes for that, unless
    /// it's unsent. Without, only when it has less.
    fn follow(&mut self, who: &Who, session: &Contents, all: bool) -> Result<bool, String> {
        if store::list(&self.root).is_ok_and(|l| l.contains(&key(&who.id))) {
            let copy = self.contents(&who.id).ok();
            let copy = copy.filter(|c| c.head.epoch == session.head.epoch);
            let there = || copy.iter().flat_map(Contents::ops);
            let same = there().zip(session.ops());
            let same = same.take_while(|(a, b)| a.h == b.h).count();
            let new = session.ops().skip(same).map(|op| op.clone().into_entry());
            let new: Vec<String> = new.collect();
            let has = there().count();
            // It may be about to bring that already.
            let brings = self.unsent(&who.id).ok().flatten();
            let brings = brings.map_or_else(String::new, |u| u.brings);
            let is_there = |entry: &String| brings.split('\u{1e}').any(|b| b == entry);
            if new.iter().all(is_there) || !all && has >= same + new.len() {
                return Ok(true);
            }
            let is_behind = copy.is_some() && same == has && !new.iter().any(is_there);
            if let Some(copy) = self.open.get_mut(&who.id).filter(|_| is_behind) {
                // What's unsent stays, on top of that.
                new.iter().try_for_each(|entry| copy.add(None, entry))?;
                return Ok(true);
            }
            if self.has_unsent(&who.id) {
                return Ok(false);
            }
            self.forget(&who.id);
        }
        let head = Head {
            v: VERSION,
            session: key(&who.id),
            token: String::new(),
            host_key: String::new(),
            path: None,
            sha: None,
            unsaved: false,
            guest: Some(AsGuest {
                id: who.id.clone(),
                client: who.client.clone(),
                client_key: who.client_key.clone(),
                home: None,
            }),
            ..session.head.clone()
        };
        let failed = |e: OpenError| format!("{e:?}");
        let store = Store::create(&self.root, &head, &session.opening).map_err(failed)?;
        let mut ops = session
            .records
            .iter()
            .filter(|r| matches!(r, Record::Op(_)));
        let written = ops.try_for_each(|r| store.append(r, Box::new(|_| {})));
        let closed = written.and(store.close().wait());
        closed.map_err(|e| format!("{e:?}"))?;
        self.contents(&who.id).map(|_| true)
    }

    /// `InvalidData` when what's there can't be read, now or later.
    fn unsent(&self, id: &str) -> std::io::Result<Option<Unsent>> {
        let Some(json) = store::read_beside(&self.root, &key(id), UNSENT)? else {
            return Ok(None);
        };
        // One from serde would be another kind when it was cut short.
        let unsent: Unsent = serde_json::from_slice(&json)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        Ok(Some(unsent).filter(|u| !u.is_empty()))
    }

    /// Whether there are any, or may be.
    fn has_unsent(&self, id: &str) -> bool {
        self.is_left(id) || !matches!(self.unsent(id), Ok(None))
    }

    /// Whether each change of a session is in the copy, or in what it `brings`, whatever number it has there.
    fn has_all(&mut self, id: &str, session: &Contents, brings: bool) -> Result<bool, String> {
        let entries =
            |c: &Contents| -> Vec<String> { c.ops().map(|op| op.clone().into_entry()).collect() };
        let there = entries(&self.contents(id)?);
        let unsent = self.unsent(id).map_err(|e| e.to_string())?;
        let brings = unsent
            .filter(|_| brings)
            .map_or_else(String::new, |u| u.brings);
        let there = there.iter().map(|e| &**e).chain(brings.split('\u{1e}'));
        let there: HashSet<Name> = there.filter_map(Name::of).collect();
        let has = |entry: &String| Name::of(entry).is_some_and(|name| there.contains(&name));
        Ok(entries(session).iter().all(has))
    }

    /// See [`LEFT_FILE`].
    fn is_left(&self, id: &str) -> bool {
        self.is_marked(&key(id))
    }

    fn is_marked(&self, folder: &str) -> bool {
        let left = store::read_beside(&self.root, folder, LEFT_FILE);
        left.is_ok_and(|l| l.as_deref() == Some(b"true"))
    }

    fn open(&mut self, id: &str) -> Result<Option<Bytes>, String> {
        self.close(id);
        match self.read(id) {
            Ok((copy, kept)) => {
                self.open.insert(id.to_owned(), copy);
                let _ = store::keep_longer(&self.root, &key(id));
                Ok(Some(kept))
            }
            Err(OpenError::Unreadable | OpenError::Older) => {
                let lost = self.has_unsent(id);
                // There's room for a new one.
                self.forget(id);
                if lost {
                    return Err(LOST.into());
                }
                Ok(None)
            }
            // There's none, or maybe it can be read another time.
            Err(_) => Ok(None),
        }
    }

    fn read(&self, id: &str) -> Result<(Copy, Bytes), OpenError> {
        let (store, contents) = Store::open(&self.root, &key(id))?;
        match self.for_page(id, contents) {
            Ok((history, kept)) => Ok((Copy { store, history }, kept)),
            Err(e) => {
                // So that it can be deleted.
                let _ = store.close().wait();
                Err(e)
            }
        }
    }

    fn for_page(&self, id: &str, contents: Contents) -> Result<(History, Bytes), OpenError> {
        let unsent = self.unsent(id).map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidData => OpenError::Unreadable,
            _ => OpenError::Io(e),
        })?;
        let mut history = History::new(contents.head.epoch.clone());
        let Contents {
            head,
            opening,
            records,
            ..
        } = contents;
        let mut ops = Vec::new();
        for record in records {
            if let Record::Op(op) = record {
                let entry = op.into_entry();
                history.push(&entry);
                ops.push(RawValue::from_string(entry).map_err(|_| OpenError::Unreadable)?);
            }
        }
        // The log is written first, so this only comes of damage.
        if let Some(unsent) = &unsent {
            if history.name(unsent.seq).as_ref() != Some(&unsent.h) {
                return Err(OpenError::Unreadable);
            }
        }
        let guest = head.guest.ok_or(OpenError::Unreadable)?;
        let out = KeptOut {
            t: "kept",
            session: Session {
                name: head.name,
                kind: head.kind,
            },
            seq: history.last(),
            h: &history.name(history.last()).expect("the last change's"),
            client: &guest.client,
            client_key: &guest.client_key,
            ops,
            unsent,
        };
        let header = serde_json::to_string(&out).map_err(|_| OpenError::Unreadable)?;
        Ok((history, encode_binary_envelope(&header, &opening)))
    }

    fn close(&mut self, id: &str) {
        if let Some(copy) = self.open.remove(id) {
            let _ = copy.store.close().wait();
        }
    }

    fn forget(&mut self, id: &str) {
        self.close(id);
        let _ = store::delete(&self.root, &key(id));
    }

    fn check(&mut self, now: SystemTime) -> Vec<Waiting> {
        let mut waiting = Vec::new();
        for folder in store::list(&self.root).unwrap_or_default() {
            let mut used = now;
            let outline = store::outline(&self.root, &folder, &mut used);
            let (name, guest) = match outline {
                Ok(outline) => (outline.head.name, outline.head.guest),
                Err(OpenError::Unreadable | OpenError::Older) => (String::new(), None),
                Err(_) => continue,
            };
            // Nobody can be asked about one that can't be read. Opening it says so.
            let unsent = guest.as_ref().is_some_and(|g| self.has_unsent(&g.id));
            match (store::fate(!unsent, used, now), guest) {
                (Fate::Ask, Some(AsGuest { id, .. })) => waiting.push(Waiting { id, name }),
                (Fate::Keep, _) => {}
                _ => drop(store::delete(&self.root, &folder)),
            }
        }
        waiting
    }
}

impl Copy {
    /// Adds the relay's next change, which it named `h`. One it has already does nothing.
    fn add(&mut self, h: Option<&str>, entry: &str) -> Result<(), String> {
        #[derive(Deserialize)]
        struct Seq {
            seq: u64,
        }
        let Seq { seq } = serde_json::from_str(entry).map_err(|e| e.to_string())?;
        if seq <= self.history.last() {
            return Ok(());
        }
        if seq != self.history.last() + 1 {
            return Err(GONE.into());
        }
        let name = self.history.push(entry);
        if h.is_some_and(|h| h != name) {
            return Err(GONE.into());
        }
        let op = Op::named(&name, entry).ok_or(GONE)?;
        self.store
            .write(&Record::Op(op))
            .map_err(|e| format!("{e:?}"))
    }
}

/// A change's name and its log entry, from what comes after [`OP`].
fn op(rest: &str) -> Option<(&str, String)> {
    let (h, rest) = (rest.get(..16)?, rest.get(16..)?.strip_prefix("\",")?);
    Some((h, format!("{{{rest}")))
}

#[cfg(test)]
mod tests {
    use super::super::relay::encode_binary_envelope;
    use super::*;
    use std::time::Duration;

    const EPOCH: &str = "00112233aabbccdd";
    const DOC: &str = "host/doc";

    /// A host's changes, and the copy that hears them.
    struct Room {
        tmp: tempfile::TempDir,
        guests: Arc<Guests>,
        log: Vec<String>,
        history: History,
    }

    fn who() -> Who {
        Who {
            id: DOC.into(),
            client: "g1".into(),
            client_key: "gk".into(),
            engine: "e".into(),
            version: "1".into(),
        }
    }

    impl Room {
        fn new() -> Room {
            let tmp = tempfile::tempdir().unwrap();
            let guests = Guests::new(tmp.path().join("guests"));
            Room {
                tmp,
                guests,
                log: Vec::new(),
                history: History::new(EPOCH.into()),
            }
        }

        /// The copy's Writan starts again, after a crash: nothing was closed.
        fn again(&mut self) {
            self.guests.settle();
            self.guests = Guests::new(self.tmp.path().join("guests"));
        }

        fn h(&self) -> String {
            self.history.name(self.history.last()).unwrap()
        }

        fn change(&mut self) -> String {
            let seq = self.log.len() + 1;
            let entry = format!(
                r#"{{"seq":{seq},"client":"c","id":"c:{seq}","base":0,"steps":{{"n":-0,"own":[{seq},{seq}]}}}}"#
            );
            let h = self.history.push(&entry);
            self.log.push(entry.clone());
            format!(r#"{OP}{h}",{}"#, &entry[1..])
        }

        /// The host makes a change, and the copy hears it.
        fn heard(&mut self) {
            let op = self.change();
            self.guests.hear(&who(), Heard::Text(op));
        }

        fn welcome(&self, since: usize) -> String {
            format!(
                r#"{WELCOME},"epoch":"{EPOCH}","h":"{}","session":{{"name":"Plan.docx","kind":"docx"}},"ops":[{}]}}"#,
                self.h(),
                self.log[since..].join(",")
            )
        }

        fn join(&self) {
            let frame = encode_binary_envelope(&self.welcome(0), b"opening");
            self.guests.hear(&who(), Heard::Binary(frame.to_vec()));
        }

        fn unsent(&self, changes: &str) -> Unsent {
            Unsent {
                seq: self.history.last(),
                h: self.h(),
                brings: String::new(),
                changes: changes.into(),
            }
        }

        fn keep(&self, changes: &str) -> Result<(), String> {
            self.guests.keep_unsent(DOC, self.unsent(changes))
        }

        /// What opens: how many changes, and what's unsent.
        fn open(&self) -> Result<Option<(usize, Option<Unsent>)>, String> {
            #[derive(Deserialize)]
            struct Kept<'a> {
                seq: u64,
                h: String,
                client: String,
                #[serde(borrow)]
                ops: Vec<&'a RawValue>,
                unsent: Option<Unsent>,
            }
            let Some(kept) = self.guests.open(DOC)? else {
                return Ok(None);
            };
            let (header, opening) = decode_binary_envelope(&kept).unwrap();
            let kept: Kept = serde_json::from_str(header).unwrap();
            assert_eq!(opening, b"opening");
            assert_eq!(kept.client, "g1");
            assert_eq!(kept.seq as usize, kept.ops.len());
            assert_eq!(Some(kept.h), self.history.name(kept.seq));
            // To the last byte, so the engine reads the same numbers as everyone's.
            for (op, was) in kept.ops.iter().zip(&self.log) {
                assert_eq!(op.get(), was);
            }
            Ok(Some((kept.ops.len(), kept.unsent)))
        }

        fn file(&self, name: &str) -> PathBuf {
            let folder = format!("host-{}", key(DOC));
            self.tmp.path().join("guests").join(folder).join(name)
        }

        fn is_kept(&self) -> bool {
            self.guests.settle();
            self.file("log").exists()
        }
    }

    fn days(n: u64) -> SystemTime {
        SystemTime::now() + Duration::from_secs(n * 24 * 60 * 60)
    }

    #[test]
    fn a_copy_opens_again_with_what_was_unsent() {
        let mut room = Room::new();
        room.change();
        room.join();
        room.heard();
        room.keep(r#"[{"x":1}]"#).unwrap();
        room.heard();
        room.again();
        let (ops, unsent) = room.open().unwrap().unwrap();
        assert_eq!(ops, 3);
        let unsent = unsent.unwrap();
        assert_eq!((unsent.seq, &*unsent.changes), (2, r#"[{"x":1}]"#));
        assert!(room.guests.has_unsent(DOC));
        // It's back, hears what it missed, and nothing's unsent any more.
        room.change();
        room.change();
        let text = room.welcome(3);
        room.guests.hear(&who(), Heard::Text(text));
        room.heard();
        room.keep("[]").unwrap();
        assert!(!room.guests.has_unsent(DOC));
        room.again();
        assert_eq!(room.open(), Ok(Some((6, None))));
    }

    #[test]
    fn a_change_that_comes_again_is_kept_once() {
        let mut room = Room::new();
        room.join();
        let op = room.change();
        room.guests.hear(&who(), Heard::Text(op.clone()));
        room.guests.hear(&who(), Heard::Text(op));
        let text = room.welcome(0);
        room.guests.hear(&who(), Heard::Text(text));
        assert_eq!(room.open(), Ok(Some((1, None))));
    }

    #[test]
    fn what_comes_after_it_closed_changes_nothing() {
        let mut room = Room::new();
        room.join();
        room.heard();
        room.guests.close(DOC);
        room.heard();
        let text = room.welcome(1);
        room.guests.hear(&who(), Heard::Text(text));
        assert_eq!(room.open(), Ok(Some((1, None))));
    }

    #[test]
    fn a_copy_with_a_gap_goes_unless_something_is_unsent() {
        for changes in ["[]", "[1]"] {
            let mut room = Room::new();
            room.join();
            room.heard();
            room.keep(changes).unwrap();
            room.change();
            room.heard();
            let left = room.open().unwrap();
            match changes {
                "[]" => assert!(left.is_none() && !room.is_kept()),
                // What it rests on is all there.
                _ => assert_eq!(left, Some((1, Some(room_unsent(&room, 1))))),
            }
        }
    }

    fn room_unsent(room: &Room, seq: u64) -> Unsent {
        Unsent {
            seq,
            h: room.history.name(seq).unwrap(),
            brings: String::new(),
            changes: "[1]".into(),
        }
    }

    /// The relay goes on with another history from change 2. The copy goes back to that and keeps what it had after it to
    /// bring, also when it stops before its log is back.
    #[test]
    fn a_copy_goes_back_to_what_both_have_and_keeps_the_rest() {
        let mut room = Room::new();
        room.join();
        (0..4).for_each(|_| room.heard());
        room.keep("[7]").unwrap();
        let name = |room: &Room, seq| (seq, room.history.name(seq).unwrap());
        let mut theirs = vec![(4, "0123456789abcdef".to_owned()), (3, "00".to_owned())];
        // Nothing in common changes nothing.
        assert!(room.guests.back(DOC, theirs.clone()).unwrap().is_none());
        assert_eq!(room.open().unwrap(), Some((4, Some(room.unsent("[7]")))));
        theirs.extend([name(&room, 2), name(&room, 0)]);
        let brings = Unsent {
            brings: format!("{}\u{1e}{}", room.log[2], room.log[3]),
            changes: "[7]".into(),
            ..room_unsent(&room, 2)
        };
        // Stopped once what's unsent was written: all of it is there twice.
        room.guests.keep_unsent(DOC, brings.clone()).unwrap();
        assert_eq!(room.open().unwrap(), Some((4, Some(brings.clone()))));
        // The page then writes what's left on top of all there is, and it goes again.
        room.keep("[7]").unwrap();
        let kept = room.guests.back(DOC, theirs).unwrap();
        assert!(kept.is_some());
        room.again();
        assert_eq!(room.open().unwrap(), Some((2, Some(brings.clone()))));
        // It goes on with the other history from there.
        room.log.truncate(2);
        room.history.back(2);
        room.log.push(room.log[0].replacen("1", "3", 1));
        let last = room.log.last().unwrap().clone();
        room.history.push(&last);
        room.guests.hear(&who(), Heard::Text(room.welcome(2)));
        assert_eq!(room.open().unwrap(), Some((3, Some(brings))));
        room.keep("[]").unwrap();
        assert_eq!(room.open().unwrap(), Some((3, None)));
    }

    /// What it had after that is written down before the log goes back: when that fails, the log has it all still.
    #[test]
    fn a_copy_that_cant_write_what_it_brings_doesnt_go_back() {
        let mut room = Room::new();
        room.join();
        (0..4).for_each(|_| room.heard());
        room.guests.settle();
        room.guests = Guests::new(room.tmp.path().join("guests"));
        assert!(room.open().unwrap().is_some());
        // Only writing fails: it's written under this name first.
        let new = room.file(UNSENT).with_extension("new");
        std::fs::create_dir_all(new.join("in the way")).unwrap();
        let both = vec![(2, room.history.name(2).unwrap())];
        assert!(room.guests.back(DOC, both).is_err());
        std::fs::remove_dir_all(new).unwrap();
        room.again();
        assert_eq!(room.open().unwrap(), Some((4, None)));
    }

    /// From before changes said their numbers.
    #[test]
    fn a_change_without_a_name_isnt_brought() {
        let mut room = Room::new();
        room.join();
        (0..3).for_each(|_| room.heard());
        let entry = r#"{"seq":4,"client":"c","id":"c:4","base":0,"steps":{"n":-0}}"#;
        let h = room.history.push(entry);
        room.log.push(entry.to_owned());
        let op = format!(r#"{OP}{h}",{}"#, &entry[1..]);
        room.guests.hear(&who(), Heard::Text(op));
        room.heard();
        room.keep("[7]").unwrap();
        let name = |room: &Room, seq| (seq, room.history.name(seq).unwrap());
        let theirs = vec![name(&room, 3), name(&room, 1)];
        assert!(room.guests.back(DOC, theirs).unwrap().is_none());
        room.again();
        assert_eq!(room.open().unwrap(), Some((5, Some(room.unsent("[7]")))));
        // It isn't in the way when both have it.
        let theirs = vec![name(&room, 4)];
        assert!(room.guests.back(DOC, theirs).unwrap().is_some());
    }

    /// An older Writan would cut its file off there, and lose the rest.
    #[test]
    fn a_copy_an_older_writan_made_doesnt_go_back() {
        let mut room = Room::new();
        room.join();
        (0..4).for_each(|_| room.heard());
        room.guests.settle();
        store::tests::set_version(&room.file("log"), VERSION - 1);
        room.again();
        assert_eq!(room.open().unwrap(), Some((4, None)));
        let both = vec![(2, room.history.name(2).unwrap())];
        assert!(room.guests.back(DOC, both).unwrap().is_none());
        assert_eq!(room.open().unwrap(), Some((4, None)));
    }

    /// It counts as having something unsent until it's in the session again, so it's neither forgotten nor deleted.
    #[test]
    fn a_copy_that_was_left_with_something_opens_until_its_brought() {
        let mut room = Room::new();
        room.join();
        room.heard();
        let session = room.guests.contents(DOC).unwrap();
        // A tab that has it brings it anyway.
        room.guests.leave(session.clone()).unwrap();
        assert!(room.guests.left().is_empty());
        room.again();
        room.guests.leave(session).unwrap();
        assert_eq!(room.guests.left(), [DOC]);
        assert!(room.guests.has_unsent(DOC));
        assert_eq!(room.guests.check(days(15)).len(), 1);
        room.again();
        assert_eq!(room.open().unwrap(), Some((1, None)));
        room.guests.hear(&who(), Heard::Text(room.welcome(1)));
        room.again();
        assert!(room.guests.left().is_empty() && !room.guests.has_unsent(DOC));
    }

    /// The page wrote that down before it heard that it had arrived, and then the tab closed.
    #[test]
    fn a_copy_with_something_unsent_still_gets_what_was_left() {
        let mut there = Room::new();
        there.join();
        (0..4).for_each(|_| there.heard());
        let session = there.guests.contents(DOC).unwrap();
        // It can be something it brought from elsewhere, too.
        for brings in ["", r#"{"seq":3,"client":"d","id":"d:1"}"#] {
            let mut room = Room::new();
            room.join();
            (0..2).for_each(|_| room.heard());
            let unsent = Unsent {
                brings: brings.into(),
                ..room.unsent("[1]")
            };
            room.guests.keep_unsent(DOC, unsent.clone()).unwrap();
            (0..2).for_each(|_| drop(room.change()));
            room.again();
            room.guests.leave(session.clone()).unwrap();
            assert_eq!(room.guests.left(), [DOC]);
            assert_eq!(room.open().unwrap(), Some((4, Some(unsent))));
            // Now it has all of that.
            room.again();
            room.guests.leave(session.clone()).unwrap();
            assert_eq!(room.open().unwrap().unwrap().0, 4);
        }
    }

    /// Two people changed it after the others had gone on, and only one of those changes is here.
    #[test]
    fn a_copy_from_another_history_takes_what_was_left_or_says_it_cant() {
        let mut room = Room::new();
        room.join();
        (0..3).for_each(|_| room.heard());
        let mut session = room.guests.contents(DOC).unwrap();
        let Some(Record::Op(last)) = session.records.pop() else {
            panic!("it's the last change");
        };
        let other = last
            .into_entry()
            .replace(r#""client":"c","id":"c:3""#, r#""client":"d","id":"d:3""#);
        let mut history = room.history.clone();
        history.back(2);
        let h = history.push(&other);
        session
            .records
            .push(Record::Op(Op::named(&h, &other).unwrap()));
        room.keep("[1]").unwrap();
        room.again();
        assert!(room.guests.leave(session.clone()).is_err() && room.guests.left() == [DOC]);
        // It's in there again, with everything.
        room.open().unwrap();
        room.keep("[]").unwrap();
        room.guests.hear(&who(), Heard::Text(room.welcome(3)));
        room.again();
        room.guests.leave(session).unwrap();
        assert_eq!(room.guests.left(), [DOC]);
        let kept = room.guests.contents(DOC).unwrap();
        assert_eq!(kept.ops().next_back().unwrap().h, h);
    }

    #[test]
    fn a_tab_without_what_was_left_gets_it_once_its_closed() {
        let mut there = Room::new();
        there.join();
        (0..3).for_each(|_| there.heard());
        let session = there.guests.contents(DOC).unwrap();
        let mut room = Room::new();
        room.join();
        (0..2).for_each(|_| room.heard());
        assert!(room.guests.leave(session.clone()).is_err() && room.guests.left().is_empty());
        room.guests.close(DOC);
        room.guests.leave(session.clone()).unwrap();
        assert_eq!(room.guests.left(), [DOC]);
        // One that brought it has it with another number.
        let mut room = Room::new();
        room.join();
        (0..2).for_each(|_| room.heard());
        let other = r#"{"seq":3,"client":"d","id":"d:1","base":2,"steps":{"own":[1,1]}}"#;
        let brought = r#"{"seq":4,"client":"d","id":"d:2","base":3,"steps":{"own":[2,2]},"was":{"client":"c","own":[3,3]}}"#;
        for entry in [other, brought] {
            let h = room.history.push(entry);
            let op = format!(r#"{OP}{h}",{}"#, &entry[1..]);
            room.guests.hear(&who(), Heard::Text(op));
        }
        room.guests.leave(session.clone()).unwrap();
        assert!(room.guests.left().is_empty());
        // Nor does it matter to one that's closed by then.
        room.guests.close(DOC);
        room.guests.leave(session).unwrap();
        assert!(room.guests.left().is_empty());
        assert_eq!(room.guests.contents(DOC).unwrap().ops().count(), 4);
    }

    #[test]
    fn unsent_changes_are_only_kept_with_what_they_were_made_on() {
        let mut room = Room::new();
        assert!(room.keep("[1]").is_err(), "nothing's open");
        room.join();
        room.heard();
        let mut other = room.unsent("[1]");
        other.h = "0123456789abcdef".into();
        assert!(room.guests.keep_unsent(DOC, other).is_err());
        room.keep("[1]").unwrap();
        // Joining anew doesn't replace what's unsent.
        room.again();
        room.join();
        assert!(room.keep("[2]").is_err());
        let (_, unsent) = room.open().unwrap().unwrap();
        assert_eq!(unsent.unwrap().changes, "[1]");
    }

    #[test]
    fn a_damaged_copy_makes_room_and_says_what_is_lost() {
        for (unsent, damage) in [("[]", "log"), ("[1]", "log"), ("[1]", UNSENT)] {
            let mut room = Room::new();
            room.join();
            room.heard();
            room.keep(unsent).unwrap();
            room.again();
            std::fs::write(room.file(damage), b"what").unwrap();
            let opened = room.open();
            match unsent {
                "[]" => assert_eq!(opened, Ok(None)),
                _ => assert_eq!(opened, Err(LOST.into()), "{damage}"),
            }
            assert!(!room.is_kept());
            room.join();
            assert_eq!(room.open(), Ok(Some((1, None))));
        }
    }

    #[test]
    fn a_log_cut_short_of_what_is_unsent_says_so() {
        let mut room = Room::new();
        room.join();
        room.heard();
        room.heard();
        room.keep("[1]").unwrap();
        room.again();
        let log = std::fs::read(room.file("log")).unwrap();
        std::fs::write(room.file("log"), &log[..log.len() - 3]).unwrap();
        assert_eq!(room.open(), Err(LOST.into()));
        assert!(!room.is_kept());
    }

    #[test]
    fn a_copy_nobody_opens_goes_after_two_weeks_or_asks() {
        for unsent in ["[]", "[1]"] {
            let mut room = Room::new();
            room.join();
            room.heard();
            room.keep(unsent).unwrap();
            room.again();
            assert_eq!(room.guests.check(days(13)), []);
            assert!(room.is_kept());
            let asked = room.guests.check(days(15));
            if unsent == "[]" {
                assert_eq!(asked, []);
                assert!(!room.is_kept());
                continue;
            }
            assert_eq!(asked[0].id, DOC);
            assert_eq!(asked[0].name, "Plan.docx");
            assert!(room.is_kept());
            room.guests.keep_longer(DOC);
            assert_eq!(room.guests.check(days(13)), []);
            room.guests.forget(DOC);
            assert!(!room.is_kept());
        }
    }

    #[test]
    fn an_old_copy_that_cant_be_read_goes_too() {
        let mut room = Room::new();
        room.join();
        room.again();
        std::fs::write(room.file("log"), b"what").unwrap();
        assert_eq!(room.guests.check(days(1)), []);
        assert!(room.is_kept());
        assert_eq!(room.guests.check(days(15)), []);
        assert!(!room.is_kept());
    }

    #[test]
    fn nothing_of_a_document_is_in_a_name() {
        let room = Room::new();
        room.guests.hear(
            &Who {
                id: "../../x".into(),
                ..who()
            },
            Heard::Binary(encode_binary_envelope(&room.welcome(0), b"opening").to_vec()),
        );
        room.guests.settle();
        let folders = store::list(&room.tmp.path().join("guests")).unwrap();
        assert_eq!(folders, [key("../../x")]);
    }
}
