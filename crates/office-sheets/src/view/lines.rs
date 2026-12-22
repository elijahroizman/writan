//! Whole columns and rows: formatting them (as formats of their own, which new cells in them
//! take, rather than a cell in every row), fitting columns to what they hold, and moving to the
//! edge of the data.

use std::collections::HashSet;

use office_core::model::{CellRef, Kind, Origin, Range, Sheet, SheetCell, Value};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node};
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use serde::Serialize;

use super::commands::{existing_cells, FormatPatch};
use super::{CStep, SheetsView};
use crate::widths::CharWidth;
use crate::{format_of, numfmt, CellFormat};

/// The most cells made where formatted rows and formatted columns cross.
const MAX_CROSSINGS: usize = 200_000;
/// How many of a column's longest texts of each style are measured to fit it.
const FIT_SAMPLE: usize = 100;
/// How many texts with formatting inside them are remembered as measured while fitting columns.
const MAX_SEEN: usize = 10_000;

/// What the status bar says about several selected cells.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stats {
    /// Cells that hold something.
    pub count: usize,
    /// Cells that hold a number.
    pub numbers: usize,
    /// As the first number's format shows them. None with no numbers, or an error among the cells.
    pub sum: Option<String>,
    pub average: Option<String>,
}

/// The formats a sheet's columns have of their own: (first, last, style).
pub(super) fn column_styles(s: &Sheet) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
    let n = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok());
    let cols = s.origin.get().and_then(|o| o.child(ns::X, "cols"));
    cols.into_iter()
        .flat_map(|cols| cols.children_named(ns::X, "col"))
        .filter_map(move |c| Some((n(c, "min")?.checked_sub(1)?, n(c, "max")?.checked_sub(1)?, n(c, "style").filter(|&s| s != 0)?)))
}

/// A row's own format, if it has one.
pub(super) fn row_style(origin: &Origin) -> Option<u32> {
    let row = origin.get()?;
    row.attr("customFormat").and_then(parse_bool).filter(|&on| on)?;
    row.attr("s")?.parse().ok()
}

/// The style of the cell at `at`: its own, or for a cell that isn't there its row's or column's.
pub(crate) fn style_at(s: &Sheet, at: CellRef) -> u32 {
    let row = s.rows.binary_search_by_key(&at.row, |r| r.index).ok().map(|i| &s.rows[i]);
    if let Some(row) = row {
        if let Ok(i) = row.cells.binary_search_by_key(&at.col, |c| c.col) {
            return row.cells[i].style.unwrap_or(0);
        }
        if let Some(style) = row_style(&row.origin) {
            return style;
        }
    }
    column_styles(s).find(|&(a, b, _)| (a..=b).contains(&at.col)).map_or(0, |(_, _, style)| style)
}

/// The last row and column in use. A blank cell where a row and a column with formats of their own
/// meet only says how the two cross, so it doesn't make the sheet any bigger.
pub(super) fn end_of_use(s: &Sheet) -> Option<CellRef> {
    let columns: Vec<_> = column_styles(s).collect();
    let mut end: Option<CellRef> = None;
    for row in &s.rows {
        let own = row_style(&row.origin).is_some();
        let counts = |c: &&SheetCell| filled(c) || !own || !columns.iter().any(|s| (s.0..=s.1).contains(&c.col));
        if let Some(c) = row.cells.iter().rev().find(counts) {
            end = Some(CellRef::new(row.index, end.map_or(c.col, |e| e.col.max(c.col))));
        }
    }
    end
}

/// The width a sheet's columns have when they don't say, in characters.
pub(super) fn default_chars(origin: Option<&Element>, unit: CharWidth) -> f64 {
    let format = origin.and_then(|o| o.child(ns::X, "sheetFormatPr"));
    let n = |name: &str| format?.attr(name)?.parse::<f64>().ok();
    n("defaultColWidth").filter(|w| w.is_finite() && *w > 0.0).unwrap_or_else(|| unit.chars(unit.default_px(n("baseColWidth"))))
}

/// How much of a column's width text `w` wide takes in a cell with this format, which may turn it.
fn turned_width(f: &CellFormat, w: f64) -> f64 {
    let line = f.font.size.unwrap_or(super::DEFAULT_PT) * 96.0 / 72.0 * 1.25;
    match super::turned::angle(&f.alignment) {
        Some(angle) => super::turned::turned_size(angle, w, line).0,
        None if f.alignment.rotation == super::turned::STACKED => line,
        None => w,
    }
}

/// Gives columns `c0..=c1` styles in a sheet's markup, splitting the entries that reach past them.
fn set_column_styles(root: &mut Element, unit: CharWidth, c0: u32, c1: u32, mut restyle: impl FnMut(u32) -> u32) {
    let width = office_core::model::format_number(default_chars(Some(root), unit));
    let old = root.child(ns::X, "cols").cloned().unwrap_or_else(|| Element::new(ns::X, "cols"));
    let n = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let span = |c: &Element, a: u32, b: u32| c.clone().with_attr("", "min", a.to_string()).with_attr("", "max", b.to_string());
    let (first, last) = (c0 + 1, c1 + 1);
    let mut styled = |mut c: Element| {
        match restyle(n(&c, "style")) {
            0 => {
                c.remove_attr("", "style");
            }
            s => c.set_attr("", "style", s.to_string()),
        }
        c
    };
    let mut out: Vec<Element> = Vec::new();
    let mut next = first;
    let mut entries: Vec<&Element> = old.children_named(ns::X, "col").collect();
    entries.sort_by_key(|c| n(c, "min"));
    let bare = Element::new(ns::X, "col").with_attr("", "min", "1").with_attr("", "max", "1").with_attr("", "width", width);
    for c in entries {
        let (min, max) = (n(c, "min"), n(c, "max"));
        let (a, b) = (min.max(first), max.min(last));
        if a > b {
            out.push(c.clone());
            continue;
        }
        if min < a {
            out.push(span(c, min, a - 1));
        }
        if next < a {
            out.push(styled(span(&bare, next, a - 1)));
        }
        out.push(styled(span(c, a, b)));
        if max > b {
            out.push(span(c, b + 1, max));
        }
        next = next.max(b + 1);
    }
    if next <= last {
        out.push(styled(span(&bare, next, last)));
    }
    // An entry this made that ended up saying nothing goes again.
    out.retain(|c| c.attrs.iter().any(|a| !matches!(a.local.as_str(), "min" | "max" | "width")) || c.attr("width") != bare.attr("width"));
    out.sort_by_key(|c| n(c, "min"));
    root.remove_children(ns::X, "cols");
    if !out.is_empty() {
        let mut cols = Element::new(ns::X, "cols");
        cols.children = out.into_iter().map(Node::Element).collect();
        root.place(cols, crate::rules::WORKSHEET);
    }
}

fn filled(c: &SheetCell) -> bool {
    !c.value.is_empty() || crate::cell_has_formula(c)
}

impl SheetsView {
    /// Whether a range is every row of its columns, or every column of its rows.
    fn whole_lines(&mut self, sheet: usize, range: Range) -> Option<bool> {
        let g = self.grid(sheet);
        if range.start.row == 0 && range.end.row + 1 >= g.rows {
            Some(true)
        } else if range.start.col == 0 && range.end.col + 1 >= g.cols {
            Some(false)
        } else {
            None
        }
    }

    /// A range for a command that goes cell by cell: whole columns and rows stop at the last cell
    /// in use, so working on them doesn't make the sheet bigger.
    pub(super) fn in_use(&mut self, sheet: usize, range: Range) -> Range {
        let Some(cols) = self.whole_lines(sheet, range) else { return range };
        let used = self.sheets().get(sheet).and_then(end_of_use).unwrap_or(range.start);
        let mut range = range;
        if cols {
            range.end.row = used.row;
            if range.start.col == 0 && range.end.col + 1 >= self.grid(sheet).cols {
                range.end.col = used.col;
            }
        } else {
            range.end.col = used.col.max(range.start.col);
        }
        range
    }

    /// Formats whole columns or rows: their cells, and the format their other cells start with.
    /// False when it has to go cell by cell: borders, which depend on where a cell is, and a
    /// range with rows a filter hides.
    pub(super) fn format_lines(&mut self, sheet: usize, range: Range, patch: &FormatPatch) -> bool {
        if patch.borders.is_some() || self.kind == Kind::Csv {
            return false;
        }
        let Some(cols) = self.whole_lines(sheet, range) else { return false };
        let every_col = range.start.col == 0 && range.end.col + 1 >= self.grid(sheet).cols;
        let before = self.sel;
        let Some(s) = self.sheets().get(sheet) else { return false };
        let mut cells: HashSet<CellRef> = existing_cells(Some(s), range).into_iter().collect();
        // Where a formatted row and column cross, the row's format wins, so the cell there gets
        // one of its own.
        let mut made = 0;
        let mut cross = |row: u32, col: u32| {
            if made < MAX_CROSSINGS && range.contains(CellRef::new(row, col)) {
                made += usize::from(cells.insert(CellRef::new(row, col)));
            }
        };
        // With every column selected, the rows' own formats change instead, further down.
        let own_rows: Vec<u32> = s.rows.iter().filter(|r| row_style(&r.origin).is_some()).map(|r| r.index).collect();
        if cols && !every_col {
            for &row in &own_rows {
                (range.start.col..=range.end.col).for_each(|c| cross(row, c));
            }
        }
        // A format every column has is where the rows' own start from. For one only some have, the
        // cells there carry it, except in a row that already hides it with a format of its own.
        let base = column_styles(s).find(|&(a, b, _)| a == 0 && b >= range.end.col).map_or(0, |c| c.2);
        if !cols && base == 0 {
            let own: HashSet<u32> = own_rows.iter().copied().collect();
            for (a, b, _) in column_styles(s) {
                for row in (range.start.row..=range.end.row).filter(|r| !own.contains(r)) {
                    (a..=b.min(range.end.col)).for_each(|c| cross(row, c));
                }
            }
        }
        let mut cells: Vec<CellRef> = cells.into_iter().collect();
        cells.sort_unstable();
        let mut steps: Vec<CStep> = self.format_steps(sheet, range, &cells, patch).into_iter().collect();
        let restyle = |v: &mut SheetsView, style: u32| {
            let mut f = crate::excel(&v.doc).map(|x| x.styles.format(style)).unwrap_or_default();
            super::commands::apply_patch(&mut f, patch, range.start, range);
            crate::excel_mut(&mut v.doc).styles.add(&f)
        };
        if cols {
            let (before_origin, size) = (self.sheets()[sheet].origin.clone(), self.sheets()[sheet].size);
            let mut root = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
            let last = if every_col { crate::MAX_COLS - 1 } else { range.end.col };
            let unit = CharWidth::of(&self.doc);
            set_column_styles(&mut root, unit, range.start.col, last, |old| restyle(self, old));
            let s = &mut self.sheets_mut()[sheet];
            s.origin = Origin::new(root);
            let after_origin = s.origin.clone();
            steps.push(CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size });
        }
        if !cols || every_col {
            let rows: Vec<u32> = if cols { own_rows } else { (range.start.row..=range.end.row).collect() };
            for row in rows {
                let s = &self.sheets()[sheet];
                let old = s.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| s.rows[i].origin.clone());
                let style = restyle(self, old.as_ref().and_then(row_style).unwrap_or(if cols { 0 } else { base }));
                let mut el = old.as_ref().and_then(Origin::get).cloned().unwrap_or_else(|| Element::new(ns::X, "row"));
                el.set_attr("", "s", style.to_string());
                el.set_attr("", "customFormat", "1");
                let after = Some(Origin::new(el));
                super::commands::apply_row_origin(&mut self.sheets_mut()[sheet], row, after.as_ref());
                steps.push(CStep::RowOrigin { sheet, row, before: old, after });
            }
        }
        self.changed(Some(sheet));
        self.record(steps, before);
        true
    }

    /// Fits columns to the widest thing in them, as double-clicking a column's edge does in
    /// Excel. Rows a filter hides don't count, and an empty column keeps its width.
    pub fn fit_width(&mut self, host: &mut dyn Measurer, sheet: usize, c0: u32, c1: u32) {
        let grid = self.grid(sheet).clone();
        let Some(s) = self.sheets().get(sheet) else { return };
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let mut formats: std::collections::HashMap<u32, CellFormat> = Default::default();
        // Each column's texts by style, longest first: only the longest few can be the widest.
        let mut texts: std::collections::BTreeMap<(u32, u32), Vec<String>> = Default::default();
        let mut rich: Vec<(u32, u32, std::sync::Arc<[office_core::model::Run]>)> = Vec::new();
        let merged = |at: CellRef| s.merges.iter().any(|m| m.contains(at) && m.start.col != m.end.col);
        for row in s.rows.iter().filter(|r| grid.height(r.index) > 0.0) {
            let from = row.cells.partition_point(|c| c.col < c0);
            for c in row.cells[from..].iter().take_while(|c| c.col <= c1).filter(|c| !c.value.is_empty()) {
                if !s.merges.is_empty() && merged(CellRef::new(row.index, c.col)) {
                    continue;
                }
                let style = c.style.unwrap_or(0);
                let f = formats.entry(style).or_insert_with(|| crate::excel(&self.doc).map(|x| x.styles.format(style)).unwrap_or_default());
                if let Value::Rich(runs) = &c.value {
                    rich.push((c.col, style, runs.clone()));
                    continue;
                }
                let text = numfmt::format(&c.value, &f.number_format, system).text;
                texts.entry((c.col, style)).or_default().extend(text.split('\n').map(str::to_string));
            }
        }
        let mut widths: std::collections::BTreeMap<u32, f64> = Default::default();
        for ((col, style), mut texts) in texts {
            let f = formats[&style].clone();
            let id = self.style_of(&f);
            texts.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
            texts.dedup();
            for t in texts.iter().take(FIT_SAMPLE) {
                let w = Ctx { host, measure: &mut self.measure, styles: &mut self.styles }.text_width(id, t);
                let w = turned_width(&f, w);
                let widest = widths.entry(col).or_insert(0.0);
                *widest = widest.max(w + 9.0 + f64::from(f.alignment.indent) * 9.0);
            }
        }
        // Each is measured, as a short heading can be wider than longer small text. Cells with the
        // same shared string share it here too, so repeats are passed over.
        let mut seen: HashSet<(u32, u32, usize)> = HashSet::new();
        for (col, style, runs) in &rich {
            if seen.len() >= MAX_SEEN {
                seen.clear();
            }
            if !seen.insert((*col, *style, runs.as_ptr() as usize)) {
                continue;
            }
            let f = formats[style].clone();
            let cell = self.style_of(&f);
            let shown = numfmt::format(&Value::Rich(runs.clone()), &f.number_format, system).text;
            let of_runs = super::rich::styles(&self.doc, &mut self.styles, &mut self.measure, &f, None, runs);
            let spec = super::rich::para(&shown, runs, &of_runs, cell);
            let w = super::rich::width(&mut Ctx { host, measure: &mut self.measure, styles: &mut self.styles }, &spec);
            let w = turned_width(&f, w);
            let widest = widths.entry(*col).or_insert(0.0);
            *widest = widest.max(w + 9.0 + f64::from(f.alignment.indent) * 9.0);
        }
        let before = self.sel;
        let (before_origin, size) = (self.sheets()[sheet].origin.clone(), self.sheets()[sheet].size);
        let unit = CharWidth::of(&self.doc);
        for (col, w) in widths {
            // Excel's widest column is 255 characters.
            crate::set_column_width(&mut self.doc, sheet, col, Some(unit.chars(w.ceil()).clamp(1.0, 255.0)));
        }
        let after_origin = self.sheets()[sheet].origin.clone();
        if before_origin.get() != after_origin.get() {
            self.changed(Some(sheet));
            self.record(vec![CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size }], before);
        }
    }

    /// Where Ctrl and an arrow key go from `at`, as in Excel: the end of the filled cells it's
    /// in, or the next filled cell, or the sheet's edge. Hidden rows and columns are passed over.
    pub fn edge(&mut self, sheet: usize, at: CellRef, down: i32, right: i32) -> CellRef {
        let grid = self.grid(sheet).clone();
        let Some(s) = self.sheets().get(sheet) else { return at };
        let (vertical, forward) = (down != 0, down + right > 0);
        // The filled cells of this row or column that show, going away from `at`.
        let mut ahead: Vec<u32> = if vertical {
            let has = |r: &&office_core::model::SheetRow| {
                r.cells.binary_search_by_key(&at.col, |c| c.col).is_ok_and(|i| filled(&r.cells[i])) && grid.height(r.index) > 0.0
            };
            s.rows.iter().filter(has).map(|r| r.index).collect()
        } else {
            let row = s.rows.binary_search_by_key(&at.row, |r| r.index).ok().map(|i| &s.rows[i]);
            row.map_or(&[][..], |r| &r.cells).iter().filter(|c| filled(c) && grid.width(c.col) > 0.0).map(|c| c.col).collect()
        };
        let here = if vertical { at.row } else { at.col };
        let count = if vertical { grid.rows } else { grid.cols };
        let shows = |i: u32| if vertical { grid.height(i) > 0.0 } else { grid.width(i) > 0.0 };
        // The next one that shows after `i`, or none at the sheet's edge.
        let step = |i: u32| {
            let mut i = i;
            loop {
                i = if forward { i.checked_add(1).filter(|&n| n < count)? } else { i.checked_sub(1)? };
                if shows(i) {
                    return Some(i);
                }
            }
        };
        let on = ahead.binary_search(&here).is_ok();
        ahead.retain(|&i| if forward { i > here } else { i < here });
        if !forward {
            ahead.reverse();
        }
        let next = step(here);
        let to = match ahead.first() {
            Some(&first) if on && next == Some(first) => {
                // To the last one with no gap before it.
                let mut last = first;
                for &i in &ahead[1..] {
                    if step(last) != Some(i) {
                        break;
                    }
                    last = i;
                }
                last
            }
            Some(&first) => first,
            None if forward => (here..count).rev().find(|&i| shows(i)).unwrap_or(here),
            None => (0..=here).find(|&i| shows(i)).unwrap_or(here),
        };
        if vertical {
            CellRef::new(to, at.col)
        } else {
            CellRef::new(at.row, to)
        }
    }

    /// The count, sum and average of a range's cells, without the rows a filter hides.
    pub fn stats(&self, sheet: usize, range: Range) -> Stats {
        let Some(s) = self.sheets().get(sheet) else { return Stats::default() };
        let out = self.filtered_out(sheet, range.start.row..=range.end.row);
        let mut stats = Stats::default();
        let (mut sum, mut first, mut error) = (0.0, None, false);
        let from = s.rows.partition_point(|r| r.index < range.start.row);
        for row in s.rows[from..].iter().take_while(|r| r.index <= range.end.row).filter(|r| !out.contains(&r.index)) {
            let from = row.cells.partition_point(|c| c.col < range.start.col);
            for c in row.cells[from..].iter().take_while(|c| c.col <= range.end.col) {
                match &c.value {
                    Value::Empty => continue,
                    Value::Number(n) => {
                        stats.numbers += 1;
                        sum += n;
                        first = first.or(Some(CellRef::new(row.index, c.col)));
                    }
                    Value::Error(_) => error = true,
                    _ => {}
                }
                stats.count += 1;
            }
        }
        if let Some(at) = first.filter(|_| !error) {
            let code = format_of(&self.doc, sheet, at).number_format;
            let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
            // A total of dates isn't a date.
            let dates = numfmt::is_date_format(&code);
            let show = |n: f64, code: &str| numfmt::format(&Value::Number(n), code, system).text;
            stats.sum = Some(show(sum, if dates { "General" } else { &code }));
            stats.average = Some(show(sum / stats.numbers as f64, &code));
        }
        stats
    }
}

#[cfg(test)]
mod tests {
    use office_core::opc::Package;
    use office_engine::display::Item;
    use office_engine::measure::FixedMeasurer;

    use super::super::PasteKind;
    use super::*;

    fn at(s: &str) -> CellRef {
        CellRef::parse(s).unwrap()
    }

    fn range(s: &str) -> Range {
        Range::parse(s).unwrap()
    }

    fn book(text: &str) -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.paste(0, range("A1"), text, None);
        v
    }

    fn shows(v: &SheetsView, cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| crate::display(v.doc(), 0, at(c))).collect()
    }

    fn column(v: &mut SheetsView, c0: u32, c1: u32) -> Range {
        Range { start: CellRef::new(0, c0), end: CellRef::new(v.grid(0).rows - 1, c1) }
    }

    fn sheet_xml(v: &mut SheetsView) -> String {
        String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap()
    }

    fn fills(v: &mut SheetsView) -> usize {
        let p = v.paint(&mut FixedMeasurer::default(), 0, 0, 10, 0, 5);
        p.items.iter().filter(|i| matches!(i, Item::Rect { fill: Some(_), .. })).count()
    }

    #[test]
    fn formatting_a_column_formats_the_column_and_not_a_cell_in_every_row() {
        let mut v = book("1\t2\t3\n4\t5\t6");
        let (rows, blank) = (v.grid(0).rows, sheet_xml(&mut v));
        let money = FormatPatch { number_format: Some("0.00".into()), fill: Some("FFFF00".into()), ..Default::default() };
        let whole = column(&mut v, 1, 2);
        v.format(0, whole, &money);
        assert_eq!((v.grid(0).rows, v.grid(0).content), (rows, (2, 3)), "the sheet is no bigger");
        assert_eq!((v.grid(0).width(1), v.grid(0).width(3)), (64.0, 64.0));
        assert_eq!(shows(&v, &["A1", "B1", "C2"]), ["1", "2.00", "6.00"]);
        assert_eq!(fills(&mut v), 20, "every cell of both columns, empty ones too");
        // A cell typed in later takes the column's format.
        v.set_input(0, at("B9"), "7");
        assert_eq!(shows(&v, &["B9"]), ["7.00"]);
        v.undo();
        let whole = column(&mut v, 2, 2);
        v.format(0, whole, &FormatPatch { bold: Some(true), ..Default::default() });
        assert!(v.cell_info(0, at("C40")).bold && !v.cell_info(0, at("B40")).bold);
        let xml = sheet_xml(&mut v);
        assert_eq!(xml.matches("<col ").count(), 2, "{xml}");
        assert!(
            xml.contains(r#"<col min="2" max="2" width="9.140625" style="1"/><col min="3" max="3" width="9.140625" style="2"/>"#),
            "{xml}"
        );
        let mut back = SheetsView::open(&v.save().unwrap(), "c.xlsx").unwrap();
        assert_eq!((fills(&mut back), back.cell_info(0, at("C40")).number_format), (20, "0.00".to_string()));
        v.undo();
        v.undo();
        assert_eq!(sheet_xml(&mut v), blank);
    }

    #[test]
    fn formatting_a_row_formats_the_row_and_wins_where_a_column_crosses() {
        let mut v = book("1\t2\n3\t4");
        let cols = v.grid(0).cols;
        let whole = column(&mut v, 3, 3);
        v.format(0, whole, &FormatPatch { italic: Some(true), ..Default::default() });
        let row = Range { start: at("A2"), end: CellRef::new(1, cols - 1) };
        v.format(0, row, &FormatPatch { bold: Some(true), ..Default::default() });
        assert_eq!(v.grid(0).cols, cols);
        let look = |v: &SheetsView, c: &str| (v.cell_info(0, at(c)).bold, v.cell_info(0, at(c)).italic);
        assert_eq!(
            ["A1", "A2", "F2", "D2", "D3"].map(|c| look(&v, c)),
            [(false, false), (true, false), (true, false), (true, true), (false, true)]
        );
        assert!(sheet_xml(&mut v).contains(r#"customFormat="1""#));
        // In either order, with every column of the sheet, and without the sheet growing.
        let every = Range { start: at("A1"), end: CellRef::new(v.grid(0).rows - 1, cols - 1) };
        v.format(0, every, &FormatPatch { fill: Some("FFFF00".into()), ..Default::default() });
        let far = Range { start: at("A9"), end: CellRef::new(8, cols - 1) };
        v.format(0, far, &FormatPatch { strike: Some(true), ..Default::default() });
        let j9 = v.cell_info(0, at("J9"));
        assert_eq!((j9.strike, j9.fill.as_deref(), v.grid(0).cols, v.grid(0).content), (true, Some("FFFF00"), cols, (2, 2)));
        let whole = column(&mut v, 9, 9);
        v.format(0, whole, &FormatPatch { underline: Some(true), ..Default::default() });
        assert!(v.cell_info(0, at("J2")).bold && v.cell_info(0, at("J2")).underline);
        // On a sheet with one format throughout, the row carries it and needs no cells for it.
        let mut plain = book("1");
        plain.format(0, every, &FormatPatch { fill: Some("FFFF00".into()), ..Default::default() });
        plain.format(0, far, &FormatPatch { strike: Some(true), ..Default::default() });
        let j9 = plain.cell_info(0, at("J9"));
        assert!(j9.strike && j9.fill.is_some() && plain.sheets()[0].cell(at("J9")).is_none());
        // Borders go cell by cell, no further than the cells in use.
        let whole = column(&mut v, 0, 0);
        v.format(0, whole, &FormatPatch { borders: Some("all".into()), ..Default::default() });
        assert_eq!(v.grid(0).content.0, 2);
    }

    #[test]
    fn line_formats_reach_the_others_while_shared() {
        let bytes = book("1\t2").save().unwrap();
        let mut a = SheetsView::open(&bytes, "a.xlsx").unwrap();
        let mut b = SheetsView::open(&bytes, "a.xlsx").unwrap();
        a.collab_start("a");
        b.collab_start("b");
        // The same new index means something else on each side.
        b.format(0, range("A1"), &FormatPatch { italic: Some(true), ..Default::default() });
        let whole = column(&mut a, 1, 1);
        a.format(0, whole, &FormatPatch { bold: Some(true), ..Default::default() });
        let row = Range { start: at("A3"), end: CellRef::new(2, a.grid(0).cols - 1) };
        a.format(0, row, &FormatPatch { strike: Some(true), ..Default::default() });
        a.add_sheet();
        a.hide_sheet(1, true);
        let mut seq = 0;
        while let Some(mut op) = a.collab_take() {
            seq += 1;
            op["seq"] = seq.into();
            assert!(b.collab_receive(&op), "{op}");
        }
        assert!(b.cell_info(0, at("B9")).bold && !b.cell_info(0, at("B9")).italic);
        assert!(b.cell_info(0, at("C3")).strike && b.sheets()[1].hidden);
    }

    #[test]
    fn a_copy_takes_its_formats_and_exact_values_along() {
        let mut v = book("1234.567\t=A1*2\n5\t6");
        v.format(0, range("A1:B1"), &FormatPatch { number_format: Some("#,##0.0".into()), bold: Some(true), ..Default::default() });
        v.format(0, range("D5:E6"), &FormatPatch { italic: Some(true), ..Default::default() });
        let (text, clip) = v.copy(0, range("A1:B2"), None);
        assert_eq!(text, "1,234.6\t2,469.1\n5\t6\n");
        let clip = serde_json::to_string(&clip).unwrap();
        let clip = || serde_json::from_str(&clip).unwrap();
        v.paste(0, range("D5"), &text, clip());
        let d = v.cell_info(0, at("D5"));
        assert_eq!((d.display.as_str(), d.input.as_str(), d.bold, d.italic), ("1,234.6", "1234.567", true, false));
        assert_eq!((v.cell_info(0, at("E5")).input.as_str(), v.cell_info(0, at("E6")).italic), ("=D5*2", false));
        // Values: results without formulas or looks.
        v.paste_as(0, range("G1"), &text, clip(), PasteKind::Values);
        let h = v.cell_info(0, at("H1"));
        assert_eq!((h.input.as_str(), h.bold, h.display.as_str()), ("2469.134", false, "2469.134"));
        // A blank cell brings the look its column gives it.
        let whole = column(&mut v, 20, 20);
        v.format(0, whole, &FormatPatch { fill: Some("00FF00".into()), ..Default::default() });
        let (text, blank) = v.copy(0, range("T3:U3"), None);
        v.paste(0, range("W3"), &text, blank);
        assert_eq!((v.cell_info(0, at("X3")).fill.as_deref(), v.cell_info(0, at("W3")).fill), (Some("00FF00"), None));
        // It repeats over a whole number of blocks, and goes in once over anything else.
        v.paste(0, range("A10:D13"), &text, clip());
        assert_eq!(shows(&v, &["C10", "D12", "C13", "E10"]), ["1,234.6", "2,469.1", "5", ""]);
        assert_eq!(v.cell_info(0, at("D12")).input, "=C12*2");
        v.paste(0, range("A20:C22"), &text, clip());
        assert_eq!(shows(&v, &["A20", "B21", "C20", "A22"]), ["1,234.6", "6", "", ""]);
        // A row over a column of cells goes in each.
        let (text, clip) = v.copy(0, range("A2:B2"), None);
        v.paste(0, range("A30:A32"), &text, clip);
        assert_eq!(shows(&v, &["A32", "B30", "B32"]), ["5", "6", "6"]);
        v.undo();
        assert_eq!(shows(&v, &["A32", "B30"]), ["", ""]);
    }

    #[test]
    fn a_cut_moves_formats_and_a_csv_copies_text() {
        let mut v = book("1.5\t2");
        v.format(0, range("A1"), &FormatPatch { number_format: Some("0.00".into()), fill: Some("FF0000".into()), ..Default::default() });
        let (text, clip) = v.copy(0, range("A1"), Some("m"));
        v.cut(0, range("A1"), "m".into());
        v.paste(0, range("C3"), &text, clip);
        assert_eq!(
            (shows(&v, &["C3", "A1"]), v.cell_info(0, at("C3")).fill),
            (vec!["1.50".to_string(), String::new()], Some("FF0000".into()))
        );
        // A CSV file's plain fields go as text, as typing them would put them in.
        let csv = SheetsView::open(b"a,\"1,250.00\"\r\n", "x.csv").unwrap();
        assert!(csv.copy(0, range("A1:B1"), None).1.is_none());
    }

    #[test]
    fn the_arrows_go_to_the_edge_of_the_data() {
        let mut v = book("a\tb\tc\nd\t\nf\n\nh\t\ti");
        let mut go = |from: &str, down, right| v.edge(0, at(from), down, right).to_string();
        assert_eq!([go("A1", 1, 0), go("A3", 1, 0), go("A4", 1, 0), go("A5", -1, 0)], ["A3", "A5", "A5", "A3"]);
        assert_eq!([go("A1", 0, 1), go("C1", 0, -1), go("A5", 0, 1), go("B2", 0, -1)], ["C1", "A1", "C5", "A2"]);
        let (rows, cols) = (v.grid(0).rows, v.grid(0).cols);
        assert_eq!(v.edge(0, at("A5"), 1, 0), CellRef::new(rows - 1, 0));
        assert_eq!(v.edge(0, at("C1"), 0, 1), CellRef::new(0, cols - 1));
        assert_eq!(v.edge(0, at("D9"), -1, 0), at("D1"));
        // Hidden rows are passed over, and don't end the data.
        v.toggle_filter(0, range("A1:A3")).unwrap();
        v.set_filter(0, at("A1"), &["d".into()], None).unwrap();
        assert_eq!(v.edge(0, at("A1"), 1, 0), at("A3"));
    }

    #[test]
    fn adds_up_the_selection() {
        let mut v = book("Item\tCost\na\t10\nb\t20.5\nc\tfree\n\t#N/A");
        v.format(0, range("B2:B3"), &FormatPatch { number_format: Some("\"$\"#,##0.00".into()), ..Default::default() });
        let s = v.stats(0, range("A1:B4"));
        assert_eq!((s.count, s.numbers, s.sum.as_deref(), s.average.as_deref()), (8, 2, Some("$30.50"), Some("$15.25")));
        assert_eq!(v.stats(0, range("A1:A9")), Stats { count: 4, ..Default::default() });
        v.set_input(0, at("B5"), "=1/0");
        assert_eq!(v.stats(0, range("B2:B5")).sum, None);
        v.toggle_filter(0, range("A1:B4")).unwrap();
        v.set_filter(0, at("A1"), &["a".into()], None).unwrap();
        assert_eq!(v.stats(0, range("B2:B4")).sum.as_deref(), Some("$20.50"));
    }

    #[test]
    fn fits_columns_to_their_widest_cell() {
        let mut v = book("Name\tA rather longer header\nB\t1");
        let mut host = FixedMeasurer::default();
        let before = [0, 1, 2].map(|c| v.grid(0).width(c));
        v.fit_width(&mut host, 0, 0, 2);
        let after = [0, 1, 2].map(|c| v.grid(0).width(c));
        assert!(after[0] < before[0] && after[1] > before[1] && after[2] == before[2], "{before:?} {after:?}");
        v.undo();
        assert_eq!([0, 1, 2].map(|c| v.grid(0).width(c)), before);
    }

    #[test]
    fn wide_general_numbers_go_to_an_exponent() {
        let mut v = book("-17284117\n123456789012");
        let mut host = FixedMeasurer::default();
        v.set_column_width(0, 0, Some(60.0));
        let p = v.paint(&mut host, 0, 0, 2, 0, 1);
        let texts: Vec<String> = p
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Group { items, .. } => {
                    items.iter().find_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None })
                }
                _ => None,
            })
            .collect();
        assert!(texts.iter().all(|t| t.contains('E') && !t.contains('#')), "{texts:?}");
        assert_eq!(numfmt::exponent(-17284117.0, 1), "-1.7E+07");
        assert_eq!(numfmt::exponent(0.00001, 3), "1E-05");
    }

    #[test]
    fn a_date_functions_result_shows_as_a_date() {
        let mut v = book("=DATE(2026,7,1)\t=A1\t=A1+30");
        v.set_now(46_000.0);
        assert_eq!(shows(&v, &["A1", "B1", "C1"]), ["7/1/2026", "7/1/2026", "7/31/2026"]);
    }

    #[test]
    fn sheets_hide_and_come_back() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.hide_sheet(0, true);
        assert!(!v.sheets()[0].hidden, "one sheet always shows");
        v.add_sheet();
        v.hide_sheet(1, true);
        assert_eq!((v.sheets()[1].hidden, v.selection().sheet), (true, 0));
        let mut back = SheetsView::open(&v.save().unwrap(), "h.xlsx").unwrap();
        assert!(back.sheets()[1].hidden && back.very_hidden().is_empty());
        back.hide_sheet(1, false);
        assert_eq!((back.sheets()[1].hidden, back.selection().sheet), (false, 1));
        back.undo();
        assert!(back.sheets()[1].hidden);
        back.delete_sheet(0);
        assert_eq!(back.sheets().len(), 2, "the only sheet that shows stays");
    }
}
