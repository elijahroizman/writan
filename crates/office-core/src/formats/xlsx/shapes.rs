//! Pictures and shapes on a sheet that someone changed, added or deleted.
//!
//! One that nobody changed stays where the file has it. A changed one has its own markup
//! ([`SheetPicture::xml`]), which holds on its own: in place of the drawing's relationships it names the
//! pictures, links and parts themselves, so it can be undone, sent to another copy or put on another sheet.
//! Saving relates them again.

use super::chart::{moved_anchor, point, xdr};
use super::drawings::{anchor_of_mut, drawn_shape, shape_of_mut};
use crate::formats::common::{from_media_ref, media_ref, Out, PartCtx, PartRels};
use crate::model::{Moves, SheetPicture};
use crate::opc::rels::{kind, Relationship, Relationships};
use crate::opc::Package;
use crate::xml::{ns, Element, Node};
use crate::Result;

/// What names a relationship that isn't a picture's: `rel:` and then `x` for an external one or `i`, its type
/// and its target.
const REL: &str = "rel:";

/// How each way to go with the cells is written.
const EDIT_AS: [(Moves, &str); 3] = [(Moves::WithCells, "twoCell"), (Moves::ButKeepsSize, "oneCell"), (Moves::Not, "absolute")];

/// How an anchor goes with the cells.
pub(super) fn read_moves(anchor: &Element) -> Moves {
    match anchor.local.as_str() {
        "oneCellAnchor" => Moves::ButKeepsSize,
        "absoluteAnchor" => Moves::Not,
        _ => EDIT_AS.iter().find(|(_, says)| anchor.attr("editAs") == Some(says)).map_or(Moves::WithCells, |m| m.0),
    }
}

/// The attributes that name relationships, in `el` and what's in it.
fn each_relationship(el: &mut Element, f: &mut dyn FnMut(&str) -> Option<String>) {
    el.attrs.retain_mut(|a| {
        if !a.ns.as_deref().is_some_and(|n| ns::same(n, ns::R)) || a.value.is_empty() {
            return true;
        }
        let to = f(&a.value);
        to.is_some_and(|to| {
            a.value = to;
            true
        })
    });
    el.elements_mut().for_each(|e| each_relationship(e, f));
}

/// A shape's markup on its own, whatever drawing it's in.
fn on_its_own(mut el: Element, pkg: &Package, drawing: &str) -> Option<Element> {
    let rels = pkg.rels(drawing).ok()?;
    each_relationship(&mut el, &mut |id| {
        let rel = rels.get(id)?;
        if rel.external {
            return Some(format!("{REL}x|{}|{}", rel.rel_type, rel.target));
        }
        let part = pkg.target(drawing, rel)?;
        Some(if rel.is(kind::IMAGE) { media_ref(&part) } else { format!("{REL}i|{}|{part}", rel.rel_type) })
    });
    Some(el)
}

/// Whether a sheet can have a shape as its markup is: what else it holds than shapes and pictures, such as SmartArt, is in
/// the workbook's own parts.
pub fn stands_alone(el: &Element, pkg: Option<&Package>) -> bool {
    if el.local != "graphicFrame" {
        return el.elements().all(|e| stands_alone(e, pkg));
    }
    let needs = needs(el);
    let there = |id: &String| {
        let part = needed_part(id).or_else(|| from_media_ref(id));
        part.is_some_and(|part| pkg.is_some_and(|p| p.has(part)))
    };
    !needs.is_empty() && needs.iter().all(there)
}

/// The pictures and parts of the workbook that a shape's own markup names.
pub fn needs(el: &Element) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    each_relationship(&mut el.clone(), &mut |id| {
        // An address needs nothing.
        if !id.strip_prefix(REL).is_some_and(|rel| rel.starts_with("x|")) {
            out.insert(id.to_string());
        }
        None
    });
    out
}

/// The part of the workbook that one of [`needs`] is, when it isn't a picture.
pub fn needed_part(id: &str) -> Option<&str> {
    id.strip_prefix(REL)?.splitn(3, '|').nth(2)
}

/// A picture's or shape's markup as it is now, on its own (`xdr:pic`, `xdr:sp`…). `pkg` is the workbook's.
pub fn markup(pkg: Option<&Package>, p: &SheetPicture) -> Option<Element> {
    if let Some(own) = p.xml.get() {
        return Some(own.clone());
    }
    let source = p.source.as_ref().filter(|s| !s.is_legacy())?;
    let drawing = pkg?.xml_shared(&source.part).ok()?;
    on_its_own(drawn_shape(&drawing.root, source)?.clone(), pkg?, &source.part)
}

/// A slide's shape as a sheet has it: with no macro and no cell's text, when it says nothing of those.
pub fn from_slide(mut el: Element) -> Element {
    if el.in_ns(ns::P) {
        el.ns = Some(std::sync::Arc::from(ns::XDR));
        el.prefix = Some("xdr".into());
        if el.local.starts_with("nv") {
            el.remove_children(ns::P, "nvPr");
        }
        let own: &[&str] = match el.local.as_str() {
            "sp" => &["textlink", "macro"],
            "cxnSp" | "graphicFrame" => &["macro"],
            _ => &[],
        };
        for name in own.iter().filter(|name| el.attr(name).is_none()).collect::<Vec<_>>() {
            el.set_attr("", name, "");
        }
    }
    for e in el.elements_mut() {
        *e = from_slide(std::mem::replace(e, Element::new("", "")));
    }
    el
}

/// What the shape says of itself: its name, number and alt text.
pub fn properties(shape: &Element) -> Option<&Element> {
    shape.elements().find(|e| e.local.starts_with("nv"))?.child(ns::XDR, "cNvPr")
}

pub fn properties_mut(shape: &mut Element) -> Option<&mut Element> {
    shape.elements_mut().find(|e| e.local.starts_with("nv"))?.child_mut(ns::XDR, "cNvPr")
}

/// What a picture is known by, from its markup: its media, crop, name and description. A shape has no media.
pub fn describe(p: &mut SheetPicture, shape: &Element) {
    let text = |k: &str| properties(shape).and_then(|p| p.attr(k)).filter(|v| !v.is_empty()).map(str::to_string);
    (p.name, p.description) = (text("name"), text("descr"));
    let blip = shape.child(ns::XDR, "blipFill").and_then(|f| f.child(ns::A, "blip")).filter(|_| shape.local == "pic");
    let media = blip.and_then(|b| b.attr_ns(ns::R, "embed")).and_then(from_media_ref);
    p.media = media.filter(|_| is_plain(shape)).unwrap_or_default().to_string();
    p.crop = crate::formats::dml::read_src_rect(shape).filter(|c| !p.media.is_empty() && c.iter().any(|v| *v != 0.0));
}

/// Whether a picture is just its image: not turned, and with no other outline, line or effect. The app shows
/// those itself. Others are drawn as shapes are.
pub fn is_plain(pic: &Element) -> bool {
    let Some(props) = pic.child(ns::XDR, "spPr") else { return true };
    let turned = |x: &Element| ["rot", "flipH", "flipV"].iter().any(|k| !matches!(x.attr(k), None | Some("0" | "false")));
    let plain = |e: &Element| match e.local.as_str() {
        "xfrm" => !turned(e),
        "prstGeom" => e.attr("prst") == Some("rect"),
        "ln" => e.elements().next().is_none() || e.child(ns::A, "noFill").is_some(),
        "effectLst" => e.elements().next().is_none(),
        "noFill" | "extLst" => true,
        _ => false,
    };
    let recolored = |b: &Element| b.elements().any(|e| e.local != "extLst");
    let blip = pic.child(ns::XDR, "blipFill").and_then(|f| f.child(ns::A, "blip"));
    props.elements().all(plain) && pic.child(ns::XDR, "style").is_none() && !blip.is_some_and(recolored)
}

/// Adds a relationship of a type that's given in full, as Microsoft's own are.
fn add(rels: &mut Relationships, rel_type: &str, target: String, external: bool) -> String {
    let id = (1..).map(|n| format!("rId{n}")).find(|id| rels.get(id).is_none()).unwrap_or_default();
    rels.add_as(Relationship { id: id.clone(), rel_type: rel_type.to_string(), target, external });
    id
}

/// Takes out the namespaces the drawing itself declares, which markup on its own has to.
fn undeclare(el: &mut Element) {
    el.attrs.retain(|a| !a.is_ns_decl() || !matches!((&*a.local, a.value.as_str()), ("xdr", ns::XDR) | ("a", ns::A)));
    el.elements_mut().for_each(undeclare);
}

/// Relates what a shape's markup names, for the drawing `ctx` writes. `None` when a part it needs isn't there.
fn related(mut el: Element, ctx: &mut PartCtx, out: &mut Out) -> Result<Option<Element>> {
    undeclare(&mut el);
    ctx.pictures(out, &mut el)?;
    let mut missing = false;
    each_relationship(&mut el, &mut |id| {
        // A picture nothing has any more.
        if from_media_ref(id).is_some() {
            return None;
        }
        let Some(rel) = id.strip_prefix(REL) else { return Some(id.to_string()) };
        let mut parts = rel.splitn(3, '|');
        let (how, of, target) = (parts.next()?, parts.next()?, parts.next()?);
        if how == "x" {
            let there = ctx.rels.0.iter().find(|r| r.external && r.rel_type == of && r.target == target);
            return Some(there.map(|r| r.id.clone()).unwrap_or_else(|| add(&mut ctx.rels, of, target.to_string(), true)));
        }
        if !out.pkg.has(target) {
            missing = true;
            return None;
        }
        let there = |r: &&Relationship| !r.external && r.rel_type == of && out.pkg.target(&ctx.part, r).as_deref() == Some(target);
        let there = ctx.rels.0.iter().find(there).map(|r| r.id.clone());
        Some(there.unwrap_or_else(|| add(&mut ctx.rels, of, crate::opc::names::relative(&ctx.part, target), false)))
    });
    Ok((!missing || el.local != "graphicFrame").then_some(el))
}

/// An anchor that goes with the cells as `moves` says.
fn moving(mut anchor: Element, moves: Moves) -> Element {
    if anchor.local == "twoCellAnchor" && read_moves(&anchor) != moves {
        let says = EDIT_AS.iter().find(|m| m.0 == moves).map_or("twoCell", |m| m.1);
        anchor.set_attr("", "editAs", says);
    }
    anchor
}

fn new_anchor(p: &SheetPicture, shape: Element) -> Element {
    let anchor = match (p.anchor.to, p.anchor.size) {
        (None, Some((w, h))) => {
            let size = Element::new(ns::XDR, "ext").with_attr("", "cx", w.to_string()).with_attr("", "cy", h.to_string());
            if p.moves == Moves::Not {
                let at = p.anchor.from;
                let pos = xdr("pos").with_attr("", "x", at.col_off.to_string()).with_attr("", "y", at.row_off.to_string());
                xdr("absoluteAnchor").with_child(pos).with_child(size)
            } else {
                xdr("oneCellAnchor").with_child(point("from", &p.anchor.from)).with_child(size)
            }
        }
        (to, _) => {
            let anchor = xdr("twoCellAnchor").with_child(point("from", &p.anchor.from));
            moving(anchor.with_child(point("to", &to.unwrap_or(p.anchor.from))), p.moves)
        }
    };
    anchor.with_child(shape).with_child(xdr("clientData"))
}

/// Whether the file has a sheet's pictures and shapes as they are: `was` is what it has.
pub(super) fn same(was: &[SheetPicture], now: &[&SheetPicture]) -> bool {
    let same = |a: &SheetPicture, b: &SheetPicture| {
        a.source == b.source && b.xml.get().is_none() && (a.id, a.anchor, a.moves, a.front) == (b.id, b.anchor, b.moves, b.front)
    };
    was.len() == now.len() && was.iter().zip(now).all(|(a, b)| same(a, b))
}

/// The element of a drawing that `was` is read from, as it's to be written: `None` for one that's gone.
pub(super) fn follow(
    mut el: Element,
    was: &SheetPicture,
    now: &[&SheetPicture],
    ctx: &mut PartCtx,
    out: &mut Out,
) -> Result<Option<Element>> {
    let Some(p) = now.iter().find(|p| p.source == was.source) else { return Ok(None) };
    if let Some(own) = p.xml.get() {
        let Some(shape) = related(own.clone(), ctx, out)? else { return Ok(Some(el)) };
        if let Some(there) = anchor_of_mut(&mut el).and_then(shape_of_mut) {
            *there = shape;
        }
    }
    // Two of one number would be one after another save.
    if let Some(props) = anchor_of_mut(&mut el).and_then(shape_of_mut).and_then(properties_mut) {
        if props.attr("id").and_then(|id| id.parse().ok()) != Some(p.id) {
            props.set_attr("", "id", p.id.to_string());
        }
    }
    if (p.anchor, p.moves) == (was.anchor, was.moves) {
        return Ok(Some(el));
    }
    let to = |anchor: Element| moving(if p.anchor == was.anchor { anchor } else { moved_anchor(anchor, &p.anchor) }, p.moves);
    if el.in_ns(ns::XDR) {
        return Ok(Some(to(el)));
    }
    for anchor in el.elements_mut().flat_map(|branch| branch.elements_mut()).filter(|e| e.in_ns(ns::XDR)) {
        *anchor = to(std::mem::replace(anchor, Element::new("", "")));
    }
    Ok(Some(el))
}

/// What a child of a drawing is, for putting the others in their places.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Child {
    Picture(u32),
    /// Which of the anchors with charts, and the picture that's left when those charts are gone.
    Chart {
        at: usize,
        left: Option<u32>,
    },
    Other,
}

/// Puts in the pictures and shapes that `children` doesn't have, and orders them all as `now` does: those that aren't
/// in `front` go under the charts. What's in order stays among the charts as it is.
pub(super) fn arrange(
    mut children: Vec<(Child, Node)>,
    was: &[SheetPicture],
    now: &[&SheetPicture],
    source: Option<&Package>,
    ctx: &mut PartCtx,
    out: &mut Out,
) -> Result<Vec<(Child, Node)>> {
    let is = |c: &Child, id: u32| *c == Child::Picture(id);
    let there: Vec<u32> = children.iter().filter_map(|(c, _)| if let Child::Picture(id) = c { Some(*id) } else { None }).collect();
    let kept = now.iter().filter(|p| there.contains(&p.id));
    let layer = |p: &SheetPicture| was.iter().find(|w| w.id == p.id).is_none_or(|w| w.front == p.front);
    let mut moved = Vec::new();
    if !kept.clone().map(|p| p.id).eq(there.iter().copied()) || !kept.clone().all(|p| layer(p)) {
        let (pictures, rest): (Vec<_>, Vec<_>) = children.into_iter().partition(|(c, _)| matches!(c, Child::Picture(_)));
        (moved, children) = (pictures, rest);
    }
    let mut last: Option<(u32, bool)> = None;
    for p in now {
        if !children.iter().any(|(c, _)| is(c, p.id)) {
            let node = match moved.iter().position(|(c, _)| is(c, p.id)) {
                Some(i) => moved.remove(i).1,
                None => {
                    let Some(shape) = markup(source, p) else { continue };
                    let Some(mut shape) = related(shape, ctx, out)? else { continue };
                    if let Some(props) = properties_mut(&mut shape) {
                        props.set_attr("", "id", p.id.to_string());
                    }
                    Node::Element(new_anchor(p, shape))
                }
            };
            let after = last.filter(|(_, front)| *front == p.front).and_then(|(id, _)| children.iter().position(|(c, _)| is(c, id)));
            let chart = |c: &(Child, Node)| matches!(c.0, Child::Chart { .. });
            let at = match after {
                Some(i) => i + 1,
                None if p.front => children.iter().rposition(chart).map_or(0, |i| i + 1),
                // Under all there is.
                None => children.iter().position(|(c, _)| *c != Child::Other).unwrap_or(children.len()),
            };
            children.insert(at, (Child::Picture(p.id), node));
        }
        last = Some((p.id, p.front));
    }
    Ok(children)
}

/// Takes out the relationships nothing in a drawing names any more, of those that something did (`before`). Gives
/// the pictures they were for.
pub(super) fn drop_unused(rels: &mut Relationships, before: &Element, now: &Element, drawing: &str, pkg: &Package) -> Vec<String> {
    let named = |el: &Element| {
        let mut out = std::collections::HashSet::new();
        each_relationship(&mut el.clone(), &mut |id| {
            out.insert(id.to_string());
            None
        });
        out
    };
    let (before, now) = (named(before), named(now));
    let mut images = Vec::new();
    for id in before.difference(&now) {
        images.extend(rels.get(id).filter(|r| r.is(kind::IMAGE)).and_then(|r| pkg.target(drawing, r)));
        rels.remove(id);
    }
    images
}

/// The picture or shape that a drawing's element is, if it's one that can be changed.
pub(super) fn picture_at(was: &[SheetPicture], index: usize) -> Option<&SheetPicture> {
    was.iter().find(|p| p.source.as_ref().is_some_and(|s| s.index as usize == index))
}

/// The part with a picture's image, if it's there.
pub(super) fn image_of(shape: &Element, rels: &PartRels, pkg: &Package) -> Option<String> {
    let blip = shape.child(ns::XDR, "blipFill")?.child(ns::A, "blip")?;
    rels.part(blip.attr_ns(ns::R, "embed")?).filter(|part| pkg.has(part))
}
