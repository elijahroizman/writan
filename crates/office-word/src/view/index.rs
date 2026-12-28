//! Indexes: entries marked in the text (`XE` fields), and the index made of them (an `INDEX` field).
//!
//! toc.rs finds an index among the tables of contents and updates it with them. It has no fields for its page
//! numbers, so it's made again until they settle. How it's put together follows what Word 365 makes of docx4j's
//! test file for it (`phase3-probe-r1-word365.docx`).

use std::cmp::Ordering;

use office_core::formats::docx::{patch_run_props, read_run_props, RPR};
use office_core::model::{Block, Inline, Paragraph, RunProps};
use office_core::xml::{ns, Element, Node};
use office_engine::measure::Measurer;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::fields::{self, mark_end, same_sequence, Bookmark, FieldsUpdated, Spot};
use super::section_edit::ends_section;
use super::toc::{el, shown_at, tables, words, Runs, Span, Toc};
use super::{StoryId, WordView};
use crate::sections::Section;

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

    fn instruction(&self) -> String {
        let mut out = String::from(" INDEX ");
        let columns = self.columns.map(|n| n.to_string());
        let switches = [
            ("b", &self.within),
            ("e", &self.before),
            ("f", &self.kind),
            ("g", &self.range),
            ("h", &self.heading),
            ("k", &self.see),
            ("l", &self.between),
            ("p", &self.letters),
            ("s", &self.prefix),
            ("d", &self.chapter),
            ("c", &columns),
            ("z", &self.language),
        ];
        for (switch, value) in switches {
            if let Some(value) = value {
                out.push_str(&format!("\\{switch} \"{value}\" "));
            }
        }
        out.push_str(if self.run_in { "\\r " } else { "" });
        out.push_str(if self.sounds { "\\y " } else { "" });
        out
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

/// How a person sets an index, for the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IndexLook {
    pub columns: u32,
    pub run_in: bool,
    /// Page numbers at the right, after what `leader` says.
    pub right: bool,
    pub leader: String,
    /// The letter over its entries.
    pub headings: bool,
}

impl Default for IndexLook {
    fn default() -> Self {
        IndexLook { columns: 2, run_in: false, right: false, leader: "dot".into(), headings: false }
    }
}

/// The most columns an index has.
const MAX_COLUMNS: u32 = 4;

const LEADERS: [&str; 4] = ["none", "dot", "hyphen", "underscore"];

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

/// An entry's text for the app, level by level, as it asks for it to be marked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EntryDraft {
    pub levels: Vec<String>,
    pub see: Option<String>,
    pub range: Option<String>,
    pub bold: bool,
    pub italic: bool,
}

/// Which entry a change is to: how many come before it, and its text, in case that's no longer so.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntryAt {
    pub nth: usize,
    pub levels: Vec<String>,
}

/// An entry in the text.
struct Found {
    story: StoryId,
    spot: Spot,
    /// Its field there.
    range: (u32, u32),
    /// Where that is in the body.
    at: Pos,
    /// It's in a content control, which keeps its own markup.
    fixed: bool,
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

    /// Its field's code, piece by piece.
    fn code(&self) -> Runs {
        let safe = |s: &str, also: &[char]| {
            s.chars().fold(String::new(), |mut out, c| {
                if matches!(c, '"' | '\\') || also.contains(&c) {
                    out.push('\\');
                }
                out.push(c);
                out
            })
        };
        let none = RunProps::default;
        let mut out: Runs = vec![(none(), " XE \"".into())];
        for (i, level) in self.levels.iter().enumerate() {
            if i > 0 {
                out.push((none(), ":".into()));
            }
            out.extend(level.runs.iter().map(|(props, text)| (props.clone(), safe(text, &[':', ';']))));
            out.extend(level.sort.iter().map(|s| (none(), format!(";{}", safe(s, &[':', ';'])))));
        }
        out.push((none(), "\" ".into()));
        for (switch, value) in [("f", &self.kind), ("y", &self.sounds)] {
            out.extend(value.iter().map(|v| (none(), format!("\\{switch} \"{}\" ", safe(v, &[])))));
        }
        out.extend(self.range.iter().map(|name| (none(), format!("\\r {name} "))));
        if let Some(see) = &self.see {
            out.push((none(), "\\t \"".into()));
            out.extend(see.iter().map(|(props, text)| (props.clone(), safe(text, &[]))));
            out.push((none(), "\" ".into()));
        }
        out.push((none(), format!("{}{}", if self.bold { "\\b " } else { "" }, if self.italic { "\\i " } else { "" })));
        out
    }

    /// The entry `draft` says, with what `old` has that it doesn't: what it's sorted by, and its formatting.
    fn from_draft(draft: &EntryDraft, old: Option<&Entry>) -> Option<Entry> {
        let mut levels = Vec::new();
        for text in draft.levels.iter().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()) {
            let same = old.and_then(|e| e.levels.get(levels.len())).filter(|l| l.text() == text);
            levels.push(same.cloned().unwrap_or_else(|| Level { runs: vec![(RunProps::default(), text)], sort: None }));
        }
        let see = draft.see.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|see| {
            let old = old.and_then(|e| e.see.clone()).filter(|s| s.iter().map(|r| r.1.as_str()).collect::<String>() == see);
            old.unwrap_or_else(|| {
                // Word's own "See" is in italics.
                let word = ["See also ", "See "].into_iter().find(|w| see.starts_with(w)).unwrap_or_default();
                let mut out = vec![(RunProps { italic: Some(true), ..Default::default() }, word.trim_end().to_string())];
                out.push((RunProps::default(), see[word.trim_end().len()..].to_string()));
                out.retain(|(_, text)| !text.is_empty());
                out
            })
        });
        let plain = |s: &String| !s.is_empty() && !s.contains(['"', '\\', ' ']);
        (!levels.is_empty()).then(|| Entry {
            levels,
            see,
            range: draft.range.clone().filter(plain),
            bold: draft.bold,
            italic: draft.italic,
            kind: old.and_then(|e| e.kind.clone()),
            sounds: old.and_then(|e| e.sounds.clone()),
        })
    }

    fn draft(&self) -> EntryDraft {
        EntryDraft {
            levels: self.levels.iter().map(Level::text).collect(),
            see: self.see.as_ref().map(|s| s.iter().map(|r| r.1.as_str()).collect()),
            range: self.range.clone(),
            bold: self.bold,
            italic: self.italic,
        }
    }
}

/// Letters with an accent, by the one they're sorted as, in Latin alphabets.
const ACCENTS: [(char, &str); 22] = [
    ('a', "àáâãäåāăąǎæ"),
    ('c', "çćĉċč"),
    ('d', "ďđð"),
    ('e', "èéêëēĕėęě"),
    ('g', "ĝğġģ"),
    ('h', "ĥħ"),
    ('i', "ìíîïĩīĭįı"),
    ('j', "ĵ"),
    ('k', "ķ"),
    ('l', "ĺļľŀł"),
    ('n', "ñńņňŉŋ"),
    ('o', "òóôõöøōŏőœ"),
    ('r', "ŕŗř"),
    ('s', "śŝşšșß"),
    ('t', "ţťŧțþ"),
    ('u', "ùúûüũūŭůűų"),
    ('w', "ŵ"),
    ('y', "ýÿŷ"),
    ('z', "źżž"),
    ('ε', "έ"),
    ('ο', "ό"),
    ('и', "й"),
];

/// A letter without its accent, in lower case.
fn base(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    if c.is_ascii() {
        return c;
    }
    ACCENTS.iter().find(|(_, all)| all.contains(c)).map_or(c, |(base, _)| *base)
}

/// The order of an index: signs, then numbers, then letters, whatever their accents and case. Those tell apart
/// what's the same otherwise, as hyphens and apostrophes do, and small letters come first.
fn order(a: &str, b: &str) -> Ordering {
    let key = |s: &str| {
        let kept = s.chars().filter(|c| !matches!(c, '-' | '\'' | '\u{2019}' | '\u{2011}' | '\u{ad}'));
        kept.map(|c| (if c.is_alphabetic() { 2 } else { u8::from(c.is_numeric()) }, base(c))).collect::<Vec<_>>()
    };
    let lower = |s: &str| s.to_lowercase();
    let case = |s: &str| s.chars().map(char::is_uppercase).collect::<Vec<_>>();
    key(a).cmp(&key(b)).then_with(|| lower(a).cmp(&lower(b))).then_with(|| case(a).cmp(&case(b)))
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

/// Which of a new index's paragraphs is an entry, that the index's own take the place of.
const ENTRY: usize = 1;

/// The three paragraphs a new index starts as: the field's start and code, an entry, and the field's end.
fn skeleton(first: Element, last: Element, leader: &str) -> Vec<Element> {
    let tabs = el("tabs", &[]).with_child(el("tab", &[("val", "right"), ("leader", leader), ("pos", "0")]));
    let entry = el("p", &[]).with_child(el("pPr", &[]).with_child(tabs));
    vec![first, entry.with_child(el("r", &[]).with_child(words("t", "0"))), last]
}

/// A run with the code of an index, its tab as Word has it.
pub(super) fn code_run(instr: &str) -> Element {
    let mut run = el("r", &[]);
    for (i, part) in instr.split('\t').enumerate() {
        if i > 0 {
            run.push(el("tab", &[]));
        }
        run.push(words("instrText", part));
    }
    run
}

impl WordView {
    // ---- entries ----

    /// The entries marked in the document: in the text, in boxes anchored there, and in its notes.
    fn index_entries(&self) -> Vec<Found> {
        let mut out = Vec::new();
        let body = StoryId::Body;
        let mut add = |story: StoryId, spot: Spot, at: Pos, fixed: bool, p: &Paragraph| {
            for (from, to, _) in fields::silent_fields(p) {
                if let Some(entry) = Entry::read(p, (from, to)) {
                    let at = if story == body && spot.boxed.is_none() { Pos::new(at.path.clone(), from) } else { at.clone() };
                    out.push(Found { story, spot: spot.clone(), range: (from, to), at, fixed, entry });
                }
            }
        };
        for (path, p, raw) in self.body_paras().0 {
            add(body, Spot { boxed: None, path: path.clone() }, Pos::new(path.clone(), 0), raw, p);
            for (place, blocks) in self.boxes_of(body, &path, p, "instrText") {
                let at = text::flat(p).spans[place.id.inline].0;
                fields::each_para(&blocks, &mut Vec::new(), &mut |inside, q| {
                    add(body, Spot { boxed: Some(place.clone()), path: inside.clone() }, Pos::new(path.clone(), at), raw, q);
                });
            }
        }
        for story in self.stories().filter(|s| matches!(s, StoryId::Note(_))) {
            fields::each_para(self.blocks(story), &mut Vec::new(), &mut |path, p| {
                if let Some(at) = self.body_place(story, path, 0) {
                    add(story, Spot { boxed: None, path: path.clone() }, at, false, p);
                }
            });
        }
        out
    }

    /// The entries that can be changed, for the app.
    pub(super) fn entries_said(&self) -> Vec<EntryDraft> {
        self.index_entries().iter().filter(|e| !e.fixed).map(|e| e.entry.draft()).collect()
    }

    /// Which of those the caret is at.
    pub(super) fn entry_here(&self) -> Option<usize> {
        let (from, to) = self.sel.ordered();
        let boxed = match self.story {
            StoryId::Box(n) => Some(self.box_places.get(n as usize)?.clone()),
            _ => None,
        };
        let here = |e: &Found| {
            let there = if boxed.is_some() { e.spot.boxed == boxed } else { e.story == self.story && e.spot.boxed.is_none() };
            there && e.spot.path == from.path && from.path == to.path && e.range.0 <= to.offset && from.offset <= e.range.1
        };
        self.index_entries().iter().filter(|e| !e.fixed).position(here)
    }

    fn entry_inlines(&self, entry: &Entry) -> Vec<Inline> {
        let code = entry.code();
        // A tracked one goes in whole, as someone's insertion holds it.
        if self.tracking() {
            let instr: String = code.iter().map(|(_, t)| t.as_str()).collect();
            return vec![Inline::Raw { xml: el("fldSimple", &[("instr", &instr)]) }];
        }
        let theme = self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office);
        let run = |props: &RunProps, child: Element| {
            let mut run = el("r", &[]);
            if !props.is_empty() {
                let mut rpr = el("rPr", &[]);
                patch_run_props(props, &mut rpr, &theme);
                run.push(rpr);
            }
            Inline::Raw { xml: run.with_child(child) }
        };
        let mark = |kind: &str| run(&RunProps::default(), el("fldChar", &[("fldCharType", kind)]));
        let mut out = vec![mark("begin")];
        out.extend(joined(&code).iter().map(|(props, text)| run(props, words("instrText", text))));
        out.push(mark("end"));
        out
    }

    /// Marks what's selected, or the caret's place. With `all`, the first place in each paragraph with that text.
    pub(super) fn add_entry(&mut self, draft: &EntryDraft, all: bool) -> Option<()> {
        if matches!(self.story, StoryId::Story(_)) {
            return None;
        }
        let entry = Entry::from_draft(draft, None)?;
        let inlines = self.entry_inlines(&entry);
        let mut kept = (self.story, self.sel.clone());
        let selected = self.selected_words();
        if !all {
            let at = self.sel.end().clone();
            self.swap(&at.path, (at.offset, at.offset), inlines);
            // What's selected stays so, and a caret goes after the mark.
            if !kept.1.is_collapsed() {
                self.sel = kept.1;
            }
            return Some(());
        }
        let wanted = Some(selected).filter(|s| !s.is_empty()).unwrap_or_else(|| entry.levels[0].text());
        let made = tables(self.blocks(StoryId::Body));
        let mut places = Vec::new();
        for (path, p, raw) in self.body_paras().0 {
            if raw || made.iter().any(|t| t.has(&path)) {
                continue;
            }
            let said = text::flat(p).text;
            let ends = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            let whole = |i: &usize| ends(said[..*i].chars().next_back()) && ends(said[i + wanted.len()..].chars().next());
            let Some(at) = said.match_indices(wanted.as_str()).map(|(i, _)| i).find(whole) else { continue };
            // One that's marked so already isn't again.
            let marked = fields::silent_fields(p).into_iter().any(|(a, b, _)| Entry::read(p, (a, b)).as_ref() == Some(&entry));
            if !marked {
                places.push((path, (at + wanted.len()) as u32));
            }
        }
        let done = (!places.is_empty()).then_some(());
        self.story = StoryId::Body;
        for (path, at) in places.into_iter().rev() {
            for s in self.swap(&path, (at, at), inlines.clone()) {
                if kept.0 == StoryId::Body {
                    super::collab::map_pos(&mut kept.1.anchor, &s);
                    super::collab::map_pos(&mut kept.1.focus, &s);
                }
            }
        }
        self.go_back(kept);
        done
    }

    /// The text that's selected, in one paragraph.
    pub(super) fn selected_words(&self) -> String {
        let (from, to) = self.sel.ordered();
        let p = pos::para(self.blocks(self.story), &from.path).filter(|_| from.path == to.path);
        let said = p.map(|p| text::flat(p).text).unwrap_or_default();
        let said = said.get(from.offset as usize..to.offset as usize).unwrap_or_default();
        said.replace(text::OBJECT, "").trim().to_string()
    }

    /// Changes an entry to what `draft` says, or takes it out.
    pub(super) fn change_entry(&mut self, at: &EntryAt, draft: Option<&EntryDraft>) -> Option<()> {
        let mut all: Vec<Found> = self.index_entries().into_iter().filter(|e| !e.fixed).collect();
        let is = |e: &Found| e.entry.levels.iter().map(Level::text).eq(at.levels.iter().cloned());
        let nth = if all.get(at.nth).is_some_and(is) { at.nth } else { all.iter().position(is)? };
        let found = all.swap_remove(nth);
        let new = match draft {
            Some(draft) => {
                let entry = Entry::from_draft(draft, Some(&found.entry))?;
                if entry == found.entry {
                    return Some(());
                }
                self.entry_inlines(&entry)
            }
            None => Vec::new(),
        };
        let mut kept = (self.story, self.sel.clone());
        if found.spot.boxed.is_some() {
            self.go_in(&found.spot).then_some(())?;
        } else {
            self.story = found.story;
        }
        let story = self.story;
        for s in self.swap(&found.spot.path, found.range, new) {
            if kept.0 == story {
                super::collab::map_pos(&mut kept.1.anchor, &s);
                super::collab::map_pos(&mut kept.1.focus, &s);
            }
        }
        self.go_back(kept);
        Some(())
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
        for Found { entry, at, .. } in self.index_entries() {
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

    /// Which of the body's tables is the index the caret is in.
    pub(super) fn index_here(&self) -> Option<usize> {
        let all = tables(self.blocks(StoryId::Body));
        let at = &self.sel.focus.path;
        let nth = shown_at(&all, *at.0.first()? as usize).filter(|_| self.story == StoryId::Body)?;
        (all[nth].has(at) && all[nth].lists.as_ref()?.index.is_some()).then_some(nth)
    }

    /// How the index the caret is in is set, and the block it's in.
    pub(super) fn index_look(&self) -> Option<(IndexLook, usize)> {
        let toc = tables(self.blocks(StoryId::Body)).swap_remove(self.index_here()?);
        let index = toc.lists.as_ref()?.index.as_ref()?;
        let leader =
            self.table_markup(&toc)?.iter().find_map(|p| Some(right_tab(p)?.attr_ns(ns::W, "leader").unwrap_or("none").to_string()));
        let look = IndexLook {
            columns: index.columns.unwrap_or(1).clamp(1, MAX_COLUMNS),
            run_in: index.run_in,
            right: index.before.as_ref().is_some_and(|b| b.contains('\t')),
            leader: leader.filter(|l| LEADERS.contains(&l.as_str())).unwrap_or_else(|| "dot".into()),
            headings: index.heading.as_ref().is_some_and(|h| !h.trim().is_empty()),
        };
        Some((look, toc.block()))
    }

    /// Puts an index in at the caret, or with `change`, sets the one the caret is in.
    pub(super) fn save_index(&mut self, host: &mut dyn Measurer, look: &IndexLook, change: bool) -> Option<()> {
        if self.story != StoryId::Body {
            return None;
        }
        let columns = look.columns.clamp(1, MAX_COLUMNS);
        let leader = LEADERS.iter().find(|l| **l == look.leader).copied().unwrap_or("dot");
        let set = |mut index: Index| {
            index.columns = (columns > 1).then_some(columns);
            index.run_in = look.run_in;
            let right = index.before.as_ref().is_some_and(|b| b.contains('\t'));
            if right != look.right {
                index.before = look.right.then(|| "\t".to_string());
            }
            match (&index.heading, look.headings) {
                (Some(h), true) if !h.trim().is_empty() => {}
                (Some(h), false) if h.trim().is_empty() => {}
                (_, on) => index.heading = on.then(|| "A".to_string()),
            }
            index
        };
        let mark = |kind: &str| el("r", &[]).with_child(el("fldChar", &[("fldCharType", kind)]));
        let start =
            |p: Element, index: &Index| p.with_child(mark("begin")).with_child(code_run(&index.instruction())).with_child(mark("separate"));
        if !change {
            let index = set(Index::default());
            let markup = skeleton(start(el("p", &[]), &index), el("p", &[]).with_child(mark("end")), leader);
            let holder = markup.into_iter().fold(Element::new(ns::W, "body"), Element::with_child);
            let mut blocks = self.read_markup(&holder)?;
            self.put_contents(host, &mut blocks, ENTRY as u32, |view, at| view.index_columns(at, columns));
            return Some(());
        }
        let nth = self.index_here()?;
        let toc = |view: &Self| tables(view.blocks(StoryId::Body)).into_iter().nth(nth);
        let now = toc(self)?;
        let index = set(now.lists.as_ref()?.index.clone()?);
        let plain = now.container.is_empty() && !now.boxed();
        Span::find(&self.table_markup(&now)?)?;
        self.start_tables(host);
        // It's made again from the start, its section too.
        let ends: Vec<usize> =
            (now.first..now.last).filter(|i| plain && self.blocks(StoryId::Body).get(*i).and_then(ends_section).is_some()).collect();
        for at in ends.into_iter().rev() {
            self.clear_break(at);
        }
        let done = toc(self).and_then(|now| {
            let mut markup = self.table_markup(&now)?;
            let Span { first, last, begin, end, .. } = Span::find(&markup)?;
            let head = part(&markup[first], 0..begin);
            let head = start(if first == last { without_section(head) } else { head }, &index);
            let tail = markup[last].clone();
            markup.splice(first..=last, skeleton(head, part(&tail, end..tail.children.len()), leader));
            self.put_table(&now, markup);
            if plain {
                self.index_columns(now.first + first, columns);
            }
            let at = Pos::new(now.path(if now.boxed() { now.first } else { now.first + first + ENTRY }), 0);
            self.sel = self.clamp(Selection::caret(at));
            self.layout(host);
            self.update_tables(host, Some(now.block()), false, &mut FieldsUpdated::default());
            Some(())
        });
        self.tables_done();
        done
    }

    /// Gives a new index, whose first paragraph is the body's block `at`, a section of its own with some columns.
    fn index_columns(&mut self, at: usize, columns: u32) {
        if columns < 2 {
            return;
        }
        self.hold_break(at, "continuous");
        let end = at + ENTRY + 1;
        let s =
            office_engine::edit::replace(self.blocks_mut(StoryId::Body), &[], end as u32, 0, vec![Block::Paragraph(Paragraph::default())]);
        self.record(vec![s], None, None);
        self.hold_break(end, "continuous");
        let mut to = self.settings_at(Some(end));
        let mut section = Section::parse(&to);
        (section.columns, section.column_line) = (columns, false);
        section.column_widths.clear();
        section.patch(&mut to);
        let step = self.section_step(Some(end), to);
        self.record_steps(step.into_iter().collect());
    }
}
