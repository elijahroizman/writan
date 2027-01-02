//! Editing drawings: a click selects one, and it can be deleted, moved, sized, cut and copied.
//!
//! A selected drawing is a selection of the one character its anchor takes in the text, as a picture
//! in the text is, with a note of it in [`WordView::picked`]. Without that note the same selection is
//! text that happens to hold an anchor, and deleting it leaves the drawing: its anchor doesn't show.

use office_core::drawing::{alt, AltText};
use office_core::formats::dml::set_opt;
use office_core::model::{Block, Inline, MediaData, Paragraph};
use office_core::xml::{ns, Element, Node};
use office_engine::edit::{self, Splice};
use office_engine::flow::BlockBox;
use office_engine::measure::Measurer;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;

use super::box_text::BoxPlace;
use super::drawings::{self, Drawn, Shapes};
use super::{vml, StoryId, WordView};

/// A drawing in the story being edited: its paragraph, which inline of that one it's in, and which of
/// the drawings there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawingId {
    pub path: Path,
    pub inline: usize,
    pub nth: usize,
}

impl DrawingId {
    /// What its element on the page is called.
    pub fn name(&self) -> String {
        drawings::drawing_name(&self.path, self.inline, self.nth)
    }
}

/// A selected drawing on its page: the page, its box before it's turned, and by how many degrees.
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize)]
pub struct DrawingBox(pub usize, pub f64, pub f64, pub f64, pub f64, pub f64, pub DrawingKind);

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawingKind {
    /// It has a place of its own, and can be dragged.
    pub floating: bool,
    /// A corner keeps its proportions, as a picture's does.
    pub picture: bool,
    /// It's one of a group's.
    pub inside: bool,
}

/// What's under a point: see [`WordView::under`].
enum Under {
    Nothing,
    Drawing(DrawingId),
    Text(BoxPlace),
    /// The text of the box that's being edited.
    OpenText,
}

/// Where in some markup a drawing is: which child to take at each level. With where the version of it
/// for older Words is, if there's one.
pub(super) struct Place {
    pub at: Vec<usize>,
    pub twin: Option<Vec<usize>>,
}

/// Where the drawings are that [`drawings::collect`] finds, in the same order.
fn places(el: &Element, at: &mut Vec<usize>, out: &mut Vec<Place>) {
    let here = |at: &[usize]| Place { at: at.to_vec(), twin: None };
    match el.local.as_str() {
        "anchor" | "inline" if el.in_ns(ns::WP) => out.push(here(at)),
        "txbxContent" | "rPr" => {}
        "AlternateContent" => {
            let version = |name: &str| el.children.iter().position(|n| matches!(n, Node::Element(e) if e.local == name));
            let first = el.children.iter().position(|n| matches!(n, Node::Element(_)));
            let Some(newer) = version("Choice").or(first) else { return };
            let mut both = [Vec::new(), Vec::new()];
            for (k, found) in [Some(newer), version("Fallback").filter(|k| *k != newer)].into_iter().flatten().zip(&mut both) {
                if let Node::Element(e) = &el.children[k] {
                    at.push(k);
                    each_child(e, at, found);
                    at.pop();
                }
            }
            let [mut newer, older] = both;
            if newer.len() == older.len() {
                newer.iter_mut().zip(older).for_each(|(n, o)| n.twin = Some(o.at));
            }
            out.append(&mut newer);
        }
        name => {
            let old = matches!(name, "pict" | "object");
            for (k, n) in el.children.iter().enumerate() {
                let Node::Element(e) = n else { continue };
                at.push(k);
                if !old {
                    places(e, at, out);
                } else if vml::is_drawing(e) {
                    out.push(here(at));
                }
                at.pop();
            }
        }
    }
}

fn each_child(el: &Element, at: &mut Vec<usize>, out: &mut Vec<Place>) {
    for (k, n) in el.children.iter().enumerate() {
        if let Node::Element(e) = n {
            at.push(k);
            places(e, at, out);
            at.pop();
        }
    }
}

pub(super) fn places_in(xml: &Element) -> Vec<Place> {
    let mut out = Vec::new();
    places(xml, &mut Vec::new(), &mut out);
    out
}

pub(super) fn at_mut<'a>(mut el: &'a mut Element, at: &[usize]) -> Option<&'a mut Element> {
    for &k in at {
        let Some(Node::Element(e)) = el.children.get_mut(k) else { return None };
        el = e;
    }
    Some(el)
}

pub(super) fn at<'a>(mut el: &'a Element, at: &[usize]) -> Option<&'a Element> {
    for &k in at {
        let Some(Node::Element(e)) = el.children.get(k) else { return None };
        el = e;
    }
    Some(el)
}

fn drawing_alt(el: &Element) -> AltText {
    match el.child(ns::WP, "docPr") {
        Some(props) => AltText::read(props),
        None => AltText::new(el.attr("alt"), false),
    }
}

/// The descriptions of the drawings in some markup.
pub(super) fn alts_in(xml: &Element) -> Vec<AltText> {
    places_in(xml).iter().filter_map(|place| shown(drawing_alt(at(xml, &place.at)?))).collect()
}

/// What Word's Table Properties call its description. It can't be decorative.
fn table_alt(t: &office_core::model::Table) -> AltText {
    AltText::new(super::commands::table_link_tag(t).as_deref(), false)
}

/// Alt text, unless it's a tag that says what Writan made the object from.
pub(super) fn shown(alt: AltText) -> Option<AltText> {
    let own = [super::EXCEL_LINK_PREFIX, super::LATEX_MATH_PREFIX].iter().any(|tag| alt.text.starts_with(tag));
    (!own).then_some(alt)
}

/// The pictures in some markup that show a linked Excel chart: which of its drawings each is, and its tag.
pub(super) fn linked_in(xml: &Element) -> Vec<(usize, String)> {
    let tag = |place: Place| {
        let drawing = at(xml, &place.at).filter(|d| drawings::content(d).is_some_and(|c| c.is(ns::PIC, "pic")))?;
        Some(link_tag(drawing)?.to_string())
    };
    places_in(xml).into_iter().enumerate().filter_map(|(nth, place)| Some((nth, tag(place)?))).collect()
}

/// Whether a step brings back a picture that markup shows by a relationship made here. Saving leaves out those that
/// nothing shows (`drop_unused`), so the file crash recovery goes on from can lack it.
pub(super) fn restores_picture(step: &super::WStep) -> bool {
    let super::WStep::Text(_, s) = step else { return false };
    let shown = |blocks: &[Block]| {
        let mut ids = Vec::new();
        drawings::each_raw_in(blocks, &mut |xml| each_relation(&mut xml.clone(), &mut |id| ids.push(id.clone())));
        ids.retain(|id| id.starts_with(RELATION));
        ids
    };
    let had = shown(&s.removed);
    shown(&s.inserted).iter().any(|id| !had.contains(id))
}

/// The tag of the linked Excel chart a drawing shows, which is its description.
pub(super) fn link_tag(drawing: &Element) -> Option<&str> {
    drawing.child(ns::WP, "docPr")?.attr("descr").filter(|d| d.starts_with(super::EXCEL_LINK_PREFIX))
}

/// What to change about a drawing: how far it is from what it's placed from, across and down, and its
/// size, in pixels, and how it's turned.
#[derive(Copy, Clone, Default)]
pub(super) struct Change {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub size: Option<(f64, f64)>,
    /// How far it's turned, in degrees.
    pub turn: Option<f64>,
}

pub(super) fn emu(px: f64) -> String {
    ((px * 9525.0).round() as i64).to_string()
}

pub(super) fn change_drawing(el: &mut Element, change: Change) {
    if !el.in_ns(ns::WP) {
        return vml::change(el, change.x, change.y, change.size, change.turn);
    }
    for (axis, offset) in [("positionH", change.x), ("positionV", change.y)] {
        let Some(offset) = offset else { continue };
        let mut position = drawings::position(el, axis).cloned().unwrap_or_else(|| Element::new(ns::WP, axis));
        position.children = vec![Node::Element(Element::new(ns::WP, "posOffset").with_text(emu(offset)))];
        el.set_attr("", "simplePos", "0");
        // In place of what it said, for older Words too.
        let old = |n: &Node| matches!(n, Node::Element(e) if drawings::find(e, axis).is_some() && e.local != "graphic");
        match el.children.iter().position(old) {
            Some(k) => el.children[k] = Node::Element(position),
            None => {
                let k =
                    el.children.iter().take_while(|n| matches!(n, Node::Element(e) if e.local == "simplePos" || e.local == "positionH"));
                let k = k.count();
                el.children.insert(k, Node::Element(position));
            }
        }
    }
    if let Some((w, h)) = change.size {
        let size = |e: &mut Element| {
            e.set_attr("", "cx", emu(w));
            e.set_attr("", "cy", emu(h));
        };
        size(el.child_or_insert(ns::WP, "extent"));
        // Word 2010's share of the page would count for more.
        el.children.retain(|n| !matches!(n, Node::Element(e) if matches!(e.local.as_str(), "sizeRelH" | "sizeRelV")));
        // The shape says it again.
        let shape = el.child_mut(ns::A, "graphic").and_then(|g| g.child_mut(ns::A, "graphicData")).and_then(|d| d.elements_mut().next());
        let props = shape.and_then(|s| s.elements_mut().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr")));
        if let Some(ext) = props.and_then(|p| p.child_mut(ns::A, "xfrm")).and_then(|x| x.child_mut(ns::A, "ext")) {
            size(ext);
        }
    }
    if let Some(degrees) = change.turn {
        let extent = el.child(ns::WP, "extent").map(|e| ["cx", "cy"].map(|k| e.attr(k).unwrap_or("0").to_string()));
        let shape = el.child_mut(ns::A, "graphic").and_then(|g| g.child_mut(ns::A, "graphicData")).and_then(|d| d.elements_mut().next());
        let Some(shape) = shape else { return };
        let is_props = |e: &Element| matches!(e.local.as_str(), "spPr" | "grpSpPr");
        if shape.is(ns::PIC, "pic") && !shape.elements().any(is_props) {
            shape.push(Element::new(ns::PIC, "spPr"));
        }
        let Some(props) = shape.elements_mut().find(|e| is_props(e)) else { return };
        if props.child(ns::A, "xfrm").is_none() {
            let [w, h] = extent.unwrap_or_default();
            let off = Element::new(ns::A, "off").with_attr("", "x", "0").with_attr("", "y", "0");
            let ext = Element::new(ns::A, "ext").with_attr("", "cx", w).with_attr("", "cy", h);
            props.children.insert(0, Node::Element(Element::new(ns::A, "xfrm").with_child(off).with_child(ext)));
        }
        if let Some(xfrm) = props.child_mut(ns::A, "xfrm") {
            xfrm.set_attr("", "rot", ((degrees * 60_000.0).round() as i64).to_string());
        }
    }
}

/// Changes a drawing in some markup, in the version for older Words too.
fn change_in(xml: &mut Element, nth: usize, change: Change) {
    let Some(place) = places_in(xml).into_iter().nth(nth) else { return };
    for at in [Some(place.at), place.twin].into_iter().flatten() {
        if let Some(el) = at_mut(xml, &at) {
            change_drawing(el, change);
        }
    }
}

/// Takes a drawing out of some markup: what's left, if that's anything, and the drawing in markup of its own.
fn split_off(xml: &Element, nth: usize) -> Option<(Option<Element>, Element)> {
    fn split(el: &Element, at: &[usize]) -> (Option<Element>, Element) {
        let (k, further) = at.split_first().expect("a place inside the element");
        let Node::Element(inner) = &el.children[*k] else { unreachable!() };
        let whole = further.is_empty()
            || matches!(inner.local.as_str(), "drawing" | "pict" | "object" | "AlternateContent") && places_in(inner).len() == 1;
        let (left, own) = if whole { (None, inner.clone()) } else { split(inner, further) };
        let shared = |n: &Node| matches!(n, Node::Element(e) if matches!(e.local.as_str(), "rPr" | "shapetype"));
        let mut mine = Element { children: Vec::new(), ..el.clone() };
        mine.children = el.children.iter().filter(|n| shared(n)).cloned().collect();
        mine.children.push(Node::Element(own));
        let mut rest = el.clone();
        match left {
            Some(left) => rest.children[*k] = Node::Element(left),
            None => drop(rest.children.remove(*k)),
        }
        let empty = |n: &Node| shared(n) || matches!(n, Node::Element(e) if e.local == "lastRenderedPageBreak");
        ((!rest.children.iter().all(empty)).then_some(rest), mine)
    }
    let place = places_in(xml).into_iter().nth(nth)?;
    Some(split(xml, &place.at))
}

/// The inline at `offset` when that's where it starts, if it's raw markup.
fn raw_at(p: &Paragraph, offset: u32) -> Option<(usize, &Element)> {
    let (i, at) = text::inline_at(p, offset)?;
    match p.content.get(i)? {
        Inline::Raw { xml } if at == offset => Some((i, xml)),
        _ => None,
    }
}

/// A point turned around another, by some degrees.
pub(super) fn turn((x, y): (f64, f64), (cx, cy): (f64, f64), degrees: f64) -> (f64, f64) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (dx, dy) = (x - cx, y - cy);
    (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
}

pub(super) fn props_of(el: &Element) -> Option<&Element> {
    el.elements().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr" | "xfrm"))
}

/// Takes out what's there for older Words in place of the drawing at `to`, which wouldn't say the same any more.
pub(super) fn drop_older(xml: &mut Element, to: &[usize]) {
    let holds = |n: &usize| at(xml, &to[..*n]).is_some_and(|e| e.local == "AlternateContent");
    if let Some(both) = (0..to.len()).rev().find(holds).and_then(|n| at_mut(xml, &to[..n])) {
        both.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "Fallback"));
    }
}

/// What the file calls a shape or picture in a group.
pub(super) fn member_name(el: &Element) -> Option<String> {
    let named = el.elements().flat_map(|e| std::iter::once(e).chain(e.elements())).find(|e| e.local == "cNvPr")?;
    Some(format!("{} {}", named.attr("id").unwrap_or_default(), named.attr("name").unwrap_or_default()))
}

/// That, or all of one without a name.
fn member_of(el: &Element) -> String {
    member_name(el).unwrap_or_else(|| el.to_xml_string())
}

/// Where in a group the one that's called `name` is.
fn find_member(group: &Element, name: &str) -> Option<Vec<usize>> {
    group.children.iter().enumerate().find_map(|(k, n)| {
        let Node::Element(e) = n else { return None };
        if matches!(e.local.as_str(), "wsp" | "pic" | "graphicFrame") && member_of(e) == name {
            return Some(vec![k]);
        }
        (e.local == "grpSp").then(|| find_member(e, name)).flatten().map(|rest| [vec![k], rest].concat())
    })
}

pub(super) type Child<'a> = (usize, &'a Element, [f64; 5]);

/// What a group `w` by `h` pixels measures what's in it in: where that starts, and how many pixels its units are.
pub(super) fn units_of(group: &Element, (w, h): (f64, f64)) -> [f64; 4] {
    // A canvas's own measures are the page's.
    let frame = group.elements().find(|e| e.local == "grpSpPr").and_then(|p| p.child(ns::A, "xfrm"));
    let pair = |local: &str, x: &str, y: &str| {
        let e = frame?.child(ns::A, local)?;
        Some((e.attr(x)?.parse::<f64>().ok()?, e.attr(y)?.parse::<f64>().ok()?))
    };
    let (ox, oy) = pair("chOff", "x", "y").unwrap_or_default();
    let scale = |size: f64, units: Option<f64>| units.filter(|u| *u > 0.0).map_or(1.0 / 9525.0, |u| size / u);
    let units = pair("chExt", "cx", "cy");
    [ox, oy, scale(w, units.map(|u| u.0)), scale(h, units.map(|u| u.1))]
}

/// What's in a group `w` by `h` pixels, from the bottom one up: which child each is, and its box there before it's
/// turned, with by how many degrees that is. `mirrored` is whether what the group is in shows it so, across and down,
/// and comes back with the group's own flips.
pub(super) fn children(group: &Element, (w, h): (f64, f64), mirrored: (bool, bool)) -> (Vec<Child<'_>>, (bool, bool)) {
    if !matches!(group.local.as_str(), "wgp" | "wpc" | "grpSp") {
        return (Vec::new(), mirrored);
    }
    let [ox, oy, sx, sy] = units_of(group, (w, h));
    let frame = group.elements().find(|e| e.local == "grpSpPr").and_then(|p| p.child(ns::A, "xfrm"));
    // A group that's flipped shows what's in it mirrored.
    let flips = |k: &str| frame.and_then(|f| f.attr(k)).is_some_and(|v| matches!(v, "1" | "true" | "on"));
    let (across, down) = (flips("flipH") != mirrored.0, flips("flipV") != mirrored.1);
    let mut out = Vec::new();
    for (k, n) in group.children.iter().enumerate() {
        let Node::Element(e) = n else { continue };
        let own = props_of(e).filter(|_| e.local != "grpSpPr");
        let Some(x) = own.and_then(|p| if p.local == "xfrm" { Some(p) } else { p.child(ns::A, "xfrm") }) else { continue };
        let x = office_core::drawing::Xfrm::parse(x);
        let at = [(x.x.0 as f64 - ox) * sx, (x.y.0 as f64 - oy) * sy, x.width.0 as f64 * sx, x.height.0 as f64 * sy];
        let left = if across { w - at[0] - at[2] } else { at[0] };
        let top = if down { h - at[1] - at[3] } else { at[1] };
        let turned = x.rotation.degrees() * if across == down { 1.0 } else { -1.0 };
        out.push((k, e, [left, top, at[2], at[3], turned]));
    }
    (out, (across, down))
}

/// Where in a group the top shape at a point is.
fn child_at(group: &Element, size: (f64, f64), mirrored: (bool, bool), point: (f64, f64)) -> Option<Vec<usize>> {
    let (all, mirrored) = children(group, size, mirrored);
    all.into_iter().rev().find_map(|(k, e, [x, y, w, h, rot])| {
        let (px, py) = turn(point, (x + w / 2.0, y + h / 2.0), -rot);
        let near = 3.0;
        if !(x - near..=x + w + near).contains(&px) || !(y - near..=y + h + near).contains(&py) {
            return None;
        }
        if e.local == "grpSp" {
            return child_at(e, (w, h), mirrored, (px - x, py - y)).map(|rest| [vec![k], rest].concat());
        }
        Some(vec![k])
    })
}

impl WordView {
    /// The drawing that's selected, when that's what is.
    pub fn selected_drawing(&self) -> Option<DrawingId> {
        let id = self.picked.as_ref()?;
        let (from, to) = self.sel.ordered();
        if from.path != to.path || from.path != id.path {
            return None;
        }
        let (i, xml) = raw_at(pos::para(self.blocks(self.story), &id.path)?, from.offset)?;
        let len = text::OBJECT.len_utf8() as u32;
        (i == id.inline && to.offset == from.offset + len && id.nth < drawings::count(xml)).then(|| id.clone())
    }

    /// The selected drawing, when it floats.
    pub(super) fn selected_floating(&self) -> Option<DrawingId> {
        self.selected_drawing().filter(|id| {
            let p = pos::para(self.blocks(self.story), &id.path);
            matches!(p.and_then(|p| p.content.get(id.inline)), Some(Inline::Raw { xml }) if drawings::floats_there(xml, id.nth))
        })
    }

    pub(super) fn pick(&mut self, id: DrawingId) {
        let Some(p) = pos::para(self.blocks(self.story), &id.path) else { return };
        let Some(&(from, to)) = text::flat(p).spans.get(id.inline) else { return };
        self.set_selection(Selection { anchor: Pos::new(id.path.clone(), from), focus: Pos::new(id.path.clone(), to) });
        self.picked = Some(id);
        self.picked_in.clear();
    }

    /// What a drawing holds: a shape, a picture or a group.
    pub(super) fn drawing_content(&self, id: &DrawingId) -> Option<&Element> {
        let Inline::Raw { xml } = pos::para(self.blocks(self.story), &id.path)?.content.get(id.inline)? else { return None };
        at(xml, &places_in(xml).into_iter().nth(id.nth)?.at)?.path(ns::A, &["graphic", "graphicData"])?.elements().next()
    }

    /// Picks the shape at a point of the selected group, for a second click on it. Says whether there's one.
    pub fn pick_inside(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> bool {
        let Some(id) = self.selected_drawing() else { return false };
        self.picked_in.clear();
        let Some(DrawingBox(on, bx, by, w, h, rot, _)) = self.selected_drawing_box(host).filter(|b| b.0 == page) else { return false };
        let Some(content) = self.drawing_content(&id) else { return false };
        let point = turn((x, y), (bx + w / 2.0, by + h / 2.0), -rot);
        self.picked_in = child_at(content, (w, h), (false, false), (point.0 - bx, point.1 - by)).unwrap_or_default();
        on == page && !self.picked_in.is_empty()
    }

    /// The selected drawing when keys are for it, and not for the text it's in: one that floats, or one in a group.
    pub(super) fn held_drawing(&self) -> Option<DrawingId> {
        self.selected_drawing().filter(|_| !self.picked_in.is_empty()).or_else(|| self.selected_floating())
    }

    /// What's picked in a group, by name, to find again once undo or someone else has changed the group.
    pub(super) fn member(&self) -> Option<String> {
        self.selected_drawing()
            .filter(|_| !self.picked_in.is_empty())
            .and_then(|id| Some(member_of(at(self.drawing_content(&id)?, &self.picked_in)?)))
    }

    /// Goes on with `was` picked wherever it is now. When it's gone, nothing is.
    pub(super) fn follow_member(&mut self, was: Option<String>) {
        let Some(was) = was.filter(|was| self.member().as_ref() != Some(was)) else { return };
        let found = self.selected_drawing().and_then(|id| find_member(self.drawing_content(&id)?, &was));
        if found.is_none() {
            self.picked = None;
            self.sel = Selection::caret(self.sel.start().clone());
        }
        self.picked_in = found.unwrap_or_default();
    }

    /// The box of what's picked in a drawing, from the drawing's own.
    fn box_inside_of(&self, id: &DrawingId, whole: DrawingBox) -> DrawingBox {
        let DrawingBox(page, mut x, mut y, mut w, mut h, mut rot, _) = whole;
        let Some(mut el) = self.drawing_content(id).filter(|_| !self.picked_in.is_empty()) else { return whole };
        let mut mirrored = (false, false);
        for k in &self.picked_in {
            let all;
            (all, mirrored) = children(el, (w, h), mirrored);
            let Some((_, child, frame)) = all.into_iter().find(|c| c.0 == *k) else { return whole };
            let [cx, cy, cw, ch, turned] = frame;
            let middle = turn((x + cx + cw / 2.0, y + cy + ch / 2.0), (x + w / 2.0, y + h / 2.0), rot);
            (x, y, w, h) = (middle.0 - cw / 2.0, middle.1 - ch / 2.0, cw, ch);
            rot = (rot + turned).rem_euclid(360.0);
            el = child;
        }
        DrawingBox(page, x, y, w, h, rot, DrawingKind { floating: false, inside: true, picture: el.local == "pic" })
    }

    /// Takes what's picked in a group out of it. `false` when that's all of it.
    pub(super) fn delete_inside(&mut self, id: &DrawingId) -> bool {
        let Some(content) = self.drawing_content(id) else { return false };
        let shapes = content.elements().filter(|e| props_of(e).is_some_and(|p| p.local != "grpSpPr") || e.local == "grpSp").count();
        let Some((last, above)) = self.picked_in.split_last().filter(|_| shapes > 1 || self.picked_in.len() > 1) else { return false };
        let (last, above) = (*last, above.to_vec());
        let root = self.blocks_mut(self.story);
        let splice = edit::change_para(root, &id.path, |p| {
            let Some(Inline::Raw { xml }) = p.content.get_mut(id.inline) else { return };
            let mut new = xml.clone();
            let Some(place) = places_in(&new).into_iter().nth(id.nth) else { return };
            let drawing = at_mut(&mut new, &place.at);
            let content = drawing.and_then(|d| d.child_mut(ns::A, "graphic")?.child_mut(ns::A, "graphicData")?.elements_mut().next());
            if let Some(group) = content.and_then(|c| at_mut(c, &above)).filter(|g| last < g.children.len()) {
                group.children.remove(last);
                drop_older(&mut new, &place.at);
                *xml = new;
            }
        });
        self.record(splice.into_iter().collect(), None, None);
        self.pick(id.clone());
        true
    }

    /// Selects the `nth` of the drawings whose anchor is all that's selected, for an agent.
    pub fn pick_anchored(&mut self, nth: usize) {
        self.pick_selected();
        self.picked_in.clear();
        if let Some(id) = &mut self.picked {
            id.nth = nth;
        }
    }

    /// Selects the drawing whose anchor is all that's selected, after undo has put one back.
    pub(super) fn pick_selected(&mut self) {
        let (from, to) = self.sel.ordered();
        let p = pos::para(self.blocks(self.story), &from.path).filter(|_| from.path == to.path);
        let found = p.and_then(|p| raw_at(p, from.offset)).filter(|(_, xml)| drawings::count(xml) > 0).map(|(i, _)| i);
        if let Some(inline) = found.filter(|_| to.offset == from.offset + text::OBJECT.len_utf8() as u32) {
            let same = self.picked.as_ref().filter(|p| p.path == from.path && p.inline == inline);
            let nth = same.map_or(0, |p| p.nth);
            if same.is_none() {
                self.picked_in.clear();
            }
            self.picked = Some(DrawingId { path: from.path, inline, nth });
        }
    }

    /// The floating drawings of the story being edited on a page, from the bottom one up.
    fn drawn_on(&mut self, host: &mut dyn Measurer, page: usize) -> Vec<Drawn> {
        self.layout(host);
        let Some(p) = self.pages.get(page).cloned() else { return Vec::new() };
        let story = match self.story {
            StoryId::Story(i) if p.header == Some(i) || p.footer == Some(i) => {
                let Some(flow) = self.story_flow(host, i, page) else { return Vec::new() };
                let at = self.story_origin(page, i, flow.height);
                Some((flow, at))
            }
            StoryId::Body => None,
            _ => return Vec::new(),
        };
        let shown = self.shown_on(page, None);
        let fields = shown.fields();
        let (which, WordView { doc, extras, cache, specs, boxes, drawn, measure, styles, sections, .. }) = (self.story, &mut *self);
        let mut ctx = office_engine::para::Ctx { host, measure, styles };
        let mut shapes = Shapes::new(doc, extras, cache, specs, boxes, drawn, page, fields);
        let all = (f64::MIN, f64::MAX);
        let mut out = Vec::new();
        if let (Some((flow, at)), StoryId::Story(i)) = (story, which) {
            let blocks = crate::word(doc).and_then(|w| w.headers.get(i)).map_or(&[][..], |s| &s.blocks);
            let mut floating = drawings::Floating::new(&mut shapes, &p, &sections[p.section].section, None, which);
            floating.find(&mut ctx, blocks, &flow, at, all, &mut out);
        } else {
            let office_core::model::Body::Flow { blocks } = &doc.body else { return out };
            for part in p.parts() {
                let sf = &sections[part.section];
                let mut floating = drawings::Floating::new(&mut shapes, &p, &sf.section, Some(&part), which);
                let rows = (part.top, part.bottom);
                floating.find(&mut ctx, blocks, &sf.flow, (part.body_x, part.body_y - part.top), rows, &mut out);
                if let Some((y, height)) = part.repeat {
                    floating.find(&mut ctx, blocks, &sf.flow, (part.body_x, part.body_y - height - y), (y, y + height), &mut out);
                }
            }
        }
        // (In the order they're drawn: a few to a page, so there's no need for anything quicker.)
        for i in 1..out.len() {
            let mut k = i;
            while k > 0 && out[k].order < out[k - 1].order {
                out.swap(k, k - 1);
                k -= 1;
            }
        }
        out
    }

    /// The floating drawing a click at a point is on: the top one, or one behind the text where there
    /// isn't any.
    fn drawing_at(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> Option<Drawn> {
        let mut found = self.drawn_on(host, page);
        let under = |behind: bool| move |d: &Drawn| d.behind == behind && d.has(x, y);
        if let Some(i) = found.iter().rposition(under(false)) {
            return Some(found.swap_remove(i));
        }
        let i = found.iter().rposition(under(true))?;
        (!self.on_text(host, page, x, y)).then(|| found.swap_remove(i))
    }

    /// Whether a click at a point selects a drawing (1), or is in a box's text (2).
    pub fn over_drawing(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> u8 {
        match self.under(host, page, x, y) {
            Under::Nothing => 0,
            Under::Drawing(_) => 1,
            Under::Text(_) | Under::OpenText => 2,
        }
    }

    /// Whether a click at a point selects a picture. Asking changes nothing, where the click would leave a
    /// text box or move the caret when there's none.
    pub fn over_picture(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> bool {
        let was = (self.story, self.story_page);
        self.story_page = self.story_page_at(page);
        let picture = match self.under(host, page, x, y) {
            Under::Text(_) => false,
            Under::Drawing(id) => self.picture_of(self.host_story(), &id).is_some(),
            Under::OpenText => self.image_in_text(host, page, x, y),
            Under::Nothing => {
                self.story = self.host_story();
                self.image_in_text(host, page, x, y)
            }
        };
        (self.story, self.story_page) = was;
        picture
    }

    fn image_in_text(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> bool {
        let Some(at) = self.image_at(host, page, x, y).map(|s| s.anchor) else { return false };
        let Some(p) = pos::para(self.blocks(self.story), &at.path) else { return false };
        text::inline_at(p, at.offset).is_some_and(|(i, _)| matches!(p.content[i], Inline::Image(_)))
    }

    /// Whether there's a line with text on it at a point, however far along it.
    fn on_text(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> bool {
        let Some(at) = self.hit(host, page, x, y) else { return false };
        let Some((pb, _, _)) = self.find_box(host, &at.path) else { return false };
        let story = matches!(self.story, StoryId::Story(_)).then(|| self.box_page_origin(host, &at.path, 0.0));
        pb.layout.lines.iter().any(|l| {
            let (on, _, top) = story.unwrap_or_else(|| self.box_page_origin(host, &at.path, pb.y + l.top + l.height / 2.0));
            let y = y - top - pb.y - l.top;
            on == page && !l.frags.is_empty() && (0.0..l.height).contains(&y)
        })
    }

    /// Selects the drawing at a point, if a click there does. In a box's text it goes there instead, unless
    /// that's where the caret is already: `false` leaves the click to the text.
    pub(super) fn click_drawing(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> bool {
        match self.under(host, page, x, y) {
            Under::Nothing => {
                self.leave_box(false);
                false
            }
            Under::Text(place) => !self.enter_box(place),
            Under::OpenText => false,
            Under::Drawing(id) => {
                self.leave_box(false);
                self.pick(id);
                true
            }
        }
    }

    /// What a click at a point is on.
    fn under(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> Under {
        if self.editing_box() && self.in_box(host, page, (x, y)) {
            return Under::OpenText;
        }
        // (Looked for in the story the open box is in.)
        let host_story = self.host_story();
        let story = std::mem::replace(&mut self.story, host_story);
        let found =
            self.drawing_at(host, page, x, y).map(|d| (d.at_edge(x, y), d.id)).or_else(|| Some((false, self.object_at(host, page, x, y)?)));
        self.story = story;
        let Some((edge, id)) = found else { return Under::Nothing };
        if let Some(place) = if edge { None } else { self.text_at(host, page, (x, y), &id) } {
            return Under::Text(place);
        }
        Under::Drawing(id)
    }

    /// The drawing in the text at a point.
    fn object_at(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> Option<DrawingId> {
        let at = self.image_at(host, page, x, y)?.anchor;
        let (inline, xml) = raw_at(pos::para(self.blocks(self.story), &at.path)?, at.offset)?;
        (drawings::count(xml) > 0).then_some(DrawingId { path: at.path.clone(), inline, nth: 0 })
    }

    pub(super) fn drawn(&mut self, host: &mut dyn Measurer, id: &DrawingId) -> Option<(usize, Drawn)> {
        self.layout(host);
        let (from, page) = match self.story {
            StoryId::Story(_) => (self.story_page, self.story_page),
            _ => {
                let (pb, _, dy) = self.find_box(host, &id.path)?;
                let p = pos::para(self.blocks(self.story), &id.path)?;
                let line = pb.layout.line_of(text::flat(p).spans.get(id.inline)?.0, false);
                let mut page = |line: usize| self.box_page_origin(host, &id.path, dy + pb.y + pb.layout.lines[line].top).0;
                (page(0), page(line))
            }
        };
        // Text that went around it can have gone on to a later page, as far as from where its paragraph starts.
        (from.min(page.saturating_sub(1))..=page).rev().find_map(|page| {
            let found = self.drawn_on(host, page).into_iter().find(|d| d.id == *id)?;
            Some((page, found))
        })
    }

    /// Where the selected drawing is, for its frame: one in the text too.
    pub fn selected_drawing_box(&mut self, host: &mut dyn Measurer) -> Option<DrawingBox> {
        let id = self.selected_drawing()?;
        if self.selected_floating().is_some() {
            let (page, d) = self.drawn(host, &id)?;
            let kind = DrawingKind { floating: true, picture: d.picture, inside: false };
            return Some(self.box_inside_of(&id, DrawingBox(page, d.x, d.y, d.w, d.h, d.rot, kind)));
        }
        let (page, x, y, w, h) = self.object_box(host, &id.path, id.inline)?;
        let p = pos::para(self.blocks(self.story), &id.path)?;
        let Inline::Raw { xml } = &p.content[id.inline] else { return None };
        let (rot, picture) = drawings::inline_look(xml);
        let kind = DrawingKind { floating: false, picture, inside: false };
        Some(self.box_inside_of(&id, DrawingBox(page, x, y, w, h, rot, kind)))
    }

    pub(super) fn change_selected(&mut self, id: &DrawingId, change: Change, kind: Option<&'static str>) {
        let root = self.blocks_mut(self.story);
        if let Some(s) = edit::change_para(root, &id.path, |p| {
            if let Some(Inline::Raw { xml }) = p.content.get_mut(id.inline) {
                change_in(xml, id.nth, change);
            }
        }) {
            self.record(vec![s], None, kind);
        }
    }

    /// Whether what's selected can be marked decorative: not a shape from before Word 2010 on its own.
    pub fn can_be_decorative(&self) -> bool {
        self.selected_image().is_some() || self.picked_element().is_some_and(|el| el.in_ns(ns::WP))
    }

    fn picked_element(&self) -> Option<&Element> {
        self.element_of(self.story, &self.selected_drawing()?)
    }

    fn element_of(&self, story: StoryId, id: &DrawingId) -> Option<&Element> {
        let Inline::Raw { xml } = &pos::para(self.blocks(story), &id.path)?.content[id.inline] else { return None };
        at(xml, &places_in(xml).into_iter().nth(id.nth)?.at)
    }

    /// The drawing `id` when it's a picture on its own, not one in a group: the drawing, and its `pic:pic`.
    fn picture_of(&self, story: StoryId, id: &DrawingId) -> Option<(&Element, &Element)> {
        let drawing = self.element_of(story, id).filter(|el| el.in_ns(ns::WP))?;
        Some((drawing, drawings::content(drawing).filter(|c| c.is(ns::PIC, "pic"))?))
    }

    /// `picture_of` the selected drawing.
    pub(super) fn selected_picture(&self) -> Option<(&Element, &Element)> {
        if !self.picked_in.is_empty() {
            return None;
        }
        self.picture_of(self.story, &self.selected_drawing()?)
    }

    /// The pictures beside the body's text that show the linked chart `tag`.
    pub(super) fn linked_beside(&self, tag: &str) -> Vec<(StoryId, DrawingId)> {
        let raw = super::commands::find_inlines(self.body(), &|i| matches!(i, Inline::Raw { .. }));
        let of = |(path, inline): (Path, usize)| {
            let Some(Inline::Raw { xml }) = pos::para(self.body(), &path).and_then(|p| p.content.get(inline)) else { return Vec::new() };
            let found = linked_in(xml).into_iter().filter(|(_, t)| t == tag);
            found.map(|(nth, _)| (StoryId::Body, DrawingId { path: path.clone(), inline, nth })).collect()
        };
        raw.into_iter().flat_map(of).collect()
    }

    /// The part a `pic:pic` in the part `part` shows.
    pub(super) fn picture_media(&self, part: &str, pic: &Element) -> Option<String> {
        let pkg = self.doc.package.as_ref()?;
        let id = pic.descendant(ns::A, "blip")?.attr_ns(ns::R, "embed")?;
        pkg.target(part, pkg.rels_shared(part).ok()?.get(id)?)
    }

    /// Changes a drawing's markup in the story being edited, in the version for newer Words. (Not with a `dyn Fn`: what
    /// one from code that loads on demand calls would be downloaded at every start.)
    pub(super) fn edit_drawing(&mut self, id: &DrawingId, f: impl Fn(&mut Element)) {
        let root = self.blocks_mut(self.story);
        let splice = edit::change_para(root, &id.path, |p| {
            let Some(Inline::Raw { xml }) = p.content.get_mut(id.inline) else { return };
            let Some(place) = places_in(xml).into_iter().nth(id.nth) else { return };
            if let Some(drawing) = at_mut(xml, &place.at) {
                f(drawing);
                drop_older(xml, &place.at);
            }
        });
        self.record(splice.into_iter().collect(), None, None);
    }

    /// Crops the selected picture, in the text or beside it: shares of its full size cut from each side, in percent, its
    /// new size, and for one beside the text, how far its corner moves, all in EMUs.
    pub fn crop_picture(&mut self, host: &mut dyn Measurer, crop: [f64; 4], (w, h): (i64, i64), (dx, dy): (i64, i64)) {
        let Some(id) = self.selected_picture().and_then(|_| self.selected_drawing()) else { return self.crop_image(crop, w, h) };
        let [w, h, dx, dy] = [w.max(9525), h.max(9525), dx, dy].map(|v| v as f64 / 9525.0);
        let was = self.selected_drawing_box(host);
        self.history.seal();
        self.begin_group();
        self.edit_drawing(&id, |drawing| {
            if let Some(fill) = super::commands::find_mut(drawing, ns::PIC, "blipFill") {
                office_core::formats::dml::write_src_rect(fill, crop.map(|v| v / 100.0));
            }
        });
        match was.filter(|b| b.6.floating) {
            Some(DrawingBox(page, x, y, ..)) => self.move_drawing(host, &id, (page, x + dx, y + dy), (true, true), Some((w, h))),
            None => self.change_selected(&id, Change { size: Some((w, h)), ..Change::default() }, None),
        }
        self.end_group();
        self.history.seal();
    }

    /// The selected picture's or drawing's alt text, or else that of the table the caret is in. `None`
    /// with none of them, and for one whose description says what Writan made it from: a linked chart,
    /// an equation.
    pub fn alt_text(&self) -> Option<AltText> {
        let alt = match self.selected_image() {
            Some((_, _, img)) => AltText::new(img.description.as_deref(), img.decorative),
            None => match self.picked_element() {
                Some(el) => drawing_alt(el),
                None => table_alt(self.table_at_caret()?.3),
            },
        };
        shown(alt)
    }

    /// The alt text of the table a paragraph of the body is in.
    pub fn table_alt_text(&self, path: &pos::Path) -> Option<AltText> {
        let (table, ..) = path.cell()?;
        match pos::blocks_at(self.body(), table.container())?.get(table.block() as usize)? {
            Block::Table(t) => shown(table_alt(t)),
            _ => None,
        }
    }

    /// For agents: how wide the columns of the table the paragraph at `path` is in are, in twips.
    pub fn table_columns(&self, path: &pos::Path) -> Vec<i64> {
        let Some((table, ..)) = path.cell() else { return Vec::new() };
        match pos::blocks_at(self.body(), table.container()).and_then(|b| b.get(table.block() as usize)) {
            Some(Block::Table(t)) => t.columns.iter().map(|c| c.twips()).collect(),
            _ => Vec::new(),
        }
    }

    /// For agents: the alt text of what's in each U+FFFC of a body paragraph's text, or what it says when
    /// that's text. That's one thing, or each of the drawings anchored together there. The marks nothing
    /// shows ([`Self::hidden_marks`]) aren't among them.
    pub fn alt_texts(&self, path: &pos::Path) -> Vec<Vec<serde_json::Value>> {
        let Some(p) = pos::para(self.body(), path) else { return Vec::new() };
        let shown = |alt: AltText| shown(alt).map_or(serde_json::Value::Null, |alt| serde_json::json!(alt));
        let of = |inline: &Inline| match inline {
            Inline::Image(img) => vec![vec![shown(AltText::new(img.description.as_deref(), img.decorative))]],
            Inline::Raw { xml } => match places_in(xml) {
                none if none.is_empty() => vec![vec![self.object_says(xml).map_or(serde_json::Value::Null, Into::into)]],
                places => vec![places
                    .iter()
                    .map(|place| at(xml, &place.at).map_or(serde_json::Value::Null, |el| shown(drawing_alt(el))))
                    .collect()],
            },
            Inline::Text(run) => run.text.matches(text::OBJECT).map(|_| vec![serde_json::Value::Null]).collect(),
            Inline::Break { .. } => Vec::new(),
        };
        p.content.iter().filter(|i| !super::fields::is_mark(i)).flat_map(of).collect()
    }

    /// What markup that isn't a drawing says: a link with a field in it, someone's inserted field, a note's number.
    fn object_says(&self, xml: &Element) -> Option<String> {
        use super::resolve::{link_parts, raw_show, RawShow};
        if xml.is(ns::W, "hyperlink") {
            return Some(link_parts(xml).into_iter().map(|(t, _)| t).collect());
        }
        match raw_show(xml) {
            RawShow::Text(s) | RawShow::Simple(_, s) => Some(s),
            RawShow::NoteRef(id, kind) | RawShow::TrackedNoteRef(id, kind, false) => {
                let what = if kind == crate::NoteKind::Footnote { "footnote" } else { "endnote" };
                Some(format!("[{what} {}]", self.extras.note_label(kind, &id)))
            }
            _ => None,
        }
    }

    /// Which characters of a paragraph's text, in UTF-16 units, are marks that nothing shows.
    pub fn hidden_marks(p: &office_core::model::Paragraph) -> Vec<usize> {
        let (mut at, mut out) = (0, Vec::new());
        for inline in &p.content {
            if super::fields::is_mark(inline) {
                out.push(at);
            }
            at += if let Inline::Text(r) = inline { r.text.encode_utf16().count() } else { 1 };
        }
        out
    }

    pub fn set_alt_text(&mut self, alt: &AltText) {
        if self.alt_text().is_none() || alt.decorative && !self.can_be_decorative() {
            return;
        }
        let description = alt.description();
        if self.selected_image().is_some() {
            return self.change_image(&|img| {
                img.description = description.clone();
                img.decorative = alt.decorative;
            });
        }
        let Some(id) = self.selected_drawing() else {
            let Some((path, row, col, t)) = self.table_at_caret() else { return };
            let mut t = t.clone();
            super::commands::describe_table(&mut t, description.as_deref());
            return self.replace_table(path, t, (row as usize, col as usize), true);
        };
        if let Some(s) = self.describe_drawing(self.story, &id, description, alt.decorative) {
            self.record(vec![s], None, None);
        }
    }

    pub(super) fn describe_drawing(
        &mut self,
        story: StoryId,
        id: &DrawingId,
        description: Option<String>,
        decorative: bool,
    ) -> Option<Splice> {
        let root = self.blocks_mut(story);
        edit::change_para(root, &id.path, |p| {
            let Some(Inline::Raw { xml }) = p.content.get_mut(id.inline) else { return };
            let Some(place) = places_in(xml).into_iter().nth(id.nth) else { return };
            for path in [Some(place.at), place.twin].into_iter().flatten() {
                match at_mut(xml, &path) {
                    Some(el) if el.in_ns(ns::WP) => alt::patch_drawing(el, description.as_deref(), decorative),
                    Some(el) => set_opt(el, "alt", description.clone()),
                    None => {}
                }
            }
        })
    }

    /// Makes a drawing taller or shorter.
    pub(super) fn taller_drawing(&mut self, story: StoryId, id: &DrawingId, by: f64) -> Option<Splice> {
        let root = self.blocks_mut(story);
        edit::change_para(root, &id.path, |p| {
            if let Some(Inline::Raw { xml }) = p.content.get_mut(id.inline) {
                let size = drawings::size(xml, id.nth).map(|(w, h)| (w, (h + by).max(1.0)));
                change_in(xml, id.nth, Change { size, ..Change::default() });
            }
        })
    }

    /// Moves the selected drawing to a place on a page and gives it a size, both before it's turned.
    /// One in the text only takes the size. Moved to another page, or to other paragraphs when it's
    /// placed from its own, it's anchored in the paragraph there, so it goes along with that.
    pub fn place_drawing(&mut self, host: &mut dyn Measurer, page: usize, (x, y): (f64, f64), (w, h): (f64, f64)) {
        let Some(DrawingBox(was, x0, y0, w0, h0, ..)) = self.selected_drawing_box(host) else { return };
        let Some(mut id) = self.selected_drawing() else { return };
        let page = page.min(self.pages.len().saturating_sub(1));
        let sized = ((w - w0).abs() > 0.5 || (h - h0).abs() > 0.5).then_some((w.max(1.0), h.max(1.0)));
        if self.selected_floating().is_none() {
            if sized.is_some() {
                self.history.seal();
                self.change_selected(&id, Change { size: sized, ..Change::default() }, None);
            }
            return;
        }
        let (across, down) = ((x - x0).abs() > 0.5 || page != was, (y - y0).abs() > 0.5 || page != was);
        if !across && !down && sized.is_none() {
            return;
        }
        self.history.seal();
        self.begin_group();
        if sized.is_none() && down {
            if let Some(to) = self.anchor_there(host, &id, page != was, (page, x, y)) {
                id = self.anchor_at(id, &to);
            }
        }
        self.move_drawing(host, &id, (page, x, y), (across, down), sized);
        self.end_group();
        self.history.seal();
    }

    /// Moves a drawing to a place on a page, `across` or `down` or both, and gives it a size.
    fn move_drawing(
        &mut self,
        host: &mut dyn Measurer,
        id: &DrawingId,
        (page, x, y): (usize, f64, f64),
        (across, down): (bool, bool),
        mut size: Option<(f64, f64)>,
    ) {
        // Where it's placed from can move along with the text that goes around it, and so can one that's aligned with
        // something when its size changes: look again.
        for _ in 0..3 {
            let Some((on, d)) = self.drawn(host, id) else { break };
            let (dx, dy) = (x - d.x, y - d.y);
            let change = Change {
                x: (across && dx.abs() > 0.5).then_some(x - d.from.0),
                y: (down && dy.abs() > 0.5 && on == page).then_some(y - d.from.1),
                size: size.take(),
                ..Change::default()
            };
            if change.x.is_none() && change.y.is_none() && change.size.is_none() {
                break;
            }
            self.change_selected(id, change, None);
        }
    }

    /// Turns the selected drawing to this many degrees.
    pub fn turn_drawing(&mut self, degrees: f64) {
        let Some(id) = self.selected_drawing().filter(|_| degrees.is_finite()) else { return };
        self.history.seal();
        self.change_selected(&id, Change { turn: Some(degrees.rem_euclid(360.0)), ..Change::default() }, None);
    }

    /// Moves the selected drawing a little.
    pub fn nudge_drawing(&mut self, host: &mut dyn Measurer, dx: f64, dy: f64) {
        let Some(id) = self.selected_floating() else { return };
        let Some((_, d)) = self.drawn(host, &id) else { return };
        let to = |by: f64, at: f64, from: f64| (by != 0.0).then_some(at + by - from);
        self.change_selected(&id, Change { x: to(dx, d.x, d.from.0), y: to(dy, d.y, d.from.1), ..Change::default() }, Some("nudging"));
    }

    /// Where a drawing dropped at a point is to be anchored, if that isn't where it is: at the start of
    /// the paragraph its top is in or below.
    fn anchor_there(&mut self, host: &mut dyn Measurer, id: &DrawingId, moved: bool, (page, x, y): (usize, f64, f64)) -> Option<Pos> {
        let Some(Inline::Raw { xml }) = pos::para(self.blocks(self.story), &id.path)?.content.get(id.inline) else { return None };
        let stays = !moved && (id.path.cell().is_some() || !drawings::from_text(xml, id.nth));
        if self.story != StoryId::Body || stays {
            return None;
        }
        self.layout(host);
        let part = self.pages.get(page)?.part_at(x, y);
        let down = y - part.body_y + part.top;
        let mut found: Option<Pos> = None;
        for b in &self.sections[part.section].flow.blocks {
            let BlockBox::Para(p) = b else { continue };
            // Its first line on this page: it can go on from the one before.
            let Some(line) = p.layout.lines.iter().find(|l| p.y + l.top >= part.top - 0.01 && p.y + l.top < part.bottom - 0.01) else {
                continue;
            };
            if p.spec.floats || found.is_some() && p.y > down + 0.5 {
                continue;
            }
            found = Some(Pos::new(p.path.clone(), line.start));
        }
        found.filter(|at| at.path != id.path)
    }

    /// Moves a drawing's anchor. It's still selected.
    fn anchor_at(&mut self, id: DrawingId, to: &Pos) -> DrawingId {
        let split = match pos::para(self.blocks(self.story), &id.path).and_then(|p| p.content.get(id.inline)) {
            Some(Inline::Raw { xml }) => split_off(xml, id.nth),
            _ => None,
        };
        let Some((rest, own)) = split else { return id };
        let root = self.blocks_mut(self.story);
        let mut splices = Vec::new();
        splices.extend(edit::change_para(root, &id.path, |p| put_back(p, id.inline, rest)));
        let mut inline = 0;
        splices.extend(edit::change_para(root, &to.path, |p| {
            inline = text::boundary(p, to.offset);
            p.content.insert(inline, Inline::Raw { xml: own });
        }));
        let id = DrawingId { path: to.path.clone(), inline, nth: 0 };
        self.record_picked(splices, id.clone());
        id
    }

    fn record_picked(&mut self, splices: Vec<Splice>, id: DrawingId) {
        let span = pos::para(self.blocks(self.story), &id.path).and_then(|p| text::flat(p).spans.get(id.inline).copied());
        let (from, to) = span.unwrap_or_default();
        let sel = Selection { anchor: Pos::new(id.path.clone(), from), focus: Pos::new(id.path.clone(), to) };
        self.record(splices, Some(sel), None);
        self.picked = Some(id);
    }

    /// Deletes a drawing. With tracking on it stays, marked deleted, unless it was put in by the same author.
    pub(super) fn delete_drawing(&mut self, id: DrawingId) {
        let split = match pos::para(self.blocks(self.story), &id.path).and_then(|p| p.content.get(id.inline)) {
            // (One that's deleted already stays so.)
            Some(Inline::Raw { xml }) if !xml.is(ns::W, "del") => split_off(xml, id.nth),
            _ => None,
        };
        let Some((rest, own)) = split else { return };
        let marked = if self.tracking() { self.deleted_markup(&own) } else { None };
        let root = self.blocks_mut(self.story);
        let mut caret = 0;
        let splice = edit::change_para(root, &id.path, |p| {
            caret = text::flat(p).spans[id.inline].0;
            let kept = rest.is_some();
            put_back(p, id.inline, rest);
            if let Some(xml) = marked {
                p.content.insert(id.inline + usize::from(kept), Inline::Raw { xml });
            }
        });
        self.record(splice.into_iter().collect(), Some(Selection::caret(Pos::new(id.path, caret))), None);
    }

    /// The selected drawing on its own, as copied: its paragraph has nothing else in it.
    pub(super) fn copied_drawing(&self) -> Option<Vec<Block>> {
        let id = self.selected_floating()?;
        let Inline::Raw { xml } = pos::para(self.blocks(self.story), &id.path)?.content.get(id.inline)? else { return None };
        let (_, own) = split_off(xml, id.nth)?;
        Some(vec![Block::Paragraph(Paragraph { content: vec![Inline::Raw { xml: own }], ..Default::default() })])
    }

    /// The highest id a drawing has.
    pub(super) fn last_drawing_id(&self) -> u32 {
        let mut last = 0;
        self.stories().for_each(|story| drawings::each_raw_in(self.blocks(story), &mut |xml| drawings::last_id(xml, &mut last)));
        last
    }

    /// Gets pasted drawings ready to go in: ids of their own, and out from under the ones they're copies
    /// of. Answers whether there's one drawing and nothing else.
    pub(super) fn settle_pasted(&mut self, blocks: &mut [Block]) -> bool {
        let mut any = false;
        drawings::each_raw(blocks, &mut |xml| any |= drawings::count(xml) > 0);
        if !any {
            return false;
        }
        let mut last = self.last_drawing_id();
        drawings::each_raw(blocks, &mut |xml| drawings::new_ids(xml, &mut last));
        let [Block::Paragraph(p)] = blocks else { return false };
        let [Inline::Raw { xml }] = p.content.as_mut_slice() else { return false };
        if drawings::count(xml) != 1 || !drawings::floats_there(xml, 0) {
            return false;
        }
        // Word puts a copy a little down and to the right of what it's a copy of, too.
        let here = pos::para(self.blocks(self.story), &self.sel.focus.path);
        let same = |a: &Element, b: &Element| {
            let place = |xml: &Element| drawings::offsets(xml, 0);
            place(a).is_some() && place(a) == place(b)
        };
        for _ in 0..50 {
            let covers = |i: &Inline| matches!(i, Inline::Raw { xml: x } if drawings::count(x) > 0 && same(x, xml));
            if !here.is_some_and(|p| p.content.iter().any(covers)) {
                break;
            }
            let Some((x, y)) = drawings::offsets(xml, 0) else { break };
            change_in(xml, 0, Change { x: Some(x + 12.0), y: Some(y + 12.0), ..Change::default() });
        }
        true
    }

    /// Selects the drawing just before the caret, which was just pasted there.
    pub(super) fn pick_pasted(&mut self) {
        let at = self.sel.focus.clone();
        let len = text::OBJECT.len_utf8() as u32;
        let Some(from) = at.offset.checked_sub(len) else { return };
        let found = pos::para(self.blocks(self.story), &at.path).and_then(|p| raw_at(p, from)).map(|r| r.0);
        if let Some(inline) = found {
            self.pick(DrawingId { path: at.path, inline, nth: 0 });
        }
    }
}

/// The attribute a copied drawing keeps what its relationships are to in, while it's on the clipboard.
const PARTS: &str = "writanParts";

/// One of them: its id, its type, what it's to (a part, or an address), and what that part had in it.
type Related = (String, String, String, Option<u64>);

pub(super) fn each_relation(el: &mut Element, f: &mut dyn FnMut(&mut String)) {
    let of_relations = |a: &office_core::xml::Attr| a.ns.as_deref().is_some_and(|n| ns::same(n, ns::R));
    el.attrs.iter_mut().filter(|a| of_relations(a)).for_each(|a| f(&mut a.value));
    el.elements_mut().for_each(|e| each_relation(e, f));
}

/// What the ids of relationships made here start with.
const RELATION: &str = "rIdW";

/// An id for a relationship that's the same in every copy of a shared document, and no other one's.
pub(super) fn relation_id(r: &office_core::opc::rels::Relationship) -> String {
    format!("{RELATION}{:x}", sum(format!("{} {}", r.rel_type, r.target).as_bytes()))
}

pub(super) fn sum(bytes: &[u8]) -> u64 {
    let mut h = office_engine::Fnv::default();
    std::hash::Hash::hash(bytes, &mut h);
    std::hash::Hasher::finish(&h)
}

impl WordView {
    /// Notes on each copied drawing which parts it names: a header's relationships aren't the body's.
    pub(super) fn copy_parts(&self, blocks: &mut [Block]) {
        let (Some(pkg), Some(part)) = (&self.doc.package, drawings::story_part(&self.doc, self.host_story())) else { return };
        let Ok(rels) = pkg.rels_shared(&part) else { return };
        drawings::each_raw(blocks, &mut |xml| {
            let mut related: Vec<Related> = Vec::new();
            each_relation(xml, &mut |id| {
                if let Some(r) = rels.get(id).filter(|_| !related.iter().any(|r| r.0 == *id)) {
                    let to = pkg.target(&part, r);
                    let has = to.as_ref().and_then(|t| pkg.part(t).ok()).map(sum);
                    related.push((id.clone(), r.rel_type.clone(), to.unwrap_or_else(|| r.target.clone()), has));
                }
            });
            if let Some(json) = (!related.is_empty()).then(|| serde_json::to_string(&related).ok()).flatten() {
                xml.set_attr(ns::W, PARTS, json);
            }
        });
    }

    /// Relates the story pasted into to the parts its drawings name. Markup from another document, whose
    /// parts aren't here, is left out: Word doesn't open a file that names a part it hasn't got.
    pub(super) fn paste_parts(&mut self, blocks: &mut [Block]) {
        let Some(part) = drawings::story_part(&self.doc, self.host_story()) else { return };
        let mut wanted: Vec<office_core::opc::rels::Relationship> = Vec::new();
        let pkg = self.doc.package.as_ref();
        drawings::each_raw(blocks, &mut |xml| {
            let Some(json) = xml.remove_attr(ns::W, PARTS) else { return };
            let related: Vec<Related> = serde_json::from_str(&json).unwrap_or_default();
            let mut missing = false;
            let has = |r: &Related| r.3.is_none() || pkg.and_then(|p| p.part(&r.2).ok()).map(sum) == r.3;
            each_relation(xml, &mut |id| {
                let Some(r) = related.iter().find(|r| r.0 == *id).filter(|r| has(r)) else {
                    missing = true;
                    return;
                };
                let rels = pkg.and_then(|p| p.rels_shared(&part).ok());
                let same = |o: &&office_core::opc::rels::Relationship| {
                    let to = pkg.and_then(|p| p.target(&part, o)).unwrap_or_else(|| o.target.clone());
                    o.rel_type == r.1 && to == r.2 && o.external == r.3.is_none()
                };
                *id = rels.iter().flat_map(|rels| rels.0.iter()).find(same).map(|o| o.id.clone()).unwrap_or_else(|| {
                    let target = if r.3.is_some() { office_core::opc::names::relative(&part, &r.2) } else { r.2.clone() };
                    let mut new =
                        office_core::opc::rels::Relationship { id: String::new(), rel_type: r.1.clone(), target, external: r.3.is_none() };
                    new.id = relation_id(&new);
                    let id = new.id.clone();
                    wanted.push(new);
                    id
                });
            });
            if missing {
                *xml = Element::new(ns::W, "r");
            }
        });
        for r in wanted {
            self.share_relation(&part, &r);
            self.relate(&part, r);
        }
        fn emptied(blocks: &mut [Block]) {
            for b in blocks {
                match b {
                    Block::Paragraph(p) => {
                        p.content.retain(|i| !matches!(i, Inline::Raw { xml } if xml.children.is_empty() && xml.is(ns::W, "r")))
                    }
                    Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| emptied(&mut c.blocks)),
                    Block::Raw { .. } => {}
                }
            }
        }
        emptied(blocks);
    }

    /// Tells the other copies of a shared document about a relationship made here, and which of the
    /// pictures they're sent is the part it's to, for one put in.
    pub(super) fn share_relation(&mut self, part: &str, r: &office_core::opc::rels::Relationship) {
        let to = office_core::opc::names::resolve(part, &r.target);
        let bytes = self.doc.package.as_ref().filter(|_| !r.external).and_then(|p| p.part(&to).ok());
        let same = |m: &&office_core::model::Media| matches!((&m.data, bytes), (MediaData::Bytes(b), Some(p)) if **b == *p);
        let media = self.doc.media.iter().find(same).map(|m| m.id.clone());
        self.shared_extra(serde_json::json!({
            "relate": part, "id": r.id, "type": r.rel_type, "to": r.target, "external": r.external, "media": media
        }));
    }

    /// Adds a picture's part, unless it's there.
    pub(super) fn put_part(&mut self, name: &str, bytes: &[u8], kind: &str) {
        if let Some(pkg) = self.doc.package.as_mut().filter(|p| !p.has(name)) {
            pkg.put(name, bytes.to_vec(), kind);
        }
    }

    /// Adds a relationship from one of the document's parts, unless it's there.
    pub(super) fn relate(&mut self, part: &str, r: office_core::opc::rels::Relationship) {
        if let Some(pkg) = &mut self.doc.package {
            if let Ok(mut rels) = pkg.rels(part) {
                rels.add_as(r);
                pkg.put_rels(part, &rels);
            }
        }
    }
}

/// What's left of an inline a drawing was taken out of.
fn put_back(p: &mut Paragraph, inline: usize, rest: Option<Element>) {
    match rest {
        Some(xml) => p.content[inline] = Inline::Raw { xml },
        None => drop(p.content.remove(inline)),
    }
}
