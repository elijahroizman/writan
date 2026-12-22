//! The file a shared document's session is kept in, so that sharing can go on after Writan quits,
//! crashes or loses power.
//!
//! **Nothing uses this yet.** Hosts will write it while they share, and hold each change back from
//! everyone until it's on disk. Then hosts will resume from it, and guests will keep the document
//! they follow and what they haven't sent. The design is in
//! `docs/internals/collaboration-todo.md` ("Sharing that survives sleep, restarts and offline
//! edits").
//!
//! ```text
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
//! [`Store`], [`Store::open`] it again, and append what's missing after [`Contents::last_seq`].
//! A record that failed isn't known to be kept, but it can still turn up after a crash, so whoever
//! sends it again has to expect that.
//!
//! **Who can read it.** The log holds the document and the session's secrets. On macOS and Linux
//! the folder is 0700 and its files 0600. On Windows they take the permissions of the person's
//! app data folder, which other people's accounts can't open.
//!
//! **What syncing means.** On Linux it's `fdatasync`, on macOS `F_FULLFSYNC`, which waits for the
//! drive's own cache too, and on Windows `FlushFileBuffers`. On macOS and Linux a new file's
//! folder is synced as well. Windows has no such call; NTFS keeps names in its journal.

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
use crate::history::format_sha256;

/// The format, in the head. A log from a later one is left alone.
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
/// How long a session its host doesn't resume is kept, and one that can't be read.
const KEEP_HOST: Duration = Duration::from_secs(14 * DAY.as_secs());
/// How long a guest's copy is kept when its host doesn't come back.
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

/// A change, as the relay ordered it.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub seq: u64,
    /// Names the session's changes up to this one, so that two histories with the same number
    /// can be told apart: see [`chain`].
    pub h: String,
    /// The relay's log entry, `{"seq":…,"client":…,"id":…,"base":…,"steps":…}`, as it was sent.
    pub entry: String,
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
}

/// The name of the history that goes on from `before` with `entry`: 16 hex digits.
pub fn chain(before: &str, entry: &str) -> String {
    let digest = Sha256::new()
        .chain_update(before)
        .chain_update(entry)
        .finalize();
    format_sha256(&digest[..8])
}

/// What happened, after the head.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Op(Op),
    Note(Note),
}

/// The records that aren't changes. Seats and client keys are only ever kept hashed (SHA-256).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

    /// Whether the document's file has everything in here, going by the saves that were noted.
    pub fn all_saved(&self) -> bool {
        let mut saved = self.head.seq;
        // Comments kept since the file was last written, and since it began to be.
        let (mut local, mut since) = (false, false);
        for r in &self.records {
            match r {
                Record::Note(Note::Local { .. }) => (local, since) = (true, true),
                Record::Note(Note::Save { .. }) => since = false,
                Record::Note(Note::Saved { seq, .. }) => (saved, local) = (*seq, since),
                _ => {}
            }
        }
        saved >= self.last_seq() && !local
    }

    /// Compares the document's file, whose SHA-256 is `now` (`None`: there's none), with the saves
    /// in the log.
    pub fn on_disk(&self, now: Option<&str>) -> OnDisk {
        let mut last = (self.head.seq, self.head.sha.as_deref());
        // The saves begun since the last that was noted. Each may have happened or not.
        let mut begun: Vec<(u64, &str)> = Vec::new();
        for r in &self.records {
            match r {
                Record::Note(Note::Save { seq, sha, .. }) => begun.push((*seq, sha)),
                Record::Note(Note::Saved { seq, sha }) => {
                    last = (*seq, Some(sha));
                    begun.clear();
                }
                _ => {}
            }
        }
        if let Some(&(seq, sha)) = begun.iter().rev().find(|(_, sha)| Some(*sha) == now) {
            let sha = sha.to_owned();
            return OnDisk::Unnoted(seq, Note::Saved { seq, sha });
        }
        if last.1 == now {
            return OnDisk::Holds(last.0);
        }
        OnDisk::Changed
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
fn read_log(from: &mut impl Read, size: u64) -> Result<Contents, OpenError> {
    // Nothing writes more than this.
    let end = size.min(MAX_LOG + RESERVE);
    let first = read_record(from, end)?.ok_or(OpenError::Unreadable)?;
    let mut at = (PREFIX + first.len()) as u64;
    let (head, opening) = read_head(&first)?;
    drop(first);
    let (mut seq, mut h) = (head.seq, head.epoch.clone());
    let mut records = Vec::new();
    while let Some(payload) = read_record(from, end - at)? {
        let Some(record) = Record::decode(&payload) else {
            break;
        };
        if let Record::Op(op) = &record {
            if Some(op.seq) != seq.checked_add(1) || op.h != chain(&h, &op.entry) {
                break;
            }
            (seq, h) = (op.seq, op.h.clone());
        }
        at += (PREFIX + payload.len()) as u64;
        records.push(record);
    }
    Ok(Contents {
        head,
        opening,
        records,
        cut: size - at,
    })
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
    /// Who hears once it's on disk. `None`: nobody needs to, and it doesn't make the writer sync.
    done: Option<Done>,
}

struct Queue {
    waiting: VecDeque<Waiting>,
    /// The payloads' bytes that are waiting or being written.
    bytes: usize,
    /// The log's size once everything waiting is written.
    size: u64,
    /// The last change appended, for the next to go on from.
    seq: u64,
    h: String,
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
    /// Writes to `disk`, which holds `size` bytes that are synced, up to change `seq`, named `h`.
    /// Keeps `lock` until the last of it is written.
    fn start(
        disk: impl Disk,
        lock: Option<Arc<File>>,
        size: u64,
        seq: u64,
        h: &str,
    ) -> io::Result<Writer> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                waiting: VecDeque::new(),
                bytes: 0,
                size,
                seq,
                h: h.to_owned(),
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
            if Some(op.seq) != q.seq.checked_add(1) || op.h != chain(&q.h, &op.entry) {
                return Err(StoreError::OutOfOrder);
            }
            (q.seq, q.h) = (op.seq, op.h.clone());
        }
        q.size = size;
        q.bytes += payload.len();
        q.waiting.push_back(Waiting { payload, done });
        drop(q);
        self.shared.changed.notify_one();
        Ok(())
    }

    /// Writes and syncs what's waiting, then stops.
    fn close(&mut self) -> Result<(), StoreError> {
        self.shared.queue().closing = true;
        self.shared.changed.notify_one();
        if let Some(thread) = self.thread.take() {
            // From inside a `done`, the thread can't wait for itself; it stops once that returns.
            if thread.thread().id() != std::thread::current().id() {
                let _ = thread.join();
            }
        }
        self.shared.queue().failed.clone().map_or(Ok(()), Err)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.close();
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
            for w in &batch {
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
        for done in batch.into_iter().filter_map(|w| w.done) {
            done(Ok(()));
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
    _lock: Arc<File>,
}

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

/// Whether there's a folder (or file) of Writan's own at `path`, not a link to somewhere else.
/// Makes it private again if it isn't, as after a restored backup.
fn check_private(path: &Path, is_dir: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() != is_dir || meta.is_symlink() {
        return Err(invalid("not a folder or file Writan made"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if is_dir { 0o700 } else { 0o600 };
        if meta.permissions().mode() & 0o777 != mode {
            fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

/// So that a new name in `dir` survives a power cut.
fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Takes the session's lock, unless another Writan has it.
fn lock(dir: &Path) -> Result<File, OpenError> {
    let path = dir.join("lock");
    let file = match create_private(&path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            check_private(&path, false)?;
            OpenOptions::new().read(true).write(true).open(&path)?
        }
        made => made?,
    };
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(OpenError::Busy),
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

impl Store {
    /// Starts keeping a session in `root`, the `collab` folder in Writan's app data. Returns once
    /// its head is on disk.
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
        if let Some(above) = root.parent() {
            fs::create_dir_all(above)?;
        }
        match create_private_dir(root) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => check_private(root, true)?,
            made => made?,
        }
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
            fs::rename(&new, dir.join("log"))?;
            sync_dir(&dir)?;
            sync_dir(root)?;
            let size = (PREFIX + payload.len()) as u64;
            Self::writing(dir.clone(), lock, size, head.seq, &head.epoch)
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
        check_private(&dir, true).map_err(none)?;
        let lock = lock(&dir)?;
        let path = dir.join("log");
        check_private(&path, false).map_err(none)?;
        let mut file = OpenOptions::new().read(true).write(true).open(&path)?;
        let size = file.metadata()?.len();
        let contents = read_log(&mut BufReader::with_capacity(64 << 10, &mut file), size)?;
        // It could be the folder of another session, copied.
        if contents.head.role != role || contents.head.session != session {
            return Err(OpenError::Unreadable);
        }
        let good = size - contents.cut;
        if contents.cut > 0 {
            file.set_len(good)?;
        }
        // What was read may only be in memory yet, if Writan stopped before it was synced.
        file.sync_all()?;
        drop(file);
        let store = Self::writing(dir, lock, good, contents.last_seq(), contents.last_h())?;
        Ok((store, contents))
    }

    fn writing(dir: PathBuf, lock: File, size: u64, seq: u64, h: &str) -> Result<Store, OpenError> {
        let lock = Arc::new(lock);
        let mut file = OpenOptions::new().write(true).open(dir.join("log"))?;
        file.seek(SeekFrom::Start(size))?;
        Ok(Store {
            writer: Writer::start(file, Some(lock.clone()), size, seq, h)?,
            dir,
            _lock: lock,
        })
    }

    /// Adds a record. When this is `Err`, it was refused, and `done` never runs. Otherwise `done`
    /// runs once, on the writer's thread, in the order of the records: with `Ok` when this and
    /// every record before it are on disk, and with `Err` when that's not known. It shouldn't
    /// take long, since the next records wait for it.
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

    /// Replaces a guest's unsent changes. On disk once this returns; if it fails, or the power
    /// goes, the ones from before are still there.
    pub fn set_pending(&self, pending: &Pending) -> Result<(), StoreError> {
        let json = serde_json::to_vec(pending)
            .map_err(|e| StoreError::Io(ErrorKind::InvalidData, e.to_string()))?;
        if json.len() > MAX_PENDING {
            return Err(StoreError::TooBig);
        }
        let write = || {
            // Made new and for this person only (0600), and closed before it's renamed.
            let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
            tmp.write_all(&json)?;
            tmp.as_file().sync_all()?;
            tmp.into_temp_path()
                .persist(self.dir.join("pending.json"))?;
            sync_dir(&self.dir)
        };
        write().map_err(|e| StoreError::from(&e))
    }

    /// A guest's unsent changes, if there are any. `Err` when they're there and can't be read.
    pub fn pending(&self) -> io::Result<Option<Pending>> {
        let path = self.dir.join("pending.json");
        match check_private(&path, false) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            checked => checked?,
        }
        let mut json = Vec::new();
        let file = File::open(&path)?;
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

    /// Writes and syncs what's waiting, and lets go of the session. `Err` when any of it isn't
    /// known to be on disk.
    pub fn close(mut self) -> Result<(), StoreError> {
        match self.writer.close() {
            Err(StoreError::Closed) => Ok(()),
            result => result,
        }
    }

    /// Ends the session, and takes its folder away. If that's cut short, the log says it ended,
    /// so the next launch takes away the rest ([`fate`]).
    pub fn delete(self) -> io::Result<()> {
        // The folder goes either way, so it doesn't matter if this can't be written.
        let _ = self.write(&Record::Note(Note::End));
        let dir = self.dir.clone();
        let _ = self.close();
        remove(&dir)
    }
}

/// Removes a session's folder, the log and its secrets first. Not while it's open here: Windows
/// doesn't remove a folder with an open file in it.
fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join("log")) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    fs::remove_dir_all(dir)
}

/// Puts a session that can't be read out of the way, as `<folder>.bad`, in place of one put
/// there before.
pub fn set_aside(root: &Path, role: Role, session: &str) -> io::Result<()> {
    let dir = folder(root, role, session)?;
    let bad = dir.with_extension("bad");
    if fs::symlink_metadata(&bad).is_ok() {
        fs::remove_dir_all(&bad)?;
    }
    fs::rename(dir, bad)
}

// ── How long it's kept ──

/// What decides whether a session is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Sharing ended, for a guest with nothing left unsent, or it never started.
    Over,
    /// It can't be read.
    Bad,
    Host {
        /// The document's file has everything that's in the session.
        saved: bool,
    },
    /// It goes on, or it's over with changes that never reached the host.
    Guest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Keep,
    Delete,
    /// It's old enough to go, but holds changes that are nowhere else: ask first.
    Ask,
}

/// What to do at launch with a session last written at `used`, now that it's `now`.
pub fn fate(state: State, used: SystemTime, now: SystemTime) -> Fate {
    // A clock set back makes it look newer, which only keeps it longer.
    let age = now.duration_since(used).unwrap_or_default();
    let after = |limit, then| if age < limit { Fate::Keep } else { then };
    match state {
        State::Over => Fate::Delete,
        State::Bad | State::Host { saved: true } => after(KEEP_HOST, Fate::Delete),
        State::Host { saved: false } => after(KEEP_HOST, Fate::Ask),
        // Someone else's document: with nothing unsent there's nothing to lose, and what's unsent
        // the person has been shown for a month.
        State::Guest => after(KEEP_GUEST, Fate::Delete),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::sync::mpsc::channel;
    use std::time::Instant;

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
        read_log(&mut &log[..], log.len() as u64)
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
    struct Plan {
        /// What's written, and how much of it is synced.
        bytes: Vec<u8>,
        synced: usize,
        syncs: usize,
        /// Bytes that fit.
        room: Option<usize>,
        /// The sync that fails, counting from 1.
        bad_sync: Option<usize>,
        /// How long each takes.
        slow: Duration,
        /// None finishes until this is off again.
        stuck: bool,
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Plan>>);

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
        Writer::start(disk.clone(), None, 0, 0, &head(Role::Host).epoch).unwrap()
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
    fn a_full_log_still_takes_that_it_ended() {
        let disk = Fake::default();
        let h = head(Role::Host).epoch;
        let w = Writer::start(disk, None, MAX_LOG - 10, 0, &h).unwrap();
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

    #[test]
    fn a_session_goes_on_where_it_was() {
        let (_tmp, root) = root();
        let store = Store::create(&root, &head(Role::Host), b"opening bytes").unwrap();
        let all = ops(4, "x");
        append_wait(&store, &Record::Op(all[0].clone()));
        store.write(&Record::Op(all[1].clone())).unwrap();
        store.close().unwrap();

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
        store.close().unwrap();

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
        store.close().unwrap();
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
        store.delete().unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        let opened = Store::open(&root, Role::Host, "abc-_123");
        assert!(matches!(opened, Err(OpenError::None)));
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
        for _ in 0..2 {
            Store::create(&root, &head(Role::Host), b"")
                .unwrap()
                .close()
                .unwrap();
            fs::write(dir.join("log"), b"not a log").unwrap();
            let opened = Store::open(&root, Role::Host, "abc-_123");
            assert!(matches!(opened, Err(OpenError::Unreadable)));
            assert_eq!(fs::read(dir.join("log")).unwrap(), b"not a log");
            set_aside(&root, Role::Host, "abc-_123").unwrap();
            assert!(!dir.exists() && root.join("host-abc-_123.bad").join("log").exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn its_files_are_this_persons_only() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let (tmp, root) = root();
        let dir = root.join("host-abc-_123");
        let store = Store::create(&root, &head(Role::Host), b"").unwrap();
        store.set_pending(&pending()).unwrap();
        store.close().unwrap();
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
        store.close().unwrap();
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
            epoch: "e".into(),
            seq: 4,
            h: "h".into(),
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
        store.set_pending(&pending()).unwrap();
        store
            .set_pending(&Pending {
                count: 8,
                out: None,
                ..pending()
            })
            .unwrap();
        store.close().unwrap();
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
        let all_saved = |r: &[&Record]| contents(r.iter().copied().cloned().collect()).all_saved();
        let (begin, end) = (save(1, "a", "s0"), saved(1, "a"));
        assert!(all_saved(&[]));
        assert!(!all_saved(&[&one]));
        assert!(!all_saved(&[&one, &begin]));
        assert!(all_saved(&[&one, &begin, &end]));
        assert!(!all_saved(&[&one, &begin, &two, &end]));
        assert!(all_saved(&[&one, &local(), &begin, &end]));
        assert!(!all_saved(&[&one, &begin, &local(), &end]));
        assert!(!all_saved(&[&one, &begin, &end, &local()]));
    }

    #[test]
    fn sessions_go_when_their_time_is_up() {
        let used = SystemTime::UNIX_EPOCH + DAY * 1000;
        let after = |days: u32, state| fate(state, used, used + DAY * days);
        let (saved, unsaved) = (State::Host { saved: true }, State::Host { saved: false });
        assert_eq!(after(0, State::Over), Fate::Delete);
        for state in [saved, unsaved, State::Bad, State::Guest] {
            assert_eq!(after(13, state), Fate::Keep);
            assert_eq!(
                fate(state, used, used - DAY),
                Fate::Keep,
                "a clock set back"
            );
        }
        assert_eq!(after(14, saved), Fate::Delete);
        assert_eq!(after(14, State::Bad), Fate::Delete);
        assert_eq!(after(1000, unsaved), Fate::Ask, "never without asking");
        assert_eq!(after(29, State::Guest), Fate::Keep);
        assert_eq!(after(30, State::Guest), Fate::Delete);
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
            store.close().unwrap();
            took.sort();
            let at = |p: usize| took[(took.len() - 1) * p / 100].as_secs_f64() * 1000.0;
            println!(
                "{what}: median {:.2} ms, 95% {:.2}, 99% {:.2}, worst {:.2}; {count} in {total:.1?}",
                at(50), at(95), at(99), at(100)
            );
        }
    }
}
