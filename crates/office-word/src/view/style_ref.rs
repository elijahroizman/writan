//! `STYLEREF` in headers and footers: the page's heading, section number or title, taken from the
//! text in a style on the page, or from the last such text before it.

use office_core::model::{Block, Inline, Paragraph};
use office_core::xml::{ns, Element};
use office_engine::flow::BlockBox;
use office_engine::pos::Path;
use office_engine::text;

use super::resolve::{raw_show, text_with_page_fields, RawShow};
use super::{PagePart, StoryId, WordView};
use crate::numbering::format_number;
use crate::word;

/// What a `STYLEREF` asks for.
#[derive(Clone, Debug, Default, PartialEq)]
struct StyleRef {
    style: String,
    /// The last on the page rather than the first (`\l`).
    last: bool,
    /// The paragraph's number rather than its text (`\n`).
    number: bool,
    /// With the levels it's in (`\w`, and `\r`: a header is in none itself).
    full: bool,
    /// Without words such as "Section" (`\t`, and `\s` as captions have it).
    bare: bool,
    /// Whether the text is above or below, after its number or instead of the text (`\p`).
    place: bool,
    /// The capitals its `\*` switch asks for.
    case: Option<Case>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Upper,
    Lower,
    /// Each word's first letter.
    Caps,
    /// The first letter.
    First,
}

impl Case {
    fn of(name: &str) -> Option<Case> {
        Some(match name.to_ascii_lowercase().as_str() {
            "upper" => Case::Upper,
            "lower" => Case::Lower,
            "caps" => Case::Caps,
            "firstcap" => Case::First,
            _ => return None,
        })
    }

    fn write(self, s: &str) -> String {
        let mut before = None;
        let each = |c: char| {
            let first = before.replace(c).is_none_or(|b: char| self == Case::Caps && b.is_whitespace());
            match self {
                Case::Lower => c.to_lowercase().collect::<String>(),
                Case::Upper => c.to_uppercase().collect(),
                _ if first => c.to_uppercase().collect(),
                _ => c.to_string(),
            }
        };
        s.chars().map(each).collect()
    }
}

/// `None` for another field, or one with an option not worked out here.
fn parse(instr: &str) -> Option<StyleRef> {
    let rest = instr.trim();
    let rest = rest.get(..8).filter(|name| name.eq_ignore_ascii_case("STYLEREF")).map(|_| rest[8..].trim_start())?;
    let (style, switches) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
    };
    let mut out = StyleRef { style: style.trim().to_string(), ..StyleRef::default() };
    let mut words = switches.split_whitespace();
    while let Some(word) = words.next() {
        match word.to_ascii_lowercase().as_str() {
            "\\l" => out.last = true,
            "\\n" => out.number = true,
            "\\w" | "\\r" => (out.number, out.full) = (true, true),
            "\\s" => (out.number, out.bare) = (true, true),
            "\\t" => out.bare = true,
            "\\p" => out.place = true,
            "\\*" => match words.next()? {
                f if f.eq_ignore_ascii_case("MERGEFORMAT") || f.eq_ignore_ascii_case("CHARFORMAT") => {}
                f => out.case = Some(Case::of(f)?),
            },
            _ => return None,
        }
    }
    (!out.style.is_empty()).then_some(out)
}

/// The format a field's `\*` switch writes its number in.
pub(super) fn number_format(instr: &str) -> Option<&'static str> {
    let mut words = instr.split_whitespace().skip_while(|w| *w != "\\*").filter(|w| *w != "\\*");
    words.find_map(|w| {
        Some(match w {
            "roman" => "lowerRoman",
            "ROMAN" | "Roman" => "upperRoman",
            "alphabetic" => "lowerLetter",
            "ALPHABETIC" | "Alphabetic" => "upperLetter",
            _ if w.eq_ignore_ascii_case("arabic") => "decimal",
            _ => return None,
        })
    })
}

/// A page number as its field writes it: in the field's own format, or else `format`.
pub(super) fn number(instr: &str, n: u32, format: &str) -> String {
    format_number(n, number_format(instr).unwrap_or(format))
}

/// Every field instruction in some blocks, and in the text boxes in them.
fn instructions(blocks: &[Block], out: &mut Vec<String>) {
    fn along<'a>(content: impl Iterator<Item = &'a Element>, out: &mut Vec<String>) {
        let mut open: Vec<String> = Vec::new();
        for xml in content {
            match raw_show(xml) {
                RawShow::FieldBegin => open.push(String::new()),
                RawShow::FieldInstr(s) => open.last_mut().into_iter().for_each(|f| f.push_str(&s)),
                RawShow::FieldEnd => out.extend(open.pop()),
                _ => inside(xml, out),
            }
        }
    }
    fn inside(el: &Element, out: &mut Vec<String>) {
        if let Some(instr) = el.attr_ns(ns::W, "instr").filter(|_| el.is(ns::W, "fldSimple")) {
            out.push(instr.to_string());
        }
        if el.is(ns::W, "p") {
            along(el.elements(), out);
        } else {
            el.elements().for_each(|e| inside(e, out));
        }
    }
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                along(p.content.iter().filter_map(|i| if let Inline::Raw { xml } = i { Some(xml) } else { None }), out);
            }
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| instructions(&c.blocks, out)),
            Block::Raw { preview, .. } => instructions(preview, out),
        }
    }
}

/// The styles a `STYLEREF` names, by id. Word separates a style's other names with commas, in the
/// style and in the field.
fn named(doc: &office_core::model::Document, name: &str) -> Vec<String> {
    let Some(w) = word(doc) else { return Vec::new() };
    // A digit is a heading of that level.
    let heading = name.parse::<u8>().ok().filter(|l| (1..=9).contains(l)).map(|l| format!("heading {l}"));
    let name = heading.as_deref().unwrap_or(name);
    let mut out = Vec::new();
    for s in &w.styles.styles {
        let any = |b: &str| !b.trim().is_empty() && s.name.split(',').any(|a| a.trim().eq_ignore_ascii_case(b.trim()));
        if s.name.eq_ignore_ascii_case(name) || name.split(',').any(any) {
            out.push(s.id.clone());
        }
    }
    out
}

/// The text in one of `styles` in a paragraph, with each stretch's offset: all of it in a
/// paragraph style, or runs in a character style. Runs of only spaces count, and show nothing:
/// Australian acts put them where a new part has no divisions, to clear the last part's.
fn hits(p: &Paragraph, styles: &[String]) -> Vec<(u32, String)> {
    // On one line, single-spaced, without the marks that stand for objects.
    let tidy = |s: String| {
        let mut out = String::new();
        for c in s.trim().chars().filter(|&c| c != text::OBJECT) {
            if !c.is_whitespace() {
                out.push(c);
            } else if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        }
        out.truncate(out.trim_end().len());
        out
    };
    if p.props.style.as_ref().is_some_and(|s| styles.contains(s)) {
        let mut p = p.clone();
        p.content.retain(|i| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some()));
        let shown = tidy(text_with_page_fields(&p));
        return if shown.is_empty() { Vec::new() } else { vec![(0, shown)] };
    }
    let mut out: Vec<(u32, String)> = Vec::new();
    let (mut offset, mut joins) = (0, false);
    for inline in &p.content {
        match inline {
            Inline::Text(r) if r.props.style.as_ref().is_some_and(|s| styles.contains(s)) => {
                if r.tracked.deleted.is_none() {
                    match out.last_mut().filter(|_| joins) {
                        Some((_, s)) => s.push_str(&r.text),
                        None => out.push((offset, r.text.clone())),
                    }
                    joins = true;
                }
            }
            // Bookmarks and spelling marks inside it don't end it.
            Inline::Raw { xml } if !xml.is(ns::W, "r") => {}
            _ => joins = false,
        }
        offset += text::inline_len(inline);
    }
    out.into_iter().filter(|(_, s)| !s.is_empty()).map(|(at, s)| (at, tidy(s))).collect()
}

/// Each stretch in some blocks, with its paragraph's place, from the end with `back`, until `f` says
/// to stop. Says whether it went all the way.
fn each(blocks: &[Block], styles: &[String], back: bool, at: &mut Vec<u32>, f: &mut dyn FnMut(&[u32], String) -> bool) -> bool {
    let nth = |k: usize, n: usize| if back { n - 1 - k } else { k };
    for k in 0..blocks.len() {
        let i = nth(k, blocks.len());
        at.push(i as u32);
        let on = match &blocks[i] {
            Block::Paragraph(p) => {
                let mut found = hits(p, styles);
                if back {
                    found.reverse();
                }
                found.into_iter().all(|(_, s)| f(at, s))
            }
            Block::Table(t) => (0..t.rows.len()).all(|k| {
                let r = nth(k, t.rows.len());
                let cells = &t.rows[r].cells;
                (0..cells.len()).all(|k| {
                    let c = nth(k, cells.len());
                    at.extend([r as u32, c as u32]);
                    let on = each(&cells[c].blocks, styles, back, at, f);
                    at.truncate(at.len() - 2);
                    on
                })
            }),
            Block::Raw { preview, .. } => each(preview, styles, back, at, f),
        };
        at.pop();
        if !on {
            return false;
        }
    }
    true
}

/// Each stretch in a laid-out block, with its line's top in the flow.
fn placed(block: &BlockBox, story: &[Block], styles: &[String], dy: f64, prefix: &[u32], out: &mut Vec<(f64, Path, String)>) {
    match block {
        BlockBox::Para(p) => {
            let Some(para) = office_engine::pos::para(story, &p.path) else { return };
            for (offset, s) in hits(para, styles) {
                let line = &p.layout.lines[p.layout.line_of(offset, false)];
                out.push((dy + p.y + line.top, Path([prefix, &p.path.0].concat()), s));
            }
        }
        BlockBox::Table(t) => {
            for c in &t.cells {
                let y = if c.look.turn == 0 { c.y + c.content_y } else { c.y };
                let from = out.len();
                c.content.blocks.iter().for_each(|b| placed(b, story, styles, dy + t.y + y, prefix, out));
                // All of a turned cell starts where it does, and what's in a table that floats is on the
                // page that part of it is on.
                for o in &mut out[from..] {
                    o.0 = dy + t.page_y(if c.look.turn != 0 { t.y + y } else { o.0 - dy });
                }
            }
        }
        BlockBox::Preview { path, y, flow, blocks, .. } => {
            let prefix = [prefix, &path.0].concat();
            flow.blocks.iter().for_each(|b| placed(b, blocks, styles, dy + y, &prefix, out));
        }
        BlockBox::Empty { .. } => {}
    }
}

/// Where the text the headers' and footers' `STYLEREF`s and chapter numbers look for is, kept up to
/// date with the body so they don't look through all of it for every page drawn.
#[derive(Default)]
pub(crate) struct StyleRefs {
    /// Each header and footer's `STYLEREF`s, by instruction.
    stories: Vec<Vec<(String, StyleRef)>>,
    styles: Vec<Styled>,
}

/// A style a `STYLEREF` names: its ids, and the body blocks with text in it, with that.
struct Styled {
    name: String,
    ids: Vec<String>,
    blocks: Vec<(u32, String)>,
}

impl StyleRefs {
    /// Whether no header, footer or page number depends on the text.
    pub(super) fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    /// Whether what a header or footer shows depends on the text on its page.
    pub(super) fn has(&self, story: usize) -> bool {
        self.stories.get(story).is_some_and(|s| !s.is_empty())
    }
}

/// The text in some styles in a block, a line for each stretch.
fn all_in(block: &Block, styles: &[String]) -> Option<String> {
    let mut out: Option<String> = None;
    each(std::slice::from_ref(block), styles, false, &mut Vec::new(), &mut |_, s| {
        let out = out.get_or_insert_default();
        out.push_str(&s);
        out.push('\n');
        true
    });
    out
}

impl WordView {
    /// Brings `style_index` up to date, and says whether text a header or footer can show has changed:
    /// its height, and so the room on its page, can depend on that. `edited` is the body blocks that
    /// changed since the last time and by how many there are more, or `None` when anything may have.
    pub(super) fn index_styles(&mut self, edited: Option<(std::ops::Range<u32>, i64)>) -> bool {
        let edited = edited.filter(|_| !self.style_index.stories.is_empty());
        let mut index = std::mem::take(&mut self.style_index);
        let body = self.blocks(StoryId::Body);
        let (range, delta) = edited.clone().unwrap_or((0..body.len() as u32, 0));
        if edited.is_none() {
            index = StyleRefs::default();
            let mut add = |name: &str| {
                if !index.styles.iter().any(|s| s.name == name) {
                    index.styles.push(Styled { ids: named(&self.doc, name), name: name.to_string(), blocks: Vec::new() });
                }
            };
            for h in word(&self.doc).map_or(&[][..], |w| &w.headers) {
                let mut fields = Vec::new();
                instructions(&h.blocks, &mut fields);
                let mut wanted: Vec<(String, StyleRef)> = Vec::new();
                for instr in fields {
                    if let Some(want) = parse(&instr).filter(|_| !wanted.iter().any(|w| w.0 == instr)) {
                        add(&want.style);
                        wanted.push((instr, want));
                    }
                }
                index.stories.push(wanted);
            }
            for s in &self.sections {
                if let Some((level, _)) = s.section.page_chapter {
                    add(&level.to_string());
                }
            }
        }
        let (mut changed, mut all) = (edited.is_none(), false);
        for s in &mut index.styles {
            let from = s.blocks.partition_point(|b| b.0 < range.start);
            let to = s.blocks.partition_point(|b| i64::from(b.0) < i64::from(range.end) - delta);
            let after = s.blocks.split_off(to);
            let was = s.blocks.split_off(from);
            for i in range.clone() {
                if let Some(text) = body.get(i as usize).and_then(|b| all_in(b, &s.ids)) {
                    s.blocks.push((i, text));
                }
            }
            if !was.iter().map(|b| &b.1).eq(s.blocks[from..].iter().map(|b| &b.1)) {
                changed = true;
                // (The first in the document shows on the pages before it too.)
                all |= from == 0;
            }
            for (at, text) in after {
                s.blocks.push(((i64::from(at) + delta) as u32, text));
            }
            #[cfg(test)]
            for (i, b) in body.iter().enumerate() {
                assert_eq!(s.blocks.iter().find(|b| b.0 == i as u32).map(|b| &b.1), all_in(b, &s.ids).as_ref(), "{} in block {i}", s.name);
            }
        }
        changed &= index.stories.iter().any(|s| !s.is_empty());
        if changed && all {
            self.pagination_cache.pages.clear();
            self.pagination_cache.endnotes = None;
        }
        self.style_index = index;
        changed
    }

    /// What each `STYLEREF` in a header or footer comes to on a page made of `parts`, by its instruction. One
    /// whose style isn't in the text is left out, and keeps what the file has. While pages are being made,
    /// `placed` says how many blocks of the last part's section have their place.
    pub(super) fn style_refs(&self, story: usize, parts: &[PagePart], placed: usize) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (instr, want) in self.style_index.stories.get(story).into_iter().flatten() {
            out.extend(self.style_ref(want, story, parts, placed).map(|text| (instr.clone(), text)));
        }
        out
    }

    /// Everything a `STYLEREF` could show at the top of a page that starts at `part`, in one: the last text
    /// in each style before it, and its number.
    pub(super) fn style_refs_before(&self, part: PagePart, placed: usize) -> String {
        let mut out = String::new();
        for s in &self.style_index.styles {
            let want = StyleRef { style: s.name.clone(), last: true, ..StyleRef::default() };
            if let Some((path, text, _)) = self.styled(&want, &[part], placed) {
                out.push_str(self.labels.get(&path).map_or("", String::as_str));
                out.push_str(&text);
            }
            out.push('\n');
        }
        out
    }

    /// What goes before a page's number: its chapter's, when the section puts that there and the
    /// chapter's heading has one.
    pub(super) fn chapter(&self, page: usize) -> Option<String> {
        let (level, between) = self.sections.get(self.pages.get(page)?.section)?.section.page_chapter?;
        let parts: Vec<PagePart> = self.pages.get(page)?.parts().collect();
        let (path, ..) = self.styled(&StyleRef { style: level.to_string(), ..StyleRef::default() }, &parts, usize::MAX)?;
        let label = self.labels.get(&path)?.as_str();
        // The number out of a label such as "Chapter 2" or "2 — Chapter": without the words its
        // list writes before the first number and after the last.
        let words = office_engine::pos::para(self.blocks(StoryId::Body), &path).and_then(|p| {
            let (num, level) = crate::list_of(&self.doc, p)?;
            let text = &word(&self.doc)?.numbering.levels(&num)?.get(level as usize)?.text;
            Some((&text[..text.find('%')?], text.get(text.rfind('%')? + 2..)?))
        });
        let number = words.and_then(|(before, after)| label.strip_prefix(before)?.strip_suffix(after)).unwrap_or(label);
        Some(format!("{}{between}", number.trim().trim_end_matches('.')))
    }

    fn style_ref(&self, want: &StyleRef, story: usize, parts: &[PagePart], placed: usize) -> Option<String> {
        let (path, shown, on_page) = self.styled(want, parts, placed)?;
        let mut out = if want.number { self.number_of(&path, want)? } else { shown };
        if want.place {
            let header = word(&self.doc)?.headers.get(story)?.kind == crate::StoryKind::Header;
            let place = if on_page && header { "below" } else { "above" };
            out = if want.number { format!("{out} {place}") } else { place.to_string() };
        }
        Some(want.case.map_or(out.clone(), |c| c.write(&out)))
    }

    /// A paragraph's number as a `STYLEREF` asks for it.
    fn number_of(&self, path: &Path, want: &StyleRef) -> Option<String> {
        let own = self.labels.get(path)?.trim();
        let mut out = own.to_string();
        if want.full {
            // The levels its own label doesn't name are in front, from the paragraphs before it.
            let body = self.blocks(StoryId::Body);
            let (list, mut level) = crate::list_of(&self.doc, office_engine::pos::para(body, path)?)?;
            let levels = word(&self.doc)?.numbering.levels(&list)?;
            let mut before = (0..path.0[0]).rev();
            loop {
                let text = &levels.get(usize::from(level))?.text;
                let named = (0..level).find(|l| text.contains(&format!("%{}", l + 1))).unwrap_or(level);
                let Some(above) = named.checked_sub(1) else { break };
                let of = |i: u32| {
                    let Block::Paragraph(p) = body.get(i as usize)? else { return None };
                    crate::list_of(&self.doc, p).filter(|l| l.0 == list && l.1 <= above).map(|l| (Path::top(i), l.1))
                };
                let Some((at, found)) = before.find_map(of) else { break };
                out.insert_str(0, self.labels.get(&at).map_or("", |l| l.trim()));
                level = found;
            }
        }
        if want.bare {
            // "Section 1.01" is 1.01, and "Article IV" is IV.
            let mut words = out.split_whitespace().filter(|w| w.contains(|c: char| c.is_ascii_digit())).peekable();
            out = if words.peek().is_some() { words.collect() } else { out.split_whitespace().last().unwrap_or("").to_string() };
        }
        Some(out.trim_end_matches('.').to_string())
    }

    /// The text a `STYLEREF` finds for a page made of `parts`, with its paragraph and whether it starts on the
    /// page.
    fn styled(&self, want: &StyleRef, parts: &[PagePart], placed_blocks: usize) -> Option<(Path, String, bool)> {
        // Everything a page asks for is in the index.
        let Styled { ids: styles, blocks: known, .. } = self.style_index.styles.iter().find(|s| s.name == want.style)?;
        let body = self.blocks(StoryId::Body);
        // From the page's top to its bottom: its columns, and the sections that go on under them.
        let making = parts.last()?.section;
        let look = |part: &PagePart| {
            let boxes = &self.sections[part.section].flow.blocks;
            let boxes = if part.section == making { &boxes[..placed_blocks.min(boxes.len())] } else { &boxes[..] };
            let start = boxes.partition_point(|b| b.bottom_y() <= part.top + 0.01);
            let end = boxes.partition_point(|b| b.top_y() < part.bottom - 0.01).max(start);
            let mut near = Vec::new();
            boxes[start..end].iter().for_each(|b| placed(b, body, styles, 0.0, &[], &mut near));
            (start, near)
        };
        let here = |part: &PagePart| {
            let mut on_page = look(part).1.into_iter().filter(|(y, ..)| *y >= part.top - 0.01 && *y < part.bottom - 0.01);
            if want.last {
                on_page.next_back()
            } else {
                on_page.next()
            }
        };
        let own = parts.first()?;
        let (start, near) = look(own);
        let on_page = if want.last { parts.iter().rev().find_map(here) } else { parts.iter().find_map(here) };
        let is_on = on_page.is_some();
        let found = on_page
            // A paragraph or table that started on an earlier page.
            .or_else(|| near.into_iter().rev().find(|(y, ..)| *y < own.top - 0.01))
            .map(|(_, path, s)| (path, s, is_on));
        let section = &self.sections[own.section];
        let before = section.first as usize + start;
        found.or_else(|| {
            // The last before the page, or else the first in the document.
            let earlier = known.partition_point(|b| (b.0 as usize) < before);
            let (at, _) = known.get(earlier.saturating_sub(1))?;
            let mut found = None;
            each(body.get(*at as usize..)?.get(..1)?, styles, earlier > 0, &mut Vec::new(), &mut |path, s| {
                found = Some((Path(path.to_vec()), s));
                false
            });
            let (mut path, shown) = found?;
            path.0[0] += at;
            Some((path, shown, false))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_are_read_as_word_writes_them() {
        let field = |style: &str, last, number| Some(StyleRef { style: style.into(), last, number, ..StyleRef::default() });
        assert_eq!(parse(r#" STYLEREF "Heading 1" \* MERGEFORMAT "#), field("Heading 1", false, false));
        assert_eq!(parse(r" styleref CharSectno"), field("CharSectno", false, false));
        assert_eq!(parse(r#"STYLEREF 1 \l \n"#), field("1", true, true));
        assert_eq!(parse(r"STYLEREF 1 \s"), Some(StyleRef { bare: true, ..field("1", false, true).unwrap() }));
        let all = StyleRef { full: true, bare: true, place: true, case: Some(Case::Upper), ..field("1", false, true).unwrap() };
        assert_eq!(parse(r"STYLEREF 1 \w \t \p \* Upper"), Some(all));
        assert_eq!(parse(r"STYLEREF 1 \q"), None);
        assert_eq!([Case::Caps, Case::First, Case::Lower].map(|c| c.write("one Two")), ["One Two", "One Two", "one two"]);
        assert_eq!(parse("PAGE"), None);
        assert_eq!(number(r" PAGE  \* roman \* MERGEFORMAT ", 4, "decimal"), "iv");
        assert_eq!(number(" PAGE ", 4, "upperRoman"), "IV");
    }
}
