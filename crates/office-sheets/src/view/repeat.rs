//! A character that a number format repeats to fill the cell: dots after a label (`@*.`), or the
//! space between a dollar sign and its amount (`$* 0.00`).

use office_core::model::Run;
use office_engine::display::{self, r, Item, NoObjects, Sink};
use office_engine::flow::{BlockBox, Cache, FlowLayout, Keep, ParaBox};
use office_engine::para::{Ctx, ParaSpec, StyleId};
use office_engine::pos::Path;

use super::rich;

/// Between the text and the cell's sides.
const PAD: f64 = 3.0;

/// The cell's text as its number format has it: `fill` is the repeated character and where it goes.
pub(super) struct Filled<'a> {
    pub text: &'a str,
    pub fill: (usize, char),
    pub style: StyleId,
    pub runs: Option<(&'a [Run], &'a [StyleId])>,
}

impl Filled<'_> {
    /// Draws it in the cell `(x, y, w, h)`, `taken` pixels in from its left and right. As in Excel, what's before
    /// the repeats is at the left with them right after it, what's after them is at the right, and the
    /// cell's own alignment doesn't matter. Answers `false`, with nothing drawn, if there's no room
    /// for any.
    pub(super) fn paint(
        &self,
        ctx: &mut Ctx,
        cache: &mut Cache,
        (x, y, w, h): (f64, f64, f64, f64),
        (taken, taken_right): (f64, f64),
        vertical: Option<&str>,
        out: &mut Vec<Item>,
    ) -> bool {
        if self.text.contains('\n') {
            return false;
        }
        let (before, after) = self.text.split_at(self.fill.0);
        let end = w - PAD - taken_right;
        let (mut left_w, after_w) = (self.width(ctx, before), self.width(ctx, after));
        let gap = end - PAD - taken - left_w - after_w;
        if gap <= 0.0 {
            return false;
        }
        let mut left = before.to_string();
        if !self.fill.1.is_whitespace() {
            let one = ctx.text_width(self.style, self.fill.1.encode_utf8(&mut [0; 4]));
            // One with no width of its own can't fill anything.
            let count = if one >= 0.5 { (gap / one) as usize } else { 0 };
            left.extend(std::iter::repeat_n(self.fill.1, count));
            // Added up, as measuring a long row of dots for each cell is slow.
            left_w += one * count as f64;
        }
        let left_shows = !left.trim().is_empty();
        if left_shows {
            let items = self.line(ctx, cache, &left, (taken + PAD, left_w), h, vertical);
            out.push(clip((x, y, w, h), items));
        }
        if !after.trim().is_empty() {
            // The grid tells cells apart by where their boxes start, so this one starts further in.
            let from = if left_shows { end - after_w - gap.min(PAD) } else { 0.0 };
            let items = self.line(ctx, cache, after, (end - after_w - from, after_w), h, vertical);
            out.push(clip((x + from, y, w - from, h), items));
        }
        true
    }

    fn spec(&self, text: &str) -> ParaSpec {
        match self.runs {
            Some((runs, styles)) => rich::para(text, runs, styles, self.style),
            None => ParaSpec::plain(text, self.style),
        }
    }

    fn width(&self, ctx: &mut Ctx, text: &str) -> f64 {
        match self.runs {
            Some(_) => rich::width(ctx, &self.spec(text)),
            None => ctx.text_width(self.style, text),
        }
    }

    /// One line of text, `w` wide and `x` from the left of its box, which is `h` tall.
    fn line(&self, ctx: &mut Ctx, cache: &mut Cache, text: &str, (x, w): (f64, f64), h: f64, vertical: Option<&str>) -> Vec<Item> {
        let top = |height: f64| match vertical {
            Some("top") => 1.0,
            Some("center") => (h - height) / 2.0,
            _ => h - height - 2.0,
        };
        if self.runs.is_none() && text.bytes().all(|b| matches!(b, b' '..=b'~')) {
            let (m, _) = ctx.metrics(self.style);
            let y = r(top(m.ascent + m.descent) + m.ascent);
            return vec![Item::Text { x: r(x), y, w: r(w), s: self.style.0, text: text.into(), ws: 0.0, link: None, rtl: false }];
        }
        let mut spec = self.spec(text);
        spec.line_gap = false;
        let w = rich::width(ctx, &spec);
        let spec = std::sync::Arc::new(spec);
        let layout = cache.layout(ctx, &spec, w + 1.0);
        let height = layout.height;
        let flow = FlowLayout {
            height,
            floats: Vec::new(),
            may_float: false,
            blocks: vec![BlockBox::Para(ParaBox { path: Path::top(0), spec, layout, keep: Keep::default(), y: 0.0, around: None })],
        };
        let mut out = Vec::new();
        let links = |_: &Path, _: u32| None;
        let mut sink = Sink { objects: &mut NoObjects, links: &links, out: &mut out };
        display::paint_flow(ctx, &flow, x, top(height), (f64::MIN, f64::MAX), &mut sink);
        out
    }
}

fn clip((x, y, w, h): (f64, f64, f64, f64), items: Vec<Item>) -> Item {
    Item::Group { x: r(x), y: r(y), w: r(w), h: r(h), rot: 0.0, fh: false, fv: false, clip: true, id: None, items }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use office_core::model::Run;
    use office_engine::measure::FixedMeasurer;

    /// The texts drawn in the first row, each with where it starts and ends.
    fn drawn(v: &mut SheetsView) -> Vec<(String, f64, f64)> {
        let mut out = Vec::new();
        for item in v.paint(&mut FixedMeasurer::default(), 0, 0, 1, 0, 3).items {
            let Item::Group { x: from, w: room, items, .. } = item else { continue };
            for item in items {
                let Item::Text { x, w, text, .. } = item else { panic!("{item:?}") };
                assert!(x >= 0.0 && x + w <= room + 0.1, "{text} is cut");
                out.push((text, from + x, from + x + w));
            }
        }
        out
    }

    fn cell(text: &str, change: impl Fn(&mut CellFormat)) -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        let at = CellRef::new(0, 0);
        v.set_input(0, at, text);
        let mut f = format_of(&v.doc, 0, at);
        change(&mut f);
        crate::set_format(&mut v.doc, 0, at, &f);
        v.changed(Some(0));
        v
    }

    #[test]
    fn repeated_characters_fill_the_cell() {
        let mut dots = 0;
        for width in [100.0, 200.0] {
            let mut v = cell("Rent", |f| f.number_format = "@*.".into());
            v.set_column_width(0, 0, Some(width));
            let width = v.grid(0).width(0);
            let [(text, from, to)] = &drawn(&mut v)[..] else { panic!() };
            assert!(text.starts_with("Rent.") && *from == 3.0 && *to <= width - 3.0 && *to > width - 14.0, "{text} {from} {to}");
            assert!(text.len() > dots, "a wider column has more");
            dots = text.len();
            assert_eq!(crate::display(&v.doc, 0, CellRef::new(0, 0)), "Rent");
        }

        // The sign at the left and the amount at the right, whatever the alignment, ASCII or not.
        for (code, sign) in [("$* 0.00", "$"), ("€* 0.00", "€")] {
            for align in [None, Some("center"), Some("left")] {
                let mut v = cell("5", |f| {
                    f.number_format = code.into();
                    f.alignment.horizontal = align.map(str::to_string);
                });
                let width = v.grid(0).width(0);
                let [(left, from, _), (right, _, to)] = &drawn(&mut v)[..] else { panic!("{code} {align:?}") };
                assert_eq!((left.as_str(), right.as_str(), *from), (sign, "5.00", 3.0));
                assert!((to - (width - 3.0)).abs() < 0.1, "{to} {width}");
            }
        }

        // Formatting inside the cell stays, and the dots after it have the cell's own.
        let mut v = cell("x", |f| f.number_format = "@*.".into());
        let bold = office_core::model::RunProps { bold: Some(true), ..Default::default() };
        let runs = vec![Run { text: "Re".into(), props: bold, ..Default::default() }, Run { text: "nt".into(), ..Default::default() }];
        v.sheets_mut()[0].cell_mut(CellRef::new(0, 0)).value = Value::Rich(runs.into());
        let shown = drawn(&mut v);
        assert_eq!(shown[0].0, "Re");
        assert!(shown[1].0.starts_with("nt.") && shown[1].2 > v.grid(0).width(0) - 14.0, "{shown:?}");

        // Without room for any, the text is as it was before there were repeats.
        let mut v = cell("5", |f| f.number_format = "$* 0.00".into());
        v.set_column_width(0, 0, Some(20.0));
        assert!(drawn(&mut v).iter().all(|(text, ..)| text.bytes().all(|b| b == b'#')));
        let mut v = cell("Longer than its cell is wide", |f| f.number_format = "@*.".into());
        assert_eq!(drawn(&mut v)[0].0, "Longer than its cell is wide");
    }
}
