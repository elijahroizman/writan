//! Comments on slides: what the page lists, and changing them. How they're kept and go in the file is in
//! `office_core::formats::pptx::comments`.
//!
//! They're in the slide's markup, so a change to one is a change to the slide ([`SStep::Slide`]). Two people's
//! merge by comment, apart from the rest of the slide ([`merged`]).
//!
//! [`SStep::Slide`]: super::SStep::Slide

use office_core::formats::pptx::comments::{self, Anchor, Doer};
use office_core::model::{Frame, FrameContent, Inline, Origin, Slide, Table};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::measure::Measurer;
use office_engine::pos::{Path, Pos};
use serde::{Deserialize, Serialize};

use super::designs::origin_mut;
use super::{find_frame, RangeBoxes, SlidesView, DESIGNS};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PostView {
    pub id: String,
    pub author: String,
    /// Without a zone when the file doesn't say which it's in.
    pub date: String,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<ReactionView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReactionView {
    pub emoji: String,
    pub by: Vec<String>,
}

/// Who a comment is for, by when, and whether it's done.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskView {
    #[serde(default)]
    pub to: Vec<String>,
    /// A day, `2027-01-31`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(default)]
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommentView {
    #[serde(flatten)]
    pub first: PostView,
    pub replies: Vec<PostView>,
    pub resolved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskView>,
    /// The shape it's on, and whether it's on some of its text. None for one on the slide.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<(u32, u32)>,
    /// The words it's on, or what's in the shape.
    pub quote: String,
    /// Those words or the shape are gone.
    pub lost: bool,
    /// Where its mark was put, in pixels from the corner of what it's on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<(f64, f64)>,
}

/// What a new comment would be on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Target {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<(u32, u32)>,
    /// The table's cell. PowerPoint has comments on a table only as a whole, so its mark goes on the cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<(u32, u32)>,
    pub quote: String,
}

/// What to do with a comment. `on` is the id of one that's there, and `post` that of a reply.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CommentOp {
    /// `id` is a new one: a GUID in braces, as PowerPoint's are.
    Add {
        target: Target,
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
    /// Adds or takes back `author`'s reaction to it or a reply.
    React {
        on: String,
        post: Option<String>,
        emoji: String,
        react: bool,
        author: String,
        date: String,
    },
    /// Makes it a task, changes the one it is, or without one has it be only a comment.
    Assign {
        on: String,
        task: Option<TaskView>,
        author: String,
        date: String,
    },
    /// Moves its mark, in pixels from the corner of what it's on.
    Place {
        on: String,
        x: f64,
        y: f64,
    },
}

fn words(frame: &Frame, (at, len): (u32, u32)) -> Option<String> {
    let text = comments::text(frame);
    let words = text.get(at as usize..at as usize + len as usize)?;
    Some(String::from_utf16_lossy(words).replace(['\r', '\u{b}'], "\n"))
}

/// What a shape says, or else what it's called.
fn says(frame: &Frame) -> String {
    let text = frame.paragraphs().iter().map(|p| p.plain_text()).filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n");
    let text = if text.is_empty() { frame.name.clone() } else { text };
    text.chars().take(200).collect()
}

fn table(frame: &Frame) -> Option<&Table> {
    match &frame.content {
        FrameContent::Table { table } => Some(table),
        _ => None,
    }
}

/// Where each row or column starts, and where the last one ends.
fn edges(sizes: impl Iterator<Item = Emu>) -> Vec<i64> {
    std::iter::once(0)
        .chain(sizes.scan(0, |at, v| {
            *at += v.0.max(0);
            Some(*at)
        }))
        .collect()
}

fn grid(table: &Table) -> (Vec<i64>, Vec<i64>) {
    (edges(table.rows.iter().map(|r| r.height.unwrap_or_default())), edges(table.columns.iter().copied()))
}

/// The cell a comment's mark is on, given how far from the table's corner that is, and how far it is into the cell.
fn cell_under(table: &Table, (x, y): (Emu, Emu)) -> Option<((usize, usize), (i64, i64))> {
    let (rows, columns) = grid(table);
    let find = |edges: &[i64], v: i64| edges.windows(2).position(|e| (e[0]..e[1]).contains(&v));
    let (r, c) = (find(&rows, y.0)?, find(&columns, x.0)?);
    let (r, c) = table.owner(r, c)?;
    Some(((r, c), (x.0 - columns[c], y.0 - rows[r])))
}

/// Has the marks on a table's cells go where the cells do in a change from `was`.
pub(super) fn follow_cells(was: &Slide, now: &mut Slide) {
    let marks = |s: &Slide| comments::list(s).any(|c| comments::place(c).is_some() && comments::anchor(c).frame.is_some());
    if !marks(now) {
        return;
    }
    let mut all: Vec<Element> = comments::list(now).cloned().collect();
    let mut moved = false;
    for c in &mut all {
        let (Some(id), Some(at)) = (comments::anchor(c).frame, comments::place(c)) else { continue };
        let of = |s: &Slide| find_frame(&s.frames, id).and_then(table).cloned();
        let Some((a, b)) = of(was).zip(of(now)).filter(|(a, b)| a != b) else { continue };
        let Some(((row, column), into)) = cell_under(&a, at) else { continue };
        // Rows and columns come and go at the end.
        if row >= b.rows.len() || column >= b.columns.len() {
            continue;
        }
        let (rows, columns) = grid(&b);
        let within = |v: i64, size: i64| v.min((size - 9525).max(0));
        let to = (
            Emu(columns[column] + within(into.0, columns[column + 1] - columns[column])),
            Emu(rows[row] + within(into.1, rows[row + 1] - rows[row])),
        );
        if to != at {
            comments::set_place(c, to);
            moved = true;
        }
    }
    if moved {
        origin_mut(now, |root| comments::put_list(root, all));
    }
}

/// A slide's comments, oldest first.
pub(super) fn views(slide: &Slide) -> Vec<CommentView> {
    let post = |p: &Element| PostView {
        id: comments::id(p).into(),
        author: comments::author(p).into(),
        date: comments::date(p),
        text: comments::said(p),
        reactions: comments::reactions(p).into_iter().map(|(emoji, by)| ReactionView { emoji, by }).collect(),
    };
    let view = |c: &Element| {
        let Anchor { frame: id, text } = comments::anchor(c);
        let frame = id.and_then(|id| find_frame(&slide.frames, id));
        let quote = text.zip(frame).and_then(|(at, f)| words(f, at)).filter(|q| !q.is_empty());
        let px = |v: Emu| v.0 as f64 / 9525.0;
        // The cell its mark is on.
        let cell = frame.and_then(table).zip(comments::place(c)).and_then(|(t, at)| {
            let ((r, c), _) = cell_under(t, at)?;
            Some(t.rows[r].cells[c].plain_text()).filter(|t| !t.trim().is_empty())
        });
        let quote = quote.or(cell);
        CommentView {
            first: post(c),
            replies: comments::replies(c).map(post).collect(),
            resolved: comments::resolved(c),
            task: comments::task(c).map(|t| TaskView { to: t.to, due: t.due, done: t.done }),
            frame: id.map(|id| id.to_string()),
            range: text,
            lost: id.is_some() && (frame.is_none() || text.is_some() && quote.is_none()),
            quote: quote.or_else(|| frame.map(says)).unwrap_or_default(),
            at: comments::place(c).map(|(x, y)| (px(x), px(y))),
        }
    };
    let mut out: Vec<CommentView> = comments::list(slide).map(view).collect();
    out.sort_by(|a, b| a.first.date.cmp(&b.first.date));
    out
}

pub(super) fn has_any(slide: &Slide) -> bool {
    comments::list(slide).next().is_some()
}

/// A slide's markup without its comments and animations, for merging the rest.
pub(super) fn silent(slide: &Slide) -> Origin {
    let animated = |r: &&Element| r.child(ns::P, "timing").is_some();
    let Some(root) = slide.origin.get().filter(|r| has_any(slide) || animated(r)) else { return slide.origin.clone() };
    let mut root = root.clone();
    root.remove_children(ns::P, "timing");
    comments::put_list(&mut root, Vec::new());
    Origin::new(root)
}

/// Gives `to`, a slide with two people's changes, the comments of both.
pub(super) fn merged(base: &Slide, ours: &Slide, theirs: &Slide, to: &mut Slide) {
    let all = comments::merged(base, theirs, ours, &to.frames);
    if !all.is_empty() {
        origin_mut(to, |root| comments::put_list(root, all));
    }
}

/// Leaves a slide the comments it has in `now`, whatever else is undone on it.
pub(super) fn keep(now: &Slide, to: &mut Slide) {
    if !has_any(now) && !has_any(to) {
        return;
    }
    let all: Vec<Element> = comments::list(now).cloned().collect();
    origin_mut(to, |root| comments::put_list(root, all));
    comments::follow_text(now, to);
}

/// Whether two slides' markup differs at most in which words comments are on, as when text before those is
/// typed.
pub(super) fn only_followed(was: &Slide, now: &Slide) -> bool {
    let without = |s: &Slide| {
        let mut root = s.origin.get()?.clone();
        for list in root.elements_mut().filter(|e| e.is(ns::P, "cmLst")).flat_map(|l| l.elements_mut()).flat_map(|c| c.elements_mut()) {
            list.remove_children(ns::AC, "txMk");
        }
        Some(root)
    };
    has_any(was) && has_any(now) && without(was).zip(without(now)).is_some_and(|(a, b)| a.same_content(&b))
}

/// Moves the marks of a slide's comments with a change of its size.
pub(super) fn resize(slide: &mut Slide, stretch: (f64, f64), scale: f64) {
    if !comments::list(slide).any(|c| comments::place(c).is_some()) {
        return;
    }
    let mut all: Vec<Element> = comments::list(slide).cloned().collect();
    for c in &mut all {
        let Some((x, y)) = comments::place(c) else { continue };
        let k = if comments::anchor(c).frame.is_some() { (scale, scale) } else { stretch };
        let by = |v: Emu, k: f64| Emu((v.0 as f64 * k).round() as i64);
        comments::set_place(c, (by(x, k.0), by(y, k.1)));
    }
    origin_mut(slide, |root| comments::put_list(root, all));
}

impl SlidesView {
    /// What a comment added now would be on: the words selected, or else the shape picked, or the slide.
    pub fn comment_target(&self) -> Target {
        let Some(slide) = self.shown() else { return Target::default() };
        let on =
            |id: u32| find_frame(&slide.frames, id).map(|f| Target { frame: Some(id.to_string()), quote: says(f), ..Default::default() });
        if let Some(e) = &self.sel.editing {
            let Some(target) = on(e.frame) else { return Target::default() };
            let (from, to) = e.sel.ordered();
            if let Some((at, t)) = e.cell.zip(find_frame(&slide.frames, e.frame).and_then(table)) {
                let said = t.rows.get(at.0 as usize).and_then(|r| r.cells.get(at.1 as usize)).map(|c| c.plain_text());
                let quote = said.filter(|t| !t.trim().is_empty()).unwrap_or(target.quote);
                return Target { cell: Some(at), quote, ..target };
            }
            let frame = find_frame(&slide.frames, e.frame).filter(|_| from != to);
            let range = frame.map(|f| (unit_at(f, &from), unit_at(f, &to))).map(|(a, b)| (a, b.saturating_sub(a)));
            let quote = frame.zip(range).and_then(|(f, range)| words(f, range)).filter(|q| !q.trim().is_empty());
            return match quote {
                Some(quote) => Target { range, quote, ..target },
                None => target,
            };
        }
        match self.sel.frames.as_slice() {
            [id] => on(*id).unwrap_or_default(),
            _ => Target::default(),
        }
    }

    /// Where the words are that comments on the active slide are on, each tagged with its place in the
    /// slide's list of them.
    pub fn commented_words(&mut self, host: &mut dyn Measurer) -> Vec<RangeBoxes> {
        let Some(slide) = self.slides().get(self.sel.active) else { return Vec::new() };
        let range = |c: &CommentView| {
            let f = find_frame(&slide.frames, c.frame.as_ref()?.parse().ok()?)?;
            let (at, len) = c.range.filter(|_| !c.lost && !c.resolved)?;
            Some((f.id, pos_at(f, at), pos_at(f, at + len)))
        };
        let (at, ranges): (Vec<usize>, Vec<_>) = views(slide).iter().enumerate().filter_map(|(i, c)| Some((i, range(c)?))).unzip();
        if ranges.is_empty() {
            return Vec::new();
        }
        let mut boxes = self.text_ranges(host, &ranges);
        for rect in boxes.iter_mut().flat_map(|b| &mut b.rects) {
            rect.0 = at[rect.0];
        }
        boxes
    }

    /// Adds, answers, changes, resolves, moves or deletes a comment on slide `index`.
    pub fn comment(&mut self, index: usize, op: &CommentOp) -> Result<(), String> {
        if index >= DESIGNS {
            return Err("Comments go on slides, not on layouts".into());
        }
        let Some(slide) = self.slides().get(index) else { return Err("That slide is gone".into()) };
        let mut all: Vec<Element> = comments::list(slide).cloned().collect();
        let said = |text: &str| if text.trim().is_empty() { Err("Write something first") } else { Ok(()) };
        fn find<'a>(all: &'a mut [Element], id: &str) -> Result<&'a mut Element, String> {
            all.iter_mut().find(|c| comments::id(c) == id).ok_or_else(|| "That comment is gone".into())
        }
        match op {
            CommentOp::Add { target, id, author, date, text } => {
                said(text)?;
                // The words can have moved while it was being written, or gone, and so can the shape.
                let frame = target.frame.as_ref().and_then(|id| find_frame(&slide.frames, id.parse().ok()?));
                let range = frame.zip(target.range).and_then(|(f, range)| {
                    if words(f, range).as_deref() == Some(&target.quote) {
                        return Some(range);
                    }
                    let (text, quote) = (comments::text(f), target.quote.replace('\n', "\r").encode_utf16().collect::<Vec<_>>());
                    let at = text.windows(quote.len().max(1)).position(|w| w == quote)?;
                    Some((at as u32, quote.len() as u32))
                });
                let on = frame.and_then(|f| comments::on_shape(&slide.frames, f.id, range)).unwrap_or_else(comments::on_slide);
                let mut made = comments::new(id, author, date, text, on);
                if let Some((t, (r, c))) = frame.and_then(table).zip(target.cell) {
                    let (rows, columns) = grid(t);
                    let (r, c) = (r as usize, c as usize);
                    if let (Some([y, bottom]), Some([x, end])) = (rows.get(r..r + 2), columns.get(c..c + 2)) {
                        // At the cell's right end, where there's most often room.
                        let x = (end - 44 * 9525).max(*x);
                        comments::set_place(&mut made, (Emu(x), Emu((y + 2 * 9525).min((bottom - 1).max(*y)))));
                    }
                }
                all.push(made);
            }
            CommentOp::Reply { on, id, author, date, text } => {
                said(text)?;
                comments::reply(find(&mut all, on)?, id, author, date, text);
            }
            CommentOp::Edit { on, post, text } => {
                said(text)?;
                let own = comments::find_mut(find(&mut all, on)?, post.as_ref().unwrap_or(on));
                comments::say(own.ok_or("That reply is gone")?, text);
            }
            CommentOp::Resolve { on, resolved } => comments::set_resolved(find(&mut all, on)?, *resolved),
            CommentOp::Delete { on, post } => match post.as_ref().filter(|p| *p != on) {
                Some(post) => comments::remove_reply(find(&mut all, on)?, post),
                None => {
                    find(&mut all, on)?;
                    all.retain(|c| comments::id(c) != on);
                }
            },
            CommentOp::React { on, post, emoji, react, author, date } => {
                if emoji.is_empty() || emoji.chars().count() > 16 {
                    return Err("That isn’t a reaction".into());
                }
                let uri = self.slides().iter().flat_map(comments::list).find_map(reactions_id).map(str::to_string);
                let id = comments::person(self.slides(), author);
                let own = comments::find_mut(find(&mut all, on)?, post.as_ref().unwrap_or(on)).ok_or("That reply is gone")?;
                comments::react(own, emoji, &Doer { name: author, id: &id, at: date }, *react, uri.as_deref());
            }
            CommentOp::Assign { on, task, author, date } => {
                let id = |name: &str| comments::person(self.slides(), name);
                let task = task.as_ref().map(|t| {
                    let mut to: Vec<String> = t.to.iter().map(|n| n.trim().replace('\n', " ")).filter(|n| !n.is_empty()).collect();
                    to.dedup();
                    comments::Task { to, due: t.due.clone(), done: t.done }
                });
                let day = |d: &String| {
                    d.len() == 10 && d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
                };
                if !task.as_ref().and_then(|t| t.due.as_ref()).is_none_or(day) {
                    return Err("That isn’t a day".into());
                }
                let ids: Vec<String> = task.iter().flat_map(|t| &t.to).map(|n| id(n)).collect();
                let own = id(author);
                comments::set_task(find(&mut all, on)?, task.as_ref(), &ids, &Doer { name: author, id: &own, at: date });
            }
            CommentOp::Place { on, x, y } => {
                let emu = |v: f64| super::commands::px_emu(v.clamp(-10_000.0, 10_000.0));
                comments::set_place(find(&mut all, on)?, (emu(*x), emu(*y)));
            }
        }
        self.change_slide(index, None, |s| origin_mut(s, |root| comments::put_list(root, all)));
        Ok(())
    }
}

/// The extension a thread has reactions in.
fn reactions_id(comment: &Element) -> Option<&str> {
    std::iter::once(comment).chain(comments::replies(comment)).find_map(comments::reactions_id)
}

/// A place in a text box's text, as [`comments::text`] counts it.
fn unit_at(frame: &Frame, at: &Pos) -> u32 {
    let mut before = frame.clone();
    let office_core::model::FrameContent::Shape { text: Some(body), .. } = &mut before.content else { return 0 };
    body.paragraphs.truncate(at.path.block() as usize + 1);
    if let Some(p) = body.paragraphs.last_mut() {
        let i = office_engine::text::boundary(p, at.offset);
        p.content.truncate(i);
    }
    comments::text(&before).len() as u32
}

/// The place [`unit_at`] counts to `unit`.
fn pos_at(frame: &Frame, unit: u32) -> Pos {
    let paragraphs = frame.paragraphs();
    let mut left = unit as usize;
    for (i, p) in paragraphs.iter().enumerate() {
        let mut offset = 0;
        for inline in &p.content {
            let (units, bytes) = match inline {
                Inline::Text(r) => {
                    if let Some((at, _)) = r.text.char_indices().zip(ends(&r.text)).find(|(_, end)| *end > left).map(|(c, _)| c) {
                        return Pos::new(Path::top(i as u32), offset + at as u32);
                    }
                    (r.text.encode_utf16().count(), r.text.len() as u32)
                }
                Inline::Raw { xml } if xml.is(ns::A, "fld") => {
                    let said = xml.child(ns::A, "t").map(Element::text).unwrap_or_default();
                    (said.encode_utf16().count(), office_engine::text::inline_len(inline))
                }
                _ => (0, office_engine::text::inline_len(inline)),
            };
            if left < units {
                return Pos::new(Path::top(i as u32), offset);
            }
            left -= units;
            offset += bytes;
        }
        if left == 0 || i + 1 == paragraphs.len() {
            return Pos::new(Path::top(i as u32), offset);
        }
        left -= 1;
    }
    Pos::start()
}

/// How many UTF-16 units there are up to the end of each character.
fn ends(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.chars().scan(0, |n, c| {
        *n += c.len_utf16();
        Some(*n)
    })
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
