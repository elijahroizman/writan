//! Update fields: captions (`SEQ`) are numbered again, tables of contents list what's there now
//! (toc.rs), and cross-references (`REF`, `PAGEREF`, `NOTEREF`) say what the clause, text, note or
//! page they point to is now. Page numbers in headers and footers need no updating: resolve.rs works
//! those out as it draws. `refs.rs` puts captions and cross-references in.

use std::collections::HashMap;

use office_core::formats::docx::{read_blocks_to_show, read_run_props};
use office_core::model::{Block, Inline, Paragraph, Run, RunProps};
use office_core::xml::{ns, Element};
use office_engine::display;
use office_engine::edit::{self, Splice};
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::box_text::{boxes_in, BoxPlace};
use super::drawing_edit::DrawingId;
use super::resolve::{raw_show, text_with_page_fields, RawShow};
use super::style_ref::Case;
use super::{to_page, StoryId, WordView};
use crate::numbering::Place;
use crate::{word, NoteKind};

/// What updating the fields came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldsUpdated {
    /// How many cross-references the document has.
    pub found: usize,
    pub updated: usize,
    /// What they point to isn't in the document any more. They keep their text.
    pub missing: usize,
    /// They use an option Writan doesn't work out. They keep their text.
    pub skipped: usize,
    /// Caption numbers that changed.
    pub captions: usize,
    /// Tables of contents and of figures brought up to date.
    pub tables: usize,
    /// Indexes, too.
    pub indexes: usize,
    /// Citations that changed, and bibliographies brought up to date.
    pub citations: usize,
    pub bibliographies: usize,
    /// Ones put together in a way Writan doesn't follow. They stay as they are.
    pub tables_skipped: usize,
}

/// What a cross-reference shows of what it points to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shows {
    #[default]
    Text,
    Page,
    /// The clause's own number (`\n`), with the levels it's in (`\w`), or with those the
    /// reference isn't in too (`\r`).
    Number,
    FullNumber,
    RelativeNumber,
    /// The number of a footnote or endnote, or that raised as in the text (`\f`).
    Note,
    RaisedNote,
    /// Only whether it's above or below.
    Place,
}

/// A cross-reference's instruction.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Reference {
    pub mark: String,
    pub shows: Shows,
    /// It says "above" or "below" after a number, or instead of a page number on the same page (`\p`).
    pub place: bool,
    /// What goes between the numbers of a clause's levels (`\d`).
    pub between: Option<String>,
    /// A clause's number goes without words such as "Section" (`\t`).
    pub bare: bool,
    pub link: bool,
    pub case: Option<Case>,
}

impl Reference {
    /// The bookmark a field points to, and what it asks for: `None` when it uses an option not worked out
    /// here. `None` for a field that isn't a cross-reference.
    pub fn parse(instr: &str) -> Option<(String, Option<Reference>)> {
        let mut words = tokens(instr).into_iter();
        let kind = words.next()?.to_ascii_uppercase();
        let mut out = Reference {
            shows: match kind.as_str() {
                "REF" => Shows::Text,
                "PAGEREF" => Shows::Page,
                "NOTEREF" => Shows::Note,
                _ => return None,
            },
            mark: words.next()?,
            ..Default::default()
        };
        let mark = out.mark.clone();
        while let Some(word) = words.next() {
            match (word.to_ascii_lowercase().as_str(), out.shows) {
                ("\\h", _) => out.link = true,
                ("\\p", _) => out.place = true,
                ("\\*", _) => match words.next() {
                    Some(f) if matches!(f.to_ascii_uppercase().as_str(), "MERGEFORMAT" | "CHARFORMAT") => {}
                    Some(f) if kind == "REF" && Case::of(&f).is_some() => out.case = Case::of(&f),
                    _ => return Some((mark, None)),
                },
                ("\\f", Shows::Note) => out.shows = Shows::RaisedNote,
                ("\\n", Shows::Text) => out.shows = Shows::Number,
                ("\\w", Shows::Text) => out.shows = Shows::FullNumber,
                ("\\r", Shows::Text) => out.shows = Shows::RelativeNumber,
                ("\\d", _) if kind == "REF" => out.between = words.next(),
                ("\\t", _) if kind == "REF" => out.bare = true,
                _ => return Some((mark, None)),
            }
        }
        // With nothing beside it, the place is all there is to say.
        if out.place && matches!(out.shows, Shows::Text | Shows::Note | Shows::RaisedNote) {
            out.shows = Shows::Place;
        }
        Some((mark, Some(out)))
    }

    /// The instruction, as Word writes it.
    pub fn instruction(&self) -> String {
        let (name, switch) = match self.shows {
            Shows::Text => ("REF", ""),
            Shows::Page => ("PAGEREF", ""),
            Shows::Number => ("REF", "\\n "),
            Shows::FullNumber => ("REF", "\\w "),
            Shows::RelativeNumber => ("REF", "\\r "),
            Shows::Note => ("NOTEREF", ""),
            Shows::RaisedNote => ("NOTEREF", "\\f "),
            Shows::Place => ("REF", "\\p "),
        };
        let place = if self.place && self.shows != Shows::Place { "\\p " } else { "" };
        let between = self.between.as_ref().map_or(String::new(), |b| format!("\\d \"{}\" ", b.replace('"', "")));
        let link = if self.link { "\\h " } else { "" };
        format!(" {name} {} {switch}{place}{between}{link}", self.mark)
    }
}

/// How a field's markup is kept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kept {
    /// In the paragraph, its marks and its result each on their own.
    Runs,
    /// A `w:fldSimple`: the inline it is.
    Simple(usize),
    /// Whole inside something else, such as a tracked insertion or a link: that inline, and which field in it.
    Inside(usize, usize),
}

/// A field in a paragraph.
pub(super) struct Field {
    pub instr: String,
    /// All of it, in the paragraph's flat text.
    pub begin: u32,
    pub end: u32,
    /// Where its result is. All of it, for one that's one inline.
    pub from: u32,
    pub to: u32,
    /// What the result says, tracked deletions left out. `None` when it can't be replaced: it
    /// holds more than text.
    pub text: Option<String>,
    pub props: RunProps,
    pub kept: Kept,
    /// The inline it starts at.
    pub at: usize,
    /// It's kept from being updated (`w:fldLock`), by Word too.
    pub locked: bool,
}

/// Whether a field is locked against updating (`w:fldLock`).
fn locked(field: &Element) -> bool {
    field.attr_ns(ns::W, "fldLock").is_some_and(|v| !matches!(v, "0" | "false" | "off"))
}

/// Whether a `w:fldSimple` holds runs of text and nothing else.
fn only_text(field: &Element) -> bool {
    field.elements().all(|r| r.is(ns::W, "r") && r.elements().all(|e| e.is(ns::W, "rPr") || e.is(ns::W, "t")))
}

/// The outermost fields in some markup, each with what its result says, as in [`Field`], and whether it's locked.
fn fields_inside(xml: &Element) -> Vec<(String, Option<String>, bool)> {
    type Found = (String, Option<String>, bool);
    fn walk(el: &Element, open: &mut Vec<bool>, now: &mut Found, out: &mut Vec<Found>) {
        for e in el.elements().filter(|e| !e.is(ns::W, "del")) {
            if e.is(ns::W, "fldChar") {
                match e.attr_ns(ns::W, "fldCharType") {
                    Some("begin") => {
                        if open.is_empty() {
                            *now = (String::new(), Some(String::new()), locked(e));
                        } else {
                            now.1 = None;
                        }
                        open.push(false);
                    }
                    Some("separate") => open.last_mut().into_iter().for_each(|shows| *shows = true),
                    _ => {
                        if open.pop() == Some(true) && open.is_empty() {
                            out.push(std::mem::take(now));
                        }
                    }
                }
            } else if e.is(ns::W, "instrText") {
                if open[..] == [false] {
                    now.0.push_str(&e.text());
                }
            } else if e.is(ns::W, "t") {
                if let (true, Some(t)) = (open[..] == [true], &mut now.1) {
                    t.push_str(&e.text());
                }
            } else {
                walk(e, open, now, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(xml, &mut Vec::new(), &mut Default::default(), &mut out);
    out
}

/// Puts `new` in place of the result of the `nth` of [`fields_inside`].
fn set_inside(xml: &mut Element, nth: usize, new: &str) {
    fn walk(el: &mut Element, open: &mut Vec<bool>, left: &mut usize, new: &mut Option<&str>) {
        for e in el.elements_mut().filter(|e| !e.is(ns::W, "del")) {
            if e.is(ns::W, "fldChar") {
                match e.attr_ns(ns::W, "fldCharType") {
                    Some("begin") => open.push(false),
                    Some("separate") => open.last_mut().into_iter().for_each(|shows| *shows = true),
                    _ => {
                        if open.pop() == Some(true) && open.is_empty() {
                            *left = left.wrapping_sub(1);
                        }
                    }
                }
            } else if e.is(ns::W, "t") && open[..] == [true] && *left == 0 {
                // All of it goes in the first run, and nothing in the rest.
                *e = Element::new(ns::W, "t").with_attr(ns::XML, "space", "preserve").with_text(new.take().unwrap_or(""));
            } else {
                walk(e, open, left, new);
            }
        }
    }
    walk(xml, &mut Vec::new(), &mut { nth }, &mut Some(new));
}

/// Whether some markup holds whole fields, rather than being a part of one or something deleted.
fn holds_fields(xml: &Element) -> bool {
    !xml.is(ns::W, "r") && !xml.is(ns::W, "del") && !xml.is(ns::W, "moveFrom") && xml.descendant(ns::W, "instrText").is_some()
}

impl Field {
    /// Whether it can be changed without what's around it. One in a longer insertion can't: that's one character here.
    pub(super) fn alone(&self, p: &Paragraph) -> bool {
        let Kept::Inside(i, _) = self.kept else { return true };
        let Inline::Raw { xml } = &p.content[i] else { return true };
        let mut said = String::new();
        shown_text(xml, &mut said);
        self.text.as_ref() == Some(&said)
    }
}

/// What some markup shows, with a mark for what isn't text.
fn shown_text(e: &Element, out: &mut String) {
    for c in e.elements() {
        match c.local.as_str() {
            "t" if c.in_ns(ns::W) => out.push_str(&c.text()),
            "rPr" | "sdtPr" | "fldChar" | "instrText" | "lastRenderedPageBreak" => {}
            _ if e.is(ns::W, "r") || !c.in_ns(ns::W) => out.push(text::OBJECT),
            _ => shown_text(c, out),
        }
    }
}

/// The fields in a paragraph that start and end in it, in order. Not those in its drawings' text.
pub(super) fn fields(p: &Paragraph) -> Vec<Field> {
    let flat = text::flat(p);
    let mut out = Vec::new();
    let mut depth = 0;
    let mut in_result = false;
    let blank = |at: usize, begin, from| Field {
        instr: String::new(),
        begin,
        end: from,
        from,
        to: from,
        text: Some(String::new()),
        props: RunProps::default(),
        kept: Kept::Runs,
        at,
        locked: false,
    };
    let mut field = blank(0, 0, 0);
    for (i, inline) in p.content.iter().enumerate() {
        let (start, end) = flat.spans[i];
        let show = match inline {
            Inline::Raw { xml } if depth == 0 && holds_fields(xml) => {
                let props = xml.descendant(ns::W, "rPr").map(read_run_props).unwrap_or_default();
                for (nth, (instr, text, locked)) in fields_inside(xml).into_iter().enumerate() {
                    let kept = Kept::Inside(i, nth);
                    out.push(Field { instr, end, to: end, text, props: props.clone(), kept, locked, ..blank(i, start, start) });
                }
                continue;
            }
            Inline::Raw { xml } => raw_show(xml),
            Inline::Text(r) => {
                if in_result && r.tracked.deleted.is_none() {
                    if field.text.as_deref() == Some("") {
                        field.props = r.props.clone();
                    }
                    if let Some(t) = &mut field.text {
                        t.push_str(&r.text);
                    }
                }
                continue;
            }
            _ => {
                field.text = None;
                continue;
            }
        };
        match show {
            RawShow::FieldBegin => {
                depth += 1;
                if depth == 1 {
                    (field, in_result) = (blank(i, start, end), false);
                    field.locked = matches!(inline, Inline::Raw { xml } if xml.child(ns::W, "fldChar").is_some_and(locked));
                } else {
                    field.text = None;
                }
            }
            RawShow::FieldInstr(s) if depth == 1 && !in_result => field.instr.push_str(&s),
            RawShow::FieldSeparate if depth == 1 => (field.from, in_result) = (end, true),
            RawShow::FieldEnd => {
                if depth == 1 && in_result {
                    (field.to, field.end) = (start, end);
                    out.push(std::mem::replace(&mut field, blank(i, end, end)));
                }
                depth = i32::max(depth - 1, 0);
                in_result &= depth > 0;
            }
            RawShow::Simple(instr, shown) if depth == 0 => {
                let Inline::Raw { xml } = inline else { continue };
                let props = xml.descendant(ns::W, "rPr").map(read_run_props).unwrap_or_default();
                let text = only_text(xml).then_some(shown);
                out.push(Field { instr, end, to: end, text, props, kept: Kept::Simple(i), locked: locked(xml), ..blank(i, start, start) });
            }
            RawShow::Deleted(_) => {}
            // Spelling marks can go with the text. Bookmarks and comments in it can't.
            RawShow::Hidden if matches!(inline, Inline::Raw { xml } if xml.is(ns::W, "proofErr") || xml.is(ns::W, "del")) => {}
            _ => field.text = None,
        }
    }
    out
}

/// The fields in a paragraph that say nothing, such as the marks for an index (`XE`) or a table of contents
/// (`TC`): where each is, and its instruction.
pub(super) fn silent_fields(p: &Paragraph) -> Vec<(u32, u32, String)> {
    fn walk(el: &Element, open: &mut Vec<Option<String>>, out: &mut Vec<String>) {
        if el.is(ns::W, "fldChar") {
            match el.attr_ns(ns::W, "fldCharType") {
                Some("begin") => open.push(Some(String::new())),
                Some("separate") => open.last_mut().into_iter().for_each(|f| *f = None),
                _ => out.extend(open.pop().flatten()),
            }
        } else if el.is(ns::W, "instrText") {
            if let Some(Some(f)) = open.last_mut() {
                f.push_str(&el.text());
            }
        } else if el.is(ns::W, "fldSimple") {
            out.extend(el.attr_ns(ns::W, "instr").filter(|_| el.text().is_empty()).map(str::to_string));
        } else if !el.is(ns::W, "del") && !super::has_drawing(el) {
            el.elements().for_each(|e| walk(e, open, out));
        }
    }
    let (mut out, mut open, mut found) = (Vec::new(), Vec::new(), Vec::new());
    let (mut at, mut begin) = (0, 0);
    for inline in &p.content {
        let end = at + text::inline_len(inline);
        if let Inline::Raw { xml } = inline {
            if open.is_empty() {
                begin = at;
            }
            walk(xml, &mut open, &mut found);
            out.extend(found.drain(..).map(|instr| (begin, end, instr)));
        }
        at = end;
    }
    out
}

/// Makes a stretch of a paragraph take the fields it cuts into whole: one that lost its start, its end or all
/// it says would be left as marks that nothing shows.
pub(super) fn whole_fields(p: &Paragraph, mut a: u32, mut b: u32) -> (u32, u32) {
    let marks = |i: &Inline| matches!(i, Inline::Raw { xml } if xml.child(ns::W, "fldChar").is_some());
    if a >= b || !p.content.iter().any(marks) {
        return (a, b);
    }
    for f in fields(p).iter().filter(|f| f.kept == Kept::Runs) {
        if a >= f.end || b <= f.begin {
            continue;
        }
        if a >= f.to {
            // From right after what it says: its end, which doesn't show, stays.
            a = f.end;
        } else if b <= f.from {
            b = f.begin;
        } else if a < f.from || b > f.to || (a, b) == (f.from, f.to) {
            (a, b) = (a.min(f.begin), b.max(f.end));
        }
    }
    (a.min(b), b)
}

/// Whether an inline shows nothing and marks a place: a field's marks and code, a bookmark, a spelling mark.
pub(super) fn is_mark(i: &Inline) -> bool {
    let Inline::Raw { xml } = i else { return false };
    match xml.local.as_str() {
        "sdt" | "sdtEnd" => office_core::formats::docx::controls::is_mark(xml),
        "r" => xml.child(ns::W, "instrText").is_some() || xml.child(ns::W, "fldChar").is_some_and(|f| f.child(ns::W, "ffData").is_none()),
        "bookmarkStart" | "bookmarkEnd" | "proofErr" | "commentRangeStart" | "commentRangeEnd" => xml.in_ns(ns::W),
        _ => false,
    }
}

/// Moves `at` past the marks right beside it that nothing shows, forward or back.
pub(super) fn past_marks(p: &Paragraph, at: u32, forward: bool) -> u32 {
    let mut out = at;
    let spans = text::flat(p).spans;
    let mut step = |i: usize| {
        let (start, end) = spans[i];
        if (if forward { start } else { end }) == out && is_mark(&p.content[i]) {
            out = if forward { end } else { start };
        }
    };
    if forward {
        (0..spans.len()).for_each(&mut step);
    } else {
        (0..spans.len()).rev().for_each(&mut step);
    }
    out
}

/// A field as Word writes it, saying `text`: its start, its code, the end of that, its result and its end.
pub(super) fn written(instr: &str, text: &str, props: &RunProps) -> [Inline; 5] {
    let run = |child: Element| Inline::Raw { xml: Element::new(ns::W, "r").with_child(child) };
    let mark = |kind: &str| run(Element::new(ns::W, "fldChar").with_attr(ns::W, "fldCharType", kind));
    let code = Element::new(ns::W, "instrText").with_attr(ns::XML, "space", "preserve").with_text(instr);
    let result = Run { text: text.to_string(), props: props.clone(), ..Default::default() };
    [mark("begin"), run(code), mark("separate"), Inline::Text(result), mark("end")]
}

/// A bookmark: where it starts, and its text when that's in one paragraph. For one in a text box, where the
/// box is anchored.
pub(super) struct Bookmark {
    pub path: Path,
    pub offset: u32,
    pub text: Option<String>,
    /// The note whose number is in it.
    pub note: Option<(NoteKind, String)>,
}

#[derive(Default)]
pub(super) struct Targets {
    /// By name in lower case: Word doesn't tell those apart.
    marks: HashMap<String, Bookmark>,
    /// Where each numbered paragraph of the body stands in its list, in order.
    places: std::collections::BTreeMap<Path, Place>,
    /// The ones with a number that isn't worked out here.
    counted: Vec<Path>,
}

impl Targets {
    /// Whether what a bookmark is on has a number.
    pub fn numbered(&self, name: &str) -> bool {
        self.mark(name).is_some_and(|m| self.places.contains_key(&m.path))
    }

    pub fn mark(&self, name: &str) -> Option<&Bookmark> {
        self.marks.get(&name.to_lowercase())
    }

    fn add(&mut self, name: &str, mark: impl FnOnce() -> Bookmark) {
        self.marks.entry(name.to_lowercase()).or_insert_with(mark);
    }
}

/// Whether some markup has a bookmark called `name` in it, a drawing's text too.
pub(super) fn has_bookmark(el: &Element, name: &str) -> bool {
    let is = |n: &str| n.to_lowercase() == name.to_lowercase();
    el.is(ns::W, "bookmarkStart") && el.attr_ns(ns::W, "name").is_some_and(is) || el.elements().any(|e| has_bookmark(e, name))
}

pub(super) fn bookmark_name(el: &Element) -> Option<&str> {
    if el.is(ns::W, "bookmarkStart") {
        return el.attr_ns(ns::W, "name");
    }
    el.elements().find_map(bookmark_name)
}

/// A paragraph's place in the body, and whether it's in a content control, which keeps its own markup.
pub(super) type Placed<'a> = (Path, &'a Paragraph, bool);

/// The words of a field's instruction, quoted ones whole.
pub(super) fn tokens(instr: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, part) in instr.split(['"', '\u{201c}', '\u{201d}']).enumerate() {
        if i % 2 == 1 {
            out.push(part.to_string());
        } else {
            out.extend(part.split_whitespace().map(str::to_string));
        }
    }
    out
}

/// A field that numbers captions (`SEQ`).
pub(super) struct Sequence {
    /// As the field has it: with `_` for the spaces in a label.
    pub name: String,
    /// The number it sets (`\r`).
    set: Option<u32>,
    /// It says the last number again (`\c`).
    pub again: bool,
    /// The level of heading that starts the count again (`\s`).
    pub per: u8,
    /// How it's written, or `None` when it uses an option not worked out here.
    pub format: Option<&'static str>,
}

/// The level of heading whose number a caption starts with (`STYLEREF 1 \\s`).
pub(super) fn chapter_field(instr: &str) -> Option<usize> {
    let words = tokens(instr);
    let [name, level, switch] = &words[..] else { return None };
    let level = level.parse().ok().filter(|l| (1..10).contains(l));
    (name.eq_ignore_ascii_case("STYLEREF") && switch.eq_ignore_ascii_case("\\s")).then_some(level?)
}

pub(super) fn sequence(instr: &str) -> Option<Sequence> {
    let mut words = tokens(instr).into_iter().peekable();
    if !words.next()?.eq_ignore_ascii_case("SEQ") {
        return None;
    }
    let mut out = Sequence { name: words.next()?, set: None, again: false, per: 0, format: Some("decimal") };
    while let Some(word) = words.next() {
        match word.to_ascii_lowercase().as_str() {
            "\\n" => {}
            "\\c" => out.again = true,
            "\\r" => match words.next().and_then(|n| n.parse().ok()) {
                Some(n) => out.set = Some(n),
                None => out.format = None,
            },
            "\\s" => match words.next().and_then(|n| n.parse().ok()) {
                Some(n) => out.per = n,
                None => out.format = None,
            },
            "\\*" => match words.next().as_deref() {
                Some("ARABIC" | "Arabic" | "arabic" | "MERGEFORMAT" | "CHARFORMAT") => {}
                Some("ROMAN") => out.format = out.format.and(Some("upperRoman")),
                Some("roman") => out.format = out.format.and(Some("lowerRoman")),
                Some("ALPHABETIC") => out.format = out.format.and(Some("upperLetter")),
                Some("alphabetic") => out.format = out.format.and(Some("lowerLetter")),
                _ => out.format = None,
            },
            _ => out.format = None,
        }
    }
    Some(out)
}

/// Whether two names are one sequence's. A label's spaces are `_` in a `SEQ` field.
pub(super) fn same_sequence(a: &str, b: &str) -> bool {
    a.to_lowercase().replace(' ', "_") == b.to_lowercase().replace(' ', "_")
}

/// Whether a paragraph is numbered in the sequence called `name`.
pub(super) fn has_sequence(p: &Paragraph, name: &str) -> bool {
    p.content.iter().any(|i| matches!(i, Inline::Raw { .. }))
        && fields(p).iter().any(|f| sequence(&f.instr).is_some_and(|s| same_sequence(&s.name, name)))
}

impl WordView {
    /// The body's paragraphs in reading order, and the bookmarks between them, each with the
    /// number of the paragraph after it.
    pub(super) fn body_paras(&self) -> (Vec<Placed<'_>>, Vec<(usize, String)>) {
        type Out<'a> = (Vec<Placed<'a>>, Vec<(usize, String)>);
        fn walk<'a>(blocks: &'a [Block], raw: bool, at: &mut Vec<u32>, out: &mut Out<'a>) {
            for (i, b) in blocks.iter().enumerate() {
                at.push(i as u32);
                match b {
                    Block::Paragraph(p) => out.0.push((Path(at.clone()), p, raw)),
                    Block::Table(t) => {
                        for (r, row) in t.rows.iter().enumerate() {
                            for (c, cell) in row.cells.iter().enumerate().filter(|(_, c)| !c.covered) {
                                at.extend([r as u32, c as u32]);
                                walk(&cell.blocks, raw, at, out);
                                at.truncate(at.len() - 2);
                            }
                        }
                    }
                    Block::Raw { xml, preview } => {
                        if preview.is_empty() {
                            out.1.extend(bookmark_name(xml).map(|n| (out.0.len(), n.to_string())));
                        }
                        walk(preview, true, at, out);
                    }
                }
                at.pop();
            }
        }
        let mut out = Out::default();
        walk(self.blocks(StoryId::Body), false, &mut Vec::new(), &mut out);
        out
    }

    /// The first and last paragraphs a bookmark is in, of [`WordView::body_paras`].
    pub(super) fn bookmark_span(&self, name: &str) -> Option<(usize, usize)> {
        let (paras, _) = self.body_paras();
        let find = |local: &str, attr: &str, value: &str| {
            paras.iter().enumerate().find_map(|(n, (_, p, _))| {
                p.content.iter().find_map(|i| match i {
                    Inline::Raw { xml }
                        if xml.is(ns::W, local) && xml.attr_ns(ns::W, attr).is_some_and(|v| v.eq_ignore_ascii_case(value)) =>
                    {
                        Some((n, xml.attr_ns(ns::W, "id")?))
                    }
                    _ => None,
                })
            })
        };
        let (first, id) = find("bookmarkStart", "name", name)?;
        Some((first, find("bookmarkEnd", "id", id)?.0))
    }

    /// The text of the boxes anchored in a paragraph of a story: each box, the inline it's in, and its
    /// paragraphs, without opening it.
    pub(super) fn boxes_of(&self, story: StoryId, path: &Path, p: &Paragraph, holds: &str) -> Vec<(BoxPlace, Vec<Block>)> {
        let mut out = Vec::new();
        for (inline, i) in p.content.iter().enumerate() {
            let Inline::Raw { xml } = i else { continue };
            if !super::has_drawing(xml) {
                continue;
            }
            for (nth, text, content) in boxes_in(xml) {
                if content.descendant(ns::W, holds).is_none() {
                    continue;
                }
                let Some((pkg, part)) = self.doc.package.as_ref().zip(super::drawings::story_part(&self.doc, story)) else { continue };
                let id = DrawingId { path: path.clone(), inline, nth };
                out.push((BoxPlace { story, id, text }, read_blocks_to_show(pkg, &part, content)));
            }
        }
        out
    }

    /// The bookmarks and numbered paragraphs cross-references can point to.
    pub(super) fn targets(&self) -> Targets {
        let (paras, between) = self.body_paras();
        let mut out = Targets::default();
        for (nth, (path, p, _)) in paras.iter().enumerate() {
            let mut offset = 0;
            for (i, inline) in p.content.iter().enumerate() {
                if let Inline::Raw { xml } = inline {
                    if let Some(name) = bookmark_name(xml).filter(|_| !super::has_drawing(xml)) {
                        out.add(name, || {
                            let (mut text, note) = marked(p, i, xml);
                            // One on a whole paragraph, its mark too, ends at the start of the next.
                            if mark_end(p, i, xml).is_none() && paras.get(nth + 1).is_some_and(|(_, q, _)| ends_at_start(q, xml)) {
                                text = marked_text(&p.content[i..]);
                            }
                            Bookmark { path: path.clone(), offset, text, note }
                        });
                    }
                }
                offset += text::inline_len(inline);
            }
            for (place, blocks) in self.boxes_of(StoryId::Body, path, p, "bookmarkStart") {
                let offset = text::flat(p).spans[place.id.inline].0;
                each_para(&blocks, &mut Vec::new(), &mut |_, q| {
                    for (i, inline) in q.content.iter().enumerate() {
                        let Inline::Raw { xml } = inline else { continue };
                        if let Some(name) = bookmark_name(xml) {
                            out.add(name, || Bookmark { path: path.clone(), offset, text: marked(q, i, xml).0, note: None });
                        }
                    }
                });
            }
        }
        for (i, name) in between {
            if let Some((path, ..)) = paras.get(i) {
                out.add(&name, || Bookmark { path: path.clone(), offset: 0, text: None, note: None });
            }
        }
        if let Some(w) = word(&self.doc) {
            let places = w.numbering.places(paras.iter().map(|(_, p, _)| crate::counted(p, crate::list_of(&self.doc, p))));
            // What's left of a paragraph with its mark deleted is the next one's.
            let mut next = None;
            for ((path, p, _), place) in paras.into_iter().zip(places).rev() {
                let place = if crate::mark_gone(p) { next.clone() } else { place };
                next.clone_from(&place);
                if counts_itself(&p.content) {
                    out.counted.push(path);
                } else if let Some(place) = place {
                    out.places.insert(path, place);
                }
            }
        }
        out
    }

    /// The page a place in the body is on, from 0.
    pub(super) fn page_at(&mut self, host: &mut dyn Measurer, path: &Path, offset: u32) -> Option<usize> {
        let WordView { sections, pages, measure, styles, .. } = self;
        let top = *path.0.first()?;
        let si = sections.iter().position(|s| top >= s.first && top <= s.last)?;
        let (pb, dx, dy) = sections[si].flow.find(path)?;
        let (x, y, h) = display::caret_rect(&mut Ctx { host, measure, styles }, pb, dx, dy, offset, false);
        let (x, y, ..) = sections[si].flow.placed(path, 0.0, 0.0, (x, y, 0.0, h));
        Some(to_page(pages, sections, path, si, x, y).0)
    }

    /// The number of the page a place in the body is on, as that page shows it.
    pub(super) fn page_number_of(&mut self, host: &mut dyn Measurer, mark: &Bookmark) -> Option<String> {
        let page = self.page_at(host, &mark.path, mark.offset)?;
        if !self.sections[self.pages.get(page)?.section].section.pages_followed() {
            return None;
        }
        let (number, format) = self.page_shown(page);
        Some(self.chapter(page).unwrap_or_default() + &crate::numbering::format_number(number, format))
    }

    /// What each caption number in the body is now: where it is, which of its paragraph's fields it is, and
    /// the number, or `None` for one with an option not worked out here. `seen` hears of every `SEQ` field in
    /// the body's own paragraphs, and the number it comes to.
    pub(super) fn caption_numbers<F: FnMut(&Path, &str, u32)>(&self, seen: &mut F) -> Vec<(Spot, usize, Option<String>)> {
        let mut out = Vec::new();
        // A few sequences at most: Figure, Table, Equation.
        let mut counts: Vec<(String, u32, u32)> = Vec::new();
        // For each level of heading, how many have started it, and the number of the last.
        let mut started = [0u32; 10];
        let mut chapter: [Option<&str>; 10] = [None; 10];
        let Some(w) = word(&self.doc) else { return out };
        for (path, p, raw) in self.body_paras().0 {
            let style = p.props.style.as_deref().and_then(|id| w.styles.get(id));
            if let Some(level) = style.and_then(|s| s.heading_level()).map(usize::from) {
                started[level..].iter_mut().for_each(|n| *n += 1);
                chapter[level] = self.labels.get(&path).map(String::as_str);
                chapter[level + 1..].fill(None);
            }
            if !p.content.iter().any(|i| matches!(i, Inline::Raw { .. })) {
                continue;
            }
            let mut count = |spot: &dyn Fn() -> Spot, nth: usize, field: &Field, own: bool| {
                if let Some(seq) = sequence(&field.instr) {
                    let since = started[usize::from(seq.per.min(9))] * u32::from(seq.per > 0);
                    let i = counts.iter().position(|(name, ..)| same_sequence(name, &seq.name)).unwrap_or_else(|| {
                        counts.push((seq.name.clone(), since, 0));
                        counts.len() - 1
                    });
                    let (_, at, n) = &mut counts[i];
                    if *at != since {
                        (*at, *n) = (since, 0);
                    }
                    if !seq.again {
                        *n = seq.set.unwrap_or(*n + 1);
                    }
                    if own {
                        seen(&path, &seq.name, *n);
                    }
                    if !raw {
                        out.push((spot(), nth, seq.format.map(|f| crate::numbering::format_number(*n, f))));
                    }
                } else if let Some(level) = chapter_field(&field.instr).filter(|_| !raw) {
                    // "Chapter 2" and "2." number a caption with 2.
                    let number =
                        chapter[level].and_then(|l| l.split_whitespace().last()).map(|n| n.trim_matches(['.', ')', '(']).to_string());
                    out.push((spot(), nth, number.filter(|n| !n.is_empty())));
                }
            };
            let mut boxes = self.boxes_of(StoryId::Body, &path, p, "instrText").into_iter().peekable();
            let own = || Spot { boxed: None, path: path.clone() };
            let mut found = fields(p).into_iter().enumerate().peekable();
            // A box counts where it's anchored.
            for i in 0..p.content.len() {
                while let Some((nth, field)) = found.next_if(|(_, f)| f.at == i) {
                    count(&own, nth, &field, true);
                }
                while let Some((place, blocks)) = boxes.next_if(|(b, _)| b.id.inline == i) {
                    each_para(&blocks, &mut Vec::new(), &mut |at, q| {
                        for (nth, field) in fields(q).iter().enumerate() {
                            count(&|| Spot { boxed: Some(place.clone()), path: at.clone() }, nth, field, false);
                        }
                    });
                }
            }
        }
        out
    }

    /// Goes to a story, a box's text too, to change what's in it. `false` when it isn't there.
    pub(super) fn go_in(&mut self, spot: &Spot) -> bool {
        match &spot.boxed {
            Some(place) => {
                let Some(n) = self.box_story(place) else { return false };
                self.story = n;
            }
            None => self.story = StoryId::Body,
        }
        true
    }

    /// The same for one of [`Self::field_stories`]: only one box's text is open at a time.
    pub(super) fn go_to(&mut self, story: StoryId) -> bool {
        let place = if let StoryId::Box(n) = story { self.box_places.get(n as usize).cloned() } else { None };
        self.story = story;
        place.is_none_or(|b| self.box_story(&b).is_some())
    }

    /// Back to where the caret was.
    pub(super) fn go_back(&mut self, kept: (StoryId, Selection)) {
        (self.story, self.sel) = kept;
        self.settle_box();
        self.sel = self.clamp(self.sel.clone());
    }

    /// Numbers the captions again in the order they come.
    pub(super) fn update_captions(&mut self, out: &mut FieldsUpdated, kept: &mut (StoryId, Selection)) {
        // The last first: changing one leaves those before it where they are.
        for (spot, nth, new) in self.caption_numbers(&mut |_, _, _| {}).into_iter().rev() {
            if !self.go_in(&spot) {
                continue;
            }
            let story = self.story;
            let Some(p) = pos::para(self.blocks(story), &spot.path) else { continue };
            let Some(field) = fields(p).into_iter().nth(nth) else { continue };
            let (Some(new), Some(old)) = (new, &field.text) else { continue };
            if new == *old || old.is_empty() || field.locked {
                continue;
            }
            out.captions += 1;
            for s in self.set_result(story, &spot.path, &field, &new) {
                if kept.0 == story {
                    super::collab::map_pos(&mut kept.1.anchor, &s);
                    super::collab::map_pos(&mut kept.1.focus, &s);
                }
            }
        }
    }

    /// The stories with cross-references to update: the text, headers, footers and notes, and the boxes in
    /// them that have any fields.
    pub(super) fn field_stories(&mut self) -> Vec<StoryId> {
        let mut out: Vec<StoryId> = self.stories().collect();
        let mut boxes = Vec::new();
        for &story in &out {
            each_para(self.blocks(story), &mut Vec::new(), &mut |path, p| {
                boxes.extend(self.boxes_of(story, path, p, "instrText").into_iter().map(|(place, _)| place));
            });
        }
        out.extend(boxes.iter().filter_map(|b| self.box_story(b)));
        out
    }

    /// Where in the body a place in a story counts as, for saying what's above and below it. `None` in a header.
    pub(super) fn body_place(&self, story: StoryId, path: &Path, offset: u32) -> Option<Pos> {
        match story {
            StoryId::Body => Some(Pos::new(path.clone(), offset)),
            StoryId::Note(i) => self.after_note_ref(i),
            StoryId::Box(n) => {
                let place = self.box_places.get(n as usize)?;
                let p = pos::para(self.blocks(place.story), &place.id.path)?;
                self.body_place(place.story, &place.id.path, text::flat(p).spans.get(place.id.inline)?.0)
            }
            StoryId::Story(_) => None,
        }
    }

    /// What a cross-reference at `from` in a story comes to. `None` when that can't be worked out.
    pub(super) fn reference_text(
        &mut self,
        host: &mut dyn Measurer,
        targets: &Targets,
        want: &Reference,
        (story, path, offset): (StoryId, &Path, u32),
    ) -> Option<String> {
        let target = targets.mark(&want.mark)?;
        let place = |v: &Self| {
            let from = v.body_place(story, path, offset)?;
            Some(if Pos::new(target.path.clone(), target.offset) < from { "above" } else { "below" })
        };
        let mut out = match want.shows {
            Shows::Text => target.text.clone()?,
            Shows::Place => return place(self).map(str::to_string),
            Shows::Page if want.place => {
                let from = self.body_place(story, path, offset)?;
                let (here, there) = (self.page_at(host, &from.path, from.offset)?, self.page_at(host, &target.path, target.offset)?);
                return if here == there {
                    place(self).map(str::to_string)
                } else {
                    Some(format!("on page {}", self.page_number_of(host, target)?))
                };
            }
            Shows::Page => self.page_number_of(host, target)?,
            Shows::Note | Shows::RaisedNote => {
                let (kind, id) = target.note.as_ref()?;
                self.extras.note_label(*kind, id)
            }
            _ if targets.counted.contains(&target.path) => return None,
            _ => match targets.places.get(&target.path) {
                Some(to) => {
                    // It counts as in the last item of the same list before it, or the one it's in.
                    let here = self.body_place(story, path, offset).map(|p| p.path);
                    let from = here.and_then(|here| targets.places.range(..=here).rev().map(|(_, p)| p).find(|p| p.list == to.list));
                    self.number_shown(to, from, want)?
                }
                // As Word has it.
                None => "0".into(),
            },
        };
        if want.place && !matches!(want.shows, Shows::Text | Shows::Page) {
            out = format!("{out} {}", place(self)?);
        }
        out = want.case.map_or(out.clone(), |c| c.write(&out));
        Some(out).filter(|t| !t.is_empty() && !t.contains(['\n', text::OBJECT]))
    }

    /// Brings caption numbers, tables of contents and every cross-reference up to date, in the
    /// text, headers, footers, notes and text boxes, as one change. One that points to something gone keeps its
    /// text, and the first is selected.
    pub fn update_fields(&mut self, host: &mut dyn Measurer) -> FieldsUpdated {
        let mut out = FieldsUpdated::default();
        let mut kept = (self.story, self.sel.clone());
        // The first in the document that points to something gone, by its story and place.
        let mut gone: Option<(usize, StoryId, Selection)> = None;
        self.pending = None;
        self.history.seal();
        self.begin_group();
        self.layout(host);
        self.update_captions(&mut out, &mut kept);
        self.update_citations(&mut out, &mut kept);
        // Page numbers after the rest, which can move text to other pages.
        for page_pass in [false, true] {
            if page_pass {
                self.layout(host);
                // The place to show in the end goes along with what the tables move.
                let shown = match &mut gone {
                    Some((_, StoryId::Body, sel)) => Some(sel),
                    _ if kept.0 == StoryId::Body => Some(&mut kept.1),
                    _ => None,
                };
                self.story = StoryId::Body;
                self.sel = shown.as_deref().cloned().unwrap_or_else(|| Selection::caret(Pos::start()));
                self.update_tables(host, None, false, &mut out);
                if let Some(shown) = shown {
                    *shown = self.sel.clone();
                }
            }
            let tables = super::toc::tables(self.blocks(StoryId::Body));
            let targets = self.targets();
            for (nth, story) in self.field_stories().into_iter().enumerate() {
                if !self.go_to(story) {
                    continue;
                }
                let mut at = pos::story_start(self.blocks(story)).map(|p| p.path);
                while let Some(path) = at {
                    if story == StoryId::Body && tables.iter().any(|t| t.has(&path)) {
                        at = pos::next_para(self.blocks(story), &path);
                        continue;
                    }
                    let found = pos::para(self.blocks(story), &path).map(fields).unwrap_or_default();
                    // The last first: changing one leaves those before it where they are.
                    for field in found.into_iter().rev() {
                        let Some((mark, want)) = Reference::parse(&field.instr) else { continue };
                        if want.as_ref().is_some_and(|w| w.shows == Shows::Page) != page_pass {
                            continue;
                        }
                        out.found += 1;
                        if field.locked {
                            continue;
                        }
                        let (Some(want), Some(old)) = (want, &field.text) else {
                            out.skipped += 1;
                            continue;
                        };
                        if targets.mark(&mark).is_none() {
                            out.missing += 1;
                            let end = |o| Pos::new(path.clone(), o);
                            let sel = Selection { anchor: end(field.from), focus: end(field.to) };
                            let first = gone.as_ref().is_none_or(|(n, _, first)| (nth, &sel.anchor) < (*n, &first.anchor));
                            if first && !matches!(story, StoryId::Box(_)) {
                                gone = Some((nth, story, sel));
                            }
                            continue;
                        }
                        match self.reference_text(host, &targets, &want, (story, &path, field.begin)) {
                            None => out.skipped += 1,
                            Some(new) if new == *old => {}
                            Some(new) => {
                                out.updated += 1;
                                let len = |v: &WordView| pos::para(v.blocks(story), &path).map_or(0, text::len);
                                let before = len(self);
                                for s in self.set_result(story, &path, &field, &new) {
                                    if kept.0 == story {
                                        super::collab::map_pos(&mut kept.1.anchor, &s);
                                        super::collab::map_pos(&mut kept.1.focus, &s);
                                    }
                                }
                                if let Some((n, _, sel)) = &mut gone {
                                    if *n == nth && sel.anchor.path == path && sel.anchor.offset >= field.to {
                                        for end in [&mut sel.anchor, &mut sel.focus] {
                                            end.offset = end.offset + len(self) - before;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    at = pos::next_para(self.blocks(story), &path);
                }
            }
        }
        self.go_back(kept);
        self.end_group();
        self.stale = true;
        if let Some((_, story, sel)) = gone {
            self.show_in(story, sel);
        }
        out
    }

    /// The bookmark the cross-reference at a point of a page goes to, for a click with ⌘ or Ctrl.
    pub fn reference_at(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> Option<String> {
        let at = self.hit(host, page, x, y)?;
        let p = pos::para(self.blocks(self.story), &at.path)?;
        let field = fields(p).into_iter().find(|f| f.begin <= at.offset && at.offset <= f.end)?;
        Reference::parse(&field.instr)?.1.filter(|r| r.link).map(|r| r.mark)
    }

    /// A clause's number as a cross-reference in the paragraph at `from` shows it.
    fn number_shown(&self, to: &Place, from: Option<&Place>, want: &Reference) -> Option<String> {
        let parts = word(&self.doc)?.numbering.parts(to)?;
        let skip = match want.shows {
            Shows::Number => parts.len().saturating_sub(1),
            // The levels the reference is in itself go without saying.
            Shows::RelativeNumber => from.map_or(0, |from| {
                let shared = |level: usize| to.under[level].is_some() && from.under[level] == to.under[level];
                parts.iter().take(parts.len().saturating_sub(1)).take_while(|(level, _)| shared(*level)).count()
            }),
            _ => 0,
        };
        let parts = &parts[skip..];
        // "SECTION 3: " is "SECTION 3 " in a reference, and "Step 1:" itself.
        let ending = parts.last().map_or("", |(_, label)| &label[label.trim_end().len()..]);
        let stops: &[char] = if ending.is_empty() { &['.'] } else { &['.', ':'] };
        let parts: Vec<&str> = parts.iter().map(|(_, label)| label.trim()).collect();
        let mut number = String::new();
        for part in parts {
            match &want.between {
                Some(between) if !number.is_empty() => {
                    number.truncate(number.trim_end_matches('.').len());
                    number.push_str(between);
                }
                // "2." and "a." are 2.a, and "1." and "(a)" 1(a).
                _ if !part.starts_with(char::is_alphanumeric) => number.truncate(number.trim_end_matches('.').len()),
                _ => {}
            }
            number.push_str(part);
        }
        if want.bare {
            let counted = word(&self.doc)?.numbering.levels(&to.num)?.get(to.level).is_some_and(|l| l.format != "none");
            number = if counted { super::style_ref::bare(&number) } else { "0".into() };
        }
        Some(number.trim_end_matches(stops).to_string() + ending)
    }

    /// Puts `new` in place of a field's result, tracked with tracking on.
    pub(super) fn set_result(&mut self, story: StoryId, path: &Path, field: &Field, new: &str) -> Vec<Splice> {
        self.story = story;
        let mut made = Vec::new();
        let (mut from, mut to) = (field.from, field.to);
        match field.kept {
            Kept::Runs => {}
            // What's around it says whose it is, or where it goes: only its text changes.
            Kept::Inside(i, nth) => {
                made.extend(edit::change_para(self.blocks_mut(story), path, |p| {
                    // (Replaced, never changed in place: layout knows markup by where it is.)
                    if let Some(Inline::Raw { xml }) = p.content.get_mut(i) {
                        let mut to = xml.clone();
                        set_inside(&mut to, nth, new);
                        *xml = to;
                    }
                }));
                self.record(made.clone(), None, None);
                return made;
            }
            Kept::Simple(i) => {
                // As the runs Word writes other fields in, so its result can change like text.
                let spelled = written(&field.instr, field.text.as_deref().unwrap_or_default(), &field.props);
                from += spelled[..3].iter().map(text::inline_len).sum::<u32>();
                to = from + text::inline_len(&spelled[3]);
                made.extend(edit::change_para(self.blocks_mut(story), path, |p| {
                    p.content.splice(i..=i, spelled);
                }));
                self.record(made.clone(), None, None);
            }
        }
        let sel = Selection { anchor: Pos::new(path.clone(), from), focus: Pos::new(path.clone(), to) };
        self.sel = sel.clone();
        let e = self.replace_exactly(&sel, |root, at| edit::insert_text(root, at, new, Some(&field.props)));
        made.extend(e.splices.iter().cloned());
        self.record(e.splices, e.selection, None);
        made
    }
}

/// Where a caption is: in a paragraph of the body, or of a box anchored there.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spot {
    pub boxed: Option<BoxPlace>,
    pub path: Path,
}

/// Runs `f` on each paragraph in some blocks that can be edited, with where it is. (Not as `dyn`: what a closure
/// like that calls can't load on demand.)
pub(super) fn each_para<'a, F: FnMut(&Path, &'a Paragraph)>(blocks: &'a [Block], at: &mut Vec<u32>, f: &mut F) {
    for (i, b) in blocks.iter().enumerate() {
        at.push(i as u32);
        match b {
            Block::Paragraph(p) => f(&Path(at.clone()), p),
            Block::Table(t) => {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.cells.iter().enumerate().filter(|(_, c)| !c.covered) {
                        at.extend([r as u32, c as u32]);
                        each_para(&cell.blocks, at, f);
                        at.truncate(at.len() - 2);
                    }
                }
            }
            Block::Raw { .. } => {}
        }
        at.pop();
    }
}

/// Whether some text has a number in it that Word works out as it draws it (`LISTNUM`, `AUTONUM`),
/// which isn't in the file.
pub(super) fn counts_itself(content: &[Inline]) -> bool {
    content.iter().any(|i| {
        let Inline::Raw { xml } = i else { return false };
        let (RawShow::FieldInstr(instr) | RawShow::Simple(instr, _)) = raw_show(xml) else { return false };
        let name = instr.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
        name == "LISTNUM" || name.starts_with("AUTONUM")
    })
}

/// The text of the bookmark that starts at inline `start` of `p` with `xml`, if it ends there too, and the note
/// whose number is in it.
fn marked(p: &Paragraph, start: usize, xml: &Element) -> (Option<String>, Option<(NoteKind, String)>) {
    let Some(end) = mark_end(p, start, xml) else { return (None, None) };
    let content = &p.content[start..end];
    let note = content.iter().find_map(|i| {
        let Inline::Raw { xml } = i else { return None };
        let (kind, el) = super::notes::note_ref(xml)?;
        Some((kind, el.attr_ns(ns::W, "id")?.to_string()))
    });
    (marked_text(content), note)
}

/// What some of a paragraph's content says, in a cross-reference to it.
fn marked_text(content: &[Inline]) -> Option<String> {
    if counts_itself(content) {
        return None;
    }
    let kept = |i: &&Inline| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some());
    let content: Vec<Inline> = content.iter().filter(kept).cloned().collect();
    Some(text_with_page_fields(&Paragraph { content, ..Default::default() }))
}

/// Whether the bookmark that starts with `xml` ends in `p` before anything it says.
fn ends_at_start(p: &Paragraph, xml: &Element) -> bool {
    let id = xml.attr_ns(ns::W, "id");
    let is_end = |i: &Inline| matches!(i, Inline::Raw { xml } if xml.is(ns::W, "bookmarkEnd") && xml.attr_ns(ns::W, "id") == id);
    p.content.iter().take_while(|i| is_mark(i)).any(is_end)
}

/// The inline that ends the bookmark that starts at inline `start` of `p` with `xml`, if it's in `p` too.
pub(super) fn mark_end(p: &Paragraph, start: usize, xml: &Element) -> Option<usize> {
    let id = xml.is(ns::W, "bookmarkStart").then(|| xml.attr_ns(ns::W, "id"))??;
    let is_end = |i: &Inline| matches!(i, Inline::Raw { xml } if xml.is(ns::W, "bookmarkEnd") && xml.attr_ns(ns::W, "id") == Some(id));
    Some(p.content.iter().skip(start).position(is_end)? + start)
}
