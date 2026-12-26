//! The records an old workbook is made of ([MS-XLS] 2.1.4): a number, a length, and that many bytes.
//! One that needs more has the rest in `Continue` records after it.
//!
//! Nothing here trusts a length: a record that says it's longer than the file ends with it.

use encoding_rs::Encoding;
use office_legacy::records::u16_at;

/// Record numbers. Those with a 2 or a 4 in front in Excel 3 and 4 are the same record.
pub mod id {
    pub const FORMULA: u16 = 0x06;
    pub const EOF: u16 = 0x0A;
    pub const CALC_COUNT: u16 = 0x0C;
    pub const CALC_MODE: u16 = 0x0D;
    pub const PRECISION: u16 = 0x0E;
    pub const DELTA: u16 = 0x10;
    pub const ITERATION: u16 = 0x11;
    pub const PROTECT: u16 = 0x12;
    pub const PASSWORD: u16 = 0x13;
    pub const HEADER: u16 = 0x14;
    pub const FOOTER: u16 = 0x15;
    pub const EXTERN_SHEET: u16 = 0x17;
    pub const NAME: u16 = 0x18;
    pub const COL_BREAKS: u16 = 0x1A;
    pub const ROW_BREAKS: u16 = 0x1B;
    pub const NOTE: u16 = 0x1C;
    pub const SELECTION: u16 = 0x1D;
    pub const DATE_1904: u16 = 0x22;
    pub const EXTERN_NAME: u16 = 0x23;
    pub const COL_WIDTH: u16 = 0x24;
    pub const LEFT_MARGIN: u16 = 0x26;
    pub const BOTTOM_MARGIN: u16 = 0x29;
    pub const PRINT_HEADINGS: u16 = 0x2A;
    pub const PRINT_GRIDLINES: u16 = 0x2B;
    pub const FILE_PASS: u16 = 0x2F;
    pub const FONT: u16 = 0x31;
    pub const CONTINUE: u16 = 0x3C;
    pub const WINDOW_1: u16 = 0x3D;
    pub const WINDOW_2: u16 = 0x3E;
    pub const PANE: u16 = 0x41;
    pub const CODE_PAGE: u16 = 0x42;
    pub const DEFAULT_COL_WIDTH: u16 = 0x55;
    pub const CACHED_SHEET: u16 = 0x59;
    pub const CACHED_CELLS: u16 = 0x5A;
    pub const OBJECT: u16 = 0x5D;
    pub const PROTECT_OBJECTS: u16 = 0x63;
    pub const COL_INFO: u16 = 0x7D;
    pub const SHEET_OPTIONS: u16 = 0x81;
    pub const CENTER_ACROSS: u16 = 0x83;
    pub const CENTER_DOWN: u16 = 0x84;
    pub const SHEET: u16 = 0x85;
    pub const PALETTE: u16 = 0x92;
    pub const STANDARD_WIDTH: u16 = 0x99;
    pub const FILTER_INFO: u16 = 0x9D;
    pub const FILTER: u16 = 0x9E;
    pub const ZOOM: u16 = 0xA0;
    pub const PAGE_SETUP: u16 = 0xA1;
    pub const MULTI_RK: u16 = 0xBD;
    pub const MULTI_BLANK: u16 = 0xBE;
    pub const RICH_LABEL: u16 = 0xD6;
    pub const PROTECT_SCENARIOS: u16 = 0xDD;
    pub const XF: u16 = 0xE0;
    pub const MERGED: u16 = 0xE5;
    pub const BACKGROUND: u16 = 0xE9;
    pub const DRAWING_GROUP: u16 = 0xEB;
    pub const DRAWING: u16 = 0xEC;
    pub const SHARED_STRINGS: u16 = 0xFC;
    pub const LABEL_SHARED: u16 = 0xFD;
    pub const SUP_BOOK: u16 = 0x1AE;
    pub const CONDITIONAL: u16 = 0x1B0;
    pub const CONDITION: u16 = 0x1B1;
    pub const TEXT_OBJECT: u16 = 0x1B6;
    pub const HYPERLINK: u16 = 0x1B8;
    pub const VALIDATION: u16 = 0x1BE;
    pub const BLANK: u16 = 0x201;
    pub const NUMBER: u16 = 0x203;
    pub const LABEL: u16 = 0x204;
    pub const BOOL_OR_ERROR: u16 = 0x205;
    pub const STRING: u16 = 0x207;
    pub const ROW: u16 = 0x208;
    pub const ARRAY: u16 = 0x221;
    pub const DEFAULT_ROW_HEIGHT: u16 = 0x225;
    pub const TABLE: u16 = 0x236;
    pub const RK: u16 = 0x27E;
    pub const STYLE: u16 = 0x293;
    pub const FORMAT: u16 = 0x41E;
    pub const SHARED_FORMULA: u16 = 0x4BC;
    pub const HYPERLINK_TIP: u16 = 0x800;
    pub const SHEET_EXT: u16 = 0x862;
    pub const FEATURE: u16 = 0x867;
    pub const CONDITIONAL_12: u16 = 0x879;
    pub const CONDITION_12: u16 = 0x87A;
    pub const CONDITION_EXT: u16 = 0x87B;
    pub const XF_EXT: u16 = 0x87D;
    pub const FILTER_12: u16 = 0x87E;
    pub const NAME_NOTE: u16 = 0x894;
    pub const THEME: u16 = 0x896;
    pub const HEADER_FOOTER: u16 = 0x89C;
}

#[derive(Clone, Copy, Debug)]
pub struct Rec<'a> {
    pub id: u16,
    pub data: &'a [u8],
    /// Where it starts in the stream.
    pub at: usize,
}

/// The records from a place in the stream on.
#[derive(Clone)]
pub struct Recs<'a> {
    stream: &'a [u8],
    pub at: usize,
}

impl<'a> Recs<'a> {
    pub fn new(stream: &'a [u8], at: usize) -> Recs<'a> {
        Recs { stream, at }
    }

    pub fn peek(&self) -> Option<Rec<'a>> {
        self.clone().next()
    }

    /// The next record, if it's this one.
    pub fn next_if(&mut self, id: u16) -> Option<Rec<'a>> {
        let next = self.peek().filter(|r| r.id == id)?;
        self.at = next.at + 4 + next.data.len();
        Some(next)
    }

    /// A record's data with that of the `Continue` records after it, in pieces.
    pub fn pieces(&mut self, first: Rec<'a>) -> Pieces<'a> {
        let mut all = vec![first.data];
        while let Some(more) = self.next_if(id::CONTINUE) {
            all.push(more.data);
        }
        Pieces::new(all)
    }

    /// The same in one.
    pub fn whole(&mut self, first: Rec<'a>) -> Vec<u8> {
        self.pieces(first).list.concat()
    }

    /// Goes past the substream that `Bof`, which has been read, started, and those in it.
    pub fn skip_substream(&mut self) {
        let mut open = 1;
        while open > 0 {
            match self.next() {
                Some(r) if is_start(r.id) => open += 1,
                Some(r) if r.id == id::EOF => open -= 1,
                Some(_) => {}
                None => return,
            }
        }
    }
}

impl<'a> Iterator for Recs<'a> {
    type Item = Rec<'a>;

    fn next(&mut self) -> Option<Rec<'a>> {
        let (id, len) = (u16_at(self.stream, self.at)?, u16_at(self.stream, self.at + 2)? as usize);
        let rest = &self.stream[self.at + 4..];
        let rec = Rec { id, data: &rest[..len.min(rest.len())], at: self.at };
        self.at += 4 + rec.data.len();
        Some(rec)
    }
}

/// `Bof`, whose number has the version in it.
pub fn is_start(id: u16) -> bool {
    matches!(id, 0x09 | 0x209 | 0x409 | 0x809)
}

/// A record's data cut where `Continue` records start, read one value after another. Only text can go on
/// from one to the next in the middle, and says there again how wide its characters are.
#[derive(Clone)]
pub struct Pieces<'a> {
    pub list: Vec<&'a [u8]>,
    piece: usize,
    at: usize,
}

impl<'a> Pieces<'a> {
    pub fn new(list: Vec<&'a [u8]>) -> Pieces<'a> {
        Pieces { list, piece: 0, at: 0 }
    }

    /// What's left of this piece, or of the next when there's nothing.
    fn rest(&mut self) -> Option<&'a [u8]> {
        loop {
            let piece: &'a [u8] = self.list.get(self.piece).copied()?;
            if self.at < piece.len() {
                return Some(&piece[self.at..]);
            }
            self.piece += 1;
            self.at = 0;
        }
    }

    pub fn skip(&mut self, mut n: usize) -> Option<()> {
        while n > 0 {
            let some = self.rest()?.len().min(n);
            self.at += some;
            n -= some;
        }
        Some(())
    }

    pub fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut out = [0; N];
        for b in &mut out {
            *b = self.rest()?[0];
            self.at += 1;
        }
        Some(out)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.bytes::<1>().map(|b| b[0])
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.bytes().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_le_bytes)
    }

    /// `count` characters, two bytes each when `wide`.
    pub fn chars(&mut self, count: usize, mut wide: bool) -> Option<Vec<u16>> {
        let mut out: Vec<u16> = Vec::with_capacity(count.min(0x1_0000));
        while out.len() < count {
            let piece: &'a [u8] = self.list.get(self.piece).copied()?;
            if self.at >= piece.len() {
                self.piece += 1;
                self.at = 1;
                wide = self.list.get(self.piece)?.first()? & 1 != 0;
                continue;
            }
            let rest = &piece[self.at..];
            let left = count - out.len();
            if wide {
                let n = left.min(rest.len() / 2);
                out.extend(rest[..n * 2].as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)));
                // A character is never cut in two; a damaged one is dropped.
                self.at += if n == 0 { rest.len() } else { n * 2 };
            } else {
                let n = left.min(rest.len());
                out.extend(rest[..n].iter().map(|b| *b as u16));
                self.at += n;
            }
        }
        Some(out)
    }

    /// Text with its length in front (`XLUnicodeRichExtendedString`), and where its fonts change.
    pub fn rich(&mut self) -> Option<(String, Vec<(u16, u16)>)> {
        let count = self.u16()? as usize;
        let flags = self.u8()?;
        let runs = if flags & 8 != 0 { self.u16()? } else { 0 };
        let more = if flags & 4 != 0 { self.u32()? } else { 0 };
        let text = String::from_utf16_lossy(&self.chars(count, flags & 1 != 0)?);
        let runs = (0..runs).map_while(|_| Some((self.u16()?, self.u16()?))).collect();
        self.skip(more as usize);
        Some((text, runs))
    }
}

/// How a file keeps its text: in a code page up to Excel 95, then in Unicode.
#[derive(Clone, Copy)]
pub struct Letters {
    pub unicode: bool,
    pub page: &'static Encoding,
}

impl Letters {
    /// The encoding for a code page's number ([MS-XLS] 2.4.52).
    pub fn page(n: u16) -> &'static Encoding {
        match n {
            367 | 437 | 850 | 0x8001 | 1252 => encoding_rs::WINDOWS_1252,
            874 => encoding_rs::WINDOWS_874,
            932 => encoding_rs::SHIFT_JIS,
            936 => encoding_rs::GBK,
            949 => encoding_rs::EUC_KR,
            950 => encoding_rs::BIG5,
            866 => encoding_rs::IBM866,
            1250 => encoding_rs::WINDOWS_1250,
            1251 => encoding_rs::WINDOWS_1251,
            1253 => encoding_rs::WINDOWS_1253,
            1254 => encoding_rs::WINDOWS_1254,
            1255 => encoding_rs::WINDOWS_1255,
            1256 => encoding_rs::WINDOWS_1256,
            1257 => encoding_rs::WINDOWS_1257,
            1258 => encoding_rs::WINDOWS_1258,
            10000 | 0x8000 => encoding_rs::MACINTOSH,
            10007 => encoding_rs::X_MAC_CYRILLIC,
            _ => encoding_rs::WINDOWS_1252,
        }
    }

    pub fn decode(&self, bytes: &[u8]) -> String {
        self.page.decode_without_bom_handling(bytes).0.into_owned()
    }

    /// `count` characters, after a byte that says how wide they are in newer files.
    pub fn text(&self, data: &mut office_legacy::records::Bytes, count: usize) -> Option<String> {
        if !self.unicode {
            return data.take(count).map(|b| self.decode(b));
        }
        let wide = data.take(1)?[0] & 1 != 0;
        let bytes = data.take(if wide { count * 2 } else { count })?;
        Some(if wide { utf16(bytes) } else { bytes.iter().map(|b| *b as char).collect() })
    }

    /// Text with its length in front, in one byte (`short`) or two.
    pub fn counted(&self, data: &mut office_legacy::records::Bytes, short: bool) -> Option<String> {
        let count = if short { data.take(1)?[0] as usize } else { data.u16()? as usize };
        self.text(data, count)
    }
}

/// UTF-16 text, all of it.
pub fn utf16(bytes: &[u8]) -> String {
    char::decode_utf16(bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}
