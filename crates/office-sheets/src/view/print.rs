//! Printing a sheet one page at a time, packed straight into bytes for the PDF writer, without
//! a whole-worksheet display list or its JSON in between.
//!
//! Wire format, all little-endian, one record after another:
//! - a gridline: `u32::MAX` then four f64 (`x1, y1, x2, y2`), coordinates rounded like the paint
//!   items the app path draws;
//! - a cell: the style id as a u32, seven f64 (the cell clip's `x, y, w, h`, then the text's
//!   `x, y, w`), the text's byte length as a u32, then its UTF-8 bytes. Only single-line ASCII
//!   cells in plain grid order qualify; anything richer stays on the conversion worker's path.

use std::collections::BTreeSet;

use office_core::model::{Kind, Value};
use office_engine::display::{r, Item};
use office_engine::measure::Measurer;

use super::SheetsView;

impl SheetsView {
    /// Rows `first..end` of a sheet packed for the PDF writer, with the paint styles they use,
    /// or `None` where this sheet or page needs the full export path.
    pub fn print_page(&mut self, host: &mut dyn Measurer, sheet: usize, first: u32, end: u32) -> Option<(Vec<u8>, Vec<u32>)> {
        {
            let s = self.sheets().get(sheet)?;
            if self.kind != Kind::Sheets || !s.merges.is_empty() || !s.charts.is_empty() || !s.pictures.is_empty() {
                return None;
            }
        }
        // The formula scan walks every sheet once; run it only for the first page of the first
        // visible sheet, where the export is decided.
        if first == 0 && self.sheets().iter().position(|s| !s.hidden) == Some(sheet) && !self.can_export_values() {
            return None;
        }
        // Conditional formats can add fills, bars and icons (non-cell items) and expensive
        // expression evaluation; leave those sheets to the full path.
        if !self.cf_cache.contains_key(&sheet) {
            let rules = crate::conditional::Rules::read(&self.doc, sheet, self.now);
            self.cf_cache.insert(sheet, rules);
        }
        if !self.cf_cache[&sheet].is_empty() {
            return None;
        }
        let gridlines = self.show_gridlines(sheet);
        let mut bytes = Vec::new();
        let cols = {
            let g = self.grid(sheet);
            let (rows, cols) = g.content;
            if first >= end || end > rows || cols == 0 || u64::from(end - first) * u64::from(cols) > 16_384 {
                return None;
            }
            // The same lines bucketItemsBySlices keeps on a page: verticals span the whole
            // worksheet, horizontals those within 24px of bleed plus the 1px stroke.
            if gridlines {
                let mut line = |coords: [f64; 4]| {
                    bytes.extend(u32::MAX.to_le_bytes());
                    for v in coords {
                        bytes.extend(r(v).to_le_bytes());
                    }
                };
                for c in 0..=cols {
                    line([g.x(c), 0.0, g.x(c), g.y(rows)]);
                }
                let low = g.y(first) - 25.0;
                let high = g.y(end) + 25.0;
                let n = (rows as usize + 1).min(g.row_y.len());
                let ys = &g.row_y[..n];
                for &y in ys[ys.partition_point(|&y| y < low)..].iter().take_while(|&&y| y <= high) {
                    line([0.0, y, g.x(cols), y]);
                }
            }
            cols
        };
        // Big or rich input text is cheaper to refuse than to lay out: scan only this page's rows.
        {
            let s = self.sheets().get(sheet)?;
            let start = s.rows.partition_point(|row| row.index < first);
            let mut text = 0usize;
            for row in s.rows[start..].iter().take_while(|row| row.index < end) {
                for c in &row.cells {
                    let len = match &c.value {
                        Value::Text(t) => {
                            if !t.is_ascii() {
                                return None;
                            }
                            t.len()
                        }
                        Value::Error(e) => e.len(),
                        Value::Rich(_) => return None,
                        Value::Number(n) if !n.is_finite() => return None,
                        _ => 0,
                    };
                    text = text.saturating_add(len);
                    if text > 1024 * 1024 {
                        return None;
                    }
                }
            }
        }
        let mut used = BTreeSet::new();
        let page = self.paint_inner(host, sheet, first..end, 0..cols, false);
        for item in &page.items {
            let Item::Group { x, y, w, h, rot: 0.0, fh: false, fv: false, clip: true, items, .. } = item else { return None };
            let [Item::Text { x: tx, y: ty, w: tw, s, text, ws: 0.0, rtl: false, link: None }] = items.as_slice() else { return None };
            if !text.is_ascii() || *s == u32::MAX {
                return None;
            }
            used.insert(*s);
            bytes.extend(s.to_le_bytes());
            for v in [x, y, w, h, tx, ty, tw] {
                bytes.extend(v.to_le_bytes());
            }
            bytes.extend(u32::try_from(text.len()).ok()?.to_le_bytes());
            bytes.extend_from_slice(text.as_bytes());
            if bytes.len() > 4 * 1024 * 1024 {
                return None;
            }
        }
        Some((bytes, used.into_iter().collect()))
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind, Range, Value};
    use office_engine::measure::FixedMeasurer;

    use super::super::SheetsView;

    fn book() -> SheetsView {
        let mut view = SheetsView::blank(Kind::Sheets);
        for row in 0..40 {
            view.set_input(0, CellRef::new(row, 0), &format!("row {row}"));
            view.set_input(0, CellRef::new(row, 1), &format!("{}", row * 2));
        }
        view
    }

    #[test]
    fn print_page_packs_lines_and_cells() {
        let mut host = FixedMeasurer::default();
        let mut view = book();
        let revision = view.revision();
        let (first, first_styles) = view.print_page(&mut host, 0, 0, 20).expect("first page");
        let (last, _) = view.print_page(&mut host, 0, 20, 40).expect("last page");
        assert!(first.starts_with(&u32::MAX.to_le_bytes()), "gridline records first");
        assert!(first.windows(6).any(|w| w == b"row 19"));
        assert!(!first.windows(6).any(|w| w == b"row 20"));
        assert!(last.windows(6).any(|w| w == b"row 20"));
        assert!(last.windows(6).any(|w| w == b"row 39"));
        assert!(!last.windows(5).any(|w| w == b"row 0"));
        assert!(!first_styles.is_empty());
        // Printing reads; it neither edits nor marks anything.
        assert_eq!(view.revision(), revision);
        assert!(view.is_dirty());
    }

    #[test]
    fn print_page_refuses_invalid_ranges() {
        let mut host = FixedMeasurer::default();
        let mut view = book();
        assert!(view.print_page(&mut host, 0, 20, 20).is_none(), "empty range");
        assert!(view.print_page(&mut host, 0, 20, 10).is_none(), "backwards range");
        assert!(view.print_page(&mut host, 0, 0, 41).is_none(), "past the content rows");
        assert!(view.print_page(&mut host, 1, 0, 1).is_none(), "no such sheet");
    }

    #[test]
    fn print_page_defers_merges_rich_and_non_ascii() {
        let mut host = FixedMeasurer::default();
        let mut view = book();
        view.sheets_mut()[0].merges.push(Range { start: CellRef::new(0, 0), end: CellRef::new(1, 1) });
        assert!(view.print_page(&mut host, 0, 0, 20).is_none(), "merged cells stay on the full path");

        let mut view = book();
        view.sheets_mut()[0].set(CellRef::new(0, 0), Value::Rich(vec![office_core::model::Run::default()].into()));
        assert!(view.print_page(&mut host, 0, 0, 20).is_none(), "rich text stays on the full path");

        let mut view = book();
        view.sheets_mut()[0].set(CellRef::new(0, 0), Value::Text("h\u{e9}llo".into()));
        assert!(view.print_page(&mut host, 0, 0, 20).is_none(), "non-ASCII text stays on the full path");
    }
}
