//! Hiding rows and columns by hand, and showing them again.
//!
//! A hidden row looks the same in the file whether someone or a filter hid it. As in Excel, one in a
//! filter's rows counts as the filter's, so showing rows leaves those to the filter.
//!
//! Hiding down to the end of the sheet hides every row the file doesn't mention too (`zeroHeight`), as Excel
//! does. A row that shows then has to be in the file, with a height if it has nothing else to say.

use std::ops::RangeInclusive;

use office_core::model::{Origin, Sheet};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};

use super::commands::put_rows;
use super::{lines, CStep, SheetsView};
use crate::widths::CharWidth;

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

/// Whether the rows a sheet's file doesn't mention are hidden.
pub(super) fn rest_hidden(s: &Sheet) -> bool {
    let format = s.origin.get().and_then(|o| o.child(ns::X, "sheetFormatPr"));
    format.and_then(|f| f.attr("zeroHeight")).and_then(parse_bool) == Some(true)
}

/// Whether a row doesn't show, whatever hides it.
pub(super) fn row_hidden(s: &Sheet, row: u32) -> bool {
    let at = s.rows.binary_search_by_key(&row, |r| r.index);
    at.map_or_else(|_| rest_hidden(s), |i| s.rows[i].origin.get().is_some_and(|o| is_hidden(o, &SIZE_OF_ROW)))
}

pub(super) fn column_hidden(s: &Sheet, col: u32) -> bool {
    let cols = s.origin.get().and_then(|o| o.child(ns::X, "cols"));
    let n = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok());
    let on = |c: &&Element| n(c, "min").zip(n(c, "max")).is_some_and(|(a, b)| (a..=b).contains(&(col + 1)));
    cols.into_iter().flat_map(|cols| cols.children_named(ns::X, "col")).filter(on).any(|c| is_hidden(c, &SIZE_OF_COLUMN))
}

/// The usual height of a sheet's rows, as its markup says it.
fn usual_height(s: &Sheet) -> String {
    let format = s.origin.get().and_then(|o| o.child(ns::X, "sheetFormatPr"));
    format.and_then(|f| f.attr("defaultRowHeight")).unwrap_or("15").to_string()
}

/// Whether a row's markup says no more than where it is. Sending it can leave namespaces behind.
pub(super) fn says_nothing(row: &Element) -> bool {
    row.attrs.iter().all(|a| a.is_ns_decl() || a.ns.is_none() && matches!(a.local.as_str(), "r" | "spans")) && row.children.is_empty()
}

/// Shows `n` rows just put in at `at` of a sheet that hides what its file doesn't mention, if those beside them show.
pub(super) fn show_new(s: &mut Sheet, at: u32, n: i64) {
    if n <= 0 || !rest_hidden(s) {
        return;
    }
    let below = u32::try_from(i64::from(at) + n).unwrap_or(u32::MAX);
    let beside = at.checked_sub(1).unwrap_or(below);
    let shows = s
        .rows
        .binary_search_by_key(&beside, |r| r.index)
        .is_ok_and(|i| !s.rows[i].origin.get().is_some_and(|o| is_hidden(o, &SIZE_OF_ROW)));
    if !shows {
        return;
    }
    let usual = usual_height(s);
    let row = |row: u32| {
        let mut el = s.rows.binary_search_by_key(&row, |r| r.index).ok().and_then(|i| s.rows[i].origin.get().cloned());
        let el = el.get_or_insert_with(|| Element::new(ns::X, "row"));
        el.set_attr("", "ht", usual.clone());
        (row, None, Some(Origin::new(el.clone())))
    };
    let new: Vec<_> = (at..below).map(row).collect();
    put_rows(s, &new, false);
}

impl SheetsView {
    /// Hides rows or columns, or shows those hidden among them. With none hidden there, the ones hidden
    /// right beside them show: that's how to get at the first row or column.
    pub fn hide_lines(&mut self, sheet: usize, rows: bool, lines: RangeInclusive<u32>, hide: bool) -> Result<(), String> {
        super::on_demand::hide_lines(self, sheet, rows, lines, hide)
    }

    pub(super) fn hide_lines_inner(&mut self, sheet: usize, rows: bool, lines: RangeInclusive<u32>, hide: bool) -> Result<(), String> {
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
        // The sheet goes on after the last one shown here.
        let to_end = to + 1 == count;
        let before = self.sel;
        let steps = match (rows, to_end) {
            (true, _) => self.hide_rows_by_hand(sheet, from..=to, to_end, hide),
            (false, true) => self.hide_columns(sheet, from, crate::MAX_COLS - 1, hide),
            (false, false) => self.hide_columns(sheet, from, to, hide),
        };
        if !steps.is_empty() {
            self.changed(Some(sheet));
            self.record(steps, before);
        }
        Ok(())
    }

    fn hide_rows_by_hand(&mut self, sheet: usize, rows: RangeInclusive<u32>, to_end: bool, hide: bool) -> Vec<CStep> {
        let filtered = if hide { Default::default() } else { self.left_out(sheet, rows.clone()) };
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        let (rest, usual, first) = (rest_hidden(s), usual_height(s), *rows.start());
        let there: Vec<u32> = s.rows.iter().map(|r| r.index).filter(|r| rows.contains(r) && !filtered.contains(r)).collect();
        match (hide, to_end) {
            (true, true) if !rest => {
                // Those above have to be in the file to show.
                let mut steps = self.edit_rows(sheet, (0..first).chain(there), |row, el| {
                    if row >= first {
                        set_hidden(el, &SIZE_OF_ROW, true);
                    } else if says_nothing(el) {
                        el.set_attr("", "ht", usual.clone());
                    }
                });
                steps.push(self.hide_rest(sheet, true));
                steps
            }
            (false, true) if rest => {
                let mut steps = vec![self.hide_rest(sheet, false)];
                // Those above that the file didn't mention were hidden, and still are.
                let all: Vec<u32> = self.sheets()[sheet].rows.iter().map(|r| r.index).collect();
                let rows = (0..first).chain(there.into_iter().filter(|r| *r >= first));
                steps.extend(self.edit_rows(sheet, rows, |row, el| {
                    if row >= first {
                        set_hidden(el, &SIZE_OF_ROW, false);
                    } else if all.binary_search(&row).is_err() {
                        set_hidden(el, &SIZE_OF_ROW, true);
                    }
                    // Nor does one need its height to show any more.
                    if el.attr("ht") == Some(&*usual) && el.attr("customHeight").is_none() {
                        el.remove_attr("", "ht");
                    }
                }));
                steps
            }
            (true, _) if rest => self.edit_rows(sheet, there.into_iter(), |_, el| set_hidden(el, &SIZE_OF_ROW, true)),
            (true, _) => self.edit_rows(sheet, rows, |_, el| set_hidden(el, &SIZE_OF_ROW, true)),
            (false, _) if rest => self.edit_rows(sheet, rows.filter(|r| !filtered.contains(r)), |_, el| {
                set_hidden(el, &SIZE_OF_ROW, false);
                if says_nothing(el) {
                    el.set_attr("", "ht", usual.clone());
                }
            }),
            (false, _) => self.edit_rows(sheet, there.into_iter(), |_, el| set_hidden(el, &SIZE_OF_ROW, false)),
        }
    }

    /// Hides the rows a sheet's file doesn't mention, or shows them, as a step already done.
    fn hide_rest(&mut self, sheet: usize, hide: bool) -> CStep {
        let s = &mut self.sheets_mut()[sheet];
        let (before_origin, size) = (s.origin.clone(), s.size);
        let mut root = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
        // Excel asks for the height.
        let new = || Element::new(ns::X, "sheetFormatPr").with_attr("", "defaultRowHeight", "15");
        let mut format = root.child(ns::X, "sheetFormatPr").cloned().unwrap_or_else(new);
        if hide {
            format.set_attr("", "zeroHeight", "1");
        } else {
            format.remove_attr("", "zeroHeight");
        }
        root.place(format, crate::rules::WORKSHEET);
        s.origin = Origin::new(root);
        CStep::SheetMeta { sheet, before_origin, after_origin: s.origin.clone(), before_size: size, after_size: size }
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
        let (rest, usual) = (rest_hidden(s), usual_height(s));
        // Many rows end up saying the same, and share it.
        let mut last: Option<Origin> = None;
        let change = |row: u32| {
            let at = s.rows.binary_search_by_key(&row, |r| r.index).ok();
            let before = at.map(|i| s.rows[i].origin.clone());
            let old = before.as_ref().and_then(Origin::get);
            let mut el = old.cloned().unwrap_or_else(|| Element::new(ns::X, "row"));
            edit(row, &mut el);
            if rest && at.is_none() && !says_nothing(&el) && el.attr("ht").is_none() {
                el.set_attr("", "hidden", "1");
            } else if rest && at.is_some() && says_nothing(&el) {
                el.set_attr("", "ht", usual.clone());
            }
            let bare = says_nothing(&el);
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

    /// The rows that show, of the first 300.
    fn shown(v: &mut SheetsView) -> Vec<u32> {
        let g = v.grid(0);
        (0..g.rows.min(300)).filter(|&r| g.height(r) > 0.0).collect()
    }

    fn reopened(v: &mut SheetsView) -> SheetsView {
        SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap()
    }

    #[test]
    fn hiding_to_the_end_hides_every_row_after() {
        let mut v = book();
        v.set_row_height(0, 11, Some(40.0));
        let before = saved(&mut v);
        let end = v.grid(0).rows - 1;
        v.hide_lines(0, true, 13..=end, true).unwrap();
        let xml = saved(&mut v);
        assert!(xml.contains(r#"zeroHeight="1""#) && !xml.contains(r#"r="14""#), "{xml}");
        let first: Vec<u32> = (0..13).collect();
        assert_eq!(shown(&mut v), first);
        let mut v = reopened(&mut v);
        assert_eq!((shown(&mut v), v.grid(0).height(11), v.grid(0).height(12)), (first, 40.0, 20.0));
        // A row stays once it's emptied, and new ones show like those beside them.
        v.clear(0, office_core::model::Range::parse("A3").unwrap());
        v.shift_rows(0, 5, 2);
        assert_eq!(shown(&mut v), (0..15).collect::<Vec<_>>());
        v.undo();
        v.undo();
        // One after them stays hidden when something's written in it.
        v.set_input(0, office_core::model::CellRef::new(30, 0), "x");
        assert_eq!(shown(&mut v), (0..13).collect::<Vec<_>>());
        v.undo();
        assert!(!saved(&mut v).contains(r#"r="31""#));
        // One among them hides and shows, and so does one after them.
        v.hide_lines(0, true, 11..=12, true).unwrap();
        assert_eq!(shown(&mut v), (0..11).collect::<Vec<_>>());
        v.hide_lines(0, true, 12..=14, false).unwrap();
        assert_eq!(shown(&mut v), (0..11).chain(12..15).collect::<Vec<_>>());
        // From beside them, all the rest show, and those hidden above don't.
        v.hide_lines(0, true, 14..=14, false).unwrap();
        let g = v.grid(0);
        assert_eq!((g.height(11), g.height(15), g.height(g.rows - 1)), (0.0, 20.0, 20.0));
        assert!(!saved(&mut v).contains("zeroHeight"));
        for _ in 0..3 {
            v.undo();
        }
        v.hide_lines(0, true, 0..=end, false).unwrap();
        assert_eq!(saved(&mut v).matches("<row ").count(), before.matches("<row ").count());
    }

    #[test]
    fn hiding_the_last_column_hides_every_one_after() {
        let mut v = book();
        let before = saved(&mut v);
        let end = v.grid(0).cols - 1;
        v.hide_lines(0, false, 3..=end, true).unwrap();
        assert!(saved(&mut v).contains(r#"max="16384""#));
        let mut again = reopened(&mut v);
        assert_eq!((again.grid(0).cols, again.grid(0).width(3), again.grid(0).width(end)), (end + 1, 0.0, 0.0));
        v.hide_lines(0, false, 2..=2, false).unwrap();
        assert_eq!(saved(&mut v), before);
    }

    #[test]
    fn a_great_many_rows_hide_and_group() {
        let mut v = book();
        v.set_sheet_size(0, crate::MAX_ROWS, 26);
        let before = v.grid(0).clone().heights;
        v.hide_lines(0, true, 20..=900_000, true).unwrap();
        assert_eq!((v.grid(0).height(900_000), v.grid(0).height(900_001)), (0.0, 20.0));
        v.undo();
        v.group_lines(0, true, 20..=900_000, true).unwrap();
        v.fold_group(0, true, 1, 20, true).unwrap();
        assert_eq!((v.grid(0).height(20), v.grid(0).row_groups.len()), (0.0, 1));
        v.undo();
        v.undo();
        assert_eq!(v.grid(0).heights, before);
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
