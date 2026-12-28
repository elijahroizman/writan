//! Lays a pivot table out: which items its rows and columns are for, what each cell comes to, and
//! what the labels say. Nothing here changes the workbook.

use std::cmp::Ordering;
use std::collections::HashMap;

use office_core::model::Value as CellValue;

use super::cache::{Cache, Item};
use super::def::{Axis, Def, Entry, Fun, ShowAs, Shown, DATA, NEXT, PREVIOUS};
use super::filter;
use super::tally::{Grid, ItemFormula, Measures, Out, Tally};
use crate::{numfmt, MAX_COLS, MAX_ROWS};

const NONE: u32 = u32::MAX;
/// The size of the box Excel holds the place of a table with no fields with.
pub const EMPTY: (u32, u32) = (18, 3);

/// What a row (or column) of the table is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Item,
    /// Sums up an item under what it sums. `None` uses each value's own function.
    Total(Option<Fun>),
    Grand,
    Blank,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub kind: Kind,
    /// Which of each level's items it's for, from the outermost.
    pub path: Vec<u32>,
    /// Which value it shows, when the values are on this axis.
    pub value: Option<usize>,
    /// Whether its cells show values.
    pub shows: bool,
    /// The function of the total it shows on its own row.
    pub fun: Option<Fun>,
    node: u32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Level {
    Field(usize),
    Values,
}

impl Line {
    /// One of a table that's there already.
    pub fn read(kind: Kind, path: Vec<u32>, value: Option<usize>) -> Line {
        let fun = if let Kind::Total(fun) = kind { fun } else { None };
        Line { kind, path, value, shows: true, fun, node: 0 }
    }
}

/// Items within items: the ones some record has, in the order they show.
#[derive(Debug, Default)]
struct Tree {
    nodes: Vec<Node>,
    find: HashMap<(u32, u32), u32, office_engine::FxBuildHasher>,
}

#[derive(Debug, Default)]
struct Node {
    /// Its place in its field's list.
    item: u32,
    parent: u32,
    depth: usize,
    kids: Vec<u32>,
}

impl Tree {
    fn new() -> Tree {
        Tree { nodes: vec![Node { item: NONE, parent: NONE, depth: 0, kids: Vec::new() }], find: HashMap::default() }
    }

    fn kid(&self, of: u32, item: u32) -> Option<u32> {
        self.find.get(&(of, item)).copied()
    }

    fn kid_or_new(&mut self, of: u32, item: u32) -> u32 {
        if let Some(n) = self.kid(of, item) {
            return n;
        }
        let n = self.nodes.len() as u32;
        self.nodes.push(Node { item, parent: of, depth: self.nodes[of as usize].depth + 1, kids: Vec::new() });
        self.nodes[of as usize].kids.push(n);
        self.find.insert((of, item), n);
        n
    }

    /// The items from the outermost to `node`.
    fn path(&self, mut node: u32) -> Vec<u32> {
        let mut out = Vec::new();
        while node != 0 {
            out.push(self.nodes[node as usize].item);
            node = self.nodes[node as usize].parent;
        }
        out.reverse();
        out
    }

    fn at(&self, path: &[u32]) -> Option<u32> {
        path.iter().try_fold(0, |n, item| self.kid(n, *item))
    }

    /// `node` with the item at `level` another one.
    fn beside(&self, node: u32, level: usize, item: u32) -> Option<u32> {
        let mut path = self.path(node);
        *path.get_mut(level)? = item;
        self.at(&path)
    }

    fn above(&self, mut node: u32, depth: usize) -> u32 {
        while self.nodes[node as usize].depth > depth {
            node = self.nodes[node as usize].parent;
        }
        node
    }
}

/// One of the two axes.
#[derive(Debug)]
pub struct Side {
    pub levels: Vec<Level>,
    pub lines: Vec<Line>,
    tree: Tree,
    /// The fields among its levels.
    fields: Vec<usize>,
}

/// What a cell of the table is, which decides how it looks.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Role {
    /// Part of the table with nothing in it.
    Empty,
    /// Part of the box of a table with no fields: whether it's at the left, right, top and bottom of that.
    Box([bool; 4]),
    /// The name of a field, with a menu.
    Button,
    /// Text that isn't any field's: a value's name over its column.
    Name,
    /// An item, or a total, on either axis. The field whose format it has, and how far in it is.
    Label {
        field: Option<usize>,
        indent: u32,
    },
    Value {
        value: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Put {
    pub row: u32,
    pub col: u32,
    pub value: CellValue,
    pub role: Role,
}

/// The words in a table that come from Excel's language, and not from the data.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub rows: String,
    pub cols: String,
    pub values: String,
    pub grand: String,
    pub all: String,
    pub several: String,
    pub blank: String,
    pub total: String,
    /// What the totals of a function are called, where that isn't English.
    pub functions: Vec<(Fun, String)>,
}

impl Words {
    fn function(&self, fun: Fun) -> &str {
        self.functions.iter().find(|(f, _)| *f == fun).map_or(fun.label(), |(_, w)| w)
    }
}

impl Default for Words {
    fn default() -> Words {
        Words {
            rows: "Row Labels".into(),
            cols: "Column Labels".into(),
            values: "Values".into(),
            grand: "Grand Total".into(),
            all: "(All)".into(),
            several: "(Multiple Items)".into(),
            blank: "(blank)".into(),
            total: "Total".into(),
            functions: Vec::new(),
        }
    }
}

/// A table laid out. Cells count from its top left corner.
#[derive(Debug)]
pub struct Layout {
    pub rows: Side,
    pub cols: Side,
    pub height: u32,
    pub width: u32,
    pub first_header_row: u32,
    pub first_data_row: u32,
    pub first_data_col: u32,
    pub cells: Vec<Put>,
    /// Labels merged over the cells they're for, as (row, column, last row, last column).
    pub merges: Vec<(u32, u32, u32, u32)>,
    /// The fields it's filtered by, over the table: their place from the first one's, name and choice.
    pub pages: Vec<Put>,
    /// How many rows and columns those take.
    pub page_size: (u32, u32),
    /// The records each cell's are among.
    pub kept: Vec<bool>,
    /// Which item of each field on an axis every record has.
    places: HashMap<usize, Vec<u32>>,
}

/// Which of a field's items each record has: their places in the table's own list, [`NONE`] for one
/// it doesn't list.
fn items_of(cache: &Cache, def: &Def, field: usize) -> Vec<u32> {
    let mut at = vec![NONE; cache.listed(field).len()];
    for (i, e) in def.fields[field].entries.iter().enumerate() {
        if let Entry::Value { at: place, .. } = e {
            if let Some(slot) = at.get_mut(*place as usize) {
                *slot = i as u32;
            }
        }
    }
    cache.places(field).into_iter().map(|p| at.get(p as usize).copied().unwrap_or(NONE)).collect()
}

/// Lays out a table as its definition has it, without working anything out: which cell is for what.
pub fn as_it_is(cache: &Cache, def: &Def, words: &Words) -> Layout {
    let rows = super::write::read_side(def, "rowItems", &def.rows);
    let cols = super::write::read_side(def, "colItems", &def.cols);
    let (measures, grid) = (Measures::new(cache, def), Grid::default());
    let sums = Sums { measures: &measures, grid: &grid, extra: &Extra::default() };
    let mut out = Drawn { cache, def, sums, rows: &rows, cols: &cols, words }.layout();
    (out.rows, out.cols) = (rows, cols);
    out
}

/// What calculated items add to each row and column, for each value.
type Extra = HashMap<(u32, u32), Vec<Out>, office_engine::FxBuildHasher>;

/// What every row and column comes to.
#[derive(Copy, Clone)]
struct Sums<'a> {
    measures: &'a Measures,
    grid: &'a Grid,
    extra: &'a Extra,
}

impl Sums<'_> {
    fn out(&self, value: usize, fun: Fun, row: u32, col: u32) -> Out {
        let own = self.measures.out(value, fun, self.grid.get(&(row, col)).map(|t| &**t));
        let more = if self.extra.is_empty() { None } else { self.extra.get(&(row, col)).and_then(|e| e[value]) };
        match (own, more) {
            (own, None) => own,
            (None, more) => more,
            (Some(Err(e)), _) | (_, Some(Err(e))) => Some(Err(e)),
            (Some(Ok(a)), Some(Ok(b))) => Some(Ok(join(fun, a, b))),
        }
    }
}

/// What two values that are worked out already come to together.
fn join(fun: Fun, a: f64, b: f64) -> f64 {
    match fun {
        Fun::Max => a.max(b),
        Fun::Min => a.min(b),
        Fun::Product => a * b,
        _ => a + b,
    }
}

struct Work<'a> {
    cache: &'a Cache,
    def: &'a Def,
    measures: Measures,
    places: HashMap<usize, Vec<u32>>,
    kept: Vec<bool>,
}

/// Lays out `def` over `cache`. `sliced` are the fields a slicer or a timeline picks from, which count
/// also when they're not in the table.
pub fn arrange(cache: &Cache, def: &Def, sliced: &[usize], words: &Words) -> Result<Layout, String> {
    let mut w = Work { cache, def, measures: Measures::new(cache, def), places: HashMap::new(), kept: vec![true; cache.records] };
    let of = |list: &[i64]| -> Vec<Level> {
        let level = |x: &i64| if *x == DATA { Level::Values } else { Level::Field(*x as usize) };
        // One value alone needs no level of its own.
        list.iter().map(level).filter(|l| *l != Level::Values || def.values.len() > 1).collect()
    };
    let (rows, cols) = (of(&def.rows), of(&def.cols));
    let fields =
        |levels: &[Level]| -> Vec<usize> { levels.iter().filter_map(|l| if let Level::Field(f) = l { Some(*f) } else { None }).collect() };
    let (row_fields, col_fields) = (fields(&rows), fields(&cols));
    let mut needed: Vec<usize> = row_fields.iter().chain(&col_fields).copied().collect();
    needed.extend(def.pages.iter().map(|p| p.field));
    needed.extend(sliced.iter().copied().filter(|f| def.fields.get(*f).is_some_and(Shown::hides)));
    needed.sort_unstable();
    needed.dedup();
    for f in needed {
        let items = items_of(cache, def, f);
        w.leave_out_hidden(f, &items);
        w.places.insert(f, items);
    }
    w.filter(&row_fields, &col_fields, sliced);

    let mut row_tree = w.tree(&row_fields)?;
    let mut col_tree = w.tree(&col_fields)?;
    let mut grid = w.tally(&row_tree, &col_tree);
    let extra = w.calculate(&mut row_tree.0, &mut col_tree.0, (&row_fields, &col_fields), &mut grid);
    let sums = Sums { measures: &w.measures, grid: &grid, extra: &extra };
    w.order(&mut row_tree.0, &row_fields, (&col_tree.0, &col_fields), &sums, true);
    w.order(&mut col_tree.0, &col_fields, (&row_tree.0, &row_fields), &sums, false);
    let rows = w.side(rows, row_fields, row_tree.0, Axis::Row)?;
    let cols = w.side(cols, col_fields, col_tree.0, Axis::Col)?;
    let Work { places, kept, measures, .. } = w;
    let sums = Sums { measures: &measures, grid: &grid, extra: &extra };
    let drawn = Drawn { cache, def, sums, rows: &rows, cols: &cols, words };
    let mut out = drawn.layout();
    (out.places, out.kept) = (places, kept);
    out.rows = rows;
    out.cols = cols;
    Ok(out)
}

impl Work<'_> {
    /// Leaves out the records with an item someone hid, or that the table isn't filtered to.
    fn leave_out_hidden(&mut self, field: usize, items: &[u32]) {
        let shown = &self.def.fields[field];
        let only = self.def.pages.iter().find(|p| p.field == field).and_then(|p| p.item);
        let keeps: Vec<bool> = (0..shown.entries.len() as u32)
            .map(|i| match only {
                Some(only) => i == only,
                None => shown.value(i).is_some_and(|(_, hidden, ..)| !hidden),
            })
            .collect();
        if keeps.iter().all(|k| *k) && items.iter().all(|i| *i != NONE) {
            return;
        }
        for (kept, item) in self.kept.iter_mut().zip(items) {
            *kept &= keeps.get(*item as usize).copied().unwrap_or(false);
        }
    }

    /// Leaves out what the filters on names, dates and totals do. Those on fields that aren't in the table count
    /// only for a timeline.
    fn filter(&mut self, rows: &[usize], cols: &[usize], sliced: &[usize]) {
        for by_total in [false, true] {
            for f in self.def.filters.iter().filter(|f| filter::is_by_total(&f.kind) == by_total) {
                let axis = [rows, cols].into_iter().find(|a| a.contains(&f.field));
                // A timeline picks from the dates themselves, also where they're in groups.
                let grouped = self.cache.fields.get(f.field).is_some_and(|c| c.group.as_ref().is_some_and(|g| !g.items.is_empty()));
                if f.kind.starts_with("date") && sliced.contains(&f.field) && (axis.is_none() || grouped) {
                    for (r, kept) in self.kept.iter_mut().enumerate().filter(|(_, k)| **k) {
                        *kept = filter::passes(f, self.cache.value(f.field, r), "", self.cache.system);
                    }
                    continue;
                }
                let Some(axis) = axis else { continue };
                let shown = &self.def.fields[f.field];
                let items = &self.places[&f.field];
                if !by_total {
                    let listed = self.cache.listed(f.field);
                    let passes: Vec<bool> = (0..shown.entries.len() as u32)
                        .map(|i| {
                            let Some((at, ..)) = shown.value(i) else { return false };
                            let text = label_text(self.cache, self.def, f.field, i, "(blank)");
                            listed.get(at as usize).is_some_and(|v| filter::passes(f, v, &text, self.cache.system))
                        })
                        .collect();
                    for (kept, item) in self.kept.iter_mut().zip(items) {
                        *kept &= passes.get(*item as usize).copied().unwrap_or(false);
                    }
                    continue;
                }
                // Each of its items comes to something within each item around it.
                let value = f.measure.unwrap_or(0).min(self.def.values.len().saturating_sub(1));
                let Some(fun) = self.def.values.get(value).map(|v| v.fun) else { continue };
                let depth = axis.iter().position(|a| *a == f.field).unwrap_or(0);
                let mut tallies: HashMap<Vec<u32>, Vec<Tally>> = HashMap::new();
                let path = |r: usize| axis[..=depth].iter().map(|a| self.places[a][r]).collect::<Vec<u32>>();
                for r in (0..self.kept.len()).filter(|&r| self.kept[r]) {
                    let own = tallies.entry(path(r)).or_insert_with(|| vec![Tally::default(); self.measures.columns.len()]);
                    self.measures.add(self.cache, r, own);
                }
                let mut within: HashMap<Vec<u32>, Vec<(u32, f64)>> = HashMap::new();
                for (path, tallies) in &tallies {
                    let n = self.measures.out(value, fun, Some(tallies)).and_then(Result::ok).unwrap_or(0.0);
                    within.entry(path[..depth].to_vec()).or_default().push((path[depth], n));
                }
                let keeps: HashMap<Vec<u32>, Vec<u32>> =
                    within.into_iter().map(|(around, list)| (around, filter::by_total(f, list))).collect();
                let passes: Vec<bool> = (0..self.kept.len())
                    .map(|r| {
                        let path = path(r);
                        self.kept[r] && keeps.get(&path[..depth]).is_some_and(|k| k.contains(&path[depth]))
                    })
                    .collect();
                self.kept = passes;
            }
        }
    }

    /// The items on an axis that the records left have, and where each record is among them.
    fn tree(&self, fields: &[usize]) -> Result<(Tree, Vec<u32>), String> {
        let mut tree = Tree::new();
        let columns: Vec<&Vec<u32>> = fields.iter().map(|f| &self.places[f]).collect();
        let mut at = vec![0; self.kept.len()];
        for r in (0..self.kept.len()).filter(|&r| self.kept[r]) {
            at[r] = columns.iter().fold(0, |n, column| tree.kid_or_new(n, column[r]));
        }
        // Then the items without any, for the fields that show those too.
        let mut whole = vec![0];
        for f in fields {
            let shown = &self.def.fields[*f];
            if shown.all {
                let listed = (0..shown.entries.len() as u32).filter(|&i| {
                    matches!(shown.entries[i as usize], Entry::Value { hidden: false, missing: false, .. }) && {
                        // The first and last of a range's groups are for what's outside it.
                        let (at, ..) = shown.value(i).unwrap();
                        let group = self.cache.fields.get(*f).and_then(|f| f.group.as_ref());
                        !group.is_some_and(|g| g.discrete().is_none() && (at == 0 || at as usize + 1 == g.items.len()))
                    }
                });
                let listed: Vec<u32> = listed.collect();
                if whole.len().saturating_mul(listed.len()) > MAX_ROWS as usize {
                    return Err(TOO_BIG.into());
                }
                for n in &whole {
                    for i in &listed {
                        tree.kid_or_new(*n, *i);
                    }
                }
            }
            whole = whole.iter().flat_map(|n| tree.nodes[*n as usize].kids.clone()).collect();
        }
        Ok((tree, at))
    }

    /// Sums the records up for every item on one axis with every one on the other.
    fn tally(&self, rows: &(Tree, Vec<u32>), cols: &(Tree, Vec<u32>)) -> Grid {
        let mut grid = Grid::default();
        let columns = self.measures.columns.len();
        for r in (0..self.kept.len()).filter(|&r| self.kept[r]) {
            let mut row = rows.1[r];
            loop {
                let mut col = cols.1[r];
                loop {
                    let own = grid.entry((row, col)).or_insert_with(|| vec![Tally::default(); columns.max(1)].into_boxed_slice());
                    if columns == 0 {
                        own[0].records += 1;
                    } else {
                        self.measures.add(self.cache, r, own);
                    }
                    if col == 0 {
                        break;
                    }
                    col = cols.0.nodes[col as usize].parent;
                }
                if row == 0 {
                    break;
                }
                row = rows.0.nodes[row as usize].parent;
            }
        }
        grid
    }

    /// Works out the items that are calculated from others of their field: in each row and column of the
    /// others' items, which then count in the totals over them, as in Excel.
    fn calculate(&self, rows: &mut Tree, cols: &mut Tree, (row_fields, col_fields): (&[usize], &[usize]), grid: &mut Grid) -> Extra {
        let mut extra = Extra::default();
        for (field, item, formula) in self.cache.calculated_items() {
            let on_rows = row_fields.contains(&field);
            if !on_rows && !col_fields.contains(&field) {
                continue;
            }
            let shown = &self.def.fields[field];
            let entry_of =
                |at: u32| shown.entries.iter().position(|e| matches!(e, Entry::Value { at: a, .. } if *a == at)).map(|i| i as u32);
            let Some(own) = entry_of(item).filter(|i| shown.value(*i).is_some_and(|v| !v.1)) else { continue };
            let formula = ItemFormula::new(&formula, &self.cache.fields[field].items);
            let (tree, fields) = if on_rows { (&mut *rows, row_fields) } else { (&mut *cols, col_fields) };
            let level = fields.iter().position(|f| *f == field).unwrap_or(0);
            // In every group of what's outside it, with everything inside that any other item has.
            // The entry of each group around it that an item is in, where those are groups of its field.
            let groups = |at: u32| -> Vec<Option<u32>> {
                let one = |f: &usize| {
                    let g = self.cache.fields[*f].group.as_ref().filter(|g| g.base == field)?;
                    let of = *g.discrete()?.get(at as usize)?;
                    self.def.fields[*f].entries.iter().position(|e| matches!(e, Entry::Value { at, .. } if *at == of)).map(|i| i as u32)
                };
                fields[..level].iter().map(one).collect()
            };
            let fixed = groups(item);
            let around: std::collections::BTreeSet<Vec<u32>> = (0..tree.nodes.len() as u32)
                .filter(|n| tree.nodes[*n as usize].depth == level)
                .map(|n| tree.path(n).into_iter().zip(&fixed).map(|(i, f)| f.unwrap_or(i)).collect())
                .collect();
            let inside: std::collections::BTreeSet<Vec<u32>> = (0..tree.nodes.len() as u32)
                .filter(|n| tree.nodes[*n as usize].depth == fields.len())
                .map(|n| tree.path(n)[level + 1..].to_vec())
                .collect();
            let reads: Vec<(u32, Option<u32>, Vec<Option<u32>>)> =
                formula.reads.iter().map(|(_, at)| (*at, entry_of(*at), groups(*at))).collect();
            let mut made = Vec::new();
            for path in around {
                let n = path.iter().fold(0, |n, i| tree.kid_or_new(n, *i));
                let mine = tree.kid_or_new(n, own);
                for rest in &inside {
                    made.push(rest.iter().fold(mine, |n, i| tree.kid_or_new(n, *i)));
                }
            }
            let (tree, other, depth) = if on_rows { (&*rows, &*cols, col_fields.len()) } else { (&*cols, &*rows, row_fields.len()) };
            let across: Vec<u32> = (0..other.nodes.len() as u32).filter(|n| other.nodes[*n as usize].depth == depth).collect();
            for mine in made {
                for beside in &across {
                    let outs: Vec<Out> = (0..self.def.values.len())
                        .map(|value| {
                            let fun = self.def.values[value].fun;
                            let of = |at: u32| {
                                let node = reads.iter().find(|r| r.0 == at).and_then(|(_, entry, around)| {
                                    let mut path = tree.path(mine);
                                    path[level] = (*entry)?;
                                    path.iter_mut().zip(around).for_each(|(p, g)| *p = g.unwrap_or(*p));
                                    tree.at(&path)
                                });
                                let key = node.map(|n| if on_rows { (n, *beside) } else { (*beside, n) });
                                let sums = Sums { measures: &self.measures, grid, extra: &extra };
                                key.and_then(|k| sums.out(value, fun, k.0, k.1)).and_then(Result::ok).unwrap_or(0.0)
                            };
                            Some(formula.out(of))
                        })
                        .collect();
                    let mut a = mine;
                    loop {
                        let mut b = *beside;
                        loop {
                            let into = extra.entry(if on_rows { (a, b) } else { (b, a) }).or_insert_with(|| vec![None; outs.len()]);
                            for ((into, out), v) in into.iter_mut().zip(&outs).zip(&self.def.values) {
                                *into = match (*into, *out) {
                                    (Some(Ok(x)), Some(Ok(y))) => Some(Ok(join(v.fun, x, y))),
                                    (Some(Err(e)), _) | (_, Some(Err(e))) => Some(Err(e)),
                                    (x, y) => x.or(y),
                                };
                            }
                            if b == 0 {
                                break;
                            }
                            b = other.nodes[b as usize].parent;
                        }
                        if a == 0 {
                            break;
                        }
                        a = tree.nodes[a as usize].parent;
                    }
                }
            }
        }
        extra
    }

    /// Puts each item's own in the order they're listed, or that of what they come to.
    fn order(&self, tree: &mut Tree, fields: &[usize], (other, others): (&Tree, &[usize]), sums: &Sums<'_>, rows: bool) {
        // Ones that come to the same stay in the order they have now.
        let mut now: HashMap<Vec<u32>, usize> = HashMap::new();
        if fields.iter().any(|f| self.def.fields[*f].sort.as_ref().is_some_and(|s| s.by.is_some())) {
            let (name, axis) = if rows { ("rowItems", &self.def.rows) } else { ("colItems", &self.def.cols) };
            let side = super::write::read_side(self.def, name, axis);
            for (i, line) in side.lines.iter().enumerate().filter(|(_, l)| l.kind == Kind::Item) {
                let path = line.path.iter().zip(&side.levels).filter(|(_, l)| **l != Level::Values).map(|(p, _)| *p);
                let path: Vec<u32> = path.collect();
                for depth in 1..=path.len() {
                    now.entry(path[..depth].to_vec()).or_insert(i);
                }
            }
        }
        for n in 0..tree.nodes.len() {
            let mut kids = std::mem::take(&mut tree.nodes[n].kids);
            kids.sort_by_key(|k| tree.nodes[*k as usize].item);
            let sort = fields.get(tree.nodes[n].depth).and_then(|f| self.def.fields[*f].sort.as_ref());
            if let Some((down, (value, at))) = sort.and_then(|s| Some((s.down, s.by.as_ref()?))) {
                // In one column: the items that say which, from the outermost.
                let mut path = Vec::new();
                for f in others {
                    match at.iter().find(|(field, _)| field == f) {
                        Some((_, item)) => path.push(*item),
                        None => break,
                    }
                }
                let across = other.at(&path).unwrap_or(0);
                let fun = self.def.values.get(*value).map(|v| v.fun).unwrap_or_default();
                let of = |k: &u32| {
                    let (row, col) = if rows { (*k, across) } else { (across, *k) };
                    sums.out(*value, fun, row, col).and_then(Result::ok)
                };
                let mut keyed: Vec<(Option<f64>, u32)> = kids.iter().map(|k| (of(k), *k)).collect();
                // From the most down, equal ones come the other way around too, as in Excel.
                if down {
                    keyed.reverse();
                }
                keyed.sort_by_key(|(_, k)| now.get(&tree.path(*k)).copied().unwrap_or(usize::MAX));
                keyed.sort_by(|a, b| match (a.0, b.0) {
                    (Some(a), Some(b)) if down => b.total_cmp(&a),
                    (Some(a), Some(b)) => a.total_cmp(&b),
                    // Nothing goes last.
                    (a, b) => b.is_some().cmp(&a.is_some()),
                });
                kids = keyed.into_iter().map(|k| k.1).collect();
            }
            tree.nodes[n].kids = kids;
        }
    }

    fn side(&self, levels: Vec<Level>, fields: Vec<usize>, tree: Tree, axis: Axis) -> Result<Side, String> {
        let mut side = Side { levels, lines: Vec::new(), tree, fields };
        let mut lines = Vec::new();
        if side.levels.is_empty() {
            lines.push(Line { kind: Kind::Item, path: Vec::new(), value: None, shows: true, fun: None, node: 0 });
        } else {
            self.lines(&side, axis, 0, 0, None, &mut Vec::new(), &mut lines)?;
        }
        let grand = if axis == Axis::Row { "rowGrandTotals" } else { "colGrandTotals" };
        if !side.fields.is_empty() && self.def.on(grand, true) {
            for value in self.values_of(&side) {
                lines.push(Line { kind: Kind::Grand, path: vec![0], value, shows: true, fun: None, node: 0 });
            }
        }
        side.lines = lines;
        Ok(side)
    }

    /// Each value, when they're on this axis.
    fn values_of(&self, side: &Side) -> Vec<Option<usize>> {
        if side.levels.contains(&Level::Values) {
            (0..self.def.values.len()).map(Some).collect()
        } else {
            vec![None]
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lines(
        &self,
        side: &Side,
        axis: Axis,
        level: usize,
        node: u32,
        value: Option<usize>,
        path: &mut Vec<u32>,
        out: &mut Vec<Line>,
    ) -> Result<(), String> {
        let here = side.levels[level];
        let kids: Vec<(u32, u32, Option<usize>)> = match here {
            Level::Values => (0..self.def.values.len()).map(|v| (v as u32, node, Some(v))).collect(),
            Level::Field(_) => side.tree.nodes[node as usize].kids.iter().map(|k| (side.tree.nodes[*k as usize].item, *k, value)).collect(),
        };
        let field = if let Level::Field(f) = here { Some(&self.def.fields[f]) } else { None };
        let after = &side.levels[level + 1..];
        // Values still to be told apart further in.
        let open = value.is_none() && after.contains(&Level::Values);
        let more_fields = after.iter().any(|l| matches!(l, Level::Field(_)));
        let outline = axis == Axis::Row && field.map_or_else(|| self.def.on("outline", false), |f| f.outline);
        for (item, node, value) in kids {
            path.push(item);
            let line = |kind, value, shows, fun, path: &[u32]| Line { kind, path: path.to_vec(), value, shows, fun, node };
            let folded = field.is_some_and(|f| f.value(item).is_some_and(|(_, _, folded, _)| folded)) && more_fields;
            if after.is_empty() || folded && !open {
                out.push(line(Kind::Item, value, true, None, path));
            } else {
                let totals = field.filter(|f| f.subtotals && more_fields).map(|f| {
                    let own: Vec<Option<Fun>> = f.functions.iter().map(|f| Some(*f)).collect();
                    if own.is_empty() {
                        vec![None]
                    } else {
                        own
                    }
                });
                let mut totals = totals.unwrap_or_default();
                if folded && totals.is_empty() {
                    totals.push(None);
                }
                let on_top = outline && field.is_some_and(|f| f.top) && totals.len() == 1 && !open && !folded;
                if outline {
                    let fun = if on_top { totals[0] } else { None };
                    out.push(line(Kind::Item, value, on_top, fun, path));
                }
                if !folded {
                    self.lines(side, axis, level + 1, node, value, path, out)?;
                }
                if !on_top {
                    for fun in totals {
                        let each = if open { self.values_of(side) } else { vec![value] };
                        out.extend(each.into_iter().map(|v| line(Kind::Total(fun), v, true, fun, path)));
                    }
                }
            }
            if axis == Axis::Row && field.is_some_and(|f| f.blank_row) && !after.is_empty() {
                out.push(line(Kind::Blank, value, false, None, path));
            }
            path.pop();
            if out.len() > if axis == Axis::Row { MAX_ROWS } else { MAX_COLS } as usize {
                return Err(TOO_BIG.into());
            }
        }
        Ok(())
    }
}

pub const TOO_BIG: &str = "The PivotTable wouldn’t fit on the sheet. Take a field out, or filter one.";

/// What an item says.
pub fn label(cache: &Cache, def: &Def, field: usize, item: u32, blank: &str) -> CellValue {
    let Some((at, _, _, name)) = def.fields[field].value(item) else { return CellValue::Empty };
    if let Some(name) = name {
        return CellValue::Text(name.into());
    }
    match cache.listed(field).get(at as usize) {
        None | Some(Item::Blank) => CellValue::Text(blank.into()),
        Some(v) => v.value(),
    }
}

/// The number format an item's label has.
pub fn label_format(cache: &Cache, def: &Def, field: usize) -> Option<u32> {
    // A group is text, or a value of the field under it.
    let spans = cache.fields.get(field).and_then(|f| f.group.as_ref()).is_some_and(|g| !g.items.is_empty() && g.discrete().is_none());
    if spans {
        return None;
    }
    let own = def.fields[field].format;
    own.or_else(|| cache.fields.get(field).map(|f| f.format)).filter(|f| *f != 0)
}

/// What an item says, as text.
pub fn label_text(cache: &Cache, def: &Def, field: usize, item: u32, blank: &str) -> String {
    let value = label(cache, def, field, item, blank);
    let place = def.fields[field].value(item).map(|v| v.0);
    let is_date = matches!(place.and_then(|p| cache.listed(field).get(p as usize)), Some(Item::Date(_)));
    let usual = match value {
        CellValue::Number(n) if is_date && n < 1.0 => "h:mm:ss AM/PM",
        CellValue::Number(n) if is_date && n.fract() != 0.0 => "m/d/yyyy h:mm",
        _ if is_date => "m/d/yyyy",
        _ => "General",
    };
    let own = label_format(cache, def, field);
    let code = own.and_then(|id| cache.codes.get(&id).map(String::as_str).or_else(|| numfmt::builtin(id))).unwrap_or(usual);
    numfmt::format(&value, code, cache.system).text
}

/// A field as the table calls it.
pub fn field_name<'a>(cache: &'a Cache, def: &'a Def, field: usize) -> &'a str {
    let own = def.fields.get(field).and_then(|f| f.name.as_deref());
    own.or_else(|| cache.fields.get(field).map(|f| f.name.as_str())).unwrap_or_default()
}

struct Drawn<'a> {
    cache: &'a Cache,
    def: &'a Def,
    sums: Sums<'a>,
    rows: &'a Side,
    cols: &'a Side,
    words: &'a Words,
}

fn text(s: &str) -> CellValue {
    if s.is_empty() {
        CellValue::Empty
    } else {
        CellValue::Text(s.into())
    }
}

impl Drawn<'_> {
    fn layout(&self) -> Layout {
        let def = self.def;
        let (pages, page_size) = self.pages();
        let empty = || Side { levels: Vec::new(), lines: Vec::new(), tree: Tree::new(), fields: Vec::new() };
        let mut out = Layout {
            rows: empty(),
            cols: empty(),
            height: EMPTY.0,
            width: EMPTY.1,
            first_header_row: 1,
            first_data_row: 1,
            first_data_col: 0,
            cells: Vec::new(),
            merges: Vec::new(),
            pages,
            page_size,
            kept: Vec::new(),
            places: HashMap::new(),
        };
        let any = !self.rows.levels.is_empty() || !self.cols.levels.is_empty() || !def.values.is_empty();
        if !any {
            for row in 0..out.height {
                out.cells.extend((0..out.width).map(|col| {
                    let edges = [col == 0, col + 1 == out.width, row == 0, row + 1 == out.height];
                    Put { row, col, value: CellValue::Empty, role: Role::Box(edges) }
                }));
            }
            return out;
        }
        let only_values = self.cols.levels == [Level::Values];
        // A row that says the columns are values, which Excel 2010 and later leave out.
        let values_row = def.is_classic() || !def.more().is_some_and(|m| super::def::on(m, "hideValuesRow", false));
        let classic = def.is_classic() && self.cols.levels.is_empty() && !def.values.is_empty();
        let depth = self.cols.levels.len() as u32;
        (out.first_header_row, out.first_data_row) = match () {
            () if classic && def.values.len() == 1 => (2, 2),
            () if depth == 0 => (1, 1),
            () if only_values && !values_row => (0, 1),
            () => (1, depth + 1),
        };
        let places = self.label_columns();
        out.first_data_col = match self.rows.levels.is_empty() {
            // The name of the value goes beside what it comes to in each column.
            true => u32::from(!self.cols.fields.is_empty()),
            false => places.last().map_or(0, |l| l + 1),
        };
        let has_values = !def.values.is_empty();
        out.width = out.first_data_col + if has_values || depth > 0 { self.cols.lines.len() as u32 } else { 0 };
        out.width = out.width.max(1);
        let shown_rows = if has_values || !self.rows.levels.is_empty() { self.rows.lines.len() as u32 } else { 0 };
        out.height = out.first_data_row + shown_rows;
        let mut grid: Vec<Put> = Vec::with_capacity((out.width * out.height) as usize);
        for row in 0..out.height {
            grid.extend((0..out.width).map(|col| Put { row, col, value: CellValue::Empty, role: Role::Empty }));
        }
        let width = out.width;
        let mut set = |row: u32, col: u32, value: CellValue, role: Role| {
            if let Some(put) = grid.get_mut((row * width + col) as usize).filter(|_| col < width) {
                (put.value, put.role) = (value, role);
            }
        };
        self.headers(&out, &places, only_values, classic, &mut set);
        self.column_labels(&out, only_values && !values_row, &mut set);
        self.row_labels(&out, &places, &mut set);
        if has_values {
            for (r, row) in self.rows.lines.iter().enumerate() {
                for (c, col) in self.cols.lines.iter().enumerate() {
                    let value = row.value.or(col.value).unwrap_or(0);
                    let shown = if row.shows && col.shows { self.cell(value, row, col) } else { CellValue::Empty };
                    set(out.first_data_row + r as u32, out.first_data_col + c as u32, shown, Role::Value { value });
                }
            }
        }
        out.cells = grid;
        if def.on("mergeItem", false) {
            out.merges = self.merges(&out, &places);
        }
        out
    }

    /// Which column of the table each level of the rows has its labels in.
    fn label_columns(&self) -> Vec<u32> {
        let mut at = 0;
        let mut out = Vec::new();
        for level in &self.rows.levels {
            out.push(at);
            let shares = match level {
                Level::Field(f) => self.def.fields[*f].compact && self.def.fields[*f].outline,
                Level::Values => self.def.on("compactData", true) && self.def.on("outline", false),
            };
            at += u32::from(!shares);
        }
        out
    }

    /// Names of fields and values over their labels and cells.
    fn headers(&self, out: &Layout, places: &[u32], only_values: bool, classic: bool, set: &mut impl FnMut(u32, u32, CellValue, Role)) {
        let (def, words) = (self.def, self.words);
        let named = def.on("showHeaders", true);
        let one = match def.values.as_slice() {
            [v] => Some(self.value_name(v)),
            _ => None,
        };
        let last = out.first_data_row - 1;
        let compact = def.on("compact", true);
        let caption = |own: &str, or: &str| def.root.attr(own).map_or_else(|| or.to_string(), office_core::formats::xlsx::unescape);
        if self.cols.levels.is_empty() {
            match &one {
                Some(name) if classic => set(0, 0, text(name), Role::Button),
                Some(name) => set(0, out.first_data_col, text(name), Role::Name),
                None => {}
            }
            if classic {
                set(last, out.first_data_col, text(&words.total), Role::Name);
            }
        } else if !only_values || out.first_data_row > 1 {
            if let Some(name) = &one {
                let (row, role) = if self.rows.levels.is_empty() { (out.first_data_row, Role::Name) } else { (0, Role::Button) };
                set(row, 0, text(name), role);
            }
            if named {
                if compact && !self.cols.fields.is_empty() {
                    set(0, out.first_data_col, text(&caption("colHeaderCaption", &words.cols)), Role::Button);
                } else {
                    for (i, level) in self.cols.levels.iter().enumerate() {
                        set(0, out.first_data_col + i as u32, text(&self.level_name(level)), Role::Button);
                    }
                }
            }
        }
        if !named {
            return;
        }
        for (i, level) in self.rows.levels.iter().enumerate() {
            if i > 0 && places[i] == places[i - 1] {
                continue;
            }
            // Then the names of the others go unsaid.
            let name = match compact {
                true if i == 0 => caption("rowHeaderCaption", &words.rows),
                true => String::new(),
                false => self.level_name(level),
            };
            set(last, places[i], text(&name), Role::Button);
        }
    }

    fn level_name(&self, level: &Level) -> String {
        match level {
            Level::Field(f) => field_name(self.cache, self.def, *f).to_string(),
            Level::Values => {
                self.def.root.attr("dataCaption").map_or_else(|| self.words.values.clone(), office_core::formats::xlsx::unescape)
            }
        }
    }

    fn value_name(&self, v: &super::def::Value) -> String {
        if v.name.is_empty() {
            field_name(self.cache, self.def, v.field).to_string()
        } else {
            v.name.clone()
        }
    }

    /// What a line's label at `level` says, and the field it's of.
    fn item(&self, side: &Side, line: &Line, level: usize) -> (CellValue, Option<usize>) {
        match side.levels[level] {
            Level::Values => (text(&self.value_name(&self.def.values[line.path[level] as usize])), None),
            Level::Field(f) => (label(self.cache, self.def, f, line.path[level], &self.words.blank), Some(f)),
        }
    }

    /// What a total is called.
    fn total(&self, side: &Side, line: &Line) -> String {
        let of_value = line.value.filter(|_| side.levels.contains(&Level::Values)).map(|v| self.value_name(&self.def.values[v]));
        if line.kind == Kind::Grand {
            return match of_value {
                Some(name) => format!("{} {name}", self.words.total),
                None => {
                    self.def.root.attr("grandTotalCaption").map_or_else(|| self.words.grand.clone(), office_core::formats::xlsx::unescape)
                }
            };
        }
        let Some((Level::Field(f), item)) = line.path.len().checked_sub(1).map(|i| (side.levels[i], line.path[i])) else {
            return String::new();
        };
        let item = label_text(self.cache, self.def, f, item, &self.words.blank);
        if let Some(own) = &self.def.fields[f].total_name {
            return if own.contains('?') { own.replace('?', &item) } else { own.clone() };
        }
        // The values before the field's own level are said by the line above.
        let inside = side.levels.iter().position(|l| *l == Level::Values).is_some_and(|i| i >= line.path.len());
        match (line.fun, of_value.filter(|_| inside)) {
            (Some(fun), Some(name)) => format!("{item} {} {name}", self.words.function(fun)),
            (Some(fun), None) => format!("{item} {}", self.words.function(fun)),
            (None, Some(name)) => format!("{item} {name}"),
            (None, None) => format!("{item} {}", self.words.total),
        }
    }

    fn column_labels(&self, out: &Layout, no_values_row: bool, set: &mut impl FnMut(u32, u32, CellValue, Role)) {
        let top = u32::from(!no_values_row);
        let mut before: &[u32] = &[];
        if self.cols.levels.is_empty() {
            return;
        }
        for (i, line) in self.cols.lines.iter().enumerate() {
            let col = out.first_data_col + i as u32;
            match line.kind {
                Kind::Item => {
                    let same = line.path.iter().zip(before).take_while(|(a, b)| a == b).count();
                    for level in 0..line.path.len() {
                        let repeats = matches!(self.cols.levels[level], Level::Field(f) if self.def.fields[f].repeat);
                        if level >= same || repeats {
                            let (value, field) = self.item(self.cols, line, level);
                            let role = if field.is_some() { Role::Label { field, indent: 0 } } else { Role::Name };
                            set(top + level as u32, col, value, role);
                        }
                    }
                }
                _ => {
                    let level = if line.kind == Kind::Grand { 0 } else { line.path.len() as u32 - 1 };
                    set(top + level, col, text(&self.total(self.cols, line)), Role::Name);
                }
            }
            before = &line.path;
        }
    }

    fn row_labels(&self, out: &Layout, places: &[u32], set: &mut impl FnMut(u32, u32, CellValue, Role)) {
        // Excel writes one more in than this says, and 127 for none.
        let step = match self.def.root.attr("indent").and_then(|v| v.parse::<u32>().ok()) {
            Some(127) => 0,
            Some(n) => n.min(15) + 1,
            None => 1,
        };
        let indent = |level: usize| places[..level].iter().filter(|p| **p == places[level]).count() as u32 * step;
        let mut before: &[u32] = &[];
        if self.rows.levels.is_empty() {
            return;
        }
        for (i, line) in self.rows.lines.iter().enumerate() {
            let row = out.first_data_row + i as u32;
            match line.kind {
                Kind::Item => {
                    let same = line.path.iter().zip(before).take_while(|(a, b)| a == b).count();
                    for level in 0..line.path.len() {
                        let repeats = matches!(self.rows.levels[level], Level::Field(f) if self.def.fields[f].repeat);
                        // One in the same column as a later level has no room.
                        let room = level + 1 == line.path.len() || places[level + 1] != places[level];
                        if room && (level >= same || repeats) {
                            let (value, field) = self.item(self.rows, line, level);
                            set(row, places[level], value, Role::Label { field, indent: indent(level) });
                        }
                    }
                }
                Kind::Blank => {}
                Kind::Grand => set(row, 0, text(&self.total(self.rows, line)), Role::Label { field: None, indent: 0 }),
                Kind::Total(_) => {
                    let level = line.path.len() - 1;
                    set(row, places[level], text(&self.total(self.rows, line)), Role::Label { field: None, indent: indent(level) });
                }
            }
            if line.kind != Kind::Blank {
                before = &line.path;
            }
        }
    }

    /// The labels someone wants merged over the rows and columns they're for: an item's over its own
    /// items and their totals, and a total's over the room for the labels it has none of.
    fn merges(&self, out: &Layout, places: &[u32]) -> Vec<(u32, u32, u32, u32)> {
        let mut merges = Vec::new();
        // For each: the level, the first and last line, and whether it goes on over the levels after.
        let spans = |side: &Side, put: &mut dyn FnMut(usize, u32, u32, bool)| {
            for level in 0..side.levels.len().saturating_sub(1) {
                let inside = |i: usize| side.lines.get(i).filter(|l| l.kind != Kind::Grand && l.path.len() > level + 1);
                let mut from = 0;
                for i in 1..=side.lines.len() {
                    if inside(i).zip(inside(from)).is_some_and(|(a, b)| a.path[..=level] == b.path[..=level]) {
                        continue;
                    }
                    if i - from > 1 && inside(from).is_some() {
                        put(level, from as u32, i as u32 - 1, false);
                    }
                    from = i;
                }
            }
            for (i, line) in side.lines.iter().enumerate().filter(|(_, l)| matches!(l.kind, Kind::Total(_) | Kind::Grand)) {
                let level = if line.kind == Kind::Grand { 0 } else { line.path.len() - 1 };
                put(level, i as u32, i as u32, true);
            }
        };
        let tabular = |l: usize| matches!(self.rows.levels.get(l), Some(Level::Field(f)) if !self.def.fields[*f].outline);
        spans(self.rows, &mut |level, a, b, total| {
            let (col, last) = (places[level], out.first_data_col - 1);
            if tabular(level) && (!total || last > col) {
                merges.push((out.first_data_row + a, col, out.first_data_row + b, if total { last } else { col }));
            }
        });
        let top = u32::from(out.first_header_row > 0);
        spans(self.cols, &mut |level, a, b, total| {
            let (row, last) = (top + level as u32, out.first_data_row - 1);
            if !total || last > row {
                merges.push((row, out.first_data_col + a, if total { last } else { row }, out.first_data_col + b));
            }
        });
        merges.retain(|m| self.rows.levels.len() + self.cols.levels.len() > 0 && (m.0, m.1) != (m.2, m.3));
        merges
    }

    // ---- values ----

    fn out(&self, value: usize, fun: Fun, row: u32, col: u32) -> Out {
        self.sums.out(value, fun, row, col)
    }

    fn cell(&self, value: usize, row: &Line, col: &Line) -> CellValue {
        let v = &self.def.values[value];
        // Two subtotals of different kinds that meet have nothing to say.
        let fun = match (row.fun, col.fun) {
            (Some(a), Some(b)) if a != b => return CellValue::Empty,
            (a, b) => a.or(b).unwrap_or(v.fun),
        };
        let shown = self.shown(value, fun, row.node, col.node);
        match shown {
            Some(Ok(n)) => CellValue::Number(n),
            Some(Err(e)) => match self.def.root.attr("errorCaption").filter(|_| self.def.on("showError", false)) {
                Some(own) => text(own),
                None if self.def.on("showError", false) => CellValue::Empty,
                None => CellValue::Error(e.into()),
            },
            None => match self.def.root.attr("missingCaption").filter(|_| self.def.on("showMissing", true)) {
                Some(own) => own.parse().map_or_else(|_| text(own), CellValue::Number),
                None => CellValue::Empty,
            },
        }
    }

    /// What a value shows for a row and a column: itself, or how it compares.
    fn shown(&self, value: usize, fun: Fun, row: u32, col: u32) -> Out {
        let v = &self.def.values[value];
        let own = self.out(value, fun, row, col);
        let of = |row: u32, col: u32| self.out(value, fun, row, col);
        let over = |a: Out, b: Out| -> Out {
            match (a, b) {
                (Some(Err(e)), _) | (_, Some(Err(e))) => Some(Err(e)),
                (None, _) => None,
                (Some(Ok(_)), None) => None,
                (Some(Ok(_)), Some(Ok(0.0))) => Some(Err("#DIV/0!")),
                (Some(Ok(a)), Some(Ok(b))) => Some(Ok(a / b)),
            }
        };
        match v.show {
            ShowAs::Normal => own,
            // Nothing is 0% of something.
            ShowAs::PercentOfTotal => over(own.or(Some(Ok(0.0))), of(0, 0)),
            ShowAs::PercentOfRow => over(own.or(Some(Ok(0.0))), of(row, 0)),
            ShowAs::PercentOfCol => over(own.or(Some(Ok(0.0))), of(0, col)),
            ShowAs::Index => match (own, of(row, 0), of(0, col), of(0, 0)) {
                (Some(Ok(a)), Some(Ok(r)), Some(Ok(c)), Some(Ok(all))) if r * c != 0.0 => Some(Ok(a * all / (r * c))),
                (None, ..) => None,
                (Some(Err(e)), ..) => Some(Err(e)),
                _ => Some(Err("#DIV/0!")),
            },
            ShowAs::PercentOfParentRow => over(own, of(if row == 0 { 0 } else { self.rows.tree.nodes[row as usize].parent }, col)),
            ShowAs::PercentOfParentCol => over(own, of(row, if col == 0 { 0 } else { self.cols.tree.nodes[col as usize].parent })),
            _ => self.along(v, own, row, col, &of, &over),
        }
    }

    /// What a value shows against, or along, the items of its base field.
    fn along(
        &self,
        v: &super::def::Value,
        own: Out,
        row: u32,
        col: u32,
        // Not `dyn`, or the code they call loads with every workbook (see `on_demand`).
        of: &impl Fn(u32, u32) -> Out,
        over: &impl Fn(Out, Out) -> Out,
    ) -> Out {
        let level = |side: &Side| side.fields.iter().position(|f| *f == v.base_field);
        let (side, level, node, on_rows) = match (level(self.rows), level(self.cols)) {
            (Some(l), _) => (self.rows, l, row, true),
            (_, Some(l)) => (self.cols, l, col, false),
            // It isn't in the table, so there's nothing to go along.
            _ => return Some(Err("#N/A")),
        };
        let tree = &side.tree;
        let at = |n: Option<u32>| n.and_then(|n| if on_rows { of(n, col) } else { of(row, n) });
        // A row for more than one of the base field's items.
        if tree.nodes[node as usize].depth <= level {
            return None;
        }
        let mine = tree.nodes[tree.above(node, level + 1) as usize].item;
        let around = tree.above(node, level);
        let siblings: Vec<u32> = tree.nodes[around as usize].kids.iter().map(|k| tree.nodes[*k as usize].item).collect();
        let place = siblings.iter().position(|i| *i == mine).unwrap_or(0);
        match v.show {
            ShowAs::Difference | ShowAs::Percent | ShowAs::PercentDiff => {
                let other = match v.base_item {
                    PREVIOUS => place.checked_sub(1).and_then(|i| siblings.get(i)).copied(),
                    NEXT => siblings.get(place + 1).copied(),
                    item => Some(item),
                };
                let Some(other) = other else {
                    return match v.show {
                        // The first has none before it.
                        ShowAs::Percent => own.map(|o| o.map(|_| 1.0)),
                        _ => None,
                    };
                };
                if other == mine {
                    return match v.show {
                        ShowAs::Percent => own.map(|o| o.map(|_| 1.0)),
                        _ => None,
                    };
                }
                let listed = self.def.fields[v.base_field].value(other).is_some_and(|(_, hidden, ..)| !hidden);
                if !listed {
                    return Some(Err("#N/A"));
                }
                let base = at(tree.beside(node, level, other));
                match v.show {
                    ShowAs::Percent | ShowAs::PercentDiff if own.is_none() => Some(Err("#NULL!")),
                    ShowAs::Percent | ShowAs::PercentDiff if base.is_none() => None,
                    ShowAs::Percent => over(own, base),
                    _ => {
                        let zero = |o: Out| if own.is_none() && base.is_none() { None } else { o.or(Some(Ok(0.0))) };
                        let less = match (zero(own), zero(base)) {
                            (Some(Ok(a)), Some(Ok(b))) => Some(Ok(a - b)),
                            (Some(Err(e)), _) | (_, Some(Err(e))) => Some(Err(e)),
                            _ => None,
                        };
                        match v.show {
                            ShowAs::Difference => less,
                            _ => over(less, base),
                        }
                    }
                }
            }
            ShowAs::RunTotal | ShowAs::PercentOfRunningTotal => {
                let mut sum = 0.0;
                for item in &siblings[..=place] {
                    match at(tree.beside(node, level, *item)) {
                        Some(Ok(n)) => sum += n,
                        Some(Err(e)) => return Some(Err(e)),
                        None => {}
                    }
                }
                if v.show == ShowAs::RunTotal {
                    return Some(Ok(sum));
                }
                let mut whole = 0.0;
                for item in &siblings {
                    whole += at(tree.beside(node, level, *item)).and_then(Result::ok).unwrap_or(0.0);
                }
                over(Some(Ok(sum)), Some(Ok(whole)))
            }
            ShowAs::PercentOfParent => over(own, at(Some(tree.above(node, level + 1)))),
            ShowAs::RankAscending | ShowAs::RankDescending => {
                let mine = match own? {
                    Ok(n) => n,
                    Err(e) => return Some(Err(e)),
                };
                let up = v.show == ShowAs::RankAscending;
                let mut before: Vec<f64> = siblings
                    .iter()
                    .filter_map(|i| at(tree.beside(node, level, *i)).and_then(Result::ok))
                    .filter(|n| if up { *n < mine } else { *n > mine })
                    .collect();
                // Equal ones share a place, and take up only one.
                before.sort_by(f64::total_cmp);
                before.dedup();
                Some(Ok(before.len() as f64 + 1.0))
            }
            _ => own,
        }
    }

    // ---- the filters over the table ----

    fn pages(&self) -> (Vec<Put>, (u32, u32)) {
        let def = self.def;
        let count = def.pages.len() as u32;
        if count == 0 {
            return (Vec::new(), (0, 0));
        }
        let wrap = def.root.attr("pageWrap").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let wrap = if wrap == 0 { count } else { wrap.min(count) };
        let across = def.on("pageOverThenDown", false);
        let mut out = Vec::new();
        let (mut rows, mut cols) = (0, 0);
        for (i, page) in def.pages.iter().enumerate() {
            let i = i as u32;
            let (row, col) = if across { (i / wrap, i % wrap) } else { (i % wrap, i / wrap) };
            (rows, cols) = (rows.max(row + 1), cols.max(col + 1));
            // Each is a name, what's picked, and an empty column.
            out.push(Put { row, col: col * 3, value: text(field_name(self.cache, def, page.field)), role: Role::Button });
            let shown = &def.fields[page.field];
            let (value, field) = match page.item {
                Some(item) => (label(self.cache, def, page.field, item, &self.words.blank), Some(page.field)),
                None if shown.hides() => {
                    let left: Vec<u32> =
                        (0..shown.entries.len() as u32).filter(|i| shown.value(*i).is_some_and(|(_, hidden, ..)| !hidden)).collect();
                    match left.as_slice() {
                        [one] => (label(self.cache, def, page.field, *one, &self.words.blank), Some(page.field)),
                        _ => (text(&self.words.several), None),
                    }
                }
                None => (text(&self.words.all), None),
            };
            let role = if field.is_some() { Role::Label { field, indent: 0 } } else { Role::Name };
            out.push(Put { row, col: col * 3 + 1, value, role });
        }
        (out, (rows, cols))
    }
}

impl Side {
    pub fn read(levels: Vec<Level>, lines: Vec<Line>) -> Side {
        let fields = levels.iter().filter_map(|l| if let Level::Field(f) = l { Some(*f) } else { None }).collect();
        Side { levels, lines, tree: Tree::new(), fields }
    }

    /// Whether a record is among those a line is for.
    fn has(&self, line: &Line, record: usize, places: &HashMap<usize, Vec<u32>>) -> bool {
        let path = self.tree.path(line.node);
        path.iter().zip(&self.fields).all(|(item, field)| places[field][record] == *item)
    }

    /// The item of each field a line is for.
    pub fn items(&self, line: &Line) -> Vec<(usize, u32)> {
        self.fields.iter().copied().zip(self.tree.path(line.node)).collect()
    }
}

impl Layout {
    /// The records summed up in a cell of the table, by its row and column there.
    pub fn records(&self, row: u32, col: u32) -> Option<Vec<usize>> {
        let line = |side: &Side, i: u32, first: u32| side.lines.get(i.checked_sub(first)? as usize).filter(|l| l.shows).cloned();
        let (r, c) = (line(&self.rows, row, self.first_data_row)?, line(&self.cols, col, self.first_data_col)?);
        let is = |i: &usize| self.kept[*i] && self.rows.has(&r, *i, &self.places) && self.cols.has(&c, *i, &self.places);
        Some((0..self.kept.len()).filter(is).collect())
    }
}

/// How the items of a field are put in order by name.
pub fn by_name(cache: &Cache, field: usize, a: u32, b: u32) -> Ordering {
    let items = cache.listed(field);
    let spans = cache.fields.get(field).and_then(|f| f.group.as_ref()).is_some_and(|g| !g.items.is_empty() && g.discrete().is_none());
    if spans {
        return a.cmp(&b);
    }
    match (items.get(a as usize), items.get(b as usize)) {
        (Some(a), Some(b)) => match (calendar(a), calendar(b)) {
            (Some(x), Some(y)) if x.0 == y.0 => x.1.cmp(&y.1),
            _ => a.key().compare(&b.key(), false),
        },
        _ => a.cmp(&b),
    }
}

/// Which list of days or months a name is in, and where: Excel sorts those as the calendar has them.
fn calendar(v: &Item) -> Option<(u8, usize)> {
    let Item::Text(t) = v else { return None };
    const DAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
    const MONTHS: [&str; 12] =
        ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let t = t.trim().to_lowercase();
    if t.len() > 9 {
        return None;
    }
    let at = |list: &[&str], short: bool| list.iter().position(|n| if short { n[..3] == t } else { *n == t });
    // `May` is in both lists of months.
    at(&DAYS, true)
        .map(|i| (0, i))
        .or_else(|| at(&DAYS, false).map(|i| (1, i)))
        .or_else(|| at(&MONTHS, true).map(|i| (2, i)))
        .or_else(|| at(&MONTHS, false).map(|i| (3, i)))
}
