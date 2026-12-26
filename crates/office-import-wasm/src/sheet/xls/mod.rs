//! Excel 97 to 2003 workbooks (`.xls`, [MS-XLS]), and those of Excel 2 to 95 as far as their values,
//! formulas and basic formatting.
//!
//! - [`biff`] reads the records, and [`crypt`] those of a file that opens without asking for a password.
//! - [`Globals`] has what the whole workbook shares: its sheets, names, fonts and styles.
//! - [`sheet`] reads a sheet, [`rules`] its conditional formats, lists and filters, [`drawing`] what's
//!   drawn on it, and [`chart`] its charts.

mod biff;
mod chart;
mod crypt;
mod drawing;
mod look;
mod rules;
mod sheet;

use std::cell::Cell;
use std::io::Cursor;

use office_legacy::picture::Store;
use office_legacy::records::{kind, records, u16_at, Bytes};
use office_oxide::cfb::{parse_summary_information, CfbReader};

use self::biff::{id, is_start, Letters, Pieces, Recs};
use super::book::*;
use super::formula::{self, new_name, prefix, Decoder, From, Grid, Prefix, Refs, Sheets};
use look::Looks;

const PASSWORD: &str = "This workbook is protected with a password, and Writan can't open a protected .xls file. \
                        Open it in Excel or LibreOffice and save it without the password, and Writan can open that.";
const NOT_EXCEL: &str = "this isn't an Excel workbook";
/// The most sheets to read. Excel's own files have far fewer.
const MOST_SHEETS: usize = 4096;

pub fn convert(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    // Another kind of workbook with this name. Excel opens those too, and so can Writan.
    if bytes.starts_with(b"PK") {
        return super::zipped(bytes);
    }
    let (mut book, mut parts) = (Book::new(), Parts::default());
    let stream = if bytes.starts_with(&office_oxide::cfb::CFB_SIGNATURE) {
        let mut cfb = CfbReader::new(Cursor::new(&bytes[..])).map_err(|e| format!("couldn't read this Excel file: {e}"))?;
        // A file saved for both Excel 95 and 97 has a stream for each.
        let name = ["Workbook", "Book", "WORKBOOK", "BOOK"].into_iter().find(|n| cfb.find_entry(n).is_some());
        let Some(name) = name else {
            return Err(if cfb.find_entry("EncryptedPackage").is_some() { PASSWORD } else { NOT_EXCEL }.into());
        };
        let properties = cfb.open_stream("\u{5}SummaryInformation").ok().and_then(|s| parse_summary_information(&s)).unwrap_or_default();
        (book.title, book.author) = (properties.title, properties.author);
        cfb.open_stream(name).map_err(|e| format!("couldn't read this Excel file: {e}"))?
    } else {
        // Up to Excel 4 a workbook was only its records.
        bytes
    };
    let stream = crypt::open(stream).ok_or(PASSWORD)?;
    let start = Recs::new(&stream, 0).next().filter(|r| is_start(r.id)).ok_or(NOT_EXCEL)?;
    let version = match start.id {
        0x09 => 2,
        0x209 => 3,
        0x409 => 4,
        _ if u16_at(start.data, 0) == Some(0x600) => 8,
        _ => 5,
    };
    let mut globals = Globals::read(&stream, version, &mut book);
    let list = globals.sheets.iter().filter(|s| s.new.is_some()).map(|s| (s.at, s.name.clone(), s.shown)).collect::<Vec<_>>();
    let pictures = std::mem::take(&mut globals.pictures);
    let list_of_pictures = records(&pictures).next().and_then(|r| r.child(kind::PICTURES));
    let mut store = Store::read(list_of_pictures, &[]);
    for (at, name, shown) in list {
        let n = book.sheets.len();
        let mut sheet = sheet::read(&globals, at, n, &mut book, &mut parts, &mut store);
        (sheet.name, sheet.shown) = (name, shown);
        book.sheets.push(sheet);
    }
    if book.sheets.is_empty() {
        return Err("Writan can't find any sheets in this workbook. It may have only macros.".into());
    }
    super::write::write(book, parts)
}

/// A sheet as the workbook lists it.
struct Listed {
    /// Its name in the new file.
    name: String,
    at: usize,
    shown: Shown,
    /// Its place in the new file, unless it's a kind that has none.
    new: Option<usize>,
}

/// Where a reference outside its sheet leads ([MS-XLS] 2.4.271).
enum File {
    This,
    AddIns(Vec<String>),
    /// Another workbook: its number among them, its sheets, and its names with the sheet that has them.
    Other(usize, Vec<String>, Vec<(String, Option<usize>)>),
    /// A live link to another program, which a new file can't have.
    Live,
}

/// A name's own record, before its formula is read.
struct Named<'a> {
    name: String,
    sheet: Option<usize>,
    hidden: bool,
    /// A macro or a function: it has no formula, but others can call it.
    called: bool,
    tokens: &'a [u8],
    extra: &'a [u8],
    note: String,
}

pub struct Globals<'a> {
    stream: &'a [u8],
    version: u8,
    letters: Letters,
    sheets: Vec<Listed>,
    links: Links,
    looks: Looks,
    /// The list of pictures all sheets show (`OfficeArtDggContainer`).
    pictures: Vec<u8>,
    /// How much more text formulas may come to.
    room: Cell<usize>,
    /// Where each sheet's filter is, by its place in the file.
    filters: Vec<(usize, Area)>,
}

/// What formulas refer to by number.
struct Links {
    letters: Letters,
    /// This workbook's sheets by their place in the file.
    sheets: Vec<Option<String>>,
    files: Vec<File>,
    /// `ExternSheet`: a file, and its first and last sheet.
    places: Vec<(u16, i16, i16)>,
    names: Vec<Option<String>>,
    /// Excel 5's: each one's sheet in this workbook if that's what it is, and the names it has.
    old: Vec<(Option<String>, Vec<String>)>,
}

impl Refs for Links {
    fn name(&self, n: u32) -> Option<String> {
        self.names.get(n.checked_sub(1)? as usize)?.clone()
    }

    fn outside_name(&self, sheets: Sheets, n: u32) -> Option<String> {
        let at = n.checked_sub(1)? as usize;
        let n = match sheets {
            Sheets::Listed(n) => n as usize,
            Sheets::Old(file, ..) => {
                return if file < 0 { self.name(n) } else { formula::function(self.old.get(file as usize - 1)?.1.get(at)?) };
            }
        };
        let (file, first, _) = *self.places.get(n)?;
        match self.files.get(file as usize)? {
            File::This => {
                let name = self.names.get(at)?.clone()?;
                let sheet = usize::try_from(first).ok().and_then(|n| self.sheets.get(n)?.as_deref());
                Some(sheet.map(|s| prefix(None, s, None)).unwrap_or_default() + &name)
            }
            File::AddIns(names) => names.get(at).cloned(),
            File::Other(n, sheets, names) => {
                let (name, sheet) = names.get(at)?;
                Some(match sheet.and_then(|s| sheets.get(s)) {
                    Some(s) => prefix(Some(*n), s, None) + name,
                    None => format!("[{n}]!{name}"),
                })
            }
            File::Live => None,
        }
    }

    fn sheets(&self, sheets: Sheets) -> Option<Prefix> {
        let of = |n: u16| self.sheets.get(n as usize)?.as_deref();
        let (file, first, last) = match sheets {
            Sheets::Listed(n) => *self.places.get(n as usize)?,
            Sheets::Old(file, first, last) if file < 0 => {
                return Some(match first {
                    0xFFFF => Prefix::Gone,
                    _ => Prefix::Is(prefix(None, of(first)?, Some(of(last)?))),
                });
            }
            Sheets::Old(file, ..) => {
                let own = self.old.get(usize::try_from(file).ok()?.checked_sub(1)?)?.0.as_deref()?;
                return Some(Prefix::Is(prefix(None, own, None)));
            }
        };
        let (Ok(first), Ok(last)) = (u16::try_from(first), u16::try_from(last)) else { return Some(Prefix::Gone) };
        match self.files.get(file as usize)? {
            File::This => Some(Prefix::Is(prefix(None, of(first)?, Some(of(last)?)))),
            File::Other(n, sheets, _) => Some(Prefix::Is(prefix(Some(*n), sheets.get(first as usize)?, Some(sheets.get(last as usize)?)))),
            _ => None,
        }
    }

    fn text(&self, bytes: &[u8]) -> String {
        self.letters.decode(bytes)
    }
}

impl<'a> Globals<'a> {
    fn grid(&self) -> Grid {
        if self.version == 8 {
            Grid::Biff8
        } else {
            Grid::Old(self.version)
        }
    }

    fn formula(&self, tokens: &[u8], extra: &[u8], at: (u32, u32), from: From) -> Option<String> {
        Decoder { grid: self.grid(), refs: &self.links, room: &self.room }.formula(tokens, extra, at, from)
    }

    fn read(stream: &'a [u8], version: u8, book: &mut Book) -> Globals<'a> {
        let page = Recs::new(stream, 0).take_while(|r| r.id != id::EOF).find(|r| r.id == id::CODE_PAGE);
        let page = page.and_then(|r| u16_at(r.data, 0)).map_or(encoding_rs::WINDOWS_1252, Letters::page);
        let letters = Letters { unicode: version == 8, page };
        let mut out = Globals {
            stream,
            version,
            letters,
            sheets: Vec::new(),
            links: Links { letters, sheets: Vec::new(), files: Vec::new(), places: Vec::new(), names: Vec::new(), old: Vec::new() },
            looks: Looks::new(version, letters),
            pictures: Vec::new(),
            room: Cell::new(formula::ALL),
            filters: Vec::new(),
        };
        let mut found: Vec<(String, usize, Shown, bool)> = Vec::new();
        let mut names: Vec<Named> = Vec::new();
        // The sheet of the values that come next, of the workbook that's last in the list.
        let mut cached = 0;
        let mut recs = Recs::new(stream, 0);
        recs.next();
        while let Some(rec) = recs.next() {
            let mut data = Bytes(rec.data);
            match rec.id {
                id::EOF => break,
                _ if is_start(rec.id) => recs.skip_substream(),
                id::DATE_1904 => book.from_1904 = u16_at(rec.data, 0) == Some(1),
                id::WINDOW_1 => book.active = u16_at(rec.data, 10).unwrap_or(0) as usize,
                id::PRECISION => book.as_shown = u16_at(rec.data, 0) == Some(0),
                id::PROTECT if version >= 5 => book.locked = u16_at(rec.data, 0) == Some(1),
                id::SHEET if version >= 5 => {
                    if let Some(sheet) = out.listed(&mut data) {
                        found.push(sheet);
                    }
                }
                id::SHARED_STRINGS => {
                    let mut pieces = recs.pieces(rec);
                    out.looks.finish_fonts(book);
                    out.texts(&mut pieces, book);
                }
                id::DRAWING_GROUP => {
                    out.pictures.extend(recs.whole(rec));
                    while let Some(more) = recs.next_if(id::DRAWING_GROUP) {
                        out.pictures.extend(recs.whole(more));
                    }
                }
                id::SUP_BOOK => out.sup_book(&mut recs.pieces(rec), book),
                id::EXTERN_SHEET if version == 8 => {
                    let all = recs.whole(rec);
                    let places = all.get(2..).unwrap_or(&[]).as_chunks::<6>().0.iter();
                    out.links.places = places
                        .map(|p| (u16::from_le_bytes([p[0], p[1]]), i16::from_le_bytes([p[2], p[3]]), i16::from_le_bytes([p[4], p[5]])))
                        .collect();
                }
                id::EXTERN_SHEET => out.old_link(rec.data),
                id::EXTERN_NAME | 0x223 => out.extern_name(rec.data),
                id::CACHED_SHEET => cached = u16_at(rec.data, 2).unwrap_or(0) as usize,
                id::CACHED_CELLS => out.cached(recs.pieces(rec), cached, book),
                id::NAME | 0x218 => {
                    if let Some(name) = out.named(rec.data) {
                        names.push(name);
                    }
                }
                id::NAME_NOTE => {
                    let mut data = Bytes(data.0.get(12..).unwrap_or(&[]));
                    if let (Some(n), Some(m)) = (data.u16(), data.u16()) {
                        // Each length again before the text.
                        let name = letters.text(&mut data, n as usize);
                        let note = letters.text(&mut data, m as usize);
                        if let Some(named) = names.iter_mut().rev().find(|n| Some(&n.name) == name.as_ref()) {
                            named.note = note.unwrap_or_default();
                        }
                    }
                }
                id::THEME => {
                    let mut all = recs.whole(rec);
                    while let Some(more) = recs.next_if(0x812) {
                        all.extend(more.data.get(12..).unwrap_or(&[]));
                    }
                    out.looks.theme(&all, book);
                }
                _ => out.looks.record(rec, &mut recs),
            }
        }
        out.looks.finish(book);
        // Some programs write one sheet and nothing around it.
        let alone = found.is_empty() && Recs::new(stream, 0).next().is_some_and(|r| u16_at(r.data, 2) != Some(5));
        if version < 5 || alone {
            found = one_sheet(stream, letters);
        }
        out.list(found, book);
        out.names(names, book);
        out
    }

    /// A sheet's name, where it starts, and whether it shows, and is one of cells or a chart.
    fn listed(&self, data: &mut Bytes) -> Option<(String, usize, Shown, bool)> {
        let at = data.u32()? as usize;
        let shown = match data.take(1)?[0] & 3 {
            0 => Shown::Yes,
            1 => Shown::Hidden,
            _ => Shown::VeryHidden,
        };
        let kind = data.take(1)?[0];
        Some((self.letters.counted(data, true)?, at, shown, matches!(kind, 0 | 2)))
    }

    fn list(&mut self, found: Vec<(String, usize, Shown, bool)>, book: &mut Book) {
        // Where sheets really start, for a file that says it wrong.
        let mut starts = Vec::new();
        let mut recs = Recs::new(self.stream, 0);
        while let Some(rec) = recs.next() {
            if is_start(rec.id) {
                starts.push(rec.at);
                recs.skip_substream();
            }
        }
        let is_sheet = |at: usize| {
            let start = Recs::new(self.stream, at).next().filter(|r| is_start(r.id));
            start.is_some_and(|r| at == 0 || self.version < 5 || matches!(u16_at(r.data, 2), Some(0x10 | 0x20)))
        };
        let mut names = SheetNames::default();
        let mut next = 0;
        let mut active = 0;
        for (n, (name, mut at, shown, kept)) in found.into_iter().take(MOST_SHEETS).enumerate() {
            if self.version >= 5 && !is_sheet(at) {
                at = starts.get(n + 1).copied().unwrap_or(at);
            }
            // Not macros' sheets, or dialogs, which look like sheets of cells.
            let kept = kept && is_sheet(at) && !self.is_dialog(at);
            let new = kept.then(|| {
                next += 1;
                next - 1
            });
            if n == book.active {
                active = new.unwrap_or(0);
            }
            let name = names.add(&name);
            self.links.sheets.push(new.map(|_| name.clone()));
            self.sheets.push(Listed { name, at, shown, new });
        }
        book.active = active;
    }

    fn is_dialog(&self, at: usize) -> bool {
        let options = Recs::new(self.stream, at).skip(1).take(64).take_while(|r| r.id != id::EOF).find(|r| r.id == id::SHEET_OPTIONS);
        self.version >= 5 && options.and_then(|r| u16_at(r.data, 0)).is_some_and(|f| f & 0x10 != 0)
    }

    fn texts(&self, data: &mut Pieces, book: &mut Book) {
        let _ = data.u32();
        let count = data.u32().unwrap_or(0);
        for _ in 0..count {
            let Some((text, runs)) = data.rich() else { break };
            book.texts.push(self.looks.rich(&text, &runs));
        }
    }

    fn sup_book(&mut self, data: &mut Pieces, book: &mut Book) {
        let mut read = || {
            let (sheets, len) = (data.u16()?, data.u16()?);
            Some(match len {
                0x401 => File::This,
                0x3A01 => File::AddIns(Vec::new()),
                _ => {
                    let wide = data.u8()? & 1 != 0;
                    let path = String::from_utf16_lossy(&data.chars(len as usize, wide)?);
                    // Where another program's document starts, after the program's name.
                    if sheets == 0 || path.chars().skip(1).any(|c| c == '\u{3}') && !path.starts_with('\u{1}') {
                        return Some(File::Live);
                    }
                    let sheets: Vec<String> = (0..sheets).map_while(|_| data.rich()).map(|(name, _)| name).collect();
                    book.externals.push(External { target: address(&path), sheets: sheets.clone(), ..External::default() });
                    File::Other(book.externals.len(), sheets, Vec::new())
                }
            })
        };
        let file = read().unwrap_or(File::Live);
        self.links.files.push(file);
    }

    /// Excel 5's `ExternSheet`: one sheet, of this file or another.
    fn old_link(&mut self, data: &[u8]) {
        let own = data.get(1).filter(|b| **b == 3).and_then(|_| data.get(2..)).map(|name| self.letters.decode(name));
        self.links.old.push((own, Vec::new()));
    }

    fn extern_name(&mut self, data: &[u8]) {
        let mut data = Bytes(data);
        let mut read = |old: bool| {
            let flags = data.u16()?;
            // The sheet that has it, counting from 1.
            let sheet = data.u16()?;
            data.u16()?;
            let name = self.letters.counted(&mut data, true)?;
            // One of Excel's own names, or a link's.
            let usable = old || flags & 0x19 == 0;
            Some((if usable { name } else { String::new() }, (sheet as usize).checked_sub(1)))
        };
        if self.version < 8 {
            let name = read(true).map(|n| n.0).unwrap_or_default();
            if let Some(last) = self.links.old.last_mut() {
                last.1.push(name);
            }
            return;
        }
        let name = read(false).unwrap_or_default();
        match self.links.files.last_mut() {
            Some(File::AddIns(names)) => names.push(name.0),
            Some(File::Other(.., names)) => names.push(name),
            _ => {}
        }
    }

    /// What the cells of another workbook were when this one last saw them.
    fn cached(&self, mut data: Pieces, sheet: usize, book: &mut Book) {
        let Some(File::Other(n, ..)) = self.links.files.last() else { return };
        let mut read = || {
            let (last, first, row) = (data.u8()?, data.u8()?, data.u16()?);
            let cells = book.externals.get_mut(n - 1)?.cells.entry((sheet, row as u32)).or_default();
            for col in first..=last {
                let value = match data.u8()? {
                    1 => Value::Number(f64::from_le_bytes(data.bytes()?)),
                    2 => {
                        let len = data.u16()? as usize;
                        let wide = data.u8()? & 1 != 0;
                        Value::Text(String::from_utf16_lossy(&data.chars(len, wide)?).into())
                    }
                    4 => Value::Bool(data.bytes::<8>()?[0] != 0),
                    16 => Value::Error(error(data.bytes::<8>()?[0])),
                    _ => {
                        data.skip(8)?;
                        Value::Empty
                    }
                };
                cells.push((col as u32, value));
            }
            Some(())
        };
        read();
    }

    fn named(&self, record: &'a [u8]) -> Option<Named<'a>> {
        if self.version < 3 {
            return None;
        }
        let mut data = Bytes(record);
        let flags = data.u16()?;
        data.take(1)?;
        let count = data.take(1)?[0] as usize;
        let len = data.u16()? as usize;
        let mut sheet = 0;
        if self.version >= 5 {
            data.u16()?;
            sheet = data.u16()? as usize;
            data.take(4)?;
        }
        let name = self.letters.text(&mut data, count)?;
        let name = if flags & 0x20 != 0 {
            const OWN: [&str; 14] = [
                "Consolidate_Area",
                "Auto_Open",
                "Auto_Close",
                "Extract",
                "Database",
                "Criteria",
                "Print_Area",
                "Print_Titles",
                "Recorder",
                "Data_Form",
                "Auto_Activate",
                "Auto_Deactivate",
                "Sheet_Title",
                "_FilterDatabase",
            ];
            format!("_xlnm.{}", OWN.get(name.chars().next()? as usize)?)
        } else {
            name
        };
        let tokens = data.take(len.min(data.0.len()))?;
        Some(Named {
            name,
            sheet: sheet.checked_sub(1),
            hidden: flags & 1 != 0,
            called: flags & 0xE != 0 || tokens.is_empty(),
            tokens,
            extra: data.0,
            note: String::new(),
        })
    }

    /// Reads the names' formulas. One that can't be written can't be used by others either.
    fn names(&mut self, names: Vec<Named>, book: &mut Book) {
        let new = |n: &Named| {
            // Those Excel adds for functions newer than the file format.
            if n.name.starts_with("_xl") {
                return Some(n.name.clone());
            }
            new_name(&n.name)
        };
        self.links.names = names.iter().map(new).collect();
        let mut formulas: Vec<Option<String>> = Vec::new();
        for _ in 0..8 {
            formulas = names.iter().map(|n| self.formula(n.tokens, n.extra, (0, 0), From::Name)).collect();
            let mut same = true;
            for ((n, f), name) in names.iter().zip(&formulas).zip(&mut self.links.names) {
                if f.is_none() && !n.called && name.take().is_some() {
                    same = false;
                }
            }
            if same {
                break;
            }
        }
        for (n, formula) in names.into_iter().zip(formulas) {
            let Some(formula) = formula else { continue };
            let sheet = match n.sheet {
                Some(s) => match self.sheets.get(s).and_then(|s| s.new) {
                    Some(new) => {
                        if n.name == "_xlnm._FilterDatabase" {
                            self.filters.extend(area_of(&formula).map(|a| (new, a)));
                        }
                        Some(new)
                    }
                    None => continue,
                },
                None => None,
            };
            // Only what's drawn from a sheet: Excel wants nothing else in these.
            let own = n.name.starts_with("_xlnm.");
            if own
                && (formula.contains("#REF!")
                    || !matches!(&n.name[6..], "Print_Area" | "Print_Titles" | "_FilterDatabase" | "Criteria" | "Extract" | "Database"))
            {
                continue;
            }
            let hidden = n.hidden || n.name == "_xlnm._FilterDatabase";
            if let Some(name) = if own { Some(n.name) } else { new_name(&n.name) } {
                book.names.push(Name { name, sheet, formula, hidden, note: n.note });
            }
        }
    }
}

/// The area `Sheet1!$A$1:$C$9` is.
fn area_of(formula: &str) -> Option<Area> {
    let place = formula.rsplit('!').next()?.replace('$', "");
    let mut ends = place.split(':').map(|cell| {
        let letters = cell.bytes().take_while(u8::is_ascii_uppercase).count();
        let col = cell[..letters].bytes().fold(0u32, |n, b| n.saturating_mul(26).saturating_add((b - b'A') as u32 + 1));
        Some((cell[letters..].parse::<u32>().ok()?.checked_sub(1)?, col.checked_sub(1)?))
    });
    let first = ends.next()??;
    let last = ends.next().unwrap_or(Some(first))?;
    Area::new(first.0, first.1, last.0, last.1)
}

/// The sheets of a file from before Excel 5: itself, or those Excel 4 kept in one.
fn one_sheet(stream: &[u8], letters: Letters) -> Vec<(String, usize, Shown, bool)> {
    let mut recs = Recs::new(stream, 0);
    let Some(first) = recs.next() else { return Vec::new() };
    if u16_at(first.data, 2) != Some(0x100) {
        return vec![("Sheet1".into(), 0, Shown::Yes, true)];
    }
    let (mut out, mut name) = (Vec::new(), None);
    while let Some(rec) = recs.next() {
        if rec.id == 0x8F {
            name = rec.data.get(5..).map(|n| letters.decode(n));
        } else if is_start(rec.id) {
            let is_cells = u16_at(rec.data, 2) == Some(0x10);
            out.push((name.take().unwrap_or_else(|| "Sheet".into()), rec.at, Shown::Yes, is_cells));
            recs.skip_substream();
        }
    }
    out
}

/// Another workbook's address, from how old files write it ([MS-XLS] 2.5.277).
fn address(path: &str) -> String {
    let Some(rest) = path.strip_prefix('\u{1}') else { return path.trim_start_matches('\u{2}').to_string() };
    let mut out = String::new();
    let mut chars = rest.chars();
    let mut whole = false;
    while let Some(c) = chars.next() {
        match c {
            '\u{1}' => {
                whole = true;
                match chars.next() {
                    Some('@') => out.push_str("\\\\"),
                    Some(drive) => {
                        out.push(drive);
                        out.push_str(":\\");
                    }
                    None => {}
                }
            }
            // From the start of the drive this file is on.
            '\u{2}' => out.push('\\'),
            '\u{3}' => out.push('\\'),
            '\u{4}' => out.push_str("..\\"),
            // An address on the web, with its length first.
            '\u{5}' => _ = chars.next(),
            '\u{6}'..='\u{8}' => {}
            _ => out.push(c),
        }
    }
    if whole {
        return format!("file:///{out}");
    }
    if out.contains("://") {
        return out;
    }
    out.replace('\\', "/")
}
