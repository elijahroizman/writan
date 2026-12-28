//! Editing a model paragraph by offsets into its flat text: what layout and positions use.
//!
//! The flat text is the paragraph's runs' text, with one character for each object: U+FFFC for
//! a picture or raw markup (a field, a bookmark), U+000C for a page break, U+000B for a column
//! break. So every object can be selected and deleted like a character.

use office_core::model::{BreakKind, Inline, Paragraph, Run, RunProps};

pub const OBJECT: char = '\u{FFFC}';
pub const PAGE_BREAK: char = '\u{C}';
pub const COLUMN_BREAK: char = '\u{B}';
/// Where a word can be broken, with a hyphen that shows only then.
pub const SOFT_HYPHEN: char = '\u{AD}';

/// The paragraph's flat text, and where each inline sits in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flat {
    pub text: String,
    pub spans: Vec<(u32, u32)>,
}

pub fn flat(p: &Paragraph) -> Flat {
    let mut text = String::new();
    let mut spans = Vec::with_capacity(p.content.len());
    for inline in &p.content {
        let start = text.len() as u32;
        match inline {
            Inline::Text(r) => text.push_str(&r.text),
            Inline::Break { kind: BreakKind::Page, .. } => text.push(PAGE_BREAK),
            Inline::Break { kind: BreakKind::Column, .. } => text.push(COLUMN_BREAK),
            Inline::Image(_) | Inline::Raw { .. } => text.push(OBJECT),
        }
        spans.push((start, text.len() as u32));
    }
    Flat { text, spans }
}

/// Length of an inline in flat text.
pub fn inline_len(inline: &Inline) -> u32 {
    match inline {
        Inline::Text(r) => r.text.len() as u32,
        Inline::Break { .. } => 1,
        Inline::Image(_) | Inline::Raw { .. } => OBJECT.len_utf8() as u32,
    }
}

pub fn len(p: &Paragraph) -> u32 {
    p.content.iter().map(inline_len).sum()
}

/// Splits the run that `offset` falls inside, so an inline starts there, and returns its index
/// (the content's length if `offset` is the end). An offset inside an object counts as before it.
pub fn boundary(p: &mut Paragraph, offset: u32) -> usize {
    let mut at = 0;
    for i in 0..p.content.len() {
        let n = inline_len(&p.content[i]);
        if offset <= at {
            return i;
        }
        if offset < at + n {
            if let Inline::Text(run) = &mut p.content[i] {
                let mut cut = (offset - at) as usize;
                while !run.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                // Inside the run's first character: the run starts here, so don't leave an
                // empty run before it.
                if cut == 0 {
                    return i;
                }
                let tail = run.text.split_off(cut);
                let second = Run {
                    text: tail,
                    props: run.props.clone(),
                    link: run.link.clone(),
                    tracked: run.tracked.clone(),
                    origin: run.origin.clone(),
                };
                p.content.insert(i + 1, Inline::Text(second));
                return i + 1;
            }
            return i;
        }
        at += n;
    }
    p.content.len()
}

/// The run at `offset`: the one the text before it is in, or the text after it at the paragraph's
/// start.
pub fn run_at(p: &Paragraph, offset: u32) -> Option<&Run> {
    let mut at = 0;
    let mut before: Option<&Run> = None;
    let mut after: Option<&Run> = None;
    for inline in &p.content {
        let n = inline_len(inline);
        if let Inline::Text(r) = inline {
            if at < offset && (offset <= at + n) {
                before = Some(r);
            }
            if after.is_none() && at >= offset {
                after = Some(r);
            }
        }
        at += n;
    }
    before.or(after)
}

/// The run formatting at `offset`: of the text before it, or after it at the paragraph's start,
/// or the paragraph mark's in an empty paragraph. What typing there starts with.
pub fn props_at(p: &Paragraph, offset: u32) -> RunProps {
    run_at(p, offset).map(|r| r.props.clone()).or_else(|| p.mark.as_deref().cloned()).unwrap_or_default()
}

/// The link on the text before `offset`, if text typed there should join it: only inside a
/// link, not at its end (typing after a link isn't part of it).
fn link_inside(p: &Paragraph, offset: u32) -> Option<Box<office_core::model::Link>> {
    let mut at = 0;
    for inline in &p.content {
        let n = inline_len(inline);
        if let Inline::Text(r) = inline {
            if at < offset && offset < at + n {
                return r.link.clone();
            }
        }
        at += n;
    }
    None
}

/// The formatting text typed at `offset` takes: the text before it's, except right after a link,
/// where it's the text's before the link (typing after a link isn't part of it and shouldn't
/// look like it either).
pub fn typing_props(p: &Paragraph, offset: u32) -> RunProps {
    let mut at = 0;
    let mut last_plain: Option<&Run> = None;
    let mut before: Option<&Run> = None;
    for inline in &p.content {
        let n = inline_len(inline);
        if at >= offset {
            break;
        }
        if let Inline::Text(r) = inline {
            if at + n >= offset {
                before = Some(r);
            }
            if r.link.is_none() && at + n <= offset {
                last_plain = Some(r);
            }
        }
        at += n;
    }
    match before {
        Some(r) if r.link.is_some() && at == offset => match last_plain {
            Some(plain) => plain.props.clone(),
            None => {
                let mut props = r.props.clone();
                props.color = None;
                props.underline = None;
                if props.style.as_deref() == Some("Hyperlink") {
                    props.style = None;
                }
                props
            }
        },
        _ => props_at(p, offset),
    }
}

/// Inserts `text` at `offset`. With `props`, the new text has that formatting; without, the
/// formatting typing there gets (see [`typing_props`]).
pub fn insert_text(p: &mut Paragraph, offset: u32, text: &str, props: Option<&RunProps>) {
    if text.is_empty() {
        return;
    }
    let props = props.cloned().unwrap_or_else(|| typing_props(p, offset));
    let link = link_inside(p, offset);
    // Extend the run the text lands in or at the end of, when it looks the same.
    let mut at = 0;
    for i in 0..p.content.len() {
        let n = inline_len(&p.content[i]);
        if let Inline::Text(run) = &mut p.content[i] {
            // Text in a tracked change is left alone: new text gets its own run, and the Word
            // layer marks it as tracking says.
            let joins = run.props == props && run.link == link && run.tracked.is_empty();
            if at <= offset && offset <= at + n && joins && (offset < at + n || link.is_none()) {
                let mut cut = (offset - at) as usize;
                while !run.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                run.text.insert_str(cut, text);
                return;
            }
        }
        at += n;
        if at > offset {
            break;
        }
    }
    let i = boundary(p, offset);
    p.content.insert(i, Inline::Text(Run { text: text.to_string(), props, link, ..Default::default() }));
}

/// Inserts an object (a picture, a break) at `offset`.
pub fn insert_inline(p: &mut Paragraph, offset: u32, inline: Inline) {
    let i = boundary(p, offset);
    p.content.insert(i, inline);
}

/// Removes the text and objects between two offsets.
pub fn delete(p: &mut Paragraph, from: u32, to: u32) {
    if to <= from {
        return;
    }
    let a = boundary(p, from);
    let b = boundary(p, to);
    p.content.drain(a..b);
    tidy(p, a);
}

/// Joins the runs either side of inline `at` if they look the same and came from the same
/// markup, and drops empty runs there.
fn tidy(p: &mut Paragraph, at: usize) {
    let lo = at.saturating_sub(1);
    let mut i = lo;
    while i + 1 < p.content.len() && i <= at {
        let join = match (&p.content[i], &p.content[i + 1]) {
            (Inline::Text(a), Inline::Text(b)) => {
                a.props == b.props && a.link == b.link && a.tracked == b.tracked && a.origin.id() == b.origin.id()
            }
            _ => false,
        };
        if join {
            let Inline::Text(b) = p.content.remove(i + 1) else { unreachable!() };
            if let Inline::Text(a) = &mut p.content[i] {
                a.text.push_str(&b.text);
            }
        } else {
            i += 1;
        }
    }
    p.content.retain(|x| !matches!(x, Inline::Text(r) if r.text.is_empty()));
}

/// The content between two offsets, as inlines.
pub fn slice(p: &Paragraph, from: u32, to: u32) -> Vec<Inline> {
    let mut copy = Paragraph { content: p.content.clone(), ..Default::default() };
    let b = boundary(&mut copy, to);
    copy.content.truncate(b);
    let a = boundary(&mut copy, from);
    copy.content.drain(..a);
    copy.content
}

/// Splits a paragraph at `offset`. The second half keeps the paragraph's properties and a new
/// origin, so it's written as a paragraph of its own; its mark takes the formatting at the cut.
pub fn split(p: &Paragraph, offset: u32) -> (Paragraph, Paragraph) {
    let mut first = p.clone();
    let i = boundary(&mut first, offset);
    let tail: Vec<Inline> = first.content.drain(i..).collect();
    let at_cut = props_at(p, offset);
    let second = Paragraph {
        props: p.props.clone(),
        content: tail,
        mark: (!at_cut.is_empty()).then(|| Box::new(at_cut)).or_else(|| p.mark.clone()),
        ..Default::default()
    };
    (first, second)
}

/// Appends `b`'s content to `a`, as deleting the break between two paragraphs does.
pub fn join(a: &mut Paragraph, b: Paragraph) {
    let at = a.content.len();
    if a.content.is_empty() && b.content.is_empty() {
        return;
    }
    a.content.extend(b.content);
    tidy(a, at);
}

/// Changes the formatting of the runs between two offsets. Objects are left alone. With an
/// empty range, the paragraph's mark changes, which is what an empty paragraph shows.
pub fn format(p: &mut Paragraph, from: u32, to: u32, f: &dyn Fn(&mut RunProps)) {
    if from >= to {
        if p.content.is_empty() || from == len(p) {
            let mut mark = p.mark.clone().unwrap_or_default();
            f(&mut mark);
            p.mark = Some(mark);
        }
        return;
    }
    let a = boundary(p, from);
    let b = boundary(p, to);
    for inline in &mut p.content[a..b] {
        if let Inline::Text(r) = inline {
            f(&mut r.props);
        }
    }
    if b == p.content.len() {
        let mut mark = p.mark.clone().unwrap_or_default();
        f(&mut mark);
        p.mark = Some(mark);
    }
    tidy(p, b);
    tidy(p, a);
}

/// Changes the runs between two offsets.
pub fn change_runs(p: &mut Paragraph, from: u32, to: u32, f: &dyn Fn(&mut Run)) {
    let a = boundary(p, from);
    let b = boundary(p, to);
    for inline in &mut p.content[a..b] {
        if let Inline::Text(r) = inline {
            f(r);
        }
    }
    tidy(p, b);
    tidy(p, a);
}

/// Sets or removes the link on the text between two offsets.
pub fn set_link(p: &mut Paragraph, from: u32, to: u32, link: Option<office_core::model::Link>) {
    let link = link.map(Box::new);
    change_runs(p, from, to, &|r| r.link = link.clone());
}

/// The inline at `offset` and the offset it starts at.
pub fn inline_at(p: &Paragraph, offset: u32) -> Option<(usize, u32)> {
    let mut at = 0;
    for (i, inline) in p.content.iter().enumerate() {
        let n = inline_len(inline);
        if offset < at + n {
            return Some((i, at));
        }
        at += n;
    }
    None
}

fn fold_char(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase().map(|lc| if lc == 'ς' { 'σ' } else { lc })
}

fn lower_with_map(text: &str) -> (String, Vec<Option<usize>>) {
    let mut lower = String::with_capacity(text.len());
    let mut source: Vec<Option<usize>> = Vec::with_capacity(text.len() + 1);
    for (i, c) in text.char_indices() {
        let at = lower.len();
        lower.extend(fold_char(c));
        source.push(Some(i));
        source.resize(lower.len(), None);
        debug_assert!(lower.len() > at);
    }
    source.push(Some(text.len()));
    (lower, source)
}

/// Whether `text` contains a case-insensitive occurrence of `query` on whole character boundaries,
/// using the same matcher as [`replace_ci`] (including folding Greek final sigma `ς` with `σ`).
pub fn contains_ci(text: &str, query: &str) -> bool {
    Needle::new(query).is_in(text)
}

/// A query made ready to look for in many texts, as [`contains_ci`] does in one.
#[derive(Clone, Debug, Default)]
pub struct Needle {
    folded: String,
    ascii: bool,
}

impl Needle {
    pub fn new(query: &str) -> Needle {
        let folded: String = query.chars().flat_map(fold_char).collect();
        Needle { ascii: folded.is_ascii(), folded }
    }

    pub fn is_empty(&self) -> bool {
        self.folded.is_empty()
    }

    /// Whether `text` has it, on whole characters of `text`. An empty one is in nothing.
    pub fn is_in(&self, text: &str) -> bool {
        let Some((&first, more)) = self.folded.as_bytes().split_first() else { return false };
        if self.ascii {
            // An ASCII letter is one byte, whatever its case, and no part of another character. Other
            // characters can fold to one too (`\u{212A}`, the Kelvin sign), so those are looked at after.
            let upper = first.to_ascii_uppercase();
            let bytes = text.as_bytes();
            let last = (bytes.len() + 1).saturating_sub(self.folded.len());
            let is_at = |i: usize| bytes[i + 1..].iter().zip(more).all(|(t, q)| t.to_ascii_lowercase() == *q);
            if bytes[..last].iter().enumerate().any(|(i, b)| (*b == first || *b == upper) && is_at(i)) {
                return true;
            }
        }
        !text.is_ascii() && text.char_indices().any(|(i, _)| self.starts(&text[i..]))
    }

    /// Whether whole characters at the start of `text` fold to it.
    fn starts(&self, text: &str) -> bool {
        let mut rest = self.folded.chars();
        for c in text.chars() {
            if rest.as_str().is_empty() {
                return true;
            }
            for f in fold_char(c) {
                if rest.next() != Some(f) {
                    return false;
                }
            }
        }
        rest.as_str().is_empty()
    }

    /// Whether every text that has this one has `shorter` too, so looking through those with
    /// `shorter` is enough. Being part of this one isn't quite: `İ` folds to an `i` and a dot above,
    /// so it has `i̇` but, on whole characters, no `i`. A dot that could belong to the letter
    /// before it leaves that open.
    pub fn narrows(&self, shorter: &Needle) -> bool {
        const SECOND_HALF: char = '\u{307}';
        !shorter.is_empty()
            && self.folded.match_indices(&shorter.folded).any(|(at, _)| {
                !shorter.folded.starts_with(SECOND_HALF) && !self.folded[at + shorter.folded.len()..].starts_with(SECOND_HALF)
            })
    }
}

/// Every case-insensitive occurrence of `query` in `text`, overlapping ones too, as byte ranges
/// of whole characters.
pub fn find_ci(text: &str, query: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    let q: String = query.chars().flat_map(fold_char).collect();
    let (lower, source) = lower_with_map(text);
    let mut search = 0;
    while let Some(found) = lower[search..].find(&q) {
        let a = search + found;
        if let (Some(from), Some(to)) = (source[a], source[a + q.len()]) {
            out.push((from, to));
        }
        search = a + lower[a..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// Replaces every case-insensitive occurrence of `query` in `text` with `by`, returning
/// `(result, any_replaced)`. Characters are compared by their folded lowercase, one at a time,
/// and a match always covers whole characters of `text`, even where lowercasing changes a
/// character's length (`İ` is two characters in lowercase, `ẞ` is three bytes in both cases but
/// `ß` two, and Greek `Σ`/`σ`/`ς` fold together).
pub fn replace_ci(text: &str, query: &str, by: &str) -> (String, bool) {
    if query.is_empty() {
        return (text.to_string(), false);
    }
    let q: String = query.chars().flat_map(fold_char).collect();
    let (lower, source) = lower_with_map(text);
    let mut out = String::new();
    let mut copied = 0;
    let mut search = 0;
    let mut any = false;
    while let Some(found) = lower[search..].find(&q) {
        let a = search + found;
        let b = a + q.len();
        match (source[a], source[b]) {
            (Some(sa), Some(sb)) => {
                out.push_str(&text[copied..sa]);
                out.push_str(by);
                copied = sb;
                search = b;
                any = true;
            }
            _ => search = a + lower[a..].chars().next().map_or(1, char::len_utf8),
        }
    }
    out.push_str(&text[copied..]);
    (out, any)
}

/// One cell of a linked Excel range, deserialized from `SheetsDoc::rangeSnapshot`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedCell {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub fill: Option<String>,
    #[serde(default)]
    pub align: Option<String>,
}

/// Builds a table [`office_core::model::Cell`] from an optional [`LinkedCell`].
pub fn linked_cell_to_cell(c: Option<&LinkedCell>) -> office_core::model::Cell {
    use office_core::drawing::{Color, Rgb};
    use office_core::model::{Align, Block, Cell, ParaProps};
    let text = c.map(|x| x.text.as_str()).unwrap_or("");
    let props = RunProps {
        bold: c.is_some_and(|x| x.bold).then_some(true),
        italic: c.is_some_and(|x| x.italic).then_some(true),
        color: c.and_then(|x| x.color.as_deref()).and_then(Rgb::parse).map(Color::rgb),
        ..Default::default()
    };
    let align = match c.and_then(|x| x.align.as_deref()) {
        Some("center") => Some(Align::Center),
        Some("right") => Some(Align::Right),
        Some("left") => Some(Align::Left),
        _ => None,
    };
    let p = Paragraph {
        props: ParaProps { align, ..Default::default() },
        content: if text.is_empty() { Vec::new() } else { vec![Inline::Text(Run { text: text.into(), props, ..Default::default() })] },
        ..Default::default()
    };
    let fill = c.and_then(|x| x.fill.as_deref()).and_then(Rgb::parse).map(Color::rgb);
    Cell { blocks: vec![Block::Paragraph(p)], fill, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold() -> RunProps {
        RunProps { bold: Some(true), ..Default::default() }
    }

    fn para(parts: &[(&str, bool)]) -> Paragraph {
        Paragraph {
            content: parts
                .iter()
                .map(|(t, b)| Inline::Text(Run::new(*t).with_props(if *b { bold() } else { RunProps::default() })))
                .collect(),
            ..Default::default()
        }
    }

    fn runs(p: &Paragraph) -> Vec<(String, bool)> {
        p.runs().map(|r| (r.text.clone(), r.props.bold == Some(true))).collect()
    }

    #[test]
    fn typing_extends_the_run_before() {
        let mut p = para(&[("Hello", false), (" world", true)]);
        insert_text(&mut p, 5, "!", None);
        assert_eq!(runs(&p), vec![("Hello!".into(), false), (" world".into(), true)]);
        insert_text(&mut p, 0, ">", None);
        assert_eq!(p.plain_text(), ">Hello! world");
        insert_text(&mut p, 3, "X", Some(&bold()));
        assert_eq!(runs(&p), vec![(">He".into(), false), ("X".into(), true), ("llo!".into(), false), (" world".into(), true)]);
    }

    #[test]
    fn formatting_a_range() {
        let mut p = para(&[("abcdef", false)]);
        format(&mut p, 2, 4, &|r| r.bold = Some(true));
        assert_eq!(runs(&p), vec![("ab".into(), false), ("cd".into(), true), ("ef".into(), false)]);
        format(&mut p, 0, 6, &|r| r.bold = Some(true));
        assert_eq!(runs(&p), vec![("abcdef".into(), true)]);
        let mut empty = Paragraph::default();
        format(&mut empty, 0, 0, &|r| r.italic = Some(true));
        assert_eq!(empty.mark.unwrap().italic, Some(true));
    }
}
