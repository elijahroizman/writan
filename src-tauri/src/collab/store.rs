//! The file a shared document's session is kept in, so that sharing goes on after Writan quits,
//! crashes or loses power.
//!
//! The host writes it while it shares, and holds each change back from everyone until it's on disk
//! (`keep.rs`). When the document is opened again, the session goes on from it (`paused.rs`). See
//! `docs/internals/collaboration-connections.md` ("The session on disk").
//!
//! ```text
//! <app data>/collab/lock                held while a session's folder is made, taken, moved or removed
//! <app data>/collab/host-<session>/     a document shared from here
//!   log                                 the session: how it opened, then what happened, in order
//!   lock                                held while a Writan has the session open
//!   told-<what>                         the person knows what's wrong with it ([`tell`])
//! ```
//!
//! `log` is records of `[length: u32 BE][crc32 of the length and payload: u32 BE][payload]`. The
//! first is the [`Head`] in a binary envelope around the bytes the document opened with. The rest
//! are JSON ([`Record`]). A record cut short, damaged or out of place ends the log there: what's
//! before it is always a session as it once was. Another kind of record needs another [`VERSION`],
//! so that an older Writan leaves the file alone instead of cutting it off there.
//!
//! **One thread writes.** It takes everything that's waiting, writes it, syncs once, and then
//! says of each record that it's kept, in order. While a sync is slow, what comes meanwhile waits
//! for the next one, so a slow disk makes changes later, not more numerous syncs.
//!
//! **A failure is final.** Once a write or sync fails, nothing more is written, every record
//! waiting hears so, and so does every one after. A sync isn't tried again: after one fails, the
//! system may count the data as written and let the next succeed without it.
//! A record that failed isn't known to be kept, but it can still turn up after a crash, so whoever
//! sends it again has to expect that.
//!
//! **Locks.** What runs on the writer's thread may want a lock its caller holds, such as the
//! relay's. So nothing here waits for that thread except [`Closing`], which is for after the
//! caller has let go of its locks. Dropping a [`Store`] only asks the thread to finish.
//!
//! **Who can read it.** The log holds the document and the session's secrets. On macOS and Linux
//! the folder is 0700 and its files 0600. On Windows they take the permissions of the person's
//! app data folder, which other people's accounts can't open.
//!
//! **What syncing means.** On Linux it's `fdatasync`, on macOS `F_FULLFSYNC`, which waits for the
//! drive's own cache too, and on Windows `FlushFileBuffers`. On macOS and Linux the folder of
//! every new name is synced as well. Windows has no documented way to sync a folder. There, files
//! get their names from `MoveFileExW` with `MOVEFILE_WRITE_THROUGH`, which is documented to return
//! only once the file has moved on the disk, though it only promises a flush for moves between
//! drives. Nothing documented covers the new folders themselves: that they survive a power cut
//! rests on NTFS writing its journal in order.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::relay::{
    self, decode_binary_envelope, encode_binary_envelope, Offer, Passed, Ways, MAX_FRAME,
};
use super::turns::{Place, Step, Turns};

/// The format, in the head. A log from a later one is left alone, and so an older Writan leaves
/// these alone. Those of version 1 were written before sessions could be resumed: the Writan that
/// wrote one would have deleted it at its next launch ([`Left::Nothing`]).
pub const VERSION: u32 = 4;
/// The first that this Writan can go on with. Versions 3 and 4 only have more kinds of records.
const OLDEST: u32 = 2;

/// A record is at most the biggest frame the relay takes, and what the log adds to it.
const MAX_RECORD: usize = MAX_FRAME + (64 << 10);
/// Changes are kept until the log is this big.
const MAX_LOG: u64 = 200 << 20;
/// The other records are small, and still go in a log that's full: that it was saved, or ended.
const RESERVE: u64 = 1 << 20;
/// What may wait to be written. More means the disk can't keep up, which counts as a failure.
const MAX_QUEUED: usize = 2 * MAX_RECORD;
/// The length and checksum before each payload.
const PREFIX: usize = 8;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a session its host doesn't resume is kept, and one that can't be read, before it goes
/// or the person is asked.
const KEEP: Duration = Duration::from_secs(14 * DAY.as_secs());

// ── What's in the log ──

/// How the session opened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Head {
    pub v: u32,
    pub session: String,
    /// Names the session's history before its first change ([`chain`]): 16 hex digits.
    pub epoch: String,
    /// The engine every copy had, and the version of the Writan that wrote this (`p2p::Build`).
    pub engine: String,
    pub version: String,
    pub kind: String,
    pub name: String,
    pub token: String,
    pub host_key: String,
    /// The document's file, and what it held when sharing started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    /// The opening had more than that file: edits that weren't saved. The document then counts as
    /// unsaved until it's saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsaved: bool,
    /// For a copy of a document someone else shares (`guests.rs`), and for a session of one that this person
    /// has for them (`handover.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest: Option<AsGuest>,
}

/// How a guest's copy goes on with a document: which it is in Shared with me, and as whom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsGuest {
    pub id: String,
    pub client: String,
    pub client_key: String,
    /// The way to its owner, in a session this person has for them. Not only in Shared with me, where they can
    /// remove it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Way>,
}

/// An invite, and this person's seat with whoever it's to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Way {
    pub invite: String,
    pub seat: String,
}

/// A change, as the relay ordered it. Only [`Op::named`] and the reader make one, so it can always
/// be written and read back.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub(super) seq: u64,
    pub(super) h: String,
    entry: String,
}

/// What an [`Op`]'s entry has to hold.
#[derive(Deserialize)]
struct Entry<'a> {
    seq: u64,
    #[serde(rename = "client")]
    _client: String,
    #[serde(rename = "id")]
    _id: String,
    #[serde(rename = "base")]
    _base: u64,
    #[serde(borrow, rename = "steps")]
    _steps: &'a RawValue,
}

impl Op {
    /// The relay's change `entry`, with the name it gave it ([`History::push`]). `None` when
    /// `entry` isn't a relay's log entry.
    pub fn named(h: &str, entry: &str) -> Option<Op> {
        let seq = serde_json::from_str::<Entry>(entry).ok()?.seq;
        // Taken apart again by its first characters.
        entry.starts_with("{\"").then(|| Op {
            seq,
            h: h.to_owned(),
            entry: entry.to_owned(),
        })
    }

    /// The relay's log entry, `{"seq":…,"client":…,"id":…,"base":…,"steps":…}`, as it was sent.
    pub fn into_entry(self) -> String {
        self.entry
    }
}

/// The name of the history that goes on from `before` with `entry`: 16 hex digits.
pub fn chain(before: &str, entry: &str) -> String {
    let digest = Sha256::new()
        .chain_update(before)
        .chain_update(entry)
        .finalize();
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Another history, for a document that's shared anew: 16 hex digits.
pub fn new_epoch() -> String {
    let mut epoch = [0; 8];
    let _ = getrandom::fill(&mut epoch);
    format!("{:016x}", u64::from_be_bytes(epoch))
}

/// The names of a session's changes ([`chain`]), to tell what goes on from them. So a copy that
/// comes back can say which history it has: two can differ and still be as long. That's 8 bytes a
/// change, which the log's own limit keeps to a few MB.
#[derive(Debug, Clone)]
pub struct History {
    epoch: String,
    /// The first change's, and those after it.
    names: Vec<u64>,
}

impl History {
    pub fn new(epoch: String) -> History {
        History {
            epoch,
            names: Vec::new(),
        }
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    /// The number of the last change, or 0.
    pub fn last(&self) -> u64 {
        self.names.len() as u64
    }

    /// The name of the history up to change `seq`, if it has that. Up to 0 it's the epoch.
    pub fn name(&self, seq: u64) -> Option<String> {
        match usize::try_from(seq).ok()? {
            0 => Some(self.epoch.clone()),
            n => self.names.get(n - 1).map(|name| format!("{name:016x}")),
        }
    }

    pub fn last_name(&self) -> String {
        self.name(self.last()).expect("it has its last change")
    }

    /// Adds the relay's next change and returns the name it gets.
    pub fn push(&mut self, entry: &str) -> String {
        let h = chain(&self.last_name(), entry);
        self.names
            .push(u64::from_str_radix(&h, 16).expect("a name is hex"));
        h
    }

    /// Goes back to change `to`, unless that isn't here.
    pub fn back(&mut self, to: u64) -> bool {
        let here = to <= self.last();
        self.names.truncate(to as usize);
        here
    }

    /// Adds a change that has its name, unless it doesn't go on from the last.
    fn add(&mut self, op: &Op) -> bool {
        let goes_on = self.last() + 1 == op.seq && chain(&self.last_name(), &op.entry) == op.h;
        let name = u64::from_str_radix(&op.h, 16);
        if let (true, Ok(name)) = (goes_on, name) {
            self.names.push(name);
            return true;
        }
        false
    }
}

/// What happened, after the head.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Op(Op),
    Note(Note),
}

/// The records that aren't changes. Seats and client keys are only ever kept hashed (SHA-256).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "r", rename_all = "lowercase")]
pub enum Note {
    /// Someone was let in, or later removed.
    Guest {
        seat: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        removed: bool,
        /// The hash of the seat the document's owner gave them, where someone else has the session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first: Option<String>,
    },
    /// Who a client id in the changes belongs to: whoever has the seat, or without one someone on the
    /// host's computer.
    Claim {
        client: String,
        key: String,
        #[serde(default)]
        seat: String,
        #[serde(default)]
        name: String,
        /// Which AI agent it is, if it's one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The host's own copy.
        #[serde(default)]
        host: bool,
    },
    /// The session got a code, for the internet or else for the local network, so people elsewhere
    /// may know the way in there. One without any is only for this computer's agents.
    Way { internet: bool },
    /// The document's file is about to be replaced: `sha` with the changes up to `seq`, for `old`.
    /// `path` is there when that's another file than before (Save As), and is the document's from
    /// then on.
    Save {
        seq: u64,
        sha: String,
        old: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// It was.
    Saved {
        seq: u64,
        sha: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// Whose document it is, by their seat, when someone else has the session for them.
    Owner { seat: String },
    /// The next turn of the session was offered to this person, with everything before this.
    Offer(Box<Offer>),
    /// The session went on from the last change here, at someone else's.
    Passed(Box<Passed>),
    /// Whatever else there is to say about whose turn it is.
    Turn(Step),
    /// The changes after this one don't count any more: the session went on without them somewhere else
    /// (`guests.rs`). What else was noted since does. Only here, never in [`Contents`].
    Back { to: u64 },
    /// Sharing ended. The folder goes.
    End,
}

const OP: &str = "{\"r\":\"op\",\"h\":\"";

impl Record {
    fn encode(&self) -> Vec<u8> {
        match self {
            // The entry's text goes in as it is, so what's read back is what was sent.
            Record::Op(op) => format!("{OP}{}\",{}", op.h, &op.entry[1..]).into_bytes(),
            Record::Note(note) => serde_json::to_vec(note).expect("notes always serialize"),
        }
    }

    fn decode(payload: &[u8]) -> Option<Record> {
        let text = std::str::from_utf8(payload).ok()?;
        let Some(rest) = text.strip_prefix(OP) else {
            return serde_json::from_str(text).ok().map(Record::Note);
        };
        let (h, rest) = (rest.get(..16)?, rest.get(16..)?.strip_prefix("\",")?);
        let entry = format!("{{{rest}");
        let seq = serde_json::from_str::<Entry>(&entry).ok()?.seq;
        Some(Record::Op(Op {
            seq,
            h: h.to_owned(),
            entry,
        }))
    }

    /// Whether it still goes in a log that's full.
    fn is_small(&self) -> bool {
        !matches!(self, Record::Op(_))
    }
}

// ── Reading ──

/// A session as its log has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Contents {
    pub head: Head,
    /// The bytes every copy opened.
    pub opening: Vec<u8>,
    pub records: Vec<Record>,
    /// How much of the end couldn't be read, and was cut off. Usually it's what was being written
    /// when Writan or the computer stopped, which nobody had been sent.
    pub cut: u64,
}

impl Contents {
    pub fn ops(&self) -> impl DoubleEndedIterator<Item = &Op> {
        self.records.iter().filter_map(|r| match r {
            Record::Op(op) => Some(op),
            Record::Note(_) => None,
        })
    }

    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.records.iter().filter_map(|r| match r {
            Record::Op(_) => None,
            Record::Note(note) => Some(note),
        })
    }

    pub fn outline(&self) -> Outline {
        Outline {
            head: self.head.clone(),
            notes: self.notes().cloned().collect(),
            last_seq: self.ops().next_back().map_or(0, |op| op.seq),
            cut: self.cut,
        }
    }
}

/// A session without its document and changes, which can be big: enough to find it again and to say
/// how its document's file is.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    pub head: Head,
    pub notes: Vec<Note>,
    /// The number of the last change.
    pub last_seq: u64,
    /// As in [`Contents`].
    pub cut: u64,
}

/// How a file is, next to the log.
#[derive(Debug, Clone, PartialEq)]
pub enum OnDisk {
    /// It holds the changes up to this one.
    Holds(u64),
    /// It's as it was when sharing started, without what wasn't saved then either.
    Before,
    /// The same, but Writan stopped before it noted the save: append this.
    Unnoted(u64, Note),
    /// Something else changed or deleted it.
    Changed,
}

/// A save of the document's file.
#[derive(Clone, PartialEq)]
struct Save {
    path: Option<String>,
    seq: u64,
    sha: Option<String>,
}

/// The ways into a session that these notes name.
pub fn ways<'a>(notes: impl IntoIterator<Item = &'a Note>) -> Ways {
    let mut ways = Ways::default();
    for note in notes {
        match note {
            Note::Way { internet: true } => ways.internet = true,
            Note::Way { internet: false } => ways.nearby = true,
            _ => {}
        }
    }
    ways
}

impl Outline {
    pub fn ended(&self) -> bool {
        self.notes.contains(&Note::End)
    }

    /// Whose turn it is to have the session, as far as this computer knows.
    pub fn turns(&self) -> Turns {
        let mut turns = Turns::new(self.head.guest.is_none());
        for note in &self.notes {
            match note {
                Note::Offer(offer) => turns.take(&offer.step()),
                Note::Passed(passed) => turns.take(&Step::Passed(passed.place.clone())),
                Note::Turn(step) => turns.take(step),
                _ => {}
            }
        }
        turns
    }

    /// What this computer has the session with, when it was passed to it.
    pub fn offer(&self) -> Option<&Offer> {
        let held = |n: &Note| matches!(n, Note::Turn(Step::Held(_)));
        let last = self.notes.iter().rposition(held)?;
        self.notes[..last].iter().rev().find_map(|n| match n {
            Note::Offer(offer) => Some(&**offer),
            _ => None,
        })
    }

    /// The last turn it had, also when it's somewhere else now.
    pub fn last_held(&self) -> Option<&Place> {
        self.notes.iter().rev().find_map(|n| match n {
            Note::Turn(Step::Held(place)) => Some(place),
            _ => None,
        })
    }

    /// What was offered to it last, whatever came of that.
    pub fn offered(&self) -> Option<&Offer> {
        self.notes.iter().rev().find_map(|n| match n {
            Note::Offer(offer) => Some(&**offer),
            _ => None,
        })
    }

    /// Where this computer passed it on to, unless it's here again. It may have gone on from there: whoever comes here
    /// for it hears that there, with a seat for the next one.
    pub fn passed(&self) -> Option<&Passed> {
        let mut last = self.notes.iter().rev();
        match last.find(|n| matches!(n, Note::Passed(_) | Note::Turn(Step::Held(_)))) {
            Some(Note::Passed(passed)) => Some(passed),
            _ => None,
        }
    }

    /// Whether it's of a document of someone else's, and nothing in it matters to anyone: the offer it was made for
    /// never counted.
    pub fn is_idle(&self) -> bool {
        let turns = self.turns();
        let known = turns.holds().is_some() || turns.ready().is_some() || turns.at().is_some();
        self.head.guest.is_some() && !known
    }

    /// How people elsewhere were ever given a way in.
    pub fn ways(&self) -> Ways {
        let offered = self.notes.iter().filter_map(|n| match n {
            Note::Offer(offer) => Some(&offer.notes),
            _ => None,
        });
        ways(self.notes.iter().chain(offered.flatten()))
    }

    /// Whether someone may come in with a seat, by its hash, now that this computer has the session.
    pub fn lets_in(&self, seat: &str) -> bool {
        relay::lets_in(&self.notes, seat)
    }

    /// Whether they never were.
    pub fn is_private(&self) -> bool {
        self.ways() == Ways::default()
    }

    /// Where the document is saved, as far as the log knows. `None` when it never was.
    pub fn path(&self) -> Option<String> {
        self.saves().0.path
    }

    /// What the document is called: as its file is now, which a Save As can have changed, or else as
    /// it was when it was shared.
    pub fn name(&self) -> String {
        let path = self.path().unwrap_or_default();
        let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
        if file.is_empty() {
            self.head.name.clone()
        } else {
            file.to_owned()
        }
    }

    /// Whether the document is saved in the file `is` recognizes the path of, or may be, if Writan
    /// stopped during a Save As.
    pub fn is_at(&self, is: impl Fn(&str) -> bool) -> bool {
        let (last, begun) = self.saves();
        let mut paths = std::iter::once(last).chain(begun).filter_map(|s| s.path);
        paths.any(|p| is(&p))
    }

    /// Whether the document's file, whose SHA-256 is `now` (`None`: there's none), has everything
    /// that was in the log. Not when some of the log was cut off, since that could have been
    /// anything.
    pub fn all_saved(&self, now: Option<&str>) -> bool {
        let path = self.path();
        let is = |p: &str| Some(p) == path.as_deref();
        let seq = match self.on_disk(is, now) {
            OnDisk::Holds(seq) | OnDisk::Unnoted(seq, _) => seq,
            OnDisk::Before | OnDisk::Changed => return false,
        };
        self.cut == 0 && seq >= self.last_seq && !self.as_opened(now) && self.turns().at().is_none()
    }

    /// Whether a file whose SHA-256 is `now` still lacks what wasn't saved when sharing started. It
    /// can have another name since, which is noted as a save of the same bytes.
    pub fn as_opened(&self, now: Option<&str>) -> bool {
        self.head.unsaved && now.is_some() && self.head.sha.as_deref() == now
    }

    /// Compares the file `is` recognizes the path of, whose SHA-256 is `now` (`None`: there's
    /// none), with the saves in the log.
    pub fn on_disk(&self, is: impl Fn(&str) -> bool, now: Option<&str>) -> OnDisk {
        let Some(now) = now else {
            return OnDisk::Changed;
        };
        let (last, begun) = self.saves();
        let there = |s: &Save| s.path.as_deref().is_some_and(&is) && s.sha.as_deref() == Some(now);
        if let Some(Save { path, seq, .. }) = begun.into_iter().find(there) {
            // Said only when it isn't the file from before, as in the note that began it.
            let path = path.filter(|p| Some(p) != last.path.as_ref());
            let sha = now.to_owned();
            return OnDisk::Unnoted(seq, Note::Saved { seq, sha, path });
        }
        if there(&last) {
            // Nothing was saved since.
            if self.as_opened(Some(now)) {
                return OnDisk::Before;
            }
            return OnDisk::Holds(last.seq);
        }
        OnDisk::Changed
    }

    /// The last save that was noted, the opening counting as one, and those begun since. Each of
    /// those may have happened or not. Of several alike it's the first that counts, which can only
    /// have had less in it.
    fn saves(&self) -> (Save, Vec<Save>) {
        let mut last = Save {
            path: self.head.path.clone(),
            seq: 0,
            sha: self.head.sha.clone(),
        };
        let mut begun: Vec<Save> = Vec::new();
        for note in &self.notes {
            let (Note::Save { seq, sha, path, .. } | Note::Saved { seq, sha, path }) = note else {
                continue;
            };
            let save = Save {
                path: path.clone().or_else(|| last.path.clone()),
                seq: *seq,
                sha: Some(sha.clone()),
            };
            if matches!(note, Note::Save { .. }) {
                begun.push(save);
            } else if begun.contains(&save) {
                // One that was never begun says nothing about the file.
                last = save;
                begun.clear();
            }
        }
        (last, begun)
    }
}

/// Why a session can't be opened.
#[derive(Debug)]
pub enum OpenError {
    /// There's no such session, or it never got as far as having a log.
    None,
    /// Another Writan has it open.
    Busy,
    /// A later Writan wrote it.
    Newer,
    /// One from before sessions could be resumed did.
    Older,
    /// Its head can't be read.
    Unreadable,
    Io(io::Error),
}

impl From<io::Error> for OpenError {
    fn from(e: io::Error) -> Self {
        OpenError::Io(e)
    }
}

/// The next record's payload, or `None` where the log ends: at `left` 0, or where it can't be
/// read. Never takes more memory than the file has bytes left, whatever a length says.
fn read_record(from: &mut impl Read, left: u64) -> io::Result<Option<Vec<u8>>> {
    if left < PREFIX as u64 {
        return Ok(None);
    }
    let mut prefix = [0u8; PREFIX];
    from.read_exact(&mut prefix)?;
    let (len, crc) = prefix.split_at(4);
    let size = u32::from_be_bytes(len.try_into().expect("4 bytes")) as usize;
    if size == 0 || size > MAX_RECORD || size as u64 > left - PREFIX as u64 {
        return Ok(None);
    }
    let mut payload = vec![0u8; size];
    from.read_exact(&mut payload)?;
    let good = u32::from_be_bytes(crc.try_into().expect("4 bytes")) == checksum(len, &payload);
    Ok(good.then_some(payload))
}

/// Of the length too, so that one that's damaged doesn't pass for a shorter record.
fn checksum(len: &[u8], payload: &[u8]) -> u32 {
    let mut crc = crc32fast::Hasher::new();
    crc.update(len);
    crc.update(payload);
    crc.finalize()
}

fn read_head(payload: &[u8]) -> Result<(Head, Vec<u8>), OpenError> {
    #[derive(Deserialize)]
    struct Version {
        v: u32,
    }
    let (json, opening) = decode_binary_envelope(payload).ok_or(OpenError::Unreadable)?;
    let version: Version = serde_json::from_str(json).map_err(|_| OpenError::Unreadable)?;
    if version.v > VERSION {
        return Err(OpenError::Newer);
    }
    if version.v < OLDEST {
        return Err(OpenError::Older);
    }
    let head = serde_json::from_str(json).map_err(|_| OpenError::Unreadable)?;
    Ok((head, opening.to_vec()))
}

/// Reads a log of `size` bytes, up to where it stops making sense, and gives `each` record after the
/// head. Returns how the session opened, its history, and how much of the end can't be read.
fn read_log(
    from: &mut impl Read,
    size: u64,
    mut each: impl FnMut(Record),
) -> Result<(Head, Vec<u8>, History, u64), OpenError> {
    // Nothing writes more than this.
    let end = size.min(MAX_LOG + RESERVE);
    let first = read_record(from, end)?.ok_or(OpenError::Unreadable)?;
    let mut at = (PREFIX + first.len()) as u64;
    let (head, opening) = read_head(&first)?;
    drop(first);
    let mut history = History::new(head.epoch.clone());
    while let Some(payload) = read_record(from, end - at)? {
        let Some(record) = Record::decode(&payload) else {
            break;
        };
        let goes_on = match &record {
            Record::Op(op) => history.add(op),
            Record::Note(Note::Back { to }) => history.back(*to),
            Record::Note(_) => true,
        };
        if !goes_on {
            break;
        }
        at += (PREFIX + payload.len()) as u64;
        each(record);
    }
    Ok((head, opening, history, size - at))
}

/// Adds what a log has next to what it has so far.
fn add(records: &mut Vec<Record>, next: Record) {
    match next {
        Record::Note(Note::Back { to }) => {
            records.retain(|r| !matches!(r, Record::Op(op) if op.seq > to));
            for record in records {
                if let Record::Note(note) = record {
                    note.go_back(to);
                }
            }
        }
        next => records.push(next),
    }
}

impl Note {
    /// The log goes back to change `to`. A save since then is still Writan's own, but what's in the file with a later
    /// number isn't what the session has with that.
    fn go_back(&mut self, to: u64) {
        if let Note::Save { seq, .. } | Note::Saved { seq, .. } = self {
            *seq = to.min(*seq);
        }
    }
}

// ── Writing ──

/// Why a record isn't kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The disk is full.
    Full,
    /// The log is as big as it may get, or the record is too big for any log.
    TooBig,
    /// The disk is too slow for what's waiting.
    Slow,
    /// The change doesn't go on from the last one appended.
    OutOfOrder,
    /// The store was closed first.
    Closed,
    Io(ErrorKind, String),
}

impl From<&io::Error> for StoreError {
    fn from(e: &io::Error) -> Self {
        match e.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => StoreError::Full,
            kind => StoreError::Io(kind, e.to_string()),
        }
    }
}

/// The file the writer writes to: a [`File`], or in tests a disk that fails.
trait Disk: Write + Send + 'static {
    fn sync(&mut self) -> io::Result<()>;
    /// Drops what's past `len`, and goes on writing from there.
    fn cut(&mut self, len: u64) -> io::Result<()>;
}

impl Disk for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }

    fn cut(&mut self, len: u64) -> io::Result<()> {
        self.set_len(len)?;
        self.seek(SeekFrom::Start(len))?;
        self.sync_all()
    }
}

type Done = Box<dyn FnOnce(Result<(), StoreError>) + Send>;

struct Waiting {
    payload: Vec<u8>,
    /// Not a record, but what this file is to have.
    file: Option<PathBuf>,
    /// Who hears once it's on disk. `None`: nobody needs to, and it doesn't make the writer sync.
    done: Option<Done>,
}

struct Queue {
    waiting: VecDeque<Waiting>,
    /// The payloads' bytes that are waiting or being written.
    bytes: usize,
    /// The log's size once everything waiting is written.
    size: u64,
    /// The changes, those waiting too.
    history: History,
    failed: Option<StoreError>,
    closing: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    /// Something was put in the queue, or it's closing.
    changed: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        // A panic with the lock held can't leave a queue half changed: each change is one step.
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct Writer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    /// Writes to `disk`, which holds `size` bytes that are synced, with the changes in `history`.
    /// Keeps `lock` until the last of it is written.
    fn start(
        disk: impl Disk,
        lock: Option<Arc<File>>,
        size: u64,
        history: History,
    ) -> io::Result<Writer> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                waiting: VecDeque::new(),
                bytes: 0,
                size,
                history,
                failed: None,
                closing: false,
            }),
            changed: Condvar::new(),
        });
        let theirs = shared.clone();
        let thread = std::thread::Builder::new()
            .name("collab-store".into())
            .spawn(move || {
                run(disk, size, &theirs);
                drop(lock);
            })?;
        Ok(Writer {
            shared,
            thread: Some(thread),
        })
    }

    fn put(&self, record: &Record, done: Option<Done>) -> Result<(), StoreError> {
        let payload = record.encode();
        // JSON can be nested deeper than it can be read, and the log would be cut off there.
        if matches!(record, Record::Note(_)) && Record::decode(&payload).is_none() {
            return Err(StoreError::from(&invalid("a note that can't be read back")));
        }
        let limit = MAX_LOG + if record.is_small() { RESERVE } else { 0 };
        let mut q = self.shared.queue();
        if let Some(e) = &q.failed {
            return Err(e.clone());
        }
        let size = q.size + (PREFIX + payload.len()) as u64;
        if payload.len() > MAX_RECORD || size > limit {
            return Err(StoreError::TooBig);
        }
        if q.bytes + payload.len() > MAX_QUEUED {
            return Err(StoreError::Slow);
        }
        // The reader would cut the log off at one that doesn't, and lose what's after it.
        let goes_on = match record {
            Record::Op(op) => q.history.add(op),
            Record::Note(Note::Back { to }) => q.history.back(*to),
            Record::Note(_) => true,
        };
        if !goes_on {
            return Err(StoreError::OutOfOrder);
        }
        q.size = size;
        q.bytes += payload.len();
        q.waiting.push_back(Waiting {
            payload,
            file: None,
            done,
        });
        drop(q);
        self.shared.changed.notify_one();
        Ok(())
    }

    /// Replaces a file once every record before this is synced.
    fn replace(&self, file: PathBuf, payload: Vec<u8>, done: Done) -> Result<(), StoreError> {
        let mut q = self.shared.queue();
        if let Some(e) = &q.failed {
            return Err(e.clone());
        }
        if q.bytes + payload.len() > MAX_QUEUED {
            return Err(StoreError::Slow);
        }
        q.bytes += payload.len();
        q.waiting.push_back(Waiting {
            payload,
            file: Some(file),
            done: Some(done),
        });
        drop(q);
        self.shared.changed.notify_one();
        Ok(())
    }

    /// Asks the thread to write and sync what's waiting, and then stop. Doesn't wait for it.
    fn stop(&self) {
        self.shared.queue().closing = true;
        self.shared.changed.notify_one();
    }

    /// Waits until the thread has stopped. Fails on that thread itself, inside a `done`.
    fn join(&mut self) -> io::Result<()> {
        self.stop();
        if let Some(thread) = self.thread.take() {
            if thread.thread().id() == std::thread::current().id() {
                return Err(ErrorKind::Deadlock.into());
            }
            let _ = thread.join();
        }
        Ok(())
    }

    /// Why nothing more is written: [`StoreError::Closed`] when all of it was.
    fn close(&mut self) -> Result<(), StoreError> {
        self.join().map_err(|e| StoreError::from(&e))?;
        self.shared.queue().failed.clone().map_or(Ok(()), Err)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Whatever stops the writer's thread, nothing is taken after it, and what's left waiting hears.
struct Stopped<'a>(&'a Shared);

impl Drop for Stopped<'_> {
    fn drop(&mut self) {
        let (e, left) = {
            let mut q = self.0.queue();
            let e = q.failed.get_or_insert(StoreError::Closed).clone();
            (e, std::mem::take(&mut q.waiting))
        };
        for done in left.into_iter().filter_map(|w| w.done) {
            done(Err(e.clone()));
        }
    }
}

/// The writer's thread.
fn run(disk: impl Disk, size: u64, shared: &Shared) {
    let _stopped = Stopped(shared);
    let mut disk = BufWriter::with_capacity(64 << 10, disk);
    // How much is known to be on disk, and whether more has been written.
    let (mut synced, mut written) = (size, size);
    loop {
        let (batch, closing) = {
            let mut q = shared.queue();
            while q.waiting.is_empty() && !q.closing {
                q = shared.changed.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            (std::mem::take(&mut q.waiting), q.closing)
        };
        let result = (|| {
            for w in batch.iter().filter(|w| w.file.is_none()) {
                let len = (w.payload.len() as u32).to_be_bytes();
                disk.write_all(&len)?;
                disk.write_all(&checksum(&len, &w.payload).to_be_bytes())?;
                disk.write_all(&w.payload)?;
                written += (PREFIX + w.payload.len()) as u64;
            }
            disk.flush()?;
            if written > synced && (closing || batch.iter().any(|w| w.done.is_some())) {
                disk.get_mut().sync()?;
                synced = written;
            }
            io::Result::Ok(())
        })();
        if let Err(e) = result {
            let e = StoreError::from(&e);
            shared.queue().failed = Some(e.clone());
            // Without what's in the buffer, which would be written again when it's dropped. What
            // may be half there goes, so that opening the log again doesn't take it for kept.
            let (mut disk, _) = disk.into_parts();
            let _ = disk.cut(synced);
            for done in batch.into_iter().filter_map(|w| w.done) {
                done(Err(e.clone()));
            }
            return;
        }
        shared.queue().bytes -= batch.iter().map(|w| w.payload.len()).sum::<usize>();
        for w in batch {
            // Only now, so that the records it rests on are on disk before it is.
            let result = w.file.map_or(Ok(()), |file| {
                replace_file(&file, &w.payload).map_err(|e| StoreError::from(&e))
            });
            if let Some(done) = w.done {
                done(result);
            }
        }
        let mut q = shared.queue();
        if q.closing && q.waiting.is_empty() {
            // Anything written with nobody waiting for it has to be synced first.
            if written > synced {
                continue;
            }
            // With the queue still held, so that nothing gets in between.
            q.failed = Some(StoreError::Closed);
            return;
        }
    }
}

// ── The folder ──

/// An open session: the only one that writes to its folder.
pub struct Store {
    writer: Writer,
    dir: PathBuf,
    /// The session's lock, which the writer's thread holds too.
    lock: Arc<File>,
}

/// A session that's closing: what was waiting is still being written. Wait for it before opening
/// the session again or quitting, and only without holding a lock that a `done` may want.
/// Dropping this doesn't stop it.
pub struct Closing(Store);

fn invalid(message: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, message)
}

/// A session's folder. The id is only used when it's a plain name. What's in front keeps it clear of
/// the names Windows reserves.
fn folder(root: &Path, session: &str) -> io::Result<PathBuf> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if session.is_empty() || session.len() > 64 || !session.bytes().all(plain) {
        return Err(invalid("not a session id"));
    }
    Ok(root.join(format!("host-{session}")))
}

/// Makes `dir`, for this person only. Fails when there's anything there already, a link included.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        let mut builder = builder;
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    };
    builder.create(dir)
}

/// Makes `path`, for this person only. Fails when there's anything there already, a link included.
pub(super) fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Opens a folder or file of Writan's own at `path`: not a link to somewhere else, and nothing
/// that would keep this waiting, like a pipe. Checks what was opened, so that nothing can take its
/// place in between. Makes it private again if it isn't, as after a restored backup.
pub(super) fn open_private(path: &Path, is_dir: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(!is_dir);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        libc::O_NOFOLLOW | libc::O_NONBLOCK,
    );
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem as fs;
        // The first opens a link itself. A folder can't be opened without the second.
        let flags = fs::FILE_FLAG_OPEN_REPARSE_POINT | fs::FILE_FLAG_BACKUP_SEMANTICS;
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, flags.0);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    let expected = if is_dir {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    if !expected {
        return Err(invalid("not a folder or file Writan made"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if is_dir { 0o700 } else { 0o600 };
        if meta.permissions().mode() & 0o777 != mode {
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(file)
}

/// So that a new name in `dir` survives a power cut. Windows has no such call.
fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    #[cfg(test)]
    tests::SYNCED.with_borrow_mut(|synced| synced.push(dir.to_owned()));
    Ok(())
}

/// Makes `root` and whatever is missing above it, so that a power cut doesn't take them away.
pub(super) fn create_root(root: &Path) -> io::Result<()> {
    let above = root.parent().ok_or_else(|| invalid("not a folder"))?;
    let mut made = create_private_dir(root);
    if matches!(&made, Err(e) if e.kind() == ErrorKind::NotFound) {
        create_root(above)?;
        made = create_private_dir(root);
    }
    match made {
        // Synced all the same: whoever made it may have stopped before that.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        made => made?,
    }
    sync_dir(above)?;
    // The same goes for whoever made the folder above. It's normally been there for long, so it
    // doesn't matter much when the one it's in can't be opened.
    if let Some(further) = above.parent() {
        let _ = sync_dir(further);
    }
    Ok(())
}

/// Gives the synced file `from` its name for good, in place of a file already there. When this
/// fails, it may have happened or not.
pub(super) fn publish(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem as fs;
        let flags = fs::MOVEFILE_WRITE_THROUGH | fs::MOVEFILE_REPLACE_EXISTING;
        let (from, to) = (
            HSTRING::from(from.as_os_str()),
            HSTRING::from(to.as_os_str()),
        );
        // SAFETY: both are NUL-terminated strings that outlive the call.
        unsafe { fs::MoveFileExW(&from, &to, flags) }?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to)?;
        sync_dir(to.parent().ok_or_else(|| invalid("not a file"))?)
    }
}

/// Replaces a file of the session's whole, so that a power cut leaves the old one or the new one.
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    // One left by a crash.
    let _ = fs::remove_file(&new);
    let write = || {
        // Closed before it's renamed.
        let mut file = create_private(&new)?;
        file.write_all(bytes)?;
        file.sync_all()
    };
    write().inspect_err(|_| drop(fs::remove_file(&new)))?;
    publish(&new, path)
}

/// What a file beside a session's log has. `None` when there's none.
pub fn read_beside(root: &Path, session: &str, name: &str) -> io::Result<Option<Vec<u8>>> {
    let mut file = match open_private(&folder(root, session)?.join(name), false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn lock_file(dir: &Path) -> io::Result<File> {
    let path = dir.join("lock");
    match create_private(&path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => open_private(&path, false),
        made => made,
    }
}

/// Held while a session's folder is made, taken, moved or removed. The session's own lock can't
/// cover that, since it's inside. This one is never removed.
fn lock_root(root: &Path) -> io::Result<File> {
    open_private(root, true)?;
    let file = lock_file(root)?;
    file.lock()?;
    Ok(file)
}

/// Takes the session's lock, unless another Writan has it. Only with [`lock_root`] held.
fn lock(dir: &Path) -> Result<File, OpenError> {
    open_private(dir, true)?;
    let file = lock_file(dir)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(OpenError::Busy),
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

impl Store {
    /// Starts keeping a session in `root`, the `collab` folder in Writan's app data. Returns once
    /// its head is on disk.
    ///
    /// On Windows, `Ok` doesn't cover the folders this made: nothing documented says that their
    /// names are on disk by then, and a power cut that took one would take the session with it.
    pub fn create(root: &Path, head: &Head, opening: &[u8]) -> Result<Store, OpenError> {
        let dir = folder(root, &head.session)?;
        if head.v != VERSION {
            return Err(invalid("another version's head").into());
        }
        let json = serde_json::to_string(head).map_err(io::Error::other)?;
        // Checked before anything is copied: the envelope's own length is a u32.
        if json.len() + opening.len() + PREFIX > MAX_RECORD {
            return Err(io::Error::from(ErrorKind::FileTooLarge).into());
        }
        let payload = encode_binary_envelope(&json, opening);
        create_root(root)?;
        let _root = lock_root(root)?;
        create_private_dir(&dir)?;
        let made = (|| {
            let lock = lock(&dir)?;
            // Under another name until it's whole, so there's never a log without a head. Closed
            // before it's renamed: Windows can refuse to rename an open file.
            let new = dir.join("log.new");
            let mut file = create_private(&new)?;
            let len = (payload.len() as u32).to_be_bytes();
            file.write_all(&len)?;
            file.write_all(&checksum(&len, &payload).to_be_bytes())?;
            file.write_all(&payload)?;
            file.sync_all()?;
            drop(file);
            publish(&new, &dir.join("log"))?;
            sync_dir(root)?;
            let file = open_private(&dir.join("log"), false)?;
            let size = (PREFIX + payload.len()) as u64;
            Self::writing(&dir, lock, file, size, History::new(head.epoch.clone()))
        })();
        if made.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        made
    }

    /// Opens a session to go on with it, and reads what it holds. Whatever can't be read at the
    /// end is cut off ([`Contents::cut`]).
    pub fn open(root: &Path, session: &str) -> Result<(Store, Contents), OpenError> {
        let (dir, lock, mut file) = take(root, session)?;
        let size = file.metadata()?.len();
        let mut records = Vec::new();
        let mut from = BufReader::with_capacity(64 << 10, &mut file);
        let (head, opening, history, cut) = read_log(&mut from, size, |r| add(&mut records, r))?;
        // It could be the folder of another session, copied.
        if head.session != session {
            return Err(OpenError::Unreadable);
        }
        let good = size - cut;
        if cut > 0 {
            file.set_len(good)?;
        }
        // What was read may only be in memory yet, if Writan stopped before it was synced. So may
        // the names that lead to it.
        file.sync_all()?;
        sync_dir(&dir)?;
        sync_dir(root)?;
        root.parent().map_or(Ok(()), sync_dir)?;
        let store = Self::writing(&dir, lock, file, good, history)?;
        let contents = Contents {
            head,
            opening,
            records,
            cut,
        };
        Ok((store, contents))
    }

    fn writing(
        dir: &Path,
        lock: File,
        mut log: File,
        size: u64,
        history: History,
    ) -> Result<Store, OpenError> {
        let lock = Arc::new(lock);
        log.seek(SeekFrom::Start(size))?;
        Ok(Store {
            writer: Writer::start(log, Some(lock.clone()), size, history)?,
            dir: dir.to_owned(),
            lock,
        })
    }

    /// Adds a record. When this is `Err`, it was refused, and `done` never runs. Otherwise `done`
    /// runs once, on the writer's thread, in the order of the records: with `Ok` when this and
    /// every record before it are on disk, and with `Err` when that's not known. It shouldn't
    /// take long, since the next records wait for it.
    ///
    /// On Windows, `Ok` covers what's in the log, but not the names of the folders it's in
    /// ([`Store::create`]).
    ///
    /// This only waits for memory, never for the disk.
    pub fn append(
        &self,
        record: &Record,
        done: impl FnOnce(Result<(), StoreError>) + Send + 'static,
    ) -> Result<(), StoreError> {
        self.writer.put(record, Some(Box::new(done)))
    }

    /// Adds a record nobody waits for: it's written soon, and synced with the next [`Store::append`]
    /// or when the store closes. If it can't be written, the next call says so.
    pub fn write(&self, record: &Record) -> Result<(), StoreError> {
        self.writer.put(record, None)
    }

    /// Replaces the file `name` in the session's folder, once every record before this is on disk.
    /// Like [`Store::append`], this doesn't wait, and `done` runs only if this is `Ok`.
    pub fn replace(
        &self,
        name: &str,
        bytes: Vec<u8>,
        done: impl FnOnce(Result<(), StoreError>) + Send + 'static,
    ) -> Result<(), StoreError> {
        self.writer
            .replace(self.dir.join(name), bytes, Box::new(done))
    }

    /// Has what's waiting written and synced, and then lets go of the session. Doesn't wait for
    /// that: [`Closing::wait`] does.
    pub fn close(self) -> Closing {
        self.writer.stop();
        Closing(self)
    }

    /// Notes that sharing ended, and closes. For [`Closing::delete`]: if that's cut short, the
    /// next launch takes away the rest ([`look`]).
    pub fn end(self) -> Closing {
        // The folder goes either way, so it doesn't matter if this can't be written.
        let _ = self.write(&Record::Note(Note::End));
        self.close()
    }
}

impl Closing {
    /// Waits until everything is written and the session can be opened again. `Err` when any of it
    /// isn't known to be on disk. Inside a `done` it can't wait, and fails.
    pub fn wait(mut self) -> Result<(), StoreError> {
        match self.0.writer.close() {
            Err(StoreError::Closed) => Ok(()),
            result => result,
        }
    }

    /// Waits as well, and then takes the session's folder away.
    pub fn delete(self) -> io::Result<()> {
        let Store {
            mut writer,
            dir,
            lock,
        } = self.0;
        writer.join()?;
        let _root = lock_root(dir.parent().ok_or_else(|| invalid("not a folder"))?)?;
        // Windows doesn't remove a folder with an open file in it. Nobody else can take the
        // session while the root is locked.
        drop(lock);
        remove(&dir)
    }
}

/// Removes a session's folder: first the log and its secrets.
fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join("log")) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    fs::remove_dir_all(dir)
}

/// Takes a session that nobody has open, and opens its log.
fn take(root: &Path, session: &str) -> Result<(PathBuf, File, File), OpenError> {
    let dir = folder(root, session)?;
    let none = |e: io::Error| match e.kind() {
        ErrorKind::NotFound => OpenError::None,
        _ => OpenError::Io(e),
    };
    let root_lock = lock_root(root).map_err(none)?;
    open_private(&dir, true).map_err(none)?;
    let lock = lock(&dir)?;
    drop(root_lock);
    let log = open_private(&dir.join("log"), false).map_err(none)?;
    Ok((dir, lock, log))
}

// ── What earlier launches left ──

/// What's left of a session that isn't open.
#[derive(Debug)]
pub enum Left {
    /// It can go on. `used` is when its log was last written.
    Session {
        outline: Box<Outline>,
        used: SystemTime,
    },
    /// It can't be read, so it may hold anything. It stays as it is.
    Unreadable { used: SystemTime },
    /// Nothing anyone could need: sharing ended or never started, only this computer's agents were
    /// in it, whose changes are the document's own and so in crash recovery, or it's from before
    /// sessions could be resumed.
    Nothing,
    /// Not for this Writan to touch: another one has it open, or a later one wrote it.
    NotOurs,
}

/// Reads a session's outline and lets go of it again. `used`: when its log was last written, also
/// when the rest can't be read.
pub fn outline(root: &Path, session: &str, used: &mut SystemTime) -> Result<Outline, OpenError> {
    let (_dir, _lock, mut file) = take(root, session)?;
    let meta = file.metadata()?;
    *used = meta.modified()?;
    let (mut notes, mut last_seq) = (Vec::new(), 0);
    let mut from = BufReader::with_capacity(64 << 10, &mut file);
    let (head, _, _, cut) = read_log(&mut from, meta.len(), |r| match r {
        Record::Op(op) => last_seq = op.seq,
        Record::Note(Note::Back { to }) => {
            last_seq = to;
            notes.iter_mut().for_each(|n: &mut Note| n.go_back(to));
        }
        Record::Note(note) => notes.push(note),
    })?;
    if head.session != session {
        return Err(OpenError::Unreadable);
    }
    Ok(Outline {
        head,
        notes,
        last_seq,
        cut,
    })
}

/// Looks at a host's session without opening it.
pub fn look(root: &Path, session: &str) -> Left {
    let mut used = SystemTime::now();
    match outline(root, session, &mut used) {
        Ok(outline) if outline.ended() || outline.is_private() || outline.is_idle() => {
            Left::Nothing
        }
        Ok(outline) => Left::Session {
            outline: Box::new(outline),
            used,
        },
        Err(OpenError::None | OpenError::Older) => Left::Nothing,
        Err(OpenError::Busy | OpenError::Newer) => Left::NotOurs,
        Err(OpenError::Unreadable | OpenError::Io(_)) => Left::Unreadable { used },
    }
}

/// The sessions there are folders of.
pub fn list(root: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut sessions = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        let session = name.to_str().and_then(|n| n.strip_prefix("host-"));
        sessions.extend(
            session
                .filter(|s| folder(root, s).is_ok())
                .map(str::to_owned),
        );
    }
    Ok(sessions)
}

/// Deletes a session, unless a Writan has it open.
pub fn delete(root: &Path, session: &str) -> Result<(), OpenError> {
    let dir = folder(root, session)?;
    let _root = lock_root(root)?;
    // Let go of again at once: Windows doesn't remove a folder with an open file in it.
    drop(lock(&dir)?);
    Ok(remove(&dir)?)
}

/// Counts a session as used now, so it's kept for as long again.
pub fn keep_longer(root: &Path, session: &str) -> io::Result<()> {
    let log = folder(root, session)?.join("log");
    open_private(&log, false)?.set_modified(SystemTime::now())
}

/// Notes that the person was told `what` is wrong with a session. False if they had been already.
pub fn tell(root: &Path, session: &str, what: &str) -> io::Result<bool> {
    let name = folder(root, session)?.join(format!("told-{what}"));
    match create_private(&name) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        made => made.map(|_| true),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Keep,
    Delete,
    /// It's old enough to go, but holds or may hold changes that are nowhere else: ask first.
    Ask,
}

/// What to do at launch with a session last used at `used`, now that it's `now`. `saved`: the
/// document's file, as it is now, has everything that's in the session ([`Outline::all_saved`]).
pub fn fate(saved: bool, used: SystemTime, now: SystemTime) -> Fate {
    // A clock set back makes it look newer, which only keeps it longer.
    if now.duration_since(used).unwrap_or_default() < KEEP {
        Fate::Keep
    } else if saved {
        Fate::Delete
    } else {
        Fate::Ask
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Makes a log one that a Writan with format `v` made. Both have one digit.
    pub(in crate::collab) fn set_version(log: &Path, v: u32) {
        let mut bytes = fs::read(log).unwrap();
        let len = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        let head = &mut bytes[PREFIX..PREFIX + len];
        let was = format!(r#"{{"v":{VERSION}"#);
        let at = head.windows(was.len()).position(|w| w == was.as_bytes());
        head[at.unwrap() + was.len() - 1] = b'0' + v as u8;
        let crc = checksum(&(len as u32).to_be_bytes(), head);
        bytes[4..8].copy_from_slice(&crc.to_be_bytes());
        fs::write(log, bytes).unwrap();
    }
    use proptest::prelude::*;
    use std::sync::mpsc::channel;

    thread_local! {
        /// The folders this thread synced.
        pub(in crate::collab) static SYNCED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn head() -> Head {
        Head {
            v: VERSION,
            session: "abc-_123".into(),
            epoch: "00112233aabbccdd".into(),
            engine: "e".into(),
            version: "1.2.0".into(),
            kind: "docx".into(),
            name: "Budget.docx".into(),
            token: "secret-token".into(),
            host_key: "hk".into(),
            path: Some(HERE.into()),
            sha: Some("s0".into()),
            unsaved: false,
            guest: None,
        }
    }

    const HERE: &str = "/home/sam/Budget.docx";

    fn entry(seq: u64, text: &str) -> String {
        let text = serde_json::to_string(text).unwrap();
        format!(r#"{{"seq":{seq},"client":"c","id":"c:{seq}","base":0,"steps":{{"t":{text}}}}}"#)
    }

    fn op(before: &str, seq: u64, text: &str) -> Op {
        let entry = entry(seq, text);
        Op::named(&chain(before, &entry), &entry).unwrap()
    }

    /// `n` changes, one after another.
    fn ops(n: u64, text: &str) -> Vec<Op> {
        let mut h = head().epoch;
        (1..=n)
            .map(|seq| {
                let op = op(&h, seq, text);
                h = op.h.clone();
                op
            })
            .collect()
    }

    fn save(seq: u64, sha: &str, old: &str) -> Record {
        let (sha, old) = (sha.into(), Some(old.into()));
        Record::Note(Note::Save {
            seq,
            sha,
            old,
            path: None,
        })
    }

    fn saved(seq: u64, sha: &str) -> Record {
        let sha = sha.into();
        Record::Note(Note::Saved {
            seq,
            sha,
            path: None,
        })
    }

    /// The same, for a Save As.
    fn to(path: &str, record: Record) -> Record {
        let to = Some(path.to_owned());
        Record::Note(match record {
            Record::Note(Note::Save { seq, sha, old, .. }) => Note::Save {
                seq,
                sha,
                old,
                path: to,
            },
            Record::Note(Note::Saved { seq, sha, .. }) => Note::Saved { seq, sha, path: to },
            _ => panic!("not a save"),
        })
    }

    /// One of each kind of record, with changes between them.
    fn some_records() -> Vec<Record> {
        let mut ops = ops(3, "héllo \u{1F600}").into_iter().map(Record::Op);
        vec![
            Record::Note(Note::Guest {
                seat: "s".into(),
                name: "Lee".into(),
                removed: false,
                first: None,
            }),
            Record::Note(Note::Claim {
                client: "c".into(),
                key: "k".into(),
                seat: "s".into(),
                name: "Léa".into(),
                agent: Some("claude".into()),
                host: false,
            }),
            ops.next().unwrap(),
            Record::Note(Note::Way { internet: true }),
            ops.next().unwrap(),
            save(2, "s1", "s0"),
            saved(2, "s1"),
            ops.next().unwrap(),
            Record::Note(Note::End),
        ]
    }

    fn contents(records: Vec<Record>) -> Contents {
        Contents {
            head: head(),
            opening: b"opening bytes".to_vec(),
            records,
            cut: 0,
        }
    }

    fn put_record(log: &mut Vec<u8>, payload: &[u8]) {
        let len = (payload.len() as u32).to_be_bytes();
        log.extend_from_slice(&len);
        log.extend_from_slice(&checksum(&len, payload).to_be_bytes());
        log.extend_from_slice(payload);
    }

    /// The log of `c`, and where each of its records ends, the head's first.
    fn log_of(c: &Contents) -> (Vec<u8>, Vec<usize>) {
        let mut log = Vec::new();
        let json = serde_json::to_string(&c.head).unwrap();
        put_record(&mut log, &encode_binary_envelope(&json, &c.opening));
        let mut ends = vec![log.len()];
        for r in &c.records {
            put_record(&mut log, &r.encode());
            ends.push(log.len());
        }
        (log, ends)
    }

    fn read(log: &[u8]) -> Result<Contents, OpenError> {
        let mut records = Vec::new();
        let (head, opening, _, cut) =
            read_log(&mut &log[..], log.len() as u64, |r| records.push(r))?;
        Ok(Contents {
            head,
            opening,
            records,
            cut,
        })
    }

    fn last_seq(c: &Contents) -> u64 {
        c.outline().last_seq
    }

    /// `log`, damaged from byte `at` on, reads as exactly the records that end before that.
    fn check_prefix(c: &Contents, ends: &[usize], log: &[u8], at: usize) {
        match read(log) {
            Err(OpenError::Unreadable | OpenError::Newer) => assert!(at < ends[0], "byte {at}"),
            Err(e) => panic!("byte {at}: {e:?}"),
            Ok(got) => {
                let whole = ends.iter().filter(|&&end| end <= at).count();
                assert!(whole > 0, "byte {at}: a damaged head was read");
                assert_eq!(got.head, c.head);
                assert_eq!(got.opening, c.opening);
                assert_eq!(got.records, c.records[..whole - 1], "byte {at}");
                assert_eq!(got.cut, (log.len() - ends[whole - 1]) as u64);
            }
        }
    }

    #[test]
    fn a_log_cut_at_any_byte_is_what_came_before() {
        let c = contents(some_records());
        let (log, ends) = log_of(&c);
        assert_eq!(read(&log).unwrap(), c);
        for at in 0..log.len() {
            check_prefix(&c, &ends, &log[..at], at);
            // As after a power cut, when the file is longer than what got written.
            let mut zeros = log.clone();
            zeros[at..].fill(0);
            check_prefix(&c, &ends, &zeros[..], at);
        }
    }

    #[test]
    fn a_length_takes_no_more_memory_than_there_are_bytes() {
        // Reading into the buffer would fail if it asked for more than is left.
        struct Few<'a>(&'a [u8]);
        impl Read for Few<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                assert!(buf.len() <= 64, "asked for {} bytes", buf.len());
                self.0.read(buf)
            }
        }
        for len in [0, 57, 1 << 20, MAX_RECORD as u32, u32::MAX] {
            let mut log = len.to_be_bytes().to_vec();
            log.resize(64, 7);
            assert!(read_record(&mut Few(&log), 64).unwrap().is_none(), "{len}");
        }
    }

    #[test]
    fn records_out_of_place_end_the_log() {
        let all = ops(3, "x");
        let swapped = vec![Record::Op(all[1].clone()), Record::Op(all[0].clone())];
        let skipped = vec![Record::Op(all[0].clone()), Record::Op(all[2].clone())];
        // Another history's change with the right number.
        let foreign = vec![
            Record::Op(all[0].clone()),
            Record::Op(op("0000000000000000", 2, "x")),
        ];
        for (records, good) in [(swapped, 0), (skipped, 1), (foreign, 1)] {
            let got = read(&log_of(&contents(records)).0).unwrap();
            assert_eq!(last_seq(&got), good);
            assert!(got.cut > 0);
        }
    }

    /// The changes after the one it goes back to are gone, and what else was noted stays. It goes on from there, with
    /// changes that go on from that one.
    #[test]
    fn a_log_that_goes_back_goes_on_from_there() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::create(tmp.path(), &head(), b"doc").unwrap();
        let all = ops(3, "x");
        let removed = Record::Note(Note::Guest {
            seat: "s".into(),
            name: "Sam".into(),
            removed: true,
            first: None,
        });
        for op in &all {
            append_wait(&store, &Record::Op(op.clone()));
        }
        append_wait(&store, &removed);
        let back = |to| Record::Note(Note::Back { to });
        assert_eq!(store.write(&back(4)), Err(StoreError::OutOfOrder));
        append_wait(&store, &back(1));
        assert_eq!(
            store.write(&Record::Op(all[2].clone())),
            Err(StoreError::OutOfOrder)
        );
        let other = op(&all[0].h, 2, "y");
        append_wait(&store, &Record::Op(other.clone()));
        store.close().wait().unwrap();
        let mut used = SystemTime::now();
        let outline = outline(tmp.path(), &head().session, &mut used).unwrap();
        assert_eq!((outline.last_seq, outline.notes.len()), (2, 1));
        let (_store, kept) = Store::open(tmp.path(), &head().session).unwrap();
        let first = Record::Op(all[0].clone());
        assert_eq!(kept.records, [first, removed, Record::Op(other)]);
        assert_eq!(kept.cut, 0);
    }

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

        /// Any changes and notes come back as they were, and with any stretch overwritten, what's
        /// read is still the start of them.
        #[test]
        fn any_log_reads_back_or_as_its_start(
            texts in prop::collection::vec(any::<String>(), 0..12),
            opening in prop::collection::vec(any::<u8>(), 0..200),
            noise in prop::collection::vec(any::<u8>(), 1..40),
            place in any::<prop::sample::Index>(),
        ) {
            let mut c = contents(Vec::new());
            c.opening = opening;
            let mut h = c.head.epoch.clone();
            for (i, text) in texts.iter().enumerate() {
                let op = op(&h, i as u64 + 1, text);
                h = op.h.clone();
                c.records.push(Record::Op(op));
                c.records.push(Record::Note(Note::Guest {
                    seat: text.clone(),
                    name: text.clone(),
                    removed: false,
                    first: None,
                }));
            }
            let (log, ends) = log_of(&c);
            prop_assert_eq!(&read(&log).unwrap(), &c);
            let at = place.index(log.len());
            let mut bad = log.clone();
            for (b, n) in bad[at..].iter_mut().zip(&noise) {
                *b = *n;
            }
            let first = bad.iter().zip(&log).position(|(a, b)| a != b).unwrap_or(log.len());
            check_prefix(&c, &ends, &bad, first);
        }

        /// Whatever is in the file, reading it ends without a panic.
        #[test]
        fn anything_can_be_read(
            noise in prop::collection::vec(any::<u8>(), 0..400),
            payloads in prop::collection::vec(prop::collection::vec(any::<u8>(), 1..60), 0..6),
            json in prop::collection::vec("[\\[\\]{}\",:a-z0-9]{0,40}", 0..6),
        ) {
            let _ = read(&noise);
            // With checksums that are right, after a head that is too.
            let (mut log, _) = log_of(&contents(Vec::new()));
            for p in payloads.iter().map(Vec::as_slice).chain(json.iter().map(String::as_bytes)) {
                put_record(&mut log, p);
                let mut op = OP.as_bytes().to_vec();
                op.extend_from_slice(p);
                put_record(&mut log, &op);
            }
            prop_assert!(read(&log).is_ok());
        }
    }

    // ── Disks that fail ──

    #[derive(Default)]
    pub struct Plan {
        /// What's written, and how much of it is synced.
        pub bytes: Vec<u8>,
        pub synced: usize,
        pub syncs: usize,
        /// Bytes that fit.
        pub room: Option<usize>,
        /// The sync that fails, counting from 1.
        pub bad_sync: Option<usize>,
        /// How long each takes.
        pub slow: Duration,
        /// None finishes until this is off again.
        pub stuck: bool,
    }

    #[derive(Clone, Default)]
    pub struct Fake(pub Arc<Mutex<Plan>>);

    /// [`Store::create`], whose log then goes on on `disk`.
    pub fn create_on(
        disk: &Fake,
        root: &Path,
        head: &Head,
        opening: &[u8],
    ) -> Result<Store, OpenError> {
        let mut store = Store::create(root, head, opening)?;
        store.writer = Writer::start(disk.clone(), None, 0, History::new(head.epoch.clone()))?;
        Ok(store)
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut p = self.0.lock().unwrap();
            let fits = p.room.map_or(buf.len(), |room| room - p.bytes.len());
            if fits == 0 {
                return Err(ErrorKind::StorageFull.into());
            }
            let n = fits.min(buf.len());
            p.bytes.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Disk for Fake {
        fn sync(&mut self) -> io::Result<()> {
            let slow = self.0.lock().unwrap().slow;
            std::thread::sleep(slow);
            while self.0.lock().unwrap().stuck {
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut p = self.0.lock().unwrap();
            p.syncs += 1;
            if p.bad_sync == Some(p.syncs) {
                return Err(io::Error::other("the drive is gone"));
            }
            p.synced = p.bytes.len();
            Ok(())
        }

        fn cut(&mut self, len: u64) -> io::Result<()> {
            self.0.lock().unwrap().bytes.truncate(len as usize);
            Ok(())
        }
    }

    fn writer(disk: &Fake) -> Writer {
        Writer::start(disk.clone(), None, 0, History::new(head().epoch)).unwrap()
    }

    /// Appends each and says, in order, how it went, and whether its bytes were synced by then.
    /// A record refused straight away counts as its error.
    fn append_all(w: &Writer, disk: &Fake, ops: &[Op]) -> Vec<Result<(), StoreError>> {
        let (tx, rx) = channel();
        let mut end = 0;
        for (i, op) in ops.iter().enumerate() {
            let record = Record::Op(op.clone());
            end += PREFIX + record.encode().len();
            let (told, disk) = (tx.clone(), disk.clone());
            let done = move |r: Result<(), StoreError>| {
                assert!(r.is_err() || disk.0.lock().unwrap().synced >= end);
                told.send((i, r)).unwrap();
            };
            if let Err(e) = w.put(&record, Some(Box::new(done))) {
                tx.send((i, Err(e))).unwrap();
            }
        }
        drop(tx);
        let mut all: Vec<_> = rx.iter().collect();
        assert_eq!(all.len(), ops.len(), "each is told once");
        all.sort_by_key(|(i, _)| *i);
        all.into_iter().map(|(_, r)| r).collect()
    }

    /// The kept ones come first, and are exactly what's in the file.
    fn check_kept(disk: &Fake, ops: &[Op], told: &[Result<(), StoreError>]) -> usize {
        let kept = told.iter().take_while(|r| r.is_ok()).count();
        assert!(told[kept..].iter().all(Result::is_err), "{told:?}");
        let want: Vec<Record> = ops[..kept].iter().cloned().map(Record::Op).collect();
        let (log, ends) = log_of(&contents(want));
        assert_eq!(disk.0.lock().unwrap().bytes, log[ends[0]..]);
        kept
    }

    #[test]
    fn a_full_disk_keeps_whole_records_and_says_which() {
        let all = ops(20, "some text");
        let one = PREFIX + Record::Op(all[0].clone()).encode().len();
        for room in [0, 1, one - 1, one, one * 7 + 5] {
            let disk = Fake::default();
            disk.0.lock().unwrap().room = Some(room);
            let mut w = writer(&disk);
            let told = append_all(&w, &disk, &all);
            let kept = check_kept(&disk, &all, &told);
            assert!(kept <= room / one);
            assert_eq!(told[19], Err(StoreError::Full));
            // Nor afterwards, even with room again.
            disk.0.lock().unwrap().room = None;
            assert_eq!(w.put(&Record::Note(Note::End), None), Err(StoreError::Full));
            assert_eq!(w.close(), Err(StoreError::Full));
        }
    }

    #[test]
    fn a_failed_sync_is_never_taken_for_kept() {
        let all = ops(200, "x");
        for bad in 1..4 {
            let disk = Fake::default();
            {
                let mut p = disk.0.lock().unwrap();
                p.bad_sync = Some(bad);
                p.slow = Duration::from_millis(2);
            }
            let w = writer(&disk);
            // In turns, so there are several syncs. Every later one would succeed.
            let mut told = Vec::new();
            for op in &all {
                let (tx, rx) = channel();
                let done = move |r| tx.send(r).unwrap();
                match w.put(&Record::Op(op.clone()), Some(Box::new(done))) {
                    Ok(()) => told.push(rx.recv().unwrap()),
                    Err(e) => told.push(Err(e)),
                }
            }
            assert_eq!(check_kept(&disk, &all, &told), bad - 1);
            assert!(matches!(&told[199], Err(StoreError::Io(_, m)) if m.contains("gone")));
            assert_eq!(disk.0.lock().unwrap().syncs, bad);
        }
    }

    #[test]
    fn what_waits_for_a_stuck_disk_has_a_limit() {
        let disk = Fake::default();
        disk.0.lock().unwrap().stuck = true;
        let w = writer(&disk);
        let big = "x".repeat(MAX_RECORD / 2);
        let mut h = head().epoch;
        let mut refused = None;
        for seq in 1..=8 {
            let op = op(&h, seq, &big);
            if let Err(e) = w.put(&Record::Op(op.clone()), Some(Box::new(|_| {}))) {
                refused = Some((seq, e));
                break;
            }
            h = op.h;
        }
        disk.0.lock().unwrap().stuck = false;
        // Half a record each, and two records' worth may wait.
        assert_eq!(refused, Some((4, StoreError::Slow)));
    }

    #[test]
    fn a_change_that_doesnt_go_on_from_the_last_is_refused() {
        let disk = Fake::default();
        let mut w = writer(&disk);
        let all = ops(3, "x");
        w.put(&Record::Op(all[0].clone()), None).unwrap();
        for wrong in [all[0].clone(), all[2].clone(), op("other", 2, "x")] {
            let told = w.put(&Record::Op(wrong), None);
            assert_eq!(told, Err(StoreError::OutOfOrder));
        }
        // It says so and goes on.
        w.put(&Record::Op(all[1].clone()), None).unwrap();
        assert_eq!(w.close(), Err(StoreError::Closed));
        let p = disk.0.lock().unwrap();
        assert_eq!((p.synced, p.syncs), (p.bytes.len(), 1), "closing syncs");
    }

    #[test]
    fn only_what_can_be_read_back_is_taken() {
        let entry = entry(1, "x");
        for bad in [
            "",
            "é",
            "[]",
            "{}",
            "null",
            &entry[1..],
            &format!(" {entry}"),
        ] {
            assert_eq!(Op::named("h", bad), None, "{bad}");
        }
    }

    // ── In a folder ──

    fn root() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("data").join("collab");
        (tmp, root)
    }

    fn append_wait(store: &Store, record: &Record) {
        let (tx, rx) = channel();
        store.append(record, move |r| tx.send(r).unwrap()).unwrap();
        rx.recv().unwrap().unwrap();
    }

    /// Runs `f` while names in `dir` can be changed but it can't be opened, so syncing it fails.
    /// Not for root, who can open anything.
    #[cfg(unix)]
    fn while_unsyncable(dir: &Path, f: impl FnOnce()) {
        use std::os::unix::fs::PermissionsExt;
        let set = |mode| fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        set(0o300);
        if File::open(dir).is_err() {
            f();
        }
        set(0o700);
    }

    #[cfg(unix)]
    #[test]
    fn a_new_folders_name_is_synced_too() {
        // `collab` in a folder that was there, and with one between them made as well.
        for path in ["collab", "data/collab"] {
            let tmp = tempfile::tempdir().unwrap();
            let above = tmp.path().join("above");
            fs::create_dir(&above).unwrap();
            while_unsyncable(&above, || {
                let made = Store::create(&above.join(path), &head(), b"");
                assert!(matches!(made, Err(OpenError::Io(_))), "{path}");
            });
        }
    }

    #[test]
    fn closing_doesnt_wait_for_what_waits_for_the_one_who_closes() {
        let (_tmp, root) = root();
        let relay = Arc::new(Mutex::new(()));
        let mut store = Store::create(&root, &head(), b"").unwrap();
        for (op, wait) in ops(2, "x").into_iter().zip([false, true]) {
            let (tx, rx) = channel();
            let theirs = relay.clone();
            let held = relay.lock().unwrap();
            let done = move |r| {
                drop(theirs.lock().unwrap());
                tx.send(r).unwrap();
            };
            store.append(&Record::Op(op), done).unwrap();
            let closing = store.close();
            if wait {
                drop(held);
                closing.wait().unwrap();
                // By now it has been told, and the session is free.
                assert_eq!(rx.try_recv(), Ok(Ok(())));
            } else {
                drop(closing);
                drop(held);
                assert_eq!(rx.recv().unwrap(), Ok(()));
            }
            store = loop {
                match Store::open(&root, "abc-_123") {
                    // Nobody waited for the thread to let go of it.
                    Err(OpenError::Busy) if !wait => std::thread::yield_now(),
                    opened => break opened.unwrap().0,
                }
            };
        }
        assert_eq!(store.writer.shared.queue().history.last(), 2);
    }

    #[test]
    fn nobody_gets_a_session_that_is_being_deleted() {
        let (_tmp, root) = root();
        for _ in 0..100 {
            let store = Store::create(&root, &head(), b"").unwrap();
            assert!(matches!(delete(&root, "abc-_123"), Err(OpenError::Busy)));
            std::thread::scope(|s| {
                let deleted = s.spawn(|| store.end().delete());
                loop {
                    match Store::open(&root, "abc-_123") {
                        Err(OpenError::Busy) => {}
                        Err(OpenError::None) => break,
                        other => panic!("{:?}", other.map(|(_, c)| c)),
                    }
                }
                deleted.join().unwrap().unwrap();
            });
        }
    }

    #[cfg(unix)]
    #[test]
    fn nothing_but_a_plain_file_or_folder_is_opened() {
        use std::os::unix::{ffi::OsStrExt, fs::symlink};
        // With nobody at its other end, opening a pipe to read it would wait for good.
        let pipe = |path: &Path| {
            let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        };
        let (tmp, root) = root();
        let dir = root.join("host-abc-_123");
        let store = Store::create(&root, &head(), b"").unwrap();
        store.close().wait().unwrap();
        let open = || Store::open(&root, "abc-_123").map(|_| ());
        let kept = tmp.path().join("kept");
        let files = [dir.join("log"), dir.join("lock"), root.join("lock")];
        for name in files.iter().chain([&dir, &root]) {
            fs::rename(name, &kept).unwrap();
            pipe(name);
            assert!(matches!(open(), Err(OpenError::Io(_))), "{name:?}");
            fs::remove_file(name).unwrap();
            fs::rename(&kept, name).unwrap();
        }
        // A link in place of the `collab` folder isn't followed either.
        fs::rename(&root, &kept).unwrap();
        symlink(&kept, &root).unwrap();
        assert!(matches!(open(), Err(OpenError::Io(_))));
        assert!(Store::create(&root, &head(), b"").is_err());
        fs::remove_file(&root).unwrap();
        fs::rename(&kept, &root).unwrap();
        open().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_link_in_place_of_a_folder_isnt_followed() {
        let (tmp, root) = root();
        let store = Store::create(&root, &head(), b"").unwrap();
        store.close().wait().unwrap();
        // A junction, which anyone may make, unlike a symbolic link.
        let kept = tmp.path().join("kept");
        for name in [root.clone(), root.join("host-abc-_123")] {
            fs::rename(&name, &kept).unwrap();
            let made = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([&name, &kept])
                .status();
            assert!(made.unwrap().success());
            let opened = Store::open(&root, "abc-_123");
            assert!(matches!(opened, Err(OpenError::Io(_))), "{name:?}");
            fs::remove_dir(&name).unwrap();
            fs::rename(&kept, &name).unwrap();
        }
        Store::open(&root, "abc-_123").unwrap();
    }

    #[test]
    fn a_session_goes_on_where_it_was() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(), b"opening bytes").unwrap();
        let all = ops(4, "x");
        append_wait(&store, &Record::Op(all[0].clone()));
        store.write(&Record::Op(all[1].clone())).unwrap();
        store.close().wait().unwrap();

        // Cut short in the middle of the last record.
        let path = root.join("host-abc-_123").join("log");
        let size = fs::metadata(&path).unwrap().len();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(size - 3).unwrap();
        drop(file);
        let (store, got) = Store::open(&root, "abc-_123").unwrap();
        assert_eq!(last_seq(&got), 1);
        assert!(got.cut > 0);
        append_wait(&store, &Record::Op(all[1].clone()));
        append_wait(&store, &Record::Op(all[2].clone()));
        store.close().wait().unwrap();

        let (_store, got) = Store::open(&root, "abc-_123").unwrap();
        let want = all[..3].iter().cloned().map(Record::Op).collect();
        assert_eq!(got, contents(want));
    }

    #[test]
    fn only_one_writan_has_a_session_open() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(), b"").unwrap();
        let open = || Store::open(&root, "abc-_123").map(|_| ());
        assert!(matches!(open(), Err(OpenError::Busy)));
        assert!(Store::create(&root, &head(), b"").is_err());
        store.close().wait().unwrap();
        open().unwrap();
    }

    #[test]
    fn a_deleted_session_leaves_nothing() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(), b"").unwrap();
        store.write(&Record::Op(ops(1, "x").remove(0))).unwrap();
        store.end().delete().unwrap();
        // But the lock all sessions share.
        let left = fs::read_dir(&root).unwrap();
        let left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["lock"]);
        let opened = Store::open(&root, "abc-_123");
        assert!(matches!(opened, Err(OpenError::None)));
    }

    /// Only what nobody could need counts as nothing. Whatever else is there, however damaged, may be
    /// the only copy of someone's changes.
    #[test]
    fn what_an_earlier_launch_left_is_told_apart() {
        let (_tmp, root) = root();
        assert!(list(&root).unwrap().is_empty());
        let create = |session: &str, public: bool| {
            let mut head = head();
            head.session = session.into();
            let store = Store::create(&root, &head, b"opening").unwrap();
            if public {
                let way = Note::Way { internet: true };
                store.write(&Record::Note(way)).unwrap();
            }
            store.write(&Record::Op(ops(1, "x").remove(0))).unwrap();
            store
        };
        let log = |session: &str| root.join(format!("host-{session}")).join("log");
        create("shared", true).close().wait().unwrap();
        // Stopped while its log was cut short, before it had one, and while it was being deleted.
        create("cut", true).close().wait().unwrap();
        let long = OpenOptions::new().append(true).open(log("cut"));
        long.unwrap().write_all(b"half a rec").unwrap();
        create("early", true).close().wait().unwrap();
        fs::rename(log("early"), root.join("host-early").join("log.new")).unwrap();
        create("ended", true).end().wait().unwrap();
        create("agents", false).close().wait().unwrap();
        let open = create("open", true);
        for (session, v) in [("newer", VERSION + 1), ("older", 1), ("bad", 0)] {
            create(session, true).close().wait().unwrap();
            let mut c = contents(Vec::new());
            c.head.v = v;
            let mut bytes = log_of(&c).0;
            if v == 0 {
                bytes[20] ^= 1;
            }
            fs::write(log(session), bytes).unwrap();
        }
        fs::rename(root.join("host-shared"), root.join("host-copied")).unwrap();
        create("shared", true).close().wait().unwrap();
        fs::write(root.join("endpoint.key"), b"key").unwrap();
        let mut left: Vec<_> = list(&root).unwrap();
        left.sort();
        let left = left.iter().map(|session| {
            let what = match look(&root, session) {
                Left::Session { outline, .. } => {
                    assert_eq!((outline.last_seq, outline.cut > 0), (1, session == "cut"));
                    "goes on"
                }
                Left::Unreadable { .. } => "unreadable",
                Left::Nothing => "nothing",
                Left::NotOurs => "not ours",
            };
            (session.as_str(), what)
        });
        assert_eq!(
            left.collect::<Vec<_>>(),
            [
                ("agents", "nothing"),
                ("bad", "unreadable"),
                ("copied", "unreadable"),
                ("cut", "goes on"),
                ("early", "nothing"),
                ("ended", "nothing"),
                ("newer", "not ours"),
                ("older", "nothing"),
                ("open", "not ours"),
                ("shared", "goes on"),
            ]
        );
        assert!(matches!(delete(&root, "open"), Err(OpenError::Busy)));
        open.close().wait().unwrap();
        delete(&root, "open").unwrap();
        assert!(!root.join("host-open").exists());
    }

    #[test]
    fn what_the_person_heard_is_said_once() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(), b"").unwrap();
        store.close().wait().unwrap();
        let told = || tell(&root, "abc-_123", "moved").unwrap();
        assert!(told() && !told() && !told());
        assert!(tell(&root, "abc-_123", "old").unwrap());
        // It opens and goes all the same.
        Store::open(&root, "abc-_123").unwrap();
        while delete(&root, "abc-_123").is_err() {}
        assert!(list(&root).unwrap().is_empty());
    }

    #[test]
    fn a_session_id_from_elsewhere_stays_in_its_folder() {
        let (_tmp, root) = root();
        for id in ["", "..", "a/b", "a\\b", "a:b", "a.b", "é", &"x".repeat(65)] {
            let mut head = head();
            head.session = id.into();
            assert!(Store::create(&root, &head, b"").is_err(), "{id}");
            assert!(Store::open(&root, id).is_err(), "{id}");
            assert!(delete(&root, id).is_err(), "{id}");
            assert!(tell(&root, id, "moved").is_err(), "{id}");
        }
        assert!(!root.exists());
    }

    #[test]
    fn an_unreadable_session_is_left_as_it_is() {
        let (_tmp, root) = root();
        let log = root.join("host-abc-_123").join("log");
        let store = Store::create(&root, &head(), b"").unwrap();
        store.close().wait().unwrap();
        fs::write(&log, b"not a log").unwrap();
        let opened = Store::open(&root, "abc-_123");
        assert!(matches!(opened, Err(OpenError::Unreadable)));
        assert_eq!(fs::read(&log).unwrap(), b"not a log");
    }

    #[cfg(unix)]
    #[test]
    fn its_files_are_this_persons_only() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let (tmp, root) = root();
        let dir = root.join("host-abc-_123");
        let store = Store::create(&root, &head(), b"").unwrap();
        store.close().wait().unwrap();
        let check = || {
            assert_eq!((mode(&root), mode(&dir)), (0o700, 0o700));
            for name in ["log", "lock"] {
                assert_eq!(mode(&dir.join(name)), 0o600, "{name}");
            }
        };
        check();
        // Loosened, as by a restored backup, they're put right.
        for (path, to) in [("", 0o755), ("log", 0o644), ("lock", 0o644)] {
            fs::set_permissions(dir.join(path), fs::Permissions::from_mode(to)).unwrap();
        }
        let (store, _) = Store::open(&root, "abc-_123").unwrap();
        check();
        store.close().wait().unwrap();
        // A link in place of the log, or of the folder, isn't followed.
        let elsewhere = tmp.path().join("elsewhere");
        fs::rename(dir.join("log"), &elsewhere).unwrap();
        symlink(&elsewhere, dir.join("log")).unwrap();
        assert!(Store::open(&root, "abc-_123").is_err());
        fs::remove_dir_all(&dir).unwrap();
        symlink(tmp.path(), &dir).unwrap();
        assert!(Store::create(&root, &head(), b"").is_err());
        assert!(Store::open(&root, "abc-_123").is_err());
    }

    // ── What the log says ──

    #[test]
    fn everything_is_saved_only_when_its_changes_are() {
        let mut ops = ops(2, "x").into_iter().map(Record::Op);
        let (one, two) = (ops.next().unwrap(), ops.next().unwrap());
        let all = |r: &[&Record]| contents(r.iter().copied().cloned().collect()).outline();
        let (begin, end) = (save(1, "a", "s0"), saved(1, "a"));
        assert!(all(&[]).all_saved(Some("s0")));
        assert!(!all(&[&one]).all_saved(Some("s0")));
        assert!(!all(&[&one, &begin]).all_saved(Some("s0")));
        assert!(all(&[&one, &begin, &end]).all_saved(Some("a")));
        assert!(!all(&[&one, &begin, &two, &end]).all_saved(Some("a")));
        // One without its own save says nothing about the file, whatever is in it.
        let is = |p: &str| p == HERE;
        for unbegun in [
            all(&[&one, &end]),
            all(&[&one, &save(1, "b", "s0"), &end]),
            all(&[&one, &save(0, "a", "s0"), &end]),
        ] {
            assert!(!unbegun.all_saved(Some("a")));
            assert_ne!(unbegun.on_disk(is, Some("a")), OnDisk::Holds(1));
        }
        let mut c = all(&[&one, &begin, &end]);
        // Changed, put back to an older one, or deleted since.
        for now in [Some("other"), Some("s0"), None] {
            assert!(!c.all_saved(now), "{now:?}");
        }
        // Something was cut off.
        c.cut = 1;
        assert!(!c.all_saved(Some("a")));
        // It never had a file.
        let mut c = all(&[]);
        c.head.sha = None;
        assert!(!c.all_saved(None));
        // A save that worked before it could be noted.
        assert!(all(&[&one, &begin]).all_saved(Some("a")));
    }

    /// A document shared with unsaved edits is unsaved until a save, though its file is as it was.
    #[test]
    fn what_was_not_saved_when_sharing_began_counts_as_unsaved() {
        let at = |records: Vec<Record>, now| {
            let mut contents = contents(records);
            contents.head.unsaved = true;
            let outline = contents.outline();
            let saved = outline.all_saved(Some(now));
            (outline.on_disk(|p| p == HERE, Some(now)), saved)
        };
        assert_eq!(at(vec![], "s0"), (OnDisk::Before, false));
        assert_eq!(at(vec![], "theirs"), (OnDisk::Changed, false));
        let begun = save(0, "new", "s0");
        assert_eq!(at(vec![begun.clone()], "s0"), (OnDisk::Before, false));
        let both = vec![begun, saved(0, "new")];
        assert_eq!(at(both, "new"), (OnDisk::Holds(0), true));
        // Another name isn't a save, also when Writan stopped before it was noted.
        let moved = vec![save(0, "s0", "s0")];
        assert!(!at(moved, "s0").1);
        assert!(!at(vec![save(0, "s0", "s0"), saved(0, "s0")], "s0").1);
    }

    /// Wherever Writan stopped during a save, over the same file or to another, what's on disk then
    /// is known for what it is.
    #[test]
    fn a_crash_at_any_point_of_a_save_is_told_from_a_change() {
        let there = "/home/sam/Final.docx";
        let ops: Vec<_> = ops(2, "x").into_iter().map(Record::Op).collect();
        for path in [HERE, there] {
            let named = |r: Record| if path == HERE { r } else { to(path, r) };
            let begin = named(save(2, "new", "s0"));
            let end = named(saved(2, "new"));
            let Record::Note(note) = end.clone() else {
                unreachable!()
            };
            let mut records = ops.clone();
            let on_disk = |records: &[Record], path: &str, now| {
                let outline = contents(records.to_vec()).outline();
                outline.on_disk(|p| p == path, now)
            };
            // Before the save was noted, and once it was but the file wasn't replaced.
            assert_eq!(on_disk(&records, HERE, Some("s0")), OnDisk::Holds(0));
            records.push(begin);
            assert_eq!(on_disk(&records, HERE, Some("s0")), OnDisk::Holds(0));
            // The file was replaced, and that wasn't noted.
            let unnoted = OnDisk::Unnoted(2, note);
            assert_eq!(on_disk(&records, path, Some("new")), unnoted);
            assert!(contents(records.clone()).outline().is_at(|p| p == path));
            // It was. From here on a Save As leaves the old file alone.
            records.push(end);
            assert_eq!(on_disk(&records, path, Some("new")), OnDisk::Holds(2));
            let outline = contents(records.clone()).outline();
            assert_eq!(outline.path().as_deref(), Some(path));
            assert!(outline.all_saved(Some("new")));
            assert_eq!(Some(outline.name().as_str()), path.rsplit('/').next());
            // At each of them, a file someone else changed is just that.
            for n in 2..=records.len() {
                for now in [Some("theirs"), None] {
                    assert_eq!(on_disk(&records[..n], path, now), OnDisk::Changed);
                }
            }
            if path == there {
                assert_eq!(on_disk(&records, HERE, Some("s0")), OnDisk::Changed);
                assert!(!outline.is_at(|p| p == HERE));
            }
        }
    }

    #[test]
    fn sessions_go_when_their_time_is_up() {
        let used = SystemTime::UNIX_EPOCH + DAY * 1000;
        for saved in [true, false] {
            assert_eq!(fate(saved, used, used + DAY * 13), Fate::Keep);
            // A clock set back.
            assert_eq!(fate(saved, used, used - DAY), Fate::Keep);
        }
        assert_eq!(fate(true, used, used + DAY * 14), Fate::Delete);
        // Never without asking.
        assert_eq!(fate(false, used, used + DAY * 1000), Fate::Ask);
    }
}
