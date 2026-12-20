//! Persistent incremental calculation engine and static cycle pre-check.
//!
//! Keeps parsed formula ASTs, reverse cell & range dependency indexes, and volatile/dynamic
//! roots across edits on [`crate::view::SheetsView`] so editing a cell only re-evaluates the
//! formulas that transitively depend on it (plus volatiles/dynamic formulas).
//!
//! Also provides a sound static cycle pre-check at open time: if the static reference graph
//! of a workbook has no strongly connected components and no dynamic references (defined names,
//! tables, INDIRECT/OFFSET, or dynamic range operators), no runtime circular reference can
//! exist, allowing cached workbooks to open without evaluating every formula.

use std::rc::Rc;

use office_core::model::{Body, CellRef, Document, SheetCell};
use office_engine::{FxBuildHasher, FxHashMap};

use crate::formula::{Expr, Op};
use crate::tables::Table;
use crate::{cell_has_formula, CellKey, FxHashSet, SheetFormulas};

/// A rectangle `(r0, r1, c0, c1)` inclusive on a single sheet.
pub(crate) type Rect = (u32, u32, u32, u32);

/// Extracted static dependencies of a single formula cell.
#[derive(Clone, Default)]
struct StaticDeps {
    cells: Vec<CellKey>,
    ranges: Vec<(usize, Rect)>,
    /// True if this formula must always re-evaluate on every recalc (volatiles, whole-row/col
    /// refs whose extent can shift, unresolvable sheet names, or dynamic refs).
    always_dirty: bool,
    /// True if this formula can reach cells outside `cells`/`ranges` (defined names, tables,
    /// dynamic range operators, INDIRECT/OFFSET), preventing static-only cycle proofs.
    dynamic_ref: bool,
}

/// Persistent calculation state cached on `SheetsView`.
pub(crate) struct CalcEngine {
    /// Parsed AST per formula cell.
    pub(crate) parsed: FxHashMap<CellKey, Rc<Expr>>,
    /// Forward static dependencies per formula cell (for O(1)-ish single-cell formula updates).
    forward: FxHashMap<CellKey, StaticDeps>,
    /// Reverse point dependencies: precedent cell -> dependent formula cells.
    cell_deps: FxHashMap<CellKey, Vec<CellKey>>,
    /// Reverse range dependencies per sheet, deduplicated by exact rectangle `(r0, r1, c0, c1)`.
    range_deps: Vec<FxHashMap<Rect, Vec<CellKey>>>,
    /// Formula cells that always recalculate on edits (volatiles, dynamic refs, open refs).
    always_dirty: FxHashSet<CellKey>,
    /// Count of formulas with `dynamic_ref == true`.
    dynamic_count: usize,
    /// Lowercased sheet name -> sheet index snapshot for this graph.
    sheet_names: FxHashMap<String, usize>,
    /// Cached Excel tables (avoids re-scanning the zip package on every recalc).
    pub(crate) tables: Vec<Table>,
    /// Formula cells whose last evaluated `V` was `V::Empty` (stored as `0.0` in `SheetCell::value`,
    /// but visible as `V::Empty` to `COUNTA`/`ISBLANK` etc. during full recalculation).
    empty_results: FxHashSet<CellKey>,
    /// Reopened formula cells whose stored XML value is `0.0`, which could represent either a
    /// numeric `0` or a blank `V::Empty`. Resolved lazily if a dirty formula ever reads them.
    unverified_zeros: FxHashSet<CellKey>,
    /// Whether the static reference graph had any strongly connected component at build/update
    /// time (or `dynamic_count > 0`), meaning open/set_now must run dynamic cycle detection.
    may_have_cycles: bool,
    /// Formulas that were due to be worked out again but kept the result stored in the file,
    /// because they use something Writan can't work out or read a formula that does.
    pub(crate) kept: FxHashSet<CellKey>,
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

        let est_formulas: usize =
            sheets.iter().map(|s| s.rows.iter().map(|r| r.cells.iter().filter(|c| cell_has_formula(c)).count()).sum::<usize>()).sum();

        let mut engine = Self {
            parsed: FxHashMap::with_capacity_and_hasher(est_formulas, FxBuildHasher),
            forward: FxHashMap::with_capacity_and_hasher(est_formulas, FxBuildHasher),
            cell_deps: FxHashMap::with_capacity_and_hasher(est_formulas, FxBuildHasher),
            range_deps: vec![FxHashMap::default(); sheets.len()],
            always_dirty: FxHashSet::default(),
            dynamic_count: 0,
            sheet_names,
            tables,
            empty_results: FxHashSet::default(),
            unverified_zeros: FxHashSet::default(),
            may_have_cycles: false,
            kept: FxHashSet::default(),
        };
        let mut uncached = Vec::new();
        let mut sheet_formulas: Vec<Vec<(u32, u32)>> = vec![Vec::new(); sheets.len()];
        // Deduplicate identical formula text across sheets (common in multi-sheet models)
        // so identical formulas parse once and share one immutable Rc<Expr>.
        let mut parse_cache: FxHashMap<String, Rc<Expr>> = FxHashMap::default();

        for (si, s) in sheets.iter().enumerate() {
            let mut reader = SheetFormulas::new(s);
            for row in &s.rows {
                for c in &row.cells {
                    if !cell_has_formula(c) {
                        continue;
                    }
                    let at = CellRef::new(row.index, c.col);
                    if let Some(text) = reader.read_cow(at, c) {
                        let key = (si, row.index, c.col);
                        let expr = if let Some(cached) = parse_cache.get(text.as_ref()) {
                            Rc::clone(cached)
                        } else {
                            let parsed = Rc::new(crate::parse_formula(&text));
                            if parse_cache.len() < 16_384 {
                                parse_cache.insert(text.into_owned(), Rc::clone(&parsed));
                            }
                            parsed
                        };
                        engine.insert_formula(key, expr);
                        sheet_formulas[si].push((row.index, c.col));
                        if c.value.is_empty() {
                            uncached.push(key);
                        } else if c.value == office_core::model::Value::Number(0.0) {
                            engine.unverified_zeros.insert(key);
                        }
                    }
                }
            }
        }

        engine.may_have_cycles = engine.dynamic_count > 0 || engine.has_static_cycle(&sheet_formulas);
        (engine, uncached)
    }

    fn empty() -> Self {
        Self {
            parsed: FxHashMap::default(),
            forward: FxHashMap::default(),
            cell_deps: FxHashMap::default(),
            range_deps: Vec::new(),
            always_dirty: FxHashSet::default(),
            dynamic_count: 0,
            sheet_names: FxHashMap::default(),
            tables: Vec::new(),
            empty_results: FxHashSet::default(),
            unverified_zeros: FxHashSet::default(),
            may_have_cycles: false,
            kept: FxHashSet::default(),
        }
    }

    pub(crate) fn formula_count(&self) -> usize {
        self.parsed.len()
    }

    pub(crate) fn may_have_cycles(&self) -> bool {
        self.may_have_cycles
    }

    /// Inserts or replaces a formula's AST and dependency edges.
    pub(crate) fn insert_formula(&mut self, key: CellKey, expr: Rc<Expr>) {
        if self.parsed.contains_key(&key) {
            self.remove_formula(key);
        }
        let deps = extract_deps(&expr, key.0, &self.sheet_names);
        for &prec in &deps.cells {
            self.cell_deps.entry(prec).or_default().push(key);
        }
        for &(s, rect) in &deps.ranges {
            if let Some(map) = self.range_deps.get_mut(s) {
                map.entry(rect).or_default().push(key);
            }
        }
        if deps.always_dirty {
            self.always_dirty.insert(key);
        }
        if deps.dynamic_ref {
            self.dynamic_count += 1;
        }
        self.parsed.insert(key, expr);
        self.forward.insert(key, deps);
    }

    /// Removes a formula's AST and dependency edges.
    pub(crate) fn remove_formula(&mut self, key: CellKey) {
        self.parsed.remove(&key);
        self.always_dirty.remove(&key);
        self.empty_results.remove(&key);
        self.unverified_zeros.remove(&key);
        self.kept.remove(&key);
        if let Some(old) = self.forward.remove(&key) {
            if old.dynamic_ref {
                self.dynamic_count = self.dynamic_count.saturating_sub(1);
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
                if let Some(map) = self.range_deps.get_mut(s) {
                    if let Some(list) = map.get_mut(&rect) {
                        list.retain(|&k| k != key);
                        if list.is_empty() {
                            map.remove(&rect);
                        }
                    }
                }
            }
        }
    }

    /// Updates the formula graph for a batch of edited cells on `sheet`.
    /// Returns `false` if any edited cell belongs to a shared-formula group (caller should drop
    /// the cached engine and rebuild cleanly).
    pub(crate) fn patch_cells(&mut self, sheet: usize, cells: &[(CellRef, Option<SheetCell>, Option<SheetCell>)]) -> bool {
        if sheet >= self.range_deps.len() {
            return false;
        }
        for (at, old, new) in cells {
            // If old or new has shared-formula XML origin, rebuild safely so leader/follower
            // relationships stay exact.
            let old_shared = old.as_ref().is_some_and(is_shared_cell);
            let new_shared = new.as_ref().is_some_and(is_shared_cell);
            if old_shared || new_shared {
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
                    // Newly added/modified formula could introduce a cycle; conservative flag for set_now.
                    self.may_have_cycles = true;
                }
                None => {
                    self.remove_formula(key);
                }
            }
        }
        true
    }

    /// Computes the exact set of formula cells that must be re-evaluated after `changed_cells`
    /// were modified (plus any volatiles, dynamic formulas, and previously circular formulas).
    pub(crate) fn collect_dirty(
        &self,
        changed_cells: &[CellKey],
        previous_circular: &[(usize, CellRef)],
    ) -> (Vec<CellKey>, FxHashSet<CellKey>) {
        let mut visited = FxHashSet::default();
        let mut visited_rects: FxHashSet<(usize, Rect)> = FxHashSet::default();
        let mut queue = Vec::with_capacity(changed_cells.len() + self.always_dirty.len() + previous_circular.len());
        let circular = previous_circular.iter().map(|&(s, at)| (s, at.row, at.col));
        for k in changed_cells.iter().chain(&self.always_dirty).copied().chain(circular) {
            if visited.insert(k) {
                queue.push(k);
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
            if let Some(sheet_ranges) = self.range_deps.get(cur.0) {
                if !sheet_ranges.is_empty() {
                    let (s, r, c) = cur;
                    for (&rect, deps) in sheet_ranges {
                        let (r0, r1, c0, c1) = rect;
                        if r >= r0 && r <= r1 && c >= c0 && c <= c1 && visited_rects.insert((s, rect)) {
                            for &dep in deps {
                                if visited.insert(dep) {
                                    queue.push(dep);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Reverse edges only lead to formulas. Drop any non-formula roots after following
        // their edges, then reuse the queue and visited set as the evaluator's inputs.
        for i in (0..roots).rev() {
            if !self.parsed.contains_key(&queue[i]) {
                visited.remove(&queue.swap_remove(i));
            }
        }
        queue.sort_unstable();
        (queue, visited)
    }

    /// Evaluates only `dirty_keys`, reading cached cell values from `doc` for all non-dirty cells.
    /// If a cycle is encountered or `previous_circular` is non-empty, runs full cycle resolution
    /// over cached ASTs to guarantee exact circular-reference reporting.
    pub(crate) fn evaluate_incremental(
        &mut self,
        doc: &mut Document,
        now: Option<f64>,
        changed_cells: &[CellKey],
        previous_circular: &[(usize, CellRef)],
    ) -> Vec<(usize, CellRef)> {
        if self.parsed.is_empty() {
            return Vec::new();
        }
        let (dirty, dirty_set) = self.collect_dirty(changed_cells, previous_circular);
        if dirty.is_empty() && previous_circular.is_empty() {
            return Vec::new();
        }

        let known = crate::Known {
            active_subset: Some(&dirty_set),
            empty_results: Some(&self.empty_results),
            unverified_zeros: Some(&self.unverified_zeros),
            kept: Some(&self.kept),
            tables: Some(&self.tables),
            keep_stored: true,
        };
        let ev = crate::evaluate_subset(doc, now, &self.parsed, &dirty, known);

        // If any cycle was hit or previously circular cells may have changed topology,
        // verify with a full cached-AST pass so circular zeroing & reporting match 100%.
        if ev.saw_cycle || !previous_circular.is_empty() {
            return self.evaluate_all(doc, now);
        }

        let kept: FxHashSet<CellKey> = ev.kept.iter().copied().collect();
        for k in &dirty {
            self.kept.remove(k);
            // A kept formula's stored result is unchanged, and so is what it stands for.
            if !kept.contains(k) {
                self.empty_results.remove(k);
            }
            self.unverified_zeros.remove(k);
        }
        self.kept.extend(kept);
        for (k, is_empty) in ev.resolved_zeros {
            self.unverified_zeros.remove(&k);
            if is_empty {
                self.empty_results.insert(k);
            } else {
                self.empty_results.remove(&k);
            }
        }
        self.empty_results.extend(ev.empties);
        apply_results(doc, ev.results);
        ev.circular
    }

    /// Evaluates all formulas in `doc` using the cached parsed ASTs and cached tables.
    pub(crate) fn evaluate_all(&mut self, doc: &mut Document, now: Option<f64>) -> Vec<(usize, CellRef)> {
        if self.parsed.is_empty() {
            return Vec::new();
        }
        let mut all_keys: Vec<CellKey> = self.parsed.keys().copied().collect();
        all_keys.sort_unstable();
        let known = crate::Known { tables: Some(&self.tables), keep_stored: true, ..crate::Known::default() };
        let ev = crate::evaluate_subset(doc, now, &self.parsed, &all_keys, known);
        let kept: FxHashSet<CellKey> = ev.kept.iter().copied().collect();
        // A kept formula's stored result is unchanged, and so is what it stands for.
        self.empty_results.retain(|k| kept.contains(k));
        self.unverified_zeros.clear();
        self.kept = kept;
        self.empty_results.extend(ev.empties);
        apply_results(doc, ev.results);
        ev.circular
    }

    /// Evaluates only `keys` (e.g. uncached cells on open), leaving already-cached cells untouched.
    pub(crate) fn evaluate_only(&mut self, doc: &mut Document, now: Option<f64>, keys: &[CellKey]) -> usize {
        if keys.is_empty() {
            return 0;
        }
        let subset: FxHashSet<CellKey> = keys.iter().copied().collect();
        let known = crate::Known {
            active_subset: Some(&subset),
            empty_results: Some(&self.empty_results),
            unverified_zeros: Some(&self.unverified_zeros),
            kept: Some(&self.kept),
            tables: Some(&self.tables),
            keep_stored: true,
        };
        let ev = crate::evaluate_subset(doc, now, &self.parsed, keys, known);
        self.kept.extend(ev.kept.iter().copied());
        for k in keys {
            self.empty_results.remove(k);
            self.unverified_zeros.remove(k);
        }
        for (k, is_empty) in ev.resolved_zeros {
            self.unverified_zeros.remove(&k);
            if is_empty {
                self.empty_results.insert(k);
            } else {
                self.empty_results.remove(&k);
            }
        }
        self.empty_results.extend(ev.empties);
        let count = ev.results.len();
        apply_results(doc, ev.results);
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
        let has_single_col_range = self.range_deps.iter().any(|m| m.keys().any(|&(_, _, c0, c1)| c0 == c1));
        let has_multi_col_range = self.range_deps.iter().any(|m| m.keys().any(|&(_, _, c0, c1)| c0 < c1));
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
        let unique_ranges: usize = self.range_deps.iter().map(FxHashMap::len).sum();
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
}

fn apply_results(doc: &mut Document, results: Vec<(CellKey, office_core::model::Value)>) {
    if let Body::Workbook { sheets } = &mut doc.body {
        for ((s, r, c), value) in results {
            let cell = sheets[s].cell_mut(CellRef::new(r, c));
            if cell.value != value {
                cell.value = value;
            }
        }
    }
}

fn is_shared_cell(c: &SheetCell) -> bool {
    c.origin.get().and_then(|o| o.child(office_core::xml::ns::X, "f")).is_some_and(|f| f.attr("t") == Some("shared"))
}

/// Iteratively extracts all static cell/range precedents and volatility/dynamic flags from `expr`.
/// Iterative (explicit stack) so 100k-term flat chains never overflow the stack.
fn extract_deps(expr: &Expr, current_sheet: usize, sheet_names: &FxHashMap<String, usize>) -> StaticDeps {
    let mut out = StaticDeps::default();
    let mut stack: Vec<&Expr> = vec![expr];

    while let Some(node) = stack.pop() {
        match node {
            Expr::Number(_) | Expr::Text(_) | Expr::Bool(_) | Expr::Error(_) | Expr::Missing => {}
            Expr::Ref(r) => {
                let target_sheet = match r.sheet.as_deref() {
                    None => Some(current_sheet),
                    Some(name) => sheet_names.get(&name.to_ascii_lowercase()).copied(),
                };
                let Some(ts) = target_sheet else {
                    // Sheet name doesn't exist yet; adding a sheet later could resolve it.
                    out.always_dirty = true;
                    continue;
                };
                match r.end {
                    None => match (r.start.row, r.start.col) {
                        (Some(row), Some(col)) => out.cells.push((ts, row, col)),
                        _ => out.always_dirty = true,
                    },
                    Some(end) => match (r.start.row, r.start.col, end.row, end.col) {
                        (Some(r0), Some(c0), Some(r1), Some(c1)) => {
                            let (r0, r1) = (r0.min(r1), r0.max(r1));
                            let (c0, c1) = (c0.min(c1), c0.max(c1));
                            if r0 == r1 && c0 == c1 {
                                out.cells.push((ts, r0, c0));
                            } else {
                                out.ranges.push((ts, (r0, r1, c0, c1)));
                            }
                        }
                        // Whole-column or whole-row reference depends on sheet extent;
                        // also add full-span rect for static cycle detection.
                        (r0, c0, r1, c1) => {
                            let (ra, rb) = match (r0, r1) {
                                (Some(a), Some(b)) => (a.min(b), a.max(b)),
                                _ => (0, u32::MAX),
                            };
                            let (ca, cb) = match (c0, c1) {
                                (Some(a), Some(b)) => (a.min(b), a.max(b)),
                                _ => (0, u32::MAX),
                            };
                            out.ranges.push((ts, (ra, rb, ca, cb)));
                            out.always_dirty = true;
                        }
                    },
                }
            }
            Expr::Name(_) | Expr::Table(_) => {
                out.always_dirty = true;
                out.dynamic_ref = true;
            }
            Expr::Neg(e) | Expr::Percent(e) => stack.push(e),
            Expr::Binary(op, a, b) => {
                if matches!(op, Op::Range | Op::Intersect | Op::Union) {
                    out.always_dirty = true;
                    out.dynamic_ref = true;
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
                if matches!(name.as_str(), "NOW" | "TODAY" | "RAND" | "RANDBETWEEN" | crate::UNREADABLE) {
                    out.always_dirty = true;
                } else if matches!(name.as_str(), "INDIRECT" | "OFFSET") {
                    out.always_dirty = true;
                    out.dynamic_ref = true;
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
    out
}
