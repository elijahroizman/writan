//! The sheet's own lines between cells.

use std::collections::HashMap;
use std::ops::Range as Span;

use office_core::model::Range;
use office_engine::display::{r, Item};

use super::Grid;

const COLOR: &str = "#e1e1e1";

/// Where a line is broken off, from and to.
type Gaps = HashMap<u32, Vec<(f64, f64)>>;

/// Draws the lines of `rows` and `cols`, except where they'd run through one of `merges`.
pub(super) fn paint(grid: &Grid, merges: &[&Range], rows: Span<u32>, cols: Span<u32>, items: &mut Vec<Item>) {
    let (top, bottom) = (grid.y(rows.start), grid.y(rows.end));
    let (left, right) = grid.across(cols.start, cols.end);
    let (mut upright, mut level) = (Gaps::new(), Gaps::new());
    for m in
        merges.iter().filter(|m| m.start.row < rows.end && m.end.row >= rows.start && m.start.col < cols.end && m.end.col >= cols.start)
    {
        let gap = (grid.y(m.start.row), grid.y(m.end.row + 1));
        for c in (m.start.col + 1).max(cols.start)..=m.end.col.min(cols.end) {
            upright.entry(c).or_default().push(gap);
        }
        let gap = grid.across(m.start.col, m.end.col + 1);
        for row in (m.start.row + 1).max(rows.start)..=m.end.row.min(rows.end) {
            level.entry(row).or_default().push(gap);
        }
    }
    let mut line = |(x1, y1): (f64, f64), (x2, y2): (f64, f64)| {
        items.push(Item::Line { x1: r(x1), y1: r(y1), x2: r(x2), y2: r(y2), color: COLOR.into(), w: 1.0, dash: "solid" });
    };
    for c in cols.start..=cols.end {
        let x = grid.across(c, c).0;
        pieces(upright.get_mut(&c), (top, bottom), |a, b| line((x, a), (x, b)));
    }
    for row in rows.start..=rows.end {
        // Rows a filter hides would each draw the same line again.
        if row > rows.start && row < rows.end && grid.height(row) <= 0.0 {
            continue;
        }
        let y = grid.y(row);
        pieces(level.get_mut(&row), (left, right), |a, b| line((a, y), (b, y)));
    }
}

/// What's left of a line between its gaps.
fn pieces(gaps: Option<&mut Vec<(f64, f64)>>, (from, to): (f64, f64), mut draw: impl FnMut(f64, f64)) {
    let Some(gaps) = gaps else { return draw(from, to) };
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut at = from;
    for &(a, b) in gaps.iter() {
        if a > at {
            draw(at, a.min(to));
        }
        at = at.max(b);
    }
    if at < to {
        draw(at, to);
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::CellRef;
    use office_engine::measure::FixedMeasurer;

    use super::super::*;
    use super::COLOR;

    type Line = (f64, f64, f64, f64);

    fn lines(v: &mut SheetsView) -> Vec<Line> {
        let items = v.paint(&mut FixedMeasurer::default(), 0, 0, 5, 0, 4).items;
        let line = |i: &Item| match i {
            Item::Line { x1, y1, x2, y2, color, .. } if color == COLOR => Some((*x1, *y1, *x2, *y2)),
            _ => None,
        };
        items.iter().filter_map(line).collect()
    }

    #[test]
    fn no_gridline_runs_through_a_merged_cell() {
        let mut v = SheetsView::blank(Kind::Sheets);
        let whole = lines(&mut v);
        assert_eq!(whole.len(), 5 + 6);
        // B2:C4, in columns 64 wide and rows 20 high, and one that starts outside what's drawn.
        v.toggle_merge(0, Range::parse("B2:C4").unwrap());
        v.toggle_merge(0, Range::parse("D5:F8").unwrap());
        for rtl in [false, true] {
            if rtl {
                super::super::shape_tests::mirror(&mut v);
            }
            let grid = v.grid(0).clone();
            assert_eq!(grid.rtl, rtl);
            let inside = |(x1, y1, x2, y2): &Line| {
                let boxes = [(1, 3, 1, 4), (3, 6, 4, 8)].map(|(c0, c1, r0, r1)| (grid.across(c0, c1), (grid.y(r0), grid.y(r1))));
                boxes
                    .iter()
                    .any(|((l, r), (t, b))| x1.max(*l) < x2.min(*r) && y1 > t && y1 < b || y1.max(*t) < y2.min(*b) && x1 > l && x1 < r)
            };
            let drawn = lines(&mut v);
            assert!(!drawn.iter().any(inside), "{drawn:?}");
            // The rest is still there: one line down and two across are gone from the first, and from
            // the other the ends of the two at the edge of what's drawn.
            let long = |lines: &[Line]| lines.iter().map(|(x1, y1, x2, y2)| x2 - x1 + y2 - y1).sum::<f64>();
            assert_eq!(long(&whole) - long(&drawn), 60.0 + 2.0 * 128.0 + 20.0 + 64.0);
        }
        assert_eq!(v.sheets()[0].merges[0].start, CellRef::new(1, 1));
    }
}
