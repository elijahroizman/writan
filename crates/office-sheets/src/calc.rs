//! Persistent incremental calculation engine and static cycle pre-check.
//!
//! Keeps parsed formula ASTs, reverse cell & range dependency indexes, and volatile/dynamic
//! roots across edits on [`crate::view::SheetsView`] so editing a cell only re-evaluates the
//! formulas that transitively depend on it (plus volatiles/dynamic formulas).
//!
//! Defined names count as the ranges they refer to, and whole rows and columns as the range of
//! the sheet they cover, so a formula that uses them is worked out again only when a cell it
//! can read changes.
//!
//! Also finds, at open time, the only formulas that can be in a circular reference: those in a
//! cycle of the static reference graph, and those with dynamic references (unresolved tables,
//! INDIRECT/OFFSET, or range operators on worked-out references). Checking just those, and
//! what they read, finds every circular reference without evaluating the whole workbook.

use std::rc::Rc;

use office_core::model::{Body, CellRef, Document, SheetCell, Value};
use office_engine::{FxBuildHasher, FxHashMap};

use crate::formula::{self, Expr, Op};
use crate::tables::Table;
use crate::{cell_has_formula, CellKey, FxHashSet, SheetFormulas};

/// A rectangle `(r0, r1, c0, c1)` inclusive on a single sheet.
pub(crate) type Rect = (u32, u32, u32, u32);

/// Extracted static dependencies of a single formula cell.
#[derive(Clone, Default)]
struct StaticDeps {
    cells: Vec<CellKey>,
    ranges: Vec<(usize, Rect)>,
    /// True if this formula must always re-evaluate on every recalc (volatiles, unresolvable
    /// sheet names, or dynamic refs).
    always_dirty: bool,
    /// True if this formula referenced a sheet name that did not exist when deps were extracted.
    unresolved_sheet: bool,
    /// True if this formula can reach cells outside `cells`/`ranges` (unresolved tables, dynamic range
    /// operators, INDIRECT/OFFSET), preventing static-only cycle proofs.
    dynamic_ref: bool,
    /// Whether what it comes to depends on which rows are hidden (SUBTOTAL, AGGREGATE).
    hidden_rows: bool,
}

/// Maps a sheet index across a tab move from `from` to `to`.
pub(crate) fn remap_moved_sheet(idx: usize, from: usize, to: usize) -> usize {
    if idx == from {
        to
    } else if from < to && idx > from && idx <= to {
        idx - 1
    } else if to < from && idx >= to && idx < from {
        idx + 1
    } else {
        idx
    }
}

/// The ranges formulas read on one sheet, with the formulas reading each, and the ranges
/// indexed so a changed cell finds the ones it's in without testing every range on the sheet.
#[derive(Clone, Default)]
struct SheetRanges {
    deps: FxHashMap<Rect, Vec<CellKey>>,
    /// Ranges at most [`NARROW`] columns wide, under each column they cover.
    by_col: FxHashMap<u32, Vec<Rect>>,
    /// Other ranges at most [`NARROW`] rows tall (whole rows among them), under each row.
    by_row: FxHashMap<u32, Vec<Rect>>,
    /// The rest.
    wide: Vec<Rect>,
}

/// How many columns (or rows) a range may span and still be indexed by column (or row).
const NARROW: u32 = 16;

impl SheetRanges {
    fn add(&mut self, rect: Rect, key: CellKey) {
        let list = self.deps.entry(rect).or_default();
        if list.is_empty() {
            let (r0, r1, c0, c1) = rect;
            if c1 - c0 < NARROW {
                (c0..=c1).for_each(|c| self.by_col.entry(c).or_default().push(rect));
            } else if r1 - r0 < NARROW {
                (r0..=r1).for_each(|r| self.by_row.entry(r).or_default().push(rect));
            } else {
                self.wide.push(rect);
            }
        }
        list.push(key);
    }

    fn remove(&mut self, rect: Rect, key: CellKey) {
        let Some(list) = self.deps.get_mut(&rect) else { return };
        list.retain(|&k| k != key);
        if !list.is_empty() {
            return;
        }
        self.deps.remove(&rect);
        let (r0, r1, c0, c1) = rect;
        let drop = |index: &mut FxHashMap<u32, Vec<Rect>>, at: u32| {
            if let Some(v) = index.get_mut(&at) {
                v.retain(|&x| x != rect);
                if v.is_empty() {
                    index.remove(&at);
                }
            }
        };
        if c1 - c0 < NARROW {
            (c0..=c1).for_each(|c| drop(&mut self.by_col, c));
        } else if r1 - r0 < NARROW {
            (r0..=r1).for_each(|r| drop(&mut self.by_row, r));
        } else {
            self.wide.retain(|&x| x != rect);
        }
    }

    /// Moves the ranges that hold row `r` from `unfound` to `found`. `unfound` starts as the ranges
    /// of the row's column (`by_col`), so that a column of changed cells doesn't test every running
    /// total over it once per cell.
    fn take_holding(r: u32, unfound: &mut Vec<Rect>, found: &mut Vec<Rect>) {
        unfound.retain(|&rect| {
            let holds = (rect.0..=rect.1).contains(&r);
            if holds {
                found.push(rect);
            }
            !holds
        });
    }

    /// The ranges not in `by_col` that hold the cell at `(r, c)`.
    fn holding(&self, r: u32, c: u32) -> impl Iterator<Item = Rect> + '_ {
        let row = self.by_row.get(&r).into_iter().flatten();
        row.chain(&self.wide).copied().filter(move |&(r0, r1, c0, c1)| r >= r0 && r <= r1 && c >= c0 && c <= c1)
    }
}

/// A sheet's formulas by column: their rows, sorted, and skip pointers past finished ones.
type ColumnFormulas = FxHashMap<u32, (Vec<u32>, Vec<usize>)>;

/// A defined name as the dependency graph reads it: its scope and parsed formula.
struct GraphName {
    name: String,
    sheet: Option<usize>,
    expr: Expr,
}

/// How many defined names one formula's dependencies are followed through. Past it, the
/// formula is treated as reading anything (a name that names itself, or a very deep chain).
const MAX_NAME_EXPANSIONS: usize = 256;
/// Persistent calculation state cached on `SheetsView`.
pub(crate) struct CalcEngine {
    /// Parsed AST per formula cell.
    pub(crate) parsed: FxHashMap<CellKey, Rc<Expr>>,
    /// Forward static dependencies per formula cell (for O(1)-ish single-cell formula updates).
    forward: FxHashMap<CellKey, StaticDeps>,
    /// Reverse point dependencies: precedent cell -> dependent formula cells.
    cell_deps: FxHashMap<CellKey, Vec<CellKey>>,
    /// Reverse range dependencies per sheet, deduplicated by exact rectangle `(r0, r1, c0, c1)`.
    range_deps: Vec<SheetRanges>,
    /// Formula cells that always recalculate on edits (volatiles, dynamic refs, open refs).
    always_dirty: FxHashSet<CellKey>,
    /// Formula cells that referenced an unresolved sheet name when deps were extracted.
    unresolved_sheet_formulas: FxHashSet<CellKey>,
    /// Formulas with `dynamic_ref == true`.
    dynamic: FxHashSet<CellKey>,
    /// Defined names, parsed once, to follow formulas' references through them.
    names: Vec<GraphName>,
    /// Formulas that could be in a circular reference (see the module docs), sorted; `None`
    /// when none can.
    cycle_keys: Option<Vec<CellKey>>,
    /// Lowercased sheet name -> sheet index snapshot for this graph.
    sheet_names: FxHashMap<String, usize>,
    /// Cached Excel tables (avoids re-scanning the zip package on every recalc).
    pub(crate) tables: Vec<Table>,
    /// Formulas that were due to be worked out again but kept the result stored in the file,
    /// because they use something Writan can't work out or read a formula that does.
    pub(crate) kept: FxHashSet<CellKey>,
    /// Those of `kept` that nothing here has changed anything for since the file was opened. What
    /// they show is what the file says, so they aren't marked.
    untouched: FxHashSet<CellKey>,
    /// Formulas whose evaluation hit an obscure on-demand function before the second WASM loaded.
    pub(crate) deferred: FxHashSet<CellKey>,
    /// Array formulas, and the cells they fill.
    pub(crate) arrays: crate::Arrays,
    pub(crate) spills: crate::spill::Spills,
    /// Formulas that depend on which rows are hidden.
    hidden_rows: FxHashSet<CellKey>,
    /// Those that read whole columns or rows of several sheets, and which: they're as long as each
    /// other, though one sheet may be used further than another.
    across: FxHashMap<CellKey, Vec<usize>>,
}

impl CalcEngine {
    /// Builds the calculation graph for `doc` in a single pass, returning the engine and the list
    /// of formula cells whose stored value is currently empty (uncached).
    pub(crate) fn build(doc: &Document) -> (Self, Vec<CellKey>) {
        let Body::Workbook { sheets } = &doc.body else {
            return (Self::empty(), Vec::new());
        };
        let mut sheet_names: FxHashMap<String, usize> = FxHashMap::with_capacity_and_hasher(sheets.len(), FxBuildHasher);
        for (i, s) in sheets.iter().enumerate() {
            sheet_names.entry(s.name.to_ascii_lowercase()).or_insert(i);
        }
        let tables = doc.package.as_ref().map(|pkg| Table::read(pkg, sheets)).unwrap_or_default();
        let names = crate::excel(doc)
            .map(|x| {
                let local = x.names.iter().any(|n| n.sheet.is_some());
                let places = if local { crate::view::names::places(doc) } else { Vec::new() };
                // One whose sheet is gone is on none.
                let now = |s: usize| crate::view::names::sheet_now(&places, s).unwrap_or(usize::MAX);
                x.names
                    .iter()
                    .map(|n| (n, n.sheet.map(now)))
                    .map(|(n, sheet)| GraphName { name: n.name.to_ascii_lowercase(), sheet, expr: crate::parse_formula(&n.formula) })
                    .collect()
            })
            .unwrap_or_default();

        let est_formulas: usize =
            sheets.iter().map(|s| s.rows.iter().map(|r| r.cells.iter().filter(|c| cell_has_formula(c)).count()).sum::<usize>()).sum();

        let mut engine = Self {
            parsed: FxHashMap::with_capacity_and_hasher(est_formulas, FxBuildHasher),
            forward: FxHashMap::with_capacity_and_hasher(est_formulas, FxBuildHasher),
            cell_deps: FxHashMap::with_capacity_and_hasher(est_formulas, FxBuildHasher),
            range_deps: vec![SheetRanges::default(); sheets.len()],
            always_dirty: FxHashSet::default(),
            unresolved_sheet_formulas: FxHashSet::default(),
            dynamic: FxHashSet::default(),
            names,
            cycle_keys: None,
            sheet_names,
            tables,
            kept: FxHashSet::default(),
            untouched: FxHashSet::default(),
            deferred: FxHashSet::default(),
            arrays: crate::Arrays::default(),
            spills: Default::default(),
            hidden_rows: FxHashSet::default(),
            across: FxHashMap::default(),
        };
        let mut uncached = Vec::new();
        let mut sheet_formulas: Vec<Vec<(u32, u32)>> = vec![Vec::new(); sheets.len()];
        // Deduplicate identical formula text across sheets (common in multi-sheet models)
        // so identical formulas parse once and share one immutable Rc<Expr>.
        let mut parse_cache: FxHashMap<&str, Rc<Expr>> = FxHashMap::default();
        let mut parse = |text| {
            if let Some(cached) = parse_cache.get(text) {
                return Rc::clone(cached);
            }
            let parsed = Rc::new(crate::parse_formula(text));
            if parse_cache.len() < 16_384 {
                parse_cache.insert(text, Rc::clone(&parsed));
            }
            parsed
        };

        for (si, s) in sheets.iter().enumerate() {
            let mut reader = SheetFormulas::new(s);
            for row in &s.rows {
                for c in &row.cells {
                    if !cell_has_formula(c) {
                        continue;
                    }
                    let key = (si, row.index, c.col);
                    let expr = if let Some(text) = &c.formula {
                        // A follower can precede its leader in sheet order.
                        engine.parsed.entry(key).or_insert_with(|| parse(text.as_str()))
                    } else {
                        let Some((at, text)) = reader.leader(c) else { continue };
                        let leader = engine.parsed.entry((si, at.row, at.col)).or_insert_with(|| parse(text));
                        let dr = i64::from(row.index) - i64::from(at.row);
                        let dc = i64::from(c.col) - i64::from(at.col);
                        let shifted = match leader.shifted(dr, dc) {
                            Some(e) if e == **leader => Rc::clone(leader),
                            Some(e) => Rc::new(e),
                            None => {
                                let Ok(text) = formula::shift(text, dr, dc) else { continue };
                                Rc::new(crate::parse_formula(&text))
                            }
                        };
                        engine.parsed.entry(key).or_insert(shifted)
                    };
                    let deps = extract_deps(expr, key, &engine.sheet_names, &engine.names, &engine.tables);
                    engine.insert_deps(key, deps);
                    engine.arrays.note(key, c);
                    sheet_formulas[si].push((row.index, c.col));
                    // No stored result, so it has to be worked out. An empty `v` under `t="str"` may be a real
                    // empty text result, but writers that do not evaluate formulas (report generators such as
                    // ClosedXML or POI) write it for a result never worked out, so it is worked out too. If
                    // Writan can't, it stays the empty text it is in Excel (see [`stored_blank`]).
                    // An array that had no room is saved as #VALUE!, as older versions of Excel have no other.
                    let no_room = || matches!(&c.value, Value::Error(e) if &**e == "#VALUE!") && crate::spill::is_dynamic(c);
                    if c.value.is_empty() || no_room() {
                        uncached.push(key);
                    }
                }
            }
        }

        // Most workbooks are proven acyclic by the quick check; the rest list their candidates.
        if !engine.dynamic.is_empty() || engine.has_static_cycle(&sheet_formulas) {
            engine.cycle_keys = engine.cycle_candidates(&sheet_formulas);
        }
        (engine, uncached)
    }

    fn empty() -> Self {
        Self {
            parsed: FxHashMap::default(),
            forward: FxHashMap::default(),
            cell_deps: FxHashMap::default(),
            range_deps: Vec::new(),
            always_dirty: FxHashSet::default(),
            unresolved_sheet_formulas: FxHashSet::default(),
            dynamic: FxHashSet::default(),
            names: Vec::new(),
            cycle_keys: None,
            sheet_names: FxHashMap::default(),
            tables: Vec::new(),
            kept: FxHashSet::default(),
            untouched: FxHashSet::default(),
            deferred: FxHashSet::default(),
            arrays: crate::Arrays::default(),
            spills: Default::default(),
            hidden_rows: FxHashSet::default(),
            across: FxHashMap::default(),
        }
    }

    pub(crate) fn formula_count(&self) -> usize {
        self.parsed.len()
    }

    /// The formulas to work out to find every circular reference, or `None` when there can't be one.
    #[cfg(test)]
    pub(crate) fn cycle_keys(&self) -> Option<&[CellKey]> {
        self.cycle_keys.as_deref()
    }

    pub(crate) fn sheet_count(&self) -> usize {
        self.range_deps.len()
    }

    pub(crate) fn has_dynamic_refs(&self) -> bool {
        !self.dynamic.is_empty()
    }

    /// Registers a newly appended empty sheet at the end of the workbook without rebuilding
    /// parsed ASTs. Re-extracts dependencies for any formulas that previously referenced an
    /// unresolved sheet name and returns those keys for incremental recalculation.
    pub(crate) fn append_empty_sheet(&mut self, name: &str) -> Vec<CellKey> {
        let new_idx = self.range_deps.len();
        self.range_deps.push(SheetRanges::default());
        self.sheet_names.entry(name.to_ascii_lowercase()).or_insert(new_idx);
        if self.unresolved_sheet_formulas.is_empty() {
            return Vec::new();
        }
        let mut keys: Vec<CellKey> = self.unresolved_sheet_formulas.iter().copied().collect();
        keys.sort_unstable();
        for &key in &keys {
            let was_cycle = self.cycle_keys.as_ref().is_some_and(|c| c.binary_search(&key).is_ok());
            if let Some(expr) = self.parsed.get(&key).cloned() {
                self.insert_formula(key, expr);
                if was_cycle {
                    let c = self.cycle_keys.get_or_insert_with(Vec::new);
                    if let Err(i) = c.binary_search(&key) {
                        c.insert(i, key);
                    }
                }
            }
        }
        keys
    }

    /// Removes the last sheet when it is empty and unreferenced by any formula, keeping the
    /// calculation graph intact. Returns `false` if any formula may depend on the removed sheet.
    pub(crate) fn try_pop_unused_empty_sheet(&mut self, index: usize, name: &str) -> bool {
        if self.range_deps.len() != index + 1 || !self.dynamic.is_empty() {
            return false;
        }
        if !self.range_deps[index].deps.is_empty()
            || self.cell_deps.keys().any(|&(s, _, _)| s == index)
            || self.parsed.keys().any(|&(s, _, _)| s == index)
            || self.names.iter().any(|n| n.sheet == Some(index))
        {
            return false;
        }
        self.range_deps.pop();
        let lower = name.to_ascii_lowercase();
        if self.sheet_names.get(&lower).copied() == Some(index) {
            self.sheet_names.remove(&lower);
        }
        true
    }

    /// Remaps all sheet indices in place after moving tab `from` to tab `to`, keeping parsed
    /// ASTs and dependency edges intact without re-parsing formulas.
    pub(crate) fn move_sheet(&mut self, from: usize, to: usize) {
        if from == to || from >= self.range_deps.len() || to >= self.range_deps.len() {
            return;
        }
        let map = |s: usize| remap_moved_sheet(s, from, to);
        let map_key = |(s, r, c): CellKey| (map(s), r, c);

        self.parsed = self.parsed.drain().map(|(k, v)| (map_key(k), v)).collect();
        self.forward = self
            .forward
            .drain()
            .map(|(k, mut deps)| {
                for c in &mut deps.cells {
                    c.0 = map(c.0);
                }
                for (s, _) in &mut deps.ranges {
                    *s = map(*s);
                }
                (map_key(k), deps)
            })
            .collect();
        self.cell_deps = self
            .cell_deps
            .drain()
            .map(|(k, mut v)| {
                for dep in &mut v {
                    dep.0 = map(dep.0);
                }
                (map_key(k), v)
            })
            .collect();
        let moved_ranges = self.range_deps.remove(from);
        self.range_deps.insert(to, moved_ranges);
        for sheet_ranges in &mut self.range_deps {
            for deps in sheet_ranges.deps.values_mut() {
                for dep in deps {
                    dep.0 = map(dep.0);
                }
            }
        }
        self.always_dirty = self.always_dirty.drain().map(map_key).collect();
        self.unresolved_sheet_formulas = self.unresolved_sheet_formulas.drain().map(map_key).collect();
        self.dynamic = self.dynamic.drain().map(map_key).collect();
        for name in &mut self.names {
            if let Some(sheet) = &mut name.sheet {
                *sheet = map(*sheet);
            }
        }
        if let Some(keys) = &mut self.cycle_keys {
            for key in keys.iter_mut() {
                key.0 = map(key.0);
            }
            keys.sort_unstable();
        }
        for idx in self.sheet_names.values_mut() {
            *idx = map(*idx);
        }
        for table in &mut self.tables {
            table.remap_index(map);
        }
        self.kept = self.kept.drain().map(map_key).collect();
        self.untouched = self.untouched.drain().map(map_key).collect();
        self.deferred = self.deferred.drain().map(map_key).collect();
        self.arrays.anchors = self.arrays.anchors.drain().map(|(k, v)| (map_key(k), v)).collect();
        self.arrays.children = self.arrays.children.drain().map(|(k, v)| (map_key(k), map_key(v))).collect();
        self.spills.remap(map_key);
        self.hidden_rows = self.hidden_rows.drain().map(map_key).collect();
        let sheets = |on: Vec<usize>| on.into_iter().map(|s| map_key((s, 0, 0)).0).collect();
        self.across = self.across.drain().map(|(k, on)| (map_key(k), sheets(on))).collect();
    }

    /// Inserts or replaces a formula's AST and dependency edges.
    pub(crate) fn insert_formula(&mut self, key: CellKey, expr: Rc<Expr>) {
        if self.parsed.contains_key(&key) {
            self.remove_formula(key);
        }
        let deps = extract_deps(&expr, key, &self.sheet_names, &self.names, &self.tables);
        self.parsed.insert(key, expr);
        self.insert_deps(key, deps);
    }

    fn insert_deps(&mut self, key: CellKey, deps: StaticDeps) {
        for &prec in &deps.cells {
            // A copied formula often has one dependent per input row.
            self.cell_deps.entry(prec).or_insert_with(|| Vec::with_capacity(1)).push(key);
        }
        for &(s, rect) in &deps.ranges {
            if let Some(ranges) = self.range_deps.get_mut(s) {
                ranges.add(rect, key);
            }
        }
        if deps.always_dirty {
            self.always_dirty.insert(key);
        }
        if deps.unresolved_sheet {
            self.unresolved_sheet_formulas.insert(key);
        }
        if deps.dynamic_ref {
            self.dynamic.insert(key);
        }
        if deps.hidden_rows {
            self.hidden_rows.insert(key);
        }
        let mut whole = deps.ranges.iter().filter(|(_, (_, r1, _, c1))| *r1 == u32::MAX || *c1 == u32::MAX).map(|r| r.0);
        if let Some(first) = whole.next() {
            let mut on: Vec<usize> = whole.filter(|s| *s != first).collect();
            if !on.is_empty() {
                on.push(first);
                on.sort_unstable();
                on.dedup();
                self.across.insert(key, on);
            }
        }
        self.forward.insert(key, deps);
    }

    /// Removes a formula's AST and dependency edges.
    pub(crate) fn remove_formula(&mut self, key: CellKey) {
        self.parsed.remove(&key);
        self.always_dirty.remove(&key);
        self.unresolved_sheet_formulas.remove(&key);
        self.kept.remove(&key);
        self.untouched.remove(&key);
        self.deferred.remove(&key);
        self.hidden_rows.remove(&key);
        self.across.remove(&key);
        if let Some(keys) = &mut self.cycle_keys {
            if let Ok(i) = keys.binary_search(&key) {
                keys.remove(i);
            }
        }
        if let Some(old) = self.forward.remove(&key) {
            if old.dynamic_ref {
                self.dynamic.remove(&key);
            }
            for prec in old.cells {
                if let Some(list) = self.cell_deps.get_mut(&prec) {
                    list.retain(|&k| k != key);
                    if list.is_empty() {
                        self.cell_deps.remove(&prec);
                    }
                }
            }
            for (s, rect) in old.ranges {
                if let Some(ranges) = self.range_deps.get_mut(s) {
                    ranges.remove(rect, key);
                }
            }
        }
    }

    /// Updates the formula graph for a batch of edited cells on `sheet`.
    /// When `undo` is `true`, transitions from `new` back to `old` without cloning.
    /// Returns `false` if any edited cell belongs to a shared-formula group (caller should drop
    /// the cached engine and rebuild cleanly).
    pub(crate) fn patch_cells(&mut self, sheet: usize, cells: &[(CellRef, Option<SheetCell>, Option<SheetCell>)], undo: bool) -> bool {
        if sheet >= self.range_deps.len() {
            return false;
        }
        for (at, before, after) in cells {
            let (old, new) = if undo { (after, before) } else { (before, after) };
            // If old or new has shared-formula XML origin, rebuild safely so leader/follower
            // relationships stay exact.
            let old_shared = old.as_ref().is_some_and(is_shared_cell);
            let new_shared = new.as_ref().is_some_and(is_shared_cell);
            // Rebuild too for an array entered with Ctrl+Shift+Enter, as the cells it fills change.
            let key = (sheet, at.row, at.col);
            if old_shared || new_shared || !self.cell_edited(key, new.as_ref()) {
                return false;
            }
            let old_f = old.as_ref().and_then(|c| c.formula.as_deref());
            let new_f = new.as_ref().and_then(|c| c.formula.as_deref());
            if old_f == new_f {
                continue;
            }
            let key = (sheet, at.row, at.col);
            match new_f {
                Some(text) => {
                    let expr = Rc::new(crate::parse_formula(text));
                    self.insert_formula(key, expr);
                    // A cycle the new formula makes goes through it.
                    let keys = self.cycle_keys.get_or_insert_with(Vec::new);
                    if let Err(i) = keys.binary_search(&key) {
                        keys.insert(i, key);
                    }
                }
                None => {
                    self.remove_formula(key);
                }
            }
        }
        true
    }

    /// The formulas that may read any cell (INDIRECT, OFFSET).
    pub(crate) fn dynamic_formulas(&self) -> impl Iterator<Item = CellKey> + '_ {
        self.dynamic.iter().copied()
    }

    pub(crate) fn reads_hidden_rows(&self) -> bool {
        !self.hidden_rows.is_empty()
    }

    /// The formulas to work out again when rows are hidden or shown.
    pub(crate) fn hidden_row_readers(&self) -> impl Iterator<Item = CellKey> + '_ {
        self.hidden_rows.iter().copied()
    }

    /// Computes the exact set of formula cells that must be re-evaluated after `changed_cells`
    /// were modified (plus any volatiles, dynamic formulas, and previously circular formulas).
    pub(crate) fn collect_dirty(
        &self,
        changed_cells: &[CellKey],
        previous_circular: &[(usize, CellRef)],
    ) -> (Vec<CellKey>, FxHashSet<CellKey>) {
        self.collect_dirty_inner(changed_cells, previous_circular, true)
    }

    fn collect_dirty_inner(
        &self,
        changed_cells: &[CellKey],
        previous_circular: &[(usize, CellRef)],
        include_volatiles: bool,
    ) -> (Vec<CellKey>, FxHashSet<CellKey>) {
        let mut visited = FxHashSet::default();
        let mut visited_rects: FxHashSet<(usize, Rect)> = FxHashSet::default();
        let mut unfound: FxHashMap<(usize, u32), Vec<Rect>> = FxHashMap::default();
        let mut found = Vec::new();
        let mut queue =
            Vec::with_capacity(changed_cells.len() + if include_volatiles { self.always_dirty.len() + previous_circular.len() } else { 0 });
        if include_volatiles {
            let circular = previous_circular.iter().map(|&(s, at)| (s, at.row, at.col));
            for k in changed_cells.iter().chain(&self.always_dirty).copied().chain(circular) {
                if visited.insert(k) {
                    queue.push(k);
                }
            }
        } else {
            for &k in changed_cells {
                if visited.insert(k) {
                    queue.push(k);
                }
            }
        }
        let roots = queue.len();

        let mut head = 0;
        while head < queue.len() {
            let cur = queue[head];
            head += 1;

            if let Some(deps) = self.cell_deps.get(&cur) {
                for &dep in deps {
                    if visited.insert(dep) {
                        queue.push(dep);
                    }
                }
            }
            // An array formula changes the other cells it fills, and what reads them.
            if let Some(&((r0, r1, c0, c1), _)) = self.arrays.anchors.get(&cur) {
                for r in r0..=r1 {
                    for c in c0..=c1 {
                        let child = (cur.0, r, c);
                        if child != cur && visited.insert(child) {
                            queue.push(child);
                        }
                    }
                }
            }
            if let Some(sheet_ranges) = self.range_deps.get(cur.0) {
                let (s, r, c) = cur;
                if let Some(ranges) = sheet_ranges.by_col.get(&c) {
                    SheetRanges::take_holding(r, unfound.entry((s, c)).or_insert_with(|| ranges.clone()), &mut found);
                }
                found.extend(sheet_ranges.holding(r, c));
                for rect in found.drain(..) {
                    if visited_rects.insert((s, rect)) {
                        for &dep in &sheet_ranges.deps[&rect] {
                            if visited.insert(dep) {
                                queue.push(dep);
                            }
                        }
                    }
                }
            }
        }

        // Keep only formulas: the changed cells, and the cells array formulas fill, were
        // followed for what reads them. Reuse the queue and visited set as the evaluator's inputs.
        let _ = roots;
        queue.retain(|k| self.parsed.contains_key(k) || !visited.remove(k));
        queue.sort_unstable();
        (queue, visited)
    }

    /// The formulas that read any of `changed`, directly or through others, sorted. Those among
    /// `changed` count only if they do too.
    pub(crate) fn readers(&self, changed: &[CellKey]) -> FxHashSet<CellKey> {
        let mut out = FxHashSet::default();
        let mut seen: FxHashSet<CellKey> = changed.iter().copied().collect();
        let mut queue: Vec<CellKey> = seen.iter().copied().collect();
        let mut seen_rects: FxHashSet<(usize, Rect)> = FxHashSet::default();
        while let Some(cur) = queue.pop() {
            let mut found: Vec<CellKey> = self.cell_deps.get(&cur).cloned().unwrap_or_default();
            if let Some(ranges) = self.range_deps.get(cur.0) {
                let (s, r, c) = cur;
                let narrow = ranges.by_col.get(&c).into_iter().flatten().copied().filter(|rect| (rect.0..=rect.1).contains(&r));
                for rect in narrow.chain(ranges.holding(r, c)) {
                    if seen_rects.insert((s, rect)) {
                        found.extend(&ranges.deps[&rect]);
                    }
                }
            }
            for key in found {
                out.insert(key);
                if !seen.insert(key) {
                    continue;
                }
                queue.push(key);
                // An array changes every cell it fills.
                if let Some(&((r0, r1, c0, c1), _)) = self.arrays.anchors.get(&key) {
                    let filled = (r0..=r1).flat_map(|r| (c0..=c1).map(move |c| (key.0, r, c)));
                    queue.extend(filled.filter(|k| seen.insert(*k)));
                }
            }
        }
        out
    }

    /// Puts a pass's results in the workbook, and works out what reads the cells arrays filled or
    /// left, until every array has its place. Returns the circular formulas and every cell
    /// besides `keys` that may have changed.
    fn finish(
        &mut self,
        doc: &mut Document,
        now: Option<f64>,
        keys: &[CellKey],
        mut ev: crate::SubsetEval,
        mut changes: Option<&mut Changes>,
    ) -> (Vec<(usize, CellRef)>, Vec<CellKey>) {
        let mut circular = std::mem::take(&mut ev.circular);
        let mut touched = Vec::new();
        let mut keys = std::borrow::Cow::Borrowed(keys);
        self.spills.turns.clear();
        let exact = self.holders(doc);
        // Each turn is for one more array that another made room for or filled. The limit is only
        // in case some never come to rest.
        for _ in 0..1000 {
            let (changed, again) = self.place(doc, &keys, &mut ev);
            for k in keys.iter() {
                self.kept.remove(k);
                self.untouched.remove(k);
                self.deferred.remove(k);
            }
            self.kept.extend(ev.kept.iter().copied());
            self.deferred.extend(ev.deferred.iter().copied());
            apply_results(doc, std::mem::take(&mut ev.results), changes.as_deref_mut());
            if changed.is_empty() && again.is_empty() {
                break;
            }
            // INDIRECT and OFFSET may read any of them.
            let mut from = changed.clone();
            if !changed.is_empty() {
                let dynamic: Vec<CellKey> = self.dynamic.iter().copied().collect();
                from.extend(self.with_filled(&dynamic));
            }
            let mut dirty = self.readers(&from);
            dirty.extend(from.iter().filter(|k| self.dynamic.contains(k)));
            dirty.extend(again);
            touched.extend(changed);
            if dirty.is_empty() {
                break;
            }
            let mut next: Vec<CellKey> = dirty.iter().copied().collect();
            next.sort_unstable();
            let known = crate::Known {
                active_subset: Some(&dirty),
                kept: Some(&self.kept),
                tables: Some(&self.tables),
                arrays: Some(&self.arrays),
                keep_stored: true,
                circular: &circular,
                places: true,
                exact: Some(&exact),
                blocked: Some(self.blocked()),
                across: Some(&self.across),
            };
            ev = crate::evaluate_subset(doc, now, &self.parsed, &next, known);
            circular.retain(|(s, at)| next.binary_search(&(*s, at.row, at.col)).is_err());
            circular.append(&mut ev.circular);
            circular.sort_unstable();
            touched.extend(&next);
            keys = std::borrow::Cow::Owned(next);
        }
        (circular, touched)
    }

    /// The formulas in a circular reference that show 0, for a workbook just opened. Those that
    /// keep Excel's result are noted, so that what reads them isn't worked out from it.
    pub(crate) fn find_circular(&mut self, doc: &Document, now: Option<f64>, before: &[(usize, CellRef)]) -> Vec<(usize, CellRef)> {
        for k in self.untouched.drain() {
            self.kept.remove(&k);
        }
        let Some(keys) = &self.cycle_keys else { return Vec::new() };
        let blocked = self.shown_blocked(doc);
        let known = crate::Known {
            tables: Some(&self.tables),
            keep_stored: true,
            circular: before,
            arrays: Some(&self.arrays),
            places: true,
            blocked: Some(&blocked),
            ..crate::Known::default()
        };
        let crate::SubsetEval { circular, held, .. } = crate::evaluate_subset(doc, now, &self.parsed, keys, known);
        self.kept.extend(held.iter().copied());
        self.untouched.extend(held);
        circular
    }

    /// Whether the formula at `key` was due to be worked out again but shows the file's result.
    pub(crate) fn not_worked_out(&self, key: &CellKey) -> bool {
        self.kept.contains(key) && !self.untouched.contains(key)
    }

    /// Whether any formula is [`Self::not_worked_out`].
    pub(crate) fn any_not_worked_out(&self) -> bool {
        self.kept.len() > self.untouched.len()
    }

    /// Evaluates only the formulas `changed_cells` can reach (and volatiles, and the formulas
    /// that were circular), reading stored values for every other cell. A circular reference
    /// goes through a changed cell or a formula that was circular, so the pass finds them all.
    /// Returns the circular formulas and the sorted keys of the formulas it re-evaluated, and of
    /// the cells arrays filled or left.
    pub(crate) fn evaluate_incremental(
        &mut self,
        doc: &mut Document,
        now: Option<f64>,
        changed_cells: &[CellKey],
        previous_circular: &[(usize, CellRef)],
        changes: Option<&mut Changes>,
    ) -> (Vec<(usize, CellRef)>, Vec<CellKey>) {
        let pending = self.take_pending(doc);
        let exact = self.holders(doc);
        self.refill(doc, &exact);
        if self.parsed.is_empty() {
            return (Vec::new(), pending);
        }
        let all;
        let changed_cells = if pending.is_empty() {
            changed_cells
        } else {
            all = [changed_cells, &pending].concat();
            &all
        };
        let (mut dirty, dirty_set) = self.collect_dirty(changed_cells, previous_circular);
        if dirty.is_empty() && previous_circular.is_empty() {
            return (Vec::new(), dirty);
        }

        let known = crate::Known {
            active_subset: Some(&dirty_set),
            kept: Some(&self.kept),
            tables: Some(&self.tables),
            arrays: Some(&self.arrays),
            keep_stored: true,
            circular: previous_circular,
            places: true,
            exact: Some(&exact),
            blocked: Some(self.blocked()),
            across: Some(&self.across),
        };
        let ev = crate::evaluate_subset(doc, now, &self.parsed, &dirty, known);
        let (circular, touched) = self.finish(doc, now, &dirty, ev, changes);
        dirty.extend(pending);
        dirty.extend(touched);
        dirty.sort_unstable();
        dirty.dedup();
        (circular, dirty)
    }

    /// Re-evaluates only `deferred_cells` and their transitive static dependents (leaving
    /// unrelated volatile/cached formulas untouched so cold open matches warm open).
    pub(crate) fn evaluate_deferred(
        &mut self,
        doc: &mut Document,
        now: Option<f64>,
        deferred_cells: &[CellKey],
        previous_circular: &[(usize, CellRef)],
        changes: Option<&mut Changes>,
    ) -> (Vec<(usize, CellRef)>, Vec<CellKey>) {
        let pending = self.take_pending(doc);
        let exact = self.holders(doc);
        self.refill(doc, &exact);
        if self.parsed.is_empty() {
            return (previous_circular.to_vec(), pending);
        }
        let all;
        let roots = if pending.is_empty() && self.dynamic.is_empty() {
            deferred_cells
        } else {
            let mut v = Vec::with_capacity(deferred_cells.len() + pending.len() + self.dynamic.len());
            v.extend_from_slice(deferred_cells);
            v.extend_from_slice(&pending);
            v.extend(self.dynamic.iter().copied());
            all = v;
            &all
        };
        let (mut dirty, dirty_set) = self.collect_dirty_inner(roots, &[], false);
        if dirty.is_empty() {
            return (previous_circular.to_vec(), dirty);
        }
        let known = crate::Known {
            active_subset: Some(&dirty_set),
            kept: Some(&self.kept),
            tables: Some(&self.tables),
            arrays: Some(&self.arrays),
            keep_stored: true,
            circular: previous_circular,
            places: true,
            exact: Some(&exact),
            blocked: Some(self.blocked()),
            across: Some(&self.across),
        };
        let ev = crate::evaluate_subset(doc, now, &self.parsed, &dirty, known);
        let (new_circular, touched) = self.finish(doc, now, &dirty, ev, changes);
        dirty.extend(pending);
        dirty.extend(touched);
        dirty.sort_unstable();
        dirty.dedup();
        let mut circular: Vec<(usize, CellRef)> =
            previous_circular.iter().copied().filter(|&(s, at)| dirty.binary_search(&(s, at.row, at.col)).is_err()).collect();
        circular.extend(new_circular);
        circular.sort_unstable();
        circular.dedup();
        (circular, dirty)
    }

    /// Evaluates all formulas in `doc` using the cached parsed ASTs and cached tables.
    /// `previous_circular` as for [`Self::evaluate_incremental`].
    pub(crate) fn evaluate_all(
        &mut self,
        doc: &mut Document,
        now: Option<f64>,
        previous_circular: &[(usize, CellRef)],
        changes: Option<&mut Changes>,
    ) -> Vec<(usize, CellRef)> {
        self.take_pending(doc);
        if self.parsed.is_empty() {
            return Vec::new();
        }
        let exact = self.holders(doc);
        self.refill(doc, &exact);
        let mut all_keys: Vec<CellKey> = self.parsed.keys().copied().collect();
        all_keys.sort_unstable();
        self.make_room(doc, &all_keys);
        let known = crate::Known {
            tables: Some(&self.tables),
            arrays: Some(&self.arrays),
            keep_stored: true,
            circular: previous_circular,
            places: true,
            exact: Some(&exact),
            blocked: Some(self.blocked()),
            across: Some(&self.across),
            ..crate::Known::default()
        };
        let ev = crate::evaluate_subset(doc, now, &self.parsed, &all_keys, known);
        self.kept.clear();
        self.untouched.clear();
        self.finish(doc, now, &all_keys, ev, changes).0
    }

    /// Evaluates only `keys` (e.g. uncached cells on open), leaving already-cached cells untouched.
    pub(crate) fn evaluate_only(&mut self, doc: &mut Document, now: Option<f64>, keys: &[CellKey]) -> usize {
        if keys.is_empty() {
            return 0;
        }
        // An array that had no room, saved as #VALUE!, is worked out for what reads it too.
        let no_room: Vec<CellKey> = keys.iter().filter(|k| self.arrays.anchors.contains_key(k)).copied().collect();
        let mut all = keys.to_vec();
        if !no_room.is_empty() {
            all.extend(self.readers(&self.with_filled(&no_room)));
            all.sort_unstable();
            all.dedup();
        }
        let keys = &all[..];
        self.make_room(doc, keys);
        let subset: FxHashSet<CellKey> = keys.iter().copied().collect();
        let exact = self.holders(doc);
        let known = crate::Known {
            active_subset: Some(&subset),
            kept: Some(&self.kept),
            tables: Some(&self.tables),
            arrays: Some(&self.arrays),
            keep_stored: true,
            places: true,
            exact: Some(&exact),
            blocked: Some(self.blocked()),
            across: Some(&self.across),
            ..crate::Known::default()
        };
        let ev = crate::evaluate_subset(doc, now, &self.parsed, keys, known);
        // An empty text the file has is a result like any other it has.
        // A library that never worked it out writes the same, so Excel is asked to all the same.
        let blank = |&(s, r, c): &CellKey| match &doc.body {
            Body::Workbook { sheets } => sheets.get(s).and_then(|s| s.cell(CellRef::new(r, c))).is_some_and(crate::stored_blank),
            _ => false,
        };
        let blanks: Vec<CellKey> = ev.kept.iter().copied().filter(blank).collect();
        if !ev.kept.is_empty() {
            crate::excel_mut(doc).recalc_on_open = true;
        }
        let count = ev.results.len();
        self.finish(doc, now, keys, ev, None);
        self.untouched.extend(blanks);
        count
    }

    /// Sound iterative DFS over the bipartite static dependency graph (formulas ↔ unique ranges)
    /// with lazy range cursors, DSU skip pointers over finished (proven-acyclic) cells, and a step
    /// budget: each unique `(sheet, rect)` is scanned at most once, single-column ranges scan only
    /// that column, and already-finished cells are skipped in amortized O(α(N)) so large
    /// progressive prefix-sum columns verify in O(N log N) time instead of O(N²). Returns `false`
    /// only when the graph is proven acyclic within the budget; returns `true` if a static cycle
    /// is found or the budget is exhausted (triggering exact runtime cycle verification).
    fn has_static_cycle(&self, sheet_formulas: &[Vec<(u32, u32)>]) -> bool {
        const MAX_STEPS: usize = 2_000_000;
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        enum DfsNode {
            Cell(CellKey),
            Range(usize, Rect),
        }
        enum Frame {
            Cell { node: CellKey, cell_idx: usize, range_idx: usize },
            Range { sheet: usize, rect: Rect, idx: usize },
        }
        fn find_next_live(next_live: &mut [usize], mut i: usize) -> usize {
            let mut cur = i;
            while cur < next_live.len() && next_live[cur] != cur {
                cur = next_live[cur];
            }
            while i < next_live.len() && next_live[i] != cur {
                let next = next_live[i];
                next_live[i] = cur;
                i = next;
            }
            cur
        }

        struct ColIndex {
            rows: Vec<u32>,
            next_live: Vec<usize>,
        }
        // Only build per-column / multi-column DSU skip tables if corresponding range deps exist.
        let has_single_col_range = self.range_deps.iter().any(|m| m.deps.keys().any(|&(_, _, c0, c1)| c0 == c1));
        let has_multi_col_range = self.range_deps.iter().any(|m| m.deps.keys().any(|&(_, _, c0, c1)| c0 < c1));
        let mut by_col: Vec<FxHashMap<u32, ColIndex>> = if has_single_col_range {
            sheet_formulas
                .iter()
                .map(|sf| {
                    let mut map: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
                    for &(r, c) in sf {
                        map.entry(c).or_default().push(r);
                    }
                    map.into_iter()
                        .map(|(col, rows)| {
                            let next_live = (0..rows.len()).collect();
                            (col, ColIndex { rows, next_live })
                        })
                        .collect()
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut sheet_next_live: Vec<Vec<usize>> =
            if has_multi_col_range { sheet_formulas.iter().map(|sf| (0..sf.len()).collect()).collect() } else { Vec::new() };

        // 0 = unvisited, 1 = on current DFS stack, 2 = finished (proven acyclic)
        let unique_ranges: usize = self.range_deps.iter().map(|m| m.deps.len()).sum();
        let mut state: FxHashMap<DfsNode, u8> = FxHashMap::with_capacity_and_hasher(self.parsed.len() + unique_ranges, FxBuildHasher);
        let mut stack: Vec<Frame> = Vec::new();
        let mut steps = 0usize;

        for &root in self.parsed.keys() {
            let root_node = DfsNode::Cell(root);
            if state.contains_key(&root_node) {
                continue;
            }
            state.insert(root_node, 1);
            stack.push(Frame::Cell { node: root, cell_idx: 0, range_idx: 0 });

            while let Some(frame) = stack.last_mut() {
                let mut next_neighbor: Option<DfsNode> = None;
                match frame {
                    Frame::Cell { node, cell_idx, range_idx } => {
                        if let Some(deps) = self.forward.get(node) {
                            while *cell_idx < deps.cells.len() {
                                let cell = deps.cells[*cell_idx];
                                *cell_idx += 1;
                                steps += 1;
                                if steps > MAX_STEPS {
                                    return true;
                                }
                                if self.parsed.contains_key(&cell) {
                                    next_neighbor = Some(DfsNode::Cell(cell));
                                    break;
                                }
                            }
                            if next_neighbor.is_none() && *range_idx < deps.ranges.len() {
                                let (s, rect) = deps.ranges[*range_idx];
                                *range_idx += 1;
                                steps += 1;
                                if steps > MAX_STEPS {
                                    return true;
                                }
                                next_neighbor = Some(DfsNode::Range(s, rect));
                            }
                        }
                    }
                    Frame::Range { sheet, rect, idx } => {
                        let (s, (r0, r1, c0, c1)) = (*sheet, *rect);
                        if c0 == c1 {
                            if let Some(ColIndex { rows, next_live }) = by_col.get_mut(s).and_then(|m| m.get_mut(&c0)) {
                                while *idx < rows.len() {
                                    let live = find_next_live(next_live, *idx);
                                    *idx = live;
                                    if live >= rows.len() {
                                        break;
                                    }
                                    let r = rows[live];
                                    if r > r1 {
                                        break;
                                    }
                                    *idx = live + 1;
                                    steps += 1;
                                    if steps > MAX_STEPS {
                                        return true;
                                    }
                                    if r >= r0 {
                                        next_neighbor = Some(DfsNode::Cell((s, r, c0)));
                                        break;
                                    }
                                }
                            }
                        } else if let (Some(sf), Some(next_live)) = (sheet_formulas.get(s), sheet_next_live.get_mut(s)) {
                            while *idx < sf.len() {
                                let live = find_next_live(next_live, *idx);
                                *idx = live;
                                if live >= sf.len() {
                                    break;
                                }
                                let (r, c) = sf[live];
                                if r > r1 {
                                    break;
                                }
                                *idx = live + 1;
                                steps += 1;
                                if steps > MAX_STEPS {
                                    return true;
                                }
                                if c >= c0 && c <= c1 {
                                    next_neighbor = Some(DfsNode::Cell((s, r, c)));
                                    break;
                                }
                            }
                        }
                    }
                }

                if let Some(next) = next_neighbor {
                    match state.get(&next).copied().unwrap_or(0) {
                        1 => return true,
                        2 => {}
                        _ => {
                            state.insert(next, 1);
                            match next {
                                DfsNode::Cell(cell) => {
                                    stack.push(Frame::Cell { node: cell, cell_idx: 0, range_idx: 0 });
                                }
                                DfsNode::Range(s, rect) => {
                                    let (r0, _, c0, c1) = rect;
                                    let start_idx = if c0 == c1 {
                                        by_col.get(s).and_then(|m| m.get(&c0)).map_or(0, |col| col.rows.partition_point(|&r| r < r0))
                                    } else {
                                        sheet_formulas.get(s).map_or(0, |sf| sf.partition_point(|&(r, _)| r < r0))
                                    };
                                    stack.push(Frame::Range { sheet: s, rect, idx: start_idx });
                                }
                            }
                        }
                    }
                } else {
                    let finished = match stack.pop().unwrap() {
                        Frame::Cell { node, .. } => {
                            let (s, r, c) = node;
                            if let Some(ColIndex { rows, next_live }) = by_col.get_mut(s).and_then(|m| m.get_mut(&c)) {
                                if let Ok(pos) = rows.binary_search(&r) {
                                    next_live[pos] = pos + 1;
                                }
                            }
                            if let (Some(sf), Some(next_live)) = (sheet_formulas.get(s), sheet_next_live.get_mut(s)) {
                                if let Ok(pos) = sf.binary_search(&(r, c)) {
                                    next_live[pos] = pos + 1;
                                }
                            }
                            DfsNode::Cell(node)
                        }
                        Frame::Range { sheet, rect, .. } => DfsNode::Range(sheet, rect),
                    };
                    state.insert(finished, 2);
                }
            }
        }
        false
    }
    /// The formulas that could be in a circular reference, sorted, or `None` if none can: every
    /// formula in a strongly connected component of the static graph (formulas and the ranges
    /// they read, Tarjan's algorithm without recursion), and every formula with a dynamic
    /// reference. A cycle of actual reads either stays in the static graph, so it lies in one
    /// component, or goes through a dynamic reference's formula. Each unique range lists its
    /// formulas once; past a step budget, every formula is a candidate.
    fn cycle_candidates(&self, sheet_formulas: &[Vec<(u32, u32)>]) -> Option<Vec<CellKey>> {
        const MAX_STEPS: usize = 20_000_000;
        let all = || {
            let mut keys: Vec<CellKey> = self.parsed.keys().copied().collect();
            keys.sort_unstable();
            Some(keys)
        };
        // Formulas by sheet and column (rows sorted), for single-column ranges. Each list has
        // skip pointers past formulas whose component is finished: an edge to one can't close a
        // cycle, so a range scanned later passes over them (running sums stay linear).
        let mut by_col: Vec<ColumnFormulas> = vec![FxHashMap::default(); sheet_formulas.len()];
        for (s, list) in sheet_formulas.iter().enumerate() {
            for &(r, c) in list {
                by_col[s].entry(c).or_default().0.push(r);
            }
            for (rows, live) in by_col[s].values_mut() {
                *live = (0..rows.len()).collect();
            }
        }
        let mut sheet_live: Vec<Vec<usize>> = sheet_formulas.iter().map(|l| (0..l.len()).collect()).collect();
        fn find_live(live: &mut [usize], mut i: usize) -> usize {
            let mut root = i;
            while root < live.len() && live[root] != root {
                root = live[root];
            }
            while i < live.len() && live[i] != root {
                let next = live[i];
                live[i] = root;
                i = next;
            }
            root
        }
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        enum Node {
            Cell(CellKey),
            Range(usize, Rect),
        }
        /// A node being searched, with how far through its successors it is.
        struct Frame {
            node: Node,
            /// Cells: index into deps.cells, then deps.ranges. Ranges: index into the list scanned.
            at: usize,
            ranges_from: bool,
        }
        let mut index: FxHashMap<Node, (u32, u32)> = FxHashMap::with_capacity_and_hasher(self.parsed.len(), FxBuildHasher);
        let mut on_stack: FxHashSet<Node> = FxHashSet::default();
        let mut stack: Vec<Node> = Vec::new();
        let mut frames: Vec<Frame> = Vec::new();
        let mut found: Vec<CellKey> = self.dynamic.iter().copied().collect();
        let mut steps = 0usize;
        let mut roots: Vec<CellKey> = self.parsed.keys().copied().collect();
        roots.sort_unstable();

        // The next successor of the frame on top, advancing its cursor.
        let next =
            |frame: &mut Frame, steps: &mut usize, by_col: &mut Vec<ColumnFormulas>, sheet_live: &mut Vec<Vec<usize>>| -> Option<Node> {
                match frame.node {
                    Node::Cell(key) => {
                        let deps = self.forward.get(&key)?;
                        if !frame.ranges_from {
                            while frame.at < deps.cells.len() {
                                let cell = deps.cells[frame.at];
                                frame.at += 1;
                                *steps += 1;
                                if self.parsed.contains_key(&cell) {
                                    return Some(Node::Cell(cell));
                                }
                            }
                            frame.ranges_from = true;
                            frame.at = 0;
                        }
                        let &(s, rect) = deps.ranges.get(frame.at)?;
                        frame.at += 1;
                        *steps += 1;
                        Some(Node::Range(s, rect))
                    }
                    Node::Range(s, (r0, r1, c0, c1)) => {
                        if c0 == c1 {
                            let (rows, live) = by_col.get_mut(s)?.get_mut(&c0)?;
                            if !frame.ranges_from {
                                frame.ranges_from = true;
                                frame.at = rows.partition_point(|&r| r < r0);
                            }
                            frame.at = find_live(live, frame.at);
                            let &r = rows.get(frame.at)?;
                            *steps += 1;
                            if r > r1 {
                                return None;
                            }
                            frame.at += 1;
                            Some(Node::Cell((s, r, c0)))
                        } else {
                            let list = sheet_formulas.get(s)?;
                            let live = sheet_live.get_mut(s)?;
                            if !frame.ranges_from {
                                frame.ranges_from = true;
                                frame.at = list.partition_point(|&(r, _)| r < r0);
                            }
                            loop {
                                frame.at = find_live(live, frame.at);
                                let &(r, c) = list.get(frame.at)?;
                                *steps += 1;
                                if r > r1 {
                                    return None;
                                }
                                frame.at += 1;
                                if c >= c0 && c <= c1 {
                                    return Some(Node::Cell((s, r, c)));
                                }
                            }
                        }
                    }
                }
            };

        for root in roots {
            if index.contains_key(&Node::Cell(root)) {
                continue;
            }
            let visit = |node: Node,
                         index: &mut FxHashMap<Node, (u32, u32)>,
                         stack: &mut Vec<Node>,
                         on_stack: &mut FxHashSet<Node>,
                         frames: &mut Vec<Frame>| {
                let n = index.len() as u32;
                index.insert(node, (n, n));
                stack.push(node);
                on_stack.insert(node);
                frames.push(Frame { node, at: 0, ranges_from: false });
            };
            visit(Node::Cell(root), &mut index, &mut stack, &mut on_stack, &mut frames);
            while let Some(frame) = frames.last_mut() {
                let node = frame.node;
                if let Some(succ) = next(frame, &mut steps, &mut by_col, &mut sheet_live) {
                    if steps > MAX_STEPS {
                        return all();
                    }
                    match index.get(&succ) {
                        None => visit(succ, &mut index, &mut stack, &mut on_stack, &mut frames),
                        Some(&(si, _)) if on_stack.contains(&succ) => {
                            let e = index.get_mut(&node).unwrap();
                            e.1 = e.1.min(si);
                        }
                        Some(_) => {}
                    }
                    continue;
                }
                frames.pop();
                let (ni, nl) = index[&node];
                if let Some(parent) = frames.last() {
                    let e = index.get_mut(&parent.node).unwrap();
                    e.1 = e.1.min(nl);
                }
                if ni == nl {
                    let mut component = Vec::new();
                    while let Some(m) = stack.pop() {
                        on_stack.remove(&m);
                        component.push(m);
                        // Finished: later range scans skip it.
                        if let Node::Cell((s, r, c)) = m {
                            if let Some((rows, live)) = by_col.get_mut(s).and_then(|m| m.get_mut(&c)) {
                                if let Ok(i) = rows.binary_search(&r) {
                                    live[i] = i + 1;
                                }
                            }
                            if let (Some(list), Some(live)) = (sheet_formulas.get(s), sheet_live.get_mut(s)) {
                                if let Ok(i) = list.binary_search(&(r, c)) {
                                    live[i] = i + 1;
                                }
                            }
                        }
                        if m == node {
                            break;
                        }
                    }
                    let self_loop = match node {
                        Node::Cell(k) => self.forward.get(&k).is_some_and(|d| d.cells.contains(&k)),
                        Node::Range(..) => false,
                    };
                    if component.len() > 1 || self_loop {
                        found.extend(component.into_iter().filter_map(|m| match m {
                            Node::Cell(k) => Some(k),
                            Node::Range(..) => None,
                        }));
                    }
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        found.sort_unstable();
        found.dedup();
        Some(found)
    }
}

/// A formula's result as it was and became.
pub(crate) type Result = (CellKey, Value, Value);

/// The results one pass changes, unless it works out more than `most` formulas.
pub(crate) struct Changes {
    pub(crate) most: usize,
    pub(crate) results: Vec<Result>,
}

impl Changes {
    /// The results, each once: from what it was before to what it came to after the last pass.
    pub(crate) fn whole(self) -> Vec<Result> {
        let mut places: FxHashMap<CellKey, usize> = FxHashMap::default();
        let mut out: Vec<Result> = Vec::with_capacity(self.results.len());
        for (key, before, after) in self.results {
            match places.entry(key) {
                std::collections::hash_map::Entry::Occupied(at) => out[*at.get()].2 = after,
                std::collections::hash_map::Entry::Vacant(at) => {
                    at.insert(out.len());
                    out.push((key, before, after));
                }
            }
        }
        out.retain(|(_, before, after)| before != after);
        out
    }
}

fn apply_results(doc: &mut Document, results: Vec<(CellKey, Value)>, mut changes: Option<&mut Changes>) {
    changes = changes.filter(|c| results.len() <= c.most);
    if let Body::Workbook { sheets } = &mut doc.body {
        for ((s, r, c), value) in results {
            let cell = sheets[s].cell_mut(CellRef::new(r, c));
            if cell.value != value {
                if let Some(changes) = &mut changes {
                    changes.results.push(((s, r, c), cell.value.clone(), value.clone()));
                }
                cell.value = value;
            }
        }
    }
}

fn is_shared_cell(c: &SheetCell) -> bool {
    c.origin.get().and_then(|o| o.child(office_core::xml::ns::X, "f")).is_some_and(|f| f.attr("t") == Some("shared"))
}

/// The rectangle a plain reference covers on `current_sheet`'s workbook: its sheet, rows and
/// columns, with a whole row or column running to the sheet's edge. `None` for another
/// workbook or a sheet that doesn't exist.
fn ref_rect(r: &formula::Reference, current_sheet: usize, sheet_names: &FxHashMap<String, usize>) -> Option<(usize, Rect)> {
    let s = match r.sheet.as_deref() {
        None => current_sheet,
        Some(name) => *sheet_names.get(&name.to_ascii_lowercase())?,
    };
    let end = r.end.unwrap_or(r.start);
    let span = |a: Option<u32>, b: Option<u32>| match (a, b) {
        (Some(a), Some(b)) => (a.min(b), a.max(b)),
        _ => (0, u32::MAX),
    };
    let (r0, r1) = span(r.start.row, end.row);
    let (c0, c1) = span(r.start.col, end.col);
    Some((s, (r0, r1, c0, c1)))
}

/// The name an argument of LET or LAMBDA gives a value.
fn local_name(e: &Expr) -> Option<&str> {
    match e {
        Expr::Name(None, name) => Some(name),
        Expr::Table(r) if r.table.is_none() => r.first_column.as_deref(),
        _ => None,
    }
}

/// Iteratively extracts all static cell/range precedents and volatility/dynamic flags from `expr`,
/// following defined names to what they refer to.
/// Iterative (explicit stack) so 100k-term flat chains never overflow the stack.
fn extract_deps(expr: &Expr, key: CellKey, sheet_names: &FxHashMap<String, usize>, names: &[GraphName], tables: &[Table]) -> StaticDeps {
    let current_sheet = key.0;
    let mut out = StaticDeps::default();
    let mut stack: Vec<&Expr> = vec![expr];
    let mut expanded: Vec<&Expr> = Vec::new();
    // Every name LET and LAMBDA give values. One can't be a cell's, and hardly ever a defined one.
    let mut locals: Vec<&str> = Vec::new();
    let dynamic = |out: &mut StaticDeps| {
        out.always_dirty = true;
        out.dynamic_ref = true;
    };

    let add_reference = |out: &mut StaticDeps, r: &formula::Reference| {
        if r.sheet.as_deref().is_some_and(|s| s.starts_with('[')) {
            // Another workbook: nothing here changes it.
            return;
        }
        let Some((ts, rect)) = ref_rect(r, current_sheet, sheet_names) else {
            // Sheet name doesn't exist yet; adding a sheet later could resolve it.
            out.always_dirty = true;
            out.unresolved_sheet = true;
            return;
        };
        let (r0, r1, c0, c1) = rect;
        if r.end.is_none() && (r.start.row.is_none() || r.start.col.is_none()) {
            out.always_dirty = true;
        } else if r0 == r1 && c0 == c1 {
            out.cells.push((ts, r0, c0));
        } else {
            out.ranges.push((ts, rect));
        }
    };

    while let Some(node) = stack.pop() {
        match node {
            Expr::Number(_) | Expr::Text(_) | Expr::Bool(_) | Expr::Error(_) | Expr::Missing => {}
            Expr::Ref(r) => add_reference(&mut out, r),
            Expr::Name(on, n) => {
                let home = match on {
                    // Another workbook: nothing here changes it.
                    Some(on) if on.starts_with('[') => continue,
                    Some(on) => sheet_names.get(&on.to_ascii_lowercase()).copied(),
                    None => Some(current_sheet),
                };
                let Some(home) = home else {
                    out.always_dirty = true;
                    out.unresolved_sheet = true;
                    continue;
                };
                // As the evaluator finds it: the sheet's own name first.
                let found = names
                    .iter()
                    .find(|g| g.sheet == Some(home) && g.name.eq_ignore_ascii_case(n))
                    .or_else(|| names.iter().find(|g| g.sheet.is_none() && g.name.eq_ignore_ascii_case(n)));
                match found.map(|g| &g.expr) {
                    // What it reads is counted already, as for a LAMBDA that calls itself.
                    Some(e) if expanded.iter().any(|known| std::ptr::eq(*known, e)) => {}
                    Some(e) if expanded.len() < MAX_NAME_EXPANSIONS => {
                        expanded.push(e);
                        stack.push(e);
                    }
                    // A name LET or a LAMBDA gave a value, whose own references are counted where it did.
                    None if on.is_none() && locals.iter().any(|l| l.eq_ignore_ascii_case(n)) => {}
                    // A function given to another.
                    None if on.is_none() && formula::names_function(n) && Table::find(tables, Some(n), None).is_none() => {}
                    // A table's name, or one that names itself.
                    _ => dynamic(&mut out),
                }
            }
            Expr::Table(spec)
                if spec.table.is_none() && spec.rows.is_empty() && locals.iter().any(|l| spec.first_column.as_deref() == Some(l)) => {}
            Expr::Table(spec) => {
                let here = Some((current_sheet, CellRef::new(key.1, key.2)));
                let refs = Table::find(tables, spec.table.as_deref(), here).and_then(|table| table.resolve(spec, here).ok());
                if let Some(refs) = refs {
                    for r in &refs {
                        add_reference(&mut out, r);
                    }
                } else {
                    dynamic(&mut out);
                }
            }
            Expr::Neg(e) | Expr::Percent(e) => stack.push(e),
            Expr::Binary(op, a, b) => {
                match op {
                    // `A1:B5` between two cells on one sheet reads the box they span.
                    Op::Range => match (a.as_ref(), b.as_ref()) {
                        (Expr::Ref(x), Expr::Ref(y)) => {
                            match (ref_rect(x, current_sheet, sheet_names), ref_rect(y, current_sheet, sheet_names)) {
                                (Some((xs, (xr0, xr1, xc0, xc1))), Some((ys, (yr0, yr1, yc0, yc1)))) if xs == ys => {
                                    out.ranges.push((xs, (xr0.min(yr0), xr1.max(yr1), xc0.min(yc0), xc1.max(yc1))));
                                    continue;
                                }
                                _ => dynamic(&mut out),
                            }
                        }
                        _ => dynamic(&mut out),
                    },
                    // An intersection reads part of each side, a union both: their references
                    // cover it, unless a side is worked out.
                    Op::Intersect | Op::Union => {
                        let plain = |e: &Expr| {
                            matches!(
                                e,
                                Expr::Ref(_) | Expr::Table(_) | Expr::Name(..) | Expr::Binary(Op::Range | Op::Intersect | Op::Union, _, _)
                            )
                        };
                        if !plain(a) || !plain(b) {
                            dynamic(&mut out);
                        }
                    }
                    _ => {}
                }
                stack.push(a);
                stack.push(b);
            }
            Expr::Array(rows) => {
                for row in rows {
                    for cell in row {
                        stack.push(cell);
                    }
                }
            }
            Expr::Call(name, args) => {
                // What a formula Writan can't read reads is unknown: it is worked out every time.
                match name.as_str() {
                    crate::UNREADABLE => out.always_dirty = true,
                    "INDIRECT" | "OFFSET" => dynamic(&mut out),
                    "SUBTOTAL" | "AGGREGATE" => out.hidden_rows = true,
                    "LET" => locals.extend(args.iter().step_by(2).filter_map(local_name)),
                    "LAMBDA" => locals.extend(args.iter().filter_map(local_name)),
                    formula::APPLY => {}
                    name => match crate::functions::find(name) {
                        Some(f) => out.always_dirty |= f.volatile(),
                        // A LAMBDA by its name.
                        None if !locals.iter().any(|l| l.eq_ignore_ascii_case(name)) => {
                            let found = names.iter().find(|g| g.name.eq_ignore_ascii_case(name)).map(|g| &g.expr);
                            if let Some(e) = found.filter(|e| !expanded.iter().any(|known| std::ptr::eq(*known, *e))) {
                                expanded.push(e);
                                stack.push(e);
                            }
                        }
                        None => {}
                    },
                }
                for arg in args {
                    stack.push(arg);
                }
            }
        }
    }

    // Deduplicate per-formula cell/range edges to keep reverse lists compact.
    if out.cells.len() > 1 {
        out.cells.sort_unstable();
        out.cells.dedup();
    }
    if out.ranges.len() > 1 {
        out.ranges.sort_unstable();
        out.ranges.dedup();
    }
    // One of these is kept for every formula, and a list's first push makes room for four.
    out.cells.shrink_to_fit();
    out.ranges.shrink_to_fit();
    out
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;

    use super::*;

    #[test]
    fn creating_and_resizing_a_table_rebuilds_the_graph() {
        let mut v = crate::view::SheetsView::blank(Kind::Sheets);
        let at = |s| CellRef::parse(s).unwrap();
        for (cell, text) in [("A1", "Qty"), ("A2", "3"), ("A3", "5"), ("B1", "=SUM(Table1[Qty])")] {
            v.set_input(0, at(cell), text);
        }
        v.create_table(0, office_core::model::Range::parse("A1:A3").unwrap()).unwrap();
        v.set_input(0, at("A2"), "4");
        assert_eq!(v.cell_info(0, at("B1")).display, "9");
        v.shift_rows(0, 2, 1);
        v.set_input(0, at("A4"), "6");
        assert_eq!(v.cell_info(0, at("B1")).display, "10");
        v.shift_rows(0, 2, -1);
        v.set_input(0, at("A5"), "100");
        assert_eq!(v.cell_info(0, at("B1")).display, "10");
        v.set_input(0, at("A3"), "7");
        assert_eq!(v.cell_info(0, at("B1")).display, "11");
        v.set_input(0, at("A2"), "=SUM(Table1[Qty])");
        assert!(CalcEngine::build(v.doc()).0.cycle_keys().unwrap().contains(&(0, 1, 0)));
    }
}
