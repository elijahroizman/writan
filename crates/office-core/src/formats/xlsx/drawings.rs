//! What sits on a sheet besides its cells and charts: pictures, text boxes, shapes, SmartArt, slicers
//! and timelines from its drawing, and form controls and embedded objects from its legacy (VML) one, where
//! every version of Excel keeps a control's look and an object's preview.
//!
//! Only where each sits is read into the model. What it looks like stays in the file's own markup,
//! which saving keeps, and is read again to draw it. `shapes.rs` has the markup of those someone changed.

use super::chart::{charts_in, moved_anchor, read_anchor};
use crate::formats::common::{rel_attr, PartRels};
use crate::model::{AnchorPoint, ChartAnchor, DrawingSource, Sheet, SheetPicture};
use crate::opc::{rels::kind, Package};
use crate::units::parse_bool;
use crate::xml::{ns, Element, Node};
use crate::Result;

pub const VML: &str = "urn:schemas-microsoft-com:vml";
pub const VML_OFFICE: &str = "urn:schemas-microsoft-com:office:office";
/// What Excel adds to a VML shape: which control it is, its state and where it sits.
pub const VML_EXCEL: &str = "urn:schemas-microsoft-com:office:excel";
/// Where Excel 2010 names the control a hidden shape stands for.
const A14: &str = "http://schemas.microsoft.com/office/drawing/2010/main";
const EMU_PX: i64 = 9525;

/// The controls Writan draws (`x:ClientData ObjectType`), besides `Pict`, a picture of something else.
const CONTROLS: [&str; 10] = ["Button", "Checkbox", "Drop", "Edit", "GBox", "Label", "List", "Radio", "Scroll", "Spin"];

/// The pictures, shapes and controls on a worksheet, back to front.
pub(super) fn read_pictures(pkg: &Package, sheet_part: &str) -> Result<Vec<SheetPicture>> {
    let mut out = Vec::new();
    for (_, drawing) in pkg.related(sheet_part, kind::DRAWING)? {
        if pkg.has(&drawing) {
            read_drawing(pkg, &drawing, &mut out)?;
        }
    }
    number(&mut out);
    read_controls(pkg, sheet_part, &mut out)?;
    Ok(out)
}

/// Gives each picture a number of its own: a copy pasted by another app can have the original's.
fn number(pictures: &mut [SheetPicture]) {
    let mut used = std::collections::HashSet::new();
    let mut next = pictures.iter().map(|p| p.id).max().unwrap_or(0);
    for p in pictures {
        if p.id == 0 || !used.insert(p.id) {
            next = next.saturating_add(1);
            p.id = next;
            used.insert(next);
        }
    }
}

/// The pictures and shapes in one drawing, as the file has them, and not in front of what's in others.
pub(super) fn read_part(pkg: &Package, drawing: &str) -> Result<Vec<SheetPicture>> {
    let mut out = Vec::new();
    read_drawing(pkg, drawing, &mut out)?;
    number(&mut out);
    Ok(out)
}

fn read_drawing(pkg: &Package, drawing: &str, out: &mut Vec<SheetPicture>) -> Result<()> {
    let Ok(doc) = pkg.xml_shared(drawing) else { return Ok(()) };
    let rels = PartRels::new(pkg, drawing)?;
    let mut charts_before = false;
    for (index, el) in doc.root.elements().enumerate() {
        // Those are kept apart, as they can be changed.
        if super::frames::is_frame(el) {
            continue;
        }
        let Some(anchor) = anchor_of(el) else { continue };
        let Some(at) = read_anchor(anchor) else { continue };
        // A label grouped with a chart is over it when it comes after it, as it usually does.
        let shape = shape_of(anchor);
        let first =
            shape.filter(|s| s.local == "grpSp").and_then(|g| g.elements().find(|e| !matches!(e.local.as_str(), "nvGrpSpPr" | "grpSpPr")));
        let front = charts_before || first.is_some_and(|e| e.descendant(ns::C, "chart").is_some());
        let props = shape.and_then(super::shapes::properties);
        let text = |k: &str| props.and_then(|p| p.attr(k)).filter(|v| !v.is_empty()).map(str::to_string);
        let picture = SheetPicture {
            id: text("id").and_then(|id| id.parse().ok()).unwrap_or(0),
            anchor: at,
            moves: super::shapes::read_moves(anchor),
            read_as: Some(at),
            front,
            source: Some(source(drawing, index)),
            name: text("name"),
            description: text("descr"),
            ..Default::default()
        };
        if let Some(pic) = anchor.child(ns::XDR, "pic") {
            let Some(media) = super::shapes::image_of(pic, &rels, pkg) else { continue };
            // One with an outline or effects, or that's turned, is drawn as shapes are.
            let plain = super::shapes::is_plain(pic);
            let crop = crate::formats::dml::read_src_rect(pic).filter(|c| plain && c.iter().any(|v| *v != 0.0));
            out.push(SheetPicture { media: if plain { media } else { String::new() }, crop, ..picture });
        } else if shape.is_some_and(shows) {
            // A table slicer's buttons are what's in the table's cells.
            out.push(SheetPicture { live: holds_slicer(anchor), ..picture });
        }
        charts_before |= !charts_in(anchor, &rels).is_empty();
    }
    Ok(())
}

fn source(part: &str, index: usize) -> DrawingSource {
    DrawingSource { part: part.to_string(), index: index as u32 }
}

/// The anchor in `el`, a child of a drawing: itself, or the one in what newer versions of Excel
/// wrapped (`mc:AlternateContent`).
pub(super) fn anchor_of(el: &Element) -> Option<&Element> {
    if el.is(ns::MC, "AlternateContent") {
        return understood(el)?.elements().find(|e| e.in_ns(ns::XDR));
    }
    el.in_ns(ns::XDR).then_some(el)
}

/// The branch of an `mc:AlternateContent` to read: what's new in Excel 2010, slicers and timelines,
/// else what older ones show.
pub fn understood(el: &Element) -> Option<&Element> {
    let choices = || el.children_named(ns::MC, "Choice");
    if choices().any(only_excused) {
        return None;
    }
    choices().find(|c| c.attr("Requires") == Some("a14") || holds_slicer(c)).or_else(|| el.child(ns::MC, "Fallback"))
}

/// The charts of Excel 2016, whose fallback only says that this version of Excel can't show them.
fn only_excused(el: &Element) -> bool {
    let newer = |e: &Element| e.local == "graphicData" && e.attr("uri").is_some_and(|uri| uri.ends_with("/chartex"));
    el.elements().any(|e| newer(e) || only_excused(e))
}

fn holds_slicer(el: &Element) -> bool {
    el.elements().any(|e| slicer_of(e).is_some() || holds_slicer(e))
}

/// What a `graphicFrame` says of the slicer (`sle:slicer`) or timeline (`tsle:timeslicer`) in it: its
/// name. The rest is in parts of their own.
pub fn slicer_of(frame: &Element) -> Option<&Element> {
    let data = frame.path(ns::A, &["graphic", "graphicData"])?;
    data.elements().find(|e| matches!(e.local.as_str(), "slicer" | "timeslicer"))
}

/// What an anchor holds, if it can be drawn as a slide's shape is.
pub fn shape_of(anchor: &Element) -> Option<&Element> {
    let wrapped = || anchor.child(ns::MC, "AlternateContent").and_then(understood);
    anchor.elements().find(|e| is_drawn(e)).or_else(|| wrapped()?.elements().find(|e| is_drawn(e)))
}

/// [`anchor_of`], to change it.
pub(super) fn anchor_of_mut(el: &mut Element) -> Option<&mut Element> {
    if el.is(ns::MC, "AlternateContent") {
        let at = {
            let branch = understood(el)?;
            el.elements().position(|e| std::ptr::eq(e, branch))?
        };
        return el.elements_mut().nth(at)?.elements_mut().find(|e| e.in_ns(ns::XDR));
    }
    el.in_ns(ns::XDR).then_some(el)
}

/// [`shape_of`], to change it.
pub(super) fn shape_of_mut(anchor: &mut Element) -> Option<&mut Element> {
    let own = anchor.elements().position(is_drawn);
    if let Some(i) = own {
        return anchor.elements_mut().nth(i);
    }
    let wrapped = anchor.child_mut(ns::MC, "AlternateContent")?;
    let branch = understood(wrapped)?;
    let at = wrapped.elements().position(|e| std::ptr::eq(e, branch))?;
    wrapped.elements_mut().nth(at)?.elements_mut().find(|e| is_drawn(e))
}

fn is_drawn(e: &Element) -> bool {
    e.in_ns(ns::XDR) && matches!(e.local.as_str(), "sp" | "cxnSp" | "grpSp" | "pic" | "graphicFrame")
}

/// Whether any of it shows. A control's place in the drawing is hidden, and a chart is drawn by itself.
fn shows(shape: &Element) -> bool {
    let props = shape.elements().find(|e| e.local.starts_with("nv")).and_then(|n| n.child(ns::XDR, "cNvPr"));
    if props.and_then(|p| p.attr("hidden")).and_then(parse_bool) == Some(true) {
        return false;
    }
    match shape.local.as_str() {
        "grpSp" => shape.elements().any(shows),
        "graphicFrame" => slicer_of(shape).is_some() || shape.descendant(ns::DGM, "relIds").is_some(),
        "sp" | "cxnSp" | "pic" => true,
        // In a group.
        "AlternateContent" => understood(shape).is_some_and(|c| c.elements().any(shows)),
        _ => false,
    }
}

/// The markup of what `source` names in a drawing.
pub fn drawn_shape<'a>(drawing: &'a Element, source: &DrawingSource) -> Option<&'a Element> {
    shape_of(anchor_of(drawing.elements().nth(source.index as usize)?)?)
}

// ---- controls and embedded objects ----

fn read_controls(pkg: &Package, sheet_part: &str, out: &mut Vec<SheetPicture>) -> Result<()> {
    for (_, part) in pkg.related(sheet_part, kind::VML_DRAWING)? {
        // Most have only comments, which can be many. Those aren't drawn here.
        let Ok(bytes) = pkg.part_arc(&part) else { continue };
        const TYPE: &str = "ObjectType=\"";
        let text = String::from_utf8_lossy(&bytes);
        if !text.match_indices(TYPE).any(|(i, _)| !text[i + TYPE.len()..].starts_with("Note")) {
            continue;
        }
        drop(text);
        let Ok(doc) = pkg.xml(&part) else { continue };
        let rels = PartRels::new(pkg, &part)?;
        for (index, shape) in doc.root.elements().enumerate().filter(|(_, e)| e.is(VML, "shape")) {
            let Some(data) = shape.child(VML_EXCEL, "ClientData") else { continue };
            let Some(at) = data.child(VML_EXCEL, "Anchor").and_then(|a| vml_anchor(&a.text())) else { continue };
            let kind = data.attr("ObjectType").unwrap_or_default();
            if style_of(shape, "visibility") == Some("hidden") {
                continue;
            }
            let media = shape
                .child(VML, "imagedata")
                .and_then(|i| i.attr_ns(VML_OFFICE, "relid").or_else(|| rel_attr(i, "id")))
                .and_then(|id| rels.part(id))
                .filter(|p| kind == "Pict" && pkg.has(p));
            if media.is_none() && !CONTROLS.contains(&kind) {
                continue;
            }
            out.push(SheetPicture {
                anchor: at,
                media: media.unwrap_or_default(),
                name: shape.attr("alt").filter(|v| !v.is_empty()).map(str::to_string),
                read_as: Some(at),
                source: Some(source(&part, index)),
                // Controls are for clicking, so they're over the charts.
                front: true,
                live: matches!(kind, "Drop" | "List"),
                ..Default::default()
            });
        }
    }
    Ok(())
}

/// One property of a VML shape's CSS `style`.
pub fn style_of<'a>(shape: &'a Element, name: &str) -> Option<&'a str> {
    let of = |rule: &'a str| rule.split_once(':').filter(|(k, _)| k.trim() == name).map(|(_, v)| v.trim());
    shape.attr("style")?.split(';').find_map(of)
}

/// `x:Anchor`: the left column and how many pixels into it, then the same for the top row, the
/// right column and the bottom row.
fn vml_anchor(text: &str) -> Option<ChartAnchor> {
    let n: Vec<i64> = text.split(',').map(|v| v.trim().parse().ok()).collect::<Option<_>>()?;
    let [col, x, row, y, to_col, to_x, to_row, to_y] = n[..] else { return None };
    let cell = |v: i64| u32::try_from(v).ok();
    let px = |v: i64| v.checked_mul(EMU_PX);
    let point =
        |col: i64, x: i64, row: i64, y: i64| Some(AnchorPoint { col: cell(col)?, col_off: px(x)?, row: cell(row)?, row_off: px(y)? });
    Some(ChartAnchor { from: point(col, x, row, y)?, to: Some(point(to_col, to_x, to_row, to_y)?), size: None })
}

fn vml_anchor_text(at: &ChartAnchor) -> String {
    let to = at.to.unwrap_or(at.from);
    let px = |emu: i64| (emu + EMU_PX / 2) / EMU_PX;
    let point = |p: &AnchorPoint| format!("{}, {}, {}, {}", p.col, px(p.col_off), p.row, px(p.row_off));
    format!("{}, {}", point(&at.from), point(&to))
}

/// Puts the controls and objects that moved with their cells where they are now, in the legacy
/// drawing. Gives the id of each and its place, for the other two places Excel keeps it.
pub(super) fn move_controls(sheet: &Sheet, pkg: &mut Package) -> Result<Vec<(String, ChartAnchor)>> {
    let mut moved: Vec<(&DrawingSource, ChartAnchor)> = sheet
        .pictures
        .iter()
        .filter(|p| p.read_as.is_some_and(|was| was != p.anchor))
        .filter_map(|p| Some((p.source.as_ref().filter(|s| s.is_legacy())?, p.anchor)))
        .collect();
    moved.sort_by(|a, b| (&a.0.part, a.0.index).cmp(&(&b.0.part, b.0.index)));
    let mut out = Vec::new();
    for of_part in moved.chunk_by(|a, b| a.0.part == b.0.part) {
        let part = &of_part[0].0.part;
        if !pkg.has(part) {
            continue;
        }
        let mut doc = pkg.xml(part)?;
        for (index, shape) in doc.root.elements_mut().enumerate() {
            let Some((_, at)) = of_part.iter().find(|(s, _)| s.index as usize == index) else { continue };
            if let Some(id) = shape.attr_ns(VML_OFFICE, "spid").or_else(|| shape.attr("id")) {
                out.push((id.to_string(), *at));
            }
            if let Some(anchor) = shape.child_mut(VML_EXCEL, "ClientData").and_then(|d| d.child_mut(VML_EXCEL, "Anchor")) {
                anchor.children = vec![Node::Text(vml_anchor_text(at))];
            }
        }
        let content_type = pkg.content_type(part).unwrap_or("application/vnd.openxmlformats-officedocument.vmlDrawing").to_string();
        pkg.put_xml(part, &doc, &content_type);
    }
    Ok(out)
}

/// Moves the anchor in `el`, a child of a drawing, to where its control is now.
pub(super) fn follow(el: Element, controls: &[(String, ChartAnchor)]) -> Element {
    let moved = match controls {
        [] => None,
        _ => el
            .descendant(A14, "compatExt")
            .and_then(|e| e.attr("spid"))
            .and_then(|id| controls.iter().find(|(own, _)| own == id))
            .map(|(_, at)| *at),
    };
    let Some(at) = moved else { return el };
    if el.in_ns(ns::XDR) {
        return moved_anchor(el, &at);
    }
    let mut el = el;
    for branch in el.elements_mut() {
        for anchor in branch.elements_mut().filter(|e| e.in_ns(ns::XDR)) {
            *anchor = moved_anchor(std::mem::replace(anchor, Element::new("", "")), &at);
        }
    }
    el
}

/// The same in the sheet's own `<controls>` and `<oleObjects>`, where Excel 2010 looks.
pub(super) fn move_in_sheet(root: &mut Element, controls: &[(String, ChartAnchor)]) {
    fn visit(el: &mut Element, controls: &[(String, ChartAnchor)]) {
        if !matches!(el.local.as_str(), "control" | "oleObject") {
            return el.elements_mut().for_each(|e| visit(e, controls));
        }
        let id = el.attr("shapeId").map(|id| format!("_x0000_s{id}"));
        let Some((_, at)) = id.and_then(|id| controls.iter().find(|(own, _)| *own == id)) else { return };
        let anchors = el.elements_mut().flat_map(|props| props.elements_mut()).filter(|e| e.local == "anchor");
        for (corner, p) in anchors.flat_map(|a| a.elements_mut()).filter_map(|e| match e.local.as_str() {
            "from" => Some((e, at.from)),
            "to" => Some((e, at.to.unwrap_or(at.from))),
            _ => None,
        }) {
            for (local, value) in [("col", p.col as i64), ("colOff", p.col_off), ("row", p.row as i64), ("rowOff", p.row_off)] {
                if let Some(e) = corner.child_mut(ns::XDR, local) {
                    e.children = vec![Node::Text(value.to_string())];
                }
            }
        }
    }
    for list in root.elements_mut().filter(|e| matches!(e.local.as_str(), "controls" | "oleObjects" | "AlternateContent")) {
        visit(list, controls);
    }
}
