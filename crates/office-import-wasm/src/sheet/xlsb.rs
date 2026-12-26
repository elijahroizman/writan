//! Excel's binary workbooks (`.xlsb`, [MS-XLSB]): a package like `.xlsx`'s, whose workbook, sheets,
//! styles, texts, notes and tables are records, and the rest is XML already. That's carried over as it is.

use std::cell::Cell as Room;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::io::{Cursor, Read};

use office_legacy::records::{u32_at, Bytes};
use office_legacy::xml::escape;
use zip::ZipArchive;

use super::book::*;
use super::formula::{self, new_name, Decoder, From, Grid};
use super::links::{File, Links, Table};
use super::rule::{self, Stop, Wanted, COMPARISONS};
use super::write;
use super::xls::{allowed_attrs, is_theme, rk, utf16, write_gradient};
use crate::odf::xml;

const PASSWORD: &str = "This workbook is protected with a password, and Writan can't open a protected .xlsb file. \
                        Open it in Excel or LibreOffice and save it without the password, and Writan can open that.";
const NOT_EXCEL: &str = "this isn't an Excel workbook";
/// The most the package's parts may come to once unpacked, and one of them.
const LARGEST: u64 = 512 << 20;
const LARGEST_PART: u64 = 256 << 20;
/// The most parts to carry over.
const MOST_PARTS: usize = 10_000;
const MOST_SHEETS: usize = 4096;

/// Record types ([MS-XLSB] 2.3.1).
mod id {
    pub const ROW: u32 = 0;
    pub const CELL_BLANK: u32 = 1;
    pub const CELL_RK: u32 = 2;
    pub const CELL_ERROR: u32 = 3;
    pub const CELL_BOOL: u32 = 4;
    pub const CELL_REAL: u32 = 5;
    pub const CELL_TEXT: u32 = 6;
    pub const CELL_SHARED: u32 = 7;
    pub const FORMULA_TEXT: u32 = 8;
    pub const FORMULA_NUMBER: u32 = 9;
    pub const FORMULA_BOOL: u32 = 10;
    pub const FORMULA_ERROR: u32 = 11;
    pub const SHARED_TEXT: u32 = 19;
    pub const EXTENSION: u32 = 35;
    pub const EXTENSION_END: u32 = 36;
    pub const NEWER: u32 = 37;
    pub const NEWER_END: u32 = 38;
    pub const NAME: u32 = 39;
    pub const FONT: u32 = 43;
    pub const FORMAT: u32 = 44;
    pub const FILL: u32 = 45;
    pub const BORDER: u32 = 46;
    pub const XF: u32 = 47;
    pub const STYLE: u32 = 48;
    pub const COL_INFO: u32 = 60;
    pub const CELL_RICH: u32 = 62;
    pub const VALIDATION: u32 = 64;
    pub const VIEW: u32 = 137;
    pub const CHART_VIEW: u32 = 141;
    pub const SHEET_PROPERTIES: u32 = 147;
    pub const PANE: u32 = 151;
    pub const SELECTION: u32 = 152;
    pub const WORKBOOK_PROPERTIES: u32 = 153;
    pub const SHEET: u32 = 156;
    pub const CALCULATION: u32 = 157;
    pub const BOOK_VIEW: u32 = 158;
    pub const FILTER: u32 = 161;
    pub const FILTER_COLUMN: u32 = 163;
    pub const FILTER_COLUMN_END: u32 = 164;
    pub const FILTER_VALUES: u32 = 165;
    pub const FILTER_VALUE: u32 = 167;
    pub const FILTER_TOP: u32 = 170;
    pub const FILTER_CUSTOM: u32 = 172;
    pub const FILTER_TEST: u32 = 174;
    pub const FILTER_DATE: u32 = 175;
    pub const MERGED: u32 = 176;
    pub const TABLE_START: u32 = 343;
    pub const TABLE_COLUMN: u32 = 347;
    pub const TABLE_FORMULA: u32 = 351;
    pub const OUTSIDE_BOOK: u32 = 355;
    pub const OUTSIDE_SELF: u32 = 357;
    pub const OUTSIDE_SAME: u32 = 358;
    pub const OUTSIDE_SHEETS: u32 = 359;
    pub const OUTSIDE_START: u32 = 360;
    pub const EXTERN_SHEET: u32 = 362;
    pub const OUTSIDE_CELLS: u32 = 363;
    pub const OUTSIDE_ROW: u32 = 366;
    pub const OUTSIDE_BLANK: u32 = 367;
    pub const OUTSIDE_TEXT: u32 = 371;
    pub const ROW_BREAKS: u32 = 392;
    pub const COL_BREAKS: u32 = 394;
    pub const BREAK: u32 = 396;
    pub const ARRAY: u32 = 426;
    pub const SHARED: u32 = 427;
    pub const WHAT_IF: u32 = 428;
    pub const CONDITIONAL: u32 = 461;
    pub const CONDITION: u32 = 463;
    pub const CONDITION_END: u32 = 464;
    pub const ICONS: u32 = 465;
    pub const BAR: u32 = 467;
    pub const SCALE: u32 = 469;
    pub const STOP: u32 = 471;
    pub const PALETTE_COLOR: u32 = 475;
    pub const MARGINS: u32 = 476;
    pub const PRINT_OPTIONS: u32 = 477;
    pub const PAGE_SETUP: u32 = 478;
    pub const HEADER_FOOTER: u32 = 479;
    pub const SHEET_FORMAT: u32 = 485;
    pub const HYPERLINK: u32 = 494;
    pub const CHANGE: u32 = 507;
    pub const TABLE_STYLE: u32 = 513;
    pub const BOOK_PROTECTION: u32 = 534;
    pub const PROTECTION: u32 = 535;
    pub const DRAWING: u32 = 550;
    pub const LEGACY: u32 = 551;
    pub const LEGACY_HEADER: u32 = 552;
    pub const BACKGROUND: u32 = 562;
    pub const COLOR: u32 = 564;
    pub const OUTSIDE_NAME: u32 = 577;
    pub const CELL_FORMATS: u32 = 617;
    pub const STYLE_FORMATS: u32 = 626;
    pub const NOTE_AUTHOR: u32 = 632;
    pub const NOTE: u32 = 635;
    pub const NOTE_TEXT: u32 = 637;
    pub const CHART_PROPERTIES: u32 = 651;
    pub const CHART_PAGE_SETUP: u32 = 652;
    pub const TABLE: u32 = 661;
    pub const OUTSIDE_ADD_IN: u32 = 667;
    pub const VALIDATION_14: u32 = 1053;
}

struct Rec<'a> {
    id: u32,
    data: &'a [u8],
}

/// The records of a part: a type and a length, seven bits to a byte, then the data.
struct Recs<'a>(&'a [u8]);

impl<'a> Iterator for Recs<'a> {
    type Item = Rec<'a>;

    fn next(&mut self) -> Option<Rec<'a>> {
        let mut number = |most: usize| {
            let mut n = 0u32;
            for i in 0..most {
                let (byte, rest) = self.0.split_first()?;
                self.0 = rest;
                n |= ((byte & 0x7F) as u32) << (7 * i);
                if byte & 0x80 == 0 {
                    break;
                }
            }
            Some(n)
        };
        let (id, len) = (number(2)?, number(4)? as usize);
        let (data, rest) = self.0.split_at(len.min(self.0.len()));
        self.0 = rest;
        Some(Rec { id, data })
    }
}

/// The records of a part, without those only newer versions of Excel read.
fn records(part: &[u8]) -> impl Iterator<Item = Rec<'_>> {
    let mut newer = 0u32;
    Recs(part).filter(move |r| {
        match r.id {
            id::NEWER => newer += 1,
            id::NEWER_END => newer = newer.saturating_sub(1),
            _ => return newer == 0,
        }
        false
    })
}

/// Text after its length. None has a length of its own.
fn text(data: &mut Bytes) -> Option<String> {
    match data.u32()? {
        u32::MAX => Some(String::new()),
        n => Some(utf16(data.take((n as usize).checked_mul(2)?)?)),
    }
}

fn real(data: &mut Bytes) -> Option<f64> {
    Some(f64::from_le_bytes(data.take(8)?.try_into().ok()?))
}

fn byte(data: &mut Bytes) -> Option<u8> {
    data.take(1).map(|b| b[0])
}

/// An area: its rows, then its columns.
fn area(data: &mut Bytes) -> Option<Area> {
    let (top, bottom, left, right) = (data.u32()?, data.u32()?, data.u32()?, data.u32()?);
    Area::new(top, left, bottom, right)
}

fn areas(data: &mut Bytes) -> Option<Vec<Area>> {
    let count = data.u32()?;
    let mut out = Vec::new();
    for _ in 0..if count == u32::MAX { 0 } else { count } {
        out.push(area(data)?);
    }
    Some(out)
}

/// A formula's tokens, and what follows them.
fn tokens<'a>(data: &mut Bytes<'a>) -> Option<(&'a [u8], &'a [u8])> {
    let len = data.u32()? as usize;
    let tokens = data.take(len)?;
    let len = data.u32()? as usize;
    Some((tokens, data.take(len.min(data.0.len()))?))
}

fn color(data: &mut Bytes) -> Option<Option<Color>> {
    let d = data.take(8)?;
    let tint = i16::from_le_bytes([d[2], d[3]]).max(-i16::MAX);
    Some(match d[0] >> 1 {
        // Up to 81, the color of a tip's text.
        1 if d[1] <= 81 => Some(Color::Indexed(d[1])),
        2 => Some(Color::Rgb([d[4], d[5], d[6]])),
        3 if d[1] < 12 => Some(Color::Theme(d[1], tint)),
        _ => None,
    })
}

/// A part another one names: its name, what kind of relationship it is, and whether it's outside.
struct Related {
    id: String,
    kind: String,
    target: String,
    outside: bool,
}

struct Zip {
    zip: ZipArchive<Cursor<Vec<u8>>>,
    room: u64,
    /// Each part's media type, by its name or its extension.
    types: HashMap<String, String>,
    carried: HashSet<String>,
}

impl Zip {
    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let most = LARGEST_PART.min(self.room);
        let mut out = Vec::new();
        self.zip.by_name(name).ok()?.take(most).read_to_end(&mut out).ok()?;
        if out.len() as u64 >= most {
            return None;
        }
        self.room -= out.len() as u64;
        Some(out)
    }

    fn related(&mut self, part: &str) -> Vec<Related> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let name = if folder.is_empty() { format!("_rels/{file}.rels") } else { format!("{folder}/_rels/{file}.rels") };
        let Some(root) = self.read(&name).and_then(|b| xml::parse(&b).ok()) else { return Vec::new() };
        let read = |r: &xml::Element| {
            let target = r.attr("Target")?;
            let outside = r.attr("TargetMode") == Some("External");
            Some(Related {
                id: r.attr("Id")?.to_string(),
                kind: r.attr("Type")?.rsplit('/').next()?.to_string(),
                target: if outside { target.to_string() } else { joined(folder, target) },
                outside,
            })
        };
        root.elements().filter_map(read).collect()
    }

    /// Copies a part and those it needs, under the same names. Says how a part in `xl/worksheets` names it.
    fn carry(&mut self, name: &str, parts: &mut Parts) -> Option<String> {
        self.zip.index_for_name(name)?;
        let mut waiting = vec![name.to_string()];
        while let Some(name) = waiting.pop() {
            // Records wouldn't be read where they're going.
            if self.carried.len() >= MOST_PARTS || name.ends_with(".bin") || !self.carried.insert(name.clone()) {
                continue;
            }
            let Some(data) = self.read(&name) else { continue };
            let extension = name.rsplit('.').next().unwrap_or("").to_lowercase();
            let kind = self.types.get(&format!("/{name}")).or_else(|| self.types.get(&extension)).cloned();
            parts.package.raw(&name, Some(kind.as_deref().unwrap_or("application/octet-stream")), &data).ok()?;
            let (folder, file) = name.rsplit_once('/').unwrap_or(("", &name));
            let own = format!("{folder}/_rels/{file}.rels");
            let related = self.related(&name);
            if related.is_empty() {
                continue;
            }
            // Only those that lead somewhere.
            let mut xml = String::from("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
            let raw = self.read(&own).and_then(|b| xml::parse(&b).ok())?;
            for (r, entry) in related.iter().zip(raw.elements()) {
                let whole = self.zip.index_for_name(&r.target).is_some() && !r.target.ends_with(".bin");
                if r.outside || whole {
                    let _ = write!(
                        xml,
                        "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{}/>",
                        escape(&r.id),
                        escape(entry.attr("Type").unwrap_or("")),
                        escape(&if r.outside { write::address(&r.target) } else { format!("/{}", r.target) }),
                        if r.outside { " TargetMode=\"External\"" } else { "" }
                    );
                }
                if whole && !r.outside {
                    waiting.push(r.target.clone());
                }
            }
            xml.push_str("</Relationships>");
            parts.package.raw(&own, None, xml.as_bytes()).ok()?;
        }
        Some(format!("/{name}"))
    }
}

/// A part's name from the folder it's named in.
fn joined(folder: &str, target: &str) -> String {
    if let Some(whole) = target.strip_prefix('/') {
        return whole.to_string();
    }
    let mut out: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for step in target.split('/') {
        match step {
            ".." => _ = out.pop(),
            "." | "" => {}
            step => out.push(step),
        }
    }
    out.join("/")
}

fn part_of(related: &[Related], kind: &str) -> Option<String> {
    related.iter().find(|r| r.kind == kind && !r.outside).map(|r| r.target.clone())
}

pub fn convert(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.starts_with(&office_oxide::cfb::CFB_SIGNATURE) {
        // Encrypted, or an older workbook with this name.
        let locked = office_oxide::cfb::CfbReader::new(Cursor::new(&bytes[..])).is_ok_and(|c| c.find_entry("EncryptedPackage").is_some());
        return if locked { Err(PASSWORD.into()) } else { super::convert_xls(bytes) };
    }
    let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| NOT_EXCEL)?;
    let mut zip = Zip { zip, room: LARGEST, types: HashMap::new(), carried: HashSet::new() };
    let types = zip.read("[Content_Types].xml").and_then(|b| xml::parse(&b).ok()).unwrap_or_default();
    for t in types.elements() {
        let key = t.attr("PartName").map(str::to_string).or_else(|| t.attr("Extension").map(str::to_lowercase));
        if let (Some(key), Some(kind)) = (key, t.attr("ContentType")) {
            zip.types.insert(key, kind.to_string());
        }
    }
    let main = part_of(&zip.related(""), "officeDocument").unwrap_or_else(|| "xl/workbook.bin".into());
    let workbook = zip.read(&main).ok_or(NOT_EXCEL)?;
    let related = zip.related(&main);
    let mut parts = Parts::default();
    let mut out = Reader {
        book: Book::new(),
        links: Links {
            page: encoding_rs::WINDOWS_1252,
            sheets: Vec::new(),
            files: Vec::new(),
            places: Vec::new(),
            names: Vec::new(),
            owners: Vec::new(),
            current: Room::new(None),
            old: Vec::new(),
            tables: Vec::new(),
        },
        room: Room::new(formula::ALL),
        fonts: Vec::new(),
        fills: Vec::new(),
        borders: Vec::new(),
        cells: Vec::new(),
        changes: Vec::new(),
    };
    let core = part_of(&zip.related(""), "core-properties").unwrap_or_else(|| "docProps/core.xml".into());
    if let Some(core) = zip.read(&core).and_then(|b| xml::parse(&b).ok()) {
        let about = |name: &str| core.child(name).map(|e| e.text()).filter(|t| !t.trim().is_empty());
        (out.book.title, out.book.author) = (about("dc:title"), about("dc:creator"));
    }
    if let Some(theme) = part_of(&related, "theme").and_then(|t| zip.read(&t)).filter(|t| is_theme(t)) {
        out.book.theme = Some(theme);
    }
    if let Some(styles) = part_of(&related, "styles").and_then(|p| zip.read(&p)) {
        out.styles(&styles);
    }
    if out.book.styles.cells.list.is_empty() {
        out.book.styles.cells.add(Xf::default());
    }
    if let Some(texts) = part_of(&related, "sharedStrings").and_then(|p| zip.read(&p)) {
        for r in records(&texts).filter(|r| r.id == id::SHARED_TEXT) {
            let text = out.rich(&mut Bytes(r.data)).unwrap_or_default();
            out.book.texts.push(text);
        }
    }
    let sheets = out.workbook(&workbook, &related, &mut zip);
    // Formulas can use a table on any sheet.
    let mut tables: HashMap<String, Vec<u8>> = HashMap::new();
    for s in &sheets {
        for r in zip.related(&s.part).iter().filter(|r| r.kind == "table" && !r.outside) {
            if let Some(data) = zip.read(&r.target) {
                out.links.tables.extend(table_names(&data));
                tables.insert(r.target.clone(), data);
            }
        }
    }
    for s in sheets {
        let mut sheet = out.sheet(&s, &mut zip, &mut parts, &tables);
        (sheet.name, sheet.shown) = (s.name, s.shown);
        out.book.sheets.push(sheet);
    }
    write::write(out.book, parts)
}

struct Listed {
    name: String,
    part: String,
    shown: Shown,
    is_chart: bool,
}

struct Reader {
    book: Book,
    links: Links,
    room: Room<usize>,
    /// Each one's place in the new file.
    fonts: Vec<u32>,
    fills: Vec<u32>,
    borders: Vec<u32>,
    cells: Vec<u32>,
    changes: Vec<u32>,
}

impl Reader {
    fn formula(&self, (tokens, extra): (&[u8], &[u8]), at: (u32, u32), from: From) -> Option<String> {
        Decoder { grid: Grid::Xlsb, refs: &self.links, room: &self.room }.formula(tokens, extra, at, from)
    }

    fn rich(&self, data: &mut Bytes) -> Option<Text> {
        let flags = byte(data)?;
        let words = text(data)?;
        if flags & 1 == 0 {
            return Some(Text::plain(words));
        }
        let count = data.u32()? as usize;
        let runs: Vec<(usize, u32)> = (0..count.min(data.0.len() / 4))
            .filter_map(|_| {
                let (at, font) = (data.u16()?, data.u16()?);
                Some((at as usize, *self.fonts.get(font as usize)?))
            })
            .collect();
        Some(Text::cut(&words, runs.into_iter()))
    }

    fn styles(&mut self, part: &[u8]) {
        // Which of the two lists of cell formats the next ones are in.
        let mut of_cells = false;
        let mut cells = Vec::new();
        let mut palette = Vec::new();
        for r in records(part) {
            let mut data = Bytes(r.data);
            let styles = &mut self.book.styles;
            match r.id {
                id::FONT => {
                    let font = font(&mut data).unwrap_or_default();
                    self.fonts.push(styles.fonts.add(font));
                }
                id::FORMAT => {
                    if let (Some(n), Some(code)) = (data.u16(), text(&mut data)) {
                        if !code.is_empty() && write::fits(&code, 255) {
                            styles.formats.insert(n, code);
                        }
                    }
                }
                id::FILL => {
                    let fill = fill(&mut data).unwrap_or(Fill::Pattern(0, None, None));
                    self.fills.push(styles.fills.add(fill));
                }
                id::BORDER => {
                    let border = border(&mut data).unwrap_or_default();
                    self.borders.push(styles.borders.add(border));
                }
                id::STYLE_FORMATS => of_cells = false,
                id::CELL_FORMATS => of_cells = true,
                id::XF => {
                    let xf = self.xf(&mut data).unwrap_or_default();
                    if of_cells {
                        cells.push(xf);
                    } else {
                        self.book.styles.bases.push(Xf { own: !xf.own & 0x3F, ..xf });
                    }
                }
                id::STYLE => {
                    let mut read = || {
                        let base = data.u32()?;
                        let flags = data.u16()?;
                        let (builtin, level) = (byte(&mut data)?, byte(&mut data)?);
                        let name = text(&mut data)?;
                        let builtin = (flags & 1 != 0).then_some(builtin);
                        let name = builtin.and_then(|b| write::built_in_style(b, level)).unwrap_or(name);
                        let level = if matches!(builtin, Some(1 | 2)) { level } else { 0 };
                        Some(CellStyle { name, base, builtin, level, hidden: flags & 2 != 0 })
                    };
                    let style = read();
                    styles.named.extend(style);
                }
                id::CHANGE => {
                    let change = change(&mut data, styles).unwrap_or_default();
                    self.changes.push(styles.changes.add(change));
                }
                id::PALETTE_COLOR => palette.extend(r.data.first_chunk::<3>().copied()),
                _ => {}
            }
        }
        self.cells = cells.iter().map(|x| self.book.styles.cells.add(*x)).collect();
        self.book.palette = Some(palette).filter(|p| p.len() == 64);
    }

    fn xf(&self, data: &mut Bytes) -> Option<Xf> {
        let base = data.u16()?;
        let format = data.u16()?;
        let place = |list: &[u32], n: u16| list.get(n as usize).copied().unwrap_or(0);
        let (font, fill, border) = (place(&self.fonts, data.u16()?), place(&self.fills, data.u16()?), place(&self.borders, data.u16()?));
        let (rotation, indent) = (byte(data)?, byte(data)?);
        let flags = data.u16()?;
        let has = |bit: u16| flags & 1 << bit != 0;
        Some(Xf {
            format,
            font,
            fill,
            border,
            base: if base == 0xFFFF { 0 } else { base as u32 },
            align: Align {
                horizontal: (flags & 7) as u8,
                vertical: (flags >> 3 & 7).min(4) as u8,
                rotation,
                indent,
                reading: (flags >> 10 & 3) as u8,
                wrap: has(6),
                justify_last: has(7),
                shrink: has(8),
            },
            locked: has(12),
            hidden: has(13),
            quote: has(15),
            own: data.take(1)?[0] & 0x3F,
        })
    }

    fn workbook(&mut self, part: &[u8], related: &[Related], zip: &mut Zip) -> Vec<Listed> {
        let mut out = Vec::new();
        let mut names = Vec::new();
        let mut used = SheetNames::default();
        let mut extension = 0;
        for r in records(part) {
            let mut data = Bytes(r.data);
            match r.id {
                id::EXTENSION => extension += 1,
                id::EXTENSION_END => extension -= 1,
                _ if extension > 0 => {}
                id::WORKBOOK_PROPERTIES => self.book.from_1904 = data.u32().is_some_and(|f| f & 1 != 0),
                id::BOOK_VIEW => self.book.active = u32_at(r.data, 24).unwrap_or(0) as usize,
                id::BOOK_PROTECTION => self.book.locked = r.data.get(4).is_some_and(|f| f & 1 != 0),
                id::CALCULATION => {
                    let mut read = || {
                        data.u32()?;
                        self.book.manual = data.u32()? == 0;
                        let (count, change) = (data.u32()?, real(&mut data)?);
                        data.u32()?;
                        let flags = data.u16()?;
                        self.book.iterate = (flags & 4 != 0).then_some((count, change));
                        self.book.as_shown = flags & 8 == 0;
                        Some(())
                    };
                    read();
                }
                id::SHEET if self.links.sheets.len() < MOST_SHEETS => {
                    let mut read = || {
                        let shown = match data.u32()? {
                            0 => Shown::Yes,
                            1 => Shown::Hidden,
                            _ => Shown::VeryHidden,
                        };
                        data.u32()?;
                        let named = |d: &[u8]| {
                            let mut data = Bytes(d);
                            let link = text(&mut data)?;
                            Some((related.iter().find(|r| r.id == link && !r.outside), text(&mut data)?))
                        };
                        // The first of these files had another number before the names.
                        let early = || named(data.0.get(4..)?).filter(|n| n.0.is_some());
                        let (part, name) = named(data.0).filter(|n| n.0.is_some()).or_else(early).or_else(|| named(data.0))?;
                        let name = used.add(&name);
                        // Not macros' sheets, or dialogs.
                        let part = part.filter(|p| matches!(p.kind.as_str(), "worksheet" | "chartsheet"));
                        self.links.sheets.push(part.map(|_| name.clone()));
                        let part = part?;
                        Some(Listed { name, part: part.target.clone(), shown, is_chart: part.kind == "chartsheet" })
                    };
                    let sheet = read();
                    out.extend(sheet);
                }
                id::OUTSIDE_SELF | id::OUTSIDE_SAME => self.links.files.push(File::This),
                id::OUTSIDE_ADD_IN => self.links.files.push(File::AddIns(Vec::new())),
                id::OUTSIDE_BOOK => {
                    let link = text(&mut data).unwrap_or_default();
                    let part = related.iter().find(|r| r.id == link && !r.outside).map(|r| r.target.clone());
                    let file = part.and_then(|p| self.outside(&p, zip)).unwrap_or(File::Live);
                    self.links.files.push(file);
                }
                id::EXTERN_SHEET => {
                    let places = r.data.get(4..).unwrap_or(&[]).as_chunks::<12>().0.iter();
                    self.links.places = places
                        .map(|p| {
                            let at = |n: usize| u32_at(p, n).unwrap_or(0);
                            (at(0), at(4) as i32, at(8) as i32)
                        })
                        .collect();
                }
                id::NAME => names.push(r.data),
                _ => {}
            }
        }
        // The one in front is a place among all the sheets.
        let before = self.links.sheets.iter().take(self.book.active).filter(|s| s.is_some()).count();
        self.book.active = before;
        self.names(&names);
        out
    }

    fn names(&mut self, records: &[&[u8]]) {
        struct Named<'a> {
            name: String,
            sheet: Option<usize>,
            hidden: bool,
            called: bool,
            tokens: (&'a [u8], &'a [u8]),
            note: String,
        }
        fn read(d: &[u8]) -> Option<Named<'_>> {
            let mut data = Bytes(d);
            let flags = data.u32()?;
            data.take(1)?;
            let sheet = data.u32()?;
            let name = text(&mut data)?;
            let tokens = tokens(&mut data).unwrap_or((&[], &[]));
            let note = text(&mut data).unwrap_or_default();
            let own = flags & 0x20 != 0 && !name.starts_with("_xlnm.");
            Some(Named {
                name: if own { format!("_xlnm.{name}") } else { name },
                sheet: (sheet != u32::MAX).then_some(sheet as usize),
                hidden: flags & 1 != 0,
                called: flags & 0xE != 0 || tokens.0.is_empty(),
                tokens,
                note,
            })
        }
        let list: Vec<Option<Named>> = records.iter().map(|d| read(d)).collect();
        let new = |n: &Named| if n.name.starts_with("_xl") { Some(n.name.clone()) } else { new_name(&n.name) };
        self.links.names = list.iter().map(|n| n.as_ref().and_then(new)).collect();
        self.links.owners = list.iter().map(|n| n.as_ref().filter(|n| !n.called)?.sheet).collect();
        // One that can't be written can't be used by others either.
        let mut formulas = Vec::new();
        for _ in 0..8 {
            formulas = list
                .iter()
                .map(|n| {
                    self.links.current.set(n.as_ref()?.sheet);
                    self.formula(n.as_ref()?.tokens, (0, 0), From::Name)
                })
                .collect::<Vec<_>>();
            let mut same = true;
            for ((n, f), name) in list.iter().zip(&formulas).zip(&mut self.links.names) {
                if f.is_none() && !n.as_ref().is_some_and(|n| n.called) && name.take().is_some() {
                    same = false;
                }
            }
            if same {
                break;
            }
        }
        for (n, formula) in list.into_iter().zip(formulas) {
            let (Some(n), Some(formula)) = (n, formula) else { continue };
            let sheet = match n.sheet {
                Some(s) if self.links.sheets.get(s).is_some_and(|s| s.is_some()) => {
                    Some(self.links.sheets[..s].iter().filter(|s| s.is_some()).count())
                }
                Some(_) => continue,
                None => None,
            };
            if n.name.starts_with("_xlnm.") && formula.contains("#REF!") {
                continue;
            }
            if let Some(name) =
                new(&Named { name: n.name.clone(), sheet: None, hidden: false, called: false, tokens: (&[], &[]), note: String::new() })
            {
                self.book.names.push(Name { name, sheet, formula, hidden: n.hidden, note: n.note });
            }
        }
    }

    /// Another workbook that's linked to, and what its cells were.
    fn outside(&mut self, part: &str, zip: &mut Zip) -> Option<File> {
        let data = zip.read(part)?;
        let related = zip.related(part);
        let mut out = External::default();
        let (mut names, mut sheet, mut row) = (Vec::new(), 0, 0);
        for r in records(&data) {
            let mut data = Bytes(r.data);
            match r.id {
                id::OUTSIDE_START => {
                    // Only workbooks: not other programs.
                    if data.u16()? != 0 {
                        return None;
                    }
                    let link = text(&mut data)?;
                    out.target = related.iter().find(|r| r.id == link)?.target.clone();
                }
                id::OUTSIDE_SHEETS => {
                    let count = data.u32()?;
                    out.sheets = (0..count).map_while(|_| text(&mut data)).collect();
                }
                id::OUTSIDE_NAME => names.push((text(&mut data).unwrap_or_default(), None)),
                id::OUTSIDE_CELLS => sheet = data.u32()? as usize,
                id::OUTSIDE_ROW => row = data.u32()?,
                id::OUTSIDE_BLANK..=id::OUTSIDE_TEXT => {
                    let Some(col) = data.u32() else { continue };
                    let value = match r.id - id::OUTSIDE_BLANK {
                        1 => real(&mut data).map(Value::Number),
                        2 => byte(&mut data).map(|b| Value::Bool(b != 0)),
                        3 => byte(&mut data).map(|b| Value::Error(error(b))),
                        4 => text(&mut data).map(|t| Value::Text(t.into())),
                        _ => None,
                    };
                    if let Some(value) = value {
                        out.cells.entry((sheet, row)).or_default().push((col, value));
                    }
                }
                _ => {}
            }
        }
        out.names = names.iter().map(|n| n.0.clone()).collect();
        let sheets = out.sheets.clone();
        self.book.externals.push(out);
        Some(File::Other(self.book.externals.len(), sheets, names))
    }

    fn sheet(&mut self, listed: &Listed, zip: &mut Zip, parts: &mut Parts, tables: &HashMap<String, Vec<u8>>) -> Sheet {
        let mut s = Sheet { is_chart: listed.is_chart, ..Sheet::default() };
        let Some(part) = zip.read(&listed.part) else {
            s.is_chart = false;
            return s;
        };
        let related = zip.related(&listed.part);
        self.links.current.set(self.links.sheets.iter().position(|s| s.as_ref() == Some(&listed.name)));
        let link = |data: &mut Bytes| {
            let id = text(data)?;
            related.iter().find(|r| r.id == id)
        };
        // Shared formulas can come after cells that use them.
        let shared = shared_formulas(&part);
        let mut row = 0;
        let mut breaks_rows = false;
        let mut filter: Option<(u32, Column)> = None;
        // A conditional format's areas, and the rule being read.
        let mut corner = (0, 0);
        let mut rule: Option<Building> = None;
        for r in records(&part) {
            let mut data = Bytes(r.data);
            let data = &mut data;
            match r.id {
                id::ROW => _ = self.row(data, &mut s).map(|n| row = n),
                id::CELL_BLANK..=id::FORMULA_ERROR | id::CELL_RICH => _ = self.cell(r.id, data, row, &mut s, &shared),
                id::SHEET_PROPERTIES => {
                    let flags = data.take(3).map_or(0, |f| f[0] as u32 | (f[1] as u32) << 8);
                    (s.summary_above, s.summary_left) = (flags & 0x40 == 0, flags & 0x80 == 0);
                    if flags & 0x100 != 0 {
                        s.page.fit.get_or_insert((1, 1));
                    }
                    s.tab = color(data).flatten();
                }
                id::CHART_PROPERTIES => {
                    data.u16();
                    s.tab = color(data).flatten();
                }
                id::SHEET_FORMAT => {
                    let mut read = || {
                        let width = data.u32()?;
                        s.default_width = (width != u32::MAX).then_some(width as f64 / 256.0);
                        s.base_width = Some(data.u16()? as u32);
                        s.default_height = Some(data.u16()? as u32);
                        let flags = data.u16()?;
                        (s.default_set, s.default_hidden) = (flags & 1 != 0, flags & 2 != 0);
                        Some(())
                    };
                    read();
                }
                id::COL_INFO => {
                    let mut read = || {
                        let (first, last, width) = (data.u32()?, data.u32()?, data.u32()?);
                        let (style, flags) = (data.u32()?, data.u16()?);
                        s.cols.push(Col {
                            first,
                            last,
                            width: Some(width as f64 / 256.0),
                            style: self.place(style),
                            hidden: flags & 1 != 0,
                            level: (flags >> 8 & 7) as u8,
                            collapsed: flags & 0x1000 != 0,
                        });
                        Some(())
                    };
                    read();
                }
                id::VIEW => _ = view(data, &mut s.view),
                id::CHART_VIEW => s.view.zoom = u32_at(r.data, 2).unwrap_or(100).min(400) as u16,
                id::PANE => {
                    let mut read = || {
                        let (x, y) = (real(data)?, real(data)?);
                        let (top, left, active) = (data.u32()?, data.u32()?, data.u32()?);
                        let frozen = byte(data)? & 3 != 0;
                        let whole = |v: f64| if v.is_finite() { v.clamp(0.0, 1e6) } else { 0.0 };
                        s.view.pane = Some(Pane { x: whole(x), y: whole(y), top, left, frozen, active: active as u8 & 3 });
                        Some(())
                    };
                    read();
                }
                id::SELECTION => {
                    let mut read = || {
                        let (part, row, col) = (data.u32()?, data.u32()?, data.u32()?);
                        data.u32()?;
                        s.view.selections.push((part as u8 & 3, Area::new(row, col, row, col)?, areas(data)?));
                        Some(())
                    };
                    read();
                }
                id::MERGED => _ = area(data).map(|a| s.merge(a)),
                id::HYPERLINK => {
                    let mut read = || {
                        let area = area(data)?;
                        let address = link(data).filter(|r| r.outside).map(|r| r.target.clone());
                        let (place, tip) = (text(data)?, text(data)?);
                        s.links.push(Link { area, address, place: Some(place), tip: Some(tip) });
                        Some(())
                    };
                    read();
                }
                id::VALIDATION => s.validations.extend(self.validation(data)),
                id::VALIDATION_14 => s.validations.extend(self.newer_validation(data)),
                id::MARGINS => {
                    for m in &mut s.page.margins {
                        *m = real(data).unwrap_or(*m);
                    }
                }
                id::PRINT_OPTIONS => {
                    let flags = data.u16().unwrap_or(0);
                    s.page.center = (flags & 1 != 0, flags & 2 != 0);
                    (s.page.headings, s.page.gridlines) = (flags & 4 != 0, flags & 8 != 0);
                }
                id::PAGE_SETUP => _ = page_setup(data, &mut s.page),
                id::CHART_PAGE_SETUP => {
                    s.page.paper = u32_at(r.data, 0).map(|p| p.min(999) as u16);
                    s.page.landscape = r.data.get(20).map(|f| f & 1 != 0);
                }
                id::HEADER_FOOTER => {
                    let flags = data.u16().unwrap_or(0);
                    let mut two = || [text(data).unwrap_or_default(), text(data).unwrap_or_default()];
                    let (odd, even, start) = (two(), two(), two());
                    s.page.odd = odd;
                    s.page.even = (flags & 1 != 0).then_some(even);
                    s.page.start = (flags & 2 != 0).then_some(start);
                }
                id::ROW_BREAKS => breaks_rows = true,
                id::COL_BREAKS => breaks_rows = false,
                id::BREAK => {
                    if let (Some(at), Some(from), Some(to), Some(1)) = (data.u32(), data.u32(), data.u32(), data.u32()) {
                        if breaks_rows { &mut s.row_breaks } else { &mut s.col_breaks }.push((at, from, to));
                    }
                }
                id::PROTECTION => s.protection = protection(data),
                id::FILTER => s.filter = area(data).map(|a| Filter { area: Some(a), columns: Vec::new() }),
                id::FILTER_COLUMN => filter = data.u32().map(|n| (n, Column::default())),
                id::FILTER_VALUES..=id::FILTER_DATE => {
                    if let Some((_, column)) = &mut filter {
                        column.read(r.id, data);
                    }
                }
                id::FILTER_COLUMN_END => {
                    if let (Some((n, column)), Some(f)) = (filter.take(), &mut s.filter) {
                        f.columns.extend(column.write().map(|xml| (n, xml)));
                    }
                }
                id::CONDITIONAL => {
                    data.take(8);
                    let list = areas(data).unwrap_or_default();
                    corner = (list.iter().map(|a| a.top).min().unwrap_or(0), list.iter().map(|a| a.left).min().unwrap_or(0));
                    s.conditionals.push(Conditional { areas: list, rules: Vec::new() });
                }
                id::CONDITION => rule = self.condition(data, corner),
                id::ICONS | id::BAR | id::SCALE | id::STOP | id::COLOR => {
                    if let Some(rule) = &mut rule {
                        self.scale(r.id, data, rule, corner);
                    }
                }
                id::CONDITION_END => {
                    if let (Some(rule), Some(last)) = (rule.take().and_then(Building::finish), s.conditionals.last_mut()) {
                        last.rules.push(rule);
                    }
                }
                id::DRAWING => {
                    let target = link(data).and_then(|r| zip.carry(&r.target, parts));
                    s.drawn = target.map(|target| Ready { kind: "drawing", target });
                }
                id::LEGACY | id::LEGACY_HEADER => {
                    let target = link(data).and_then(|r| zip.carry(&r.target, parts));
                    let ready = target.map(|target| Ready { kind: "vmlDrawing", target });
                    if r.id == id::LEGACY {
                        s.legacy = ready;
                    } else {
                        s.legacy_header = ready;
                    }
                }
                id::BACKGROUND => s.background = link(data).and_then(|r| zip.carry(&r.target, parts)),
                id::TABLE => {
                    let mut make = || {
                        let xml = self.table(tables.get(&link(data)?.target)?, parts.tables as u32 + 1)?;
                        parts.tables += 1;
                        let name = format!("tables/table{}.xml", parts.tables);
                        let kind = "officedocument.spreadsheetml.table";
                        parts.package.part(&format!("xl/{name}"), kind, &xml, &Default::default()).ok()?;
                        s.tables.push(Ready { kind: "table", target: format!("../{name}") });
                        Some(())
                    };
                    make();
                }
                _ => {}
            }
        }
        if let Some(notes) = part_of(&related, "comments").and_then(|p| zip.read(&p)) {
            self.notes(&notes, &mut s);
        }
        // A chart sheet with no chart is an empty sheet.
        s.is_chart &= s.drawn.is_some();
        s
    }

    fn place(&self, n: u32) -> u32 {
        self.cells.get(n as usize).copied().unwrap_or(0)
    }

    fn row(&self, data: &mut Bytes, s: &mut Sheet) -> Option<u32> {
        let (n, style, height) = (data.u32()?, data.u32()?, data.u16()?);
        let flags = data.take(2)?[1];
        if n >= ROWS {
            return None;
        }
        let row = s.row(n);
        row.height = Some(height as u32).filter(|h| *h > 0 || flags & 0x20 != 0);
        row.level = flags & 7;
        (row.collapsed, row.hidden, row.set) = (flags & 8 != 0, flags & 0x10 != 0, flags & 0x20 != 0);
        row.style = (flags & 0x40 != 0).then(|| self.place(style));
        Some(n)
    }

    fn cell(&mut self, kind: u32, data: &mut Bytes, row: u32, s: &mut Sheet, shared: &SharedFormulas) -> Option<()> {
        let col = data.u32()?;
        let style = data.u32()? & 0xFF_FFFF;
        let mut cell = Cell { col, style: self.place(style), ..Cell::default() };
        cell.value = match kind {
            id::CELL_RK => Value::Number(rk(data.u32()?)),
            id::CELL_ERROR | id::FORMULA_ERROR => Value::Error(error(byte(data)?)),
            id::CELL_BOOL | id::FORMULA_BOOL => Value::Bool(byte(data)? != 0),
            id::CELL_REAL | id::FORMULA_NUMBER => Value::Number(real(data)?),
            id::CELL_TEXT => Value::Shared(self.book.texts.add(Text::plain(text(data)?))),
            id::CELL_RICH => {
                let text = self.rich(data)?;
                Value::Shared(self.book.texts.add(text))
            }
            id::CELL_SHARED => Value::Shared(data.u32()?),
            id::FORMULA_TEXT => Value::Text(text(data)?.into()),
            _ => Value::Empty,
        };
        if (id::FORMULA_TEXT..=id::FORMULA_ERROR).contains(&kind) {
            data.u16()?;
            let formula = tokens(data).and_then(|t| self.cell_formula(t, (row, col), shared));
            cell.formula = formula.map(Box::new);
            if let (None, Value::Text(text)) = (&cell.formula, &cell.value) {
                cell.value = Value::Shared(self.book.texts.add(Text::plain(text.to_string())));
            }
        }
        s.put(row, cell);
        Some(())
    }

    fn cell_formula(&self, own: (&[u8], &[u8]), at: (u32, u32), shared: &SharedFormulas) -> Option<Formula> {
        if !matches!(own.0.first(), Some(1 | 2)) {
            return self.formula(own, at, From::Cell).map(Formula::Cell);
        }
        let place = (u32_at(own.0, 1)?, u32_at(own.1, 0)?);
        let (kind, area, data) = shared.get(&place)?.iter().find(|s| s.1.has(at.0, at.1))?;
        let first = (area.top, area.left) == at;
        let mut data = Bytes(data);
        match *kind {
            id::SHARED => self.formula(tokens(&mut data)?, at, From::Cell).map(Formula::Cell),
            _ if !first => None,
            id::ARRAY => {
                data.take(1)?;
                Some(Formula::Array(self.formula(tokens(&mut data)?, at, From::Cell)?, *area))
            }
            _ => {
                let n = [data.u32()?, data.u32()?, data.u32()?, data.u32()?];
                let flags = byte(&mut data)?;
                let input = |at: usize, gone: u8| if flags & gone == 0 { Area::new(n[at], n[at + 1], n[at], n[at + 1]) } else { None };
                Some(Formula::Table { area: *area, two: flags & 2 != 0, row: flags & 1 != 0, inputs: [input(0, 4), input(2, 8)] })
            }
        }
    }

    fn validation(&self, data: &mut Bytes) -> Option<Validation> {
        let flags = data.u32()?;
        let areas = areas(data)?;
        let words = [text(data)?, text(data)?, text(data)?, text(data)?];
        let formulas = [tokens(data).unwrap_or((&[], &[])), tokens(data).unwrap_or((&[], &[]))];
        Some(self.make_validation(flags, areas, words, formulas))
    }

    /// One whose list is on another sheet, which Excel 2010 keeps apart.
    fn newer_validation(&self, data: &mut Bytes) -> Option<Validation> {
        let has = data.u32()?;
        let (mut list, mut formulas) = (Vec::new(), [(&[][..], &[][..]); 2]);
        if has & 1 != 0 {
            return None;
        }
        if has & 2 != 0 {
            for _ in 0..data.u32()? {
                data.u32()?;
                list.extend(areas(data)?);
            }
        }
        if has & 4 != 0 {
            for n in 0..data.u32()? as usize {
                data.u32()?;
                let formula = tokens(data)?;
                if let Some(f) = formulas.get_mut(n) {
                    *f = formula;
                }
            }
        }
        if has & 8 != 0 {
            text(data)?;
        }
        let flags = data.u32()?;
        let words = [text(data)?, text(data)?, text(data)?, text(data)?];
        Some(self.make_validation(flags, list, words, formulas))
    }

    fn make_validation(&self, flags: u32, areas: Vec<Area>, words: [String; 4], formulas: [(&[u8], &[u8]); 2]) -> Validation {
        let at = (areas.iter().map(|a| a.top).min().unwrap_or(0), areas.iter().map(|a| a.left).min().unwrap_or(0));
        let [error_title, error, prompt_title, prompt] = words;
        Validation {
            kind: (flags & 15) as u8,
            severity: (flags >> 4 & 7) as u8,
            blank: flags & 0x100 != 0,
            no_arrow: flags & 0x200 != 0,
            prompts: flags & 1 << 18 != 0,
            alerts: flags & 1 << 19 != 0,
            operator: (flags >> 20 & 15).min(7) as u8,
            prompt: [prompt_title, prompt],
            error: [error_title, error],
            formulas: formulas.map(|f| self.formula(f, at, From::Rule).unwrap_or_default()),
            areas,
        }
    }

    fn condition(&self, data: &mut Bytes, at: (u32, u32)) -> Option<Building> {
        let (kind, menu, change, priority, n) = (data.u32()?, data.u32()?, data.u32()?, data.u32()?, data.u32()?);
        data.take(8)?;
        let flags = data.u16()?;
        let lens = [data.u32()?, data.u32()?, data.u32()?];
        text(data)?;
        let mut read = lens.map(|len| if len > 0 { tokens(data) } else { None }).into_iter();
        let mut next = || read.next().flatten().and_then(|f| self.formula(f, at, From::Rule));
        let mut out = Building {
            rule: Rule {
                attrs: String::new(),
                change: self.changes.get(change as usize).copied(),
                stop: flags & 2 != 0,
                priority: priority as i32,
                inner: String::new(),
            },
            kind,
            flags: 0,
            set: 0,
            lengths: (0, 0),
            stops: Vec::new(),
            colors: Vec::new(),
        };
        let own = match kind {
            // The lowest are marked here, and the highest in the older format.
            5 => rule::template(5, (flags >> 3 & 1 ^ 1) | (flags >> 4 & 1) << 1, n as u16),
            2 => rule::template(menu as u16, 0, n as u16),
            _ => None,
        };
        if let Some(attrs) = own {
            out.rule.attrs = attrs;
        } else if matches!(kind, 1 | 2) {
            let first = next()?;
            out.rule.inner = format!("<formula>{}</formula>", write::formula(&first));
            out.rule.attrs = "type=\"expression\"".into();
            if kind == 1 {
                out.rule.attrs = format!("type=\"cellIs\" operator=\"{}\"", COMPARISONS.get((n as usize).checked_sub(1)?)?);
                if n <= 2 {
                    let _ = write!(out.rule.inner, "<formula>{}</formula>", write::formula(&next()?));
                }
            }
        }
        Some(out)
    }

    fn scale(&self, kind: u32, data: &mut Bytes, rule: &mut Building, at: (u32, u32)) -> Option<()> {
        match kind {
            id::ICONS => (rule.set, rule.flags) = (data.u32()? as usize, data.u16()?),
            id::BAR => {
                rule.lengths = (byte(data)?, byte(data)?);
                rule.flags = byte(data)? as u16;
            }
            id::COLOR => rule.colors.push(color(data)?.unwrap_or(Color::Auto)),
            id::STOP => {
                let (kind, value) = (data.u32()?, real(data)?);
                data.u32()?;
                let included = data.u32()? != 0;
                let formula = if data.u32()? > 0 { tokens(data).and_then(|f| self.formula(f, at, From::Rule)) } else { None };
                rule.stops.push(Stop { kind: kind as u8, value, formula, included });
            }
            _ => {}
        }
        Some(())
    }

    fn notes(&self, part: &[u8], s: &mut Sheet) {
        let mut authors = Vec::new();
        for r in records(part) {
            let mut data = Bytes(r.data);
            match r.id {
                id::NOTE_AUTHOR => authors.push(text(&mut data).unwrap_or_default()),
                id::NOTE => {
                    if let (Some(author), Some(at)) = (data.u32(), area(&mut data)) {
                        let author = authors.get(author as usize).cloned().unwrap_or_default();
                        let (row, col) = (at.top, at.left);
                        s.notes.push(Note { row, col, author, text: Text::plain(""), visible: false, anchor: None, color: None });
                    }
                }
                id::NOTE_TEXT => {
                    if let (Some(note), Some(text)) = (s.notes.last_mut(), self.rich(&mut data)) {
                        note.text = text;
                    }
                }
                _ => {}
            }
        }
    }

    /// A table's part, from its records.
    fn table(&self, part: &[u8], n: u32) -> Option<String> {
        const TOTALS: [&str; 10] = ["none", "average", "count", "countNums", "max", "min", "sum", "stdDev", "var", "custom"];
        let (mut out, mut filter, mut style) = (String::new(), None, String::new());
        let mut columns: Vec<(String, String, String)> = Vec::new();
        let mut names = HashSet::new();
        let mut width = 0;
        for r in records(part) {
            let mut data = Bytes(r.data);
            let data = &mut data;
            match r.id {
                id::TABLE_START => {
                    let area = area(data)?;
                    width = area.right - area.left + 1;
                    let (_, _, header, totals) = (data.u32()?, data.u32()?, data.u32()?, data.u32()?);
                    data.take(4 + 7 * 4)?;
                    let (name, shown) = (text(data)?, text(data)?);
                    let name = if name.is_empty() { &shown } else { &name };
                    let _ = write!(
                        out,
                        "<table xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" id=\"{n}\" name=\"{}\" displayName=\"{}\" ref=\"{area}\"",
                        escape(name),
                        escape(&shown)
                    );
                    if header == 0 {
                        out.push_str(" headerRowCount=\"0\"");
                    }
                    let _ = if totals > 0 { write!(out, " totalsRowCount=\"1\"") } else { write!(out, " totalsRowShown=\"0\"") };
                    out.push('>');
                }
                id::FILTER => filter = area(data),
                id::TABLE_COLUMN => {
                    data.u32()?;
                    let total = data.u32()?;
                    data.take(16)?;
                    let (_, caption, label) = (text(data)?, text(data)?, text(data)?);
                    // Excel wants each name once.
                    let caption = if caption.is_empty() { format!("Column{}", columns.len() + 1) } else { caption };
                    let mut name = caption.clone();
                    let mut n = 1;
                    while !names.insert(name.to_lowercase()) {
                        n += 1;
                        name = format!("{caption}{n}");
                    }
                    let mut attrs = String::new();
                    if let Some(f) = TOTALS.get(total as usize).filter(|_| (1..9).contains(&total)) {
                        let _ = write!(attrs, " totalsRowFunction=\"{f}\"");
                    } else if !label.is_empty() {
                        let _ = write!(attrs, " totalsRowLabel=\"{}\"", header_name(&label));
                    }
                    columns.push((name, attrs, String::new()));
                }
                id::TABLE_FORMULA => {
                    data.take(1)?;
                    let formula = tokens(data).and_then(|f| self.formula(f, (0, 0), From::Name));
                    if let (Some(f), Some(last)) = (formula, columns.last_mut()) {
                        last.2 = format!("<calculatedColumnFormula>{}</calculatedColumnFormula>", write::formula(&f));
                    }
                }
                id::TABLE_STYLE => {
                    let flags = data.u16()?;
                    let name = text(data)?;
                    let on = |bit: u16| flags >> bit & 1;
                    style = format!(
                        "<tableStyleInfo{} showFirstColumn=\"{}\" showLastColumn=\"{}\" showRowStripes=\"{}\" showColumnStripes=\"{}\"/>",
                        if name.is_empty() { String::new() } else { format!(" name=\"{}\"", escape(&name)) },
                        on(0),
                        on(1),
                        on(2),
                        on(3)
                    );
                }
                _ => {}
            }
        }
        if out.is_empty() || columns.len() as u32 != width {
            return None;
        }
        if let Some(f) = filter {
            let _ = write!(out, "<autoFilter ref=\"{f}\"/>");
        }
        let _ = write!(out, "<tableColumns count=\"{width}\">");
        for (n, (name, attrs, formula)) in columns.iter().enumerate() {
            let _ = write!(out, "<tableColumn id=\"{}\" name=\"{}\"{attrs}", n + 1, header_name(name));
            let _ = if formula.is_empty() { write!(out, "/>") } else { write!(out, ">{formula}</tableColumn>") };
        }
        let _ = write!(out, "</tableColumns>{style}</table>");
        Some(out)
    }
}

/// A table column's name, whose lines are marked in a way of their own.
fn header_name(name: &str) -> String {
    escape(name).replace('\r', "_x000d_").replace('\n', "_x000a_")
}

/// A table's name and columns, for the formulas that use it.
fn table_names(part: &[u8]) -> Option<Table> {
    let mut out: Option<Table> = None;
    for r in records(part) {
        let mut data = Bytes(r.data);
        match r.id {
            id::TABLE_START => {
                let id = u32_at(r.data, 20)?;
                data.take(16 + 16 + 4 + 28)?;
                let (name, shown) = (text(&mut data)?, text(&mut data)?);
                out = Some(Table { id, name: if shown.is_empty() { name } else { shown }, columns: Vec::new() });
            }
            id::TABLE_COLUMN => {
                data.take(24)?;
                let (_, caption) = (text(&mut data)?, text(&mut data)?);
                out.as_mut()?.columns.push(caption);
            }
            _ => {}
        }
    }
    out
}

/// By the cell each is kept with: its kind, the cells that share it, and the rest of its record.
type SharedFormulas<'a> = HashMap<(u32, u32), Vec<(u32, Area, &'a [u8])>>;

fn shared_formulas(part: &[u8]) -> SharedFormulas<'_> {
    let mut out: SharedFormulas = HashMap::new();
    let (mut row, mut col) = (0, 0);
    for r in records(part) {
        match r.id {
            id::ROW => row = u32_at(r.data, 0).unwrap_or(0),
            id::FORMULA_TEXT..=id::FORMULA_ERROR => col = u32_at(r.data, 0).unwrap_or(0),
            id::SHARED | id::ARRAY | id::WHAT_IF => {
                let mut data = Bytes(r.data);
                if let Some(area) = area(&mut data) {
                    let corner = (area.top, area.left);
                    for place in [Some((row, col)), Some(corner).filter(|c| *c != (row, col))].into_iter().flatten() {
                        // One is usual, and a damaged file could have any number.
                        let list = out.entry(place).or_default();
                        if list.len() < 16 {
                            list.push((r.id, area, data.0));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A conditional format's rule as its records come.
struct Building {
    rule: Rule,
    kind: u32,
    flags: u16,
    set: usize,
    lengths: (u8, u8),
    stops: Vec<Stop>,
    colors: Vec<Color>,
}

impl Building {
    fn finish(mut self) -> Option<Rule> {
        let made = match self.kind {
            3 => rule::scale(&self.stops, &self.colors),
            4 => {
                let ends = self.stops.try_into().ok()?;
                rule::bar(&ends, self.lengths, *self.colors.first()?, self.flags != 0)
            }
            6 => rule::icons(self.set, &self.stops, self.flags & 2 != 0, self.flags & 4 != 0),
            _ => return Some(self.rule),
        };
        (self.rule.attrs, self.rule.inner) = made?;
        self.rule.change = None;
        Some(self.rule)
    }
}

/// What one column's filter shows.
#[derive(Default)]
struct Column {
    /// Values to show, as written, and whether empty cells are shown with them.
    values: Option<(String, bool)>,
    tests: Vec<(u8, Wanted)>,
    both: bool,
    top: Option<String>,
}

impl Column {
    fn read(&mut self, kind: u32, data: &mut Bytes) -> Option<()> {
        match kind {
            id::FILTER_VALUES => self.values = Some((String::new(), data.u32()? != 0)),
            id::FILTER_VALUE => _ = write!(self.values.as_mut()?.0, "<filter val=\"{}\"/>", escape(&text(data)?)),
            id::FILTER_DATE => {
                let (year, month, day) = (data.u16()?, data.u16()?, data.u32()?);
                let rest = [data.u16()?, data.u16()?, data.u16()?];
                data.take(6)?;
                let depth = data.u32()?.min(5) as usize;
                const NAMES: [&str; 6] = ["year", "month", "day", "hour", "minute", "second"];
                let parts = [year as u32, month as u32, day, rest[0] as u32, rest[1] as u32, rest[2] as u32];
                let out = &mut self.values.as_mut()?.0;
                out.push_str("<dateGroupItem");
                for (name, v) in NAMES.iter().zip(parts).take(depth + 1) {
                    let _ = write!(out, " {name}=\"{v}\"");
                }
                let _ = write!(out, " dateTimeGrouping=\"{}\"/>", NAMES[depth]);
            }
            id::FILTER_TOP => {
                let flags = byte(data)?;
                self.top = Some(rule::top_filter(flags & 1 != 0, flags & 2 != 0, real(data)?));
            }
            id::FILTER_CUSTOM => self.both = data.u32()? != 0,
            id::FILTER_TEST => {
                let (kind, sign) = (byte(data)?, byte(data)?);
                let value = data.take(8)?;
                let wanted = match kind {
                    4 => {
                        let mut out = String::new();
                        write::number(&mut out, f64::from_le_bytes(value.try_into().ok()?));
                        Wanted::Text(out)
                    }
                    6 => Wanted::Text(text(data)?),
                    8 => Wanted::Text(if value[0] != 0 { "TRUE" } else { "FALSE" }.into()),
                    0xC => Wanted::Blank,
                    0xE => Wanted::NotBlank,
                    _ => return None,
                };
                self.tests.push((sign, wanted));
            }
            _ => {}
        }
        Some(())
    }

    fn write(self) -> Option<String> {
        if let Some(top) = self.top {
            return Some(top);
        }
        if !self.tests.is_empty() {
            return Some(rule::custom_filter(&self.tests, self.both));
        }
        // Values come before dates.
        let (mut values, blank) = self.values?;
        if let Some(at) = values.find("<dateGroupItem") {
            let dates = values.split_off(at);
            let (late, dates): (Vec<_>, Vec<_>) = dates.split_inclusive("/>").partition(|v| v.starts_with("<filter"));
            values = values + &late.concat() + &dates.concat();
        }
        if values.is_empty() && !blank {
            return None;
        }
        Some(format!("<filters{}>{values}</filters>", if blank { " blank=\"1\"" } else { "" }))
    }
}

/// What a protected sheet still lets people do.
fn protection(data: &mut Bytes) -> Option<Protection> {
    let password = data.u16()?;
    let mut flags = [0; 16];
    for f in &mut flags {
        *f = data.u32()?;
    }
    // What's allowed, as the older format has it.
    let allowed = flags[1..].iter().enumerate().fold(0, |all, (n, f)| all | ((*f != 0) as u32) << n);
    (flags[0] != 0).then(|| Protection { password, objects: flags[1] == 0, scenarios: flags[2] == 0, attrs: allowed_attrs(allowed) })
}

fn view(data: &mut Bytes, v: &mut View) -> Option<()> {
    let flags = data.u16()?;
    let has = |bit: u16| flags & 1 << bit != 0;
    (v.formulas, v.gridlines, v.headings, v.zeros, v.right_to_left) = (has(1), has(2), has(3), has(4), has(5));
    v.outline = has(8);
    v.page_breaks = data.u32()? == 1;
    (v.top, v.left) = (data.u32()?, data.u32()?);
    let grid = byte(data)?;
    v.grid_color = (!has(9)).then_some(grid);
    data.take(3)?;
    let zoom = data.u16()?;
    v.zoom = if zoom == 0 { 100 } else { zoom };
    Some(())
}

fn page_setup(data: &mut Bytes, p: &mut Page) -> Option<()> {
    let (paper, scale) = (data.u32()?, data.u32()?);
    data.take(12)?;
    let (first, wide, tall) = (data.u32()?, data.u32()?, data.u32()?);
    let flags = data.u16()?;
    (p.paper, p.scale) = (Some(paper.min(999) as u16), scale.min(999) as u16);
    p.across_first = flags & 1 != 0;
    if flags & 0x40 == 0 {
        p.landscape = Some(flags & 2 != 0);
    }
    (p.gray, p.draft) = (flags & 8 != 0, flags & 0x10 != 0);
    p.notes = if flags & 0x20 == 0 { 0 } else { 1 + (flags >> 8 & 1) as u8 };
    p.first = (flags & 0x80 != 0).then_some(first.min(0x7FFF) as u16);
    if let Some(fit) = &mut p.fit {
        *fit = (wide.min(0x7FFF) as u16, tall.min(0x7FFF) as u16);
    }
    Some(())
}

fn font(data: &mut Bytes) -> Option<Font> {
    let (size, flags, weight, raised) = (data.u16()?, data.u16()?, data.u16()?, data.u16()?);
    let more = data.take(4)?;
    let color = color(data)?;
    let scheme = byte(data)?;
    let name = text(data)?;
    Some(Font {
        name,
        size: size as u32,
        bold: weight >= 600,
        italic: flags & 2 != 0,
        strike: flags & 8 != 0,
        outline: flags & 0x10 != 0,
        shadow: flags & 0x20 != 0,
        underline: more[0],
        raised: raised.min(2) as u8,
        color,
        family: more[1],
        charset: more[2],
        scheme: scheme.min(2),
    })
}

fn fill(data: &mut Bytes) -> Option<Fill> {
    let kind = data.u32()?;
    let (front, back) = (color(data)?, color(data)?);
    if kind != 0x28 {
        return Some(match kind {
            1..=18 => Fill::Pattern(kind as u8, front, back),
            _ => Fill::Pattern(0, None, None),
        });
    }
    let boxed = data.u32()? != 0;
    let mut numbers = [0.0; 5];
    for n in &mut numbers {
        *n = real(data)?;
    }
    let mut stops = Vec::new();
    for _ in 0..data.u32()?.min(256) {
        let color = color(data)?.unwrap_or(Color::Auto);
        stops.push((real(data)?, color));
    }
    write_gradient(boxed, numbers, &stops).map(Fill::Gradient)
}

fn border(data: &mut Bytes) -> Option<Border> {
    let flags = byte(data)?;
    let mut edge = || {
        let style = data.u16()? as u8;
        let color = color(data)?;
        Some(if style == 0 { Edge::default() } else { Edge(style.min(13), color) })
    };
    let (top, bottom, left, right, diagonal) = (edge()?, edge()?, edge()?, edge()?, edge()?);
    Some(Border { left, right, top, bottom, diagonal, down: flags & 1 != 0, up: flags & 2 != 0 })
}

/// What a conditional format changes: a list of properties ([MS-XLSB] 2.5.159).
fn change(data: &mut Bytes, styles: &mut Styles) -> Option<String> {
    data.take(4)?;
    let count = data.u16()?;
    let (mut font, mut format, mut align) = (String::new(), String::new(), Align::default());
    let mut looks: [Option<String>; 8] = Default::default();
    let (mut pattern, mut front, mut back) = (None, None, None);
    let mut edges = [const { None }; 5];
    let mut lock = (None, None);
    for _ in 0..count {
        let kind = data.u16()?;
        let len = data.u16()?.checked_sub(4)? as usize;
        let mut value = Bytes(data.take(len)?);
        let v = &mut value;
        let on = |v: &mut Bytes, tag: &str| byte(v).map(|b| if b != 0 { format!("<{tag}/>") } else { format!("<{tag} val=\"0\"/>") });
        let tagged = |tag: &str, c: Color| {
            let mut out = String::new();
            write::color(&mut out, tag, c);
            out
        };
        match kind {
            0 => pattern = byte(v),
            1 => front = color(v)?,
            2 => back = color(v)?,
            5 => looks[7] = color(v)?.map(|c| tagged("color", c)),
            6..=0xA => {
                let color = color(v)?;
                edges[kind as usize - 6] = Some(Edge(v.u16()?.min(13) as u8, color));
            }
            0xF => align.horizontal = byte(v)?,
            0x10 => align.vertical = byte(v)?.min(4),
            0x11 => align.rotation = byte(v)?,
            0x14 => align.wrap = byte(v)? != 0,
            0x19 => looks[0] = Some(if v.u16()? >= 600 { "<b/>" } else { "<b val=\"0\"/>" }.into()),
            0x1A => {
                let mut out = String::new();
                match v.u16()? {
                    0 => out.push_str("<u val=\"none\"/>"),
                    u => write::underline(&mut out, u as u8),
                }
                looks[5] = Some(out);
            }
            0x1C => looks[1] = on(v, "i"),
            0x1D => looks[2] = on(v, "strike"),
            0x1E => looks[3] = on(v, "outline"),
            0x1F => looks[4] = on(v, "shadow"),
            0x24 => looks[6] = v.u32().filter(|s| (20..=8191).contains(s)).map(|s| format!("<sz val=\"{}\"/>", s as f64 / 20.0)),
            0x26 => {
                let n = v.u16()? as usize;
                let code = utf16(v.take(n * 2)?);
                let id = styles.format(&code);
                format = format!("<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>", escape(&code));
            }
            0x29 if format.is_empty() => {
                let id = v.u16()?;
                format = format!("<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>", escape(styles.code(id)));
            }
            0x2B => lock.0 = Some(byte(v)? != 0),
            0x2C => lock.1 = Some(byte(v)? != 0),
            _ => {}
        }
    }
    for look in looks.into_iter().flatten() {
        font.push_str(&look);
    }
    let mut out = if font.is_empty() { String::new() } else { format!("<font>{font}</font>") };
    out.push_str(&format);
    if pattern.is_some() || front.is_some() || back.is_some() {
        // A plain fill's color is the one behind here.
        write::fill(
            &mut out,
            &match pattern {
                Some(0) => Fill::Pattern(0, None, None),
                None | Some(1) => Fill::Pattern(1, front, back),
                Some(kind) => Fill::Pattern(kind, front, back),
            },
        );
    }
    out.push_str(&write::alignment(&align).unwrap_or_default());
    if edges.iter().any(Option::is_some) {
        out.push_str("<border>");
        for (tag, n) in [("left", 2), ("right", 3), ("top", 0), ("bottom", 1)] {
            if let Some(e) = edges[n] {
                write::edge(&mut out, tag, e);
            }
        }
        out.push_str("</border>");
    }
    if lock != (None, None) {
        let _ = write!(out, "<protection locked=\"{}\" hidden=\"{}\"/>", lock.0.unwrap_or(true) as u8, lock.1.unwrap_or(false) as u8);
    }
    Some(out)
}
