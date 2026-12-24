//! Printing a sheet one page at a time, packed straight into bytes for the PDF writer, without
//! a whole-worksheet display list or its JSON in between.
//!
//! Wire format, all little-endian, one record after another:
//! - a gridline: `u32::MAX` then four f64 (`x1, y1, x2, y2`), coordinates rounded like the paint
//!   items the app path draws;
//! - a cell: the style id as a u32, seven f64 (the cell clip's `x, y, w, h`, then the text's
//!   `x, y, w`), the text's byte length as a u32, then its UTF-8 bytes. Only single-line ASCII
//!   cells in plain grid order qualify; anything richer stays on the conversion worker's path.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range as Span;

use office_core::model::{CellRef, Kind, Range, SheetCell, Value};
use office_engine::display::{r, Item};
use office_engine::measure::Measurer;
use office_engine::para::{Ctx, ParaSpec};

use super::{fills, reads_rtl, rich, style_of, CellFill, SheetsView, DEFAULT_PT};
use crate::CellFormat;

/// The ranges in a print area's formula (`'Q1, final'!$A$1:$F$20,'Q1, final'!$H:$J`), if it's
/// `sheet`'s. Empty where any of it isn't a plain range, such as a formula that works the area out.
fn parse_areas(formula: &str, sheet: &str) -> Vec<Range> {
    let mut quoted = false;
    let pieces = formula.trim_start_matches('=').split(|c| {
        quoted ^= c == '\'';
        c == ',' && !quoted
    });
    let range = |piece: &str| {
        let (name, text) = piece.trim().rsplit_once('!')?;
        let name = name.strip_prefix('\'').and_then(|n| n.strip_suffix('\'')).map_or(name.into(), |n| n.replace("''", "'"));
        if name.to_lowercase() != sheet.to_lowercase() {
            return None;
        }
        // Whole rows and columns leave out where they start and end.
        let (a, b) = text.split_once(':').unwrap_or((text, text));
        let whole = |a: &str, b: &str| Range::parse(&format!("{a}:{b}"));
        Range::parse(text)
            .or_else(|| whole(&format!("{a}1"), &format!("{b}{}", crate::MAX_ROWS)))
            .or_else(|| whole(&format!("A{a}"), &format!("XFD{b}")))
    };
    pieces.map(range).collect::<Option<_>>().unwrap_or_default()
}

/// Whether a value puts anything on paper.
fn prints(value: &Value) -> bool {
    match value {
        Value::Empty => false,
        Value::Text(t) => !t.trim().is_empty(),
        Value::Rich(runs) => runs.iter().any(|run| !run.text.trim().is_empty()),
        _ => true,
    }
}

/// A part of a sheet to print, from a page of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrintRange {
    pub range: Range,
    /// The last of its columns that has more than text running past the cells.
    pub filled: u32,
    /// The size of most of the sheet's text, in points.
    pub text: f64,
}

/// What shows on a sheet: the last row and column, and as in [`PrintRange`].
struct Shown {
    last: CellRef,
    filled: u32,
    text: f64,
}

impl SheetsView {
    /// The parts of a sheet to print, each starting on a page of its own: its print area, or
    /// everything up to the last row and column that show something. None for an empty sheet.
    pub fn print_ranges(&mut self, host: &mut dyn Measurer, sheet: usize) -> Vec<PrintRange> {
        let Some(Shown { last, filled, text }) = self.shown(host, sheet) else { return Vec::new() };
        let print = |r: Range| PrintRange { range: r, filled: filled.clamp(r.start.col, r.end.col), text };
        // By the sheet the area names: a name's own sheet number is where the sheet was when the file was opened.
        let name = &self.sheets()[sheet].name;
        let named = crate::names(&self.doc).iter().filter(|n| n.name.eq_ignore_ascii_case("_xlnm.Print_Area"));
        let areas = named.map(|n| parse_areas(&n.formula, name)).find(|areas| !areas.is_empty()).unwrap_or_default();
        let areas: Vec<Range> = areas
            .into_iter()
            .map(|a| Range { start: a.start, end: CellRef::new(a.end.row.min(last.row), a.end.col.min(last.col)) })
            .filter(|a| a.start.row <= a.end.row && a.start.col <= a.end.col)
            .collect();
        if areas.is_empty() {
            return vec![print(Range { start: CellRef::new(0, 0), end: last })];
        }
        areas.into_iter().map(print).collect()
    }

    /// What shows on paper. Cells with a format but no text, border or color count for nothing,
    /// though the grid leaves room for them.
    fn shown(&mut self, host: &mut dyn Measurer, sheet: usize) -> Option<Shown> {
        self.grid(sheet);
        let (grid, doc) = (&self.grids[&sheet], &self.doc);
        let office_core::model::Body::Workbook { sheets } = &doc.body else { return None };
        let s = sheets.get(sheet)?;
        let mut last: Option<CellRef> = None;
        let mut reach = |at: CellRef| last = Some(last.map_or(at, |l| CellRef::new(l.row.max(at.row), l.col.max(at.col))));

        let excel = crate::excel(doc);
        // White hides the gridlines, which is no reason to print a page.
        let decorated = |style: u32| {
            excel.map(|x| x.styles.format(style)).is_some_and(|f| {
                fills::read(doc, &f).is_some_and(|fill| !matches!(fill, CellFill::Color(c) if c == "#ffffff")) || f.border.shows()
            })
        };
        let mut styles: HashMap<u32, bool> = HashMap::new();
        let mut shows =
            |c: &SheetCell| prints(&c.value) || c.style.is_some_and(|style| *styles.entry(style).or_insert_with(|| decorated(style)));
        for row in &s.rows {
            if let Some(c) = row.cells.iter().rev().find(|c| shows(c)) {
                reach(CellRef::new(row.index, c.col));
            }
        }
        for m in &s.merges {
            if s.cell(m.start).is_some_and(&mut shows) {
                reach(m.end);
            }
        }
        for t in &grid.tables {
            reach(t.range.end);
        }
        for at in grid.sparks.iter().flat_map(super::sparks::Sparks::cells) {
            reach(s.merges.iter().find(|m| m.start == at).map_or(at, |m| m.end));
        }
        let boxes = s
            .charts
            .iter()
            .map(|c| grid.chart_box(c))
            .chain(s.pictures.iter().map(|p| grid.chart_rect(&super::charts::picture_anchor(s, p))));
        for (x, y, w, h) in boxes {
            reach(CellRef::new(grid.row_at(y + h - 1.0), grid.col_at(x + w - 1.0)));
        }
        let mut last = last?;
        let filled = last.col;

        let size = |style: u32| excel.and_then(|x| x.styles.format(style).font.size).unwrap_or(DEFAULT_PT);
        let mut sizes: HashMap<u32, (f64, usize)> = HashMap::new();
        for c in s.rows.iter().flat_map(|row| &row.cells).filter(|c| !c.value.is_empty()) {
            let style = c.style.unwrap_or(0);
            sizes.entry(style).or_insert_with(|| (size(style), 0)).1 += 1;
        }
        let mut by_size: Vec<(f64, usize)> = sizes.values().copied().collect();
        by_size.sort_by(|a, b| a.0.total_cmp(&b.0));
        by_size.dedup_by(|b, a| {
            a.0 == b.0 && {
                a.1 += b.1;
                true
            }
        });
        let text = by_size.iter().max_by_key(|s| s.1).map_or(DEFAULT_PT, |s| s.0);

        // Text running past the last column, into empty cells. Only a row's last text can, and
        // only text that could be wide enough is measured.
        let edge = grid.x(last.col + 1);
        let merged: HashSet<CellRef> = s.merges.iter().map(|m| m.start).collect();
        let long: Vec<(CellRef, &SheetCell)> = s
            .rows
            .iter()
            .filter(|row| grid.height(row.index) > 0.0)
            .filter_map(|row| {
                let c = row.cells.iter().rev().find(|c| !c.value.is_empty())?;
                let widest = match &c.value {
                    Value::Text(t) => t.chars().count() as f64 * sizes[&c.style.unwrap_or(0)].0 * 96.0 / 72.0 * 1.2,
                    Value::Rich(_) => f64::INFINITY,
                    _ => 0.0,
                };
                let at = CellRef::new(row.index, c.col);
                (grid.width(c.col) > 0.0 && grid.x(c.col) + widest > edge && !merged.contains(&at)).then_some((at, c))
            })
            .collect();
        let mut right = edge;
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let mut formats: HashMap<u32, CellFormat> = HashMap::new();
        for (at, c) in long {
            let style = c.style.unwrap_or(0);
            let f = formats.entry(style).or_insert_with(|| excel.map(|x| x.styles.format(style)).unwrap_or_default());
            let align = f.alignment.horizontal.as_deref();
            let align = align.unwrap_or(if reads_rtl(&f.alignment, &c.value.display()) { "right" } else { "left" });
            // Text at the side the columns start from.
            let runs_on = align == "center" || align == if grid.rtl { "right" } else { "left" };
            if f.alignment.wrap || f.alignment.shrink || f.alignment.rotation != 0 || !runs_on {
                continue;
            }
            let id = style_of(doc, ctx.styles, ctx.measure, f);
            let spec = match &c.value {
                Value::Rich(runs) => {
                    let text: String = runs.iter().map(|run| run.text.as_str()).collect();
                    rich::para(&text, runs, &rich::styles(doc, ctx.styles, ctx.measure, f, None, runs), id)
                }
                value => ParaSpec::plain(&value.display(), id),
            };
            // The padding on both sides, and no further than the painter lets text run.
            let w = rich::width(&mut ctx, &spec) + f64::from(f.alignment.indent) * 9.0 + 7.0;
            let (x, cell) = (grid.x(at.col), grid.width(at.col));
            let end = if align == "center" { x + (cell + w) / 2.0 } else { x + w };
            right = right.max(end.min(x + 4000.0).min(grid.x((at.col + 40).min(grid.cols))));
        }
        if right > edge {
            last.col = last.col.max(grid.col_at(right - 1.0));
        }
        Some(Shown { last, filled, text })
    }

    /// Whether [`Self::print_page`] can print this workbook from the values it holds.
    pub fn can_print_pages(&self) -> bool {
        self.can_export_values()
    }

    /// The cells of `rows` that show in `cols`, packed for the PDF writer, with the paint styles
    /// they use, or `None` where this sheet or page needs the full export path.
    pub fn print_page(&mut self, host: &mut dyn Measurer, sheet: usize, rows: Span<u32>, cols: Span<u32>) -> Option<(Vec<u8>, Vec<u32>)> {
        let (first, end) = (rows.start, rows.end);
        {
            let s = self.sheets().get(sheet)?;
            if self.kind != Kind::Sheets || !s.merges.is_empty() || !s.charts.is_empty() || !s.pictures.is_empty() {
                return None;
            }
        }
        // Conditional formats can add fills, bars and icons (non-cell items) and expensive
        // expression evaluation; leave those sheets to the full path.
        self.ensure_cf_rules(sheet);
        if !self.cf_cache[&sheet].is_empty() {
            return None;
        }
        let gridlines = self.show_gridlines(sheet);
        let mut bytes = Vec::new();
        let (all, left, right) = {
            let g = self.grid(sheet);
            if rows.is_empty() || cols.is_empty() || end > g.rows || cols.end > g.cols {
                return None;
            }
            // Text can run onto the page from any cell of its rows.
            let all = g.content.1.max(cols.end);
            if u64::from(end - first) * u64::from(all) > 16_384 {
                return None;
            }
            let (left, right) = g.across(cols.start, cols.end);
            if gridlines {
                let mut line = |coords: [f64; 4]| {
                    bytes.extend(u32::MAX.to_le_bytes());
                    for v in coords {
                        bytes.extend(r(v).to_le_bytes());
                    }
                };
                let (top, bottom) = (g.y(first), g.y(end));
                for c in cols.start..=cols.end {
                    let x = g.across(c, c).0;
                    line([x, top, x, bottom]);
                }
                g.for_each_row_y_in(end, top, bottom, |y| line([left, y, right, y]));
            }
            (all, left, right)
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
        let page = self.paint_inner(host, sheet, rows, 0..all, false);
        for item in &page.items {
            let Item::Group { x, y, w, h, rot: 0.0, fh: false, fv: false, clip: true, items, .. } = item else { return None };
            let [Item::Text { x: tx, y: ty, w: tw, s, text, ws: 0.0, rtl: false, link: None }] = items.as_slice() else { return None };
            if !text.is_ascii() || *s == u32::MAX {
                return None;
            }
            // With room for letters that lean out of their own width.
            let lean = h * 0.25;
            if x.max(x + tx - lean) >= right || (x + w).min(x + tx + tw + lean) <= left {
                continue;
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
    use super::PrintRange;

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
        let (first, first_styles) = view.print_page(&mut host, 0, 0..20, 0..2).expect("first page");
        let (last, _) = view.print_page(&mut host, 0, 20..40, 0..2).expect("last page");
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
    fn print_page_splits_columns() {
        let mut host = FixedMeasurer::default();
        let mut view = book();
        view.set_input(0, CellRef::new(3, 0), "long enough to run over the next column");
        view.set_input(0, CellRef::new(3, 1), "");
        let has = |page: &[u8], text: &[u8]| page.windows(text.len()).any(|w| w == text);
        let (left, _) = view.print_page(&mut host, 0, 0..20, 0..1).expect("first column");
        let (right, _) = view.print_page(&mut host, 0, 0..20, 1..2).expect("second column");
        assert!(has(&left, b"row 19") && !has(&left, b"38"));
        assert!(has(&right, b"38") && !has(&right, b"row 19"));
        assert!(has(&left, b"long enough") && has(&right, b"long enough"), "text running over the break is on both pages");
    }

    #[test]
    fn prints_what_shows_or_the_print_area() {
        let range = |s: &str| Range::parse(s).unwrap();
        let ranges = |view: &mut SheetsView| {
            let ranges = view.print_ranges(&mut FixedMeasurer::default(), 0);
            ranges.into_iter().map(|r| r.range).collect::<Vec<_>>()
        };
        let mut view = SheetsView::blank(Kind::Sheets);
        assert_eq!(ranges(&mut view), [], "nothing to print");

        // Formats that show nothing (here a number format and white) don't add pages; a border does.
        view.set_input(0, CellRef::new(4, 2), "7");
        let styled = |f: &dyn Fn(&mut crate::CellFormat)| {
            let mut format = crate::CellFormat::default();
            f(&mut format);
            format
        };
        let styles = &mut crate::excel_mut(&mut view.doc).styles;
        let plain = styles.add(&styled(&|f| f.number_format = "0.00".into()));
        let white = styles.add(&styled(&|f| {
            f.fill.pattern = "solid".into();
            f.fill.fg = Some(office_core::drawing::Color::rgb(office_core::drawing::Rgb(255, 255, 255)));
        }));
        let lined = styles.add(&styled(&|f| f.border.bottom.style = Some("thin".into())));
        let set = |view: &mut SheetsView, at: &str, style| {
            let at = CellRef::parse(at).unwrap();
            view.sheets_mut()[0].cell_mut(at).style = Some(style);
            view.changed(None);
        };
        set(&mut view, "Z900", plain);
        set(&mut view, "Y800", white);
        assert_eq!(ranges(&mut view), [range("A1:C5")]);
        set(&mut view, "D9", lined);
        assert_eq!(ranges(&mut view), [range("A1:D9")]);

        // Text running past the last column shows whole.
        view.set_input(0, CellRef::new(0, 0), &"wide ".repeat(20));
        let [PrintRange { range: all, filled, text }] = view.print_ranges(&mut FixedMeasurer::default(), 0)[..] else {
            panic!("one range")
        };
        assert!(all.end.col > 3 && all.end.row == 8 && filled == 3 && text == 11.0, "{all} {filled} {text}");

        view.rename_sheet(0, "it's, b");
        let mut area = |formula: &str| {
            crate::excel_mut(&mut view.doc).names =
                vec![crate::DefinedName { name: "_xlnm.Print_Area".into(), sheet: Some(0), formula: formula.into(), hidden: false }];
            ranges(&mut view)
        };
        assert_eq!(area("'it''s, b'!$B$2:$C$4,'it''s, b'!$A:$B"), [range("B2:C4"), range("A1:B9")]);
        assert_eq!(area("'it''s, b'!$2:$3")[0].start, CellRef::new(1, 0));
        assert_eq!(area("OFFSET('it''s, b'!$A$1,0,0,3,3)"), [all], "a formula isn't a range");
        assert_eq!(area("'it''s, b'!$A$50:$B$60"), [all], "an area with nothing in it");
        // A sheet keeps its own area when another takes its place in the workbook.
        area("'it''s, b'!$B$2:$C$4");
        view.add_sheet();
        view.move_sheet(1, 0);
        view.set_input(0, CellRef::new(0, 0), "other");
        assert_eq!(view.print_ranges(&mut FixedMeasurer::default(), 0)[0].range, range("A1:A1"));
        assert_eq!(view.print_ranges(&mut FixedMeasurer::default(), 1)[0].range, range("B2:C4"));
    }

    #[test]
    fn print_page_refuses_invalid_ranges() {
        let mut host = FixedMeasurer::default();
        let mut view = book();
        assert!(view.print_page(&mut host, 0, 20..20, 0..2).is_none(), "empty range");
        assert!(view.print_page(&mut host, 0, 0..100_000, 0..2).is_none(), "past the last row");
        assert!(view.print_page(&mut host, 1, 0..1, 0..2).is_none(), "no such sheet");
    }

    #[test]
    fn print_page_defers_merges_rich_and_non_ascii() {
        let mut host = FixedMeasurer::default();
        let mut view = book();
        view.sheets_mut()[0].merges.push(Range { start: CellRef::new(0, 0), end: CellRef::new(1, 1) });
        assert!(view.print_page(&mut host, 0, 0..20, 0..2).is_none(), "merged cells stay on the full path");

        let mut view = book();
        view.sheets_mut()[0].set(CellRef::new(0, 0), Value::Rich(vec![office_core::model::Run::default()].into()));
        assert!(view.print_page(&mut host, 0, 0..20, 0..2).is_none(), "rich text stays on the full path");

        let mut view = book();
        view.sheets_mut()[0].set(CellRef::new(0, 0), Value::Text("h\u{e9}llo".into()));
        assert!(view.print_page(&mut host, 0, 0..20, 0..2).is_none(), "non-ASCII text stays on the full path");
    }
}
