//! Comments and notes. Excel keeps a threaded comment in three places (the thread and its people, a
//! note older versions show instead, and that note's box in the legacy drawing), and a note in two.
//!
//! Here each is one element in its sheet's markup, `<comments><comment ref="B2" id="{…}">…`, which no
//! file has there. So they go wherever the sheet's other markup about cells does: past rows and
//! columns, through undo, to other copies and into the crash log. Reading puts them in ([`read`]), and
//! writing takes them out and writes the parts if one changed ([`write`]).
//!
//! What's read back after a save has to be just what was there before it, since the crash log goes on
//! from the saved file. So a box is kept by where it is from its cell, and without the ids given to it
//! when it's written.

use std::collections::{HashMap, HashSet};

use super::drawings::{VML, VML_EXCEL, VML_OFFICE};
use super::props::{escape, read_string};
use crate::formats::common::{from_media_ref, media_ref, rel_attr};
use crate::model::{CellRef, Sheet};
use crate::opc::{rels::kind, Package};
use crate::units::parse_bool;
use crate::xml::{ns, parse_element, Element, Node, XmlDoc};
use crate::Result;

/// The list in a sheet's markup, and each comment in it: `note="1"` for a note, with its text, and
/// otherwise a thread, with a [`POST`] for the comment and for each reply.
pub const LIST: &str = "comments";
pub const EACH: &str = "comment";
pub const POST: &str = "post";

const THREADED: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
const REVISION: &str = "http://schemas.microsoft.com/office/spreadsheetml/2014/revision";
const COMMENTS_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml";
const THREADED_TYPE: &str = "application/vnd.ms-excel.threadedcomments+xml";
const PERSON_TYPE: &str = "application/vnd.ms-excel.person+xml";
const VML_TYPE: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";

/// What Excel writes for versions that don't have threads, before the comment.
const INSTEAD: &str = "[Threaded comment]\n\nYour version of Excel allows you to read this threaded comment; however, any edits to it will get removed if the file is opened in a newer version of Excel. Learn more: https://go.microsoft.com/fwlink/?linkid=870924\n\nComment:\n    ";

/// The box Excel gives a new note, from its cell.
const BOX: &str = r##"<v:shape xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel" type="#_x0000_t202" style="position:absolute;margin-left:59.25pt;margin-top:1.5pt;width:108pt;height:59.25pt;z-index:1;visibility:hidden" fillcolor="#ffffe1" o:insetmode="auto"><v:fill color2="#ffffe1"/><v:shadow color="black" obscured="t"/><v:path o:connecttype="none"/><v:textbox style="mso-direction-alt:auto"><div style="text-align:left"/></v:textbox><x:ClientData ObjectType="Note"><x:MoveWithCells/><x:SizeWithCells/><x:Anchor>1, 15, 0, 2, 3, 15, 4, 1</x:Anchor><x:AutoFill>False</x:AutoFill></x:ClientData></v:shape>"##;
/// Where that is, as [`NoteBox`] has it.
const USUAL_ANCHOR: [i64; 8] = [1, 15, 0, 2, 3, 15, 4, 1];
const DRAWING: &str = r##"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><o:shapelayout v:ext="edit"><o:idmap v:ext="edit" data="1"/></o:shapelayout></xml>"##;
const BOX_TYPE: &str = r##"<v:shapetype xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" id="_x0000_t202" coordsize="21600,21600" o:spt="202" path="m,l,21600r21600,l21600,xe"><v:stroke joinstyle="miter"/><v:path gradientshapeok="t" o:connecttype="rect"/></v:shapetype>"##;

// ---- one comment ----

pub fn is_note(comment: &Element) -> bool {
    comment.attr("note").is_some()
}

pub fn cell(comment: &Element) -> Option<CellRef> {
    CellRef::parse(comment.attr("ref")?)
}

pub fn posts(thread: &Element) -> impl Iterator<Item = &Element> {
    thread.elements().filter(|e| e.local == *POST)
}

/// An element as it is in a part whose default namespace is SpreadsheetML's, as Excel's are, so that it
/// reads back as it was.
fn x(local: &str) -> Element {
    Element { prefix: None, ..Element::new(ns::X, local) }
}

/// Markup kept as text, to go in a part that has its namespaces already.
fn markup(text: &str) -> Option<Element> {
    let mut el = parse_element(text).ok()?;
    el.attrs.retain(|a| !a.is_ns_decl());
    Some(el)
}

fn own_text(el: &Element) -> String {
    el.children.iter().filter_map(|n| if let Node::Text(t) = n { Some(t.as_str()) } else { None }).collect()
}

fn set_own_text(el: &mut Element, text: &str) {
    el.children.retain(|n| !matches!(n, Node::Text(_)));
    if !text.is_empty() {
        el.children.insert(0, Node::Text(text.to_string()));
    }
}

/// Text as it can be saved: with plain line breaks, and nothing XML can't hold.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.chars()
        .filter(|&c| matches!(c, '\n' | '\t') || !c.is_control() && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
        .collect::<String>()
        .trim()
        .to_string()
}

/// A note on a cell. As Excel does, its text starts with who wrote it, in bold.
pub fn new_note(at: CellRef, id: &str, author: &str, text: &str) -> Element {
    let author = clean(author);
    let mut el = x(EACH).with_attr("", "ref", at.to_string()).with_attr("", "id", id).with_attr("", "note", "1");
    el.set_attr("", "author", &author);
    let run = |bold: bool, text: &str| {
        let mut look = x("rPr");
        if bold {
            look.push(x("b"));
        }
        for (name, val) in [("sz", "9"), ("color", ""), ("rFont", "Tahoma"), ("family", "2")] {
            let (attr, val) = if name == "color" { ("indexed", "81") } else { ("val", val) };
            look.push(x(name).with_attr("", attr, val));
        }
        x("r").with_child(look).with_child(text_el(text))
    };
    let said = clean(text);
    let mut rich = x("text");
    if author.is_empty() {
        rich.push(run(false, &said));
    } else {
        rich.push(run(true, &format!("{author}:")));
        rich.push(run(false, &format!("\n{said}")));
    }
    el.set_attr("", "rich", rich.to_xml_string());
    set_own_text(&mut el, &read_string(&rich).display());
    el
}

pub fn new_thread(at: CellRef, first: Element) -> Element {
    let id = first.attr("id").unwrap_or_default().to_string();
    x(EACH).with_attr("", "ref", at.to_string()).with_attr("", "id", id).with_child(first)
}

/// A comment in a thread. `at` is a time in UTC, with or without a `Z`.
pub fn new_post(id: &str, author: &str, at: &str, text: &str) -> Element {
    let author = clean(author);
    let mut el = x(POST).with_attr("", "id", id).with_attr("", "person", person_id(&author)).with_attr("", "by", author);
    el.set_attr("", "at", at.trim_end_matches('Z'));
    set_own_text(&mut el, &clean(text));
    el
}

/// A copy of a comment, for `at`. It's a comment of its own, so it gets a `new_id`, and so do its replies.
/// Whom it mentions is left out unless the workbook has all of them (`known`), as Excel can't read it then.
pub fn copied(comment: &Element, at: CellRef, known: &dyn Fn(&str) -> bool, new_id: &mut dyn FnMut(&str) -> String) -> Element {
    let mut out = comment.clone();
    out.attrs.retain(|a| !a.is_ns_decl());
    out.set_attr("", "ref", at.to_string());
    let id = new_id(out.attr("id").unwrap_or_default());
    out.set_attr("", "id", &id);
    drop_lost_picture(&mut out);
    for (i, post) in out.elements_mut().filter(|e| e.local == *POST).enumerate() {
        let own = if i == 0 { id.clone() } else { new_id(post.attr("id").unwrap_or_default()) };
        post.set_attr("", "id", own);
        let Some(mut extra) = post.attr("extra").and_then(|x| parse_element(&format!("<all>{x}</all>")).ok()) else { continue };
        let mentions = |e: &Element| e.elements().filter_map(|m| m.attr("mentionpersonId")).all(|id| known(&id.to_uppercase()));
        extra.children.retain(|n| matches!(n, Node::Element(e) if mentions(e)));
        for mention in extra.elements_mut().flat_map(|e| e.elements_mut()) {
            if let Some(id) = mention.attr("mentionId").map(&mut *new_id) {
                mention.set_attr("", "mentionId", id);
            }
        }
        match extra.elements().map(Element::to_xml_string).collect::<String>() {
            left if left.is_empty() => _ = post.remove_attr("", "extra"),
            left => post.set_attr("", "extra", left),
        }
    }
    out
}

/// The part a note's box has its picture from.
pub fn picture(note: &Element) -> Option<&str> {
    from_media_ref(note.attr("shape")?.split_once(" o:relid=\"")?.1.split('"').next()?)
}

/// Has a note's box take its picture from another part.
pub fn set_picture(note: &mut Element, part: &str) {
    if let Some(shape) = picture(note).map(media_ref).and_then(|was| Some(note.attr("shape")?.replace(&was, &media_ref(part)))) {
        note.set_attr("", "shape", shape);
    }
}

/// A box whose picture wasn't found when it was read has only a number for it, from a list of its sheet's own.
/// Anywhere else that's another's, so it goes.
pub fn drop_lost_picture(note: &mut Element) {
    if note.attr("shape").is_some_and(|s| s.contains("relid=")) && picture(note).is_none() {
        note.remove_attr("", "shape");
    }
}

/// Changes what a box says its picture is, or takes that away.
fn name_picture(shape: &mut Element, name: &mut dyn FnMut(&str) -> Option<String>) {
    if let Some(id) = shape.attr_ns(VML_OFFICE, "relid") {
        match name(id) {
            Some(id) => shape.set_attr(VML_OFFICE, "relid", id),
            None => _ = shape.remove_attr(VML_OFFICE, "relid"),
        }
    }
    shape.elements_mut().for_each(|e| name_picture(e, name));
}

/// Where pictures for notes from another workbook go. They stay until the workbook is saved, whatever is undone,
/// as someone else's note can have the same one.
pub const NOTE_PICTURES: &str = "xl/media/note-";

/// Takes out the pictures no note has.
pub(super) fn drop_unused_pictures(pkg: &mut Package) {
    let all: Vec<String> = pkg.part_names().filter(|n| n.starts_with(NOTE_PICTURES)).map(str::to_string).collect();
    if all.is_empty() {
        return;
    }
    let drawings: Vec<String> = pkg.part_names().filter(|n| n.ends_with(".vml")).map(str::to_string).collect();
    let used: HashSet<String> = drawings.iter().filter_map(|d| pkg.related(d, kind::IMAGE).ok()).flatten().map(|(_, part)| part).collect();
    all.iter().filter(|n| !used.contains(*n)).for_each(|n| pkg.remove(n));
}

/// An id made from `text`, a GUID in braces as Excel's are.
pub fn id_from(text: &str) -> String {
    person_id(text)
}

fn hash(text: &str, seed: u64) -> u64 {
    text.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The id of someone who isn't signed in to anything: the same for a name in every copy.
fn person_id(name: &str) -> String {
    id_of(name)
}

/// An id made from some text: the same for the same.
pub fn id_of(name: &str) -> String {
    let (a, b) = (hash(name, 0xcbf2_9ce4_8422_2325), hash(name, 0x9ae1_6a3b_2f90_404f));
    format!("{{{:08X}-{:04X}-4{:03X}-8{:03X}-{:012X}}}", a >> 32, a >> 16 & 0xffff, a & 0xfff, b >> 52, b & 0xffff_ffff_ffff)
}

/// What a note or post says, without the name Excel puts before a note.
pub fn said(el: &Element) -> String {
    let text = own_text(el);
    text[before_said(el, &text)..].to_string()
}

/// How much of a note's text is the name of who wrote it.
fn before_said(el: &Element, text: &str) -> usize {
    let name = el.attr("author").filter(|a| !a.is_empty());
    let after = name.and_then(|a| text.strip_prefix(a)?.strip_prefix(':'));
    after.map_or(0, |rest| text.len() - rest.strip_prefix('\n').unwrap_or(rest).len())
}

/// Changes what a note or post says. What's the same at the start and the end keeps its look.
pub fn say(el: &mut Element, text: &str) {
    let was = own_text(el);
    let now = format!("{}{}", &was[..before_said(el, &was)], clean(text));
    if now == was {
        return;
    }
    match el.attr("rich").and_then(markup).map(|r| with_text(r, &was, &now)) {
        Some(Some(rich)) => el.set_attr("", "rich", rich.to_xml_string()),
        _ => _ = el.remove_attr("", "rich"),
    }
    // Whom it mentions, and where in the text.
    el.remove_attr("", "extra");
    set_own_text(el, &now);
}

/// `None` when it has no runs for the text to go in.
fn with_text(mut rich: Element, was: &str, now: &str) -> Option<Element> {
    let same = |a: &mut dyn Iterator<Item = (char, char)>| a.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum::<usize>();
    let start = same(&mut was.chars().zip(now.chars()));
    let end = same(&mut was[start..].chars().rev().zip(now[start..].chars().rev()));
    let (from, to) = (start, was.len() - end);
    let mut new = Some(&now[start..now.len() - end]);
    // Phonetic text is about the words as they were.
    rich.children.retain(|n| !matches!(n, Node::Element(e) if matches!(e.local.as_str(), "rPh" | "phoneticPr")));
    let mut at = 0;
    for run in rich.elements_mut().filter(|e| e.local == "r") {
        let Some(t) = run.child_mut(ns::X, "t") else { continue };
        let text = super::props::unescape(&t.text());
        let (a, b) = (at, at + text.len());
        at = b;
        if b < from || a > to || a == b {
            continue;
        }
        let cut = |i: usize| i.clamp(a, b) - a;
        let put = new.take().unwrap_or_default();
        *t = text_el(&format!("{}{put}{}", &text[..cut(from)], &text[cut(to)..]));
    }
    // One that says nothing any more.
    rich.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "r" && e.text().is_empty()));
    (read_string(&rich).display() == now).then_some(rich)
}

fn text_el(text: &str) -> Element {
    let mut t = x("t").with_text(escape(text));
    if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) {
        t.set_attr(ns::XML, "space", "preserve");
    }
    t
}

/// A cell can only have one: `second` goes in `first`, as replies in a thread, or after a note's text.
pub fn fold(first: &mut Element, second: &Element) {
    if !is_note(first) {
        if is_note(second) {
            let at = posts(first).last().and_then(|p| p.attr("at")).unwrap_or_default().to_string();
            first.push(new_post(second.attr("id").unwrap_or_default(), second.attr("author").unwrap_or_default(), &at, &said(second)));
        } else {
            first.children.extend(posts(second).cloned().map(Node::Element));
        }
        return;
    }
    let more: Vec<(String, String)> = match is_note(second) {
        true => vec![(second.attr("author").unwrap_or_default().to_string(), said(second))],
        false => posts(second).map(|p| (p.attr("by").unwrap_or_default().to_string(), said(p))).collect(),
    };
    let text = more.into_iter().fold(said(first), |text, (by, more)| format!("{text}\n\n{by}:\n{more}"));
    say(first, &text);
}

/// Whether `a` has a reply that `b` hasn't.
pub fn says_more(a: &Element, b: &Element) -> bool {
    posts(a).any(|p| find_post(b, p.attr("id")).is_none())
}

fn find_post<'a>(thread: &'a Element, id: Option<&str>) -> Option<&'a Element> {
    posts(thread).find(|p| p.attr("id") == id)
}

/// `live` with what changed between `was` and `now`: each thing about it on its own, and each reply.
/// Of two changes to the same, the one made last counts.
pub fn merge(was: &Element, now: &Element, live: &Element) -> Element {
    if live.same_content(was) {
        return now.clone();
    }
    let on = |c: &Element, place: &Element| c.clone().with_attr("", "ref", place.attr("ref").unwrap_or_default());
    // Where it is now, unless this change is what moves it.
    let place = if was.attr("ref") == now.attr("ref") { live } else { now };
    match (is_note(was), is_note(now), is_note(live)) {
        (true, false, true) => {
            let at = posts(now).next().and_then(|p| p.attr("at")).unwrap_or_default();
            return to_thread(live, at).unwrap_or_else(|| live.clone());
        }
        // Made a comment and back again: what was said since would have no place in the note.
        (false, true, false) => return if live.same_content(&on(was, live)) { on(now, place) } else { live.clone() },
        // Someone made it a comment meanwhile, so the note's new text is that one's.
        (true, true, false) => {
            let mut out = on(live, place);
            if let Some(first) = out.elements_mut().find(|e| e.local == *POST).filter(|_| said(was) != said(now)) {
                say(first, &said(now));
            }
            return out;
        }
        // Someone made it a note again, not knowing of this.
        (false, false, true) => return on(now, place),
        (a, b, _) if a != b => return live.clone(),
        _ => {}
    }
    let mut out = live.clone();
    for name in ORDER {
        match (was.attr(name), now.attr(name)) {
            (a, b) if a == b => {}
            (_, Some(value)) => out.set_attr("", name, value),
            (_, None) => _ = out.remove_attr("", name),
        }
    }
    let (old, new, there) = (own_text(was), own_text(now), own_text(live));
    // One changed the text and the other its look: the look goes on the text as it is now.
    let look = |of: &Element, text: &str, now: &str| with_text(markup(of.attr("rich")?)?, text, now);
    if old != new {
        set_own_text(&mut out, &new);
        if old == there && live.attr("rich") != was.attr("rich") {
            match look(live, &there, &new) {
                Some(rich) => out.set_attr("", "rich", rich.to_xml_string()),
                None => _ = out.remove_attr("", "rich"),
            }
        }
    } else if old != there && now.attr("rich") != was.attr("rich") {
        match look(now, &new, &there) {
            Some(rich) => out.set_attr("", "rich", rich.to_xml_string()),
            None => _ = out.remove_attr("", "rich"),
        }
    }
    let id = |p: &Element| p.attr("id").map(str::to_string);
    for post in posts(was) {
        let new = find_post(now, post.attr("id"));
        let is = |n: &Node| matches!(n, Node::Element(e) if id(e) == id(post));
        match (out.children.iter().position(is), new) {
            (Some(i), None) => _ = out.children.remove(i),
            (Some(i), Some(new)) if !new.same_content(post) => out.children[i] = Node::Element(new.clone()),
            _ => {}
        }
    }
    let added: Vec<Element> = posts(now).filter(|p| find_post(was, p.attr("id")).is_none()).cloned().collect();
    for post in added {
        if find_post(&out, post.attr("id")).is_none() {
            out.push(post);
        }
    }
    in_order(&mut out);
    out
}

/// What's said about a comment or post, in the order it's read in, so that it's the same after a save.
const ORDER: [&str; 12] = ["ref", "id", "note", "author", "person", "by", "at", "done", "rich", "pr", "extra", "shape"];

fn in_order(el: &mut Element) {
    el.attrs.sort_by_key(|a| ORDER.iter().position(|o| a.local == **o));
}

/// Resolves a thread, or opens it again.
pub fn set_done(thread: &mut Element, done: bool) {
    thread.remove_attr("", "done");
    if done {
        thread.set_attr("", "done", "1");
    }
    in_order(thread);
}

/// The change from `was` to `now` (or to nothing) for a thread that was put in another, `live`, by [`fold`].
/// `None` when it isn't in it.
pub fn merge_folded(was: &Element, now: Option<&Element>, live: &Element) -> Option<Element> {
    find_post(live, was.attr("id"))?;
    // Only what was said is there.
    let bare = |c: Option<&Element>| {
        let mut out = x(EACH);
        match c {
            Some(c) if is_note(c) => _ = out.push(new_post(c.attr("id")?, c.attr("author")?, "", &said(c))),
            Some(c) => out.children.extend(posts(c).cloned().map(Node::Element)),
            None => {}
        }
        Some(out)
    };
    Some(merge(&bare(Some(was))?, &bare(now)?, live))
}

// ---- how a note looks ----

/// A change to how some of a note's text looks. An empty color is the usual one.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoteLook {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub font: Option<String>,
    pub size: Option<f64>,
    pub color: Option<String>,
}

/// How a note's box is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteBox {
    /// Also when the pointer isn't on its cell.
    pub shown: bool,
    /// From its cell: the column and row of its first corner with how far in it is, in pixels, and those of
    /// its last (`x:Anchor`).
    pub anchor: [i64; 8],
    /// As VML says it.
    pub fill: String,
}

fn shape_of(note: &Element) -> Option<Element> {
    note.attr("shape").and_then(markup).or_else(|| markup(BOX))
}

/// Keeps a box, unless it's as every new one is, which is what one without says.
fn keep_shape(note: &mut Element, shape: &Element) {
    let text = shape.to_xml_string();
    if text == normal_box() {
        note.remove_attr("", "shape");
    } else {
        note.set_attr("", "shape", text);
    }
    in_order(note);
}

pub fn note_box_of(note: &Element) -> Option<NoteBox> {
    // Most don't show, and a sheet can have many, so those are told without reading all their markup.
    let hidden = |anchor: [i64; 8], fill: &str| Some(NoteBox { shown: false, anchor, fill: fill.into() });
    let Some(text) = note.attr("shape") else {
        // As in `BOX`.
        return hidden(USUAL_ANCHOR, "#ffffe1");
    };
    if !text.contains("Visible") && !text.contains("filled=") {
        let part = |from: &str, to: char| text.split_once(from)?.1.split(to).next();
        if let (Some(anchor), Some(fill)) = (part("Anchor>", '<').and_then(numbers), part(" fillcolor=\"", '"')) {
            return hidden(anchor, fill);
        }
    }
    let mut shape = shape_of(note)?;
    let shown =
        shape.child(VML_EXCEL, "ClientData")?.child(VML_EXCEL, "Visible").is_some_and(|v| parse_bool(v.text().trim()) != Some(false));
    let filled = shape.attr("filled").and_then(|v| parse_bool(v).or(Some(v == "t"))) != Some(false);
    let fill = if filled { shape.attr("fillcolor").unwrap_or("#ffffff").to_string() } else { "none".into() };
    Some(NoteBox { shown, anchor: anchor_of(&mut shape).and_then(|a| numbers(&a.text())).unwrap_or(USUAL_ANCHOR), fill })
}

/// Shows a note all the time, or only while the pointer rests on its cell.
pub fn set_shown(note: &mut Element, shown: bool) {
    let Some(mut shape) = shape_of(note) else { return };
    let style = shape.attr("style").unwrap_or_default();
    let (was, now) = if shown { ("hidden", "visible") } else { ("visible", "hidden") };
    let style = match style.contains("visibility:") {
        true => style.replace(&format!("visibility:{was}"), &format!("visibility:{now}")),
        false => format!("{}visibility:{now}", if style.is_empty() || style.ends_with(';') { style.into() } else { format!("{style};") }),
    };
    shape.set_attr("", "style", style);
    if let Some(data) = shape.child_mut(VML_EXCEL, "ClientData") {
        data.remove_children(VML_EXCEL, "Visible");
        if shown {
            data.push(Element { prefix: Some("x".into()), ..Element::new(VML_EXCEL, "Visible") });
        }
    }
    keep_shape(note, &shape);
}

/// Moves a note's box, or makes it another size.
pub fn set_anchor(note: &mut Element, anchor: [i64; 8]) {
    let Some(at) = cell(note) else { return };
    let Some(mut shape) = shape_of(note) else { return };
    let [a, b, c, d, e, f, g, h] = anchor.map(|n| n.clamp(-1_048_576, 1_048_576));
    let now = on_sheet([a, b.max(0), c, d.max(0), e.max(a), f.max(0), g.max(c), h.max(0)], at);
    if anchor_of(&mut shape).is_none_or(|a| numbers(&a.text()).is_none()) {
        // One that says only in its style where it is.
        let Some(data) = shape.child_mut(VML_EXCEL, "ClientData") else { return };
        data.remove_children(VML_EXCEL, "Anchor");
        let after = data
            .children
            .iter()
            .rposition(|n| matches!(n, Node::Element(e) if matches!(e.local.as_str(), "MoveWithCells" | "SizeWithCells")));
        let anchor = Element { prefix: Some("x".into()), ..Element::new(VML_EXCEL, "Anchor") };
        data.children.insert(after.map_or(0, |i| i + 1), Node::Element(anchor.with_text(USUAL_ANCHOR.map(|n| n.to_string()).join(", "))));
    }
    move_anchor(&mut shape, |_| now);
    keep_shape(note, &shape);
}

/// Fills a note's box with a color, `RRGGBB`.
pub fn set_fill(note: &mut Element, rgb: &str) {
    let Some(mut shape) = shape_of(note) else { return };
    let color = format!("#{}", rgb.trim_start_matches('#').to_lowercase());
    shape.remove_attr("", "filled");
    shape.set_attr("", "fillcolor", &color);
    if let Some(fill) = shape.child_mut(VML, "fill") {
        fill.attrs.retain(|a| a.is_ns_decl());
        fill.set_attr("", "color2", color);
    }
    keep_shape(note, &shape);
}

/// A note's text in parts, each with how it looks, from the name Excel puts first on. The number is how
/// many of its bytes that name takes.
pub fn note_runs(note: &Element) -> (Vec<crate::model::Run>, usize) {
    let text = own_text(note);
    let before = before_said(note, &text);
    let runs = match note.attr("rich").and_then(markup).map(|r| read_string(&r)) {
        Some(crate::model::Value::Rich(runs)) => runs.to_vec(),
        _ => vec![crate::model::Run { text, ..Default::default() }],
    };
    (runs, before)
}

/// How many bytes of a note's text the name before it takes, when all of it looks as Excel makes a note: the
/// name in bold and nothing else about it. That's most of them, and it's told without reading the markup.
pub fn usual_text(note: &Element) -> Option<usize> {
    let text = own_text(note);
    let before = before_said(note, &text);
    let Some(rich) = note.attr("rich") else { return (before == 0).then_some(0) };
    for (i, run) in rich.split("<r>").skip(1).enumerate() {
        let mut look = run.split_once("<rPr>")?.1.split_once("</rPr>")?.0.to_string();
        for usual in [r#"<sz val="9"/>"#, r#"<color indexed="81"/>"#, r#"<rFont val="Tahoma"/>"#, r#"<family val="2"/>"#] {
            look = look.replacen(usual, "", 1);
        }
        // The name ends its part, or there's bold text after it.
        let named = i == 0 && before > 0;
        if look != if named { "<b/>" } else { "" } || named && (!run.ends_with(":</t></r>") || run.matches(':').count() > 1) {
            return None;
        }
    }
    Some(before)
}

/// What a note's text looks like when nothing says.
fn usual_look() -> Element {
    let mut look = x("rPr");
    for (name, attr, val) in [("sz", "val", "9"), ("color", "indexed", "81"), ("rFont", "val", "Tahoma"), ("family", "val", "2")] {
        look.push(x(name).with_attr("", attr, val));
    }
    look
}

fn change_look(look: &mut Element, to: &NoteLook) {
    for (name, on) in [("strike", to.strike), ("u", to.underline), ("i", to.italic), ("b", to.bold)] {
        if let Some(on) = on {
            look.remove_children(ns::X, name);
            if on {
                look.children.insert(0, Node::Element(x(name)));
            }
        }
    }
    let mut set = |name: &str, attr: &str, val: String| {
        let new = Node::Element(x(name).with_attr("", attr, val));
        match look.children.iter_mut().find(|n| matches!(n, Node::Element(e) if e.local == *name)) {
            Some(was) => *was = new,
            None => look.children.push(new),
        }
    };
    if let Some(size) = to.size {
        set("sz", "val", size.clamp(1.0, 409.0).to_string());
    }
    match to.color.as_deref().map(|c| c.trim_start_matches('#')) {
        Some("") => set("color", "indexed", "81".into()),
        Some(rgb) => set("color", "rgb", format!("FF{}", rgb.to_uppercase())),
        None => {}
    }
    if let Some(font) = &to.font {
        set("rFont", "val", font.clone());
        // What kind of font and letters the one before had.
        for name in ["family", "charset", "scheme"] {
            look.remove_children(ns::X, name);
        }
    }
}

/// Changes how a note's text looks from byte `from` to `to`.
pub fn format_note(note: &mut Element, from: usize, to: usize, look: &NoteLook) {
    let mut rich = note.attr("rich").and_then(markup).filter(|r| r.elements().any(|e| e.local == "r")).unwrap_or_else(|| {
        let run = x("r").with_child(usual_look()).with_child(text_el(&own_text(note)));
        x("text").with_child(run)
    });
    let mut at = 0;
    let mut out: Vec<Node> = Vec::new();
    for node in std::mem::take(&mut rich.children) {
        let run = match node {
            Node::Element(run) if run.local == "r" => run,
            // Phonetic text says where in the runs it goes.
            other => {
                out.push(other);
                continue;
            }
        };
        let text = super::props::unescape(&run.child(ns::X, "t").map(Element::text).unwrap_or_default());
        let (start, end) = (at, at + text.len());
        at = end;
        let (a, b) = (from.clamp(start, end) - start, to.clamp(start, end) - start);
        for (part, changes) in [(0..a, false), (a..b, true), (b..text.len(), false)] {
            let Some(said) = text.get(part).filter(|t| !t.is_empty()) else { continue };
            let mut run = run.clone();
            if let Some(t) = run.child_mut(ns::X, "t") {
                *t = text_el(said);
            }
            if changes {
                if run.child(ns::X, "rPr").is_none() {
                    run.children.insert(0, Node::Element(usual_look()));
                }
                if let Some(rpr) = run.child_mut(ns::X, "rPr") {
                    change_look(rpr, look);
                }
            }
            // One that looks like the one before goes on with it.
            let before = out.last_mut().and_then(|n| if let Node::Element(e) = n { Some(e) } else { None });
            let alike = |a: &Element, b: &Element| match (a.child(ns::X, "rPr"), b.child(ns::X, "rPr")) {
                (Some(a), Some(b)) => a.same_content(b),
                (a, b) => a.is_none() && b.is_none(),
            };
            match before.filter(|b| b.local == "r" && alike(b, &run)).and_then(|b| b.child_mut(ns::X, "t")) {
                Some(t) => *t = text_el(&format!("{}{said}", super::props::unescape(&t.text()))),
                None => out.push(Node::Element(run)),
            }
        }
    }
    rich.children = out;
    note.set_attr("", "rich", rich.to_xml_string());
    in_order(note);
}

/// A note as a comment, which people can answer.
pub fn to_thread(note: &Element, at: &str) -> Option<Element> {
    let author = note.attr("author").unwrap_or_default();
    Some(new_thread(cell(note)?, new_post(note.attr("id")?, author, at, &said(note))))
}

// ---- reading ----

/// A sheet's comments, and whether its legacy drawing has nothing but their boxes.
struct Found {
    list: Element,
    boxes_only: bool,
}

/// Puts the comments of the sheet in `part` in its markup. When that's all its legacy drawing is for, it
/// goes, since whether there's one depends on them. One that can't be read stays in its part.
pub(super) fn read(pkg: &Package, part: &str, root: &mut Element) {
    let Ok(Some(found)) = find(pkg, part, root) else { return };
    if found.boxes_only {
        root.remove_children(ns::X, "legacyDrawing");
    }
    root.push(found.list);
}

fn find(pkg: &Package, part: &str, root: &Element) -> Result<Option<Found>> {
    let rels = pkg.rels_shared(part)?;
    if !rels.0.iter().any(|r| r.is(kind::COMMENTS) || r.is(kind::THREADED_COMMENT)) {
        return Ok(None);
    }
    let mut threads: Vec<(Element, bool)> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let people = people(pkg);
    for (_, part) in pkg.related(part, kind::THREADED_COMMENT)? {
        let Ok(doc) = pkg.xml(&part) else { continue };
        for c in doc.root.children_named(THREADED, "threadedComment") {
            let id = c.attr("id").unwrap_or_default().to_uppercase();
            let person = c.attr("personId").unwrap_or_default();
            let name = people.get(&person.to_uppercase()).map_or("", String::as_str);
            let mut post = x(POST).with_attr("", "id", &id).with_attr("", "person", person).with_attr("", "by", name);
            post.set_attr("", "at", c.attr("dT").unwrap_or_default());
            let extra: String = c.elements().filter(|e| e.local != "text").map(Element::to_xml_string).collect();
            if !extra.is_empty() {
                post.set_attr("", "extra", extra);
            }
            set_own_text(&mut post, &c.child(THREADED, "text").map(Element::text).unwrap_or_default());
            let parent = c.attr("parentId").and_then(|p| by_id.get(&p.to_uppercase()).copied());
            if let Some(i) = parent {
                threads[i].0.push(post);
                continue;
            }
            let Some(at) = c.attr("ref").and_then(CellRef::parse) else { continue };
            let mut thread = new_thread(at, post);
            if c.attr("done").and_then(parse_bool) == Some(true) {
                thread.set_attr("", "done", "1");
            }
            by_id.insert(id, threads.len());
            threads.push((thread, false));
        }
    }

    let mut list = x(LIST);
    let mut ids = HashSet::new();
    for (_, part) in pkg.related(part, kind::COMMENTS)? {
        let Ok(doc) = pkg.xml(&part) else { continue };
        let authors: Vec<String> =
            doc.root.child(ns::X, "authors").into_iter().flat_map(|a| a.children_named(ns::X, "author")).map(Element::text).collect();
        let comments = doc.root.child(ns::X, "commentList").into_iter().flat_map(|l| l.children_named(ns::X, "comment"));
        for (i, c) in comments.enumerate() {
            let Some(at) = c.attr("ref").and_then(CellRef::parse) else { continue };
            let author = c.attr("authorId").and_then(|a| authors.get(a.parse::<usize>().ok()?)).map_or("", String::as_str);
            // What older versions show instead of a thread.
            if let Some(id) = author.strip_prefix("tc=") {
                let by_cell = || threads.iter().position(|t| cell(&t.0) == Some(at));
                if let Some(i) = by_id.get(&id.to_uppercase()).copied().or_else(by_cell) {
                    if !std::mem::replace(&mut threads[i].1, true) {
                        list.push(threads[i].0.clone());
                    }
                    continue;
                }
            }
            let text = c.child(ns::X, "text");
            let own = c.attr_ns(REVISION, "uid").map(str::to_uppercase).filter(|id| !ids.contains(id));
            // Older versions and other apps give none. This one is the same each time it's read, and no other
            // sheet's, since a note can be moved there.
            let id = own.unwrap_or_else(|| {
                let made = |n: usize| format!("{{{:08X}-0006-0000-0000-{:012X}}}", hash(&part, 0xcbf2_9ce4_8422_2325) as u32, n);
                (i + 1..).map(made).find(|id| !ids.contains(id)).unwrap_or_default()
            });
            let mut el = x(EACH).with_attr("", "ref", at.to_string()).with_attr("", "id", &id);
            ids.insert(id);
            el.set_attr("", "note", "1");
            el.set_attr("", "author", author);
            if let Some(text) = text.filter(|t| t.elements().any(|e| e.local != "t")) {
                let mut text = text.clone();
                tidy(&mut text);
                el.set_attr("", "rich", text.to_xml_string());
            }
            if let Some(pr) = c.child(ns::X, "commentPr") {
                el.set_attr("", "pr", pr.to_xml_string());
            }
            set_own_text(&mut el, &text.map(|t| read_string(t).display()).unwrap_or_default());
            list.push(el);
        }
    }
    threads.into_iter().filter(|t| !t.1).for_each(|t| _ = list.push(t.0));
    if list.elements().next().is_none() {
        return Ok(None);
    }
    let mut boxes_only = false;
    if let Some((drawing, from)) = legacy(pkg, part, root)?.and_then(|(_, part)| Some((pkg.xml(&part).ok()?, part))) {
        let normal = normal_box();
        let images: HashMap<String, String> = pkg.related(&from, kind::IMAGE)?.into_iter().map(|(r, part)| (r.id, part)).collect();
        // By their parts, as a note can go to another sheet.
        let named = |id: &str| Some(images.get(id).filter(|p| pkg.has(p)).map_or_else(|| id.to_string(), |part| media_ref(part)));
        let mut boxes: HashMap<CellRef, String> = HashMap::new();
        for shape in drawing.root.elements() {
            if let Some((at, text)) = note_box(shape, &mut &named) {
                boxes.insert(at, text);
            }
        }
        for c in list.elements_mut() {
            if let Some(text) = cell(c).and_then(|at| boxes.remove(&at)).filter(|t| *t != normal) {
                c.set_attr("", "shape", text);
            }
        }
        boxes_only = !drawing.root.elements().any(is_other);
    }
    Ok(Some(Found { list, boxes_only }))
}

/// Everyone in the workbook who has written in a thread: their names by id.
pub fn people(pkg: &Package) -> HashMap<String, String> {
    let parts = pkg.main_part().and_then(|main| pkg.related(&main, kind::PERSON)).unwrap_or_default();
    let docs = parts.iter().filter_map(|(_, part)| pkg.xml(part).ok());
    docs.flat_map(|doc| {
        let person = |p: &Element| Some((p.attr("id")?.to_uppercase(), p.attr("displayName")?.to_string()));
        doc.root.children_named(THREADED, "person").filter_map(person).collect::<Vec<_>>()
    })
    .collect()
}

/// The relationship and part of a sheet's legacy drawing, not the one of its headers.
fn legacy(pkg: &Package, part: &str, root: &Element) -> Result<Option<(String, String)>> {
    let id = |name: &str| root.child(ns::X, name).and_then(|e| rel_attr(e, "id"));
    let (own, headers) = (id("legacyDrawing"), id("legacyDrawingHF"));
    let mut all = pkg.related(part, kind::VML_DRAWING)?.into_iter().map(|(r, p)| (r.id, p));
    Ok(all.find(|(r, _)| own.map_or(headers != Some(r.as_str()), |own| own == r)))
}

fn note_data(shape: &Element) -> Option<&Element> {
    shape.child(VML_EXCEL, "ClientData").filter(|d| d.attr("ObjectType") == Some("Note"))
}

/// Whether something in a legacy drawing is there for more than comments.
fn is_other(e: &Element) -> bool {
    note_data(e).is_none() && !matches!(e.local.as_str(), "shapelayout" | "shapetype")
}

/// Takes out whitespace that only lays the markup out.
fn tidy(el: &mut Element) {
    if el.elements().next().is_some() {
        el.children.retain(|n| !matches!(n, Node::Text(t) if t.trim().is_empty()));
    }
    el.elements_mut().for_each(tidy);
}

fn numbers(text: &str) -> Option<[i64; 8]> {
    text.split(',').map(|v| v.trim().parse().ok()).collect::<Option<Vec<i64>>>()?.try_into().ok()
}

fn anchor_of(shape: &mut Element) -> Option<&mut Element> {
    shape.child_mut(VML_EXCEL, "ClientData")?.child_mut(VML_EXCEL, "Anchor")
}

fn move_anchor(shape: &mut Element, by: impl Fn([i64; 8]) -> [i64; 8]) {
    if let Some(anchor) = anchor_of(shape) {
        if let Some(n) = numbers(&anchor.text()) {
            anchor.children = vec![Node::Text(by(n).map(|n| n.to_string()).join(", "))];
        }
    }
}

/// A note's box, by the cell it's for: placed from there, and without its ids.
fn note_box(shape: &Element, named: &mut dyn FnMut(&str) -> Option<String>) -> Option<(CellRef, String)> {
    let data = note_data(shape)?;
    let number = |name: &str| data.child(VML_EXCEL, name)?.text().trim().parse::<u32>().ok();
    let at = CellRef::new(number("Row")?, number("Column")?);
    let mut shape = shape.clone();
    tidy(&mut shape);
    name_picture(&mut shape, named);
    shape.attrs.retain(|a| !a.is_ns_decl() && !matches!(a.local.as_str(), "id" | "spid"));
    let data = shape.child_mut(VML_EXCEL, "ClientData")?;
    data.remove_children(VML_EXCEL, "Row");
    data.remove_children(VML_EXCEL, "Column");
    let (row, col) = (i64::from(at.row), i64::from(at.col));
    move_anchor(&mut shape, |[a, b, c, d, e, f, g, h]| [a - col, b, c - row, d, e - col, f, g - row, h]);
    Some((at, shape.to_xml_string()))
}

/// Where a box goes from its cell, `at`, so that it's on the sheet, and as big as it was if there's room.
fn on_sheet([a, b, c, d, e, f, g, h]: [i64; 8], at: CellRef) -> [i64; 8] {
    let (row, col) = (i64::from(at.row), i64::from(at.col));
    let (right, down) = ((-a - col).max(0), (-c - row).max(0));
    [a + right, b, c + down, d, (e + right).min(16_383 - col), f, (g + down).min(1_048_575 - row), h]
}

/// A sheet's markup as it's read back from a file, if that isn't as it is: a box over its cell goes below it
/// once that's in the first row.
pub fn as_saved(root: &Element) -> Option<Element> {
    let moved = |c: &Element| {
        let shape = c.attr("shape")?;
        let from = shape.find("Anchor>")? + "Anchor>".len();
        let to = from + shape[from..].find('<')?;
        let was = numbers(&shape[from..to])?;
        let now = on_sheet(was, cell(c)?);
        (now != was).then(|| format!("{}{}{}", &shape[..from], now.map(|n| n.to_string()).join(", "), &shape[to..]))
    };
    if !root.child(ns::X, LIST)?.elements().any(|c| moved(c).is_some()) {
        return None;
    }
    let mut root = root.clone();
    for c in root.child_mut(ns::X, LIST)?.elements_mut() {
        if let Some(shape) = moved(c) {
            c.set_attr("", "shape", shape);
        }
    }
    Some(root)
}

fn normal_box() -> String {
    markup(BOX).map(|e| e.to_xml_string()).unwrap_or_default()
}

// ---- writing ----

/// Takes the comments out of a sheet's markup, which is about to be written.
pub(super) fn take(root: &mut Element) {
    root.remove_children(ns::X, LIST);
}

/// People to add to the workbook's: each one's id and name.
pub(super) type People = Vec<(String, String)>;

/// Writes the comments of a sheet that goes in `part`, if they changed since they were read from there
/// (`own`). Gives the relationship of the legacy drawing the sheet's markup has to name now, or that it has
/// none, when that's not what it says.
pub(super) fn write(sheet: &Sheet, part: &str, own: bool, new_people: &mut People, pkg: &mut Package) -> Result<Option<Option<String>>> {
    let empty = x("worksheet");
    let root = sheet.origin.get().unwrap_or(&empty);
    let live = root.child(ns::X, LIST).filter(|l| l.elements().next().is_some());
    if !own {
        // A copy of a sheet has the relationships of the one it was copied from.
        let mut rels = pkg.rels(part)?;
        let shared = |r: &crate::opc::Relationship| r.is(kind::COMMENTS) || r.is(kind::THREADED_COMMENT);
        if rels.0.iter().any(shared) {
            let boxes = legacy(pkg, part, root)?.map(|l| l.0);
            rels.0.retain(|r| !shared(r) && Some(&r.id) != boxes.as_ref());
            pkg.put_rels(part, &rels);
        }
    }
    let has_drawing = root.child(ns::X, "legacyDrawing").is_some();
    // Another copy's sheet doesn't say what was read.
    let was = match sheet.read_origin.get().filter(|_| own) {
        Some(read) => read.child(ns::X, LIST).cloned(),
        None if own => find(pkg, part, root)?.map(|f| f.list),
        None => None,
    };
    if match (&was, live) {
        (Some(was), Some(live)) => was.same_content(live),
        (was, live) => was.is_none() && live.is_none(),
    } {
        return Ok(if live.is_some() && !has_drawing { legacy(pkg, part, root)?.map(|l| Some(l.0)) } else { None });
    }
    let mut comments: Vec<Element> = Vec::new();
    let mut place: HashMap<CellRef, usize> = HashMap::new();
    for c in live.into_iter().flat_map(Element::elements) {
        let Some(at) = cell(c) else { continue };
        match place.get(&at) {
            // Two people's at once.
            Some(&i) => fold(&mut comments[i], c),
            None => {
                place.insert(at, comments.len());
                comments.push(c.clone());
            }
        }
    }
    let threads = || comments.iter().filter(|c| !is_note(c));
    put_part(pkg, part, kind::COMMENTS, "xl/comments{}.xml", COMMENTS_TYPE, (!comments.is_empty()).then(|| notes_part(&comments)))?;
    let threaded = threads().next().is_some().then(|| threads_part(threads()));
    put_part(pkg, part, kind::THREADED_COMMENT, "xl/threadedComments/threadedComment{}.xml", THREADED_TYPE, threaded)?;
    for post in threads().flat_map(posts) {
        let (id, name) = (post.attr("person").unwrap_or_default(), post.attr("by").unwrap_or_default());
        if !id.is_empty() && !new_people.iter().any(|p| p.0.eq_ignore_ascii_case(id)) {
            new_people.push((id.to_string(), name.to_string()));
        }
    }
    let drawing = write_boxes(&comments, legacy(pkg, part, root)?, part, pkg)?;
    let said = root.child(ns::X, "legacyDrawing").and_then(|d| rel_attr(d, "id"));
    Ok((said != drawing.as_deref()).then_some(drawing))
}

/// Writes the one part of its kind a sheet has, or takes it away. A second, which only broken files have, goes.
fn put_part(pkg: &mut Package, sheet: &str, kind: &str, name: &str, media: &str, doc: Option<XmlDoc>) -> Result<()> {
    let mut all = pkg.related(sheet, kind)?.into_iter();
    if let Some(doc) = doc {
        let part = match all.next() {
            Some((_, part)) => part,
            None => pkg.unused_name(name),
        };
        pkg.put_xml(&part, &doc, media);
        pkg.relate(sheet, kind, &part)?;
    }
    for (rel, part) in all {
        pkg.remove(&part);
        unrelate(pkg, sheet, &rel.id)?;
    }
    Ok(())
}

fn unrelate(pkg: &mut Package, sheet: &str, id: &str) -> Result<()> {
    let mut rels = pkg.rels(sheet)?;
    rels.remove(id);
    pkg.put_rels(sheet, &rels);
    Ok(())
}

fn notes_part(comments: &[Element]) -> XmlDoc {
    let mut root = x("comments");
    root.declare(None, ns::X);
    root.declare(Some("mc"), ns::MC);
    root.set_attr(ns::MC, "Ignorable", "xr");
    root.declare(Some("xr"), REVISION);
    let mut authors: Vec<String> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    let mut list = x("commentList");
    for c in comments {
        let id = c.attr("id").unwrap_or_default();
        let author = if is_note(c) { c.attr("author").unwrap_or_default().to_string() } else { format!("tc={id}") };
        let author = *place.entry(author).or_insert_with_key(|a| {
            authors.push(a.clone());
            authors.len() - 1
        });
        let mut el = x("comment").with_attr("", "ref", c.attr("ref").unwrap_or_default());
        el.set_attr("", "authorId", author.to_string());
        el.set_attr("", "shapeId", "0");
        el.set_attr(REVISION, "uid", id);
        let kept = |name: &str| c.attr(name).and_then(markup);
        let plain = |text: &str| x("text").with_child(text_el(text));
        el.push(match is_note(c) {
            true => kept("rich").unwrap_or_else(|| plain(&own_text(c))),
            false => {
                let said: Vec<String> = posts(c).map(own_text).collect();
                plain(&format!("{INSTEAD}{}", said.join("\nReply:\n    ")))
            }
        });
        if let Some(pr) = kept("pr") {
            el.push(pr);
        }
        list.push(el);
    }
    root.push(authors.into_iter().fold(x("authors"), |all, a| all.with_child(x("author").with_text(a))));
    root.push(list);
    XmlDoc::new(root)
}

fn threaded_root(name: &str) -> Element {
    let mut root = Element::new(THREADED, name);
    root.declare(None, THREADED);
    root.declare(Some("x"), ns::X);
    root
}

fn threads_part<'a>(threads: impl Iterator<Item = &'a Element>) -> XmlDoc {
    let mut root = threaded_root("ThreadedComments");
    for t in threads {
        for (i, post) in posts(t).enumerate() {
            let said = |k: &str| post.attr(k).unwrap_or_default();
            let mut el = Element::new(THREADED, "threadedComment").with_attr("", "ref", t.attr("ref").unwrap_or_default());
            if !said("at").is_empty() {
                el.set_attr("", "dT", said("at"));
            }
            el.set_attr("", "personId", said("person"));
            el.set_attr("", "id", said("id"));
            if i > 0 {
                el.set_attr("", "parentId", t.attr("id").unwrap_or_default());
            } else if let Some(done) = t.attr("done") {
                el.set_attr("", "done", done);
            }
            el.push(Element::new(THREADED, "text").with_text(own_text(post)));
            let extra = post.attr("extra").and_then(|x| parse_element(&format!("<all>{x}</all>")).ok());
            for mut e in extra.into_iter().flat_map(|e| e.elements().cloned().collect::<Vec<_>>()) {
                e.attrs.retain(|a| !a.is_ns_decl());
                el.push(e);
            }
            root.push(el);
        }
    }
    XmlDoc::new(root)
}

/// Adds people who aren't in the workbook's list of them. Gives the list's part, to relate.
pub(super) fn write_people(new: People, main: &str, pkg: &mut Package) -> Result<Option<String>> {
    let known = people(pkg);
    let new: Vec<_> = new.into_iter().filter(|(id, _)| !known.contains_key(&id.to_uppercase())).collect();
    if new.is_empty() {
        return Ok(None);
    }
    let there = pkg.related(main, kind::PERSON)?.into_iter().map(|(_, p)| p).find(|p| pkg.has(p));
    let mut doc = match &there {
        Some(part) => pkg.xml(part)?,
        None => XmlDoc::new(threaded_root("personList")),
    };
    for (id, name) in new {
        let person = Element::new(THREADED, "person").with_attr("", "displayName", &name).with_attr("", "id", id);
        doc.root.push(person.with_attr("", "userId", name).with_attr("", "providerId", "None"));
    }
    let part = there.unwrap_or_else(|| pkg.unused_name("xl/persons/person{}.xml").replace("person1.xml", "person.xml"));
    pkg.put_xml(&part, &doc, PERSON_TYPE);
    Ok(Some(part))
}

/// The blocks of 1024 shape ids a legacy drawing has (`o:idmap`).
fn blocks(doc: &XmlDoc) -> Vec<u32> {
    let map = doc.root.child(VML_OFFICE, "shapelayout").and_then(|l| l.child(VML_OFFICE, "idmap")).and_then(|m| m.attr("data"));
    map.map_or(Vec::new(), |d| d.split(',').filter_map(|n| n.trim().parse().ok()).collect())
}

/// Puts the comments' boxes in the sheet's legacy drawing, beside whatever else is in it, and gives its
/// relationship. Without any of either there's none.
fn write_boxes(comments: &[Element], there: Option<(String, String)>, sheet: &str, pkg: &mut Package) -> Result<Option<String>> {
    let mut doc = there
        .as_ref()
        .and_then(|(_, part)| pkg.xml(part).ok())
        .unwrap_or_else(|| XmlDoc { declaration: None, ..XmlDoc::new(parse_element(DRAWING).unwrap_or_else(|e| unreachable!("{e}"))) });
    doc.root.children.retain(|n| !matches!(n, Node::Element(e) if note_data(e).is_some()));
    if comments.is_empty() && !doc.root.elements().any(is_other) {
        if let Some((rel, part)) = there {
            pkg.remove(&part);
            unrelate(pkg, sheet, &rel)?;
        }
        return Ok(None);
    }
    let own = there.as_ref().map(|t| t.1.clone());
    let others: Vec<String> = pkg.part_names().filter(|n| n.ends_with(".vml") && Some(*n) != own.as_deref()).map(str::to_string).collect();
    let taken: HashSet<u32> = others.iter().filter_map(|p| pkg.xml(p).ok()).flat_map(|d| blocks(&d)).collect();
    let mut mine: Vec<u32> = if own.is_some() { blocks(&doc) } else { Vec::new() };
    let mut free = (1..).filter(|b| !taken.contains(b));
    if mine.is_empty() {
        mine.extend(free.next());
    }
    let mut ids: HashSet<u32> = HashSet::new();
    fn used(e: &Element, ids: &mut HashSet<u32>) {
        let id = e.attr_ns(VML_OFFICE, "spid").or_else(|| e.attr("id"));
        ids.extend(id.and_then(|id| id.strip_prefix("_x0000_s")?.parse::<u32>().ok()));
        e.elements().for_each(|e| used(e, ids));
    }
    used(&doc.root, &mut ids);
    if !comments.is_empty() && !doc.root.elements().any(|e| e.is(VML, "shapetype") && e.attr("id") == Some("_x0000_t202")) {
        let at = doc.root.children.iter().position(|n| matches!(n, Node::Element(e) if e.local != "shapelayout"));
        let at = at.unwrap_or(doc.root.children.len());
        doc.root.children.splice(at..at, markup(BOX_TYPE).map(Node::Element));
    }
    let part = own.unwrap_or_else(|| pkg.unused_name("xl/drawings/vmlDrawing{}.vml"));
    let (mut block, mut next) = (0, 1);
    for c in comments {
        let Some(at) = cell(c) else { continue };
        let Some(mut shape) = c.attr("shape").and_then(markup).or_else(|| markup(BOX)) else { continue };
        let id = loop {
            if next >= 1024 {
                (block, next) = (block + 1, 1);
                if block == mine.len() {
                    mine.extend(free.by_ref().find(|b| !mine.contains(b)));
                }
            }
            let id = mine[block] * 1024 + next;
            next += 1;
            if ids.insert(id) {
                break id;
            }
        };
        shape.set_attr("", "id", format!("_x0000_s{id}"));
        name_picture(&mut shape, &mut |id| match from_media_ref(id) {
            Some(media) => pkg.has(media).then(|| pkg.relate(&part, kind::IMAGE, media).ok()).flatten(),
            None => Some(id.to_string()),
        });
        let (row, col) = (i64::from(at.row), i64::from(at.col));
        move_anchor(&mut shape, |n| {
            let [a, b, c, d, e, f, g, h] = on_sheet(n, at);
            [a + col, b, c + row, d, e + col, f, g + row, h]
        });
        if let Some(data) = shape.child_mut(VML_EXCEL, "ClientData") {
            // Before `x:Visible` and the rest, where Excel has them.
            let after = data.children.iter().rposition(|n| matches!(n, Node::Element(e) if matches!(e.local.as_str(), "MoveWithCells" | "SizeWithCells" | "Anchor" | "AutoFill" | "Locked" | "DefaultSize" | "PrintObject" | "TextHAlign" | "TextVAlign" | "LockText")));
            let at_child = after.map_or(0, |i| i + 1);
            let of = |name: &str, n: u32| Node::Element(Element::new(VML_EXCEL, name).with_text(n.to_string()));
            data.children.splice(at_child..at_child, [of("Row", at.row), of("Column", at.col)]);
        }
        doc.root.push(shape);
    }
    if let Some(map) = doc.root.child_mut(VML_OFFICE, "shapelayout").and_then(|l| l.child_mut(VML_OFFICE, "idmap")) {
        map.set_attr("", "data", mine.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    }
    let media = pkg.content_type(&part).unwrap_or(VML_TYPE).to_string();
    pkg.put_xml(&part, &doc, &media);
    // The pictures of notes that are gone.
    fn names(e: &Element, id: &str) -> bool {
        e.attrs.iter().any(|a| a.value == id) || e.elements().any(|e| names(e, id))
    }
    let mut rels = pkg.rels(&part)?;
    let was = rels.0.len();
    rels.0.retain(|r| !r.is(kind::IMAGE) || names(&doc.root, &r.id));
    if rels.0.len() != was {
        pkg.put_rels(&part, &rels);
    }
    pkg.relate(sheet, kind::VML_DRAWING, &part).map(Some)
}
