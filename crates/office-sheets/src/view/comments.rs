//! Comments and notes on cells: what the page lists, and changing them. Where they're kept and how they
//! go in the file is in `office_core::formats::xlsx::comments`.
//!
//! Each change is to one of them, from what it said to what it says, in the step that also takes what's
//! about cells along with them ([`CStep::Follow`]). So it doesn't matter to anyone changing the cells,
//! and two people's changes to the same comment merge (`Pieces::comment`).

use office_core::drawing::Rgb;
use office_core::formats::xlsx::comments::{self, NoteLook, EACH, LIST};
use office_core::model::{CellRef, Kind, Range, Run, Strike};
use office_core::xml::{ns, Element, Node};
use office_engine::display::{r, Item};
use serde::{Deserialize, Serialize};

use super::follow::{Place, RuleMove};
use super::SheetsView;

/// The corner of a cell with a thread, and with a note.
const THREAD_MARK: &str = "#8764b8";
const NOTE_MARK: &str = "#d13438";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PostView {
    pub id: String,
    pub author: String,
    /// In UTC. Empty for a note, which has none.
    pub date: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommentView {
    pub row: u32,
    pub col: u32,
    /// The last row and column of the merged cells it's on, or its own.
    pub end: (u32, u32),
    pub note: bool,
    pub resolved: bool,
    #[serde(flatten)]
    pub first: PostView,
    pub replies: Vec<PostView>,
    /// How a note looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<NoteView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NoteView {
    /// Its box shows also when the pointer isn't on its cell.
    pub shown: bool,
    /// Where the box is from the cell, as in `comments::NoteBox`.
    pub anchor: [i64; 8],
    /// A CSS color, or `none`.
    pub fill: String,
    /// The part with the picture behind the text, and whether that repeats instead of filling the box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<(String, bool)>,
    /// What comes before the text: who wrote it, as Excel has it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
    /// The parts of that and the text that look different, or none when they're as in every new note.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<RunView>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RunView {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
}

impl NoteView {
    fn read(note: &Element, theme: &dyn Fn(&str) -> Option<Rgb>) -> Option<NoteView> {
        let shape = comments::note_box_of(note)?;
        let tiled = || note.attr("shape").is_some_and(|s| s.contains("type=\"tile\""));
        let picture = comments::picture(note).map(|part| (part.to_string(), tiled()));
        // `infoBackground [80]` is Excel's own for one of the system's colors.
        let fill = shape.fill.split(' ').next().unwrap_or_default();
        let fill = if fill.eq_ignore_ascii_case("infoBackground") { "#ffffe1" } else { fill }.to_string();
        if let Some(before) = comments::usual_text(note) {
            let name = note.children.iter().find_map(|n| if let Node::Text(t) = n { t.get(..before) } else { None });
            return Some(NoteView {
                shown: shape.shown,
                anchor: shape.anchor,
                fill,
                picture,
                before: name.unwrap_or_default().into(),
                runs: Vec::new(),
            });
        }
        let (runs, before) = comments::note_runs(note);
        let name: String = runs.iter().map(|r| r.text.as_str()).collect::<String>().get(..before)?.into();
        let mut at = 0;
        let mut plain = true;
        let one = |r: &Run| {
            let p = &r.props;
            let run = RunView {
                text: r.text.clone(),
                font: p.font.clone().filter(|f| f != "Tahoma"),
                size: p.size.map(|s| s.points()).filter(|s| *s != 9.0),
                color: p.color.as_ref().map(|c| format!("#{}", c.resolve(theme).rgb.hex())).filter(|c| c != "#000000"),
                bold: p.bold == Some(true),
                italic: p.italic == Some(true),
                underline: p.underline.as_deref().is_some_and(|u| u != "none"),
                strike: p.strike.is_some_and(|s| s != Strike::None),
            };
            at += r.text.len();
            plain &= run == RunView { text: r.text.clone(), bold: at <= before, ..Default::default() };
            run
        };
        let runs: Vec<RunView> = runs.iter().map(one).collect();
        Some(NoteView {
            shown: shape.shown,
            anchor: shape.anchor,
            fill,
            picture,
            before: name,
            runs: if plain { Vec::new() } else { runs },
        })
    }
}

/// What to do with a comment. `on` is the id of one that's there, and `post` that of a reply.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CommentOp {
    /// `id` is a new one: a GUID in braces, as Excel's are.
    Add {
        row: u32,
        col: u32,
        note: bool,
        id: String,
        author: String,
        date: String,
        text: String,
    },
    Reply {
        on: String,
        id: String,
        author: String,
        date: String,
        text: String,
    },
    Edit {
        on: String,
        post: Option<String>,
        text: String,
    },
    Resolve {
        on: String,
        resolved: bool,
    },
    Delete {
        on: String,
        post: Option<String>,
    },
    /// Shows a note's box all the time, or only when the pointer rests on its cell.
    Show {
        on: String,
        shown: bool,
    },
    /// The same for every note on the sheet.
    ShowAll {
        shown: bool,
    },
    /// Moves a note's box or makes it another size. `anchor` is as [`NoteView`] has it.
    Place {
        on: String,
        anchor: [i64; 8],
    },
    Fill {
        on: String,
        color: String,
    },
    /// Changes how a note's text looks: from one of its characters to another, as JavaScript counts them, or
    /// all of it.
    Format {
        on: String,
        range: Option<(usize, usize)>,
        look: NoteLook,
    },
    /// Makes a note a comment.
    Convert {
        on: String,
        date: String,
    },
}

/// Where the `n`th UTF-16 unit of `text` is in its bytes.
fn byte_at(text: &str, n: usize) -> usize {
    let mut units = 0;
    let past = |(_, c): &(usize, char)| {
        units += c.len_utf16();
        units > n
    };
    text.char_indices().find(past).map_or(text.len(), |(i, _)| i)
}

impl CommentView {
    fn read(c: &Element, theme: &dyn Fn(&str) -> Option<Rgb>) -> Option<CommentView> {
        let at = comments::cell(c)?;
        let say = |e: &Element, author: &str| {
            let of = |k: &str| e.attr(k).unwrap_or_default();
            let date = of("at");
            // Excel's times are in UTC, and don't say so.
            let zone = !date.is_empty() && !date.ends_with('Z') && !date.get(10..).is_some_and(|t| t.contains(['+', '-']));
            PostView {
                id: of("id").into(),
                author: of(author).into(),
                date: format!("{date}{}", if zone { "Z" } else { "" }),
                text: comments::said(e),
            }
        };
        let note = comments::is_note(c);
        let (first, replies) = if note {
            (say(c, "author"), Vec::new())
        } else {
            let mut posts = comments::posts(c).map(|p| say(p, "by"));
            (posts.next()?, posts.collect())
        };
        Some(CommentView {
            row: at.row,
            col: at.col,
            end: (at.row, at.col),
            note,
            resolved: c.attr("done").is_some(),
            first,
            replies,
            look: if note { NoteView::read(c, theme) } else { None },
        })
    }
}

impl SheetsView {
    pub(super) fn comment_els(&self, sheet: usize) -> impl Iterator<Item = &Element> {
        let root = self.sheets().get(sheet).and_then(|s| s.origin.get());
        root.and_then(|r| r.child(ns::X, LIST)).into_iter().flat_map(Element::elements).filter(|e| e.local == *EACH)
    }

    /// Whether the comment a change is about is there, with what the change wrote in it.
    pub(super) fn comment_says(&self, change: &RuleMove) -> bool {
        let id = change.to.first().and_then(|e| e.attr("id"));
        let there = self.comment_els(change.sheet).find(|e| e.attr("id") == id);
        let has = |c: &Element, text: &str| comments::said(c) == text || comments::posts(c).any(|p| comments::said(p) == text);
        there.is_some_and(|c| change.comment_text().is_none_or(|text| has(c, &text)))
    }

    /// A sheet's comments, by row and column.
    pub fn comments(&self, sheet: usize) -> Vec<CommentView> {
        let theme = |name: &str| self.doc.theme.as_ref()?.scheme_color(name);
        let mut out: Vec<CommentView> = self.comment_els(sheet).filter_map(|c| CommentView::read(c, &theme)).collect();
        out.sort_by_key(|c| (c.row, c.col));
        for m in self.sheets().get(sheet).filter(|_| !out.is_empty()).into_iter().flat_map(|s| &s.merges) {
            let on = out.binary_search_by_key(&(m.start.row, m.start.col), |c| (c.row, c.col));
            if let Ok(i) = on {
                out[i].end = (m.end.row, m.end.col);
            }
        }
        out
    }

    /// The same for the page, or `None` when they're what it was given last.
    pub fn new_comments(&mut self, sheet: usize) -> Option<Vec<CommentView>> {
        let s = self.sheets().get(sheet);
        let last = self.comments_sent.as_ref().zip(s);
        if last.is_some_and(|((i, origin, merges), s)| *i == sheet && origin.id() == s.origin.id() && *merges == s.merges) {
            return None;
        }
        self.comments_sent = s.map(|s| (sheet, s.origin.clone(), s.merges.clone()));
        Some(self.comments(sheet))
    }

    /// A comment is being written for a cell, which is followed until it's posted or dropped (`None`).
    pub fn draft_comment(&mut self, at: Option<(usize, CellRef)>) {
        self.comment_at = at.map(|(sheet, at)| (sheet, Some(at)));
    }

    /// Where that cell is: its sheet, and the cell unless it's deleted.
    pub fn draft_place(&self) -> Option<(usize, Option<CellRef>)> {
        self.comment_at
    }

    /// Adds, answers, changes, resolves or deletes a comment.
    pub fn comment(&mut self, sheet: usize, op: &CommentOp) -> Result<(), String> {
        if self.kind == Kind::Csv {
            return Err("CSV files hold only cells. Save as an Excel workbook to add comments.".into());
        }
        let Some(s) = self.sheets().get(sheet) else { return Err("That sheet is gone".into()) };
        let find = |id: &str| self.comment_els(sheet).find(|e| e.attr("id") == Some(id)).cloned().ok_or("That comment is gone");
        let note = |id: &str| find(id).and_then(|c| if comments::is_note(&c) { Ok(c) } else { Err("That’s not a note") });
        let change = |id: &str, to: &dyn Fn(&mut Element)| -> Result<(Option<Element>, Option<Element>), String> {
            let was = note(id)?;
            let mut now = was.clone();
            to(&mut now);
            Ok((Some(was), Some(now)))
        };
        let said = |text: &str| if text.trim().is_empty() { Err("Write something first") } else { Ok(()) };
        if let CommentOp::ShowAll { shown } = op {
            let shows = |c: &Element| comments::note_box_of(c).is_some_and(|b| b.shown);
            let rules = self.comment_els(sheet).filter(|c| comments::is_note(c) && shows(c) != *shown).map(|was| {
                let mut now = was.clone();
                comments::set_shown(&mut now, *shown);
                RuleMove { sheet, place: Place::Comment, at: None, from: vec![was.clone()], to: vec![now], set: false }
            });
            let rules: Vec<RuleMove> = rules.collect();
            self.change_comments(&rules);
            return Ok(());
        }
        let (from, to) = match op {
            CommentOp::ShowAll { .. } => return Ok(()),
            CommentOp::Show { on, shown } => change(on, &|c| comments::set_shown(c, *shown))?,
            CommentOp::Place { on, anchor } => change(on, &|c| comments::set_anchor(c, *anchor))?,
            CommentOp::Fill { on, color } => {
                let rgb = Rgb::parse(color).ok_or("That’s not a color")?.hex();
                change(on, &|c| comments::set_fill(c, &rgb))?
            }
            CommentOp::Format { on, range, look } => {
                let mut look = look.clone();
                if let Some(color) = look.color.as_mut().filter(|c| !c.is_empty()) {
                    *color = Rgb::parse(color).ok_or("That’s not a color")?.hex();
                }
                change(on, &|c| {
                    let (runs, before) = comments::note_runs(c);
                    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
                    let said = &text[before..];
                    let (from, to) = range.map_or((0, said.len()), |(a, b)| (byte_at(said, a), byte_at(said, b)));
                    comments::format_note(c, before + from, before + to, &look);
                    // All of it is in one font, with the name before it.
                    if range.is_none() && (look.font.is_some() || look.size.is_some()) {
                        let font = NoteLook { font: look.font.clone(), size: look.size, ..Default::default() };
                        comments::format_note(c, 0, before, &font);
                    }
                })?
            }
            CommentOp::Convert { on, date } => {
                let was = note(on)?;
                let now = comments::to_thread(&was, date).ok_or("That comment is gone")?;
                (Some(was), Some(now))
            }
            CommentOp::Add { row, col, note, id, author, date, text } => {
                said(text)?;
                let at = CellRef::new(*row, *col);
                let at = s.merges.iter().find(|m| m.contains(at)).map_or(at, |m| m.start);
                if self.comment_els(sheet).any(|e| comments::cell(e) == Some(at)) {
                    return Err(format!("{at} already has a comment"));
                }
                let new = match note {
                    true => comments::new_note(at, id, author, text),
                    false => comments::new_thread(at, comments::new_post(id, author, date, text)),
                };
                (None, Some(new))
            }
            CommentOp::Reply { on, id, author, date, text } => {
                said(text)?;
                let was = find(on)?;
                if comments::is_note(&was) {
                    return Err("A note can’t have replies".into());
                }
                let mut now = was.clone();
                now.push(comments::new_post(id, author, date, text));
                (Some(was), Some(now))
            }
            CommentOp::Edit { on, post, text } => {
                said(text)?;
                let was = find(on)?;
                let mut now = was.clone();
                let id = post.as_ref().unwrap_or(on);
                let own = if comments::is_note(&now) { Some(&mut now) } else { now.elements_mut().find(|p| p.attr("id") == Some(id)) };
                comments::say(own.ok_or("That reply is gone")?, text);
                (Some(was), Some(now))
            }
            CommentOp::Resolve { on, resolved } => {
                let was = find(on)?;
                if comments::is_note(&was) {
                    return Err("A note can’t be resolved".into());
                }
                let mut now = was.clone();
                comments::set_done(&mut now, *resolved);
                (Some(was), Some(now))
            }
            CommentOp::Delete { on, post } => {
                let was = find(on)?;
                let mut now = was.clone();
                if let Some(post) = post.as_ref().filter(|p| *p != on) {
                    now.children.retain(|n| !matches!(n, office_core::xml::Node::Element(e) if e.attr("id") == Some(post)));
                    (Some(was), Some(now))
                } else {
                    (Some(was), None)
                }
            }
        };
        let list = |e: Option<Element>| e.into_iter().collect::<Vec<_>>();
        let rule = RuleMove { sheet, place: Place::Comment, at: None, from: list(from), to: list(to), set: false };
        self.change_comments(&[rule]);
        Ok(())
    }

    fn change_comments(&mut self, rules: &[RuleMove]) {
        let before = self.sel;
        let step = self.followed(&[], rules);
        if !matches!(&step, super::CStep::Follow { rules, .. } if rules.is_empty()) {
            self.revision += 1;
            self.record_step(step, before);
        }
    }

    /// The corners of the cells with comments. They show on the screen, and not on paper.
    pub(super) fn comment_marks(&mut self, sheet: usize, rows: std::ops::Range<u32>, cols: std::ops::Range<u32>) -> Vec<Item> {
        if self.comment_els(sheet).next().is_none() {
            return Vec::new();
        }
        let _ = self.grid(sheet);
        let (Some(s), Some(grid)) = (self.sheets().get(sheet), self.grids.get(&sheet)) else { return Vec::new() };
        let mark = |c: &Element| {
            let at = comments::cell(c)?;
            let area = s.merges.iter().find(|m| m.start == at).copied().unwrap_or(Range { start: at, end: at });
            if area.end.row < rows.start || at.row >= rows.end || area.end.col < cols.start || at.col >= cols.end {
                return None;
            }
            let (x0, x1) = grid.across(at.col, area.end.col + 1);
            let (y, h) = (grid.y(at.row), grid.y(area.end.row + 1) - grid.y(at.row));
            let size = 7.0f64.min((x1 - x0) / 2.0).min(h / 2.0);
            // In the corner where the text ends, as in Excel.
            let (x, d) = if grid.rtl { (x0, format!("M0 0H{0}L0 {0}Z", r(size))) } else { (x1 - size, format!("M0 0H{0}V{0}Z", r(size))) };
            let color = if comments::is_note(c) { NOTE_MARK } else { THREAD_MARK };
            let mark = Item::Path { x: r(x), y: r(y), d, fill: Some(color.into()), stroke: None, sw: 0.0, dash: "solid", ink: false };
            (size > 0.0).then_some(mark)
        };
        self.comment_els(sheet).filter_map(mark).collect()
    }
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
