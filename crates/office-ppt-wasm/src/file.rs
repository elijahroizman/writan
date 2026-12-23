//! The compound file: its streams, and where the newest copy of each slide is.
//!
//! PowerPoint saves by adding to the end of the file, so an edited one still has the old copies of
//! its slides. Each save ends with a directory of what it wrote, and the newest entry for an object
//! is the one that counts ([MS-PPT] 2.1.2).

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use office_oxide::cfb::{parse_summary_information, CfbReader};

use super::records::{i32_at, kind, records, u32_at, Record};

/// What the header of the `Current User` stream says when the file is encrypted.
const ENCRYPTED: u32 = 0xF3D1_C4DF;

const PASSWORD: &str = "This presentation is protected with a password, and Writan can't open a protected .ppt file. \
                        Open it in PowerPoint or LibreOffice and save it without the password, and Writan can open that.";

pub struct File {
    pub stream: Vec<u8>,
    pub pictures: Vec<u8>,
    /// The deck's title and author.
    pub title: Option<String>,
    pub author: Option<String>,
    /// Where each object is in `stream`, by its number.
    objects: HashMap<u32, u32>,
    document: Option<usize>,
}

impl File {
    pub fn open(bytes: Vec<u8>) -> Result<File, String> {
        let mut cfb = CfbReader::new(Cursor::new(&bytes[..])).map_err(|e| format!("couldn't read this PowerPoint file: {e}"))?;
        // A file saved for both PowerPoint 95 and 97 has the newer copy in a folder of its own.
        let folder = ["PP97_DUALSTORAGE/", ""].into_iter().find(|f| cfb.find_entry_by_path(&format!("{f}PowerPoint Document")).is_some());
        let mut read = |name: &str| folder.and_then(|f| cfb.open_stream_by_path(&format!("{f}{name}")).ok()).unwrap_or_default();
        let stream = read("PowerPoint Document");
        let user = read("Current User");
        let pictures = read("Pictures");
        if folder.is_none() {
            let encrypted = cfb.find_entry("EncryptedPackage").is_some();
            return Err(if encrypted { PASSWORD } else { "this isn't a PowerPoint file" }.into());
        }
        let properties = cfb.open_stream("\u{5}SummaryInformation").ok().and_then(|s| parse_summary_information(&s)).unwrap_or_default();
        drop(cfb);
        drop(bytes);

        // The atom's own size, then the token, then where the newest save is described.
        let user = records(&user).next().map_or(&[][..], |r| r.data);
        if u32_at(user, 4) == Some(ENCRYPTED) {
            return Err(PASSWORD.into());
        }
        let edit = |at: usize| Record::at(&stream, at).filter(|r| r.kind == kind::USER_EDIT && r.data.len() >= 28);
        let newest = u32_at(user, 8).map(|at| at as usize).filter(|&at| edit(at).is_some()).or_else(|| last_edit(&stream));

        let mut file = File {
            title: properties.title,
            author: properties.author,
            objects: HashMap::new(),
            document: None,
            stream: Vec::new(),
            pictures,
        };
        let (mut at, mut seen) = (newest, HashSet::new());
        while let Some((offset, save)) = at.and_then(|at| Some((at, edit(at)?))) {
            if !seen.insert(offset) {
                break;
            }
            // Only an encrypted file has a last field, for its keys.
            if u32_at(save.data, 28).is_some_and(|keys| keys != 0) {
                return Err(PASSWORD.into());
            }
            let (earlier, directory, document) = (u32_at(save.data, 8), u32_at(save.data, 12), u32_at(save.data, 16));
            let directory = directory.unwrap_or(0) as usize;
            // Edits that share a directory add nothing after the first.
            if seen.insert(directory) {
                if let Some(directory) = Record::at(&stream, directory).filter(|r| r.kind == kind::PERSIST_DIRECTORY) {
                    file.add_objects(directory.data);
                }
            }
            if file.document.is_none() {
                file.document = document.and_then(|id| file.objects.get(&id)).map(|&at| at as usize);
            }
            at = earlier.filter(|&at| at != 0).map(|at| at as usize);
        }
        file.stream = stream;
        Ok(file)
    }

    /// Adds a directory's entries, unless a newer save has them.
    fn add_objects(&mut self, data: &[u8]) {
        let mut words = data.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b));
        while let Some(head) = words.next() {
            let (first, count) = (head & 0xF_FFFF, head >> 20);
            for (id, at) in (first..first + count).zip(words.by_ref()) {
                self.objects.entry(id).or_insert(at);
            }
        }
    }

    /// The object with this number, and where it is.
    pub fn object(&self, id: u32) -> Option<(u32, Record<'_>)> {
        let at = *self.objects.get(&id)?;
        Some((at, Record::at(&self.stream, at as usize)?))
    }

    /// The newest document record. Without a directory that leads to one, the last in the file.
    pub fn document(&self) -> Option<Record<'_>> {
        let is_document = |r: &Record| r.kind == kind::DOCUMENT;
        self.document
            .and_then(|at| Record::at(&self.stream, at))
            .filter(is_document)
            .or_else(|| records(&self.stream).filter(is_document).last())
    }
}

/// Where the last save is described, for a file whose `Current User` stream doesn't say.
fn last_edit(stream: &[u8]) -> Option<usize> {
    let (mut at, mut last) = (0, None);
    for r in records(stream) {
        if r.kind == kind::USER_EDIT && r.data.len() >= 28 && i32_at(r.data, 16).is_some() {
            last = Some(at);
        }
        at += 8 + r.data.len();
    }
    last
}
