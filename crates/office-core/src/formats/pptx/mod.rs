//! PowerPoint (.pptx): the presentation's slides and what's on them. Masters, layouts, notes,
//! transitions and animations stay in the package (and the slides' origins) for the PowerPoint
//! layer.

pub mod chart;
pub mod chart_table;
pub mod comments;
mod read;
mod write;

pub use read::{diagram_frames, read, read_part_frames, read_single_slide, read_template, shape_frame};
pub use write::{drop_unused, frame_markup, relationship_id, write, write_template, PRESENTATION, SLIDE_ORDER, TC_PR};

use crate::drawing::Xfrm;
use crate::opc::{rels::kind, Package};
use crate::xml::{ns, Element};

/// ChartEx frames have a picture for older versions of Office in mc:Fallback.
fn graphic_frame(frame: &Element) -> Option<&Element> {
    if frame.is(ns::MC, "AlternateContent") {
        frame.child(ns::MC, "Choice")?.child(ns::P, "graphicFrame")
    } else {
        frame.is(ns::P, "graphicFrame").then_some(frame)
    }
}

fn graphic_frame_mut(frame: &mut Element) -> Option<&mut Element> {
    if frame.is(ns::MC, "AlternateContent") {
        frame.child_mut(ns::MC, "Choice")?.child_mut(ns::P, "graphicFrame")
    } else {
        frame.is(ns::P, "graphicFrame").then_some(frame)
    }
}

pub fn chart_element(frame: &Element) -> Option<&Element> {
    graphic_frame(frame)?.path(ns::A, &["graphic", "graphicData"])?.elements().find(|e| e.is(ns::C, "chart") || e.is(ns::CX, "chart"))
}

pub fn chart_element_mut(frame: &mut Element) -> Option<&mut Element> {
    graphic_frame_mut(frame)?
        .child_mut(ns::A, "graphic")?
        .child_mut(ns::A, "graphicData")?
        .elements_mut()
        .find(|e| e.is(ns::C, "chart") || e.is(ns::CX, "chart"))
}

/// Where a shape of any kind says it is: in its own `xfrm`, or its properties'.
fn xfrm(shape: &Element) -> Option<&Element> {
    shape.elements().find_map(|e| if e.local == "xfrm" { Some(e) } else { e.child(ns::A, "xfrm") })
}

/// The box of an object kept as markup: of the picture shown for it, when it's wrapped with one.
fn raw_box(xml: &Element) -> Option<Xfrm> {
    let shown = if xml.in_ns(ns::MC) { xml.child(ns::MC, "Fallback")?.elements().next()? } else { xml };
    xfrm(shown).map(Xfrm::parse)
}

fn xfrm_mut(shape: &mut Element) -> Option<&mut Element> {
    shape.elements_mut().find_map(|e| if e.local == "xfrm" { Some(e) } else { e.child_mut(ns::A, "xfrm") })
}

/// The equations PowerPoint keeps in the text under `el` (`a14:m`). One in an `mc:AlternateContent` of
/// its own, as Writan writes them, isn't among them.
fn equations(el: &Element) -> Vec<&Element> {
    fn walk<'a>(el: &'a Element, out: &mut Vec<&'a Element>) {
        if el.is(ns::A14, "m") {
            out.push(el);
        } else if !el.in_ns(ns::MC) {
            el.elements().for_each(|e| walk(e, out));
        }
    }
    let mut out = Vec::new();
    walk(el, &mut out);
    out
}

/// Resolves a chart's slide-local id without following an external relationship.
pub fn chart_target(pkg: &Package, slide_part: &str, frame: &Element) -> Option<String> {
    chart_part(pkg, slide_part, chart_element(frame)?)
}

/// A frame for a chart that isn't saved yet: its edits say all of it.
pub fn new_chart() -> Element {
    let locks = Element::new(ns::A, "graphicFrameLocks").with_attr("", "noGrp", "1");
    let chart = Element::new(ns::C, "chart").with_attr("", UNSAVED, "1");
    let data = Element::new(ns::A, "graphicData").with_attr("", "uri", ns::C).with_child(chart);
    Element::new(ns::P, "graphicFrame")
        .with_child(
            Element::new(ns::P, "nvGraphicFramePr")
                .with_child(Element::new(ns::P, "cNvPr"))
                .with_child(Element::new(ns::P, "cNvGraphicFramePr").with_child(locks))
                .with_child(Element::new(ns::P, "nvPr")),
        )
        .with_child(Element::new(ns::P, "xfrm"))
        .with_child(Element::new(ns::A, "graphic").with_child(data))
}

/// On the reference of a chart that has no part yet.
const UNSAVED: &str = "unsaved";

pub fn is_new_chart(frame: &Element) -> bool {
    chart_element(frame).is_some_and(|c| c.attr(UNSAVED).is_some())
}

/// The part a frame's chart is in: the one it was copied from, or its slide's. [`chart::NEW`] for one that
/// has none yet.
pub fn chart_source(pkg: &Package, slide_part: Option<&str>, frame: &Element, copied: Option<&str>) -> Option<String> {
    if let Some(part) = copied {
        return Some(part.to_string());
    }
    if is_new_chart(frame) {
        return Some(chart::NEW.into());
    }
    chart_target(pkg, slide_part?, frame)
}

/// The part a chart reference (`c:chart`, `cx:chart`) in `source` points at.
pub fn chart_part(pkg: &Package, source: &str, el: &Element) -> Option<String> {
    let rid = el.attr_ns(ns::R, "id")?;
    let rels = pkg.rels_shared(source).ok()?;
    let kind = if el.in_ns(ns::CX) { "chartEx" } else { kind::CHART };
    pkg.target(source, rels.get(rid).filter(|rel| rel.is(kind))?).filter(|part| pkg.has(part))
}

/// What `p:spTree` holds besides shapes.
fn is_tree_props(el: &crate::xml::Element) -> bool {
    el.is(ns::P, "nvGrpSpPr") || el.is(ns::P, "grpSpPr") || el.is(ns::P, "extLst")
}
