//! `STYLEREF` in headers and footers: the page's heading, section number or title, taken from the
//! text in a style on the page, or from the last such text before it.

use office_core::model::{Block, Inline, Paragraph};
use office_core::xml::{ns, Element};
use office_engine::flow::BlockBox;
use office_engine::pos::Path;
use office_engine::text;

use super::resolve::{raw_show, text_with_page_fields, RawShow};
use super::{StoryId, WordView};
use crate::numbering::format_number;
use crate::word;

/// What a `STYLEREF` asks for.
#[derive(Debug, PartialEq)]
struct StyleRef {
    style: String,
    /// The last on the page rather than the first (`\l`).
    last: bool,
    /// The paragraph's number rather than its text (`\n`, `\r`).
    number: bool,
}

/// `None` for another field, or one with an option not worked out here.
fn parse(instr: &str) -> Option<StyleRef> {
    let rest = instr.trim();
    let rest = rest.get(..8).filter(|name| name.eq_ignore_ascii_case("STYLEREF")).map(|_| rest[8..].trim_start())?;
    let (style, switches) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
    };
    let mut out = StyleRef { style: style.trim().to_string(), last: false, number: false };
    let mut words = switches.split_whitespace();
    while let Some(word) = words.next() {
        match word.to_ascii_lowercase().as_str() {
            "\\l" => out.last = true,
            "\\n" | "\\r" => out.number = true,
            "\\*" if words.next().is_some_and(|f| matches!(f.to_ascii_uppercase().as_str(), "MERGEFORMAT" | "CHARFORMAT")) => {}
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

/// Every field instruction in some blocks.
fn instructions(blocks: &[Block], out: &mut Vec<String>) {
    fn inside(el: &Element, out: &mut Vec<String>) {
        if let Some(instr) = el.attr_ns(ns::W, "instr").filter(|_| el.is(ns::W, "fldSimple")) {
            out.push(instr.to_string());
        }
        el.elements().for_each(|e| inside(e, out));
    }
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                let mut open: Vec<String> = Vec::new();
                for inline in &p.content {
                    let Inline::Raw { xml } = inline else { continue };
                    match raw_show(xml) {
                        RawShow::FieldBegin => open.push(String::new()),
                        RawShow::FieldInstr(s) => open.last_mut().into_iter().for_each(|f| f.push_str(&s)),
                        RawShow::FieldEnd => out.extend(open.pop()),
                        _ => inside(xml, out),
                    }
                }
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
    let is = |s: &crate::styles::Style| {
        s.name.eq_ignore_ascii_case(name)
            || s.name.split(',').any(|a| name.split(',').any(|b| !b.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim())))
    };
    w.styles.styles.iter().filter(|s| is(s)).map(|s| s.id.clone()).collect()
}

/// The text in one of `styles` in a paragraph, with each stretch's offset: all of it in a
/// paragraph style, or runs in a character style. Runs of only spaces count, and show nothing:
/// Australian acts put them where a new part has no divisions, to clear the last part's.
fn hits(p: &Paragraph, styles: &[String]) -> Vec<(u32, String)> {
    let kept = |i: &&Inline| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some());
    let tidy = |s: String| s.replace(text::OBJECT, "").split_whitespace().collect::<Vec<_>>().join(" ");
    if p.props.style.as_ref().is_some_and(|s| styles.contains(s)) {
        let content = p.content.iter().filter(kept).cloned().collect();
        let shown = tidy(text_with_page_fields(&Paragraph { content, ..Default::default() }));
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

/// The first or last stretch in some blocks, with its paragraph's place.
fn search(blocks: &[Block], styles: &[String], at: &mut Vec<u32>, last: bool) -> Option<(Path, String)> {
    let order = |n: usize| -> Box<dyn Iterator<Item = usize>> {
        if last {
            Box::new((0..n).rev())
        } else {
            Box::new(0..n)
        }
    };
    order(blocks.len()).find_map(|i| {
        at.push(i as u32);
        let found = match &blocks[i] {
            Block::Paragraph(p) => {
                let mut found = hits(p, styles).into_iter();
                let hit = if last { found.next_back() } else { found.next() };
                hit.map(|(_, s)| (Path(at.clone()), s))
            }
            Block::Table(t) => order(t.rows.len()).find_map(|r| {
                order(t.rows[r].cells.len()).find_map(|c| {
                    at.extend([r as u32, c as u32]);
                    let found = search(&t.rows[r].cells[c].blocks, styles, at, last);
                    at.truncate(at.len() - 2);
                    found
                })
            }),
            Block::Raw { preview, .. } => search(preview, styles, at, last),
        };
        at.pop();
        found
    })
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
                c.content.blocks.iter().for_each(|b| placed(b, story, styles, dy + t.y + c.y + c.content_y, prefix, out));
            }
        }
        BlockBox::Preview { path, y, flow, blocks } => {
            let prefix = [prefix, &path.0].concat();
            flow.blocks.iter().for_each(|b| placed(b, blocks, styles, dy + y, &prefix, out));
        }
        BlockBox::Empty { .. } => {}
    }
}

impl WordView {
    /// What each `STYLEREF` in a header or footer comes to on a page, by its instruction. One whose
    /// style isn't in the text is left out, and keeps what the file has.
    pub(super) fn style_refs(&self, story: usize, page: usize) -> Vec<(String, String)> {
        let mut fields = Vec::new();
        instructions(self.blocks(StoryId::Story(story)), &mut fields);
        fields.sort();
        fields.dedup();
        fields.into_iter().filter_map(|instr| Some((self.style_ref(&parse(&instr)?, page)?, instr))).map(|(s, instr)| (instr, s)).collect()
    }

    /// What goes before a page's number: its chapter's, when the section puts that there and the
    /// chapter's heading has one.
    pub(super) fn chapter(&self, page: usize) -> Option<String> {
        let (level, between) = self.sections.get(self.pages.get(page)?.section)?.section.page_chapter?;
        let label = self.style_ref(&StyleRef { style: level.to_string(), last: false, number: true }, page)?;
        // The number out of a label such as "Chapter 2".
        let number = label.split_whitespace().last()?;
        Some(format!("{number}{between}"))
    }

    fn style_ref(&self, want: &StyleRef, page: usize) -> Option<String> {
        let styles = named(&self.doc, &want.style);
        if styles.is_empty() {
            return None;
        }
        let body = self.blocks(StoryId::Body);
        let p = self.pages.get(page)?;
        let section = self.sections.get(p.section)?;
        let boxes = &section.flow.blocks;
        let start = boxes.partition_point(|b| b.bottom_y() <= p.top + 0.01);
        let end = boxes.partition_point(|b| b.top_y() < p.bottom - 0.01).max(start);
        let mut near = Vec::new();
        boxes[start..end].iter().for_each(|b| placed(b, body, &styles, 0.0, &[], &mut near));
        let mut on_page = near.iter().filter(|(y, ..)| *y >= p.top - 0.01 && *y < p.bottom - 0.01);
        let found = if want.last { on_page.next_back() } else { on_page.next() }
            // A paragraph or table that started on an earlier page.
            .or_else(|| near.iter().rev().find(|(y, ..)| *y < p.top - 0.01))
            .map(|(_, path, s)| (path.clone(), s.clone()));
        let before = section.first as usize + start;
        let (path, shown) = found
            .or_else(|| search(&body[..before.min(body.len())], &styles, &mut Vec::new(), true))
            .or_else(|| search(body, &styles, &mut Vec::new(), false))?;
        if want.number {
            return self.labels.get(&path).map(|l| l.trim().trim_end_matches('.').to_string());
        }
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_are_read_as_word_writes_them() {
        let field = |style: &str, last, number| Some(StyleRef { style: style.into(), last, number });
        assert_eq!(parse(r#" STYLEREF "Heading 1" \* MERGEFORMAT "#), field("Heading 1", false, false));
        assert_eq!(parse(r" styleref CharSectno"), field("CharSectno", false, false));
        assert_eq!(parse(r#"STYLEREF 1 \l \n"#), field("1", true, true));
        assert_eq!(parse(r"STYLEREF 1 \s"), None);
        assert_eq!(parse("PAGE"), None);
        assert_eq!(number(r" PAGE  \* roman \* MERGEFORMAT ", 4, "decimal"), "iv");
        assert_eq!(number(" PAGE ", 4, "upperRoman"), "IV");
    }
}
