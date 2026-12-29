//! GROUPBY and PIVOTBY: a summary table from one formula.

use super::args::{size, Args, Grid};
use super::arrays::{keys, order};
use crate::eval::{self, Lambda, R, V};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

/// Which of the data, shared by the groups in one.
type Rows = Rc<[usize]>;

/// A row (or column) of the summary: the group's labels, and which of the data is in it.
struct Line {
    labels: Vec<V>,
    data: Rows,
    /// The group this one is in, for shares of a parent's total.
    parent: Rows,
}

/// How rows or columns are grouped.
struct Axis {
    fields: Grid,
    depth: i32,
    /// Fields, then values, counted from 1, less than 0 for descending.
    sort: Vec<i64>,
    /// Whether each field is sorted on its own rather than within the ones before it.
    table: bool,
}

/// What's worked out from the values: each value column by each function.
struct Totals {
    values: Grid,
    functions: Vec<V>,
    names: Vec<V>,
    /// Functions one under another rather than side by side.
    down: bool,
    /// The last whole that shares were of, its column, and what it comes to: it's mostly the next's too.
    whole: RefCell<Option<(Rows, usize, Answer)>>,
}

type Answer = Result<f64, &'static str>;

fn blank() -> V {
    V::Text("".into())
}

/// Whether a function takes a part and the whole, as PERCENTOF does.
fn takes_whole(f: &V) -> bool {
    match f {
        V::Lambda(l) => match &**l {
            Lambda::Named(name) => name == "PERCENTOF",
            Lambda::Made { params, .. } => params.len() == 2,
        },
        _ => false,
    }
}

impl Totals {
    fn new(values: Grid, functions: Grid) -> Result<Totals, &'static str> {
        let (rows, cols) = size(&functions);
        // Names of your own go under the functions: `VSTACK(HSTACK(SUM,COUNT),{"Sum","Count"})`.
        let named = rows == 2 && functions[1].iter().all(|v| matches!(v, V::Text(_)));
        let down = cols == 1 && rows > 1 && !named;
        let names = named.then(|| functions[1].clone());
        let functions: Vec<V> =
            if named { functions.into_iter().next().unwrap_or_default() } else { functions.into_iter().flatten().collect() };
        if functions.iter().any(|f| !matches!(f, V::Lambda(_))) {
            return Err("#VALUE!");
        }
        let name = |f: &V| match f {
            V::Lambda(l) => match &**l {
                Lambda::Named(name) => V::Text(name.as_str().into()),
                Lambda::Made { .. } => V::Text("CUSTOM".into()),
            },
            _ => blank(),
        };
        let names = names.unwrap_or_else(|| functions.iter().map(name).collect());
        Ok(Totals { values, functions, names, down, whole: RefCell::default() })
    }

    fn work_out(&self, a: &mut Args<'_, '_, '_>, column: usize, f: &V, data: &[usize], whole: &Rows) -> V {
        if data.is_empty() {
            return blank();
        }
        if matches!(f, V::Lambda(l) if matches!(&**l, Lambda::Named(name) if name == "PERCENTOF")) {
            return self.share(column, data, whole).map_or_else(V::Err, V::Num);
        }
        let of = |rows: &[usize]| V::Range(rows.iter().map(|&r| vec![self.values[r][column].clone()]).collect());
        let mut args = vec![of(data).into()];
        if takes_whole(f) {
            args.push(of(whole).into());
        }
        match a.apply(f, args) {
            Ok(V::Range(g)) if size(&g) != (1, 1) => V::Err("#CALC!"),
            Ok(v) => eval::scalar(v),
            Err(e) => V::Err(e),
        }
    }

    /// What PERCENTOF gives, adding up the whole once for all the groups in it.
    fn share(&self, column: usize, data: &[usize], whole: &Rows) -> Answer {
        let sum = |rows: &[usize]| {
            rows.iter().try_fold(0.0, |sum, &r| match &self.values[r][column] {
                V::Num(n) => Ok(sum + n),
                V::Err(e) => Err(*e),
                _ => Ok(sum),
            })
        };
        let mut known = self.whole.borrow_mut();
        let all = match &*known {
            Some((rows, c, all)) if Rc::ptr_eq(rows, whole) && *c == column => *all,
            _ => {
                let all = sum(whole);
                *known = Some((Rc::clone(whole), column, all));
                all
            }
        };
        let part = sum(data)?;
        match all? {
            0.0 => Err("#DIV/0!"),
            all => Ok(part / all),
        }
    }

    fn columns(&self) -> usize {
        size(&self.values).1
    }
}

impl Axis {
    fn levels(&self) -> usize {
        size(&self.fields).1
    }

    /// The groups of `data` in order, with their totals.
    fn lines(&self, a: &mut Args<'_, '_, '_>, data: &[usize], totals: &Totals) -> Result<Vec<Line>, &'static str> {
        let levels = self.levels();
        let most = (levels + totals.columns() * totals.functions.len()) as u64;
        if self.sort.iter().any(|s| !(1..=most).contains(&s.unsigned_abs())) {
            return Err("#VALUE!");
        }
        // Subtotals need a level for each.
        if self.depth.unsigned_abs() as usize > levels.max(1) || self.table && self.depth.abs() > 1 {
            return Err("#VALUE!");
        }
        let mut out = Vec::new();
        if self.table {
            self.flat(a, data, totals, &mut out);
        } else {
            self.level(a, data, totals, 0, &mut Vec::new(), &mut out)?;
        }
        if self.depth != 0 {
            let name = if self.depth.abs() > 1 { "Grand Total" } else { "Total" };
            let mut labels = vec![blank(); levels];
            labels[0] = V::Text(name.into());
            let data: Rows = data.into();
            let all = Line { labels, data: Rc::clone(&data), parent: data };
            if self.depth < 0 {
                out.insert(0, all);
            } else {
                out.push(all);
            }
        }
        Ok(out)
    }

    /// The groups of `data` by the fields in `by`, in the order they come up in.
    fn groups(&self, data: &[usize], by: std::ops::Range<usize>) -> Vec<Vec<usize>> {
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut out: Vec<Vec<usize>> = Vec::new();
        for &i in data {
            let at = *places.entry(keys(&self.fields[i][by.clone()])).or_insert(out.len());
            if at == out.len() {
                out.push(Vec::new());
            }
            out[at].push(i);
        }
        out
    }

    /// What each group comes to in the value column `sort` asks for.
    fn worth(&self, a: &mut Args<'_, '_, '_>, groups: &[Vec<usize>], data: &[usize], totals: &Totals, sort: i64) -> Vec<V> {
        let at = sort.unsigned_abs() as usize - self.levels() - 1;
        let n = totals.functions.len();
        let whole: Rows = data.into();
        groups.iter().map(|g| totals.work_out(a, at / n, &totals.functions[at % n], g, &whole)).collect()
    }

    fn sorted(&self, groups: Vec<Vec<usize>>, by: Vec<(Vec<V>, bool)>) -> Vec<Vec<usize>> {
        let mut places: Vec<usize> = (0..groups.len()).collect();
        places.sort_by(|&x, &y| by.iter().map(|(k, down)| order(&k[x], &k[y], *down)).find(|o| o.is_ne()).unwrap_or(Ordering::Equal));
        let mut groups: Vec<Option<Vec<usize>>> = groups.into_iter().map(Some).collect();
        places.into_iter().filter_map(|i| groups[i].take()).collect()
    }

    /// Every combination of the fields, sorted by the columns asked for and then the rest.
    fn flat(&self, a: &mut Args<'_, '_, '_>, data: &[usize], totals: &Totals, out: &mut Vec<Line>) {
        let levels = self.levels();
        let groups = self.groups(data, 0..levels);
        let field = |f: usize| groups.iter().map(|g| self.fields[g[0]][f].clone()).collect::<Vec<V>>();
        let mut by = Vec::new();
        for &s in &self.sort {
            let at = s.unsigned_abs() as usize;
            by.push((if at <= levels { field(at - 1) } else { self.worth(a, &groups, data, totals, s) }, s < 0));
        }
        let rest = (0..levels).filter(|f| !self.sort.iter().any(|s| s.unsigned_abs() as usize == f + 1));
        by.extend(rest.map(|f| (field(f), false)));
        let parent: Rows = data.into();
        for g in self.sorted(groups, by) {
            out.push(Line { labels: self.fields[g[0]].clone(), data: g.into(), parent: Rc::clone(&parent) });
        }
    }

    fn level(
        &self,
        a: &mut Args<'_, '_, '_>,
        data: &[usize],
        totals: &Totals,
        level: usize,
        labels: &mut Vec<V>,
        out: &mut Vec<Line>,
    ) -> Result<(), &'static str> {
        // A field in a field, as deep as formulas can go.
        let _depth = eval::Depth::enter()?;
        let parent: Rows = data.into();
        let levels = self.levels();
        let groups = self.groups(data, level..level + 1);
        let mut by = Vec::new();
        for &s in &self.sort {
            let at = s.unsigned_abs() as usize;
            if at > levels {
                by.push((self.worth(a, &groups, data, totals, s), s < 0));
            }
        }
        let down = self.sort.contains(&-(level as i64 + 1));
        by.push((groups.iter().map(|g| self.fields[g[0]][level].clone()).collect(), down));
        for g in self.sorted(groups, by) {
            labels.push(self.fields[g[0]][level].clone());
            if level + 1 == levels {
                out.push(Line { labels: labels.clone(), data: g.into(), parent: Rc::clone(&parent) });
            } else {
                // A subtotal goes under its groups, or over them.
                let own = (level as i32 + 1 < self.depth.abs()).then(|| {
                    let mut own = labels.clone();
                    own.resize(levels, blank());
                    Line { labels: own, data: g.as_slice().into(), parent: Rc::clone(&parent) }
                });
                let (above, below) = if self.depth < 0 { (own, None) } else { (None, own) };
                out.extend(above);
                self.level(a, &g, totals, level + 1, labels, out)?;
                out.extend(below);
            }
            labels.pop();
        }
        Ok(())
    }
}

/// The arguments both functions have, and the data with its headings taken off.
struct Data {
    rows: Rows,
    /// The names over each field and value, when they're to show.
    shown: bool,
    first: usize,
}

impl Data {
    fn new(a: &mut Args<'_, '_, '_>, headers: usize, filter: usize, values: &Grid, levels: usize) -> Result<Data, &'static str> {
        let mode = a.maybe(headers)?.map(f64::trunc);
        let found = values.len() > 1 && matches!(values[0][0], V::Text(_)) && matches!(values[1][0], V::Num(_));
        let (named, shown) = match mode {
            None => (found, found && levels > 1),
            Some(0.0) => (false, false),
            Some(1.0) => (true, false),
            Some(2.0) => (false, true),
            Some(3.0) => (true, true),
            Some(_) => return Err("#VALUE!"),
        };
        let first = usize::from(named);
        let mut rows: Vec<usize> = (first..values.len()).collect();
        if a.has(filter) {
            let keep = a.values(filter)?;
            // With or without a place for the headings.
            let skip = match values.len().checked_sub(keep.len()) {
                Some(0) => 0,
                Some(1) if named => 1,
                _ => return Err("#VALUE!"),
            };
            let keep = |i: &usize| keep.get(i - skip).map_or(Ok(false), eval::truthy);
            for r in &rows {
                keep(r)?;
            }
            rows.retain(|r| keep(r) == Ok(true));
        }
        if rows.is_empty() {
            return Err("#CALC!");
        }
        Ok(Data { rows: rows.into(), shown, first })
    }

    /// The names over a grid's columns, or ones made up.
    fn names(&self, g: &Grid, kind: &str) -> Vec<V> {
        if self.first == 1 {
            return g[0].clone();
        }
        (1..=size(g).1).map(|i| V::Text(format!("{kind} {i}").into())).collect()
    }
}

fn sort_of(a: &mut Args<'_, '_, '_>, i: usize) -> Result<Vec<i64>, &'static str> {
    if !a.has(i) {
        return Ok(Vec::new());
    }
    a.values(i)?.iter().map(|v| Ok(eval::num(v)?.trunc() as i64)).collect()
}

/// How deep the totals go: left out, it's a grand total, and subtotals if there's a field for them.
fn depth_of(a: &mut Args<'_, '_, '_>, i: usize, fields: &Grid, table: bool) -> Result<i32, &'static str> {
    let subtotals = size(fields).1 > 1 && !table;
    Ok(a.num_or(i, if subtotals { 2.0 } else { 1.0 })?.trunc() as i32)
}

pub(super) fn group_by(a: &mut Args<'_, '_, '_>) -> R {
    let (fields, values) = (a.grid(0)?, a.grid(1)?);
    if fields.len() != values.len() {
        return Err("#VALUE!");
    }
    let totals = Totals::new(values, a.grid(2)?)?;
    let data = Data::new(a, 3, 6, &totals.values, size(&fields).1)?;
    let table = match a.num_or(7, 0.0)?.trunc() {
        0.0 => false,
        1.0 => true,
        _ => return Err("#VALUE!"),
    };
    let depth = depth_of(a, 4, &fields, table)?;
    let axis = Axis { fields, depth, sort: sort_of(a, 5)?, table };
    summary(a, &data, Some(axis), None, totals, 2)
}

pub(super) fn pivot_by(a: &mut Args<'_, '_, '_>) -> R {
    let values = a.grid(2)?;
    let fields = |a: &mut Args<'_, '_, '_>, i: usize| -> Result<Option<Grid>, &'static str> {
        let g = a.has(i).then(|| a.grid(i)).transpose()?;
        if g.as_ref().is_some_and(|g| g.len() != values.len()) {
            return Err("#VALUE!");
        }
        Ok(g)
    };
    let (rows, cols) = (fields(a, 0)?, fields(a, 1)?);
    if rows.is_none() && cols.is_none() {
        return Err("#VALUE!");
    }
    let levels = [&rows, &cols].into_iter().flatten().map(|g| size(g).1).max().unwrap_or(1);
    let totals = Totals::new(values, a.grid(3)?)?;
    let data = Data::new(a, 4, 9, &totals.values, levels)?;
    let axis = |a: &mut Args<'_, '_, '_>, fields: Option<Grid>, i: usize| -> Result<Option<Axis>, &'static str> {
        let Some(fields) = fields else { return Ok(None) };
        let depth = depth_of(a, i, &fields, false)?;
        Ok(Some(Axis { fields, depth, sort: sort_of(a, i + 1)?, table: false }))
    };
    let (rows, cols) = (axis(a, rows, 5)?, axis(a, cols, 7)?);
    let relative = a.num_or(10, 0.0)?.trunc();
    if !(0.0..=4.0).contains(&relative) {
        return Err("#VALUE!");
    }
    summary(a, &data, rows, cols, totals, relative as u8)
}

/// `relative` is what a share is of: the column's total, the row's, everything, or the total of
/// the group the column or the row is in.
fn summary(a: &mut Args<'_, '_, '_>, data: &Data, rows: Option<Axis>, cols: Option<Axis>, totals: Totals, relative: u8) -> R {
    let everything = || Line { labels: Vec::new(), data: Rc::clone(&data.rows), parent: Rc::clone(&data.rows) };
    let lines = |a: &mut Args<'_, '_, '_>, axis: &Option<Axis>| match axis {
        Some(axis) => axis.lines(a, &data.rows, &totals),
        None => Ok(vec![everything()]),
    };
    let (down, across) = (lines(a, &rows)?, lines(a, &cols)?);
    // Functions one under another each take a row, and have their names in a column.
    let (beside, under) = if totals.down { (1, totals.functions.len()) } else { (totals.functions.len(), 1) };
    let each = totals.columns() * beside;
    let labels = rows.as_ref().map_or(0, Axis::levels) + usize::from(totals.down);
    let wide = labels + across.len() * each;
    if !crate::array_fits(down.len() * under + 8, wide) {
        return Err("#NUM!");
    }
    let mut out: Grid = Vec::new();
    // The columns' groups, a row for each of their fields.
    if let Some(cols) = &cols {
        if data.shown {
            let mut row = vec![blank(); wide];
            let names = data.names(&cols.fields, "Column Field");
            row.iter_mut().skip(labels).zip(names).for_each(|(at, name)| *at = name);
            out.push(row);
        }
        for level in 0..cols.levels() {
            let mut row = vec![blank(); labels];
            across.iter().for_each(|l| row.extend(std::iter::repeat_n(l.labels[level].clone(), each)));
            out.push(row);
        }
    }
    // The names over the values: the functions', if there are several, over or beside the fields'.
    let many = !totals.down && totals.functions.len() > 1;
    let names = data.names(&totals.values, "Value");
    if data.shown || many {
        let mut head = match &rows {
            Some(rows) if data.shown => data.names(&rows.fields, "Row Field"),
            Some(rows) => vec![blank(); rows.levels()],
            None => Vec::new(),
        };
        head.resize(labels, blank());
        if data.shown && many {
            let mut over = vec![blank(); labels];
            let one: Vec<V> = (0..totals.columns()).flat_map(|c| std::iter::repeat_n(names[c].clone(), beside)).collect();
            over.extend(across.iter().flat_map(|_| one.clone()));
            out.push(over);
        }
        let one: Vec<V> = (0..totals.columns())
            .flat_map(|c| (0..beside).map(move |f| (c, f)))
            .map(|(c, f)| if many { totals.names[f].clone() } else { names[c].clone() })
            .collect();
        head.extend(across.iter().flat_map(|_| one.clone()));
        out.push(head);
    }
    // Both are in the order of the data.
    let both = |x: &[usize], y: &[usize]| -> Rows {
        let (few, many) = if x.len() <= y.len() { (x, y) } else { (y, x) };
        few.iter().copied().filter(|i| many.binary_search(i).is_ok()).collect()
    };
    let shares = totals.functions.iter().any(takes_whole);
    let nothing: Rows = Vec::new().into();
    for line in &down {
        let mut parts: Vec<(Rows, Rows)> = Vec::with_capacity(across.len());
        // The groups in one share what they're a share of.
        let mut shared: HashMap<*const usize, Rows> = HashMap::new();
        for l in &across {
            let whole = match relative {
                _ if !shares => Rc::clone(&nothing),
                0 => Rc::clone(&l.data),
                1 => Rc::clone(&line.data),
                2 => Rc::clone(&data.rows),
                3 => Rc::clone(shared.entry(l.parent.as_ptr()).or_insert_with(|| both(&l.parent, &line.data))),
                _ => both(&line.parent, &l.data),
            };
            parts.push((both(&line.data, &l.data), whole));
        }
        for turn in 0..under {
            let mut row = line.labels.clone();
            if totals.down {
                row.push(totals.names[turn].clone());
            }
            for (part, whole) in &parts {
                for c in 0..totals.columns() {
                    for f in 0..beside {
                        row.push(totals.work_out(a, c, &totals.functions[if totals.down { turn } else { f }], part, whole));
                    }
                }
            }
            out.push(row);
        }
    }

    Ok(eval::shaped(out))
}
