//! Works around lost text in `office_oxide` 0.1.16 (0.1.17 has it too).
//!
//! A placeholder's text is kept in the presentation's slide list, and its shape holds only the
//! text's number on that slide ([MS-PPT] `OutlineTextRefAtom`). Every text header counts, but an
//! empty placeholder can have a header with no text record after it, and `office_oxide` numbers the
//! text records instead. Then every later text on the slide is off by one: it's dropped, or shows
//! in another placeholder.
//!
//! So each such header is given the empty text record it lacks, in the file's bytes, before
//! `office_oxide` reads them. It takes the place of the start of the spelling record that follows
//! the header (`TextSpecialInfoAtom`), which the conversion doesn't use, so nothing moves.

use std::io::Cursor;

use office_oxide::cfb::{CfbHeader, CfbReader, MAX_REG_SECT};

const DOCUMENT: u16 = 0x03E8;
const SLIDE_LIST: u16 = 0x0FF0;
const TEXT_HEADER: u16 = 0x0F9F;
const TEXT_BYTES: u16 = 0x0FA8;
const SPECIAL_INFO: u16 = 0x0FAA;

/// Gives every text header in the slide lists of a `.ppt` file its text record. A file this can't
/// find its way in is left as it is, for the reader to report.
///
/// `office_oxide` doesn't say where in the file it read a stream's bytes, so this works that out
/// and then has it read the stream again. Unless it finds exactly the changes meant, they're undone.
pub fn number_empty_texts(file: &mut [u8]) {
    if let Some(plan) = plan(file) {
        plan.apply(file);
    }
}

impl Plan {
    /// Makes the changes, if that gives the stream they're meant to. Else the file is as it was.
    fn apply(&self, file: &mut [u8]) -> bool {
        let swap = |file: &mut [u8], to: fn(&Change) -> u8| self.changes.iter().for_each(|c| file[c.at] = to(c));
        swap(file, |c| c.new);
        let right = main_stream(file).is_some_and(|(_, stream)| stream == self.expected);
        if !right {
            swap(file, |c| c.old);
        }
        right
    }
}

/// One byte to change in the file.
struct Change {
    at: usize,
    old: u8,
    new: u8,
}

struct Plan {
    changes: Vec<Change>,
    /// The main stream once they're made.
    expected: Vec<u8>,
}

/// The stream `office_oxide` reads a deck from (see `PptDocument::from_reader`): its first sector
/// and its bytes. None for one small enough to be in the small-stream area, which no real deck's is.
fn main_stream(file: &[u8]) -> Option<(u32, Vec<u8>)> {
    let mut cfb = CfbReader::new(Cursor::new(file)).ok()?;
    let index = cfb.find_entry_by_path("PP97_DUALSTORAGE/PowerPoint Document").or_else(|| cfb.find_entry("PowerPoint Document"))?;
    let (start, size) = cfb.entries().get(index).map(|e| (e.start_sector, e.stream_size))?;
    if size < u64::from(cfb.header().mini_stream_cutoff) {
        return None;
    }
    Some((start, cfb.read_stream_by_index(index).ok()?))
}

fn plan(file: &[u8]) -> Option<Plan> {
    let (start, mut stream) = main_stream(file)?;
    let edits = missing_texts(&stream);
    if edits.is_empty() {
        return None;
    }
    let places = Places::of(file, &CfbHeader::parse(file).ok()?, start)?;
    let mut changes = Vec::with_capacity(edits.len() * 16);
    for (from, bytes) in edits {
        for (i, new) in bytes.into_iter().enumerate() {
            let at = places.offset(from + i)?;
            changes.push(Change { at, old: *file.get(at)?, new });
            *stream.get_mut(from + i)? = new;
        }
    }
    Some(Plan { changes, expected: stream })
}

/// The direct children in a run of records: each one's type, start and length without its header.
fn records(stream: &[u8], range: std::ops::Range<usize>) -> impl Iterator<Item = (u16, usize, usize)> + '_ {
    let mut at = range.start;
    std::iter::from_fn(move || {
        let head = stream.get(at..at + 8).filter(|_| at + 8 <= range.end)?;
        let kind = u16::from_le_bytes([head[2], head[3]]);
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let start = at;
        at = at.checked_add(8)?.checked_add(len).filter(|&end| end <= range.end)?;
        Some((kind, start, len))
    })
}

/// Where in the stream an empty text record goes, and its bytes with the shortened record after it.
fn missing_texts(stream: &[u8]) -> Vec<(usize, [u8; 16])> {
    let mut edits = Vec::new();
    let inside = |(_, start, len): (u16, usize, usize)| start + 8..start + 8 + len;
    for document in records(stream, 0..stream.len()).filter(|r| r.0 == DOCUMENT) {
        for list in records(stream, inside(document)).filter(|r| r.0 == SLIDE_LIST) {
            let mut after_header = false;
            for (kind, start, len) in records(stream, inside(list)) {
                if after_header && kind == SPECIAL_INFO && len >= 8 {
                    let mut bytes = [0; 16];
                    bytes[2..4].copy_from_slice(&TEXT_BYTES.to_le_bytes());
                    bytes[10..12].copy_from_slice(&SPECIAL_INFO.to_le_bytes());
                    bytes[12..16].copy_from_slice(&(len as u32 - 8).to_le_bytes());
                    edits.push((start, bytes));
                }
                after_header = kind == TEXT_HEADER;
            }
        }
    }
    edits
}

/// Where a stream's bytes are in its file: its sectors, in order.
struct Places {
    sectors: Vec<u64>,
    size: usize,
}

impl Places {
    fn of(file: &[u8], header: &CfbHeader, start: u32) -> Option<Places> {
        let size = header.sector_size;
        let word = |sector: u32, i: usize| {
            let at = usize::try_from(header.sector_offset(sector)).ok()?.checked_add(i * 4)?;
            Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?))
        };
        // The sectors that hold the allocation table: 109 are listed in the header, and a larger
        // file (over 7 MB) lists the rest in a chain of sectors of their own.
        let mut table = header.header_difat.clone();
        let mut more = header.first_difat_sector;
        for _ in 0..file.len() / size {
            if more > MAX_REG_SECT {
                break;
            }
            for i in 0..size / 4 - 1 {
                table.push(word(more, i)?);
            }
            more = word(more, size / 4 - 1)?;
        }
        let mut sectors = Vec::new();
        let mut sector = start;
        // As many as fit in the file, in case the chain goes round.
        while sector <= MAX_REG_SECT && sectors.len() <= file.len() / size {
            sectors.push(header.sector_offset(sector));
            sector = word(*table.get(sector as usize / (size / 4))?, sector as usize % (size / 4))?;
        }
        Some(Places { sectors, size })
    }

    fn offset(&self, at: usize) -> Option<usize> {
        Some(usize::try_from(*self.sectors.get(at / self.size)?).ok()? + at % self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_that_land_elsewhere_are_undone() {
        let original = include_bytes!("../../../tests/stress/samples/legacy.ppt");
        let mut file = original.to_vec();
        let mut plan = plan(&file).unwrap();
        // One byte in another sector, as if the file's allocation table was read differently.
        plan.changes[3].at += 512;
        plan.changes[3].old = file[plan.changes[3].at];
        plan.changes[3].new = !plan.changes[3].old;
        assert!(!plan.apply(&mut file));
        assert!(file == original);
        number_empty_texts(&mut file);
        assert!(file != original);
    }
}
