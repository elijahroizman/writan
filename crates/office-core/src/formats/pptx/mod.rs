//! PowerPoint (.pptx): the presentation's slides and what's on them. Masters, layouts, notes,
//! transitions and animations stay in the package (and the slides' origins) for the PowerPoint
//! layer.

pub mod chart;
mod read;
mod write;

pub use read::{diagram_frames, read, read_part_frames, read_single_slide, shape_frame};
pub use write::write;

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

/// Resolves a chart's slide-local id without following an external relationship.
pub fn chart_target(pkg: &Package, slide_part: &str, frame: &Element) -> Option<String> {
    chart_part(pkg, slide_part, chart_element(frame)?)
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
