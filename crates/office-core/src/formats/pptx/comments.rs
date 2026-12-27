//! Comments on slides. PowerPoint has two kinds of file for them: threads that can be resolved and be on a
//! shape or some of its text (`p188:cm`, since 2021), and the older ones, which are only at a place on the
//! slide (`p:cm`), each reply pointing at what it answers.
//!
//! Here each is a `p188:cm` in a list in its slide's markup, `<p:cmLst>`, which no file has there. So they go
//! wherever the slide's other markup does: through undo, to other copies and into the crash log. Reading puts
//! them in ([`read`]), and writing takes them out and writes the parts if one changed ([`write`]). In the
//! list each says who wrote it (`by`), as authors are in a part of their own.
//!
//! A presentation with the older kind keeps it, which older versions can read, until a comment needs what
//! only the newer one has.

use std::collections::{HashMap, HashSet};

use crate::formats::xlsx::comments::id_of;
use crate::model::{Frame, FrameContent, Inline, Slide};
use crate::opc::{
    names,
    rels::{kind, Relationship},
    Package,
};
use crate::units::Emu;
use crate::xml::{
    ns::{self, A, AC, P, P15, P188, P223, P228, PC},
    Element, Node, XmlDoc,
};
use crate::Result;

/// The list in a slide's markup, and each comment in it and its replies.
const LIST: &str = "cmLst";
const EACH: &str = "cm";
const REPLIES: &str = "replyLst";

const COMMENTS_REL: &str = "http://schemas.microsoft.com/office/2018/10/relationships/comments";
const COMMENTS_TYPE: &str = "application/vnd.ms-powerpoint.comments+xml";
const AUTHORS_TYPE: &str = "application/vnd.ms-powerpoint.authors+xml";
const OLD_COMMENTS_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.comments+xml";
const OLD_AUTHORS_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.commentAuthors+xml";
/// The slide's extension that names its comments' part.
const REL_EXT: &str = "{6950BFC3-D8DA-4A85-94F7-54DA5524770B}";
const THREAD_EXT: &str = "{C676402C-5697-4E1C-873F-D02D1690AC5C}";
const CREATION: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const SHAPE_CREATION: &str = "http://schemas.microsoft.com/office/drawing/2014/main";
const NO_ID: &str = "{00000000-0000-0000-0000-000000000000}";
/// EMUs in the older kind's units, of which an inch has 576.
const OLD_UNIT: f64 = 1587.5;
/// What's said about a comment only in the list.
const OWN: [&str; 8] = ["by", "initials", "user", "provider", "old", "dt", "bias", "to"];
/// The extension reactions are in. Microsoft's published lists leave its id out, so the one a presentation has is
/// used when it has some ([`react`]). One PowerPoint doesn't know it passes over.
const REACTIONS_EXT: &str = "{57CB4572-C831-44C2-8A1C-0ADB6CCDFE69}";

// ---- the list ----

pub fn list(slide: &Slide) -> impl Iterator<Item = &Element> {
    list_in(slide.origin.get())
}

fn list_in(root: Option<&Element>) -> impl Iterator<Item = &Element> {
    root.and_then(|r| r.child(P, LIST)).into_iter().flat_map(|l| l.children_named(P188, EACH))
}

/// Gives a slide's markup these comments, in place of the ones it has.
pub fn put_list(root: &mut Element, comments: Vec<Element>) {
    root.remove_children(P, LIST);
    if !comments.is_empty() {
        let mut list = Element::new(P, LIST);
        list.children = comments.into_iter().map(Node::Element).collect();
        root.push(list);
    }
}

/// A slide's markup without its comments, or what names their part: for a copy of the slide.
pub fn without(root: &Element) -> Element {
    let mut root = root.clone();
    root.remove_children(P, LIST);
    name_part(&mut root, None);
    root
}

// ---- one comment ----

pub fn id(post: &Element) -> &str {
    post.attr("id").unwrap_or_default()
}

pub fn replies(comment: &Element) -> impl Iterator<Item = &Element> {
    comment.child(P188, REPLIES).into_iter().flat_map(|l| l.children_named(P188, "reply"))
}

/// When it was written. It ends in a `Z` when that's in UTC: the older kind needn't say.
pub fn date(post: &Element) -> String {
    let at = post.attr("created").unwrap_or_default();
    let known = post.attr("dt").is_none() || post.attr("bias").is_some();
    let zone = known && !at.is_empty() && !at.ends_with('Z') && !at.get(10..).is_some_and(|t| t.contains(['+', '-']));
    format!("{at}{}", if zone { "Z" } else { "" })
}

pub fn author(post: &Element) -> &str {
    post.attr("by").unwrap_or_default()
}

/// What a comment or reply says, a paragraph a line.
pub fn said(post: &Element) -> String {
    let line = |p: &Element| {
        let text = |r: &Element| if r.is(A, "br") { "\n".to_string() } else { r.child(A, "t").map(Element::text).unwrap_or_default() };
        p.elements().filter(|e| e.in_ns(A)).map(text).collect::<String>()
    };
    let body = post.child(P188, "txBody");
    body.into_iter().flat_map(|b| b.children_named(A, "p")).map(line).collect::<Vec<_>>().join("\n")
}

/// Text as it can be saved: with plain line breaks, and nothing XML can't hold.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let fine = |&c: &char| matches!(c, '\n' | '\t') || !c.is_control() && !matches!(c, '\u{FFFE}' | '\u{FFFF}');
    text.chars().filter(fine).collect::<String>().trim().to_string()
}

fn body(text: &str) -> Element {
    let mut body = Element::new(P188, "txBody").with_child(Element::new(A, "bodyPr")).with_child(Element::new(A, "lstStyle"));
    for line in clean(text).split('\n') {
        let mut p = Element::new(A, "p");
        if !line.is_empty() {
            let look = Element::new(A, "rPr").with_attr("", "lang", "en-US");
            p.push(Element::new(A, "r").with_child(look).with_child(Element::new(A, "t").with_text(line)));
        }
        body.push(p);
    }
    body
}

const PARTS: &[&[&str]] = &[&["sldMkLst", "deMkLst", "txMkLst", "unknownAnchor"], &["pos"], &[REPLIES], &["txBody"], &["extLst"]];

/// Changes what a comment or reply says.
pub fn say(post: &mut Element, text: &str) {
    if said(post) != clean(text) {
        post.place(body(text), PARTS);
    }
}

fn initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter_map(|w| w.chars().next());
    let first = words.next();
    first.into_iter().chain(words.next_back()).flat_map(char::to_uppercase).collect()
}

/// `at` is a time in UTC, with or without a `Z`.
fn post(local: &str, id: &str, author: &str, at: &str, text: &str) -> Element {
    let author = clean(author);
    let el = Element::new(P188, local).with_attr("", "id", id).with_attr("", "authorId", id_of(&author));
    let el = el.with_attr("", "created", at.trim_end_matches('Z')).with_attr("", "initials", initials(&author));
    el.with_attr("", "by", author).with_child(body(text))
}

/// A comment on what `anchor` says ([`on_slide`], [`on_shape`]).
pub fn new(id: &str, author: &str, at: &str, text: &str, anchor: Element) -> Element {
    let mut el = post(EACH, id, author, at, text);
    el.place(anchor, PARTS);
    el
}

pub fn reply(comment: &mut Element, id: &str, author: &str, at: &str, text: &str) {
    if comment.child(P188, REPLIES).is_none() {
        comment.place(Element::new(P188, REPLIES), PARTS);
    }
    comment.child_or_insert(P188, REPLIES).push(post("reply", id, author, at, text));
}

/// A comment or reply in a thread.
pub fn find_mut<'a>(comment: &'a mut Element, post: &str) -> Option<&'a mut Element> {
    if id(comment) == post {
        return Some(comment);
    }
    comment.child_mut(P188, REPLIES)?.elements_mut().find(|r| id(r) == post)
}

pub fn remove_reply(comment: &mut Element, post: &str) {
    let Some(list) = comment.child_mut(P188, REPLIES) else { return };
    list.children.retain(|n| !matches!(n, Node::Element(e) if id(e) == post));
    if list.children.is_empty() {
        comment.remove_children(P188, REPLIES);
    }
}

pub fn resolved(comment: &Element) -> bool {
    comment.attr("status").is_some_and(|s| s != "active")
}

pub fn set_resolved(comment: &mut Element, on: bool) {
    comment.remove_attr("", "status");
    if on {
        comment.set_attr("", "status", "resolved");
    }
    tidy(comment);
}

/// Has what's said about a comment in one order, whichever change came first to a copy.
fn tidy(comment: &mut Element) {
    comment.attrs.sort_by(|a, b| a.local.cmp(&b.local));
}

// ---- reactions ----

fn exts(post: &Element) -> impl Iterator<Item = &Element> {
    post.child(P188, "extLst").into_iter().flat_map(Element::elements)
}

/// Each kind of reaction to a comment or reply, an emoji, and who reacted so.
pub fn reactions(post: &Element) -> Vec<(String, Vec<String>)> {
    let all = exts(post).filter_map(|e| e.child(P223, "reactions")).flat_map(|r| r.children_named(P223, "rxn"));
    let who = |r: &Element| r.children_named(P223, "instance").map(|i| author(i).to_string()).collect::<Vec<_>>();
    all.map(|r| (r.attr("type").unwrap_or_default().to_string(), who(r))).filter(|(_, who)| !who.is_empty()).collect()
}

/// The id of the extension with a post's reactions.
pub fn reactions_id(post: &Element) -> Option<&str> {
    exts(post).find(|e| e.child(P223, "reactions").is_some())?.attr("uri")
}

/// Someone who does something with a comment, and when.
pub struct Doer<'a> {
    pub name: &'a str,
    /// What the presentation knows them by.
    pub id: &'a str,
    /// In UTC.
    pub at: &'a str,
}

/// Adds or takes back someone's reaction. `uri` is the id of the extension the presentation has others in.
pub fn react(post: &mut Element, emoji: &str, who: &Doer, on: bool, uri: Option<&str>) {
    let mut list = post.child(P188, "extLst").cloned().unwrap_or_else(|| Element::new(P188, "extLst"));
    if !list.elements().any(|e| e.child(P223, "reactions").is_some()) {
        let ext = Element::new(P, "ext").with_attr("", "uri", uri.unwrap_or(REACTIONS_EXT));
        list.push(ext.with_child(Element::new(P223, "reactions")));
    }
    let Some(all) = list.elements_mut().find_map(|e| e.child_mut(P223, "reactions")) else { return };
    let of = |n: &Node, emoji: &str| matches!(n, Node::Element(e) if e.is(P223, "rxn") && e.attr("type") == Some(emoji));
    if on && !all.children.iter().any(|n| of(n, emoji)) {
        all.push(Element::new(P223, "rxn").with_attr("", "type", emoji));
    }
    for r in all.elements_mut().filter(|r| r.attr("type") == Some(emoji)) {
        r.children.retain(|n| !matches!(n, Node::Element(i) if author(i) == who.name));
        if on {
            let one = Element::new(P223, "instance").with_attr("", "time", who.at.trim_end_matches('Z')).with_attr("", "authorId", who.id);
            r.push(one.with_attr("", "by", who.name));
        }
    }
    all.children.retain(|n| !matches!(n, Node::Element(r) if r.is(P223, "rxn") && r.elements().next().is_none()));
    // In the order they were made, whoever's come first to a copy.
    let when = |n: &Node| match n {
        Node::Element(i) if i.is(P223, "instance") => (i.attr("time").map(str::to_string), i.attr("authorId").map(str::to_string)),
        _ => (None, None),
    };
    for r in all.elements_mut() {
        r.children.sort_by_key(when);
    }
    all.children.sort_by_key(|n| match n {
        Node::Element(r) => (r.children.first().map(when), r.attr("type").map(str::to_string)),
        _ => (None, None),
    });
    if all.elements().next().is_none() {
        list.children.retain(|n| !matches!(n, Node::Element(e) if e.child(P223, "reactions").is_some()));
    }
    post.remove_children(P188, "extLst");
    if list.elements().next().is_some() {
        post.place(list, PARTS);
    }
}

// ---- tasks ----

/// A comment that's a task: who it's for, by when, and whether it's done.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub to: Vec<String>,
    /// A day, `2027-01-31`.
    pub due: Option<String>,
    pub done: bool,
}

pub fn task(comment: &Element) -> Option<Task> {
    let to: Vec<String> = comment.attr("to").unwrap_or_default().split('\n').filter(|n| !n.is_empty()).map(str::to_string).collect();
    let due = comment.attr("dueDate").and_then(|d| d.get(..10)).map(str::to_string);
    // As a percentage: `100%`, or in thousandths of one.
    let part = comment.attr("complete").unwrap_or_default();
    let done = match part.strip_suffix('%') {
        Some(n) => n.parse::<f64>().unwrap_or(0.0) >= 100.0,
        None => part.parse::<f64>().unwrap_or(0.0) >= 100_000.0,
    };
    (!to.is_empty() || due.is_some() || done).then_some(Task { to, due, done })
}

/// Makes a comment a task, changes the one it is, or with None has it be only a comment. `ids` are what the
/// presentation knows those it's for by. When PowerPoint keeps a history of the task, that says so too.
pub fn set_task(comment: &mut Element, task: Option<&Task>, ids: &[String], who: &Doer) {
    let was = self::task(comment).unwrap_or_default();
    let now = task.cloned().unwrap_or_default();
    for name in ["to", "assignedTo", "complete", "dueDate"] {
        comment.remove_attr("", name);
    }
    if !now.to.is_empty() {
        comment.set_attr("", "to", now.to.join("\n"));
        comment.set_attr("", "assignedTo", ids.join(" "));
    }
    if let Some(due) = &now.due {
        comment.set_attr("", "dueDate", format!("{due}T00:00:00.000"));
    }
    if now.done {
        comment.set_attr("", "complete", "100%");
    }
    if task.is_none() {
        comment.remove_attr("", "startDate");
    }
    tidy(comment);
    let mut events = Vec::new();
    let event = |local: &str| Element::new(P228, local);
    if was.to != now.to {
        if now.to.is_empty() || !was.to.is_empty() {
            events.push(event("unasgnAll"));
        }
        events.extend(ids.iter().map(|id| event("asgn").with_attr("", "authorId", id)));
    }
    if was.due != now.due {
        let day = now.due.as_ref().map(|d| format!("{d}T00:00:00.000"));
        events.push(day.into_iter().fold(event("date"), |e, d| e.with_attr("", "stDt", &d).with_attr("", "endDt", d)));
    }
    if was.done != now.done {
        events.push(event("pcntCmplt").with_attr("", "val", if now.done { "100%" } else { "0%" }));
    }
    let id = id(comment).to_string();
    let details = comment.child_mut(P188, "extLst").and_then(|l| l.elements_mut().find_map(|e| e.child_mut(P228, "taskDetails")));
    let Some(history) = details.and_then(|d| d.child_mut(P228, "history")) else { return };
    for what in events {
        let n = history.elements().count();
        let el = event("event").with_attr("", "time", who.at.trim_end_matches('Z'));
        let el = el.with_attr("", "id", id_of(&format!("{id} {} {n}", who.at)));
        let el = el.with_child(event("atrbtn").with_attr("", "authorId", who.id));
        history.push(el.with_child(event("anchr").with_child(event("comment").with_attr("", "id", &id))).with_child(what));
    }
}

/// What a presentation knows someone by, from what's in `slides`: a comment, a reaction or a task of theirs.
pub fn person(slides: &[Slide], name: &str) -> String {
    fn find(el: &Element, name: &str) -> Option<String> {
        if el.attr("by") == Some(name) {
            return el.attr("authorId").map(str::to_string);
        }
        let of = el.attr("to").and_then(|to| to.split('\n').position(|n| n == name));
        let of = of.and_then(|i| el.attr("assignedTo")?.split_whitespace().nth(i));
        of.map(str::to_string).or_else(|| el.elements().find_map(|e| find(e, name)))
    }
    slides.iter().flat_map(list).find_map(|c| find(c, name)).unwrap_or_else(|| id_of(&clean(name)))
}

// ---- what it's on ----

/// What a comment is on: a shape, by its id, and some of its text, or else the slide.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anchor {
    pub frame: Option<u32>,
    /// Where it starts and how long it is, in [`text`]'s UTF-16 units.
    pub text: Option<(u32, u32)>,
}

fn anchor_el(comment: &Element) -> Option<&Element> {
    comment.elements().find(|e| PARTS[0].contains(&e.local.as_str()))
}

pub fn anchor(comment: &Element) -> Anchor {
    let Some(el) = anchor_el(comment).filter(|e| e.in_ns(AC)) else { return Anchor::default() };
    // From the outermost group to the shape itself.
    let frame = el.elements().filter(|e| e.in_ns(AC)).filter_map(|e| e.attr("id")?.parse().ok()).last();
    let n = |e: &Element, k: &str| e.attr(k).and_then(|v| v.parse().ok()).unwrap_or(0);
    Anchor { frame, text: el.child(AC, "txMk").map(|t| (n(t, "cp"), n(t, "len"))) }
}

/// How far a comment's mark is from the corner of what it's on, if it was put anywhere.
pub fn place(comment: &Element) -> Option<(Emu, Emu)> {
    let pos = comment.child(P188, "pos")?;
    let n = |k: &str| pos.attr(k)?.parse().ok().map(Emu);
    Some((n("x")?, n("y")?))
}

pub fn set_place(comment: &mut Element, (x, y): (Emu, Emu)) {
    comment.place(Element::new(P188, "pos").with_attr("", "x", x.0.to_string()).with_attr("", "y", y.0.to_string()), PARTS);
}

fn monikers(ns: &str, local: &str) -> Element {
    // Which slide it is gets written with the part.
    Element::new(ns, local).with_child(Element::new(PC, "docMk")).with_child(Element::new(PC, "sldMk"))
}

pub fn on_slide() -> Element {
    monikers(PC, "sldMkLst")
}

/// The anchor for the shape with id `frame` and, if it's a text box or shape, some of its [`text`].
pub fn on_shape(frames: &[Frame], frame: u32, text: Option<(u32, u32)>) -> Option<Element> {
    fn path<'a>(frames: &'a [Frame], id: u32, out: &mut Vec<&'a Frame>) -> bool {
        frames.iter().any(|f| {
            out.push(f);
            let found = f.id == id || matches!(&f.content, FrameContent::Group { frames } if path(frames, id, out));
            if !found {
                out.pop();
            }
            found
        })
    }
    let mut shapes = Vec::new();
    if !path(frames, frame, &mut shapes) {
        return None;
    }
    let text = text.filter(|_| matches!(shapes.last().map(|f| &f.content), Some(FrameContent::Shape { text: Some(_), .. })));
    let mut el = monikers(AC, if text.is_some() { "txMkLst" } else { "deMkLst" });
    for f in shapes {
        let local = match &f.content {
            FrameContent::Shape { connector: true, .. } => "cxnSpMk",
            FrameContent::Shape { .. } => "spMk",
            FrameContent::Picture { .. } => "picMk",
            FrameContent::Group { .. } => "grpSpMk",
            FrameContent::Raw { xml, .. } if xml.is(P, "pic") => "picMk",
            FrameContent::Table { .. } | FrameContent::Raw { .. } => "graphicFrameMk",
        };
        let own = match &f.content {
            FrameContent::Raw { xml, .. } => Some(xml),
            _ => f.origin.get(),
        };
        let made = own.and_then(|o| o.descendant(SHAPE_CREATION, "creationId")).and_then(|c| c.attr("id"));
        el.push(Element::new(AC, local).with_attr("", "id", f.id.to_string()).with_attr("", "creationId", made.unwrap_or(NO_ID)));
    }
    if let Some(at) = text {
        el.push(range(at));
    }
    Some(el)
}

fn range((cp, len): (u32, u32)) -> Element {
    // Without what's around it (`ac:context`), which PowerPoint checks when it's there.
    Element::new(AC, "txMk").with_attr("", "cp", cp.to_string()).with_attr("", "len", len.to_string())
}

/// A shape's text as PowerPoint counts it for comments: a character between paragraphs, and one for a line
/// break.
pub fn text(frame: &Frame) -> Vec<u16> {
    let FrameContent::Shape { text: Some(body), .. } = &frame.content else { return Vec::new() };
    let mut out = Vec::new();
    for (i, p) in body.paragraphs.iter().enumerate() {
        if i > 0 {
            out.push(u16::from(b'\r'));
        }
        for inline in &p.content {
            match inline {
                Inline::Text(r) => out.extend(r.text.encode_utf16().map(|c| if c == 10 { 11 } else { c })),
                Inline::Raw { xml } if xml.is(A, "fld") => {
                    out.extend(xml.child(A, "t").map(Element::text).unwrap_or_default().encode_utf16());
                }
                _ => {}
            }
        }
    }
    out
}

/// Where the words at `at` in `was` are in `now`: those that took their place, when they changed. What's put
/// in right against either end isn't among them.
fn moved((cp, len): (u32, u32), was: &[u16], now: &[u16]) -> (u32, u32) {
    let same = was.iter().zip(now).take_while(|(a, b)| a == b).count();
    let rest = was.len().min(now.len()) - same;
    let tail = was.iter().rev().zip(now.iter().rev()).take(rest).take_while(|(a, b)| a == b).count();
    let (from, to) = ((cp as usize).min(was.len()), (cp as usize + len as usize).min(was.len()));
    let after = |i: usize| i + now.len() - was.len();
    let start = if from >= was.len() - tail { after(from) } else { from.min(same) };
    let end = if to <= same { to } else { after(to.max(was.len() - tail)) };
    (start as u32, end.saturating_sub(start) as u32)
}

fn find(frames: &[Frame], id: u32) -> Option<&Frame> {
    frames.iter().find_map(|f| match &f.content {
        _ if f.id == id => Some(f),
        FrameContent::Group { frames } => find(frames, id),
        _ => None,
    })
}

/// Keeps a comment on its words, as they're in `now` after a change to the shapes they were in, `was`.
fn follow(comment: &mut Element, was: &[Frame], now: &[Frame]) -> bool {
    let Anchor { frame: Some(id), text: Some(at) } = anchor(comment) else { return false };
    let Some((was, now)) = find(was, id).zip(find(now, id)) else { return false };
    if was.content == now.content {
        return false;
    }
    let (was, now) = (text(was), text(now));
    if was == now {
        return false;
    }
    let Some(list) = comment.elements_mut().find(|e| e.is(AC, "txMkLst")) else { return false };
    list.remove_children(AC, "txMk");
    list.push(range(moved(at, &was, &now)));
    true
}

/// Keeps the comments of `now` on their words after a change to `was`.
pub fn follow_text(was: &Slide, now: &mut Slide) {
    if !list(now).any(|c| anchor(c).text.is_some()) {
        return;
    }
    let mut comments: Vec<Element> = list(now).cloned().collect();
    let mut followed = false;
    for c in &mut comments {
        followed |= follow(c, &was.frames, &now.frames);
    }
    if let Some(mut root) = now.origin.get().filter(|_| followed).cloned() {
        put_list(&mut root, comments);
        now.origin = crate::model::Origin::new(root);
    }
}

// ---- two changes at once ----

/// Whether `a` has a reply that `b` hasn't.
fn says_more(a: &Element, b: &Element) -> bool {
    replies(a).any(|r| !replies(b).any(|x| id(x) == id(r)))
}

/// `live` with what changed between `was` and `now`: each thing about it on its own, and each reply. Of two
/// changes to the same, the one made last counts.
fn merge_one(was: &Element, now: &Element, live: &Element) -> Element {
    let mut out = live.clone();
    let names: HashSet<&str> = was.attrs.iter().chain(&now.attrs).map(|a| a.local.as_str()).collect();
    for name in names {
        match (was.attr(name), now.attr(name)) {
            (a, b) if a == b => {}
            (_, Some(value)) => out.set_attr("", name, value),
            (_, None) => _ = out.remove_attr("", name),
        }
    }
    tidy(&mut out);
    let same = |a: Option<&Element>, b: Option<&Element>| match (a, b) {
        (Some(a), Some(b)) => a.same_content(b),
        (a, b) => a.is_none() && b.is_none(),
    };
    for name in ["pos", "txBody"] {
        if !same(was.child(P188, name), now.child(P188, name)) {
            out.remove_children(P188, name);
            if let Some(new) = now.child(P188, name) {
                out.place(new.clone(), PARTS);
            }
        }
    }
    merge_exts(was, now, &mut out);
    if !same(anchor_el(was), anchor_el(now)) {
        out.children.retain(|n| !matches!(n, Node::Element(e) if PARTS[0].contains(&e.local.as_str())));
        if let Some(new) = anchor_el(now) {
            out.place(new.clone(), PARTS);
        }
    }
    for r in replies(was) {
        match replies(now).find(|n| id(n) == id(r)) {
            None => remove_reply(&mut out, id(r)),
            Some(n) if !n.same_content(r) => {
                if let Some(there) = find_mut(&mut out, id(r)) {
                    *there = merge_one(r, n, there);
                }
            }
            _ => {}
        }
    }
    for r in replies(now).filter(|n| !replies(was).any(|r| id(r) == id(n))) {
        if !replies(live).any(|l| id(l) == id(r)) {
            if out.child(P188, REPLIES).is_none() {
                out.place(Element::new(P188, REPLIES), PARTS);
            }
            out.child_or_insert(P188, REPLIES).push(r.clone());
        }
    }
    out
}

/// Gives `out` what changed between `was` and `now` in a post's extensions: each reaction on its own, and the
/// others each as a whole.
fn merge_exts(was: &Element, now: &Element, out: &mut Element) {
    let list = |el: &Element| el.child(P188, "extLst").cloned().unwrap_or_else(|| Element::new(P188, "extLst"));
    let (w, n) = (list(was), list(now));
    if w.same_content(&n) {
        return;
    }
    let (reacted, had) = (each_reaction(now), each_reaction(was));
    for (emoji, i) in reacted.iter().filter(|r| !had.iter().any(|h| same_reaction(h, r))) {
        let who = Doer { name: author(i), id: i.attr("authorId").unwrap_or_default(), at: i.attr("time").unwrap_or_default() };
        react(out, emoji, &who, true, reactions_id(now));
    }
    for (emoji, i) in had.iter().filter(|h| !reacted.iter().any(|r| same_reaction(h, r))) {
        react(out, emoji, &Doer { name: author(i), id: "", at: "" }, false, None);
    }
    let mut merged = list(out);
    let other = |e: &&Element| e.child(P223, "reactions").is_none();
    let of = |l: &Element, uri: Option<&str>| l.elements().filter(other).find(|e| e.attr("uri") == uri).cloned();
    let mut uris: Vec<Option<&str>> = w.elements().chain(n.elements()).filter(other).map(|e| e.attr("uri")).collect();
    uris.sort_unstable();
    uris.dedup();
    for uri in uris {
        let (a, b) = (of(&w, uri), of(&n, uri));
        if a.as_ref().zip(b.as_ref()).is_some_and(|(a, b)| a.same_content(b)) {
            continue;
        }
        merged.children.retain(|c| !matches!(c, Node::Element(e) if other(&e) && e.attr("uri") == uri));
        if let Some(b) = b {
            merged.push(b);
        }
    }
    out.remove_children(P188, "extLst");
    if merged.elements().next().is_some() {
        out.place(merged, PARTS);
    }
}

fn each_reaction(post: &Element) -> Vec<(&str, &Element)> {
    let all = exts(post).filter_map(|e| e.child(P223, "reactions")).flat_map(|r| r.children_named(P223, "rxn"));
    all.flat_map(|r| r.children_named(P223, "instance").map(move |i| (r.attr("type").unwrap_or_default(), i))).collect()
}

fn same_reaction(a: &(&str, &Element), b: &(&str, &Element)) -> bool {
    a.0 == b.0 && author(a.1) == author(b.1)
}

/// The comments of a slide two people changed at once: `live` has the first one's changes, and `was` to
/// `now` is the second's. An answered comment isn't deleted, and an answer brings a deleted one back.
/// `frames` are the shapes with both changes.
pub fn merged(was: &Slide, now: &Slide, live: &Slide, frames: &[Frame]) -> Vec<Element> {
    let by_id = |s: &'_ Slide| -> HashMap<String, Element> { list(s).map(|c| (id(c).to_string(), c.clone())).collect() };
    let (w, n) = (by_id(was), by_id(now));
    let mut out = Vec::new();
    for l in list(live) {
        let key = id(l);
        let mut c = match (w.get(key), n.get(key)) {
            (Some(w), Some(n)) if !n.same_content(w) => {
                // Only typing changes which words a comment is on, and `live` is followed below.
                let same = anchor_el(w).filter(|_| anchor(n).frame == anchor(w).frame).map(|a| with_anchor(n, a));
                merge_one(w, same.as_ref().unwrap_or(n), l)
            }
            (Some(w), None) if !says_more(l, w) => continue,
            _ => l.clone(),
        };
        follow(&mut c, &live.frames, frames);
        out.push(c);
    }
    let there: HashSet<&str> = list(live).map(id).collect();
    for c in list(now).filter(|c| !there.contains(id(c))) {
        if w.get(id(c)).is_none_or(|w| says_more(c, w)) {
            let mut c = c.clone();
            follow(&mut c, &now.frames, frames);
            out.push(c);
        }
    }
    out
}

fn with_anchor(comment: &Element, anchor: &Element) -> Element {
    let mut comment = comment.clone();
    comment.children.retain(|n| !matches!(n, Node::Element(e) if PARTS[0].contains(&e.local.as_str())));
    comment.place(anchor.clone(), PARTS);
    comment
}

// ---- reading ----

fn bare(el: &Element) -> Element {
    let mut el = el.clone();
    fn strip(el: &mut Element) {
        el.attrs.retain(|a| !a.is_ns_decl());
        el.elements_mut().for_each(strip);
    }
    strip(&mut el);
    el
}

/// The part with everyone who wrote a comment: the newer kind's, or the older's.
fn authors(pkg: &Package, kind: &str) -> Option<String> {
    let main = pkg.main_part().ok()?;
    pkg.related(&main, kind).ok()?.into_iter().map(|(_, part)| part).find(|p| pkg.has(p))
}

/// The parts with a slide's comments, and whether each is of the older kind.
fn parts(pkg: &Package, slide: &str) -> Vec<(Relationship, String, bool)> {
    let related = pkg.related(slide, kind::COMMENTS).unwrap_or_default();
    let read = |(rel, part): (Relationship, String)| {
        let xml = pkg.xml_shared(&part).ok()?;
        let old = xml.root.is(P, LIST);
        (old || xml.root.is(P188, LIST)).then_some((rel, part, old))
    };
    related.into_iter().filter_map(read).collect()
}

/// The comments of the slide in `part`.
pub fn read(pkg: &Package, part: &str) -> Vec<Element> {
    let mut out = Vec::new();
    for (_, part, old) in parts(pkg, part) {
        let Ok(xml) = pkg.xml_shared(&part) else { continue };
        if old {
            out.extend(read_old(pkg, &xml.root));
            continue;
        }
        let people = authors(pkg, "authors").and_then(|p| pkg.xml_shared(&p).ok());
        let person = |id: Option<&str>| people.as_ref()?.root.children_named(P188, "author").find(|a| a.attr("id") == id);
        for cm in xml.root.children_named(P188, EACH) {
            let mut cm = bare(cm);
            let sign = |post: &mut Element| {
                let who = person(post.attr("authorId"));
                for (own, name) in [("initials", "initials"), ("by", "name")] {
                    post.set_attr("", own, who.and_then(|w| w.attr(name)).unwrap_or_default());
                }
            };
            let named = |id: &str| person(Some(id)).and_then(|w| w.attr("name")).unwrap_or_default().to_string();
            // Who it's for, and who reacted.
            let to: Vec<String> = cm.attr("assignedTo").unwrap_or_default().split_whitespace().map(named).collect();
            sign(&mut cm);
            cm.child_mut(P188, REPLIES).into_iter().flat_map(|l| l.elements_mut()).for_each(sign);
            if to.iter().any(|n| !n.is_empty()) {
                cm.set_attr("", "to", to.join("\n"));
            }
            each_instance(&mut cm, &mut |i| {
                let name = named(i.attr("authorId").unwrap_or_default());
                i.set_attr("", "by", name);
            });
            out.push(cm);
        }
    }
    out
}

/// Everyone's reactions to a comment and its replies.
fn each_instance(el: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    if el.is(P223, "instance") {
        return f(el);
    }
    el.elements_mut().filter(|e| !e.is(P188, "txBody")).for_each(|e| each_instance(e, f));
}

fn read_old(pkg: &Package, root: &Element) -> Vec<Element> {
    let people = authors(pkg, "commentAuthors").and_then(|p| pkg.xml_shared(&p).ok());
    let mut threads: Vec<(String, Element)> = Vec::new();
    let mut answers = Vec::new();
    for cm in root.children_named(P, EACH) {
        let of = |k: &str| cm.attr(k).unwrap_or_default();
        let who = people.as_ref().and_then(|p| p.root.children_named(P, "cmAuthor").find(|a| a.attr("id") == cm.attr("authorId")));
        let info = cm.descendant(P15, "threadingInfo");
        let bias = info.and_then(|i| i.attr("timeZoneBias"));
        let key = format!("{}:{}", of("authorId"), of("idx"));
        let name = who.and_then(|w| w.attr("name")).unwrap_or_default();
        let at = bias.and_then(|b| b.parse().ok()).and_then(|b| later(of("dt"), b)).unwrap_or_else(|| of("dt").to_string());
        let said = cm.child(P, "text").map(Element::text).unwrap_or_default();
        let parent = info.and_then(|i| i.child(P15, "parentCm"));
        let mut el = post(if parent.is_some() { "reply" } else { EACH }, &id_of(&format!("comment {key}")), name, &at, &said);
        el.set_attr("", "initials", who.and_then(|w| w.attr("initials")).unwrap_or_default());
        if let Some(who) = who.and_then(|w| w.descendant(P15, "presenceInfo")) {
            el.set_attr("", "user", who.attr("userId").unwrap_or_default());
            el.set_attr("", "provider", who.attr("providerId").unwrap_or_default());
        }
        el.set_attr("", "old", &key);
        el.set_attr("", "dt", of("dt"));
        if let Some(bias) = bias {
            el.set_attr("", "bias", bias);
        }
        match parent {
            Some(p) => answers.push((format!("{}:{}", p.attr("authorId").unwrap_or_default(), p.attr("idx").unwrap_or_default()), el, cm)),
            None => threads.push((key, with_place(el, cm))),
        }
    }
    for (to, el, cm) in answers {
        match threads.iter_mut().find(|(key, _)| *key == to) {
            Some((_, thread)) => {
                if thread.child(P188, REPLIES).is_none() {
                    thread.place(Element::new(P188, REPLIES), PARTS);
                }
                thread.child_or_insert(P188, REPLIES).push(el);
            }
            // What it answers is gone.
            None => {
                let mut el = el;
                el.local = EACH.into();
                threads.push((String::new(), with_place(el, cm)));
            }
        }
    }
    threads.into_iter().map(|(_, el)| el).collect()
}

fn with_place(mut el: Element, old: &Element) -> Element {
    el.place(on_slide(), PARTS);
    let pos = old.child(P, "pos");
    let n = |k: &str| pos.and_then(|p| p.attr(k)?.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0);
    set_place(&mut el, (Emu((n("x") * OLD_UNIT).round() as i64), Emu((n("y") * OLD_UNIT).round() as i64)));
    el
}

/// The time `minutes` after `at`, which is like `2007-10-23T09:17:10.968`.
fn later(at: &str, minutes: i64) -> Option<String> {
    let n = |r: std::ops::Range<usize>| at.get(r)?.parse::<i64>().ok();
    let (y, m, d, h, min) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?);
    // Days since the first of March of the year 0, which puts a leap day last in its year.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (m * 153 + 2) / 5 + d - 1;
    let total = days * 1440 + h * 60 + min + minutes;
    let (days, rest) = (total.div_euclid(1440), total.rem_euclid(1440));
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let m = (5 * of_year + 2) / 153;
    let (month, y) = if m < 10 { (m + 3, year + era * 400) } else { (m - 9, year + era * 400 + 1) };
    let d = of_year - (153 * m + 2) / 5 + 1;
    Some(format!("{y:04}-{month:02}-{d:02}T{:02}:{:02}{}", rest / 60, rest % 60, at.get(16..).unwrap_or_default()))
}

// ---- writing ----

/// A slide as it's saved: its part, and its id in the presentation's list.
pub(super) struct Saved<'a> {
    pub part: String,
    pub id: String,
    pub slide: &'a Slide,
}

/// Writes the comments of a saved package's slides, when any changed.
// Kept out of what every save runs: most presentations have none.
#[inline(never)]
pub(super) fn write(pkg: &mut Package, main: &str, slides: &[Saved]) -> Result<()> {
    let mut changed = Vec::new();
    let mut had = Vec::new();
    for s in slides {
        let there = parts(pkg, &s.part);
        if there.is_empty() && list(s.slide).next().is_none() {
            continue;
        }
        let was = read(pkg, &s.part);
        let same = was.len() == list(s.slide).count() && was.iter().zip(list(s.slide)).all(|(a, b)| a.same_content(&bare(b)));
        if !same {
            changed.push(s);
        }
        had.push((s, there));
    }
    if changed.is_empty() {
        return Ok(());
    }
    let older = had.iter().any(|(_, p)| p.iter().any(|p| p.2)) && !had.iter().any(|(_, p)| p.iter().any(|p| !p.2));
    let fits = |c: &Element| {
        let plain = |a: &str| matches!(a, "id" | "authorId" | "created" | "status") || OWN.contains(&a);
        let bare = std::iter::once(c).chain(replies(c)).all(|p| p.child(P188, "extLst").is_none());
        !resolved(c) && anchor(c) == Anchor::default() && bare && c.attrs.iter().all(|a| plain(&a.local) && a.local != "to")
    };
    if older && slides.iter().flat_map(|s| list(s.slide)).all(fits) {
        return write_older(pkg, main, &changed);
    }
    for (s, there) in &had {
        let old: Vec<&(Relationship, String, bool)> = there.iter().filter(|p| p.2).collect();
        if !old.is_empty() || changed.iter().any(|c| c.part == s.part) {
            for (rel, part, _) in old {
                unrelate(pkg, &s.part, rel, part)?;
            }
            write_newer(pkg, main, s)?;
        }
    }
    if older {
        for (rel, part) in pkg.related(main, "commentAuthors")? {
            unrelate(pkg, main, &rel, &part)?;
        }
    }
    Ok(())
}

fn unrelate(pkg: &mut Package, from: &str, rel: &Relationship, part: &str) -> Result<()> {
    let mut rels = pkg.rels(from)?;
    rels.remove(&rel.id);
    pkg.put_rels(from, &rels);
    pkg.remove(part);
    Ok(())
}

/// Says in a slide's markup which relationship its comments are, or takes that out.
fn name_part(root: &mut Element, rid: Option<&str>) {
    let ours = |e: &Element| e.is(P, "ext") && e.attr("uri").is_some_and(|u| u.eq_ignore_ascii_case(REL_EXT));
    let mut exts = root.child(P, "extLst").cloned().unwrap_or_else(|| Element::new(P, "extLst"));
    if rid.is_none() && !exts.elements().any(ours) {
        return;
    }
    exts.children.retain(|n| !matches!(n, Node::Element(e) if ours(e)));
    if let Some(rid) = rid {
        let rel = Element::new(P188, "commentRel").with_attr(ns::R, "id", rid);
        exts.push(Element::new(P, "ext").with_attr("", "uri", REL_EXT).with_child(rel));
    }
    root.remove_children(P, "extLst");
    if exts.elements().next().is_some() {
        root.push(exts);
    }
}

fn list_root(ns: &str, local: &str) -> Element {
    let mut root = Element::new(ns, local);
    root.declare(Some("a"), A);
    root.declare(Some("r"), ns::R);
    root.declare(ns::prefix_for(ns), ns);
    root
}

fn write_newer(pkg: &mut Package, main: &str, s: &Saved) -> Result<()> {
    let there = parts(pkg, &s.part).into_iter().find(|p| !p.2);
    let mut slide = pkg.xml(&s.part)?;
    let mut comments: Vec<Element> = list(s.slide).cloned().collect();
    let kind = pkg.content_type(&s.part).unwrap_or_default().to_string();
    if comments.is_empty() {
        if let Some((rel, part, _)) = there {
            unrelate(pkg, &s.part, &rel, &part)?;
        }
        name_part(&mut slide.root, None);
        return crate::formats::common::put_if_changed(pkg, &s.part, slide, &kind);
    }
    let made = slide.root.child(P, "cSld").and_then(|c| c.child(P, "extLst")).and_then(|e| e.descendant(CREATION, "creationId"));
    let made: u32 = made.and_then(|c| c.attr("val")?.parse().ok()).unwrap_or(0);
    sign(pkg, main, &comments)?;
    for cm in &mut comments {
        let own = |post: &mut Element| post.attrs.retain(|a| !OWN.contains(&a.local.as_str()));
        own(cm);
        cm.child_mut(P188, REPLIES).into_iter().flat_map(|l| l.elements_mut()).for_each(own);
        each_instance(cm, &mut |i| _ = i.remove_attr("", "by"));
        if anchor_el(cm).is_none() {
            cm.place(on_slide(), PARTS);
        }
        let on = cm.elements_mut().find(|e| PARTS[0].contains(&e.local.as_str()));
        if let Some(on) = on.and_then(|e| e.child_mut(PC, "sldMk")) {
            on.set_attr("", "cId", made.to_string());
            on.set_attr("", "sldId", &s.id);
        }
    }
    let (rid, part) = match there {
        Some((rel, part, _)) => (rel.id, part),
        None => {
            let name = format!("ppt/comments/modernComment_{:X}_{made:X}", s.id.parse::<u32>().unwrap_or(0));
            let plain = format!("{name}.xml");
            let part = if pkg.has(&plain) { pkg.unused_name(&format!("{name}_{{}}.xml")) } else { plain };
            let mut rels = pkg.rels(&s.part)?;
            let rid = rels.add(kind::COMMENTS, names::relative(&s.part, &part), false);
            if let Some(r) = rels.0.iter_mut().find(|r| r.id == rid) {
                r.rel_type = COMMENTS_REL.into();
            }
            pkg.put_rels(&s.part, &rels);
            (rid, part)
        }
    };
    let mut root = list_root(P188, LIST);
    root.children = comments.into_iter().map(Node::Element).collect();
    pkg.put_xml(&part, &XmlDoc::new(root), COMMENTS_TYPE);
    name_part(&mut slide.root, Some(&rid));
    crate::formats::common::put_if_changed(pkg, &s.part, slide, &kind)
}

fn all_posts(comments: &[Element]) -> impl Iterator<Item = &Element> {
    comments.iter().flat_map(|c| std::iter::once(c).chain(replies(c)))
}

/// Lists everyone who wrote one of `comments` among the presentation's authors.
fn sign(pkg: &mut Package, main: &str, comments: &[Element]) -> Result<()> {
    let there = authors(pkg, "authors");
    let mut xml = match &there {
        Some(part) => pkg.xml(part)?,
        None => XmlDoc::new(list_root(P188, "authorLst")),
    };
    let mut known: HashSet<String> = xml.root.elements().filter_map(|a| a.attr("id")).map(str::to_string).collect();
    let count = known.len();
    for post in all_posts(comments) {
        let id = post.attr("authorId").unwrap_or_default();
        if !known.insert(id.to_string()) {
            continue;
        }
        let name = author(post);
        let own = |k: &str, or: &str| post.attr(k).filter(|v| !v.is_empty()).unwrap_or(or).to_string();
        let el = Element::new(P188, "author").with_attr("", "id", id).with_attr("", "name", name);
        let el = el.with_attr("", "initials", own("initials", &initials(name))).with_attr("", "userId", own("user", name));
        xml.root.push(el.with_attr("", "providerId", own("provider", "None")));
    }
    // Those who only reacted, or have something to do.
    let mut others: Vec<(String, String)> = Vec::new();
    for c in comments {
        let ids = c.attr("assignedTo").unwrap_or_default().split_whitespace();
        others.extend(ids.zip(c.attr("to").unwrap_or_default().split('\n')).map(|(id, name)| (id.into(), name.into())));
        let reacted = all_posts(std::slice::from_ref(c)).flat_map(each_reaction).map(|(_, i)| i);
        others.extend(reacted.map(|i| (i.attr("authorId").unwrap_or_default().into(), author(i).into())));
    }
    for (id, name) in others {
        if known.insert(id.clone()) {
            let el = Element::new(P188, "author").with_attr("", "id", id).with_attr("", "name", &name);
            let el = el.with_attr("", "initials", initials(&name)).with_attr("", "userId", name);
            xml.root.push(el.with_attr("", "providerId", "None"));
        }
    }
    if known.len() == count {
        return Ok(());
    }
    let part =
        there.unwrap_or_else(|| if pkg.has("ppt/authors.xml") { pkg.unused_name("ppt/authors{}.xml") } else { "ppt/authors.xml".into() });
    pkg.put_xml(&part, &xml, AUTHORS_TYPE);
    pkg.relate(main, kind::AUTHORS, &part)?;
    Ok(())
}

fn write_older(pkg: &mut Package, main: &str, changed: &[&Saved]) -> Result<()> {
    let there = authors(pkg, "commentAuthors");
    let mut people = match &there {
        Some(part) => pkg.xml(part)?,
        None => XmlDoc::new(list_root(P, "cmAuthorLst")),
    };
    for s in changed {
        let old = parts(pkg, &s.part).into_iter().next();
        let comments: Vec<Element> = list(s.slide).cloned().collect();
        if comments.is_empty() {
            if let Some((rel, part, _)) = old {
                unrelate(pkg, &s.part, &rel, &part)?;
            }
            continue;
        }
        let mut root = list_root(P, LIST);
        for thread in &comments {
            let (x, y) = place(thread).unwrap_or_default();
            let mut first = None;
            for post in std::iter::once(thread).chain(replies(thread)) {
                let (who, idx) = number(&mut people.root, post);
                let unit = |v: Emu| ((v.0 as f64 / OLD_UNIT).round() as i64).to_string();
                let at = post.attr("dt").or(post.attr("created")).unwrap_or_default();
                let mut cm = Element::new(P, EACH).with_attr("", "authorId", &who).with_attr("", "dt", at).with_attr("", "idx", &idx);
                cm.push(Element::new(P, "pos").with_attr("", "x", unit(x)).with_attr("", "y", unit(y)));
                cm.push(Element::new(P, "text").with_text(said(post)));
                // The older kind's times are local ones. A new one's is in UTC.
                let bias = post.attr("bias").or(post.attr("dt").is_none().then_some("0"));
                if bias.is_some() || first.is_some() {
                    let mut info = Element::new(P15, "threadingInfo");
                    if let Some(bias) = bias {
                        info.set_attr("", "timeZoneBias", bias);
                    }
                    if let Some((who, idx)) = &first {
                        let parent = Element::new(P15, "parentCm").with_attr("", "authorId", who).with_attr("", "idx", idx);
                        info.push(parent);
                    }
                    let ext = Element::new(P, "ext").with_attr("", "uri", THREAD_EXT).with_child(info);
                    cm.push(Element::new(P, "extLst").with_child(ext));
                }
                first.get_or_insert((who, idx));
                root.push(cm);
            }
        }
        let part = match old {
            Some((_, part, _)) => part,
            None => {
                let part = pkg.unused_name("ppt/comments/comment{}.xml");
                pkg.relate(&s.part, kind::COMMENTS, &part)?;
                part
            }
        };
        pkg.put_xml(&part, &XmlDoc::new(root), OLD_COMMENTS_TYPE);
    }
    let part = there.unwrap_or_else(|| "ppt/commentAuthors.xml".into());
    crate::formats::common::put_if_changed(pkg, &part, people, OLD_AUTHORS_TYPE)?;
    pkg.relate(main, "commentAuthors", &part)?;
    Ok(())
}

/// What the older kind knows a comment by: its author's number, and its own among theirs. A new one gets the
/// next.
fn number(people: &mut Element, post: &Element) -> (String, String) {
    if let Some((who, idx)) = post.attr("old").and_then(|o| o.split_once(':')) {
        return (who.into(), idx.into());
    }
    let name = author(post);
    let n = |a: &Element, k: &str| a.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    if !people.elements().any(|a| a.attr("name") == Some(name)) {
        let next = people.elements().map(|a| n(a, "id").saturating_add(1)).max().unwrap_or(0);
        let el = Element::new(P, "cmAuthor").with_attr("", "id", next.to_string()).with_attr("", "name", name);
        let el = el.with_attr("", "initials", post.attr("initials").unwrap_or_default()).with_attr("", "lastIdx", "0");
        people.push(el.with_attr("", "clrIdx", next.to_string()));
    }
    let who = people.elements_mut().find(|a| a.attr("name") == Some(name)).unwrap();
    let idx = (n(who, "lastIdx").saturating_add(1)).to_string();
    who.set_attr("", "lastIdx", &idx);
    (who.attr("id").unwrap_or_default().to_string(), idx)
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
