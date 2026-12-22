//! Version history: a copy of a file each time Writan saves it, kept in the app's data folder.
//!
//! Git-style storage. Each distinct version's bytes are stored once, named by their SHA-256
//! (`history/objects/ab/cdef…`), so saving an unchanged file or two files with the same content
//! costs nothing. Each file has a log (`history/logs/<sha256 of its path>.json`) listing its
//! versions newest first. Older versions are thinned out the way Time Machine does it: every save
//! from the last hour, then one per 10 minutes for a day, one a day for a month, one a week after
//! that. Versions with a name are always kept.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::codec;

// Log edits and GC share this lock. While a writer prepares an object without the lock,
// only operations on its log (and clearing all history) have to wait.
static LOCK: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static WRITE_DONE: Condvar = Condvar::new();

fn lock_log(key: &str) -> MutexGuard<'static, HashSet<String>> {
    let active = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    WRITE_DONE
        .wait_while(active, |paths| paths.contains(key))
        .unwrap_or_else(|e| e.into_inner())
}

struct PendingWrite<'a>(&'a str);

impl<'a> PendingWrite<'a> {
    fn begin(key: &'a str, mut active: MutexGuard<'_, HashSet<String>>) -> Self {
        active.insert(key.to_owned());
        Self(key)
    }
}

impl Drop for PendingWrite<'_> {
    fn drop(&mut self) {
        LOCK.lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.0);
        WRITE_DONE.notify_all();
    }
}

// Cache at most this many logs, each with at most MAX_VERSIONS entries.
// Large collections of named versions still participate in every scan.
const MAX_CACHED_LOGS: usize = 1024;

/// Per-log-file cache of referenced object hashes keyed by `(size, modified)` stamp so GC avoids
/// re-reading and re-parsing unchanged log files on every save/delete.
struct CachedLogHashes {
    stamp: Stamp,
    hashes: HashSet<String>,
}

static LOG_HASH_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedLogHashes>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Queued saves and writers publishing an object before its log entry hold pins.
/// GC checks them under the same lock it deletes in.
static PINNED_HASHES: LazyLock<Mutex<HashMap<String, usize>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub struct ObjectPin {
    hash: String,
}

impl Drop for ObjectPin {
    fn drop(&mut self) {
        let mut pins = PINNED_HASHES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = pins.get_mut(&self.hash) {
            if *count <= 1 {
                pins.remove(&self.hash);
            } else {
                *count -= 1;
            }
        }
    }
}

fn pin_object(hash: &str) -> ObjectPin {
    let mut pins = PINNED_HASHES.lock().unwrap_or_else(|e| e.into_inner());
    *pins.entry(hash.to_owned()).or_insert(0) += 1;
    ObjectPin {
        hash: hash.to_owned(),
    }
}

/// Pin before checking existence. GC holds PINNED_HASHES through deletion, so an
/// object that still exists after pinning stays until the pin drops.
pub fn try_pin_existing_object(root: &Path, hash: &str) -> Option<ObjectPin> {
    let pin = pin_object(hash);
    object_exists(root, hash).then_some(pin)
}

/// Magic prefix identifying compressed objects in `history/objects/`.
/// Legacy objects without this prefix are read raw; raw payloads starting with this prefix are
/// always wrapped so round-trips are lossless for every byte sequence.
const COMPRESSED_MAGIC: &[u8; 8] = codec::MAGIC;
const MIN_COMPRESS_BYTES: usize = 256;
/// Larger objects compress only if a `PROBE_BYTES` sample of them shrinks by at least 8%. Many
/// PDFs and media files hold already-compressed streams: probing costs about 1 ms, compressing
/// all of a 40 MB file that saves 5% costs about 150 ms. The sample is the middle of each quarter
/// of the file: a compressed cover image at the start doesn't decide for a text-heavy rest, and
/// the plain-text trailer at the end (a PDF's cross-reference table) doesn't decide for scans.
const PROBE_BYTES: usize = 256 * 1024;
const PROBE_CHUNK: usize = PROBE_BYTES / 4;

/// Where the probe's chunks start in an object of `len` bytes (more than `PROBE_BYTES`): centred
/// on 1/8, 3/8, 5/8 and 7/8 of it. Quarters are at least one chunk long, so chunks never overlap.
fn probe_offsets(len: u64) -> [u64; 4] {
    let half = PROBE_CHUNK as u64 / 2;
    [1, 3, 5, 7].map(|eighths| len * eighths / 8 - half)
}

fn probe_sample(bytes: &[u8]) -> Vec<u8> {
    let mut sample = Vec::with_capacity(PROBE_BYTES);
    for at in probe_offsets(bytes.len() as u64) {
        let at = at as usize;
        sample.extend_from_slice(&bytes[at..at + PROBE_CHUNK]);
    }
    sample
}

/// The probe sample of `file`; `None` if it can't be read.
fn probe_sample_file(file: &Path) -> Option<Vec<u8>> {
    let mut input = fs::File::open(file).ok()?;
    let len = input.metadata().ok()?.len();
    if len <= PROBE_BYTES as u64 {
        return None;
    }
    let mut sample = Vec::with_capacity(PROBE_BYTES);
    let mut chunk = vec![0u8; PROBE_CHUNK];
    for at in probe_offsets(len) {
        input.seek(std::io::SeekFrom::Start(at)).ok()?;
        input.read_exact(&mut chunk).ok()?;
        sample.extend_from_slice(&chunk);
    }
    Some(sample)
}

/// The saving (in percent) a large object's probe must show for the history thread to compress it.
const MIN_SAVING: usize = 8;
/// The saving the probe must show to compress the original before a first save, which waits for
/// it: only then does writing much less make up for compressing.
const MIN_SAVING_ON_SAVE: usize = 50;

/// Whether compressing shrinks `sample` by at least 8%.
fn worth_compressing(sample: &[u8]) -> bool {
    saves_at_least(sample, MIN_SAVING)
}

/// Whether compressing shrinks `sample` by at least `percent`.
fn saves_at_least(sample: &[u8], percent: usize) -> bool {
    #[cfg(test)]
    if let Some(pause) = tests::ON_PROBE.take() {
        pause();
    }
    codec::encode(sample)
        .is_ok_and(|out| out.len() < sample.len().saturating_mul(100 - percent) / 100)
}

pub const MAX_VERSIONS: usize = 300;
/// Maximum unnamed `"outside"` versions kept per document so external sync tools cannot grow
/// version history unboundedly (while `"original"` and user-labeled versions always stay).
pub const MAX_OUTSIDE_VERSIONS: usize = 30;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: String,
    pub hash: String,
    /// When it was saved, in ms since 1970.
    pub time: u64,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// "save"; "original" for the file as it was before Writan first saved over it; "outside"
    /// for a change another app (or a sync service) made before Writan saved over it.
    pub source: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Log {
    path: String,
    versions: Vec<Version>,
    /// The file's size and modified time just after Writan last saved it. While they still match,
    /// nothing else has changed it, so it needn't be read again before the next save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    disk: Option<Stamp>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Stamp {
    size: u64,
    modified: u128,
}

/// The file's size and modified time (in ns), if it exists.
pub fn stamp(file: &Path) -> Option<Stamp> {
    let meta = fs::metadata(file).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(Stamp {
        size: meta.len(),
        modified,
    })
}

pub fn format_sha256(digest: impl AsRef<[u8]>) -> String {
    let bytes = digest.as_ref();
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format_sha256(Sha256::digest(bytes))
}

/// Streams a file's SHA-256 digest in 64 KB chunks without loading the whole file into RAM.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format_sha256(hasher.finalize()))
}

fn log_path(root: &Path, file: &str) -> PathBuf {
    root.join("logs")
        .join(format!("{}.json", sha256_hex(file.as_bytes())))
}

fn is_valid_hash(hash: &str) -> bool {
    hash.len() >= 4 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn object_path(root: &Path, hash: &str) -> Option<PathBuf> {
    is_valid_hash(hash).then(|| root.join("objects").join(&hash[..2]).join(&hash[2..]))
}

/// Fast existence check used by `files.rs` to skip cloning large buffers for already-stored objects.
pub fn object_exists(root: &Path, hash: &str) -> bool {
    object_path(root, hash).is_some_and(|p| p.exists())
}

fn is_incompressible_header(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    // ZIP / OOXML (docx, xlsx, pptx, odt), PNG, JPEG, GIF, WebP, GZIP, ZSTD, BZIP2, XZ
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"\x1f\x8b")
        || bytes.starts_with(b"\x28\xb5\x2f\xfd")
        || bytes.starts_with(b"BZh")
        || bytes.starts_with(b"\xfd7zXZ\0")
}

fn encode_object(bytes: &[u8]) -> Option<Vec<u8>> {
    let must_wrap = bytes.starts_with(COMPRESSED_MAGIC);
    if !must_wrap
        && (bytes.len() < MIN_COMPRESS_BYTES
            || is_incompressible_header(bytes)
            || (bytes.len() > PROBE_BYTES && !worth_compressing(&probe_sample(bytes))))
    {
        return None;
    }
    let mut out = Vec::with_capacity(COMPRESSED_MAGIC.len() + (bytes.len() / 2).max(64));
    out.extend_from_slice(COMPRESSED_MAGIC);
    let mut encoder = codec::Encoder::new(&mut out).ok()?;
    encoder.write_all(bytes).ok()?;
    encoder.finish().ok()?;
    if must_wrap || out.len() < bytes.len().saturating_mul(92) / 100 {
        Some(out)
    } else {
        None
    }
}

fn decode_object(raw: Vec<u8>, expected_hash: &str) -> std::io::Result<Vec<u8>> {
    if raw.starts_with(COMPRESSED_MAGIC) {
        // Legacy uncompressed objects could theoretically start with COMPRESSED_MAGIC: if the raw
        // bytes already hash to the expected content-addressed digest, return them untouched.
        if sha256_hex(&raw) == expected_hash {
            return Ok(raw);
        }
        codec::decode(&raw[COMPRESSED_MAGIC.len()..])
    } else {
        Ok(raw)
    }
}

pub fn read_object(root: &Path, hash: &str) -> std::io::Result<Vec<u8>> {
    let path = object_path(root, hash).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid object hash")
    })?;
    decode_object(fs::read(path)?, hash)
}

fn read_log(root: &Path, file: &str) -> Log {
    fs::read(log_path(root, file))
        .ok()
        .and_then(|b| serde_json::from_slice::<Log>(&b).ok())
        .filter(|log| log.path == file)
        .unwrap_or_else(|| Log {
            path: file.to_string(),
            versions: Vec::new(),
            disk: None,
        })
}

fn write_log(root: &Path, log: &Log) -> std::io::Result<()> {
    let path = log_path(root, &log.path);
    fs::create_dir_all(path.parent().unwrap())?;
    // A same-size rewrite can keep the same timestamp on coarse filesystems.
    LOG_HASH_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&path);
    if log.versions.is_empty() {
        let _ = fs::remove_file(&path);
        return Ok(());
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(
        &tmp,
        serde_json::to_vec(log).map_err(std::io::Error::other)?,
    )?;
    fs::rename(tmp, path)
}

// Two files can produce the same object concurrently. Only publish complete files.
fn publish_object(tmp: tempfile::NamedTempFile, path: &Path) -> std::io::Result<()> {
    match tmp.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.error),
    }
}

fn store_object_with_hash(root: &Path, bytes: &[u8], hash: &str) -> std::io::Result<()> {
    let path = object_path(root, hash).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid object hash")
    })?;
    if path.exists() {
        return Ok(());
    }
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let encoded = encode_object(bytes);
    tmp.write_all(encoded.as_deref().unwrap_or(bytes))?;
    publish_object(tmp, &path)
}

/// Streams `file` directly into content-addressed storage without buffering the full file in RAM.
/// A file over `PROBE_BYTES` is compressed when its probe saves at least `min_saving`
/// percent; smaller files whenever compressing saves 8%.
fn store_file_object(
    root: &Path,
    file: &Path,
    min_saving: usize,
) -> std::io::Result<(ObjectPin, u64)> {
    let mut input = fs::File::open(file)?;
    let objects_dir = root.join("objects");
    fs::create_dir_all(&objects_dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&objects_dir)?;
    let mut hasher = Sha256::new();
    let mut first_buf = vec![0u8; PROBE_BYTES];
    let mut buf = [0u8; 64 * 1024];

    // Fill the first chunk (up to PROBE_BYTES) to detect magic headers, probe whether compression
    // pays, and handle small files cleanly.
    let mut first_len = 0usize;
    while first_len < first_buf.len() {
        let n = input.read(&mut first_buf[first_len..])?;
        if n == 0 {
            break;
        }
        first_len += n;
    }

    let total: u64 = if first_len < first_buf.len() {
        // Entire file fit in the first chunk: reuse exact ratio-checked encoder.
        let slice = &first_buf[..first_len];
        hasher.update(slice);
        if let Some(compressed) = encode_object(slice) {
            tmp.write_all(&compressed)?;
        } else {
            tmp.write_all(slice)?;
        }
        first_len as u64
    } else {
        let first = &first_buf[..first_len];
        hasher.update(first);
        let mut total = first_len as u64;
        let compress = first.starts_with(COMPRESSED_MAGIC)
            || (!is_incompressible_header(first)
                && saves_at_least(
                    probe_sample_file(file).as_deref().unwrap_or(first),
                    min_saving,
                ));
        if compress {
            tmp.write_all(COMPRESSED_MAGIC)?;
            let mut encoder = codec::Encoder::new(&mut tmp)?;
            encoder.write_all(first)?;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                hasher.update(&buf[..n]);
                encoder.write_all(&buf[..n])?;
            }
            encoder.finish()?;
        } else {
            tmp.write_all(first)?;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                hasher.update(&buf[..n]);
                tmp.write_all(&buf[..n])?;
            }
        }
        total
    };

    let hash = format_sha256(hasher.finalize());
    let dest = object_path(root, &hash).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid object hash")
    })?;
    let pin = pin_object(&hash);
    if !dest.exists() {
        fs::create_dir_all(dest.parent().unwrap())?;
        publish_object(tmp, &dest)?;
    }
    Ok((pin, total))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn new_id(time: u64, hash: &str) -> String {
    let prefix: String = hash.chars().take(8).collect();
    format!("{time:x}-{prefix}")
}

/// `thin_in_place`, for property tests.
pub fn thin(mut versions: Vec<Version>, now: u64) -> Vec<Version> {
    thin_in_place(&mut versions, now);
    versions
}

/// Thin newest first, returning just the dropped hashes for garbage collection.
fn thin_in_place(versions: &mut Vec<Version>, now: u64) -> Vec<String> {
    let mut protected = 0;
    // The bucket of the last kept version, per age band, so each bucket keeps its newest.
    let mut last_bucket: Option<(u8, u64)> = None;
    let mut removed: Vec<_> = versions
        .extract_if(.., |v| {
            let age = now.saturating_sub(v.time);
            let bucket = if age < HOUR {
                None
            } else if age < DAY {
                Some((1, v.time / (10 * MINUTE)))
            } else if age < 30 * DAY {
                Some((2, v.time / DAY))
            } else {
                Some((3, v.time / (7 * DAY)))
            };
            let pinned = v.label.is_some() || v.source != "save";
            if pinned {
                protected += 1;
            }
            let drop_save = !pinned && bucket.is_some() && bucket == last_bucket;
            if bucket.is_some() {
                last_bucket = bucket;
            }
            drop_save
        })
        .map(|v| v.hash)
        .collect();
    // As before, apply the save limit before capping unnamed outside changes.
    let save_limit = MAX_VERSIONS.saturating_sub(protected);
    let mut saves = 0;
    let mut outside = 0;
    removed.extend(
        versions
            .extract_if(.., |v| match v.source.as_str() {
                "save" if v.label.is_none() => {
                    saves += 1;
                    saves > save_limit
                }
                "outside" if v.label.is_none() => {
                    outside += 1;
                    outside > MAX_OUTSIDE_VERSIONS
                }
                _ => false,
            })
            .map(|v| v.hash),
    );
    removed
}

#[derive(Deserialize)]
struct LogHashesOnly {
    versions: Vec<VersionHashOnly>,
}

#[derive(Deserialize)]
struct VersionHashOnly {
    hash: String,
}

/// Objects no log mentions any more. Uses a stat-keyed hash cache so unchanged logs aren't re-parsed.
fn collect_garbage(root: &Path, candidates: &[String]) {
    if candidates.is_empty() {
        return;
    }
    let logs_dir = root.join("logs");
    let mut remaining: Vec<_> = candidates.iter().map(String::as_str).collect();
    let mut seen_paths = HashSet::new();
    let mut cache = LOG_HASH_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    // If a log can't be checked, keep the candidates. A missing reference could lose data.
    let Ok(entries) = fs::read_dir(&logs_dir) else {
        return;
    };
    for entry in entries {
        let Ok(entry) = entry else { return };
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if remaining.is_empty() {
            // Still prune deleted logs, without reading any more hashes.
            if cache.contains_key(&path) {
                seen_paths.insert(path);
            }
            continue;
        }
        let cur_stamp = stamp(&path);
        if let (Some(st), Some(cached)) = (cur_stamp, cache.get(&path)) {
            if cached.stamp == st {
                remaining.retain(|h| !cached.hashes.contains(*h));
                seen_paths.insert(path);
                continue;
            }
        }
        let Some(parsed) = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<LogHashesOnly>(&b).ok())
        else {
            return;
        };
        let cacheable = parsed.versions.len() <= MAX_VERSIONS;
        let hashes: HashSet<String> = parsed.versions.into_iter().map(|v| v.hash).collect();
        remaining.retain(|h| !hashes.contains(*h));
        cache.remove(&path);
        if let Some(stamp) = cur_stamp {
            if cacheable && cache.len() < MAX_CACHED_LOGS {
                cache.insert(path.clone(), CachedLogHashes { stamp, hashes });
                seen_paths.insert(path);
            }
        }
    }
    cache.retain(|k, _| !k.starts_with(&logs_dir) || seen_paths.contains(k));
    drop(cache);
    let pins = PINNED_HASHES.lock().unwrap_or_else(|e| e.into_inner());
    for hash in remaining {
        if !pins.contains_key(hash) && !held(root, hash) {
            if let Some(path) = object_path(root, hash) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn write_versions(root: &Path, log: &Log, mut removed: Vec<String>) -> std::io::Result<()> {
    write_log(root, log)?;
    if !removed.is_empty() {
        // A later save may have reverted to the same bytes.
        let kept: HashSet<_> = log.versions.iter().map(|v| v.hash.as_str()).collect();
        removed.retain(|hash| !kept.contains(hash.as_str()));
        collect_garbage(root, &removed);
    }
    Ok(())
}

/// The file on disk before Writan saves over it: the first time, so the version you opened can
/// always come back, and whenever something else changed it since Writan's last save (another
/// app, a sync service), so that change isn't lost either.
pub fn remember_original(root: &Path, file: &Path) {
    let key = file.to_string_lossy();
    let guard = lock_log(&key);
    let log = read_log(root, &key);
    if !log.versions.is_empty() && (log.disk.is_none() || log.disk == stamp(file)) {
        return;
    }
    // This runs before a first save, which waits for it: a large original is compressed only when
    // that writes much less (text, CSV), and is otherwise copied as it is.
    let _pending = PendingWrite::begin(&key, guard);
    let Ok((pin, size)) = store_file_object(root, file, MIN_SAVING_ON_SAVE) else {
        return;
    };
    let source = if log.versions.is_empty() {
        "original"
    } else {
        "outside"
    };
    // The reservation kept this log unchanged while we streamed the file.
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = add_version_hashed(root, log, pin.hash.clone(), size, source, None, file);
}

/// The file on disk as an "outside" version, for a save that must not lose it: unlike
/// `remember_original`, always, and with an error when it can't. Returns the kept bytes' digest.
pub fn keep_current(root: &Path, file: &Path) -> std::io::Result<String> {
    let key = file.to_string_lossy();
    let _pending = PendingWrite::begin(&key, lock_log(&key));
    let disk = stamp(file);
    let (pin, size) = store_file_object(root, file, MIN_SAVING_ON_SAVE)?;
    let hash = pin.hash.clone();
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut log = read_log(root, &key);
    // With history off, the save after this isn't recorded. This stamp stops matching then, so
    // the first save once it's on again keeps that one too.
    log.disk = disk;
    add_version_hashed(root, log, hash.clone(), size, "outside", None, file)?;
    // What replaces the file goes to the disk itself, so this has to be there before it: after a
    // power cut there must be the old file or its version.
    let object = object_path(root, &hash).ok_or(std::io::ErrorKind::InvalidInput)?;
    sync(&object)?;
    sync(&log_path(root, &key))?;
    Ok(hash)
}

/// Puts a file, and the names that lead to it, on the disk itself.
fn sync(file: &Path) -> std::io::Result<()> {
    // Windows syncs only what's open for writing.
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(file)?
        .sync_all()?;
    #[cfg(unix)]
    for dir in file.ancestors().skip(1).take(3) {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

// ── Holds: versions someone's unsaved edits are based on
//
// The app keeps only the edits, never the file, so putting them back after a crash needs the
// version they were made on, even when the file has changed since. A hold (`holds/<who>-<hash>`)
// keeps that version's object from the garbage collector until the edits are saved or discarded.

/// A hold nobody released lasts this long: a laptop that was lost, or wiped.
const HOLD_DAYS: u64 = 180;

fn hold_path(root: &Path, who: &str, file: &str, hash: &str) -> Option<PathBuf> {
    // `who` comes from the app: only what can be part of a file name.
    let plain =
        !who.is_empty() && who.len() <= 64 && who.bytes().all(|b| b.is_ascii_alphanumeric());
    let key = sha256_hex(file.as_bytes());
    (plain && is_valid_hash(hash)).then(|| {
        root.join("holds")
            .join(format!("{who}-{}-{hash}", &key[..16]))
    })
}

/// Whether some hold needs object `hash`. When the holds can't be read, it says yes.
fn held(root: &Path, hash: &str) -> bool {
    match fs::read_dir(root.join("holds")) {
        Ok(entries) => entries
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(hash)),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Whether anyone holds version `hash` of the file at `key`.
fn held_for(root: &Path, key: &str, hash: &str) -> bool {
    let mark = format!("-{}-{hash}", &sha256_hex(key.as_bytes())[..16]);
    fs::read_dir(root.join("holds")).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(&mark))
    })
}

/// Keeps version `hash` of `file` for `who`. False when that version is neither the file now nor
/// among its versions.
pub fn hold(root: &Path, who: &str, file: &Path, hash: &str) -> std::io::Result<bool> {
    let key = file.to_string_lossy();
    let marker = hold_path(root, who, &key, hash)
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let holds = root.join("holds");
    fs::create_dir_all(&holds)?;
    for old in fs::read_dir(&holds)?.flatten() {
        let age = old.metadata().and_then(|m| m.modified()).ok();
        if age
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|a| a.as_secs() > HOLD_DAYS * 24 * 3600)
        {
            let _ = fs::remove_file(old.path());
        }
    }
    let _pin = pin_object(hash);
    let known = object_exists(root, hash)
        && (held_for(root, &key, hash)
            || list(root, &key).iter().any(|v| v.hash == hash)
            || sha256_file(file).is_ok_and(|h| h == hash));
    if !known {
        let (pin, _) = store_file_object(root, file, MIN_SAVING_ON_SAVE)?;
        if pin.hash != hash {
            let other = pin.hash.clone();
            drop(pin);
            // Stored only to look at it.
            let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            collect_garbage(root, &[other]);
            return Ok(false);
        }
    }
    // The app counts on it from here, after a power cut too.
    let object = object_path(root, hash).ok_or(std::io::ErrorKind::InvalidInput)?;
    sync(&object)?;
    fs::write(&marker, b"")?;
    sync(&marker)?;
    Ok(true)
}

/// Lets go of `who`'s hold: its edits are saved, or discarded.
pub fn release(root: &Path, who: &str, file: &Path, hash: &str) {
    let Some(marker) = hold_path(root, who, &file.to_string_lossy(), hash) else {
        return;
    };
    if fs::remove_file(marker).is_ok() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        collect_garbage(root, &[hash.to_owned()]);
    }
}

/// Version `hash` of `file`: the file itself if it still has those bytes, or one of its versions,
/// or one held for it. `None` when it's gone.
pub fn by_hash(root: &Path, file: &Path, hash: &str) -> std::io::Result<Option<Vec<u8>>> {
    if let Ok(now) = fs::read(file) {
        if sha256_hex(&now) == hash {
            return Ok(Some(now));
        }
    }
    let key = file.to_string_lossy();
    if !held_for(root, &key, hash) && !list(root, &key).iter().any(|v| v.hash == hash) {
        return Ok(None);
    }
    match read_object(root, hash) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// A version just saved using a precomputed SHA-256 digest; `disk` is the stamp right after save.
/// `bytes` may be `None` when `files.rs` saw the object already stored on disk (avoiding a clone).
pub fn record_with_hash_opt(
    root: &Path,
    file: &Path,
    bytes: Option<&[u8]>,
    size: u64,
    hash: String,
    label: Option<String>,
    disk: Option<Stamp>,
) -> std::io::Result<()> {
    let key = file.to_string_lossy();
    let _pending = PendingWrite::begin(&key, lock_log(&key));
    let _pin = pin_object(&hash);
    if let Some(data) = bytes {
        store_object_with_hash(root, data, &hash)?;
    } else if !object_exists(root, &hash) {
        // Rare race where the object was GC'd between pre-check and worker execution: stream from disk.
        let (disk_pin, _) = store_file_object(root, file, MIN_SAVING)?;
        if disk_pin.hash != hash {
            return Ok(());
        }
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut log = read_log(root, &key);
    log.disk = disk;
    add_version_hashed(root, log, hash, size, "save", label, file)
}

#[cfg(test)]
pub fn record_with_hash(
    root: &Path,
    file: &Path,
    bytes: &[u8],
    hash: String,
    label: Option<String>,
    disk: Option<Stamp>,
) -> std::io::Result<()> {
    record_with_hash_opt(
        root,
        file,
        Some(bytes),
        bytes.len() as u64,
        hash,
        label,
        disk,
    )
}

#[cfg(test)]
pub fn record(
    root: &Path,
    file: &Path,
    bytes: &[u8],
    label: Option<String>,
    disk: Option<Stamp>,
) -> std::io::Result<()> {
    let hash = sha256_hex(bytes);
    record_with_hash(root, file, bytes, hash, label, disk)
}

fn add_version_hashed(
    root: &Path,
    mut log: Log,
    hash: String,
    size: u64,
    source: &str,
    label: Option<String>,
    file: &Path,
) -> std::io::Result<()> {
    let time = now_ms();
    if let Some(latest) = log.versions.first_mut() {
        if latest.hash == hash {
            // The same bytes again: only a new name, if one came with it.
            if label.is_some() {
                latest.label = label;
            }
            return write_log(root, &log);
        }
    }
    let version = Version {
        id: new_id(time, &hash),
        hash,
        time,
        size,
        label,
        source: source.into(),
    };
    log.path = file.to_string_lossy().into_owned();
    log.versions.insert(0, version);
    let removed = thin_in_place(&mut log.versions, time);
    write_versions(root, &log, removed)
}

/// A file's versions, newest first.
pub fn list(root: &Path, path: &str) -> Vec<Version> {
    let _guard = lock_log(path);
    read_log(root, path).versions
}

/// One version's bytes.
pub fn read(root: &Path, path: &str, id: &str) -> Result<Vec<u8>, String> {
    let version = list(root, path)
        .into_iter()
        .find(|v| v.id == id)
        .ok_or("That version is gone.")?;
    read_object(root, &version.hash).map_err(|e| format!("Couldn’t read that version: {e}"))
}

/// Name a version (or clear its name with `None`). Named versions are never thinned out.
pub fn label(root: &Path, path: &str, id: &str, label: Option<String>) -> Result<(), String> {
    let _guard = lock_log(path);
    let mut log = read_log(root, path);
    let version = log
        .versions
        .iter_mut()
        .find(|v| v.id == id)
        .ok_or("That version is gone.")?;
    version.label = label
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty());
    write_log(root, &log).map_err(|e| e.to_string())
}

pub fn delete(root: &Path, path: &str, id: &str) -> Result<(), String> {
    let _guard = lock_log(path);
    let mut log = read_log(root, path);
    let removed = log
        .versions
        .extract_if(.., |v| v.id == id)
        .map(|v| v.hash)
        .collect();
    write_versions(root, &log, removed).map_err(|e| e.to_string())
}

/// How much space every file's history takes, in bytes.
pub fn usage(root: &Path) -> u64 {
    fs::read_dir(root)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => usage(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

/// Forget every version of every file.
pub fn clear_history(root: &Path) -> Result<(), String> {
    let active = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = WRITE_DONE
        .wait_while(active, |paths| !paths.is_empty())
        .unwrap_or_else(|e| e.into_inner());
    let logs_dir = root.join("logs");
    LOG_HASH_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|k, _| !k.starts_with(&logs_dir));
    match fs::remove_dir_all(root) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        pub(super) static ON_PROBE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    }

    fn v(time: u64, label: Option<&str>) -> Version {
        Version {
            id: format!("{time}"),
            hash: format!("{time:064}"),
            time,
            size: 1,
            label: label.map(String::from),
            source: "save".into(),
        }
    }

    #[test]
    fn thins_older_versions() {
        let now = 100 * DAY;
        // Every minute for two hours, newest first.
        let versions: Vec<Version> = (0..120).map(|m| v(now - m * MINUTE, None)).collect();
        let kept = thin(versions, now);
        // The last hour's 60 stay; the hour before keeps one per 10 minutes (6 or 7 buckets).
        let older = kept.iter().filter(|x| now - x.time >= HOUR).count();
        assert_eq!(kept.iter().filter(|x| now - x.time < HOUR).count(), 60);
        assert!((6..=7).contains(&older), "kept {older}");
    }

    #[test]
    fn keeps_named_versions() {
        let now = 100 * DAY;
        let versions = vec![
            v(now - 2 * DAY, None),
            v(now - 2 * DAY - MINUTE, Some("Draft 1")),
            v(now - 2 * DAY - 2 * MINUTE, None),
        ];
        let kept = thin(versions, now);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().any(|x| x.label.as_deref() == Some("Draft 1")));
    }

    #[test]
    fn records_dedupes_and_restores() {
        let root = std::env::temp_dir().join(format!("workspace-history-{}", std::process::id()));
        let file = root.join("notes.md");
        fs::create_dir_all(&root).unwrap();
        fs::write(&file, b"first").unwrap();
        remember_original(&root, &file);
        record(&root, &file, b"second", None, None).unwrap();
        record(&root, &file, b"second", Some("Named".into()), None).unwrap();
        let log = read_log(&root, &file.to_string_lossy());
        assert_eq!(log.versions.len(), 2);
        assert_eq!(log.versions[0].label.as_deref(), Some("Named"));
        assert_eq!(log.versions[1].source, "original");
        assert_eq!(
            fs::read(object_path(&root, &log.versions[1].hash).unwrap()).unwrap(),
            b"first"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn originals_compress_before_a_save_only_when_that_halves_them() {
        let root =
            std::env::temp_dir().join(format!("workspace-history-original-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // A CSV shrinks by far more than half; a file of alternating compressed and plain
        // kilobytes shrinks by less than half.
        let csv = b"2026-12-07,4021,ACME,\"Widget, large\",19.99\n".repeat(20_000);
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut mixed = Vec::new();
        while mixed.len() < 3 * PROBE_BYTES {
            for _ in 0..128 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                mixed.extend_from_slice(&state.to_le_bytes());
            }
            mixed.extend_from_slice(&b"plain text ".repeat(94)[..1024]);
        }
        for (name, bytes, compressed) in [("data.csv", &csv, true), ("mixed.bin", &mixed, false)] {
            let file = root.join(name);
            fs::write(&file, bytes).unwrap();
            remember_original(&root, &file);
            let hash = read_log(&root, &file.to_string_lossy()).versions[0]
                .hash
                .clone();
            let on_disk = fs::read(object_path(&root, &hash).unwrap()).unwrap();
            assert_eq!(on_disk.starts_with(COMPRESSED_MAGIC), compressed, "{name}");
            assert_eq!(&read_object(&root, &hash).unwrap(), bytes);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_a_change_made_outside_before_saving_over_it() {
        let root =
            std::env::temp_dir().join(format!("workspace-history-outside-{}", std::process::id()));
        let file = root.join("notes.md");
        fs::create_dir_all(&root).unwrap();
        fs::write(&file, b"first").unwrap();
        remember_original(&root, &file);
        fs::write(&file, b"mine").unwrap();
        record(&root, &file, b"mine", None, stamp(&file)).unwrap();
        // Saving again with nothing changed outside adds nothing.
        remember_original(&root, &file);
        assert_eq!(read_log(&root, &file.to_string_lossy()).versions.len(), 2);
        // Another app rewrites it; the next save keeps that version first.
        fs::write(&file, b"theirs, longer").unwrap();
        remember_original(&root, &file);
        let log = read_log(&root, &file.to_string_lossy());
        assert_eq!(log.versions.len(), 3);
        assert_eq!(log.versions[0].source, "outside");
        assert_eq!(
            fs::read(object_path(&root, &log.versions[0].hash).unwrap()).unwrap(),
            b"theirs, longer"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keep_current_always_keeps_the_file_or_fails() {
        let dir = tempfile::tempdir().unwrap();
        let root = &dir.path().join("history");
        let file = dir.path().join("notes.md");
        let versions = || list(root, &file.to_string_lossy());
        assert!(keep_current(root, &file).is_err(), "no file to keep");

        // No log yet, then one without a stamp, which `remember_original` skips.
        fs::write(&file, b"theirs").unwrap();
        assert_eq!(keep_current(root, &file).unwrap(), sha256_hex(b"theirs"));
        assert_eq!(versions()[0].source, "outside");
        record(root, &file, b"mine", None, None).unwrap();
        fs::write(&file, b"theirs again").unwrap();
        let kept = keep_current(root, &file).unwrap();
        assert_eq!(versions().len(), 3);
        assert_eq!(
            (versions()[0].source.as_str(), &versions()[0].hash),
            ("outside", &kept)
        );
        assert_eq!(read_object(root, &kept).unwrap(), b"theirs again");

        // The same bytes again are already kept.
        keep_current(root, &file).unwrap();
        assert_eq!(versions().len(), 3);

        // A save history didn't record is kept by the next one it does.
        fs::write(&file, b"saved with history off").unwrap();
        remember_original(root, &file);
        assert_eq!(versions()[0].hash, sha256_hex(b"saved with history off"));
    }

    #[test]
    fn keep_current_fails_when_history_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        fs::write(&file, b"theirs").unwrap();
        // A file where the folder of objects, then of logs, should be.
        for part in ["objects", "logs"] {
            let root = dir.path().join(part);
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join(part), b"").unwrap();
            assert!(keep_current(&root, &file).is_err(), "{part}");
        }
        assert!(!LOCK
            .lock()
            .unwrap()
            .contains(file.to_string_lossy().as_ref()));
    }

    #[test]
    fn large_objects_compress_only_when_a_probe_says_it_pays() {
        let root =
            std::env::temp_dir().join(format!("workspace-history-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // A PDF whose streams are already compressed: random bytes after the header.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut packed = b"%PDF-1.7\n".to_vec();
        while packed.len() < 3 * PROBE_BYTES {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            packed.extend_from_slice(&state.to_le_bytes());
        }
        // A PDF with uncompressed content streams.
        let plain = b"%PDF-1.4\nBT /F1 12 Tf 72 712 Td (Plain text stream) Tj ET\n".repeat(20_000);
        assert!(plain.len() > PROBE_BYTES);
        // A compressed cover image filling the first PROBE_BYTES, then a long uncompressed report.
        let mut covered = packed[..PROBE_BYTES + 1024].to_vec();
        covered.extend_from_slice(&plain[..plain.len() / 2].repeat(4));

        // A scan: compressed pages, then a plain-text cross-reference table at the end.
        let mut scanned = packed.clone();
        scanned.extend_from_slice(&b"0000012345 00000 n \n".repeat(3_000));

        for (name, bytes, compressed) in [
            ("packed.pdf", &packed, false),
            ("plain.pdf", &plain, true),
            ("covered.pdf", &covered, true),
            ("scanned.pdf", &scanned, false),
        ] {
            // Saved bytes (the history thread's path).
            let file = root.join(name);
            record(&root, &file, bytes, None, None).unwrap();
            let hash = read_log(&root, &file.to_string_lossy()).versions[0]
                .hash
                .clone();
            let on_disk = fs::read(object_path(&root, &hash).unwrap()).unwrap();
            assert_eq!(on_disk.starts_with(COMPRESSED_MAGIC), compressed, "{name}");
            assert_eq!(&read_object(&root, &hash).unwrap(), bytes);

            // The file as found on disk (the streaming path `remember_original` uses).
            let other = root.join("streamed");
            fs::create_dir_all(&other).unwrap();
            let original = other.join(name);
            fs::write(&original, bytes).unwrap();
            let streamed_root = other.join("history");
            let (pin, size) = store_file_object(&streamed_root, &original, MIN_SAVING).unwrap();
            assert_eq!(size, bytes.len() as u64);
            let streamed = fs::read(object_path(&streamed_root, &pin.hash).unwrap()).unwrap();
            assert_eq!(
                streamed.starts_with(COMPRESSED_MAGIC),
                compressed,
                "{name} streamed"
            );
            assert_eq!(&read_object(&streamed_root, &pin.hash).unwrap(), bytes);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn compresses_text_skips_incompressible_and_round_trips_magic() {
        let root =
            std::env::temp_dir().join(format!("workspace-history-zstd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // 1. Compressible Markdown (> 256 bytes) shrinks significantly and round-trips losslessly.
        let md_file = root.join("guide.md");
        let md_bytes = "# Architecture Guide\n\nThis section repeats structured markdown content for compression.\n"
            .repeat(200)
            .into_bytes();
        record(&root, &md_file, &md_bytes, None, None).unwrap();
        let md_log = read_log(&root, &md_file.to_string_lossy());
        let md_hash = &md_log.versions[0].hash;
        let md_raw_on_disk = fs::read(object_path(&root, md_hash).unwrap()).unwrap();
        assert!(md_raw_on_disk.starts_with(COMPRESSED_MAGIC));
        assert!(
            md_raw_on_disk.len() * 4 < md_bytes.len(),
            "expected >4x compression, got {} -> {}",
            md_bytes.len(),
            md_raw_on_disk.len()
        );
        assert_eq!(read_object(&root, md_hash).unwrap(), md_bytes);

        // 2. Already-compressed ZIP/OOXML payload skips compression and stores raw.
        let docx_file = root.join("doc.docx");
        let mut docx_bytes = b"PK\x03\x04".to_vec();
        docx_bytes.extend(vec![0xAAu8; 4096]);
        record(&root, &docx_file, &docx_bytes, None, None).unwrap();
        let docx_log = read_log(&root, &docx_file.to_string_lossy());
        let docx_hash = &docx_log.versions[0].hash;
        let docx_on_disk = fs::read(object_path(&root, docx_hash).unwrap()).unwrap();
        assert!(!docx_on_disk.starts_with(COMPRESSED_MAGIC));
        assert_eq!(docx_on_disk, docx_bytes);
        assert_eq!(read_object(&root, docx_hash).unwrap(), docx_bytes);

        // 3. Adversarial payload starting with literal COMPRESSED_MAGIC round-trips losslessly.
        let magic_file = root.join("magic.bin");
        let magic_bytes = [&COMPRESSED_MAGIC[..], b"not-actually-compressed"].concat();
        record(&root, &magic_file, &magic_bytes, None, None).unwrap();
        let magic_log = read_log(&root, &magic_file.to_string_lossy());
        let magic_hash = &magic_log.versions[0].hash;
        assert_eq!(read_object(&root, magic_hash).unwrap(), magic_bytes);

        // 4. Legacy uncompressed objects (including one starting with COMPRESSED_MAGIC) read transparently.
        let legacy_bytes = b"legacy uncompressed text payload ".repeat(40);
        let legacy_hash = sha256_hex(&legacy_bytes);
        let legacy_path = object_path(&root, &legacy_hash).unwrap();
        fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
        fs::write(&legacy_path, &legacy_bytes).unwrap();
        assert_eq!(read_object(&root, &legacy_hash).unwrap(), legacy_bytes);

        let legacy_magic_bytes = b"WRHISTZ1legacy-raw-payload".to_vec();
        let legacy_magic_hash = sha256_hex(&legacy_magic_bytes);
        let legacy_magic_path = object_path(&root, &legacy_magic_hash).unwrap();
        fs::create_dir_all(legacy_magic_path.parent().unwrap()).unwrap();
        fs::write(&legacy_magic_path, &legacy_magic_bytes).unwrap();
        assert_eq!(
            read_object(&root, &legacy_magic_hash).unwrap(),
            legacy_magic_bytes
        );

        // 5. Streaming remember_original on a >64 KB text file compresses and round-trips.
        let big_file = root.join("big.txt");
        let big_bytes = "Line of plain text with repeating structure 0123456789\n"
            .repeat(2000)
            .into_bytes();
        fs::write(&big_file, &big_bytes).unwrap();
        remember_original(&root, &big_file);
        let big_log = read_log(&root, &big_file.to_string_lossy());
        let big_hash = &big_log.versions[0].hash;
        let big_on_disk = fs::read(object_path(&root, big_hash).unwrap()).unwrap();
        assert!(big_on_disk.starts_with(COMPRESSED_MAGIC));
        assert!(big_on_disk.len() * 4 < big_bytes.len());
        assert_eq!(read_object(&root, big_hash).unwrap(), big_bytes);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failed_writes_release_the_log_and_pin_before_retry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("missing");
        let hash = sha256_hex(b"retry");
        remember_original(root, &file);
        assert!(record_with_hash_opt(root, &file, None, 5, hash.clone(), None, None).is_err());
        assert!(!LOCK
            .lock()
            .unwrap()
            .contains(file.to_string_lossy().as_ref()));
        assert!(!PINNED_HASHES.lock().unwrap().contains_key(&hash));

        fs::write(&file, b"retry").unwrap();
        record_with_hash_opt(root, &file, None, 5, hash.clone(), None, stamp(&file)).unwrap();
        assert_eq!(list(root, &file.to_string_lossy())[0].hash, hash);
        assert_eq!(read_object(root, &hash).unwrap(), b"retry");
    }

    #[test]
    fn gc_prunes_deleted_logs_and_checks_uncached_logs_at_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let logs = root.join("logs");
        fs::create_dir(&logs).unwrap();
        for i in 0..=MAX_CACHED_LOGS {
            fs::write(logs.join(format!("{i}.json")), br#"{"versions":[]}"#).unwrap();
        }
        let _guard = LOCK.lock().unwrap();
        let missing = sha256_hex(b"missing");
        collect_garbage(root, std::slice::from_ref(&missing));
        let stale = {
            let cache = LOG_HASH_CACHE.lock().unwrap();
            assert_eq!(cache.len(), MAX_CACHED_LOGS);
            cache.keys().find(|p| p.starts_with(&logs)).unwrap().clone()
        };
        fs::remove_file(&stale).unwrap();

        let bytes = b"only the oversized log references this";
        let hash = sha256_hex(bytes);
        store_object_with_hash(root, bytes, &hash).unwrap();
        let mut versions: Vec<_> = (0..=MAX_VERSIONS)
            .map(|i| v(i as u64, Some("named")))
            .collect();
        versions[0].hash = hash.clone();
        let path = log_path(root, "large");
        write_log(
            root,
            &Log {
                path: "large".into(),
                versions,
                disk: None,
            },
        )
        .unwrap();
        collect_garbage(root, &[hash.clone(), missing]);
        assert!(object_exists(root, &hash));
        {
            let cache = LOG_HASH_CACHE.lock().unwrap();
            assert!(!cache.contains_key(&stale));
            assert!(!cache.contains_key(&path));
            assert!(cache.len() <= MAX_CACHED_LOGS);
        }
        fs::remove_dir_all(&logs).unwrap();
        fs::create_dir(&logs).unwrap();
        collect_garbage(root, std::slice::from_ref(&hash));
        assert!(!object_exists(root, &hash));
        assert!(!LOG_HASH_CACHE
            .lock()
            .unwrap()
            .keys()
            .any(|p| p.starts_with(&logs)));
    }

    #[test]
    fn other_logs_can_be_read_during_compression_and_gc_cannot_delete_pending_objects() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        for original in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let file = root.join("large.csv");
            let other = root.join("other");
            record(root, &other, b"other", None, None).unwrap();
            let bytes = b"invoice,2026,paid\n".repeat(60_000);
            fs::write(&file, &bytes).unwrap();
            let hash = sha256_hex(&bytes);
            let key = file.to_string_lossy();
            let (started, ready) = mpsc::channel();
            let (resume, paused) = mpsc::channel();
            let timeout = Duration::from_secs(10);
            std::thread::scope(|scope| {
                let writer = scope.spawn(|| {
                    ON_PROBE.set(Some(Box::new(move || {
                        started.send(()).unwrap();
                        paused.recv_timeout(timeout).unwrap();
                    })));
                    if original {
                        remember_original(root, &file);
                    } else {
                        record(root, &file, &bytes, None, stamp(&file)).unwrap();
                    }
                });
                ready.recv_timeout(timeout).unwrap();
                assert_eq!(list(root, &other.to_string_lossy()).len(), 1);
                let reader = scope.spawn(|| list(root, &key));
                // Hold the commit lock to force GC between object publication and log update.
                let active = LOCK.lock().unwrap();
                assert!(active.contains(key.as_ref()));
                resume.send(()).unwrap();
                let start = Instant::now();
                while !object_exists(root, &hash) {
                    assert!(start.elapsed() < timeout);
                    std::thread::yield_now();
                }
                collect_garbage(root, std::slice::from_ref(&hash));
                assert_eq!(read_object(root, &hash).unwrap(), bytes);
                drop(active);
                writer.join().unwrap();
                let versions = reader.join().unwrap();
                assert_eq!(versions.len(), 1);
                assert_eq!(
                    versions[0].source,
                    if original { "original" } else { "save" }
                );
            });
        }
    }

    #[test]
    fn clearing_history_waits_for_a_writer_in_compression() {
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("history");
        let file = dir.path().join("large.csv");
        record(&root, &file, b"first", None, None).unwrap();

        let timeout = Duration::from_secs(10);
        let (started, ready) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let (clearing, entered) = mpsc::channel();
        let (completed, done) = mpsc::channel();
        std::thread::scope(|scope| {
            let writer = scope.spawn(|| {
                ON_PROBE.set(Some(Box::new(move || {
                    started.send(()).unwrap();
                    paused.recv_timeout(timeout).unwrap();
                })));
                let bytes = b"invoice,2026,paid\n".repeat(60_000);
                record(&root, &file, &bytes, None, None).unwrap();
            });
            ready.recv_timeout(timeout).unwrap();
            scope.spawn(|| {
                clearing.send(()).unwrap();
                clear_history(&root).unwrap();
                completed.send(()).unwrap();
            });
            entered.recv_timeout(timeout).unwrap();
            assert_eq!(
                done.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            assert!(log_path(&root, &file.to_string_lossy()).exists());
            resume.send(()).unwrap();
            writer.join().unwrap();
            done.recv_timeout(timeout).unwrap();
        });
        assert!(!root.exists(), "the writer recreated history after clear");
        record(&root, &file, b"fresh", None, None).unwrap();
        let versions = list(&root, &file.to_string_lossy());
        assert_eq!(versions.len(), 1);
        assert_eq!(read_object(&root, &versions[0].hash).unwrap(), b"fresh");
    }

    #[test]
    fn concurrent_saves_share_complete_objects_and_keep_every_version() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let files = [root.join("a"), root.join("b")];
        let data: Vec<_> = (0..12)
            .map(|i| format!("row,{i},example\n").repeat(24_000))
            .collect();
        let hashes: Vec<_> = data.iter().map(|s| sha256_hex(s.as_bytes())).collect();
        let start = std::sync::Barrier::new(5);
        for file in &files {
            fs::write(file, b"initial").unwrap();
            remember_original(root, file);
        }
        std::thread::scope(|scope| {
            for file in &files {
                for part in data.chunks(6) {
                    let start = &start;
                    scope.spawn(move || {
                        start.wait();
                        for text in part {
                            record(root, file, text.as_bytes(), None, None).unwrap();
                        }
                    });
                }
            }
            start.wait();
            for file in files.iter().cycle().take(24) {
                remember_original(root, file);
                let versions = list(root, &file.to_string_lossy());
                let _guard = LOCK.lock().unwrap();
                collect_garbage(root, &hashes);
                assert!(versions.iter().all(|v| object_exists(root, &v.hash)));
            }
        });
        for file in &files {
            let versions = list(root, &file.to_string_lossy());
            assert_eq!(versions.len(), data.len() + 1);
            assert_eq!(versions.last().unwrap().source, "original");
            for (hash, text) in hashes.iter().zip(&data) {
                assert!(versions.iter().any(|v| v.hash == *hash));
                assert_eq!(read_object(root, hash).unwrap(), text.as_bytes());
            }
        }
        let objects = fs::read_dir(root.join("objects"))
            .unwrap()
            .map(|entry| fs::read_dir(entry.unwrap().path()).unwrap().count())
            .sum::<usize>();
        assert_eq!(objects, data.len() + 1);
    }

    // Run in isolation with --release --ignored --nocapture. Time native history work
    // after the save path has computed the digest. Include lock waits in each sample.
    #[test]
    #[ignore = "native history benchmark"]
    fn bench_concurrent_history() {
        use std::sync::Barrier;
        use std::time::{Duration, Instant};

        fn median(samples: &mut [Duration]) -> Duration {
            samples.sort_unstable();
            samples[samples.len() / 2]
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Only the log metadata is read during collection.
        for i in 0..500 {
            let log = Log {
                path: format!("note-{i}"),
                versions: (0..50).map(|j| v(i * 50 + j, None)).collect(),
                disk: None,
            };
            write_log(root, &log).unwrap();
        }
        let orphan = sha256_hex(b"orphan");
        collect_garbage(root, std::slice::from_ref(&orphan));

        let mut saves = Vec::new();
        let mut notes = Vec::new();
        let mut lists = Vec::new();
        let mut collections = Vec::new();
        let mut csv = b"invoice,2026,paid\n".repeat(600_000);
        let mut note = b"Notes for today\n".repeat(256);
        for round in 0..51 {
            note[0] = round;
            let note_hash = sha256_hex(&note);
            csv[0] = round;
            let hash = sha256_hex(&csv);
            store_object_with_hash(root, b"orphan", &orphan).unwrap();
            let start = Barrier::new(4);
            std::thread::scope(|scope| {
                let writer = scope.spawn(|| {
                    start.wait();
                    let t = Instant::now();
                    record_with_hash(root, Path::new("large.csv"), &csv, hash, None, None).unwrap();
                    t.elapsed()
                });
                let note_writer = scope.spawn(|| {
                    start.wait();
                    let t = Instant::now();
                    record_with_hash(root, Path::new("short.md"), &note, note_hash, None, None)
                        .unwrap();
                    t.elapsed()
                });
                let gc = scope.spawn(|| {
                    start.wait();
                    let t = Instant::now();
                    let _guard = LOCK.lock().unwrap();
                    collect_garbage(root, std::slice::from_ref(&orphan));
                    t.elapsed()
                });
                start.wait();
                let t = Instant::now();
                let versions = list(root, "note-0");
                lists.push(t.elapsed());
                assert_eq!(versions.len(), 50);
                saves.push(writer.join().unwrap());
                notes.push(note_writer.join().unwrap());
                collections.push(gc.join().unwrap());
            });
            assert!(!object_exists(root, &orphan));
        }
        assert_eq!(list(root, "large.csv").len(), saves.len());
        assert_eq!(list(root, "short.md").len(), notes.len());
        println!(
            "51 concurrent trials, median CSV save {:?}, note save {:?}, list {:?}, GC {:?}",
            median(&mut saves),
            median(&mut notes),
            median(&mut lists),
            median(&mut collections)
        );
    }

    fn delete_all(root: &Path, file: &Path) {
        let key = file.to_string_lossy();
        let _guard = lock_log(&key);
        let mut log = read_log(root, &key);
        let removed = log.versions.drain(..).map(|v| v.hash).collect();
        write_versions(root, &log, removed).unwrap();
    }

    #[test]
    fn garbage_collection_respects_shared_objects_with_cache() {
        let root =
            std::env::temp_dir().join(format!("workspace-history-gc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let file_a = root.join("a.md");
        let file_b = root.join("b.md");
        let shared = b"shared content between a and b\n".repeat(40);
        let only_a = b"unique content only in a\n".repeat(40);

        record(&root, &file_a, &shared, None, None).unwrap();
        record(&root, &file_b, &shared, None, None).unwrap();
        record(&root, &file_a, &only_a, None, None).unwrap();

        let shared_hash = sha256_hex(&shared);
        let only_a_hash = sha256_hex(&only_a);

        // Delete all versions of file_a: only_a must be GC'd, shared must survive for file_b.
        delete_all(&root, &file_a);
        assert!(!object_exists(&root, &only_a_hash));
        assert!(object_exists(&root, &shared_hash));

        // Pinning keeps an object alive across GC even after the last log drops it.
        let pin = try_pin_existing_object(&root, &shared_hash).expect("shared object should pin");
        delete_all(&root, &file_b);
        assert!(object_exists(&root, &shared_hash));
        drop(pin);

        // Once unpinned, a subsequent GC reclaims it.
        let _guard = LOCK.lock().unwrap();
        collect_garbage(&root, std::slice::from_ref(&shared_hash));
        assert!(!object_exists(&root, &shared_hash));

        fs::remove_dir_all(&root).unwrap();
    }
}
