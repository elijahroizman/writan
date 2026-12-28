//! Where a sheet's slicers and timelines are. In a file each is a frame in the sheet's drawing with only its
//! name. What it is has parts of its own, which nothing here reads.
//!
//! Here each is an element in the sheet's markup, `<frames><frame place="Region 1" …/></frames>`, which no
//! file has there. So, like comments, they go through undo, to other copies and into the crash log. Reading
//! takes them out of what's drawn on the sheet, and writing puts them back in the drawing. One grouped with
//! other shapes stays a shape.

use super::chart::{moved_anchor, point, read_anchor, xdr};
use super::drawings::{anchor_of, shape_of, slicer_of};
use crate::model::{AnchorPoint, ChartAnchor};
use crate::opc::{rels::kind, Package};
use crate::units::parse_bool;
use crate::xml::{ns, parse_element, Element, Node};

/// The list in a sheet's markup, and each frame in it. `place` is its name, which tells it from the others.
pub const LIST: &str = "frames";
pub const EACH: &str = "frame";

const SLICER: &str = "http://schemas.microsoft.com/office/drawing/2010/slicer";
const TABLE_SLICER: &str = "http://schemas.microsoft.com/office/drawing/2012/slicer";
const TIMELINE: &str = "http://schemas.microsoft.com/office/drawing/2012/timeslicer";

/// What a frame holds.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Holds {
    /// A PivotTable's slicer.
    Slicer,
    /// A table's, which Excel 2010 doesn't know.
    TableSlicer,
    Timeline,
}

/// How a frame goes with the cells under it (`editAs`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Moves {
    WithCells,
    ButKeepsSize,
    Not,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub name: String,
    pub holds: Holds,
    pub at: ChartAnchor,
    pub moves: Moves,
}

const HOLDS: [(&str, Holds); 3] = [("slicer", Holds::Slicer), ("tableSlicer", Holds::TableSlicer), ("timeline", Holds::Timeline)];
const MOVES: [(&str, Moves); 3] = [("twoCell", Moves::WithCells), ("oneCell", Moves::ButKeepsSize), ("absolute", Moves::Not)];

fn numbers<const N: usize>(text: &str) -> Option<[i64; N]> {
    text.split(' ').map(|n| n.parse().ok()).collect::<Option<Vec<i64>>>()?.try_into().ok()
}

impl Frame {
    pub fn read(e: &Element) -> Option<Frame> {
        let point = |k: &str| {
            let [col, col_off, row, row_off] = numbers(e.attr(k)?)?;
            Some(AnchorPoint { col: col.try_into().ok()?, col_off, row: row.try_into().ok()?, row_off })
        };
        let named = |k: &str| e.attr(k).unwrap_or_default();
        Some(Frame {
            name: e.attr("place")?.to_string(),
            holds: HOLDS.iter().find(|(k, _)| *k == named("holds"))?.1,
            at: ChartAnchor { from: point("from")?, to: point("to"), size: e.attr("size").and_then(numbers).map(|[w, h]| (w, h)) },
            moves: MOVES.iter().find(|(k, _)| *k == named("moves")).map_or(Moves::WithCells, |m| m.1),
        })
    }

    pub fn element(&self) -> Element {
        let point = |p: &AnchorPoint| format!("{} {} {} {}", p.col, p.col_off, p.row, p.row_off);
        let holds = HOLDS.iter().find(|h| h.1 == self.holds).map_or("", |h| h.0);
        let moves = MOVES.iter().find(|m| m.1 == self.moves).map_or("", |m| m.0);
        let mut e = Element { prefix: None, ..Element::new(ns::X, EACH) }
            .with_attr("", "place", &self.name)
            .with_attr("", "holds", holds)
            .with_attr("", "moves", moves)
            .with_attr("", "from", point(&self.at.from));
        if let Some(to) = &self.at.to {
            e.set_attr("", "to", point(to));
        }
        if let Some((w, h)) = self.at.size {
            e.set_attr("", "size", format!("{w} {h}"));
        }
        e
    }

    /// The frame an element of a drawing is, if it's one by itself and shows.
    fn in_drawing(el: &Element) -> Option<Frame> {
        let anchor = anchor_of(el)?;
        let shape = shape_of(anchor)?;
        let named = slicer_of(shape)?;
        let props = shape.child(ns::XDR, "nvGraphicFramePr").and_then(|n| n.child(ns::XDR, "cNvPr"));
        if props.and_then(|p| p.attr("hidden")).and_then(parse_bool) == Some(true) {
            return None;
        }
        let for_table = |e: &Element| e.elements().filter(|c| c.is(ns::MC, "AlternateContent")).flat_map(Element::elements).any(newer);
        fn newer(choice: &Element) -> bool {
            choice.attr("Requires") == Some("sle15")
        }
        Some(Frame {
            name: named.attr("name")?.to_string(),
            holds: match named.local.as_str() {
                "timeslicer" => Holds::Timeline,
                _ if for_table(anchor) || el.elements().any(newer) => Holds::TableSlicer,
                _ => Holds::Slicer,
            },
            at: read_anchor(anchor)?,
            moves: match anchor.local.as_str() {
                "twoCellAnchor" => {
                    let says = anchor.attr("editAs").unwrap_or("twoCell");
                    MOVES.iter().find(|m| m.0 == says).map_or(Moves::WithCells, |m| m.1)
                }
                "oneCellAnchor" => Moves::ButKeepsSize,
                _ => Moves::Not,
            },
        })
    }

    /// Its anchor in a drawing, as Excel writes one, with something for versions that don't know it.
    fn anchor(&self, id: u32) -> Element {
        let (requires, prefix, uri, local, says) = match self.holds {
            Holds::Slicer => ("a14", "a14", SLICER, "slicer", "This shape represents a slicer. Slicers are supported in Excel 2010 or later.\n\nIf the shape was modified in an earlier version of Excel, or if the workbook was saved in Excel 2003 or earlier, the slicer cannot be used."),
            Holds::TableSlicer => ("sle15", "sle15", SLICER, "slicer", "This shape represents a table slicer. Table slicers are supported in Excel 2013 or later.\n\nIf the shape was modified in an earlier version of Excel, or if the workbook was saved in Excel 2007 or earlier, the slicer can't be used."),
            Holds::Timeline => ("tsle", "tsle", TIMELINE, "timeslicer", "Timeline: Works in Excel 2013 or later. Do not move or resize."),
        };
        let space = match self.holds {
            Holds::Slicer => "http://schemas.microsoft.com/office/drawing/2010/main",
            Holds::TableSlicer => TABLE_SLICER,
            Holds::Timeline => TIMELINE,
        };
        let a = |local: &str| Element::new(ns::A, local);
        let own = if self.holds == Holds::Timeline { "tsle" } else { "sle" };
        let mut named = Element::new(uri, local).with_attr("", "name", &self.name);
        named.prefix = Some(own.into());
        named.declare(Some(own), uri);
        let zero =
            || [("off", ["x", "y"]), ("ext", ["cx", "cy"])].map(|(local, k)| a(local).with_attr("", k[0], "0").with_attr("", k[1], "0"));
        let props = xdr("cNvPr").with_attr("", "id", id.to_string()).with_attr("", "name", &self.name);
        let frame = xdr("graphicFrame")
            .with_attr("", "macro", "")
            .with_child(xdr("nvGraphicFramePr").with_child(props).with_child(xdr("cNvGraphicFramePr")))
            .with_child(zero().into_iter().fold(xdr("xfrm"), Element::with_child))
            .with_child(a("graphic").with_child(a("graphicData").with_attr("", "uri", uri).with_child(named)));
        let mut choice = Element::new(ns::MC, "Choice").with_attr("", "Requires", requires).with_child(frame);
        choice.declare(Some(prefix), space);
        let shape = format!(
            r#"<xdr:sp xmlns:xdr="{}" xmlns:a="{}" macro="" textlink=""><xdr:nvSpPr><xdr:cNvPr id="0" name=""/><xdr:cNvSpPr><a:spLocks noTextEdit="1"/></xdr:cNvSpPr></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1828800" cy="2524125"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:prstClr val="white"/></a:solidFill><a:ln w="1"><a:solidFill><a:prstClr val="green"/></a:solidFill></a:ln></xdr:spPr><xdr:txBody><a:bodyPr vertOverflow="clip" horzOverflow="clip"/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1100"/><a:t>{says}</a:t></a:r></a:p></xdr:txBody></xdr:sp>"#,
            ns::XDR,
            ns::A
        );
        let mut either = Element::new(ns::MC, "AlternateContent").with_child(choice);
        either.declare(Some("mc"), ns::MC);
        if let Ok(shape) = parse_element(&shape) {
            either.push(Element::new(ns::MC, "Fallback").with_child(shape));
        }
        let to = self.at.to.unwrap_or(self.at.from);
        let moves = MOVES.iter().find(|m| m.1 == self.moves).map_or("absolute", |m| m.0);
        xdr("twoCellAnchor")
            .with_attr("", "editAs", moves)
            .with_child(point("from", &self.at.from))
            .with_child(point("to", &to))
            .with_child(either)
            .with_child(xdr("clientData"))
    }
}

/// The frames in a sheet's markup.
pub fn all(root: &Element) -> Vec<Frame> {
    root.child(ns::X, LIST).into_iter().flat_map(Element::elements).filter_map(Frame::read).collect()
}

/// Changes a sheet's frames: the one called `name` to `new`, or it's put in, or taken out.
pub fn set(root: &mut Element, name: &str, new: Option<&Frame>) {
    let mut list = root.child(ns::X, LIST).cloned().unwrap_or_else(|| Element { prefix: None, ..Element::new(ns::X, LIST) });
    let is = |n: &Node| matches!(n, Node::Element(e) if e.attr("place") == Some(name));
    let at = list.children.iter().position(is).unwrap_or(list.children.len());
    list.children.retain(|n| !is(n));
    if let Some(new) = new {
        list.children.insert(at, Node::Element(new.element()));
    }
    root.remove_children(ns::X, LIST);
    if list.elements().next().is_some() {
        root.push(list);
    }
}

/// Whether an element of a drawing is one of these.
pub(super) fn is_frame(el: &Element) -> bool {
    Frame::in_drawing(el).is_some()
}

/// Puts a sheet's frames in its markup.
pub(super) fn read(pkg: &Package, part: &str, root: &mut Element) {
    let mut list = Element { prefix: None, ..Element::new(ns::X, LIST) };
    for (_, drawing) in pkg.related(part, kind::DRAWING).unwrap_or_default() {
        let Ok(xml) = pkg.xml_shared(&drawing) else { continue };
        for frame in xml.root.elements().filter_map(Frame::in_drawing) {
            // Names are a workbook's own. A second one of a name can't be told from the first.
            if !list.elements().any(|e| e.attr("place") == Some(&frame.name)) {
                list.push(frame.element());
            }
        }
    }
    if list.elements().next().is_some() {
        root.push(list);
    }
}

/// Takes them out of a sheet's markup, which is about to be written.
pub(super) fn take(root: &mut Element) {
    root.remove_children(ns::X, LIST);
}

/// Whether a drawing has these frames where they are.
pub(super) fn same(drawing: &Element, frames: &[Frame]) -> bool {
    let there: Vec<Frame> = drawing.elements().filter_map(Frame::in_drawing).collect();
    there.len() == frames.len() && there.iter().all(|f| frames.contains(f))
}

/// An element of a drawing as it's written: a frame where it is now, or nothing for one that's gone.
pub(super) fn follow(el: Element, frames: &[Frame]) -> Option<Element> {
    let Some(was) = Frame::in_drawing(&el) else { return Some(el) };
    let now = frames.iter().find(|f| f.name == was.name)?;
    if now.at == was.at {
        return Some(el);
    }
    if el.in_ns(ns::XDR) {
        return Some(moved_anchor(el, &now.at));
    }
    let mut el = el;
    for branch in el.elements_mut() {
        for anchor in branch.elements_mut().filter(|e| e.in_ns(ns::XDR)) {
            *anchor = moved_anchor(std::mem::replace(anchor, Element::new("", "")), &now.at);
        }
    }
    Some(el)
}

/// The anchors of those a drawing doesn't have yet. `id` is the last shape's in it.
pub(super) fn new_anchors(drawing: Option<&Element>, frames: &[Frame], id: &mut u32) -> Vec<Element> {
    let there: Vec<String> = drawing.into_iter().flat_map(Element::elements).filter_map(Frame::in_drawing).map(|f| f.name).collect();
    let new = frames.iter().filter(|f| !there.contains(&f.name));
    new.map(|f| {
        *id = id.saturating_add(1);
        f.anchor(*id)
    })
    .collect()
}
