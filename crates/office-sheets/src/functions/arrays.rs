//! Functions that give arrays: FILTER, SORT, UNIQUE and the ones that cut and stack them, and
//! those that call a LAMBDA for each value, row or column.

use super::args::{numbers_out, size, Args, Grid};
use super::group;
use crate::eval::{self, Bound, R, V};
use crate::formula::Reference;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

pub(super) fn common(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    Some(match name {
        "FILTER" => filter(a),
        "SORT" => sort(a),
        "SORTBY" => sort_by(a),
        "UNIQUE" => unique(a),
        "SEQUENCE" => sequence(a),
        "RANDARRAY" => random(a),
        "TAKE" | "DROP" => cut(a, name == "TAKE"),
        "CHOOSECOLS" | "CHOOSEROWS" => choose(a, name == "CHOOSECOLS"),
        "EXPAND" => expand(a),
        "HSTACK" | "VSTACK" => stack(a, name == "HSTACK"),
        "TOCOL" | "TOROW" => line(a, name == "TOCOL"),
        "WRAPROWS" | "WRAPCOLS" => wrap(a, name == "WRAPCOLS"),
        "TRIMRANGE" => trim(a, None),
        "_TRO_LEADING" => trim(a, Some(1.0)),
        "_TRO_TRAILING" => trim(a, Some(2.0)),
        "_TRO_ALL" => trim(a, Some(3.0)),
        "LOOKUP" => lookup(a),
        "MAP" => map(a),
        "BYROW" | "BYCOL" => by_line(a, name == "BYROW"),
        "MAKEARRAY" => make(a),
        "REDUCE" | "SCAN" => reduce(a, name == "SCAN"),
        _ => return None,
    })
}

#[inline(never)]
pub(super) fn obscure(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    Some(match name {
        "GROUPBY" => group::group_by(a),
        "PIVOTBY" => group::pivot_by(a),
        _ => return None,
    })
}

/// Rows as columns.
pub(super) fn turned(g: Grid) -> Grid {
    eval::transpose(g)
}

fn turned_if(yes: bool, g: Grid) -> Grid {
    if yes {
        turned(g)
    } else {
        g
    }
}

/// An array that has something in it: Excel's are never empty.
fn filled(g: Grid) -> R {
    if g.first().is_none_or(Vec::is_empty) {
        return Err("#CALC!");
    }
    Ok(eval::shaped(g))
}

fn filter(a: &mut Args<'_, '_, '_>) -> R {
    let (g, keep) = (a.grid(0)?, a.grid(1)?);
    let ((rows, cols), (high, wide)) = (size(&g), size(&keep));
    let by_col = if high == rows && wide == 1 {
        false
    } else if wide == cols && high == 1 {
        true
    } else {
        return Err("#VALUE!");
    };
    let keep: Vec<bool> = keep.iter().flatten().map(eval::truthy).collect::<Result<_, _>>()?;
    let mut kept = keep.iter();
    let g: Grid = turned_if(by_col, g).into_iter().filter(|_| *kept.next().unwrap_or(&false)).collect();
    if g.is_empty() {
        return if a.has(2) { Ok(eval::shaped(a.grid(2)?)) } else { Err("#CALC!") };
    }
    Ok(eval::shaped(turned_if(by_col, g)))
}

/// SORT's order, with blanks last whichever way it goes.
pub(super) fn order(a: &V, b: &V, down: bool) -> Ordering {
    match (matches!(a, V::Empty), matches!(b, V::Empty)) {
        (false, false) if down => eval::sort_order(b, a),
        (false, false) => eval::sort_order(a, b),
        (a, b) => a.cmp(&b),
    }
}

fn direction(v: &V) -> Result<bool, &'static str> {
    match eval::num(v)?.trunc() {
        1.0 => Ok(false),
        -1.0 => Ok(true),
        _ => Err("#VALUE!"),
    }
}

fn sort(a: &mut Args<'_, '_, '_>) -> R {
    let by_col = a.truth_or(3, false)?;
    let mut lines = turned_if(by_col, a.grid(0)?);
    let keys = if a.has(1) { a.values(1)? } else { vec![V::Num(1.0)] };
    let ways: Vec<bool> = if a.has(2) { a.values(2)?.iter().map(direction).collect::<Result<_, _>>()? } else { vec![false] };
    if ways.len() != 1 && ways.len() != keys.len() {
        return Err("#VALUE!");
    }
    let mut by = Vec::with_capacity(keys.len());
    for (i, key) in keys.iter().enumerate() {
        let key = eval::num(key)?.trunc();
        if key < 1.0 || key > size(&lines).1 as f64 {
            return Err("#VALUE!");
        }
        by.push((key as usize - 1, ways[if ways.len() == 1 { 0 } else { i }]));
    }
    lines.sort_by(|x, y| by.iter().map(|&(k, down)| order(&x[k], &y[k], down)).find(|o| o.is_ne()).unwrap_or(Ordering::Equal));
    Ok(eval::shaped(turned_if(by_col, lines)))
}

fn sort_by(a: &mut Args<'_, '_, '_>) -> R {
    let g = a.grid(0)?;
    let (rows, cols) = size(&g);
    let mut by: Vec<(Vec<V>, bool)> = Vec::new();
    let mut by_col = None;
    let mut i = 1;
    while i < a.len() {
        let keys = a.grid(i)?;
        let (high, wide) = size(&keys);
        // A row of keys sorts the columns, and they all have to go the same way.
        let across = if wide == 1 && high == rows {
            false
        } else if high == 1 && wide == cols {
            true
        } else {
            return Err("#VALUE!");
        };
        if *by_col.get_or_insert(across) != across {
            return Err("#VALUE!");
        }
        let down = if a.has(i + 1) { direction(&a.value(i + 1)?)? } else { false };
        by.push((keys.into_iter().flatten().collect(), down));
        i += 2;
    }
    let by_col = by_col.unwrap_or(false);
    let mut places: Vec<usize> = (0..if by_col { cols } else { rows }).collect();
    places.sort_by(|&x, &y| by.iter().map(|(k, down)| order(&k[x], &k[y], *down)).find(|o| o.is_ne()).unwrap_or(Ordering::Equal));
    let mut lines: Vec<Option<Vec<V>>> = turned_if(by_col, g).into_iter().map(Some).collect();
    let sorted = places.into_iter().filter_map(|i| lines[i].take()).collect();
    Ok(eval::shaped(turned_if(by_col, sorted)))
}

/// What makes two values the same for UNIQUE and GROUPBY: text whatever its case, and numbers to
/// 15 digits.
pub(super) fn key(v: &V) -> String {
    match v {
        V::Num(n) => format!("n{}", eval::comparison_number(*n)),
        V::Text(t) => format!("t{}", t.to_lowercase()),
        V::Bool(b) => format!("b{b}"),
        V::Err(e) => format!("e{e}"),
        V::Empty => "0".into(),
        V::Range(_) | V::Lambda(_) => "r".into(),
    }
}

pub(super) fn keys(row: &[V]) -> String {
    let mut out = String::new();
    for v in row {
        let k = key(v);
        out.push_str(&format!("{}:{k}", k.len()));
    }
    out
}

fn unique(a: &mut Args<'_, '_, '_>) -> R {
    let (by_col, once) = (a.truth_or(1, false)?, a.truth_or(2, false)?);
    let lines = turned_if(by_col, a.grid(0)?);
    let mut seen: HashMap<String, usize> = HashMap::new();
    let found: Vec<String> = lines.iter().map(|l| keys(l)).collect();
    found.iter().for_each(|k| *seen.entry(k.clone()).or_default() += 1);
    let mut kept = Vec::new();
    for (line, k) in lines.into_iter().zip(found) {
        // The first of each, whose count goes once it's taken.
        match seen.get_mut(&k) {
            Some(n) if *n == 1 || !once && *n > 0 => {
                *n = 0;
                kept.push(line);
            }
            _ => {}
        }
    }
    filled(turned_if(by_col, kept))
}

/// A number of rows or columns to make.
fn count(n: f64) -> Result<usize, &'static str> {
    match n.trunc() {
        n if n < 0.0 => Err("#VALUE!"),
        0.0 => Err("#CALC!"),
        n => Ok(n as usize),
    }
}

fn dimensions(rows: f64, cols: f64) -> Result<(usize, usize), &'static str> {
    let (rows, cols) = (count(rows)?, count(cols)?);
    if !crate::array_fits(rows, cols) {
        return Err("#NUM!");
    }
    Ok((rows, cols))
}

fn sequence(a: &mut Args<'_, '_, '_>) -> R {
    let (rows, cols) = dimensions(a.num_or(0, 1.0)?, a.num_or(1, 1.0)?)?;
    let (start, step) = (a.num_or(2, 1.0)?, a.num_or(3, 1.0)?);
    let at = |i: usize| start + i as f64 * step;
    Ok(numbers_out((0..rows).map(|r| (0..cols).map(|c| at(r * cols + c)).collect()).collect()))
}

fn random(a: &mut Args<'_, '_, '_>) -> R {
    use crate::eval::Book;
    let (rows, cols) = dimensions(a.num_or(0, 1.0)?, a.num_or(1, 1.0)?)?;
    let (lo, hi, whole) = (a.num_or(2, 0.0)?, a.num_or(3, 1.0)?, a.truth_or(4, false)?);
    if lo > hi || whole && (lo.fract() != 0.0 || hi.fract() != 0.0) {
        return Err("#VALUE!");
    }
    let now = a.cx.now();
    let one = || {
        let r = eval::random(now);
        if whole {
            lo + (r * (hi - lo + 1.0)).floor()
        } else {
            lo + r * (hi - lo)
        }
    };
    Ok(numbers_out((0..rows).map(|_| (0..cols).map(|_| one()).collect()).collect()))
}

/// What TAKE takes of whole columns (or rows): those rows of them, however far the sheet is used.
/// `None` for anything else.
fn part_of_lines(a: &mut Args<'_, '_, '_>) -> Result<Option<Grid>, &'static str> {
    if !a.is_reference(0) {
        return Ok(None);
    }
    let refs = a.references(0)?;
    let [r] = refs.as_slice() else { return Ok(None) };
    let columns = r.start.row.is_none();
    if r.end.is_none() || !columns && r.start.col.is_some() {
        return Ok(None);
    }
    let Some(n) = a.maybe(if columns { 1 } else { 2 })?.map(f64::trunc).filter(|n| *n != 0.0) else { return Ok(None) };
    let (sheet, r0, r1, c0, c1) = eval::full_bounds(r);
    let most = if columns { crate::MAX_ROWS } else { crate::MAX_COLS };
    let some = n.abs().min(f64::from(most)) as u32;
    let (from, to) = if n > 0.0 { (0, some - 1) } else { (most - some, most - 1) };
    let (r0, r1, c0, c1) = if columns { (from, to, c0, c1) } else { (r0, r1, from, to) };
    if !crate::array_fits((r1 - r0 + 1) as usize, (c1 - c0 + 1) as usize) {
        return Err("#NUM!");
    }
    let part = crate::formula::Expr::Ref(eval::boxed(sheet, r0, r1, c0, c1));
    eval::grid(&part, a.cx).map(Some)
}

fn cut(a: &mut Args<'_, '_, '_>, take: bool) -> R {
    let part = if take { part_of_lines(a)? } else { None };
    let g = part.map_or_else(|| a.grid(0), Ok)?;
    let (rows, cols) = size(&g);
    // The first and last kept: less than 0 counts from the end.
    let span = |n: Option<f64>, all: usize| -> Result<std::ops::Range<usize>, &'static str> {
        let Some(n) = n.map(f64::trunc) else { return Ok(0..all) };
        let some = (n.abs() as usize).min(all);
        let range = match (take, n >= 0.0) {
            (true, true) => 0..some,
            (true, false) => all - some..all,
            (false, true) => some..all,
            (false, false) => 0..all - some,
        };
        if range.is_empty() {
            return Err("#CALC!");
        }
        Ok(range)
    };
    let (r, c) = (span(a.maybe(1)?, rows)?, span(a.maybe(2)?, cols)?);
    Ok(eval::shaped(g[r].iter().map(|row| row[c.clone()].to_vec()).collect()))
}

fn choose(a: &mut Args<'_, '_, '_>, by_col: bool) -> R {
    let lines = turned_if(by_col, a.grid(0)?);
    let mut out = Vec::new();
    for i in 1..a.len() {
        for v in a.values(i)? {
            let n = eval::num(&v)?.trunc();
            let at = if n < 0.0 { lines.len() as f64 + n } else { n - 1.0 };
            if n == 0.0 || at < 0.0 || at >= lines.len() as f64 {
                return Err("#VALUE!");
            }
            if !crate::array_fits(out.len() + 1, lines[0].len()) {
                return Err("#NUM!");
            }
            out.push(lines[at as usize].clone());
        }
    }
    Ok(eval::shaped(turned_if(by_col, out)))
}

fn expand(a: &mut Args<'_, '_, '_>) -> R {
    let mut g = a.grid(0)?;
    let (rows, cols) = size(&g);
    let (high, wide) = (a.num_or(1, rows as f64)?.trunc(), a.num_or(2, cols as f64)?.trunc());
    if high < rows as f64 || wide < cols as f64 {
        return Err("#VALUE!");
    }
    let (high, wide) = dimensions(high, wide)?;
    let pad = if a.has(3) { a.value(3)? } else { V::Err("#N/A") };
    g.iter_mut().for_each(|row| row.resize(wide, pad.clone()));
    g.resize(high, vec![pad; wide]);
    Ok(eval::shaped(g))
}

fn stack(a: &mut Args<'_, '_, '_>, across: bool) -> R {
    let mut out: Grid = Vec::new();
    for i in 0..a.len() {
        // An error in place of an array is a value like any other.
        let g = a.grid(i).unwrap_or_else(|e| vec![vec![V::Err(e)]]);
        // Side by side is one under another, turned.
        let mut g = turned_if(across, g);
        let wide = size(&out).1.max(size(&g).1);
        if !crate::array_fits(out.len() + g.len(), wide) {
            return Err("#NUM!");
        }
        out.iter_mut().chain(&mut g).for_each(|row| row.resize(wide, V::Err("#N/A")));
        out.extend(g);
    }
    Ok(eval::shaped(turned_if(across, out)))
}

fn line(a: &mut Args<'_, '_, '_>, column: bool) -> R {
    let ignore = a.num_or(1, 0.0)?.trunc();
    if !(0.0..=3.0).contains(&ignore) {
        return Err("#VALUE!");
    }
    let (blanks, errors) = (ignore as u8 & 1 != 0, ignore as u8 & 2 != 0);
    let by_col = a.truth_or(2, false)?;
    let mut all: Vec<V> = turned_if(by_col, a.grid(0)?).into_iter().flatten().collect();
    all.retain(|v| !(blanks && matches!(v, V::Empty) || errors && matches!(v, V::Err(_))));
    filled(if column { all.into_iter().map(|v| vec![v]).collect() } else { vec![all] })
}

fn wrap(a: &mut Args<'_, '_, '_>, by_col: bool) -> R {
    let g = a.grid(0)?;
    let (rows, cols) = size(&g);
    if rows > 1 && cols > 1 {
        return Err("#VALUE!");
    }
    let n = a.num(1)?.trunc();
    if n < 1.0 {
        return Err("#NUM!");
    }
    let pad = if a.has(2) { a.value(2)? } else { V::Err("#N/A") };
    let all: Vec<V> = g.into_iter().flatten().collect();
    let n = (n as usize).min(crate::MAX_ARRAY_CELLS);
    // Fewer than one line's worth is only as long as it is.
    let n = if all.len() < n { all.len() } else { n };
    let lines = all.chunks(n).map(|c| {
        let mut row = c.to_vec();
        row.resize(n, pad.clone());
        row
    });
    filled(turned_if(by_col, lines.collect()))
}

/// TRIMRANGE of an array: a reference's is worked out without its values (`call_reference`).
fn trim(a: &mut Args<'_, '_, '_>, both: Option<f64>) -> R {
    let g = a.grid(0)?;
    let ends = |g: &Grid, how: f64| -> Result<std::ops::Range<usize>, &'static str> {
        if !(0.0..=3.0).contains(&how) {
            return Err("#VALUE!");
        }
        let used = |row: &Vec<V>| row.iter().any(|v| !matches!(v, V::Empty));
        let (first, last) = (g.iter().position(used).ok_or("#REF!")?, g.iter().rposition(used).ok_or("#REF!")?);
        Ok(if how as u8 & 1 != 0 { first } else { 0 }..if how as u8 & 2 != 0 { last + 1 } else { g.len() })
    };
    let rows = ends(&g, both.map_or_else(|| a.num_or(1, 3.0), Ok)?.trunc())?;
    let g = turned(g[rows].to_vec());
    let cols = ends(&g, both.map_or_else(|| a.num_or(2, 3.0), Ok)?.trunc())?;
    Ok(eval::shaped(turned(g[cols].to_vec())))
}

fn lookup(a: &mut Args<'_, '_, '_>) -> R {
    let key = a.value(0)?;
    if let V::Err(e) = key {
        return Err(e);
    }
    let g = a.grid(1)?;
    let (rows, cols) = size(&g);
    if a.len() < 3 {
        // Along the longer side, and the answer from the other end.
        let lines = turned_if(cols > rows, g);
        let firsts: Vec<V> = lines.iter().map(|l| l[0].clone()).collect();
        let at = eval::lookup(&key, &firsts, 1)?;
        return lines[at].last().cloned().ok_or("#N/A");
    }
    if rows > 1 && cols > 1 {
        return Err("#N/A");
    }
    let list: Vec<V> = g.into_iter().flatten().collect();
    let at = eval::lookup(&key, &list, 1)?;
    a.values(2)?.into_iter().nth(at).ok_or("#N/A")
}

// ---- with a LAMBDA ----

/// One argument to go through: cells stay cells, so that what the LAMBDA gives them to can use
/// them as a reference.
enum Source {
    Cells(Reference, usize, usize),
    Values(Grid),
}

impl Source {
    fn new(a: &mut Args<'_, '_, '_>, i: usize) -> Result<Source, &'static str> {
        if a.is_reference(i) {
            if let Ok([r]) = a.references(i).as_deref() {
                let whole = Reference { end: Some(r.end.unwrap_or(r.start)), ..r.clone() };
                let (sheet, r0, r1, c0, c1) = eval::ref_bounds(&whole, a.cx)?;
                let cells = Reference { end: Some(whole.end.unwrap_or(whole.start)), ..eval::boxed(sheet, r0, r1, c0, c1) };
                return Ok(Source::Cells(cells, (r1 - r0 + 1) as usize, (c1 - c0 + 1) as usize));
            }
        }
        Ok(Source::Values(a.grid(i)?))
    }

    fn size(&self) -> (usize, usize) {
        match self {
            Source::Cells(_, rows, cols) => (*rows, *cols),
            Source::Values(g) => size(g),
        }
    }

    /// The part `high` by `wide` at (r, c), as a LAMBDA's argument.
    fn part(&self, r: usize, c: usize, high: usize, wide: usize) -> Bound {
        match self {
            Source::Cells(cells, ..) => {
                let (r0, c0) = (cells.start.row.unwrap_or(0) + r as u32, cells.start.col.unwrap_or(0) + c as u32);
                let part = eval::boxed(cells.sheet.as_deref(), r0, r0 + high as u32 - 1, c0, c0 + wide as u32 - 1);
                Bound::Cells(Rc::new(vec![part]))
            }
            Source::Values(g) => match (g.get(r), high * wide) {
                (Some(row), 1) => row.get(c).cloned().unwrap_or(V::Err("#N/A")).into(),
                (Some(_), _) => V::Range(g[r..r + high].iter().map(|row| row[c..c + wide].to_vec()).collect()).into(),
                (None, _) => V::Err("#N/A").into(),
            },
        }
    }
}

/// What a LAMBDA gives for one cell, which has to be one value.
fn single(v: R) -> V {
    match v {
        Ok(V::Range(g)) if size(&g) != (1, 1) => V::Err("#CALC!"),
        Ok(v @ V::Lambda(_)) => {
            drop(v);
            V::Err("#CALC!")
        }
        Ok(v) => eval::scalar(v),
        Err(e) => V::Err(e),
    }
}

fn map(a: &mut Args<'_, '_, '_>) -> R {
    let last = a.len() - 1;
    let f = a.function(last)?;
    let sources = (0..last).map(|i| Source::new(a, i)).collect::<Result<Vec<_>, _>>()?;
    let (rows, cols) = sources.iter().map(Source::size).fold((0, 0), |x, y| (x.0.max(y.0), x.1.max(y.1)));
    if !crate::array_fits(rows, cols) {
        return Err("#NUM!");
    }
    let mut out = Vec::with_capacity(rows);
    for r in 0..rows {
        let mut row = Vec::with_capacity(cols);
        for c in 0..cols {
            if sources.iter().any(|s| r >= s.size().0 || c >= s.size().1) {
                row.push(V::Err("#N/A"));
                continue;
            }
            let args = sources.iter().map(|s| s.part(r, c, 1, 1)).collect();
            row.push(single(a.apply(&f, args)));
        }
        out.push(row);
    }
    filled(out)
}

fn by_line(a: &mut Args<'_, '_, '_>, rows: bool) -> R {
    let f = a.function(1)?;
    let source = Source::new(a, 0)?;
    let (high, wide) = source.size();
    if rows {
        return filled((0..high).map(|r| vec![single(a.apply(&f, vec![source.part(r, 0, 1, wide)]))]).collect());
    }
    filled(vec![(0..wide).map(|c| single(a.apply(&f, vec![source.part(0, c, high, 1)]))).collect()])
}

fn make(a: &mut Args<'_, '_, '_>) -> R {
    let (rows, cols) = dimensions(a.num(0)?, a.num(1)?)?;
    let f = a.function(2)?;
    let at = |n: usize| Bound::from(V::Num((n + 1) as f64));
    let mut one = |r, c| single(a.apply(&f, vec![at(r), at(c)]));
    filled((0..rows).map(|r| (0..cols).map(|c| one(r, c)).collect()).collect())
}

fn reduce(a: &mut Args<'_, '_, '_>, scan: bool) -> R {
    let f = a.function(2)?;
    let source = Source::new(a, 1)?;
    let (rows, cols) = source.size();
    // Without a value to start from, the first is it.
    let mut so_far = if a.has(0) {
        let start = &a.list[0];
        Some(eval::in_arrays(a.cx, |cx| eval::eval_inner(start, cx)).unwrap_or_else(V::Err))
    } else {
        None
    };
    let mut out = Vec::with_capacity(if scan { rows } else { 0 });
    for r in 0..rows {
        let mut row = Vec::with_capacity(if scan { cols } else { 0 });
        for c in 0..cols {
            let part = source.part(r, c, 1, 1);
            let next = match so_far.take() {
                Some(v) => a.apply(&f, vec![v.into(), part]).unwrap_or_else(V::Err),
                None => match part {
                    Bound::Value(v) => Rc::unwrap_or_clone(v),
                    Bound::Cells(refs) => eval::one_or_range(refs.to_vec(), a.cx)?,
                    Bound::Omitted => V::Empty,
                },
            };
            if scan {
                row.push(single(Ok(next.clone())));
            }
            so_far = Some(next);
        }
        out.push(row);
    }
    if scan {
        return filled(out);
    }
    match so_far {
        Some(V::Err(e)) => Err(e),
        Some(v) => Ok(v),
        None => Err("#CALC!"),
    }
}
