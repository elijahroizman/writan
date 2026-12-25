//! The functions a recalculation needs to match Excel on real models, checked against the
//! results Microsoft's own documentation gives for each (support.microsoft.com, "<NAME>
//! function"), and against values Excel saved in the PBO budget model.
use office_core::model::{CellRef, Kind, Value};
use office_sheets::eval::DateOrder;
use office_sheets::view::SheetsView;

/// A workbook with `inputs` typed into its cells.
fn book(inputs: &[(&str, &str)]) -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_now(46000.0);
    for (at, text) in inputs {
        v.set_input(0, CellRef::parse(at).unwrap(), text);
    }
    v
}

/// What `formula` comes to, typed into a cell out of the way (Z100).
fn value(v: &mut SheetsView, formula: &str) -> Value {
    let at = CellRef::parse("Z100").unwrap();
    v.set_input(0, at, formula);
    v.sheets()[0].value(at).clone()
}

fn number(v: &mut SheetsView, formula: &str) -> f64 {
    match value(v, formula) {
        Value::Number(n) => n,
        other => panic!("{formula} gave {other:?}"),
    }
}

/// `formula` comes to `expected` to `places` decimal places, as the documentation shows it.
fn shows(v: &mut SheetsView, formula: &str, expected: f64, places: i32) {
    let n = number(v, formula);
    let f = 10f64.powi(places);
    assert_eq!((n * f).round() / f, expected, "{formula} gave {n}");
}

fn error(v: &mut SheetsView, formula: &str) -> String {
    match value(v, formula) {
        Value::Error(e) => e.to_string(),
        other => panic!("{formula} gave {other:?}, not an error"),
    }
}

#[test]
fn offset() {
    // The OFFSET page: C2:E4 hold 1..9.
    let mut v = book(&[
        ("C2", "1"),
        ("D2", "2"),
        ("E2", "3"),
        ("C3", "4"),
        ("D3", "5"),
        ("E3", "6"),
        ("C4", "7"),
        ("D4", "8"),
        ("E4", "9"),
        ("F5", "42"),
    ]);
    assert_eq!(number(&mut v, "=SUM(OFFSET(C3:E5,-1,0,3,3))"), 45.0);
    assert_eq!(number(&mut v, "=OFFSET(C3,2,3,1,1)"), 42.0);
    assert_eq!(error(&mut v, "=OFFSET(C3:E5,0,-3,3,3)"), "#REF!");
    // A reference it gives can be summed, counted and put on either side of `:`.
    assert_eq!(number(&mut v, "=SUM(C2:OFFSET(C2,1,1))"), 12.0);
    assert_eq!(number(&mut v, "=ROWS(OFFSET(C2,0,0,5,2))"), 5.0);
    // A negative height runs up from the moved corner.
    assert_eq!(number(&mut v, "=SUM(OFFSET(C4,0,0,-3,1))"), 12.0);
}

#[test]
fn indirect() {
    // The INDIRECT page: A2 = "B2", B2 = 1.333, A3 = "B3", B3 = 45, A4 = "George" (the name of
    // B4), B4 = 10, A5 = 5, B5 = 62.
    let mut v =
        book(&[("A2", "B2"), ("B2", "1.333"), ("A3", "B3"), ("B3", "45"), ("A4", "George"), ("B4", "10"), ("A5", "5"), ("B5", "62")]);
    office_sheets::excel_mut(v.doc_mut()).names.push(office_sheets::DefinedName {
        name: "George".into(),
        sheet: None,
        formula: "Sheet1!$B$4".into(),
        hidden: false,
    });
    assert_eq!(number(&mut v, "=INDIRECT(A2)"), 1.333);
    assert_eq!(number(&mut v, "=INDIRECT(A3)"), 45.0);
    assert_eq!(number(&mut v, "=INDIRECT(A4)"), 10.0);
    assert_eq!(number(&mut v, "=INDIRECT(\"B\"&A5)"), 62.0);
    assert_eq!(number(&mut v, "=SUM(INDIRECT(\"B2:B\"&A5))"), 118.333);
    // R1C1, absolute and relative to the formula's cell (Z100).
    assert_eq!(number(&mut v, "=INDIRECT(\"R3C2\",FALSE)"), 45.0);
    assert_eq!(number(&mut v, "=SUM(INDIRECT(\"R2C2:R5C2\",FALSE))"), 118.333);
    assert_eq!(number(&mut v, "=INDIRECT(\"R[-95]C[-24]\",FALSE)"), 62.0);
    assert_eq!(error(&mut v, "=INDIRECT(\"not a reference\")"), "#REF!");
}

#[test]
fn text_reads_as_a_date_in_the_workbooks_order() {
    let mut v = book(&[("A1", "26")]);
    // The PBO budget model builds dates from day-first text.
    v.set_date_order(DateOrder::Dmy);
    assert_eq!(number(&mut v, "=(\"20/09/20\"&A1)-1"), number(&mut v, "=DATE(2026,9,19)"));
    assert_eq!(number(&mut v, "=\"1/07/2026\"+0"), number(&mut v, "=DATE(2026,7,1)"));
    v.set_date_order(DateOrder::Mdy);
    assert_eq!(number(&mut v, "=\"1/07/2026\"+0"), number(&mut v, "=DATE(2026,1,7)"));
    assert_eq!(error(&mut v, "=\"20/09/2026\"+0"), "#VALUE!");
    // Unambiguous text reads the same in either order.
    assert_eq!(number(&mut v, "=\"2026-07-01\"+0"), number(&mut v, "=DATE(2026,7,1)"));
    assert_eq!(number(&mut v, "=\"1 Jul 2026\"+0"), number(&mut v, "=DATE(2026,7,1)"));
    // Other text Excel reads as numbers.
    for (text, n) in [("1,234.5", 1234.5), ("$12", 12.0), ("(5)", -5.0), ("50%", 0.5), (" 7 ", 7.0), ("1E3", 1000.0)] {
        assert_eq!(number(&mut v, &format!("=\"{text}\"+0")), n, "{text}");
    }
    for text in ["1,2", "inf", "5 1 2026", "TRUE"] {
        assert_eq!(error(&mut v, &format!("=\"{text}\"+0")), "#VALUE!", "{text}");
    }
}
