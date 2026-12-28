//! Indexes: entries marked in the text (`XE` fields), and the index made of them (an `INDEX` field).
//!
//! toc.rs finds an index among the tables of contents and updates it with them. It has no fields for its page
//! numbers, so it's made again until they settle. How it's put together follows what Word 365 makes of docx4j's
//! test file for it (`phase3-probe-r1-word365.docx`).

use office_core::formats::docx::{patch_run_props, read_run_props, RPR};
use office_core::model::{Inline, Paragraph, RunProps};
use office_core::xml::{ns, Element, Node};
use office_engine::measure::Measurer;
use office_engine::pos::{Path, Pos};
use office_engine::text;

use super::fields::{self, mark_end, same_sequence, Bookmark};
use super::toc::{el, tables, Runs, Span, Toc};
use super::{StoryId, WordView};
use crate::collate::{base, order};

/// What an index is made of and how it looks, from its field's switches.
#[derive(Clone, Default)]
pub(super) struct Index {
    /// How many columns it has (`\c`). Without it, as many as the text around it.
    columns: Option<u32>,
    /// Subentries on the line of their entry (`\r`).
    run_in: bool,
    /// What's over each letter's entries, with that letter for the A (`\h`).
    heading: Option<String>,
    /// What's before the page numbers (`\e`), between them (`\l`), in a range of them (`\g`) and before "See" (`\k`).
    before: Option<String>,
    between: Option<String>,
    range: Option<String>,
    see: Option<String>,
    /// Only entries of this type (`\f`), with these first letters (`\p`), or in this bookmark (`\b`).
    kind: Option<String>,
    letters: Option<String>,
    within: Option<String>,
    /// The number of this sequence goes before the page's, with something between them (`\s`, `\d`).
    pub prefix: Option<String>,
    pub chapter: Option<String>,
    /// Its language, and whether entries sort as they sound (`\z`, `\y`).
    language: Option<String>,
    sounds: bool,
}

impl Index {
    /// `None` with a switch that isn't followed here.
    pub fn parse(words: Vec<String>) -> Option<Index> {
        let mut out = Index::default();
        let mut words = words.into_iter().peekable();
        while let Some(switch) = words.next() {
            let mut arg = || words.next_if(|w| !w.starts_with('\\'));
            match switch.to_ascii_lowercase().as_str() {
                "\\c" => out.columns = arg().and_then(|n| n.trim().parse().ok()),
                "\\r" => out.run_in = true,
                "\\h" => out.heading = arg(),
                "\\e" => out.before = arg(),
                "\\l" => out.between = arg(),
                "\\g" => out.range = arg(),
                "\\k" => out.see = arg(),
                "\\f" => out.kind = arg(),
                "\\p" => out.letters = arg(),
                "\\b" => out.within = arg(),
                "\\s" => out.prefix = arg(),
                "\\d" => out.chapter = arg(),
                "\\z" => out.language = arg(),
                "\\y" => out.sounds = true,
                "\\*" => drop(arg()),
                _ => return None,
            }
        }
        Some(out)
    }

    /// Whether it has entries of a type. Those that don't say have type "i".
    fn has(&self, kind: &Option<String>) -> bool {
        let of = |k: &Option<String>| k.as_deref().unwrap_or("i").to_lowercase();
        of(&self.kind) == of(kind)
    }

    /// Whether it has entries that start as `sort` does.
    fn starts(&self, sort: &str) -> bool {
        let Some(letters) = &self.letters else { return true };
        let (Some(from), Some(to)) = (letters.chars().next(), letters.trim_end().chars().last()) else { return true };
        let (from, to, first) = (base(from), base(to), sort.chars().next().map_or(' ', base));
        // (`!` stands for everything that isn't a letter, and the letters go on from A.)
        let from = if from == '!' { 'a' } else { from };
        (from..=to).contains(&first) || (letters.starts_with('!') && !first.is_alphabetic())
    }
}

/// What an index with nothing in it says, as Word has it.
const NO_ENTRIES: &str = "No index entries found.";

/// An entry's text at one of its levels, and what it's sorted by when that's something else (after a `;`).
#[derive(Clone, Debug, PartialEq)]
struct Level {
    runs: Runs,
    sort: Option<String>,
}

impl Level {
    fn text(&self) -> String {
        self.runs.iter().map(|(_, t)| t.as_str()).collect()
    }
}

/// What an `XE` field says.
#[derive(Clone, Debug, Default, PartialEq)]
struct Entry {
    levels: Vec<Level>,
    kind: Option<String>,
    bold: bool,
    italic: bool,
    /// The bookmark with the pages it's on (`\r`).
    range: Option<String>,
    /// What it says instead of a page (`\t`).
    see: Option<Runs>,
    /// How it sounds, to sort it by (`\y`).
    sounds: Option<String>,
}

/// An entry in the text.
struct Found {
    /// Where it is in the body.
    at: Pos,
    entry: Entry,
}

/// One entry of an index, and the ones below it.
struct Line {
    runs: Runs,
    sort: String,
    pages: Vec<Page>,
    see: Vec<Runs>,
    below: Vec<Line>,
}

/// A page number of an entry.
struct Page {
    at: usize,
    says: String,
    bold: bool,
    italic: bool,
}

/// A character of a field's code: whether a backslash made it plain text, and which of its formats it has.
type Char = (char, bool, usize);

/// The characters of a field's code between two places, and the formats of its runs.
fn code(p: &Paragraph, (from, to): (u32, u32)) -> (Vec<Char>, Vec<RunProps>) {
    fn walk(e: &Element, out: &mut (Vec<Char>, Vec<RunProps>)) {
        if e.is(ns::W, "fldSimple") {
            let n = out.1.len();
            out.1.push(RunProps::default());
            out.0.extend(e.attr_ns(ns::W, "instr").unwrap_or_default().chars().map(|c| (c, false, n)));
        } else if e.is(ns::W, "r") {
            let props = e.child(ns::W, "rPr").map(read_run_props).unwrap_or_default();
            // (Its color, size and font are the ones of the text around it.)
            let props = RunProps {
                bold: props.bold,
                italic: props.italic,
                underline: props.underline,
                baseline: props.baseline,
                ..Default::default()
            };
            let n = out.1.iter().position(|p| *p == props).unwrap_or_else(|| {
                out.1.push(props);
                out.1.len() - 1
            });
            for c in e.elements() {
                match c.local.as_str() {
                    "instrText" => out.0.extend(c.text().chars().map(|c| (c, false, n))),
                    "tab" => out.0.push(('\t', false, n)),
                    "noBreakHyphen" => out.0.push(('\u{2011}', false, n)),
                    _ => {}
                }
            }
        } else {
            e.elements().for_each(|c| walk(c, out));
        }
    }
    let mut out = (Vec::new(), Vec::new());
    for (inline, span) in p.content.iter().zip(text::flat(p).spans) {
        if let (Inline::Raw { xml }, true) = (inline, span.0 >= from && span.1 <= to) {
            walk(xml, &mut out);
        }
    }
    out
}

/// The words of a field's code, quoted ones whole.
fn split(code: &[Char]) -> Vec<Vec<Char>> {
    let mut out: Vec<Vec<Char>> = Vec::new();
    let (mut now, mut quote) = (Vec::new(), None);
    let mut code = code.iter().copied().peekable();
    while let Some((c, _, n)) = code.next() {
        match quote {
            Some(open) => match c {
                '\\' if code.peek().is_some_and(|next| matches!(next.0, '"' | '\\' | ':' | ';' | '\u{201c}' | '\u{201d}')) => {
                    now.extend(code.next().map(|(c, ..)| (c, true, n)));
                }
                '"' | '\u{201d}' if c == '"' || open != '"' => {
                    out.push(std::mem::take(&mut now));
                    quote = None;
                }
                _ => now.push((c, false, n)),
            },
            None if c.is_whitespace() || matches!(c, '"' | '\u{201c}' | '\u{201d}') => {
                if !now.is_empty() {
                    out.push(std::mem::take(&mut now));
                }
                quote = Some(c).filter(|c| !c.is_whitespace());
            }
            None => now.push((c, false, n)),
        }
    }
    if !now.is_empty() {
        out.push(now);
    }
    out
}

/// Text of a field's code with its formatting, without the spaces around it.
fn runs(said: &[Char], formats: &[RunProps]) -> Runs {
    let blank = |c: &&Char| c.0.is_whitespace();
    let from = said.iter().take_while(blank).count();
    let to = said.len() - said[from..].iter().rev().take_while(blank).count();
    let mut out: Runs = Vec::new();
    for (c, _, n) in &said[from..to] {
        match out.last_mut() {
            Some((props, text)) if *props == formats[*n] => text.push(*c),
            _ => out.push((formats[*n].clone(), c.to_string())),
        }
    }
    out
}

impl Entry {
    /// What the field at `range` of a paragraph marks. `None` for another kind of field.
    fn read(p: &Paragraph, range: (u32, u32)) -> Option<Entry> {
        let (code, formats) = code(p, range);
        let mut words = split(&code).into_iter();
        let plain = |w: &[Char]| w.iter().map(|c| c.0).collect::<String>();
        if !plain(&words.next()?).eq_ignore_ascii_case("XE") {
            return None;
        }
        let said = words.next()?;
        let mut out = Entry::default();
        for level in said.split(|c| c.0 == ':' && !c.1) {
            let mut parts = level.splitn(2, |c| c.0 == ';' && !c.1);
            let runs = runs(parts.next().unwrap_or_default(), &formats);
            if !runs.is_empty() {
                let sort = parts.next().map(|s| plain(s).trim().to_string()).filter(|s| !s.is_empty());
                out.levels.push(Level { runs, sort });
            }
        }
        while let Some(switch) = words.next() {
            match plain(&switch).to_ascii_lowercase().as_str() {
                "\\b" => out.bold = true,
                "\\i" => out.italic = true,
                "\\f" => out.kind = words.next().map(|w| plain(&w)),
                "\\r" => out.range = words.next().map(|w| plain(&w)),
                "\\y" => out.sounds = words.next().map(|w| plain(&w)),
                "\\t" => out.see = words.next().map(|w| runs(&w, &formats)).filter(|r| !r.is_empty()),
                _ => {}
            }
        }
        (!out.levels.is_empty()).then_some(out)
    }
}

/// Puts an entry in its place among some lines.
fn place(lines: &mut Vec<Line>, entry: &Entry, level: usize, page: Option<Page>) {
    let Some(at) = entry.levels.get(level) else { return };
    let text = at.text();
    let same = lines.iter().position(|l| l.runs.iter().map(|r| r.1.as_str()).collect::<String>() == text);
    let i = same.unwrap_or_else(|| {
        let sort = at.sort.as_ref().or(entry.sounds.as_ref().filter(|_| level == 0)).unwrap_or(&text).clone();
        lines.push(Line { runs: at.runs.clone(), sort, pages: Vec::new(), see: Vec::new(), below: Vec::new() });
        lines.len() - 1
    });
    if level + 1 < entry.levels.len() {
        return place(&mut lines[i].below, entry, level + 1, page);
    }
    if let Some(see) = entry.see.as_ref().filter(|s| !lines[i].see.contains(s)) {
        lines[i].see.push(see.clone());
    }
    if let Some(page) = page.filter(|p| lines[i].pages.iter().all(|q| q.says != p.says)) {
        lines[i].pages.push(page);
    }
}

fn sort(lines: &mut [Line]) {
    lines.sort_by(|a, b| order(&a.sort, &b.sort));
    for line in lines {
        line.pages.sort_by_key(|p| p.at);
        sort(&mut line.below);
    }
}

/// The same runs, with those that look alike as one.
fn joined(runs: &Runs) -> Runs {
    let mut out: Runs = Vec::new();
    for (props, text) in runs {
        match out.last_mut() {
            Some((last, t)) if last == props => t.push_str(text),
            _ => out.push((props.clone(), text.clone())),
        }
    }
    out
}

fn plain(text: &str) -> (RunProps, String) {
    (RunProps::default(), text.into())
}

impl Line {
    /// Its text and page numbers.
    fn says(&self, index: &Index) -> Runs {
        let mut out = self.runs.clone();
        let between = index.between.as_deref().unwrap_or(", ");
        for (i, page) in self.pages.iter().enumerate() {
            out.push(plain(if i == 0 { index.before.as_deref().unwrap_or(", ") } else { between }));
            let on = |b: bool| b.then_some(true);
            out.push((RunProps { bold: on(page.bold), italic: on(page.italic), ..Default::default() }, page.says.clone()));
        }
        for (i, see) in self.see.iter().enumerate() {
            let first = i == 0 && self.pages.is_empty();
            out.push(plain(if first { index.see.as_ref().or(index.before.as_ref()).map_or(". ", String::as_str) } else { between }));
            out.extend(see.iter().cloned());
        }
        out
    }

    /// Its paragraphs, each with its level.
    fn write(&self, index: &Index, level: u8, out: &mut Vec<(u8, Runs)>) {
        let mut says = self.says(index);
        if index.run_in {
            let mut bare = self.pages.is_empty() && self.see.is_empty();
            self.run_in(index, &mut bare, &mut says);
            return out.push((level, says));
        }
        out.push((level, says));
        self.below.iter().for_each(|l| l.write(index, (level + 1).min(9), out));
    }

    /// Adds what's below it to its line.
    fn run_in(&self, index: &Index, bare: &mut bool, says: &mut Runs) {
        for line in &self.below {
            says.push(plain(if std::mem::take(bare) { ": " } else { "; " }));
            says.extend(line.says(index));
            line.run_in(index, bare, says);
        }
    }
}

/// What a paragraph of an index looks like: its style, where its page numbers go, and its text.
type Gist = (String, Option<(String, String)>, Vec<([bool; 3], String)>);

fn gist(p: &Element) -> Gist {
    fn walk(e: &Element, out: &mut Vec<([bool; 3], String)>) {
        if !e.is(ns::W, "r") {
            return e.elements().filter(|c| !c.is(ns::W, "pPr")).for_each(|c| walk(c, out));
        }
        let props = e.child(ns::W, "rPr").map(read_run_props).unwrap_or_default();
        let look = [props.bold == Some(true), props.italic == Some(true), props.underline.is_some()];
        for c in e.elements() {
            let text = match c.local.as_str() {
                "t" => c.text(),
                "tab" => "\t".into(),
                "noBreakHyphen" => "\u{2011}".into(),
                "br" => "\n".into(),
                _ => continue,
            };
            match out.last_mut() {
                Some((last, t)) if *last == look => t.push_str(&text),
                _ => out.push((look, text)),
            }
        }
    }
    let mut says = Vec::new();
    walk(p, &mut says);
    let style = p.path(ns::W, &["pPr", "pStyle"]).and_then(|s| s.attr_ns(ns::W, "val")).unwrap_or_default().to_string();
    let tab = right_tab(p).map(|t| {
        let of = |a: &str| t.attr_ns(ns::W, a).unwrap_or("none").to_string();
        (of("pos"), of("leader"))
    });
    (style, tab, says)
}

/// The tab stop an entry's page number is at.
fn right_tab(p: &Element) -> Option<&Element> {
    p.path(ns::W, &["pPr", "tabs"])?.elements().find(|t| t.attr_ns(ns::W, "val") == Some("right"))
}

fn is_ppr(n: &Node) -> bool {
    matches!(n, Node::Element(e) if e.is(ns::W, "pPr"))
}

fn section_of(p: &Element) -> Option<&Element> {
    p.path(ns::W, &["pPr", "sectPr"])
}

fn without_section(mut p: Element) -> Element {
    if let Some(ppr) = p.child_mut(ns::W, "pPr") {
        ppr.remove_children(ns::W, "sectPr");
    }
    p
}

/// A paragraph with some of its children, and what it's set to.
fn part(p: &Element, range: std::ops::Range<usize>) -> Element {
    let mut out = p.clone();
    let kept = p.children[range].iter().filter(|n| !is_ppr(n));
    out.children = p.children.iter().filter(|n| is_ppr(n)).chain(kept).cloned().collect();
    out
}

impl WordView {
    // ---- entries ----

    /// The entries marked in the document: in the text, in boxes anchored there, and in its notes.
    fn index_entries(&self) -> Vec<Found> {
        let mut out = Vec::new();
        let body = StoryId::Body;
        // `at` is where they are in the body: those in the body's own text without an offset are each at their own.
        let mut add = |path: &Path, at: Option<u32>, p: &Paragraph| {
            for (from, to, _) in fields::silent_fields(p) {
                if let Some(entry) = Entry::read(p, (from, to)) {
                    out.push(Found { at: Pos::new(path.clone(), at.unwrap_or(from)), entry });
                }
            }
        };
        for (path, p, _) in self.body_paras().0 {
            add(&path, None, p);
            for (place, blocks) in self.boxes_of(body, &path, p, "instrText") {
                let at = text::flat(p).spans[place.id.inline].0;
                fields::each_para(&blocks, &mut Vec::new(), &mut |_, q| add(&path, Some(at), q));
            }
        }
        for story in self.stories().filter(|s| matches!(s, StoryId::Note(_))) {
            fields::each_para(self.blocks(story), &mut Vec::new(), &mut |path, p| {
                if let Some(at) = self.body_place(story, path, 0) {
                    add(&at.path, Some(at.offset), p);
                }
            });
        }
        out
    }

    // ---- the index ----

    /// The page a place in the body is on, and its number there.
    fn page_said(&mut self, host: &mut dyn Measurer, at: &Pos) -> Option<(usize, String)> {
        let mark = |path: Path, offset| Bookmark { path, offset, text: None, note: None };
        // (What's in a content control is laid out with it.)
        let places = [mark(at.path.clone(), at.offset), mark(Path::top(*at.path.0.first()?), 0)];
        places.iter().find_map(|m| Some((self.page_at(host, &m.path, m.offset)?, self.page_number_of(host, m)?)))
    }

    /// Where a bookmark in the body starts and ends.
    fn bookmark_ends(&self, name: &str) -> Option<(Pos, Pos)> {
        let paras = self.body_paras().0;
        let (first, last) = self.bookmark_span(name)?;
        let of = |n: usize, local: &str, attr: &str, value: &str| {
            let (path, p, _) = paras.get(n)?;
            let is = |i: &Inline| matches!(i, Inline::Raw { xml } if xml.is(ns::W, local) && xml.attr_ns(ns::W, attr).is_some_and(|v| v.eq_ignore_ascii_case(value)));
            let at = p.content.iter().position(is)?;
            Some((Pos::new(path.clone(), text::flat(p).spans[at].0), at))
        };
        let (from, at) = of(first, "bookmarkStart", "name", name)?;
        let Inline::Raw { xml } = &paras[first].1.content[at] else { return None };
        let to = match mark_end(paras[first].1, at, xml) {
            Some(end) => Pos::new(from.path.clone(), text::flat(paras[first].1).spans[end].0),
            None => of(last, "bookmarkEnd", "id", xml.attr_ns(ns::W, "id")?)?.0,
        };
        Some((from, to))
    }

    /// The paragraphs of an index, each with its level: 0 for the letter over some entries.
    fn index_says(&mut self, host: &mut dyn Measurer, index: &Index) -> Option<Vec<(u8, Runs)>> {
        let within = match &index.within {
            Some(name) => Some(self.bookmark_ends(name)?),
            None => None,
        };
        let mut chapters: Vec<(Path, u32)> = Vec::new();
        if let Some(name) = &index.prefix {
            self.caption_numbers(&mut |path, seq, n| {
                if same_sequence(seq, name) {
                    chapters.push((path.clone(), n));
                }
            });
        }
        let prefix = |at: &Pos| {
            let n = chapters.iter().take_while(|(path, _)| *path <= at.path).last().map_or(0, |(_, n)| *n);
            index.prefix.as_ref().map(|_| format!("{n}{}", index.chapter.as_deref().unwrap_or("-"))).unwrap_or_default()
        };
        let mut lines = Vec::new();
        for Found { entry, at } in self.index_entries() {
            let sort = entry.levels[0].sort.clone().or_else(|| entry.sounds.clone()).unwrap_or_else(|| entry.levels[0].text());
            let inside = within.as_ref().is_none_or(|(from, to)| *from <= at && at <= *to);
            if !inside || !index.has(&entry.kind) || !index.starts(&sort) {
                continue;
            }
            let page = if entry.see.is_some() {
                None
            } else {
                let (from, to) = entry.range.as_ref().and_then(|name| self.bookmark_ends(name)).unwrap_or_else(|| (at.clone(), at));
                let (page, mut says) = self.page_said(host, &from)?;
                says.insert_str(0, &prefix(&from));
                let (end, last) = self.page_said(host, &to)?;
                if end > page {
                    says += &format!("{}{}{last}", index.range.as_deref().unwrap_or("\u{2013}"), prefix(&to));
                }
                Some(Page { at: page, says, bold: entry.bold, italic: entry.italic })
            };
            place(&mut lines, &entry, 0, page);
        }
        sort(&mut lines);
        let mut out = Vec::new();
        let mut letter = None;
        for line in &lines {
            let first = line.sort.chars().next().map(|c| base(c).to_uppercase().to_string());
            if let Some(heading) = index.heading.as_ref().filter(|_| first != letter) {
                // Its first letter stands for the one the entries start with, if that's an A.
                let a = heading.char_indices().find(|(_, c)| c.is_alphabetic()).filter(|(_, c)| matches!(c, 'a' | 'A')).map(|(i, _)| i);
                let says = match a {
                    Some(i) => format!("{}{}{}", &heading[..i], first.as_deref().unwrap_or_default(), &heading[i + 1..]),
                    None => heading.clone(),
                };
                out.push((0, vec![plain(&says)]));
                letter = first;
            }
            line.write(index, 1, &mut out);
        }
        Some(out)
    }

    /// Makes the body's `nth` table again, which is an index. Says whether it changed, or `None` when it can't be
    /// followed.
    pub(super) fn rebuild_index(&mut self, host: &mut dyn Measurer, nth: usize) -> Option<bool> {
        self.layout(host);
        let toc = tables(self.blocks(StoryId::Body)).into_iter().nth(nth)?;
        let index = toc.lists.as_ref()?.index.clone()?;
        let markup = self.table_markup(&toc)?;
        let Span { first, last, begin, start, end } = Span::find(&markup)?;
        let old: Vec<Element> = (first..=last)
            .map(|i| part(&markup[i], if i == first { start } else { 0 }..if i == last { end } else { markup[i].children.len() }))
            .collect();
        let gists: Vec<Gist> = old.iter().map(gist).collect();
        let says = |i: usize| gists[i].2.iter().any(|(_, t)| !t.is_empty());
        let (from, to) = ((0..old.len()).find(|i| says(*i)), (0..old.len()).rev().find(|i| says(*i)));

        let mut lines = self.index_says(host, &index)?;
        // Entries in other files, which an `RD` field names, aren't followed.
        if lines.is_empty() && from.is_some() {
            let names = |(_, p, _): &fields::Placed| {
                fields::silent_fields(p).iter().any(|f| f.2.trim_start().get(..3).is_some_and(|n| n.eq_ignore_ascii_case("RD ")))
            };
            if self.body_paras().0.iter().any(names) {
                return None;
            }
        }
        let bold = RunProps { bold: Some(true), ..Default::default() };
        let nothing = lines.is_empty();
        if nothing {
            lines.push((1, vec![(bold, NO_ENTRIES.into())]));
        }

        // What's around the entries: the paragraph the field starts in, when there's more in that, the breaks of the
        // section with its columns, and the paragraph the field ends in.
        let breaks = |range: std::ops::Range<usize>| range.filter(|i| section_of(&old[*i]).is_some()).collect::<Vec<_>>();
        let (from, to) = match (from, to) {
            (Some(from), Some(to)) => (from, to),
            // (With nothing in it, between the breaks.)
            _ => {
                let all = breaks(0..old.len());
                let from = all.first().filter(|_| all.len() > 1).map_or(1, |i| i + 1);
                (from, from.max(1) - 1)
            }
        };
        if !breaks(from..to).is_empty() {
            return None;
        }
        let blank = |p: &Element| part(p, 0..0);
        let above = markup[first].children[..begin]
            .iter()
            .any(|n| matches!(n, Node::Element(e) if !e.is(ns::W, "pPr") && !e.is(ns::W, "bookmarkStart")));
        let mut opening: Vec<Element> = Vec::new();
        let tail = part(&markup[last], end..markup[last].children.len());
        // (A section that ends where all of it is ends after it.)
        let ends = section_of(&tail).is_some();
        let head = part(&markup[first], 0..start);
        let head = if ends && first == last { without_section(head) } else { head };
        let own = above || !breaks(0..from.min(old.len())).is_empty();
        if own {
            opening.push(head.clone());
            opening.extend(breaks(1..from.min(old.len())).into_iter().map(|i| blank(&old[i])));
        }
        let mut closing: Vec<Element> = breaks(to.max(from.min(1))..old.len())
            .into_iter()
            .filter(|i| *i + first < last && !(own && *i == 0))
            .map(|i| {
                let mut p = blank(&old[i]);
                if i == to {
                    // An entry's paragraph ended the section: one of its own does now.
                    let section = section_of(&old[i]).cloned();
                    p = el("p", &[]).with_child(section.into_iter().fold(el("pPr", &[]), Element::with_child));
                }
                p
            })
            .collect();
        let apart = ends || (old.len() > 1 && to + first < last);
        if apart {
            closing.push(tail.clone());
        }

        let width = self.index_width(&toc, first + from.min(old.len() - 1));
        let leader = gists.get(from).and_then(|g| g.1.as_ref()).map_or("dot", |t| t.1.as_str()).to_string();
        let mut entries: Vec<Element> = Vec::with_capacity(lines.len());
        let mut styles: Vec<Option<String>> = vec![None; 10];
        for (level, runs) in &lines {
            let style = styles[*level as usize].get_or_insert_with(|| match level {
                0 => self.style_named("index heading", "IndexHeading"),
                n => self.style_named(&format!("index {n}"), &format!("Index{n}")),
            });
            let style = (!nothing).then(|| style.clone());
            entries.push(self.index_line(style.as_deref(), *level == 0, (width, &leader), runs));
        }
        let was: Vec<&Gist> =
            gists[from.min(gists.len())..(to + 1).max(from).min(gists.len())].iter().filter(|g| !g.2.is_empty()).collect();
        if entries.iter().map(gist).collect::<Vec<_>>().iter().eq(was) {
            return Some(false);
        }
        if !own {
            let at = entries[0].children.iter().take_while(|n| is_ppr(n)).count();
            entries[0].children.splice(at..at, head.children.into_iter().filter(|n| !is_ppr(n)));
        }
        if !apart {
            let to = if let Some(p) = closing.last_mut() { p } else { entries.last_mut()? };
            to.children.extend(tail.children.into_iter().filter(|n| !is_ppr(n)));
        }
        let mut markup = markup;
        markup.splice(first..=last, opening.into_iter().chain(entries).chain(closing));
        self.put_table(&toc, markup);
        Some(true)
    }

    /// How wide an index's entries are, in twips: its column, at one of its paragraphs.
    fn index_width(&self, toc: &Toc, block: usize) -> i64 {
        let whole = self.table_width(toc);
        if !toc.container.is_empty() {
            return whole;
        }
        let at = (toc.first + block).min(toc.last) as u32;
        let section = self.sections.iter().find(|s| (s.first..=s.last).contains(&at));
        section.and_then(|s| s.section.column_boxes().first().map(|c| c.1.twips())).unwrap_or(whole)
    }

    fn index_line(&self, style: Option<&str>, heading: bool, (width, leader): (i64, &str), says: &Runs) -> Element {
        let theme = self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office);
        let mut ppr = el("pPr", &[]);
        if let Some(style) = style {
            ppr.push(el("pStyle", &[("val", style)]));
            if heading {
                ppr.push(el("keepNext", &[]));
            }
            let mut tab = el("tab", &[("val", "right")]);
            if leader != "none" {
                tab = tab.with_attr(ns::W, "leader", leader);
            }
            ppr.push(el("tabs", &[]).with_child(tab.with_attr(ns::W, "pos", (width - 10).to_string())));
        }
        ppr.push(el("rPr", &[]).with_child(el("noProof", &[])));
        let mut runs = Vec::new();
        for (props, text) in &joined(says) {
            let mut rpr = el("rPr", &[]);
            patch_run_props(props, &mut rpr, &theme);
            rpr.place(el("noProof", &[]), RPR);
            super::toc::says(&rpr, text, &mut runs);
        }
        runs.into_iter().fold(el("p", &[]).with_child(ppr), Element::with_child)
    }
}
