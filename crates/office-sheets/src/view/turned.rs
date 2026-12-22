//! Text at an angle in its cell, and letters stacked one above another.

use office_core::model::Run;
use office_engine::display::{self, r, Item, NoObjects, Sink};
use office_engine::flow::{BlockBox, Cache, FlowLayout, Keep, ParaBox};
use office_engine::para::{Align, Ctx, ParaSpec};
use office_engine::pos::Path;

use super::rich;
use crate::Alignment;

/// Excel's `textRotation` for stacked letters.
pub(super) const STACKED: u32 = 255;

/// The angle of a cell's text in degrees, up from level: 90 reads upwards, -90 downwards.
pub(super) fn angle(alignment: &Alignment) -> Option<f64> {
    match alignment.rotation {
        a @ 1..=90 => Some(f64::from(a)),
        a @ 91..=180 => Some(90.0 - f64::from(a)),
        _ => None,
    }
}

/// Each letter on a line of its own.
pub(super) fn stack(text: &str) -> String {
    let letters: Vec<String> = text.chars().filter(|c| *c != '\n').map(String::from).collect();
    letters.join("\n")
}

/// [`stack`] for text with formatting inside it.
pub(super) fn stack_runs(runs: &[Run]) -> Vec<Run> {
    let mut out: Vec<Run> = runs.iter().map(|run| Run { text: stack(&run.text), ..run.clone() }).collect();
    let last = out.iter().rposition(|r| !r.text.is_empty()).unwrap_or(0);
    for run in out.iter_mut().take(last).filter(|r| !r.text.is_empty()) {
        run.text.push('\n');
    }
    out
}

/// How wide a block of text is once turned, and how tall.
pub(super) fn turned_size(angle: f64, w: f64, h: f64) -> (f64, f64) {
    let (sin, cos) = angle.to_radians().sin_cos();
    (w * cos.abs() + h * sin.abs(), w * sin.abs() + h * cos.abs())
}

/// The cell `(x, y, w, h)` with `spec` turned in it. `reach` says how far text can run out of the
/// cell, of the distance it asks for, to the left (`true`) or the right. Also answers whether it
/// shows from side to side.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    ctx: &mut Ctx,
    cache: &mut Cache,
    mut spec: ParaSpec,
    angle: f64,
    alignment: &Alignment,
    align: &str,
    (x, y, w, h): (f64, f64, f64, f64),
    reach: &dyn Fn(f64, bool) -> f64,
) -> (Item, bool) {
    const PAD: f64 = 2.0;
    let upright = angle.abs() > 89.0;
    let vertical = alignment.vertical.as_deref();
    // Lines of text along the cell's height start, end or center where the text goes in it.
    spec.align = match (vertical, upright) {
        (Some("center" | "justify" | "distributed"), true) => Align::Center,
        (Some("top"), true) => [Align::Right, Align::Left][usize::from(angle < 0.0)],
        (_, true) => [Align::Left, Align::Right][usize::from(angle < 0.0)],
        _ if align.starts_with("center") => Align::Center,
        _ => Align::Left,
    };
    spec.line_gap = false;
    // Only text along the height wraps here; Excel wraps text at an angle too, by its own rule.
    let along = if upright && alignment.wrap { (h - 2.0 * PAD).max(1.0) } else { rich::width(ctx, &spec) + 1.0 };
    let spec = std::sync::Arc::new(spec);
    let layout = cache.layout_by_key(ctx, &spec, along);
    let height = layout.height;
    let flow = FlowLayout {
        height,
        floats: Vec::new(),
        may_float: false,
        blocks: vec![BlockBox::Para(ParaBox { path: Path::top(0), spec, layout, keep: Keep::default(), y: 0.0, wrapped: false })],
    };
    let mut items = Vec::new();
    let links = |_: &Path, _: u32| None;
    display::paint_flow(ctx, &flow, 0.0, 0.0, (f64::MIN, f64::MAX), &mut Sink { objects: &mut NoObjects, links: &links, out: &mut items });
    let (bw, bh) = turned_size(angle, along, height);
    let indent = PAD + f64::from(alignment.indent) * 9.0;
    // Slanted text wider than its cell leans out over the next ones from its own.
    let left = match align {
        "center" | "centerContinuous" if upright || bw <= w => (w - bw) / 2.0,
        "right" if upright || bw <= w => w - bw - indent,
        _ if angle < 0.0 && !upright && bw > w => w - bw - PAD,
        _ => indent,
    };
    let top = match vertical {
        Some("top") => PAD,
        Some("center" | "justify" | "distributed") => (h - bh) / 2.0,
        _ => h - bh - PAD,
    };
    let out = |need: f64, to_left: bool| if need > 0.0 && !upright { reach(need, to_left).min(need) } else { 0.0 };
    let clip_x = -out(-left, true);
    let clip_w = w + out(left + bw - w, false) - clip_x;
    let group = |x: f64, y: f64, w: f64, h: f64, rot: f64, clip: bool, items: Vec<Item>| Item::Group {
        x: r(x),
        y: r(y),
        w: r(w),
        h: r(h),
        rot,
        fh: false,
        fv: false,
        clip,
        id: None,
        items,
    };
    let (mid_x, mid_y) = (left - clip_x + bw / 2.0, top + bh / 2.0);
    let turned = group(mid_x - along / 2.0, mid_y - height / 2.0, along, height, -angle, false, items);
    let whole = left >= clip_x - 0.5 && left + bw <= clip_x + clip_w + 0.5;
    (group(x + clip_x, y, clip_w, h, 0.0, true, vec![turned]), whole)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use office_engine::measure::FixedMeasurer;

    #[test]
    fn turned_and_stacked_text() {
        let mut v = SheetsView::blank(Kind::Sheets);
        let set = |v: &mut SheetsView, at: &str, text: &str, rotation: u32| {
            let at = CellRef::parse(at).unwrap();
            v.set_input(0, at, text);
            let mut f = format_of(&v.doc, 0, at);
            f.alignment.rotation = rotation;
            crate::set_format(&mut v.doc, 0, at, &f);
        };
        for (at, text, rotation) in [("A1", "Upwards", 90), ("B1", "Downwards", 180), ("C1", "1234567", 45), ("D1", "ABC", 255)] {
            set(&mut v, at, text, rotation);
        }
        v.set_row_height(0, 0, Some(120.0));
        v.set_column_width(0, 2, Some(40.0));
        let paint = v.paint(&mut FixedMeasurer::default(), 0, 0, 1, 0, 4);
        let cells: Vec<(f64, f64, &Vec<Item>)> = paint
            .items
            .iter()
            .filter_map(|i| if let Item::Group { w, h, clip: true, items, .. } = i { Some((*w, *h, items)) } else { None })
            .collect();
        for (cell, turn) in [(0, -90.0), (1, 90.0), (2, -45.0)] {
            let (w, h, items) = cells[cell];
            let [Item::Group { x, y, w: long, h: tall, rot, items, .. }] = items.as_slice() else { panic!("{items:?}") };
            assert_eq!((*rot, h), (turn, 120.0));
            // The turned box is in the clip.
            let (bw, bh) = super::turned_size(turn, *long, *tall);
            let (cx, cy) = (x + long / 2.0, y + tall / 2.0);
            assert!(cx - bw / 2.0 >= -0.1 && cx + bw / 2.0 <= w + 0.1 && cy - bh / 2.0 >= 0.0 && cy + bh / 2.0 <= h, "{cell}");
            // The number would run into the next cell, so it gives way like any that doesn't fit.
            assert!(cell != 2 || matches!(items.as_slice(), [Item::Text { text, .. }] if text == "###"));
        }
        // It leans out over empty cells, and stops at one with something in it or a merge.
        let clip = |v: &mut SheetsView| {
            let paint = v.paint(&mut FixedMeasurer::default(), 0, 1, 2, 0, 8);
            paint.items.iter().find_map(|i| if let Item::Group { x, w, clip: true, .. } = i { Some((*x, x + w)) } else { None }).unwrap()
        };
        let lean = |rotation: u32| {
            let mut v = SheetsView::blank(Kind::Sheets);
            set(&mut v, "D2", "A long heading at a slant", rotation);
            v.set_row_height(0, 1, Some(300.0));
            v
        };
        for (rotation, beside, merge) in [(45, "E2", "E1:E3"), (135, "C2", "B1:C3")] {
            let mut v = lean(rotation);
            let open = clip(&mut v);
            assert!(open.1 - open.0 > 100.0, "{open:?}");
            v.set_input(0, CellRef::parse(beside).unwrap(), "x");
            // The cell beside it is painted first when it's on the left.
            let paint = v.paint(&mut FixedMeasurer::default(), 0, 1, 2, 0, 8);
            assert!(paint.items.iter().any(|i| matches!(i, Item::Group { x: 192.0, w: 64.0, clip: true, .. })), "{rotation}");
            // One that slants the same way isn't in the way.
            set(&mut v, beside, "x", rotation);
            let paint = v.paint(&mut FixedMeasurer::default(), 0, 1, 2, 0, 8);
            assert!(paint.items.iter().any(|i| matches!(i, Item::Group { x, w, .. } if (*x, x + w) == open)), "{rotation}");
            set(&mut v, beside, "", 0);
            v.toggle_merge(0, Range::parse(merge).unwrap());
            assert_eq!(clip(&mut v), (192.0, 256.0), "{rotation}");
        }
        let mut last = 0.0;
        for (item, letter) in cells[3].2.iter().zip(["A", "B", "C"]) {
            let Item::Text { y, text, .. } = item else { panic!() };
            assert!(text == letter && *y > last);
            last = *y;
        }
    }
}
