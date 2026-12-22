//! Comments in a document that's shared with other copies.
//!
//! While a document isn't shared, the page keeps its comments (`src/editors/docx/Comments.tsx`).
//! Once it is, the engine does, so that every copy has the same ones: what each says and whether
//! it's resolved or deleted, and where its text is. A comment isn't in the document's text or its
//! undo steps, so commenting never conflicts with someone typing in the same paragraph. It goes
//! as the change's extra (`{ "comment": … }`), in a change of its own.
//!
//! [`Comments::settled`] is what the relay's changes come to, one after another: each moves the
//! comments past its steps and then does what it says to them. Every copy works that out alike.
//! [`Comments::now`] is that with this copy's own changes on top, which is what's shown.
//!
//! The file's own comments are read by the page. Here they're only a place in the text, and what
//! was done to them since.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use office_core::model::{Block, Body, Inline, Paragraph};
use office_core::xml::{ns, Element, Node};
use office_engine::collab;
use office_engine::edit::Splice;
use office_engine::pos::{self, Path, Pos};
use office_engine::text::{self, OBJECT};
use serde::Deserialize;
use serde_json::{json, Value};

use super::history::para_id;
use super::{StoryId, WStep, WordView};
use crate::{word, word_mut};

/// A comment or reply made while shared.
#[derive(Clone, Debug, PartialEq)]
struct Note {
    /// Names the copy that made it, so two copies can't pick the same.
    id: String,
    /// The comment it answers.
    root: Option<String>,
    /// The Word id of its paragraph, which a file ties replies and resolved comments together by.
    para: String,
    author: String,
    date: String,
    text: String,
}

/// What was done to a comment, the file's or one made here.
#[derive(Clone, Debug, Default, PartialEq)]
struct State {
    deleted: bool,
    resolved: Option<bool>,
}

/// The comments of a shared document.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Table {
    /// Those made while shared, in the order the relay put them.
    notes: Arc<Vec<Note>>,
    state: BTreeMap<String, State>,
    /// Where each comment's text is, by the comment's id. Replies made while shared have none.
    places: BTreeMap<String, Place>,
    /// The latest paragraphs split off another, by id, each with the one it was split off: where
    /// a comment made before the split arrives ([`place_of`]).
    splits: Arc<VecDeque<(String, String)>>,
}

/// How many splits are kept. A comment is seldom more than a few changes behind.
const SPLITS: usize = 512;

/// The stretch of text a comment is on.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    from: Pos,
    to: Pos,
    /// What it says, without its objects. Once it's gone, what it said.
    quote: Arc<str>,
    /// What it said before part of it (or all of it) went, to find it when it comes back.
    before: Option<Arc<str>>,
    /// All of the text is gone. The comment stays, at the point where the text was.
    lost: bool,
}

pub(crate) struct Comments {
    settled: Arc<Table>,
    now: Arc<Table>,
    /// The file's comments that had no marker in the text when sharing started.
    unmarked: BTreeSet<String>,
    tag: String,
    /// The number of the last comment this copy made.
    count: u64,
    /// Goes up when a comment changes, and when one only moves, for the page.
    version: (u64, u64),
}

/// A comment command from the page. Offsets are in UTF-16 units.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum CommentCmd {
    Post {
        path: Vec<u32>,
        start: u32,
        end: u32,
        author: String,
        date: String,
        text: String,
    },
    Reply {
        thread: String,
        author: String,
        date: String,
        text: String,
    },
    Resolve {
        id: String,
        on: bool,
    },
    /// `undo` takes back a comment just made here: it stays if someone has answered it.
    Delete {
        id: String,
        #[serde(default)]
        undo: bool,
    },
    Restore {
        id: String,
    },
}

fn without_objects(s: &str) -> String {
    s.chars().filter(|c| *c != OBJECT).collect()
}

/// Some neighboring blocks' text, a line feed between paragraphs, and where each paragraph is.
struct Stream {
    /// Path from the block list, start, length.
    paras: Vec<(Vec<u32>, usize, usize)>,
    text: String,
}

impl Stream {
    fn of(blocks: &[Block]) -> Stream {
        fn walk(blocks: &[Block], at: &mut Vec<u32>, out: &mut Stream) {
            for (i, b) in blocks.iter().enumerate() {
                at.push(i as u32);
                match b {
                    Block::Paragraph(p) => {
                        if !out.paras.is_empty() {
                            out.text.push('\n');
                        }
                        let text = text::flat(p).text;
                        out.paras.push((at.clone(), out.text.len(), text.len()));
                        out.text.push_str(&text);
                    }
                    Block::Table(t) => {
                        for (r, row) in t.rows.iter().enumerate() {
                            for (c, cell) in row.cells.iter().enumerate() {
                                at.extend([r as u32, c as u32]);
                                walk(&cell.blocks, at, out);
                                at.truncate(at.len() - 2);
                            }
                        }
                    }
                    Block::Raw { .. } => {}
                }
                at.pop();
            }
        }
        let mut out = Stream { paras: Vec::new(), text: String::new() };
        walk(blocks, &mut Vec::new(), &mut out);
        out
    }

    fn index(&self, path: &[u32], offset: u32) -> usize {
        match self.paras.binary_search_by(|(p, ..)| p.as_slice().cmp(path)) {
            Ok(i) => self.paras[i].1 + (offset as usize).min(self.paras[i].2),
            Err(i) => self.paras.get(i).map_or(self.text.len(), |p| p.1),
        }
    }

    fn pos(&self, s: &Splice, at: usize) -> Pos {
        let i = self.paras.partition_point(|(_, start, _)| *start <= at);
        let mut path = s.container.clone();
        let Some((p, start, len)) = i.checked_sub(1).map(|i| &self.paras[i]) else {
            path.push(s.index);
            return Pos::new(Path(path), 0);
        };
        path.push(s.index + p[0]);
        path.extend(&p[1..]);
        Pos::new(Path(path), (at - start).min(*len) as u32)
    }
}

/// A splice's text before and after: `was[head..was_end]` became `now[head..now_end]`.
struct Cut<'a> {
    s: &'a Splice,
    was: Stream,
    now: Stream,
    head: usize,
    was_end: usize,
    now_end: usize,
}

enum Side {
    /// Before the splice, or in another list.
    Out,
    Inside(usize),
    /// In a block after it, which moves by as many as it added.
    After,
}

impl<'a> Cut<'a> {
    fn new(s: &'a Splice) -> Cut<'a> {
        let (was, now) = (Stream::of(&s.removed), Stream::of(&s.inserted));
        let (a, b) = (was.text.as_str(), now.text.as_str());
        let mut head = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
        while !a.is_char_boundary(head) || !b.is_char_boundary(head) {
            head -= 1;
        }
        let rest = a.len().min(b.len()) - head;
        let mut tail = a.bytes().rev().zip(b.bytes().rev()).take(rest).take_while(|(x, y)| x == y).count();
        while !a.is_char_boundary(a.len() - tail) || !b.is_char_boundary(b.len() - tail) {
            tail -= 1;
        }
        let (was_end, now_end) = (a.len() - tail, b.len() - tail);
        Cut { s, was, now, head, was_end, now_end }
    }

    fn side(&self, p: &Pos) -> Side {
        let level = self.s.container.len();
        if p.path.0.len() <= level || p.path.0[..level] != self.s.container[..] {
            return Side::Out;
        }
        let b = p.path.0[level];
        if b < self.s.index {
            Side::Out
        } else if b >= self.s.index + self.s.removed.len() as u32 {
            Side::After
        } else {
            let mut path = p.path.0[level..].to_vec();
            path[0] -= self.s.index;
            Side::Inside(self.was.index(&path, p.offset))
        }
    }

    fn past(&self, at: usize) -> usize {
        at + self.now_end - self.was_end
    }

    /// Where a comment that started at `at` starts: text put in right before it isn't in it.
    fn start(&self, at: usize) -> usize {
        if at < self.head || at == self.head && self.was_end > self.head {
            at
        } else if at >= self.was_end {
            self.past(at)
        } else {
            self.now_end
        }
    }

    /// Where one that ended at `at` ends: text put in right after it isn't in it either.
    fn end(&self, at: usize) -> usize {
        if at <= self.head {
            at
        } else if at >= self.was_end {
            self.past(at)
        } else {
            self.head
        }
    }

    /// The paragraphs that have text of one it took out but aren't it, each with that one: what
    /// Enter, or putting something in the middle, splits off.
    fn splits(&self) -> Vec<(String, String)> {
        let id = |blocks: &[Block], path: &[u32]| pos::para(blocks, &Path(path.to_vec())).and_then(para_id).map(str::to_string);
        let was: Vec<Option<String>> = self.was.paras.iter().map(|(p, ..)| id(&self.s.removed, p)).collect();
        let split = |(path, start, len): &(Vec<u32>, usize, usize)| {
            let new = id(&self.s.inserted, path).filter(|n| !was.iter().flatten().any(|w| w == n))?;
            // Some text in it that was there before, and where.
            let kept = (*start).max(self.now_end);
            let at = if kept < start + len {
                kept + self.was_end - self.now_end
            } else {
                Some(*start).filter(|s| *s < self.head && *len > 0)?
            };
            let from = self.was.paras.partition_point(|(_, start, _)| *start <= at).checked_sub(1)?;
            Some((new, was[from].clone()?))
        };
        self.now.paras.iter().filter_map(split).collect()
    }

    /// `quote` in the text after the splice, in or across what it put in. With `near`, a place
    /// (from, to) it has to touch.
    fn find(&self, quote: &str, near: Option<(usize, usize)>) -> Option<(usize, usize)> {
        if quote.trim().is_empty() {
            return None;
        }
        // Each byte's place once objects are left out.
        let mut plain = String::with_capacity(self.now.text.len());
        let mut at = Vec::with_capacity(self.now.text.len() + 1);
        for (i, c) in self.now.text.char_indices().filter(|(_, c)| *c != OBJECT) {
            plain.push(c);
            at.resize(plain.len(), i);
        }
        let far = |(from, to): &(usize, usize)| near.map_or(0, |(a, _)| from.abs_diff(a).min(to.abs_diff(a)));
        plain
            .match_indices(quote)
            .map(|(i, q)| {
                let last = q.chars().next_back().map_or(1, char::len_utf8);
                (at[i], at[i + q.len() - 1] + last)
            })
            .filter(|&(from, to)| from < self.now_end && to > self.head)
            .filter(|&(from, to)| near.is_none_or(|(a, b)| from <= b && to >= a))
            .min_by_key(far)
    }

    /// Whether what was put in is enough to say that `quote` in it is a comment's text put
    /// somewhere else, rather than someone typing the same words.
    fn brings(&self, quote: &str) -> bool {
        let put = self.now.text.get(self.head..self.now_end).unwrap_or("");
        quote.chars().count() >= 8 || without_objects(put).trim() == quote.trim()
    }
}

impl Place {
    fn is_point(&self) -> bool {
        self.from == self.to
    }

    /// Moves past a splice. Returns whether the text it's on may have changed.
    fn follow(&mut self, cut: &Cut) -> bool {
        let (from, to) = (cut.side(&self.from), cut.side(&self.to));
        let level = cut.s.container.len();
        let shift = |p: &mut Pos| {
            let b = &mut p.path.0[level];
            *b = *b + cut.s.inserted.len() as u32 - cut.s.removed.len() as u32;
        };
        // Where it is in the text after the splice, for finding text that comes back beside it.
        let mut near = None;
        let at = self.from.path.0.get(level).copied().unwrap_or(0);
        let beside = !matches!(from, Side::Inside(_))
            && self.from.path.0.starts_with(&cut.s.container)
            && at + 1 >= cut.s.index
            && at <= cut.s.index + cut.s.removed.len() as u32;
        let mut touched = true;
        match (from, to) {
            (Side::Inside(a), Side::Inside(b)) if self.is_point() => {
                let at = cut.end(a.min(b));
                self.from = cut.now.pos(cut.s, at);
                self.to = self.from.clone();
                near = Some((at, at));
            }
            (Side::Inside(a), Side::Inside(b)) => {
                let put = &cut.now.text[cut.head..cut.now_end];
                let starts = cut.head <= a && cut.was_end > a;
                let ends = cut.head < b && cut.was_end >= b;
                let (mut x, mut y) = (cut.start(a), cut.end(b));
                // Going on with a word typed over the comment's.
                if self.before.is_some() && cut.head == b && cut.was_end == b && !put.contains(char::is_whitespace) {
                    y = cut.now_end;
                }
                if starts || ends {
                    self.before.get_or_insert_with(|| self.quote.clone());
                } else if cut.head < b && cut.was_end > a {
                    self.before = None;
                }
                if x >= y {
                    // All of it was in what was replaced. In a paragraph that's still one, it's
                    // on what the paragraph says there now.
                    let rewritten = cut.s.removed.len() == 1
                        && matches!((cut.s.removed.as_slice(), cut.s.inserted.as_slice()), ([Block::Paragraph(_)], [Block::Paragraph(_)]))
                        && !without_objects(put).trim().is_empty();
                    (x, y) = if rewritten { (cut.head, cut.now_end) } else { (cut.head, cut.head) };
                    self.lost = !rewritten;
                }
                self.from = cut.now.pos(cut.s, x);
                self.to = if x == y { self.from.clone() } else { cut.now.pos(cut.s, y) };
                near = Some((x, y));
            }
            (a, b) => {
                touched = matches!(a, Side::Inside(_)) || matches!(b, Side::Inside(_)) || matches!((&a, &b), (Side::Out, Side::After));
                // It runs over an end of the splice: what's outside stays its own.
                match a {
                    Side::Inside(a) => self.from = cut.now.pos(cut.s, cut.start(a)),
                    Side::After => shift(&mut self.from),
                    Side::Out => {}
                }
                match b {
                    Side::Inside(b) => self.to = cut.now.pos(cut.s, cut.end(b)),
                    Side::After => shift(&mut self.to),
                    Side::Out => {}
                }
            }
        }
        if let Some(quote) = self.before.clone().filter(|_| cut.now_end > cut.head) {
            let found = near.and_then(|near| cut.find(&quote, Some(near)));
            let found = found.or_else(|| cut.find(&quote, None).filter(|_| self.lost && (beside || cut.brings(&quote))));
            if let Some(found) = found {
                self.put(cut, found);
                touched = true;
            }
        }
        touched
    }

    fn put(&mut self, cut: &Cut, (from, to): (usize, usize)) {
        self.from = cut.now.pos(cut.s, from);
        self.to = cut.now.pos(cut.s, to);
        self.before = None;
        self.lost = false;
    }

    /// Keeps it on paragraphs the document has, and notes what it says now if that may have
    /// changed.
    fn settle(&mut self, blocks: &[Block], touched: bool) {
        for p in [&mut self.from, &mut self.to] {
            if pos::para(blocks, &p.path).is_none() {
                *p = nearest(blocks, &p.path);
            }
        }
        if self.lost || self.to < self.from {
            self.to = self.from.clone();
        }
        if touched && !self.lost {
            let now = if self.from < self.to { without_objects(&text_between(blocks, &self.from, &self.to)) } else { String::new() };
            // One on no text, such as a picture, has none to lose.
            if now.trim().is_empty() && !self.quote.trim().is_empty() {
                self.lost = true;
                self.to = self.from.clone();
            } else if *now != *self.quote {
                self.quote = now.into();
            }
        }
        if self.lost {
            let said = self.before.get_or_insert_with(|| self.quote.clone());
            self.quote = said.clone();
        }
    }
}

/// The start of the first paragraph at or after `path`'s place, or the end of the last before it.
fn nearest(blocks: &[Block], path: &Path) -> Pos {
    let mut path = path.0.clone();
    while !path.is_empty() {
        let at = path.pop().unwrap_or(0);
        if let Some(p) = pos::first_para_from(blocks, &path, at) {
            return Pos::new(p, 0);
        }
        if let Some(p) = pos::last_para_upto(blocks, &path, at) {
            let end = pos::para(blocks, &p).map_or(0, text::len);
            return Pos::new(p, end);
        }
        // Not in this list: beside the table it was in.
        path.truncate(path.len().saturating_sub(2));
    }
    pos::story_start(blocks).unwrap_or_else(Pos::start)
}

/// Each paragraph from `from` to `to`, with the part of it between them.
fn pieces(blocks: &[Block], from: &Pos, to: &Pos) -> Vec<(Path, String, usize, usize)> {
    let mut out = Vec::new();
    for path in pos::paras_between(blocks, &from.path, &to.path) {
        let Some(p) = pos::para(blocks, &path) else { continue };
        let text = text::flat(p).text;
        let a = if path == from.path { (from.offset as usize).min(text.len()) } else { 0 };
        let b = if path == to.path { (to.offset as usize).min(text.len()) } else { text.len() };
        out.push((path, text, a, b.max(a)));
    }
    out
}

fn text_between(blocks: &[Block], from: &Pos, to: &Pos) -> String {
    let parts: Vec<String> = pieces(blocks, from, to).into_iter().map(|(_, text, a, b)| text.get(a..b).unwrap_or("").to_string()).collect();
    parts.join("\n")
}

/// Moves every comment past a change's steps, which are in `blocks` already. Returns whether they
/// changed a paragraph with a comment's marker, or that saving would put one in.
fn follow_steps(table: &mut Arc<Table>, steps: &[WStep], blocks: &[Block]) -> bool {
    for s in steps {
        let WStep::Text(StoryId::Body, s) = s else { continue };
        let splits = if !s.removed.is_empty() && s.inserted.len() > s.removed.len() { Cut::new(s).splits() } else { Vec::new() };
        if !splits.is_empty() {
            let all = Arc::make_mut(&mut Arc::make_mut(table).splits);
            all.extend(splits);
            all.drain(..all.len().saturating_sub(SPLITS));
        }
    }
    if table.places.is_empty() {
        return false;
    }
    // In any story: a note's or a header's comments have their markers there.
    let mut any =
        steps.iter().any(|s| matches!(s, WStep::Text(_, s) if s.removed.iter().chain(&s.inserted).any(|b| has_marker(b, &|_| true))));
    let cuts: Vec<Cut> = steps
        .iter()
        .filter_map(|s| match s {
            WStep::Text(StoryId::Body, s) => Some(Cut::new(s)),
            _ => None,
        })
        .collect();
    if cuts.is_empty() {
        return any;
    }
    for place in Arc::make_mut(table).places.values_mut() {
        let was_lost = place.lost;
        let mut touched = false;
        for cut in &cuts {
            touched |= place.follow(cut);
        }
        // Text moved by one change that puts it in at the new place before taking it out.
        if place.lost && !was_lost {
            let quote = place.before.clone().unwrap_or_else(|| place.quote.clone());
            for (i, cut) in cuts.iter().enumerate() {
                let Some(found) = cut.find(&quote, None).filter(|_| cut.brings(&quote)) else { continue };
                let mut moved = place.clone();
                moved.put(cut, found);
                for c in &cuts[i + 1..] {
                    moved.follow(c);
                }
                if !moved.lost {
                    *place = moved;
                    break;
                }
            }
        }
        place.settle(blocks, touched);
        any |= touched;
    }
    any
}

impl Table {
    fn note(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    fn is_deleted(&self, id: &str) -> bool {
        self.state.get(id).is_some_and(|s| s.deleted)
    }

    /// The replies to `id` made while shared that aren't deleted.
    fn replies<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a str> {
        self.notes.iter().filter(move |n| n.root.as_deref() == Some(id)).map(|n| n.id.as_str()).filter(|r| !self.is_deleted(r))
    }

    fn state(&mut self, id: &str) -> &mut State {
        self.state.entry(id.to_string()).or_default()
    }

    /// Does what a change says to a comment. Doing it twice comes to the same.
    fn apply(&mut self, op: &Value, blocks: &[Block]) {
        let Some(id) = op["id"].as_str() else { return };
        let root = self.note(id).and_then(|n| n.root.clone());
        match op["do"].as_str() {
            Some("add") => {
                let word = |k: &str| op[k].as_str().unwrap_or("").to_string();
                let root = op["root"].as_str().map(str::to_string);
                if self.note(id).is_none() {
                    if root.is_none() {
                        self.places.insert(id.to_string(), place_of(&op["at"], blocks, &self.splits));
                    }
                    let note = Note {
                        id: id.to_string(),
                        root: root.clone(),
                        para: word("para"),
                        author: word("author"),
                        date: word("date"),
                        text: word("text"),
                    };
                    Arc::make_mut(&mut self.notes).push(note);
                }
                // An answer to a comment its author hadn't seen deleted brings the comment back.
                if let Some(root) = root {
                    self.state(&root).deleted = false;
                }
            }
            Some("resolve") => self.state(id).resolved = op["on"].as_bool(),
            Some("delete") => {
                // Nor does deleting a comment take away an answer its author hadn't seen.
                let seen = op["seen"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                if self.replies(id).all(|r| seen.iter().any(|s| s == r)) {
                    self.state(id).deleted = true;
                }
            }
            Some("restore") => {
                self.state(id).deleted = false;
                if let Some(root) = root {
                    self.state(&root).deleted = false;
                }
            }
            _ => {}
        }
    }
}

/// The id of the first paragraph in a block.
fn first_id(b: &Block) -> Option<&str> {
    match b {
        Block::Paragraph(p) => para_id(p),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks).find_map(first_id),
        Block::Raw { .. } => None,
    }
}

/// Where a comment made in a paragraph is, as sent: the paragraph with what it says, and which one
/// comes after it, so what's between them elsewhere was split off it.
fn sent_place(blocks: &[Block], path: &Path, (from, to): (usize, usize)) -> Option<Value> {
    let p = pos::para(blocks, path)?;
    let next = pos::blocks_at(blocks, path.container())?.get(path.block() as usize + 1).and_then(first_id);
    Some(json!({ "para": para_id(p), "next": next, "path": path.0, "from": from, "to": to, "text": text::flat(p).text }))
}

/// Where a new comment's text is here ([`sent_place`]): its paragraph may have changed, moved or
/// gone since the copy that made it sent it.
fn place_of(at: &Value, blocks: &[Block], splits: &VecDeque<(String, String)>) -> Place {
    let said = at["text"].as_str().unwrap_or("");
    let offset = |k: &str| (at[k].as_u64().unwrap_or(0) as usize).min(said.len());
    let (a, b) = (offset("from"), offset("to"));
    let quote: Arc<str> = without_objects(said.get(a..b).unwrap_or("")).into();
    let path = Path(serde_json::from_value(at["path"].clone()).unwrap_or_default());
    let paras: Vec<Path> = Stream::of(blocks).paras.into_iter().map(|(p, ..)| Path(p)).collect();
    let para = |p: &Path| pos::para(blocks, p);
    // The paragraph, and those split off it or off one that was.
    let mut own: Vec<&str> = at["para"].as_str().into_iter().collect();
    for (new, from) in splits {
        if own.contains(&from.as_str()) {
            own.push(new);
        }
    }
    let is_own = |p: &Paragraph| para_id(p).is_some_and(|id| own.contains(&id));
    // Something put in at its start takes its place, and leaves only what was split off. Those from
    // before the comment was made come after the paragraph that came next.
    let with_id = |id: &str| paras.iter().find(|p| para(p).and_then(para_id) == Some(id));
    let next = at["next"].as_str();
    let end = next.and_then(with_id);
    let part = |p: &&Path| (next.is_none() || end.is_some_and(|e| *p < e)) && para(p).is_some_and(is_own);
    let there = at["para"].as_str().and_then(with_id).or_else(|| paras.iter().find(part));
    let mut place =
        Place { from: Pos::new(path.clone(), a as u32), to: Pos::new(path, b as u32), quote, before: None, lost: there.is_none() };
    if let Some((path, list)) = there.and_then(|p| Some((p, pos::blocks_at(blocks, p.container())?))) {
        place.from.path = path.clone();
        place.to.path = path.clone();
        // Someone may have split it since: then it's all up to the last part.
        let i = path.block() as usize;
        let next = match next {
            Some(next) => (i + 1..list.len()).find(|&j| first_id(&list[j]) == Some(next)).unwrap_or(i + 1),
            None => list.len(),
        };
        let last = (i..next).rev().find(|&j| matches!(&list[j], Block::Paragraph(p) if is_own(p))).unwrap_or(i);
        let s = Splice {
            container: path.container().to_vec(),
            index: path.block(),
            removed: vec![Block::Paragraph(Paragraph::text(said))],
            inserted: list[i..=last].to_vec(),
        };
        let cut = Cut::new(&s);
        place.follow(&cut);
        if let Some(found) = cut.find(&place.quote, None).filter(|_| place.lost) {
            place.put(&cut, found);
        }
    }
    if place.lost {
        // Joined to another, or moved: the nearest paragraph that has all of it, or what it's on.
        let near = place.from.path.0.first().copied().unwrap_or(0);
        let find = |what: &str, a: usize| {
            let (what, a) = (Some(what).filter(|w| w.chars().count() >= 3)?, a as u32);
            let found = paras.iter().filter_map(|p| Some((p, text::flat(para(p)?).text.find(what)? as u32)));
            let (p, at) = found.min_by_key(|(p, _)| p.0.first().map(|b| b.abs_diff(near)))?;
            Some(Pos::new(p.clone(), at + a))
        };
        let len = if place.quote.is_empty() { 0 } else { b.saturating_sub(a) as u32 };
        let whole = find(said, a).map(|from| (from, len));
        if let Some((from, len)) = whole.or_else(|| Some((find(&place.quote, 0)?, place.quote.len() as u32))) {
            place.to = Pos::new(from.path.clone(), from.offset + len);
            place.from = from;
            place.before = None;
            place.lost = false;
        }
    }
    place.settle(blocks, true);
    place
}

/// Which marker of which comment `xml` is: `commentRangeStart`, `commentRangeEnd` or
/// `commentReference`.
fn marker(xml: &Element) -> Option<(&str, &str)> {
    let known = xml.in_ns(ns::W) && matches!(xml.local.as_str(), "commentRangeStart" | "commentRangeEnd" | "commentReference");
    known.then_some(())?;
    Some((xml.local.as_str(), xml.attr_ns(ns::W, "id")?))
}

/// The markers in `xml`, and whether each is in a paragraph of its own there, such as a text
/// box's. A reference is in a run, which can have text too, or be in a tracked change.
fn markers<'a>(xml: &'a Element, inside: bool, out: &mut Vec<(&'a str, &'a str, bool)>) {
    if let Some((local, id)) = marker(xml) {
        out.push((local, id, inside));
    }
    xml.elements().for_each(|e| markers(e, inside || xml.is(ns::W, "p"), out));
}

/// Takes the markers of the comments `gone` out of `xml`, and what held nothing else. Returns
/// whether `xml` itself is left with nothing.
pub(crate) fn unmark(xml: &mut Element, gone: &dyn Fn(&str) -> bool) -> bool {
    if marker(xml).is_some_and(|(_, id)| gone(id)) {
        return true;
    }
    let before = xml.children.len();
    xml.children.retain_mut(|n| if let Node::Element(e) = n { !unmark(e, gone) } else { true });
    let holder = xml.in_ns(ns::W) && matches!(xml.local.as_str(), "r" | "ins" | "del");
    holder && xml.children.len() < before && xml.elements().all(|e| e.is(ns::W, "rPr"))
}

pub(super) fn has_marker(b: &Block, of: &dyn Fn(&str) -> bool) -> bool {
    let has = |xml: &Element| {
        let mut found = Vec::new();
        markers(xml, false, &mut found);
        found.iter().any(|(_, id, _)| of(id))
    };
    match b {
        Block::Paragraph(p) => p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if has(xml))),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks).any(|b| has_marker(b, of)),
        Block::Raw { xml, .. } => has(xml),
    }
}

/// The markers of the answers `to` each comment, to go right after `xml` when that's one of the
/// comment's, or a run with one. Those of markers further in are put there.
fn answer(xml: &mut Element, to: &BTreeMap<String, Vec<String>>) -> Vec<Element> {
    let run = xml.is(ns::W, "r");
    let mut after = Vec::new();
    for el in [&*xml].into_iter().filter(|_| !run).chain(xml.elements().filter(|_| run)) {
        let Some((local, id)) = marker(el) else { continue };
        for reply in to.get(id).into_iter().flatten() {
            let Inline::Raw { xml } = marker_xml(local, reply) else { continue };
            after.push(xml);
        }
    }
    for n in std::mem::take(&mut xml.children) {
        let Node::Element(mut e) = n else {
            xml.children.push(n);
            continue;
        };
        // A run's own are put after the run.
        let more = if run && marker(&e).is_some() { Vec::new() } else { answer(&mut e, to) };
        xml.children.push(Node::Element(e));
        xml.children.extend(more.into_iter().map(Node::Element));
    }
    after
}

fn answer_in(blocks: &mut [Block], to: &BTreeMap<String, Vec<String>>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for mut i in std::mem::take(&mut p.content) {
                    let more = if let Inline::Raw { xml } = &mut i { answer(xml, to) } else { Vec::new() };
                    p.content.push(i);
                    p.content.extend(more.into_iter().map(|xml| Inline::Raw { xml }));
                }
            }
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| answer_in(&mut c.blocks, to)),
            // One that's a marker itself is marked anew instead (`Marked::between`).
            Block::Raw { xml, .. } => drop(answer(xml, to)),
        }
    }
}

fn marker_xml(local: &str, id: &str) -> Inline {
    let el = Element::new(ns::W, local).with_attr(ns::W, "id", id);
    Inline::Raw { xml: if local == "commentReference" { Element::new(ns::W, "r").with_child(el) } else { el } }
}

/// A comment as the document's markers have it.
struct Marked {
    place: Place,
    /// It has the reference that Word goes by.
    whole: bool,
    /// Its markers are in something kept as it is, such as a text box: its place is that.
    inside: bool,
    /// One of them is between paragraphs.
    between: bool,
}

/// What marking the comments for saving changed, to put back once it's written.
#[derive(Default)]
pub(super) struct Unmarked {
    /// The body's blocks as they were, and whether each was taken out.
    body: Vec<(usize, Block, bool)>,
    /// The footnotes and endnotes, and the headers and footers.
    notes: Vec<(usize, Vec<Block>)>,
    headers: Vec<(usize, Vec<Block>)>,
}

/// Each piece of markup in `blocks` that's kept as it is: where it is, and its length.
fn each_raw<'a>(blocks: &'a [Block], at: &mut Vec<u32>, f: &mut dyn FnMut(Pos, u32, &'a Element)) {
    for (i, b) in blocks.iter().enumerate() {
        at.push(i as u32);
        match b {
            Block::Paragraph(p) => {
                let mut offset = 0;
                for i in &p.content {
                    let len = text::inline_len(i);
                    if let Inline::Raw { xml } = i {
                        f(Pos::new(Path(at.clone()), offset), len, xml);
                    }
                    offset += len;
                }
            }
            Block::Table(t) => {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.cells.iter().enumerate() {
                        at.extend([r as u32, c as u32]);
                        each_raw(&cell.blocks, at, f);
                        at.truncate(at.len() - 2);
                    }
                }
            }
            Block::Raw { xml, .. } => f(Pos::new(Path(at.clone()), 0), 0, xml),
        }
        at.pop();
    }
}

/// The comments that have markers in `blocks`.
fn marked(blocks: &[Block]) -> BTreeMap<String, Marked> {
    // The first of each marker counts.
    let mut ends: BTreeMap<String, ([Option<Pos>; 3], bool, bool)> = BTreeMap::new();
    each_raw(blocks, &mut Vec::new(), &mut |at, len, xml| {
        let mut found = Vec::new();
        markers(xml, false, &mut found);
        for (local, id, inside) in found {
            let after = Pos::new(at.path.clone(), at.offset + len);
            // One between paragraphs ends at the one before it.
            let before = || {
                let p = pos::last_para_upto(blocks, at.path.container(), at.path.block())?;
                let end = pos::para(blocks, &p).map_or(0, text::len);
                Some(Pos::new(p, end))
            };
            let (slot, pos) = match local {
                "commentRangeEnd" if !inside && pos::para(blocks, &at.path).is_none() => (1, before().unwrap_or_else(|| at.clone())),
                "commentRangeStart" if !inside && marker(xml).is_some() => (0, after),
                "commentRangeStart" => (0, at.clone()),
                "commentRangeEnd" if !inside && marker(xml).is_none() => (1, after),
                "commentRangeEnd" => (1, at.clone()),
                _ => (2, at.clone()),
            };
            let (slots, all_inside, between) = ends.entry(id.to_string()).or_insert_with(|| (Default::default(), true, false));
            slots[slot].get_or_insert(pos);
            *all_inside &= inside;
            *between |= marker(xml).is_some() && pos::para(blocks, &at.path).is_none();
        }
    });
    let place = |([start, end, mark], inside, between): ([Option<Pos>; 3], bool, bool)| {
        let whole = mark.is_some();
        let from = start.clone().or(mark).or(end.clone())?;
        let to = match (start, end) {
            (Some(_), Some(end)) => end,
            (Some(_), None) => Pos::new(from.path.clone(), pos::para(blocks, &from.path).map_or(0, text::len)),
            _ => from.clone(),
        };
        let to = to.max(from.clone());
        let quote = without_objects(&text_between(blocks, &from, &to)).into();
        let mut place = Place { from, to, quote, before: None, lost: false };
        place.settle(blocks, false);
        Some(Marked { place, whole, inside, between })
    };
    ends.into_iter().filter_map(|(id, e)| Some((id, place(e)?))).collect()
}

impl Comments {
    fn new(tag: String, blocks: &[Block], ids: &[String]) -> Comments {
        let mut places: BTreeMap<String, Place> = marked(blocks).into_iter().map(|(id, m)| (id, m.place)).collect();
        // One whose text went before sharing started, or that's in a footnote: at the start.
        let start = pos::story_start(blocks).unwrap_or_else(Pos::start);
        let unmarked: BTreeSet<String> = ids.iter().filter(|id| !places.contains_key(*id)).cloned().collect();
        for id in &unmarked {
            places.insert(id.clone(), Place { from: start.clone(), to: start.clone(), quote: "".into(), before: None, lost: false });
        }
        let settled = Arc::new(Table { places, ..Default::default() });
        Comments { now: settled.clone(), settled, unmarked, tag, count: 0, version: (1, 1) }
    }

    /// Goes past the number of a comment this copy made, whenever it was: a new one with the id of
    /// an old one would be taken for it.
    fn counted(&mut self, id: &str) {
        let n = id.strip_prefix(&self.tag).and_then(|n| n.strip_prefix('-')).and_then(|n| n.parse().ok());
        self.count = self.count.max(n.unwrap_or(0));
    }
}

impl WordView {
    /// Starts keeping the comments, from where the document's markers are.
    pub(super) fn comments_start(&mut self) {
        let tag = self.replica.as_ref().map(|r| r.tag()).unwrap_or_default();
        let ids: Vec<String> = word(&self.doc).map(|w| w.comments.iter().map(|c| c.id.clone()).collect()).unwrap_or_default();
        self.comments = Some(Box::new(Comments::new(tag, self.blocks(StoryId::Body), &ids)));
    }

    /// Follows a change of the relay's (`settled`), or one of this copy's put on again after it.
    /// Returns whether it changed a paragraph that a comment has a marker in once it's saved.
    pub(super) fn comments_follow(&mut self, extra: &Value, steps: &[WStep], settled: bool) -> bool {
        let Some(mut c) = self.comments.take() else { return false };
        if settled {
            c.now = c.settled.clone();
        }
        let blocks = self.blocks(StoryId::Body);
        if settled {
            // Let go of the other, so it's changed where it is.
            c.settled = Default::default();
        }
        let touched = follow_steps(&mut c.now, steps, blocks);
        for op in extra.as_array().into_iter().flatten().map(|e| &e["comment"]).filter(|op| op.is_object()) {
            Arc::make_mut(&mut c.now).apply(op, blocks);
            c.counted(op["id"].as_str().unwrap_or(""));
        }
        if settled {
            c.settled = c.now.clone();
        }
        self.comments = Some(c);
        touched
    }

    /// Follows an edit made here.
    pub(super) fn comments_made(&mut self, steps: &[WStep]) {
        let was = self.comments_now();
        let touched = self.comments_follow(&Value::Null, steps, false);
        self.comments_changed(was);
        // The copy crash recovery starts from is a saved one, with the comments' markers in it.
        // An edit to a paragraph that has one there doesn't fit it, so it takes a new copy.
        if touched {
            self.journal_invalidate();
        }
    }

    pub(super) fn comments_now(&self) -> Option<Arc<Table>> {
        self.comments.as_ref().map(|c| c.now.clone())
    }

    /// Notes what changed since `was`; returns whether a comment itself did.
    pub(super) fn comments_changed(&mut self, was: Option<Arc<Table>>) -> bool {
        let (Some(c), Some(was)) = (&mut self.comments, was) else { return false };
        let said = c.now.notes != was.notes || c.now.state != was.state;
        c.version.0 += said as u64;
        c.version.1 += (said || c.now.places != was.places) as u64;
        said
    }

    /// Goes up when a comment changes, and when one only moves. `None` while the page keeps them.
    pub fn comments_version(&self) -> Option<(u64, u64)> {
        self.comments.as_ref().map(|c| c.version)
    }

    /// Writes, answers, resolves, deletes or brings back a comment. Returns the id of the
    /// comment, or `None` when there's nothing to do it to.
    pub fn comment(&mut self, cmd: CommentCmd) -> Option<String> {
        let c = self.comments.as_ref()?;
        let there = |id: &str| !c.now.is_deleted(id);
        let id = format!("{}-{}", c.tag, c.count + 1);
        let op = match cmd {
            CommentCmd::Post { path, start, end, author, date, text } => {
                let path = Path(path);
                let blocks = self.blocks(StoryId::Body);
                let said = text::flat(pos::para(blocks, &path)?).text;
                let byte = |units: u32| {
                    let mut n = 0;
                    said.char_indices().find(|(_, c)| {
                        let here = n >= units;
                        n += c.len_utf16() as u32;
                        here
                    })
                };
                let at = |units: u32| byte(units).map_or(said.len(), |(i, _)| i);
                let at = sent_place(blocks, &path, (at(start), at(end)))?;
                json!({ "do": "add", "para": self.new_comment_para(&id), "id": id, "author": author, "date": date, "text": text, "at": at })
            }
            CommentCmd::Reply { thread, author, date, text } => {
                there(&thread).then_some(())?;
                json!({ "do": "add", "para": self.new_comment_para(&id), "id": id, "author": author, "date": date, "text": text, "root": thread })
            }
            CommentCmd::Resolve { id, on } => {
                (there(&id) && c.now.state.get(&id).and_then(|s| s.resolved) != Some(on)).then_some(())?;
                json!({ "do": "resolve", "id": id, "on": on })
            }
            CommentCmd::Delete { id, undo } => {
                let seen: Vec<&str> = if undo { Vec::new() } else { c.now.replies(&id).collect() };
                there(&id).then_some(())?;
                json!({ "do": "delete", "id": id, "seen": seen })
            }
            CommentCmd::Restore { id } => {
                let root = c.now.note(&id).and_then(|n| n.root.as_deref());
                (c.now.is_deleted(&id) && !root.is_some_and(|r| c.now.is_deleted(r))).then_some(())?;
                json!({ "do": "restore", "id": id })
            }
        };
        let id = op["id"].as_str()?.to_string();
        let extra = json!([{ "comment": op }]);
        // A change of its own: where its text is, is in the document as it is now.
        collab::stage(self);
        let was = self.comments_now();
        self.comments_follow(&extra, &[], false);
        self.comments_changed(was);
        if self.replica.is_some() {
            self.collab_extra.push(json!({ "comment": op }));
            collab::stage(self);
        }
        self.stale = true;
        Some(id)
    }

    /// A Word paragraph id for a new comment, which no other comment here has.
    fn new_comment_para(&self, id: &str) -> String {
        let taken = |x: &str| {
            let made = self.comments.as_ref().is_some_and(|c| c.now.notes.iter().any(|n| n.para == x));
            made || word(&self.doc).is_some_and(|w| {
                w.comments.iter().flat_map(|c| &c.blocks).any(|b| matches!(b, Block::Paragraph(p) if para_id(p) == Some(x)))
            })
        };
        (0u32..)
            .map(|n| u64::from_str_radix(&collab::fingerprint(&(id, n)), 16).unwrap_or(0) % 0x7fff_fffe + 1)
            .map(|n| format!("{n:08X}"))
            .find(|x| !taken(x))
            .unwrap_or_default()
    }

    /// The number each comment made while shared has in the saved file: past every one there.
    fn comment_numbers(&self) -> impl Fn(usize) -> String {
        let used = word(&self.doc).map(|w| w.comments.iter().filter_map(|c| c.id.parse::<u32>().ok()).max());
        let first = used.flatten().map_or(0, |n| n.saturating_add(1));
        move |i| (first + i as u32).to_string()
    }

    /// The comments for the page: `notes`, those made while shared (`number` is the id each has
    /// in the saved file), `deleted` and `resolved`, what was done to those and the file's, and
    /// `places`, where each is: its paragraphs' `[path, start, end]` in UTF-16 units, what it
    /// says, and whether that's gone. `None` while the page keeps the comments.
    pub fn comments(&self) -> Option<Value> {
        let c = self.comments.as_ref()?;
        let blocks = self.blocks(StoryId::Body);
        let number = self.comment_numbers();
        let live = |id: &str| !c.now.is_deleted(id);
        let notes: Vec<Value> = (c.now.notes.iter().enumerate())
            .filter(|(_, n)| live(&n.id))
            .map(|(i, n)| json!({ "id": n.id, "number": number(i), "thread": n.root, "paraId": n.para, "author": n.author, "date": n.date, "text": n.text }))
            .collect();
        let deleted: Vec<&String> = c.now.state.iter().filter(|(_, s)| s.deleted).map(|(id, _)| id).collect();
        let resolved: BTreeMap<&String, bool> = c.now.state.iter().filter_map(|(id, s)| Some((id, s.resolved?))).collect();
        let units = |text: &str, at: usize| text.get(..at).unwrap_or(text).encode_utf16().count();
        let places: BTreeMap<&String, Value> = (c.now.places.iter())
            .filter(|(id, _)| live(id))
            .map(|(id, p)| {
                let parts: Vec<Value> = pieces(blocks, &p.from, &p.to)
                    .iter()
                    .map(|(path, text, a, b)| json!([path.0, units(text, *a), units(text, *b)]))
                    .collect();
                (id, json!({ "at": parts, "text": &*p.quote, "lost": p.lost }))
            })
            .collect();
        Some(json!({ "notes": notes, "deleted": deleted, "resolved": resolved, "places": places }))
    }

    /// Puts the comments' markers into the document for saving, where they're missing or not
    /// around their text. Returns what to put back once it's written.
    pub(super) fn mark_comments(&mut self) -> Unmarked {
        let Some(c) = &self.comments else { return Unmarked::default() };
        let number = self.comment_numbers();
        let blocks = self.blocks(StoryId::Body);
        let there = marked(blocks);
        let here = |p: &Place| {
            (pieces(blocks, &p.from, &p.to).into_iter().map(|(path, text, a, b)| (path, without_objects(&text[a..b])))).collect::<Vec<_>>()
        };
        // In a footnote, say.
        let elsewhere = |id: &str| {
            let has = |blocks: &[Block]| blocks.iter().any(|b| has_marker(b, &|x| x == id));
            word(&self.doc).is_some_and(|w| w.notes.iter().any(|n| has(&n.blocks)) || w.headers.iter().any(|h| has(&h.blocks)))
        };
        // Each comment to mark: its ids in the file (its replies' too), and where. And the replies
        // to those that are marked, wherever that is.
        let mut add: Vec<(Vec<String>, Place)> = Vec::new();
        let mut to: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (id, place) in &c.now.places {
            if c.now.is_deleted(id) {
                continue;
            }
            let replies = (c.now.notes.iter().enumerate())
                .filter(|(_, n)| n.root.as_deref() == Some(id) && !c.now.is_deleted(&n.id))
                .map(|(i, _)| number(i));
            let own = c.now.notes.iter().position(|n| n.id == *id).map(&number);
            let replies: Vec<String> = replies.collect();
            let fits = own.is_none()
                && match there.get(id) {
                    Some(m) => m.whole && (m.inside || here(&m.place) == here(place)) && !(m.between && !replies.is_empty()),
                    // One the file has no marker for stays that way until it's answered.
                    None => elsewhere(id) || c.unmarked.contains(id) && replies.is_empty(),
                };
            if !fits {
                add.push(([own.unwrap_or_else(|| id.clone())].into_iter().chain(replies).collect(), place.clone()));
            } else if !replies.is_empty() {
                to.insert(id.clone(), replies);
            }
        }
        if add.is_empty() && to.is_empty() {
            return Unmarked::default();
        }
        // What goes in at each place, in order: ends first, then comments on no text, then starts.
        let mut puts: BTreeMap<(Path, u32), [Vec<Inline>; 3]> = BTreeMap::new();
        let mut stray: Vec<String> = Vec::new();
        for (ids, place) in add {
            let mut put = |p: &Pos, slot: usize, local: &str, id: &str| {
                puts.entry((p.path.clone(), p.offset)).or_default()[slot].push(marker_xml(local, &format!("+{id}")));
            };
            let point = place.is_point();
            for id in &ids {
                put(&place.from, if point { 1 } else { 2 }, "commentRangeStart", id);
            }
            for id in &ids {
                put(&place.to, point as usize, "commentRangeEnd", id);
                put(&place.to, point as usize, "commentReference", id);
            }
            stray.extend(ids);
        }
        let Body::Flow { blocks } = &mut self.doc.body else { return Unmarked::default() };
        let is_stray = |id: &str| stray.iter().any(|s| s == id);
        let gets: BTreeSet<usize> = puts.keys().filter_map(|(p, _)| p.0.first().map(|b| *b as usize)).collect();
        let is_answered = |id: &str| to.contains_key(id);
        let changes = |(i, b): &(usize, &Block)| gets.contains(i) || has_marker(b, &|id| is_stray(id) || is_answered(id));
        let mut was = Unmarked {
            body: blocks.iter().enumerate().filter(changes).map(|(i, b)| (i, b.clone(), false)).collect(),
            ..Default::default()
        };
        for ((path, offset), put) in puts.into_iter().rev() {
            let Some(p) = pos::para_mut(blocks, &path) else { continue };
            for inline in put.into_iter().flatten().rev() {
                text::insert_inline(p, offset, inline);
            }
        }
        // The new markers have a "+" until the old ones, which have the same id, are gone. Returns
        // whether the block was one of those itself.
        fn tidy(b: &mut Block, stray: &dyn Fn(&str) -> bool) -> bool {
            match b {
                Block::Paragraph(p) => {
                    p.content.retain_mut(|i| if let Inline::Raw { xml } = i { !unmark(xml, stray) } else { true });
                    for i in &mut p.content {
                        let Inline::Raw { xml } = i else { continue };
                        let el = if xml.is(ns::W, "r") { xml.child_mut(ns::W, "commentReference") } else { Some(xml) };
                        let Some(el) = el else { continue };
                        if let Some(id) = marker(el).and_then(|(_, id)| id.strip_prefix('+')).map(str::to_string) {
                            el.set_attr(ns::W, "id", &id);
                        }
                    }
                    false
                }
                Block::Table(t) => {
                    t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| c.blocks.retain_mut(|b| !tidy(b, stray)));
                    false
                }
                Block::Raw { xml, .. } => unmark(xml, stray),
            }
        }
        for (i, _, out) in was.body.iter_mut().rev() {
            answer_in(&mut blocks[*i..=*i], &to);
            *out = tidy(&mut blocks[*i], &is_stray);
            if *out {
                blocks.remove(*i);
            }
        }
        if !to.is_empty() {
            let answer_story = |i: usize, story: &mut Vec<Block>, was: &mut Vec<(usize, Vec<Block>)>| {
                if story.iter().any(|b| has_marker(b, &is_answered)) {
                    was.push((i, story.clone()));
                    answer_in(story, &to);
                }
            };
            let w = word_mut(&mut self.doc);
            w.notes.iter_mut().enumerate().for_each(|(i, n)| answer_story(i, &mut n.blocks, &mut was.notes));
            w.headers.iter_mut().enumerate().for_each(|(i, h)| answer_story(i, &mut h.blocks, &mut was.headers));
        }
        was
    }

    pub(super) fn unmark_comments(&mut self, was: Unmarked) {
        if let Body::Flow { blocks } = &mut self.doc.body {
            for (i, b, out) in was.body {
                if out {
                    blocks.insert(i, b);
                } else {
                    blocks[i] = b;
                }
            }
        }
        if !was.notes.is_empty() || !was.headers.is_empty() {
            let w = word_mut(&mut self.doc);
            was.notes.into_iter().for_each(|(i, b)| w.notes[i].blocks = b);
            was.headers.into_iter().for_each(|(i, b)| w.headers[i].blocks = b);
        }
    }
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
