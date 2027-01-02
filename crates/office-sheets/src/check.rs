//! What the layout check (the app's `src/check/sheets.ts`) asks of a workbook: cells holding
//! text that reads as a number, formulas that refer to a cell that's gone, and numbers typed in
//! among formulas that all do the same.

use office_core::model::{CellRef, Sheet, Value};
use serde::Serialize;

use crate::formula::{Expr, RefPart, Reference};

/// Cells the layout check lists on one sheet, as `(row, col, what it holds)`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct CheckedCells {
    pub numbers: Vec<(u32, u32, String)>,
    pub broken: Vec<(u32, u32, String)>,
    /// What the number shows as, and the formula the cells around it would have there.
    pub typed: Vec<(u32, u32, String, String)>,
}

pub use office_core::formats::typed::parse_number;

/// Whether text a cell holds is a number that typing it would have stored as one
/// ([`parse_number`]), like `1,350` or `12%`. Text that looks like an ID, like a ZIP code or an
/// account number, is meant as text.
pub fn reads_as_number(text: &str) -> bool {
    text.len() <= 40 && parse_number(text).is_some() && !office_core::formats::typed::looks_like_an_id(text)
}

/// Whether a formula has a `#REF!` error in it, outside its quoted text and sheet names: a reference to a cell
/// that was deleted.
pub fn has_ref_error(formula: &str) -> bool {
    // Inside "text" or a 'sheet name', #REF! is just characters.
    let (mut text, mut sheet) = (false, false);
    let bytes = formula.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' && !sheet {
            text = !text;
        } else if b == b'\'' && !text {
            sheet = !sheet;
        } else if !text && !sheet && bytes[i..].starts_with(b"#REF!") {
            return true;
        }
    }
    false
}

/// How deep two formulas are compared. One nested deeper counts as a formula of its own.
const DEPTH: usize = 64;

/// Whether the formula at `at` is the one at `other` copied there.
fn alike(a: &Expr, at: CellRef, b: &Expr, other: CellRef, depth: usize) -> bool {
    let line = |p: Option<u32>, q: Option<u32>, fixed: bool, from: u32, to: u32| match (p, q) {
        (Some(p), Some(q)) if fixed => p == q,
        (Some(p), Some(q)) => i64::from(p) - i64::from(from) == i64::from(q) - i64::from(to),
        (None, None) => true,
        _ => false,
    };
    let part = |p: &RefPart, q: &RefPart| {
        (p.row_abs, p.col_abs) == (q.row_abs, q.col_abs)
            && line(p.row, q.row, p.row_abs, at.row, other.row)
            && line(p.col, q.col, p.col_abs, at.col, other.col)
    };
    if depth == DEPTH {
        return false;
    }
    let same = |a: &Expr, b: &Expr| alike(a, at, b, other, depth + 1);
    let all = |a: &[Expr], b: &[Expr]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b));
    match (a, b) {
        (Expr::Ref(a), Expr::Ref(b)) => {
            a.sheet == b.sheet
                && part(&a.start, &b.start)
                && match (&a.end, &b.end) {
                    (Some(a), Some(b)) => part(a, b),
                    (None, None) => true,
                    _ => false,
                }
        }
        (Expr::Neg(a), Expr::Neg(b)) | (Expr::Percent(a), Expr::Percent(b)) => same(a, b),
        (Expr::Binary(op, a, b), Expr::Binary(op2, a2, b2)) => op == op2 && same(a, a2) && same(b, b2),
        // Two that Writan can't read may be different.
        (Expr::Call(name, _), Expr::Call(..)) if name == crate::UNREADABLE => false,
        (Expr::Call(name, a), Expr::Call(name2, b)) => name == name2 && all(a, b),
        (Expr::Array(a), Expr::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| all(a, b)),
        (Expr::Number(_) | Expr::Text(_) | Expr::Bool(_) | Expr::Error(_) | Expr::Table(_) | Expr::Name(..) | Expr::Missing, _) => a == b,
        _ => false,
    }
}

/// Whether a formula is worked out from other cells, but not from the one beside it in its line. One
/// that is, like a year's `=B1+1` or a balance's `=D4+B5`, goes on from there, and a number in between
/// starts it again.
fn stands_alone(e: &Expr, at: CellRef, down: bool) -> bool {
    /// Whether it reads something, or `None` if that's the cell beside it.
    fn reads(e: &Expr, at: CellRef, down: bool, depth: usize) -> Option<bool> {
        let all = |parts: &mut dyn Iterator<Item = &Expr>| parts.try_fold(false, |any, e| Some(reads(e, at, down, depth + 1)? || any));
        match e {
            _ if depth == DEPTH => None,
            Expr::Ref(r) => {
                let (row, col) = (r.start.row.unwrap_or(u32::MAX), r.start.col.unwrap_or(u32::MAX));
                let (along, across) = if down { (row.abs_diff(at.row), col == at.col) } else { (col.abs_diff(at.col), row == at.row) };
                (r.end.is_some() || r.sheet.is_some() || along != 1 || !across).then_some(true)
            }
            Expr::Table(_) | Expr::Name(..) => Some(true),
            Expr::Neg(a) | Expr::Percent(a) => all(&mut std::iter::once(&**a)),
            Expr::Binary(_, a, b) => all(&mut [&**a, &**b].into_iter()),
            Expr::Call(_, args) => all(&mut args.iter()),
            Expr::Array(_) | Expr::Number(_) | Expr::Text(_) | Expr::Bool(_) | Expr::Error(_) | Expr::Missing => Some(false),
        }
    }
    reads(e, at, down, 0) == Some(true)
}

/// What a cell is to [`typed_over`].
#[derive(Clone, Copy)]
enum Holds<'a> {
    Formula(&'a Expr),
    Number,
    Other,
}

/// A stretch of one row or column with the same formula in it, and the numbers among them.
#[derive(Default)]
struct Stretch<'a> {
    /// Where the next cell has to be to go on with it.
    next: u32,
    last: Option<(CellRef, &'a Expr)>,
    formulas: usize,
    /// Numbers since the last formula.
    since: u32,
    /// Those with formulas on both sides: the first, and the one after the last.
    between: Vec<(u32, u32)>,
}

/// Numbers among formulas, each with a cell that has the formula, and whether there are many of
/// those, or `None` where it goes on from the cell before, so that the number may start it again.
type Found<'a> = Vec<(CellRef, Option<(CellRef, &'a Expr, bool)>)>;

impl<'a> Stretch<'a> {
    fn add(&mut self, at: CellRef, down: bool, holds: Holds<'a>, out: &mut Found<'a>) {
        let here = if down { at.row } else { at.col };
        if here != self.next {
            self.end(down, out);
        }
        self.next = here + 1;
        match holds {
            Holds::Number if self.last.is_some() => self.since += 1,
            Holds::Number => {}
            Holds::Other => self.end(down, out),
            Holds::Formula(e) => {
                if !self.last.is_some_and(|(was, last)| alike(e, at, last, was, 0)) {
                    self.end(down, out);
                } else if self.since > 0 {
                    self.between.push((here - self.since, here));
                }
                self.since = 0;
                self.formulas += 1;
                self.last = Some((at, e));
            }
        }
    }

    /// Adds its numbers to `out` if the formulas clearly belong together: three for a number, and
    /// ten for each one more.
    fn end(&mut self, down: bool, out: &mut Found<'a>) {
        let between = std::mem::take(&mut self.between);
        let formulas = std::mem::take(&mut self.formulas);
        self.since = 0;
        let Some((near, e)) = self.last.take() else { return };
        let numbers: usize = between.iter().map(|(from, to)| (to - from) as usize).sum();
        if numbers == 0 {
            return;
        }
        let near_it = stands_alone(e, near, down).then_some((near, e, formulas >= 20 * numbers));
        if near_it.is_some() && (formulas < 3 || numbers > 1 + formulas / 10) {
            return;
        }
        let at = |i| if down { CellRef::new(i, near.col) } else { CellRef::new(near.row, i) };
        out.extend(between.into_iter().flat_map(|(from, to)| from..to).map(|i| (at(i), near_it)));
    }
}

/// The numbers typed in where the cells on both sides, in their row or column, have one formula
/// copied along, each with a cell that has it. `parsed` gives a cell's formula, and `filled` says whether an
/// array fills it.
///
/// Typing over a formula can be meant, so this keeps to what's clearly out of place. A number
/// beside others like it is a row of inputs, not a slip, except in a long list whose columns each have a
/// formula of their own. One that starts a series again in its row is no slip in its column either.
pub(crate) fn typed_over<'a>(
    sheet: &Sheet,
    parsed: impl Fn(CellRef) -> Option<&'a Expr>,
    filled: impl Fn(CellRef) -> bool,
) -> Vec<(CellRef, CellRef)> {
    let holds = |at: CellRef, cell: &office_core::model::SheetCell| {
        if crate::cell_has_formula(cell) {
            parsed(at).map_or(Holds::Other, Holds::Formula)
        } else if matches!(cell.value, Value::Number(_)) && !cell.spilled.yes() && !filled(at) {
            Holds::Number
        } else {
            Holds::Other
        }
    };
    let (mut across, mut down) = (Vec::new(), Vec::new());
    let mut columns: Vec<Stretch> = Vec::new();
    for row in &sheet.rows {
        let mut line = Stretch::default();
        for cell in &row.cells {
            let at = CellRef::new(row.index, cell.col);
            let holds = holds(at, cell);
            line.add(at, false, holds, &mut across);
            let col = cell.col as usize;
            // Only a formula starts one, so a sheet of plain values needs none.
            if col >= columns.len() && matches!(holds, Holds::Formula(_)) {
                columns.resize_with(col + 1, Stretch::default);
            }
            if let Some(column) = columns.get_mut(col) {
                column.add(at, true, holds, &mut down);
            }
        }
        line.end(false, &mut across);
    }
    for column in &mut columns {
        column.end(true, &mut down);
    }
    let holds_at = |at: CellRef| sheet.cell(at).map_or(Holds::Other, |cell| holds(at, cell));
    // The formula before a cell, if it's a number with formulas on both sides, whichever they are.
    let amid = |at: CellRef, is_down: bool| {
        let step = |n: i64| {
            let (row, col) = (i64::from(at.row), i64::from(at.col));
            let (row, col) = if is_down { (row + n, col) } else { (row, col + n) };
            Some(CellRef::new(u32::try_from(row).ok()?, u32::try_from(col).ok()?))
        };
        let ends = |way: i64| {
            let mut cells = (1..=20).map_while(|n| step(n * way)).map(|at| (at, holds_at(at)));
            match cells.find(|(_, h)| !matches!(h, Holds::Number))? {
                (at, Holds::Formula(e)) => Some((at, e)),
                _ => None,
            }
        };
        matches!(holds_at(at), Holds::Number).then(|| ends(1).and(ends(-1))).flatten()
    };
    let slip = |at: CellRef, near: Option<(CellRef, &Expr, bool)>, is_down: bool| {
        let Some((near, e, many)) = near else { return true };
        let like = |(other, e2): (CellRef, &Expr)| !many || alike(e2, other, e, near, 0);
        let beside = |before: bool| {
            let i = if is_down { at.col } else { at.row };
            let i = if before { i.checked_sub(1)? } else { i + 1 };
            Some(if is_down { CellRef::new(at.row, i) } else { CellRef::new(i, at.col) })
        };
        ![beside(true), beside(false)].into_iter().flatten().filter_map(|b| amid(b, is_down)).any(like)
    };
    across.retain(|(at, near)| slip(*at, *near, false));
    down.retain(|(at, near)| slip(*at, *near, true));
    across.append(&mut down);
    across.sort_by_key(|(at, near)| (at.row, at.col, near.is_some()));
    across.dedup_by_key(|(at, _)| *at);
    across.into_iter().filter_map(|(at, near)| Some((at, near?.0))).collect()
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind};

    use crate::view::SheetsView;

    /// A workbook with these rows from A1, where "" is an empty cell.
    fn book(rows: &[&[&str]]) -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        for (r, row) in rows.iter().enumerate() {
            for (c, text) in row.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
                v.set_input(0, CellRef::new(r as u32, c as u32), text);
            }
        }
        v
    }

    /// What's typed in among formulas: each cell, what it shows and what the formula there would be.
    fn typed(v: &SheetsView) -> Vec<String> {
        v.check_cells(0, 50).typed.into_iter().map(|(r, c, shown, f)| format!("{} {shown} {f}", CellRef::new(r, c))).collect()
    }

    /// Column A filled with these.
    fn column(cells: &[&str]) -> Vec<String> {
        typed(&book(&cells.iter().map(std::slice::from_ref).collect::<Vec<_>>()))
    }

    /// An order's rows: a quantity, a price and their product, except where `total` says something else.
    fn orders(rows: u32, total: impl Fn(u32) -> Option<&'static str>) -> SheetsView {
        let mut v = book(&[&["Qty", "Price", "Total"]]);
        for r in 2..2 + rows {
            v.set_input(0, CellRef::new(r - 1, 0), &r.to_string());
            v.set_input(0, CellRef::new(r - 1, 1), "1.5");
            v.set_input(0, CellRef::new(r - 1, 2), &total(r).map_or(format!("=A{r}*B{r}"), str::to_string));
        }
        v
    }

    #[test]
    fn a_number_typed_over_a_copied_formula_is_found() {
        assert_eq!(typed(&orders(8, |r| (r == 5).then_some("$1,250"))), ["C5 $1,250.00 =A5*B5"]);
        // The second and the last but one have a formula on both sides too.
        assert_eq!(typed(&orders(4, |r| (r == 3).then_some("7"))), ["C3 7 =A3*B3"]);
        assert_eq!(typed(&orders(4, |r| (r == 4).then_some("7"))), ["C4 7 =A4*B4"]);
        // Two in a row, or apart, among many formulas.
        assert_eq!(typed(&orders(20, |r| (r == 5 || r == 6).then_some("7"))), ["C5 7 =A5*B5", "C6 7 =A6*B6"]);
        assert_eq!(typed(&orders(20, |r| (r == 5 || r == 9).then_some("7"))), ["C5 7 =A5*B5", "C9 7 =A9*B9"]);
        // Along a row, with references that stay and ranges that grow.
        let v = book(&[
            &["1", "2", "3", "4", "5"],
            &["10", "20", "30", "40", "50"],
            &["=SUM($A1:A2)*$A$1", "=SUM($A1:B2)*$A$1", "99", "=SUM($A1:D2)*$A$1", "=SUM($A1:E2)*$A$1"],
        ]);
        assert_eq!(typed(&v), ["C3 99 =SUM($A1:C2)*$A$1"]);
        // All that's worked out in one row of a long list.
        let mut v = orders(30, |r| (r == 20).then_some("7"));
        for r in 2..32 {
            let (tax, all) = if r == 20 { ("1".into(), "8".into()) } else { (format!("=C{r}*0.1"), format!("=C{r}+D{r}")) };
            v.set_input(0, CellRef::new(r - 1, 3), &tax);
            v.set_input(0, CellRef::new(r - 1, 4), &all);
        }
        assert_eq!(typed(&v), ["C20 7 =A20*B20", "D20 1 =C20*0.1", "E20 8 =C20+D20"]);
        // A dash for 0 says nothing, so it's the number.
        let mut v = orders(5, |r| (r == 4).then_some("0"));
        let at = office_core::model::Range::parse("C4").unwrap();
        v.format(0, at, &crate::view::FormatPatch { number_format: Some("0;-0;\"-\"".into()), ..Default::default() });
        assert_eq!(typed(&v), ["C4 0 =A4*B4"]);
    }

    #[test]
    fn a_number_that_may_be_meant_is_left_alone() {
        let none: [&str; 0] = [];
        // No formula on one side: actual numbers before a forecast, or an opening balance.
        assert_eq!(typed(&orders(8, |r| (r < 5).then_some("7"))), none);
        assert_eq!(typed(&orders(8, |r| (r == 9).then_some("7"))), none);
        // Too few formulas to say, or too many numbers among them.
        assert_eq!(typed(&orders(3, |r| (r == 3).then_some("7"))), none);
        assert_eq!(typed(&orders(12, |r| (r % 3 == 0).then_some("7"))), none);
        assert_eq!(typed(&orders(9, |r| (4..7).contains(&r).then_some("7"))), none);
        // Text, an empty cell and a value of another kind.
        for other in ["n/a", "", "TRUE"] {
            assert_eq!(typed(&orders(8, |r| (r == 5).then_some(other))), none, "{other}");
        }
        // Another formula on the other side, or one with a number of its own.
        assert_eq!(column(&["=B1*2", "=B2*2", "=B3*2", "7", "=B5*3", "=B6*3", "=B7*3"]), none);
        assert_eq!(column(&["=$B$1", "=$B$2", "=$B$3", "7", "=$B$5", "=$B$6"]), none);
        // Years or dates that go on from the one before, started again.
        assert_eq!(column(&["2020", "=A1+1", "=A2+1", "=A3+1", "2030", "=A5+1", "=A6+1"]), none);
        assert_eq!(column(&["=A2-1", "=A3-1", "=A4-1", "2030", "=A6-1", "=A7-1"]), none);
        // A balance, and growth at a rate that's in a cell.
        let v = book(&[&["5", "100"], &["5", "=B1+A2"], &["5", "=B2+A3"], &["5", "120"], &["5", "=B4+A5"]]);
        assert_eq!(typed(&v), none);
        let v = book(&[&["5%"], &["100", "=A2*(1+$A$1)", "=B2*(1+$A$1)", "130", "=D2*(1+$A$1)", "=E2*(1+$A$1)"]]);
        assert_eq!(typed(&v), none);
        // A date that's fixed in a plan where each job starts after the one before.
        let mut v = book(&[&["Days", "Start", "End"], &["3", "3/2/2026", "=B2+A2"]]);
        for r in 3..9 {
            let start = if r == 6 { "3/30/2026".into() } else { format!("=C{}+1", r - 1) };
            for (c, text) in ["2".into(), start, format!("=B{r}+A{r}")].iter().enumerate() {
                v.set_input(0, CellRef::new(r - 1, c as u32), text);
            }
        }
        assert_eq!(v.cell_info(0, CellRef::new(5, 1)).display, "3/30/2026");
        assert_eq!(typed(&v), none);
        // A line of a budget with the same every month, among many that grow.
        let mut v = SheetsView::blank(Kind::Sheets);
        for (row, col) in (0..40).flat_map(|r| (0..6).map(move |c| (r, c))) {
            let grows = if col == 0 { "100".into() } else { format!("={}*$H$1", CellRef::new(row, col - 1)) };
            v.set_input(0, CellRef::new(row, col), if row == 15 { "2000" } else { &grows });
        }
        assert_eq!(typed(&v), none);
        // A rate that stays until it changes.
        assert_eq!(column(&["3%", "=A1", "=A2", "=A3", "4%", "=A5", "=A6"]), none);
        // One of several such rates, which its column has the same formula for.
        let mut v = book(&[&["3%"], &["4%"], &["5%"], &["6%"], &["7%"]]);
        for (row, col) in (0..5).flat_map(|r| (1..6).map(move |c| (r, c))) {
            let before = CellRef::new(row, col - 1);
            v.set_input(0, CellRef::new(row, col), &if (row, col) == (2, 3) { "8%".into() } else { format!("={before}") });
        }
        assert_eq!(typed(&v), none);
        // Formulas with nothing to read.
        assert_eq!(column(&["=RAND()", "=RAND()", "0.5", "=RAND()", "=RAND()"]), none);
        // A row of inputs between lines that grow alike.
        let v = book(&[
            &["10", "=A1*$E$9", "=B1*$E$9", "=C1*$E$9"],
            &["20", "=A2*$E$9", "=B2*$E$9", "=C2*$E$9"],
            &["0.2", "0.21", "0.22", "0.23"],
            &["30", "=A4*$E$9", "=B4*$E$9", "=C4*$E$9"],
            &["40", "=A5*$E$9", "=B5*$E$9", "=C5*$E$9"],
        ]);
        assert_eq!(typed(&v), none);
        // What an array fills isn't typed.
        let v = book(&[&["=B1*2"], &["=B2*2"], &["=SEQUENCE(3)"], &[], &[], &["=B6*2"], &["=B7*2"]]);
        assert_eq!(v.cell_info(0, CellRef::new(4, 0)).display, "3");
        assert_eq!(typed(&v), none);
    }

    #[test]
    fn a_sheet_lists_only_so_many() {
        let v = orders(200, |r| (r % 20 == 0).then_some("7"));
        assert_eq!(v.check_cells(0, 50).typed.len(), 10);
        assert_eq!(v.check_cells(0, 4).typed.len(), 4);
        assert!(SheetsView::blank(Kind::Sheets).check_cells(0, 50).typed.is_empty());
    }
}
