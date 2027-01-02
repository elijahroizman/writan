//! A document's comments: what each says, whether it's resolved or deleted, and where its text is.
//!
//! In a shared document every copy has the same ones. A comment isn't in the document's text or its
//! undo steps, so commenting never conflicts with someone typing in the same paragraph. It goes
//! as the change's extra (`{ "comment": … }`), in a change of its own.
//!
//! [`Comments::settled`] is what the relay's changes come to, one after another: each moves the
//! comments past its steps and then does what it says to them. Every copy works that out alike.
//! [`Comments::now`] is that with this copy's own changes on top, which is what's shown.
//!
//! The file's own comments are read by the page. Here they're only a place in the text, and what
//! was done to them since.

use std::sync::Arc;

use office_core::model::{Block, Body, Inline, Paragraph};
use office_core::xml::{ns, Element, Node};
use office_engine::collab;
use office_engine::edit::Splice;
use office_engine::pos::{self, Path, Pos};
use office_engine::text::{self, OBJECT};
use serde_json::{Map, Value};

use super::history::para_id;
use super::{StoryId, WStep, WordView};
use crate::{word, word_mut, Word};

// This is in every copy of the engine, so it's written to compile small: one list of one type,
// JSON read and built by hand, and no sorting or maps of its own.

/// A comment, the file's or one made since, and what was done to it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Item {
    /// The file's, or one that names the copy that made it, so two copies can't pick the same.
    id: String,
    /// The change that made it, which says what it says: `author`, `date` and `text`,
    /// the comment it answers (`root`), and `para`, the Word id of its paragraph, which a file ties
    /// replies and resolved comments together by. `None` for the file's, which the page reads.
    note: Option<Arc<Value>>,
    deleted: bool,
    resolved: Option<bool>,
    /// Where its text is. Replies made since have none.
    place: Option<Place>,
    /// The file has no marker in the text for it.
    unmarked: bool,
}

/// The comments of a document.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Table {
    /// The file's, then those made since, in the order the relay put them.
    items: Vec<Item>,
    /// The latest paragraphs split off another, by id, each with the one it was split off: where
    /// a comment made before the split arrives ([`place_of`]).
    splits: Vec<(String, String)>,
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
    tag: String,
    /// The number of the last comment this copy made.
    count: u64,
    /// Goes up when a comment changes, and when one only moves, for the page.
    version: (u64, u64),
    /// Deleted ones that only this copy's undo history knows, as they'd be sent if it brings them back. Nobody else gets
    /// to see what they said before that.
    held: Vec<Value>,
}

/// An object of `fields`.
fn object(fields: &mut [(&str, Value)]) -> Value {
    let mut map = Map::new();
    for (k, v) in fields {
        map.insert(k.to_string(), v.take());
    }
    Value::Object(map)
}

fn string(s: &str) -> Value {
    Value::String(s.to_string())
}

fn path_json(path: &Path) -> Value {
    Value::Array(path.0.iter().map(|n| Value::from(*n)).collect())
}

fn path_from(v: &Value) -> Path {
    let mut path = Vec::new();
    for n in v.as_array().into_iter().flatten() {
        path.push(n.as_u64().unwrap_or(0) as u32);
    }
    Path(path)
}

fn without_objects(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c != OBJECT {
            out.push(c);
        }
    }
    out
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

    /// Where the text from `a` to `b` is when the splice only seems to change it. With "a b " put in
    /// before "a c", or taken out, it can't be told which "a" is new. And one that changed both what's
    /// before it and after it has it once, before and after.
    fn kept(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        let was = self.was.text.get(a..b).filter(|_| self.head < b && self.was_end > a)?;
        // Counted from its start, which is before the change, or from its end, which is after it.
        let start = Some(a).filter(|a| *a <= self.head);
        let end = Some(b).filter(|b| *b >= self.was_end).and_then(|b| self.past(b).checked_sub(was.len()));
        let same = [start, end].into_iter().flatten().find(|&x| self.now.text.get(x..x + was.len()) == Some(was));
        let once = |text: &str| if text.matches(was).count() == 1 { text.find(was) } else { None };
        let inside = || once(&self.was.text).and_then(|_| once(&self.now.text));
        same.or_else(inside).map(|x| (x, x + was.len()))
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
        for (i, c) in self.now.text.char_indices() {
            if c != OBJECT {
                plain.push(c);
                at.resize(plain.len(), i);
            }
        }
        let mut best: Option<(usize, usize)> = None;
        let mut least = usize::MAX;
        let mut i = 0;
        while let Some(found) = plain[i..].find(quote) {
            let found = i + found;
            i = found + quote.len();
            let mut to = at[i - 1] + 1;
            while !self.now.text.is_char_boundary(to) {
                to += 1;
            }
            let from = at[found];
            let (a, b) = near.unwrap_or((from, to));
            let far = from.abs_diff(a).min(to.abs_diff(a));
            if from < self.now_end && to > self.head && from <= b && to >= a && far < least {
                (best, least) = (Some((from, to)), far);
            }
        }
        best
    }

    /// Whether `quote` is in what was put in, and only once.
    fn puts_once(&self, quote: &str) -> bool {
        let put = without_objects(self.now.text.get(self.head..self.now_end).unwrap_or(""));
        put.matches(quote).count() == 1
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
                // Text deleted from around it too comes back with it.
                let back = (cut.head..=cut.was_end).contains(&a) && self.before.as_deref().is_some_and(|q| cut.puts_once(q));
                near = Some(if back { (cut.head, cut.now_end) } else { (at, at) });
            }
            (Side::Inside(a), Side::Inside(b)) if cut.kept(a, b).is_some() => {
                let (x, y) = cut.kept(a, b).unwrap_or((a, b));
                self.from = cut.now.pos(cut.s, x);
                self.to = cut.now.pos(cut.s, y);
                near = Some((x, y));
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
    let mut out = String::new();
    for (i, (_, text, a, b)) in pieces(blocks, from, to).iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(text.get(*a..*b).unwrap_or(""));
    }
    out
}

/// Whether two places are on the same text of the same paragraphs, whatever objects are at the
/// ends.
fn same_text(blocks: &[Block], a: &Place, b: &Place) -> bool {
    let same_paras = a.from.path == b.from.path && a.to.path == b.to.path;
    let said = |p: &Place| without_objects(&text_between(blocks, &p.from, &p.to));
    same_paras && said(a) == said(b)
}

/// A splice as one for each stretch of blocks it changed, first to last: paragraphs it leaves as they
/// were, by their ids, aren't in any.
fn stretches(s: &Splice) -> Vec<Splice> {
    let same = |a: &Block, b: &Block| match (a, b) {
        (Block::Paragraph(p), Block::Paragraph(q)) => {
            para_id(p).is_some_and(|id| para_id(q) == Some(id)) && text::flat(p).text == text::flat(q).text
        }
        _ => false,
    };
    let mut out = Vec::new();
    let (mut from, mut to) = (0, 0);
    for i in 0..=s.removed.len() {
        // The next that's in both, or the end.
        let kept = match s.removed.get(i) {
            Some(b) => s.inserted[to..].iter().position(|n| same(b, n)).map(|k| to + k),
            None => Some(s.inserted.len()),
        };
        let Some(kept) = kept else { continue };
        if i > from || kept > to {
            out.push(Splice {
                container: s.container.clone(),
                index: s.index + to as u32,
                removed: s.removed[from..i].to_vec(),
                inserted: s.inserted[to..kept].to_vec(),
                sides: None,
            });
        }
        (from, to) = (i + 1, kept + 1);
    }
    if out.is_empty() {
        // Only markup changed.
        out.push(s.clone());
    }
    out
}

/// Moves every comment past a change's steps, which are in `blocks` already. Returns whether they
/// changed a paragraph with a comment's marker, or that saving would put one in.
fn follow_steps(table: &mut Arc<Table>, steps: &[WStep], blocks: &[Block]) -> bool {
    for s in steps {
        let WStep::Text(StoryId::Body, s) = s else { continue };
        let splits = if !s.removed.is_empty() && s.inserted.len() > s.removed.len() { Cut::new(s).splits() } else { Vec::new() };
        if !splits.is_empty() {
            let all = &mut Arc::make_mut(table).splits;
            all.extend(splits);
            while all.len() > SPLITS {
                all.remove(0);
            }
        }
    }
    if table.items.iter().all(|i| i.place.is_none()) {
        return false;
    }
    let mut any = false;
    let mut parts = Vec::new();
    for s in steps {
        let WStep::Text(story, s) = s else { continue };
        // In any story: a note's or a header's comments have their markers there.
        any |= s.removed.iter().chain(&s.inserted).any(|b| any_in(b, &|_| false, &has_a_marker));
        if *story == StoryId::Body {
            parts.extend(stretches(s));
        }
    }
    if parts.is_empty() {
        return any;
    }
    let cuts: Vec<Cut> = parts.iter().map(Cut::new).collect();
    for place in Arc::make_mut(table).items.iter_mut().filter_map(|i| i.place.as_mut()) {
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
    fn find(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    fn is_deleted(&self, id: &str) -> bool {
        self.find(id).is_some_and(|i| i.deleted)
    }

    fn item(&mut self, id: &str) -> &mut Item {
        let at = self.items.iter().position(|i| i.id == id).unwrap_or(self.items.len());
        if at == self.items.len() {
            self.items.push(Item { id: id.to_string(), ..Default::default() });
        }
        &mut self.items[at]
    }

    /// The comment `id` answers, if it's a reply made since.
    fn root(&self, id: &str) -> Option<&str> {
        self.find(id)?.note.as_ref()?["root"].as_str()
    }

    /// The replies to `id` made since that aren't deleted, each with how many of those made since
    /// are before it.
    fn replies(&self, id: &str) -> Vec<(&str, u32)> {
        let mut out = Vec::new();
        let mut n = 0;
        for i in &self.items {
            let Some(note) = &i.note else { continue };
            if note["root"].as_str() == Some(id) && !i.deleted {
                out.push((i.id.as_str(), n));
            }
            n += 1;
        }
        out
    }

    /// Does what a change says to a comment. Doing it twice comes to the same.
    fn apply(&mut self, op: &Value, blocks: &[Block]) {
        let Some(id) = op["id"].as_str() else { return };
        let mut root = self.root(id).map(str::to_string);
        match op["do"].as_str().unwrap_or("") {
            "add" => {
                root = op["root"].as_str().map(str::to_string);
                if !self.find(id).is_some_and(|i| i.note.is_some()) {
                    let place = root.is_none().then(|| places_of(&op["at"], blocks, &self.splits));
                    let mut note = op.clone();
                    note["at"] = Value::Null;
                    let item = self.item(id);
                    item.place = place;
                    item.note = Some(Arc::new(note));
                }
            }
            "resolve" => {
                self.item(id).resolved = op["on"].as_bool();
                return;
            }
            "delete" => {
                // It doesn't take away an answer its author hadn't seen.
                let seen = op["seen"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                if self.replies(id).iter().all(|(r, _)| seen.iter().any(|s| s.as_str() == Some(*r))) {
                    self.item(id).deleted = true;
                }
                return;
            }
            "restore" => self.item(id).deleted = false,
            _ => return,
        }
        // An answer to a comment its author hadn't seen deleted brings the comment back.
        if let Some(root) = root {
            self.item(&root).deleted = false;
        }
    }
}

/// The id of the first paragraph in a block.
fn first_id(b: &Block) -> Option<&str> {
    match b {
        Block::Paragraph(p) => para_id(p),
        Block::Table(t) => {
            for row in &t.rows {
                for cell in &row.cells {
                    if let Some(id) = cell.blocks.iter().find_map(first_id) {
                        return Some(id);
                    }
                }
            }
            None
        }
        Block::Raw { .. } => None,
    }
}

/// Fills in where a new comment is, `path` and `start` to `end` in UTF-16 units, for sending: the
/// paragraph with what it says, and which one comes after it, so what's between them elsewhere was
/// split off it. One over several paragraphs has the same for the `last` of them.
fn send_place(blocks: &[Block], at: &mut Value) -> Option<()> {
    if at["last"].is_object() {
        send_place(blocks, &mut at["last"])?;
    }
    let path = path_from(&at["path"]);
    let p = pos::para(blocks, &path)?;
    let text = text::flat(p).text;
    for (units, byte) in [("start", "from"), ("end", "to")] {
        let mut left = at[units].as_u64()? as usize;
        let mut i = 0;
        for c in text.chars() {
            if left == 0 {
                break;
            }
            left = left.saturating_sub(c.len_utf16());
            i += c.len_utf8();
        }
        at[byte] = i.into();
    }
    at["para"] = para_id(p).into();
    at["next"] = pos::blocks_at(blocks, path.container())?.get(path.block() as usize + 1).and_then(first_id).into();
    at["text"] = text.into();
    Some(())
}

/// Where a new comment's text is here, from its first paragraph to its last ([`send_place`]).
fn places_of(at: &Value, blocks: &[Block], splits: &[(String, String)]) -> Place {
    let first = place_of(at, blocks, splits);
    if !at["last"].is_object() {
        return first;
    }
    let last = place_of(&at["last"], blocks, splits);
    if first.lost || last.lost || last.to < first.from {
        return if first.lost { last } else { first };
    }
    let mut place = Place { to: last.to, before: None, ..first };
    place.settle(blocks, true);
    place
}

/// Where a new comment's text in one paragraph is here: its paragraph may have changed, moved or
/// gone since the copy that made it sent it.
fn place_of(at: &Value, blocks: &[Block], splits: &[(String, String)]) -> Place {
    let said = at["text"].as_str().unwrap_or("");
    let offset = |k: &str| (at[k].as_u64().unwrap_or(0) as usize).min(said.len());
    let (a, b) = (offset("from"), offset("to"));
    let quote: Arc<str> = without_objects(said.get(a..b).unwrap_or("")).into();
    let path = path_from(&at["path"]);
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
    // One with no id is in a document that isn't shared, so it's where it was said to be.
    let same = at["para"].is_null().then_some(&path).filter(|p| para(p).is_some());
    let there = same.or_else(|| at["para"].as_str().and_then(with_id)).or_else(|| paras.iter().find(part)).cloned();
    let mut place =
        Place { from: Pos::new(path.clone(), a as u32), to: Pos::new(path, b as u32), quote, before: None, lost: there.is_none() };
    if let Some((path, list)) = there.as_ref().and_then(|p| Some((p, pos::blocks_at(blocks, p.container())?))) {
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
            sides: None,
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

/// Whether a paragraph in `b` is `para`, or markup in it that's kept as it is `raw`.
pub(super) fn any_in(b: &Block, para: &dyn Fn(&Paragraph) -> bool, raw: &dyn Fn(&Element) -> bool) -> bool {
    match b {
        Block::Paragraph(p) => para(p) || p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if raw(xml))),
        Block::Table(t) => {
            for row in &t.rows {
                for cell in &row.cells {
                    if cell.blocks.iter().any(|b| any_in(b, para, raw)) {
                        return true;
                    }
                }
            }
            false
        }
        Block::Raw { xml, .. } => raw(xml),
    }
}

/// Whether a comment's marker is anywhere in `xml`.
pub(super) fn has_a_marker(xml: &Element) -> bool {
    marker(xml).is_some() || xml.elements().any(has_a_marker)
}

/// Whether `b` has a marker of a comment that's one `of` those asked for.
fn has_marker(b: &Block, of: &dyn Fn(&str) -> bool) -> bool {
    fn has(xml: &Element, of: &dyn Fn(&str) -> bool) -> bool {
        marker(xml).is_some_and(|(_, id)| of(id)) || xml.elements().any(|e| has(e, of))
    }
    any_in(b, &|_| false, &|xml| has(xml, of))
}

/// The markers of the answers `to` each comment, to go right after `xml` when that's one of the
/// comment's, or a run with one. Those of markers further in are put there.
fn answer(xml: &mut Element, to: &[(String, Vec<String>)]) -> Vec<Element> {
    let run = xml.is(ns::W, "r");
    let mut after = Vec::new();
    for el in [&*xml].into_iter().filter(|_| !run).chain(xml.elements().filter(|_| run)) {
        let Some((local, id)) = marker(el) else { continue };
        for reply in to.iter().filter(|(t, _)| t == id).flat_map(|(_, replies)| replies) {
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

fn answer_in(blocks: &mut [Block], to: &[(String, Vec<String>)]) {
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
    id: String,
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
    /// The [`other_stories`] as they were.
    stories: Vec<(usize, Vec<Block>)>,
}

/// The footnotes and endnotes, then the headers and footers.
fn other_stories(w: &mut Word) -> impl Iterator<Item = &mut Vec<Block>> {
    w.notes.iter_mut().map(|n| &mut n.blocks).chain(w.headers.iter_mut().map(|h| &mut h.blocks))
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

/// Where the markers of a comment are: its start, its end and its reference.
struct Ends {
    id: String,
    at: [Option<Pos>; 3],
    inside: bool,
    between: bool,
}

/// The comments that have markers in `blocks`.
fn marked(blocks: &[Block]) -> Vec<Marked> {
    // The first of each marker counts.
    let mut all: Vec<Ends> = Vec::new();
    each_raw(blocks, &mut Vec::new(), &mut |at, len, xml| {
        let mut found = Vec::new();
        markers(xml, false, &mut found);
        // The marker itself, not something it's in, and between paragraphs.
        let bare = marker(xml).is_some();
        let between = pos::para(blocks, &at.path).is_none();
        for (local, id, inside) in found {
            // A comment's markers are mostly close together.
            let known = all.iter().rposition(|e| e.id == id).unwrap_or(all.len());
            if known == all.len() {
                all.push(Ends { id: id.to_string(), at: Default::default(), inside: true, between: false });
            }
            let ends = &mut all[known];
            ends.inside &= inside;
            ends.between |= bare && between;
            let slot = match local {
                "commentRangeStart" => 0,
                "commentRangeEnd" => 1,
                _ => 2,
            };
            if ends.at[slot].is_some() {
                continue;
            }
            let mut pos = at.clone();
            if slot == 1 && !inside && between {
                // It ends at the paragraph before it.
                if let Some(p) = pos::last_para_upto(blocks, at.path.container(), at.path.block()) {
                    pos = end_of(blocks, p);
                }
            } else if !inside && (slot == 0 && bare || slot == 1 && !bare) {
                pos.offset += len;
            }
            ends.at[slot] = Some(pos);
        }
    });
    let mut out = Vec::new();
    for Ends { id, at: [start, end, mark], inside, between } in all {
        let whole = mark.is_some();
        let Some(from) = start.clone().or(mark).or(end.clone()) else { continue };
        let to = match (start, end) {
            (Some(_), Some(end)) if end > from => end,
            (Some(_), None) => end_of(blocks, from.path.clone()),
            _ => from.clone(),
        };
        let quote = without_objects(&text_between(blocks, &from, &to)).into();
        let mut place = Place { from, to, quote, before: None, lost: false };
        place.settle(blocks, false);
        out.push(Marked { id, place, whole, inside, between });
    }
    out
}

fn end_of(blocks: &[Block], path: Path) -> Pos {
    let end = pos::para(blocks, &path).map_or(0, text::len);
    Pos::new(path, end)
}

impl Comments {
    fn new(tag: String, view: &WordView) -> Comments {
        let blocks = view.blocks(StoryId::Body);
        let mut table = Table::default();
        for m in marked(blocks) {
            table.items.push(Item { id: m.id, place: Some(m.place), ..Default::default() });
        }
        // One whose text is gone, or that's in a footnote: at the start.
        let start = pos::story_start(blocks).unwrap_or_else(Pos::start);
        for c in word(&view.doc).map(|w| w.comments.as_slice()).unwrap_or(&[]) {
            let item = table.item(&c.id);
            if item.place.is_none() {
                item.place = Some(Place { from: start.clone(), to: start.clone(), quote: "".into(), before: None, lost: false });
                item.unmarked = true;
            }
        }
        let settled = Arc::new(table);
        Comments { now: settled.clone(), settled, tag, count: 0, version: (1, 1), held: Vec::new() }
    }

    /// Goes past the number of a comment this copy made, whenever it was: a new one with the id of
    /// an old one would be taken for it.
    fn counted(&mut self, id: &str) {
        let n = id.strip_prefix(&self.tag).and_then(|n| n.strip_prefix('-')).and_then(|n| n.parse().ok());
        self.count = self.count.max(n.unwrap_or(0));
    }
}

impl WordView {
    /// Starts keeping the comments, from where the document's markers are. A document that isn't
    /// shared and has none does without until the first.
    pub fn comments_start(&mut self) {
        let tag = self.replica.as_ref().map_or_else(|| "new".to_string(), |r| r.tag());
        self.comments = Some(Box::new(Comments::new(tag, self)));
    }

    /// Finds the file's comments again, once the edits made after it was saved are back in it. An edit to a paragraph
    /// that has a marker never is one of those ([`Self::comments_made`]), so the markers say where they are.
    pub(super) fn comments_reread(&mut self) {
        let Some((said, moved)) = self.comments_version() else { return };
        self.comments_start();
        if let Some(c) = &mut self.comments {
            c.version = (said, moved + 1);
        }
    }

    /// Follows a change of the relay's (`settled`), or one of this copy's put on again after it.
    /// Returns whether it changed a paragraph that a comment has a marker in once it's saved.
    pub(super) fn comments_follow(&mut self, extra: &Value, back: &[WStep], steps: &[WStep], settled: bool) -> bool {
        let Some(mut c) = self.comments.take() else { return false };
        if settled {
            c.now = c.settled.clone();
        }
        let blocks = self.blocks(StoryId::Body);
        if settled {
            // Let go of the other, so it's changed where it is.
            c.settled = Default::default();
        }
        let mut touched = false;
        if !back.is_empty() {
            // Each is a change of its own, so the comments follow each in the document as it was
            // then: what they say is taken from it.
            let mut then = blocks.to_vec();
            for s in back.iter().chain(steps).rev() {
                if let WStep::Text(StoryId::Body, s) = s {
                    s.undo(&mut then);
                }
            }
            for s in back {
                if let WStep::Text(StoryId::Body, s) = s {
                    s.apply(&mut then);
                }
                touched |= follow_steps(&mut c.now, std::slice::from_ref(s), &then);
            }
        }
        touched |= follow_steps(&mut c.now, steps, blocks);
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
        let touched = self.comments_follow(&Value::Null, &[], steps, false);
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
        // Comments are only ever added.
        let mut said = c.now.items.len() != was.items.len();
        let mut moved = said;
        for (a, b) in c.now.items.iter().zip(&was.items) {
            said |= a.id != b.id || a.note.is_some() != b.note.is_some() || a.deleted != b.deleted || a.resolved != b.resolved;
            moved |= a.place != b.place;
        }
        c.version.0 += said as u64;
        c.version.1 += (said || moved) as u64;
        said
    }

    /// Goes up when a comment changes, and when one only moves. `None` until there's one.
    pub fn comments_version(&self) -> Option<(u64, u64)> {
        self.comments.as_ref().map(|c| c.version)
    }

    /// Does what the page asks to a comment, and returns the comment's id, or `None` when there's
    /// nothing to do it to. `op` is the change to send (`CommentOp` in `sharedComments.ts`), less
    /// what only the engine knows: `add` a comment `at` a `path`, `start` to `end` (with a `last` like it when
    /// it's on several paragraphs), or an answer to `root`; or `resolve` (`on`), `delete` or `restore` an `id`. A `delete` that's an `undo`
    /// takes back a comment just made here: it stays if someone has answered it.
    pub fn comment(&mut self, mut op: Value) -> Option<String> {
        if !self.may_comment() {
            self.refused += 1;
            return None;
        }
        if self.comments.is_none() {
            self.comments_start();
        }
        let c = self.comments.as_ref()?;
        let mut id = op["id"].as_str().unwrap_or("").to_string();
        if op["do"] == "restore" && c.held.iter().any(|h| h["id"] == *id) {
            return self.unhold(&id);
        }
        let there = !c.now.is_deleted(&id);
        let ok = match op["do"].as_str()? {
            "resolve" => {
                let on = Some(op["on"].as_bool()?);
                there && c.now.find(&id).and_then(|i| i.resolved) != on
            }
            "delete" => {
                let mut seen = Vec::new();
                if op["undo"] != true {
                    c.now.replies(&id).iter().for_each(|(r, _)| seen.push(string(r)));
                }
                op["seen"] = Value::Array(seen);
                there
            }
            "restore" => !there && !c.now.root(&id).is_some_and(|r| c.now.is_deleted(r)),
            "add" => {
                id = self.name_comment(&mut op)?;
                match op["root"].as_str() {
                    Some(root) => !c.now.is_deleted(root),
                    None => send_place(self.blocks(StoryId::Body), &mut op["at"]).is_some(),
                }
            }
            _ => false,
        };
        if !ok {
            return None;
        }
        self.say_comment(op);
        Some(id)
    }

    /// Gives a new comment its id, and a Word paragraph id that no other comment here has.
    fn name_comment(&self, op: &mut Value) -> Option<String> {
        let c = self.comments.as_ref()?;
        let id = format!("{}-{}", c.tag, c.count + 1);
        op["id"] = string(&id);
        let mut n = 0u32;
        for b in id.bytes() {
            n = n.wrapping_mul(0x0100_0193) ^ u32::from(b);
        }
        let mut para = String::new();
        while para.is_empty() || self.has_comment_para(&para) {
            n = n % 0x7fff_fffe + 1;
            para = format!("{n:08X}");
        }
        op["para"] = para.into();
        Some(id)
    }

    /// Says where a comment to add is, as [`Self::hold_comment`] takes it.
    pub(super) fn place_comment(&self, at: &mut Value) -> bool {
        send_place(self.blocks(StoryId::Body), at).is_some()
    }

    /// Keeps a deleted comment for undo to bring back: an `add`, with where it was ([`Self::place_comment`]). What it's called.
    /// `alone` when it was deleted itself, not only what it answers.
    pub(super) fn hold_comment(&mut self, mut op: Value, alone: bool) -> Option<String> {
        if self.comments.is_none() {
            self.comments_start();
        }
        let id = self.name_comment(&mut op)?;
        op["alone"] = alone.into();
        let c = self.comments.as_mut()?;
        c.counted(&id);
        c.held.push(op);
        Some(id)
    }

    /// Adds a comment kept by [`Self::hold_comment`], with the answers that went with it.
    fn unhold(&mut self, id: &str) -> Option<String> {
        let c = self.comments.as_mut()?;
        let (now, held) = std::mem::take(&mut c.held).into_iter().partition(|h| h["id"] == *id || h["root"] == *id && h["alone"] != true);
        c.held = held;
        let now: Vec<Value> = now;
        // Not an answer to one that's gone.
        let there = |root: &str| c.now.find(root).is_some_and(|i| !i.deleted) || now.iter().any(|h| h["id"] == *root);
        if !now.iter().all(|h| h["root"].as_str().is_none_or(there)) {
            c.held.extend(now);
            return None;
        }
        for mut op in now {
            let resolved = op["resolved"] == true;
            if let Value::Object(op) = &mut op {
                op.remove("alone");
                op.remove("resolved");
            }
            let id = op["id"].clone();
            self.say_comment(op);
            if resolved {
                self.say_comment(object(&mut [("do", "resolve".into()), ("id", id), ("on", true.into())]));
            }
        }
        Some(id.to_string())
    }

    /// Does `op` to a comment here, and sends it.
    fn say_comment(&mut self, op: Value) {
        // A change of its own: where its text is, is in the document as it is now.
        collab::stage(self);
        let was = self.comments_now();
        let extra = Value::Array(vec![object(&mut [("comment", op)])]);
        self.comments_follow(&extra, &[], &[], false);
        self.comments_changed(was);
        if self.replica.is_some() {
            if let Value::Array(extra) = extra {
                self.collab_extra.extend(extra);
            }
            collab::stage(self);
        }
        self.stale = true;
    }

    fn has_comment_para(&self, para: &str) -> bool {
        let made = self.comments.as_ref().map(|c| c.now.items.as_slice()).unwrap_or(&[]);
        made.iter().any(|i| i.note.as_ref().is_some_and(|n| n["para"] == *para))
            || word(&self.doc).is_some_and(|w| w.comments.iter().any(|c| c.blocks.iter().any(|b| first_id(b) == Some(para))))
    }

    /// The number the first comment made since has in the saved file, past every one
    /// there. The rest follow.
    fn first_number(&self) -> u32 {
        let mut first = 0;
        for c in word(&self.doc).into_iter().flat_map(|w| &w.comments) {
            first = first.max(c.id.parse::<u32>().map_or(0, |n| n.saturating_add(1)));
        }
        first
    }

    /// The comments for the page, `None` until there's one. One the file hasn't has its `note`,
    /// and the `number` that's its id in the saved file; the file's own have what was done to them
    /// (`deleted`, `resolved`). `at` is where each is: its paragraphs' `[path, start, end]` in
    /// UTF-16 units, with the `text` there, or what it said before it was `lost`.
    pub fn comments(&self) -> Option<Value> {
        let c = self.comments.as_ref()?;
        let blocks = self.blocks(StoryId::Body);
        let mut number = self.first_number();
        let mut out = Vec::new();
        for i in &c.now.items {
            let mut fields = [
                ("id", string(&i.id)),
                ("deleted", i.deleted.into()),
                ("resolved", i.resolved.into()),
                ("note", Value::Null),
                ("number", Value::Null),
                ("at", Value::Null),
                ("text", Value::Null),
                ("lost", Value::Null),
            ];
            if let Some(note) = &i.note {
                fields[3].1 = Value::clone(note);
                fields[4].1 = number.to_string().into();
                number += 1;
            }
            if let Some(p) = &i.place {
                let mut parts = Vec::new();
                for (path, text, a, b) in pieces(blocks, &p.from, &p.to) {
                    let units = |at: usize| Value::from(text.get(..at).unwrap_or(&text).encode_utf16().count());
                    parts.push(Value::Array(vec![path_json(&path), units(a), units(b)]));
                }
                fields[5].1 = Value::Array(parts);
                fields[6].1 = string(&p.quote);
                fields[7].1 = p.lost.into();
            }
            out.push(object(&mut fields));
        }
        Some(Value::Array(out))
    }

    /// Puts the comments' markers into the document for saving, where they're missing or not
    /// around their text. Returns what to put back once it's written.
    pub(super) fn mark_comments(&mut self) -> Unmarked {
        let Some(c) = &self.comments else { return Unmarked::default() };
        let blocks = self.blocks(StoryId::Body);
        let there = marked(blocks);
        // In a footnote, say.
        let elsewhere = |id: &str| {
            let has = |blocks: &[Block]| blocks.iter().any(|b| has_marker(b, &|x| x == id));
            word(&self.doc).is_some_and(|w| w.notes.iter().any(|n| has(&n.blocks)) || w.headers.iter().any(|h| has(&h.blocks)))
        };
        // What goes in at each place, in the order it's there: ends first, then comments on no
        // text, then starts. And the replies to those that are marked already, wherever that is.
        let mut puts: Vec<(Pos, usize, Inline)> = Vec::new();
        let mut stray: Vec<String> = Vec::new();
        let mut to: Vec<(String, Vec<String>)> = Vec::new();
        let first = self.first_number();
        let mut next = first;
        for i in &c.now.items {
            let own = i.note.as_ref().map(|_| next);
            next += own.is_some() as u32;
            let Some(place) = i.place.as_ref().filter(|_| !i.deleted) else { continue };
            let mut ids = Vec::new();
            for (_, n) in c.now.replies(&i.id) {
                ids.push((first + n).to_string());
            }
            let fits = own.is_none()
                && match there.iter().find(|m| m.id == i.id) {
                    Some(m) => m.whole && (m.inside || same_text(blocks, &m.place, place)) && !(m.between && !ids.is_empty()),
                    // One the file has no marker for stays that way until it's answered.
                    None => elsewhere(&i.id) || i.unmarked && ids.is_empty(),
                };
            if fits {
                if !ids.is_empty() {
                    to.push((i.id.clone(), ids));
                }
                continue;
            }
            ids.insert(0, own.map_or_else(|| i.id.clone(), |n| n.to_string()));
            let point = place.is_point() as usize;
            let mut put = |p: &Pos, slot: usize, local: &str, id: &str| {
                let at = puts.partition_point(|(q, s, _)| (q, *s) <= (p, slot));
                puts.insert(at, (p.clone(), slot, marker_xml(local, &format!("+{id}"))));
            };
            for id in &ids {
                put(&place.from, 2 - point, "commentRangeStart", id);
            }
            for id in &ids {
                put(&place.to, point, "commentRangeEnd", id);
                put(&place.to, point, "commentReference", id);
            }
            stray.append(&mut ids);
        }
        let mut was = Unmarked::default();
        if puts.is_empty() && to.is_empty() {
            return was;
        }
        let Body::Flow { blocks } = &mut self.doc.body else { return was };
        let is_stray = |id: &str| stray.iter().any(|s| s == id);
        let is_answered = |id: &str| to.iter().any(|(t, _)| t == id);
        // They're in order, as the blocks are.
        let mut next = 0;
        for (i, b) in blocks.iter().enumerate() {
            let block = |p: usize| puts.get(p).and_then(|(p, ..)| p.path.0.first()).map(|b| *b as usize);
            while block(next).is_some_and(|b| b < i) {
                next += 1;
            }
            if block(next) == Some(i) || has_marker(b, &|id| is_stray(id) || is_answered(id)) {
                was.body.push((i, b.clone(), false));
            }
        }
        while let Some((at, _, inline)) = puts.pop() {
            if let Some(p) = pos::para_mut(blocks, &at.path) {
                text::insert_inline(p, at.offset, inline);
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
            for (i, story) in other_stories(word_mut(&mut self.doc)).enumerate() {
                if story.iter().any(|b| has_marker(b, &is_answered)) {
                    was.stories.push((i, story.clone()));
                    answer_in(story, &to);
                }
            }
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
        for (i, b) in was.stories {
            if let Some(story) = other_stories(word_mut(&mut self.doc)).nth(i) {
                *story = b;
            }
        }
    }
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
