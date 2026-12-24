//! Working formulas out: Excel's values and how they turn into one another, references
//! through a [`Book`], and the functions people use most.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use office_core::model::{format_number, Value};

use crate::dates::{self, DateSystem};
use crate::formula::{Expr, Op, RefPart, Reference, TableReference};

/// A value while a formula is worked out.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Num(f64),
    Text(Arc<str>),
    Bool(bool),
    Err(&'static str),
    Empty,
    /// A range's values, rows of columns.
    Range(Vec<Vec<V>>),
}

impl V {
    pub fn from_value(v: &Value) -> V {
        match v {
            Value::Empty => V::Empty,
            Value::Number(n) => V::Num(*n),
            Value::Text(s) => V::Text(Arc::clone(s)),
            Value::Rich(_) => V::Text(v.display().into()),
            Value::Bool(b) => V::Bool(*b),
            Value::Error(e) => V::Err(error_name(e)),
        }
    }

    /// The value a cell holds after its formula: a range's top-left value, as Excel shows it
    /// without spilling.
    pub fn to_value(&self) -> Value {
        match self {
            V::Num(n) => Value::Number(*n),
            V::Text(t) => Value::Text(Arc::clone(t)),
            V::Bool(b) => Value::Bool(*b),
            V::Err(e) => Value::Error((*e).into()),
            // A formula that comes to an empty cell shows 0.
            V::Empty => Value::Number(0.0),
            V::Range(r) => r.first().and_then(|row| row.first()).map(V::to_value).unwrap_or(Value::Number(0.0)),
        }
    }
}

const ERRORS: [&str; 8] = ["#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A", "#GETTING_DATA"];

fn error_name(e: &str) -> &'static str {
    ERRORS.iter().find(|x| x.eq_ignore_ascii_case(e)).copied().unwrap_or("#VALUE!")
}

/// The order text gives a date's parts in, as the workbook's or the computer's dates are
/// written: `20/09/2026` is a date only day first.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DateOrder {
    /// Month, day, year, as in the United States.
    #[default]
    Mdy,
    /// Day, month, year, as in Australia and most of Europe.
    Dmy,
    /// Year, month, day, as in China and Japan.
    Ymd,
}

pub type Bounds<'a> = (Option<&'a str>, u32, u32, u32, u32);

/// What formulas can reach.
pub trait Book {
    /// A cell's value, working its formula out first if it has one. `sheet` is `None` for the
    /// formula's own sheet.
    fn cell(&mut self, sheet: Option<&str>, row: u32, col: u32) -> V;
    /// The last row and column a sheet uses, to bound whole-column and whole-row ranges.
    fn extent(&self, sheet: Option<&str>) -> Option<(u32, u32)>;
    /// A defined name's formula, from the point of view of `sheet`, or of the formula's own.
    fn name(&self, sheet: Option<&str>, name: &str) -> Option<Expr>;
    fn table(&self, _reference: &TableReference) -> Option<Result<Vec<Reference>, &'static str>> {
        None
    }
    fn date_system(&self) -> DateSystem;
    /// Now, as a serial number, for NOW() and TODAY(); `None` makes them #N/A.
    fn now(&self) -> Option<f64>;
    /// Visits every stored non-empty cell in `[r0..=r1, c0..=c1]` in row-major order.
    /// Returns `Some(visited_count)` when implemented sparsely, or `None` to fall back to `cell()`.
    fn visit_range(
        &mut self,
        _sheet: Option<&str>,
        _r0: u32,
        _r1: u32,
        _c0: u32,
        _c1: u32,
        _visit: &mut dyn FnMut(u32, u32, V) -> Result<(), &'static str>,
    ) -> Option<Result<u64, &'static str>> {
        None
    }
    /// Told when the formula being worked out uses something Writan can't work out (a function
    /// it doesn't have, a formula it can't read, another workbook), so its result is a guess.
    fn unsupported(&mut self) {}
    /// The cell (row, column) of the formula being worked out, on its own sheet.
    fn here(&self) -> Option<(u32, u32)> {
        None
    }
    /// Whether the formula being worked out is an array formula: entered with Ctrl+Shift+Enter
    /// in older Excel, or any formula Excel 365 wrote as a dynamic array. Its operators then work
    /// on whole ranges, cell by cell, where a plain formula takes the one cell in its own row or
    /// column.
    fn array_formula(&self) -> bool {
        false
    }
    /// The range a dynamic array formula at (row, col) spills into, for `A1#`
    /// (`ANCHORARRAY(A1)`): (first row, last row, first column, last column).
    fn spill(&self, _sheet: Option<&str>, _row: u32, _col: u32) -> Option<(u32, u32, u32, u32)> {
        None
    }
    /// The order of a date's parts when text is read as a date.
    fn date_order(&self) -> DateOrder {
        DateOrder::Mdy
    }
    /// The values of `[r0..=r1, c0..=c1]` at once, when the book can give them faster than cell
    /// by cell (a range inside one array formula's result); `None` to read them one by one.
    fn block(&mut self, _sheet: Option<&str>, _r0: u32, _r1: u32, _c0: u32, _c1: u32) -> Option<Vec<Vec<V>>> {
        None
    }
    /// Indexed exact-match lookup over `(r0..=r1, c0..=c1)`, returning row offset (vertical) or col offset (horizontal).
    /// When `allow_wildcards` is true (VLOOKUP/HLOOKUP/MATCH), wildcard keys return `None` to fall back.
    /// When `propagate_err` is true (XLOOKUP/XMATCH), an earlier error cell in the range returns `Err`.
    #[allow(clippy::too_many_arguments)]
    fn exact_lookup(
        &mut self,
        _sheet: Option<&str>,
        _r0: u32,
        _r1: u32,
        _c0: u32,
        _c1: u32,
        _horizontal: bool,
        _key: &V,
        _allow_wildcards: bool,
        _propagate_err: bool,
    ) -> Option<Result<Option<usize>, &'static str>> {
        None
    }
    /// Row-major offsets matching a plain equality that excludes empty cells.
    /// If this would move an equality ahead of other criteria, preserve formula
    /// reads in both the skipped ranges and the indexed one.
    fn eq_offsets(&mut self, _range: Bounds<'_>, _key: &V, _earlier: &[Bounds<'_>]) -> Option<Vec<(u32, u32)>> {
        None
    }
    /// Indexed equality aggregation `(count, sum, num_count)` for `COUNTIF`/`SUMIF`/`AVERAGEIF`
    /// over `crit_range` (and optional `sum_range`) when the criterion is a non-wildcard `=` match
    /// that does not match `V::Empty`.
    #[allow(clippy::too_many_arguments)]
    fn eq_aggregate(
        &mut self,
        _crit_sheet: Option<&str>,
        _cr0: u32,
        _cr1: u32,
        _cc0: u32,
        _cc1: u32,
        _sum_range: Option<(Option<&str>, u32, u32, u32, u32)>,
        _key: &V,
    ) -> Option<Result<(u64, f64, usize), &'static str>> {
        None
    }
}

type R = Result<V, &'static str>;

/// Evaluation state for names. Cell evaluation can re-enter through Book, so the depth
/// guard is shared by nested evaluators on this thread as well.
struct Context<'a> {
    book: &'a mut dyn Book,
    names: Vec<String>,
    /// Whether operators work on ranges cell by cell: in an array formula, and inside the
    /// arguments of functions that take arrays (SUMPRODUCT).
    array: bool,
}

impl Book for Context<'_> {
    fn cell(&mut self, sheet: Option<&str>, row: u32, col: u32) -> V {
        self.book.cell(sheet, row, col)
    }
    fn extent(&self, sheet: Option<&str>) -> Option<(u32, u32)> {
        self.book.extent(sheet)
    }
    fn name(&self, sheet: Option<&str>, name: &str) -> Option<Expr> {
        self.book.name(sheet, name)
    }
    fn table(&self, reference: &TableReference) -> Option<Result<Vec<Reference>, &'static str>> {
        self.book.table(reference)
    }
    fn date_system(&self) -> DateSystem {
        self.book.date_system()
    }
    fn now(&self) -> Option<f64> {
        self.book.now()
    }
    fn unsupported(&mut self) {
        self.book.unsupported()
    }
    fn here(&self) -> Option<(u32, u32)> {
        self.book.here()
    }
    fn array_formula(&self) -> bool {
        self.array
    }
    fn spill(&self, sheet: Option<&str>, row: u32, col: u32) -> Option<(u32, u32, u32, u32)> {
        self.book.spill(sheet, row, col)
    }
    fn date_order(&self) -> DateOrder {
        self.book.date_order()
    }
    fn block(&mut self, sheet: Option<&str>, r0: u32, r1: u32, c0: u32, c1: u32) -> Option<Vec<Vec<V>>> {
        self.book.block(sheet, r0, r1, c0, c1)
    }
    fn visit_range(
        &mut self,
        sheet: Option<&str>,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        visit: &mut dyn FnMut(u32, u32, V) -> Result<(), &'static str>,
    ) -> Option<Result<u64, &'static str>> {
        self.book.visit_range(sheet, r0, r1, c0, c1, visit)
    }
    fn exact_lookup(
        &mut self,
        sheet: Option<&str>,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        horizontal: bool,
        key: &V,
        allow_wildcards: bool,
        propagate_err: bool,
    ) -> Option<Result<Option<usize>, &'static str>> {
        self.book.exact_lookup(sheet, r0, r1, c0, c1, horizontal, key, allow_wildcards, propagate_err)
    }
    fn eq_offsets(&mut self, range: Bounds<'_>, key: &V, earlier: &[Bounds<'_>]) -> Option<Vec<(u32, u32)>> {
        self.book.eq_offsets(range, key, earlier)
    }
    fn eq_aggregate(
        &mut self,
        crit_sheet: Option<&str>,
        cr0: u32,
        cr1: u32,
        cc0: u32,
        cc1: u32,
        sum_range: Option<(Option<&str>, u32, u32, u32, u32)>,
        key: &V,
    ) -> Option<Result<(u64, f64, usize), &'static str>> {
        self.book.eq_aggregate(crit_sheet, cr0, cr1, cc0, cc1, sum_range, key)
    }
}

thread_local! { static DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
pub(crate) fn depth() -> usize {
    DEPTH.with(std::cell::Cell::get)
}
struct Depth;
impl Depth {
    fn enter() -> Result<Self, &'static str> {
        if DEPTH.with(|d| {
            if d.get() >= 128 {
                false
            } else {
                d.set(d.get() + 1);
                true
            }
        }) {
            Ok(Self)
        } else {
            Err("#REF!")
        }
    }
}
impl Drop for Depth {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get() - 1));
    }
}

/// Works out `expr`.
pub fn eval(expr: &Expr, book: &mut dyn Book) -> V {
    let array = book.array_formula();
    let reading = Reading { order: book.date_order(), system: book.date_system() };
    let outer = READING.with(|r| r.replace(reading));
    let mut cx = Context { book, names: Vec::new(), array };
    // Excel's last addition or subtraction in a formula comes to 0 when its operands nearly
    // cancel (see `cancels`), which hides the binary rounding of numbers like 0.1.
    let v = match expr {
        Expr::Binary(op @ (Op::Add | Op::Sub), a, b) => Depth::enter().and_then(|_depth| match eval_chain(*op, a, b, &mut cx, true)? {
            V::Num(n) => finite(n),
            other => Ok(other),
        }),
        _ => eval_inner(expr, &mut cx),
    };
    READING.with(|r| r.set(outer));
    v.unwrap_or_else(V::Err)
}

/// How text reads as a date while a formula is worked out: set by [`eval`] from its book, as
/// text turns into a number deep inside arithmetic that has no book at hand.
#[derive(Copy, Clone, Default)]
struct Reading {
    order: DateOrder,
    system: DateSystem,
}

thread_local! { static READING: std::cell::Cell<Reading> = const { std::cell::Cell::new(Reading { order: DateOrder::Mdy, system: DateSystem::From1900 }) }; }

fn eval_inner(expr: &Expr, book: &mut Context<'_>) -> R {
    let _depth = Depth::enter()?;
    let value = eval_unchecked(expr, book)?;
    match value {
        V::Num(n) => finite(n),
        other => Ok(other),
    }
}

fn eval_unchecked(expr: &Expr, book: &mut Context<'_>) -> R {
    Ok(match expr {
        Expr::Number(n) => V::Num(*n),
        Expr::Text(t) => V::Text(t.as_str().into()),
        Expr::Bool(b) => V::Bool(*b),
        Expr::Error(e) => V::Err(error_name(e)),
        Expr::Missing => V::Empty,
        Expr::Ref(r) => reference(r, book)?,
        Expr::Name(on, n) => {
            let on = on.as_deref();
            enter_name(on, n, book)?;
            let value = match book.name(on, n) {
                Some(e) => eval_inner(&e, book),
                None => table_name(on, n, book).ok_or("#NAME?").and_then(|r| range_values(r?, book)),
            };
            book.names.pop();
            value?
        }
        Expr::Table(_) | Expr::Binary(Op::Range | Op::Intersect | Op::Union, _, _) => range_values(references(expr, book)?, book)?,
        Expr::Neg(e) => lift1(operand(e, book)?, |v| Ok(V::Num(-num(v)?)))?,
        Expr::Percent(e) => lift1(operand(e, book)?, |v| Ok(V::Num(num(v)? / 100.0)))?,
        Expr::Binary(op, a, b) => eval_chain(*op, a, b, book, false)?,
        Expr::Array(rows) => {
            let width = rows.first().map_or(0, Vec::len);
            if rows.iter().any(|r| r.len() != width) {
                return Err("#VALUE!");
            }
            V::Range(rows.iter().map(|r| r.iter().map(|e| eval_inner(e, book).unwrap_or_else(V::Err)).collect()).collect())
        }
        Expr::Call(name, args) => call(name, args, book)?,
    })
}

/// `A1+A2+...+A130` is left-nested, and each `eval_inner` used to take one depth
/// slot, so the sum came out as `#REF!`. A chain is not nested: walk its left
/// spine in a loop. The leftmost operand still runs first, and an error there
/// still skips every operand to its right. Range, intersection and union stay
/// on the recursive path.
fn eval_chain(op: Op, left: &Expr, right: &Expr, book: &mut Context<'_>, snap: bool) -> R {
    // Fast path: single binary op avoids heap-allocating `spine`.
    if !matches!(left, Expr::Binary(next, _, _) if !matches!(next, Op::Range | Op::Intersect | Op::Union)) {
        let lhs = operand(left, book)?;
        let rhs = operand(right, book)?;
        return apply(op, &lhs, &rhs, snap);
    }
    let mut spine = vec![(op, right)];
    let mut left = left;
    while let Expr::Binary(next, lower, rhs) = left {
        if matches!(next, Op::Range | Op::Intersect | Op::Union) {
            break;
        }
        spine.push((*next, rhs.as_ref()));
        left = lower.as_ref();
    }
    let mut acc = operand(left, book)?;
    let last = spine.len() - 1;
    for (i, (op, rhs)) in spine.into_iter().rev().enumerate() {
        acc = apply(op, &acc, &operand(rhs, book)?, snap && i == last)?;
    }
    Ok(acc)
}

/// An operator's operand: in an array formula, a range as it is; in a plain one, a single value.
fn operand(e: &Expr, book: &mut Context<'_>) -> R {
    if book.array {
        eval_inner(e, book)
    } else {
        single(e, book)
    }
}

/// A single value where a plain formula wants one. A range reference gives the cell in the
/// formula's own row (for a column) or column (for a row), as Excel's implicit intersection
/// does, and #VALUE! when there's none; anything else gives its top-left value.
fn single(e: &Expr, book: &mut Context<'_>) -> R {
    match e {
        Expr::Ref(r) if r.end.is_some() => intersect(r, book),
        // A name for a cell or range, looked up once (a name can't name itself through a reference).
        Expr::Name(on, n) => match &book.name(on.as_deref(), n) {
            Some(Expr::Ref(r)) if r.end.is_some() => intersect(r, book),
            Some(Expr::Ref(r)) => reference(r, book),
            _ => Ok(scalar(eval_inner(e, book)?)),
        },
        _ => Ok(scalar(eval_inner(e, book)?)),
    }
}

/// The cell of a range in the formula's own row (for a column) or column (for a row), as
/// Excel's implicit intersection gives it, and #VALUE! when there's none.
fn intersect(r: &Reference, book: &mut Context<'_>) -> R {
    external(r, book)?;
    let (sheet, r0, r1, c0, c1) = full_bounds(r);
    if r0 == r1 && c0 == c1 {
        return Ok(book.cell(sheet, r0, c0));
    }
    let Some((row, col)) = book.here() else { return Ok(book.cell(sheet, r0, c0)) };
    if c0 == c1 && (r0..=r1).contains(&row) {
        Ok(book.cell(sheet, row, c0))
    } else if r0 == r1 && (c0..=c1).contains(&col) {
        Ok(book.cell(sheet, r0, col))
    } else {
        Err("#VALUE!")
    }
}

/// An operator on two values, either of which may be an array. The outermost `+` or `-` of a
/// formula (`snap`) comes to 0 when its operands nearly cancel, as in Excel (see `cancels`).
fn apply(op: Op, a: &V, b: &V, snap: bool) -> R {
    if matches!(a, V::Range(_)) || matches!(b, V::Range(_)) {
        return Ok(lift2(a, b, |x, y| binary(op, x, y)));
    }
    let v = binary(op, a, b)?;
    if let (true, V::Num(n), Ok(x), Ok(y)) = (snap && matches!(op, Op::Add | Op::Sub), &v, num(a), num(b)) {
        if cancels(x, y, *n) {
            return Ok(V::Num(0.0));
        }
    }
    Ok(v)
}

/// Whether Excel's last addition or subtraction in a formula comes to 0 instead of `result`:
/// when the result is below 2^-49 of the power of two the larger operand starts at, which hides
/// the binary rounding of numbers like 0.1. The PBO budget model pins the edge: with operands
/// in [2^24, 2^25), a result of 2.2e-8 (under 2^-25) is 0 and 4.5e-8 is kept.
fn cancels(x: f64, y: f64, result: f64) -> bool {
    let larger = x.abs().max(y.abs());
    if result == 0.0 || !larger.is_normal() {
        return false;
    }
    // The power of two `larger` starts at, from its exponent bits.
    let exponent = ((larger.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    result.abs() < 2f64.powi(exponent - 49)
}

/// Whether Excel compares two numbers as equal: the same to 15 significant digits.
pub(crate) fn excel_equal(x: f64, y: f64) -> bool {
    if x == y {
        return true;
    }
    if x.is_sign_negative() != y.is_sign_negative() || (x - y).abs() > x.abs().max(y.abs()) * 1e-13 {
        return false;
    }
    comparison_number(x) == comparison_number(y)
}

/// Scans and indexes must round alike, including at decimal ties and extreme exponents.
/// Small integers already have at most 15 digits. Both signs of zero have one index key.
pub(crate) fn comparison_number(x: f64) -> f64 {
    if x == 0.0 {
        0.0
    } else if x.abs() < 1e15 && x.fract() == 0.0 {
        x
    } else {
        format!("{x:.14e}").parse().unwrap_or(x)
    }
}

/// The rows and columns of a value: a single value is 1 by 1.
fn dims(v: &V) -> (usize, usize) {
    match v {
        V::Range(r) => (r.len(), r.first().map_or(0, Vec::len)),
        _ => (1, 1),
    }
}

/// The element at (r, c) of a value spread over a bigger array: a row or column of one is
/// repeated along it, and a place past its end is `None` (#N/A in the result).
fn element(v: &V, r: usize, c: usize) -> Option<&V> {
    match v {
        V::Range(g) => {
            let (rows, cols) = dims(v);
            g.get(if rows == 1 { 0 } else { r })?.get(if cols == 1 { 0 } else { c })
        }
        single => Some(single),
    }
}

/// `f` cell by cell over two values of which one or both are arrays, as Excel's array
/// arithmetic does: the result is as big as the bigger of each, and #N/A where one runs out.
fn lift2(a: &V, b: &V, f: impl Fn(&V, &V) -> R) -> V {
    let ((ra, ca), (rb, cb)) = (dims(a), dims(b));
    let (rows, cols) = (ra.max(rb), ca.max(cb));
    if !crate::array_fits(rows, cols) {
        return V::Err("#NUM!");
    }
    // The element at (r, c), a single row or column repeating along the other way.
    fn at(v: &V, n_rows: usize, n_cols: usize, r: usize, c: usize) -> Option<&V> {
        match v {
            V::Range(g) => g.get(if n_rows == 1 { 0 } else { r })?.get(if n_cols == 1 { 0 } else { c }),
            single => Some(single),
        }
    }
    V::Range(
        (0..rows)
            .map(|r| {
                (0..cols)
                    .map(|c| match (at(a, ra, ca, r, c), at(b, rb, cb, r, c)) {
                        (Some(x), Some(y)) => f(x, y).unwrap_or_else(V::Err),
                        _ => V::Err("#N/A"),
                    })
                    .collect()
            })
            .collect(),
    )
}

/// `f` on each value of an array, or on a single value.
fn lift1(v: V, f: impl Fn(&V) -> R) -> R {
    let (rows, cols) = dims(&v);
    if !crate::array_fits(rows, cols) {
        return Err("#NUM!");
    }
    match v {
        V::Range(rows) => Ok(V::Range(rows.iter().map(|row| row.iter().map(|x| f(x).unwrap_or_else(V::Err)).collect()).collect())),
        single => f(&single),
    }
}

/// A reference into another workbook (`[1]Sheet1!A1`): Writan has only this one.
fn external(r: &Reference, book: &mut Context<'_>) -> Result<(), &'static str> {
    in_this_book(r.sheet.as_deref(), book)
}

/// An error for what's on a sheet of another workbook (`'[1]Price List'!A1`), which Writan can't read.
fn in_this_book(sheet: Option<&str>, book: &mut Context<'_>) -> Result<(), &'static str> {
    if sheet.is_some_and(|s| s.starts_with('[')) {
        book.unsupported();
        return Err("#REF!");
    }
    Ok(())
}

fn ref_bounds<'a>(r: &'a Reference, book: &mut Context<'_>) -> Result<Bounds<'a>, &'static str> {
    external(r, book)?;
    let sheet = r.sheet.as_deref();
    let end = r.end.ok_or("#VALUE!")?;
    // A whole column (or row) runs to the last row (or column) the sheet uses; only those need
    // the sheet's extent.
    let open = [r.start.row, r.start.col, end.row, end.col].iter().any(Option::is_none);
    let (last_row, last_col) = if open { book.extent(sheet).unwrap_or((0, 0)) } else { (0, 0) };
    let span = |a: Option<u32>, b: Option<u32>, last: u32| match (a, b) {
        (Some(a), Some(b)) => (a.min(b), a.max(b)),
        _ => (0, last),
    };
    let (r0, r1) = span(r.start.row, end.row, last_row);
    let (c0, c1) = span(r.start.col, end.col, last_col);
    if (r1 - r0 + 1) as u64 * (c1 - c0 + 1) as u64 > 10_000_000 {
        return Err("#NUM!");
    }
    Ok((sheet, r0, r1, c0, c1))
}

fn reference(r: &Reference, book: &mut Context<'_>) -> R {
    external(r, book)?;
    if r.end.is_none() {
        let (row, col) = (r.start.row.ok_or("#REF!")?, r.start.col.ok_or("#REF!")?);
        return Ok(book.cell(r.sheet.as_deref(), row, col));
    }
    let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
    if let Some(rows) = book.block(sheet, r0, r1, c0, c1) {
        return Ok(V::Range(rows));
    }
    Ok(V::Range((r0..=r1).map(|row| (c0..=c1).map(|col| book.cell(sheet, row, col)).collect()).collect()))
}

fn range_values(refs: Vec<Reference>, book: &mut Context<'_>) -> R {
    let mut rows = Vec::new();
    for r in refs {
        match reference(&r, book)? {
            V::Range(r) => rows.extend(r),
            v => rows.push(vec![v]),
        }
    }
    Ok(V::Range(rows))
}

/// A single value from what may be a range: its top-left one.
fn scalar(v: V) -> V {
    match v {
        V::Range(r) => r.into_iter().next().and_then(|row| row.into_iter().next()).unwrap_or(V::Empty),
        v => v,
    }
}

/// A value as a number, the way arithmetic takes it: text that reads as a number is one,
/// TRUE is 1, an empty cell 0.
fn num(v: &V) -> Result<f64, &'static str> {
    match v {
        V::Num(n) => Ok(*n),
        V::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        V::Empty => Ok(0.0),
        V::Text(t) => text_number(t).ok_or("#VALUE!"),
        V::Err(e) => Err(e),
        V::Range(_) => num(&scalar(v.clone())),
    }
}

/// Text as the number arithmetic reads it as in Excel: `1,234.5`, `$12`, `(5)` (negative),
/// `50%`, `1E3`, a date (`20/09/2026` in the workbook's date order, `1 Jul 2026`,
/// `2026-07-01`) or a time (`10:30 PM`), with spaces around it allowed.
pub(crate) fn text_number(t: &str) -> Option<f64> {
    let s = t.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(n) = plain_number(s) {
        return Some(n);
    }
    let reading = READING.with(std::cell::Cell::get);
    let time = || if s.contains(':') { parse_time_text(s) } else { Some(0.0) };
    match parse_date_text_in(s, reading.system, reading.order) {
        Some(date) => Some(date + time()?),
        None if s.contains(':') || s.to_ascii_uppercase().ends_with('M') => parse_time_text(s),
        None => None,
    }
}

/// A number written out: a sign, `$`, thousands separators every three digits, `%` (any
/// number of them) and brackets for a negative, as Excel reads them.
fn plain_number(s: &str) -> Option<f64> {
    let (bracketed, s) = match s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        Some(inner) => (true, inner.trim()),
        None => (false, s),
    };
    let body = s.trim_end_matches('%');
    let percents = (s.len() - body.len()) as i32;
    let body = body.trim_end();
    let (negative, body) = match body.as_bytes().first() {
        Some(b'-') => (true, body[1..].trim_start()),
        Some(b'+') => (false, body[1..].trim_start()),
        _ => (false, body),
    };
    let body = body.strip_prefix('$').map_or(body, str::trim_start);
    if body.is_empty() || bracketed && negative {
        return None;
    }
    // The digits before the point or exponent may be grouped in threes.
    let split = body.find(['.', 'e', 'E']).unwrap_or(body.len());
    let (int, rest) = body.split_at(split);
    let groups: Vec<&str> = int.split(',').collect();
    if groups.len() > 1 && (groups[0].is_empty() || groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3)) {
        return None;
    }
    let digits: String = groups.concat() + rest;
    if !digits.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
        || !digits.bytes().next()?.is_ascii_digit() && !digits.starts_with('.')
    {
        return None;
    }
    let n: f64 = digits.parse().ok()?;
    let n = n / 100f64.powi(percents);
    Some(if negative || bracketed { -n } else { n })
}

pub fn text(v: &V) -> Result<String, &'static str> {
    match v {
        V::Num(n) => Ok(crate::numfmt::general(*n)),
        V::Text(t) => Ok(t.to_string()),
        V::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.into()),
        V::Empty => Ok(String::new()),
        V::Err(e) => Err(e),
        V::Range(_) => text(&scalar(v.clone())),
    }
}

fn truthy(v: &V) -> Result<bool, &'static str> {
    match v {
        V::Bool(b) => Ok(*b),
        V::Num(n) => Ok(*n != 0.0),
        V::Empty => Ok(false),
        V::Text(t) if t.eq_ignore_ascii_case("TRUE") => Ok(true),
        V::Text(t) if t.eq_ignore_ascii_case("FALSE") => Ok(false),
        V::Text(_) => Err("#VALUE!"),
        V::Err(e) => Err(e),
        V::Range(_) => truthy(&scalar(v.clone())),
    }
}

/// Excel's order for comparing: numbers, then text (ignoring case), then booleans.
pub(crate) fn compare(a: &V, b: &V) -> Result<std::cmp::Ordering, &'static str> {
    use std::cmp::Ordering;
    let rank = |v: &V| match v {
        V::Num(_) | V::Empty => 0,
        V::Text(_) => 1,
        V::Bool(_) => 2,
        _ => 3,
    };
    if let V::Err(e) = a {
        return Err(e);
    }
    if let V::Err(e) = b {
        return Err(e);
    }
    // An empty cell compares as whatever it's compared with: 0, "" or FALSE.
    match (a, b) {
        (V::Empty, V::Text(y)) => return Ok("".cmp(y.as_ref())),
        (V::Text(x), V::Empty) => return Ok(x.as_ref().cmp("")),
        _ => {}
    }
    let (a, b) = match (a, b) {
        (V::Empty, V::Bool(_)) => (&V::Bool(false), b),
        (V::Bool(_), V::Empty) => (a, &V::Bool(false)),
        _ => (a, b),
    };
    Ok(match (a, b) {
        (V::Text(x), V::Text(y)) => {
            if x.is_ascii() && y.is_ascii() {
                x.bytes().map(|b| b.to_ascii_lowercase()).cmp(y.bytes().map(|b| b.to_ascii_lowercase()))
            } else {
                x.to_lowercase().cmp(&y.to_lowercase())
            }
        }
        (V::Bool(x), V::Bool(y)) => x.cmp(y),
        _ if rank(a) != rank(b) => rank(a).cmp(&rank(b)),
        _ => {
            let (x, y) = (num(a)?, num(b)?);
            if excel_equal(x, y) {
                Ordering::Equal
            } else {
                x.partial_cmp(&y).unwrap_or(Ordering::Equal)
            }
        }
    })
}

fn binary(op: Op, a: &V, b: &V) -> R {
    use std::cmp::Ordering::*;
    // Two numbers, the common case in array arithmetic.
    if let (V::Num(x), V::Num(y)) = (a, b) {
        match op {
            Op::Add => return finite(x + y),
            Op::Sub => return finite(x - y),
            Op::Mul => return finite(x * y),
            Op::Div if *y != 0.0 => return finite(x / y),
            _ => {}
        }
    }
    Ok(match op {
        Op::Concat => V::Text((text(a)? + &text(b)?).into()),
        Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
            let o = compare(a, b)?;
            V::Bool(match op {
                Op::Eq => o == Equal,
                Op::Ne => o != Equal,
                Op::Lt => o == Less,
                Op::Le => o != Greater,
                Op::Gt => o == Greater,
                _ => o != Less,
            })
        }
        _ => {
            let (x, y) = (num(a)?, num(b)?);
            let n = match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                Op::Mul => x * y,
                Op::Div if y == 0.0 => return Err("#DIV/0!"),
                Op::Div => x / y,
                _ if x == 0.0 && y < 0.0 => return Err("#DIV/0!"),
                _ => x.powf(y),
            };
            finite(n)?
        }
    })
}

fn finite(n: f64) -> R {
    if n.is_finite() {
        Ok(V::Num(n))
    } else {
        Err("#NUM!")
    }
}

/// Starts working out a name, unless that's under way: it names itself.
fn enter_name(on: Option<&str>, name: &str, book: &mut Context<'_>) -> Result<(), &'static str> {
    in_this_book(on, book)?;
    let key = on.map_or(Cow::Borrowed(name), |on| Cow::Owned(format!("{on}!{name}")));
    if book.names.iter().any(|existing| existing.eq_ignore_ascii_case(&key)) {
        return Err("#REF!");
    }
    book.names.push(key.to_uppercase());
    Ok(())
}

/// The cells of the table called `name`. A table belongs to no sheet, so it isn't one `on` a sheet.
fn table_name(on: Option<&str>, name: &str, book: &Context<'_>) -> Option<Result<Vec<Reference>, &'static str>> {
    if on.is_some() {
        return None;
    }
    book.table(&TableReference { table: Some(name.to_string()), ..TableReference::default() })
}

fn is_reference(expr: &Expr, book: &Context<'_>, depth: usize) -> bool {
    match expr {
        Expr::Ref(_) | Expr::Table(_) | Expr::Binary(Op::Range | Op::Intersect | Op::Union, _, _) => true,
        // On a sheet of another workbook, which `references` says can't be read.
        Expr::Name(Some(on), _) if on.starts_with('[') => true,
        Expr::Name(on, n) if depth < 128 => {
            let on = on.as_deref();
            book.name(on, n).map_or_else(|| table_name(on, n, book).is_some(), |e| is_reference(&e, book, depth + 1))
        }
        Expr::Call(name, args) if depth < 128 => match name.as_str() {
            "OFFSET" | "INDIRECT" | "ANCHORARRAY" => true,
            "INDEX" => args.first().is_some_and(|a| is_reference(a, book, depth + 1)),
            _ => false,
        },
        _ => false,
    }
}

/// A reference's rows and columns as written, a whole column running the sheet's height (not
/// only to its last used row): (sheet, first row, last row, first column, last column).
fn full_bounds(r: &Reference) -> (Option<&str>, u32, u32, u32, u32) {
    let end = r.end.unwrap_or(r.start);
    let span = |a: Option<u32>, b: Option<u32>, last: u32| match (a, b) {
        (Some(a), Some(b)) => (a.min(b), a.max(b)),
        _ => (0, last),
    };
    let (r0, r1) = span(r.start.row, end.row, crate::MAX_ROWS - 1);
    let (c0, c1) = span(r.start.col, end.col, crate::MAX_COLS - 1);
    (r.sheet.as_deref(), r0, r1, c0, c1)
}

/// A reference to the box from (r0, c0) to (r1, c1) on `sheet`.
fn boxed(sheet: Option<&str>, r0: u32, r1: u32, c0: u32, c1: u32) -> Reference {
    let part = |row, col| RefPart { row: Some(row), col: Some(col), row_abs: true, col_abs: true };
    let end = ((r0, c0) != (r1, c1)).then(|| part(r1, c1));
    Reference { sheet: sheet.map(str::to_string), start: part(r0, c0), end }
}

/// The reference a function gives: OFFSET, INDIRECT, INDEX of a reference, and ANCHORARRAY
/// (`A1#`, the range a dynamic array spills into).
fn call_reference(name: &str, args: &[Expr], book: &mut Context<'_>) -> Result<Vec<Reference>, &'static str> {
    let number = |i: usize, book: &mut Context<'_>| -> Result<Option<f64>, &'static str> {
        match args.get(i) {
            None | Some(Expr::Missing) => Ok(None),
            Some(a) => Ok(Some(num(&single(a, book)?)?)),
        }
    };
    let one = |refs: Vec<Reference>| -> Result<Reference, &'static str> {
        match <[Reference; 1]>::try_from(refs) {
            Ok([r]) => Ok(r),
            Err(_) => Err("#VALUE!"),
        }
    };
    match name {
        "OFFSET" => {
            if !(3..=5).contains(&args.len()) {
                return Err("#VALUE!");
            }
            let base = one(references(&args[0], book)?)?;
            external(&base, book)?;
            let (sheet, r0, r1, c0, c1) = full_bounds(&base);
            let rows = number(1, book)?.unwrap_or(0.0).trunc() as i64;
            let cols = number(2, book)?.unwrap_or(0.0).trunc() as i64;
            let height = number(3, book)?.map_or(i64::from(r1 - r0 + 1), |h| h.trunc() as i64);
            let width = number(4, book)?.map_or(i64::from(c1 - c0 + 1), |w| w.trunc() as i64);
            if height == 0 || width == 0 {
                return Err("#REF!");
            }
            // A negative height or width runs up or left from the moved corner.
            let span = |start: i64, len: i64| if len > 0 { (start, start + len - 1) } else { (start + len + 1, start) };
            let (top, bottom) = span(i64::from(r0) + rows, height);
            let (left, right) = span(i64::from(c0) + cols, width);
            if top < 0 || left < 0 || bottom >= i64::from(crate::MAX_ROWS) || right >= i64::from(crate::MAX_COLS) {
                return Err("#REF!");
            }
            let sheet = sheet.map(str::to_string);
            Ok(vec![boxed(sheet.as_deref(), top as u32, bottom as u32, left as u32, right as u32)])
        }
        "INDIRECT" => {
            if !(1..=2).contains(&args.len()) {
                return Err("#VALUE!");
            }
            let text = text(&single(&args[0], book)?)?;
            let a1 = match args.get(1) {
                None | Some(Expr::Missing) => true,
                Some(a) => truthy(&single(a, book)?)?,
            };
            let text = text.trim();
            if a1 {
                match crate::formula::parse(text) {
                    Ok(e @ (Expr::Ref(_) | Expr::Name(..) | Expr::Binary(Op::Range, _, _))) => references(&e, book).map_err(|_| "#REF!"),
                    _ => Err("#REF!"),
                }
            } else {
                r1c1(text, book.here()).map(|r| vec![r]).ok_or("#REF!")
            }
        }
        "INDEX" => {
            if !(2..=4).contains(&args.len()) {
                return Err("#VALUE!");
            }
            let refs = references(&args[0], book)?;
            let area = number(3, book)?.unwrap_or(1.0).trunc() as usize;
            let r = refs.get(area.wrapping_sub(1)).ok_or("#REF!")?.clone();
            let (sheet, r0, r1, c0, c1) = full_bounds(&r);
            let rows = r1 - r0 + 1;
            let cols = c1 - c0 + 1;
            let (ri, ci) = index_position(rows, cols, number(1, book)?, number(2, book)?, args.len())?;
            let (top, bottom) = if ri == 0 { (r0, r1) } else { (r0 + ri - 1, r0 + ri - 1) };
            let (left, right) = if ci == 0 { (c0, c1) } else { (c0 + ci - 1, c0 + ci - 1) };
            let sheet = sheet.map(str::to_string);
            Ok(vec![boxed(sheet.as_deref(), top, bottom, left, right)])
        }
        "ANCHORARRAY" => {
            let r = one(references(args.first().ok_or("#VALUE!")?, book)?)?;
            let (sheet, row, _, col, _) = full_bounds(&r);
            let (r0, r1, c0, c1) = book.spill(sheet, row, col).unwrap_or((row, row, col, col));
            let sheet = sheet.map(str::to_string);
            Ok(vec![boxed(sheet.as_deref(), r0, r1, c0, c1)])
        }
        _ => Err("#VALUE!"),
    }
}

/// INDEX's row and column (1-based, 0 for all of them) in a range `rows` by `cols`, from its
/// arguments: a blank or 0 means the whole column or row, and a single row or column takes
/// one number as the position along it. #REF! when it's outside the range.
fn index_position(rows: u32, cols: u32, row: Option<f64>, col: Option<f64>, given: usize) -> Result<(u32, u32), &'static str> {
    let (row, col) = (row.unwrap_or(0.0).trunc(), col.unwrap_or(0.0).trunc());
    if row < 0.0 || col < 0.0 {
        return Err("#VALUE!");
    }
    // INDEX(B2:F2, 3) is the third of the row.
    let (ri, ci) = if given == 2 && rows == 1 { (0, row as u32) } else { (row as u32, col as u32) };
    if ri > rows || ci > cols {
        return Err("#REF!");
    }
    Ok((ri, ci))
}

/// An R1C1 reference (`R2C3`, `R[-1]C`, `R1C1:R5C2`, `Sheet1!R1C1`), relative parts counted
/// from the formula's own cell.
fn r1c1(text: &str, here: Option<(u32, u32)>) -> Option<Reference> {
    let (sheet, body) = match text.rsplit_once('!') {
        Some((s, b)) => (Some(s.trim_matches('\'').replace("''", "'")), b),
        None => (None, text),
    };
    let (hr, hc) = here.unwrap_or((0, 0));
    // One part: `R`, `R2`, `R[-1]`, then the same for `C`.
    let part = |s: &str, letter: char, base: u32, max: u32| -> Option<(Option<u32>, usize)> {
        let rest = s.strip_prefix(letter).or_else(|| s.strip_prefix(letter.to_ascii_lowercase()))?;
        let used = s.len() - rest.len();
        if let Some(inner) = rest.strip_prefix('[') {
            let close = inner.find(']')?;
            let n: i64 = inner[..close].parse().ok()?;
            let at = i64::from(base) + n;
            return (0..i64::from(max)).contains(&at).then_some((Some(at as u32), used + close + 2));
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return Some((None, used));
        }
        let n: u32 = rest[..digits].parse().ok()?;
        (1..=max).contains(&n).then_some((Some(n - 1), used + digits))
    };
    let corner = |s: &str| -> Option<RefPart> {
        let (row, used) = part(s, 'R', hr, crate::MAX_ROWS).unwrap_or_default();
        let (col, used2) = part(&s[used..], 'C', hc, crate::MAX_COLS).unwrap_or_default();
        if used + used2 != s.len() || used + used2 == 0 {
            return None;
        }
        // `R2` alone is the whole row and `C3` alone the whole column, but a lone `R` isn't.
        if row.is_none() && col.is_none() {
            return None;
        }
        Some(RefPart {
            row: if used == 0 { None } else { row.or(Some(hr)) },
            col: if used2 == 0 { None } else { col.or(Some(hc)) },
            row_abs: false,
            col_abs: false,
        })
    };
    let (a, b) = match body.split_once(':') {
        Some((a, b)) => (corner(a)?, Some(corner(b)?)),
        None => (corner(body)?, None),
    };
    // A lone whole row or column (`R2`) is a range of one row or column.
    let end = match (b, a.row.is_none() || a.col.is_none()) {
        (Some(b), _) => Some(b),
        (None, true) => Some(a),
        (None, false) => None,
    };
    Some(Reference { sheet, start: a, end })
}

/// Resolve reference operators before fetching cells, so intersection never materializes
/// the non-overlapping parts of either operand.
fn references(expr: &Expr, book: &mut Context<'_>) -> Result<Vec<Reference>, &'static str> {
    let _depth = Depth::enter()?;
    match expr {
        Expr::Ref(r) => Ok(vec![r.clone()]),
        Expr::Call(name, args) if is_reference(expr, book, 0) => call_reference(name, args, book),
        Expr::Table(r) => book.table(r).ok_or(if r.table.is_some() { "#NAME?" } else { "#VALUE!" })?,
        Expr::Name(on, n) => {
            let on = on.as_deref();
            enter_name(on, n, book)?;
            let result = match book.name(on, n) {
                Some(e) => references(&e, book),
                None => table_name(on, n, book).ok_or("#NAME?").and_then(|r| r),
            };
            book.names.pop();
            result
        }
        Expr::Binary(op @ (Op::Range | Op::Intersect | Op::Union), a, b) => {
            let mut a = references(a, book)?;
            let b = references(b, book)?;
            if *op == Op::Union {
                a.extend(b);
                return Ok(a);
            }
            let bounds = |r: &Reference| {
                let end = r.end.unwrap_or(r.start);
                let extent = if [r.start.row, r.start.col, end.row, end.col].iter().any(Option::is_none) {
                    book.extent(r.sheet.as_deref()).unwrap_or((0, 0))
                } else {
                    (0, 0)
                };
                (
                    r.start.row.unwrap_or(0).min(end.row.unwrap_or(0)),
                    r.start.row.unwrap_or(extent.0).max(end.row.unwrap_or(extent.0)),
                    r.start.col.unwrap_or(0).min(end.col.unwrap_or(0)),
                    r.start.col.unwrap_or(extent.1).max(end.col.unwrap_or(extent.1)),
                )
            };
            let mut out = Vec::new();
            for x in &a {
                for y in &b {
                    if x.sheet != y.sheet {
                        continue;
                    }
                    let (xr0, xr1, xc0, xc1) = bounds(x);
                    let (yr0, yr1, yc0, yc1) = bounds(y);
                    let (r0, r1, c0, c1) = if *op == Op::Intersect {
                        (xr0.max(yr0), xr1.min(yr1), xc0.max(yc0), xc1.min(yc1))
                    } else {
                        (xr0.min(yr0), xr1.max(yr1), xc0.min(yc0), xc1.max(yc1))
                    };
                    if r0 <= r1 && c0 <= c1 {
                        let part = |r, c| RefPart { row: Some(r), col: Some(c), row_abs: false, col_abs: false };
                        out.push(Reference { sheet: x.sheet.clone(), start: part(r0, c0), end: Some(part(r1, c1)) });
                    }
                }
            }
            if out.is_empty() {
                Err("#NULL!")
            } else {
                Ok(out)
            }
        }
        _ => Err("#VALUE!"),
    }
}

/// Borrow literal references. Leave unions, non-reference names and errors to normal evaluation.
fn single_ref<'a>(expr: &'a Expr, book: &mut Context<'_>) -> Option<Cow<'a, Reference>> {
    match expr {
        Expr::Ref(r) => Some(Cow::Borrowed(r)),
        Expr::Table(_) | Expr::Name(..) => {
            let mut areas = references(expr, book).ok()?;
            if areas.len() == 1 {
                areas.pop().map(Cow::Owned)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Every value in the arguments, ranges flattened, with whether each came from a range (range
/// cells and direct arguments count differently in SUM, COUNT and the like).
fn flatten(args: &[Expr], book: &mut Context<'_>) -> Result<Vec<(V, bool)>, &'static str> {
    let mut out = Vec::new();
    for a in args {
        match eval_inner(a, book)? {
            V::Range(rows) => out.extend(rows.into_iter().flatten().map(|v| (v, true))),
            v => out.push((v, is_reference(a, book, 0))),
        }
    }
    Ok(out)
}

fn stream_range_values(
    book: &mut Context<'_>,
    r: &Reference,
    mut f: impl FnMut(u32, u32, V) -> Result<(), &'static str>,
) -> Result<u64, &'static str> {
    let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
    let total = (r1 - r0 + 1) as u64 * (c1 - c0 + 1) as u64;
    if let Some(res) = book.visit_range(sheet, r0, r1, c0, c1, &mut f) {
        return res.map(|_| total);
    }
    for row in r0..=r1 {
        for col in c0..=c1 {
            f(row, col, book.cell(sheet, row, col))?;
        }
    }
    Ok(total)
}

/// Streams numbers from arguments without allocating 2D range grids for sparse cell references.
fn visit_numbers(args: &[Expr], book: &mut Context<'_>, mut f: impl FnMut(f64) -> Result<(), &'static str>) -> Result<(), &'static str> {
    for a in args {
        if let Some(r) = single_ref(a, book).as_deref() {
            if r.end.is_some() {
                stream_range_values(book, r, |_, _, v| match v {
                    V::Err(e) => Err(e),
                    V::Num(n) => f(n),
                    _ => Ok(()),
                })?;
                continue;
            }
        }
        match eval_inner(a, book)? {
            V::Range(rows) => {
                for v in rows.into_iter().flatten() {
                    match v {
                        V::Err(e) => return Err(e),
                        V::Num(n) => f(n)?,
                        _ => {}
                    }
                }
            }
            v => {
                let in_range = is_reference(a, book, 0);
                match (&v, in_range) {
                    (V::Err(e), _) => return Err(e),
                    (V::Num(n), _) => f(*n)?,
                    (_, true) | (V::Empty, false) => {}
                    (v, false) => f(num(v)?)?,
                }
            }
        }
    }
    Ok(())
}

/// The numbers SUM, AVERAGE, MIN and MAX use: in ranges only numbers; as direct arguments,
/// numbers, booleans and numeric text. An error anywhere is the answer.
fn numbers(args: &[Expr], book: &mut Context<'_>) -> Result<Vec<f64>, &'static str> {
    let mut out = Vec::new();
    visit_numbers(args, book, |n| {
        out.push(n);
        Ok(())
    })?;
    Ok(out)
}

/// Rows of values from an argument that should be a range (or a single value, as a 1×1).
fn grid(arg: &Expr, book: &mut Context<'_>) -> Result<Vec<Vec<V>>, &'static str> {
    Ok(match eval_inner(arg, book)? {
        V::Range(r) => r,
        V::Err(e) => return Err(e),
        v => vec![vec![v]],
    })
}

/// Pre-parsed criterion for SUMIF / COUNTIF / SUMIFS loops so strings aren't re-parsed per cell.
struct CompiledCriterion {
    op: &'static str,
    operand: V,
    text_lower: Option<(String, bool, bool)>,
}

impl CompiledCriterion {
    fn parse(criterion: &V) -> Self {
        let (op, operand) = match criterion {
            V::Text(t) => {
                let t = t.as_ref();
                let op = ["<=", ">=", "<>", "<", ">", "="].into_iter().find(|o| t.starts_with(o)).unwrap_or("");
                let rest = &t[op.len()..];
                let operand = match rest.parse::<f64>() {
                    Ok(n) => V::Num(n),
                    Err(_) if rest.eq_ignore_ascii_case("TRUE") => V::Bool(true),
                    Err(_) if rest.eq_ignore_ascii_case("FALSE") => V::Bool(false),
                    Err(_) => V::Text(rest.into()),
                };
                (if op.is_empty() { "=" } else { op }, operand)
            }
            V::Empty => ("=", V::Num(0.0)),
            other => ("=", other.clone()),
        };
        let text_lower = match &operand {
            V::Text(pattern) if op == "=" || op == "<>" => {
                let lower = pattern.to_lowercase();
                let has_wildcard = lower.contains(['*', '?', '~']);
                let ascii = pattern.is_ascii();
                Some((lower, has_wildcard, ascii))
            }
            _ => None,
        };
        Self { op, operand, text_lower }
    }

    /// Returns `Some(&operand)` if this criterion is a simple non-wildcard equality match that
    /// does not match `V::Empty`, suitable for O(1) indexed equality aggregation.
    fn plain_eq_key(&self) -> Option<&V> {
        if self.op != "=" {
            return None;
        }
        if let Some((_, has_wildcard, _)) = &self.text_lower {
            if *has_wildcard {
                return None;
            }
        }
        if self.matches(&V::Empty) {
            return None;
        }
        Some(&self.operand)
    }

    fn matches(&self, v: &V) -> bool {
        if let Some((pattern_lower, has_wildcard, ascii)) = &self.text_lower {
            let s = match v {
                V::Text(s) => s.as_ref(),
                V::Empty => "",
                _ => return self.op == "<>",
            };
            let m = if !has_wildcard {
                if *ascii && s.is_ascii() {
                    s.eq_ignore_ascii_case(pattern_lower)
                } else {
                    s.to_lowercase() == *pattern_lower
                }
            } else {
                wildcard(pattern_lower, &s.to_lowercase())
            };
            return if self.op == "=" { m } else { !m };
        }
        match (&self.operand, v) {
            (V::Num(_), V::Num(_) | V::Empty) | (V::Bool(_), V::Bool(_)) | (V::Text(_), V::Text(_)) => match compare(v, &self.operand) {
                Ok(o) => match self.op {
                    "=" => o.is_eq(),
                    "<>" => o.is_ne(),
                    "<" => o.is_lt(),
                    "<=" => o.is_le(),
                    ">" => o.is_gt(),
                    _ => o.is_ge(),
                },
                Err(_) => false,
            },
            _ => self.op == "<>",
        }
    }
}

/// `*` any run, `?` any one character, `~` escapes.
pub(crate) fn wildcard(pattern: &str, s: &str) -> bool {
    let s: Vec<char> = s.chars().collect();
    let mut matched = vec![false; s.len() + 1];
    matched[0] = true;
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '*' {
            for i in 1..=s.len() {
                matched[i] |= matched[i - 1];
            }
        } else {
            let literal = if c == '~' { chars.next().unwrap_or('~') } else { c };
            for i in (1..=s.len()).rev() {
                matched[i] = matched[i - 1] && (c == '?' || s[i - 1] == literal);
            }
            matched[0] = false;
        }
    }
    matched[s.len()]
}

/// Which way rounding goes.
#[derive(Clone, Copy, PartialEq)]
enum Rounding {
    /// Half away from zero: ROUND.
    Half,
    /// Away from zero: ROUNDUP.
    Up,
    /// Toward zero: ROUNDDOWN and TRUNC.
    Down,
}

/// `|x|` as Excel holds it, to 15 significant digits: `m` times 10 to the `-k`, `m` a 15-digit
/// whole number. `None` for 0 and for numbers too large or small to scale exactly.
fn digits15(x: f64) -> Option<(u64, i32)> {
    let x = x.abs();
    if x == 0.0 || !x.is_finite() {
        return None;
    }
    let mut k = 14 - x.log10().floor() as i32;
    for _ in 0..2 {
        // Powers of ten up to 1e22 are exact, so one multiplication or division rounds once.
        let m = match k {
            0..=22 => (x * 10f64.powi(k)).round(),
            -22..=-1 => (x / 10f64.powi(-k)).round(),
            _ => return None,
        };
        if m >= 1e15 {
            k -= 1;
        } else if m < 1e14 {
            k += 1;
        } else {
            return Some((m as u64, k));
        }
    }
    None
}

/// `m` times 10 to the `-k`, as the nearest number.
fn scaled(m: u64, k: i32) -> f64 {
    match k {
        0..=22 => m as f64 / 10f64.powi(k),
        -22..=-1 => m as f64 * 10f64.powi(-k),
        _ => m as f64 * 10f64.powi(-k),
    }
}

/// A number to 15 significant digits, as Excel shows it: 0.1 + 0.2 is 0.3.
fn to_15_digits(x: f64) -> f64 {
    digits15(x).map_or(x, |(m, k)| x.signum() * scaled(m, k))
}

/// `n` rounded to `digits` decimal places (left of the point when negative), as Excel does it:
/// on the number to 15 significant digits, so 2.675 and 57835.625 round up though each is a
/// hair under in binary.
fn round_to(n: f64, digits: i32, how: Rounding) -> f64 {
    let Some((m, k)) = digits15(n) else { return round_unscaled(n, digits, how) };
    // `m` in units of 10^-digits is `m / 10^(k - digits)`.
    let drop = k - digits;
    if drop <= 0 {
        return n.signum() * scaled(m, k);
    }
    let (q, r, half) = if drop > 15 {
        (0, m, false)
    } else {
        let p = 10u64.pow(drop as u32);
        (m / p, m % p, (m % p) * 2 >= p)
    };
    let q = match how {
        Rounding::Half if half => q + 1,
        Rounding::Up if r > 0 => q + 1,
        _ => q,
    };
    // Zero has no sign: ROUND(-0.4,0) is 0, not -0.
    if q == 0 {
        return 0.0;
    }
    n.signum() * scaled(q, digits)
}

/// [`round_to`] for a number too small or large to take to 15 digits exactly: one far below
/// the place rounded to comes to 0 (or one unit, rounding up), as `ROUND(-9.7E-9,3)` is 0 in
/// Excel, and one far above it is already whole there.
fn round_unscaled(n: f64, digits: i32, how: Rounding) -> f64 {
    if !n.is_finite() || n == 0.0 {
        return 0.0;
    }
    let unit = 10f64.powi(-digits.clamp(-308, 308));
    if n.abs() >= unit {
        // Large: rounding to tens, thousands and the like on a whole number this big changes
        // nothing that 15 digits show.
        let scaled = (n / unit).abs();
        let q = match how {
            Rounding::Half => (scaled + 0.5).floor(),
            Rounding::Up => scaled.ceil(),
            Rounding::Down => scaled.floor(),
        };
        return n.signum() * q * unit;
    }
    match how {
        Rounding::Up => n.signum() * unit,
        Rounding::Half if n.abs() * 2.0 >= unit => n.signum() * unit,
        _ => 0.0,
    }
}

/// Functions of single values that an array formula works out once per element when given an
/// array, as Excel's array evaluation does: `ROUND(A1:A3, 0)` is three rounded values.
const LIFT_ALL: &[&str] = &[
    "ABS",
    "INT",
    "TRUNC",
    "SIGN",
    "SQRT",
    "EXP",
    "LN",
    "LOG",
    "LOG10",
    "POWER",
    "MOD",
    "ROUND",
    "ROUNDUP",
    "ROUNDDOWN",
    "MROUND",
    "CEILING",
    "FLOOR",
    "CEILING.MATH",
    "FLOOR.MATH",
    "EVEN",
    "ODD",
    "DEGREES",
    "RADIANS",
    "SIN",
    "COS",
    "TAN",
    "ASIN",
    "ACOS",
    "ATAN",
    "ATAN2",
    "QUOTIENT",
    "FACT",
    "LEN",
    "LEFT",
    "RIGHT",
    "MID",
    "UPPER",
    "LOWER",
    "PROPER",
    "TRIM",
    "CLEAN",
    "FIND",
    "SEARCH",
    "SUBSTITUTE",
    "REPT",
    "VALUE",
    "NUMBERVALUE",
    "TEXT",
    "CHAR",
    "CODE",
    "EXACT",
    "FIXED",
    "DOLLAR",
    "TEXTBEFORE",
    "TEXTAFTER",
    "NOT",
    "ISBLANK",
    "ISNUMBER",
    "ISTEXT",
    "ISNONTEXT",
    "ISLOGICAL",
    "ISERR",
    "ISERROR",
    "ISNA",
    "DATE",
    "TIME",
    "YEAR",
    "MONTH",
    "DAY",
    "WEEKDAY",
    "HOUR",
    "MINUTE",
    "SECOND",
    "EDATE",
    "EOMONTH",
    "DATEVALUE",
    "TIMEVALUE",
    "DAYS",
    "DATEDIF",
    "WEEKNUM",
    "YEARFRAC",
];

/// Lookups that an array formula works out once per element of an array of values to find.
const LIFT_FIRST: &[&str] = &["XLOOKUP", "VLOOKUP", "HLOOKUP", "MATCH", "XMATCH"];

/// Functions that can give an array.
const ARRAY_RESULTS: &[&str] =
    &["ANCHORARRAY", "OFFSET", "INDIRECT", "INDEX", "TRANSPOSE", "SORT", "TREND", "ROW", "COLUMN", "IF", "IFERROR", "IFNA"];

/// Whether `e` can come to an array (cheaply, from its shape), so a function given it may need
/// working out element by element.
fn may_be_array(e: &Expr) -> bool {
    match e {
        Expr::Ref(r) => r.end.is_some(),
        Expr::Name(..) | Expr::Array(_) | Expr::Table(_) => true,
        Expr::Neg(x) | Expr::Percent(x) => may_be_array(x),
        Expr::Binary(op, a, b) => matches!(op, Op::Range | Op::Intersect | Op::Union) || may_be_array(a) || may_be_array(b),
        Expr::Call(name, args) => {
            ARRAY_RESULTS.contains(&name.as_str())
                || (LIFT_ALL.contains(&name.as_str()) || LIFT_FIRST.contains(&name.as_str())) && args.iter().any(may_be_array)
        }
        _ => false,
    }
}

/// A value as a constant in a formula, to call a function with it.
fn literal(v: &V) -> Expr {
    match v {
        V::Num(n) => Expr::Number(*n),
        V::Text(t) => Expr::Text(t.to_string()),
        V::Bool(b) => Expr::Bool(*b),
        V::Err(e) => Expr::Error((*e).to_string()),
        V::Empty | V::Range(_) => Expr::Missing,
    }
}

/// In an array formula: IF, IFERROR and IFNA over arrays, and a function of single values given
/// an array, worked out element by element. `None` when the call isn't one of those.
fn array_call(name: &str, args: &[Expr], book: &mut Context<'_>) -> Option<R> {
    let value = |e: &Expr, book: &mut Context<'_>| eval_inner(e, book).unwrap_or_else(V::Err);
    match name {
        // A branch keeps its array; the one not taken isn't worked out.
        "IF" if (1..=3).contains(&args.len()) => {
            let cond = value(&args[0], book);
            let branch = |i: usize, default: bool, book: &mut Context<'_>| match args.get(i) {
                Some(e) => value(e, book),
                None => V::Bool(default),
            };
            if !matches!(&cond, V::Range(_)) {
                return Some(match truthy(&cond) {
                    Ok(true) => Ok(branch(1, true, book)),
                    Ok(false) => Ok(branch(2, false, book)),
                    Err(e) => Err(e),
                });
            }
            let (yes, no) = (branch(1, true, book), branch(2, false, book));
            let picked = lift2(&cond, &lift2(&yes, &no, |y, n| Ok(V::Range(vec![vec![y.clone(), n.clone()]]))), |c, pair| {
                let V::Range(p) = pair else { return Ok(pair.clone()) };
                Ok(if truthy(c)? { p[0][0].clone() } else { p[0][1].clone() })
            });
            Some(Ok(picked))
        }
        "IFERROR" | "IFNA" if args.len() == 2 => {
            let v = value(&args[0], book);
            let caught = |x: &V| matches!(x, V::Err(e) if name == "IFERROR" || *e == "#N/A");
            match v {
                V::Range(_) => {
                    let alt = value(&args[1], book);
                    Some(Ok(lift2(&v, &alt, |x, a| Ok(if caught(x) { a.clone() } else { x.clone() }))))
                }
                v if caught(&v) => Some(Ok(value(&args[1], book))),
                v => Some(Ok(v)),
            }
        }
        // Many values to find in one list: the list and what it returns are read once.
        "XLOOKUP" if (3..=6).contains(&args.len()) && may_be_array(&args[0]) => {
            let keys = value(&args[0], book);
            let (rows, cols) = dims(&keys);
            if !crate::array_fits(rows, cols) {
                return Some(Err("#NUM!"));
            }
            let lookup = match grid(&args[1], book) {
                Ok(g) => g,
                Err(e) => return Some(Err(e)),
            };
            let returns = match grid(&args[2], book) {
                Ok(g) => g,
                Err(e) => return Some(Err(e)),
            };
            let vertical = lookup.len() > 1;
            let width = lookup.first().map_or(0, Vec::len);
            // One column (or row) of lookups returning one column (or row): otherwise the
            // general way, element by element.
            if (vertical && (width != 1 || returns.len() != lookup.len() || returns.first().map_or(0, Vec::len) != 1))
                || (!vertical && (returns.len() != 1 || returns[0].len() != width))
            {
                return None;
            }
            let list: Vec<V> = lookup.into_iter().flatten().collect();
            let found: Vec<V> = returns.into_iter().flatten().collect();
            let number = |i: usize, default: f64, book: &mut Context<'_>| match args.get(i) {
                None | Some(Expr::Missing) => Ok(default),
                Some(a) => num(&scalar(value(a, book))),
            };
            let (mode, search) = match (number(4, 0.0, book), number(5, 1.0, book)) {
                (Ok(m), Ok(s)) => (m, s),
                (Err(e), _) | (_, Err(e)) => return Some(Err(e)),
            };
            if ![-1.0, 0.0, 1.0, 2.0].contains(&mode) || ![-1.0, 1.0].contains(&search) {
                return Some(Err("#VALUE!"));
            }
            let missing = match args.get(3) {
                None | Some(Expr::Missing) => V::Err("#N/A"),
                Some(a) => scalar(value(a, book)),
            };
            let one = |key: &V| -> V {
                if let V::Err(e) = key {
                    return V::Err(e);
                }
                match xmatch(key, &list, mode as i32, search < 0.0) {
                    Ok(Some(i)) => found[i].clone(),
                    Ok(None) => missing.clone(),
                    Err(e) => V::Err(e),
                }
            };
            Some(Ok(match keys {
                V::Range(g) if (rows, cols) != (1, 1) => V::Range(g.iter().map(|row| row.iter().map(one).collect()).collect()),
                key => one(&scalar(key)),
            }))
        }
        _ => {
            let first_only = LIFT_FIRST.contains(&name);
            if !first_only && !LIFT_ALL.contains(&name) {
                return None;
            }
            let lifted = |i: usize| i == 0 || !first_only;
            if !args.iter().enumerate().any(|(i, a)| lifted(i) && may_be_array(a)) {
                return None;
            }
            let values: Vec<Option<V>> =
                args.iter().enumerate().map(|(i, a)| (lifted(i) && !matches!(a, Expr::Missing)).then(|| value(a, book))).collect();
            // The arguments that stay as they are, a table column or a name resolved once to the
            // range it is, rather than for every element.
            let fixed: Vec<Expr> = args
                .iter()
                .enumerate()
                .map(|(i, a)| match a {
                    Expr::Table(_) | Expr::Name(..) if !lifted(i) && is_reference(a, book, 0) => match references(a, book) {
                        Ok(refs) if refs.len() == 1 => Expr::Ref(refs.into_iter().next().unwrap()),
                        _ => a.clone(),
                    },
                    _ => a.clone(),
                })
                .collect();
            let (rows, cols) = values.iter().flatten().fold((1, 1), |(r, c), v| {
                let (vr, vc) = dims(v);
                (r.max(vr), c.max(vc))
            });
            if !crate::array_fits(rows, cols) {
                return Some(Err("#NUM!"));
            }
            let at = |r: usize, c: usize| -> Vec<Expr> {
                fixed
                    .iter()
                    .zip(&values)
                    .map(|(a, v)| match v {
                        Some(v) => element(v, r, c).map_or(Expr::Error("#N/A".into()), literal),
                        None => a.clone(),
                    })
                    .collect()
            };
            if (rows, cols) == (1, 1) {
                return Some(call(name, &at(0, 0), book));
            }
            Some(Ok(V::Range(
                (0..rows).map(|r| (0..cols).map(|c| call(name, &at(r, c), book).map(scalar).unwrap_or_else(V::Err)).collect()).collect(),
            )))
        }
    }
}

fn call(name: &str, args: &[Expr], book: &mut Context<'_>) -> R {
    if book.array {
        if let Some(v) = array_call(name, args, book) {
            return v;
        }
    }
    let arg = |i: usize, book: &mut Context<'_>| -> R {
        match args.get(i) {
            Some(a) if book.array => eval_inner(a, book).map(scalar),
            Some(a) => single(a, book),
            None => Ok(V::Empty),
        }
    };
    let n_arg = |i: usize, book: &mut Context<'_>| -> Result<f64, &'static str> { num(&arg(i, book)?) };
    let optional_num = |i: usize, default: f64, book: &mut Context<'_>| -> Result<f64, &'static str> {
        if args.get(i).is_none_or(|a| matches!(a, Expr::Missing)) {
            Ok(default)
        } else {
            n_arg(i, book)
        }
    };
    let need = |min: usize, max: usize| if args.len() < min || args.len() > max { Err("#VALUE!") } else { Ok(()) };
    let sys = book.date_system();
    Ok(match name {
        // ---- additional worksheet functions ----
        "SUMIFS" | "COUNTIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS" => conditional_aggregate(name, args, book)?,
        "IFS" => {
            need(2, 254)?;
            if !args.len().is_multiple_of(2) {
                return Err("#VALUE!");
            }
            let mut result = None;
            for pair in args.as_chunks::<2>().0 {
                if truthy(&scalar(eval_inner(&pair[0], book)?))? {
                    result = Some(scalar(eval_inner(&pair[1], book)?));
                    break;
                }
            }
            result.ok_or("#N/A")?
        }
        "SWITCH" => {
            need(3, 254)?;
            let value = arg(0, book)?;
            let mut result = None;
            for pair in args[1..].as_chunks::<2>().0 {
                if compare(&value, &scalar(eval_inner(&pair[0], book)?))?.is_eq() {
                    result = Some(scalar(eval_inner(&pair[1], book)?));
                    break;
                }
            }
            match result {
                Some(v) => v,
                None if args.len().is_multiple_of(2) => arg(args.len() - 1, book)?,
                None => return Err("#N/A"),
            }
        }
        "XLOOKUP" | "XMATCH" => {
            need(if name == "XLOOKUP" { 3 } else { 2 }, if name == "XLOOKUP" { 6 } else { 4 })?;
            let key = arg(0, book)?;
            if let V::Err(e) = key {
                return Err(e);
            }
            let mode_at = if name == "XLOOKUP" { 4 } else { 2 };
            let mode = optional_num(mode_at, 0.0, book)?;
            let search = optional_num(mode_at + 1, 1.0, book)?;
            if ![-1.0, 0.0, 1.0, 2.0].contains(&mode) || ![-1.0, 1.0].contains(&search) {
                return Err("#VALUE!");
            }
            let return_range = if name == "XLOOKUP" { single_ref(&args[2], book) } else { None };
            // Indexed exact lookup without materializing either range.
            let empty_like_key = matches!(&key, V::Empty | V::Bool(false))
                || matches!(&key, V::Num(n) if *n == 0.0)
                || matches!(&key, V::Text(s) if s.is_empty());
            if mode == 0.0 && search == 1.0 && !empty_like_key {
                if let Some(r) = single_ref(&args[1], book).as_deref() {
                    if r.end.is_some() {
                        let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
                        let rows = (r1 - r0 + 1) as usize;
                        let cols = (c1 - c0 + 1) as usize;
                        if rows > 1 && cols > 1 {
                            return Err("#VALUE!");
                        }
                        let horizontal = rows == 1 && cols > 1;
                        let ret_ref = if name == "XLOOKUP" {
                            if let Some(rr) = return_range.as_deref() {
                                if rr.end.is_some() {
                                    let (rs, rr0, rr1, rc0, rc1) = ref_bounds(rr, book)?;
                                    let rrows = (rr1 - rr0 + 1) as usize;
                                    let rcols = (rc1 - rc0 + 1) as usize;
                                    if (rows == 1 && rcols != cols) || (rows > 1 && rrows != rows) {
                                        return Err("#VALUE!");
                                    }
                                    Some((rs, rr0, rc0))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if name == "XMATCH" || ret_ref.is_some() {
                            if let Some(res) = book.exact_lookup(sheet, r0, r1, c0, c1, horizontal, &key, false, true) {
                                return match res? {
                                    Some(i) => match ret_ref {
                                        Some((rs, rr0, rc0)) => Ok(if rows == 1 {
                                            book.cell(rs, rr0, rc0 + i as u32)
                                        } else {
                                            book.cell(rs, rr0 + i as u32, rc0)
                                        }),
                                        None => Ok(V::Num((i + 1) as f64)),
                                    },
                                    None if name == "XLOOKUP" && args.get(3).is_some_and(|a| !matches!(a, Expr::Missing)) => arg(3, book),
                                    None => Err("#N/A"),
                                };
                            }
                        }
                    }
                }
            }
            let lookup = grid(&args[1], book)?;
            let width = lookup.first().map_or(0, Vec::len);
            if lookup.is_empty() || width == 0 || (lookup.len() > 1 && width > 1) {
                return Err("#VALUE!");
            }
            let list: Vec<V> = lookup.iter().flatten().cloned().collect();
            let (ret_ref, returns) = if name == "XLOOKUP" {
                match return_range.as_deref() {
                    Some(rr) if rr.end.is_some() => {
                        let (rs, rr0, rr1, rc0, rc1) = ref_bounds(rr, book)?;
                        let rrows = (rr1 - rr0 + 1) as usize;
                        let rcols = (rc1 - rc0 + 1) as usize;
                        if (lookup.len() == 1 && rcols != width) || (lookup.len() > 1 && rrows != lookup.len()) {
                            return Err("#VALUE!");
                        }
                        (Some((rs, rr0, rc0)), None)
                    }
                    _ => {
                        let g = grid(&args[2], book)?;
                        if (lookup.len() == 1 && g.first().map_or(0, Vec::len) != width) || (lookup.len() > 1 && g.len() != lookup.len()) {
                            return Err("#VALUE!");
                        }
                        (None, Some(g))
                    }
                }
            } else {
                (None, None)
            };
            match xmatch(&key, &list, mode as i32, search < 0.0) {
                Ok(Some(i)) => {
                    if let Some((rs, rr0, rc0)) = ret_ref {
                        if lookup.len() == 1 {
                            book.cell(rs, rr0, rc0 + i as u32)
                        } else {
                            book.cell(rs, rr0 + i as u32, rc0)
                        }
                    } else if let Some(g) = returns {
                        if lookup.len() == 1 {
                            g[0][i].clone()
                        } else {
                            g[i][0].clone()
                        }
                    } else {
                        V::Num((i + 1) as f64)
                    }
                }
                Ok(None) if name == "XLOOKUP" && args.get(3).is_some_and(|a| !matches!(a, Expr::Missing)) => arg(3, book)?,
                Ok(None) => return Err("#N/A"),
                Err(e) => return Err(e),
            }
        }
        "MEDIAN" | "MODE" | "MODE.SNGL" | "STDEV" | "STDEV.S" | "STDEV.P" | "VAR" | "VAR.S" | "VAR.P" => {
            need(1, 255)?;
            let mut ns = numbers(args, book)?;
            let n = ns.len();
            if matches!(name, "MEDIAN" | "MODE" | "MODE.SNGL") {
                ns.sort_by(f64::total_cmp);
            }
            if name == "MEDIAN" {
                if n == 0 {
                    return Err("#NUM!");
                }
                V::Num(ns[n / 2] / 2.0 + ns[(n - 1) / 2] / 2.0)
            } else if name == "MODE" || name == "MODE.SNGL" {
                let mut best = (0, 0.0);
                let mut start = 0;
                while start < n {
                    let mut end = start + 1;
                    while end < n && ns[end] == ns[start] {
                        end += 1;
                    }
                    if end - start > best.0 {
                        best = (end - start, ns[start]);
                    }
                    start = end;
                }
                if best.0 < 2 {
                    return Err("#N/A");
                }
                V::Num(best.1)
            } else {
                let population = name.ends_with(".P");
                if n < if population { 1 } else { 2 } {
                    return Err("#DIV/0!");
                }
                // Welford's recurrence avoids subtracting two large squared sums.
                let (mut mean, mut m2) = (0.0, 0.0);
                for (i, x) in ns.iter().enumerate() {
                    let delta = x - mean;
                    mean += delta / (i + 1) as f64;
                    m2 += delta * (x - mean);
                }
                let variance = m2 / (n - usize::from(!population)) as f64;
                if !variance.is_finite() {
                    return Err("#NUM!");
                }
                let variance = variance.max(0.0);
                V::Num(if name.starts_with("STDEV") { variance.sqrt() } else { variance })
            }
        }
        "AVERAGEA" => {
            need(1, 255)?;
            let mut ns = Vec::new();
            for (v, in_range) in flatten(args, book)? {
                match v {
                    V::Empty => {}
                    V::Text(_) if in_range => ns.push(0.0),
                    _ => ns.push(num(&v)?),
                }
            }
            if ns.is_empty() {
                return Err("#DIV/0!");
            }
            V::Num(ns.iter().sum::<f64>() / ns.len() as f64)
        }
        "LARGE" | "SMALL" | "RANK" | "RANK.EQ" => {
            need(2, if name.starts_with("RANK") { 3 } else { 2 })?;
            if name.starts_with("RANK") {
                let n = n_arg(0, book)?;
                let ns = numbers(&args[1..2], book)?;
                if !ns.contains(&n) {
                    return Err("#N/A");
                }
                let ascending = args.len() > 2 && n_arg(2, book)? != 0.0;
                V::Num(1.0 + ns.iter().filter(|&&x| if ascending { x < n } else { x > n }).count() as f64)
            } else {
                let mut ns = numbers(&args[..1], book)?;
                let k = n_arg(1, book)?.ceil();
                if k < 1.0 || k > ns.len() as f64 {
                    return Err("#NUM!");
                }
                ns.sort_by(f64::total_cmp);
                V::Num(ns[if name == "SMALL" { k as usize - 1 } else { ns.len() - k as usize }])
            }
        }
        "CEILING" | "FLOOR" | "CEILING.MATH" | "FLOOR.MATH" | "MROUND" => {
            let math = name.ends_with(".MATH");
            need(if math { 1 } else { 2 }, if math { 3 } else { 2 })?;
            let n = n_arg(0, book)?;
            let significance = optional_num(1, 1.0, book)?;
            let mode = optional_num(2, 0.0, book)?;
            if significance == 0.0 && name == "FLOOR" {
                return Err("#DIV/0!");
            }
            if significance == 0.0 || n == 0.0 {
                return Ok(V::Num(0.0));
            }
            if (name == "MROUND" && n.signum() != significance.signum()) || (!math && n > 0.0 && significance < 0.0) {
                return Err("#NUM!");
            }
            let s = significance.abs();
            // The quotient to 15 digits, as Excel works it out: 0.15 / 0.1 is 1.5, not a hair under.
            let q = to_15_digits(n / s);
            let rounded = match name {
                "MROUND" => round_to(q, 0, Rounding::Half),
                "CEILING.MATH" if n < 0.0 && mode != 0.0 => q.floor(),
                "FLOOR.MATH" if n < 0.0 && mode != 0.0 => q.ceil(),
                "CEILING" if significance < 0.0 => q.floor(),
                "FLOOR" if significance < 0.0 => q.ceil(),
                "CEILING" | "CEILING.MATH" => q.ceil(),
                _ => q.floor(),
            };
            // And the multiple too: 7 times 0.1 is 0.7.
            finite(to_15_digits(rounded * s))?
        }
        "TRUNC" => {
            need(1, 2)?;
            let n = n_arg(0, book)?;
            let digits = optional_num(1, 0.0, book)?.trunc().clamp(-400.0, 400.0);
            V::Num(round_to(n, digits as i32, Rounding::Down))
        }
        "LOG" => {
            need(1, 2)?;
            let n = n_arg(0, book)?;
            let base = optional_num(1, 10.0, book)?;
            if n <= 0.0 || base <= 0.0 {
                return Err("#NUM!");
            }
            if base == 1.0 {
                return Err("#DIV/0!");
            }
            finite(n.log(base))?
        }
        "EVEN" | "ODD" => {
            need(1, 1)?;
            let n = n_arg(0, book)?;
            let offset = if name == "ODD" { 1.0 } else { 0.0 };
            V::Num(if n == 0.0 { offset } else { n.signum() * (((n.abs() - offset) / 2.0).ceil() * 2.0 + offset) })
        }
        "RAND" | "RANDBETWEEN" => {
            need(if name == "RAND" { 0 } else { 2 }, if name == "RAND" { 0 } else { 2 })?;
            if name == "RAND" {
                V::Num(random(book.now()))
            } else {
                let bottom = n_arg(0, book)?.ceil();
                let top = n_arg(1, book)?.floor();
                if bottom > top {
                    return Err("#NUM!");
                }
                finite(bottom + (random(book.now()) * (top - bottom + 1.0)).floor())?
            }
        }
        "SUMSQ" => {
            need(1, 255)?;
            let mut total = 0.0;
            visit_numbers(args, book, |n| {
                total += n * n;
                Ok(())
            })?;
            finite(total)?
        }
        "QUOTIENT" => {
            need(2, 2)?;
            let (n, d) = (n_arg(0, book)?, n_arg(1, book)?);
            if d == 0.0 {
                return Err("#DIV/0!");
            }
            finite((n / d).trunc())?
        }
        "GCD" | "LCM" => {
            need(1, 255)?;
            let ns = numbers(args, book)?;
            let mut result = if name == "GCD" { 0_u64 } else { 1_u64 };
            for n in ns {
                if !(0.0..9_007_199_254_740_992.0).contains(&n) {
                    return Err("#NUM!");
                }
                let n = n.trunc() as u64;
                result = if name == "GCD" {
                    gcd(result, n)
                } else if result == 0 || n == 0 {
                    0
                } else {
                    result.checked_div(gcd(result, n)).and_then(|x| x.checked_mul(n)).ok_or("#NUM!")?
                };
                if result >= 9_007_199_254_740_992 {
                    return Err("#NUM!");
                }
            }
            V::Num(result as f64)
        }
        "FACT" => {
            need(1, 1)?;
            let n = n_arg(0, book)?;
            if !(0.0..171.0).contains(&n) {
                return Err("#NUM!");
            }
            V::Num((1..=n as u32).fold(1.0, |a, b| a * b as f64))
        }
        "DEGREES" | "RADIANS" | "SIN" | "COS" | "TAN" | "ASIN" | "ACOS" | "ATAN" | "ATAN2" => {
            need(if name == "ATAN2" { 2 } else { 1 }, if name == "ATAN2" { 2 } else { 1 })?;
            let n = n_arg(0, book)?;
            finite(match name {
                "DEGREES" => n.to_degrees(),
                "RADIANS" => n.to_radians(),
                "SIN" => n.sin(),
                "COS" => n.cos(),
                "TAN" => n.tan(),
                "ASIN" => n.asin(),
                "ACOS" => n.acos(),
                "ATAN" => n.atan(),
                _ => {
                    let y = n_arg(1, book)?;
                    if n == 0.0 && y == 0.0 {
                        return Err("#DIV/0!");
                    }
                    y.atan2(n)
                }
            })?
        }
        "EDATE" | "EOMONTH" => {
            need(2, 2)?;
            let start = date_arg(&arg(0, book)?, sys)?;
            let dt = dates::from_serial(start, sys).ok_or("#NUM!")?;
            let months = n_arg(1, book)?.trunc();
            if months.abs() > 120_000.0 {
                return Err("#NUM!");
            }
            let index = dt.year as i64 * 12 + dt.month as i64 - 1 + months as i64;
            let (y, m) = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
            if !(1900..=9999).contains(&y) {
                return Err("#NUM!");
            }
            let last = if y == 1900 && m == 2 && sys == DateSystem::From1900 { 29 } else { month_days(y as i32, m) };
            let day = if name == "EOMONTH" { last } else { dt.day.min(last) };
            let out = dates::to_serial(dates::DateTime::date(y as i32, m, day), sys);
            checked_date(out, sys)?;
            V::Num(out)
        }
        "DAYS" | "DATEDIF" => {
            need(if name == "DAYS" { 2 } else { 3 }, if name == "DAYS" { 2 } else { 3 })?;
            let a = date_arg(&arg(0, book)?, sys)?;
            let b = date_arg(&arg(1, book)?, sys)?;
            if name == "DAYS" {
                V::Num(a - b)
            } else {
                let (a, b) = (a.floor(), b.floor());
                if a > b {
                    return Err("#NUM!");
                }
                let start = dates::from_serial(a, sys).ok_or("#NUM!")?;
                let end = dates::from_serial(b, sys).ok_or("#NUM!")?;
                let months = (end.year - start.year) * 12 + end.month as i32 - start.month as i32 - i32::from(end.day < start.day);
                V::Num(match text(&arg(2, book)?)?.to_ascii_uppercase().as_str() {
                    "Y" => (months / 12) as f64,
                    "M" => months as f64,
                    "D" => b - a,
                    "YM" => months.rem_euclid(12) as f64,
                    "MD" => {
                        if end.day >= start.day {
                            (end.day - start.day) as f64
                        } else {
                            let prev = dates::from_serial(dates::to_serial(dates::DateTime::date(end.year, end.month, 1), sys) - 1.0, sys)
                                .ok_or("#NUM!")?;
                            (prev.day as i32 - start.day as i32 + end.day as i32) as f64
                        }
                    }
                    "YD" => {
                        let year = start.year + i32::from((end.month, end.day) < (start.month, start.day));
                        dates::to_serial(dates::DateTime::date(year, end.month, 1), sys) + end.day as f64 - 1.0 - a
                    }
                    _ => return Err("#NUM!"),
                })
            }
        }
        "NETWORKDAYS" | "WORKDAY" => {
            need(2, 3)?;
            let start = date_arg(&arg(0, book)?, sys)?.floor();
            let mut holidays = HashSet::new();
            if args.len() > 2 {
                for (v, _) in flatten(&args[2..3], book)? {
                    if !matches!(v, V::Empty) {
                        holidays.insert(date_arg(&v, sys)?.floor() as i64);
                    }
                }
            }
            let business = |day: f64| -> Result<bool, &'static str> {
                checked_date(day, sys)?;
                let dt = dates::from_serial(day, sys).ok_or("#NUM!")?;
                Ok(dt.weekday() <= 5 && !holidays.contains(&(day as i64)))
            };
            if name == "NETWORKDAYS" {
                let end = date_arg(&arg(1, book)?, sys)?.floor();
                let (lo, hi) = (start.min(end) as i64, start.max(end) as i64);
                let mut count = 0;
                for day in lo..=hi {
                    if business(day as f64)? {
                        count += 1;
                    }
                }
                V::Num(count as f64 * if end < start { -1.0 } else { 1.0 })
            } else {
                let days = n_arg(1, book)?.trunc();
                if days.abs() > 3_000_000.0 {
                    return Err("#NUM!");
                }
                let mut remaining = days.abs() as u32;
                let mut day = start;
                while remaining > 0 {
                    day += days.signum();
                    if business(day)? {
                        remaining -= 1;
                    }
                }
                V::Num(day)
            }
        }
        "WEEKNUM" => {
            need(1, 2)?;
            let serial = date_arg(&arg(0, book)?, sys)?.floor();
            let dt = dates::from_serial(serial, sys).ok_or("#NUM!")?;
            let kind = optional_num(1, 1.0, book)?;
            let first_weekday = match kind {
                1.0 | 17.0 => 7,
                2.0 | 11.0 | 21.0 => 1,
                12.0 => 2,
                13.0 => 3,
                14.0 => 4,
                15.0 => 5,
                16.0 => 6,
                _ => return Err("#NUM!"),
            };
            if kind == 21.0 {
                // The ISO week belongs to the year of its Thursday.
                let thursday = serial + 4.0 - dt.weekday() as f64;
                let year = dates::from_serial(thursday, sys).ok_or("#NUM!")?.year;
                let jan4 = dates::to_serial(dates::DateTime::date(year, 1, 4), sys);
                let weekday = dates::DateTime::date(year, 1, 4).weekday();
                V::Num(((serial - (jan4 - weekday as f64 + 1.0)) / 7.0).floor() + 1.0)
            } else {
                let jan1 = dates::to_serial(dates::DateTime::date(dt.year, 1, 1), sys);
                let offset = (dates::DateTime::date(dt.year, 1, 1).weekday() as i32 - first_weekday).rem_euclid(7);
                V::Num(((serial - jan1 + offset as f64) / 7.0).floor() + 1.0)
            }
        }
        "DATEVALUE" | "TIMEVALUE" => {
            need(1, 1)?;
            let s = text(&arg(0, book)?)?;
            V::Num(if name == "DATEVALUE" { parse_date_text(&s, sys).ok_or("#VALUE!")? } else { parse_time_text(&s).ok_or("#VALUE!")? })
        }
        "CLEAN" => {
            need(1, 1)?;
            V::Text(text(&arg(0, book)?)?.chars().filter(|&c| c as u32 >= 32).collect::<String>().into())
        }
        "NUMBERVALUE" => {
            need(1, 3)?;
            let s = text(&arg(0, book)?)?;
            let decimal = if args.len() > 1 { text(&arg(1, book)?)? } else { ".".into() };
            let group = if args.len() > 2 { text(&arg(2, book)?)? } else { ",".into() };
            V::Num(number_value(&s, &decimal, &group)?)
        }
        "FIXED" | "DOLLAR" => {
            need(1, if name == "FIXED" { 3 } else { 2 })?;
            let n = n_arg(0, book)?;
            let digits = optional_num(1, 2.0, book)?.trunc();
            if !(-308.0..=127.0).contains(&digits) {
                return Err("#VALUE!");
            }
            let commas = name == "DOLLAR" || args.len() < 3 || !truthy(&arg(2, book)?)?;
            let rounded = round_to(n, digits as i32, Rounding::Half);
            if !rounded.is_finite() {
                return Err("#NUM!");
            }
            let magnitude = if name == "DOLLAR" { rounded.abs() } else { rounded };
            let mut out = format!("{:.*}", digits.max(0.0) as usize, magnitude);
            if commas {
                out = group_number(&out);
            }
            if name == "DOLLAR" {
                out = if rounded < 0.0 { format!("(${out})") } else { format!("${out}") };
            }
            V::Text(out.into())
        }
        "TEXTBEFORE" | "TEXTAFTER" => {
            need(2, 6)?;
            let s = text(&arg(0, book)?)?;
            let delimiter = text(&arg(1, book)?)?;
            let instance = optional_num(2, 1.0, book)?.trunc();
            let mode = optional_num(3, 0.0, book)?;
            let match_end = optional_num(4, 0.0, book)?;
            if instance == 0.0 || ![0.0, 1.0].contains(&mode) || ![0.0, 1.0].contains(&match_end) {
                return Err("#VALUE!");
            }
            if s.is_empty() {
                return Ok(V::Text(Arc::from("")));
            }
            if instance.abs() > s.chars().count() as f64 {
                return Err("#VALUE!");
            }
            if delimiter.is_empty() {
                return Ok(V::Text(if (name == "TEXTAFTER") == (instance > 0.0) { s.into() } else { Arc::from("") }));
            }
            let hits = delimiter_hits(&s, &delimiter, mode != 0.0, instance < 0.0);
            let hit = hits.get(instance.abs() as usize - 1).copied().or_else(|| {
                if match_end != 0.0 && instance.abs() as usize == hits.len() + 1 {
                    Some(if instance > 0.0 { (s.len(), s.len()) } else { (0, 0) })
                } else {
                    None
                }
            });
            match hit {
                Some((a, b)) => V::Text(if name == "TEXTBEFORE" { s[..a].into() } else { s[b..].into() }),
                None if args.get(5).is_some_and(|a| !matches!(a, Expr::Missing)) => arg(5, book)?,
                None => return Err("#N/A"),
            }
        }
        // ---- maths ----
        "SUM" => {
            let mut total = 0.0;
            visit_numbers(args, book, |n| {
                total += n;
                Ok(())
            })?;
            V::Num(total)
        }
        "PRODUCT" => {
            let mut total = 1.0;
            visit_numbers(args, book, |n| {
                total *= n;
                Ok(())
            })?;
            V::Num(total)
        }
        "AVERAGE" => {
            let mut sum = 0.0;
            let mut count = 0usize;
            visit_numbers(args, book, |n| {
                sum += n;
                count += 1;
                Ok(())
            })?;
            if count == 0 {
                return Err("#DIV/0!");
            }
            V::Num(sum / count as f64)
        }
        "MIN" => {
            let mut best: Option<f64> = None;
            visit_numbers(args, book, |n| {
                best = Some(match best {
                    Some(b) => b.min(n),
                    None => n,
                });
                Ok(())
            })?;
            V::Num(best.unwrap_or(0.0))
        }
        "MAX" => {
            let mut best: Option<f64> = None;
            visit_numbers(args, book, |n| {
                best = Some(match best {
                    Some(b) => b.max(n),
                    None => n,
                });
                Ok(())
            })?;
            V::Num(best.unwrap_or(0.0))
        }
        "COUNT" => {
            let mut count = 0u64;
            for a in args {
                if let Some(r) = single_ref(a, book).as_deref() {
                    if r.end.is_some() {
                        stream_range_values(book, r, |_, _, v| {
                            if matches!(v, V::Num(_)) {
                                count += 1;
                            }
                            Ok(())
                        })?;
                        continue;
                    }
                }
                match eval_inner(a, book)? {
                    V::Range(rows) => {
                        for v in rows.into_iter().flatten() {
                            if matches!(v, V::Num(_)) {
                                count += 1;
                            }
                        }
                    }
                    v => {
                        let in_range = is_reference(a, book, 0);
                        if matches!(v, V::Num(_)) || (!in_range && !matches!(v, V::Empty) && num(&v).is_ok()) {
                            count += 1;
                        }
                    }
                }
            }
            V::Num(count as f64)
        }
        "COUNTA" => {
            let mut count = 0u64;
            for a in args {
                if let Some(r) = single_ref(a, book).as_deref() {
                    if r.end.is_some() {
                        stream_range_values(book, r, |_, _, v| {
                            if !matches!(v, V::Empty) {
                                count += 1;
                            }
                            Ok(())
                        })?;
                        continue;
                    }
                }
                match eval_inner(a, book)? {
                    V::Range(rows) => count += rows.into_iter().flatten().filter(|v| !matches!(v, V::Empty)).count() as u64,
                    v if !matches!(v, V::Empty) => count += 1,
                    _ => {}
                }
            }
            V::Num(count as f64)
        }
        "COUNTBLANK" => {
            let mut count = 0u64;
            for a in args {
                if let Some(r) = single_ref(a, book).as_deref() {
                    if r.end.is_some() {
                        // A whole column has a sheet's height of cells, not only its used rows.
                        external(r, book)?;
                        let (sheet, r0, r1, c0, c1) = full_bounds(r);
                        let total = (r1 - r0 + 1) as u64 * (c1 - c0 + 1) as u64;
                        let mut non_blank = 0u64;
                        if let Some(res) = book.visit_range(sheet, r0, r1, c0, c1, &mut |_, _, v| {
                            if !(matches!(v, V::Empty) || matches!(v, V::Text(t) if t.is_empty())) {
                                non_blank += 1;
                            }
                            Ok(())
                        }) {
                            res?;
                            count += total - non_blank;
                            continue;
                        }
                    }
                }
                match eval_inner(a, book)? {
                    V::Range(rows) => {
                        count +=
                            rows.into_iter().flatten().filter(|v| matches!(v, V::Empty) || matches!(v, V::Text(t) if t.is_empty())).count()
                                as u64
                    }
                    V::Empty => count += 1,
                    V::Text(t) if t.is_empty() => count += 1,
                    _ => {}
                }
            }
            V::Num(count as f64)
        }
        "ABS" => V::Num(n_arg(0, book)?.abs()),
        "INT" => V::Num(n_arg(0, book)?.floor()),
        "SIGN" => V::Num(n_arg(0, book)?.signum()),
        "SQRT" => {
            let n = n_arg(0, book)?;
            if n < 0.0 {
                return Err("#NUM!");
            }
            V::Num(n.sqrt())
        }
        "POWER" => binary(Op::Pow, &arg(0, book)?, &arg(1, book)?)?,
        "MOD" => {
            let (n, d) = (n_arg(0, book)?, n_arg(1, book)?);
            if d == 0.0 {
                return Err("#DIV/0!");
            }
            // The result has the divisor's sign, as in Excel.
            V::Num(n - d * (n / d).floor())
        }
        "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
            need(1, 2)?;
            let (n, d) = (n_arg(0, book)?, n_arg(1, book)? as i32);
            let how = match name {
                "ROUNDUP" => Rounding::Up,
                "ROUNDDOWN" => Rounding::Down,
                _ => Rounding::Half,
            };
            finite(round_to(n, d, how))?
        }
        "PI" => V::Num(std::f64::consts::PI),
        "LN" | "LOG10" | "EXP" => {
            let n = n_arg(0, book)?;
            finite(match name {
                "EXP" => n.exp(),
                _ if n <= 0.0 => return Err("#NUM!"),
                "LN" => n.ln(),
                _ => n.log10(),
            })?
        }
        "SUMPRODUCT" => {
            // Its arguments work on whole arrays, even in a plain formula.
            let outer = std::mem::replace(&mut book.array, true);
            let grids: Result<Vec<Vec<Vec<V>>>, _> = args.iter().map(|a| grid(a, book)).collect();
            book.array = outer;
            let grids = grids?;
            // An error in the values is the answer before arrays of different sizes are.
            for v in grids.iter().flatten().flatten() {
                if let V::Err(e) = v {
                    return Err(e);
                }
            }
            let shape = grids.first().map(|g| (g.len(), g.first().map_or(0, Vec::len))).unwrap_or((0, 0));
            if grids.iter().any(|g| g.len() != shape.0 || g.iter().any(|r| r.len() != shape.1)) {
                return Err("#VALUE!");
            }
            let mut total = 0.0;
            for r in 0..shape.0 {
                for c in 0..shape.1 {
                    total += grids.iter().map(|g| if let V::Num(n) = g[r][c] { n } else { 0.0 }).product::<f64>();
                }
            }
            V::Num(total)
        }
        "SUMIF" | "COUNTIF" | "AVERAGEIF" => {
            let first = args.first().ok_or("#VALUE!")?;
            let criterion = CompiledCriterion::parse(&arg(1, book)?);
            let sum_arg = (args.len() > 2 && name != "COUNTIF").then(|| &args[2]);
            let sum_range = sum_arg.and_then(|a| single_ref(a, book));
            if let Some(r) = single_ref(first, book).as_deref() {
                if r.end.is_some() {
                    if let Some(eq_key) = criterion.plain_eq_key() {
                        let sum_bounds = match sum_range.as_deref() {
                            None if sum_arg.is_none() => Some(None),
                            Some(vr) if vr.end.is_some() => Some(Some(ref_bounds(vr, book)?)),
                            _ => None,
                        };
                        if let Some(sb) = sum_bounds {
                            let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
                            if let Some(res) = book.eq_aggregate(sheet, r0, r1, c0, c1, sb, eq_key) {
                                let (count, sum, num_count) = res?;
                                return Ok(match name {
                                    "COUNTIF" => V::Num(count as f64),
                                    "SUMIF" => V::Num(sum),
                                    _ if num_count == 0 => return Err("#DIV/0!"),
                                    _ => V::Num(sum / num_count as f64),
                                });
                            }
                        }
                    }
                    if let Some(vr) = sum_range.as_deref() {
                        if vr.end.is_some() && !criterion.matches(&V::Empty) {
                            let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
                            let (vs, vr0, vr1, vc0, vc1) = ref_bounds(vr, book)?;
                            let mut hits = Vec::new();
                            if let Some(res) = book.visit_range(sheet, r0, r1, c0, c1, &mut |row, col, v| {
                                if criterion.matches(&v) {
                                    let (tr, tc) = (vr0 + (row - r0), vc0 + (col - c0));
                                    if tr <= vr1 && tc <= vc1 {
                                        hits.push((tr, tc));
                                    }
                                }
                                Ok(())
                            }) {
                                res?;
                                let mut sum = 0.0;
                                let mut num_count = 0usize;
                                for (tr, tc) in hits {
                                    if let V::Num(n) = book.cell(vs, tr, tc) {
                                        sum += n;
                                        num_count += 1;
                                    }
                                }
                                return Ok(match name {
                                    "SUMIF" => V::Num(sum),
                                    _ if num_count == 0 => return Err("#DIV/0!"),
                                    _ => V::Num(sum / num_count as f64),
                                });
                            }
                        }
                    } else if sum_arg.is_none() {
                        let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
                        let empty_matches = criterion.matches(&V::Empty);
                        let mut count = 0u64;
                        let mut sum = 0.0;
                        let mut num_count = 0usize;
                        if let Some(res) = book.visit_range(sheet, r0, r1, c0, c1, &mut |_, _, v| {
                            if criterion.matches(&v) {
                                count += 1;
                                if let V::Num(n) = v {
                                    sum += n;
                                    num_count += 1;
                                }
                            }
                            Ok(())
                        }) {
                            let visited = res?;
                            if empty_matches {
                                let total = (r1 - r0 + 1) as u64 * (c1 - c0 + 1) as u64;
                                count += total.saturating_sub(visited);
                            }
                            return Ok(match name {
                                "COUNTIF" => V::Num(count as f64),
                                "SUMIF" => V::Num(sum),
                                _ if num_count == 0 => return Err("#DIV/0!"),
                                _ => V::Num(sum / num_count as f64),
                            });
                        }
                    }
                }
            }
            let range = grid(first, book)?;
            let (sum_ref, values) = match (sum_arg, sum_range.as_deref()) {
                (_, Some(sr)) if sr.end.is_some() => (Some(ref_bounds(sr, book)?), None),
                (Some(sa), _) => (None, Some(grid(sa, book)?)),
                _ => (None, None),
            };
            let mut count = 0usize;
            let mut sum = 0.0;
            let mut num_count = 0usize;
            for (r, row) in range.iter().enumerate() {
                for (c, v) in row.iter().enumerate() {
                    if criterion.matches(v) {
                        count += 1;
                        if name != "COUNTIF" {
                            let val = if let Some((ss, sr0, sr1, sc0, sc1)) = sum_ref {
                                let tr = sr0.saturating_add(r as u32);
                                let tc = sc0.saturating_add(c as u32);
                                if tr <= sr1 && tc <= sc1 {
                                    Some(book.cell(ss, tr, tc))
                                } else {
                                    None
                                }
                            } else if let Some(ref g) = values {
                                g.get(r).and_then(|x| x.get(c)).cloned()
                            } else {
                                Some(v.clone())
                            };
                            if let Some(V::Num(n)) = val {
                                sum += n;
                                num_count += 1;
                            }
                        }
                    }
                }
            }
            match name {
                "COUNTIF" => V::Num(count as f64),
                "SUMIF" => V::Num(sum),
                _ if num_count == 0 => return Err("#DIV/0!"),
                _ => V::Num(sum / num_count as f64),
            }
        }
        // ---- logic ----
        "IF" => {
            need(1, 3)?;
            if truthy(&arg(0, book)?)? {
                if args.len() > 1 {
                    arg(1, book)?
                } else {
                    V::Bool(true)
                }
            } else if args.len() > 2 {
                arg(2, book)?
            } else {
                V::Bool(false)
            }
        }
        "IFERROR" => match arg(0, book) {
            Ok(V::Err(_)) | Err(_) => arg(1, book)?,
            Ok(v) => v,
        },
        "IFNA" => match arg(0, book) {
            Ok(V::Err("#N/A")) | Err("#N/A") => arg(1, book)?,
            Ok(v) => v,
            Err(e) => return Err(e),
        },
        "AND" | "OR" | "XOR" => {
            let vals: Vec<bool> = flatten(args, book)?
                .iter()
                .filter(|(v, in_range)| !(*in_range && matches!(v, V::Text(_) | V::Empty)))
                .map(|(v, _)| truthy(v))
                .collect::<Result<_, _>>()?;
            if vals.is_empty() {
                return Err("#VALUE!");
            }
            V::Bool(match name {
                "AND" => vals.iter().all(|b| *b),
                "OR" => vals.iter().any(|b| *b),
                _ => vals.iter().filter(|b| **b).count() % 2 == 1,
            })
        }
        "NOT" => V::Bool(!truthy(&arg(0, book)?)?),
        "TRUE" => V::Bool(true),
        "FALSE" => V::Bool(false),
        "ISBLANK" => V::Bool(matches!(arg(0, book), Ok(V::Empty))),
        "ISNUMBER" => V::Bool(matches!(arg(0, book), Ok(V::Num(_)))),
        "ISTEXT" => V::Bool(matches!(arg(0, book), Ok(V::Text(_)))),
        "ISNONTEXT" => V::Bool(!matches!(arg(0, book), Ok(V::Text(_)))),
        "ISLOGICAL" => V::Bool(matches!(arg(0, book), Ok(V::Bool(_)))),
        "ISERR" => V::Bool(matches!(arg(0, book), Ok(V::Err(e)) | Err(e) if e != "#N/A")),
        "ISERROR" => V::Bool(matches!(arg(0, book), Ok(V::Err(_)) | Err(_))),
        "ISNA" => V::Bool(matches!(arg(0, book), Ok(V::Err("#N/A")) | Err("#N/A"))),
        "NA" => return Err("#N/A"),
        // ---- text ----
        "CONCATENATE" | "CONCAT" => {
            let mut s = String::new();
            for (v, _) in flatten(args, book)? {
                s.push_str(&text(&v)?);
            }
            V::Text(s.into())
        }
        "TEXTJOIN" => {
            let sep = text(&arg(0, book)?)?;
            let skip_empty = truthy(&arg(1, book)?)?;
            let parts: Vec<String> = flatten(&args[2.min(args.len())..], book)?.iter().map(|(v, _)| text(v)).collect::<Result<_, _>>()?;
            V::Text(parts.into_iter().filter(|p| !(skip_empty && p.is_empty())).collect::<Vec<_>>().join(&sep).into())
        }
        "LEN" => V::Num(text(&arg(0, book)?)?.chars().count() as f64),
        "UPPER" => V::Text(text(&arg(0, book)?)?.to_uppercase().into()),
        "LOWER" => V::Text(text(&arg(0, book)?)?.to_lowercase().into()),
        "PROPER" => {
            let s = text(&arg(0, book)?)?;
            let mut out = String::new();
            let mut start = true;
            for c in s.chars() {
                out.extend(if start { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() });
                start = !c.is_alphabetic();
            }
            V::Text(out.into())
        }
        // Excel's TRIM also squeezes runs of spaces inside.
        "TRIM" => V::Text(text(&arg(0, book)?)?.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").into()),
        "LEFT" | "RIGHT" => {
            let s: Vec<char> = text(&arg(0, book)?)?.chars().collect();
            let n = if args.len() > 1 { n_arg(1, book)? } else { 1.0 };
            if n < 0.0 {
                return Err("#VALUE!");
            }
            let n = (n as usize).min(s.len());
            V::Text(if name == "LEFT" {
                s[..n].iter().collect::<String>().into()
            } else {
                s[s.len() - n..].iter().collect::<String>().into()
            })
        }
        "MID" => {
            let s: Vec<char> = text(&arg(0, book)?)?.chars().collect();
            let (start, len) = (n_arg(1, book)?, n_arg(2, book)?);
            if start < 1.0 || len < 0.0 {
                return Err("#VALUE!");
            }
            let from = (start as usize - 1).min(s.len());
            V::Text(s[from..from.saturating_add(len as usize).min(s.len())].iter().collect::<String>().into())
        }
        "FIND" | "SEARCH" => {
            let (needle, hay) = (text(&arg(0, book)?)?, text(&arg(1, book)?)?);
            let start = if args.len() > 2 { n_arg(2, book)? as usize } else { 1 };
            let chars: Vec<char> = hay.chars().collect();
            if start < 1 || start > chars.len() + 1 {
                return Err("#VALUE!");
            }
            let rest: String = chars[start - 1..].iter().collect();
            let at = if name == "FIND" {
                rest.find(&needle).map(|b| rest[..b].chars().count())
            } else {
                let pattern = format!("{}*", needle.to_lowercase());
                (0..=rest.chars().count()).find(|&i| wildcard(&pattern, &rest.chars().skip(i).collect::<String>().to_lowercase()))
            };
            V::Num((at.ok_or("#VALUE!")? + start) as f64)
        }
        "SUBSTITUTE" => {
            let (s, old, new) = (text(&arg(0, book)?)?, text(&arg(1, book)?)?, text(&arg(2, book)?)?);
            if old.is_empty() {
                V::Text(s.into())
            } else if args.len() > 3 {
                let nth = n_arg(3, book)? as usize;
                match s.match_indices(&old).nth(nth.saturating_sub(1)) {
                    Some((i, _)) => V::Text(format!("{}{}{}", &s[..i], new, &s[i + old.len()..]).into()),
                    None => V::Text(s.into()),
                }
            } else {
                V::Text(s.replace(&old, &new).into())
            }
        }
        "REPT" => {
            let (s, n) = (text(&arg(0, book)?)?, n_arg(1, book)?.max(0.0) as usize);
            // Excel's limit on a cell's text.
            if s.chars().count().saturating_mul(n) > 32_767 {
                return Err("#VALUE!");
            }
            V::Text(s.repeat(n).into())
        }
        "VALUE" => V::Num(num(&V::Text(text(&arg(0, book)?)?.into()))?),
        "TEXT" => {
            let v = arg(0, book)?;
            let code = text(&arg(1, book)?)?;
            let value = match &v {
                V::Text(t) => t.trim().parse::<f64>().map(Value::Number).unwrap_or_else(|_| Value::Text(Arc::clone(t))),
                other => other.to_value(),
            };
            V::Text(crate::numfmt::format(&value, &code, sys).text.into())
        }
        "CHAR" => V::Text(
            char::from_u32(n_arg(0, book)? as u32).filter(|c| (1..=255).contains(&(*c as u32))).ok_or("#VALUE!")?.to_string().into(),
        ),
        "CODE" => V::Num(text(&arg(0, book)?)?.chars().next().ok_or("#VALUE!")? as u32 as f64),
        "EXACT" => V::Bool(text(&arg(0, book)?)? == text(&arg(1, book)?)?),
        // ---- lookup ----
        "VLOOKUP" | "HLOOKUP" => {
            need(3, 4)?;
            let key = arg(0, book)?;
            let horizontal = name == "HLOOKUP";
            // A blank to look for matches nothing, not the first blank cell.
            if matches!(key, V::Empty) && args.get(3).is_some_and(|a| !matches!(a, Expr::Missing)) && !truthy(&arg(3, book)?)? {
                return Err("#N/A");
            }
            if let Some(r) = single_ref(&args[1], book).as_deref() {
                if r.end.is_some() {
                    let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
                    let index = n_arg(2, book)? as usize;
                    let approximate = args.len() < 4 || truthy(&arg(3, book)?)?;
                    let width = if horizontal { (r1 - r0 + 1) as usize } else { (c1 - c0 + 1) as usize };
                    if index < 1 || index > width {
                        return Err(if index < 1 { "#VALUE!" } else { "#REF!" });
                    }
                    if !approximate {
                        if let Some(res) = book.exact_lookup(sheet, r0, r1, c0, c1, horizontal, &key, true, false) {
                            let offset = res?.ok_or("#N/A")? as u32;
                            return Ok(if horizontal {
                                book.cell(sheet, r0 + index as u32 - 1, c0 + offset)
                            } else {
                                book.cell(sheet, r0 + offset, c0 + index as u32 - 1)
                            });
                        }
                    }
                    let keys: Vec<V> = if horizontal {
                        (c0..=c1).map(|c| book.cell(sheet, r0, c)).collect()
                    } else {
                        (r0..=r1).map(|row| book.cell(sheet, row, c0)).collect()
                    };
                    let pos = lookup(&key, &keys, if approximate { 1 } else { 0 })? as u32;
                    return Ok(if horizontal {
                        book.cell(sheet, r0 + index as u32 - 1, c0 + pos)
                    } else {
                        book.cell(sheet, r0 + pos, c0 + index as u32 - 1)
                    });
                }
            }
            let mut table = grid(&args[1], book)?;
            if horizontal {
                table = transpose(table);
            }
            let index = n_arg(2, book)? as usize;
            let approximate = args.len() < 4 || truthy(&arg(3, book)?)?;
            if index < 1 || table.first().is_none_or(|r| index > r.len()) {
                return Err(if index < 1 { "#VALUE!" } else { "#REF!" });
            }
            let column: Vec<V> = table.iter().map(|r| r[0].clone()).collect();
            let row = lookup(&key, &column, if approximate { 1 } else { 0 })?;
            table[row][index - 1].clone()
        }
        "MATCH" => {
            let key = arg(0, book)?;
            let kind = if args.len() > 2 { n_arg(2, book)? as i32 } else { 1 };
            // A blank to look for matches nothing, not the first blank cell, as in Excel (the PBO
            // budget model's DataQ!KE98, MATCH(KE$2,$1:$1,0) of a blank KE2, is #N/A).
            if kind == 0 && matches!(key, V::Empty) {
                return Err("#N/A");
            }
            let r_expr = args.get(1).ok_or("#N/A")?;
            if let Some(r) = single_ref(r_expr, book).as_deref() {
                if r.end.is_some() {
                    let (sheet, r0, r1, c0, c1) = ref_bounds(r, book)?;
                    let horizontal = r0 == r1 && c1 > c0;
                    if kind == 0 {
                        if let Some(res) = book.exact_lookup(sheet, r0, r1, c0, c1, horizontal, &key, true, false) {
                            let offset = res?.ok_or("#N/A")?;
                            return Ok(V::Num((offset + 1) as f64));
                        }
                    }
                    let list: Vec<V> = if horizontal {
                        (c0..=c1).map(|c| book.cell(sheet, r0, c)).collect()
                    } else {
                        (r0..=r1).map(|row| book.cell(sheet, row, c0)).collect()
                    };
                    return Ok(V::Num((lookup(&key, &list, kind)? + 1) as f64));
                }
            }
            let g = grid(r_expr, book)?;
            let list: Vec<V> = if g.len() == 1 {
                g.into_iter().next().unwrap()
            } else {
                g.into_iter().map(|r| r.into_iter().next().unwrap_or(V::Empty)).collect()
            };
            V::Num((lookup(&key, &list, kind)? + 1) as f64)
        }
        "INDEX" => {
            let first = args.first().ok_or("#VALUE!")?;
            if is_reference(first, book, 0) {
                return one_or_range(call_reference(name, args, book)?, book);
            }
            if !(2..=4).contains(&args.len()) {
                return Err("#VALUE!");
            }
            let g = grid(first, book)?;
            let pick = |i: usize, book: &mut Context<'_>| -> Result<Option<f64>, &'static str> {
                match args.get(i) {
                    None | Some(Expr::Missing) => Ok(None),
                    Some(_) => Ok(Some(n_arg(i, book)?)),
                }
            };
            let (rows, cols) = (g.len() as u32, g.first().map_or(0, Vec::len) as u32);
            let (ri, ci) = index_position(rows, cols, pick(1, book)?, pick(2, book)?, args.len())?;
            let rows_taken: Vec<&Vec<V>> = if ri == 0 { g.iter().collect() } else { vec![&g[ri as usize - 1]] };
            let picked: Vec<Vec<V>> =
                rows_taken.into_iter().map(|row| if ci == 0 { row.clone() } else { vec![row[ci as usize - 1].clone()] }).collect();
            match picked.as_slice() {
                [row] if row.len() == 1 => row[0].clone(),
                _ => V::Range(picked),
            }
        }
        "CHOOSE" => {
            let i = n_arg(0, book)? as usize;
            if i < 1 || i >= args.len() {
                return Err("#VALUE!");
            }
            arg(i, book)?
        }
        "ROWS" | "COLUMNS" => {
            let first = args.first().ok_or("#VALUE!")?;
            if is_reference(first, book, 0) {
                if let [r] = references(first, book)?.as_slice() {
                    let (_, r0, r1, c0, c1) = full_bounds(r);
                    return Ok(V::Num(if name == "ROWS" { r1 - r0 + 1 } else { c1 - c0 + 1 } as f64));
                }
            }
            let g = grid(first, book)?;
            V::Num(if name == "ROWS" { g.len() } else { g.first().map_or(0, Vec::len) } as f64)
        }
        // ---- dates ----
        "DATE" => finite(dates::date(n_arg(0, book)? as i64, n_arg(1, book)? as i64, n_arg(2, book)? as i64, sys))?,
        "YEAR" | "MONTH" | "DAY" | "WEEKDAY" | "HOUR" | "MINUTE" | "SECOND" => {
            let dt = dates::from_serial(n_arg(0, book)?, sys).ok_or("#NUM!")?;
            V::Num(match name {
                "YEAR" => dt.year as f64,
                "MONTH" => dt.month as f64,
                "DAY" => dt.day as f64,
                // Sunday is 1, as WEEKDAY's default has it.
                "WEEKDAY" => (dt.weekday() % 7 + 1) as f64,
                "HOUR" => dt.hour as f64,
                "MINUTE" => dt.minute as f64,
                _ => dt.second as f64,
            })
        }
        "TIME" => V::Num((n_arg(0, book)? * 3600.0 + n_arg(1, book)? * 60.0 + n_arg(2, book)?).rem_euclid(86_400.0) / 86_400.0),
        // ---- references ----
        "OFFSET" | "INDIRECT" | "ANCHORARRAY" => return one_or_range(call_reference(name, args, book)?, book),
        "ROW" | "COLUMN" => {
            need(0, 1)?;
            let rows = name == "ROW";
            let Some(first) = args.first().filter(|a| !matches!(a, Expr::Missing)) else {
                let (row, col) = book.here().ok_or("#VALUE!")?;
                return Ok(V::Num(f64::from(if rows { row } else { col }) + 1.0));
            };
            if !is_reference(first, book, 0) {
                return Err("#VALUE!");
            }
            let [r] = references(first, book)?.try_into().map_err(|_| "#VALUE!")?;
            let (_, r0, r1, c0, c1) = full_bounds(&r);
            let (from, to) = if rows { (r0, r1) } else { (c0, c1) };
            // An array formula gets every row (or column) number of a range.
            if book.array && to > from && to - from < 1_000_000 {
                let numbers = (from..=to).map(|n| V::Num(f64::from(n) + 1.0));
                return Ok(V::Range(if rows { numbers.map(|v| vec![v]).collect() } else { vec![numbers.collect()] }));
            }
            V::Num(f64::from(from) + 1.0)
        }
        "TRANSPOSE" => {
            need(1, 1)?;
            V::Range(transpose(grid(&args[0], book)?))
        }
        "SORT" => {
            need(1, 4)?;
            let g = grid(&args[0], book)?;
            let index = optional_num(1, 1.0, book)?.trunc();
            let order = optional_num(2, 1.0, book)?.trunc();
            let by_col = match args.get(3) {
                None | Some(Expr::Missing) => false,
                Some(_) => truthy(&arg(3, book)?)?,
            };
            if !(order == 1.0 || order == -1.0) || index < 1.0 {
                return Err("#VALUE!");
            }
            let mut lines = if by_col { transpose(g) } else { g };
            let key = index as usize - 1;
            if lines.first().is_some_and(|l| key >= l.len()) {
                return Err("#VALUE!");
            }
            lines.sort_by(|a, b| {
                let o = sort_order(&a[key], &b[key]);
                if order < 0.0 {
                    o.reverse()
                } else {
                    o
                }
            });
            V::Range(if by_col { transpose(lines) } else { lines })
        }
        // ---- finance ----
        "NPV" => {
            if args.len() < 2 {
                return Err("#VALUE!");
            }
            let rate = n_arg(0, book)?;
            V::Num(crate::finance::npv(rate, &numbers(&args[1..], book)?)?)
        }
        "IRR" => {
            need(1, 2)?;
            let guess = match args.get(1) {
                None | Some(Expr::Missing) => None,
                Some(_) => Some(n_arg(1, book)?),
            };
            V::Num(crate::finance::irr(&numbers(&args[..1], book)?, guess)?)
        }
        "XNPV" | "XIRR" => {
            need(if name == "XNPV" { 3 } else { 2 }, 3)?;
            let at = usize::from(name == "XNPV");
            let as_numbers = |g: Vec<Vec<V>>| -> Result<Vec<f64>, &'static str> {
                g.into_iter()
                    .flatten()
                    .map(|v| if let V::Num(n) = v { Ok(n) } else { Err(if let V::Err(e) = v { e } else { "#VALUE!" }) })
                    .collect()
            };
            let values = as_numbers(grid(&args[at], book)?)?;
            let dates = as_numbers(grid(&args[at + 1], book)?)?;
            V::Num(if name == "XNPV" {
                crate::finance::xnpv(n_arg(0, book)?, &values, &dates)?
            } else {
                let guess = match args.get(2) {
                    None | Some(Expr::Missing) => None,
                    Some(_) => Some(n_arg(2, book)?),
                };
                crate::finance::xirr(&values, &dates, guess)?
            })
        }
        "PMT" | "PV" | "FV" | "NPER" => {
            need(3, 5)?;
            let (a, b, c) = (n_arg(0, book)?, n_arg(1, book)?, n_arg(2, book)?);
            let (d, typ) = (optional_num(3, 0.0, book)?, optional_num(4, 0.0, book)?);
            V::Num(match name {
                "PMT" => crate::finance::pmt(a, b, c, d, typ)?,
                "PV" => crate::finance::pv(a, b, c, d, typ)?,
                "FV" => crate::finance::fv(a, b, c, d, typ)?,
                _ => crate::finance::nper(a, b, c, d, typ)?,
            })
        }
        "RATE" => {
            need(3, 6)?;
            let guess = match args.get(5) {
                None | Some(Expr::Missing) => None,
                Some(_) => Some(n_arg(5, book)?),
            };
            let (nper, pmt, pv) = (n_arg(0, book)?, n_arg(1, book)?, n_arg(2, book)?);
            V::Num(crate::finance::rate(nper, pmt, pv, optional_num(3, 0.0, book)?, optional_num(4, 0.0, book)?, guess)?)
        }
        "IPMT" | "PPMT" => {
            need(4, 6)?;
            let (rate, per, nper, pv) = (n_arg(0, book)?, n_arg(1, book)?, n_arg(2, book)?, n_arg(3, book)?);
            let (fv, typ) = (optional_num(4, 0.0, book)?, optional_num(5, 0.0, book)?);
            V::Num(if name == "IPMT" {
                crate::finance::ipmt(rate, per, nper, pv, fv, typ)?
            } else {
                crate::finance::ppmt(rate, per, nper, pv, fv, typ)?
            })
        }
        // ---- statistics ----
        "PERCENTILE" | "PERCENTILE.INC" | "PERCENTILE.EXC" | "QUARTILE" | "QUARTILE.INC" | "QUARTILE.EXC" => {
            need(2, 2)?;
            let values = numbers(&args[..1], book)?;
            let k = n_arg(1, book)?;
            V::Num(match name {
                "PERCENTILE" | "PERCENTILE.INC" => crate::stats::percentile_inc(&values, k)?,
                "PERCENTILE.EXC" => crate::stats::percentile_exc(&values, k)?,
                "QUARTILE" | "QUARTILE.INC" => crate::stats::quartile_inc(&values, k)?,
                _ => crate::stats::quartile_exc(&values, k)?,
            })
        }
        "GEOMEAN" => V::Num(crate::stats::geomean(&numbers(args, book)?)?),
        "SLOPE" | "INTERCEPT" => {
            need(2, 2)?;
            let (ys, xs) = paired(&args[0], &args[1], book)?;
            V::Num(if name == "SLOPE" { crate::stats::slope(&ys, &xs)? } else { crate::stats::intercept(&ys, &xs)? })
        }
        "FORECAST" | "FORECAST.LINEAR" => {
            need(3, 3)?;
            let x = n_arg(0, book)?;
            let (ys, xs) = paired(&args[1], &args[2], book)?;
            V::Num(crate::stats::forecast_linear(x, &ys, &xs)?)
        }
        "TREND" => {
            need(1, 4)?;
            let numeric = |g: Vec<Vec<V>>| -> Result<Vec<f64>, &'static str> { g.into_iter().flatten().map(|v| num_strict(&v)).collect() };
            let shape_of = |g: &Vec<Vec<V>>| (g.len(), g.first().map_or(0, Vec::len));
            let y_grid = grid(&args[0], book).map_err(|_| "#VALUE!")?;
            // Fitted values come out in the shape of the new x values, else the known x values,
            // else the known y values.
            let mut shape = Some(shape_of(&y_grid));
            let ys = numeric(y_grid)?;
            let xs = match args.get(1) {
                None | Some(Expr::Missing) => Vec::new(),
                Some(a) => {
                    let g = grid(a, book).map_err(|_| "#VALUE!")?;
                    shape = Some(shape_of(&g));
                    numeric(g)?
                }
            };
            let new_grid = match args.get(2) {
                None | Some(Expr::Missing) => Vec::new(),
                Some(a) => {
                    let g = grid(a, book).map_err(|_| "#VALUE!")?;
                    shape = Some(shape_of(&g));
                    numeric(g)?
                }
            };
            let konst = match args.get(3) {
                None | Some(Expr::Missing) => true,
                Some(_) => truthy(&arg(3, book)?)?,
            };
            let out = crate::stats::trend(&ys, &xs, &new_grid, konst)?;
            let (rows, cols) = shape.unwrap_or((out.len(), 1));
            match out.as_slice() {
                [one] => V::Num(*one),
                _ => V::Range(out.chunks(cols.max(1)).take(rows).map(|c| c.iter().map(|&n| V::Num(n)).collect()).collect()),
            }
        }
        "YEARFRAC" => {
            need(2, 3)?;
            let start = date_arg(&arg(0, book)?, sys)?;
            let end = date_arg(&arg(1, book)?, sys)?;
            let basis = optional_num(2, 0.0, book)?.trunc();
            V::Num(crate::stats::yearfrac(start, end, basis as i32)?)
        }
        "NOW" => V::Num(book.now().ok_or("#N/A")?),
        "TODAY" => V::Num(book.now().ok_or("#N/A")?.floor()),
        _ => {
            book.unsupported();
            return Err("#NAME?");
        }
    })
}

/// The value of a function's reference result: a single cell's value, or a range's.
fn one_or_range(refs: Vec<Reference>, book: &mut Context<'_>) -> R {
    if let [r] = refs.as_slice() {
        if r.end.is_none() {
            return reference(r, book);
        }
    }
    range_values(refs, book)
}

/// SORT's order of values: numbers (and blanks), then text, then logical values, then errors.
fn sort_order(a: &V, b: &V) -> std::cmp::Ordering {
    let rank = |v: &V| match v {
        V::Num(_) | V::Empty => 0,
        V::Text(_) => 1,
        V::Bool(_) => 2,
        _ => 3,
    };
    rank(a).cmp(&rank(b)).then_with(|| compare(a, b).unwrap_or(std::cmp::Ordering::Equal))
}

/// A value that must be a number, as TREND's ranges need: anything else, an error included,
/// is #VALUE!.
fn num_strict(v: &V) -> Result<f64, &'static str> {
    match v {
        V::Num(n) => Ok(*n),
        _ => Err("#VALUE!"),
    }
}

/// The pairs of numbers two ranges of the same size hold where both are numbers, as SLOPE,
/// INTERCEPT and FORECAST take them: (y, x). #N/A when the sizes differ.
fn paired(ys: &Expr, xs: &Expr, book: &mut Context<'_>) -> Result<(Vec<f64>, Vec<f64>), &'static str> {
    let ys: Vec<V> = grid(ys, book)?.into_iter().flatten().collect();
    let xs: Vec<V> = grid(xs, book)?.into_iter().flatten().collect();
    if ys.len() != xs.len() {
        return Err("#N/A");
    }
    let mut out = (Vec::new(), Vec::new());
    for (y, x) in ys.iter().zip(&xs) {
        match (y, x) {
            (V::Err(e), _) | (_, V::Err(e)) => return Err(e),
            (V::Num(y), V::Num(x)) => {
                out.0.push(*y);
                out.1.push(*x);
            }
            _ => {}
        }
    }
    Ok(out)
}

/// IFS aggregates require matching shapes, including the criteria ranges.
fn conditional_aggregate(name: &str, args: &[Expr], book: &mut Context<'_>) -> R {
    let offset = usize::from(name != "COUNTIFS");
    if args.len() < offset + 2 || !(args.len() - offset).is_multiple_of(2) || args.len() > offset + 254 {
        return Err("#VALUE!");
    }
    let pairs = args[offset..].as_chunks::<2>().0;
    let ranges = args[..offset]
        .iter()
        .chain(pairs.iter().map(|pair| &pair[0]))
        .map(|a| single_ref(a, book).filter(|r| r.end.is_some()))
        .collect::<Option<Vec<_>>>();
    if let Some(ranges) = ranges {
        let (vs, vr0, vr1, vc0, vc1) = ref_bounds(&ranges[0], book)?;
        let shape = (vr1 - vr0, vc1 - vc0);
        let mut cond_refs = Vec::with_capacity(pairs.len());
        let mut criteria = Vec::with_capacity(pairs.len());
        for (cr, pair) in ranges[offset..].iter().zip(pairs) {
            let bounds @ (_, cr0, cr1, cc0, cc1) = ref_bounds(cr, book)?;
            if (cr1 - cr0, cc1 - cc0) != shape {
                return Err("#VALUE!");
            }
            let criterion = scalar(eval_inner(&pair[1], book)?);
            if let V::Err(e) = criterion {
                return Err(e);
            }
            cond_refs.push(bounds);
            criteria.push(CompiledCriterion::parse(&criterion));
        }
        if let Some(first) = criteria.iter().position(|c| !c.matches(&V::Empty)) {
            // A wildcard or inequality can precede the indexed equality. If no index
            // is available, scan the first range that excludes empty cells as usual.
            let indexed = criteria.iter().enumerate().find_map(|(i, criterion)| {
                let earlier = if i == first { &[][..] } else { &cond_refs[..i] };
                let hits = book.eq_offsets(cond_refs[i], criterion.plain_eq_key()?, earlier)?;
                Some((i, hits))
            });
            let matches = indexed.or_else(|| {
                let (sheet, r0, r1, c0, c1) = cond_refs[first];
                let mut hits = Vec::new();
                book.visit_range(sheet, r0, r1, c0, c1, &mut |r, c, v| {
                    if criteria[first].matches(&v) {
                        hits.push((r - r0, c - c0));
                    }
                    Ok(())
                })?
                .ok()?;
                Some((first, hits))
            });
            if let Some((d_idx, hits)) = matches {
                let mut count = 0usize;
                let mut sum = 0.0f64;
                let mut num_count = 0usize;
                let mut min_v = f64::INFINITY;
                let mut max_v = f64::NEG_INFINITY;
                for (dr, dc) in hits {
                    let mut all_match = true;
                    for (idx, ((cs, cr0, _, cc0, _), crit)) in cond_refs.iter().zip(&criteria).enumerate() {
                        if idx == d_idx {
                            continue;
                        }
                        let cv = book.cell(*cs, cr0 + dr, cc0 + dc);
                        if !crit.matches(&cv) {
                            all_match = false;
                            break;
                        }
                    }
                    if all_match {
                        count += 1;
                        if name != "COUNTIFS" {
                            match book.cell(vs, vr0 + dr, vc0 + dc) {
                                V::Err(e) => return Err(e),
                                V::Num(n) => {
                                    sum += n;
                                    num_count += 1;
                                    if n < min_v {
                                        min_v = n;
                                    }
                                    if n > max_v {
                                        max_v = n;
                                    }
                                }
                                V::Empty if name == "MINIFS" || name == "MAXIFS" => {
                                    num_count += 1;
                                    if 0.0 < min_v {
                                        min_v = 0.0;
                                    }
                                    if 0.0 > max_v {
                                        max_v = 0.0;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                return Ok(V::Num(match name {
                    "COUNTIFS" => count as f64,
                    "SUMIFS" => sum,
                    "MAXIFS" => {
                        if num_count == 0 {
                            0.0
                        } else {
                            max_v
                        }
                    }
                    "MINIFS" => {
                        if num_count == 0 {
                            0.0
                        } else {
                            min_v
                        }
                    }
                    _ if num_count == 0 => return Err("#DIV/0!"),
                    _ => sum / num_count as f64,
                }));
            }
        }
    }
    let values = grid(&args[0], book)?;
    let shape = (values.len(), values.first().map_or(0, Vec::len));
    let mut conditions = Vec::new();
    for pair in args[offset..].as_chunks::<2>().0 {
        let range = grid(&pair[0], book)?;
        if range.len() != shape.0 || range.iter().any(|r| r.len() != shape.1) {
            return Err("#VALUE!");
        }
        let criterion = scalar(eval_inner(&pair[1], book)?);
        if let V::Err(e) = criterion {
            return Err(e);
        }
        conditions.push((range, CompiledCriterion::parse(&criterion)));
    }
    let mut count = 0;
    let mut ns = Vec::new();
    for (r, row) in values.iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            if conditions.iter().all(|(g, criterion)| criterion.matches(&g[r][c])) {
                count += 1;
                if name != "COUNTIFS" {
                    match value {
                        V::Err(e) => return Err(e),
                        V::Num(n) => ns.push(*n),
                        V::Empty if name == "MINIFS" || name == "MAXIFS" => ns.push(0.0),
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(V::Num(match name {
        "COUNTIFS" => count as f64,
        "SUMIFS" => ns.iter().sum(),
        "MAXIFS" => ns.into_iter().reduce(f64::max).unwrap_or(0.0),
        "MINIFS" => ns.into_iter().reduce(f64::min).unwrap_or(0.0),
        _ if ns.is_empty() => return Err("#DIV/0!"),
        _ => ns.iter().sum::<f64>() / ns.len() as f64,
    }))
}

fn xmatch(key: &V, list: &[V], mode: i32, reverse: bool) -> Result<Option<usize>, &'static str> {
    let mut best = None;
    for step in 0..list.len() {
        let i = if reverse { list.len() - step - 1 } else { step };
        let v = &list[i];
        if let V::Err(e) = v {
            return Err(e);
        }
        if mode == 2 {
            if let (V::Text(k), V::Text(s)) = (key, v) {
                if wildcard(&k.to_lowercase(), &s.to_lowercase()) {
                    return Ok(Some(i));
                }
            } else if compare(v, key)?.is_eq() {
                return Ok(Some(i));
            }
            continue;
        }
        if std::mem::discriminant(v) != std::mem::discriminant(key) && !matches!(v, V::Empty) && !matches!(key, V::Empty) {
            continue;
        }
        let ordering = compare(v, key)?;
        if ordering.is_eq() {
            return Ok(Some(i));
        }
        if ((mode == -1 && ordering.is_lt()) || (mode == 1 && ordering.is_gt()))
            && best.is_none_or(|b| compare(v, &list[b]).is_ok_and(|o| if mode == -1 { o.is_gt() } else { o.is_lt() }))
        {
            best = Some(i);
        }
    }
    Ok(best)
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// A local PRNG also works in WebAssembly. The host supplies the clock through Book,
/// as it does for NOW; state advances even when a caller has no clock.
fn random(now: Option<f64>) -> f64 {
    thread_local! { static STATE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }
    STATE.with(|state| {
        let mut x = state.get();
        if x == 0 {
            x = now.unwrap_or(1.0).to_bits() ^ 0x9e37_79b9_7f4a_7c15;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        state.set(x);
        (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / 9_007_199_254_740_992.0
    })
}

fn month_days(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

fn checked_date(serial: f64, sys: DateSystem) -> Result<(), &'static str> {
    if dates::from_serial(serial, sys).is_none_or(|d| d.year > 9999) {
        Err("#NUM!")
    } else {
        Ok(())
    }
}

fn date_arg(v: &V, sys: DateSystem) -> Result<f64, &'static str> {
    let serial = match v {
        V::Text(s) => parse_date_text(s, sys).ok_or("#VALUE!")?,
        _ => num(v)?,
    };
    checked_date(serial, sys)?;
    Ok(serial)
}

/// [`parse_date_text_in`] in the date order of the formula being worked out.
fn parse_date_text(s: &str, sys: DateSystem) -> Option<f64> {
    parse_date_text_in(s, sys, READING.with(std::cell::Cell::get).order)
}

/// Parse ISO, numeric (in `order`) and English month-name dates without a platform locale.
/// DATEVALUE ignores a time suffix and returns only the date. Numbers alone make a date only
/// with `/` or `-` between them: `5 1 2026` isn't one. A month and a year with four digits
/// (`December 2026`, `12/2026`) are the first of that month, as in Excel.
fn parse_date_text_in(s: &str, sys: DateSystem, order: DateOrder) -> Option<f64> {
    let s = s.trim();
    let s = if s.as_bytes().get(10) == Some(&b'T') { &s[..10] } else { s };
    let normalized = s.replace(['-', '/', ','], " ");
    let parts: Vec<&str> = normalized.split_whitespace().take(3).collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let month = |word: &str| -> Option<i32> {
        if let Ok(n) = word.parse() {
            return Some(n);
        }
        let lower = word.to_ascii_lowercase();
        ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"]
            .iter()
            .position(|m| lower == *m || (lower.len() == 3 && m.starts_with(&lower)))
            .map(|i| i as i32 + 1)
    };
    let alpha = |p: &str| p.chars().any(|c| c.is_ascii_alphabetic());
    if !parts.iter().any(|p| alpha(p)) && !s.contains(['/', '-']) {
        return None;
    }
    let year = |p: &str| p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit());
    let (y, m, d) = if parts.len() == 2 {
        match (year(parts[0]), year(parts[1])) {
            (false, true) => (parts[1].parse().ok()?, month(parts[0])?, 1),
            (true, false) if !alpha(parts[1]) => (parts[0].parse().ok()?, month(parts[1])?, 1),
            _ => return None,
        }
    } else if year(parts[0]) {
        (parts[0].parse().ok()?, month(parts[1])?, parts[2].parse().ok()?)
    } else if alpha(parts[1]) {
        (parts[2].parse().ok()?, month(parts[1])?, parts[0].parse().ok()?)
    } else if alpha(parts[0]) {
        (parts[2].parse().ok()?, month(parts[0])?, parts[1].parse().ok()?)
    } else {
        match order {
            DateOrder::Mdy => (parts[2].parse().ok()?, month(parts[0])?, parts[1].parse().ok()?),
            DateOrder::Dmy => (parts[2].parse().ok()?, month(parts[1])?, parts[0].parse().ok()?),
            DateOrder::Ymd => (parts[0].parse().ok()?, month(parts[1])?, parts[2].parse().ok()?),
        }
    };
    let y = if (0..30).contains(&y) {
        2000 + y
    } else if (30..100).contains(&y) {
        1900 + y
    } else {
        y
    };
    if !(1900..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=month_days(y, m as u32) as i32).contains(&d) {
        return None;
    }
    let serial = dates::to_serial(dates::DateTime::date(y, m as u32, d as u32), sys);
    checked_date(serial, sys).ok()?;
    Some(serial)
}

fn parse_time_text(s: &str) -> Option<f64> {
    let upper = s.trim().to_ascii_uppercase();
    let (s, meridiem) = if let Some(s) = upper.strip_suffix("AM") {
        (s.trim(), Some(false))
    } else if let Some(s) = upper.strip_suffix("PM") {
        (s.trim(), Some(true))
    } else {
        (upper.as_str(), None)
    };
    let time = s.rsplit([' ', 'T']).next()?;
    let parts = time.split(':').map(|p| p.parse::<f64>().ok()).collect::<Option<Vec<_>>>()?;
    if !(2..=3).contains(&parts.len()) && !(parts.len() == 1 && meridiem.is_some()) {
        return None;
    }
    let mut hour = parts[0];
    let minute = parts.get(1).copied().unwrap_or(0.0);
    let second = parts.get(2).copied().unwrap_or(0.0);
    if hour.fract() != 0.0 || minute.fract() != 0.0 || !(0.0..60.0).contains(&minute) || !(0.0..60.0).contains(&second) {
        return None;
    }
    if let Some(pm) = meridiem {
        if !(1.0..=12.0).contains(&hour) {
            return None;
        }
        hour = hour % 12.0 + if pm { 12.0 } else { 0.0 };
    }
    if !(0.0..24.0).contains(&hour) {
        return None;
    }
    Some((hour * 3600.0 + minute * 60.0 + second) / 86_400.0)
}

fn number_value(s: &str, decimal: &str, group: &str) -> Result<f64, &'static str> {
    let decimal = decimal.chars().next();
    let group = group.chars().next();
    if decimal.is_some() && decimal == group {
        return Err("#VALUE!");
    }
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let trimmed = s.trim_end_matches('%');
    let percents = s.len() - trimmed.len();
    let mut out = String::new();
    let mut point = false;
    for c in trimmed.chars() {
        if Some(c) == decimal {
            if point {
                return Err("#VALUE!");
            }
            point = true;
            out.push('.');
        } else if Some(c) == group {
            if point {
                return Err("#VALUE!");
            }
        } else if c.is_ascii_digit() || ((c == '+' || c == '-') && out.is_empty()) {
            out.push(c);
        } else {
            return Err("#VALUE!");
        }
    }
    if s.is_empty() {
        return Ok(0.0);
    }
    let n = out.parse::<f64>().map_err(|_| "#VALUE!")? / 100f64.powi(percents.min(i32::MAX as usize) as i32);
    if n.is_finite() {
        Ok(n)
    } else {
        Err("#NUM!")
    }
}

fn group_number(s: &str) -> String {
    let whole = s.find('.').unwrap_or(s.len());
    let mut out = String::new();
    for (i, c) in s.char_indices() {
        if i > 0 && i < whole && (whole - i).is_multiple_of(3) && s.as_bytes()[i - 1].is_ascii_digit() {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Keep byte positions in the original string even when Unicode case folding changes length.
fn delimiter_hits(s: &str, delimiter: &str, ignore_case: bool, reverse: bool) -> Vec<(usize, usize)> {
    let needle: Vec<char> = delimiter.chars().collect();
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut candidates = Vec::new();
    for i in 0..=chars.len().saturating_sub(needle.len()) {
        if i + needle.len() > chars.len() {
            break;
        }
        if needle.iter().zip(&chars[i..i + needle.len()]).all(
            |(a, (_, b))| {
                if ignore_case {
                    a.to_lowercase().eq(b.to_lowercase())
                } else {
                    a == b
                }
            },
        ) {
            candidates.push((chars[i].0, chars.get(i + needle.len()).map_or(s.len(), |c| c.0)));
        }
    }
    if reverse {
        candidates.reverse();
    }
    let mut out: Vec<(usize, usize)> = Vec::new();
    for hit in candidates {
        if out.last().is_none_or(|prev| if reverse { hit.1 <= prev.0 } else { hit.0 >= prev.1 }) {
            out.push(hit);
        }
    }
    out
}

fn transpose(g: Vec<Vec<V>>) -> Vec<Vec<V>> {
    let cols = g.first().map_or(0, Vec::len);
    (0..cols).map(|c| g.iter().map(|r| r.get(c).cloned().unwrap_or(V::Empty)).collect()).collect()
}

/// Where `key` is in `list`: exactly (kind 0, with wildcards for text), or the last value not
/// greater (kind 1, list ascending) or not smaller (kind -1, descending).
fn lookup(key: &V, list: &[V], kind: i32) -> Result<usize, &'static str> {
    if kind == 0 {
        return list
            .iter()
            .position(|v| match (key, v) {
                (V::Text(k), V::Text(s)) => wildcard(&k.to_lowercase(), &s.to_lowercase()),
                _ => compare(v, key).is_ok_and(|o| o.is_eq()) && std::mem::discriminant(v) == std::mem::discriminant(key),
            })
            .ok_or("#N/A");
    }
    let mut best = None;
    for (i, v) in list.iter().enumerate() {
        if matches!(v, V::Empty) || std::mem::discriminant(v) != std::mem::discriminant(key) {
            continue;
        }
        let Ok(o) = compare(v, key) else { continue };
        if o.is_eq() || (kind > 0 && o.is_lt()) || (kind < 0 && o.is_gt()) {
            best = Some(i);
        } else {
            break;
        }
    }
    best.ok_or("#N/A")
}

/// A [`Book`] over plain values, for evaluating formulas without a workbook (and for tests).
#[derive(Default)]
pub struct Values {
    pub cells: HashMap<(u32, u32), V>,
    pub names: HashMap<String, Expr>,
}

impl Book for Values {
    fn cell(&mut self, _sheet: Option<&str>, row: u32, col: u32) -> V {
        self.cells.get(&(row, col)).cloned().unwrap_or(V::Empty)
    }
    fn extent(&self, _sheet: Option<&str>) -> Option<(u32, u32)> {
        let rows = self.cells.keys().map(|k| k.0).max()?;
        let cols = self.cells.keys().map(|k| k.1).max()?;
        Some((rows, cols))
    }
    fn name(&self, _: Option<&str>, name: &str) -> Option<Expr> {
        self.names.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, e)| e.clone())
    }
    fn date_system(&self) -> DateSystem {
        DateSystem::From1900
    }
    fn now(&self) -> Option<f64> {
        None
    }
}

/// The text a value shows as in a formula's result, with no number format.
pub fn plain(v: &V) -> String {
    match v {
        V::Num(n) => format_number(*n),
        V::Err(e) => e.to_string(),
        other => text(other).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::parse;

    fn book() -> Values {
        let mut b = Values::default();
        // A1:A5 = 1..5, B1:B5 = fruit, C1 = "3", D1 = TRUE.
        for (r, fruit) in ["apple", "banana", "cherry", "apple", "date"].iter().enumerate() {
            b.cells.insert((r as u32, 0), V::Num(r as f64 + 1.0));
            b.cells.insert((r as u32, 1), V::Text((*fruit).into()));
        }
        b.cells.insert((0, 2), V::Text("3".into()));
        b.cells.insert((0, 3), V::Bool(true));
        b.names.insert("Rate".into(), parse("0.2").unwrap());
        b
    }

    fn ev(f: &str) -> V {
        eval(&parse(f).unwrap(), &mut book())
    }

    #[test]
    fn oversized_array_broadcasts_return_num() {
        let mut cx = Context { book: &mut book(), names: Vec::new(), array: true };
        // Each input has 1,001 cells. The output would have 1,002,001.
        for formula in ["A1:A1001+A1:ALM1", "ROUND(A1:A1001,A1:ALM1)"] {
            assert_eq!(eval_inner(&parse(formula).unwrap(), &mut cx).unwrap_or_else(V::Err), V::Err("#NUM!"), "{formula}");
        }
    }

    #[test]
    fn conditional_aggregates_and_logic() {
        for (f, expected) in [
            ("SUMIFS(A1:A5,B1:B5,\"a*\",A1:A5,\">1\")", 4.0),
            ("COUNTIFS(B1:B5,\"apple\",A1:A5,\">1\")", 1.0),
            ("AVERAGEIFS(A1:A5,B1:B5,\"apple\")", 2.5),
            ("MAXIFS(A1:A5,B1:B5,\"apple\")", 4.0),
            ("MINIFS(A1:A5,B1:B5,\"apple\")", 1.0),
            ("MAXIFS(A1:A5,B1:B5,\"missing\")", 0.0),
            ("COUNTIFS(Z1:Z3,0)", 3.0),
            ("MINIFS(A1:A6,B1:B6,\"\")", 0.0),
            ("MINIFS({-3,-1},{1,1},1)", -3.0),
            ("IFS(FALSE,1/0,TRUE,7,TRUE,9)", 7.0),
            ("SWITCH(2,1,1/0,2,7,9)", 7.0),
            ("SWITCH(8,1,2,9)", 9.0),
        ] {
            assert_eq!(ev(f), V::Num(expected), "{f}");
        }
        for (f, error) in [
            ("SUMIFS(A1:A5,B1:B4,1)", "#VALUE!"),
            ("COUNTIFS(A1:A5,1,B1:B4,1)", "#VALUE!"),
            ("AVERAGEIFS(A1:A5,B1:B5,\"missing\")", "#DIV/0!"),
            ("MAXIFS(A1:A5,B1:B4,1)", "#VALUE!"),
            ("MINIFS(A1:A5,B1:B4,1)", "#VALUE!"),
            ("SUMIFS({1,#N/A},{1,1},1)", "#N/A"),
            ("SUMIFS(A1:A5,B1:B5,#N/A)", "#N/A"),
            ("IFS(FALSE,1)", "#N/A"),
            ("IFS(TRUE,1,FALSE)", "#VALUE!"),
            ("IFS(\"bad\",1)", "#VALUE!"),
            ("SWITCH(3,1,2)", "#N/A"),
            ("SWITCH(#N/A,1,2)", "#N/A"),
        ] {
            assert_eq!(ev(f), V::Err(error), "{f}");
        }
    }

    #[test]
    fn modern_lookups() {
        for (f, expected) in [
            ("XLOOKUP(\"apple\",B1:B5,A1:A5)", 1.0),
            ("XLOOKUP(\"apple\",B1:B5,A1:A5,,0,-1)", 4.0),
            ("XLOOKUP(3,{5,1,4},{50,10,40},,-1)", 10.0),
            ("XLOOKUP(3,{5,1,4},{50,10,40},,1)", 40.0),
            ("XLOOKUP(\"a*\",B1:B5,A1:A5,,2,-1)", 4.0),
            ("XLOOKUP(\"a*\",B1:B5,A1:A5,99)", 99.0),
            ("XLOOKUP(2,{1,2},{10,20;30,40})", 20.0),
            ("XLOOKUP(2,{1;2},{10,11;20,21})", 20.0),
            ("XMATCH(\"apple\",B1:B5)", 1.0),
            ("XMATCH(Z99,{0,1})", 1.0),
            ("XMATCH(\"apple\",B1:B5,0,-1)", 4.0),
            ("XMATCH(3,{5,1,4},-1)", 2.0),
            ("XMATCH(3,{5,1,4},1)", 3.0),
            ("XMATCH(\"a*\",B1:B5,2,-1)", 4.0),
        ] {
            assert_eq!(ev(f), V::Num(expected), "{f}");
        }
        for (f, error) in [
            ("XLOOKUP(8,A1:A5,B1:B5)", "#N/A"),
            ("XMATCH(8,A1:A5)", "#N/A"),
            ("XLOOKUP(8,A1:A5,B1:B5,,0)", "#N/A"),
            ("XLOOKUP(1,A1:A5,B1:B4)", "#VALUE!"),
            ("XMATCH(1,{1,2;3,4})", "#VALUE!"),
            ("XLOOKUP(1,A1:A5,B1:B5,99,3)", "#VALUE!"),
            ("XMATCH(1,A1:A5,0,2)", "#VALUE!"),
            ("XLOOKUP(1,A1:A5,{#N/A;2;3;4;5},99)", "#N/A"),
            ("XLOOKUP(#N/A,A1:A5,B1:B5,99)", "#N/A"),
            ("XLOOKUP(2,{#N/A,2},{10,20},99)", "#N/A"),
        ] {
            assert_eq!(ev(f), V::Err(error), "{f}");
        }
    }

    #[test]
    fn added_statistics() {
        for (f, expected) in [
            ("MEDIAN(A1:A5)", 3.0),
            ("MEDIAN({4,1,3,2})", 2.5),
            ("MODE({3,2,3,2})", 2.0),
            ("MODE.SNGL({1,2,2,3})", 2.0),
            ("STDEV({1,3})", 2f64.sqrt()),
            ("STDEV.S({1,3})", 2f64.sqrt()),
            ("STDEV.P({1,3})", 1.0),
            ("VAR({1,3})", 2.0),
            ("VAR.S({1,3})", 2.0),
            ("VAR.P({1,3})", 1.0),
            ("LARGE(A1:A5,2)", 4.0),
            ("SMALL(A1:A5,2)", 2.0),
            ("RANK(4,A1:A5)", 2.0),
            ("RANK.EQ(4,A1:A5,1)", 4.0),
            ("RANK.EQ(2,{1,2,2,3})", 2.0),
            ("AVERAGEA({1,TRUE,\"x\"})", 2.0 / 3.0),
            ("AVERAGEA(\"2\",TRUE)", 1.5),
        ] {
            assert_eq!(ev(f), V::Num(expected), "{f}");
        }
        for (f, error) in [
            ("MEDIAN(B1:B5)", "#NUM!"),
            ("MODE(A1:A5)", "#N/A"),
            ("MODE.SNGL(A1:A5)", "#N/A"),
            ("STDEV(1)", "#DIV/0!"),
            ("STDEV.S(1)", "#DIV/0!"),
            ("STDEV.P(B1:B5)", "#DIV/0!"),
            ("VAR(1)", "#DIV/0!"),
            ("VAR.S(1)", "#DIV/0!"),
            ("VAR.P(B1:B5)", "#DIV/0!"),
            ("LARGE(A1:A5,6)", "#NUM!"),
            ("SMALL(A1:A5,0)", "#NUM!"),
            ("RANK(8,A1:A5)", "#N/A"),
            ("RANK.EQ(8,A1:A5)", "#N/A"),
            ("AVERAGEA(Z1:Z3)", "#DIV/0!"),
            ("MEDIAN({1,#N/A})", "#N/A"),
            ("STDEV.S({1E308,-1E308})", "#NUM!"),
        ] {
            assert_eq!(ev(f), V::Err(error), "{f}");
        }
    }

    #[test]
    fn added_maths() {
        for (f, expected) in [
            ("CEILING(4.2,2)", 6.0),
            ("CEILING(-4.2,2)", -4.0),
            ("CEILING(-4.2,-2)", -6.0),
            ("CEILING.MATH(-4.2,2)", -4.0),
            ("CEILING.MATH(-4.2,2,1)", -6.0),
            ("FLOOR(4.2,2)", 4.0),
            ("FLOOR(-4.2,2)", -6.0),
            ("FLOOR(-4.2,-2)", -4.0),
            ("FLOOR.MATH(-4.2,2)", -6.0),
            ("FLOOR.MATH(-4.2,2,1)", -4.0),
            ("MROUND(-7,-2)", -8.0),
            ("MROUND(7,2)", 8.0),
            ("TRUNC(-3.99)", -3.0),
            ("TRUNC(123.456,-1)", 120.0),
            ("LOG(8,2)", 3.0),
            ("LOG(100)", 2.0),
            ("EVEN(-3)", -4.0),
            ("EVEN(0)", 0.0),
            ("ODD(0)", 1.0),
            ("ODD(-2)", -3.0),
            ("SUMSQ(A1:A3)", 14.0),
            ("QUOTIENT(-7,2)", -3.0),
            ("GCD(12.9,18)", 6.0),
            ("GCD(0,0)", 0.0),
            ("LCM(4,6)", 12.0),
            ("LCM(0,5)", 0.0),
            ("FACT(5.9)", 120.0),
            ("FACT(0)", 1.0),
            ("DEGREES(PI())", 180.0),
            ("RADIANS(180)", std::f64::consts::PI),
            ("SIN(0)", 0.0),
            ("COS(0)", 1.0),
            ("TAN(0)", 0.0),
            ("ASIN(0)", 0.0),
            ("ACOS(1)", 0.0),
            ("ATAN(0)", 0.0),
            ("ATAN2(0,1)", std::f64::consts::FRAC_PI_2),
            ("RANDBETWEEN(3,3)", 3.0),
        ] {
            assert_eq!(ev(f), V::Num(expected), "{f}");
        }
        for (f, error) in [
            ("CEILING(1,-1)", "#NUM!"),
            ("FLOOR(1,-1)", "#NUM!"),
            ("FLOOR(1,0)", "#DIV/0!"),
            ("CEILING.MATH(\"x\")", "#VALUE!"),
            ("FLOOR.MATH(\"x\")", "#VALUE!"),
            ("MROUND(1,-1)", "#NUM!"),
            ("TRUNC(\"x\")", "#VALUE!"),
            ("LOG(-1,2)", "#NUM!"),
            ("LOG(2,1)", "#DIV/0!"),
            ("EVEN(\"x\")", "#VALUE!"),
            ("ODD(\"x\")", "#VALUE!"),
            ("RAND(1)", "#VALUE!"),
            ("RANDBETWEEN(3,1)", "#NUM!"),
            ("SUMSQ({1,#N/A})", "#N/A"),
            ("QUOTIENT(1,0)", "#DIV/0!"),
            ("GCD(-1,2)", "#NUM!"),
            ("LCM(-1,2)", "#NUM!"),
            ("LCM(9007199254740991,2)", "#NUM!"),
            ("FACT(171)", "#NUM!"),
            ("DEGREES(\"x\")", "#VALUE!"),
            ("RADIANS(\"x\")", "#VALUE!"),
            ("SIN(\"x\")", "#VALUE!"),
            ("COS(\"x\")", "#VALUE!"),
            ("TAN(\"x\")", "#VALUE!"),
            ("ASIN(2)", "#NUM!"),
            ("ACOS(-2)", "#NUM!"),
            ("ATAN(\"x\")", "#VALUE!"),
            ("ATAN2(0,0)", "#DIV/0!"),
        ] {
            assert_eq!(ev(f), V::Err(error), "{f}");
        }
        let draws: Vec<_> = (0..100).map(|_| ev("RAND()")).collect();
        assert!(draws.iter().all(|v| matches!(v, V::Num(n) if (0.0..1.0).contains(n))));
        assert!(draws.windows(2).any(|pair| pair[0] != pair[1]));
        for _ in 0..100 {
            assert!(matches!(ev("RANDBETWEEN(-3.5,4.5)"), V::Num(n) if (-3.0..=4.0).contains(&n) && n.fract() == 0.0));
        }
    }

    #[test]
    fn added_dates() {
        for (f, expected) in [
            ("EDATE(DATE(2024,1,31),1)", ev("DATE(2024,2,29)")),
            ("EOMONTH(DATE(2024,1,15),1)", ev("DATE(2024,2,29)")),
            ("EDATE(DATE(2024,3,31),-1)", ev("DATE(2024,2,29)")),
            ("DAYS(\"2024-03-01\",\"2024-02-28\")", V::Num(2.0)),
            ("DAYS(2.5,1)", V::Num(1.5)),
            ("DATEDIF(DATE(2020,6,15),DATE(2024,8,20),\"Y\")", V::Num(4.0)),
            ("DATEDIF(DATE(2020,6,15),DATE(2024,8,20),\"M\")", V::Num(50.0)),
            ("DATEDIF(DATE(2024,2,28),DATE(2024,3,1),\"D\")", V::Num(2.0)),
            ("DATEDIF(DATE(2020,6,15),DATE(2024,8,20),\"MD\")", V::Num(5.0)),
            ("DATEDIF(DATE(2020,6,15),DATE(2024,8,20),\"YM\")", V::Num(2.0)),
            ("DATEDIF(DATE(2020,6,15),DATE(2024,8,20),\"YD\")", V::Num(66.0)),
            ("NETWORKDAYS(DATE(2024,1,1),DATE(2024,1,7))", V::Num(5.0)),
            ("NETWORKDAYS(DATE(2024,1,7),DATE(2024,1,1),{45292,45292})", V::Num(-4.0)),
            ("WORKDAY(DATE(2024,1,5),1)", ev("DATE(2024,1,8)")),
            ("WORKDAY(DATE(2024,1,5),1,{45299})", ev("DATE(2024,1,9)")),
            ("WORKDAY(DATE(2024,1,8),-1)", ev("DATE(2024,1,5)")),
            ("WEEKNUM(DATE(2024,1,7))", V::Num(2.0)),
            ("WEEKNUM(DATE(2024,1,7),2)", V::Num(1.0)),
            ("WEEKNUM(DATE(2021,1,1),21)", V::Num(53.0)),
            ("DATEVALUE(\"2024-02-29\")", ev("DATE(2024,2,29)")),
            ("DATEVALUE(\"29-Feb-2024\")", ev("DATE(2024,2,29)")),
            ("DATEVALUE(\"February 29, 2024\")", ev("DATE(2024,2,29)")),
            ("TIMEVALUE(\"12 PM\")", V::Num(0.5)),
            ("DATEVALUE(\"2/29/2024 12:30\")", ev("DATE(2024,2,29)")),
            // A month and a year are the first of the month.
            ("DATEVALUE(\"December 2026\")", ev("DATE(2026,12,1)")),
            ("YEAR(\"Dec-2026\")", V::Num(2026.0)),
            ("DATEVALUE(\"12/2026\")", ev("DATE(2026,12,1)")),
            ("DATEVALUE(\"2026-12\")", ev("DATE(2026,12,1)")),
            ("TIMEVALUE(\"12:00 PM\")", V::Num(0.5)),
            ("TIMEVALUE(\"12:00 AM\")", V::Num(0.0)),
            ("TIMEVALUE(\"2024-02-29 12:00:00\")", V::Num(0.5)),
        ] {
            assert_eq!(ev(f), expected, "{f}");
        }
        for (f, error) in [
            ("EDATE(1,-120000)", "#NUM!"),
            ("EOMONTH(1,-120000)", "#NUM!"),
            ("DATEDIF(2,1,\"D\")", "#NUM!"),
            ("DATEDIF(1,2,\"bad\")", "#NUM!"),
            ("DAYS(\"bad\",1)", "#VALUE!"),
            ("NETWORKDAYS(-1,1)", "#NUM!"),
            ("WORKDAY(0,-1)", "#NUM!"),
            ("WEEKNUM(1,3)", "#NUM!"),
            ("DATEVALUE(\"2023-02-29\")", "#VALUE!"),
            ("DATEVALUE(\"12 2026\")", "#VALUE!"),
            ("DATEVALUE(\"13/2026\")", "#VALUE!"),
            ("DATEVALUE(\"Room 2026\")", "#VALUE!"),
            ("TIMEVALUE(\"25:00\")", "#VALUE!"),
        ] {
            assert_eq!(ev(f), V::Err(error), "{f}");
        }
        let mut b = book();
        // Date parsing and month arithmetic honor the workbook's date system.
        struct MacBook(Values);
        impl Book for MacBook {
            fn cell(&mut self, s: Option<&str>, r: u32, c: u32) -> V {
                self.0.cell(s, r, c)
            }
            fn extent(&self, s: Option<&str>) -> Option<(u32, u32)> {
                self.0.extent(s)
            }
            fn name(&self, sheet: Option<&str>, n: &str) -> Option<Expr> {
                self.0.name(sheet, n)
            }
            fn date_system(&self) -> DateSystem {
                DateSystem::From1904
            }
            fn now(&self) -> Option<f64> {
                None
            }
        }
        assert_eq!(eval(&parse("DATEVALUE(\"1904-01-01\")").unwrap(), &mut MacBook(std::mem::take(&mut b))), V::Num(0.0));
    }

    #[test]
    fn added_text() {
        for (f, expected) in [
            ("TEXTBEFORE(\"a-b-c\",\"-\")", "a"),
            ("TEXTAFTER(\"a-b-c\",\"-\")", "b-c"),
            ("TEXTBEFORE(\"a-b-c\",\"-\",-1)", "a-b"),
            ("TEXTAFTER(\"a-b-c\",\"-\",2)", "c"),
            ("TEXTBEFORE(\"İA-b\",\"a\",1,1)", "İ"),
            ("TEXTBEFORE(\"abc\",\"-\",1,0,1)", "abc"),
            ("TEXTAFTER(\"abc\",\"-\",,,1)", ""),
            ("TEXTAFTER(\"abc\",\"-\",1,0,0,\"missing\")", "missing"),
            ("CLEAN(CHAR(9)&\"a\"&CHAR(10)&\"b\")", "ab"),
            ("FIXED(1234.567,2)", "1,234.57"),
            ("FIXED(-1234.567,1,TRUE)", "-1234.6"),
            ("FIXED(1234.567,-2)", "1,200"),
            ("DOLLAR(1234.567)", "$1,234.57"),
            ("DOLLAR(-1234.567,1)", "($1,234.6)"),
        ] {
            assert_eq!(ev(f), V::Text(expected.into()), "{f}");
        }
        assert_eq!(ev("NUMBERVALUE(\"1.234,5\",\",\",\".\")"), V::Num(1234.5));
        assert_eq!(ev("NUMBERVALUE(\" 3 000 % \" )"), V::Num(30.0));
        assert_eq!(ev("NUMBERVALUE(\"10%%\")"), V::Num(0.001));
        assert_eq!(ev("NUMBERVALUE(\"\")"), V::Num(0.0));
        for (f, error) in [
            ("TEXTBEFORE(\"abc\",\"-\")", "#N/A"),
            ("TEXTAFTER(\"abc\",\"-\")", "#N/A"),
            ("TEXTBEFORE(\"abc\",\"-\",0)", "#VALUE!"),
            ("CLEAN(#N/A)", "#N/A"),
            ("NUMBERVALUE(\"1.2.3\")", "#VALUE!"),
            ("NUMBERVALUE(\"1\",\".\",\".\")", "#VALUE!"),
            ("FIXED(1,128)", "#VALUE!"),
            ("DOLLAR(\"bad\")", "#VALUE!"),
        ] {
            assert_eq!(ev(f), V::Err(error), "{f}");
        }
    }

    /// A book that counts how often a formula asks how big a sheet is.
    struct Counting(Values, std::cell::Cell<usize>);

    impl Book for Counting {
        fn cell(&mut self, sheet: Option<&str>, row: u32, col: u32) -> V {
            self.0.cell(sheet, row, col)
        }
        fn extent(&self, sheet: Option<&str>) -> Option<(u32, u32)> {
            self.1.set(self.1.get() + 1);
            self.0.extent(sheet)
        }
        fn name(&self, sheet: Option<&str>, name: &str) -> Option<Expr> {
            self.0.name(sheet, name)
        }
        fn date_system(&self) -> DateSystem {
            self.0.date_system()
        }
        fn now(&self) -> Option<f64> {
            None
        }
    }

    #[test]
    fn only_whole_columns_measure_the_sheet() {
        // Measuring a sheet means looking at every row, so a formula with an ordinary range
        // (most of them) mustn't: with thousands of formulas, recalculation would be quadratic.
        let mut b = Counting(book(), Default::default());
        assert_eq!(eval(&parse("SUM(A1:A3)").unwrap(), &mut b), V::Num(6.0));
        assert_eq!(b.1.get(), 0);
        assert!(matches!(eval(&parse("SUM(A:A)").unwrap(), &mut b), V::Num(_)));
        assert_eq!(b.1.get(), 1);
    }

    #[test]
    fn arithmetic_and_coercion() {
        assert_eq!(ev("1+2*3"), V::Num(7.0));
        assert_eq!(ev("-2^2"), V::Num(4.0));
        assert_eq!(ev("10%"), V::Num(0.1));
        assert_eq!(ev("C1+1"), V::Num(4.0), "numeric text is a number in arithmetic");
        assert_eq!(ev("D1+1"), V::Num(2.0));
        assert_eq!(ev("B1+1"), V::Err("#VALUE!"));
        assert_eq!(ev("1/0"), V::Err("#DIV/0!"));
        assert_eq!(ev("\"a\"&1&TRUE"), V::Text("a1TRUE".into()));
        assert_eq!(ev("Z99"), V::Empty);
        assert_eq!(ev("Z99+1"), V::Num(1.0));
        assert_eq!(ev("Rate*100"), V::Num(20.0));
        assert_eq!(ev("Nope*2"), V::Err("#NAME?"));
        assert_eq!(ev("\"B\">\"a\""), V::Bool(true), "text compares without case");
        assert_eq!(ev("1<\"a\""), V::Bool(true), "numbers come before text");
    }

    #[test]
    fn aggregates() {
        assert_eq!(ev("SUM(A1:A5)"), V::Num(15.0));
        assert_eq!(ev("SUM(A1:A5,C1,D1)"), V::Num(15.0), "cell references ignore text and TRUE");
        assert_eq!(ev("SUM(A1:A5,\"3\",TRUE)"), V::Num(19.0), "literal arguments count text and TRUE");
        assert_eq!(ev("SUM(A1:D1)"), V::Num(1.0), "in ranges only numbers count");
        assert_eq!(ev("AVERAGE(A1:A4)"), V::Num(2.5));
        assert_eq!(ev("MAX(A:A)"), V::Num(5.0));
        assert_eq!(ev("COUNT(A1:D5)"), V::Num(5.0));
        assert_eq!(ev("COUNTA(A1:D5)"), V::Num(12.0));
        assert_eq!(ev("SUMIF(B1:B5,\"apple\",A1:A5)"), V::Num(5.0));
        assert_eq!(ev("COUNTIF(A1:A5,\">2\")"), V::Num(3.0));
        assert_eq!(ev("COUNTIF(B1:B5,\"*an*\")"), V::Num(1.0));
        assert_eq!(ev("SUMPRODUCT(A1:A3,A1:A3)"), V::Num(14.0));
        assert_eq!(ev("ROUND(2.675,2)"), V::Num(2.68));
        assert_eq!(ev("ROUND(-2.5,0)"), V::Num(-3.0));
        assert_eq!(ev("ROUNDDOWN(3.99,0)"), V::Num(3.0));
        assert_eq!(ev("MOD(-7,3)"), V::Num(2.0));
    }

    #[test]
    fn rounding_matches_excel_on_halves_binary_holds_a_hair_under() {
        // 87910.15 / 1.52 is 57835.624999999993 in binary and 57835.625 to 15 digits.
        let cases = [
            ("ROUND(87910.15/1.52,2)", 57835.63),
            ("ROUND(-87910.15/1.52,2)", -57835.63),
            ("ROUND(2.675,2)", 2.68),
            ("ROUND(1.005,2)", 1.01),
            ("ROUND(-2.5,0)", -3.0),
            ("ROUND(0.285,2)", 0.29),
            ("ROUND(1234.5678,-2)", 1200.0),
            ("ROUND(150,-2)", 200.0),
            ("ROUND(1/3,2)", 0.33),
            ("ROUND(123456789012.345,2)", 123456789012.35),
            ("ROUND(0.000123455,8)", 0.00012346),
            ("ROUND(4,-20)", 0.0),
            ("ROUND(0,2)", 0.0),
            ("ROUNDUP(0.1+0.2,1)", 0.3),
            ("ROUNDUP(-1.21,1)", -1.3),
            ("ROUNDUP(5,-20)", 1e20),
            ("ROUNDUP(87910.15/1.52,2)", 57835.63),
            ("ROUNDDOWN(-1.29,1)", -1.2),
            ("ROUNDDOWN(0.57*100,0)", 57.0),
            ("ROUNDDOWN(3.99,0)", 3.0),
            ("TRUNC(0.57,2)", 0.57),
            ("TRUNC(-8.9)", -8.0),
            ("TRUNC(1234.5,-2)", 1200.0),
            ("MROUND(0.15,0.1)", 0.2),
            ("MROUND(1.05,0.1)", 1.1),
            ("MROUND(10,3)", 9.0),
            ("MROUND(-7,-2)", -8.0),
            ("CEILING(0.7,0.1)", 0.7),
            ("FLOOR(0.3,0.1)", 0.3),
            ("CEILING(4.42,0.05)", 4.45),
        ];
        for (formula, want) in cases {
            assert_eq!(ev(formula), V::Num(want), "{formula}");
        }
        assert_eq!(ev("ROUNDUP(5,-400)"), V::Err("#NUM!"));
        for formula in ["ROUND(-0.4,0)", "ROUNDDOWN(-0.5,0)", "TRUNC(-0.9)", "ROUND(-4,-20)"] {
            assert!(matches!(ev(formula), V::Num(n) if n == 0.0 && n.is_sign_positive()), "{formula}");
        }
        assert_eq!(ev("FIXED(87910.15/1.52,2)"), V::Text("57,835.63".into()));
    }

    #[test]
    fn logic_text_and_lookup() {
        assert_eq!(ev("IF(A1>0,\"yes\",\"no\")"), V::Text("yes".into()));
        assert_eq!(ev("IF(FALSE,1)"), V::Bool(false));
        assert_eq!(ev("IFERROR(1/0,\"oops\")"), V::Text("oops".into()));
        assert_eq!(ev("AND(A1:A5)"), V::Bool(true));
        assert_eq!(ev("OR(A1>9,D1)"), V::Bool(true));
        assert_eq!(ev("CONCAT(B1:B2)"), V::Text("applebanana".into()));
        assert_eq!(ev("TEXTJOIN(\", \",TRUE,B1:B3)"), V::Text("apple, banana, cherry".into()));
        assert_eq!(ev("UPPER(LEFT(B2,3))&MID(B3,2,3)"), V::Text("BANher".into()));
        assert_eq!(ev("MID(B3,2,1E+30)"), V::Text("herry".into()), "a huge length is the rest of the text");
        assert_eq!(ev("REPT(\"ab\",3)"), V::Text("ababab".into()));
        assert_eq!(ev("REPT(\"x\",1E+18)"), V::Err("#VALUE!"), "more than a cell can hold");
        assert_eq!(ev("TRIM(\"  a   b \")"), V::Text("a b".into()));
        assert_eq!(ev("PROPER(\"hello wORLD\")"), V::Text("Hello World".into()));
        assert_eq!(ev("FIND(\"an\",B2)"), V::Num(2.0));
        assert_eq!(ev("SEARCH(\"N?N\",B2)"), V::Num(3.0));
        assert_eq!(ev("SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)"), V::Text("a-b+c".into()));
        assert_eq!(ev("TEXT(0.256,\"0.0%\")"), V::Text("25.6%".into()));
        assert_eq!(ev("VLOOKUP(\"cherry\",B1:B5,1,FALSE)"), V::Text("cherry".into()));
        assert_eq!(ev("VLOOKUP(3.5,A1:B5,2)"), V::Text("cherry".into()), "approximate match finds the last not greater");
        assert_eq!(ev("VLOOKUP(\"fig\",B1:B5,1,FALSE)"), V::Err("#N/A"));
        assert_eq!(ev("MATCH(\"date\",B1:B5,0)"), V::Num(5.0));
        assert_eq!(ev("INDEX(B1:B5,MATCH(4,A1:A5,0))"), V::Text("apple".into()));
        assert_eq!(ev("CHOOSE(2,\"a\",\"b\")"), V::Text("b".into()));
        assert_eq!(ev("NOSUCHFUNCTION(1)"), V::Err("#NAME?"));
    }

    #[test]
    fn dates() {
        assert_eq!(ev("DATE(2023,3,15)"), V::Num(45000.0));
        assert_eq!(ev("YEAR(45000)&\"-\"&MONTH(45000)&\"-\"&DAY(45000)"), V::Text("2023-3-15".into()));
        assert_eq!(ev("WEEKDAY(45000)"), V::Num(4.0), "a Wednesday");
        assert_eq!(ev("TIME(18,0,0)"), V::Num(0.75));
        assert_eq!(ev("TODAY()"), V::Err("#N/A"), "no clock given");
    }

    fn nested_ones(terms: usize) -> String {
        let mut formula = String::from("1");
        for _ in 1..terms {
            formula = format!("1+({formula})");
        }
        formula
    }

    #[test]
    fn long_flat_sums_and_concatenation() {
        // A1:A5 are 1..5. A6:A130 are empty, and an empty cell is 0 in arithmetic.
        let cells = (1..=130).map(|row| format!("A{row}")).collect::<Vec<_>>().join("+");
        assert_eq!(ev(&cells), V::Num(15.0));

        let ones = std::iter::repeat_n("1", 200).collect::<Vec<_>>().join("+");
        assert_eq!(ev(&ones), V::Num(200.0));
        let triangle = (1..=200).map(|n| n.to_string()).collect::<Vec<_>>().join("+");
        assert_eq!(ev(&triangle), V::Num((200 * 201 / 2) as f64));

        let cat = std::iter::repeat_n("\"ab\"", 130).collect::<Vec<_>>().join("&");
        assert_eq!(ev(&cat), V::Text("ab".repeat(130).into()));
    }

    #[test]
    fn spine_keeps_operator_order() {
        assert_eq!(ev("1-2-3"), V::Num(-4.0));
        assert_eq!(ev("2^3^2"), V::Num(64.0));
        assert_eq!(ev("1+2*3+4*5"), V::Num(27.0));
        assert_eq!(ev("\"a\"&1+2&\"b\""), V::Text("a3b".into()));
    }

    #[test]
    fn nested_additions_hit_the_depth_guard() {
        // Real nesting still counts. 128 ones fit. 140 do not.
        assert_eq!(ev(&nested_ones(128)), V::Num(128.0));
        assert_eq!(ev(&nested_ones(140)), V::Err("#REF!"));
    }

    #[test]
    fn deep_unary_hits_the_depth_guard() {
        assert_eq!(ev(&format!("{}1", "-".repeat(127))), V::Num(-1.0));
        assert_eq!(ev(&format!("{}1", "-".repeat(140))), V::Err("#REF!"));
    }

    #[test]
    fn chain_skips_operands_after_an_error() {
        struct Clock(std::cell::Cell<u32>);
        impl Book for Clock {
            fn cell(&mut self, _: Option<&str>, _: u32, _: u32) -> V {
                V::Num(1.0)
            }
            fn extent(&self, _: Option<&str>) -> Option<(u32, u32)> {
                None
            }
            fn name(&self, _: Option<&str>, _: &str) -> Option<Expr> {
                None
            }
            fn date_system(&self) -> DateSystem {
                DateSystem::From1900
            }
            fn now(&self) -> Option<f64> {
                self.0.set(self.0.get() + 1);
                Some(10.0)
            }
        }

        let mut clock = Clock(std::cell::Cell::new(0));
        assert_eq!(eval(&parse("1/0+NOW()+NOW()").unwrap(), &mut clock), V::Err("#DIV/0!"));
        assert_eq!(clock.0.get(), 0, "nothing after the failing left operand runs");

        let mut chain = std::iter::repeat_n("1", 100).collect::<Vec<_>>().join("+");
        chain.push_str("+1/0+NOW()");
        assert_eq!(eval(&parse(&chain).unwrap(), &mut clock), V::Err("#DIV/0!"));
        assert_eq!(clock.0.get(), 0);

        assert_eq!(eval(&parse("NOW()+1/0+NOW()").unwrap(), &mut clock), V::Err("#DIV/0!"));
        assert_eq!(clock.0.get(), 1, "the operand before the error did run, and the one after it did not");
    }
}
