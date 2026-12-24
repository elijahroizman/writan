//! Drawing that only sheets with text boxes, shapes or controls need (see
//! [`office_engine::on_demand`]). It's PowerPoint's, which is as big as the rest of Excel's module.

use office_core::formats::diagram::as_slide_shape;
use office_core::formats::xlsx::drawings;
use office_core::model::{Document, SheetPicture};
use office_core::xml::{ns, Element, Node};
use office_engine::display::Item;
use office_engine::on_demand;
use office_engine::para::Ctx;
use office_slides::view::Graphics;

pub use office_engine::on_demand::{arrived, is_here, wanted};

use super::controls;

/// EMUs in a pixel at 96 dpi.
const EMU_PX: f64 = 9525.0;

on_demand! {
    /// What `picture` on sheet `sheet` shows, in a box `size` pixels big.
    fn shape(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, sheet: usize, picture: &SheetPicture, size: (f64, f64)
    ) -> Vec<Item>, else Vec::new();
    {
        paint(doc, ctx, drawn, sheet, picture, size).unwrap_or_default()
    }
}

fn paint(
    doc: &Document,
    ctx: &mut Ctx,
    drawn: &mut Graphics,
    sheet: usize,
    picture: &SheetPicture,
    (w, h): (f64, f64),
) -> Option<Vec<Item>> {
    let source = picture.source.as_ref()?;
    let xml = doc.package.as_ref()?.xml_shared(&source.part).ok()?;
    let mut el = if source.is_legacy() {
        controls::shape(doc, ctx, sheet, xml.root.elements().nth(source.index as usize)?, (w, h))
    } else {
        let mut el = drawings::drawn_shape(&xml.root, source)?.clone();
        without_charts(&mut el);
        as_slide_shape(el, ns::XDR)
    };
    // Where it is comes from the cells it's anchored to, not from the place saved with it.
    let holder = match el.local.as_str() {
        "graphicFrame" => &mut el,
        "grpSp" => el.child_mut(ns::P, "grpSpPr")?,
        _ => el.child_mut(ns::P, "spPr")?,
    };
    let space = if holder.local == "graphicFrame" { ns::P } else { ns::A };
    if holder.child(space, "xfrm").is_none() {
        let at = usize::from(holder.local == "graphicFrame");
        holder.children.insert(at.min(holder.children.len()), Node::Element(Element::new(space, "xfrm")));
    }
    let xfrm = holder.child_mut(space, "xfrm")?;
    // The cells are those of the box it takes up on the sheet when that's turned on its side.
    let turned = xfrm.attr("rot").and_then(|r| r.parse::<i64>().ok()).unwrap_or(0).rem_euclid(180 * 60_000);
    let sideways = (45 * 60_000..135 * 60_000).contains(&turned);
    let (own_w, own_h) = if sideways { (h, w) } else { (w, h) };
    let emu = |px: f64| ((px * EMU_PX).round() as i64).to_string();
    xfrm.children.retain(|n| !matches!(n, Node::Element(e) if matches!(e.local.as_str(), "off" | "ext")));
    let off = Element::new(ns::A, "off").with_attr("", "x", emu((w - own_w) / 2.0)).with_attr("", "y", emu((h - own_h) / 2.0));
    let ext = Element::new(ns::A, "ext").with_attr("", "cx", emu(own_w)).with_attr("", "cy", emu(own_h));
    xfrm.children.splice(0..0, [Node::Element(off), Node::Element(ext)]);
    office_slides::view::paint_drawing(doc, ctx, drawn, &source.part, &el)
}

/// A chart in a group is drawn by itself, from the cells.
fn without_charts(el: &mut Element) {
    if el.is(ns::XDR, "grpSp") {
        el.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::XDR, "graphicFrame") && e.descendant(ns::C, "chart").is_some()));
        el.elements_mut().for_each(without_charts);
    }
}
