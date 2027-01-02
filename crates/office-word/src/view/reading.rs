//! The paragraphs around the caret as a screen reader gets them. The pages are only drawn, so the page view
//! puts these in the field that takes the keyboard (src/engine/word/reading.ts).

use office_core::drawing::AltText;
use office_core::model::{Block, Inline, Paragraph};
use office_engine::flow::ParaBox;
use office_engine::measure::Measurer;
use office_engine::para::ItemKind;
use office_engine::pos::{self, Path, Pos};
use office_engine::text;
use serde::Serialize;

use super::resolve::{raw_show, RawShow};
use super::{drawing_edit, fields, WordView};
use crate::word;

/// How much text there is on each side of the caret's paragraph, in bytes, and in how many paragraphs at most.
/// There's always one, so that the caret can move to it before the text around it changes: a screen reader
/// reads out text that's put in where the caret lands.
const AROUND: usize = 1000;
const MOST: usize = 12;
/// A paragraph with more lines than twice this many gives those near the caret, or its first or last.
const LINES: usize = 100;

#[derive(Debug, Serialize)]
pub struct Reading {
    pub paragraphs: Vec<ReadPara>,
    /// The tables any of them are in, outer ones first.
    pub tables: Vec<ReadTable>,
    /// The ends of the selection: which paragraph, and where in its text, in UTF-16 units. One that's further
    /// away is at the end of what's here.
    pub anchor: (usize, u32),
    pub focus: (usize, u32),
}

#[derive(Debug, Serialize)]
pub struct ReadPara {
    pub path: Vec<u32>,
    /// A heading's level, from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading: Option<u8>,
    /// The number or bullet it shows, and its level in the list from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<(String, u8)>,
    /// As they're broken on the page.
    pub lines: Vec<Vec<Piece>>,
}

/// Some of a line, from `at` to `to` in the paragraph's text. What's drawn as text but edited as one character, such
/// as a page number, has more or less text than that.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Piece {
    pub at: u32,
    pub to: u32,
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub link: bool,
    /// It's a picture, with `text` its description.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub picture: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ReadTable {
    pub path: Vec<u32>,
    pub rows: usize,
    pub columns: usize,
}

/// Counts UTF-16 units up to offsets that only go up.
struct Units<'a> {
    text: &'a str,
    at: (usize, u32),
}

impl Units<'_> {
    fn to(&mut self, offset: u32) -> u32 {
        let (from, count) = self.at;
        let offset = (offset as usize).clamp(from, self.text.len());
        self.at = (offset, count + self.text[from..offset].encode_utf16().count() as u32);
        self.at.1
    }
}

impl WordView {
    /// The caret's paragraph and the ones around it, or nothing when they aren't laid out.
    pub fn reading(&mut self, host: &mut dyn Measurer) -> Option<Reading> {
        let (anchor, focus) = (self.selection().anchor.clone(), self.selection().focus.clone());
        let here = self.read_para(host, &focus.path, Some(focus.offset))?;
        let mut before = Vec::new();
        let mut after = Vec::new();
        for (out, next) in [(&mut before, pos::prev_para as fn(&[Block], &Path) -> Option<Path>), (&mut after, pos::next_para)] {
            let (mut path, mut size) = (focus.path.clone(), 0);
            while size < AROUND && out.len() < MOST {
                let Some(there) = next(self.current_blocks(), &path) else { break };
                // (Nothing for the rest of a large document that's still opening.)
                let edge = if there.0 < focus.path.0 { u32::MAX } else { 0 };
                let Some(read) = self.read_para(host, &there, Some(edge)) else { break };
                size += read.lines.iter().flatten().map(|p| p.text.len()).sum::<usize>();
                out.push(read);
                path = there;
            }
        }
        before.reverse();
        let at = before.len();
        let paragraphs: Vec<ReadPara> = before.into_iter().chain([here]).chain(after).collect();
        let end = |p: &Pos| -> (usize, u32) {
            match paragraphs.iter().position(|q| q.path == p.path.0) {
                Some(i) => (
                    i,
                    pos::para(self.current_blocks(), &p.path).map_or(0, |q| Units { text: &text::flat(q).text, at: (0, 0) }.to(p.offset)),
                ),
                None if p.path.0 < focus.path.0 => (0, 0),
                None => (paragraphs.len() - 1, u32::MAX),
            }
        };
        let (anchor, focus) = (end(&anchor), (at, end(&focus).1));
        let mut tables: Vec<ReadTable> = Vec::new();
        for p in &paragraphs {
            // A cell's paragraph is at its table, row, cell and block, and so on for a table in a cell.
            for path in (1..p.path.len()).step_by(3).map(|n| &p.path[..n]) {
                if tables.iter().any(|t| t.path == path) {
                    continue;
                }
                let table = Path(path.to_vec());
                if let Some(Block::Table(t)) =
                    pos::blocks_at(self.current_blocks(), table.container()).and_then(|b| b.get(table.block() as usize))
                {
                    tables.push(ReadTable { path: path.to_vec(), rows: t.rows.len(), columns: t.columns.len() });
                }
            }
        }
        Some(Reading { paragraphs, tables, anchor, focus })
    }

    /// A paragraph as it's read, with the lines around `near` if it's very long.
    fn read_para(&mut self, host: &mut dyn Measurer, path: &Path, near: Option<u32>) -> Option<ReadPara> {
        let (found, ..) = self.find_box(host, path)?;
        let p = pos::para(self.current_blocks(), path)?;
        let style = p.props.style.as_deref();
        let heading = style.and_then(|id| word(&self.doc)?.styles.get(id)).and_then(|s| s.heading_level());
        let own = p.origin.get().and_then(|o| o.child(office_core::xml::ns::W, "pPr"));
        let heading = heading.or_else(|| Some(self.extras.para(style, own).outline? + 1)).filter(|l| (1..=9).contains(l));
        let list = found.spec.label.as_ref().map(|label| {
            let shown = if label.picture.is_some() { "•" } else { label.text.trim() };
            (shown.to_string(), crate::list_of(&self.doc, p).map_or(1, |(_, level)| level + 1))
        });
        let lines = Self::read_lines(p, &found, near);
        Some(ReadPara { path: path.0.clone(), heading, list, lines })
    }

    fn read_lines(p: &Paragraph, found: &ParaBox, near: Option<u32>) -> Vec<Vec<Piece>> {
        let (spec, lines) = (&found.spec, &found.layout.lines);
        let from = match near.filter(|_| lines.len() > 2 * LINES) {
            // It changes only every so many lines, so that it stays as it is while the caret moves.
            Some(near) => (found.layout.line_of(near.min(spec.text.len() as u32), false) / LINES).saturating_sub(1) * LINES,
            None => 0,
        };
        let spans = text::flat(p).spans;
        let inline_at = |offset: u32| {
            let i = spans.partition_point(|&(_, end)| end <= offset);
            p.content.get(i)
        };
        let mut units = Units { text: &spec.text, at: (0, 0) };
        let mut items = spec.items.iter().peekable();
        let mut out = Vec::new();
        for (i, line) in lines.iter().enumerate().skip(from).take(3 * LINES) {
            let last = i + 1 == lines.len();
            let mut read: Vec<Piece> = Vec::new();
            while let Some(item) = items.peek() {
                if item.start >= line.end && !last {
                    break;
                }
                let (start, end) = (item.start.max(line.start), item.end.min(line.end));
                let inline = inline_at(item.start);
                let plain = || spec.text[start as usize..end.max(start) as usize].to_string();
                let (says, picture) = match &item.kind {
                    _ if item.end < line.start || (item.end == line.start && item.start < item.end) => (None, false),
                    ItemKind::Text(_) => (Some(plain()), false),
                    ItemKind::Tab(_) => (Some("\t".into()), false),
                    ItemKind::Break(_) | ItemKind::PageBreak | ItemKind::ColumnBreak => (Some("\n".into()), false),
                    ItemKind::Atomic { text, .. } => (Some(text.clone()), false),
                    ItemKind::Object { .. } => match inline.and_then(equation) {
                        Some(says) => (Some(says), false),
                        None => (inline.and_then(|i| described(i, true)), true),
                    },
                    // An anchor can't be seen, but what's anchored there can.
                    ItemKind::Hidden => (inline.filter(|i| !fields::is_mark(i)).and_then(|i| described(i, false)), true),
                };
                if let Some(text) = says {
                    let (at, to) = (units.to(start), units.to(end.max(start)));
                    let link = match inline {
                        Some(Inline::Text(r)) => r.link.is_some(),
                        Some(Inline::Raw { xml }) => xml.is(office_core::xml::ns::W, "hyperlink"),
                        _ => false,
                    };
                    let whole = |p: &Piece| !p.picture && p.text.encode_utf16().count() as u32 == p.to - p.at;
                    let piece = Piece { at, to, text, link, picture };
                    match read.last_mut() {
                        Some(before) if before.to == at && before.link == link && whole(before) && whole(&piece) => {
                            before.text.push_str(&piece.text);
                            before.to = to;
                        }
                        _ => read.push(piece),
                    }
                }
                if item.end > line.end && !last {
                    break;
                }
                items.next();
            }
            out.push(read);
        }
        out
    }
}

fn equation(inline: &Inline) -> Option<String> {
    match inline {
        Inline::Raw { xml } => match raw_show(xml) {
            RawShow::Math(says) => Some(says),
            _ => None,
        },
        _ => None,
    }
}

/// The description of what an inline draws, empty where it has none and `anyway`. Nothing for what's only there for
/// its looks.
fn described(inline: &Inline, anyway: bool) -> Option<String> {
    let alts: Vec<AltText> = match inline {
        Inline::Image(img) => drawing_edit::shown(AltText::new(img.description.as_deref(), img.decorative)).into_iter().collect(),
        Inline::Raw { xml } => drawing_edit::alts_in(xml),
        _ => return None,
    };
    if !alts.is_empty() && alts.iter().all(|a| a.decorative) {
        return None;
    }
    let says: Vec<&str> = alts.iter().map(|a| a.text.trim()).filter(|t| !t.is_empty()).collect();
    (anyway || !says.is_empty()).then(|| says.join(", "))
}

#[cfg(test)]
#[path = "reading_tests.rs"]
mod tests;
