//! Tables of contents and of figures: `TOC` fields, read, rebuilt, put in and taken out. An index is found and
//! updated along with them; index.rs makes it.
//!
//! Word writes one either as paragraphs of the text or whole in a content control. Both are
//! worked on as markup here, the way Word writes it: each entry links to a `_Toc` bookmark on its
//! heading, and its page number is a `PAGEREF` field.

use std::collections::HashSet;

use office_core::formats::docx::{patch_run_props, read_blocks_in, read_run_props, write_blocks};
use office_core::model::{Block, Inline, Paragraph, RunProps};
use office_core::xml::{ns, word_markup, Element, Node};
use office_engine::edit;
use office_engine::measure::Measurer;
use office_engine::pos::{self, Path, Pos, Selection};

use super::fields::{bookmark_name, counts_itself, fields, has_bookmark, same_sequence, sequence, silent_fields, tokens, FieldsUpdated};
use super::index::Index;
use super::resolve::{link_parts, raw_show, RawShow};
use super::{StoryId, WordView};
use crate::word;

/// A `TOC` or `INDEX` field in the body: the blocks it's in, the first and the last.
#[derive(Default)]
pub(super) struct Toc {
    /// The list of blocks those are in: the body's own, or a table's cell.
    pub container: Vec<u32>,
    pub first: usize,
    pub last: usize,
    /// The last block with any of it in: it can end at the start of the next heading.
    within: usize,
    /// It's inside a content control, which is one block.
    boxed: bool,
    /// What it lists, or `None` when it's put together in a way not followed here.
    pub lists: Option<Lists>,
}

/// What a table lists and how, from its field's switches.
#[derive(Clone, Default)]
pub(super) struct Lists {
    /// Built-in headings of these levels (`\o`).
    headings: Option<(u8, u8)>,
    /// Other styles, in lower case, and the level of each (`\t`).
    styles: Vec<(String, u8)>,
    /// Paragraphs with an outline level too (`\u`).
    outline: bool,
    /// Captions numbered in this sequence instead of headings (`\c`).
    pub captions: Option<String>,
    /// Without their labels and numbers (`\a`).
    pub bare: bool,
    /// Entries marked with `TC` fields of this type (`\f`), at these levels (`\l`).
    marked: Option<String>,
    marked_levels: Option<(u8, u8)>,
    /// The number of this sequence goes before the page's, with something between them (`\s`, `\d`).
    prefix: Option<String>,
    between: Option<String>,
    /// Only what's in this bookmark (`\b`).
    within: Option<String>,
    pub links: bool,
    web_hidden: bool,
    /// Levels without page numbers (`\n`).
    pub unnumbered: Option<(u8, u8)>,
    /// Between the entry and its page, instead of a tab (`\p`).
    pub separator: Option<String>,
    keep_breaks: bool,
    /// It's an index instead, which is this.
    pub index: Option<Index>,
    /// Or the list of the document's sources.
    pub bibliography: bool,
}

impl Toc {
    /// Whether the paragraph at `path` is in it.
    pub fn has(&self, path: &Path) -> bool {
        let at = path.0.strip_prefix(&self.container[..]).and_then(|rest| rest.first());
        at.is_some_and(|b| (self.first..=self.within).contains(&(*b as usize)))
    }

    /// Whether it's inside a content control.
    pub fn boxed(&self) -> bool {
        self.boxed
    }

    /// The top-level block it's in, or starts in.
    pub fn block(&self) -> usize {
        self.container.first().map_or(self.first, |b| *b as usize)
    }

    /// The path to one of its blocks.
    pub fn path(&self, block: usize) -> Path {
        Path([&self.container[..], &[block as u32]].concat())
    }
}

impl Lists {
    /// `None` for a field that isn't a table of contents or an index; `Some(None)` for one with a switch
    /// that isn't followed here.
    fn parse(instr: &str) -> Option<Option<Lists>> {
        let mut words = tokens(instr).into_iter().peekable();
        let name = words.next()?;
        if name.eq_ignore_ascii_case("INDEX") {
            return Some(Index::parse(words.collect()).map(|index| Lists { index: Some(index), ..Lists::default() }));
        }
        if name.eq_ignore_ascii_case("BIBLIOGRAPHY") {
            // (One of only some of the sources isn't followed.)
            let all = !words.any(|w| matches!(w.to_ascii_lowercase().as_str(), "\\f" | "\\m"));
            return Some(all.then(|| Lists { bibliography: true, ..Lists::default() }));
        }
        if !name.eq_ignore_ascii_case("TOC") {
            return None;
        }
        let mut out = Lists::default();
        let range = |s: Option<String>| -> Option<(u8, u8)> {
            let Some(s) = s else { return Some((1, 9)) };
            let (a, b) = s.split_once('-').unwrap_or((&s, &s));
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        };
        while let Some(switch) = words.next() {
            let mut arg = || words.next_if(|w| !w.starts_with('\\'));
            match switch.to_ascii_lowercase().as_str() {
                "\\o" => match range(arg()) {
                    Some(r) => out.headings = Some(r),
                    None => return Some(None),
                },
                "\\t" => {
                    let list = arg().unwrap_or_default();
                    // Word separates them by the computer's list separator.
                    let parts: Vec<&str> = list.split([',', ';']).map(str::trim).collect();
                    for pair in parts.chunks(2) {
                        let level = pair.get(1).and_then(|l| l.parse().ok()).unwrap_or(1);
                        out.styles.push((pair[0].to_lowercase(), level));
                    }
                }
                "\\u" => out.outline = true,
                "\\h" => out.links = true,
                "\\z" => out.web_hidden = true,
                "\\n" => match range(arg()) {
                    Some(r) => out.unnumbered = Some(r),
                    None => return Some(None),
                },
                "\\p" => out.separator = arg(),
                // Word keeps the tabs in a heading without being told to, too.
                "\\w" => {}
                "\\x" => out.keep_breaks = true,
                "\\b" => out.within = arg(),
                "\\c" => out.captions = arg(),
                "\\a" => (out.captions, out.bare) = (arg(), true),
                // (Word's own type, for entries that don't say.)
                "\\f" => out.marked = Some(arg().unwrap_or_else(|| "C".into())),
                "\\l" => match range(arg()) {
                    Some(r) => out.marked_levels = Some(r),
                    None => return Some(None),
                },
                "\\s" => out.prefix = arg(),
                "\\d" => out.between = arg(),
                // How Word formats the result of any field.
                "\\*" => drop(arg()),
                _ => return Some(None),
            }
        }
        let marked = out.marked.is_some() || out.marked_levels.is_some();
        if out.headings.is_none() && out.styles.is_empty() && !out.outline && out.captions.is_none() && !marked {
            out.headings = Some((1, 9));
        }
        Some(Some(out))
    }

    /// The level a `TC` field's entry has in this table, what it says and whether it has a page number. `None`
    /// for one that isn't listed, or another field.
    fn entry(&self, instr: &str) -> Option<(u8, String, bool)> {
        let mut words = tokens(instr).into_iter();
        if !words.next()?.eq_ignore_ascii_case("TC") {
            return None;
        }
        let (says, mut kind, mut level, mut page) = (words.next()?, "C".to_string(), 1, true);
        while let Some(switch) = words.next() {
            match switch.to_ascii_lowercase().as_str() {
                "\\f" => kind = words.next()?,
                "\\l" => level = words.next()?.parse().ok()?,
                "\\n" => page = false,
                _ => {}
            }
        }
        let typed = self.marked.as_ref().map_or(self.marked_levels.is_some(), |k| k.eq_ignore_ascii_case(&kind));
        let (a, b) = self.marked_levels.unwrap_or((1, 9));
        (typed && (a..=b).contains(&level) && !says.trim().is_empty()).then(|| (level, says.trim().to_string(), page))
    }
}

/// What a table with nothing to list says, as Word has it.
const NO_CONTENTS: &str = "No table of contents entries found.";
const NO_FIGURES: &str = "No table of figures entries found.";

/// One line of a table: what it points to and what it says.
struct Entry {
    /// The top-level block its heading is in.
    block: u32,
    level: u8,
    mark: String,
    /// The heading's number, and what comes after it.
    label: Option<(String, Option<char>)>,
    /// Its text, with the formatting only part of the heading has.
    runs: Runs,
    page: bool,
    /// What goes before its page's number.
    prefix: Option<String>,
}

/// Text with its formatting, run by run.
pub(super) type Runs = Vec<(RunProps, String)>;

/// An entry a table has now.
struct OldEntry {
    /// The bookmark it goes to.
    mark: String,
    text: String,
    runs: Runs,
}

/// Bookmarks to put on headings, or on a stretch of a paragraph, by name.
type NewMarks = Vec<(Path, Option<(u32, u32)>, String)>;

impl Entry {
    fn text(&self) -> String {
        let mut out = self.number();
        self.runs.iter().for_each(|(_, t)| out.push_str(t));
        out
    }

    /// The heading's number, as it comes before the text.
    fn number(&self) -> String {
        let Some((label, after)) = &self.label else { return String::new() };
        let mut out = label.clone();
        out.extend(*after);
        out
    }
}

/// A field character or code, in the order they come in some markup.
enum Mark<'a> {
    Begin,
    Code(&'a Element),
    /// A tab in the code, which the text of it doesn't have.
    Tab,
    Separate,
    End,
}

fn field_marks<'a>(el: &'a Element, f: &mut dyn FnMut(Mark<'a>)) {
    if el.is(ns::W, "fldChar") {
        f(match el.attr_ns(ns::W, "fldCharType") {
            Some("begin") => Mark::Begin,
            Some("separate") => Mark::Separate,
            _ => Mark::End,
        });
    } else if el.is(ns::W, "instrText") {
        f(Mark::Code(el));
    } else if el.is(ns::W, "tab") && el.attrs.is_empty() {
        f(Mark::Tab);
    } else {
        el.elements().for_each(|c| field_marks(c, f));
    }
}

/// Whether a field can have tables in its result, as a numbered bibliography has.
fn spans_tables(instr: &str) -> bool {
    instr.trim_start().get(..12).is_some_and(|name| name.eq_ignore_ascii_case("BIBLIOGRAPHY"))
}

/// What's in a content control with a table: its own paragraphs, or for a bibliography under a title, those of the
/// one inside it.
fn content(control: &Element) -> Option<&Element> {
    let own = control.child(ns::W, "sdtContent")?;
    let listed = |e: &&Element| e.is(ns::W, "sdt") && e.child(ns::W, "sdtPr").is_some_and(|p| p.child(ns::W, "bibliography").is_some());
    own.elements().find(listed).and_then(content).or(Some(own))
}

fn content_mut(control: &mut Element) -> Option<&mut Element> {
    let own = control.child_mut(ns::W, "sdtContent")?;
    let listed = |e: &Element| e.is(ns::W, "sdt") && e.child(ns::W, "sdtPr").is_some_and(|p| p.child(ns::W, "bibliography").is_some());
    let at = own.elements().position(listed);
    match at {
        Some(i) => own.elements_mut().nth(i).and_then(content_mut),
        None => Some(own),
    }
}

/// The outermost fields that start in some paragraphs: the first and last paragraph of each, and
/// its code. A `None` in between ends what's open: a field can't be followed through a table.
fn outer_fields<'a>(paras: impl Iterator<Item = Option<Vec<&'a Element>>>) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut open: Vec<(usize, String, bool)> = Vec::new();
    for (i, para) in paras.enumerate() {
        let Some(para) = para else {
            open.retain(|(_, instr, _)| spans_tables(instr));
            continue;
        };
        for el in para {
            field_marks(el, &mut |mark| match mark {
                Mark::Begin => open.push((i, String::new(), false)),
                Mark::Code(code) => {
                    if let Some((_, instr, false)) = open.last_mut() {
                        instr.push_str(&code.text());
                    }
                }
                Mark::Tab => {
                    if let Some((_, instr, false)) = open.last_mut() {
                        instr.push('\t');
                    }
                }
                Mark::Separate => {
                    if let Some(field) = open.last_mut() {
                        field.2 = true;
                    }
                }
                Mark::End => {
                    if let Some((first, instr, _)) = open.pop() {
                        if open.is_empty() {
                            out.push((first, i, instr));
                        }
                    }
                }
            });
        }
    }
    out
}

/// The tables of contents in the body, in order.
pub(super) fn tables(blocks: &[Block]) -> Vec<Toc> {
    let mut out = Vec::new();
    tables_in(blocks, &mut Vec::new(), &mut out);
    out
}

fn tables_in(blocks: &[Block], container: &mut Vec<u32>, found: &mut Vec<Toc>) {
    let mut out: Vec<Toc> = Vec::new();
    let paras = blocks.iter().map(|b| match b {
        Block::Paragraph(p) => Some(p.content.iter().filter_map(|i| if let Inline::Raw { xml } = i { Some(xml) } else { None }).collect()),
        _ => None,
    });
    let of = |first, last, within, boxed, lists| Toc { container: container.clone(), first, last, within, boxed, lists };
    for (first, last, instr) in outer_fields(paras) {
        if let Some(lists) = Lists::parse(&instr) {
            let outside = last > first && matches!(&blocks[last], Block::Paragraph(p) if ends_first(p));
            out.push(of(first, last, last - usize::from(outside), false, lists));
        }
    }
    for (i, b) in blocks.iter().enumerate() {
        let Block::Raw { xml, .. } = b else { continue };
        let Some(content) = content(xml) else { continue };
        let paras = content.elements().map(|e| e.is(ns::W, "p").then(|| vec![e]));
        let mut found = outer_fields(paras).into_iter().filter_map(|(.., instr)| Lists::parse(&instr));
        if let Some(lists) = found.next() {
            // One control with several tables in it is left alone.
            let lists = if found.next().is_some() { None } else { lists };
            let at = out.partition_point(|t: &Toc| t.first < i);
            out.insert(at, of(i, i, i, true, lists));
        }
    }
    let mut out = out.into_iter().peekable();
    for (i, b) in blocks.iter().enumerate() {
        while let Some(t) = out.next_if(|t| t.first <= i) {
            found.push(t);
        }
        let Block::Table(t) = b else { continue };
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.cells.iter().enumerate().filter(|(_, c)| !c.covered) {
                container.extend([i as u32, r as u32, c as u32]);
                tables_in(&cell.blocks, container, found);
                container.truncate(container.len() - 3);
            }
        }
    }
}

/// Which of `tables` a top-level block shows: the one starting there, where another ends in the same block.
pub(super) fn shown_at(tables: &[Toc], block: usize) -> Option<usize> {
    tables.iter().rposition(|t| if t.container.is_empty() { (t.first..=t.within).contains(&block) } else { t.block() == block })
}

/// Whether a field from an earlier paragraph ends in this one before anything it says.
fn ends_first(p: &Paragraph) -> bool {
    for inline in &p.content {
        match inline {
            Inline::Raw { xml } => {
                let mut first = None;
                field_marks(xml, &mut |mark| {
                    if !matches!(mark, Mark::Tab) {
                        first.get_or_insert(matches!(mark, Mark::End));
                    }
                });
                if let Some(ends) = first {
                    return ends;
                }
                if matches!(raw_show(xml), RawShow::Text(_)) {
                    return false;
                }
            }
            Inline::Text(r) if r.text.is_empty() => {}
            _ => return false,
        }
    }
    false
}

pub(super) fn el(local: &str, attrs: &[(&str, &str)]) -> Element {
    attrs.iter().fold(Element::new(ns::W, local), |el, (k, v)| el.with_attr(ns::W, k, *v))
}

/// A run with `props` holding `child`, hidden in Word's web view for `web`.
fn run(props: &Element, web: bool, child: Element) -> Element {
    let mut rpr = props.clone();
    if web {
        rpr.push(el("webHidden", &[]));
    }
    el("r", &[]).with_child(rpr).with_child(child)
}

/// Adds runs with `props` that say `text`, its tabs, line breaks and hyphens as Word marks them.
pub(super) fn says(props: &Element, text: &str, runs: &mut Vec<Element>) {
    for part in text.split_inclusive(['\n', '\t', '\u{2011}']) {
        let (part, mark) = match part.char_indices().next_back() {
            Some((i, '\n')) => (&part[..i], "br"),
            Some((i, '\t')) => (&part[..i], "tab"),
            Some((i, '\u{2011}')) => (&part[..i], "noBreakHyphen"),
            _ => (part, ""),
        };
        if !part.is_empty() {
            runs.push(run(props, false, words("t", part)));
        }
        if !mark.is_empty() {
            runs.push(run(props, false, el(mark, &[])));
        }
    }
}

pub(super) fn words(local: &str, text: &str) -> Element {
    Element::new(ns::W, local).with_attr(ns::XML, "space", "preserve").with_text(text)
}

/// Gives the field marks in a paragraph runs of their own, so what shares a run with one can be
/// told from it.
fn split_marks(p: &mut Element) {
    let mixed = |n: &Node| matches!(n, Node::Element(r) if r.is(ns::W, "r") && r.child(ns::W, "fldChar").is_some() && r.elements().filter(|e| !e.is(ns::W, "rPr")).count() > 1);
    while let Some(i) = p.children.iter().position(mixed) {
        let Node::Element(mut run) = p.children.remove(i) else { return };
        let (props, parts): (Vec<Node>, Vec<Node>) =
            std::mem::take(&mut run.children).into_iter().partition(|n| matches!(n, Node::Element(e) if e.is(ns::W, "rPr")));
        let runs = parts.into_iter().map(|part| {
            let children = props.iter().cloned().chain([part]).collect();
            Node::Element(Element { children, ..run.clone() })
        });
        p.children.splice(i..i, runs);
    }
}

/// Where a table's field is in its markup: the paragraphs it opens and ends in, and the children
/// of those that hold its start, the first of its result, and its end.
pub(super) struct Span {
    pub first: usize,
    pub last: usize,
    pub begin: usize,
    pub start: usize,
    pub end: usize,
}

impl Span {
    /// `None` when there isn't just one table, or one of its marks can't be parted from what's
    /// beside it: then it's left alone.
    pub fn find(markup: &[Element]) -> Option<Span> {
        // The fields open: where each begins, its code, and where its result starts. A place is a
        // paragraph and a child of it, `None` for one that isn't a plain run.
        type Place = Option<(usize, usize)>;
        let mut open: Vec<(Place, String, Option<Place>)> = Vec::new();
        let mut found = Vec::new();
        for (i, p) in markup.iter().enumerate() {
            if !p.is(ns::W, "p") {
                open.retain(|(_, instr, _)| spans_tables(instr));
                continue;
            }
            for (k, n) in p.children.iter().enumerate() {
                let Node::Element(c) = n else { continue };
                let place = c.is(ns::W, "r").then_some((i, k));
                field_marks(c, &mut |mark| match mark {
                    Mark::Begin => open.push((place, String::new(), None)),
                    Mark::Code(code) => {
                        if let Some((_, instr, None)) = open.last_mut() {
                            instr.push_str(&code.text());
                        }
                    }
                    Mark::Tab => {
                        if let Some((_, instr, None)) = open.last_mut() {
                            instr.push('\t');
                        }
                    }
                    Mark::Separate => {
                        if let Some((.., start)) = open.last_mut() {
                            *start = Some(place);
                        }
                    }
                    Mark::End => {
                        if let Some((begin, instr, start)) = open.pop() {
                            if open.is_empty() && Lists::parse(&instr).is_some() {
                                found.push((begin, start.flatten(), place));
                            }
                        }
                    }
                });
            }
        }
        let [(Some((first, begin)), Some((at, start)), Some((last, end)))] = found[..] else { return None };
        (at == first).then_some(Span { first, last, begin, start: start + 1, end })
    }
}

/// Runs `f` on each run in order, those in links included.
fn each_run(el: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    if el.is(ns::W, "r") {
        return f(el);
    }
    el.elements_mut().for_each(|c| each_run(c, f));
}

/// Puts the page each `PAGEREF` in a paragraph points to in its place; says whether any changed.
pub(super) fn set_pages(p: &mut Element, page: &dyn Fn(&str) -> Option<String>) -> bool {
    let (mut code, mut new, mut changed) = (String::new(), None, false);
    each_run(p, &mut |r| {
        for e in r.elements_mut() {
            if e.is(ns::W, "fldChar") {
                match e.attr_ns(ns::W, "fldCharType") {
                    Some("begin") => (code, new) = (String::new(), None),
                    Some("separate") => {
                        let words = tokens(&code);
                        let to = words.first().is_some_and(|w| w.eq_ignore_ascii_case("PAGEREF")).then(|| words.get(1)).flatten();
                        new = to.and_then(|mark| page(mark));
                    }
                    _ => new = None,
                }
            } else if e.is(ns::W, "instrText") {
                code.push_str(&e.text());
            } else if let (true, Some(n)) = (e.is(ns::W, "t"), &mut new) {
                if e.text() != *n {
                    e.children = vec![Node::Text(n.clone())];
                    changed = true;
                }
                // The rest of an old number in several runs.
                n.clear();
            }
        }
    });
    changed
}

/// Runs [`set_pages`] on what a table lists, leaving what's beside its field in its first and last
/// paragraphs. `None` when that can't be told apart.
fn set_table_pages(markup: &mut [Element], page: &dyn Fn(&str) -> Option<String>) -> Option<bool> {
    let Span { first, last, start, end, .. } = Span::find(markup)?;
    let mut changed = false;
    for (i, p) in markup.iter_mut().enumerate().take(last + 1).skip(first) {
        let after = if i == last { p.children.split_off(end) } else { Vec::new() };
        let inside = p.children.split_off(if i == first { start } else { 0 });
        let before = std::mem::replace(&mut p.children, inside);
        changed |= set_pages(p, page);
        p.children.splice(0..0, before);
        p.children.extend(after);
    }
    Some(changed)
}

/// The bookmarks a table's page numbers are for.
fn page_marks(markup: &mut [Element]) -> Option<Vec<String>> {
    let marks = std::cell::RefCell::new(Vec::new());
    set_table_pages(markup, &|mark| {
        marks.borrow_mut().push(mark.to_string());
        None
    })?;
    Some(marks.into_inner())
}

/// An entry as it is: the bookmark it goes to, its text and that text's formatting. `before` is
/// what's between the text and the page number.
fn read_entry(p: &Element, before: &str) -> Option<OldEntry> {
    let runs = p.child(ns::W, "hyperlink").unwrap_or(p);
    let mut code = String::new();
    field_marks(runs, &mut |m| {
        if let Mark::Code(c) = m {
            code.push_str(&c.text());
        }
    });
    let mark = code.rfind("PAGEREF").and_then(|at| code[at + 7..].split_whitespace().next());
    let mark = mark.or_else(|| runs.attr_ns(ns::W, "anchor"))?.to_string();
    let mut text = runs.clone();
    if code.contains("PAGEREF") {
        let begins = |n: &Node| matches!(n, Node::Element(r) if r.elements().any(|e| e.attr_ns(ns::W, "fldCharType") == Some("begin")));
        text.children.truncate(text.children.iter().rposition(begins)?);
    }
    let mut parts: Runs = link_parts(&text).into_iter().map(|(t, p)| (p, t)).collect();
    // Someone may have put another tab in front of the number: that's how it looks, not what it says.
    let mut before = before.trim_end().chars().rev().peekable();
    while let Some((_, last)) = parts.last_mut() {
        match last.chars().next_back() {
            Some(c) if c.is_whitespace() || before.next_if_eq(&c).is_some() => drop(last.pop()),
            Some(_) => break,
            None => drop(parts.pop()),
        }
    }
    Some(OldEntry { mark, text: parts.iter().map(|(_, t)| t.as_str()).collect(), runs: parts })
}

/// Takes the formatting every run has off them all: what a heading looks like as a whole stays
/// with the heading, as Word leaves it.
fn keep_partial(runs: &mut [(RunProps, String)]) {
    macro_rules! partial {
        ($($f:ident),*) => { $( if runs.iter().all(|(p, _)| p.$f == runs[0].0.$f) { runs.iter_mut().for_each(|(p, _)| p.$f = None); } )* };
    }
    if !runs.is_empty() {
        partial!(font, font_east_asian, font_complex, size, size_complex, bold, bold_complex, italic, italic_complex, underline);
        partial!(strike, caps, small_caps, color, highlight, baseline, spacing, lang, rtl, style);
    }
}

impl WordView {
    /// What a table lists, in the order of the text, and the bookmarks to put on headings that
    /// have none. `None` when one can't be reached.
    fn entries(&self, lists: &Lists, tables: &[Toc], listed: &HashSet<&str>) -> Option<(Vec<Entry>, NewMarks)> {
        let (paras, ..) = self.body_paras();
        let w = word(&self.doc)?;
        let within = match &lists.within {
            Some(name) => Some(self.bookmark_span(name)?),
            None => None,
        };
        let mut names: HashSet<&str> = HashSet::new();
        let taken: Vec<u32> = paras.iter().flat_map(|(_, p, _)| &p.content).filter_map(|i| toc_mark(i)?[4..].parse().ok()).collect();
        let mut last_id = self.numbers_from(&taken, 200_000_000);
        // What the sequence in front of the page numbers has come to, by where it does.
        let mut chapters: Vec<(Path, u32)> = Vec::new();
        if let Some(name) = &lists.prefix {
            self.caption_numbers(&mut |path, seq, n| {
                if same_sequence(seq, name) {
                    chapters.push((path.clone(), n));
                }
            });
            // Nothing counts in it.
            if chapters.is_empty() {
                return None;
            }
        }
        let prefix = |path: &Path| {
            let n = chapters.iter().take_while(|(at, _)| at <= path).last().map_or(0, |(_, n)| *n);
            lists.prefix.as_ref().map(|_| format!("{n}{}", lists.between.as_deref().unwrap_or("-")))
        };
        let (mut out, mut new) = (Vec::new(), Vec::new());
        for (nth, (path, p, raw)) in paras.iter().enumerate() {
            if tables.iter().any(|t| t.has(path)) || within.is_some_and(|(a, b)| nth < a || nth > b) {
                continue;
            }
            for (from, to, instr) in silent_fields(p) {
                let Some((level, says, page)) = lists.entry(&instr) else { continue };
                // (One of its own right before it.)
                let spans = office_engine::text::flat(p).spans;
                let before =
                    p.content.iter().zip(&spans).rev().skip_while(|(_, s)| s.1 > from).take_while(|(i, _)| super::fields::is_mark(i));
                let there = before.filter_map(|(i, _)| toc_mark(i)).find(|n| !names.contains(n));
                let mark = match there {
                    Some(name) => {
                        names.insert(name);
                        name.to_string()
                    }
                    None if *raw => return None,
                    None => {
                        last_id = next_free(&taken, last_id);
                        new.push((path.clone(), Some((from, to)), format!("_Toc{last_id}")));
                        format!("_Toc{last_id}")
                    }
                };
                let runs = vec![(RunProps::default(), says)];
                out.push(Entry { block: path.0[0], level, mark, label: None, runs, page, prefix: prefix(path) });
            }
            let level = if let Some(sequence) = &lists.captions {
                super::fields::has_sequence(p, sequence).then_some(1)
            } else {
                let style = p.props.style.as_deref();
                let known = style.and_then(|id| w.styles.get(id));
                let by_style = if lists.styles.is_empty() {
                    None
                } else {
                    let name = known.map_or("normal".into(), |s| s.name.to_lowercase());
                    lists.styles.iter().find(|(s, _)| *s == name).map(|(_, l)| *l)
                };
                let heading = known.and_then(|s| s.heading_level());
                let by_style = by_style.or(heading.filter(|n| lists.headings.is_some_and(|(a, b)| (a..=b).contains(n))));
                let (a, b) = lists.headings.unwrap_or((1, 9));
                by_style.or_else(|| {
                    let own = p.origin.get().and_then(|o| o.child(ns::W, "pPr"));
                    let outline = lists.outline.then(|| self.extras.para(style, own).outline).flatten()?.saturating_add(1);
                    (a..=b).contains(&outline).then_some(outline)
                })
            };
            let Some(level) = level.filter(|l| (1..=9).contains(l)) else { continue };
            // Numbered by a field with no number in the file, which isn't worked out here.
            if counts_itself(&p.content) {
                return None;
            }
            let runs = match &lists.captions {
                Some(name) if lists.bare => heading_runs(&unlabeled(p, name), lists),
                _ => heading_runs(p, lists),
            };
            if runs.is_empty() {
                continue;
            }
            let label = self.labels.get(path).filter(|l| !l.is_empty()).and_then(|l| {
                let (num, at) = crate::list_of(&self.doc, p)?;
                let list = w.numbering.levels(&num)?.get(at as usize)?;
                (list.format != "bullet").then(|| (l.clone(), list.after))
            });
            // A copied heading brings its bookmark along; a link goes to the first.
            // One this table's entry goes to already comes before the rest.
            let marks = || p.content.iter().filter_map(toc_mark).filter(|n| !names.contains(n));
            let mark = match marks().find(|n| listed.contains(n)).or_else(|| marks().next()) {
                Some(name) => {
                    names.insert(name);
                    name.to_string()
                }
                None if *raw => return None,
                None => {
                    last_id = next_free(&taken, last_id);
                    let name = format!("_Toc{last_id}");
                    new.push((path.clone(), None, name.clone()));
                    name
                }
            };
            out.push(Entry { block: path.0[0], level, mark, label, runs, page: true, prefix: prefix(path) });
        }
        Some((out, new))
    }

    /// The number new bookmarks count on from: the highest in use, or `least`. While shared, a
    /// stretch only this copy is likely to use, so two copies don't give out the same ones.
    pub(super) fn numbers_from(&self, taken: &[u32], least: u32) -> u32 {
        match self.replica {
            Some(_) => (self.apart(taken.len()) + 1) * 1024,
            None => taken.iter().copied().filter(|n| *n < 2_000_000_000).max().unwrap_or(0).max(least),
        }
    }

    /// Marks headings with bookmarks for a table's entries to go to.
    fn mark_headings(&mut self, marks: NewMarks) {
        let blocks = self.blocks(StoryId::Body);
        let whole = |path: &Path| (0, pos::para(blocks, path).map_or(0, office_engine::text::len));
        let marks = marks.into_iter().map(|(path, at, name)| (at.unwrap_or_else(|| whole(&path)), path, name)).collect();
        self.story = StoryId::Body;
        for s in &self.put_marks(marks) {
            super::collab::map_pos(&mut self.sel.anchor, s);
            super::collab::map_pos(&mut self.sel.focus, s);
        }
    }

    fn mark_ids(&self) -> Vec<u32> {
        let mut taken = Vec::new();
        for story in self.stories() {
            for_raw(self.blocks(story), &mut |e| {
                if e.is(ns::W, "bookmarkStart") {
                    taken.extend(e.attr_ns(ns::W, "id").and_then(|i| i.parse::<u32>().ok()));
                }
            });
        }
        taken
    }

    /// An id no bookmark has.
    pub(super) fn new_mark_id(&self) -> u32 {
        let taken = self.mark_ids();
        next_free(&taken, self.numbers_from(&taken, 0))
    }

    /// Gives the body's `nth` table another instruction.
    pub(super) fn recode_table(&mut self, nth: usize, instr: &str) -> Option<()> {
        let toc = tables(self.blocks(StoryId::Body)).into_iter().nth(nth)?;
        let mut markup = self.table_markup(&toc)?;
        let Span { first, begin, start, .. } = Span::find(&markup)?;
        let code = run(&el("rPr", &[]), false, words("instrText", instr));
        // What's between the field's start and its result is its code.
        markup[first].children.splice(begin + 1..start - 1, [Node::Element(code)]);
        self.put_table(&toc, markup);
        Some(())
    }

    /// Puts bookmarks around stretches of paragraphs of the story that's open, in the order they come.
    pub(super) fn put_marks(&mut self, marks: Vec<((u32, u32), Path, String)>) -> Vec<edit::Splice> {
        let taken = self.mark_ids();
        let mut id = self.numbers_from(&taken, 0);
        let mut splices = Vec::new();
        let story = self.story;
        // The last first: one leaves those before it where they are.
        for ((from, to), path, name) in marks.into_iter().rev() {
            id = next_free(&taken, id);
            let id = id.to_string();
            let start = el("bookmarkStart", &[("id", &id), ("name", &name)]);
            splices.extend(edit::change_para(self.blocks_mut(story), &path, |p| {
                office_engine::text::insert_inline(p, to, Inline::Raw { xml: el("bookmarkEnd", &[("id", &id)]) });
                office_engine::text::insert_inline(p, from, Inline::Raw { xml: start });
            }));
        }
        self.record(splices.clone(), None, None);
        splices
    }

    /// A table's blocks as markup: its paragraphs, or its control's.
    pub(super) fn table_markup(&self, toc: &Toc) -> Option<Vec<Element>> {
        let mut markup = self.raw_markup(toc)?;
        markup.iter_mut().for_each(split_marks);
        Some(markup)
    }

    fn raw_markup(&self, toc: &Toc) -> Option<Vec<Element>> {
        let blocks = self.list_of_blocks(toc);
        if let (true, Block::Raw { xml, .. }) = (toc.boxed, &blocks[toc.first]) {
            return Some(content(xml)?.elements().cloned().collect());
        }
        let mut pkg = self.doc.package.clone()?;
        let main = pkg.main_part().ok()?;
        let links = pkg.rels(&main).ok()?;
        let out = write_blocks(&self.doc, &mut pkg, &main, &blocks[toc.first..=toc.last]).ok()?;
        // A picture or link new since the file was opened isn't in its package to be read back.
        (pkg.rels(&main).ok()? == links).then_some(out)
    }

    /// The blocks a table is among.
    fn list_of_blocks(&self, toc: &Toc) -> &[Block] {
        pos::blocks_at(self.blocks(StoryId::Body), &toc.container).unwrap_or(&[])
    }

    /// Puts changed markup back in place of a table.
    pub(super) fn put_table(&mut self, toc: &Toc, markup: Vec<Element>) {
        let mut holder = Element::new(ns::W, "body");
        if let (true, Block::Raw { xml, .. }) = (toc.boxed, &self.list_of_blocks(toc)[toc.first]) {
            let mut control = xml.clone();
            if let Some(content) = content_mut(&mut control) {
                content.children = markup.into_iter().map(Node::Element).collect();
            }
            holder.push(control);
        } else {
            holder.children = markup.into_iter().map(Node::Element).collect();
        }
        let Some(blocks) = self.read_markup(&holder) else { return };
        let n = toc.last - toc.first + 1;
        let s = edit::replace(self.blocks_mut(StoryId::Body), &toc.container, toc.first as u32, n, blocks);
        super::collab::map_pos(&mut self.sel.anchor, &s);
        super::collab::map_pos(&mut self.sel.focus, &s);
        self.record(vec![s], None, None);
        self.sel = self.clamp(self.sel.clone());
    }

    pub(super) fn read_markup(&mut self, holder: &Element) -> Option<Vec<Block>> {
        let main = self.doc.package.as_ref()?.main_part().ok()?;
        read_blocks_in(&mut self.doc, &main, holder).ok()
    }

    /// Lists again what a table lists. Page numbers come after ([`WordView::number_pages`]), once
    /// it's laid out. `false` when it can't be followed.
    fn rebuild_table(&mut self, host: &mut dyn Measurer, nth: usize) -> bool {
        self.layout(host);
        let all = tables(self.blocks(StoryId::Body));
        let Some(toc) = all.get(nth) else { return false };
        let Some(lists) = &toc.lists else { return false };
        if lists.index.is_some() {
            return self.rebuild_index(host, nth).is_some();
        }
        if lists.bibliography {
            return self.rebuild_bibliography(nth).is_some();
        }
        let Some(mut markup) = self.table_markup(toc) else { return false };
        let listed: Vec<String> = markup.iter().filter_map(|p| Some(read_entry(p, "")?.mark)).collect();
        let listed = listed.iter().map(String::as_str).collect();
        let Some((entries, marks)) = self.entries(lists, &all, &listed) else { return false };
        let numbered = |e: &Entry| e.page && !lists.unnumbered.is_some_and(|(a, b)| (a..=b).contains(&e.level));
        if entries.iter().any(|e| numbered(e) && !self.page_followed(e.block)) {
            return false;
        }
        // Where in the markup the field starts and ends.
        let Some(Span { first, last, start, end, .. }) = Span::find(&markup) else { return false };

        let is_ppr = |n: &Node| matches!(n, Node::Element(e) if e.is(ns::W, "pPr"));
        let head: Vec<Node> = markup[first].children[..start].iter().filter(|n| !is_ppr(n)).cloned().collect();
        let tail: Vec<Node> = markup[last].children[end..].to_vec();
        // The entries there are, for the ones that stay the same: they keep how they look.
        let mut old: Vec<(OldEntry, Element)> = Vec::new();
        let mut last_has_entry = false;
        for (i, p) in markup[first..=last].iter().enumerate() {
            let mut p = p.clone();
            if first + i == last {
                p.children.truncate(end);
                // The section's settings stay in the last paragraph.
                if let Some(ppr) = p.child_mut(ns::W, "pPr") {
                    ppr.remove_children(ns::W, "sectPr");
                }
            }
            if i == 0 {
                p.children.drain(..start).for_each(drop);
                p.children.splice(0..0, markup[first].children.iter().filter(|n| is_ppr(n)).cloned());
            }
            if let Some(entry) = read_entry(&p, lists.separator.as_deref().unwrap_or("\t")) {
                last_has_entry = first + i == last;
                old.push((entry, p));
            }
        }
        let levels: Vec<u8> = (1..=9).filter(|l| entries.iter().any(|e| e.level == *l)).collect();
        // Nothing found where there were entries: they came from other files, or from styles this
        // doesn't list. What's there is worth more than a line saying there's nothing.
        if entries.is_empty() {
            let shown = |p: &Element| link_parts(p.child(ns::W, "hyperlink").unwrap_or(p)).into_iter().map(|(t, _)| t).collect::<String>();
            let last_shown = if toc.within < toc.last { last } else { last + 1 };
            let mut said = String::new();
            for (i, p) in markup[first..last_shown].iter().enumerate() {
                let mut p = p.clone();
                if first + i == last {
                    p.children.truncate(end);
                }
                if i == 0 {
                    p.children.drain(..start);
                }
                said.push_str(&shown(&p));
            }
            if !said.trim().is_empty() {
                return said == NO_CONTENTS || said == NO_FIGURES;
            }
        }
        // The bookmarks first: a heading can be in the paragraph the table ends in.
        if !marks.is_empty() {
            self.mark_headings(marks);
            return self.rebuild_table(host, nth);
        }
        let (toc, lists) = (Toc { container: toc.container.clone(), lists: None, ..*toc }, &lists.clone());
        let look = self.entry_look(lists, &toc, &levels);
        let mut new: Vec<Element> = Vec::with_capacity(entries.len() + 1);
        for e in &entries {
            let look = &look[levels.partition_point(|l| *l < e.level)];
            let style = &look.0;
            // They're nearly always in the same order.
            let kept = old.iter().position(|(o, _)| o.mark == e.mark).map(|i| old.remove(i)).filter(|(old, p)| {
                let in_style = p.path(ns::W, &["pPr", "pStyle"]).and_then(|s| s.attr_ns(ns::W, "val")) == Some(style);
                in_style && e.prefix.is_none() && old.text == e.text() && carries(&old.runs, &e.runs)
            });
            new.push(kept.map_or_else(|| self.entry_markup(e, lists, look), |(_, p)| p));
        }
        if new.is_empty() {
            let bold = el("rPr", &[]).with_child(el("b", &[])).with_child(el("noProof", &[]));
            let says = words("t", if lists.captions.is_some() { NO_FIGURES } else { NO_CONTENTS });
            new.push(el("p", &[]).with_child(run(&bold, false, says)));
        }
        let at = new[0].children.iter().take_while(|n| is_ppr(n)).count();
        new[0].children.splice(at..at, head);
        // The field's end is in a paragraph of its own, as Word leaves it, or ends the last entry.
        let ends_section = markup[last].path(ns::W, &["pPr", "sectPr"]).is_some();
        // The next heading's paragraph stays as it is, unless a field in the old entries ended there.
        let mut marks = 0;
        markup[last].children[..end].iter().for_each(|n| {
            if let Node::Element(e) = n {
                field_marks(e, &mut |_| marks += 1);
            }
        });
        if toc.within < toc.last && marks == 0 {
            new.push(markup[last].clone());
        } else if (last > first && !last_has_entry) || ends_section {
            let mut p = markup[last].clone();
            p.children.retain(is_ppr);
            p.children.extend(tail);
            new.push(p);
        } else if let Some(p) = new.last_mut() {
            p.children.extend(tail);
        }
        let changed = new != markup[first..=last];
        markup.splice(first..=last, new);
        if changed {
            self.put_table(&toc, markup);
        }
        true
    }

    /// Whether the page number of a block of the body is one Writan works out.
    fn page_followed(&self, block: u32) -> bool {
        self.sections.iter().any(|s| (s.first..=s.last).contains(&block) && s.section.pages_followed())
    }

    /// Whether every page number in a table is one Writan works out.
    fn pages_followed(&self, toc: &Toc) -> bool {
        let Some(mut markup) = self.table_markup(toc).filter(|_| toc.lists.is_some()) else { return false };
        let targets = self.targets();
        let Some(marks) = page_marks(&mut markup) else { return false };
        marks.iter().all(|m| targets.mark(m).is_none_or(|to| self.page_followed(to.path.0[0])))
    }

    /// Puts the right page numbers in a table; says whether any changed.
    fn number_pages(&mut self, host: &mut dyn Measurer, nth: usize) -> bool {
        let targets = self.targets();
        let all = tables(self.blocks(StoryId::Body));
        let Some(toc) = all.get(nth) else { return false };
        if toc.lists.as_ref().is_some_and(|l| l.index.is_some()) {
            return self.rebuild_index(host, nth) == Some(true);
        }
        if toc.lists.as_ref().is_some_and(|l| l.bibliography) {
            return false;
        }
        let Some(mut markup) = self.table_markup(toc) else { return false };
        let mut pages: Vec<(String, String)> = Vec::new();
        for mark in page_marks(&mut markup).unwrap_or_default() {
            if let Some(page) = targets.mark(&mark).and_then(|to| self.page_number_of(host, to)) {
                pages.push((mark, page));
            }
        }
        let page = |mark: &str| pages.iter().find(|(m, _)| m == mark).map(|(_, page)| page.clone());
        let changed = set_table_pages(&mut markup, &page) == Some(true);
        if changed {
            let toc = Toc { container: toc.container.clone(), lists: None, ..*toc };
            self.put_table(&toc, markup);
        }
        changed
    }

    /// Updates the tables of contents (all of them, or the one in top-level block `only`), as part
    /// of the change being made. With `pages_only`, just their page numbers.
    pub(super) fn update_tables(&mut self, host: &mut dyn Measurer, only: Option<usize>, pages_only: bool, out: &mut FieldsUpdated) {
        let all = tables(self.blocks(StoryId::Body));
        let mut wanted: Vec<usize> = match only {
            Some(block) => shown_at(&all, block).into_iter().collect(),
            None => (0..all.len()).collect(),
        };
        // One running through a table isn't followed.
        if only.is_none() {
            let nested = |(path, p, _): &super::fields::Placed| path.0.len() > 1 && !all.iter().any(|t| t.has(path)) && starts_table(p);
            out.tables_skipped += self.body_paras().0.iter().filter(|p| nested(p)).count();
        }
        // The last first: one table ending in the paragraph the next starts in stays in step.
        wanted.reverse();
        wanted.retain(|&i| {
            let index = all[i].lists.as_ref().is_some_and(|l| l.index.is_some());
            let sources = all[i].lists.as_ref().is_some_and(|l| l.bibliography);
            let ok = if pages_only && !index && !sources { self.pages_followed(&all[i]) } else { self.rebuild_table(host, i) };
            if ok {
                *(if index {
                    &mut out.indexes
                } else if sources {
                    &mut out.bibliographies
                } else {
                    &mut out.tables
                }) += 1;
            } else {
                out.tables_skipped += 1;
            }
            ok
        });
        // A table that got longer can move the headings after it: until the numbers settle.
        for _ in 0..4 {
            self.layout(host);
            let changed = wanted.iter().filter(|&&i| self.number_pages(host, i)).count();
            if changed == 0 {
                break;
            }
        }
    }

    /// How wide the text is where a table is, in twips.
    pub(super) fn table_width(&self, toc: &Toc) -> i64 {
        let section = self.sections.iter().find(|s| (s.first..=s.last).contains(&(toc.block() as u32)));
        let width = section.map_or(9026, |s| s.section.text_width().twips());
        let Some((table, _, col)) = toc.path(toc.first).cell() else { return width };
        let list = pos::blocks_at(self.blocks(StoryId::Body), table.container());
        let Some(Block::Table(t)) = list.and_then(|b| b.get(table.block() as usize)) else { return width };
        let across = t.rows.iter().find_map(|r| r.cells.get(col as usize)).map_or(1, |c| c.col_span.max(1) as usize);
        let cell: i64 = t.columns.iter().skip(col as usize).take(across).map(|w| w.twips()).sum();
        // Less what Word leaves beside a cell's text.
        if cell > 0 {
            (cell - 216).max(720)
        } else {
            width
        }
    }

    /// For each of `levels`, its style's id and the tab stops an entry needs that the style hasn't: the
    /// one for the page number, and the size and indent the heading's number is spaced by.
    fn entry_look(&mut self, lists: &Lists, toc: &Toc, levels: &[u8]) -> Vec<(String, Option<i64>, i64, i64)> {
        let width = self.table_width(toc);
        if lists.links {
            self.style_named("hyperlink", "Hyperlink");
        }
        levels
            .iter()
            .map(|level| {
                let id = match lists.captions {
                    Some(_) => self.style_named("table of figures", "TableofFigures"),
                    None => self.style_named(&format!("toc {level}"), &format!("TOC{level}")),
                };
                let has = self.extras.para(Some(&id), None).tab_stops(None);
                let right = has.iter().any(|t| t.kind == office_engine::para::TabKind::Right);
                let p = Paragraph {
                    props: office_core::model::ParaProps { style: Some(id.clone()), ..Default::default() },
                    ..Default::default()
                };
                let size = self.look_of(&p, &RunProps::default()).size.map_or(220, |s| i64::from(s.half_points()) * 10);
                (id, (!right).then_some(width - 10), size, self.indents_of(None, &p).left)
            })
            .collect()
    }

    /// An entry as Word writes it, its page number still to come.
    fn entry_markup(&self, e: &Entry, lists: &Lists, look: &(String, Option<i64>, i64, i64)) -> Element {
        let (style, right, size, indent) = look;
        let mut ppr = el("pPr", &[]).with_child(el("pStyle", &[("val", style)]));
        let mut tabs = el("tabs", &[]);
        if let Some((label, Some('\t'))) = &e.label {
            // As Word spaces them: a whole number of ems, at least one past the number.
            let width: i64 = label.chars().map(|c| if c.is_alphanumeric() { size / 2 } else { size / 4 }).sum();
            let at = (indent + width + size + size - 1) / size * size;
            tabs.push(el("tab", &[("val", "left"), ("pos", &at.to_string())]));
        }
        if let Some(right) = right {
            tabs.push(el("tab", &[("val", "right"), ("leader", "dot"), ("pos", &right.to_string())]));
        }
        if tabs.elements().next().is_some() {
            ppr.push(tabs);
        }
        let plain = el("rPr", &[]).with_child(el("noProof", &[]));
        ppr.push(plain.clone());

        let theme = self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office);
        let link = word(&self.doc).and_then(|w| w.styles.styles.iter().find(|s| s.name.eq_ignore_ascii_case("hyperlink")));
        let look = |props: &RunProps| {
            let mut props = props.clone();
            if lists.links {
                props.style = link.map(|s| s.id.clone());
            }
            let mut rpr = el("rPr", &[]);
            patch_run_props(&props, &mut rpr, &theme);
            rpr.place(el("noProof", &[]), office_core::formats::docx::RPR);
            rpr
        };
        let mut runs: Vec<Element> = Vec::new();
        if e.label.is_some() {
            says(&look(&RunProps::default()), &e.number(), &mut runs);
        }
        for (props, text) in &e.runs {
            says(&look(props), text, &mut runs);
        }
        if e.page && !lists.unnumbered.is_some_and(|(a, b)| (a..=b).contains(&e.level)) {
            let web = lists.web_hidden;
            match &lists.separator {
                Some(s) => says(&plain, s, &mut runs),
                None => runs.push(run(&plain, web, el("tab", &[]))),
            }
            if let Some(prefix) = &e.prefix {
                runs.push(run(&plain, web, words("t", prefix)));
            }
            let props = if web { "<w:rPr><w:noProof/><w:webHidden/></w:rPr>" } else { "<w:rPr><w:noProof/></w:rPr>" };
            let field = word_markup(&format!(
                r#"<w:p><w:r>{props}<w:fldChar w:fldCharType="begin"/></w:r><w:r>{props}<w:instrText xml:space="preserve"> PAGEREF {} \h </w:instrText></w:r><w:r>{props}<w:fldChar w:fldCharType="separate"/></w:r><w:r>{props}<w:t>0</w:t></w:r><w:r>{props}<w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
                e.mark
            ));
            runs.extend(field.elements().cloned());
        }
        let mut p = el("p", &[]).with_child(ppr);
        if lists.links {
            let link = el("hyperlink", &[("anchor", &e.mark), ("history", "1")]);
            runs = vec![runs.into_iter().fold(link, Element::with_child)];
        }
        p.children.extend(runs.into_iter().map(Node::Element));
        p
    }

    /// Updates the table of contents in top-level block `block`, or only its page numbers.
    pub fn update_table(&mut self, host: &mut dyn Measurer, block: usize, pages_only: bool) -> FieldsUpdated {
        let mut out = FieldsUpdated::default();
        self.start_tables(host);
        self.update_tables(host, Some(block), pages_only, &mut out);
        self.tables_done();
        out
    }

    /// Puts a table of contents in at the caret, as Word's automatic one is: its heading, and
    /// headings 1 to 3 with links and page numbers. `false` outside the document's own text.
    pub fn insert_table_of_contents(&mut self, host: &mut dyn Measurer) -> bool {
        if self.story != StoryId::Body {
            return false;
        }
        let heading = self.style_named("toc heading", "TOCHeading");
        let control = word_markup(&format!(
            concat!(
                r#"<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent>"#,
                r#"<w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr><w:r><w:t>Contents</w:t></w:r></w:p>"#,
                r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h \z \u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r></w:p>"#,
                r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:sdtContent></w:sdt>"#,
            ),
            heading
        ));
        let Some(mut blocks) = self.read_markup(&Element::new(ns::W, "body").with_child(control)) else { return false };
        self.put_contents(host, &mut blocks, 1, |_, _| {});
        true
    }

    /// Puts a new table's blocks in at the caret and lists what it lists. `caret` is which of them that goes to.
    /// `set` hears of the first one's place before it's listed.
    pub(super) fn put_contents<F: FnOnce(&mut Self, usize)>(
        &mut self,
        host: &mut dyn Measurer,
        blocks: &mut Vec<Block>,
        caret: u32,
        set: F,
    ) {
        let at = self.sel.start().clone();
        // In front of the paragraph the caret starts, or after the one it's in.
        let mut index = at.path.0[0] as usize + usize::from(at.offset > 0 || at.path.0.len() > 1);
        if let Some(t) = tables(self.blocks(StoryId::Body)).iter().find(|t| t.container.is_empty() && t.first < index && index <= t.last) {
            index = t.last + 1;
        }
        if index >= self.blocks(StoryId::Body).len() {
            blocks.push(Block::Paragraph(Paragraph::default()));
        }
        self.start_tables(host);
        let s = edit::replace(self.blocks_mut(StoryId::Body), &[], index as u32, 0, std::mem::take(blocks));
        self.record(vec![s], None, None);
        self.sel = Selection::caret(Pos::new(Path::top(index as u32 + caret), 0));
        self.sel = self.clamp(self.sel.clone());
        set(self, index);
        self.layout(host);
        self.update_tables(host, Some(index), false, &mut FieldsUpdated::default());
        self.tables_done();
    }

    /// Takes a table of contents out, with its control if that's Word's own. `false` when it can't be.
    pub fn remove_table(&mut self, host: &mut dyn Measurer, block: usize) -> bool {
        let all = tables(self.blocks(StoryId::Body));
        let Some(toc) = shown_at(&all, block).map(|i| &all[i]) else { return false };
        let Some(mut left) = self.table_markup(toc) else { return false };
        let control = match &self.list_of_blocks(toc)[toc.first] {
            Block::Raw { xml, .. } => Some(xml.clone()),
            _ => None,
        };
        // Word's own control goes whole. Another can hold more than the table.
        let kind = control.as_ref().and_then(|c| c.child(ns::W, "sdtPr"));
        let gallery = kind.and_then(|k| k.descendant(ns::W, "docPartGallery")?.attr_ns(ns::W, "val"));
        let whole = matches!(gallery, Some("Table of Contents" | "Bibliographies"))
            || kind.is_some_and(|k| k.child(ns::W, "bibliography").is_some());
        let Some(Span { first: from, last: to, begin, end, .. }) = Span::find(&left) else { return false };
        if whole {
            left.clear();
        } else {
            // What's before and after the field in its first and last paragraphs stays, and so does
            // the end of a section.
            let is_ppr = |n: &&Node| matches!(n, Node::Element(e) if e.is(ns::W, "pPr"));
            let keep = |p: &Element, range: std::ops::Range<usize>, section: bool| {
                let mut q = p.clone();
                let rest = p.children[range].iter().filter(|n| !is_ppr(n));
                q.children = p.children.iter().filter(is_ppr).chain(rest).cloned().collect();
                let more = q.elements().any(|e| !e.is(ns::W, "pPr")) || (section && q.path(ns::W, &["pPr", "sectPr"]).is_some());
                more.then_some(q)
            };
            let before = keep(&left[from], 0..begin, false);
            let after = keep(&left[to], end + 1..left[to].children.len(), true);
            left.splice(from..=to, before.into_iter().chain(after));
        }
        if let Some(mut control) = control.filter(|_| !whole) {
            if left.is_empty() {
                left.push(el("p", &[]));
            }
            if let Some(content) = content_mut(&mut control) {
                content.children = left.into_iter().map(Node::Element).collect();
            }
            left = vec![control];
        }
        let holder = left.into_iter().fold(Element::new(ns::W, "body"), Element::with_child);
        let (first, n) = (toc.first, toc.last - toc.first + 1);
        let (container, caret) = (toc.container.clone(), toc.path(toc.first));
        let list = self.list_of_blocks(toc);
        // The text ends with a paragraph, and so does a cell.
        let ends = first + n == list.len() && (first == 0 || matches!(list[first - 1], Block::Table(_)));
        let Some(mut blocks) = self.read_markup(&holder) else { return false };
        if ends && blocks.is_empty() {
            blocks.push(Block::Paragraph(Paragraph::default()));
        }
        self.start_tables(host);
        let s = edit::replace(self.blocks_mut(StoryId::Body), &container, first as u32, n, blocks);
        self.record(vec![s], None, None);
        self.sel = Selection::caret(Pos::new(caret, 0));
        self.sel = self.clamp(self.sel.clone());
        self.tables_done();
        true
    }

    /// Starts a change to the body's tables, which [`WordView::tables_done`] ends. It isn't tracked: a table is
    /// worked out from the text, so its lines aren't anyone's edits.
    pub(super) fn start_tables(&mut self, host: &mut dyn Measurer) {
        self.exit_header_footer();
        self.layout(host);
        self.pending = None;
        self.history.seal();
        self.begin_group();
    }

    pub(super) fn tables_done(&mut self) {
        self.end_group();
        self.stale = true;
    }

    /// The top-level block of the table of contents at a point on a page.
    pub fn table_at(&self, page: usize, x: f64, y: f64) -> Option<usize> {
        let p = self.pages.get(page)?.part_at(x, y);
        if y < p.body_y || y >= p.body_y + p.bottom - p.top {
            return None;
        }
        let y = y - p.body_y + p.top;
        let section = &self.sections[p.section];
        let nth = section.flow.blocks.iter().take_while(|b| b.top_y() <= y).count().checked_sub(1)?;
        let block = section.first as usize + nth;
        shown_at(&tables(self.blocks(StoryId::Body)), block).map(|_| block)
    }

    /// What the table [`WordView::table_at`] found is: `index`, `bibliography` or `table`.
    pub fn table_kind(&self, block: usize) -> &'static str {
        let all = tables(self.blocks(StoryId::Body));
        match shown_at(&all, block).and_then(|i| all[i].lists.as_ref()) {
            Some(l) if l.index.is_some() => "index",
            Some(l) if l.bibliography => "bibliography",
            _ => "table",
        }
    }

    /// Goes to a bookmark; `false` if there's none by that name.
    pub fn go_to_mark(&mut self, name: &str) -> bool {
        let (paras, between) = self.body_paras();
        let is = |n: &str| n.to_lowercase() == name.to_lowercase();
        let inside = |p: &Paragraph| p.content.iter().position(|i| matches!(i, Inline::Raw { xml } if has_bookmark(xml, name)));
        let mark = paras.iter().find_map(|(path, p, _)| Some((path.clone(), office_engine::text::flat(p).spans[inside(p)?].0)));
        let between = || between.iter().find(|(_, n)| is(n)).and_then(|(i, _)| Some((paras.get(*i)?.0.clone(), 0)));
        let Some((path, offset)) = mark.or_else(between) else { return false };
        self.exit_header_footer();
        self.set_selection(Selection::caret(Pos::new(path, offset)));
        true
    }
}

/// Runs `f` on every element of the markup some blocks keep.
pub(super) fn for_raw(blocks: &[Block], f: &mut dyn FnMut(&Element)) {
    fn below(el: &Element, f: &mut dyn FnMut(&Element)) {
        f(el);
        el.elements().for_each(|c| below(c, f));
    }
    for b in blocks {
        match b {
            Block::Paragraph(p) => p.content.iter().for_each(|i| {
                if let Inline::Raw { xml } = i {
                    below(xml, f);
                }
            }),
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| for_raw(&c.blocks, f)),
            Block::Raw { xml, .. } => below(xml, f),
        }
    }
}

/// Whether a table of contents starts in a paragraph.
fn starts_table(p: &Paragraph) -> bool {
    p.content
        .iter()
        .any(|i| matches!(i, Inline::Raw { xml } if matches!(raw_show(xml), RawShow::FieldInstr(s) if Lists::parse(&s).is_some())))
}

/// Whether an entry's runs have the formatting its heading's parts have now.
fn carries(old: &[(RunProps, String)], new: &[(RunProps, String)]) -> bool {
    // An entry someone formatted keeps that: only what the heading sets has to be there.
    if new.iter().all(|(p, _)| p.is_empty()) {
        return true;
    }
    let spread = |runs: &[(RunProps, String)]| -> Vec<[bool; 4]> {
        let on = |p: &RunProps| {
            [p.bold == Some(true), p.italic == Some(true), p.underline.as_deref().is_some_and(|u| u != "none"), p.baseline.is_some()]
        };
        runs.iter().flat_map(|(p, t)| t.chars().map(move |_| on(p))).collect()
    };
    let (old, new) = (spread(old), spread(new));
    // The heading's number comes before its text in the entry.
    let has = |(old, new): (&[bool; 4], &[bool; 4])| old.iter().zip(new).all(|(old, new)| *old || !new);
    old.len() >= new.len() && old.iter().rev().zip(new.iter().rev()).all(has)
}

pub(super) fn next_free(taken: &[u32], last: u32) -> u32 {
    (last + 1..).find(|n| !taken.contains(n)).unwrap_or(last)
}

/// The name of the contents bookmark an inline starts.
fn toc_mark(i: &Inline) -> Option<&str> {
    let Inline::Raw { xml } = i else { return None };
    bookmark_name(xml).filter(|n| n.strip_prefix("_Toc").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())))
}

/// Whether a run's text is hidden (`w:vanish`).
fn hidden(run: Option<&Element>) -> bool {
    run.and_then(|r| r.path(ns::W, &["rPr", "vanish"])).is_some_and(crate::on_off)
}

/// A caption without its label and number.
fn unlabeled(p: &Paragraph, name: &str) -> Paragraph {
    let end = fields(p).iter().find(|f| sequence(&f.instr).is_some_and(|s| same_sequence(&s.name, name))).map_or(0, |f| f.end);
    let mut content = office_engine::text::slice(p, end, office_engine::text::len(p));
    // What's between them goes too.
    while let Some(Inline::Text(r)) = content.first_mut() {
        r.text = r.text.trim_start_matches(super::refs::BETWEEN).to_string();
        if !r.text.is_empty() {
            break;
        }
        content.remove(0);
    }
    Paragraph { content, ..Default::default() }
}

/// A heading's or caption's text as its entry has it.
fn heading_runs(p: &Paragraph, lists: &Lists) -> Runs {
    let mut out: Runs = Vec::new();
    let mut fields: Vec<bool> = Vec::new();
    for inline in &p.content {
        let (props, text) = match inline {
            Inline::Text(r) if r.tracked.deleted.is_none() && !hidden(r.origin.get()) => (r.props.clone(), r.text.clone()),
            Inline::Raw { xml } => match raw_show(xml) {
                RawShow::FieldBegin => {
                    fields.push(false);
                    continue;
                }
                RawShow::FieldSeparate => {
                    if let Some(f) = fields.last_mut() {
                        *f = true;
                    }
                    continue;
                }
                RawShow::FieldEnd => {
                    fields.pop();
                    continue;
                }
                RawShow::Text(s) | RawShow::Simple(_, s) | RawShow::Math(s) => {
                    (xml.descendant(ns::W, "rPr").map(read_run_props).unwrap_or_default(), s)
                }
                _ => continue,
            },
            _ => continue,
        };
        if fields.contains(&false) {
            continue;
        }
        let text: String = text
            .chars()
            .map(|c| match c {
                '\n' if !lists.keep_breaks => ' ',
                c => c,
            })
            .filter(|c| *c != '\u{ad}')
            .collect();
        match out.last_mut() {
            Some((last, t)) if *last == props => t.push_str(&text),
            _ => out.push((props, text)),
        }
    }
    // Spaces and line breaks around it stay with the heading.
    while out.first().is_some_and(|(_, t)| t.trim_start().is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|(_, t)| t.trim_end().is_empty()) {
        out.pop();
    }
    if let Some((_, t)) = out.first_mut() {
        *t = t.trim_start().to_string();
    }
    if let Some((_, t)) = out.last_mut() {
        t.truncate(t.trim_end().len());
    }
    keep_partial(&mut out);
    out
}
