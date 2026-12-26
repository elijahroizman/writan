//! The style sheet, and which formatting each stretch of text has ([MS-DOC] 2.9.271, 2.4.6).

use std::collections::{HashMap, HashSet};

use office_legacy::records::{u16_at, u32_at};

use super::file::{plc, utf16, File, Table};
use super::props::{short_change, toggles, Names, ParaState, Run};
use crate::word::model::*;

struct Read {
    kind: u16,
    base: Option<u16>,
    id: String,
    toggles: u16,
    rtl: bool,
    list: Option<(u32, u8)>,
    frame: Option<Frame>,
}

/// The document's styles, by their number in it.
#[derive(Default)]
pub struct Styles {
    read: Vec<Option<Read>>,
    /// Each one's toggles, by its id.
    toggles: HashMap<String, u16>,
}

/// Word's own name for a style it has built in.
fn built_in(number: u16) -> Option<String> {
    Some(match number {
        0 => "Normal".into(),
        1..=9 => format!("heading {number}"),
        10..=18 => format!("index {}", number - 9),
        19..=27 => format!("toc {}", number - 18),
        28 => "Normal Indent".into(),
        29 => "footnote text".into(),
        30 => "annotation text".into(),
        31 => "header".into(),
        32 => "footer".into(),
        33 => "index heading".into(),
        34 => "caption".into(),
        35 => "table of figures".into(),
        38 => "footnote reference".into(),
        39 => "annotation reference".into(),
        40 => "line number".into(),
        41 => "page number".into(),
        42 => "endnote reference".into(),
        43 => "endnote text".into(),
        62 => "Title".into(),
        65 => "Default Paragraph Font".into(),
        74 => "Subtitle".into(),
        85 => "Hyperlink".into(),
        86 => "FollowedHyperlink".into(),
        87 => "Strong".into(),
        88 => "Emphasis".into(),
        105 => "Normal Table".into(),
        _ => return None,
    })
}

/// The names and ids styles have so far. Word wants each of them once.
#[derive(Default)]
pub struct StyleNames {
    names: HashSet<String>,
    ids: HashSet<String>,
}

impl StyleNames {
    pub fn name(&mut self, name: &str) -> String {
        free(&mut self.names, if name.is_empty() { "Style" } else { name }, " ")
    }

    /// A style's id: its name's letters and digits, as Word makes them.
    pub fn id(&mut self, name: &str) -> String {
        let mut id = String::new();
        for word in name.split(|c: char| !c.is_alphanumeric()) {
            let mut chars = word.chars();
            id.extend(chars.next().into_iter().flat_map(|c| c.to_uppercase()));
            id.extend(chars);
        }
        free(&mut self.ids, if id.is_empty() { "Style" } else { &id }, "")
    }
}

/// `name`, or with a number after it when that's taken. Capitals don't make it another.
fn free(taken: &mut HashSet<String>, name: &str, gap: &str) -> String {
    let name: String = name.chars().take(200).collect();
    let lower = name.to_lowercase();
    if taken.insert(lower.clone()) {
        return name;
    }
    (2..).find(|n| taken.insert(format!("{lower}{gap}{n}"))).map_or(name.clone(), |n| format!("{name}{gap}{n}"))
}

struct Entry<'a> {
    number: u16,
    kind: u16,
    base: Option<u16>,
    next: u16,
    hidden: bool,
    name: String,
    lists: Vec<&'a [u8]>,
}

/// One style's entry (`STD`). `size` is how long its fixed part is in this file.
fn entry(data: &[u8], size: usize) -> Option<Entry<'_>> {
    let words = [u16_at(data, 0)?, u16_at(data, 2)?, u16_at(data, 4)?, u16_at(data, 8).unwrap_or(0)];
    let mut at = size;
    let len = u16_at(data, at)? as usize;
    let name = utf16(data.get(at + 2..at + 2 + len * 2)?);
    at += 4 + len * 2;
    let mut lists = Vec::new();
    for _ in 0..words[2] & 0xF {
        at += at & 1;
        let Some(len) = u16_at(data, at) else { break };
        let Some(list) = data.get(at + 2..at + 2 + len as usize) else { break };
        lists.push(list);
        at += 2 + len as usize;
    }
    let base = words[1] >> 4;
    Some(Entry {
        number: words[0] & 0xFFF,
        kind: words[1] & 0xF,
        base: (base != 0xFFF).then_some(base),
        next: words[2] >> 4,
        hidden: words[3] & 2 != 0,
        name,
        lists,
    })
}

impl Styles {
    pub fn read(file: &File, names: &Names, doc: &mut Doc) -> Styles {
        let data = file.table(Table::Styles);
        let head = u16_at(data, 0).unwrap_or(0) as usize;
        let count = u16_at(data, 2).unwrap_or(0).min(4096) as usize;
        let size = u16_at(data, 4).unwrap_or(10) as usize;
        // Word's defaults are smaller than the new format's, and don't keep a paragraph's last line
        // from standing alone.
        let font = |at: usize| names.fonts.get(u16_at(data, 2 + at)? as usize).filter(|f| !f.is_empty()).cloned();
        doc.default_chars = Chars {
            font: font(12).or_else(|| Some("Times New Roman".into())),
            font_asian: font(14),
            font_complex: Some("Times New Roman".into()),
            size: Some(20),
            size_complex: Some(20),
            ..Chars::default()
        };
        doc.default_para = Para { widow_control: Some(false), ..Para::default() };

        let mut entries = Vec::new();
        let mut at = 2 + head;
        for _ in 0..count {
            let Some(len) = u16_at(data, at) else { break };
            let end = (at + 2 + len as usize).min(data.len());
            entries.push(entry(&data[at + 2..end], size));
            at = end;
        }

        let mut styles = Styles::default();
        let mut taken = StyleNames::default();
        let mut ids = Vec::new();
        for e in &entries {
            ids.push(e.as_ref().filter(|e| (1..=2).contains(&e.kind)).map(|e| {
                // Aliases come after commas.
                let own = e.name.split(',').next().unwrap_or("").trim().to_string();
                let name = taken.name(&built_in(e.number).unwrap_or(own));
                (taken.id(&name), name)
            }));
        }
        let id = |i: u16| ids.get(i as usize).cloned().flatten().map(|(id, _)| id);
        for (i, e) in entries.iter().enumerate() {
            let read = e.as_ref().and_then(|e| {
                let id = ids[i].as_ref()?.0.clone();
                Some(Read { kind: e.kind, base: e.base, id, toggles: 0, rtl: false, list: None, frame: None })
            });
            styles.read.push(read);
        }
        // What a style is based on comes first, since its toggles count from there.
        let mut order: Vec<usize> = Vec::new();
        let mut done = vec![false; entries.len()];
        for i in 0..entries.len() {
            let (mut chain, mut next) = (Vec::new(), Some(i));
            while let Some(i) = next.filter(|&i| i < entries.len() && !done[i]) {
                done[i] = true;
                chain.push(i);
                next = styles.read[i].as_ref().and_then(|s| s.base).map(|b| b as usize);
            }
            order.extend(chain.into_iter().rev());
        }
        let mut out: Vec<Option<Style>> = entries.iter().map(|_| None).collect();
        for i in order {
            let (Some(e), Some((own_id, name))) = (&entries[i], &ids[i]) else { continue };
            let same_kind = |b: &u16| styles.read.get(*b as usize).and_then(|s| s.as_ref()).is_some_and(|s| s.kind == e.kind);
            let base = e.base.filter(same_kind);
            let (base_toggles, base_rtl, base_list, base_frame) = base
                .and_then(|b| styles.read[b as usize].as_ref())
                .map_or((0, false, None, None), |b| (b.toggles, b.rtl, b.list, b.frame.clone()));
            let mut style = Style {
                kind: if e.kind == 1 { StyleKind::Paragraph } else { StyleKind::Character },
                id: own_id.clone(),
                name: name.clone(),
                based_on: base.and_then(id),
                next: id(e.next).filter(|n| e.kind == 1 && n != own_id),
                default: if e.kind == 1 { i == 0 } else { e.number == 65 },
                hidden: e.hidden,
                ..Style::default()
            };
            let (mut para, mut run) = (ParaState::default(), Run::default());
            if e.kind == 1 {
                // The first two bytes say again which style it is.
                para.apply(e.lists.first().and_then(|l| l.get(2..)).unwrap_or(&[]), &file.data);
            }
            if let Some(list) = e.lists.get(if e.kind == 1 { 1 } else { 0 }) {
                run.apply(list, base_toggles, names, &styles);
            }
            let level = para.level();
            style.para = para.finish(base_rtl, base_frame.as_ref());
            // A heading's level in a list can be all its style says about it.
            if let (None, Some(level)) = (style.para.list, level) {
                style.para.list = base_list.map(|(list, _)| (list, level));
            }
            run.chars.style = None;
            style.chars = run.chars;
            if (1..=9).contains(&e.number) && style.para.outline.is_none() {
                style.para.outline = Some(e.number as u8 - 1);
            }
            let rtl = style.para.rtl.unwrap_or(base_rtl);
            let list = style.para.list.or(base_list);
            let on = toggles(&style.chars, base_toggles);
            if let Some(read) = &mut styles.read[i] {
                (read.toggles, read.rtl, read.list) = (on, rtl, list);
                read.frame = style.para.frame.clone();
            }
            styles.toggles.insert(own_id.clone(), on);
            out[i] = Some(style);
        }
        doc.styles = out.into_iter().flatten().collect();
        styles
    }

    fn get(&self, number: u16) -> Option<&Read> {
        self.read.get(number as usize)?.as_ref()
    }

    pub fn id(&self, number: u16) -> Option<&str> {
        self.get(number).map(|s| s.id.as_str())
    }

    /// The id of a paragraph's style. Without one it's the default.
    pub fn para_id(&self, number: u16) -> Option<&str> {
        self.get(number).filter(|s| s.kind == 1).map(|s| s.id.as_str())
    }

    pub fn toggles(&self, number: u16) -> u16 {
        self.get(number).map_or(0, |s| s.toggles)
    }

    pub fn toggles_of(&self, id: &str) -> u16 {
        self.toggles.get(id).copied().unwrap_or(0)
    }

    pub fn is_rtl(&self, number: u16) -> bool {
        self.get(number).is_some_and(|s| s.rtl)
    }

    pub fn frame(&self, number: u16) -> Option<&Frame> {
        self.get(number)?.frame.as_ref()
    }

    pub fn list(&self, number: u16) -> Option<(u32, u8)> {
        self.get(number)?.list
    }
}

/// Stretches of the main stream and the formatting each has, from its pages of them (`FKP`).
struct Pages<'a>(Vec<(usize, usize, &'a [u8])>);

impl<'a> Pages<'a> {
    fn read(file: &'a File, table: Table) -> Pages<'a> {
        let mut out = Vec::new();
        for page in plc(file.table(table), 4).1 {
            let at = (u32_at(page, 0).unwrap_or(0) & 0x3F_FFFF) as usize * 512;
            let Some(page) = file.main.get(at..at + 512) else { continue };
            let count = page[511] as usize;
            let entry = if matches!(table, Table::CharPages) { 1 } else { 13 };
            if (count + 1) * 4 + count * entry > 511 {
                continue;
            }
            for i in 0..count {
                let (start, end) = (u32_at(page, i * 4).unwrap_or(0) as usize, u32_at(page, i * 4 + 4).unwrap_or(0) as usize);
                if end <= start {
                    continue;
                }
                let place = page[(count + 1) * 4 + i * entry] as usize * 2;
                let list = if place == 0 {
                    &[][..]
                } else if entry == 1 {
                    page.get(place + 1..place + 1 + page[place] as usize).unwrap_or(&[])
                } else {
                    // How many pairs of bytes, or if that's nothing, the next byte says.
                    let (from, len) = match page[place] {
                        0 => (place + 2, page.get(place + 1).copied().unwrap_or(0) as usize * 2),
                        n => (place + 1, n as usize * 2 - 1),
                    };
                    page.get(from..(from + len).min(511)).unwrap_or(&[])
                };
                out.push((start, end, list));
            }
        }
        out.sort_by_key(|p| p.0);
        Pages(out)
    }

    /// The first stretch that ends after this byte.
    fn from(&self, byte: usize) -> usize {
        self.0.partition_point(|p| p.1 <= byte)
    }
}

/// The formatting of every character and paragraph.
pub struct Formatting<'a> {
    file: &'a File,
    paras: Pages<'a>,
    /// Where each run starts, its own formatting, and its piece's.
    runs: Vec<(usize, &'a [u8], u16)>,
}

impl<'a> Formatting<'a> {
    pub fn read(file: &'a File) -> Formatting<'a> {
        let pages = Pages::read(file, Table::CharPages);
        let mut runs: Vec<(usize, &[u8], u16)> = Vec::new();
        for piece in &file.pieces {
            let size = if piece.wide { 2 } else { 1 };
            let end = piece.byte(piece.end);
            let mut at = piece.at;
            let mut i = pages.from(at);
            while at < end {
                let (list, next) = match pages.0.get(i) {
                    Some(&(start, stop, list)) if start <= at => {
                        i += 1;
                        (list, stop)
                    }
                    Some(&(start, ..)) => (&[][..], start),
                    None => (&[][..], end),
                };
                let from = piece.start + (at - piece.at) / size;
                if runs.last().is_none_or(|r| r.0 != from) {
                    runs.push((from, list, piece.change));
                }
                at = next.clamp(at + 1, end);
            }
        }
        Formatting { file, paras: Pages::read(file, Table::ParaPages), runs }
    }

    pub fn run_at(&self, character: usize) -> usize {
        self.runs.partition_point(|r| r.0 <= character).saturating_sub(1)
    }

    /// Where the run after this one starts.
    pub fn run_end(&self, run: usize) -> usize {
        self.runs.get(run + 1).map_or(usize::MAX, |r| r.0)
    }

    /// A piece's own formatting, for a run or paragraph in it.
    fn change(&self, change: u16, apply: &mut dyn FnMut(&[u8])) {
        if change & 1 != 0 {
            if let Some(list) = self.file.changes.get((change >> 1) as usize) {
                apply(list);
            }
        } else if let Some(one) = short_change(change) {
            apply(&one);
        }
    }

    pub fn run(&self, run: usize, base: u16, names: &Names, styles: &Styles) -> Run {
        let mut out = Run::default();
        let Some(&(_, list, change)) = self.runs.get(run) else { return out };
        out.apply(list, base, names, styles);
        self.change(change, &mut |list| out.apply(list, base, names, styles));
        out
    }

    /// The paragraph whose mark is this character: its style and formatting, and the lists of
    /// properties, which a table's row has its own among.
    pub fn para(&self, mark: usize) -> (u16, ParaState, &'a [u8]) {
        let mut out = ParaState::default();
        let Some(piece) = self.file.piece(mark) else { return (0, out, &[]) };
        let byte = piece.byte(mark);
        let list = self.paras.0.get(self.paras.from(byte)).filter(|p| p.0 <= byte).map_or(&[][..], |p| p.2);
        let mut style = u16_at(list, 0).unwrap_or(0);
        let list = list.get(2..).unwrap_or(&[]);
        out.apply(list, &self.file.data);
        self.change(piece.change, &mut |list| {
            out.apply(list, &self.file.data);
            for (id, v) in super::props::Changes(list) {
                if id == 0x4600 {
                    style = u16_at(v, 0).unwrap_or(style);
                }
            }
        });
        (style, out, list)
    }
}
