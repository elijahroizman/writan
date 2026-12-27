//! Hiding rows and columns by hand, and showing them again.
//!
//! A hidden row looks the same in the file whether someone or a filter hid it. As in Excel, one in a
//! filter's rows counts as the filter's, so showing rows leaves those to the filter.

use std::ops::RangeInclusive;

use office_core::model::Origin;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};

use super::commands::put_rows;
use super::{lines, CStep, SheetsView};
use crate::widths::CharWidth;

/// The most rows hidden or grouped at once: each says so on its own in the file.
pub(super) const MAX_ROWS_AT_ONCE: u32 = 100_000;

/// What a row's and a column's markup call its size, and that it's one someone gave it.
pub(super) const SIZE_OF_ROW: (&str, &str) = ("ht", "customHeight");
pub(super) const SIZE_OF_COLUMN: (&str, &str) = ("width", "customWidth");

fn sized_to_nothing(el: &Element, size: &str) -> bool {
    el.attr(size).and_then(|v| v.parse::<f64>().ok()) == Some(0.0)
}

/// Hides a row or column in its markup, or shows it. One can also be hidden by being given no size.
pub(super) fn set_hidden(el: &mut Element, (size, own_size): &(&str, &str), hide: bool) {
    if hide {
        el.set_attr("", "hidden", "1");
        return;
    }
    el.remove_attr("", "hidden");
    if sized_to_nothing(el, size) {
        el.remove_attr("", size);
        el.remove_attr("", own_size);
    }
}

pub(super) fn is_hidden(el: &Element, (size, _): &(&str, &str)) -> bool {
    el.attr("hidden").and_then(parse_bool) == Some(true) || sized_to_nothing(el, size)
}

impl SheetsView {
    /// Hides rows or columns, or shows those hidden among them. With none hidden there, the ones hidden
    /// right beside them show: that's how to get at the first row or column.
    pub fn hide_lines(&mut self, sheet: usize, rows: bool, lines: RangeInclusive<u32>, hide: bool) -> Result<(), String> {
        self.editable_rules()?;
        if self.sheets().get(sheet).is_none() {
            return Err("That sheet is gone".into());
        }
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let count = if rows { grid.rows } else { grid.cols };
        let (mut from, mut to) = (*lines.start(), (*lines.end()).min(count.saturating_sub(1)));
        if from > to {
            return Ok(());
        }
        if !hide {
            // What a filter leaves out is the filter's to show.
            let filtered = if rows { self.left_out(sheet, 0..=count.saturating_sub(1)) } else { Default::default() };
            let gone = |i: u32| if rows { grid.height(i) <= 0.0 && !filtered.contains(&i) } else { grid.width(i) <= 0.0 };
            if !(from..=to).any(gone) {
                from = (0..from).rev().take_while(|&i| gone(i)).last().unwrap_or(from);
                to = (to + 1..count).take_while(|&i| gone(i)).last().unwrap_or(to);
            }
        }
        let before = self.sel;
        let steps = if rows { self.hide_rows_by_hand(sheet, from..=to, hide)? } else { self.hide_columns(sheet, from, to, hide) };
        if !steps.is_empty() {
            self.changed(Some(sheet));
            self.record(steps, before);
        }
        Ok(())
    }

    fn hide_rows_by_hand(&mut self, sheet: usize, rows: RangeInclusive<u32>, hide: bool) -> Result<Vec<CStep>, String> {
        if hide && rows.end() - rows.start() >= MAX_ROWS_AT_ONCE {
            return Err("Hide up to 100,000 rows at a time.".into());
        }
        let filtered = if hide { Default::default() } else { self.left_out(sheet, rows.clone()) };
        let Some(s) = self.sheets().get(sheet) else { return Ok(Vec::new()) };
        let shows = |r: &office_core::model::SheetRow| !r.origin.get().is_some_and(|o| is_hidden(o, &SIZE_OF_ROW));
        let which: Vec<u32> = if hide {
            let hidden: std::collections::HashSet<u32> = s.rows.iter().filter(|r| !shows(r)).map(|r| r.index).collect();
            rows.filter(|r| !hidden.contains(r)).collect()
        } else {
            let found = s.rows.iter().filter(|r| rows.contains(&r.index) && !shows(r) && !filtered.contains(&r.index));
            found.map(|r| r.index).collect()
        };
        Ok(self.edit_rows(sheet, which.into_iter(), |_, el| set_hidden(el, &SIZE_OF_ROW, hide)))
    }

    /// Changes the markup of `rows`, from the top, through `edit`, as a step already done: none when it leaves
    /// them all alone.
    pub(super) fn edit_rows(
        &mut self,
        sheet: usize,
        rows: impl Iterator<Item = u32>,
        mut edit: impl FnMut(u32, &mut Element),
    ) -> Vec<CStep> {
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        // Many rows end up saying the same, and share it.
        let mut last: Option<Origin> = None;
        let change = |row: u32| {
            let at = s.rows.binary_search_by_key(&row, |r| r.index).ok();
            let before = at.map(|i| s.rows[i].origin.clone());
            let old = before.as_ref().and_then(Origin::get);
            let mut el = old.cloned().unwrap_or_else(|| Element::new(ns::X, "row"));
            edit(row, &mut el);
            let bare = el.attrs.iter().all(|a| matches!(a.local.as_str(), "r" | "spans")) && el.children.is_empty();
            if old.map_or(bare, |old| *old == el) {
                return None;
            }
            // A row that says nothing and holds nothing isn't there.
            let after = if bare {
                at.is_some_and(|i| !s.rows[i].cells.is_empty()).then(Origin::default)
            } else {
                // Where it is says that already.
                el.remove_attr("", "r");
                if last.as_ref().and_then(Origin::get) != Some(&el) {
                    last = Some(Origin::new(el));
                }
                last.clone()
            };
            Some((row, before, after))
        };
        let changes: Vec<_> = rows.filter_map(change).collect();
        if changes.is_empty() {
            return Vec::new();
        }
        put_rows(&mut self.sheets_mut()[sheet], &changes, false);
        vec![CStep::Rows { sheet, rows: changes }]
    }

    fn hide_columns(&mut self, sheet: usize, from: u32, to: u32, hide: bool) -> Vec<CStep> {
        let unit = CharWidth::of(&self.doc);
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        let (before_origin, size) = (s.origin.clone(), s.size);
        let old = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
        let mut root = old.clone();
        let usual = office_core::model::format_number(lines::default_chars(Some(&root), unit));
        lines::edit_columns(&mut root, unit, from, to, |c| {
            set_hidden(c, &SIZE_OF_COLUMN, hide);
            // Excel asks for a width.
            if c.attr("width").is_none() {
                c.set_attr("", "width", usual.clone());
            }
        });
        if old == root {
            return Vec::new();
        }
        let after_origin = Origin::new(root);
        self.sheets_mut()[sheet].origin = after_origin.clone();
        vec![CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size }]
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind};

    use super::*;

    fn book() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        for row in 0..10 {
            v.set_input(0, CellRef::new(row, 0), &(row + 1).to_string());
        }
        v
    }

    fn hidden(v: &mut SheetsView) -> (Vec<u32>, Vec<u32>) {
        let g = v.grid(0);
        let none = |l: &[(u32, f64)]| l.iter().filter(|h| h.1 == 0.0).map(|h| h.0).collect();
        (none(&g.heights), none(&g.widths))
    }

    fn saved(v: &mut SheetsView) -> String {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap()
    }

    #[test]
    fn rows_and_columns_hide_show_and_undo_in_one_step() {
        let mut v = book();
        v.set_column_width(0, 2, Some(200.0));
        let before = saved(&mut v);
        v.hide_lines(0, true, 2..=4, true).unwrap();
        v.hide_lines(0, false, 1..=2, true).unwrap();
        assert_eq!(hidden(&mut v), (vec![2, 3, 4], vec![1, 2]));
        let xml = saved(&mut v);
        assert_eq!(xml.matches(r#"hidden="1""#).count(), 5, "{xml}");
        assert_eq!(hidden(&mut SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap()), (vec![2, 3, 4], vec![1, 2]));
        v.undo();
        v.undo();
        assert_eq!(saved(&mut v), before);
        v.redo();
        v.redo();
        // Showing brings back the sizes they had, and leaves nothing behind, after a trip through a file too.
        v.hide_lines(0, true, 14..=15, true).unwrap();
        let mut v = SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap();
        v.hide_lines(0, true, 0..=20, false).unwrap();
        v.hide_lines(0, false, 0..=9, false).unwrap();
        assert_eq!((hidden(&mut v), v.grid(0).width(2)), ((vec![], vec![]), 200.0));
        assert_eq!(saved(&mut v), before);
    }

    #[test]
    fn the_first_ones_show_from_beside_them() {
        let mut v = book();
        v.hide_lines(0, true, 0..=1, true).unwrap();
        v.hide_lines(0, false, 0..=0, true).unwrap();
        v.hide_lines(0, true, 2..=2, false).unwrap();
        v.hide_lines(0, false, 1..=1, false).unwrap();
        assert_eq!(hidden(&mut v), (vec![], vec![]));
        // One dragged to nothing in Excel is hidden too.
        v.set_row_height(0, 3, Some(0.0));
        v.set_column_width(0, 3, Some(0.0));
        v.hide_lines(0, true, 3..=3, false).unwrap();
        v.hide_lines(0, false, 3..=3, false).unwrap();
        assert_eq!(hidden(&mut v), (vec![], vec![]));
    }

    #[test]
    fn hidden_rows_stay_out_of_what_counts_only_shown_ones() {
        let mut v = book();
        v.set_input(0, CellRef::new(0, 2), "=SUBTOTAL(109,A1:A10)");
        let total = |v: &SheetsView| v.sheets()[0].value(CellRef::new(0, 2)).display().to_string();
        assert_eq!(total(&v), "55");
        v.hide_lines(0, true, 8..=9, true).unwrap();
        assert_eq!(total(&v), "36");
        v.undo();
        assert_eq!(total(&v), "55");
    }

    #[test]
    fn a_filter_keeps_its_rows_hidden() {
        let mut v = book();
        let range = office_core::model::Range::parse("A1:A10").unwrap();
        v.toggle_filter(0, range).unwrap();
        v.set_filter(0, CellRef::new(0, 0), &["3".to_string()], None).unwrap();
        v.hide_lines(0, true, 12..=12, true).unwrap();
        // Beside it, past a row that's the filter's.
        v.hide_lines(0, true, 2..=11, false).unwrap();
        assert_eq!(hidden(&mut v).0, [2]);
        // One hidden by hand among those it leaves in shows again.
        v.hide_lines(0, true, 4..=5, true).unwrap();
        v.hide_lines(0, true, 1..=8, false).unwrap();
        assert_eq!(hidden(&mut v).0, [2]);
    }

    #[test]
    fn widths_and_hidden_columns_move_with_their_columns() {
        let mut v = book();
        v.set_column_width(0, 1, Some(120.0));
        v.hide_lines(0, false, 3..=5, true).unwrap();
        // One put in among hidden ones shows, and one between two alike is as wide as they are.
        v.shift_cols(0, 4, 1);
        assert_eq!(hidden(&mut v).1, [3, 5, 6]);
        v.undo();
        // So does one put in between two dragged shut.
        v.set_column_width(0, 7, Some(0.0));
        v.set_column_width(0, 8, Some(0.0));
        v.shift_cols(0, 8, 1);
        assert_eq!(hidden(&mut v).1, [3, 4, 5, 7, 9]);
        for _ in 0..3 {
            v.undo();
        }
        v.set_column_width(0, 2, Some(120.0));
        v.shift_cols(0, 2, 1);
        assert_eq!((1..4).map(|c| v.grid(0).width(c)).collect::<Vec<_>>(), [120.0; 3]);
        v.undo();
        v.undo();
        v.shift_cols(0, 0, 2);
        assert_eq!((v.grid(0).width(3), hidden(&mut v).1), (120.0, vec![5, 6, 7]));
        v.shift_cols(0, 3, -3);
        assert_eq!(hidden(&mut v).1, [3, 4], "the width and one of the hidden ones went");
        v.undo();
        v.undo();
        assert_eq!((v.grid(0).width(1), hidden(&mut v).1), (120.0, vec![3, 4, 5]));
    }
}
