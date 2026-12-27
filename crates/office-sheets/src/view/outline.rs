//! Groups of rows and columns, one inside another, that fold away behind the row or column beside them.
//!
//! The file gives each line a level. A group is a run of lines at its level or deeper, and it's folded
//! when all of them are hidden. The line that sums it up, after it unless the sheet says before, says so
//! too (`collapsed`), which is how a group inside a folded one is still folded once that opens.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::RangeInclusive;

use office_core::model::{CellRef, Origin, Range, Sheet};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node};
use serde::Serialize;

use super::hide::{is_hidden, set_hidden, SIZE_OF_COLUMN, SIZE_OF_ROW};
use super::{lines, CStep, SheetsView};
use crate::formula::{Expr, Op, RefPart};
use crate::widths::CharWidth;

/// The deepest a line can be.
pub(super) const MAX_LEVEL: u8 = 7;

/// Lines that fold together.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Group {
    pub level: u8,
    pub start: u32,
    pub end: u32,
    pub folded: bool,
}

impl Group {
    fn lines(&self) -> RangeInclusive<u32> {
        self.start..=self.end
    }

    /// The line that sums it up. None before the first or past the last there can be.
    fn summary(&self, rows: bool, before: bool) -> Option<u32> {
        let max = if rows { crate::MAX_ROWS } else { crate::MAX_COLS };
        if before {
            self.start.checked_sub(1)
        } else {
            Some(self.end + 1).filter(|&i| i < max)
        }
    }
}

/// What the markup says of the lines that are in a group or sum one up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Line {
    level: u8,
    hidden: bool,
    collapsed: bool,
}

/// How deep in groups a row or column is, by its markup.
pub(super) fn level(el: &Element) -> u8 {
    el.attr("outlineLevel").and_then(|v| v.parse::<u8>().ok()).unwrap_or(0).min(MAX_LEVEL)
}

fn folded_in(folded: &[Group], i: u32) -> bool {
    folded
        .binary_search_by(|g| {
            if g.end < i {
                std::cmp::Ordering::Less
            } else if g.start > i {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

fn line(el: &Element, size: &(&str, &str)) -> Line {
    Line { level: level(el), hidden: is_hidden(el, size), collapsed: el.attr("collapsed").and_then(parse_bool) == Some(true) }
}

fn lines_of(s: &Sheet, rows: bool) -> BTreeMap<u32, Line> {
    let said = |l: &Line| l.level > 0 || l.collapsed;
    if rows {
        return s.rows.iter().filter_map(|r| Some((r.index, line(r.origin.get()?, &SIZE_OF_ROW)))).filter(|(_, l)| said(l)).collect();
    }
    let n = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let cols = s.origin.get().and_then(|o| o.child(ns::X, "cols")).into_iter().flat_map(|c| c.children_named(ns::X, "col"));
    let cols = cols.map(|c| (n(c, "min").max(1)..=n(c, "max").min(crate::MAX_COLS), line(c, &SIZE_OF_COLUMN))).filter(|(_, l)| said(l));
    cols.flat_map(|(at, l)| at.map(move |i| (i - 1, l))).collect()
}

/// The groups of a sheet's rows or columns, outer ones before those in them.
fn groups(all: &BTreeMap<u32, Line>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    // Those the last line was in, by level.
    let mut open: Vec<usize> = Vec::new();
    let mut last = None;
    for (&i, l) in all.iter().filter(|(_, l)| l.level > 0) {
        if last.is_none_or(|n: u32| n + 1 != i) {
            open.clear();
        }
        open.truncate(l.level.into());
        while open.len() < l.level.into() {
            open.push(out.len());
            out.push(Group { level: open.len() as u8, start: i, end: i, folded: true });
        }
        for &g in &open {
            out[g].end = i;
            out[g].folded &= l.hidden;
        }
        last = Some(i);
    }
    out
}

/// Whether the lines that sum groups up are before them.
fn summary_first(root: Option<&Element>, rows: bool) -> bool {
    let outline = root.and_then(|r| r.child(ns::X, "sheetPr")).and_then(|p| p.child(ns::X, "outlinePr"));
    outline.and_then(|o| o.attr(if rows { "summaryBelow" } else { "summaryRight" })).and_then(parse_bool) == Some(false)
}

/// A sheet's groups of rows or of columns, and whether the lines that sum them up are before them.
pub(super) fn read(s: &Sheet, rows: bool) -> (Vec<Group>, bool) {
    (groups(&lines_of(s, rows)), summary_first(s.origin.get(), rows))
}

/// Puts `n` rows just inserted at `at` in the groups the rows on both sides of them are in.
pub(super) fn fill(s: &mut Sheet, at: u32, n: i64) {
    let Some(above) = at.checked_sub(1).filter(|_| n > 0) else { return };
    let of = |s: &Sheet, row: u32| {
        let i = s.rows.binary_search_by_key(&row, |r| r.index).ok()?;
        s.rows[i].origin.get().map(level)
    };
    let below = u32::try_from(i64::from(at) + n).unwrap_or(u32::MAX);
    let Some(level) = of(s, above).min(of(s, below)).filter(|&l| l > 0) else { return };
    let el = Origin::new(Element::new(ns::X, "row").with_attr("", "outlineLevel", level.to_string()));
    let new: Vec<_> = (at..below).map(|row| (row, None, Some(el.clone()))).collect();
    super::commands::put_rows(s, &new, false);
}

/// Says how deep each sheet's groups go, which Excel makes room for them by, and gives back the markup of
/// those it changed. It's only for the file: rows someone else deletes would change it under an edit.
pub(super) fn say_depths(sheets: &mut [Sheet]) -> Vec<(usize, Origin)> {
    let mut was = Vec::new();
    for (i, s) in sheets.iter_mut().enumerate() {
        let format = s.origin.get().and_then(|r| r.child(ns::X, "sheetFormatPr"));
        let depths = [("outlineLevelRow", true), ("outlineLevelCol", false)].map(|(name, rows)| {
            let said = format.and_then(|f| f.attr(name)).and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
            (name, said, lines_of(s, rows).values().map(|l| l.level).max().unwrap_or(0))
        });
        if depths.iter().all(|(_, said, is)| said == is) {
            continue;
        }
        // Excel asks for the height.
        let mut el = format.cloned().unwrap_or_else(|| Element::new(ns::X, "sheetFormatPr").with_attr("", "defaultRowHeight", "15"));
        for (name, _, is) in depths {
            match is {
                0 => _ = el.remove_attr("", name),
                n => el.set_attr("", name, n.to_string()),
            }
        }
        let mut root = s.origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
        root.place(el, crate::rules::WORKSHEET);
        was.push((i, std::mem::replace(&mut s.origin, Origin::new(root))));
    }
    was
}

impl SheetsView {
    /// Puts rows or columns in a group, or takes them out of their innermost one.
    pub fn group_lines(&mut self, sheet: usize, rows: bool, which: RangeInclusive<u32>, group: bool) -> Result<(), String> {
        let count = self.line_count(sheet, rows)?;
        let (from, to) = (*which.start(), (*which.end()).min(count.saturating_sub(1)));
        // All of them would leave nothing to fold them with.
        if from > to || group && from == 0 && to + 1 >= count {
            return Err(format!("Select the {} to group first.", if rows { "rows" } else { "columns" }));
        }
        self.change_outline(sheet, rows, |now, _| {
            if group {
                if now.range(from..=to).any(|(_, l)| l.level >= MAX_LEVEL) {
                    return Err(format!("Groups go {MAX_LEVEL} deep at most."));
                }
                (from..=to).for_each(|i| now.entry(i).or_default().level += 1);
                return Ok(());
            }
            let folded: Vec<Group> = groups(now).into_iter().filter(|g| g.folded).collect();
            for (i, l) in now.range_mut(from..=to).filter(|(_, l)| l.level > 0) {
                l.level -= 1;
                // One that was folded away with it shows, unless a group it's still in is folded.
                let mut around = folded.iter().filter(|g| g.lines().contains(i));
                l.hidden &= !around.clone().any(|g| g.level == l.level + 1) || around.any(|g| g.level <= l.level);
            }
            Ok(())
        })
    }

    /// Folds the group at `level` that starts at `start`, or opens it.
    pub fn fold_group(&mut self, sheet: usize, rows: bool, level: u8, start: u32, fold: bool) -> Result<(), String> {
        self.change_outline(sheet, rows, |now, first| {
            let all = groups(now);
            let Some(group) = all.iter().find(|g| g.level == level && g.start == start) else { return Err("That group is gone.".into()) };
            // Those in it that stay folded: their summary says so, where it's not this one's too.
            let own = group.summary(rows, first);
            let inside = all.iter().filter(|g| g.level > level && group.lines().contains(&g.start) && g.summary(rows, first) != own);
            let says = |g: &&Group| g.summary(rows, first).and_then(|i| now.get(&i)).is_some_and(|l| l.collapsed);
            let still: Vec<Group> = inside.filter(says).copied().collect();
            for i in group.lines() {
                now.entry(i).or_default().hidden = fold || still.iter().any(|g| g.lines().contains(&i));
            }
            if let Some(i) = own {
                now.entry(i).or_default().collapsed = fold;
            }
            Ok(())
        })
    }

    /// Folds every group at `level` or deeper, and opens the others.
    pub fn show_levels(&mut self, sheet: usize, rows: bool, level: u8) -> Result<(), String> {
        self.change_outline(sheet, rows, |now, first| {
            for g in groups(now) {
                if let Some(i) = g.summary(rows, first) {
                    now.entry(i).or_default().collapsed = g.level >= level;
                }
            }
            now.values_mut().filter(|l| l.level > 0).for_each(|l| l.hidden = l.level >= level);
            Ok(())
        })
    }

    fn line_count(&mut self, sheet: usize, rows: bool) -> Result<u32, String> {
        self.editable_rules()?;
        if self.sheets().get(sheet).is_none() {
            return Err("That sheet is gone".into());
        }
        let grid = self.grid(sheet);
        Ok(if rows { grid.rows } else { grid.cols })
    }

    /// Takes every row and column of a sheet out of its groups.
    pub fn clear_outline(&mut self, sheet: usize) -> Result<(), String> {
        self.outline_both(sheet, |_, now, _| {
            loosen(now, |_| true);
            Ok(())
        })
    }

    /// Groups the rows and columns that formulas in `area`, or anywhere in the sheet, total, in place of the
    /// groups there. A total is after what it adds up unless the sheet says before, or has them only there.
    pub fn auto_outline(&mut self, sheet: usize, area: Option<Range>) -> Result<(), String> {
        self.line_count(sheet, true)?;
        let area = area.unwrap_or(Range { start: CellRef::new(0, 0), end: CellRef::new(crate::MAX_ROWS - 1, crate::MAX_COLS - 1) });
        let formulas = self.totals_in(sheet, area);
        let found = [true, false].map(|rows| {
            let first = summary_first(self.sheets()[sheet].origin.get(), rows);
            let spans = [first, !first].map(|first| (first, totalled(&self.sheets()[sheet], &formulas, area, rows, first)));
            spans.into_iter().find(|(_, spans)| !spans.is_empty())
        });
        if found.iter().all(Option::is_none) {
            return Err("No formulas here add up other rows or columns.".into());
        }
        let before = self.sel;
        let mut steps = Vec::new();
        for (rows, found) in [true, false].into_iter().zip(found) {
            if let Some((first, _)) = &found {
                steps.extend(self.summarize(sheet, rows, *first));
            }
            let (from, to) = if rows { (area.start.row, area.end.row) } else { (area.start.col, area.end.col) };
            // And what they add up outside it.
            let spans = found.iter().flat_map(|f| &f.1);
            let (from, to) = spans.fold((from, to), |(from, to), &(a, b)| (from.min(a), to.max(b)));
            steps.extend(self.outline_steps(sheet, rows, |now, _| {
                loosen(now, |i| (from..=to).contains(&i));
                for (a, b) in found.into_iter().flat_map(|f| f.1) {
                    (a..=b).for_each(|i| {
                        let l = now.entry(i).or_default();
                        l.level = (l.level + 1).min(MAX_LEVEL);
                    });
                }
                Ok(())
            })?);
        }
        self.made_outline(sheet, steps, before);
        Ok(())
    }

    /// Says whether the rows or columns that sum groups up are before them. One that says its group is folded
    /// passes that on.
    pub fn set_summary(&mut self, sheet: usize, rows: bool, first: bool) -> Result<(), String> {
        self.line_count(sheet, rows)?;
        let before = self.sel;
        let mut steps: Vec<CStep> = self.summarize(sheet, rows, first).into_iter().collect();
        if !steps.is_empty() {
            steps.extend(self.outline_steps(sheet, rows, |now, first| {
                let says = |g: &Group| g.summary(rows, !first).and_then(|i| now.get(&i)).is_some_and(|l| l.collapsed);
                let folded: Vec<Group> = groups(now).into_iter().filter(says).collect();
                now.values_mut().for_each(|l| l.collapsed = false);
                for i in folded.iter().filter_map(|g| g.summary(rows, first)) {
                    now.entry(i).or_default().collapsed = true;
                }
                Ok(())
            })?);
        }
        self.made_outline(sheet, steps, before);
        Ok(())
    }

    /// [`Self::set_summary`] in the sheet's own markup, as a step already done. None when it says so already.
    pub(super) fn summarize(&mut self, sheet: usize, rows: bool, first: bool) -> Option<CStep> {
        let s = self.sheets_mut().get_mut(sheet)?;
        if summary_first(s.origin.get(), rows) == first {
            return None;
        }
        let (before_origin, size) = (s.origin.clone(), s.size);
        let mut root = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
        let mut props = root.child(ns::X, "sheetPr").cloned().unwrap_or_else(|| Element::new(ns::X, "sheetPr"));
        let mut outline = props.child(ns::X, "outlinePr").cloned().unwrap_or_else(|| Element::new(ns::X, "outlinePr"));
        let name = if rows { "summaryBelow" } else { "summaryRight" };
        match first {
            true => outline.set_attr("", name, "0"),
            false => _ = outline.remove_attr("", name),
        }
        props.remove_children(ns::X, "outlinePr");
        if !outline.attrs.is_empty() {
            // After the tab's color.
            let at = props.children.iter().position(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "tabColor")));
            props.children.insert(at.unwrap_or(props.children.len()), Node::Element(outline));
        }
        if props.attrs.is_empty() && props.children.is_empty() {
            root.remove_children(ns::X, "sheetPr");
        } else {
            root.place(props, crate::rules::WORKSHEET);
        }
        s.origin = Origin::new(root);
        Some(CStep::SheetMeta { sheet, before_origin, after_origin: s.origin.clone(), before_size: size, after_size: size })
    }

    /// Changes a sheet's groups of rows and of columns through `f`, as one step.
    fn outline_both(
        &mut self,
        sheet: usize,
        mut f: impl FnMut(bool, &mut BTreeMap<u32, Line>, bool) -> Result<(), String>,
    ) -> Result<(), String> {
        let before = self.sel;
        let mut steps = self.outline_steps(sheet, true, |now, first| f(true, now, first))?;
        steps.extend(self.outline_steps(sheet, false, |now, first| f(false, now, first))?);
        self.made_outline(sheet, steps, before);
        Ok(())
    }

    fn made_outline(&mut self, sheet: usize, steps: Vec<CStep>, before: super::SheetSel) {
        if !steps.is_empty() {
            self.changed(Some(sheet));
            self.record(steps, before);
        }
    }

    /// The formulas in `area` that may total something, with what they refer to on their own sheet.
    fn totals_in(&self, sheet: usize, area: Range) -> Vec<(CellRef, Vec<Range>)> {
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        let rows = s.rows.iter().filter(|r| (area.start.row..=area.end.row).contains(&r.index));
        let cells = rows.flat_map(|r| r.cells.iter().map(|c| (CellRef::new(r.index, c.col), c)));
        let formulas = cells.filter(|(at, c)| (area.start.col..=area.end.col).contains(&at.col) && crate::cell_has_formula(c));
        formulas
            .filter_map(|(at, _)| {
                let expr = crate::formula::parse(&crate::formula(&self.doc, sheet, at)?).ok()?;
                let mut refs = Refs::default();
                refs.collect(&expr, &s.name)?;
                // Adding cells one by one counts too, and working something out from them doesn't.
                let adds = refs.ranges.is_empty() && refs.adds && refs.cells.len() > 1;
                let refs = if adds { refs.cells } else { refs.ranges };
                (!refs.is_empty()).then_some((at, refs))
            })
            .collect()
    }

    /// Changes what a sheet's rows or columns say about their groups through `f`, as one step. It gets the
    /// lines in a group or beside one, and whether the ones that sum groups up are before them.
    fn change_outline(
        &mut self,
        sheet: usize,
        rows: bool,
        f: impl FnOnce(&mut BTreeMap<u32, Line>, bool) -> Result<(), String>,
    ) -> Result<(), String> {
        let before = self.sel;
        let steps = self.outline_steps(sheet, rows, f)?;
        self.made_outline(sheet, steps, before);
        Ok(())
    }

    /// [`Self::change_outline`], as steps already done.
    fn outline_steps(
        &mut self,
        sheet: usize,
        rows: bool,
        f: impl FnOnce(&mut BTreeMap<u32, Line>, bool) -> Result<(), String>,
    ) -> Result<Vec<CStep>, String> {
        self.line_count(sheet, rows)?;
        let s = &self.sheets()[sheet];
        let first = summary_first(s.origin.get(), rows);
        let was = lines_of(s, rows);
        let mut now = was.clone();
        f(&mut now, first)?;
        // A line only says a group beside it is folded while there is one.
        let ends: HashSet<u32> = groups(&now).iter().filter(|g| g.folded).filter_map(|g| g.summary(rows, first)).collect();
        now.iter_mut().for_each(|(i, l)| l.collapsed &= ends.contains(i));
        let changed: BTreeSet<u32> = now.keys().chain(was.keys()).copied().collect();
        let filtered = match (rows, changed.first(), changed.last()) {
            (true, Some(&a), Some(&b)) => self.left_out(sheet, a..=b),
            _ => HashSet::new(),
        };
        let edit = |i: u32, el: &mut Element, size: &(&str, &str)| {
            let (old, new) = (line(el, size), now.get(&i).copied().unwrap_or_default());
            if old.level != new.level {
                match new.level {
                    0 => _ = el.remove_attr("", "outlineLevel"),
                    n => el.set_attr("", "outlineLevel", n.to_string()),
                }
            }
            if old.collapsed != new.collapsed {
                match new.collapsed {
                    false => _ = el.remove_attr("", "collapsed"),
                    true => el.set_attr("", "collapsed", "1"),
                }
            }
            // One that wasn't in a group is hidden for its own reasons, and so is one a filter hides.
            if old.level > 0 && old.hidden != new.hidden && (new.hidden || !filtered.contains(&i)) {
                set_hidden(el, size, new.hidden);
            }
        };

        let mut steps = Vec::new();
        if rows {
            steps = self.edit_rows(sheet, changed.iter().copied(), |i, el| edit(i, el, &SIZE_OF_ROW));
        } else {
            let unit = CharWidth::of(&self.doc);
            let (before_origin, size) = (self.sheets()[sheet].origin.clone(), self.sheets()[sheet].size);
            let old = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
            let mut root = old.clone();
            let usual = office_core::model::format_number(lines::default_chars(Some(&root), unit));
            let mut runs: Vec<(Line, u32, u32)> = Vec::new();
            for &i in &changed {
                let l = now.get(&i).copied().unwrap_or_default();
                match runs.last_mut() {
                    Some((like, _, to)) if *like == l && *to + 1 == i => *to = i,
                    _ => runs.push((l, i, i)),
                }
            }
            for (_, from, to) in runs {
                lines::edit_columns(&mut root, unit, from, to, |c| {
                    edit(from, c, &SIZE_OF_COLUMN);
                    // Excel asks for a width.
                    if c.attr("width").is_none() {
                        c.set_attr("", "width", usual.clone());
                    }
                });
            }
            lines::join_columns(&mut root);
            if old != root {
                let after_origin = Origin::new(root);
                self.sheets_mut()[sheet].origin = after_origin.clone();
                steps.push(CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size });
            }
        }
        Ok(steps)
    }
}

/// Takes lines out of all their groups. What was folded away with one shows.
fn loosen(now: &mut BTreeMap<u32, Line>, which: impl Fn(u32) -> bool) {
    // Without those in another that's folded too, so they're apart and in order.
    let mut folded: Vec<Group> = Vec::new();
    for g in groups(now).into_iter().filter(|g| g.folded) {
        if folded.last().is_none_or(|last| g.start > last.end) {
            folded.push(g);
        }
    }
    for (&i, l) in now.iter_mut().filter(|(i, _)| which(**i)) {
        l.hidden &= l.level == 0 || !folded_in(&folded, i);
        (l.level, l.collapsed) = (0, false);
    }
}

/// What a formula refers to on its own sheet, called `sheet`.
#[derive(Default)]
struct Refs {
    ranges: Vec<Range>,
    cells: Vec<Range>,
    /// It does nothing but add.
    adds: bool,
}

impl Refs {
    /// None when it refers to whole rows or columns.
    fn collect(&mut self, expr: &Expr, sheet: &str) -> Option<()> {
        self.adds = true;
        let mut left = vec![expr];
        while let Some(expr) = left.pop() {
            match expr {
                Expr::Ref(r) if r.sheet.as_ref().is_none_or(|s| s.eq_ignore_ascii_case(sheet)) => {
                    let cell = |p: &RefPart| Some(CellRef::new(p.row?, p.col?));
                    let start = cell(&r.start)?;
                    match &r.end {
                        Some(end) => {
                            let end = cell(end)?;
                            let (rows, cols) =
                                ((start.row.min(end.row), start.row.max(end.row)), (start.col.min(end.col), start.col.max(end.col)));
                            self.ranges.push(Range { start: CellRef::new(rows.0, cols.0), end: CellRef::new(rows.1, cols.1) });
                        }
                        None => self.cells.push(Range { start, end: start }),
                    }
                }
                Expr::Binary(op, a, b) => {
                    self.adds &= *op == Op::Add;
                    left.extend([&**a, &**b]);
                }
                Expr::Neg(a) | Expr::Percent(a) => {
                    self.adds = false;
                    left.push(a);
                }
                Expr::Call(_, args) => {
                    self.adds = false;
                    left.extend(args);
                }
                _ => {}
            }
        }
        Some(())
    }
}

/// The runs of rows or columns that `formulas` total, inner ones first, with the totals before them or after.
fn totalled(s: &Sheet, formulas: &[(CellRef, Vec<Range>)], area: Range, rows: bool, first: bool) -> Vec<(u32, u32)> {
    let line = |c: CellRef| if rows { c.row } else { c.col };
    let across = |c: CellRef| if rows { c.col } else { c.row };
    // Each total's line, and what it adds up: cells in line with it, none of them beside it.
    let mut totals: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    for (at, refs) in formulas {
        if refs
            .iter()
            .any(|r| (line(r.start)..=line(r.end)).contains(&line(*at)) || across(r.start) != across(*at) || across(r.end) != across(*at))
        {
            continue;
        }
        let from = refs.iter().map(|r| line(r.start)).min().unwrap_or(0);
        let to = refs.iter().map(|r| line(r.end)).max().unwrap_or(0);
        if if first { from > line(*at) } else { to < line(*at) } {
            let all = totals.entry(line(*at)).or_insert((from, to));
            *all = (all.0.min(from), all.1.max(to));
        }
    }
    let filled: BTreeSet<u32> = {
        let there = s.rows.iter().filter(|r| (area.start.row..=area.end.row).contains(&r.index));
        let cells = there.flat_map(|r| r.cells.iter().filter(|c| !c.value.is_empty()).map(|c| CellRef::new(r.index, c.col)));
        cells.filter(|c| (area.start.col..=area.end.col).contains(&c.col)).map(line).collect()
    };
    // As if they were all after what they add up.
    let turn = |i: u32| if first { -i64::from(i) } else { i64::from(i) };
    let mut order: Vec<(i64, i64, i64)> =
        totals.iter().map(|(&at, &(from, to))| (turn(at), turn(from).min(turn(to)), turn(from).max(turn(to)))).collect();
    order.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (k, &(at, from, to)) in order.iter().enumerate() {
        // Nothing but other totals comes between.
        let between = |i: i64| !filled.contains(&(i.unsigned_abs() as u32)) || totals.contains_key(&(i.unsigned_abs() as u32));
        if !(to + 1..at).all(between) {
            continue;
        }
        // A total among them brings along what it adds up.
        let inside = order[..k].iter().rev().take_while(|t| t.0 >= from).map(|t| t.1).min().unwrap_or(from);
        let start = out.iter().rev().take_while(|g| g.1 >= inside.min(from)).map(|g| g.0).min().unwrap_or(from).min(from).min(inside);
        out.push((start, at - 1));
    }
    let back = |i: i64| i.unsigned_abs() as u32;
    out.into_iter().map(|(a, b)| (back(a).min(back(b)), back(a).max(back(b)))).collect()
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind};

    use super::*;

    fn book() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        for row in 0..12 {
            v.set_input(0, CellRef::new(row, 0), &(row + 1).to_string());
        }
        v
    }

    /// The groups as `level:first-last`, with `+` for a folded one.
    fn shown(v: &mut SheetsView, rows: bool) -> String {
        let g = v.grid(0);
        let list = if rows { &g.row_groups } else { &g.col_groups };
        let one = |g: &Group| format!("{}:{}-{}{}", g.level, g.start, g.end, if g.folded { "+" } else { "" });
        list.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    fn hidden(v: &mut SheetsView) -> Vec<u32> {
        v.grid(0).heights.iter().filter(|h| h.1 == 0.0).map(|h| h.0).collect()
    }

    fn saved(v: &mut SheetsView) -> String {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap()
    }

    #[test]
    fn groups_nest_fold_and_open() {
        let mut v = book();
        let before = saved(&mut v);
        v.group_lines(0, true, 1..=8, true).unwrap();
        v.group_lines(0, true, 2..=4, true).unwrap();
        assert_eq!(shown(&mut v, true), "1:1-8 2:2-4");
        v.fold_group(0, true, 2, 2, true).unwrap();
        v.fold_group(0, true, 1, 1, true).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), hidden(&mut v)), ("1:1-8+ 2:2-4+", (1..=8).collect()));
        let xml = saved(&mut v);
        for part in [r#"outlineLevelRow="2""#, r#"r="10""#, r#"collapsed="1""#] {
            assert!(xml.contains(part), "{part} {xml}");
        }
        // The inner one is still folded once the outer one opens, after a trip through a file too.
        let mut v = SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap();
        v.fold_group(0, true, 1, 1, false).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), hidden(&mut v)), ("1:1-8 2:2-4+", vec![2, 3, 4]));
        v.show_levels(0, true, 3).unwrap();
        assert!(hidden(&mut v).is_empty());
        v.show_levels(0, true, 1).unwrap();
        assert_eq!(hidden(&mut v), (1..=8).collect::<Vec<_>>());
        // Taking them all out shows what was folded and leaves nothing behind.
        v.group_lines(0, true, 0..=9, false).unwrap();
        v.group_lines(0, true, 0..=9, false).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), hidden(&mut v)), ("", vec![]));
        let xml = saved(&mut v);
        assert!(!xml.contains("outlineLevel") && !xml.contains("collapsed") && !xml.contains("hidden"), "{xml}");
        assert!(!before.contains("outlineLevel"));
    }

    #[test]
    fn groups_that_share_a_summary_open_together() {
        let mut v = book();
        v.group_lines(0, true, 1..=8, true).unwrap();
        v.group_lines(0, true, 5..=8, true).unwrap();
        v.fold_group(0, true, 1, 1, true).unwrap();
        v.fold_group(0, true, 1, 1, false).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), hidden(&mut v)), ("1:1-8 2:5-8", vec![]));
        // One hidden by hand stays so when the open group it's in goes.
        v.hide_lines(0, true, 6..=6, true).unwrap();
        v.group_lines(0, true, 1..=8, false).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), hidden(&mut v)), ("1:5-8", vec![6]));
    }

    #[test]
    fn an_outline_follows_the_totals() {
        let mut v = SheetsView::blank(Kind::Sheets);
        let rows = [
            ["Item", "Jan", "Feb", "Q1"],
            ["a", "1", "2", "=SUM(B2:C2)"],
            ["b", "3", "4", "=SUM(B3:C3)"],
            ["East", "=SUM(B2:B3)", "=SUM(C2:C3)", "=SUM(D2:D3)"],
            ["c", "5", "6", "=SUM(B5:C5)"],
            ["d", "7", "8", "=SUM(B6:C6)"],
            ["West", "=SUM(B5:B6)", "=SUM(C5:C6)", "=B7*2"],
            ["All", "=B4+B7", "=C4+C7", "=D4+D7"],
        ];
        let put = |v: &mut SheetsView, rows: &[[&str; 4]]| {
            for (r, row) in rows.iter().enumerate() {
                row.iter().enumerate().for_each(|(c, text)| v.set_input(0, CellRef::new(r as u32, c as u32), text));
            }
        };
        put(&mut v, &rows);
        v.auto_outline(0, None).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), shown(&mut v, false).as_str()), ("1:1-6 2:1-2 2:4-5", "1:1-2"));
        v.fold_group(0, true, 1, 1, true).unwrap();
        // Again it's the same, with everything showing, and so is one part of it.
        v.auto_outline(0, None).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), hidden(&mut v)), ("1:1-6 2:1-2 2:4-5", vec![]));
        v.fold_group(0, true, 2, 1, true).unwrap();
        v.clear_outline(0).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), shown(&mut v, false).as_str(), hidden(&mut v)), ("", "", vec![]));
        v.auto_outline(0, Some(Range::parse("A2:D4").unwrap())).unwrap();
        assert_eq!(shown(&mut v, true), "1:1-2");
        // Selecting only a total groups what it adds up, once.
        for _ in 0..2 {
            v.auto_outline(0, Some(Range::parse("A4:D4").unwrap())).unwrap();
            assert_eq!(shown(&mut v, true), "1:1-2");
        }
        // With the totals over what they add up, it says so.
        let mut v = SheetsView::blank(Kind::Sheets);
        put(
            &mut v,
            &[
                ["All", "=B2+B5", "", ""],
                ["East", "=SUM(B3:B4)", "", ""],
                ["a", "1", "", ""],
                ["b", "2", "", ""],
                ["West", "=SUM(B6:B7)", "", ""],
                ["c", "3", "", ""],
                ["d", "4", "", ""],
            ],
        );
        v.auto_outline(0, None).unwrap();
        assert_eq!((shown(&mut v, true).as_str(), v.grid(0).summary_above), ("1:1-6 2:2-3 2:5-6", true));
        assert!(saved(&mut v).contains(r#"<outlinePr summaryBelow="0"/>"#));
        // A running total, or a price times a count, totals nothing.
        let mut v = SheetsView::blank(Kind::Sheets);
        put(&mut v, &[["1", "2", "=A1*B1", "=C1"], ["3", "4", "=A2*B2", "=D1+C2"], ["5", "6", "=A3*B3", "=D2+C3"]]);
        assert!(v.auto_outline(0, None).is_err());
    }

    #[test]
    fn a_folded_group_stays_folded_when_its_summary_moves() {
        let mut v = book();
        v.group_lines(0, true, 2..=4, true).unwrap();
        v.fold_group(0, true, 1, 2, true).unwrap();
        let before = saved(&mut v);
        v.set_summary(0, true, true).unwrap();
        let xml = saved(&mut v);
        assert!(v.grid(0).summary_above && xml.contains(r#"<row collapsed="1" r="2">"#), "{xml}");
        assert_eq!(xml.matches("collapsed").count(), 1);
        v.set_summary(0, true, false).unwrap();
        assert_eq!(saved(&mut v), before);
        v.undo();
        assert!(v.grid(0).summary_above);
    }

    #[test]
    fn columns_group_the_same_way_and_undo_in_one_step() {
        let mut v = book();
        v.set_column_width(0, 2, Some(200.0));
        let before = saved(&mut v);
        v.group_lines(0, false, 1..=3, true).unwrap();
        v.fold_group(0, false, 1, 1, true).unwrap();
        assert_eq!((shown(&mut v, false).as_str(), v.grid(0).width(2)), ("1:1-3+", 0.0));
        v.fold_group(0, false, 1, 1, false).unwrap();
        assert_eq!(v.grid(0).width(2), 200.0);
        for _ in 0..3 {
            v.undo();
        }
        assert_eq!(saved(&mut v), before);
    }

    #[test]
    fn rows_put_in_a_group_are_in_it() {
        let mut v = book();
        v.group_lines(0, true, 2..=5, true).unwrap();
        v.shift_rows(0, 4, 2);
        assert_eq!(shown(&mut v, true), "1:2-7");
        v.shift_rows(0, 2, 1);
        assert_eq!(shown(&mut v, true), "1:3-8", "one above it isn't");
        v.shift_rows(0, 3, -6);
        assert_eq!(shown(&mut v, true), "");
        assert!(!saved(&mut v).contains("outlineLevel"));
        for _ in 0..3 {
            v.undo();
        }
        assert_eq!(shown(&mut v, true), "1:2-5");
        v.group_lines(0, false, 1..=2, true).unwrap();
        v.set_column_width(0, 1, Some(0.0));
        v.shift_cols(0, 2, 1);
        assert_eq!(shown(&mut v, false), "1:1-3");
        v.fold_group(0, false, 1, 1, true).unwrap();
        v.fold_group(0, false, 1, 1, false).unwrap();
        let xml = saved(&mut v);
        assert!(xml.matches("<col ").count() == xml.matches(" width=").count(), "{xml}");
    }

    #[test]
    fn what_cant_be_grouped_says_so() {
        let mut v = book();
        for _ in 0..7 {
            v.group_lines(0, true, 1..=2, true).unwrap();
        }
        assert!(v.group_lines(0, true, 1..=2, true).unwrap_err().contains("7 deep"));
        assert!(v.group_lines(0, true, 0..=u32::MAX - 1, true).is_err(), "every row");
        assert!(v.fold_group(0, true, 1, 9, true).is_err());
        assert!(SheetsView::blank(Kind::Csv).group_lines(0, true, 1..=2, true).is_err());
    }

    #[test]
    fn rows_hidden_by_a_filter_or_by_hand_stay_so() {
        let mut v = book();
        v.toggle_filter(0, office_core::model::Range::parse("A1:A12").unwrap()).unwrap();
        v.set_filter(0, CellRef::new(0, 0), &["4".to_string()], None).unwrap();
        v.hide_lines(0, true, 20..=20, true).unwrap();
        v.group_lines(0, true, 2..=5, true).unwrap();
        v.fold_group(0, true, 1, 2, true).unwrap();
        v.fold_group(0, true, 1, 2, false).unwrap();
        assert_eq!(hidden(&mut v), [3, 20]);
        v.group_lines(0, true, 19..=21, true).unwrap();
        v.hide_lines(0, false, 2..=2, true).unwrap();
        v.group_lines(0, false, 1..=3, true).unwrap();
        assert_eq!((hidden(&mut v), v.grid(0).width(2)), (vec![3, 20], 0.0));
    }
}
