//! Update fields: captions (`SEQ`) are numbered again, tables of contents list what's there now
//! (toc.rs), and cross-references (`REF`, `PAGEREF`) say what the clause, text or page they point
//! to is now. Page numbers in headers and footers need no updating: resolve.rs works those
//! out as it draws.

use std::collections::HashMap;

use office_core::model::{Block, Inline, Paragraph, Run, RunProps};
use office_core::xml::{ns, Element};
use office_engine::display;
use office_engine::edit::{self, Splice};
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::Serialize;

use super::resolve::{raw_show, text_with_page_fields, RawShow};
use super::{to_page, StoryId, WordView};
use crate::numbering::Place;
use crate::word;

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
    /// Ones put together in a way Writan doesn't follow. They stay as they are.
    pub tables_skipped: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Shows {
    Text,
    Page,
    /// The clause's own number (`\n`), with the levels it's in (`\w`), or with those the
    /// reference isn't in too (`\r`).
    Number,
    FullNumber,
    RelativeNumber,
}

/// A cross-reference's instruction: the bookmark and what of it to show, or `None` for that when
/// it uses an option not worked out here. `None` for any other field.
fn parse(instr: &str) -> Option<(String, Option<Shows>)> {
    let mut words = instr.split_whitespace();
    let mut shows = Some(match words.next()?.to_ascii_uppercase().as_str() {
        "REF" => Shows::Text,
        "PAGEREF" => Shows::Page,
        _ => return None,
    });
    let mark = words.next()?.trim_matches('"').to_string();
    while let Some(word) = words.next() {
        match (word.to_ascii_lowercase().as_str(), shows) {
            ("\\h", _) => {}
            ("\\*", _) if words.next().is_some_and(|f| matches!(f.to_ascii_uppercase().as_str(), "MERGEFORMAT" | "CHARFORMAT")) => {}
            ("\\n", Some(Shows::Text)) => shows = Some(Shows::Number),
            ("\\w", Some(Shows::Text)) => shows = Some(Shows::FullNumber),
            ("\\r", Some(Shows::Text)) => shows = Some(Shows::RelativeNumber),
            _ => shows = None,
        }
    }
    Some((mark, shows))
}

/// A field in a paragraph.
struct Field {
    instr: String,
    /// Where its result is, in the paragraph's flat text. A `w:fldSimple`'s is the whole field.
    from: u32,
    to: u32,
    /// What the result says, tracked deletions left out. `None` when it can't be replaced: it
    /// holds more than text, or the field is locked.
    text: Option<String>,
    props: RunProps,
    /// The inline it is, for a `w:fldSimple`.
    simple: Option<usize>,
}

/// Whether a field is locked against updating (`w:fldLock`).
fn locked(field: &Element) -> bool {
    field.attr_ns(ns::W, "fldLock").is_some_and(|v| !matches!(v, "0" | "false" | "off"))
}

/// Whether a `w:fldSimple` holds runs of text and nothing else.
fn only_text(field: &Element) -> bool {
    field.elements().all(|r| r.is(ns::W, "r") && r.elements().all(|e| e.is(ns::W, "rPr") || e.is(ns::W, "t")))
}

fn fields(p: &Paragraph) -> Vec<Field> {
    let flat = text::flat(p);
    let mut out = Vec::new();
    let mut depth = 0;
    let mut in_result = false;
    let blank = |from| Field { instr: String::new(), from, to: from, text: Some(String::new()), props: RunProps::default(), simple: None };
    let mut field = blank(0);
    for (i, inline) in p.content.iter().enumerate() {
        let (start, end) = flat.spans[i];
        let show = match inline {
            // A field kept whole inside something else, such as another author's insertion.
            Inline::Raw { xml } if !xml.is(ns::W, "r") && !xml.is(ns::W, "del") && xml.descendant(ns::W, "instrText").is_some() => {
                let instr = xml.descendant(ns::W, "instrText").map(Element::text).unwrap_or_default();
                out.push(Field { instr, to: end, text: None, ..blank(start) });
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
                    (field, in_result) = (blank(end), false);
                    if matches!(inline, Inline::Raw { xml } if xml.child(ns::W, "fldChar").is_some_and(locked)) {
                        field.text = None;
                    }
                } else {
                    field.text = None;
                }
            }
            RawShow::FieldInstr(s) if depth == 1 && !in_result => field.instr.push_str(&s),
            RawShow::FieldSeparate if depth == 1 => (field.from, in_result) = (end, true),
            RawShow::FieldEnd => {
                if depth == 1 && in_result {
                    field.to = start;
                    out.push(std::mem::replace(&mut field, blank(end)));
                }
                depth = i32::max(depth - 1, 0);
                in_result &= depth > 0;
            }
            RawShow::Simple(instr, shown) if depth == 0 => {
                let Inline::Raw { xml } = inline else { continue };
                let props = xml.descendant(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
                let text = (!locked(xml) && only_text(xml)).then_some(shown);
                out.push(Field { instr, from: start, to: end, text, props, simple: Some(i) });
            }
            RawShow::Deleted(_) => {}
            // Spelling marks can go with the text. Bookmarks and comments in it can't.
            RawShow::Hidden if matches!(inline, Inline::Raw { xml } if xml.is(ns::W, "proofErr") || xml.is(ns::W, "del")) => {}
            _ => field.text = None,
        }
    }
    out
}

/// A `w:fldSimple` as the runs Word writes other fields in, so its result can change like text.
fn spelled_out(field: &Field) -> [Inline; 5] {
    let run = |child: Element| Inline::Raw { xml: Element::new(ns::W, "r").with_child(child) };
    let mark = |kind: &str| run(Element::new(ns::W, "fldChar").with_attr(ns::W, "fldCharType", kind));
    let code = Element::new(ns::W, "instrText").with_attr(ns::XML, "space", "preserve").with_text(&field.instr);
    let result = Run { text: field.text.clone().unwrap_or_default(), props: field.props.clone(), ..Default::default() };
    [mark("begin"), run(code), mark("separate"), Inline::Text(result), mark("end")]
}

/// A bookmark: where it starts, and its text when that's in one paragraph.
pub(super) struct Bookmark {
    pub path: Path,
    pub offset: u32,
    text: Option<String>,
}

#[derive(Default)]
pub(super) struct Targets {
    marks: HashMap<String, Bookmark>,
    /// Where each numbered paragraph of the body stands in its list.
    places: HashMap<Path, Place>,
}

impl Targets {
    pub fn mark(&self, name: &str) -> Option<&Bookmark> {
        self.marks.get(name)
    }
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
struct Sequence {
    name: String,
    /// The number it sets (`\r`).
    set: Option<u32>,
    /// It says the last number again (`\c`).
    again: bool,
    /// The level of heading that starts the count again (`\s`).
    per: u8,
    /// How it's written, or `None` when it uses an option not worked out here.
    format: Option<&'static str>,
}

/// The level of heading whose number a caption starts with (`STYLEREF 1 \\s`).
fn chapter_field(instr: &str) -> Option<usize> {
    let words = tokens(instr);
    let [name, level, switch] = &words[..] else { return None };
    let level = level.parse().ok().filter(|l| (1..10).contains(l));
    (name.eq_ignore_ascii_case("STYLEREF") && switch.eq_ignore_ascii_case("\\s")).then_some(level?)
}

fn sequence(instr: &str) -> Option<Sequence> {
    let mut words = tokens(instr).into_iter().peekable();
    if !words.next()?.eq_ignore_ascii_case("SEQ") {
        return None;
    }
    let mut out = Sequence { name: words.next()?.to_lowercase(), set: None, again: false, per: 0, format: Some("decimal") };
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

/// Whether a paragraph is numbered in the sequence called `name`.
pub(super) fn has_sequence(p: &Paragraph, name: &str) -> bool {
    p.content.iter().any(|i| matches!(i, Inline::Raw { .. }))
        && fields(p).iter().any(|f| sequence(&f.instr).is_some_and(|s| s.name == name.to_lowercase().replace(' ', "_")))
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

    /// The bookmarks and numbered paragraphs cross-references can point to.
    pub(super) fn targets(&self) -> Targets {
        let (paras, between) = self.body_paras();
        let mut out = Targets::default();
        for (path, p, _) in &paras {
            let mut offset = 0;
            for (i, inline) in p.content.iter().enumerate() {
                if let Inline::Raw { xml } = inline {
                    if let Some(name) = bookmark_name(xml) {
                        let text = marked_text(p, i, xml);
                        out.marks.entry(name.to_string()).or_insert(Bookmark { path: path.clone(), offset, text });
                    }
                }
                offset += text::inline_len(inline);
            }
        }
        for (i, name) in between {
            if let Some((path, ..)) = paras.get(i) {
                out.marks.entry(name).or_insert(Bookmark { path: path.clone(), offset: 0, text: None });
            }
        }
        if let Some(w) = word(&self.doc) {
            let places = w.numbering.places(paras.iter().map(|(_, p, _)| crate::list_of(&self.doc, p)));
            out.places = paras
                .into_iter()
                .zip(places)
                .filter_map(|((path, p, _), place)| Some((path, place.filter(|_| !counts_itself(&p.content))?)))
                .collect();
        }
        out
    }

    /// The number of the page a place in the body is on, as that page shows it.
    pub(super) fn page_number_of(&mut self, host: &mut dyn Measurer, mark: &Bookmark) -> Option<String> {
        let WordView { sections, pages, measure, styles, .. } = self;
        let top = mark.path.0[0];
        let si = sections.iter().position(|s| top >= s.first && top <= s.last)?;
        let (pb, dx, dy) = sections[si].flow.find(&mark.path)?;
        let (x, y, h) = display::caret_rect(&mut Ctx { host, measure, styles }, pb, dx, dy, mark.offset, false);
        let (x, y, ..) = sections[si].flow.placed(&mark.path, 0.0, 0.0, (x, y, 0.0, h));
        if !sections[si].section.pages_followed() {
            return None;
        }
        let page = to_page(pages, sections, &mark.path, si, x, y).0;
        let (number, format) = self.page_shown(page);
        Some(crate::numbering::format_number(number, format))
    }

    /// What each caption number in the body is now: the paragraph, which of its fields it is, and
    /// the number, or `None` for one with an option not worked out here.
    fn caption_numbers(&self) -> Vec<(Path, usize, Option<String>)> {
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
            for (nth, field) in fields(p).iter().enumerate() {
                if let Some(seq) = sequence(&field.instr) {
                    let since = started[usize::from(seq.per.min(9))] * u32::from(seq.per > 0);
                    let i = counts.iter().position(|(name, ..)| *name == seq.name).unwrap_or_else(|| {
                        counts.push((seq.name, since, 0));
                        counts.len() - 1
                    });
                    let (_, at, n) = &mut counts[i];
                    if *at != since {
                        (*at, *n) = (since, 0);
                    }
                    if !seq.again {
                        *n = seq.set.unwrap_or(*n + 1);
                    }
                    if !raw {
                        out.push((path.clone(), nth, seq.format.map(|f| crate::numbering::format_number(*n, f))));
                    }
                } else if let Some(level) = chapter_field(&field.instr).filter(|_| !raw) {
                    // "Chapter 2" and "2." number a caption with 2.
                    let number =
                        chapter[level].and_then(|l| l.split_whitespace().last()).map(|n| n.trim_matches(['.', ')', '(']).to_string());
                    out.push((path.clone(), nth, number.filter(|n| !n.is_empty())));
                }
            }
        }
        out
    }

    /// Numbers the captions again in the order they come.
    fn update_captions(&mut self, out: &mut FieldsUpdated, kept: &mut (StoryId, Selection)) {
        // The last first: changing one leaves those before it where they are.
        for (path, nth, new) in self.caption_numbers().into_iter().rev() {
            let Some(p) = pos::para(self.blocks(StoryId::Body), &path) else { continue };
            let Some(field) = fields(p).into_iter().nth(nth) else { continue };
            let (Some(new), Some(old)) = (new, &field.text) else { continue };
            if new == *old || old.is_empty() {
                continue;
            }
            out.captions += 1;
            for s in self.set_result(StoryId::Body, &path, &field, &new) {
                if kept.0 == StoryId::Body {
                    super::collab::map_pos(&mut kept.1.anchor, &s);
                    super::collab::map_pos(&mut kept.1.focus, &s);
                }
            }
        }
    }

    /// Brings caption numbers, tables of contents and every cross-reference up to date, in the
    /// text, headers, footers and notes, as one change. One that points to something gone keeps its text, and the first is selected.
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
            for (nth, story) in self.stories().collect::<Vec<_>>().into_iter().enumerate() {
                let mut at = pos::story_start(self.blocks(story)).map(|p| p.path);
                while let Some(path) = at {
                    if story == StoryId::Body && tables.iter().any(|t| t.has(&path)) {
                        at = pos::next_para(self.blocks(story), &path);
                        continue;
                    }
                    let found = pos::para(self.blocks(story), &path).map(fields).unwrap_or_default();
                    // The last first: changing one leaves those before it where they are.
                    for field in found.into_iter().rev() {
                        let Some((mark, shows)) = parse(&field.instr) else { continue };
                        if (shows == Some(Shows::Page)) != page_pass {
                            continue;
                        }
                        out.found += 1;
                        let (Some(shows), Some(old)) = (shows, &field.text) else {
                            out.skipped += 1;
                            continue;
                        };
                        let Some(target) = targets.marks.get(&mark) else {
                            out.missing += 1;
                            let end = |o| Pos::new(path.clone(), o);
                            let sel = Selection { anchor: end(field.from), focus: end(field.to) };
                            if gone.as_ref().is_none_or(|(n, _, first)| (nth, &sel.anchor) < (*n, &first.anchor)) {
                                gone = Some((nth, story, sel));
                            }
                            continue;
                        };
                        let from = targets.places.get(&path).filter(|_| story == StoryId::Body);
                        let new = match shows {
                            Shows::Text => target.text.clone(),
                            Shows::Page => self.page_number_of(host, target),
                            _ => targets.places.get(&target.path).and_then(|to| self.number_shown(to, from, shows)),
                        };
                        match new.filter(|t| !t.is_empty() && !t.contains(['\n', text::OBJECT])) {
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
        (self.story, self.sel) = kept;
        self.end_group();
        self.stale = true;
        if let Some((_, story, sel)) = gone {
            self.show_in(story, sel);
        }
        out
    }

    /// A clause's number as a cross-reference in the paragraph at `from` shows it.
    fn number_shown(&self, to: &Place, from: Option<&Place>, shows: Shows) -> Option<String> {
        let parts = word(&self.doc)?.numbering.parts(to)?;
        let skip = match shows {
            Shows::Number => parts.len().saturating_sub(1),
            // The levels the reference is in itself go without saying.
            Shows::RelativeNumber => from.map_or(0, |from| {
                let shared = |level: usize| from.list == to.list && level <= from.level && from.counts[..=level] == to.counts[..=level];
                parts.iter().take(parts.len().saturating_sub(1)).take_while(|(level, _)| shared(*level)).count()
            }),
            _ => 0,
        };
        let number: String = parts[skip..].iter().map(|(_, label)| label.trim()).collect();
        Some(number.trim_end_matches('.').to_string())
    }

    /// Puts `new` in place of a field's result, tracked with tracking on.
    fn set_result(&mut self, story: StoryId, path: &Path, field: &Field, new: &str) -> Vec<Splice> {
        self.story = story;
        let mut made = Vec::new();
        let (mut from, mut to) = (field.from, field.to);
        if let Some(i) = field.simple {
            let spelled = spelled_out(field);
            from += spelled[..3].iter().map(text::inline_len).sum::<u32>();
            to = from + text::inline_len(&spelled[3]);
            made.extend(edit::change_para(self.blocks_mut(story), path, |p| {
                p.content.splice(i..=i, spelled);
            }));
            self.record(made.clone(), None, None);
        }
        let sel = Selection { anchor: Pos::new(path.clone(), from), focus: Pos::new(path.clone(), to) };
        let e = self.replace_sel(&sel, |root, at| edit::insert_text(root, at, new, Some(&field.props)));
        made.extend(e.splices.iter().cloned());
        self.record(e.splices, e.selection, None);
        made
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

/// The text of the bookmark that starts at inline `start` of `p` with `xml`, if it ends there too.
fn marked_text(p: &Paragraph, start: usize, xml: &Element) -> Option<String> {
    let id = xml.is(ns::W, "bookmarkStart").then(|| xml.attr_ns(ns::W, "id"))??;
    let is_end = |i: &Inline| matches!(i, Inline::Raw { xml } if xml.is(ns::W, "bookmarkEnd") && xml.attr_ns(ns::W, "id") == Some(id));
    let end = p.content.iter().skip(start).position(is_end)? + start;
    if counts_itself(&p.content[start..end]) {
        return None;
    }
    let kept = |i: &&Inline| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some());
    let content: Vec<Inline> = p.content[start..end].iter().filter(kept).cloned().collect();
    Some(text_with_page_fields(&Paragraph { content, ..Default::default() }))
}
