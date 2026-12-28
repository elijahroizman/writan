//! Recording edits as tracked changes, the way Word's Track Changes does.
//!
//! With tracking on (the document's `w:trackRevisions` setting), an edit is made as
//! usual and then marked: text typed or pasted is marked inserted, text deleted stays, marked
//! deleted, and a run whose formatting changes keeps its old formatting in a `w:rPrChange`.
//! Text the same author inserted and hasn't been accepted yet goes when it's deleted, as in
//! Word. Every mark is part of the edit's splices, so undo, redo and sharing carry them.

use std::collections::BTreeSet;

use office_core::formats::docx::{cell_mark, object_in, patch_para_props, patch_run_props, tcs, CELL_MARKS, PPR, RPR};
use office_core::model::{Block, Cell, Change, Inline, Origin, Paragraph, Row, Run, Table, Tracked};
use office_core::xml::{ns, Element, Node};
use office_engine::edit::{self, Edit, Splice};
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde_json::json;

use super::{Dirty, StoryId, WordView};
use crate::{styles, word};

/// The author name used when the host hasn't said whose edits these are.
const ANONYMOUS: &str = "Author";

/// Markup that marks a place rather than holding content: kept where text is marked deleted.
fn is_marker(xml: &Element) -> bool {
    if office_core::formats::docx::controls::is_mark(xml) {
        return true;
    }
    if xml.is(ns::W, "r") && (xml.child(ns::W, "footnoteRef").is_some() || xml.child(ns::W, "endnoteRef").is_some()) {
        return true;
    }
    xml.in_ns(ns::W)
        && matches!(
            xml.local.as_str(),
            "bookmarkStart"
                | "bookmarkEnd"
                | "commentRangeStart"
                | "commentRangeEnd"
                | "proofErr"
                | "permStart"
                | "permEnd"
                | "moveFromRangeStart"
                | "moveFromRangeEnd"
                | "moveToRangeStart"
                | "moveToRangeEnd"
                | "del"
                | "moveFrom"
        )
}

/// A revision element for a change: `<w:ins w:id w:author w:date/>` and the like.
pub(super) fn change_element(local: &str, c: &Change) -> Element {
    let mut el = Element::new(ns::W, local).with_attr(ns::W, "id", &c.id).with_attr(ns::W, "author", &c.author);
    if let Some(date) = &c.date {
        el.set_attr(ns::W, "date", date);
    }
    el
}

/// Deleted text in markup: `w:t` as `w:delText`, field codes as `w:delInstrText`.
fn as_deleted(mut el: Element) -> Element {
    fn walk(e: &mut Element) {
        // (The text in a box that's deleted is still text there.)
        if e.local == "txbxContent" {
            return;
        }
        if e.in_ns(ns::W) {
            match e.local.as_str() {
                "t" => e.local = "delText".into(),
                "instrText" => e.local = "delInstrText".into(),
                _ => {}
            }
        }
        for c in e.elements_mut() {
            walk(c);
        }
    }
    walk(&mut el);
    el
}

/// A revision can contain the runs of a field but not fldSimple itself.
/// Keep the instruction and cached result in one change.
fn field_change(xml: &Element, wrapper: Element) -> Element {
    let marker = |kind: &str| Element::new(ns::W, "r").with_child(Element::new(ns::W, "fldChar").with_attr(ns::W, "fldCharType", kind));
    let mut begin = marker("begin");
    let fld = begin.child_mut(ns::W, "fldChar").unwrap();
    for name in ["fldLock", "dirty"] {
        if let Some(value) = xml.attr_ns(ns::W, name) {
            fld.set_attr(ns::W, name, value);
        }
    }
    if let Some(data) = xml.child(ns::W, "fldData") {
        fld.push(data.clone());
    }
    let code =
        Element::new(ns::W, "instrText").with_attr(ns::XML, "space", "preserve").with_text(xml.attr_ns(ns::W, "instr").unwrap_or(""));
    let mut field = wrapper.with_child(begin).with_child(Element::new(ns::W, "r").with_child(code));
    // (One that says nothing, such as an index entry, hasn't got a place for that.)
    for (i, child) in xml.elements().filter(|e| !e.is(ns::W, "fldData")).enumerate() {
        if i == 0 {
            field.push(marker("separate"));
        }
        field.push(child.clone());
    }
    field.with_child(marker("end"))
}

/// Raw markup marked deleted: a run (a field's code, a note's reference) inside `w:del`, and
/// another author's raw insertion with its content in a `w:del` inside it.
fn wrap_deleted(xml: &Element, c: &Change) -> Element {
    if xml.is(ns::W, "fldSimple") {
        return as_deleted(field_change(xml, change_element("del", c)));
    }
    if xml.is(ns::W, "ins") {
        let mut ins = xml.clone();
        let mut del = change_element("del", c);
        del.children = std::mem::take(&mut ins.children)
            .into_iter()
            .map(|n| if let Node::Element(e) = n { Node::Element(as_deleted(e)) } else { n })
            .collect();
        ins.push(del);
        return ins;
    }
    change_element("del", c).with_child(as_deleted(xml.clone()))
}

/// Raw markup that can sit inside a `w:del`.
fn can_wrap(xml: &Element) -> bool {
    xml.in_ns(ns::W) && matches!(xml.local.as_str(), "r" | "fldSimple" | "ins" | "sdt" | "smartTag" | "customXml")
}

/// Both changes a paragraph's mark can have: inserted by one author, deleted by another.
fn mark_changes(p: &Paragraph) -> (Option<Change>, Option<Change>) {
    let Some(rpr) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")).and_then(|ppr| ppr.child(ns::W, "rPr")) else { return (None, None) };
    let change = |local: &str| {
        rpr.child(ns::W, local).map(|el| Change {
            id: el.attr_ns(ns::W, "id").unwrap_or("").to_string(),
            author: el.attr_ns(ns::W, "author").unwrap_or("").to_string(),
            date: el.attr_ns(ns::W, "date").map(str::to_string),
        })
    };
    (change("ins"), change("del"))
}

/// Marks a paragraph's mark deleted, keeping another author's insertion of it.
pub(super) fn delete_mark(p: &mut Paragraph, c: &Change) {
    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    let ppr = o.child_or_insert(ns::W, "pPr");
    if ppr.child(ns::W, "rPr").is_none() {
        ppr.place(Element::new(ns::W, "rPr"), office_core::formats::docx::PPR);
    }
    ppr.child_mut(ns::W, "rPr").unwrap().place(change_element("del", c), RPR);
    p.mark = Some(p.mark.clone().unwrap_or_default());
    p.origin = Origin::new(o);
}

/// Whether a paragraph's mark was put in by the author `ids` are for, and isn't accepted yet.
pub(super) fn own_new_mark(p: &Paragraph, ids: &ChangeIds) -> bool {
    p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr", "ins"])).is_some_and(|m| ids.own_mark(m))
}

/// Sets (or with `None`, clears) the change on a paragraph's mark.
pub(crate) fn set_mark_change(p: &mut Paragraph, change: Option<(&str, &Change)>) {
    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    let ppr = o.child_or_insert(ns::W, "pPr");
    if ppr.child(ns::W, "rPr").is_none() {
        ppr.place(Element::new(ns::W, "rPr"), office_core::formats::docx::PPR);
    }
    let rpr = ppr.child_mut(ns::W, "rPr").unwrap();
    rpr.remove_children(ns::W, "ins");
    rpr.remove_children(ns::W, "del");
    if let Some((local, c)) = change {
        rpr.place(change_element(local, c), RPR);
    }
    // The writer leaves the mark's properties alone while the model's say the same.
    p.mark = Some(p.mark.clone().unwrap_or_default());
    p.origin = Origin::new(o);
}

/// Joins neighboring runs that look the same and carry the same marks, around inlines `lo..=hi`.
fn join_around(p: &mut Paragraph, lo: usize, hi: usize) {
    let mut i = lo.saturating_sub(1);
    let mut hi = hi.min(p.content.len());
    while i + 1 < p.content.len() && i <= hi {
        let join = match (&p.content[i], &p.content[i + 1]) {
            // Text inserted in one change is one run, whatever runs it was typed into.
            (Inline::Text(a), Inline::Text(b)) => {
                a.props == b.props
                    && a.link == b.link
                    && a.tracked == b.tracked
                    && (a.origin.id() == b.origin.id() || (a.tracked.inserted.is_some() && a.tracked.deleted.is_none()))
            }
            _ => false,
        };
        if join {
            let Inline::Text(b) = p.content.remove(i + 1) else { unreachable!() };
            if let Inline::Text(a) = &mut p.content[i] {
                a.text.push_str(&b.text);
            }
            hi = hi.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    p.content.retain(|x| !matches!(x, Inline::Text(r) if r.text.is_empty()));
}

/// Hands out new changes by this copy's author, each under an id of its own: Word gives every
/// `w:ins`, `w:del` and `w:rPrChange` its own. A shared copy only uses ids ending in its own
/// three digits, so two copies making changes at the same time never pick the same one.
pub(crate) struct ChangeIds {
    next: u64,
    site: Option<u64>,
    /// Ids in use past [`ID_CEILING`], which new ids can reach and mustn't take.
    high: BTreeSet<u64>,
    author: String,
    date: Option<String>,
    /// The ids handed out here so far, lowest first, while there's no name to sign them with.
    unsigned: Option<Vec<u64>>,
}

/// The highest id Word itself writes (a 32-bit number). Ids past it in a file don't move where
/// new ids start, so a file can't push them to the end of the numbers.
const ID_CEILING: u64 = i32::MAX as u64;

impl ChangeIds {
    pub(crate) fn take(&mut self) -> Change {
        let mut id = self.next.max(1);
        loop {
            if let Some(site) = self.site {
                id = if id <= site { site } else { (id - site).div_ceil(1000).saturating_mul(1000).saturating_add(site) };
            }
            if !self.high.contains(&id) || id == u64::MAX {
                break;
            }
            id += 1;
        }
        self.next = id.saturating_add(1);
        if let Some(unsigned) = &mut self.unsigned {
            unsigned.push(id);
        }
        Change { id: id.to_string(), author: self.author.clone(), date: self.date.clone() }
    }

    /// Whether a change is this copy's author's. With no name yet, only the ones made here are:
    /// Word signs changes "Author" too, when it leaves out who made them.
    fn own(&self, author: &str, id: &str) -> bool {
        author == self.author && self.unsigned.as_ref().is_none_or(|made| has(made, id))
    }

    /// [`Self::own`] for a change's markup.
    fn own_mark(&self, el: &Element) -> bool {
        self.own(el.attr_ns(ns::W, "author").unwrap_or(""), el.attr_ns(ns::W, "id").unwrap_or(""))
    }
}

/// Text that joins a change of the author's next to it takes that change; other text gets a new
/// one for each stretch of it.
struct Stretches {
    current: Option<Change>,
}

impl Stretches {
    fn change(&mut self, ids: &mut ChangeIds) -> Change {
        self.current.get_or_insert_with(|| ids.take()).clone()
    }

    fn breaks(&mut self) {
        self.current = None;
    }
}

/// Marks the text between two offsets inserted by this author. Joining an insertion of theirs
/// right before or after it, it takes that one's change, so typing a word is one change.
pub(super) fn insert_in_para(p: &mut Paragraph, a: u32, b: u32, ids: &mut ChangeIds) {
    if a >= b {
        return;
    }
    let i = text::boundary(p, a);
    let j = text::boundary(p, b);
    let inserted = |k: usize, like: usize| match (p.content.get(k), p.content.get(like)) {
        (Some(Inline::Text(r)), Some(Inline::Text(l))) if r.tracked.deleted.is_none() && r.link == l.link => {
            r.tracked.inserted.clone().filter(|c| ids.own(&c.author, &c.id))
        }
        _ => None,
    };
    // One stretch, in or out of one link: only then can the text after it lend its change.
    let first_link = match p.content.get(i) {
        Some(Inline::Text(r)) => Some(r.link.clone()),
        _ => None,
    };
    let whole = p.content[i..j].iter().all(|x| matches!(x, Inline::Text(r) if Some(&r.link) == first_link.as_ref()));
    let before = i.checked_sub(1).and_then(|k| inserted(k, i));
    let after = if whole && j > i { inserted(j, j - 1) } else { None };
    let mut s = Stretches { current: before.or(after).map(|c| *c) };
    let mut link = None;
    for inline in &mut p.content[i..j] {
        match inline {
            Inline::Text(r) => {
                // Text in a link and out of it are in different elements, each its own change.
                if link.as_ref().is_some_and(|l| *l != r.link) {
                    s.breaks();
                }
                link = Some(r.link.clone());
                r.tracked = Tracked { inserted: Some(Box::new(s.change(ids))), deleted: None }
            }
            Inline::Raw { xml } if xml.is(ns::W, "fldSimple") => {
                s.breaks();
                *xml = field_change(xml, change_element("ins", &ids.take()));
            }
            Inline::Raw { xml } if xml.is(ns::W, "r") && (super::notes::note_ref(xml).is_some() || super::has_drawing(xml)) => {
                s.breaks();
                *xml = change_element("ins", &ids.take()).with_child(xml.clone());
            }
            // A citation is a control with a field in it, and goes in whole.
            Inline::Raw { xml } if xml.is(ns::W, "sdt") && xml.path(ns::W, &["sdtPr", "citation"]).is_some() => {
                s.breaks();
                *xml = change_element("ins", &ids.take()).with_child(xml.clone());
            }
            Inline::Image(office_core::model::Image { origin, .. }) | Inline::Break { origin, .. } => {
                s.breaks();
                mark_object(origin, "ins", ids);
            }
            _ => s.breaks(),
        }
    }
    join_around(p, i, j);
}

/// Marks a picture or a break inserted (`ins`) or deleted (`del`). It stays in the model, so it retains its size,
/// media and caret offsets, and its origin holds the change around the original run.
fn mark_object(origin: &mut Origin, name: &str, ids: &mut ChangeIds) {
    let had = origin.get();
    let ins = had.filter(|o| o.is(ns::W, "ins"));
    if had.is_some_and(|o| o.is(ns::W, name) || o.is(ns::W, "del")) || ins.is_some_and(|o| o.child(ns::W, "del").is_some()) {
        return;
    }
    let run = had.and_then(object_in).cloned().unwrap_or_else(|| Element::new(ns::W, "r"));
    let mark = change_element(name, &ids.take()).with_child(run);
    let marked = match ins {
        // Someone else's: a deletion inside their insertion.
        Some(ins) => Element { children: vec![Node::Element(mark)], ..ins.clone() },
        None => mark,
    };
    *origin = Origin::new(marked);
}

/// Marks all the text in some blocks deleted, this author's own insertions too: it's been moved.
pub(super) fn delete_all(blocks: &mut [Block], ids: &mut ChangeIds) {
    let last = blocks.len().saturating_sub(1);
    for (i, b) in blocks.iter_mut().enumerate() {
        match b {
            Block::Paragraph(p) => {
                let mut s = Stretches { current: None };
                for inline in &mut p.content {
                    match inline {
                        Inline::Text(r) if r.tracked.deleted.is_none() => r.tracked.deleted = Some(Box::new(s.change(ids))),
                        Inline::Image(office_core::model::Image { origin, .. }) | Inline::Break { origin, .. } => {
                            mark_object(origin, "del", ids);
                        }
                        Inline::Raw { xml } if !is_marker(xml) && can_wrap(xml) => *xml = wrap_deleted(xml, &ids.take()),
                        _ => {}
                    }
                }
                if i < last && mark_changes(p).1.is_none() {
                    delete_mark(p, &ids.take());
                }
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    let mut o = row.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tr"));
                    let pr = o.child_or_insert(ns::W, "trPr");
                    if pr.child(ns::W, "del").is_none() {
                        pr.place(change_element("del", &ids.take()), &[&["ins"], &["del"], &["trPrChange"]]);
                    }
                    row.origin = Origin::new(o);
                }
            }
            Block::Raw { .. } => {}
        }
    }
}

/// Marks the selection deleted. Returns the bytes removed outright, such as
/// text the same author inserted.
fn delete_in_para(p: &mut Paragraph, a: u32, b: u32, ids: &mut ChangeIds) -> i64 {
    if a >= b {
        return 0;
    }
    let i = text::boundary(p, a);
    let mut end = text::boundary(p, b);
    let deleted = |k: usize, like: usize| match (p.content.get(k), p.content.get(like)) {
        (Some(Inline::Text(r)), Some(Inline::Text(l))) if r.link == l.link => {
            r.tracked.deleted.clone().filter(|c| ids.own(&c.author, &c.id))
        }
        _ => None,
    };
    let kept = |x: &Inline| match x {
        Inline::Text(r) => r.tracked.deleted.is_some(),
        Inline::Raw { xml } => is_marker(xml) || can_wrap(xml),
        _ => false,
    };
    let first_link = p.content[i..end].iter().find_map(|x| match x {
        Inline::Text(r) => Some(r.link.clone()),
        _ => None,
    });
    let one_link = p.content[i..end].iter().all(|x| !matches!(x, Inline::Text(r) if Some(&r.link) != first_link.as_ref()));
    let whole = one_link && !p.content[i..end].iter().any(kept);
    let before = i.checked_sub(1).and_then(|k| deleted(k, i));
    let after = if whole && end > i { deleted(end, end - 1) } else { None };
    let mut s = Stretches { current: before.or(after).map(|c| *c) };
    let mut removed = 0;
    let mut k = i;
    let mut link = None;
    while k < end {
        let n = text::inline_len(&p.content[k]);
        if let Inline::Text(r) = &p.content[k] {
            if link.as_ref().is_some_and(|l| *l != r.link) {
                s.breaks();
            }
            link = Some(r.link.clone());
        }
        let goes = match &mut p.content[k] {
            Inline::Text(r) if r.tracked.deleted.is_some() => {
                s.breaks();
                false
            }
            Inline::Text(r) if r.tracked.inserted.as_ref().is_some_and(|c| ids.own(&c.author, &c.id)) => true,
            Inline::Text(r) => {
                r.tracked.deleted = Some(Box::new(s.change(ids)));
                false
            }
            Inline::Raw { xml } if is_marker(xml) => {
                s.breaks();
                false
            }
            // Floating drawings stay: their anchors don't show, so nothing says they'd go.
            Inline::Raw { xml } if xml.is(ns::W, "ins") && ids.own_mark(xml) => match super::drawings::only_floating(xml).pop() {
                Some(kept) => {
                    s.breaks();
                    *xml = kept;
                    false
                }
                None => true,
            },
            Inline::Raw { xml } if super::drawings::only_floating(xml).first() == Some(xml) => {
                s.breaks();
                false
            }
            Inline::Raw { xml } if can_wrap(xml) => {
                s.breaks();
                let kept = super::drawings::only_floating(xml);
                if !kept.is_empty() {
                    super::drawings::strip_floating(xml);
                }
                *xml = wrap_deleted(xml, &ids.take());
                // Ones beside something that's deleted go before it, on their own.
                let more = kept.len();
                p.content.splice(k..k, kept.into_iter().map(|xml| Inline::Raw { xml }));
                (k, end) = (k + more, end + more);
                removed -= more as i64 * i64::from(n);
                false
            }
            Inline::Image(office_core::model::Image { origin, .. }) | Inline::Break { origin, .. } => {
                s.breaks();
                // One this author put in goes, as their text does.
                let own = origin.get().is_some_and(|o| o.is(ns::W, "ins") && o.child(ns::W, "del").is_none() && ids.own_mark(o));
                if !own {
                    mark_object(origin, "del", ids);
                }
                own
            }
            Inline::Raw { xml } => {
                let kept = super::drawings::only_floating(xml);
                let Some(more) = kept.len().checked_sub(1) else {
                    p.content.remove(k);
                    end -= 1;
                    removed += i64::from(n);
                    continue;
                };
                s.breaks();
                p.content.splice(k..=k, kept.into_iter().map(|xml| Inline::Raw { xml }));
                (k, end) = (k + more, end + more);
                removed -= more as i64 * i64::from(n);
                false
            }
        };
        if goes {
            p.content.remove(k);
            end -= 1;
            removed += i64::from(n);
        } else {
            k += 1;
        }
    }
    join_around(p, i, end);
    removed
}

/// Records a formatting change on each run of `new` whose formatting differs from what it was
/// in `old` (the same paragraph before), keeping the old formatting in `w:rPrChange`. A run
/// with a change recorded keeps the first; text this author inserted needs none. The paragraph
/// mark keeps its formatting, which a change record there couldn't be rejected from. Formatting only
/// the markup has, which the model doesn't read, counts too: the format painter changes it.
pub(super) fn format_in_para(old: &Paragraph, new: &mut Paragraph, ids: &mut ChangeIds, theme: &office_core::drawing::Theme) -> bool {
    let mut changed = false;
    if new.mark != old.mark || marks_differ(old, new) {
        if text::len(new) > 0 {
            new.mark = old.mark.clone();
            changed = true;
        } else if new.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr", "rPrChange"])).is_none() {
            // An empty paragraph shows its mark's formatting: that change is recorded there.
            let mut o = new.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
            let of = |o: &Element| o.path(ns::W, &["pPr", "rPr"]).cloned();
            let had = old.origin.get().and_then(of).unwrap_or_else(|| Element::new(ns::W, "rPr"));
            let mut old_rpr = Element::new(ns::W, "rPr");
            old_rpr.children = had
                .children
                .iter()
                .filter(|n| !matches!(n, Node::Element(e) if e.is(ns::W, "ins") || e.is(ns::W, "del")))
                .cloned()
                .collect();
            patch_run_props(&old.mark.clone().unwrap_or_default(), &mut old_rpr, theme);
            let mut now = of(&o).unwrap_or_else(|| Element::new(ns::W, "rPr"));
            patch_run_props(&new.mark.clone().unwrap_or_default(), &mut now, theme);
            now.place(change_element("rPrChange", &ids.take()).with_child(old_rpr), RPR);
            let ppr = o.child_or_insert(ns::W, "pPr");
            ppr.clear(ns::W, &["rPr"]);
            ppr.place(now, office_core::formats::docx::PPR);
            new.origin = Origin::new(o);
            changed = true;
        }
    }
    let mut at = 0;
    for inline in &mut new.content {
        let n = text::inline_len(inline);
        if let Inline::Text(r) = inline {
            let was = text::run_at(old, at + 1);
            let before = was.map(|r| r.props.clone()).or_else(|| old.mark.as_deref().cloned()).unwrap_or_default();
            let markup = |r: Option<&Run>| r.and_then(|r| r.origin.get()).and_then(|o| o.child(ns::W, "rPr")).cloned();
            let had = was.is_some_and(|w| w.origin.id() != r.origin.id()).then(|| markup(was));
            let restyled = had.as_ref().is_some_and(|had| !same_look(had.as_ref(), markup(Some(r)).as_ref()));
            let own = r.tracked.inserted.as_ref().is_some_and(|c| ids.own(&c.author, &c.id));
            let has = r.origin.get().and_then(|o| o.path(ns::W, &["rPr", "rPrChange"])).is_some();
            if n > 0 && (before != r.props || restyled) && !own && !has {
                let mut o = r.origin.get().cloned().filter(|o| o.is(ns::W, "r")).unwrap_or_else(|| Element::new(ns::W, "r"));
                let had = had.unwrap_or_else(|| markup(Some(r)));
                let mut old_rpr = had.unwrap_or_else(|| Element::new(ns::W, "rPr"));
                patch_run_props(&before, &mut old_rpr, theme);
                if o.child(ns::W, "rPr").is_none() {
                    o.children.insert(0, Node::Element(Element::new(ns::W, "rPr")));
                }
                let mut now = o.child(ns::W, "rPr").cloned().unwrap();
                patch_run_props(&r.props, &mut now, theme);
                now.place(change_element("rPrChange", &ids.take()).with_child(old_rpr), RPR);
                *o.child_mut(ns::W, "rPr").unwrap() = now;
                r.origin = Origin::new(o);
                changed = true;
            }
        }
        at += n;
    }
    changed
}

/// Whether two runs' properties say the same.
fn same_look(a: Option<&Element>, b: Option<&Element>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.same_content(b),
        (a, b) => a.or(b).is_none_or(|e| e.elements().next().is_none()),
    }
}

/// Whether the markup of two paragraphs' marks says something else, their tracked changes aside.
fn marks_differ(old: &Paragraph, new: &Paragraph) -> bool {
    let look = |p: &Paragraph| {
        let mut rpr = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr"])).cloned()?;
        rpr.clear(ns::W, &["ins", "del", "moveFrom", "moveTo"]);
        Some(rpr)
    };
    old.origin.id() != new.origin.id() && !same_look(look(old).as_ref(), look(new).as_ref())
}

/// Whether a change's id is one of `ids`, which new ones always go at the end of.
fn has(ids: &[u64], id: &str) -> bool {
    id.parse().is_ok_and(|id| ids.binary_search(&id).is_ok())
}

/// What a change's author and date become, if it's one to restate.
type Restate<'a> = &'a dyn Fn(&Change) -> Option<Change>;

/// Restates the changes in markup.
fn restate_markup(el: &mut Element, to: Restate) -> bool {
    let mut restated = false;
    if el.attr_ns(ns::W, "author").is_some() {
        if let Some(c) = to(&crate::cells::change_of(el)) {
            el.set_attr(ns::W, "author", c.author);
            if let Some(date) = c.date {
                el.set_attr(ns::W, "date", date);
            }
            restated = true;
        }
    }
    for n in &mut el.children {
        if let Node::Element(e) = n {
            restated |= restate_markup(e, to);
        }
    }
    restated
}

/// [`restate_markup`] in an origin, which stays the same one when there's nothing in it to restate.
fn restate_origin(o: &mut Origin, to: Restate) -> bool {
    let Some(mut el) = o.get().cloned() else { return false };
    let restated = restate_markup(&mut el, to);
    if restated {
        *o = Origin::new(el);
    }
    restated
}

/// [`restate_markup`] in a table's cell.
pub(super) fn restate_cell(cell: &mut Cell, to: Restate) -> bool {
    restate_origin(&mut cell.origin, to) | restate_blocks(&mut cell.blocks, to)
}

/// [`restate_markup`] in some blocks.
fn restate_blocks(blocks: &mut [Block], to: Restate) -> bool {
    let mut restated = false;
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                restated |= restate_origin(&mut p.origin, to);
                for inline in &mut p.content {
                    restated |= match inline {
                        Inline::Text(r) => {
                            let mut any = restate_origin(&mut r.origin, to);
                            for c in [&mut r.tracked.inserted, &mut r.tracked.deleted].into_iter().flatten() {
                                if let Some(new) = to(c) {
                                    (c.author, c.date) = (new.author, new.date);
                                    any = true;
                                }
                            }
                            any
                        }
                        Inline::Raw { xml } => restate_markup(xml, to),
                        Inline::Break { origin: o, .. } => restate_origin(o, to),
                        Inline::Image(img) => restate_origin(&mut img.origin, to),
                    };
                }
            }
            Block::Table(t) => {
                restated |= restate_origin(&mut t.origin, to);
                for row in &mut t.rows {
                    restated |= restate_origin(&mut row.origin, to);
                    for cell in &mut row.cells {
                        restated |= restate_cell(cell, to);
                    }
                }
            }
            Block::Raw { xml, .. } => restated |= restate_markup(xml, to),
        }
    }
    restated
}

/// Puts `name` on the changes with `ids` that nobody's name was there to sign.
fn signed<'a>(ids: &'a [u64], name: &'a str) -> impl Fn(&Change) -> Option<Change> + 'a {
    move |c| (c.author == ANONYMOUS && has(ids, &c.id)).then(|| Change { author: name.to_string(), ..c.clone() })
}

/// What signing the blocks in `container` replaces: a paragraph at a time, in a table's cells too,
/// so it doesn't stand in the way of what others do beside them.
fn signing(blocks: &[Block], container: &[u32], sign: Restate, out: &mut Vec<Splice>) {
    for (i, b) in blocks.iter().enumerate() {
        if let Block::Table(t) = b {
            let mut rows = t.clone();
            rows.rows.iter_mut().for_each(|r| r.cells.iter_mut().for_each(|c| c.blocks.clear()));
            if !restate_blocks(&mut [Block::Table(rows)], sign) {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.cells.iter().enumerate() {
                        signing(&cell.blocks, &[container, &[i as u32, r as u32, c as u32]].concat(), sign, out);
                    }
                }
                continue;
            }
        }
        let mut after = vec![b.clone()];
        if restate_blocks(&mut after, sign) {
            out.push(Splice { container: container.to_vec(), index: i as u32, removed: vec![b.clone()], inserted: after, sides: None });
        }
    }
}

#[derive(Default)]
struct Ids {
    max: u64,
    high: BTreeSet<u64>,
}

impl Ids {
    fn note(&mut self, n: u64) {
        if n > ID_CEILING {
            self.high.insert(n);
        } else {
            self.max = self.max.max(n);
        }
    }

    fn el(&mut self, e: &Element) {
        let revision = e.in_ns(ns::W)
            && (matches!(e.local.as_str(), "ins" | "del" | "moveFrom" | "moveTo")
                || CELL_MARKS.contains(&&*e.local)
                || e.local.ends_with("Change")
                || e.local.ends_with("RangeStart"));
        if revision {
            if let Some(n) = e.attr_ns(ns::W, "id").and_then(|v| v.parse::<u64>().ok()) {
                self.note(n);
            }
        }
        for c in e.elements() {
            self.el(c);
        }
    }

    fn origin(&mut self, o: &Origin) {
        if let Some(e) = o.get() {
            self.el(e);
        }
    }

    fn walk(&mut self, blocks: &[Block]) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    self.origin(&p.origin);
                    for i in &p.content {
                        match i {
                            Inline::Text(r) => {
                                for c in [&r.tracked.inserted, &r.tracked.deleted].into_iter().flatten() {
                                    if let Ok(n) = c.id.parse::<u64>() {
                                        self.note(n);
                                    }
                                }
                                self.origin(&r.origin);
                            }
                            Inline::Raw { xml } => self.el(xml),
                            Inline::Break { origin, .. } => self.origin(origin),
                            Inline::Image(img) => self.origin(&img.origin),
                        }
                    }
                }
                Block::Table(t) => {
                    self.origin(&t.origin);
                    for row in &t.rows {
                        self.origin(&row.origin);
                        for cell in &row.cells {
                            self.origin(&cell.origin);
                            self.walk(&cell.blocks);
                        }
                    }
                }
                Block::Raw { xml, .. } => self.el(xml),
            }
        }
    }
}

impl WordView {
    /// Whether edits are recorded as tracked changes: the document's own setting.
    pub fn tracking(&self) -> bool {
        word(&self.doc).is_some_and(|w| w.track_revisions()) || self.restriction() == Some(crate::Restriction::TrackedChanges)
    }

    /// Turns recording tracked changes on or off. It's the document's setting: saved with it,
    /// and shared with the other copies.
    pub fn set_tracking(&mut self, on: bool) {
        if self.restriction().is_some() {
            self.refused += 1;
            return;
        }
        if self.take_tracking(on) {
            self.shared_extra(json!({ "track": on }));
        }
    }

    /// Whose edits these are, for the tracked changes they make, and for the ones made here while
    /// there was no name to sign them with.
    pub fn set_author(&mut self, name: &str) {
        self.author = name.trim().to_string();
        self.history.seal();
        if self.author.is_empty() {
            return;
        }
        let ids = self.unsigned.take();
        if ids.is_empty() || self.author == ANONYMOUS {
            return;
        }
        let mut steps = Vec::new();
        for story in self.stories() {
            let mut splices = Vec::new();
            signing(self.blocks(story), &[], &signed(&ids, &self.author), &mut splices);
            steps.extend(splices.into_iter().map(|s| super::WStep::Text(story, s)));
        }
        if let Some(mut to) = self.last_section().cloned() {
            if restate_markup(&mut to, &signed(&ids, &self.author)) {
                steps.extend(self.section_step(None, to));
            }
        }
        // It isn't a change of its own to undo: what undo and redo put back is signed too.
        let name = self.author.clone();
        let mut sign = |step: &mut super::WStep| match step {
            super::WStep::Text(_, s) => {
                restate_blocks(&mut s.removed, &signed(&ids, &name));
                restate_blocks(&mut s.inserted, &signed(&ids, &name));
            }
            super::WStep::Style(s) if s.id == crate::SECTION => {
                for sect in s.before.iter_mut().chain(&mut s.after) {
                    restate_markup(sect, &signed(&ids, &name));
                }
            }
            _ => {}
        };
        self.history.each_step(&mut sign);
        // The agents' trail isn't changed: the signing goes on it below, after the changes it signs.
        if steps.is_empty() {
            return;
        }
        for step in &steps {
            self.redo_step(step);
            self.note_step(step, false);
        }
        self.unrecorded = false;
        self.shared_made(&steps);
        // Saved since the change was made, it's saved without the name.
        self.settings_changed |= self.saved == self.history.version();
    }

    /// The time now (a W3C date-time), for the tracked changes edits make.
    pub fn set_now(&mut self, date: &str) {
        self.now = Some(date.to_string()).filter(|d| !d.is_empty());
    }

    /// Whether tracked changes show with their marks (Word's "All Markup"), or as the text
    /// would be with them all accepted ("No Markup").
    /// The color (`RRGGBB`) an author's tracked changes show in.
    pub fn author_color(&mut self, author: &str) -> &'static str {
        self.specs.author_color(author)
    }

    pub fn markup_shown(&self) -> bool {
        !self.specs.hide_markup
    }

    pub fn show_markup(&mut self, show: bool) {
        if self.specs.hide_markup != show {
            return;
        }
        self.specs.hide_markup = !show;
        self.specs.clear();
        self.story_cache.clear();
        self.dirty = Dirty::Full;
        self.stale = true;
        self.revision += 1;
    }

    /// The inspector lists the body first, then headers and footers, then notes.
    pub(super) fn stories(&self) -> impl Iterator<Item = StoryId> {
        let (headers, notes) = word(&self.doc).map_or((0, 0), |w| (w.headers.len(), w.notes.len()));
        std::iter::once(StoryId::Body).chain((0..headers).map(StoryId::Story)).chain((0..notes).map(StoryId::Note))
    }

    /// A story's tracked changes and where they are. The last section's are after the rest of the body's.
    pub(super) fn story_revisions(&self, story: StoryId) -> Vec<(crate::Revision, Option<crate::revisions::Place>)> {
        let blocks = self.blocks(story);
        let mut out = crate::revisions::placed_in(blocks);
        if let Some(r) = self.last_section().filter(|_| story == StoryId::Body).and_then(crate::revisions::section_change) {
            let end = office_engine::pos::story_end(blocks);
            out.push((r, end.map(|p| crate::revisions::Place { path: p.path.0, from: 0, to: p.offset })));
        }
        out
    }

    pub(super) fn revision_at(&self, mut index: usize) -> Option<(StoryId, usize, Option<crate::revisions::Place>)> {
        for story in self.stories() {
            let mut changes = self.story_revisions(story);
            if index < changes.len() {
                return Some((story, index, changes.swap_remove(index).1));
            }
            index -= changes.len();
        }
        None
    }

    /// Select a revision in the story and on the page where it appears.
    pub fn select_revision(&mut self, index: usize) -> bool {
        let Some((story, _, Some(place))) = self.revision_at(index) else { return false };
        let at = |offset| Pos::new(Path(place.path.clone()), offset);
        let shown = self.show_in(story, Selection { anchor: at(place.from), focus: at(place.to) });
        // (One in a box's text, or of a drawing.)
        self.pick_selected();
        shown
    }

    /// Selects something in any story; `false` if no page shows the story.
    pub(super) fn show_in(&mut self, story: StoryId, sel: Selection) -> bool {
        let page = self.pages.iter().position(|p| match story {
            StoryId::Body => true,
            StoryId::Story(i) => p.header == Some(i) || p.footer == Some(i),
            StoryId::Note(i) => p.footnotes.iter().chain(&p.endnotes).any(|s| s.note == i),
            StoryId::Box(_) => false,
        });
        if page.is_none() && !self.pages.is_empty() && !self.stale {
            return false;
        }
        self.story = story;
        self.story_page = page.unwrap_or(0);
        self.stale = true;
        self.set_selection(sel);
        true
    }

    fn author_name(&self) -> String {
        if self.author.is_empty() {
            ANONYMOUS.to_string()
        } else {
            self.author.clone()
        }
    }

    /// A new change by this copy's author, under an id no revision in any story has.
    ///
    /// The next id is kept between edits; a shared copy looks again each time, since the others
    /// add changes of their own.
    pub(crate) fn change_ids(&self) -> ChangeIds {
        let mut next = self.next_change_id.get();
        let mut high = BTreeSet::new();
        // Past the ceiling, new ids could meet ids of the file's: look at them again.
        if next == 0 || self.replica.is_some() || next > ID_CEILING {
            let mut ids = Ids::default();
            for story in self.stories() {
                ids.walk(self.blocks(story));
            }
            if let Some(sect) = self.last_section() {
                ids.el(sect);
            }
            next = next.max(ids.max + 1);
            high = ids.high;
        }
        let site = self.replica.as_ref().map(|r| {
            let mut h = super::fingerprint::Fnv::default();
            std::hash::Hash::hash(r.client(), &mut h);
            std::hash::Hasher::finish(&h) % 999 + 1
        });
        ChangeIds {
            next,
            site,
            high,
            author: self.author_name(),
            date: self.now.clone(),
            unsigned: self.author.is_empty().then(|| self.unsigned.borrow().clone()),
        }
    }

    /// Keeps where `ids` got to, for the next edit.
    pub(crate) fn ids_used(&self, ids: ChangeIds) {
        self.next_change_id.set(ids.next);
        if let Some(made) = ids.unsigned {
            self.unsigned.replace(made);
        }
    }

    /// Word keeps the first set of paragraph properties until review. The paragraph
    /// mark and the section break have their own histories.
    pub(super) fn mark_paragraph(&self, before: &Paragraph, after: &mut Paragraph) {
        if !self.tracking() || after.origin.get().and_then(|o| o.path(ns::W, &["pPr", "pPrChange"])).is_some() {
            return;
        }
        let mut old = before.origin.get().and_then(|o| o.child(ns::W, "pPr")).cloned().unwrap_or_else(|| Element::new(ns::W, "pPr"));
        old.clear(ns::W, &["rPr", "sectPr"]);
        patch_para_props(&before.props, &mut old);
        let mut o = after.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
        let mut ids = self.change_ids();
        o.child_or_insert(ns::W, "pPr").place(change_element("pPrChange", &ids.take()).with_child(old), PPR);
        self.ids_used(ids);
        after.origin = Origin::new(o);
    }

    /// Marks all of a paragraph that's put in between others inserted, its mark too.
    pub(super) fn mark_new_paragraph(&self, p: &mut Paragraph) {
        let mut ids = self.change_ids();
        insert_in_para(p, 0, text::len(p), &mut ids);
        set_mark_change(p, Some(("ins", &ids.take())));
        self.ids_used(ids);
    }

    /// Marks a table whose look changed, and the cells whose own did, with how they were.
    pub(super) fn mark_table(&self, before: &Table, after: &mut Table) {
        self.mark_table_at(before, after, &|_, c| Some(c));
    }

    /// [`Self::mark_table`] where columns moved: `was` says which one a cell was in before, by row, unless it's new.
    pub(super) fn mark_table_at(&self, before: &Table, after: &mut Table, was: &dyn Fn(usize, usize) -> Option<usize>) {
        let mut ids = self.change_ids();
        // `said` is what the model has of the properties, which their markup may not have yet, and whether it changed.
        let mut mark = |was: &Origin, now: &mut Origin, [root, props, change]: [&str; 3], order, said: (&str, Option<Element>, bool)| {
            let old = was.get().and_then(|o| o.child(ns::W, props));
            let new = now.get().and_then(|o| o.child(ns::W, props));
            // Only the first change to one says how it was.
            if styles::same(old, new) && !said.2 || new.is_some_and(|n| n.child(ns::W, change).is_some()) {
                return;
            }
            let mut old = old.cloned().unwrap_or_else(|| Element::new(ns::W, props));
            old.clear(ns::W, &[said.0]);
            if let Some(el) = said.1 {
                old.place(el, order);
            }
            let mut root = now.get().cloned().unwrap_or_else(|| Element::new(ns::W, root));
            root.child_or_insert(ns::W, props).place(change_element(change, &ids.take()).with_child(old), order);
            *now = Origin::new(root);
        };
        let style = before.style.as_ref().map(|s| Element::new(ns::W, "tblStyle").with_attr(ns::W, "val", s));
        let style = ("tblStyle", style, before.style != after.style);
        mark(&before.origin, &mut after.origin, ["tbl", "tblPr", "tblPrChange"], styles::TABLE, style);
        let cells = after.rows.iter_mut().enumerate().flat_map(|(r, row)| row.cells.iter_mut().enumerate().map(move |(c, x)| (r, c, x)));
        for (r, c, now) in cells {
            let Some(was) = was(r, c).and_then(|c| before.rows.get(r)?.cells.get(c)) else { continue };
            // As it was written, unless it's changed since it was read.
            let shd = was.origin.get().and_then(|o| o.path(ns::W, &["tcPr", "shd"]));
            let read = shd.filter(|s| office_core::formats::docx::read_shading(s) == was.fill).cloned();
            let fill = read.or_else(|| {
                let c = was.fill.as_ref()?;
                let hex = super::resolve::paint_color(self.doc.theme.as_ref(), c).rgb.hex();
                let shd = Element::new(ns::W, "shd").with_attr(ns::W, "val", "clear").with_attr(ns::W, "color", "auto");
                Some(shd.with_attr(ns::W, "fill", hex))
            });
            let fill = ("shd", fill, was.fill != now.fill);
            mark(&was.origin, &mut now.origin, ["tc", "tcPr", "tcPrChange"], styles::CELL, fill);
        }
        self.ids_used(ids);
    }

    /// Marks a row whose height or place at the top of each page changed, with how it was.
    pub(super) fn mark_row_look(&self, before: &Row, after: &mut Row) {
        let had = after.origin.get().and_then(|o| o.path(ns::W, &["trPr", "trPrChange"])).is_some();
        if !self.tracking() || had {
            return;
        }
        let mut old = before.origin.get().and_then(|o| o.child(ns::W, "trPr")).cloned().unwrap_or_else(|| Element::new(ns::W, "trPr"));
        old.clear(ns::W, &["ins", "del", "tblHeader"]);
        if before.header {
            old.push(Element::new(ns::W, "tblHeader"));
        }
        let mut ids = self.change_ids();
        let mut o = after.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tr"));
        o.child_or_insert(ns::W, "trPr").push(change_element("trPrChange", &ids.take()).with_child(old));
        self.ids_used(ids);
        after.origin = Origin::new(o);
    }

    /// Marks a table's cells with one change: `cellIns` or `cellDel`.
    pub(super) fn mark_cells<'a>(&self, cells: impl Iterator<Item = &'a mut Cell>, name: &str) {
        let mut ids = self.change_ids();
        let mark = change_element(name, &ids.take());
        self.ids_used(ids);
        for cell in cells {
            crate::cells::change_props(cell, |pr| {
                pr.clear(ns::W, &CELL_MARKS);
                pr.place(mark.clone(), styles::CELL);
            });
        }
    }

    /// Whether a cell is new, by this author, and not accepted yet: taking it out again needs no mark.
    pub(super) fn is_new_cell(&self, row: &Row, cell: &Cell) -> bool {
        let of_row = row.origin.get().and_then(|o| o.path(ns::W, &["trPr", "ins"]));
        cell_mark(cell, "cellIns", false).or(of_row).is_some_and(|m| self.change_ids().own_mark(m))
    }

    /// Marks a table's column deleted. Cells that are across others too only get narrower once that's accepted. False
    /// when it's all this author's own insertion, which just goes.
    pub(super) fn mark_column(&self, t: &mut Table, column: usize) -> bool {
        let places: Vec<usize> =
            (0..t.rows.len()).filter(|&r| tcs(t, r).iter().any(|tc| tc.col == column && tc.span == 1 && !tc.joined)).collect();
        if places.is_empty() {
            return true;
        }
        let own: Vec<bool> = t.rows.iter().map(|row| row.cells.get(column).is_some_and(|c| self.is_new_cell(row, c))).collect();
        if places.iter().all(|&r| own[r]) {
            return false;
        }
        if places.iter().any(|&r| own[r]) {
            // The author's own among them go at once, and what's beside each gets its room.
            let mut parts = crate::cells::take_apart(t);
            for &r in places.iter().filter(|&&r| own[r]) {
                let mut c = 0;
                let before = |p: &&crate::cells::Part| {
                    c += p.span;
                    c <= column
                };
                let i = parts[r].iter().take_while(before).count();
                if parts[r].len() > 1 {
                    let gone = parts[r].remove(i);
                    parts[r][i.saturating_sub(1)].span += gone.span;
                }
            }
            crate::cells::put_together(t, parts);
        }
        let marked = |r: usize| cell_mark(&t.rows[r].cells[column], "cellDel", false).is_some();
        let new: Vec<usize> = places.iter().copied().filter(|&r| !own[r] && !marked(r)).collect();
        let cells = t.rows.iter_mut().enumerate().filter(|(r, _)| new.contains(r)).filter_map(|(_, row)| row.cells.get_mut(column));
        self.mark_cells(cells, "cellDel");
        // Its text too: some apps only go by that.
        let mut ids = self.change_ids();
        for &r in &new {
            delete_all(&mut t.rows[r].cells[column].blocks, &mut ids);
        }
        self.ids_used(ids);
        true
    }

    /// A drawing's markup marked deleted, or `None` when its author is the one who put it in.
    pub(super) fn deleted_markup(&self, own: &Element) -> Option<Element> {
        let mut ids = self.change_ids();
        if own.is(ns::W, "ins") && ids.own_mark(own) {
            return None;
        }
        let xml = wrap_deleted(own, &ids.take());
        self.ids_used(ids);
        Some(xml)
    }

    /// Returns false when the author is deleting their own unaccepted row.
    pub(super) fn mark_row(&self, row: &mut Row, insert: bool) -> bool {
        let mut o = row.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tr"));
        let props = o.child_or_insert(ns::W, "trPr");
        if !insert {
            if props.child(ns::W, "del").is_some() {
                return true;
            }
            if props.child(ns::W, "ins").is_some_and(|e| self.change_ids().own_mark(e)) {
                return false;
            }
        }
        let mut ids = self.change_ids();
        props.place(change_element(if insert { "ins" } else { "del" }, &ids.take()), &[&["ins"], &["del"], &["trPrChange"]]);
        self.ids_used(ids);
        row.origin = Origin::new(o);
        true
    }

    /// Marks `sel` deleted instead of removing it. The caret goes to the start, or with
    /// `to_end`, past the deleted text (where Word types over a selection, and where Delete
    /// moves to).
    pub(crate) fn tracked_delete(&mut self, sel: &Selection, to_end: bool) -> Edit {
        let (from, to) = sel.ordered();
        if from == to {
            return Edit { splices: Vec::new(), selection: Some(Selection::caret(from)) };
        }
        let mut ids = self.change_ids();
        let root = self.blocks_mut(self.story);
        let paths = pos::paras_between(root, &from.path, &to.path);
        let mut splices = Vec::new();
        let mut end = to.clone();
        for (k, path) in paths.iter().enumerate().rev() {
            let Some(len) = pos::para(root, path).map(text::len) else { continue };
            let last = k + 1 == paths.len();
            let a = if *path == from.path { from.offset } else { 0 };
            let b = if *path == to.path { to.offset } else { len };
            // The mark between this paragraph and the next goes too, when they're neighbors.
            let next = (!last).then(|| paths[k + 1].clone()).filter(|n| *n == path.sibling(path.block() + 1));
            let mut join = false;
            let mut removed = 0;
            if let Some(s) = edit::change_para(root, path, |p| {
                removed = delete_in_para(p, a, b, &mut ids);
                if next.is_some() {
                    match mark_changes(p) {
                        (_, Some(_)) => {}
                        (Some(c), None) if ids.own(&c.author, &c.id) => join = true,
                        _ => delete_mark(p, &ids.take()),
                    }
                }
            }) {
                splices.push(s);
            }
            if *path == to.path {
                end.offset = (i64::from(end.offset) - removed).max(0) as u32;
            }
            if let (true, Some(next)) = (join, next) {
                // A paragraph mark this author inserted goes: the paragraphs join, taking the
                // next one's mark and properties, as Word does.
                let (Some(p), Some(n)) = (pos::para(root, path).cloned(), pos::para(root, &next).cloned()) else { continue };
                let shift = text::len(&p);
                let mut joined = n;
                let mut content = p.content;
                let at = content.len();
                content.append(&mut joined.content);
                joined.content = content;
                join_around(&mut joined, at, at);
                splices.push(edit::replace(root, path.container(), path.block(), 2, vec![Block::Paragraph(joined)]));
                let level = path.0.len() - 1;
                if end.path == next {
                    end = Pos::new(path.clone(), end.offset + shift);
                } else if end.path.0.len() > level && end.path.0[..level] == path.0[..level] && end.path.0[level] > next.block() {
                    end.path.0[level] -= 1;
                }
            }
        }
        self.ids_used(ids);
        let mut at = if to_end { end } else { from };
        if matches!(self.story, StoryId::Note(_)) {
            if let Some((_, _, after)) = self.own_marks().into_iter().find(|(path, start, _)| *path == at.path && *start == at.offset) {
                at.offset = after;
            }
        }
        Edit { splices, selection: Some(Selection::caret(at)) }
    }

    /// Marks what an edit put in between `from` and `to` inserted: the text, and the paragraph
    /// marks of the paragraphs it ended.
    pub(crate) fn mark_inserted(&mut self, from: &Pos, to: &Pos) -> Vec<Splice> {
        if from >= to {
            return Vec::new();
        }
        let mut ids = self.change_ids();
        let root = self.blocks_mut(self.story);
        let mut paths = pos::paras_between(root, &from.path, &to.path);
        // Inserted rows already cover their cells. The paragraph before the
        // table still needs its split recorded so rejecting can join it back.
        if from.path.container() == to.path.container() {
            paths.retain(|p| p.container() == from.path.container());
        }
        // The paragraph the edit split keeps its markup, but its mark now ends the last
        // paragraph: a change already on that mark (an earlier insertion of it) goes there too.
        let carried = match (paths.first(), paths.last()) {
            (Some(first), Some(last)) if paths.len() > 1 && first.container() == last.container() => {
                pos::para(root, first).map(mark_changes).filter(|(ins, del)| ins.is_some() || del.is_some())
            }
            _ => None,
        };
        let mut splices = Vec::new();
        for (k, path) in paths.iter().enumerate() {
            let Some(len) = pos::para(root, path).map(text::len) else { continue };
            let last = k + 1 == paths.len();
            let a = if k == 0 { from.offset } else { 0 };
            let b = if last { to.offset } else { len };
            let ends = !last && paths[k + 1].container() == path.container();
            if let Some(s) = edit::change_para(root, path, |p| {
                insert_in_para(p, a, b, &mut ids);
                if ends {
                    set_mark_change(p, Some(("ins", &ids.take())));
                }
                if let (true, Some((ins, del))) = (last, &carried) {
                    set_mark_change(p, ins.as_ref().map(|c| ("ins", c)));
                    if let Some(del) = del {
                        delete_mark(p, del);
                    }
                }
            }) {
                edit::push(&mut splices, s);
            }
        }
        self.ids_used(ids);
        splices
    }

    /// Records the formatting changes `splices` (from `edit::format_runs`) made, as more splices.
    pub(crate) fn mark_formatted(&mut self, splices: &[Splice]) -> Vec<Splice> {
        let mut ids = self.change_ids();
        let theme = self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office);
        let root = self.blocks_mut(self.story);
        let mut out = Vec::new();
        for s in splices {
            for (i, (old, new)) in s.removed.iter().zip(&s.inserted).enumerate() {
                let (Block::Paragraph(old), Block::Paragraph(_)) = (old, new) else { continue };
                let mut path = s.container.clone();
                path.push(s.index + i as u32);
                // Only the runs' markup changes, which comparing blocks doesn't see.
                let path = Path(path);
                let Some(mut p) = pos::para(root, &path).cloned() else { continue };
                if format_in_para(old, &mut p, &mut ids, &theme) {
                    out.push(edit::replace(root, path.container(), path.block(), 1, vec![Block::Paragraph(p)]));
                }
            }
        }
        self.ids_used(ids);
        out
    }

    /// Copied text as it reads: tracked deletions left out and insertions as plain text.
    pub(crate) fn without_changes(blocks: &mut [Block]) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    p.content.retain(|i| crate::revisions::object_deletion(i).is_none());
                    p.content.retain(|i| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some()));
                    p.content.retain(|i| !matches!(i, Inline::Raw { xml } if xml.is(ns::W, "del") || xml.is(ns::W, "moveFrom")));
                    // Inserted markup the model keeps whole comes out of its wrapper, its
                    // deleted parts left out.
                    p.content = std::mem::take(&mut p.content)
                        .into_iter()
                        .flat_map(|i| match i {
                            Inline::Raw { xml } if xml.is(ns::W, "ins") || xml.is(ns::W, "moveTo") => xml
                                .elements()
                                .filter(|e| !e.is(ns::W, "del") && !e.is(ns::W, "moveFrom"))
                                .map(|e| Inline::Raw { xml: e.clone() })
                                .collect(),
                            i => vec![i],
                        })
                        .collect();
                    for i in &mut p.content {
                        if let (Some(_), Inline::Image(office_core::model::Image { origin, .. }) | Inline::Break { origin, .. }) =
                            (crate::revisions::object_insertion(i).cloned(), i)
                        {
                            *origin = origin.get().and_then(object_in).cloned().map(Origin::new).unwrap_or_default();
                        }
                    }
                    fn unformat(e: &mut Element) {
                        e.remove_children(ns::W, "rPrChange");
                        e.elements_mut().for_each(unformat);
                    }
                    for i in &mut p.content {
                        if let Inline::Raw { xml } = i {
                            unformat(xml);
                        }
                    }
                    for r in p.runs_mut() {
                        r.tracked = Tracked::default();
                        let has = r.origin.get().and_then(|o| o.path(ns::W, &["rPr", "rPrChange"])).is_some();
                        if has {
                            let mut o = r.origin.get().cloned().unwrap();
                            o.child_mut(ns::W, "rPr").unwrap().remove_children(ns::W, "rPrChange");
                            r.origin = Origin::new(o);
                        }
                    }
                }
                Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| Self::without_changes(&mut c.blocks)),
                Block::Raw { .. } => {}
            }
        }
    }

    /// Another copy turned tracking on or off.
    pub(crate) fn take_tracking(&mut self, on: bool) -> bool {
        if self.tracking() == on {
            return false;
        }
        crate::word_mut(&mut self.doc).set_track_revisions(on);
        self.settings_changed = true;
        // What's typed before and after undoes separately.
        self.history.seal();
        true
    }
}
