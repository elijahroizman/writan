//! The file a shared document's session is kept in, so that sharing can go on after Writan quits,
//! crashes or loses power.
//!
//! **Nothing reads it yet.** Hosts write it while they share, and hold each change back from
//! everyone until it's on disk (`keep.rs`). Later hosts will resume from it, and guests will keep
//! the document they follow and what they haven't sent. Until then, what an earlier launch left is
//! deleted at the next ([`clear_left`]). The design is in
//! `docs/internals/collaboration-todo.md` ("Sharing that survives sleep, restarts and offline
//! edits").
//!
//! ```text
//! <app data>/collab/lock                held while a session's folder is made, taken, moved or removed
//! <app data>/collab/host-<session>/     a document shared from here (guest-<session>: from elsewhere)
//!   log                                 the session: how it opened, then what happened, in order
//!   lock                                held while a Writan has the session open
//!   pending.json                        a guest's changes the host hasn't sent back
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
//! system may count the data as written and let the next succeed without it. To go on, close this
//! [`Store`], wait for that, [`Store::open`] it again, and append what's missing after
//! [`Contents::last_seq`].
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

use super::relay::{decode_binary_envelope, encode_binary_envelope, MAX_FRAME};

/// The format, in the head. A log from a later one is left alone. It has to go up when sessions
/// can be resumed, so that this Writan, opened again after a later one, doesn't take its sessions
/// for left behind ([`clear_left`]).
pub const VERSION: u32 = 1;

/// A record is at most the biggest frame the relay takes, and what the log adds to it.
const MAX_RECORD: usize = MAX_FRAME + (64 << 10);
/// Changes and comments are kept until the log is this big.
const MAX_LOG: u64 = 200 << 20;
/// The other records are small, and still go in a log that's full: that it was saved, or ended.
const RESERVE: u64 = 1 << 20;
/// What may wait to be written. More means the disk can't keep up, which counts as a failure.
const MAX_QUEUED: usize = 2 * MAX_RECORD;
/// A guest's unsent changes, together, are at most this big.
const MAX_PENDING: usize = MAX_FRAME;
/// The length and checksum before each payload.
const PREFIX: usize = 8;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a session its host doesn't resume is kept, and one that can't be read, before it goes
/// or the person is asked.
const KEEP_HOST: Duration = Duration::from_secs(14 * DAY.as_secs());
/// The same for a guest's copy when its host doesn't come back.
const KEEP_GUEST: Duration = Duration::from_secs(30 * DAY.as_secs());

// ── What's in the log ──

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Host,
    Guest,
}

/// How the session opened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Head {
    pub v: u32,
    pub role: Role,
    pub session: String,
    /// New whenever the session starts again from other bytes: 16 hex digits.
    pub epoch: String,
    /// The last change already in the opening bytes; the log's first is the next.
    pub seq: u64,
    /// The engine every copy has, and the version of the Writan that wrote this (`p2p::Build`).
    pub engine: String,
    pub version: String,
    pub kind: String,
    pub name: String,
    pub token: String,
    pub client: String,
    pub client_key: String,
    /// The host's: the document's file, what it held when sharing started, and the relay's host key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// `None` when the opening had anything that file didn't, as when agents joined a document
    /// with unsaved edits, or when there was no file. The document then counts as unsaved until
    /// it's saved, and [`Contents::on_disk`] says `Changed` for any file: whoever resumes the
    /// session has to tell "never had a saved version" from "changed" by this being `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,
    /// A guest's: how it reaches the host again (`writan-p2p://…`), and as whom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
}

/// A change, as the relay ordered it. Only [`Op::after`] and the reader make one, so it can always
/// be written and read back.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    seq: u64,
    h: String,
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
    /// The change after the one `before` names (the head's epoch, for the first). `None` when
    /// `entry` isn't a relay's log entry.
    pub fn after(before: &str, entry: &str) -> Option<Op> {
        let seq = serde_json::from_str::<Entry>(entry).ok()?.seq;
        // Taken apart again by its first characters.
        entry.starts_with("{\"").then(|| Op {
            seq,
            h: chain(before, entry),
            entry: entry.to_owned(),
        })
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Names the session's changes up to this one, so that two histories with the same number
    /// can be told apart: see [`chain`].
    pub fn h(&self) -> &str {
        &self.h
    }

    /// The relay's log entry, `{"seq":…,"client":…,"id":…,"base":…,"steps":…}`, as it was sent.
    pub fn entry(&self) -> &str {
        &self.entry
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

/// The names of the changes in a log ([`chain`]), to tell what goes on from them and what builds
/// on them. That's 8 bytes a change, which the log's own limit keeps to a few MB.
#[derive(Debug, Clone)]
pub(super) struct History {
    epoch: String,
    /// The change the opening has, whose name is the epoch, and the names of those after it.
    first: u64,
    names: Vec<u64>,
}

impl History {
    pub fn new(epoch: &str, first: u64) -> History {
        History {
            epoch: epoch.to_owned(),
            first,
            names: Vec::new(),
        }
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    pub fn last(&self) -> u64 {
        self.first + self.names.len() as u64
    }

    /// The name of change `seq`, if it's in the log or the last in the opening.
    pub fn name(&self, seq: u64) -> Option<String> {
        match usize::try_from(seq.checked_sub(self.first)?).ok()? {
            0 => Some(self.epoch.clone()),
            n => self.names.get(n - 1).map(|name| format!("{name:016x}")),
        }
    }

    /// Change `seq` of these, which the relay has as `entry`.
    pub fn op(&self, seq: u64, entry: &str) -> Option<Op> {
        Some(Op {
            seq,
            h: self.name(seq)?,
            entry: entry.to_owned(),
        })
    }

    /// Names the relay's next change and adds it. `None` when `entry` isn't that.
    pub fn next(&mut self, entry: &str) -> Option<Op> {
        let op = Op::after(&self.name(self.last())?, entry)?;
        let name = u64::from_str_radix(&op.h, 16).ok()?;
        (self.last().checked_add(1) == Some(op.seq)).then(|| {
            self.names.push(name);
            op
        })
    }

    /// Adds a change, unless it doesn't go on from the last.
    fn add(&mut self, op: &Op) -> bool {
        let last = self.last();
        let goes_on = last.checked_add(1) == Some(op.seq)
            && self
                .name(last)
                .is_some_and(|h| chain(&h, &op.entry) == op.h);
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
    },
    /// Who a client id in the changes belongs to.
    Claim {
        client: String,
        key: String,
        #[serde(default)]
        seat: String,
    },
    /// The code people join with; on the internet, with what renews it.
    Code {
        code: String,
        secret: Option<String>,
        url: Option<String>,
    },
    /// The document's file is about to be replaced: `sha` with the changes up to `seq`, for `old`.
    Save {
        seq: u64,
        sha: String,
        old: Option<String>,
    },
    /// It was.
    Saved { seq: u64, sha: String },
    /// What the host's page keeps that isn't a change: comments. The last one counts.
    Local { data: serde_json::Value },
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
        !matches!(self, Record::Op(_) | Record::Note(Note::Local { .. }))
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

/// How the document's file is, next to the log.
#[derive(Debug, Clone, PartialEq)]
pub enum OnDisk {
    /// It holds the changes up to this one.
    Holds(u64),
    /// The same, but Writan stopped before it noted the save: append this.
    Unnoted(u64, Note),
    /// Something else changed, moved or deleted it.
    Changed,
}

impl Contents {
    fn ops(&self) -> impl DoubleEndedIterator<Item = &Op> {
        self.records.iter().filter_map(|r| match r {
            Record::Op(op) => Some(op),
            Record::Note(_) => None,
        })
    }

    /// The number of the last change.
    pub fn last_seq(&self) -> u64 {
        self.ops().next_back().map_or(self.head.seq, |op| op.seq)
    }

    /// The name of the history so far ([`chain`]), for the next change to go on from.
    pub fn last_h(&self) -> &str {
        self.ops()
            .next_back()
            .map_or(&self.head.epoch, |op| op.h.as_str())
    }

    pub fn ended(&self) -> bool {
        self.records.contains(&Record::Note(Note::End))
    }

    /// Whether the document's file, whose SHA-256 is `now` (`None`: there's none), has everything
    /// that was in the log. Not when some of the log was cut off, since that could have been
    /// anything.
    pub fn all_saved(&self, now: Option<&str>) -> bool {
        let comments = |r: &&Record| matches!(r, Record::Note(Note::Local { .. }));
        let kept = self.records.iter().filter(comments).count();
        // A document that never had a file is as it was when it opened, but nowhere else.
        now.is_some()
            && self.cut == 0
            && self
                .save_of(now)
                .is_some_and(|(save, _)| save.seq >= self.last_seq() && save.comments == kept)
    }

    /// Compares the document's file, whose SHA-256 is `now` (`None`: there's none), with the saves
    /// in the log.
    pub fn on_disk(&self, now: Option<&str>) -> OnDisk {
        match self.save_of(now) {
            Some((save, true)) => OnDisk::Holds(save.seq),
            Some((Save { seq, sha, .. }, false)) => {
                let sha = sha.unwrap_or_default().to_owned();
                OnDisk::Unnoted(seq, Note::Saved { seq, sha })
            }
            None => OnDisk::Changed,
        }
    }

    /// The save that left the document's file as `now`, and whether it was noted. The opening
    /// counts as one.
    fn save_of(&self, now: Option<&str>) -> Option<(Save<'_>, bool)> {
        let mut comments = 0;
        let mut last = Save {
            seq: self.head.seq,
            sha: self.head.sha.as_deref(),
            comments,
        };
        // Those begun since the last that was noted. Each may have happened or not. Of several
        // alike it's the first that counts, which can only have had less in it.
        let mut begun: Vec<Save> = Vec::new();
        for r in &self.records {
            match r {
                Record::Note(Note::Local { .. }) => comments += 1,
                Record::Note(Note::Save { seq, sha, .. }) => begun.push(Save {
                    seq: *seq,
                    sha: Some(sha),
                    comments,
                }),
                Record::Note(Note::Saved { seq, sha }) => {
                    // One that was never begun says nothing about the file.
                    let own = |b: &&Save| (b.seq, b.sha) == (*seq, Some(sha));
                    if let Some(own) = begun.iter().find(own) {
                        last = *own;
                        begun.clear();
                    }
                }
                _ => {}
            }
        }
        let unnoted = begun.into_iter().find(|b| b.sha == now);
        let unnoted = unnoted.map(|save| (save, false));
        unnoted.or((last.sha == now).then_some((last, true)))
    }
}

/// A save of the document's file.
#[derive(Clone, Copy)]
struct Save<'a> {
    seq: u64,
    sha: Option<&'a str>,
    /// How often comments had been kept by then.
    comments: usize,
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
    /// Its head can't be read. [`set_aside`] keeps it out of the way.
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
    let head = serde_json::from_str(json).map_err(|_| OpenError::Unreadable)?;
    Ok((head, opening.to_vec()))
}

/// Reads a log of `size` bytes, up to where it stops making sense.
fn read_log(from: &mut impl Read, size: u64) -> Result<(Contents, History), OpenError> {
    // Nothing writes more than this.
    let end = size.min(MAX_LOG + RESERVE);
    let first = read_record(from, end)?.ok_or(OpenError::Unreadable)?;
    let mut at = (PREFIX + first.len()) as u64;
    let (head, opening) = read_head(&first)?;
    drop(first);
    let mut history = History::new(&head.epoch, head.seq);
    let mut records = Vec::new();
    while let Some(payload) = read_record(from, end - at)? {
        let Some(record) = Record::decode(&payload) else {
            break;
        };
        if let Record::Op(op) = &record {
            if !history.add(op) {
                break;
            }
        }
        at += (PREFIX + payload.len()) as u64;
        records.push(record);
    }
    let contents = Contents {
        head,
        opening,
        records,
        cut: size - at,
    };
    Ok((contents, history))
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
    /// The change doesn't go on from the last one appended, or the unsent ones build on one that
    /// isn't in the log.
    OutOfOrder,
    /// The store was closed first.
    Closed,
    /// The unsent changes may have been replaced or not, and a power cut could still undo it.
    Uncertain(String),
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
    /// Not a record but the unsent changes, for `pending.json` in this folder.
    pending: Option<PathBuf>,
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
    /// Why the last unsent changes that were tried aren't known to be on disk, and why the last
    /// that were given weren't even taken.
    unsaved: Option<StoreError>,
    refused: Option<StoreError>,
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
                unsaved: None,
                refused: None,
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
        if let Record::Op(op) = record {
            // The reader would cut the log off at one that doesn't, and lose what's after it.
            if !q.history.add(op) {
                return Err(StoreError::OutOfOrder);
            }
        }
        q.size = size;
        self.push(q, payload, None, done);
        Ok(())
    }

    /// Replaces the unsent changes in `dir` once every record before this is synced.
    fn put_pending(&self, dir: &Path, pending: &Pending, done: Done) -> Result<(), StoreError> {
        let payload = serde_json::to_vec(pending).expect("unsent changes always serialize");
        let mut q = self.shared.queue();
        // An older change than the last is fine, since what a guest saves may be a few behind.
        let known = pending.epoch == q.history.epoch
            && q.history.name(pending.seq).as_ref() == Some(&pending.h);
        let refused = if let Some(e) = &q.failed {
            Some(e.clone())
        } else if pending.v != VERSION {
            Some(StoreError::from(&invalid("another version's changes")))
        } else if !known {
            Some(StoreError::OutOfOrder)
        } else if payload.len() > MAX_PENDING {
            Some(StoreError::TooBig)
        } else if q.bytes + payload.len() > MAX_QUEUED {
            Some(StoreError::Slow)
        } else {
            None
        };
        // Before the queue is let go of, so before `done` can run and give others.
        q.refused.clone_from(&refused);
        if let Some(e) = refused {
            return Err(e);
        }
        self.push(q, payload, Some(dir.to_owned()), Some(done));
        Ok(())
    }

    fn push(
        &self,
        mut q: MutexGuard<'_, Queue>,
        payload: Vec<u8>,
        pending: Option<PathBuf>,
        done: Option<Done>,
    ) {
        q.bytes += payload.len();
        q.waiting.push_back(Waiting {
            payload,
            pending,
            done,
        });
        drop(q);
        self.shared.changed.notify_one();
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
            for w in batch.iter().filter(|w| w.pending.is_none()) {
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
            // Only now, so that what they build on is on disk before they are.
            let result = w.pending.map_or(Ok(()), |dir| {
                let replaced = replace_pending(&dir, &w.payload);
                shared.queue().unsaved = replaced.clone().err();
                replaced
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

/// A guest's changes that the host hasn't sent back, with where they go.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub v: u32,
    pub epoch: String,
    pub seq: u64,
    pub h: String,
    /// The number in the last id this copy gave a change.
    pub count: u64,
    /// The change that was sent: `{ id, base, steps }`.
    pub out: Option<Box<RawValue>>,
    /// The `steps` of those waiting, each on top of the one before.
    pub wait: Vec<Box<RawValue>>,
}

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

/// A session's folder. A guest's session id comes from someone else's computer, so it's only
/// used when it's a plain name. The role in front keeps the two apart, and clear of the names
/// Windows reserves.
fn folder(root: &Path, role: Role, session: &str) -> io::Result<PathBuf> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if session.is_empty() || session.len() > 64 || !session.bytes().all(plain) {
        return Err(invalid("not a session id"));
    }
    let role = match role {
        Role::Host => "host",
        Role::Guest => "guest",
    };
    Ok(root.join(format!("{role}-{session}")))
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
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Opens a folder or file of Writan's own at `path`: not a link to somewhere else, and nothing
/// that would keep this waiting, like a pipe. Checks what was opened, so that nothing can take its
/// place in between. Makes it private again if it isn't, as after a restored backup.
fn open_private(path: &Path, is_dir: bool) -> io::Result<File> {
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
fn create_root(root: &Path) -> io::Result<()> {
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
fn publish(from: &Path, to: &Path) -> io::Result<()> {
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

/// Only on the writer's thread, so there's never more than one `pending.new`.
fn replace_pending(dir: &Path, json: &[u8]) -> Result<(), StoreError> {
    let new = dir.join("pending.new");
    // One left by a crash.
    let _ = fs::remove_file(&new);
    let write = || {
        // Closed before it's renamed.
        let mut file = create_private(&new)?;
        file.write_all(json)?;
        file.sync_all()
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&new);
        return Err(StoreError::from(&e));
    }
    publish(&new, &dir.join("pending.json")).map_err(|e| StoreError::Uncertain(e.to_string()))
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
        let dir = folder(root, head.role, &head.session)?;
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
            Self::writing(&dir, lock, file, size, History::new(&head.epoch, head.seq))
        })();
        if made.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        made
    }

    /// Opens a session to go on with it, and reads what it holds. Whatever can't be read at the
    /// end is cut off ([`Contents::cut`]).
    pub fn open(root: &Path, role: Role, session: &str) -> Result<(Store, Contents), OpenError> {
        let dir = folder(root, role, session)?;
        let none = |e: io::Error| match e.kind() {
            ErrorKind::NotFound => OpenError::None,
            _ => OpenError::Io(e),
        };
        let root_lock = lock_root(root).map_err(none)?;
        open_private(&dir, true).map_err(none)?;
        let lock = lock(&dir)?;
        drop(root_lock);
        let mut file = match open_private(&dir.join("log"), false) {
            // It never started, unless there are unsent changes, which may be nowhere else.
            Err(e) if e.kind() == ErrorKind::NotFound && dir.join("pending.json").exists() => {
                return Err(OpenError::Unreadable);
            }
            opened => opened.map_err(none)?,
        };
        let size = file.metadata()?.len();
        let (contents, history) =
            read_log(&mut BufReader::with_capacity(64 << 10, &mut file), size)?;
        // It could be the folder of another session, copied.
        if contents.head.role != role || contents.head.session != session {
            return Err(OpenError::Unreadable);
        }
        let good = size - contents.cut;
        if contents.cut > 0 {
            file.set_len(good)?;
        }
        // What was read may only be in memory yet, if Writan stopped before it was synced. So may
        // the names that lead to it.
        file.sync_all()?;
        sync_dir(&dir)?;
        sync_dir(root)?;
        root.parent().map_or(Ok(()), sync_dir)?;
        let store = Self::writing(&dir, lock, file, good, history)?;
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
    /// or when the store closes. For what's kept elsewhere too, such as the changes a guest hears.
    /// If it can't be written, the next call says so.
    pub fn write(&self, record: &Record) -> Result<(), StoreError> {
        self.writer.put(record, None)
    }

    /// Replaces a guest's unsent changes, once every record appended or written before this is on
    /// disk. The change they build on (`epoch`, `seq` and `h`) has to be one of those, or the
    /// opening.
    ///
    /// Like [`Store::append`], this doesn't wait, and `done` runs only if this is `Ok`. With `Ok`
    /// they're on disk, and may be sent. With [`StoreError::Uncertain`] it's not known whether
    /// these or the ones from before are there. With any other error it's still the ones from
    /// before.
    pub fn set_pending(
        &self,
        pending: &Pending,
        done: impl FnOnce(Result<(), StoreError>) + Send + 'static,
    ) -> Result<(), StoreError> {
        self.writer.put_pending(&self.dir, pending, Box::new(done))
    }

    /// A guest's unsent changes, if there are any. `Err` when they're there and can't be read.
    pub fn pending(&self) -> io::Result<Option<Pending>> {
        let file = match open_private(&self.dir.join("pending.json"), false) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            opened => opened?,
        };
        let mut json = Vec::new();
        file.take(MAX_PENDING as u64 + 1).read_to_end(&mut json)?;
        if json.len() > MAX_PENDING {
            return Err(io::Error::from(ErrorKind::FileTooLarge));
        }
        let pending: Pending = serde_json::from_slice(&json)?;
        if pending.v > VERSION {
            return Err(io::Error::from(ErrorKind::Unsupported));
        }
        Ok(Some(pending))
    }

    /// Has what's waiting written and synced, and then lets go of the session. Doesn't wait for
    /// that: [`Closing::wait`] does.
    pub fn close(self) -> Closing {
        self.writer.stop();
        Closing(self)
    }

    /// Notes that sharing ended, and closes. For [`Closing::delete`]: if that's cut short, the
    /// next launch takes away the rest ([`fate`]).
    pub fn end(self) -> Closing {
        // The folder goes either way, so it doesn't matter if this can't be written.
        let _ = self.write(&Record::Note(Note::End));
        self.close()
    }
}

impl Closing {
    /// Waits until everything is written and the session can be opened again. `Err` when any of it
    /// isn't known to be on disk: first why the log failed, or else why the last
    /// [`Store::set_pending`] did. Inside a `done` it can't wait, and fails.
    pub fn wait(mut self) -> Result<(), StoreError> {
        match self.0.writer.close() {
            Err(StoreError::Closed) => {
                let mut q = self.0.writer.shared.queue();
                q.refused.take().or(q.unsaved.take()).map_or(Ok(()), Err)
            }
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

/// Removes a session's folder. The unsent changes go first, since without a log they'd look like
/// all that's left of a damaged session, and then the log and its secrets.
fn remove(dir: &Path) -> io::Result<()> {
    for name in ["pending.json", "log"] {
        match fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    fs::remove_dir_all(dir)
}

/// Puts a session that can't be read out of the way, and says where: `<folder>.<number>.bad`. Not
/// while a Writan has it open.
pub fn set_aside(root: &Path, role: Role, session: &str) -> Result<PathBuf, OpenError> {
    let dir = folder(root, role, session)?;
    let _root = lock_root(root)?;
    // Let go of again at once: Windows doesn't move a folder with an open file in it.
    drop(lock(&dir)?);
    // One put there before stays: it may hold the only copy of someone's changes.
    let mut bad = (1..).map(|n| dir.with_extension(format!("{n}.bad")));
    let bad = bad
        .find(|bad| fs::symlink_metadata(bad).is_err())
        .expect("numbers don't run out");
    fs::rename(dir, &bad)?;
    Ok(bad)
}

/// Takes away the documents shared from here that an earlier launch left, as after a crash. Until
/// sessions can be resumed nothing can use them, and they hold the document and its secrets.
/// What wasn't saved is in crash recovery (`src/lib/recovery.ts`), as for any document.
///
/// Leaves those another Writan has open or a later one wrote, and those it can't read.
pub fn clear_left(root: &Path) -> io::Result<()> {
    let left = match fs::read_dir(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        left => left?,
    };
    for entry in left {
        let name = entry?.file_name();
        let session = name.to_str().and_then(|n| n.strip_prefix("host-"));
        let Some(dir) = session.and_then(|s| folder(root, Role::Host, s).ok()) else {
            continue;
        };
        // One that can't be cleared doesn't keep the others.
        let _ = clear_one(root, &dir);
    }
    Ok(())
}

fn clear_one(root: &Path, dir: &Path) -> Result<(), OpenError> {
    let _root = lock_root(root)?;
    let lock = lock(dir)?;
    match open_private(&dir.join("log"), false) {
        Ok(mut log) => {
            let size = log.metadata()?.len();
            let first = read_record(&mut log, size)?.ok_or(OpenError::Unreadable)?;
            read_head(&first)?;
        }
        // It stopped before it had one.
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    drop(lock);
    Ok(remove(dir)?)
}

// ── How long it's kept ──

/// What decides whether a session is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Sharing ended, for a guest with nothing left unsent, or it never started
    /// ([`OpenError::None`]).
    Over,
    /// It can't be read, so it may hold anything.
    Bad,
    Host {
        /// The document's file, as it is now, has everything that's in the session
        /// ([`Contents::all_saved`]). Not when it was changed, moved or deleted since.
        saved: bool,
    },
    /// It goes on, or it's over with changes that never reached the host.
    Guest {
        /// Every change reached the host: [`Store::pending`] is `Ok`, with nothing in `out` or
        /// `wait`. Not when it's `Err`.
        sent: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Keep,
    Delete,
    /// It's old enough to go, but holds or may hold changes that are nowhere else: ask first.
    Ask,
}

/// What to do at launch with a session last written at `used`, now that it's `now`.
pub fn fate(state: State, used: SystemTime, now: SystemTime) -> Fate {
    // A clock set back makes it look newer, which only keeps it longer.
    let age = now.duration_since(used).unwrap_or_default();
    let after = |limit, then| if age < limit { Fate::Keep } else { then };
    match state {
        State::Over => Fate::Delete,
        State::Host { saved: true } => after(KEEP_HOST, Fate::Delete),
        State::Bad | State::Host { saved: false } => after(KEEP_HOST, Fate::Ask),
        // Someone else's document: with nothing unsent there's nothing to lose.
        State::Guest { sent: true } => after(KEEP_GUEST, Fate::Delete),
        State::Guest { sent: false } => after(KEEP_GUEST, Fate::Ask),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::sync::mpsc::channel;
    use std::time::Instant;

    thread_local! {
        /// The folders this thread synced.
        pub(super) static SYNCED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn head(role: Role) -> Head {
        Head {
            v: VERSION,
            role,
            session: "abc-_123".into(),
            epoch: "00112233aabbccdd".into(),
            seq: 0,
            engine: "e".into(),
            version: "1.2.0".into(),
            kind: "docx".into(),
            name: "Budget.docx".into(),
            token: "secret-token".into(),
            client: "c".into(),
            client_key: "ck".into(),
            path: Some("/home/sam/Budget.docx".into()),
            sha: Some("s0".into()),
            host_key: Some("hk".into()),
            invite: None,
            seat: None,
        }
    }

    fn entry(seq: u64, text: &str) -> String {
        let text = serde_json::to_string(text).unwrap();
        format!(r#"{{"seq":{seq},"client":"c","id":"c:{seq}","base":0,"steps":{{"t":{text}}}}}"#)
    }

    fn op(before: &str, seq: u64, text: &str) -> Op {
        Op::after(before, &entry(seq, text)).unwrap()
    }

    /// `n` changes, one after another.
    fn ops(n: u64, text: &str) -> Vec<Op> {
        let mut h = head(Role::Host).epoch;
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
        Record::Note(Note::Save { seq, sha, old })
    }

    fn saved(seq: u64, sha: &str) -> Record {
        let sha = sha.into();
        Record::Note(Note::Saved { seq, sha })
    }

    fn local() -> Record {
        let data = serde_json::json!({ "comments": ["é"] });
        Record::Note(Note::Local { data })
    }

    /// One of each kind of record, with changes between them.
    fn some_records() -> Vec<Record> {
        let mut ops = ops(3, "héllo \u{1F600}").into_iter().map(Record::Op);
        vec![
            Record::Note(Note::Guest {
                seat: "s".into(),
                name: "Lee".into(),
                removed: false,
            }),
            Record::Note(Note::Claim {
                client: "c".into(),
                key: "k".into(),
                seat: "s".into(),
            }),
            ops.next().unwrap(),
            Record::Note(Note::Code {
                code: "012345".into(),
                secret: None,
                url: None,
            }),
            ops.next().unwrap(),
            save(2, "s1", "s0"),
            saved(2, "s1"),
            local(),
            ops.next().unwrap(),
            Record::Note(Note::End),
        ]
    }

    fn contents(records: Vec<Record>) -> Contents {
        Contents {
            head: head(Role::Host),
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
        read_log(&mut &log[..], log.len() as u64).map(|(contents, _)| contents)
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
    fn a_log_with_any_bit_flipped_is_what_came_before() {
        let c = contents(some_records());
        let (log, ends) = log_of(&c);
        for at in 0..log.len() {
            for bit in 0..8 {
                let mut bad = log.clone();
                bad[at] ^= 1 << bit;
                check_prefix(&c, &ends, &bad, at);
            }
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
            assert_eq!(got.last_seq(), good);
            assert!(got.cut > 0);
        }
    }

    #[test]
    fn a_later_writans_log_is_left_alone() {
        let mut c = contents(some_records());
        c.head.v = VERSION + 1;
        assert!(matches!(read(&log_of(&c).0), Err(OpenError::Newer)));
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
                c.records.push(Record::Note(Note::Local { data: serde_json::json!(text) }));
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
        store.writer = Writer::start(disk.clone(), None, 0, History::new(&head.epoch, head.seq))?;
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
        Writer::start(
            disk.clone(),
            None,
            0,
            History::new(&head(Role::Host).epoch, 0),
        )
        .unwrap()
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
    fn a_panic_in_the_writer_isnt_silence() {
        let disk = Fake::default();
        let w = writer(&disk);
        let all = ops(3, "x");
        let put = |op: &Op, done: Done| w.put(&Record::Op(op.clone()), Some(done));
        put(&all[0], Box::new(|_| panic!("on purpose"))).unwrap();
        let (tx, rx) = channel();
        // Taken before the thread stopped, it's told; after, it's refused.
        match put(&all[1], Box::new(move |r| tx.send(r).unwrap())) {
            Ok(()) => assert!(rx
                .recv()
                .map_or(true, |r| r.is_ok() || r == Err(StoreError::Closed))),
            Err(e) => assert_eq!(e, StoreError::Closed),
        }
        while w.put(&Record::Note(Note::End), None).is_ok() {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_slow_disk_syncs_many_records_at_once() {
        let disk = Fake::default();
        disk.0.lock().unwrap().slow = Duration::from_millis(100);
        let all = ops(500, "x");
        let w = writer(&disk);
        let began = Instant::now();
        let told = append_all(&w, &disk, &all);
        assert_eq!(check_kept(&disk, &all, &told), 500);
        assert!(disk.0.lock().unwrap().syncs <= 3);
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn what_waits_for_a_stuck_disk_has_a_limit() {
        let disk = Fake::default();
        disk.0.lock().unwrap().stuck = true;
        let w = writer(&disk);
        let big = "x".repeat(MAX_RECORD / 2);
        let mut h = head(Role::Host).epoch;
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
            assert_eq!(Op::after("h", bad), None, "{bad}");
        }
        // As deep as serde_json reads, which is too deep once it's inside a record.
        let deep = format!("{}{}", "[".repeat(127), "]".repeat(127));
        let data = serde_json::from_str(&deep).unwrap();
        let w = writer(&Fake::default());
        let told = w.put(&Record::Note(Note::Local { data }), None);
        assert!(matches!(told, Err(StoreError::Io(..))), "{told:?}");
        w.put(&local(), None).unwrap();
    }

    #[test]
    fn a_full_log_still_takes_that_it_ended() {
        let disk = Fake::default();
        let history = History::new(&head(Role::Host).epoch, 0);
        let w = Writer::start(disk, None, MAX_LOG - 10, history).unwrap();
        let change = Record::Op(ops(1, "x").remove(0));
        assert_eq!(w.put(&change, None), Err(StoreError::TooBig));
        assert_eq!(w.put(&local(), None), Err(StoreError::TooBig));
        w.put(&saved(1, "s"), None).unwrap();
        w.put(&Record::Note(Note::End), None).unwrap();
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

    fn set_pending_wait(store: &Store, pending: &Pending) -> Result<(), StoreError> {
        let (tx, rx) = channel();
        store.set_pending(pending, move |r| tx.send(r).unwrap())?;
        rx.recv().unwrap()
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
                let made = Store::create(&above.join(path), &head(Role::Host), b"");
                assert!(matches!(made, Err(OpenError::Io(_))), "{path}");
            });
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_above_may_not_have_been_synced_either() {
        // As a first run leaves it that was stopped right after making the app data folder.
        let tmp = tempfile::tempdir().unwrap();
        let above = tmp.path().join("above");
        fs::create_dir(&above).unwrap();
        let make = |session: &str| {
            let mut head = head(Role::Host);
            head.session = session.into();
            Store::create(&above.join("collab"), &head, b"").unwrap();
        };
        SYNCED.take();
        make("one");
        assert!(SYNCED.take().contains(&tmp.path().to_owned()));
        // Where it is may be closed to this person, which doesn't stop anything.
        while_unsyncable(tmp.path(), || make("two"));
    }

    #[test]
    fn closing_doesnt_wait_for_what_waits_for_the_one_who_closes() {
        let (_tmp, root) = root();
        let relay = Arc::new(Mutex::new(()));
        let mut store = Store::create(&root, &head(Role::Host), b"").unwrap();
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
                match Store::open(&root, Role::Host, "abc-_123") {
                    // Nobody waited for the thread to let go of it.
                    Err(OpenError::Busy) if !wait => std::thread::yield_now(),
                    opened => break opened.unwrap().0,
                }
            };
        }
        assert_eq!(store.writer.shared.queue().history.last(), 2);
    }

    #[test]
    fn waiting_on_the_writers_thread_says_it_cant() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(Role::Host), b"").unwrap();
        let slot = Arc::new(Mutex::new(None::<Closing>));
        let (tx, rx) = channel();
        let theirs = slot.clone();
        let mut held = slot.lock().unwrap();
        store
            .append(&Record::Op(ops(1, "x").remove(0)), move |_| {
                let closing = theirs.lock().unwrap().take().unwrap();
                tx.send(closing.wait()).unwrap();
            })
            .unwrap();
        *held = Some(store.close());
        drop(held);
        let told = rx.recv().unwrap();
        assert!(matches!(told, Err(StoreError::Io(ErrorKind::Deadlock, _))));
    }

    #[test]
    fn nobody_gets_a_session_that_is_being_deleted_or_moved() {
        let (_tmp, root) = root();
        for _ in 0..100 {
            let store = Store::create(&root, &head(Role::Host), b"").unwrap();
            let aside = set_aside(&root, Role::Host, "abc-_123");
            assert!(matches!(aside, Err(OpenError::Busy)));
            std::thread::scope(|s| {
                let deleted = s.spawn(|| store.end().delete());
                loop {
                    match Store::open(&root, Role::Host, "abc-_123") {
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
        let dir = root.join("guest-abc-_123");
        let store = Store::create(&root, &head(Role::Guest), b"").unwrap();
        set_pending_wait(&store, &pending()).unwrap();
        let name = dir.join("pending.json");
        fs::remove_file(&name).unwrap();
        pipe(&name);
        assert!(store.pending().is_err());
        store.close().wait().unwrap();
        let open = || Store::open(&root, Role::Guest, "abc-_123").map(|_| ());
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
        assert!(Store::create(&root, &head(Role::Host), b"").is_err());
        fs::remove_file(&root).unwrap();
        fs::rename(&kept, &root).unwrap();
        open().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_link_in_place_of_a_folder_isnt_followed() {
        let (tmp, root) = root();
        let store = Store::create(&root, &head(Role::Host), b"").unwrap();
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
            let opened = Store::open(&root, Role::Host, "abc-_123");
            assert!(matches!(opened, Err(OpenError::Io(_))), "{name:?}");
            fs::remove_dir(&name).unwrap();
            fs::rename(&kept, &name).unwrap();
        }
        Store::open(&root, Role::Host, "abc-_123").unwrap();
    }

    #[test]
    fn a_session_goes_on_where_it_was() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(Role::Host), b"opening bytes").unwrap();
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
        let (store, got) = Store::open(&root, Role::Host, "abc-_123").unwrap();
        assert_eq!((got.last_seq(), got.last_h()), (1, all[0].h.as_str()));
        assert!(got.cut > 0);
        append_wait(&store, &Record::Op(all[1].clone()));
        append_wait(&store, &Record::Op(all[2].clone()));
        store.close().wait().unwrap();

        let (_store, got) = Store::open(&root, Role::Host, "abc-_123").unwrap();
        let want = all[..3].iter().cloned().map(Record::Op).collect();
        assert_eq!(got, contents(want));
    }

    #[test]
    fn only_one_writan_has_a_session_open() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(Role::Host), b"").unwrap();
        let open = || Store::open(&root, Role::Host, "abc-_123").map(|_| ());
        assert!(matches!(open(), Err(OpenError::Busy)));
        assert!(Store::create(&root, &head(Role::Host), b"").is_err());
        store.close().wait().unwrap();
        open().unwrap();
        assert!(matches!(
            Store::open(&root, Role::Guest, "abc-_123"),
            Err(OpenError::None)
        ));
    }

    #[test]
    fn a_deleted_session_leaves_nothing() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(Role::Host), b"").unwrap();
        store.write(&Record::Op(ops(1, "x").remove(0))).unwrap();
        store.end().delete().unwrap();
        // But the lock all sessions share.
        let left = fs::read_dir(&root).unwrap();
        let left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["lock"]);
        let opened = Store::open(&root, Role::Host, "abc-_123");
        assert!(matches!(opened, Err(OpenError::None)));
    }

    #[test]
    fn what_an_earlier_launch_left_is_cleared() {
        let (_tmp, root) = root();
        clear_left(&root).unwrap();
        let create = |role, session: &str| {
            let mut head = head(role);
            head.session = session.into();
            Store::create(&root, &head, b"opening").unwrap()
        };
        let log = |name: &str| root.join(name).join("log");
        // Stopped while its log was cut short, before it had one, and while it was being deleted.
        create(Role::Host, "cut").close().wait().unwrap();
        let long = OpenOptions::new().append(true).open(log("host-cut"));
        long.unwrap().write_all(b"half a rec").unwrap();
        create(Role::Host, "early").close().wait().unwrap();
        fs::rename(log("host-early"), root.join("host-early").join("log.new")).unwrap();
        create(Role::Host, "ended").end().wait().unwrap();
        // Another Writan's, a guest's, a later Writan's, and one that can't be read.
        let open = create(Role::Host, "open");
        create(Role::Guest, "theirs").close().wait().unwrap();
        for (session, v) in [("newer", VERSION + 1), ("bad", 0)] {
            create(Role::Host, session).close().wait().unwrap();
            let mut c = contents(Vec::new());
            c.head.v = v;
            let mut bytes = log_of(&c).0;
            if v == 0 {
                bytes[20] ^= 1;
            }
            fs::write(log(&format!("host-{session}")), bytes).unwrap();
        }
        fs::write(root.join("endpoint.key"), b"key").unwrap();
        clear_left(&root).unwrap();
        let left = fs::read_dir(&root).unwrap();
        let mut left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
        left.sort();
        let kept = [
            "endpoint.key",
            "guest-theirs",
            "host-bad",
            "host-newer",
            "host-open",
            "lock",
        ];
        assert_eq!(left, kept);
        open.close().wait().unwrap();
    }

    #[test]
    fn a_session_id_from_elsewhere_stays_in_its_folder() {
        let (_tmp, root) = root();
        for id in ["", "..", "a/b", "a\\b", "a:b", "a.b", "é", &"x".repeat(65)] {
            let mut head = head(Role::Guest);
            head.session = id.into();
            assert!(Store::create(&root, &head, b"").is_err(), "{id}");
            assert!(Store::open(&root, Role::Guest, id).is_err(), "{id}");
            assert!(set_aside(&root, Role::Guest, id).is_err(), "{id}");
        }
        assert!(!root.exists());
    }

    #[test]
    fn an_unreadable_session_is_left_as_it_is_until_set_aside() {
        let (_tmp, root) = root();
        let dir = root.join("host-abc-_123");
        for n in 1..=2 {
            Store::create(&root, &head(Role::Host), b"")
                .unwrap()
                .close()
                .wait()
                .unwrap();
            fs::write(dir.join("log"), b"not a log").unwrap();
            let opened = Store::open(&root, Role::Host, "abc-_123");
            assert!(matches!(opened, Err(OpenError::Unreadable)));
            assert_eq!(fs::read(dir.join("log")).unwrap(), b"not a log");
            let bad = set_aside(&root, Role::Host, "abc-_123").unwrap();
            assert_eq!(bad, root.join(format!("host-abc-_123.{n}.bad")));
            assert!(!dir.exists());
        }
        // The one from before is still there too.
        for n in 1..=2 {
            let bad = root.join(format!("host-abc-_123.{n}.bad"));
            assert_eq!(fs::read(bad.join("log")).unwrap(), b"not a log");
        }
        // Nor is a session taken for one that never started when it only lost its log.
        let store = Store::create(&root, &head(Role::Guest), b"").unwrap();
        set_pending_wait(&store, &pending()).unwrap();
        store.close().wait().unwrap();
        fs::remove_file(root.join("guest-abc-_123").join("log")).unwrap();
        let opened = Store::open(&root, Role::Guest, "abc-_123");
        assert!(matches!(opened, Err(OpenError::Unreadable)));
    }

    #[cfg(unix)]
    #[test]
    fn its_files_are_this_persons_only() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let (tmp, root) = root();
        let dir = root.join("host-abc-_123");
        let store = Store::create(&root, &head(Role::Host), b"").unwrap();
        set_pending_wait(&store, &pending()).unwrap();
        store.close().wait().unwrap();
        let check = || {
            assert_eq!((mode(&root), mode(&dir)), (0o700, 0o700));
            for name in ["log", "lock", "pending.json"] {
                assert_eq!(mode(&dir.join(name)), 0o600, "{name}");
            }
        };
        check();
        // Loosened, as by a restored backup, they're put right.
        for (path, to) in [("", 0o755), ("log", 0o644), ("lock", 0o644)] {
            fs::set_permissions(dir.join(path), fs::Permissions::from_mode(to)).unwrap();
        }
        let (store, _) = Store::open(&root, Role::Host, "abc-_123").unwrap();
        check();
        store.close().wait().unwrap();
        // A link in place of the log, or of the folder, isn't followed.
        let elsewhere = tmp.path().join("elsewhere");
        fs::rename(dir.join("log"), &elsewhere).unwrap();
        symlink(&elsewhere, dir.join("log")).unwrap();
        assert!(Store::open(&root, Role::Host, "abc-_123").is_err());
        fs::remove_dir_all(&dir).unwrap();
        symlink(tmp.path(), &dir).unwrap();
        assert!(Store::create(&root, &head(Role::Host), b"").is_err());
        assert!(Store::open(&root, Role::Host, "abc-_123").is_err());
    }

    fn pending() -> Pending {
        let raw = |s: &str| RawValue::from_string(s.into()).unwrap();
        Pending {
            v: VERSION,
            epoch: head(Role::Guest).epoch,
            seq: 0,
            h: head(Role::Guest).epoch,
            count: 7,
            out: Some(raw(r#"{"id":"c:7","base":3,"steps":{"undo":true}}"#)),
            wait: vec![raw("{}")],
        }
    }

    #[test]
    fn a_guests_unsent_changes_are_replaced_whole() {
        let (_tmp, root) = root();
        let mut head = head(Role::Guest);
        (head.path, head.sha, head.host_key) = (None, None, None);
        (head.invite, head.seat) = (Some("writan-p2p://x".into()), Some("seat".into()));
        let store = Store::create(&root, &head, b"").unwrap();
        assert!(store.pending().unwrap().is_none());
        set_pending_wait(&store, &pending()).unwrap();
        let newer = Pending {
            count: 8,
            out: None,
            ..pending()
        };
        set_pending_wait(&store, &newer).unwrap();
        store.close().wait().unwrap();
        let (store, got) = Store::open(&root, Role::Guest, "abc-_123").unwrap();
        assert_eq!(got.head, head);
        let back = store.pending().unwrap().unwrap();
        assert_eq!(
            (back.count, back.out.is_none(), back.wait.len()),
            (8, true, 1)
        );
        // Nothing left lying beside it.
        let dir = root.join("guest-abc-_123");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        // Damaged, it's an error and not "nothing unsent".
        fs::write(dir.join("pending.json"), b"{").unwrap();
        assert!(store.pending().is_err());
    }

    #[test]
    fn unsent_changes_wait_for_what_they_build_on() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pending.json");
        let all = ops(2, "x");
        let disk = Fake::default();
        {
            let mut p = disk.0.lock().unwrap();
            (p.stuck, p.bad_sync) = (true, Some(2));
        }
        let w = writer(&disk);
        let (tx, rx) = channel();
        let put = |count, seq, h: &str| {
            let tx = tx.clone();
            let done = Box::new(move |r| tx.send(r).unwrap());
            let h = h.into();
            let pending = Pending {
                count,
                seq,
                h,
                ..pending()
            };
            w.put_pending(tmp.path(), &pending, done)
        };
        let there = || {
            let json = fs::read(&path).unwrap();
            serde_json::from_slice::<Pending>(&json).unwrap().count
        };
        w.put(&Record::Op(all[0].clone()), None).unwrap();
        put(1, 1, all[0].h()).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(!path.exists(), "before its change was synced");
        disk.0.lock().unwrap().stuck = false;
        assert_eq!(rx.recv().unwrap(), Ok(()));
        assert_eq!(there(), 1);
        // The next sync fails, so the ones from before stay.
        w.put(&Record::Op(all[1].clone()), None).unwrap();
        put(2, 2, all[1].h()).unwrap();
        assert!(matches!(rx.recv().unwrap(), Err(StoreError::Io(..))));
        assert_eq!(there(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn unsent_changes_that_may_have_been_replaced_arent_called_unsaved() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("session");
        fs::create_dir(&dir).unwrap();
        replace_pending(&dir, b"one").unwrap();
        // Nothing was replaced: there's no room for the new file's name.
        fs::create_dir(dir.join("pending.new")).unwrap();
        let told = replace_pending(&dir, b"two");
        assert!(matches!(told, Err(StoreError::Io(..))), "{told:?}");
        assert_eq!(fs::read(dir.join("pending.json")).unwrap(), b"one");
        fs::remove_dir(dir.join("pending.new")).unwrap();
        // It was, but the folder can't be synced.
        while_unsyncable(&dir, || {
            let told = replace_pending(&dir, b"three");
            assert!(matches!(told, Err(StoreError::Uncertain(_))), "{told:?}");
            assert_eq!(fs::read(dir.join("pending.json")).unwrap(), b"three");
        });
    }

    #[test]
    fn unsent_changes_go_with_the_sessions_own_history() {
        let (_tmp, root) = root();
        let mut head = head(Role::Guest);
        head.seq = 5;
        let store = Store::create(&root, &head, b"").unwrap();
        let epoch = head.epoch.as_str();
        let mut names = vec![epoch.to_owned()];
        for seq in 6..=8 {
            let op = op(&names[names.len() - 1], seq, "x");
            names.push(op.h().into());
            store.write(&Record::Op(op)).unwrap();
        }
        let check = |store: &Store| {
            let put = |epoch: &str, seq, h: &str| {
                let (epoch, h) = (epoch.into(), h.into());
                let pending = Pending {
                    epoch,
                    seq,
                    h,
                    ..pending()
                };
                set_pending_wait(store, &pending)
            };
            // The last change, those before it, and the opening.
            for (seq, h) in (5..).zip(&names) {
                assert_eq!(put(epoch, seq, h), Ok(()), "{seq}");
                // Another epoch's, and another change's name.
                assert_eq!(put("other", seq, h), Err(StoreError::OutOfOrder), "{seq}");
                for other in names.iter().filter(|other| *other != h) {
                    assert_eq!(put(epoch, seq, other), Err(StoreError::OutOfOrder), "{seq}");
                }
            }
            // From before the opening, and one that hasn't come.
            for seq in [0, 4, 9, u64::MAX] {
                assert_eq!(put(epoch, seq, epoch), Err(StoreError::OutOfOrder), "{seq}");
            }
        };
        check(&store);
        assert_eq!(
            store.close().wait(),
            Err(StoreError::OutOfOrder),
            "the last"
        );
        check(&Store::open(&root, Role::Guest, "abc-_123").unwrap().0);
    }

    #[test]
    fn a_refusal_isnt_forgotten_by_the_ones_before_it() {
        let tmp = tempfile::tempdir().unwrap();
        let w = writer(&Fake::default());
        let refused = Pending {
            epoch: "other".into(),
            ..pending()
        };
        let (tx, rx) = channel();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        std::thread::scope(|s| {
            // So that whoever wants the queue twice may have to wait in between.
            for _ in 0..3 {
                s.spawn(|| {
                    while !stop.load(relaxed) {
                        let _q = w.shared.queue();
                        std::thread::yield_now();
                    }
                });
            }
            let mut wrong = 0;
            for _ in 0..500 {
                assert!(w
                    .put_pending(tmp.path(), &refused, Box::new(|_| {}))
                    .is_err());
                // By the time these are kept, it's settled that they were taken.
                let (tx, shared) = (tx.clone(), w.shared.clone());
                let done = move |_| tx.send(shared.queue().refused.clone()).unwrap();
                w.put_pending(tmp.path(), &pending(), Box::new(done))
                    .unwrap();
                wrong += usize::from(rx.recv().unwrap().is_some());
            }
            stop.store(true, relaxed);
            assert_eq!(wrong, 0);
        });
    }

    #[test]
    fn closing_says_when_the_last_unsent_changes_arent_kept() {
        let (_tmp, root) = root();
        let mut store = Store::create(&root, &head(Role::Guest), b"").unwrap();
        let in_the_way = root.join("guest-abc-_123").join("pending.new");
        let refused = Pending {
            epoch: "other".into(),
            ..pending()
        };
        let reopen = || Store::open(&root, Role::Guest, "abc-_123").unwrap().0;
        // Failed on the disk, and then not.
        fs::create_dir(&in_the_way).unwrap();
        store.set_pending(&pending(), |_| {}).unwrap();
        let told = store.close().wait();
        assert!(matches!(told, Err(StoreError::Io(..))), "{told:?}");
        store = reopen();
        assert!(set_pending_wait(&store, &pending()).is_err());
        fs::remove_dir(&in_the_way).unwrap();
        store.set_pending(&pending(), |_| {}).unwrap();
        store.close().wait().unwrap();
        // Refused after others that were kept, and then not.
        store = reopen();
        store.set_pending(&pending(), |_| {}).unwrap();
        assert!(store.set_pending(&refused, |_| {}).is_err());
        assert_eq!(store.close().wait(), Err(StoreError::OutOfOrder));
        store = reopen();
        assert!(store.set_pending(&refused, |_| {}).is_err());
        store.set_pending(&pending(), |_| {}).unwrap();
        store.close().wait().unwrap();
        // The log's own failure comes first.
        store = reopen();
        let disk = Fake::default();
        disk.0.lock().unwrap().room = Some(0);
        store.writer = writer(&disk);
        assert!(store.set_pending(&refused, |_| {}).is_err());
        store.write(&local()).unwrap();
        assert_eq!(store.close().wait(), Err(StoreError::Full));
    }

    // ── What the log says ──

    #[test]
    fn the_file_on_disk_tells_how_far_a_save_got() {
        let ops: Vec<Record> = ops(3, "x").into_iter().map(Record::Op).collect();
        let c = |rest: &[Record]| contents([&ops[..], rest].concat());
        let unnoted = |seq, sha: &str| {
            let sha = sha.into();
            OnDisk::Unnoted(seq, Note::Saved { seq, sha })
        };
        // Not saved since it opened.
        assert_eq!(c(&[]).on_disk(Some("s0")), OnDisk::Holds(0));
        // Stopped before the file was replaced, and after.
        let begun = c(&[save(3, "s1", "s0")]);
        assert_eq!(begun.on_disk(Some("s0")), OnDisk::Holds(0));
        assert_eq!(begun.on_disk(Some("s1")), unnoted(3, "s1"));
        // The save was noted.
        let noted = c(&[save(3, "s1", "s0"), saved(3, "s1")]);
        assert_eq!(noted.on_disk(Some("s1")), OnDisk::Holds(3));
        // Several begun, as when some fail.
        let again = c(&[save(1, "s1", "s0"), save(3, "s2", "s0")]);
        assert_eq!(again.on_disk(Some("s1")), unnoted(1, "s1"));
        assert_eq!(again.on_disk(Some("s2")), unnoted(3, "s2"));
        // Changed or deleted outside, also back to an older save.
        for c in [&begun, &noted, &again] {
            assert_eq!(c.on_disk(Some("other")), OnDisk::Changed);
            assert_eq!(c.on_disk(None), OnDisk::Changed);
        }
        assert_eq!(noted.on_disk(Some("s0")), OnDisk::Changed);
    }

    #[test]
    fn everything_is_saved_only_when_changes_and_comments_are() {
        let mut ops = ops(2, "x").into_iter().map(Record::Op);
        let (one, two) = (ops.next().unwrap(), ops.next().unwrap());
        let all = |r: &[&Record]| contents(r.iter().copied().cloned().collect());
        let (begin, end) = (save(1, "a", "s0"), saved(1, "a"));
        assert!(all(&[]).all_saved(Some("s0")));
        assert!(!all(&[&one]).all_saved(Some("s0")));
        assert!(!all(&[&one, &begin]).all_saved(Some("s0")));
        assert!(all(&[&one, &begin, &end]).all_saved(Some("a")));
        assert!(!all(&[&one, &begin, &two, &end]).all_saved(Some("a")));
        assert!(all(&[&one, &local(), &begin, &end]).all_saved(Some("a")));
        assert!(!all(&[&one, &begin, &local(), &end]).all_saved(Some("a")));
        assert!(!all(&[&one, &begin, &end, &local()]).all_saved(Some("a")));
        // Found to be the first of two saves, it doesn't have the second's comments.
        let again = save(1, "b", "s0");
        assert!(!all(&[&one, &begin, &local(), &again, &end]).all_saved(Some("a")));
        assert!(all(&[&one, &begin, &local(), &again, &saved(1, "b")]).all_saved(Some("b")));
        // Nor does it when nothing tells the two apart.
        assert!(!all(&[&one, &begin, &local(), &begin, &end]).all_saved(Some("a")));
        // One without its own save says nothing about the file, whatever is in it.
        for unbegun in [
            all(&[&one, &end]),
            all(&[&one, &save(1, "b", "s0"), &end]),
            all(&[&one, &save(0, "a", "s0"), &end]),
        ] {
            assert!(!unbegun.all_saved(Some("a")));
            assert_ne!(unbegun.on_disk(Some("a")), OnDisk::Holds(1));
        }
        // Something was cut off.
        let mut c = contents(vec![one.clone(), begin, end]);
        assert!(c.all_saved(Some("a")));
        // Changed, put back to an older one, or deleted since.
        for now in [Some("other"), Some("s0"), None] {
            assert!(!c.all_saved(now), "{now:?}");
        }
        c.cut = 1;
        assert!(!c.all_saved(Some("a")));
        // It never had a file.
        let mut c = contents(Vec::new());
        c.head.sha = None;
        assert!(!c.all_saved(None));
        // A save that worked before it could be noted.
        let commented = vec![one.clone(), local(), save(1, "a", "s0")];
        assert!(contents(commented).all_saved(Some("a")));
        let begun = [one, save(1, "a", "s0"), local()];
        assert!(contents(begun[..2].to_vec()).all_saved(Some("a")));
        assert!(!contents(begun[..2].to_vec()).all_saved(Some("s0")));
        assert!(!contents(begun.to_vec()).all_saved(Some("a")));
    }

    #[test]
    fn sessions_go_when_their_time_is_up() {
        let used = SystemTime::UNIX_EPOCH + DAY * 1000;
        let after = |days: u32, state| fate(state, used, used + DAY * days);
        let (saved, unsaved) = (State::Host { saved: true }, State::Host { saved: false });
        assert_eq!(after(0, State::Over), Fate::Delete);
        let (sent, unsent) = (State::Guest { sent: true }, State::Guest { sent: false });
        for state in [saved, unsaved, State::Bad, sent, unsent] {
            assert_eq!(after(13, state), Fate::Keep);
            assert_eq!(
                fate(state, used, used - DAY),
                Fate::Keep,
                "a clock set back"
            );
        }
        assert_eq!(after(14, saved), Fate::Delete);
        assert_eq!(after(29, sent), Fate::Keep);
        assert_eq!(after(30, sent), Fate::Delete);
        for state in [unsaved, State::Bad, unsent] {
            assert_eq!(after(1000, state), Fate::Ask, "never without asking");
        }
    }

    /// `cargo test --release --lib store_latency -- --ignored --nocapture`: how long a change
    /// waits to be on disk. `STORE_DIR` picks the disk.
    #[test]
    #[ignore = "a measurement"]
    fn store_latency() {
        let dir = std::env::var_os("STORE_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let tmp = tempfile::tempdir_in(dir).unwrap();
        // One person typing, four, and a burst after a reconnect.
        for (what, count, every) in [
            ("15 a second", 150, 66),
            ("60 a second", 600, 16),
            ("all at once", 5000, 0),
        ] {
            let mut head = head(Role::Host);
            head.session = what.replace(' ', "-");
            let store = Store::create(tmp.path(), &head, &[7; 100_000]).unwrap();
            let all = ops(count, &"x".repeat(730));
            let (tx, rx) = channel();
            let began = Instant::now();
            for op in all {
                let (tx, at) = (tx.clone(), Instant::now());
                store
                    .append(&Record::Op(op), move |r| {
                        r.unwrap();
                        tx.send(at.elapsed()).unwrap();
                    })
                    .unwrap();
                std::thread::sleep(Duration::from_millis(every));
            }
            drop(tx);
            let mut took: Vec<Duration> = rx.iter().collect();
            let total = began.elapsed();
            store.close().wait().unwrap();
            took.sort();
            let at = |p: usize| took[(took.len() - 1) * p / 100].as_secs_f64() * 1000.0;
            println!(
                "{what}: median {:.2} ms, 95% {:.2}, 99% {:.2}, worst {:.2}; {count} in {total:.1?}",
                at(50), at(95), at(99), at(100)
            );
        }
    }
}
