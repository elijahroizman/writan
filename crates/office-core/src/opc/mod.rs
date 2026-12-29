//! The Open Packaging Conventions: the zip of parts every Word, PowerPoint and Excel file is.
//!
//! A [`Package`] read from a file keeps the file's bytes. Parts are decompressed only when
//! something asks for them, and a part nobody replaced is copied into the saved zip still
//! compressed, so saving a 200 MB deck with one edited slide costs one slide's worth of work.

pub mod content_types;
pub mod names;
pub mod props;
pub mod rels;

use std::hash::Hasher;
use std::io::{Cursor, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub use content_types::ContentTypes;
pub use props::Properties;
pub use rels::{Relationship, Relationships};

use crate::fx::FxHashMap;
use crate::xml::{self, XmlDoc};
use crate::{Error, Result};

/// The most a package may hold once decompressed, so a zip bomb fails instead of eating memory.
const MAX_SIZE: u64 = 4 << 30;

/// XML is copied and expanded into model/tree data, so the package's 4 GB media allowance
/// is too large for any one XML part. Check before inflating, including streaming sheets.
const MAX_XML_SIZE: u64 = 128 << 20;

/// Maximum number of parsed XML parts retained in a package's shared LRU cache.
const XML_CACHE_MAX_ENTRIES: usize = 64;
/// Maximum approximate parsed-XML heap bytes retained per package cache.
const XML_CACHE_MAX_BYTES: usize = 16 << 20;
/// Single XML parts larger than this are shared only while a caller holds an `Arc` (via weak
/// references) instead of being pinned in the persistent LRU cache.
const XML_CACHE_MAX_ENTRY_BYTES: usize = 8 << 20;

static NEXT_XML_KEY: AtomicU64 = AtomicU64::new(1);

fn next_xml_key() -> u64 {
    NEXT_XML_KEY.fetch_add(1, Ordering::Relaxed)
}

struct XmlCacheEntry {
    doc: Arc<XmlDoc>,
    bytes: usize,
    last_used: u64,
}

/// Bounded, byte-weighted LRU cache of parsed XML parts shared across clones of a [`Package`].
/// Oversized entries are tracked only by weak reference so a caller holding one during a multi-item
/// pass avoids reparsing without pinning it past that pass. Drops automatically on document close.
struct XmlCache {
    entries: FxHashMap<u64, XmlCacheEntry>,
    active: FxHashMap<u64, Weak<XmlDoc>>,
    total_bytes: usize,
    tick: u64,
    max_entries: usize,
    max_bytes: usize,
    max_entry_bytes: usize,
}

impl Default for XmlCache {
    fn default() -> Self {
        Self::with_limits(XML_CACHE_MAX_ENTRIES, XML_CACHE_MAX_BYTES, XML_CACHE_MAX_ENTRY_BYTES)
    }
}

impl XmlCache {
    fn with_limits(max_entries: usize, max_bytes: usize, max_entry_bytes: usize) -> Self {
        Self {
            entries: FxHashMap::default(),
            active: FxHashMap::default(),
            total_bytes: 0,
            tick: 0,
            max_entries,
            max_bytes,
            max_entry_bytes,
        }
    }

    fn get(&mut self, key: u64) -> Option<Arc<XmlDoc>> {
        if let Some(entry) = self.entries.get_mut(&key) {
            self.tick = self.tick.wrapping_add(1);
            entry.last_used = self.tick;
            return Some(entry.doc.clone());
        }
        if let Some(weak) = self.active.get(&key) {
            if let Some(doc) = weak.upgrade() {
                return Some(doc);
            }
            self.active.remove(&key);
        }
        None
    }

    fn insert(&mut self, key: u64, doc: Arc<XmlDoc>) {
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.active.remove(&key);
        let bytes = doc.approx_bytes();
        if self.max_entries == 0 || self.max_bytes == 0 || bytes > self.max_entry_bytes || bytes > self.max_bytes {
            let cap = self.max_entries.max(XML_CACHE_MAX_ENTRIES);
            if self.active.len() >= cap {
                self.active.retain(|_, w| w.strong_count() > 0);
            }
            if self.active.len() < cap {
                self.active.insert(key, Arc::downgrade(&doc));
            }
            return;
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries || self.total_bytes.saturating_add(bytes) > self.max_bytes)
        {
            let Some(&evict) = self.entries.iter().min_by_key(|(_, e)| e.last_used).map(|(k, _)| k) else {
                break;
            };
            if let Some(removed) = self.entries.remove(&evict) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            }
        }
        self.tick = self.tick.wrapping_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(key, XmlCacheEntry { doc, bytes, last_used: self.tick });
    }

    fn remove(&mut self, key: u64) {
        if let Some(removed) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        }
        self.active.remove(&key);
    }

    fn approx_bytes_for(&self, parts: &[Part]) -> usize {
        parts.iter().filter_map(|p| self.entries.get(&p.xml_key)).map(|e| e.bytes).sum()
    }
}

type Archive = ZipArchive<Cursor<Arc<[u8]>>>;

#[derive(Clone, Default)]
pub struct Package {
    content_types: ContentTypes,
    /// Entry of `[Content_Types].xml` in the source zip, while the types are unchanged.
    content_types_entry: Option<usize>,
    parts: Vec<Part>,
    index: FxHashMap<u64, Vec<usize>>,
    /// The zip this package was read from; cloning one shares the parsed directory.
    source: Option<Archive>,
    source_len: usize,
    /// Bounded LRU cache of parsed XML trees, keyed by each part's monotonic `xml_key`.
    xml_cache: Arc<Mutex<XmlCache>>,
}

#[derive(Clone)]
struct Part {
    name: String,
    /// Entry in the source zip, while the part is unchanged.
    entry: Option<usize>,
    data: Arc<OnceLock<Vec<u8>>>,
    /// Monotonic token identifying this version of the part in [`Package::xml_cache`].
    xml_key: u64,
    /// Parsed relationships for a `.rels` part, invalidated when the part changes.
    rels: Arc<OnceLock<Arc<Relationships>>>,
}

impl std::fmt::Debug for Package {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Package").field("parts", &self.part_names().collect::<Vec<_>>()).finish()
    }
}

impl Package {
    /// Rough heap footprint of loaded parts in this package, for history budget accounting.
    pub fn approx_bytes(&self) -> usize {
        let mut bytes = std::mem::size_of::<Self>() + std::mem::size_of_val(self.parts.as_slice());
        for part in &self.parts {
            bytes += part.name.capacity();
            if let Some(raw) = part.data.get() {
                bytes += raw.capacity();
            }
        }
        if let Ok(cache) = self.xml_cache.lock() {
            bytes += cache.approx_bytes_for(&self.parts);
        }
        bytes
    }

    /// An empty package: just the standard content types.
    pub fn new() -> Package {
        Package { content_types: ContentTypes::standard(), ..Default::default() }
    }

    pub fn read(bytes: &[u8]) -> Result<Package> {
        Self::read_arc(Arc::from(bytes))
    }

    /// Reads a package whose bytes are already shared, without copying them again.
    pub fn read_arc(data: Arc<[u8]>) -> Result<Package> {
        #[cfg(test)]
        READS.with(|n| n.set(n.get() + 1));
        let source_len = data.len();
        let mut archive = ZipArchive::new(Cursor::new(data))?;
        let mut parts: Vec<Part> = Vec::with_capacity(archive.len());
        let mut index = FxHashMap::default();
        index.reserve(archive.len());
        let mut content_types_entry = None;
        let mut total = 0u64;
        for i in 0..archive.len() {
            let file = archive.by_index_raw(i)?;
            if file.is_dir() {
                continue;
            }
            total = total
                .checked_add(file.size())
                .filter(|t| *t <= MAX_SIZE)
                .ok_or_else(|| Error::Zip("the file is too large once decompressed".into()))?;
            // Some writers separate folders with `\`, as Windows paths do; Office reads them.
            let name = file.name().replace('\\', "/").trim_start_matches('/').to_string();
            if name.eq_ignore_ascii_case(content_types::PART) {
                content_types_entry = Some(i);
            } else {
                let bucket: &mut Vec<usize> = index.entry(name_hash(&name)).or_default();
                if !bucket.iter().any(|&at| parts[at].name.eq_ignore_ascii_case(&name)) {
                    bucket.push(parts.len());
                    parts.push(Part {
                        name,
                        entry: Some(i),
                        data: Arc::new(OnceLock::new()),
                        xml_key: next_xml_key(),
                        rels: Arc::default(),
                    });
                }
            }
        }
        let mut pkg = Package {
            content_types: ContentTypes::default(),
            content_types_entry,
            parts,
            index,
            source: Some(archive),
            source_len,
            xml_cache: Arc::default(),
        };
        let entry = content_types_entry.ok_or_else(|| Error::MissingPart(content_types::PART.into()))?;
        let ct = pkg.decompress(entry, MAX_XML_SIZE)?;
        let doc = xml::parse(&ct).map_err(|message| Error::Xml { part: content_types::PART.into(), message })?;
        pkg.content_types = ContentTypes::parse(&doc);
        Ok(pkg)
    }

    /// The package as a zip. Unchanged parts are copied from the source still compressed.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut source = self.source.clone();
        let mut est = self.source_len;
        for part in &self.parts {
            if part.entry.is_none() {
                if let Some(data) = part.data.get() {
                    est = est.saturating_add(if is_precompressed(&part.name) { data.len() } else { data.len() / 3 + 128 });
                }
            }
        }
        est = est.saturating_add(self.parts.len() * 96 + 1024).min(64 << 20);
        let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(est)));
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(4));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        // Under the part's own name, which is the entry's unless the entry's used `\`.
        let mut copy = |zip: &mut ZipWriter<_>, entry: usize, name: &str| -> Result<()> {
            let archive = source.as_mut().expect("parts with an entry come from a source zip");
            let file = archive.by_index_raw(entry)?;
            if file.name() == name {
                zip.raw_copy_file(file)?;
            } else {
                zip.raw_copy_file_rename(file, name)?;
            }
            Ok(())
        };
        // [Content_Types].xml goes first, as Office writes it.
        match self.content_types_entry {
            Some(entry) => copy(&mut zip, entry, content_types::PART)?,
            None => {
                zip.start_file(content_types::PART, deflated)?;
                write_all(&mut zip, &self.content_types.to_xml().to_bytes())?;
            }
        }
        for part in &self.parts {
            match (part.entry, part.data.get()) {
                (Some(entry), _) => copy(&mut zip, entry, &part.name)?,
                (None, Some(data)) => {
                    let options = if is_precompressed(&part.name) { stored } else { deflated };
                    zip.start_file(part.name.as_str(), options)?;
                    write_all(&mut zip, data)?;
                }
                (None, None) => unreachable!("a new part always has its bytes"),
            }
        }
        Ok(zip.finish()?.into_inner())
    }

    fn decompress(&self, entry: usize, limit: u64) -> Result<Vec<u8>> {
        let mut archive = self.source.clone().expect("parts with an entry come from a source zip");
        let file = archive.by_index(entry)?;
        // The declared size is the limit: `read` added them up against MAX_SIZE, so an entry
        // that inflates past its own can't get round that.
        let declared = file.size();
        if declared > limit {
            return Err(Error::Zip(format!("{} is too large to open (over {} MB decompressed)", file.name(), limit >> 20)));
        }
        let mut out = Vec::with_capacity(declared.min(1 << 24) as usize);
        file.take(declared + 1).read_to_end(&mut out).map_err(|e| Error::Zip(e.to_string()))?;
        if out.len() as u64 > declared {
            return Err(Error::Zip("a part is larger than the file says".into()));
        }
        Ok(out)
    }

    fn find(&self, name: &str) -> Option<usize> {
        let name = name.trim_start_matches('/');
        self.index.get(&name_hash(name))?.iter().copied().find(|&i| self.parts[i].name.eq_ignore_ascii_case(name))
    }

    // ---- reading ----

    /// Every part's name, in zip order (not `[Content_Types].xml`).
    pub fn part_names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|p| p.name.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// A part's bytes. Part names compare without case when there's no exact match, as OPC says.
    pub fn part(&self, name: &str) -> Result<&[u8]> {
        self.part_with_limit(name, MAX_SIZE)
    }

    /// A part's bytes in shared ownership. Unlike [`Package::part`], an unchanged part is
    /// decompressed for the caller without keeping that inflated copy in the package: large
    /// pictures are read once for the screen, while saving copies their still-compressed source.
    pub fn part_arc(&self, name: &str) -> Result<Arc<[u8]>> {
        let part = &self.parts[self.find(name).ok_or_else(|| Error::MissingPart(name.into()))?];
        if let Some(data) = part.data.get() {
            return Ok(Arc::from(&data[..]));
        }
        let entry = part.entry.expect("a part without bytes comes from the source zip");
        Ok(Arc::from(self.decompress(entry, MAX_SIZE)?))
    }

    /// Hands a part's bytes to `sink` piece by piece, each with how many the file says it has in all
    /// (the first piece can be empty), until it answers false. For a copy outside WebAssembly's
    /// memory, which a big picture would make grow for good.
    pub fn read_part(&self, name: &str, sink: &mut dyn FnMut(usize, &[u8]) -> bool) -> Result<()> {
        let part = &self.parts[self.find(name).ok_or_else(|| Error::MissingPart(name.into()))?];
        if let Some(data) = part.data.get() {
            sink(data.len(), data);
            return Ok(());
        }
        let mut archive = self.source.clone().expect("parts with an entry come from a source zip");
        let file = archive.by_index(part.entry.expect("a part without bytes comes from the source zip"))?;
        // No more than the file says, as in `decompress`.
        let total = file.size();
        let mut file = file.take(total + 1);
        let (mut buf, mut read) = (vec![0; 64 << 10], 0);
        let mut more = sink(total as usize, &[]);
        while more {
            let n = file.read(&mut buf).map_err(|e| Error::Zip(e.to_string()))?;
            read += n as u64;
            if read > total {
                return Err(Error::Zip("a part is larger than the file says".into()));
            }
            more = n > 0 && sink(total as usize, &buf[..n]);
        }
        Ok(())
    }

    /// XML source bytes, bounded before decompression. Used by streaming readers as well
    /// as the tree parser, so a large sheet cannot bypass the XML allocation limit.
    pub fn xml_bytes(&self, name: &str) -> Result<&[u8]> {
        self.part_with_limit(name, MAX_XML_SIZE)
    }

    /// XML source bytes without caching the decompressed copy in the package when the part is
    /// still compressed in the source zip. For large parts streamed once into the model (sheets,
    /// shared strings), so their inflated XML doesn't stay pinned in memory.
    pub fn xml_bytes_uncached(&self, name: &str) -> Result<std::borrow::Cow<'_, [u8]>> {
        let part = &self.parts[self.find(name).ok_or_else(|| Error::MissingPart(name.into()))?];
        if let Some(data) = part.data.get() {
            if data.len() as u64 > MAX_XML_SIZE {
                return Err(Error::Zip(format!("{name} is too large to open (over {} MB decompressed)", MAX_XML_SIZE >> 20)));
            }
            return Ok(std::borrow::Cow::Borrowed(data));
        }
        let entry = part.entry.expect("a part without bytes comes from the source zip");
        Ok(std::borrow::Cow::Owned(self.decompress(entry, MAX_XML_SIZE)?))
    }

    fn part_with_limit(&self, name: &str, limit: u64) -> Result<&[u8]> {
        let part = &self.parts[self.find(name).ok_or_else(|| Error::MissingPart(name.into()))?];
        if let Some(data) = part.data.get() {
            if data.len() as u64 > limit {
                return Err(Error::Zip(format!("{name} is too large to open (over {} MB decompressed)", limit >> 20)));
            }
            return Ok(data);
        }
        let entry = part.entry.expect("a part without bytes comes from the source zip");
        let data = self.decompress(entry, limit)?;
        Ok(part.data.get_or_init(|| data))
    }

    fn parse_xml(&self, name: &str) -> Result<XmlDoc> {
        let mut bytes = self.xml_bytes_uncached(name)?;
        // Office's old drawings break lines as HTML does, with a tag nothing closes.
        if name.ends_with(".vml") && bytes.windows(4).any(|w| w == b"<br>") {
            bytes = String::from_utf8_lossy(&bytes).replace("<br>", "<br/>").into_bytes().into();
        }
        xml::parse(&bytes).map_err(|message| Error::Xml { part: name.into(), message })
    }

    /// A part, parsed without pinning a duplicate inflated XML copy in the package.
    /// Reuses an already-cached parsed tree when present so saves avoid re-decompressing and
    /// reparsing hot parts while still keeping one-shot reads out of the cache.
    pub fn xml(&self, name: &str) -> Result<XmlDoc> {
        if let Some(cached) = self.xml_cached(name) {
            return Ok((*cached).clone());
        }
        self.parse_xml(name)
    }

    /// Returns a previously cached parsed XML part without parsing or inserting on a miss.
    pub fn xml_cached(&self, name: &str) -> Option<Arc<XmlDoc>> {
        let part = &self.parts[self.find(name)?];
        self.xml_cache.lock().ok()?.get(part.xml_key)
    }

    /// A part, parsed and cached in the package's bounded LRU cache: copies of the package (each
    /// save makes one) share it until the part is replaced or evicted. For parts read more than
    /// once, such as a document's body, which reading parses and saving compares against.
    pub fn xml_shared(&self, name: &str) -> Result<Arc<XmlDoc>> {
        let key = self.parts[self.find(name).ok_or_else(|| Error::MissingPart(name.into()))?].xml_key;
        if let Ok(mut cache) = self.xml_cache.lock() {
            if let Some(doc) = cache.get(key) {
                return Ok(doc);
            }
        }
        let doc = Arc::new(self.parse_xml(name)?);
        if let Ok(mut cache) = self.xml_cache.lock() {
            cache.insert(key, doc.clone());
        }
        Ok(doc)
    }

    pub fn content_types(&self) -> &ContentTypes {
        &self.content_types
    }

    pub fn content_type(&self, name: &str) -> Option<&str> {
        self.content_types.get(name)
    }

    /// The relationships owned by `source` (`""` for the package's own), parsed once and shared.
    pub fn rels_shared(&self, source: &str) -> Result<Arc<Relationships>> {
        static EMPTY: OnceLock<Arc<Relationships>> = OnceLock::new();
        let name = names::rels_part(source);
        let Some(i) = self.find(&name) else {
            return Ok(EMPTY.get_or_init(|| Arc::new(Relationships::default())).clone());
        };
        let part = &self.parts[i];
        if let Some(rels) = part.rels.get() {
            return Ok(rels.clone());
        }
        let rels = Arc::new(Relationships::parse(&self.xml(&name)?));
        Ok(part.rels.get_or_init(|| rels).clone())
    }

    /// The relationships owned by `source` (`""` for the package's own). None is an empty list.
    pub fn rels(&self, source: &str) -> Result<Relationships> {
        Ok((*self.rels_shared(source)?).clone())
    }

    /// The part a relationship of `source`'s points at, if it's internal.
    pub fn target(&self, source: &str, rel: &Relationship) -> Option<String> {
        (!rel.external).then(|| names::resolve(source, &rel.target))
    }

    /// The parts `source` relates to with relationships of type `kind`, in relationship order.
    pub fn related(&self, source: &str, kind: &str) -> Result<Vec<(Relationship, String)>> {
        let rels = self.rels_shared(source)?;
        Ok(rels.of_kind(kind).filter_map(|r| Some((r.clone(), self.target(source, r)?))).collect())
    }

    /// The document's main part: `word/document.xml`, `ppt/presentation.xml` or `xl/workbook.xml`.
    pub fn main_part(&self) -> Result<String> {
        let rels = self.rels_shared("")?;
        let rel = rels.first(rels::kind::OFFICE_DOCUMENT).ok_or_else(|| Error::MissingPart("main document part".into()))?;
        Ok(names::resolve("", &rel.target))
    }

    /// The first name from `pattern` (with `{}` for a number from 1) that no part has:
    /// `unused_name("word/media/image{}.png")`.
    pub fn unused_name(&self, pattern: &str) -> String {
        (1..).map(|n| pattern.replacen("{}", &n.to_string(), 1)).find(|name| !self.has(name)).unwrap()
    }

    // ---- writing ----

    /// Adds or replaces a part.
    pub fn put(&mut self, name: &str, data: Vec<u8>, media_type: &str) {
        let name = name.trim_start_matches('/');
        let data = Arc::new(OnceLock::from(data));
        match self.find(name) {
            Some(i) => {
                let old_key = self.parts[i].xml_key;
                let part = &mut self.parts[i];
                part.entry = None;
                part.data = data;
                part.xml_key = next_xml_key();
                part.rels = Arc::default();
                if Arc::strong_count(&self.xml_cache) == 1 {
                    if let Ok(mut cache) = self.xml_cache.lock() {
                        cache.remove(old_key);
                    }
                }
            }
            None => {
                self.index.entry(name_hash(name)).or_default().push(self.parts.len());
                self.parts.push(Part { name: name.to_string(), entry: None, data, xml_key: next_xml_key(), rels: Arc::default() });
            }
        }
        if self.content_types.get(name) != Some(media_type) {
            self.content_types.set(name, media_type);
            self.content_types_entry = None;
        }
    }

    pub fn put_xml(&mut self, name: &str, doc: &XmlDoc, media_type: &str) {
        self.put(name, doc.to_bytes(), media_type);
    }

    /// Adds the parts `other` got since it was read that `is` says to and that this one hasn't, without copying their bytes.
    pub fn add_from(&mut self, other: &Package, is: impl Fn(&str) -> bool) {
        for part in other.parts.iter().filter(|p| p.entry.is_none() && is(&p.name)) {
            for part in std::iter::once(part).chain(other.find(&names::rels_part(&part.name)).map(|i| &other.parts[i])) {
                if self.has(&part.name) || part.entry.is_some() {
                    continue;
                }
                self.index.entry(name_hash(&part.name)).or_default().push(self.parts.len());
                self.parts.push(part.clone());
                if let Some(media_type) = other.content_type(&part.name).filter(|t| self.content_types.get(&part.name) != Some(t)) {
                    self.content_types.set(&part.name, media_type);
                    self.content_types_entry = None;
                }
            }
        }
    }

    /// Replaces a part's bytes, keeping its media type. For parts the package already has.
    pub fn replace(&mut self, name: &str, data: Vec<u8>) -> Result<()> {
        let i = self.find(name).ok_or_else(|| Error::MissingPart(name.into()))?;
        let old_key = self.parts[i].xml_key;
        self.parts[i].entry = None;
        self.parts[i].data = Arc::new(OnceLock::from(data));
        self.parts[i].xml_key = next_xml_key();
        self.parts[i].rels = Arc::default();
        if Arc::strong_count(&self.xml_cache) == 1 {
            if let Ok(mut cache) = self.xml_cache.lock() {
                cache.remove(old_key);
            }
        }
        Ok(())
    }

    /// Removes a part, its relationships part and its content type override.
    pub fn remove(&mut self, name: &str) {
        let Some(i) = self.find(name) else { return };
        let part = self.parts.remove(i);
        if Arc::strong_count(&self.xml_cache) == 1 {
            if let Ok(mut cache) = self.xml_cache.lock() {
                cache.remove(part.xml_key);
            }
        }
        for bucket in self.index.values_mut() {
            bucket.retain(|&slot| slot != i);
            for slot in bucket.iter_mut().filter(|slot| **slot > i) {
                *slot -= 1;
            }
        }
        let before = self.content_types.overrides.len();
        self.content_types.remove(&part.name);
        if self.content_types.overrides.len() != before {
            self.content_types_entry = None;
        }
        self.remove(&names::rels_part(&part.name));
    }

    /// Writes `source`'s relationships. An empty list removes the relationships part.
    pub fn put_rels(&mut self, source: &str, rels: &Relationships) {
        let name = names::rels_part(source);
        if rels.0.is_empty() {
            self.remove(&name);
        } else if self.rels_shared(source).ok().as_deref() != Some(rels) {
            self.put_xml(&name, &rels.to_xml(), content_types::types::RELS);
            if let Some(i) = self.find(&name) {
                let _ = self.parts[i].rels.set(Arc::new(rels.clone()));
            }
        }
    }

    /// Relates `source` to `part` with a relationship of type `kind`, reusing one that already
    /// does, and returns its id.
    pub fn relate(&mut self, source: &str, kind: &str, part: &str) -> Result<String> {
        let mut rels = self.rels(source)?;
        let target = names::relative(source, part);
        if let Some(r) = rels.of_kind(kind).find(|r| !r.external && names::resolve(source, &r.target) == part) {
            return Ok(r.id.clone());
        }
        let id = rels.add(kind, target, false);
        self.put_rels(source, &rels);
        Ok(id)
    }

    /// Adds an external relationship (a hyperlink) from `source` and returns its id.
    pub fn relate_external(&mut self, source: &str, kind: &str, url: &str) -> Result<String> {
        let mut rels = self.rels(source)?;
        if let Some(r) = rels.of_kind(kind).find(|r| r.external && r.target == url) {
            return Ok(r.id.clone());
        }
        let id = rels.add(kind, url, true);
        self.put_rels(source, &rels);
        Ok(id)
    }
}

fn is_precompressed(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else { return false };
    ["png", "jpg", "jpeg", "gif", "webp", "wdp", "mp4", "m4v", "mov", "wmv", "webm", "m4a", "mp3", "wma", "woff2"]
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e))
}

fn write_all(zip: &mut ZipWriter<Cursor<Vec<u8>>>, data: &[u8]) -> Result<()> {
    zip.write_all(data).map_err(|e| Error::Zip(e.to_string()))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod perf_tests {
    use super::content_types::types;
    use super::rels::kind;
    use super::*;
    use crate::xml::{ns, Element};

    #[test]
    fn rels_cache_hits_and_invalidates_on_mutations() {
        let mut pkg = Package::new();
        pkg.put_xml("word/document.xml", &XmlDoc::new(Element::new(ns::W, "document")), types::DOCX_MAIN);
        pkg.relate("", kind::OFFICE_DOCUMENT, "word/document.xml").unwrap();
        let bytes = pkg.to_bytes().unwrap();

        let mut pkg = Package::read(&bytes).unwrap();
        let a = pkg.rels_shared("").unwrap();
        let b = pkg.rels_shared("").unwrap();
        assert!(Arc::ptr_eq(&a, &b), "repeated rels_shared calls reuse cached Relationships");

        // Replacing the .rels part invalidates the cached Relationships.
        let mut updated = (*a).clone();
        updated.add(kind::CORE_PROPERTIES, "docProps/core.xml", false);
        pkg.replace("_rels/.rels", updated.to_xml().to_bytes()).unwrap();
        let c = pkg.rels_shared("").unwrap();
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(c.0.len(), 2);

        // put() also invalidates the cache.
        pkg.put("_rels/.rels", a.to_xml().to_bytes(), types::RELS);
        let d = pkg.rels_shared("").unwrap();
        assert!(!Arc::ptr_eq(&c, &d));
        assert_eq!(d.0.len(), 1);

        // remove() clears the rels part.
        pkg.remove("_rels/.rels");
        assert!(pkg.rels_shared("").unwrap().0.is_empty());
    }

    #[test]
    fn xml_cache_evicts_lru_entries_and_respects_byte_caps() {
        let mut pkg = Package::new();
        for i in 0..4 {
            let root = Element::new(ns::W, "p").with_text(format!("part-{i}"));
            pkg.put_xml(&format!("word/p{i}.xml"), &XmlDoc::new(root), types::DOCX_MAIN);
        }
        // Entry limit of 2: touching p0 before inserting p2 evicts p1, not p0.
        pkg.xml_cache = Arc::new(Mutex::new(XmlCache::with_limits(2, 1 << 20, 1 << 20)));
        let p0 = pkg.xml_shared("word/p0.xml").unwrap();
        let _p1 = pkg.xml_shared("word/p1.xml").unwrap();
        assert!(Arc::ptr_eq(&p0, &pkg.xml_cached("word/p0.xml").unwrap()));
        let _p2 = pkg.xml_shared("word/p2.xml").unwrap();
        assert!(pkg.xml_cached("word/p0.xml").is_some(), "recently used entry stays");
        assert!(pkg.xml_cached("word/p1.xml").is_none(), "least recently used entry evicted");
        assert!(pkg.xml_cached("word/p2.xml").is_some());

        // Single entry above max_entry_bytes is shared while a caller holds it (avoiding repeated
        // parses during a pass) and released immediately once callers drop it.
        let huge_root = Element::new(ns::W, "p").with_text("x".repeat(4096));
        pkg.put_xml("word/huge.xml", &XmlDoc::new(huge_root), types::DOCX_MAIN);
        pkg.xml_cache = Arc::new(Mutex::new(XmlCache::with_limits(8, 2048, 1024)));
        {
            let held = pkg.xml_shared("word/huge.xml").unwrap();
            assert_eq!(held.root.text().len(), 4096);
            let again = pkg.xml_shared("word/huge.xml").unwrap();
            assert!(Arc::ptr_eq(&held, &again), "active oversized part is reused while held");
        }
        assert!(pkg.xml_cached("word/huge.xml").is_none(), "oversized part is not pinned once dropped");

        // Oversized comments before or after a tiny root count toward the byte limit and cannot
        // bypass the cache cap.
        let commented_before = format!("<!--{}--><w:p xmlns:w=\"{}\"/>", "c".repeat(4096), ns::W);
        let commented_after = format!("<w:p xmlns:w=\"{}\"/><!--{}-->", ns::W, "d".repeat(4096));
        pkg.put("word/comment-before.xml", commented_before.into_bytes(), types::DOCX_MAIN);
        pkg.put("word/comment-after.xml", commented_after.into_bytes(), types::DOCX_MAIN);
        assert!(pkg.xml_shared("word/comment-before.xml").unwrap().approx_bytes() > 4096);
        assert!(pkg.xml_cached("word/comment-before.xml").is_none());
        assert!(pkg.xml_shared("word/comment-after.xml").unwrap().approx_bytes() > 4096);
        assert!(pkg.xml_cached("word/comment-after.xml").is_none());

        // Byte cap evicts older entries so total cached bytes stay bounded.
        let a = Element::new(ns::W, "p").with_text("a".repeat(600));
        let b = Element::new(ns::W, "p").with_text("b".repeat(600));
        let c = Element::new(ns::W, "p").with_text("c".repeat(600));
        pkg.put_xml("word/a.xml", &XmlDoc::new(a), types::DOCX_MAIN);
        pkg.put_xml("word/b.xml", &XmlDoc::new(b), types::DOCX_MAIN);
        pkg.put_xml("word/c.xml", &XmlDoc::new(c), types::DOCX_MAIN);
        pkg.xml_cache = Arc::new(Mutex::new(XmlCache::with_limits(8, 1500, 1024)));
        let _ = pkg.xml_shared("word/a.xml").unwrap();
        let _ = pkg.xml_shared("word/b.xml").unwrap();
        let _ = pkg.xml_shared("word/c.xml").unwrap();
        let cache = pkg.xml_cache.lock().unwrap();
        assert!(cache.total_bytes <= 1500, "total_bytes {} exceeded 1500", cache.total_bytes);
        assert!(cache.entries.len() <= 2);
    }

    #[test]
    fn xml_cache_shares_across_clones_and_invalidates_on_mutations() {
        let mut pkg = Package::new();
        pkg.put_xml("word/document.xml", &XmlDoc::new(Element::new(ns::W, "document").with_text("v1")), types::DOCX_MAIN);
        let bytes = pkg.to_bytes().unwrap();

        let mut pkg = Package::read(&bytes).unwrap();
        assert!(pkg.xml_cached("word/document.xml").is_none());
        let first = pkg.xml_shared("word/document.xml").unwrap();
        let cloned = pkg.clone();
        assert!(Arc::ptr_eq(&first, &cloned.xml_shared("word/document.xml").unwrap()));

        // Mutating one clone invalidates only that clone without corrupting the other.
        pkg.put_xml("word/document.xml", &XmlDoc::new(Element::new(ns::W, "document").with_text("v2")), types::DOCX_MAIN);
        assert_eq!(pkg.xml_shared("word/document.xml").unwrap().root.text(), "v2");
        assert_eq!(cloned.xml_shared("word/document.xml").unwrap().root.text(), "v1");

        // replace() and remove() invalidate cleanly and evict immediately when no clone shares the cache.
        drop(cloned);
        pkg.replace("word/document.xml", XmlDoc::new(Element::new(ns::W, "document").with_text("v3")).to_bytes()).unwrap();
        assert!(pkg.xml_cached("word/document.xml").is_none());
        assert_eq!(pkg.xml_shared("word/document.xml").unwrap().root.text(), "v3");
        let v3_key = pkg.parts[pkg.find("word/document.xml").unwrap()].xml_key;
        pkg.remove("word/document.xml");
        assert!(pkg.xml_cached("word/document.xml").is_none());
        assert!(!pkg.xml_cache.lock().unwrap().entries.contains_key(&v3_key));
    }
}

#[cfg(test)]
thread_local! {
    /// How many packages this thread has read, for tests that a zip is read only once.
    pub(crate) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn name_hash(name: &str) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for byte in name.bytes() {
        hash.write_u8(byte.to_ascii_lowercase());
    }
    hash.finish()
}
