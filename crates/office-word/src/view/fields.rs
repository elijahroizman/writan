//! Update fields: cross-references (`REF`, `PAGEREF`) say what the clause, text or page they
//! point to is now. Page numbers in headers and footers need no updating: resolve.rs works those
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

/// What updating the cross-references came to.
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
struct Bookmark {
    path: Path,
    offset: u32,
    text: Option<String>,
}

#[derive(Default)]
struct Targets {
    marks: HashMap<String, Bookmark>,
    /// Where each numbered paragraph of the body stands in its list.
    places: HashMap<Path, Place>,
}

fn bookmark_name(el: &Element) -> Option<&str> {
    if el.is(ns::W, "bookmarkStart") {
        return el.attr_ns(ns::W, "name");
    }
    el.elements().find_map(bookmark_name)
}

impl WordView {
    /// The bookmarks and numbered paragraphs cross-references can point to.
    fn targets(&self) -> Targets {
        let mut paras: Vec<(Path, &Paragraph)> = Vec::new();
        // Bookmarks between paragraphs belong to the one after them.
        let mut between: Vec<(usize, String)> = Vec::new();
        fn walk<'a>(blocks: &'a [Block], at: &mut Vec<u32>, paras: &mut Vec<(Path, &'a Paragraph)>, between: &mut Vec<(usize, String)>) {
            for (i, b) in blocks.iter().enumerate() {
                at.push(i as u32);
                match b {
                    Block::Paragraph(p) => paras.push((Path(at.clone()), p)),
                    Block::Table(t) => {
                        for (r, row) in t.rows.iter().enumerate() {
                            for (c, cell) in row.cells.iter().enumerate().filter(|(_, c)| !c.covered) {
                                at.extend([r as u32, c as u32]);
                                walk(&cell.blocks, at, paras, between);
                                at.truncate(at.len() - 2);
                            }
                        }
                    }
                    Block::Raw { xml, preview } => {
                        if preview.is_empty() {
                            between.extend(bookmark_name(xml).map(|n| (paras.len(), n.to_string())));
                        }
                        walk(preview, at, paras, between);
                    }
                }
                at.pop();
            }
        }
        walk(self.blocks(StoryId::Body), &mut Vec::new(), &mut paras, &mut between);
        let mut out = Targets::default();
        for (path, p) in &paras {
            let mut offset = 0;
            for (i, inline) in p.content.iter().enumerate() {
                if let Inline::Raw { xml } = inline {
                    if let Some(name) = bookmark_name(xml) {
                        let text = marked_text(p, i, xml);
                        out.marks.insert(name.to_string(), Bookmark { path: path.clone(), offset, text });
                    }
                }
                offset += text::inline_len(inline);
            }
        }
        for (i, name) in between {
            if let Some((path, _)) = paras.get(i) {
                out.marks.entry(name).or_insert(Bookmark { path: path.clone(), offset: 0, text: None });
            }
        }
        if let Some(w) = word(&self.doc) {
            let places = w.numbering.places(paras.iter().map(|(_, p)| crate::list_of(&self.doc, p)));
            out.places = paras.into_iter().zip(places).filter_map(|((path, _), place)| Some((path, place?))).collect();
        }
        out
    }

    /// The number of the page a place in the body is on.
    fn page_number_of(&mut self, host: &mut dyn Measurer, mark: &Bookmark) -> Option<u32> {
        let WordView { sections, pages, measure, styles, .. } = self;
        let top = mark.path.0[0];
        let si = sections.iter().position(|s| top >= s.first && top <= s.last)?;
        let (pb, dx, dy) = sections[si].flow.find(&mark.path)?;
        let (x, y, _) = display::caret_rect(&mut Ctx { host, measure, styles }, pb, dx, dy, mark.offset, false);
        let page = to_page(pages, si, x, y).0;
        pages.get(page).map(|p| p.number)
    }

    /// Whether a section numbers its pages in its own way (`w:pgNumType`), which the page numbers
    /// drawn here don't follow.
    fn own_page_numbers(&self) -> bool {
        let own = |sect: &Element| {
            let Some(pages) = sect.child(ns::W, "pgNumType") else { return false };
            pages.attr_ns(ns::W, "start").is_some()
                || pages.attr_ns(ns::W, "chapStyle").is_some()
                || pages.attr_ns(ns::W, "fmt").is_some_and(|f| f != "decimal")
        };
        self.doc.origin.get().and_then(|o| o.path(ns::W, &["body", "sectPr"])).is_some_and(own)
            || self.blocks(StoryId::Body).iter().any(
                |b| matches!(b, Block::Paragraph(p) if p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).is_some_and(own)),
            )
    }

    /// Brings every cross-reference up to date, in the text, headers, footers and notes, as one
    /// change. One that points to something gone keeps its text, and the first is selected.
    pub fn update_fields(&mut self, host: &mut dyn Measurer) -> FieldsUpdated {
        let mut out = FieldsUpdated::default();
        let mut kept = (self.story, self.sel.clone());
        // The first in the document that points to something gone, by its story and place.
        let mut gone: Option<(usize, StoryId, Selection)> = None;
        let own_page_numbers = self.own_page_numbers();
        self.pending = None;
        self.history.seal();
        self.begin_group();
        // Page numbers after the rest, which can move text to other pages.
        for page_pass in [false, true] {
            if page_pass {
                self.layout(host);
            }
            let targets = self.targets();
            for (nth, story) in self.stories().collect::<Vec<_>>().into_iter().enumerate() {
                let mut at = pos::story_start(self.blocks(story)).map(|p| p.path);
                while let Some(path) = at {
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
                            Shows::Page if own_page_numbers => None,
                            Shows::Page => self.page_number_of(host, target).map(|n| n.to_string()),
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

/// The text of the bookmark that starts at inline `start` of `p` with `xml`, if it ends there too.
fn marked_text(p: &Paragraph, start: usize, xml: &Element) -> Option<String> {
    let id = xml.is(ns::W, "bookmarkStart").then(|| xml.attr_ns(ns::W, "id"))??;
    let is_end = |i: &Inline| matches!(i, Inline::Raw { xml } if xml.is(ns::W, "bookmarkEnd") && xml.attr_ns(ns::W, "id") == Some(id));
    let end = p.content.iter().skip(start).position(is_end)? + start;
    let kept = |i: &&Inline| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some());
    let content: Vec<Inline> = p.content[start..end].iter().filter(kept).cloned().collect();
    Some(text_with_page_fields(&Paragraph { content, ..Default::default() }))
}
