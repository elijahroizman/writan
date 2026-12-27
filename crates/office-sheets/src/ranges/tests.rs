//! Random workbooks, edited at random, worked out with and without what a pass remembers of its
//! ranges: every result, circular reference and kept result must be the same, to the last bit.
//!
//! `FIRST` and `ROUNDS` choose the seeds, to look for rare cases in parts that run at once:
//! `ROUNDS=20000 cargo test --release -p office-sheets ranges`.

use office_core::model::{Body, CellRef, Document, Kind, Origin, Range, Value};
use office_core::xml::{ns, Element};
use office_engine::collab::{TestNet, TestRoom};

use crate::view::{SheetsView, SortKey};
use crate::DefinedName;

/// splitmix64, and whether formulas may use a function Writan doesn't have.
struct Dice(u64, bool);

impl Dice {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % u64::from(n)) as u32
    }

    fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len() as u32) as usize]
    }

    fn formula(&self, text: String) -> String {
        if self.1 {
            text
        } else {
            text.replace("WEIRD(", "ABS(")
        }
    }

    fn number(&mut self) -> f64 {
        let sign = if self.one_in(4) { -1.0 } else { 1.0 };
        sign * match self.below(12) {
            0..=4 => f64::from(self.below(7)),
            5..=7 => f64::from(self.below(1000)) * 0.1,
            8 => f64::from(self.below(1000)) * 0.1 * 10f64.powi(self.below(24) as i32 - 8),
            // The same to 15 digits, and not.
            9 => 123_456_789_012.345 + f64::from(self.below(4)) * 0.000_1,
            10 => 0.1 + f64::from(self.below(3)) * f64::EPSILON,
            _ => 1e16,
        }
    }

    fn value(&mut self) -> Value {
        match self.below(9) {
            0..=2 => Value::Number(self.number()),
            3 | 4 => Value::Text(self.pick(&["apple", "Apple", "pear", "Zoë", "ZOË", "a*", "", "=", "true"]).into()),
            5 => Value::Text(self.pick(&["3", " 2 ", "1e3", "50%", "2026-01-05"]).into()),
            6 => Value::Bool(self.one_in(2)),
            7 => Value::Error(self.pick(&["#N/A", "#DIV/0!", "#VALUE!"]).into()),
            _ => Value::Empty,
        }
    }
}

/// How a column of formulas picks its ranges: the same for every row, as filling down does.
#[derive(Clone, Copy)]
struct Shape {
    style: u32,
    col: u32,
    other: u32,
}

const LETTERS: &[u8] = b"ABCDEFGHIJKLMNO";
/// Columns A to D hold values and simple formulas, and the rest formulas over ranges.
const DATA: u32 = 4;

fn shape(d: &mut Dice, own: u32) -> Shape {
    let col = |d: &mut Dice| if d.one_in(6) { d.below(own + 1) } else { d.below(DATA) };
    let shape = Shape { style: d.below(17), col: col(d), other: col(d) };
    // The rest of the formulas' own column: each waits for the one below it.
    if shape.style == 16 {
        Shape { col: own, other: own, ..shape }
    } else {
        shape
    }
}

/// The range of `col` that `shape` gives the formula in `row`, in a list whose last row is `last`.
fn range(shape: Shape, col: u32, row: u32, last: u32) -> String {
    let c = LETTERS[col as usize] as char;
    let wide = LETTERS[(col + 1) as usize] as char;
    match shape.style {
        0..=2 => format!("{c}$2:{c}${last}"),
        3..=5 => format!("{c}$2:{c}{row}"),
        6 | 7 => format!("{c}$1:{c}{}", row - 1),
        8 => format!("{c}{row}:{c}${last}"),
        9 => format!("{c}$2:{c}{}", last + 2 - row),
        10 => format!("{c}{row}:{c}{}", row + 5),
        11 => format!("{c}:{c}"),
        12 => format!("{c}$2:{wide}${last}"),
        13 => format!("${c}$2:{wide}{row}"),
        14 => format!("Other!A$1:A{row}"),
        15 => format!("Other!{c}$1:{c}${last}"),
        _ => format!("{c}{}:{c}${}", row + 1, last + 1),
    }
}

/// `{r}` and `{q}` are ranges, `{x}` a cell in the formula's row, `{n}` the row and `{above}` the
/// formula's cell in the row above.
const FUNCTIONS: &[&str] = &[
    "SUM({r})",
    "SUM({r})",
    "SUM({r})",
    "{x}/SUM({r})",
    "SUM({r},1.1,{q})",
    "SUM(0.1,{r})",
    "SUM(Data)-SUM({r})",
    "IFERROR(SUM({r}),AVERAGE({q}))",
    "AVERAGE({r})",
    "SUM({r})+AVERAGE({r})/9",
    "{x}-AVERAGE({r})",
    "MIN({r})",
    "MAX({r},{x})",
    "COUNT({r})",
    "COUNTA({r},{q})",
    "COUNTBLANK({r})",
    "STDEV({r})",
    "VAR.P({r})",
    "MEDIAN({r})",
    "MODE({r})",
    "RANK({x},{r})",
    "RANK({x},{r})",
    "RANK({x},{r},1)",
    "LARGE({r},2)",
    "SMALL({r},ROW()-1)",
    "MATCH({x},{r},1)",
    "MATCH({x},{r},-1)",
    "MATCH({x},{r})",
    "MATCH({x},{r},0)",
    "MATCH({x},$A3:$H3,1)",
    "HLOOKUP({x},$A$2:$H$4,2,TRUE)",
    "VLOOKUP({x},$A$2:$C$30,3)",
    "VLOOKUP({x},$B$2:$C$30,2,TRUE)",
    "COUNTIF({r},{x})",
    "COUNTIF({r},{x})",
    "COUNTIF({r},{x})",
    "COUNTIF({r},\">\"&{x})",
    "SUMIF({r},{x})",
    "SUMIF({r},{x},{q})",
    "SUMIF({r},{x},{q})",
    "SUMIF({r},{x},$C$2:$C$9)",
    "SUMIF({r},{x},$C$2:$C{n})",
    "{above}+SUM({r})",
    "{above}+COUNTIF({r},{x})",
    "{above}+RANK({x},{r})",
    "{above}+MATCH({x},{r},1)",
    "AVERAGEIF({r},{x},{q})",
    "SUMIFS({q},{r},{x})",
    "SUMIFS({q},{q},\">0\",{r},{x})",
    "COUNTIFS({r},{x},{q},{x})",
    "MAXIFS({q},{r},{x})",
    "IF(COUNTIF({r},{x})>1,\"again\",SUM({r}))",
    "SUM(INDIRECT(\"B2:B\"&ROW()))",
    "SUM(OFFSET(B$2,0,0,ROW(),1))",
    "SUM({r})+WEIRD({x})",
];

fn list_formula(function: &str, shape: Shape, own: u32, row: u32, last: u32) -> String {
    function
        .replace("{r}", &range(shape, shape.col, row, last))
        .replace("{q}", &range(shape, shape.other, row, last))
        .replace("{x}", &format!("{}{row}", LETTERS[shape.col.min(DATA - 1) as usize] as char))
        .replace("{n}", &row.to_string())
        .replace("{above}", &format!("IFERROR(SUM({}{}),0)", LETTERS[own as usize] as char, row - 1))
}

fn small_formula(d: &mut Dice, row: u32, last: u32) -> String {
    let c = d.pick(&["A", "B", "C", "D"]);
    // Usually from above, so that few of them go round in a circle.
    let r = if d.one_in(20) { 2 + d.below(last - 1) } else { 1 + d.below(row) };
    let text = match d.below(9) {
        0..=2 => format!("{c}{r}*0.1"),
        3 => format!("{c}{r}+B{row}"),
        4 => format!("IF(B{r}>2,\"\",{c}{r})"),
        5 => format!("1/{c}{r}"),
        6 => format!("WEIRD({c}{r})"),
        7 => "NOW()/7".into(),
        _ => format!("Other!A{r}"),
    };
    d.formula(text)
}

fn workbook(d: &mut Dice, rows: std::ops::Range<u32>) -> (Document, u32) {
    let last = rows.start + d.below(rows.end - rows.start);
    let mut doc = Document::new(Kind::Sheets);
    let excel = crate::excel_mut(&mut doc);
    excel.iterate = d.one_in(8);
    excel.names.push(DefinedName { name: "Data".into(), sheet: None, formula: format!("Sheet1!$B$2:$B${last}"), hidden: false });
    let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
    sheets.push(office_core::model::Sheet::new("Other"));
    let (errors, formulas) = (d.one_in(3), d.below(3));
    for (s, cols) in [(0, DATA), (1, 2)] {
        for col in 0..cols {
            // Columns of one kind of value, some going up, and columns of everything.
            let kind = d.below(4);
            let mut up = 0.0;
            for row in 2..=last {
                let at = CellRef::new(row - 1, col);
                up += f64::from(d.below(3)) * 0.1;
                let value = match kind {
                    0 => Value::Number(up),
                    1 | 2 if !d.one_in(12) => Value::Number(d.number()),
                    _ => d.value(),
                };
                if (matches!(value, Value::Error(_)) && !errors) || d.one_in(15) {
                    continue;
                }
                let cell = sheets[s].cell_mut(at);
                cell.value = value;
                if s == 0 && formulas > 0 && d.one_in(if formulas == 1 { 20 } else { 3 }) {
                    cell.formula = Some(Box::new(small_formula(d, row, last)));
                }
            }
        }
    }
    let wide = 2 + d.below(4);
    // Every column a long chain, each formula waiting for the one below it.
    let chains = last > 90 && d.one_in(2);
    for col in DATA..DATA + wide {
        let (mut function, mut shape) = (d.pick(FUNCTIONS), shape(d, col));
        if chains {
            function = d.pick(&["SUM({r})*0.3+{x}", "COUNT({r})", "MAX({r},{x})", "COUNTIF({r},2)+{x}"]);
            shape = Shape { style: 16, col, other: col };
        }
        for row in 2..=last {
            let cell = sheets[0].cell_mut(CellRef::new(row - 1, col));
            cell.value = if d.one_in(4) { Value::Empty } else { d.value() };
            cell.formula = Some(Box::new(d.formula(list_formula(function, shape, col, row, last))));
        }
    }
    if chains || d.one_in(3) {
        // Formulas over the lists, worked out before them: a long chain then stops and starts again.
        let (left, right) = (LETTERS[DATA as usize] as char, LETTERS[(DATA + wide - 1) as usize] as char);
        let all = format!("{left}$2:{right}${last}");
        for (i, formula) in [
            format!("{right}{last}"),
            format!("SUM({all})"),
            format!("LARGE({all},3)"),
            format!("MATCH(9,{left}2:{right}2,1)"),
            format!("COUNTIF({all},2)"),
            format!("SUMIF(A$2:D${last},2,{all})"),
        ]
        .into_iter()
        .enumerate()
        {
            if d.one_in(3) {
                sheets[0].cell_mut(CellRef::new(0, DATA + wide + i as u32)).formula = Some(Box::new(formula));
            }
        }
    }
    if d.one_in(4) {
        // An array formula that fills five cells of a column the others read.
        let (col, row) = (d.below(DATA), 2 + d.below(last - 6));
        let c = LETTERS[col as usize] as char;
        let f = Element::new(ns::X, "f").with_attr("", "t", "array").with_attr("", "ref", format!("{c}{row}:{c}{}", row + 4));
        let mut origin = Element::new(ns::X, "c");
        if d.one_in(2) {
            origin.set_attr("", "cm", "1");
        }
        origin.push(f);
        for r in row..row + 5 {
            sheets[0].cell_mut(CellRef::new(r - 1, col)).formula = None;
        }
        let cell = sheets[0].cell_mut(CellRef::new(row - 1, col));
        let text = d.pick(&["Other!A2:A6*2", "Other!A2:A4", "WEIRD(Other!A2:A6)"]).into();
        cell.formula = Some(Box::new(d.formula(text)));
        cell.origin = Origin::new(origin);
    }
    (doc, last)
}

fn edit(d: &mut Dice, v: &mut SheetsView, last: u32) -> String {
    let (row, col) = (1 + d.below(last), d.below(DATA + 2));
    let at = CellRef::new(row - 1, col);
    let rows = |a: u32, b: u32, c0: u32, c1: u32| Range { start: CellRef::new(a, c0), end: CellRef::new(b, c1) };
    match d.below(16) {
        0..=4 => {
            let text = match d.value() {
                Value::Number(n) => format!("{n:?}"),
                v => v.display(),
            };
            v.set_input(0, at, &text);
            format!("type {text:?} in {at}")
        }
        5 | 6 => {
            let text = format!("={}", small_formula(d, row.max(2), last));
            v.set_input(0, at, &text);
            format!("type {text} in {at}")
        }
        7 => {
            let shape = shape(d, col);
            let text = list_formula(d.pick(FUNCTIONS), shape, col, row.max(2), last);
            let text = format!("={}", d.formula(text));
            v.set_input(0, at, &text);
            format!("type {text} in {at}")
        }
        8 => {
            v.set_input(1, CellRef::new(row - 1, 0), "2.7");
            format!("type on the other sheet in row {row}")
        }
        9 => {
            v.clear(0, rows(row - 1, row + 1, col, col));
            format!("clear three cells from {at}")
        }
        10 | 11 => format!("undo {}", v.undo()),
        12 => format!("redo {}", v.redo()),
        13 => {
            let n = i64::from(d.below(3)) + 1;
            let n = if d.one_in(2) { n } else { -n };
            v.shift_rows(0, row, n);
            format!("{n} rows at {row}")
        }
        14 => {
            v.shift_cols(0, col, 1);
            format!("a column at {col}")
        }
        _ => {
            let key = SortKey { col: d.below(DATA), desc: d.one_in(2) };
            let done = v.sort(0, rows(1, last - 1, 0, DATA + 4), &[key], Some(false));
            format!("sort by {} {done:?}", key.col)
        }
    }
}

/// Every cell with its formula, whether it keeps its stored result, and the circular references.
fn state(v: &SheetsView) -> Vec<String> {
    let mut out = Vec::new();
    for (s, sheet) in v.sheets().iter().enumerate() {
        for row in &sheet.rows {
            for c in &row.cells {
                let at = CellRef::new(row.index, c.col);
                let kept = if v.kept(s, at) { " kept" } else { "" };
                // A number prints as the shortest text that reads back as the same bits.
                out.push(format!("{s} {at} {:?}{kept} {:?}", c.value, c.formula));
            }
        }
    }
    out.push(format!("circular {:?}", v.circular()));
    out
}

type Steps = Vec<(String, Vec<String>)>;

fn play(seed: u64, rows: std::ops::Range<u32>) -> Steps {
    let mut d = Dice(seed, true);
    let (doc, last) = workbook(&mut d, rows);
    let mut v = SheetsView::from_document_with_now(doc.clone(), Kind::Sheets, Some(46000.5));
    let mut steps = vec![("open".to_string(), state(&v))];
    let mut whole = doc;
    let found = crate::recalculate_with_report(&mut whole, Some(46000.5));
    steps.push(("work everything out".into(), vec![format!("{:?} {found:?}", whole.body)]));
    for _ in 0..8 {
        let what = edit(&mut d, &mut v, last);
        steps.push((what, state(&v)));
    }
    steps
}

/// Two copies, edited in turn, and what each comes to.
fn share(seed: u64) -> Steps {
    let mut d = Dice(seed, true);
    let (doc, last) = workbook(&mut d, 8..30);
    let open = || SheetsView::from_document_with_now(doc.clone(), Kind::Sheets, Some(46000.5));
    let mut room = TestRoom::from_views(vec![open(), open()]);
    let mut steps = Vec::new();
    for _ in 0..4 {
        let what: Vec<String> = room.views.iter_mut().map(|v| edit(&mut d, v, last)).collect();
        room.sync();
        steps.extend(room.views.iter().map(|v| (what.join(" / "), state(v))));
    }
    steps
}

/// Sets how much a pass may remember, until the test ends, also when it fails: with `--test-threads=1`
/// the next one runs in the same thread.
struct Limit;

impl Limit {
    fn set(limit: usize) -> Limit {
        super::LIMIT.set(limit);
        Limit
    }
}

impl Drop for Limit {
    fn drop(&mut self) {
        super::LIMIT.set(crate::MAX_LOOKUP_ENTRIES);
    }
}

fn same_as_plain(what: &str, seed: u64, play: impl Fn() -> Steps) {
    super::PLAIN.set(true);
    let plain = play();
    super::PLAIN.set(false);
    // A pass that goes over the limit panics.
    let _limit = Limit::set([crate::MAX_LOOKUP_ENTRIES, crate::MAX_LOOKUP_ENTRIES, 150, 40][seed as usize / 3 % 4]);
    for (i, ((step, got), (plain_step, want))) in play().iter().zip(&plain).enumerate() {
        assert_eq!(step, plain_step, "{what} {seed}, step {i}");
        if got != want {
            let first = got.iter().zip(want).find(|(a, b)| a != b);
            panic!("{what} {seed}, step {i}, {step}: {first:#?}");
        }
    }
}

#[test]
fn remembered_ranges_give_the_same_bits() {
    for seed in TestNet::rounds(200) {
        // Now and then a list long enough for a chain down it to go too deep.
        let rows = if seed % 16 == 0 { 100..260 } else { 8..40 };
        same_as_plain("workbook", u64::from(seed), || play(u64::from(seed), rows.clone()));
    }
}

/// What an edit works out again is what working everything out gives. Leaves out what keeps results
/// from before (functions Writan doesn't have, iteration), and workbooks with circular references, whose
/// list depends on where the search starts.
#[test]
fn edits_leave_nothing_stale() {
    for seed in TestNet::rounds(150) {
        let mut d = Dice(u64::from(seed), false);
        let (mut doc, last) = workbook(&mut d, 8..40);
        crate::excel_mut(&mut doc).iterate = false;
        crate::recalculate(&mut doc, Some(46000.5));
        let mut v = SheetsView::from_document_with_now(doc, Kind::Sheets, Some(46000.5));
        for step in 0..8 {
            let what = edit(&mut d, &mut v, last);
            let mut whole = v.doc().clone();
            let found = crate::recalculate_with_report(&mut whole, Some(46000.5));
            assert_eq!(v.circular().is_empty(), found.circular.is_empty(), "workbook {seed}, step {step}, {what}");
            if !found.circular.is_empty() {
                break;
            }
            let Body::Workbook { sheets } = &whole.body else { unreachable!() };
            for (s, sheet) in sheets.iter().enumerate() {
                for row in &sheet.rows {
                    for c in &row.cells {
                        let at = CellRef::new(row.index, c.col);
                        assert_eq!(v.sheets()[s].value(at), &c.value, "workbook {seed}, step {step}, {what}: {s} {at} {:?}", c.formula);
                    }
                }
            }
        }
    }
}

/// An array entered with Ctrl+Shift+Enter fills cells that aren't there yet, as after a row goes in among
/// them, before anything reads them, and shows its result in one with a formula of its own.
#[test]
fn what_reads_an_arrays_new_cells_has_them() {
    let at = |s: &str| CellRef::parse(s).unwrap();
    let mut doc = Document::new(Kind::Sheets);
    let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
    for (row, n) in [1.0, 2.0, 3.0].into_iter().enumerate() {
        sheets[0].set(CellRef::new(row as u32, 2), Value::Number(n));
    }
    let cell = sheets[0].cell_mut(at("B2"));
    cell.formula = Some(Box::new("C1:C3*2".into()));
    let f = Element::new(ns::X, "f").with_attr("", "t", "array").with_attr("", "ref", "B2:B4");
    cell.origin = Origin::new(Element::new(ns::X, "c").with_child(f));
    // Before the array in the sheet, so worked out first.
    sheets[0].cell_mut(at("A1")).formula = Some(Box::new("SUM(B1:B9)".into()));
    let mut v = SheetsView::from_document_with_now(doc, Kind::Sheets, Some(46000.5));
    let total = |v: &SheetsView| v.cell_info(0, at("A1")).display;
    assert_eq!(total(&v), "12", "opened");
    v.set_input(0, at("B3"), "=1+1");
    assert_eq!((v.cell_info(0, at("B3")).display, total(&v)), ("4".into(), "12".into()), "typed in");
    assert!(v.undo());
    v.shift_rows(0, 2, 1);
    // Its range stays, C1:C4 is what it doubles now, and the 6 that was in its last cell is in B5.
    assert_eq!((v.cell_info(0, at("B3")).display, total(&v)), ("4".into(), "12".into()), "a row in");
}

/// Worked out by hand, for the code that reading a range and remembering it share.
#[test]
fn totals_and_counts_of_every_kind_of_cell() {
    let mut doc = Document::new(Kind::Sheets);
    let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
    // A8 is an empty text, A9 formatted but empty, and A10 isn't there.
    let cells = [
        Value::Number(4.0),
        Value::Text("apple".into()),
        Value::Number(-2.0),
        Value::Bool(true),
        Value::Text("3".into()),
        Value::Number(7.0),
        Value::Number(-0.5),
        Value::Text("".into()),
        Value::Empty,
    ];
    for (row, value) in cells.into_iter().enumerate() {
        sheets[0].cell_mut(CellRef::new(row as u32, 0)).value = value;
    }
    let want = [
        ("SUM", 8.5),
        ("AVERAGE", 2.125),
        ("MIN", -2.0),
        ("MAX", 7.0),
        ("COUNT", 4.0),
        ("COUNTA", 8.0),
        ("COUNTBLANK", 3.0),
        ("VAR.P", 12.796875),
        ("MEDIAN", 1.75),
    ];
    // Read by the first rows' formulas and remembered for the rest.
    for row in 0..4 {
        for (i, (function, _)) in want.iter().enumerate() {
            sheets[0].cell_mut(CellRef::new(row, 2 + i as u32)).formula = Some(Box::new(format!("{function}(A$1:A$10)")));
        }
    }
    crate::recalculate(&mut doc, None);
    let Body::Workbook { sheets } = &doc.body else { unreachable!() };
    for row in 0..4 {
        for (i, (function, value)) in want.iter().enumerate() {
            assert_eq!(sheets[0].value(CellRef::new(row, 2 + i as u32)), &Value::Number(*value), "{function} in row {row}");
        }
    }
}

#[test]
fn remembered_ranges_give_shared_copies_the_same_bits() {
    for seed in TestNet::rounds(50) {
        same_as_plain("shared workbook", u64::from(seed), || share(u64::from(seed)));
    }
}

/// Formulas in a range can use up the room there was before it was read. The range is remembered
/// only the second time it's asked for, when its formulas are usually done, so the first time ends
/// early here: B1 waits for a chain too long to follow at once.
#[test]
fn a_range_whose_formulas_fill_the_room_stays_under_the_limit() {
    for (formula, value) in [("LARGE(B1:B4,1)", 249.0), ("MATCH(300,B1:B4,1)", 4.0)] {
        let _limit = Limit::set(25);
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        let mut set = |at: String, formula: String| {
            sheets[0].cell_mut(CellRef::parse(&at).unwrap()).formula = Some(Box::new(formula));
        };
        set("A1".into(), formula.into());
        set("B1".into(), "E1".into());
        set("B2".into(), "LARGE(C1:C20,1)+LARGE(C1:C20,2)".into());
        set("B3".into(), "3".into());
        set("B4".into(), "4".into());
        (1..250).for_each(|row| set(format!("E{row}"), format!("E{}+1", row + 1)));
        (0..20).for_each(|row| sheets[0].set(CellRef::new(row, 2), Value::Number(f64::from(row))));
        // Going over the limit panics.
        crate::recalculate(&mut doc, None);
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        assert_eq!(sheets[0].value(CellRef::new(0, 0)), &Value::Number(value), "{formula}");
    }
}

/// A range over two chains too long to follow at once is cut short twice, the second time while it
/// would be remembered. What it came to then must not be.
#[test]
fn a_range_cut_short_is_not_remembered() {
    for (formula, value) in [("SUM(B1:D1)", 448.0), ("LARGE(B1:D1,2)", 199.0), ("MATCH(300,B1:D1,1)", 2.0), ("COUNTIF(B1:D1,199)", 1.0)] {
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        let mut set = |at: String, formula: String| {
            sheets[0].cell_mut(CellRef::parse(&at).unwrap()).formula = Some(Box::new(formula));
        };
        set("A1".into(), formula.into());
        for (cell, chain, len) in [("B1", "F", 200), ("C1", "G", 250)] {
            set(cell.into(), format!("{chain}1"));
            (1..len).for_each(|row| set(format!("{chain}{row}"), format!("{chain}{}+1", row + 1)));
        }
        crate::recalculate(&mut doc, None);
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        assert_eq!(sheets[0].value(CellRef::new(0, 0)), &Value::Number(value), "{formula}");
    }
}

/// A lookup keeps its stored result when a cell it reads does, also when there's no room to keep
/// its index: it has to say so itself, as no later formula will.
#[test]
fn a_lookup_without_room_for_its_index_keeps_its_stored_result() {
    let _limit = Limit::set(0);
    let mut doc = Document::new(Kind::Sheets);
    let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
    for (row, formula) in ["WEIRD(1)", "MATCH(5,A1:A1,0)", "VLOOKUP(5,A1:B1,1,FALSE)"].into_iter().enumerate() {
        let cell = sheets[0].cell_mut(CellRef::new(row as u32, if row == 0 { 0 } else { 2 }));
        cell.value = Value::Number(7.0);
        cell.formula = Some(Box::new(formula.into()));
    }
    let found = crate::recalculate_with_report(&mut doc, None);
    assert_eq!(found.kept.len(), 3);
}

/// A formula that kept its stored result because of an unknown function is worked out once that
/// function is gone, and so is what looks it up: COUNTIF, SUMIF and MATCH went on showing the
/// stored result.
#[test]
fn an_index_reads_a_result_that_is_no_longer_kept() {
    let at = |s: &str| CellRef::parse(s).unwrap();
    let mut doc = Document::new(Kind::Sheets);
    let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
    let formulas =
        [("A1", "WEIRD(C1)"), ("A2", "A1+1"), ("B1", "COUNTIF(A2:A5,8)"), ("B2", "SUMIF(A2:A5,8,A2:A5)"), ("B3", "MATCH(8,A2:A5,0)")];
    for (cell, formula) in formulas {
        let cell = sheets[0].cell_mut(at(cell));
        cell.value = Value::Number(5.0);
        cell.formula = Some(Box::new(formula.into()));
    }
    let mut v = SheetsView::from_document_with_now(doc, Kind::Sheets, Some(46000.5));
    v.set_input(0, at("C1"), "1");
    for (cell, _) in formulas {
        assert!(v.kept(0, at(cell)), "{cell}");
    }
    v.set_input(0, at("A1"), "7");
    for (cell, value) in [("B1", "1"), ("B2", "8"), ("B3", "1")] {
        assert_eq!(v.cell_info(0, at(cell)).display, value, "{cell}");
        assert!(!v.kept(0, at(cell)), "{cell}");
    }
}
