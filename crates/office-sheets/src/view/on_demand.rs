//! Drawing that only sheets with text boxes, shapes, slicers or controls need (see
//! [`office_engine::on_demand`]). Most of it is PowerPoint's. A chart grouped with shapes isn't drawn
//! here, but by itself, from the cells. The format painter is here too, which few open a workbook for.

use std::sync::Arc;

use office_core::formats::diagram::as_slide_shape;
use office_core::formats::xlsx::drawings;
use office_core::formats::xlsx::frames::{Frame, Holds};
use office_core::model::{Document, Range, Sheet, SheetPicture};
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::display::Item;
use office_engine::measure::Measurer;
use office_engine::on_demand;
use office_engine::para::Ctx;
use office_slides::view::Graphics;

pub use office_engine::on_demand::{arrived, is_here, wanted};

use super::controls;
use super::slicers::{self, Labels};
use super::table_look::PivotLook;
use super::SheetsView;

/// EMUs in a pixel at 96 dpi.
const EMU_PX: f64 = 9525.0;

on_demand! {
    /// What `picture` on sheet `sheet` shows, in a box `size` pixels big.
    fn shape(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, labels: &mut Labels, sheet: usize, picture: &SheetPicture, size: (f64, f64)
    ) -> Vec<Item>, else Vec::new();
    {
        paint(doc, ctx, drawn, labels, sheet, picture, size).unwrap_or_default()
    }

    /// What a slicer or timeline shows: scrolled to `from` if someone did, in a box `size` pixels big.
    fn slicer(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, labels: &mut Labels, sheet: usize, frame: &Frame,
        shown: (Option<u32>, (f64, f64)),
    ) -> Vec<Item>, else Vec::new();
    {
        let (from, size) = shown;
        let el = slicers::named(doc, ctx, labels, sheet, &frame.name, frame.holds == Holds::Timeline, from, size);
        el.and_then(|el| placed(doc, ctx, drawn, "", el, size)).unwrap_or_default()
    }

    /// What the format painter copies, and painting it.
    fn read_look(view: &mut SheetsView, sheet: usize, range: Range, exact: bool) -> Option<String>, else None;
    {
        view.read_look(sheet, range, exact)
    }

    /// Asks something of the pivot tables, or changes one (see `pivot::ask`).
    fn ask_pivots(view: &mut SheetsView, host: &mut dyn Measurer, ask: &str) -> String, else String::new();
    {
        crate::view::pivot::ask::answer(view, host, ask)
    }

    /// How the styles of a sheet's pivot tables draw them, for one that has any.
    fn styled_pivots(doc: &Document, roots: &[Arc<XmlDoc>]) -> Vec<PivotLook>, else Vec::new();
    {
        roots.iter().filter_map(|x| crate::view::pivot::look::read(doc, &x.root)).flatten().collect()
    }

    fn give_look(view: &mut SheetsView, sheet: usize, at: Range, look: &str, exact: bool) -> bool, else false;
    {
        view.give_look(sheet, at, look, exact)
    }
}

/// The looks of a sheet's pivot tables. A sheet without any never asks for the code.
pub(super) fn pivot_looks(doc: &Document, s: &Sheet) -> Vec<PivotLook> {
    let parts = || {
        let pkg = doc.package.as_ref()?;
        let parts = pkg.related(s.part.as_deref()?, "pivotTable").ok().filter(|p| !p.is_empty())?;
        Some(parts.iter().filter_map(|(_, p)| pkg.xml_shared(p).ok()).collect::<Vec<_>>())
    };
    parts().map_or_else(Vec::new, |roots| styled_pivots(doc, &roots))
}

impl SheetsView {
    /// Lets go of what was worked out for drawing, as more of what draws has loaded.
    pub fn draw_again(&mut self) {
        self.changed(None);
    }

    /// Asks something of the workbook's pivot tables, or changes one: JSON both ways (see `pivot::ask`).
    /// Empty while the code that answers hasn't loaded.
    pub fn pivot(&mut self, host: &mut dyn Measurer, ask: &str) -> String {
        ask_pivots(self, host, ask)
    }

    /// How the cells of `range` look (JSON), for [`SheetsView::paint_format`]. `exact`: just those
    /// cells, also where they're all of a column or a row.
    pub fn copy_format(&mut self, sheet: usize, range: Range, exact: bool) -> Option<String> {
        read_look(self, sheet, range, exact)
    }

    /// Makes the cells of `at` look as copied, as one change. One cell's look goes on all of them, and
    /// a block's as a paste puts a block: once from the first cell, or over and over in a selection
    /// that's a whole number of blocks. Rows a filter hides stay as they are.
    /// `exact`: a block repeats to the end of `at`, also past the cells in use of a whole column.
    pub fn paint_format(&mut self, sheet: usize, at: Range, look: &str, exact: bool) -> bool {
        give_look(self, sheet, at, look, exact)
    }
}

fn paint(
    doc: &Document,
    ctx: &mut Ctx,
    drawn: &mut Graphics,
    labels: &mut Labels,
    sheet: usize,
    picture: &SheetPicture,
    (w, h): (f64, f64),
) -> Option<Vec<Item>> {
    if let Some(own) = picture.xml.get().filter(|own| own.local != "graphicFrame") {
        let mut el = as_slide_shape(own.clone(), ns::XDR);
        slicers::draw_in(doc, ctx, labels, sheet, &mut el);
        return placed(doc, ctx, drawn, "", el, (w, h));
    }
    let source = picture.source.as_ref()?;
    let xml = doc.package.as_ref()?.xml_shared(&source.part).ok()?;
    let el = if source.is_legacy() {
        controls::shape(doc, ctx, sheet, xml.root.elements().nth(source.index as usize)?, (w, h))
    } else {
        let el = drawings::drawn_shape(&xml.root, source)?;
        if drawings::slicer_of(el).is_some() {
            slicers::shape(doc, ctx, labels, sheet, el, (w, h))?
        } else if el.local == "graphicFrame" {
            let data = el.path(ns::A, &["graphic", "graphicData"])?;
            let size = (Emu((w * EMU_PX).round() as i64), Emu((h * EMU_PX).round() as i64));
            return Some(office_slides::view::paint_diagram(doc, ctx, drawn, &source.part, data, size, (w, h)));
        } else {
            let mut el = as_slide_shape(el.clone(), ns::XDR);
            slicers::draw_in(doc, ctx, labels, sheet, &mut el);
            el
        }
    };
    placed(doc, ctx, drawn, &source.part, el, (w, h))
}

/// Draws a shape of the drawing `part` in a box of its own.
fn placed(doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, mut el: Element, (w, h): (f64, f64)) -> Option<Vec<Item>> {
    // Where it is comes from the cells it's anchored to, not from the place saved with it.
    let props = el.child_mut(ns::P, if el.local == "grpSp" { "grpSpPr" } else { "spPr" })?;
    if props.child(ns::A, "xfrm").is_none() {
        props.children.insert(0, Node::Element(Element::new(ns::A, "xfrm")));
    }
    let xfrm = props.child_mut(ns::A, "xfrm")?;
    // The cells are those of the box it takes up on the sheet when that's turned on its side.
    let turned = xfrm.attr("rot").and_then(|r| r.parse::<i64>().ok()).unwrap_or(0).rem_euclid(180 * 60_000);
    let sideways = (45 * 60_000..135 * 60_000).contains(&turned);
    let (own_w, own_h) = if sideways { (h, w) } else { (w, h) };
    let emu = |px: f64| ((px * EMU_PX).round() as i64).to_string();
    xfrm.children.retain(|n| !matches!(n, Node::Element(e) if matches!(e.local.as_str(), "off" | "ext")));
    let off = Element::new(ns::A, "off").with_attr("", "x", emu((w - own_w) / 2.0)).with_attr("", "y", emu((h - own_h) / 2.0));
    let ext = Element::new(ns::A, "ext").with_attr("", "cx", emu(own_w)).with_attr("", "cy", emu(own_h));
    xfrm.children.splice(0..0, [Node::Element(off), Node::Element(ext)]);
    office_slides::view::paint_drawing(doc, ctx, drawn, part, &el)
}
