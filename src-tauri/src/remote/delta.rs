//! Unsaved edits to a file on a server, as a delta on the version they were made on.
//!
//! Crash recovery (`src/lib/recovery.ts`) must not put a copy of a server's file on this computer,
//! so where the editor has no list of its edits it keeps a delta: which stretches of the base to
//! copy, and the new bytes between them. After a crash the server gives the base back, and the
//! delta makes the document from it.
//!
//! The base isn't kept in memory either, only hashes of its blocks, made when the file is read and
//! after each save. As in rsync, a rolling hash finds where a block of the base may be in the new
//! document and a strong one says whether it is. An unmatched stretch therefore holds, besides
//! what's new, up to one block of unchanged text at each end. Blocks start at 16 bytes and grow
//! only for files whose table would pass `MAX_BLOCKS`.
//!
//! An Office file is a ZIP, where a small edit changes a whole compressed part. So its delta is
//! made over the unpacked parts, those of a workbook inside a document or presentation too. What
//! `apply` makes has the same parts with the same bytes, not the same compressed bytes.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tauri::ipc::{InvokeBody, Request, Response};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

type Sha = [u8; 32];
type Strong = [u8; 16];
type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

const MAGIC: &[u8; 5] = b"WDLT1";
const MIN_BLOCK: usize = 16;
/// Blocks hashed for one file: at 24 bytes each, under 800 KB.
const MAX_BLOCKS: usize = 32 << 10;
/// Of those, what a ZIP's pictures and other parts that aren't text may take.
const MAX_BINARY_BLOCKS: usize = 8 << 10;
/// The unpacked parts of a file, together. More than any document that opens.
#[cfg(not(test))]
const MAX_UNPACKED: u64 = 1 << 30;
#[cfg(test)]
const MAX_UNPACKED: u64 = 32 << 20;
/// The parts of a ZIP, those of ZIPs inside it too.
const MAX_PARTS: usize = 16 << 10;

const DAMAGED: &str = "The unsaved edits kept on this computer are damaged.";

fn damaged<T>() -> Result<T, String> {
    Err(DAMAGED.into())
}

fn sha(bytes: &[u8]) -> Sha {
    Sha256::digest(bytes).into()
}

fn strong(block: &[u8]) -> Strong {
    let full = sha(block);
    let mut half = [0; 16];
    half.copy_from_slice(&full[..16]);
    half
}

// ── The rolling hash

const MULTIPLIER: u64 = 0x9E37_79B9_7F4A_7C15;

/// A polynomial hash of the last `block` bytes, which moves on by a byte in constant time.
struct Rolling {
    hash: u64,
    /// What the byte that leaves was multiplied with.
    leaving: u64,
}

impl Rolling {
    fn new(block: &[u8]) -> Rolling {
        let mut hash = 0u64;
        let mut leaving = 1u64;
        for (i, b) in block.iter().enumerate() {
            hash = hash
                .wrapping_mul(MULTIPLIER)
                .wrapping_add(u64::from(*b) + 1);
            if i > 0 {
                leaving = leaving.wrapping_mul(MULTIPLIER);
            }
        }
        Rolling { hash, leaving }
    }

    fn roll(&mut self, out: u8, next: u8) {
        self.hash = self
            .hash
            .wrapping_sub((u64::from(out) + 1).wrapping_mul(self.leaving))
            .wrapping_mul(MULTIPLIER)
            .wrapping_add(u64::from(next) + 1);
    }

    /// The high half: the low bits of the hash depend on the low bits of the text alone.
    fn weak(&self) -> u32 {
        (self.hash >> 32) as u32
    }
}

// ── What's kept of a base

/// The hashed blocks of some of a file's leaves, all of one size.
#[derive(Default)]
struct Table {
    block: usize,
    /// Rolling hash and block number, sorted. Of equal blocks only the first.
    weak: Vec<(u32, u32)>,
    strong: Vec<Strong>,
    /// Each leaf that has blocks here, by its first block.
    leaves: Vec<(u32, u32)>,
}

impl Table {
    fn new(total: u64, blocks: usize) -> Table {
        let block = (total as usize).div_ceil(blocks.max(1)).max(MIN_BLOCK);
        Table {
            block,
            ..Table::default()
        }
    }

    fn add(&mut self, leaf: usize, bytes: &[u8]) {
        let first = self.strong.len() as u32;
        for block in bytes.chunks_exact(self.block) {
            self.weak
                .push((Rolling::new(block).weak(), self.strong.len() as u32));
            self.strong.push(strong(block));
        }
        if self.strong.len() as u32 > first {
            self.leaves.push((first, leaf as u32));
        }
    }

    fn finish(&mut self) {
        self.weak.sort_unstable();
        let strong = &self.strong;
        self.weak
            .dedup_by(|b, a| a.0 == b.0 && strong[a.1 as usize] == strong[b.1 as usize]);
        self.weak.shrink_to_fit();
        self.strong.shrink_to_fit();
    }

    /// Where block `n` is: its leaf, and the byte it starts at there.
    fn place(&self, n: u32) -> (usize, u64) {
        let i = self.leaves.partition_point(|(first, _)| *first <= n) - 1;
        let (first, leaf) = self.leaves[i];
        (leaf as usize, u64::from(n - first) * self.block as u64)
    }

    fn first_block(&self, leaf: usize) -> Option<u32> {
        self.leaves
            .binary_search_by_key(&(leaf as u32), |(_, l)| *l)
            .ok()
            .map(|i| self.leaves[i].0)
    }

    fn memory(&self) -> usize {
        self.weak.len() * 8 + self.strong.len() * 16 + self.leaves.len() * 8
    }
}

/// A piece of the base a delta copies from: the whole file, a part of a ZIP, or a part of a ZIP
/// inside it.
struct Leaf {
    /// A part's name. Inside another ZIP, that one's name and a line break come first.
    name: String,
    len: u64,
    sha: Sha,
    /// The bytes after its last whole block.
    tail: Option<Strong>,
}

/// What's kept of a base: enough to tell which stretches of another document it has.
pub struct Index {
    zip: bool,
    empty: bool,
    leaves: Vec<Leaf>,
    text: Table,
    binary: Table,
    names: HashMap<String, usize>,
    shas: HashMap<Sha, usize>,
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// Parts made of text, where an edit changes a few bytes. The rest is mostly compressed already.
fn is_text(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".xml", ".rels", ".vml", ".txt", ".html", ".json"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

fn unreadable(e: impl std::fmt::Display) -> String {
    format!("The file's parts couldn't be read: {e}")
}

fn open_zip(bytes: &[u8]) -> Result<Archive<'_>, String> {
    let zip = ZipArchive::new(Cursor::new(bytes)).map_err(unreadable)?;
    if zip.len() > MAX_PARTS {
        return Err("The file has too many parts.".into());
    }
    Ok(zip)
}

/// What unpacking may still take.
struct Budget(u64);

impl Budget {
    fn take(&mut self, bytes: u64) -> Result<(), String> {
        self.0 = self
            .0
            .checked_sub(bytes)
            .ok_or("The file is too big to keep unsaved edits of.")?;
        Ok(())
    }
}

/// Part `i`, unpacked. The size it claims counts against the budget before anything is unpacked,
/// and more than it claims is an error, so a ZIP bomb stops here.
fn unpack(zip: &mut Archive<'_>, i: usize, budget: &mut Budget) -> Result<Vec<u8>, String> {
    let file = zip.by_index(i).map_err(unreadable)?;
    let size = file.size();
    budget.take(size)?;
    let mut bytes = Vec::new();
    file.take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 != size {
        return Err(unreadable("a part isn't as long as it says"));
    }
    Ok(bytes)
}

/// A part's name and how it's packed, without unpacking it.
struct Entry {
    name: String,
    stored: bool,
    dir: bool,
}

fn entry(zip: &mut Archive<'_>, i: usize) -> Result<Entry, String> {
    let file = zip.by_index_raw(i).map_err(unreadable)?;
    Ok(Entry {
        name: String::from_utf8_lossy(file.name_raw()).into_owned(),
        stored: file.compression() == CompressionMethod::Stored,
        dir: file.is_dir(),
    })
}

/// A ZIP inside a part, such as a chart's workbook. The same answer every time for the same
/// bytes, since `apply` numbers the base's leaves by it.
fn inside(bytes: &[u8]) -> Option<Archive<'_>> {
    is_zip(bytes).then(|| open_zip(bytes).ok()).flatten()
}

/// Takes a leaf's name, its bytes, and whether it's a ZIP whose own parts follow.
type See<'a> = dyn FnMut(String, &[u8], bool) -> Result<(), String> + 'a;

/// Every leaf of a file in the order deltas number them, with its bytes.
fn walk(bytes: &[u8], budget: &mut Budget, see: &mut See<'_>) -> Result<(), String> {
    if !is_zip(bytes) {
        return see(String::new(), bytes, false);
    }
    let mut zip = open_zip(bytes)?;
    for i in 0..zip.len() {
        let name = entry(&mut zip, i)?.name;
        let part = unpack(&mut zip, i, budget)?;
        let Some(mut inner) = inside(&part) else {
            see(name, &part, false)?;
            continue;
        };
        see(name.clone(), &part, true)?;
        for j in 0..inner.len() {
            let inner_name = entry(&mut inner, j)?.name;
            let inner_part = unpack(&mut inner, j, budget)?;
            see(format!("{name}\n{inner_name}"), &inner_part, false)?;
        }
    }
    Ok(())
}

impl Index {
    pub fn new(bytes: &[u8]) -> Result<Index, String> {
        let zip = is_zip(bytes);
        let mut index = Index {
            zip,
            empty: bytes.is_empty(),
            leaves: Vec::new(),
            text: Table::default(),
            binary: Table::default(),
            names: HashMap::new(),
            shas: HashMap::new(),
        };
        // The sizes first, so the blocks can be as small as they may.
        let (mut text, mut binary) = (0, 0);
        if zip {
            walk(bytes, &mut Budget(MAX_UNPACKED), &mut |name, part, _| {
                *(if is_text(&name) {
                    &mut text
                } else {
                    &mut binary
                }) += part.len() as u64;
                Ok(())
            })?;
            index.text = Table::new(text, MAX_BLOCKS - MAX_BINARY_BLOCKS);
            index.binary = Table::new(binary, MAX_BINARY_BLOCKS);
        } else {
            index.text = Table::new(bytes.len() as u64, MAX_BLOCKS);
        }
        walk(
            bytes,
            &mut Budget(MAX_UNPACKED),
            &mut |name, part, nested| {
                let n = index.leaves.len();
                if n >= 2 * MAX_PARTS {
                    return Err("The file has too many parts.".into());
                }
                let text = !zip || is_text(&name);
                let table = if text {
                    &mut index.text
                } else {
                    &mut index.binary
                };
                // The parts inside are what's compared, not their compressed bytes.
                let mut tail = None;
                if !nested {
                    table.add(n, part);
                    let rest = part.len() % table.block;
                    tail = (rest > 0).then(|| strong(&part[part.len() - rest..]));
                }
                let sha = sha(part);
                index.names.entry(name.clone()).or_insert(n);
                index.shas.entry(sha).or_insert(n);
                index.leaves.push(Leaf {
                    name,
                    len: part.len() as u64,
                    sha,
                    tail,
                });
                Ok(())
            },
        )?;
        index.text.finish();
        index.binary.finish();
        Ok(index)
    }

    /// About how many bytes it takes in memory.
    fn memory(&self) -> usize {
        let names: usize = self.leaves.iter().map(|l| l.name.len() * 2 + 200).sum();
        self.text.memory() + self.binary.memory() + names
    }
}

// ── Writing a delta

fn put_number(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

enum Op {
    Copy { leaf: usize, from: u64, len: u64 },
    New { from: usize, len: usize },
}

/// Which stretches of `new` the base has. `like`: the leaf it's most likely a version of.
fn compare(index: &Index, text: bool, like: Option<usize>, new: &[u8]) -> Vec<Op> {
    let table = if text { &index.text } else { &index.binary };
    let size = table.block;
    let mut ops: Vec<Op> = Vec::new();
    let mut fresh = 0;
    let mut at = 0;
    // The block that comes next if the document goes on as the base does.
    let mut next = like.and_then(|leaf| table.first_block(leaf));

    let push_new = |ops: &mut Vec<Op>, from: usize, to: usize| {
        if to > from {
            ops.push(Op::New {
                from,
                len: to - from,
            });
        }
    };

    if !table.weak.is_empty() && new.len() >= size {
        // Most positions match nothing: one bit says so without searching the table.
        let mut maybe = vec![0u64; 1 << 14];
        for (weak, _) in &table.weak {
            maybe[(weak >> 18) as usize] |= 1 << ((weak >> 12) & 63);
        }
        let mut rolling = Rolling::new(&new[..size]);
        while at + size <= new.len() {
            let here = &new[at..at + size];
            let mut found = None;
            if let Some(n) = next.take() {
                if table
                    .strong
                    .get(n as usize)
                    .is_some_and(|s| *s == strong(here))
                {
                    found = Some(n);
                }
            }
            let weak = rolling.weak();
            if found.is_none() && maybe[(weak >> 18) as usize] & (1 << ((weak >> 12) & 63)) != 0 {
                let from = table.weak.partition_point(|(w, _)| *w < weak);
                let mut same = table.weak[from..]
                    .iter()
                    .take_while(|(w, _)| *w == weak)
                    .peekable();
                if same.peek().is_some() {
                    let s = strong(here);
                    found = same
                        .find(|(_, n)| table.strong[*n as usize] == s)
                        .map(|(_, n)| *n);
                }
            }
            let Some(n) = found else {
                if at + size < new.len() {
                    rolling.roll(new[at], new[at + size]);
                }
                at += 1;
                continue;
            };
            push_new(&mut ops, fresh, at);
            let (leaf, from) = table.place(n);
            match ops.last_mut() {
                Some(Op::Copy {
                    leaf: l,
                    from: f,
                    len,
                }) if *l == leaf && *f + *len == from => *len += size as u64,
                _ => ops.push(Op::Copy {
                    leaf,
                    from,
                    len: size as u64,
                }),
            }
            at += size;
            fresh = at;
            next = Some(n + 1);
            if at + size <= new.len() {
                rolling = Rolling::new(&new[at..at + size]);
            }
        }
    }
    // The base's last bytes, too few for a block.
    if let Some((leaf, tail)) = like.and_then(|l| Some((l, index.leaves[l].tail?))) {
        let len = index.leaves[leaf].len % size as u64;
        if let Some(from) = new
            .len()
            .checked_sub(len as usize)
            .filter(|from| *from >= fresh)
        {
            if strong(&new[from..]) == tail {
                push_new(&mut ops, fresh, from);
                ops.push(Op::Copy {
                    leaf,
                    from: index.leaves[leaf].len - len,
                    len,
                });
                fresh = new.len();
            }
        }
    }
    push_new(&mut ops, fresh, new.len());
    ops
}

fn put_ops(out: &mut Vec<u8>, ops: &[Op], new: &[u8]) {
    put_number(out, new.len() as u64);
    put_number(out, ops.len() as u64);
    for op in ops {
        match op {
            Op::Copy { leaf, from, len } => {
                put_number(out, len << 1);
                put_number(out, *leaf as u64);
                put_number(out, *from);
            }
            Op::New { from, len } => {
                put_number(out, (*len as u64) << 1 | 1);
                out.extend_from_slice(&new[*from..from + len]);
            }
        }
    }
}

const STORED: u8 = 1;
const DIR: u8 = 2;

/// How a part is written: as one the base has, as stretches of the base and new bytes, or as a ZIP
/// of its own.
const SAME: u8 = 0;
const PIECES: u8 = 1;
const PARTS: u8 = 2;

/// What a ZIP's parts are, however they're compressed: its digest in a delta.
#[derive(Default)]
struct PartsDigest(Sha256);

impl PartsDigest {
    fn add(&mut self, name: &str, flags: u8, kind: u8, content: &Sha) {
        self.0.update((name.len() as u64).to_le_bytes());
        self.0.update(name.as_bytes());
        self.0.update([flags, u8::from(kind == PARTS)]);
        self.0.update(content);
    }

    fn done(self) -> Sha {
        self.0.finalize().into()
    }
}

fn put_parts(
    out: &mut Vec<u8>,
    index: &Index,
    zip: &mut Archive<'_>,
    budget: &mut Budget,
    outer: Option<&str>,
) -> Result<Sha, String> {
    if zip.has_duplicate_names() {
        return Err(unreadable("two parts have one name"));
    }
    let mut digest = PartsDigest::default();
    put_number(out, zip.len() as u64);
    for i in 0..zip.len() {
        let e = entry(zip, i)?;
        let part = unpack(zip, i, budget)?;
        let full: Cow<'_, str> = match outer {
            Some(outer) => format!("{outer}\n{}", e.name).into(),
            None => e.name.as_str().into(),
        };
        let flags = if e.stored { STORED } else { 0 } | if e.dir { DIR } else { 0 };
        put_number(out, e.name.len() as u64);
        out.extend_from_slice(e.name.as_bytes());
        out.push(flags);
        let content = sha(&part);
        let like = index.names.get(full.as_ref()).copied();
        let same = like
            .filter(|l| index.leaves[*l].sha == content)
            .or_else(|| index.shas.get(&content).copied());
        if let Some(leaf) = same {
            out.push(SAME);
            put_number(out, leaf as u64);
            digest.add(&e.name, flags, SAME, &content);
            continue;
        }
        if let Some(mut inner) = outer.is_none().then(|| inside(&part)).flatten() {
            out.push(PARTS);
            let content = put_parts(out, index, &mut inner, budget, Some(&e.name))?;
            digest.add(&e.name, flags, PARTS, &content);
            continue;
        }
        out.push(PIECES);
        let ops = compare(index, is_text(&full), like, &part);
        put_ops(out, &ops, &part);
        digest.add(&e.name, flags, PIECES, &content);
    }
    Ok(digest.done())
}

/// `new` as a delta on the version `index` was made of, whose digest is `base`.
pub fn diff(index: &Index, base: &Sha, new: &[u8]) -> Result<Vec<u8>, String> {
    let zip = is_zip(new);
    if zip != index.zip && !index.empty {
        // Nothing of the base could be found in it, so the delta would be the whole document.
        return Err("The document isn't in its file's format any more.".into());
    }
    let mut body = Vec::new();
    let result = if zip {
        put_parts(
            &mut body,
            index,
            &mut open_zip(new)?,
            &mut Budget(MAX_UNPACKED),
            None,
        )?
    } else {
        put_ops(&mut body, &compare(index, true, Some(0), new), new);
        sha(new)
    };
    let mut out = Vec::with_capacity(body.len() + 102);
    out.extend_from_slice(MAGIC);
    out.push(u8::from(zip));
    out.extend_from_slice(base);
    out.extend_from_slice(&result);
    out.append(&mut body);
    let check = sha(&out);
    out.extend_from_slice(&check);
    Ok(out)
}

// ── Reading one

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: u64) -> Result<&'a [u8], String> {
        let Some((head, rest)) = usize::try_from(n)
            .ok()
            .and_then(|n| self.0.split_at_checked(n))
        else {
            return damaged();
        };
        self.0 = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }

    fn sha(&mut self) -> Result<Sha, String> {
        self.bytes(32)?.try_into().map_err(|_| DAMAGED.to_owned())
    }

    fn number(&mut self) -> Result<u64, String> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            n |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(n);
            }
        }
        damaged()
    }
}

/// The base's leaves, unpacked as a delta asks for them.
struct Base<'a> {
    bytes: &'a [u8],
    zip: Option<Archive<'a>>,
    /// Each leaf's part, and its number in the ZIP inside that part.
    places: Vec<(usize, Option<usize>)>,
    /// Leaves copied from, since one is often copied from many times.
    seen: HashMap<usize, Vec<u8>>,
    /// What `seen` may still take.
    room: Budget,
}

impl<'a> Base<'a> {
    fn new(bytes: &'a [u8]) -> Result<Base<'a>, String> {
        let mut places = Vec::new();
        // The same limits as `Index::new`, which numbered these leaves.
        let mut budget = Budget(MAX_UNPACKED);
        let mut zip = is_zip(bytes).then(|| open_zip(bytes)).transpose()?;
        match &mut zip {
            None => places.push((0, None)),
            Some(zip) => {
                for i in 0..zip.len() {
                    places.push((i, None));
                    let mut start = [0; 4];
                    let looks = zip
                        .by_index(i)
                        .map_err(unreadable)?
                        .read_exact(&mut start)
                        .is_ok();
                    if !looks || !is_zip(&start) {
                        continue;
                    }
                    let part = unpack(zip, i, &mut budget)?;
                    if let Some(inner) = inside(&part) {
                        if places.len() + inner.len() > 2 * MAX_PARTS {
                            return Err("The file has too many parts.".into());
                        }
                        places.extend((0..inner.len()).map(|j| (i, Some(j))));
                    }
                }
            }
        }
        Ok(Base {
            bytes,
            zip,
            places,
            seen: HashMap::new(),
            room: Budget(MAX_UNPACKED),
        })
    }

    fn load(&mut self, leaf: usize) -> Result<Vec<u8>, String> {
        let Some(&(part, inner)) = self.places.get(leaf) else {
            return damaged();
        };
        let Some(zip) = &mut self.zip else {
            return Ok(self.bytes.to_vec());
        };
        // A limit for each, not for all: a ZIP inside is unpacked again for each part of it.
        let mut budget = Budget(MAX_UNPACKED);
        let bytes = unpack(zip, part, &mut budget)?;
        match inner {
            None => Ok(bytes),
            Some(j) => match inside(&bytes) {
                Some(mut zip) => unpack(&mut zip, j, &mut budget),
                None => damaged(),
            },
        }
    }

    fn copy(&mut self, leaf: usize, from: u64, len: u64, out: &mut Vec<u8>) -> Result<(), String> {
        if self.zip.is_some() && !self.seen.contains_key(&leaf) {
            let bytes = self.load(leaf)?;
            self.room.take(bytes.len() as u64)?;
            self.seen.insert(leaf, bytes);
        }
        let source = if self.zip.is_some() {
            self.seen.get(&leaf).map(Vec::as_slice)
        } else {
            (leaf == 0).then_some(self.bytes)
        };
        let range = usize::try_from(from).ok().zip(
            from.checked_add(len)
                .and_then(|to| usize::try_from(to).ok()),
        );
        match source.zip(range).and_then(|(s, (a, b))| s.get(a..b)) {
            Some(bytes) => out.extend_from_slice(bytes),
            None => return damaged(),
        }
        Ok(())
    }
}

fn read_ops(r: &mut Reader<'_>, base: &mut Base<'_>, made: &mut Budget) -> Result<Vec<u8>, String> {
    let len = r.number()?;
    made.take(len)?;
    let count = r.number()?;
    let mut out = Vec::new();
    for _ in 0..count {
        let head = r.number()?;
        let n = head >> 1;
        if n > len - out.len() as u64 {
            return damaged();
        }
        if head & 1 == 1 {
            out.extend_from_slice(r.bytes(n)?);
        } else {
            let leaf = usize::try_from(r.number()?).map_err(|_| DAMAGED)?;
            let from = r.number()?;
            base.copy(leaf, from, n, &mut out)?;
        }
    }
    if out.len() as u64 != len {
        return damaged();
    }
    Ok(out)
}

fn read_parts(
    r: &mut Reader<'_>,
    base: &mut Base<'_>,
    made: &mut Budget,
    nested: bool,
) -> Result<(Vec<u8>, Sha), String> {
    let fail = |e: zip::result::ZipError| format!("The document couldn't be put together: {e}");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut digest = PartsDigest::default();
    let count = r.number()?;
    if count > MAX_PARTS as u64 {
        return damaged();
    }
    for _ in 0..count {
        let len = r.number()?;
        let name = std::str::from_utf8(r.bytes(len)?).map_err(|_| DAMAGED)?;
        let flags = r.byte()?;
        let kind = r.byte()?;
        let options = SimpleFileOptions::default()
            .compression_method(if flags & STORED != 0 {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            })
            // Opening it again shouldn't depend on when it was put together.
            .last_modified_time(zip::DateTime::default());
        let (bytes, content) = match kind {
            SAME => {
                let leaf = usize::try_from(r.number()?).map_err(|_| DAMAGED)?;
                let bytes = base.load(leaf)?;
                made.take(bytes.len() as u64)?;
                let content = sha(&bytes);
                // As it is in the base, compressed bytes and all.
                if let (Some(&(part, None)), Some(from)) = (base.places.get(leaf), &mut base.zip) {
                    if flags & DIR == 0 {
                        let raw = from.by_index_raw(part).map_err(unreadable)?;
                        zip.raw_copy_file_rename(raw, name).map_err(fail)?;
                        digest.add(name, flags, kind, &content);
                        continue;
                    }
                }
                (bytes, content)
            }
            PIECES => {
                let bytes = read_ops(r, base, made)?;
                let content = sha(&bytes);
                (bytes, content)
            }
            PARTS if !nested => read_parts(r, base, made, true)?,
            _ => return damaged(),
        };
        digest.add(name, flags, kind, &content);
        if flags & DIR != 0 {
            zip.add_directory(name, options).map_err(fail)?;
        } else {
            zip.start_file(name, options).map_err(fail)?;
            zip.write_all(&bytes)
                .map_err(|e| format!("The document couldn't be put together: {e}"))?;
        }
    }
    let bytes = zip.finish().map_err(fail)?.into_inner();
    Ok((bytes, digest.done()))
}

/// The document `delta` was made of, from its base. Anything wrong with the delta, or another base
/// than it was made on, is an error.
pub fn apply(base: &[u8], delta: &[u8]) -> Result<Vec<u8>, String> {
    let Some((content, check)) = delta
        .len()
        .checked_sub(32)
        .map(|at| delta.split_at(at))
        .filter(|(content, check)| sha(content) == *check)
    else {
        return damaged();
    };
    debug_assert_eq!(check.len(), 32);
    let mut r = Reader(content);
    if r.bytes(MAGIC.len() as u64)? != MAGIC {
        return damaged();
    }
    let zip = r.byte()? == 1;
    if r.sha()? != sha(base) {
        return Err("The unsaved edits were made on another version of the file.".into());
    }
    let expected = r.sha()?;
    let mut from = Base::new(base)?;
    let mut made = Budget(MAX_UNPACKED);
    let (bytes, digest) = if zip {
        read_parts(&mut r, &mut from, &mut made, false)?
    } else {
        let bytes = read_ops(&mut r, &mut from, &mut made)?;
        let digest = sha(&bytes);
        (bytes, digest)
    };
    if digest != expected || !r.0.is_empty() {
        return damaged();
    }
    Ok(bytes)
}

// ── The files open from servers

/// Everything kept, for all open files together. The one used longest ago goes first: its hashes
/// can be made again from the server's copy.
const MAX_KEPT: usize = 24 << 20;
/// The versions kept of one file: the one unsaved edits are on, and the one just saved.
const MAX_VERSIONS: usize = 2;
/// A file bigger than this is hashed only if a delta needs it, so opening it takes no second copy.
const MAX_AHEAD: usize = 64 << 20;
/// The files waiting to be hashed, together.
const MAX_WAITING: usize = 128 << 20;

struct Kept {
    sha: Sha,
    index: Arc<Index>,
    memory: usize,
    used: u64,
}

#[derive(Default)]
struct Store {
    files: HashMap<String, Vec<Kept>>,
    /// Files being hashed. `forget` takes one out, and then its hashes aren't kept.
    waiting: HashMap<String, Vec<u64>>,
    clock: u64,
}

impl Store {
    fn get(&mut self, path: &str, sha: &Sha) -> Option<Arc<Index>> {
        self.clock += 1;
        let kept = self
            .files
            .get_mut(path)?
            .iter_mut()
            .find(|k| k.sha == *sha)?;
        kept.used = self.clock;
        Some(kept.index.clone())
    }

    fn put(&mut self, path: &str, sha: Sha, index: Arc<Index>) {
        self.clock += 1;
        let versions = self.files.entry(path.to_owned()).or_default();
        versions.retain(|k| k.sha != sha);
        versions.push(Kept {
            sha,
            memory: index.memory(),
            index,
            used: self.clock,
        });
        while versions.len() > MAX_VERSIONS {
            let oldest = (0..versions.len()).min_by_key(|i| versions[*i].used);
            versions.remove(oldest.unwrap_or(0));
        }
        while self.memory() > MAX_KEPT {
            let Some((path, used)) = self
                .files
                .iter()
                .flat_map(|(p, v)| v.iter().map(move |k| (p.clone(), k.used)))
                .min_by_key(|(_, used)| *used)
            else {
                return;
            };
            if let Some(versions) = self.files.get_mut(&path) {
                versions.retain(|k| k.used != used);
                if versions.is_empty() {
                    self.files.remove(&path);
                }
            }
        }
    }

    fn memory(&self) -> usize {
        self.files.values().flatten().map(|k| k.memory).sum()
    }

    fn forget(&mut self, path: &str) {
        self.files.remove(path);
        self.waiting.remove(path);
    }

    /// Whether job `id` still counts: its file wasn't closed meanwhile.
    fn arrived(&mut self, path: &str, id: u64) -> bool {
        let Some(jobs) = self.waiting.get_mut(path) else {
            return false;
        };
        let before = jobs.len();
        jobs.retain(|j| *j != id);
        let counted = jobs.len() < before;
        if jobs.is_empty() {
            self.waiting.remove(path);
        }
        counted
    }
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);
static HASHED: Condvar = Condvar::new();
static WAITING_BYTES: AtomicUsize = AtomicUsize::new(0);

fn store() -> std::sync::MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

struct Job {
    id: u64,
    path: String,
    bytes: Vec<u8>,
}

fn hasher() -> &'static mpsc::Sender<Job> {
    static TX: LazyLock<mpsc::Sender<Job>> = LazyLock::new(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("writan-unsaved".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let made = Index::new(&job.bytes).map(|index| (sha(&job.bytes), index));
                    WAITING_BYTES.fetch_sub(job.bytes.len(), Ordering::Relaxed);
                    let mut store = store();
                    if store.arrived(&job.path, job.id) {
                        if let Ok((sha, index)) = made {
                            store.put(&job.path, sha, Arc::new(index));
                        }
                    }
                    drop(store);
                    HASHED.notify_all();
                }
            });
        tx
    });
    &TX
}

/// These are the bytes at `path` now, just read or just saved. Hashes them on another thread, for
/// a file on a server. `path` is the page's (`remote:<id>:…`).
pub fn remember(path: &str, bytes: &[u8]) {
    if !super::split(path).is_some_and(|(id, _)| super::servers::is_server(id)) {
        return;
    }
    // Then `unsaved_diff` gets the base when it needs it.
    if bytes.len() > MAX_AHEAD || WAITING_BYTES.load(Ordering::Relaxed) + bytes.len() > MAX_WAITING
    {
        return;
    }
    WAITING_BYTES.fetch_add(bytes.len(), Ordering::Relaxed);
    let id = {
        let mut store = store();
        store.clock += 1;
        let id = store.clock;
        store.waiting.entry(path.to_owned()).or_default().push(id);
        id
    };
    let _ = hasher().send(Job {
        id,
        path: path.to_owned(),
        bytes: bytes.to_vec(),
    });
}

/// The hashes of version `sha` of `path`, if they're there or on their way.
fn kept(path: &str, sha: &Sha) -> Option<Arc<Index>> {
    let until = Instant::now() + Duration::from_secs(30);
    let mut store = store();
    loop {
        if let Some(index) = store.get(path, sha) {
            return Some(index);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || !store.waiting.contains_key(path) {
            return None;
        }
        store = HASHED
            .wait_timeout(store, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// Version `digest` of `path` from the server, which `base` checks.
fn fetch(path: &str, digest: &Sha) -> Result<Vec<u8>, String> {
    let (id, there) = super::split(path).ok_or("That file isn't on a server.")?;
    super::client::block(super::client::base(id.into(), there.into(), hex(digest)))
}

fn hex(sha: &Sha) -> String {
    sha.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Sha> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut sha = [0; 32];
    for (i, b) in sha.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(sha)
}

/// A command's path, version and bytes.
fn asked<'a>(request: &'a Request<'_>) -> Result<(String, Sha, &'a [u8]), String> {
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
    let path = crate::files::percent_decode(header("x-path").ok_or("Missing path")?)?;
    let sha = header("x-sha256")
        .and_then(unhex)
        .ok_or("Missing version")?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected raw file bytes".into());
    };
    Ok((path, sha, bytes))
}

/// The document in the body as a delta on version `x-sha256` of the file at `x-path`.
#[tauri::command(async)]
pub fn unsaved_diff(request: Request<'_>) -> Result<Response, String> {
    let (path, base, new) = asked(&request)?;
    let index = match kept(&path, &base) {
        Some(index) => index,
        None => {
            let index = Arc::new(Index::new(&fetch(&path, &base)?)?);
            store().put(&path, base, index.clone());
            index
        }
    };
    diff(&index, &base, new).map(Response::new)
}

/// The document again, from the delta in the body and that version of the file.
#[tauri::command(async)]
pub fn unsaved_apply(request: Request<'_>) -> Result<Response, String> {
    let (path, sha, delta) = asked(&request)?;
    let base = fetch(&path, &sha)?;
    let bytes = apply(&base, delta)?;
    // The next edits are kept on the same version.
    remember(&path, &base);
    Ok(Response::new(bytes))
}

/// The file's last tab closed.
#[tauri::command]
pub fn unsaved_forget(path: String) {
    super::client::drop_handoffs(&path);
    store().forget(&path);
    HASHED.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn round(base: &[u8], new: &[u8]) -> Vec<u8> {
        let delta = diff(&Index::new(base).unwrap(), &sha(base), new).unwrap();
        apply(base, &delta).unwrap()
    }

    fn pack(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (i, (name, bytes)) in parts.iter().enumerate() {
            let method = if i % 3 == 0 {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(method),
            )
            .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn parts(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut zip = open_zip(bytes).unwrap();
        for i in 0..zip.len() {
            let name = entry(&mut zip, i).unwrap().name;
            let part = unpack(&mut zip, i, &mut Budget(MAX_UNPACKED)).unwrap();
            match inside(&part) {
                Some(_) => out.extend(
                    parts(&part)
                        .into_iter()
                        .map(|(inner, b)| (format!("{name}\n{inner}"), b)),
                ),
                None => out.push((name, part)),
            }
        }
        out
    }

    fn holds(haystack: &[u8], needle: &str) -> bool {
        haystack
            .windows(needle.len())
            .any(|w| w == needle.as_bytes())
    }

    /// Text in which no two lines are alike.
    fn prose(lines: usize) -> String {
        (0..lines)
            .map(|i| format!("Line {i} says {:x} and nothing else.\n", i * 7_919 + 13))
            .collect()
    }

    /// Bytes from a small alphabet, so blocks repeat, or from all of them.
    fn content(max: usize) -> impl Strategy<Value = Vec<u8>> {
        prop_oneof![
            prop::collection::vec(any::<u8>(), 0..max),
            prop::collection::vec(prop::sample::select(b"ab \n".to_vec()), 0..max),
        ]
    }

    /// Edits as a person makes them: something at some place replaces a few bytes.
    fn edits() -> impl Strategy<Value = Vec<(prop::sample::Index, usize, Vec<u8>)>> {
        prop::collection::vec(
            (any::<prop::sample::Index>(), 0..80usize, content(60)),
            0..6,
        )
    }

    fn edit(base: &[u8], edits: &[(prop::sample::Index, usize, Vec<u8>)]) -> Vec<u8> {
        let mut new = base.to_vec();
        for (at, cut, put) in edits {
            let at = at.index(new.len() + 1);
            let to = (at + cut).min(new.len());
            new.splice(at..to, put.iter().copied());
        }
        new
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(192))]

        #[test]
        fn bytes_come_back(base in content(3000), changes in edits()) {
            let new = edit(&base, &changes);
            prop_assume!(!is_zip(&base) && !is_zip(&new));
            prop_assert_eq!(round(&base, &new), new);
        }

        #[test]
        fn unrelated_bytes_come_back(base in content(800), new in content(800)) {
            prop_assume!(!is_zip(&base) && !is_zip(&new));
            prop_assert_eq!(round(&base, &new), new);
        }

        #[test]
        fn a_zips_parts_come_back(
            contents in prop::collection::vec(content(1200), 1..6),
            changes in prop::collection::vec(edits(), 6),
            inner in prop::option::of(content(900)),
            drop_first in any::<bool>(),
            added in prop::option::of(content(500)),
        ) {
            let name = |i: usize| if i.is_multiple_of(2) { format!("word/p{i}.xml") } else { format!("media/{i}.png") };
            let mut base: Vec<_> = contents.iter().enumerate().map(|(i, b)| (name(i), b.clone())).collect();
            let mut new: Vec<_> = contents.iter().zip(&changes).enumerate().map(|(i, (b, c))| (name(i), edit(b, c))).collect();
            if let Some(sheet) = inner {
                let book = |sheet: Vec<u8>| pack(&[("xl/sheet.xml".into(), sheet), ("xl/styles.xml".into(), b"<styles/>".to_vec())]);
                base.push(("embed/book.xlsx".into(), book(sheet.clone())));
                new.push(("embed/book.xlsx".into(), book(edit(&sheet, &changes[5]))));
            }
            if drop_first { new.remove(0); }
            new.extend(added.map(|b| ("word/added.xml".to_owned(), b)));
            prop_assume!(!new.is_empty());
            let (base, new) = (pack(&base), pack(&new));
            prop_assert_eq!(parts(&round(&base, &new)), parts(&new));
        }

        #[test]
        fn a_damaged_delta_is_an_error(at in any::<prop::sample::Index>(), bit in 0..8u8, cut in any::<bool>(), zip in any::<bool>()) {
            let text = prose(60);
            let changed = text.replace("Line 30", "Line thirty");
            let (base, new) = if zip {
                (pack(&[("a.xml".into(), text.into())]), pack(&[("a.xml".into(), changed.into())]))
            } else {
                (text.into(), changed.into())
            };
            let mut delta = diff(&Index::new(&base).unwrap(), &sha(&base), &new).unwrap();
            let at = at.index(delta.len());
            if cut { delta.truncate(at); } else { delta[at] ^= 1 << bit; }
            prop_assert!(apply(&base, &delta).is_err());

            // The same damage with the checksum made right, as a mistake in this file would be.
            let end = delta.len().saturating_sub(32);
            delta.truncate(end);
            let check = sha(&delta);
            delta.extend_from_slice(&check);
            if let Ok(made) = apply(&base, &delta) {
                if zip { prop_assert_eq!(parts(&made), parts(&new)); } else { prop_assert_eq!(made, new); }
            }
        }

        #[test]
        fn noise_is_an_error(noise in prop::collection::vec(any::<u8>(), 0..400), zip in any::<bool>()) {
            let base = pack(&[("a.xml".into(), prose(20).into())]);
            let mut delta = [MAGIC.as_slice(), &[u8::from(zip)], &sha(&base), &[0; 32], &noise].concat();
            let check = sha(&delta);
            delta.extend_from_slice(&check);
            prop_assert!(apply(&base, &delta).is_err());
        }
    }

    #[test]
    fn a_small_edit_to_a_large_text_is_small_and_alone() {
        let base = prose(100_000);
        let new = base.replacen("Line 50000 says", "Line 50000 now says", 1);
        assert!(base.len() > 3 << 20);
        let index = Index::new(base.as_bytes()).unwrap();
        let block = index.text.block;
        assert!(index.memory() < 1 << 20, "{}", index.memory());
        let delta = diff(&index, &sha(base.as_bytes()), new.as_bytes()).unwrap();
        // The edit, a block at each end, and the headers.
        assert!(delta.len() < 2 * block + 200, "{} of {block}", delta.len());
        assert!(holds(&delta, "now "));
        assert!(!holds(&delta, "Line 49990") && !holds(&delta, "Line 50010"));
        assert_eq!(apply(base.as_bytes(), &delta).unwrap(), new.as_bytes());
    }

    #[test]
    fn a_small_text_keeps_only_a_few_letters_around_an_edit() {
        let base =
            "The first paragraph. The secret is hunter2, so keep it. The last paragraph is here.";
        let new = base.replace("The first", "The very first");
        let delta = diff(
            &Index::new(base.as_bytes()).unwrap(),
            &sha(base.as_bytes()),
            new.as_bytes(),
        )
        .unwrap();
        assert!(!holds(&delta, "hunter2") && !holds(&delta, "last"));
        assert_eq!(apply(base.as_bytes(), &delta).unwrap(), new.as_bytes());
    }

    #[test]
    fn a_small_edit_to_an_office_file_is_small_and_alone() {
        let text = prose(40_000);
        let sheet = prose(400);
        let picture: Vec<u8> = (0..900_000u32)
            .flat_map(|i| sha(&i.to_le_bytes())[..2].to_vec())
            .collect();
        let file = |text: &str, sheet: &str| {
            pack(&[
                ("[Content_Types].xml".into(), b"<Types/>".to_vec()),
                ("word/document.xml".into(), text.into()),
                ("word/media/image1.png".into(), picture.clone()),
                (
                    "word/embeddings/book.xlsx".into(),
                    pack(&[("a".into(), vec![]), ("xl/sheet1.xml".into(), sheet.into())]),
                ),
            ])
        };
        let base = file(&text, &sheet);
        let index = Index::new(&base).unwrap();
        assert!(index.memory() < 1 << 20, "{}", index.memory());
        let room = 2 * index.text.block + 500;

        let new = file(
            &text.replacen("Line 20000 says", "Line 20000 now says", 1),
            &sheet,
        );
        let delta = diff(&index, &sha(&base), &new).unwrap();
        assert!(delta.len() < room, "{}", delta.len());
        assert!(!holds(&delta, "Line 19990") && !holds(&delta, "Line 20010"));
        assert_eq!(parts(&apply(&base, &delta).unwrap()), parts(&new));

        // A cell in the workbook inside it.
        let new = file(
            &text,
            &sheet.replacen("Line 200 says", "Line 200 now says", 1),
        );
        let delta = diff(&index, &sha(&base), &new).unwrap();
        assert!(delta.len() < room, "{}", delta.len());
        assert_eq!(parts(&apply(&base, &delta).unwrap()), parts(&new));

        // Text that moved to a part of its own is still the base's.
        let mut moved = parts(&new);
        moved.retain(|(name, _)| !name.contains('\n'));
        moved.push(("word/document2.xml".into(), format!("{text}<end/>").into()));
        let new = pack(&moved);
        let delta = diff(&index, &sha(&base), &new).unwrap();
        assert!(delta.len() < room, "{}", delta.len());
        assert_eq!(parts(&apply(&base, &delta).unwrap()), parts(&new));
    }

    #[test]
    fn a_document_in_another_format_is_refused() {
        let text = prose(50);
        let zip = pack(&[("a.xml".into(), text.clone().into())]);
        for (base, new) in [(text.as_bytes(), zip.as_slice()), (&zip, text.as_bytes())] {
            assert!(diff(&Index::new(base).unwrap(), &sha(base), new).is_err());
        }
        assert_eq!(parts(&round(b"", &zip)), parts(&zip));
    }

    #[test]
    fn another_base_is_an_error() {
        let base = prose(50);
        let delta = diff(
            &Index::new(base.as_bytes()).unwrap(),
            &sha(base.as_bytes()),
            b"new",
        )
        .unwrap();
        assert!(apply(prose(51).as_bytes(), &delta)
            .unwrap_err()
            .contains("another version"));
    }

    #[test]
    fn a_zip_bomb_stops_before_it_unpacks() {
        let zeros = vec![0; 20 << 20];
        let bomb = pack(&[("a.xml".into(), zeros.clone()), ("b.xml".into(), zeros)]);
        assert!(bomb.len() > 20 << 20, "the first part is stored");
        assert!(Index::new(&bomb).err().unwrap().contains("too big"));

        // One that says it's smaller than it is.
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("a.xml", packed).unwrap();
        zip.write_all(&vec![0; 1 << 20]).unwrap();
        let mut liar = zip.finish().unwrap().into_inner();
        let size = (1u32 << 20).to_le_bytes();
        let places: Vec<usize> = (0..liar.len() - 4)
            .filter(|i| liar[*i..i + 4] == size)
            .collect();
        assert!(!places.is_empty());
        for at in places {
            liar[at..at + 4].copy_from_slice(&10u32.to_le_bytes());
        }
        assert!(Index::new(&liar).is_err());

        // A small delta can't make a big document either.
        let base = vec![b'x'; 16 << 20];
        let mut delta = [MAGIC.as_slice(), &[0], &sha(&base), &[0; 32]].concat();
        put_number(&mut delta, 1 << 40);
        put_number(&mut delta, 1 << 30);
        for _ in 0..100 {
            put_number(&mut delta, (base.len() as u64) << 1);
            put_number(&mut delta, 0);
            put_number(&mut delta, 0);
        }
        let check = sha(&delta);
        delta.extend_from_slice(&check);
        assert!(apply(&base, &delta).is_err());
    }

    #[test]
    fn a_big_workbook_of_many_parts_inside_a_document_comes_back() {
        let sheets: Vec<_> = (0..20)
            .map(|i| (format!("xl/{i}.bin"), vec![i as u8; 500_000]))
            .collect();
        let file = |sheet: &str| {
            let mut sheets = sheets.clone();
            sheets.push(("xl/last.xml".into(), sheet.into()));
            pack(&[
                ("a.xml".into(), b"<a/>".to_vec()),
                ("book.xlsx".into(), pack(&sheets)),
            ])
        };
        let (base, new) = (file(&prose(20)), file(&prose(21)));
        assert_eq!(parts(&round(&base, &new)), parts(&new));
    }

    #[test]
    fn hashes_are_kept_for_open_files_only_and_within_a_limit() {
        let mut store = Store::default();
        let index = Arc::new(Index::new(prose(30_000).as_bytes()).unwrap());
        for n in 0..3u8 {
            store.put("remote:s1:/a.md", [n; 32], index.clone());
        }
        assert!(store.get("remote:s1:/a.md", &[0; 32]).is_none());
        assert!(store.get("remote:s1:/a.md", &[1; 32]).is_some());
        assert!(store.get("remote:s1:/a.md", &[2; 32]).is_some());
        for n in 0..200 {
            store.put(&format!("remote:s1:/{n}.md"), [9; 32], index.clone());
        }
        assert!(store.memory() <= MAX_KEPT);
        assert!(store.get("remote:s1:/199.md", &[9; 32]).is_some());
        assert!(store.get("remote:s1:/0.md", &[9; 32]).is_none());

        // Closed while its hashes were being made.
        store.waiting.insert("remote:s1:/b.md".into(), vec![7]);
        store.forget("remote:s1:/b.md");
        assert!(!store.arrived("remote:s1:/b.md", 7));
        store.forget("remote:s1:/199.md");
        assert!(store.get("remote:s1:/199.md", &[9; 32]).is_none());
    }

    #[test]
    fn a_servers_file_is_hashed_when_it_is_read() {
        let (server, paired) = ("remote:s123456789:/n.md", "remote:a123456789:/n.md");
        let text = prose(10);
        remember(server, text.as_bytes());
        remember(paired, text.as_bytes());
        assert!(kept(server, &sha(text.as_bytes())).is_some());
        assert!(kept(paired, &sha(text.as_bytes())).is_none());
        unsaved_forget(server.into());
        assert!(kept(server, &sha(text.as_bytes())).is_none());
    }
}
