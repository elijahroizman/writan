//! The file: its streams, where each table of it is, and its text, which is in pieces that can be in
//! any order ([MS-DOC] 2.4.1).

use std::io::Cursor;

use encoding_rs::WINDOWS_1252;
use office_legacy::records::{u16_at, u32_at};
use office_oxide::cfb::{parse_summary_information, CfbReader};

const PASSWORD: &str = "This document is protected with a password, and Writan can't open a protected .doc file. \
                        Open it in Word or LibreOffice and save it without the password, and Writan can open that.";
const TOO_OLD: &str = "This document is from Word 95 or older, and Writan can't open those. \
                       Open it in Word or LibreOffice and save it as .docx, and Writan can open that.";

/// The tables this reads, by their place in the list of them ([MS-DOC] 2.5.6).
#[derive(Clone, Copy)]
pub enum Table {
    Styles = 1,
    FootnoteRefs = 2,
    FootnoteText = 3,
    CommentRefs = 4,
    CommentText = 5,
    Sections = 6,
    Headers = 11,
    CharPages = 12,
    ParaPages = 13,
    Fonts = 15,
    BookmarkNames = 21,
    BookmarkStarts = 22,
    BookmarkEnds = 23,
    Settings = 31,
    Pieces = 33,
    CommentAuthors = 36,
    CommentRangeNames = 37,
    Shapes = 40,
    HeaderShapes = 41,
    CommentRangeStarts = 42,
    CommentRangeEnds = 43,
    EndnoteRefs = 46,
    EndnoteText = 47,
    Drawings = 50,
    Authors = 51,
    TextBoxes = 56,
    HeaderTextBoxes = 58,
    Lists = 73,
    ListOverrides = 74,
    CommentDates = 112,
}

/// The parts of the text, one after another in the file ([MS-DOC] 2.5.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Story {
    Main = 0,
    Footnotes = 1,
    Headers = 2,
    Comments = 4,
    Endnotes = 5,
    TextBoxes = 6,
    HeaderTextBoxes = 7,
}

pub struct Piece {
    /// Its first character's place in the document, and the one after its last.
    pub start: usize,
    pub end: usize,
    /// Where its bytes are in the main stream.
    pub at: usize,
    /// Two bytes to a character, not one.
    pub wide: bool,
    /// Formatting for all of it: one property, or a place in `File::changes`.
    pub change: u16,
}

impl Piece {
    pub fn byte(&self, character: usize) -> usize {
        self.at + (character - self.start) * if self.wide { 2 } else { 1 }
    }
}

pub struct File {
    pub main: Vec<u8>,
    tables: Vec<u8>,
    pub data: Vec<u8>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub text: Vec<u16>,
    pub pieces: Vec<Piece>,
    /// Formatting that whole pieces have.
    pub changes: Vec<Vec<u8>>,
    lengths: [usize; 8],
}

impl File {
    pub fn open(bytes: Vec<u8>) -> Result<File, String> {
        // Word 2 and 6 files need not be compound files.
        if !bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            let old = matches!(bytes.get(..2), Some([0xDB | 0xDC, 0xA5] | [0x9B | 0x99, 0xA5] | [0x31, 0xBE]));
            return Err(if old { TOO_OLD } else { "this isn't a Word document Writan can read" }.into());
        }
        let mut cfb = CfbReader::new(Cursor::new(&bytes[..])).map_err(|e| format!("couldn't read this Word document: {e}"))?;
        let main = match cfb.open_stream("WordDocument") {
            Ok(main) => main,
            Err(_) if cfb.find_entry("EncryptedPackage").is_some() => return Err(PASSWORD.into()),
            Err(_) => return Err("this isn't a Word document".into()),
        };
        let word = |at: usize| u16_at(&main, at).unwrap_or(0);
        if word(0) == 0xA5DC || word(2) < 0xC0 {
            return Err(TOO_OLD.into());
        }
        let flags = word(10);
        if flags & 0x100 != 0 {
            return Err(PASSWORD.into());
        }
        let (first, second) = if flags & 0x200 != 0 { ("1Table", "0Table") } else { ("0Table", "1Table") };
        let tables = cfb.open_stream(first).or_else(|_| cfb.open_stream(second)).unwrap_or_default();
        let data = cfb.open_stream("Data").unwrap_or_default();
        let properties = cfb.open_stream("\u{5}SummaryInformation").ok().and_then(|s| parse_summary_information(&s)).unwrap_or_default();
        let lengths = std::array::from_fn(|i| u32_at(&main, 0x4C + i * 4).unwrap_or(0) as usize);
        let mut file = File {
            main,
            tables,
            data,
            title: properties.title,
            author: properties.author,
            text: Vec::new(),
            pieces: Vec::new(),
            changes: Vec::new(),
            lengths,
        };
        file.read_pieces();
        if file.text.is_empty() {
            return Err("Writan can't find any text in this Word document. It may be damaged.".into());
        }
        Ok(file)
    }

    pub fn table(&self, table: Table) -> &[u8] {
        &self.tables[self.place(table)]
    }

    /// What's in the table stream from where a table ends: lists keep their levels there.
    pub fn after(&self, table: Table) -> &[u8] {
        &self.tables[self.place(table).end..]
    }

    fn place(&self, table: Table) -> std::ops::Range<usize> {
        let entry = 0x9A + table as usize * 8;
        // Older files list fewer.
        if table as usize >= u16_at(&self.main, 0x98).unwrap_or(0) as usize {
            return 0..0;
        }
        let (at, len) = (u32_at(&self.main, entry).unwrap_or(0) as usize, u32_at(&self.main, entry + 4).unwrap_or(0) as usize);
        let at = at.min(self.tables.len());
        at..at + len.min(self.tables.len() - at)
    }

    /// Where a story's characters are.
    pub fn story(&self, story: Story) -> std::ops::Range<usize> {
        let before: usize = self.lengths[..story as usize].iter().fold(0, |sum, n| sum.saturating_add(*n));
        let start = before.min(self.text.len());
        start..before.saturating_add(self.lengths[story as usize]).min(self.text.len()).max(start)
    }

    fn read_pieces(&mut self) {
        let all = self.table(Table::Pieces).to_vec();
        let mut clx = &all[..];
        let mut list = Vec::new();
        while let Some(kind) = clx.first() {
            match kind {
                1 => {
                    let len = u16_at(clx, 1).unwrap_or(0) as usize;
                    let end = (3 + len).min(clx.len());
                    self.changes.push(clx[3.min(end)..end].to_vec());
                    clx = &clx[end..];
                }
                2 => {
                    list = clx[5.min(clx.len())..].to_vec();
                    break;
                }
                _ => break,
            }
        }
        // Text never takes more characters than the file has bytes. A file that says so repeats itself.
        let most = self.main.len();
        let (starts, entries) = plc(&list, 8);
        for (i, entry) in entries.iter().enumerate() {
            let (start, end) = (starts[i], starts[i + 1].min(most));
            let place = u32_at(entry, 2).unwrap_or(0);
            let wide = place & 0x4000_0000 == 0;
            let at = (place & 0x3FFF_FFFF) as usize / if wide { 1 } else { 2 };
            if start != self.text.len() || end <= start {
                break;
            }
            let bytes = self.main.get(at..).unwrap_or(&[]);
            let count = end - start;
            if wide {
                self.text.extend(bytes.as_chunks::<2>().0.iter().take(count).map(|b| u16::from_le_bytes(*b)));
            } else {
                let bytes = &bytes[..count.min(bytes.len())];
                self.text.extend(WINDOWS_1252.decode_without_bom_handling(bytes).0.encode_utf16());
            }
            // Text past the end of a file cut short.
            self.text.resize(end, 0);
            self.pieces.push(Piece { start, end, at, wide, change: u16_at(entry, 6).unwrap_or(0) });
        }
    }

    pub fn piece(&self, character: usize) -> Option<&Piece> {
        let i = self.pieces.partition_point(|p| p.end <= character);
        self.pieces.get(i).filter(|p| p.start <= character)
    }
}

/// A table of places in the text and what's at each (`PLC`): one more place than there are entries, each
/// `size` bytes long.
pub fn plc(data: &[u8], size: usize) -> (Vec<usize>, Vec<&[u8]>) {
    let count = data.len().saturating_sub(4) / (4 + size);
    if count == 0 {
        return (Vec::new(), Vec::new());
    }
    let (starts, entries) = data.split_at((count + 1) * 4);
    let starts = starts.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b) as usize).collect();
    let entries = if size == 0 { vec![&[][..]; count] } else { entries.chunks_exact(size).take(count).collect() };
    (starts, entries)
}

/// A list of texts (`STTB`), and the data after each.
pub fn strings(data: &[u8]) -> Vec<(String, &[u8])> {
    let wide = u16_at(data, 0) == Some(0xFFFF);
    let mut at = if wide { 2 } else { 0 };
    let count = u16_at(data, at).unwrap_or(0) as usize;
    let extra = u16_at(data, at + 2).unwrap_or(0) as usize;
    at += 4;
    let mut out = Vec::new();
    for _ in 0..count {
        let len = if wide { u16_at(data, at).map(|n| n as usize * 2) } else { data.get(at).map(|n| *n as usize) };
        let Some(len) = len else { break };
        at += if wide { 2 } else { 1 };
        let Some(bytes) = data.get(at..at + len) else { break };
        let text = if wide { utf16(bytes) } else { WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned() };
        at += len;
        out.push((text, data.get(at..at + extra).unwrap_or(&[])));
        at += extra;
    }
    out
}

pub fn utf16(data: &[u8]) -> String {
    let units: Vec<u16> = data.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    String::from_utf16_lossy(&units)
}
