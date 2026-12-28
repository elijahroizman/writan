//! Subtotals in a list: a row for each run of rows with the same value in a column, and one for all of them,
//! with groups to fold what they add up.

use std::ops::Range as Span;

use office_core::model::{CellRef, Origin, Range, SheetCell, Value};
use office_core::xml::Element;
use serde::{Deserialize, Serialize};

use super::hide::{set_hidden, SIZE_OF_ROW};
use super::page_setup::PagePatch;
use super::{CStep, SheetsView, Shift};
use crate::formula::Expr;

/// What `SUBTOTAL` calls each function, and what the rows it's in are called.
const FUNCTIONS: [(u8, &str); 11] = [
    (9, "Total"),
    (3, "Count"),
    (1, "Average"),
    (4, "Max"),
    (5, "Min"),
    (6, "Product"),
    (2, "Count"),
    (7, "StdDev"),
    (8, "StdDevp"),
    (10, "Var"),
    (11, "Varp"),
];

/// What to add subtotals to a list with.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Subtotals {
    /// The column whose value starts a new one when it changes.
    pub by: u32,
    /// As `SUBTOTAL` numbers it.
    pub function: u8,
    pub columns: Vec<u32>,
    /// Whether the first row is a header. As it looks, when it doesn't say.
    pub header: Option<bool>,
    /// In place of those there.
    pub replace: bool,
    /// Each on a page of its own.
    pub breaks: bool,
    /// Over what they add up.
    pub above: bool,
}

/// What subtotals would go on, for the dialog.
#[derive(Clone, Debug, Serialize)]
pub struct SubtotalPlan {
    pub range: String,
    pub header: bool,
    /// Each column, what its first cell shows, and whether it holds numbers.
    pub columns: Vec<(u32, String, bool)>,
    /// It has some already.
    pub there: bool,
    pub above: bool,
}

/// A row of the list as it will be.
#[derive(Clone, Copy, Debug)]
enum Line {
    /// One there now, and which.
    Row(u32),
    /// A subtotal of those lines.
    Sub(usize, usize),
    /// The one for all of them.
    Grand,
}

impl SheetsView {
    pub fn subtotal_plan(&self, sheet: usize, range: Range) -> Result<SubtotalPlan, String> {
        let (cells, header) = self.subtotal_list(sheet, range)?;
        let plan = self.sort_plan(sheet, cells)?;
        let s = &self.sheets()[sheet];
        let number = |c: u32| {
            let below = (cells.start.row + u32::from(header)..=cells.end.row).map(|r| s.value(CellRef::new(r, c)));
            below.filter(|v| !v.is_empty()).take(50).last().is_some_and(|v| matches!(v, Value::Number(_)))
        };
        Ok(SubtotalPlan {
            range: cells.to_string(),
            header,
            columns: plan.columns.into_iter().map(|(c, text)| (c, text, number(c))).collect(),
            there: (cells.start.row..=cells.end.row).any(|r| self.subtotal_in(sheet, cells, r).is_some()),
            above: self.grids.get(&sheet).is_some_and(|g| g.summary_above),
        })
    }

    /// The list around a selection, and whether its first row is a header.
    fn subtotal_list(&self, sheet: usize, range: Range) -> Result<(Range, bool), String> {
        self.editable_rules()?;
        if self.table_part_at(sheet, range.start).is_some() {
            return Err("A table can’t have subtotals between its rows.".into());
        }
        let plan = self.sort_plan(sheet, range).map_err(|_| "Select a cell in a list first.".to_string())?;
        let mut cells = Range::parse(&plan.range).ok_or("Select a cell in a list first.")?;
        // A filter's list ends before the totals under it.
        let filtered = self.filter_at(sheet, range.start).is_some();
        while filtered && self.subtotal_in(sheet, cells, cells.end.row + 1).is_some() {
            cells.end.row += 1;
        }
        Ok((cells, plan.header))
    }

    /// The function a row of a list has in a subtotal of others, when it's one.
    fn subtotal_in(&self, sheet: usize, list: Range, row: u32) -> Option<u8> {
        let s = self.sheets().get(sheet)?;
        let cells = &s.rows[s.rows.binary_search_by_key(&row, |r| r.index).ok()?].cells;
        cells.iter().filter(|c| (list.start.col..=list.end.col).contains(&c.col) && crate::cell_has_formula(c)).find_map(|c| {
            let text = crate::formula(&self.doc, sheet, CellRef::new(row, c.col))?;
            // Only a formula that's nothing else.
            let Expr::Call(ref name, ref args) = crate::formula::parse(&text).ok()? else { return None };
            // One about its own row is a value in the list.
            let others = |a: &Expr| match a {
                Expr::Ref(r) if r.sheet.is_none() => {
                    // Which adds up its own column.
                    if r.start.col != Some(c.col) || r.end.is_some_and(|e| e.col != Some(c.col)) {
                        return false;
                    }
                    let ends = r.start.row.zip(r.end.map_or(r.start.row, |e| e.row));
                    let ends = ends.map(|(a, b)| (a.min(b), a.max(b)));
                    ends.is_some_and(|(a, b)| a >= list.start.row && b <= list.end.row && !(a..=b).contains(&row))
                }
                _ => false,
            };
            match args.as_slice() {
                [Expr::Number(n), about @ ..] if name == "SUBTOTAL" && !about.is_empty() && about.iter().all(others) => {
                    Some((*n as u32 % 100) as u8)
                }
                _ => None,
            }
        })
    }

    /// Takes the rows of subtotals out of a list, with its groups and the page breaks after them.
    pub fn remove_subtotals(&mut self, sheet: usize, range: Range) -> Result<(), String> {
        let (list, header) = self.subtotal_list(sheet, range)?;
        let first = list.start.row + u32::from(header);
        let rows: Vec<Line> = (first..=list.end.row).filter(|&r| self.subtotal_in(sheet, list, r).is_none()).map(Line::Row).collect();
        if rows.len() as u32 == list.end.row + 1 - first {
            return Err("This list has no subtotals.".into());
        }
        let levels = vec![0; rows.len()];
        self.relist(sheet, list, first, &rows, &levels, &Subtotals { replace: true, ..Default::default() })
    }

    /// Adds subtotals to the list around `range`.
    pub fn subtotal(&mut self, sheet: usize, range: Range, how: &Subtotals) -> Result<(), String> {
        let (list, header) = self.subtotal_list(sheet, range)?;
        let first = list.start.row + u32::from(how.header.unwrap_or(header));
        let within = |c: &u32| (list.start.col..=list.end.col).contains(c);
        if !FUNCTIONS.iter().any(|f| f.0 == how.function) || !within(&how.by) || !how.columns.iter().all(within) {
            return Err("That column isn’t in the list.".into());
        }
        if how.columns.is_empty() {
            return Err("Pick a column to add up.".into());
        }
        if first > list.end.row {
            return Err("The list has no rows under its header.".into());
        }
        if self.label_column(list, how).is_none() {
            return Err("Leave one column without a subtotal, for the names of the rows.".into());
        }
        let there: Vec<(u32, Option<u8>)> = (first..=list.end.row).map(|r| (r, self.subtotal_in(sheet, list, r))).collect();
        let there: Vec<(u32, Option<u8>)> = there.into_iter().filter(|(_, f)| !how.replace || f.is_none()).collect();
        let s = &self.sheets()[sheet];
        let depth = |row: u32| {
            let i = s.rows.binary_search_by_key(&row, |r| r.index).ok()?;
            s.rows[i].origin.get().map(super::outline::level)
        };
        let old = |row: u32| if how.replace { 0 } else { depth(row).unwrap_or(0) };
        // Those for the whole list are at its end, or its start.
        let grand = |&(row, f): &(u32, Option<u8>)| f.is_some() && old(row) == 0;
        let (head, tail) = if how.above {
            (there.iter().take_while(|r| grand(r)).count(), 0)
        } else {
            (0, there.iter().rev().take_while(|r| grand(r)).count())
        };
        let (whole, list_rows) = (there[..head].iter().chain(&there[there.len() - tail..]), &there[head..there.len() - tail]);
        let more = !whole.clone().any(|(_, f)| *f == Some(how.function));
        let deeper = u8::from(whole.clone().next().is_none());

        let (mut lines, mut levels): (Vec<Line>, Vec<u8>) = (Vec::new(), Vec::new());
        let mut key: Option<String> = None;
        // Where the run going on starts.
        let mut run: Option<usize> = None;
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for &(row, f) in list_rows {
            let now = crate::display(&self.doc, sheet, CellRef::new(row, how.by)).trim().to_lowercase();
            // A blank goes with what's over it.
            let other = f.is_some() || !now.is_empty() && key.as_ref().is_some_and(|k| *k != now);
            if other {
                runs.extend(run.take().map(|at| (at, lines.len())));
                key = None;
            }
            if f.is_none() {
                run.get_or_insert(lines.len());
                if !now.is_empty() {
                    key.get_or_insert(now);
                }
            }
            lines.push(Line::Row(row));
            levels.push(old(row) + deeper + u8::from(f.is_none()));
        }
        runs.extend(run.take().map(|at| (at, lines.len())));
        if runs.is_empty() {
            return Err("The list has no rows under its header.".into());
        }
        for (n, &(from, to)) in runs.iter().enumerate() {
            // Each one before it moved it down.
            let at = n + if how.above { from } else { to };
            let lines_of = if how.above { (from + n + 1, to + n + 1) } else { (from + n, to + n) };
            lines.insert(at, Line::Sub(lines_of.0, lines_of.1));
            levels.insert(at, levels[lines_of.0 - usize::from(how.above)] - 1);
        }
        let shift = if how.above { head + usize::from(more) } else { 0 };
        for line in &mut lines {
            if let Line::Sub(from, to) = line {
                (*from, *to) = (*from + shift, *to + shift);
            }
        }
        if more {
            let at = if how.above { 0 } else { lines.len() };
            lines.insert(at, Line::Grand);
            levels.insert(at, 0);
        }
        let rest: Vec<Line> = whole.map(|(row, _)| Line::Row(*row)).collect();
        let at = if how.above { 0 } else { lines.len() };
        levels.splice(at..at, vec![0; rest.len()]);
        lines.splice(at..at, rest);
        if levels.iter().any(|&l| l > super::outline::MAX_LEVEL) {
            return Err(format!("Groups go {} deep at most.", super::outline::MAX_LEVEL));
        }
        self.relist(sheet, list, first, &lines, &levels, how)
    }

    /// The column for the names of subtotals: the one they're by, or else the nearest without one.
    fn label_column(&self, list: Range, how: &Subtotals) -> Option<u32> {
        let free = |c: &u32| !how.columns.contains(c);
        (list.start.col..=how.by).rev().find(free).or_else(|| (how.by..=list.end.col).find(free))
    }

    /// Makes a list's rows from `first` on into `lines`, at those `levels`, as one step.
    fn relist(&mut self, sheet: usize, list: Range, first: u32, lines: &[Line], levels: &[u8], how: &Subtotals) -> Result<(), String> {
        let end = self.sheets()[sheet].used_range().map_or(0, |u| u.end.row);
        let made = lines.iter().filter(|l| !matches!(l, Line::Row(_))).count() as u32;
        if end.saturating_add(made) >= crate::MAX_ROWS {
            return Err("The sheet has no room for more rows.".into());
        }
        // Rows go in and out all the way across.
        let split = |areas: &Vec<Range>| {
            let (top, bottom) = (areas.iter().map(|r| r.start.row).min(), areas.iter().map(|r| r.end.row).max());
            top.is_some_and(|t| t <= list.end.row) && bottom.is_some_and(|b| b >= first)
        };
        if crate::pivots::on_sheet(&self.doc, sheet).iter().any(split) {
            return Err("A PivotTable is in these rows. Move it first.".into());
        }
        let row_of = |i: usize| first + i as u32;
        // Those that go, and then those that come, each from the bottom so the ones above stay where they are.
        let kept: std::collections::HashSet<u32> =
            lines.iter().filter_map(|l| if let Line::Row(r) = l { Some(*r) } else { None }).collect();
        let gone = runs((first..=list.end.row).rev().filter(|r| !kept.contains(r)));
        let mut new: Vec<Shift> = Vec::new();
        let mut before = 0;
        for line in lines {
            if matches!(line, Line::Row(_)) {
                before += 1;
                continue;
            }
            match new.last_mut() {
                Some(s) if s.at == first + before => s.n += 1,
                _ => new.push(Shift { sheet, rows: true, at: first + before, n: 1, with: 0 }),
            }
        }
        new.reverse();
        let gone: Vec<Shift> =
            gone.into_iter().map(|r| Shift { sheet, rows: true, at: r.start, n: -i64::from(r.end - r.start), with: 0 }).collect();

        // The breaks that came with those that go, and new ones.
        let mut breaks = Vec::new();
        if how.replace || how.breaks {
            if how.replace && !gone.is_empty() {
                breaks.extend((first..=row_of(lines.len())).map(|r| (r, false)));
            }
            let subs = lines.iter().enumerate().filter(|(_, l)| how.breaks && matches!(l, Line::Sub(..)));
            let at: Vec<u32> = subs.map(|(i, _)| row_of(i) + u32::from(!how.above)).collect();
            // Not before the first of them, or after the last.
            let at = if how.above { at.get(1..) } else { at.get(..at.len().saturating_sub(1)) };
            breaks.extend(at.into_iter().flatten().map(|r| (*r, true)));
        }

        let sel = self.sel;
        self.cancel_cut_on_sheet(sheet);
        let mut steps = Vec::new();
        for shifts in [gone, new] {
            if let Some((mut main, companions)) = self.shift_now_steps(&shifts, true) {
                super::commands::goes_with(&mut main, companions.len());
                steps.push(main);
                steps.extend(companions);
            }
        }
        self.changed(None);
        steps.extend(self.subtotal_cells(sheet, list, first, lines, how));
        if made > 0 {
            steps.extend(self.summarize(sheet, true, how.above));
        }
        let filtered = self.left_out(sheet, first..=row_of(lines.len()));
        let deep = |row: u32| levels.get((row - first) as usize).copied().unwrap_or(0);
        steps.extend(self.edit_rows(sheet, first..row_of(lines.len()), |row, el| {
            // Nothing in it stays folded.
            if super::outline::level(el) > 0 && !filtered.contains(&row) {
                set_hidden(el, &SIZE_OF_ROW, false);
            }
            el.remove_attr("", "collapsed");
            match deep(row) {
                0 => _ = el.remove_attr("", "outlineLevel"),
                n => el.set_attr("", "outlineLevel", n.to_string()),
            }
        }));
        if !breaks.is_empty() {
            let s = &mut self.sheets_mut()[sheet];
            let (before_origin, size) = (s.origin.clone(), s.size);
            let old = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
            let mut root: Element = old.clone();
            let patch = PagePatch { row_breaks: breaks, ..Default::default() };
            let written = patch.write(&mut root);
            if written.is_ok() && root != old {
                s.origin = Origin::new(root);
                let after_origin = s.origin.clone();
                steps.push(CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size });
            }
            if let Err(why) = written {
                // It takes too many breaks: nothing is done.
                steps.iter().rev().for_each(|s| self.apply(s, true));
                self.changed(None);
                return Err(why);
            }
        }
        self.changed(None);
        self.record(steps, sel);
        Ok(())
    }

    /// Writes the new rows' names and formulas, in the formats of the rows they add up.
    fn subtotal_cells(&mut self, sheet: usize, list: Range, first: u32, lines: &[Line], how: &Subtotals) -> Option<CStep> {
        let label = self.label_column(list, how)?;
        let name = FUNCTIONS.iter().find(|f| f.0 == how.function)?.1;
        let row_of = |i: usize| first + i as u32;
        let below = |i: usize| lines[i..].iter().chain(lines[..i].iter().rev()).position(|l| matches!(l, Line::Row(_)));
        let mut new: Vec<(CellRef, SheetCell)> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let (adds, like): (Span<usize>, usize) = match *line {
                Line::Row(_) => continue,
                Line::Sub(from, to) => (from..to, from),
                Line::Grand if how.above => (i + 1..lines.len(), i + below(i).unwrap_or(0)),
                Line::Grand => (0..i, 0),
            };
            // One made for the whole list can start next to another subtotal.
            let like = (like..lines.len()).find(|&i| matches!(lines[i], Line::Row(_))).unwrap_or(like);
            for col in list.start.col..=list.end.col {
                let style = self.sheets()[sheet].cell(CellRef::new(row_of(like), col)).and_then(|c| c.style);
                let mut cell = SheetCell { col, style, ..Default::default() };
                if col == label {
                    let text = match *line {
                        Line::Sub(from, ..) => {
                            let of = CellRef::new(row_of(from), how.by);
                            let shown = crate::display(&self.doc, sheet, of);
                            if shown.trim().is_empty() {
                                name.to_string()
                            } else {
                                format!("{} {name}", shown.trim())
                            }
                        }
                        _ => format!("Grand {name}"),
                    };
                    cell.value = Value::Text(text.into());
                    cell.style = Some(self.restyled(style, |f| f.font.bold = true));
                } else if how.columns.contains(&col) {
                    let range = Range { start: CellRef::new(row_of(adds.start), col), end: CellRef::new(row_of(adds.end - 1), col) };
                    cell.formula = Some(Box::new(format!("SUBTOTAL({},{range})", how.function)));
                    if matches!(how.function, 2 | 3) {
                        // How many there are isn't an amount or a date.
                        cell.style = Some(self.restyled(style, |f| f.number_format = "General".into()));
                    }
                } else if style.is_none() {
                    continue;
                }
                new.push((CellRef::new(row_of(i), col), cell));
            }
        }
        if new.is_empty() {
            return None;
        }
        let at: Vec<CellRef> = new.iter().map(|c| c.0).collect();
        let mut cells = new.into_iter();
        let step = self.cell_changes(sheet, &at, |v, at| {
            if let Some((_, cell)) = cells.next() {
                *v.sheets_mut()[sheet].cell_mut(at) = cell;
            }
        });
        self.cells_changed(sheet, &at);
        step
    }

    fn restyled(&mut self, style: Option<u32>, change: impl FnOnce(&mut crate::CellFormat)) -> u32 {
        let mut f = crate::excel(&self.doc).map(|x| x.styles.format(style.unwrap_or(0))).unwrap_or_default();
        change(&mut f);
        crate::excel_mut(&mut self.doc).styles.add(&f)
    }
}

/// Numbers that go down, as spans from the last.
fn runs(down: impl Iterator<Item = u32>) -> Vec<Span<u32>> {
    let mut out: Vec<Span<u32>> = Vec::new();
    for i in down {
        match out.last_mut() {
            Some(r) if r.start == i + 1 => r.start = i,
            _ => out.push(i..i + 1),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;

    use super::*;

    fn book() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        let rows = [
            ["Region", "Item", "Sold"],
            ["East", "a", "1"],
            ["East", "b", "2"],
            ["West", "a", "3"],
            ["West", "a", "4"],
            ["West", "b", "5"],
        ];
        for (r, row) in rows.iter().enumerate() {
            row.iter().enumerate().for_each(|(c, text)| v.set_input(0, CellRef::new(r as u32, c as u32), text));
        }
        v
    }

    /// Each row as its level and what its cells show, with formulas as they're written.
    fn look(v: &mut SheetsView) -> Vec<String> {
        let g = v.grid(0).clone();
        let end = v.sheets()[0].used_range().unwrap().end.row;
        let cell = |r: u32, c: u32| match crate::formula(&v.doc, 0, CellRef::new(r, c)) {
            Some(f) => format!("={f}>{}", crate::display(&v.doc, 0, CellRef::new(r, c))),
            None => crate::display(&v.doc, 0, CellRef::new(r, c)),
        };
        let level = |r: u32| g.row_groups.iter().filter(|x| (x.start..=x.end).contains(&r)).count();
        (0..=end).map(|r| format!("{} {}", level(r), (0..3).map(|c| cell(r, c)).collect::<Vec<_>>().join("|"))).collect()
    }

    fn at() -> Range {
        Range::parse("A2").unwrap()
    }

    const SUMS: [&str; 9] = [
        "0 Region|Item|Sold",
        "2 East|a|1",
        "2 East|b|2",
        "1 East Total||=SUBTOTAL(9,C2:C3)>3",
        "2 West|a|3",
        "2 West|a|4",
        "2 West|b|5",
        "1 West Total||=SUBTOTAL(9,C5:C7)>12",
        "0 Grand Total||=SUBTOTAL(9,C2:C8)>15",
    ];

    #[test]
    fn a_list_gets_subtotals_and_loses_them_again() {
        let mut v = book();
        v.set_input(0, CellRef::new(8, 0), "=SUM(C2:C6)");
        let (before, sum) = (look(&mut v), Subtotals { function: 9, columns: vec![2], ..Default::default() });
        let plan = v.subtotal_plan(0, at()).unwrap();
        assert_eq!((plan.range.as_str(), plan.header, plan.there), ("A1:C6", true, false));
        assert_eq!(plan.columns.iter().map(|c| c.2).collect::<Vec<_>>(), [false, false, true]);
        v.subtotal(0, at(), &sum).unwrap();
        let now = look(&mut v);
        assert_eq!(now[..9], SUMS);
        assert!(now[11].contains("=SUM(C2:C7)"), "{now:?}");
        let bold = |v: &SheetsView, r: u32| crate::format_of(&v.doc, 0, CellRef::new(r, 0)).font.bold;
        assert_eq!((bold(&v, 3), bold(&v, 4)), (true, false));
        // The same through a file, and again in place of them.
        let mut again = SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap();
        assert_eq!(look(&mut again)[..9], SUMS);
        assert!(again.subtotal_plan(0, at()).unwrap().there);
        again.subtotal(0, at(), &Subtotals { replace: true, ..sum.clone() }).unwrap();
        assert_eq!(look(&mut again)[..9], SUMS);
        again.fold_group(0, true, 2, 1, true).unwrap();
        again.remove_subtotals(0, at()).unwrap();
        assert_eq!(look(&mut again), before);
        assert!(again.grid(0).heights.is_empty() && again.remove_subtotals(0, at()).is_err());
        v.undo();
        assert_eq!(look(&mut v), before);
        v.redo();
        assert_eq!(look(&mut v), now);
    }

    #[test]
    fn a_filtered_list_with_formulas_of_its_own_keeps_its_rows() {
        let mut v = book();
        v.set_input(0, CellRef::new(0, 3), "Shown");
        (1..6).for_each(|r| v.set_input(0, CellRef::new(r, 3), &format!("=SUBTOTAL(103,A{})", r + 1)));
        v.toggle_filter(0, Range::parse("A1:D6").unwrap()).unwrap();
        let (before, sum) = (look(&mut v), Subtotals { function: 9, columns: vec![2], replace: true, ..Default::default() });
        v.subtotal(0, at(), &sum).unwrap();
        let now = look(&mut v);
        assert_eq!(v.subtotal_plan(0, at()).unwrap().range, "A1:D9");
        v.subtotal(0, at(), &sum).unwrap();
        assert_eq!(look(&mut v), now);
        v.remove_subtotals(0, at()).unwrap();
        assert_eq!(look(&mut v), before);
        assert!(v.remove_subtotals(0, at()).is_err());
        // Nor is a total under a list one of the list's when it's about something else, or about its own row.
        let mut v = book();
        v.set_input(0, CellRef::new(6, 2), "=SUBTOTAL(9,C8:C12)");
        v.set_input(0, CellRef::new(5, 2), "=SUBTOTAL(2,C6:C2)");
        let before = look(&mut v);
        assert!(v.remove_subtotals(0, Range::parse("A1:C6").unwrap()).is_err());
        assert_eq!(look(&mut v), before);
        // Nor when a filter's list ends over one of another column.
        v.set_input(0, CellRef::new(6, 2), "=SUBTOTAL(9,F2:F6)");
        v.toggle_filter(0, Range::parse("A1:C6").unwrap()).unwrap();
        assert!(v.remove_subtotals(0, at()).is_err());
    }

    #[test]
    fn subtotals_go_inside_others() {
        let mut v = book();
        v.subtotal(0, at(), &Subtotals { function: 9, columns: vec![2], ..Default::default() }).unwrap();
        v.subtotal(0, at(), &Subtotals { by: 1, function: 9, columns: vec![2], ..Default::default() }).unwrap();
        let want = [
            "3 East|b|2",
            "2 |b Total|=SUBTOTAL(9,C4)>2",
            "1 East Total||=SUBTOTAL(9,C2:C4)>3",
            "3 West|a|3",
            "3 West|a|4",
            "2 |a Total|=SUBTOTAL(9,C7:C8)>7",
            "3 West|b|5",
            "2 |b Total|=SUBTOTAL(9,C10)>5",
            "1 West Total||=SUBTOTAL(9,C7:C10)>12",
            "0 Grand Total||=SUBTOTAL(9,C2:C12)>15",
        ];
        assert_eq!(look(&mut v)[3..], want);
    }

    #[test]
    fn subtotals_go_over_what_they_add_up_and_start_pages() {
        let mut v = book();
        let how = Subtotals { function: 3, columns: vec![0, 2], above: true, breaks: true, ..Default::default() };
        v.subtotal(0, at(), &how).unwrap();
        let shown = look(&mut v);
        assert_eq!(
            shown[1..5],
            [
                "0 =SUBTOTAL(3,A3:A9)>5|Grand Count|=SUBTOTAL(3,C3:C9)>5",
                "1 =SUBTOTAL(3,A4:A5)>2|East Count|=SUBTOTAL(3,C4:C5)>2",
                "2 East|a|1",
                "2 East|b|2"
            ]
        );
        assert!(v.grid(0).summary_above);
        assert_eq!(v.page_setup(0).row_breaks, [5]);
        v.subtotal(0, at(), &Subtotals { function: 1, columns: vec![2], replace: true, ..Default::default() }).unwrap();
        assert_eq!((look(&mut v)[3].as_str(), v.page_setup(0).row_breaks.len()), ("1 East Average||=SUBTOTAL(1,C2:C3)>1.5", 0));
        assert!(v.subtotal(0, at(), &Subtotals { function: 9, columns: vec![0, 1, 2], ..Default::default() }).is_err());
        assert!(SheetsView::blank(Kind::Sheets).subtotal(0, at(), &how).is_err());
    }
}
