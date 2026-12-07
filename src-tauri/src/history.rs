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
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, Runtime};

/// Logs are read, changed and written back under this lock, so two saves can't lose a version.
static LOCK: Mutex<()> = Mutex::new(());

/// Per-log-file cache of referenced object hashes keyed by `(size, modified)` stamp so GC avoids
/// re-reading and re-parsing unchanged log files on every save/delete.
struct CachedLogHashes {
    stamp: Stamp,
    hashes: HashSet<String>,
}

static LOG_HASH_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedLogHashes>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Each file's stamp right after Writan last wrote it, until the history thread records that
/// save. The history thread compresses outside `LOCK`, so the next save's `remember_original` can
/// run before the log has the new stamp: this tells it the file on disk is Writan's own write.
static WRITTEN: LazyLock<Mutex<HashMap<String, Stamp>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Notes that Writan just wrote `file` (stamp `disk`), before its history job is queued.
pub fn note_written(file: &Path, disk: Option<Stamp>) {
    if let Some(disk) = disk {
        let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        written.insert(file.to_string_lossy().into_owned(), disk);
    }
}

/// Reference-counted pins held by queued background `HistoryJob`s that skipped cloning bytes
/// because the object already existed on disk. GC checks them under the same lock it deletes in.
static PINNED_HASHES: LazyLock<Mutex<HashMap<String, usize>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// RAII guard preventing `collect_garbage` from removing an object referenced by a queued job.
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

/// If `hash` is already stored, pins it against GC until dropped.
///
/// Runs on every save, so it doesn't take `LOCK` (held while the history thread compresses and
/// collects garbage). The pin goes in first: `collect_garbage` checks pins and deletes under the
/// `PINNED_HASHES` lock, so an object that still exists after pinning stays until the pin drops.
pub fn try_pin_existing_object(root: &Path, hash: &str) -> Option<ObjectPin> {
    {
        let mut pins = PINNED_HASHES.lock().unwrap_or_else(|e| e.into_inner());
        *pins.entry(hash.to_string()).or_insert(0) += 1;
    }
    let pin = ObjectPin {
        hash: hash.to_string(),
    };
    object_exists(root, hash).then_some(pin)
}

/// Magic prefix identifying zstd-compressed objects in `history/objects/`.
/// Legacy objects without this prefix are read raw; raw payloads starting with this prefix are
/// always wrapped so round-trips are lossless for every byte sequence.
const COMPRESSED_MAGIC: &[u8; 8] = b"WRHISTZ1";
const MIN_COMPRESS_BYTES: usize = 256;
const ZSTD_LEVEL: i32 = 3;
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

/// Whether zstd shrinks `sample` by at least 8%.
fn worth_compressing(sample: &[u8]) -> bool {
    saves_at_least(sample, MIN_SAVING)
}

/// Whether zstd shrinks `sample` by at least `percent`.
fn saves_at_least(sample: &[u8], percent: usize) -> bool {
    zstd::stream::encode_all(sample, ZSTD_LEVEL)
        .is_ok_and(|out| out.len() < sample.len().saturating_mul(100 - percent) / 100)
}

pub(crate) const MAX_VERSIONS: usize = 300;
/// Maximum unnamed `"outside"` versions kept per document so external sync tools cannot grow
/// version history unboundedly (while `"original"` and user-labeled versions always stay).
pub(crate) const MAX_OUTSIDE_VERSIONS: usize = 30;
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

fn root<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("history"))
}

fn format_sha256(digest: impl AsRef<[u8]>) -> String {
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

pub(crate) fn object_path(root: &Path, hash: &str) -> Option<PathBuf> {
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
    let mut encoder = zstd::stream::write::Encoder::new(&mut out, ZSTD_LEVEL).ok()?;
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
        zstd::stream::decode_all(&raw[COMPRESSED_MAGIC.len()..])
    } else {
        Ok(raw)
    }
}

pub(crate) fn read_object(root: &Path, hash: &str) -> std::io::Result<Vec<u8>> {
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

/// Stores `bytes` under `hash` unless it's there. `encoded` is `encode_object(bytes)` when the
/// caller already ran it outside `LOCK`.
fn store_object_with_hash(
    root: &Path,
    bytes: &[u8],
    hash: &str,
    encoded: Option<Option<Vec<u8>>>,
) -> std::io::Result<()> {
    let path = object_path(root, hash).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid object hash")
    })?;
    if !path.exists() {
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension("tmp");
        let encoded = encoded.unwrap_or_else(|| encode_object(bytes));
        fs::write(&tmp, encoded.as_deref().unwrap_or(bytes))?;
        fs::rename(tmp, &path)?;
    }
    Ok(())
}

/// Streams `file` directly into content-addressed storage without buffering the full file in RAM.
/// A file over `PROBE_BYTES` is zstd-compressed when its probe saves at least `min_saving`
/// percent; smaller files whenever compressing saves 8%.
fn store_file_object(
    root: &Path,
    file: &Path,
    min_saving: usize,
) -> std::io::Result<(String, u64)> {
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
            let mut encoder = zstd::stream::write::Encoder::new(&mut tmp, ZSTD_LEVEL)?;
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
    if !dest.exists() {
        fs::create_dir_all(dest.parent().unwrap())?;
        if let Err(e) = tmp.persist_noclobber(&dest) {
            if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.error);
            }
        }
    }
    Ok((hash, total))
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

/// Which versions to keep (newest first in, newest first out): see the module comment.
pub(crate) fn thin(versions: Vec<Version>, now: u64) -> Vec<Version> {
    let mut kept: Vec<Version> = Vec::new();
    // The bucket of the last kept version, per age band, so each bucket keeps its newest.
    let mut last_bucket: Option<(u8, u64)> = None;
    for v in versions {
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
        let keep =
            v.label.is_some() || v.source != "save" || bucket.is_none() || bucket != last_bucket;
        if keep {
            if bucket.is_some() {
                last_bucket = bucket;
            }
            kept.push(v);
        }
    }
    // Over the limit, the oldest unnamed saves go first; then oldest unnamed outside changes
    // beyond MAX_OUTSIDE_VERSIONS. Originals and user-labeled versions always stay.
    while kept.len() > MAX_VERSIONS {
        match kept
            .iter()
            .rposition(|v| v.label.is_none() && v.source == "save")
        {
            Some(i) => {
                kept.remove(i);
            }
            None => break,
        }
    }
    let mut unnamed_outside = kept
        .iter()
        .filter(|v| v.label.is_none() && v.source == "outside")
        .count();
    while unnamed_outside > MAX_OUTSIDE_VERSIONS {
        let Some(i) = kept
            .iter()
            .rposition(|v| v.label.is_none() && v.source == "outside")
        else {
            break;
        };
        kept.remove(i);
        unnamed_outside -= 1;
    }
    kept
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
    let mut used = HashSet::new();
    let mut seen_paths = HashSet::new();
    let mut cache = LOG_HASH_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(entries) = fs::read_dir(&logs_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            seen_paths.insert(path.clone());
            let cur_stamp = stamp(&path);
            if let (Some(st), Some(cached)) = (cur_stamp, cache.get(&path)) {
                if cached.stamp == st {
                    used.extend(cached.hashes.iter().cloned());
                    continue;
                }
            }
            if let Some(parsed) = fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<LogHashesOnly>(&b).ok())
            {
                let hashes: HashSet<String> = parsed.versions.into_iter().map(|v| v.hash).collect();
                used.extend(hashes.iter().cloned());
                if let Some(st) = cur_stamp {
                    cache.insert(path, CachedLogHashes { stamp: st, hashes });
                }
            }
        }
    }
    cache.retain(|k, _| !k.starts_with(&logs_dir) || seen_paths.contains(k));
    drop(cache);
    let pins = PINNED_HASHES.lock().unwrap_or_else(|e| e.into_inner());
    for hash in candidates {
        if !used.contains(hash) && !pins.contains_key(hash) {
            if let Some(path) = object_path(root, hash) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn replace_versions(root: &Path, mut log: Log, versions: Vec<Version>) -> std::io::Result<()> {
    let removed: Vec<String> = log
        .versions
        .iter()
        .filter(|v| !versions.iter().any(|k| k.hash == v.hash))
        .map(|v| v.hash.clone())
        .collect();
    log.versions = versions;
    write_log(root, &log)?;
    collect_garbage(root, &removed);
    Ok(())
}

/// The file on disk before Writan saves over it: the first time, so the version you opened can
/// always come back, and whenever something else changed it since Writan's last save (another
/// app, a sync service), so that change isn't lost either.
pub fn remember_original(root: &Path, file: &Path) {
    let key = file.to_string_lossy();
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let log = read_log(root, &key);
    let current = stamp(file);
    // Writan's own last write, whose history job hasn't recorded it yet.
    let ours = current.is_some() && {
        let written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        written.get(key.as_ref()) == current.as_ref()
    };
    if ours || !log.versions.is_empty() && (log.disk.is_none() || log.disk == current) {
        return;
    }
    // This runs before a first save, which waits for it: a large original is compressed only when
    // that writes much less (text, CSV), and is otherwise copied as it is.
    let Ok((hash, size)) = store_file_object(root, file, MIN_SAVING_ON_SAVE) else {
        return;
    };
    let source = if log.versions.is_empty() {
        "original"
    } else {
        "outside"
    };
    let _ = add_version_hashed(root, log, hash, size, source, None, file);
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
    // Compress before taking `LOCK`: saves and history commands wait on it, and a large file
    // takes tens of milliseconds. Skipped when the object is already stored.
    let encoded = bytes
        .filter(|_| !object_exists(root, &hash))
        .map(encode_object);
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut log = read_log(root, &key);
    log.disk = disk;
    if let Some(data) = bytes {
        store_object_with_hash(root, data, &hash, encoded)?;
    } else if !object_exists(root, &hash) {
        // Rare race where the object was GC'd between pre-check and worker execution: stream from disk.
        let (disk_hash, _) = store_file_object(root, file, MIN_SAVING)?;
        if disk_hash != hash {
            return Ok(());
        }
    }
    add_version_hashed(root, log, hash, size, "save", label, file)?;
    // The log has this save's stamp now. A newer save's entry stays until its own job runs.
    let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    if disk.is_some() && written.get(key.as_ref()) == disk.as_ref() {
        written.remove(key.as_ref());
    }
    Ok(())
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
    let mut versions = log.versions.clone();
    versions.insert(0, version);
    let versions = thin(versions, time);
    replace_versions(root, log, versions)
}

/// A file's versions, newest first.
#[tauri::command(async)]
pub fn history_list<R: Runtime>(app: AppHandle<R>, path: String) -> Result<Vec<Version>, String> {
    let root = root(&app)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    Ok(read_log(&root, &path).versions)
}

/// One version's bytes, as a raw response.
#[tauri::command(async)]
pub fn history_read<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
) -> Result<Response, String> {
    let root = root(&app)?;
    let log = {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        read_log(&root, &path)
    };
    let version = log
        .versions
        .iter()
        .find(|v| v.id == id)
        .ok_or("That version is gone.")?;
    read_object(&root, &version.hash)
        .map(Response::new)
        .map_err(|e| format!("Couldn’t read that version: {e}"))
}

/// Name a version (or clear its name with null). Named versions are never thinned out.
#[tauri::command(async)]
pub fn history_label<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
    label: Option<String>,
) -> Result<(), String> {
    let root = root(&app)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut log = read_log(&root, &path);
    let version = log
        .versions
        .iter_mut()
        .find(|v| v.id == id)
        .ok_or("That version is gone.")?;
    version.label = label
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty());
    write_log(&root, &log).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn history_delete<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
) -> Result<(), String> {
    let root = root(&app)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let log = read_log(&root, &path);
    let versions = log
        .versions
        .iter()
        .filter(|v| v.id != id)
        .cloned()
        .collect();
    replace_versions(&root, log, versions).map_err(|e| e.to_string())
}

/// How much space every file's history takes, in bytes.
#[tauri::command(async)]
pub fn history_usage<R: Runtime>(app: AppHandle<R>) -> Result<u64, String> {
    fn size(dir: &Path) -> u64 {
        fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| match e.metadata() {
                        Ok(m) if m.is_dir() => size(&e.path()),
                        Ok(m) => m.len(),
                        Err(_) => 0,
                    })
                    .sum()
            })
            .unwrap_or(0)
    }
    Ok(size(&root(&app)?))
}

/// Forget every version of every file.
#[tauri::command(async)]
pub fn history_clear_all<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let root = root(&app)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let logs_dir = root.join("logs");
    LOG_HASH_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|k, _| !k.starts_with(&logs_dir));
    match fs::remove_dir_all(&root) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// Where versions live, for files.rs's save path.
pub fn history_root<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    root(app).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_save_still_queued_is_not_an_outside_change() {
        let root =
            std::env::temp_dir().join(format!("workspace-history-queued-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let file = root.join("table.csv");
        fs::write(&file, b"a,b\n1,2\n").unwrap();
        // First save: original kept, then Writan's write recorded.
        remember_original(&root, &file);
        fs::write(&file, b"a,b\n1,3\n").unwrap();
        let first = stamp(&file);
        note_written(&file, first);
        record(&root, &file, b"a,b\n1,3\n", None, first).unwrap();
        // Second save: written, but its history job hasn't run when the third save starts.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&file, b"a,b\n1,4\n").unwrap();
        let second = stamp(&file);
        note_written(&file, second);
        remember_original(&root, &file);
        let sources: Vec<String> = read_log(&root, &file.to_string_lossy())
            .versions
            .iter()
            .map(|v| v.source.clone())
            .collect();
        assert_eq!(
            sources,
            ["save", "original"],
            "no outside version for Writan's own write"
        );
        // Once recorded, the note goes; a real outside change is still caught.
        record(&root, &file, b"a,b\n1,4\n", None, second).unwrap();
        assert!(!WRITTEN
            .lock()
            .unwrap()
            .contains_key(file.to_string_lossy().as_ref()));
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&file, b"a,b\n9,9,9\n").unwrap();
        remember_original(&root, &file);
        let log = read_log(&root, &file.to_string_lossy());
        assert_eq!(log.versions[0].source, "outside");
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
            let (streamed_hash, size) =
                store_file_object(&streamed_root, &original, MIN_SAVING).unwrap();
            assert_eq!(size, bytes.len() as u64);
            let streamed = fs::read(object_path(&streamed_root, &streamed_hash).unwrap()).unwrap();
            assert_eq!(
                streamed.starts_with(COMPRESSED_MAGIC),
                compressed,
                "{name} streamed"
            );
            assert_eq!(&read_object(&streamed_root, &streamed_hash).unwrap(), bytes);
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
            "expected >4x zstd compression, got {} -> {}",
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
        let magic_bytes = b"WRHISTZ1not-actually-zstd".to_vec();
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
        let log_a = read_log(&root, &file_a.to_string_lossy());
        replace_versions(&root, log_a, Vec::new()).unwrap();
        assert!(!object_exists(&root, &only_a_hash));
        assert!(object_exists(&root, &shared_hash));

        // Pinning keeps an object alive across GC even after the last log drops it.
        let pin = try_pin_existing_object(&root, &shared_hash).expect("shared object should pin");
        let log_b = read_log(&root, &file_b.to_string_lossy());
        replace_versions(&root, log_b, Vec::new()).unwrap();
        assert!(object_exists(&root, &shared_hash));
        drop(pin);

        // Once unpinned, a subsequent GC reclaims it.
        collect_garbage(&root, std::slice::from_ref(&shared_hash));
        assert!(!object_exists(&root, &shared_hash));

        fs::remove_dir_all(&root).unwrap();
    }
}
