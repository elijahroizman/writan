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
fn row_column_rows_columns() {
    let mut v = book(&[]);
    assert_eq!(number(&mut v, "=ROW(C10)"), 10.0);
    assert_eq!(number(&mut v, "=ROW()"), 100.0);
    assert_eq!(number(&mut v, "=COLUMN(D10)"), 4.0);
    assert_eq!(number(&mut v, "=COLUMN()"), 26.0);
    assert_eq!(number(&mut v, "=ROWS(C1:E4)"), 4.0);
    assert_eq!(number(&mut v, "=COLUMNS(C1:E4)"), 3.0);
    assert_eq!(number(&mut v, "=ROWS(A:A)"), 1_048_576.0);
    assert_eq!(number(&mut v, "=COLUMNS(1:1)"), 16_384.0);
    assert_eq!(number(&mut v, "=SUMPRODUCT(ROW(A1:A4))"), 10.0);
}

#[test]
fn net_present_value_and_internal_rate_of_return() {
    let mut v = book(&[("A2", "0.1"), ("A3", "-10000"), ("A4", "3000"), ("A5", "4200"), ("A6", "6800")]);
    shows(&mut v, "=NPV(A2,A3,A4,A5,A6)", 1188.44, 2);
    shows(&mut v, "=NPV(A2,A3:A6)", 1188.44, 2);
    let mut v = book(&[("A2", "-70000"), ("A3", "12000"), ("A4", "15000"), ("A5", "18000"), ("A6", "21000"), ("A7", "26000")]);
    shows(&mut v, "=IRR(A2:A6)", -0.021, 3);
    shows(&mut v, "=IRR(A2:A7)", 0.087, 3);
    shows(&mut v, "=IRR(A2:A4,-10%)", -0.444, 3);
    // XNPV and XIRR, on the pages' dated cash flows.
    let mut v = book(&[
        ("A1", "-10000"),
        ("A2", "2750"),
        ("A3", "4250"),
        ("A4", "3250"),
        ("A5", "2750"),
        ("B1", "=DATE(2008,1,1)"),
        ("B2", "=DATE(2008,3,1)"),
        ("B3", "=DATE(2008,10,30)"),
        ("B4", "=DATE(2009,2,15)"),
        ("B5", "=DATE(2009,4,1)"),
    ]);
    shows(&mut v, "=XNPV(0.09,A1:A5,B1:B5)", 2086.65, 2);
    shows(&mut v, "=XIRR(A1:A5,B1:B5,0.1)", 0.373363, 6);
}

#[test]
fn annuities() {
    let mut v = book(&[]);
    shows(&mut v, "=PMT(8%/12,10,10000)", -1037.03, 2);
    shows(&mut v, "=PMT(8%/12,10,10000,0,1)", -1030.16, 2);
    shows(&mut v, "=PMT(6%/12,18*12,0,50000)", -129.08, 2);
    shows(&mut v, "=PV(0.08/12,12*20,500,,0)", -59777.15, 2);
    shows(&mut v, "=FV(0.06/12,10,-200,-500,1)", 2581.40, 2);
    shows(&mut v, "=FV(0.12/12,12,-1000)", 12682.50, 2);
    shows(&mut v, "=NPER(0.12/12,-100,-1000,10000,1)", 59.6738657, 7);
    shows(&mut v, "=NPER(0.12/12,-100,-1000,10000)", 60.0821229, 7);
    shows(&mut v, "=RATE(4*12,-200,8000)", 0.0077, 4);
    shows(&mut v, "=IPMT(0.1/12,1,3*12,8000)", -66.67, 2);
    shows(&mut v, "=IPMT(0.1,3,3,8000)", -292.45, 2);
    shows(&mut v, "=PPMT(0.1/12,1,2*12,2000)", -75.62, 2);
    shows(&mut v, "=PPMT(8%,10,10,200000)", -27598.05, 2);
    assert_eq!(number(&mut v, "=PMT(0,10,1000)"), -100.0);
    assert_eq!(error(&mut v, "=IPMT(0.1,4,3,8000)"), "#NUM!");
}

#[test]
fn percentiles_quartiles_and_geometric_mean() {
    let mut v = book(&[("A1", "1"), ("A2", "3"), ("A3", "2"), ("A4", "4")]);
    shows(&mut v, "=PERCENTILE(A1:A4,0.3)", 1.9, 10);
    shows(&mut v, "=PERCENTILE.INC(A1:A4,0.3)", 1.9, 10);
    let mut v =
        book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("A4", "6"), ("A5", "6"), ("A6", "6"), ("A7", "7"), ("A8", "8"), ("A9", "9")]);
    shows(&mut v, "=PERCENTILE.EXC(A1:A9,0.25)", 2.5, 10);
    assert_eq!(error(&mut v, "=PERCENTILE.EXC(A1:A9,0)"), "#NUM!");
    let mut v = book(&[("A1", "1"), ("A2", "2"), ("A3", "4"), ("A4", "7"), ("A5", "8"), ("A6", "9"), ("A7", "10"), ("A8", "12")]);
    shows(&mut v, "=QUARTILE(A1:A8,1)", 3.5, 10);
    shows(&mut v, "=QUARTILE.INC(A1:A8,1)", 3.5, 10);
    let inputs: Vec<(String, String)> =
        [6, 7, 15, 36, 39, 40, 41, 42, 43, 47, 49].iter().enumerate().map(|(i, n)| (format!("A{}", i + 1), n.to_string())).collect();
    let inputs: Vec<(&str, &str)> = inputs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut v = book(&inputs);
    shows(&mut v, "=QUARTILE.EXC(A1:A11,1)", 15.0, 10);
    shows(&mut v, "=QUARTILE.EXC(A1:A11,3)", 43.0, 10);
    let mut v = book(&[]);
    shows(&mut v, "=GEOMEAN(4,5,8,7,11,4,3)", 5.476987, 6);
    assert_eq!(error(&mut v, "=GEOMEAN(4,-1)"), "#NUM!");
}

#[test]
fn year_fractions_in_every_basis() {
    // The YEARFRAC page: 1 January to 30 July 2012.
    let mut v = book(&[("A1", "=DATE(2012,1,1)"), ("A2", "=DATE(2012,7,30)")]);
    for (basis, expected) in [(0, 0.58055556), (1, 0.57650273), (2, 0.58611111), (3, 0.57808219), (4, 0.58055556)] {
        shows(&mut v, &format!("=YEARFRAC(A1,A2,{basis})"), expected, 8);
    }
    shows(&mut v, "=YEARFRAC(A1,A2)", 0.58055556, 8);
    assert_eq!(error(&mut v, "=YEARFRAC(A1,A2,5)"), "#NUM!");
    // As a real financial model uses it.
    assert_eq!(number(&mut v, "=ROUND(YEARFRAC(DATE(2026,7,1),DATE(2026,12,12)),4)"), 0.4472);
}

#[test]
fn sort_transpose_and_trend() {
    let mut v = book(&[("A1", "3"), ("A2", "1"), ("A3", "2"), ("B1", "c"), ("B2", "a"), ("B3", "b")]);
    assert_eq!(number(&mut v, "=INDEX(SORT(A1:A3),1)"), 1.0);
    assert_eq!(number(&mut v, "=INDEX(SORT(A1:A3,1,-1),1)"), 3.0);
    assert_eq!(value(&mut v, "=INDEX(SORT(A1:B3,2,-1),1,2)"), Value::Text("c".into()));
    assert_eq!(number(&mut v, "=INDEX(TRANSPOSE(A1:A3),1,3)"), 2.0);
    assert_eq!(number(&mut v, "=SUMPRODUCT(A1:A3,TRANSPOSE(TRANSPOSE(A1:A3)))"), 14.0);
    // The TREND page's monthly costs, months 1 to 12, projected to month 13.
    let costs = [133890, 135000, 135790, 137300, 138130, 139100, 139900, 141120, 141890, 143230, 144000, 145290];
    let inputs: Vec<(String, String)> = costs
        .iter()
        .enumerate()
        .flat_map(|(i, c)| [(format!("C{}", i + 1), c.to_string()), (format!("D{}", i + 1), (i + 1).to_string())])
        .collect();
    let inputs: Vec<(&str, &str)> = inputs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut v = book(&inputs);
    shows(&mut v, "=TREND(C1:C12,D1:D12,13)", 146172.0, 0);
    shows(&mut v, "=TREND(C1:C12,D1:D12,17)", 150244.0, 0);
}

#[test]
fn rounding_as_excel_shows_numbers() {
    let mut v = book(&[("A1", "87910.15"), ("A2", "1.52")]);
    // A ledger row from the report: 57835.625 to 15 digits, so it rounds up.
    assert_eq!(number(&mut v, "=ROUND(A1/A2,2)"), 57835.63);
    // The ROUND page.
    for (f, expected) in [
        ("=ROUND(2.15,1)", 2.2),
        ("=ROUND(2.149,1)", 2.1),
        ("=ROUND(-1.475,2)", -1.48),
        ("=ROUND(21.5,-1)", 20.0),
        ("=ROUND(626.3,-3)", 1000.0),
        ("=ROUND(1.98,-1)", 0.0),
        ("=ROUND(-50.55,-2)", -100.0),
    ] {
        assert_eq!(number(&mut v, f), expected, "{f}");
    }
    assert_eq!(number(&mut v, "=ROUND(2.675,2)"), 2.68);
    // Far below the place rounded to: the PBO budget model's ROUND(CM79-AQ79,3) of -9.7E-9.
    assert_eq!(number(&mut v, "=ROUND(-0.0000000097,3)"), 0.0);
    assert_eq!(number(&mut v, "=ROUND(4.8E-15,5)"), 0.0);
    assert_eq!(number(&mut v, "=ROUNDUP(4.8E-15,5)"), 0.00001);
    assert_eq!(number(&mut v, "=ROUND(1.5E-10,10)"), 0.0000000002);
    assert_eq!(number(&mut v, "=ROUNDUP(3.2,0)"), 4.0);
    assert_eq!(number(&mut v, "=ROUNDUP(-3.14159,1)"), -3.2);
    assert_eq!(number(&mut v, "=ROUNDDOWN(76.9,0)"), 76.0);
    assert_eq!(number(&mut v, "=ROUNDDOWN(-3.14159,1)"), -3.1);
    assert_eq!(number(&mut v, "=ROUNDDOWN(31415.92654,-2)"), 31400.0);
}

#[test]
fn near_equal_numbers_as_excel_takes_them() {
    let mut v = book(&[]);
    // Microsoft's "Floating-point arithmetic may give inaccurate results in Excel": the last
    // subtraction comes to 0, but not inside brackets.
    assert_eq!(number(&mut v, "=0.5-0.4-0.1"), 0.0);
    assert!(number(&mut v, "=1*(0.5-0.4-0.1)") != 0.0);
    assert_eq!(value(&mut v, "=0.1+0.2=0.3"), Value::Bool(true));
    // Values Excel saved in the PBO budget model: equal to 15 digits is equal, apart is apart.
    let mut v = book(&[("A1", "919.1922234624287"), ("A2", "919.1922234624292"), ("B1", "944.7527782773072"), ("B2", "944.7527782773076")]);
    assert_eq!(value(&mut v, "=A1=A2"), Value::Bool(true));
    assert_eq!(value(&mut v, "=B1=B2"), Value::Bool(false));
    let mut v =
        book(&[("A1", "7202720.708538294"), ("A2", "7202720.708538292"), ("B1", "17316943.599390175"), ("B2", "17316943.59939022")]);
    assert_eq!(number(&mut v, "=A1-A2"), 0.0);
    assert!(number(&mut v, "=B1-B2") != 0.0, "kept: 2^49 times smaller than the operands, not more");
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

#[test]
fn index_with_a_blank_row_or_column() {
    let mut v = book(&[("A1", "1"), ("B1", "2"), ("C1", "3"), ("A2", "4"), ("B2", "5"), ("C2", "6")]);
    // As the PBO budget model uses it: INDEX(DataY!1739:1739,,G$6).
    assert_eq!(number(&mut v, "=INDEX(1:1,,3)"), 3.0);
    assert_eq!(number(&mut v, "=INDEX(A1:C1,2)"), 2.0);
    assert_eq!(number(&mut v, "=SUM(INDEX(A1:C2,0,2))"), 7.0);
    assert_eq!(number(&mut v, "=SUM(INDEX(A1:C2,2,0))"), 15.0);
    assert_eq!(number(&mut v, "=SUM(A1:INDEX(A1:C2,2,2))"), 12.0);
    assert_eq!(error(&mut v, "=INDEX(A1:C2,3,1)"), "#REF!");
}

#[test]
fn a_blank_to_look_for_matches_nothing() {
    let mut v = book(&[("B1", "5"), ("B3", "7"), ("C1", "x"), ("C3", "y")]);
    assert_eq!(error(&mut v, "=MATCH(A1,B1:B3,0)"), "#N/A");
    assert_eq!(error(&mut v, "=VLOOKUP(A1,B1:C3,2,FALSE)"), "#N/A");
    assert_eq!(number(&mut v, "=MATCH(7,B1:B3,0)"), 3.0);
}

#[test]
fn a_formula_cell_is_never_blank() {
    let mut v = book(&[("A1", "=Z1")]);
    assert_eq!(v.sheets()[0].value(CellRef::parse("A1").unwrap()), &Value::Number(0.0));
    assert_eq!(value(&mut v, "=ISBLANK(A1)"), Value::Bool(false));
    assert_eq!(value(&mut v, "=A1=\"\""), Value::Bool(false));
    assert_eq!(number(&mut v, "=COUNTA(A1)"), 1.0);
    assert_eq!(number(&mut v, "=COUNTBLANK(B:B)"), 1_048_576.0);
}
