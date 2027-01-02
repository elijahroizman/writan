//! Changes to a sheet's pictures and shapes, as steps for undo, other copies and the crash log.
//!
//! A step says of each what it was and what it is, and which one it's over. Making it, or taking it back, changes
//! only what the step changed: someone else may have moved the same shape, or changed another part of how it looks,
//! meanwhile. So these never stand in each other's way, as [`super::follow`]'s don't.

use std::collections::{HashMap, HashSet};

use office_core::drawing::shape::{LN, SP_PR};
use office_core::formats::xlsx::shapes;
use office_core::model::{ChartAnchor, Moves, Origin, SheetPicture};
use office_core::opc::Package;
use office_core::xml::{Element, Node};
use office_engine::merge;
use serde::{Deserialize, Serialize};

use super::{CStep, SheetsView, Shift};

/// A picture or shape, and where it is among the others.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Placed {
    picture: SheetPicture,
    /// The one right under it, and how many are.
    over: Option<u32>,
    at: usize,
}

/// One that changed. Without `from` it's new, and without `to` it's gone.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShapeChange {
    id: u32,
    from: Option<Placed>,
    to: Option<Placed>,
    /// It has another place among the others, not just others around it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    lifted: bool,
    /// Its place on the sheet only follows from what happened to the cells: where someone moved it wins.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    follows: bool,
}

impl ShapeChange {
    pub(super) fn inverse(&self) -> ShapeChange {
        ShapeChange { id: self.id, from: self.to.clone(), to: self.from.clone(), lifted: self.lifted, follows: self.follows }
    }

    /// Whether these make several shapes one, or take one apart.
    pub(super) fn regroups(changes: &[ShapeChange]) -> bool {
        changes.iter().any(|c| c.to.is_none()) && changes.iter().any(|c| c.from.is_none())
    }

    /// Goes on with `next`, a change to the same shape's text or look right after this one.
    pub(super) fn absorb(&mut self, next: &ShapeChange) -> bool {
        let (Some(was), Some(is), Some(to)) = (&self.to, &next.from, &next.to) else { return false };
        let goes_on = self.id == next.id
            && was.picture.anchor == is.picture.anchor
            && was.picture.xml.id() == is.picture.xml.id()
            && was.over == is.over;
        if goes_on {
            self.to = Some(to.clone());
            self.lifted |= next.lifted;
            self.follows &= next.follows;
        }
        goes_on
    }

    fn sides(&mut self) -> impl Iterator<Item = &mut SheetPicture> {
        [&mut self.from, &mut self.to].into_iter().flatten().map(|p| &mut p.picture)
    }

    pub(super) fn id(&self) -> u32 {
        self.id
    }

    /// What it is before the change (`undone`), or after it.
    pub(super) fn end(&self, undone: bool) -> Option<&SheetPicture> {
        if undone { &self.from } else { &self.to }.as_ref().map(|p| &p.picture)
    }

    /// Changes what it is on both sides. `None` when `f` can't.
    pub(super) fn each_side(&mut self, f: &mut dyn FnMut(&SheetPicture) -> Option<SheetPicture>) -> Option<()> {
        for p in self.sides() {
            *p = f(p)?;
        }
        Some(())
    }

    pub(super) fn approx_bytes(&self) -> usize {
        // The markup is most of it, and both sides often have the same.
        let ids: HashMap<usize, &Origin> =
            [&self.from, &self.to].into_iter().flatten().map(|p| (p.picture.xml.id(), &p.picture.xml)).collect();
        256 + ids.values().map(|xml| super::approx_origin_bytes(xml)).sum::<usize>()
    }

    /// It as others get it: markup that's the same on both sides stays here.
    pub(super) fn to_send(&self) -> ShapeChange {
        let mut out = self.clone();
        if let (Some(from), Some(to)) = (&mut out.from, &mut out.to) {
            if looks_same(&from.picture, &to.picture) {
                (from.picture.xml, to.picture.xml) = Default::default();
            }
        }
        out
    }

    /// Whether it can go over a copy of the workbook that was written: what it needs is in it or in the change.
    /// A picture nothing used was left out of the copy, and the markup the file had is gone.
    pub(super) fn fits_written(&self, pkg: Option<&Package>) -> bool {
        let needs = |p: &SheetPicture| shapes::markup(pkg, p).map(|xml| shapes::needs(&xml)).unwrap_or_default();
        let Some(to) = self.to.as_ref().map(|p| &p.picture) else { return true };
        match &self.from {
            Some(from) if to.xml.get().is_some() => needs(to).is_subset(&needs(&from.picture)),
            Some(from) => from.picture.xml.get().is_none(),
            None => to.source.is_none() && needs(to).is_empty(),
        }
    }

    /// Whether both are about the same shape, where it was the same.
    pub(super) fn starts_as(&self, other: &ShapeChange) -> bool {
        let was = |c: &ShapeChange| c.from.as_ref().map(|p| (p.picture.anchor, p.picture.moves));
        self.id == other.id && was(self) == was(other)
    }

    /// Moves both sides past rows or columns that came or went.
    pub(super) fn past(&mut self, by: &Shift) {
        self.sides().for_each(|p| shift(p, by.rows, by.at, by.n));
    }
}

/// Moves a picture for `n` rows (`rows`) or columns that were inserted at `at`, or deleted for a negative `n`.
pub(super) fn shift(p: &mut SheetPicture, rows: bool, at: u32, n: i64) {
    if p.moves == Moves::Not && p.id != 0 {
        return;
    }
    let to = |i: u32| if i < at { i } else { (i64::from(i) + n).max(i64::from(at)) as u32 };
    let ChartAnchor { from, to: end, .. } = &mut p.anchor;
    let first = if rows { &mut from.row } else { &mut from.col };
    let was = i64::from(*first);
    *first = to(*first);
    let by = i64::from(*first) - was;
    if let Some(end) = end {
        let last = if rows { &mut end.row } else { &mut end.col };
        *last = if p.moves == Moves::ButKeepsSize { (i64::from(*last) + by).max(0) as u32 } else { to(*last) };
    }
}

/// Markup without where namespaces are declared, which differs with where it's from and means nothing.
fn undeclared(mut el: Element) -> Element {
    el.attrs.retain(|a| !a.is_ns_decl());
    el.elements_mut().for_each(|e| *e = undeclared(std::mem::replace(e, Element::new("", ""))));
    el
}

/// A shape's markup, for merging.
fn alone(pkg: Option<&Package>, p: &SheetPicture) -> Option<Element> {
    shapes::markup(pkg, p).map(undeclared)
}

/// Whether two of one shape look the same, as far as their own markup says.
fn looks_same(a: &SheetPicture, b: &SheetPicture) -> bool {
    a.xml.id() == b.xml.id()
        || matches!((a.xml.get(), b.xml.get()), (Some(a), Some(b)) if a.same_content(b) || undeclared(a.clone()).same_content(&undeclared(b.clone())))
}

/// What each of these holds one of, in the order they go in. Elsewhere, two people's changes to one part don't mix.
fn slots(of: &str) -> Option<&'static [&'static [&'static str]]> {
    Some(match of {
        "sp" => &[&["nvSpPr"], &["spPr"], &["style"], &["txBody"]],
        "pic" => &[&["nvPicPr"], &["blipFill"], &["spPr"], &["style"]],
        "cxnSp" => &[&["nvCxnSpPr"], &["spPr"], &["style"]],
        "nvSpPr" | "nvPicPr" | "nvCxnSpPr" | "nvGrpSpPr" => &[&["cNvPr"], &["cNvSpPr", "cNvPicPr", "cNvCxnSpPr", "cNvGrpSpPr"]],
        "cNvPr" => &[&["hlinkClick"], &["hlinkHover"], &["extLst"]],
        "spPr" | "grpSpPr" => SP_PR,
        "xfrm" => &[&["off"], &["ext"], &["chOff"], &["chExt"]],
        "ln" => LN,
        "blipFill" => &[&["blip"], &["srcRect"], &["tile", "stretch"]],
        "txBody" => &[&["bodyPr"], &["lstStyle"], &["p"]],
        "bodyPr" => &[&["prstTxWarp"], &["noAutofit", "normAutofit", "spAutoFit"], &["scene3d"], &["sp3d", "flatTx"], &["extLst"]],
        "off" | "ext" | "chOff" | "chExt" | "srcRect" => &[],
        _ => return None,
    })
}

/// What `theirs` made of `base`, made to `ours`: each attribute and part one of them changed. Where both did it's
/// theirs, or with `back` ours.
fn merged(base: &Element, ours: &Element, theirs: &Element, back: bool) -> Element {
    if base.same_content(ours) || ours.same_content(theirs) {
        return theirs.clone();
    }
    if base.same_content(theirs) {
        return ours.clone();
    }
    // Text goes by letter, or by paragraph where both changed the same, unless one of them put in or took out some.
    if theirs.local == "txBody" && [base, ours, theirs].iter().all(|e| e.elements().any(|e| e.local == "p")) {
        let part = |e: &Element, text: bool| Element {
            children: e.children.iter().filter(|n| matches!(n, Node::Element(c) if (c.local == "p") == text)).cloned().collect(),
            ..e.clone()
        };
        let mut out = merged(&part(base, false), &part(ours, false), &part(theirs, false), back);
        let [b, o, t] = [base, ours, theirs].map(|e| part(e, true));
        let (first, second) = if back { (&o, &t) } else { (&t, &o) };
        let text = merge::drawing_text(&b, first, second).unwrap_or_else(|| {
            let mut text = first.clone();
            if [&b, second].iter().all(|e| e.children.len() == text.children.len()) {
                let each = b.elements().zip(o.elements()).zip(t.elements());
                text.children = each.map(|((b, o), t)| Node::Element(merged(b, o, t, back))).collect();
            }
            text
        });
        out.children.extend(text.children);
        return out;
    }
    let slots = slots(&theirs.local).filter(|slots| {
        let slot = |c: &Element| slots.iter().position(|s| s.contains(&c.local.as_str()));
        // Paragraphs have no names to tell them apart.
        let apart = |e: &&Element| {
            let mut seen = HashSet::new();
            e.children.iter().all(|n| match n {
                Node::Element(c) => slot(c).is_some_and(|i| seen.insert(i)),
                Node::Text(t) => t.trim().is_empty(),
                _ => false,
            })
        };
        base.local == theirs.local && ours.local == theirs.local && [base, ours, theirs].iter().all(apart)
    });
    let Some(slots) = slots else {
        return if back { ours.clone() } else { theirs.clone() };
    };
    let mut out = Element { children: Vec::new(), ..theirs.clone() };
    let of = |e: &Element, a: &office_core::xml::Attr| e.attrs.iter().find(|b| b.local == a.local && b.ns == a.ns).map(|b| b.value.clone());
    // What ours changed and theirs left.
    let gone = |a: &office_core::xml::Attr| of(ours, a).is_none() && of(base, a).is_some_and(|was| back || was == a.value);
    out.attrs.retain(|a| !gone(a));
    for a in &ours.attrs {
        let (was, is) = (of(base, a), of(theirs, a));
        if was != is && !(back && was.as_ref() != Some(&a.value)) {
            continue;
        }
        match out.attrs.iter_mut().find(|b| b.local == a.local && b.ns == a.ns) {
            Some(b) => b.value.clone_from(&a.value),
            None => out.attrs.push(a.clone()),
        }
    }
    for slot in slots {
        let child = |e: &Element| e.elements().find(|c| slot.contains(&c.local.as_str())).cloned();
        let both = match (child(base), child(ours), child(theirs)) {
            (Some(b), Some(o), Some(t)) => Some(merged(&b, &o, &t, back)),
            (Some(b), None, Some(t)) => Some(t).filter(|t| !back && !b.same_content(t)),
            (Some(b), Some(o), None) => Some(o).filter(|o| !b.same_content(o)),
            (_, Some(o), Some(t)) => Some(if back { o } else { t }),
            (_, o, t) => t.or(o),
        };
        out.children.extend(both.map(Node::Element));
    }
    out
}

/// Calls `f` with the shape numbered `id` in a group's markup. Whether there's one.
fn change_inside(el: &mut Element, id: u32, f: &mut dyn FnMut(&mut Element)) -> bool {
    if shapes::properties(el).and_then(|p| p.attr("id")).and_then(|i| i.parse().ok()) == Some(id) {
        f(el);
        return true;
    }
    el.elements_mut().any(|e| change_inside(e, id, f))
}

/// What changes to shapes meet.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum With {
    /// What others changed meanwhile.
    Others,
    /// The same, for taking changes back, or making them again: what someone else changed since stays.
    Later,
    /// Just what they were made to, after a crash, though it can be written otherwise.
    Written,
}

/// Makes `changes` to `pictures`, and gives what they came to. `pkg` has the markup of those nobody changed.
pub(super) fn put(pkg: Option<&Package>, pictures: &mut Vec<SheetPicture>, changes: &[ShapeChange], with: With) -> Vec<ShapeChange> {
    let back = with == With::Later;
    let before = pictures.clone();
    let find = |list: &[SheetPicture], id: u32| list.iter().position(|p| p.id == id);
    let gone = || changes.iter().filter_map(|c| c.from.as_ref().filter(|_| c.to.is_none()));
    // Shapes made one, or taken apart: half of that would leave some of them twice, or none.
    if ShapeChange::regroups(changes) {
        let as_was = |p: &SheetPicture, was: &SheetPicture| was.anchor == p.anchor && looks_same(was, p);
        if !gone().all(|was| find(pictures, was.picture.id).is_some_and(|i| !back || as_was(&pictures[i], &was.picture))) {
            return Vec::new();
        }
    }
    // What someone else did to one since goes into the group with it.
    let theirs: Vec<(Element, Element, u32)> = gone()
        .filter(|_| with != With::Written)
        .filter_map(|was| {
            let live = &pictures[find(pictures, was.picture.id)?];
            (!looks_same(&was.picture, live)).then(|| Some((alone(pkg, &was.picture)?, alone(pkg, live)?, live.id)))?
        })
        .collect();
    let mut lifted: Vec<(usize, Option<u32>, SheetPicture)> = Vec::new();
    for c in changes {
        let at = find(pictures, c.id);
        match (&c.from, &c.to, at) {
            (None, Some(to), None) => {
                let mut p = to.picture.clone();
                if let Some(mut xml) = p.xml.get().filter(|_| !theirs.is_empty()).cloned() {
                    xml = undeclared(xml);
                    for (was, live, id) in &theirs {
                        change_inside(&mut xml, *id, &mut |el| *el = merged(was, live, el, back));
                    }
                    shapes::describe(&mut p, &xml);
                    p.xml = Origin::new(xml);
                }
                lifted.push((to.at, to.over, p));
            }
            (Some(from), None, Some(i)) => {
                let (was, live) = (&from.picture, &pictures[i]);
                let same = || (was.anchor, was.moves, was.front) == (live.anchor, live.moves, live.front) && looks_same(was, live);
                if !back || same() {
                    pictures.remove(i);
                }
            }
            (Some(from), Some(to), Some(i)) => {
                let (was, is) = (&from.picture, &to.picture);
                let p = &mut pictures[i];
                if was.anchor != is.anchor && (!back && !c.follows || p.anchor == was.anchor) {
                    p.anchor = is.anchor;
                }
                if was.moves != is.moves && (!back || p.moves == was.moves) {
                    p.moves = is.moves;
                }
                if !looks_same(was, is) {
                    let live = p.clone();
                    let kept = (p.anchor, p.moves, p.front, p.source.take());
                    *p = is.clone();
                    (p.anchor, p.moves, p.front, p.source) = kept;
                    if with != With::Written && !looks_same(was, &live) {
                        let sides = [was, &live, is].map(|p| alone(pkg, p));
                        if let [Some(was), Some(live), Some(is)] = sides {
                            let both = merged(&was, &live, &is, back);
                            shapes::describe(p, &both);
                            p.xml = Origin::new(both);
                        }
                    }
                }
                // Taken back, it goes back only from where the change put it.
                let there = || {
                    let at = before.iter().position(|p| p.id == c.id).unwrap_or(0);
                    let over = at.checked_sub(1).map(|i| before[i].id);
                    // Or the one it was over is gone.
                    let gone = |o: u32| !before.iter().any(|p| p.id == o) && at + 1 == from.at;
                    before[at].front == was.front && (over == from.over || from.over.is_some_and(gone))
                };
                if c.lifted && (!back || there()) {
                    let mut p = pictures.remove(i);
                    p.front = is.front;
                    lifted.push((to.at, to.over, p));
                }
            }
            // Someone grouped it since: how it looks changes in there.
            (Some(from), Some(to), None) if !looks_same(&from.picture, &to.picture) => {
                let sides = [&from.picture, &to.picture].map(|p| alone(pkg, p));
                let [Some(was), Some(is)] = sides else { continue };
                for p in pictures.iter_mut() {
                    let Some(mut xml) = p.xml.get().filter(|xml| xml.local == "grpSp").cloned().map(undeclared) else { continue };
                    if change_inside(&mut xml, c.id, &mut |el| *el = merged(&was, el, &is, back)) {
                        shapes::describe(p, &xml);
                        p.xml = Origin::new(xml);
                    }
                }
            }
            _ => {}
        }
    }
    lifted.sort_by_key(|(at, ..)| *at);
    for (at, over, p) in lifted {
        let under = over.and_then(|id| pictures.iter().position(|p| p.id == id));
        let at = match (over, under) {
            (None, _) => 0,
            (_, Some(i)) => i + 1,
            _ => at.min(pictures.len()),
        };
        pictures.insert(at, p);
    }
    settle(pictures);
    let lifted: Vec<u32> = changes.iter().filter(|c| c.lifted).map(|c| c.id).collect();
    changes_between(&before, pictures, &lifted)
}

/// Those under the charts come first, and controls, which are for clicking, last.
fn settle(pictures: &mut [SheetPicture]) {
    pictures.sort_by_key(|p| (p.id == 0, p.front));
}

/// The places in `now`, a list of places all different, of a longest run that goes up.
fn in_order(now: &[usize]) -> HashSet<usize> {
    let (mut ends, mut before) = (Vec::<usize>::new(), vec![None; now.len()]);
    for (i, at) in now.iter().enumerate() {
        let k = ends.partition_point(|&e| now[e] < *at);
        before[i] = k.checked_sub(1).map(|k| ends[k]);
        if k == ends.len() {
            ends.push(i);
        } else {
            ends[k] = i;
        }
    }
    std::iter::successors(ends.last().copied(), |&i| before[i]).collect()
}

/// What takes a sheet's shapes from `before` to `after`. `lifted` are those that were given another place among the
/// others, if that's known: from the order alone it can as well be the others that were.
pub(super) fn changes_between(before: &[SheetPicture], after: &[SheetPicture], lifted: &[u32]) -> Vec<ShapeChange> {
    let place = |list: &[SheetPicture], i: usize| Placed { picture: list[i].clone(), over: i.checked_sub(1).map(|i| list[i].id), at: i };
    let was: HashMap<u32, usize> = before.iter().enumerate().filter(|(_, p)| p.id != 0).map(|(i, p)| (p.id, i)).collect();
    let mut out: Vec<ShapeChange> = Vec::new();
    let is: HashSet<u32> = after.iter().map(|p| p.id).collect();
    for (i, p) in before.iter().enumerate().filter(|(_, p)| p.id != 0 && !is.contains(&p.id)) {
        out.push(ShapeChange { id: p.id, from: Some(place(before, i)), to: None, lifted: false, follows: false });
    }
    let kept: Vec<(usize, usize)> = after.iter().enumerate().filter_map(|(i, p)| Some((i, *was.get(&p.id)?))).collect();
    let others: Vec<(usize, usize)> = kept.iter().filter(|k| !lifted.contains(&after[k.0].id)).copied().collect();
    let stays: HashSet<usize> = if kept.is_sorted_by_key(|k| k.1) {
        kept.iter().map(|k| k.0).collect()
    } else if others.is_sorted_by_key(|k| k.1) {
        others.iter().map(|k| k.0).collect()
    } else {
        in_order(&kept.iter().map(|k| k.1).collect::<Vec<_>>()).into_iter().map(|k| kept[k].0).collect()
    };
    for (i, p) in after.iter().enumerate().filter(|(_, p)| p.id != 0) {
        let Some(&k) = was.get(&p.id) else {
            out.push(ShapeChange { id: p.id, from: None, to: Some(place(after, i)), lifted: false, follows: false });
            continue;
        };
        let old = &before[k];
        let same = old.anchor == p.anchor && old.moves == p.moves && old.front == p.front && looks_same(old, p);
        if same && stays.contains(&i) {
            continue;
        }
        let lifted = !stays.contains(&i) || old.front != p.front;
        out.push(ShapeChange { id: p.id, from: Some(place(before, k)), to: Some(place(after, i)), lifted, follows: false });
    }
    out
}

/// More about a change to shapes.
#[derive(Clone, Copy, Default)]
pub(super) struct How<'a> {
    /// It joins the last change if that was of the same kind, as typing does.
    pub kind: Option<&'static str>,
    /// As [`ShapeChange::follows`].
    pub follows: bool,
    /// As for [`changes_between`].
    pub lifted: &'a [u32],
}

impl SheetsView {
    /// Changes a sheet's pictures and shapes as one step. Whether any changed.
    pub(super) fn change_shapes(&mut self, sheet: usize, f: impl FnOnce(&mut Vec<SheetPicture>)) -> bool {
        self.change_shapes_as(sheet, How::default(), f)
    }

    pub(super) fn change_shapes_as(&mut self, sheet: usize, how: How, f: impl FnOnce(&mut Vec<SheetPicture>)) -> bool {
        let sel = self.sel;
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return false };
        let before = s.pictures.clone();
        f(&mut s.pictures);
        settle(&mut s.pictures);
        let mut shapes = changes_between(&before, &s.pictures, how.lifted);
        shapes.iter_mut().for_each(|c| c.follows = how.follows);
        if shapes.is_empty() {
            return false;
        }
        self.changed(Some(sheet));
        self.record_as(vec![CStep::Shapes { sheet, shapes }], sel, how.kind);
        true
    }

    /// Makes changes to a sheet's shapes where they are now, and gives what they came to.
    pub(super) fn put_shapes(&mut self, sheet: usize, changes: &[ShapeChange], with: With) -> Vec<ShapeChange> {
        let Some(mut pictures) = self.sheets_mut().get_mut(sheet).map(|s| std::mem::take(&mut s.pictures)) else { return Vec::new() };
        let done = put(self.doc.package.as_ref(), &mut pictures, changes, with);
        self.sheets_mut()[sheet].pictures = pictures;
        done
    }

    /// Does what changes the sizes of a sheet's rows or columns, and has the pictures that don't go with those keep
    /// their own, in one undo step. The function that runs every command has many of these, so little of it is in here.
    pub fn around_shapes<T>(&mut self, sheet: usize, f: impl FnOnce(&mut SheetsView) -> T) -> T {
        let held = self.hold_shapes(sheet);
        let out = f(self);
        self.let_go_of_shapes(sheet, held);
        out
    }

    /// Where the pictures are that don't go with a sheet's cells. A group is open then.
    #[inline(never)]
    fn hold_shapes(&mut self, sheet: usize) -> Option<HashMap<u32, Held>> {
        self.sheets().get(sheet).filter(|s| s.pictures.iter().any(is_free))?;
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let held = self.sheets()[sheet].pictures.iter().filter(|p| is_free(p)).map(|p| (p.id, grid.picture_rect(&p.anchor))).collect();
        self.begin_group();
        Some(held)
    }

    #[inline(never)]
    fn let_go_of_shapes(&mut self, sheet: usize, held: Option<HashMap<u32, Held>>) {
        let Some(held) = held else { return };
        self.grid(sheet);
        if let (Some(grid), Some(s)) = (self.grids.get(&sheet), self.sheets().get(sheet)) {
            let mut now: Vec<(u32, ChartAnchor)> = Vec::new();
            for p in s.pictures.iter().filter(|p| is_free(p)) {
                let Some(&(x0, y0, w0, h0)) = held.get(&p.id) else { continue };
                let (x, y, w, h) = grid.picture_rect(&p.anchor);
                let (x0, y0) = if p.moves == Moves::Not { (x0, y0) } else { (x, y) };
                let near = |a: f64, b: f64| (a - b).abs() < 0.51;
                if !(near(x, x0) && near(y, y0) && near(w, w0) && near(h, h0)) {
                    now.push((p.id, grid.anchor_of(x0, y0, w0, h0)));
                }
            }
            if !now.is_empty() {
                self.change_shapes_as(sheet, How { follows: true, ..How::default() }, |all| {
                    for (id, anchor) in now {
                        all.iter_mut().filter(|p| p.id == id).for_each(|p| p.anchor = anchor);
                    }
                });
            }
        }
        self.end_group();
    }
}

/// A picture's box in pixels.
type Held = (f64, f64, f64, f64);

/// Whether a picture doesn't go with the cells, or keeps its size when it does.
fn is_free(p: &SheetPicture) -> bool {
    p.id != 0 && p.moves != Moves::WithCells && p.anchor.to.is_some()
}
