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

/// An example from the page of each family of functions, with the result it gives there.
#[test]
fn results_are_the_ones_microsoft_documents() {
    let mut v = book(&[
        ("A1", "Tree"),
        ("B1", "Height"),
        ("C1", "Yield"),
        ("A2", "Apple"),
        ("B2", "18"),
        ("C2", "14"),
        ("A3", "Pear"),
        ("B3", "12"),
        ("C3", "10"),
        ("A4", "Cherry"),
        ("B4", "13"),
        ("C4", "9"),
        ("A5", "Apple"),
        ("B5", "14"),
        ("C5", "10"),
        ("E1", "Tree"),
        ("E2", "Apple"),
        ("F1", "Height"),
        ("F2", ">15"),
    ]);
    // Told apart to as many digits as the page has.
    for (formula, wanted, within) in [
        ("AGGREGATE(14,6,B2:B5,2)", 14.0, 0.0),
        ("ARABIC(\"mcmxii\")", 1912.0, 0.0),
        ("COMBINA(10,3)", 220.0, 0.0),
        ("MDETERM({3,6,1;1,1,0;3,10,2})", 1.0, 1e-9),
        ("BETA.DIST(2,8,10,TRUE,1,3)", 0.6854706, 5e-8),
        ("BETA.INV(0.685470581,8,10,1,3)", 2.0, 1e-6),
        ("BINOM.DIST.RANGE(60,0.75,45,50)", 0.523629793, 5e-10),
        ("CHISQ.INV.RT(0.050001,10)", 18.306973, 5e-7),
        ("CONFIDENCE.T(0.05,1,50)", 0.284196855, 5e-10),
        ("F.INV.RT(0.01,6,4)", 15.20686486, 5e-9),
        ("GAMMA.INV(0.068094,9,2)", 10.0000112, 5e-8),
        ("HYPGEOM.DIST(1,4,8,20,TRUE)", 0.465428, 5e-7),
        ("LOGNORM.INV(0.039084,3.5,1.2)", 4.0000252, 5e-8),
        ("NEGBINOM.DIST(10,5,0.25,TRUE)", 0.3135141, 5e-8),
        ("NORM.S.INV(0.908789)", 1.3333347, 5e-8),
        ("T.INV.2T(0.546449,60)", 0.606533, 5e-7),
        ("T.TEST({3,4,5,8,9,1,2,4,5},{6,19,3,2,14,4,5,17,1},2,1)", 0.196016, 5e-7),
        ("Z.TEST({3,6,7,8,6,5,4,2,1,9},4)", 0.090574, 5e-7),
        // Excel's is an approximation: it's 0.3299257277 to more digits.
        ("BESSELJ(1.9,2)", 0.329925829, 2e-7),
        ("BESSELY(2.5,1)", 0.145918138, 5e-9),
        ("BIN2DEC(\"1111111111\")", -1.0, 0.0),
        ("BITXOR(5,3)", 6.0, 0.0),
        ("CONVERT(CONVERT(100,\"ft\",\"m\"),\"ft\",\"m\")", 9.290304, 1e-9),
        ("ERF(0.745)", 0.70792892, 5e-9),
        ("IMABS(\"5+12i\")", 13.0, 0.0),
        ("ACCRINT(\"4/5/2008\",\"8/31/2008\",\"5/1/2008\",0.1,1000,2,0,TRUE)", 7.22222222, 5e-9),
        ("AMORDEGRC(2400,\"8/19/2008\",\"12/31/2008\",300,1,0.15,1)", 776.0, 0.0),
        ("DB(1000000,100000,6,7,7)", 15845.10, 5e-3),
        ("DURATION(\"7/1/2018\",\"1/1/2048\",0.08,0.09,2,1)", 10.9191453, 5e-8),
        ("MIRR({-120000,39000,30000,21000,37000,46000},0.1,0.12)", 0.126094, 5e-7),
        ("ODDFPRICE(\"11/11/2008\",\"3/1/2021\",\"10/15/2008\",\"3/1/2009\",0.0785,0.0625,100,2,1)", 113.597717, 5e-7),
        ("ODDLYIELD(\"4/20/2008\",\"6/15/2008\",\"12/24/2007\",0.0375,99.875,100,2,0)", 0.045192, 5e-7),
        ("PRICE(\"2/15/2008\",\"11/15/2017\",0.0575,0.065,100,2,0)", 94.63436, 5e-6),
        ("VDB(2400,300,10,0,0.875,1.5)", 315.0, 1e-9),
        ("YIELD(\"2/15/2008\",\"11/15/2016\",0.0575,95.04287,100,2,0)", 0.065, 5e-8),
        ("DSUM(A1:C5,\"Yield\",E1:F2)", 14.0, 0.0),
        ("DGET(A1:C5,\"Yield\",E1:F2)", 14.0, 0.0),
        ("NETWORKDAYS.INTL(DATE(2006,1,1),DATE(2006,2,1),\"0010001\",{\"1/2/2006\",\"1/16/2006\"})", 20.0, 0.0),
        ("LAMBDA(temp,5/9*(temp-32))(104)", 40.0, 1e-12),
        ("REDUCE(0,B2:B5,LAMBDA(a,b,a+b^2))", 833.0, 0.0),
        ("LET(x,5,SUM(x,1))", 6.0, 0.0),
        ("LOOKUP(12.5,{10,12,13},{1,2,3})", 2.0, 0.0),
        ("SUM(FILTER(C2:C5,A2:A5=\"apple\"))", 24.0, 0.0),
        ("SUM(XLOOKUP(\"Pear\",A2:A5,B2:C5))", 22.0, 0.0),
    ] {
        let got = number(&mut v, &format!("={formula}"));
        assert!((got - wanted).abs() <= within, "{formula} gave {got}, not {wanted}");
    }
    for (formula, wanted) in [
        ("ROMAN(499,4)", "ID"),
        ("BASE(15,2,10)", "0000001111"),
        ("DEC2HEX(-54)", "FFFFFFFFCA"),
        ("IMPOWER(\"2+3i\",3)", "-46+9.00000000000001i"),
        ("BAHTTEXT(1234)", "หนึ่งพันสองร้อยสามสิบสี่บาทถ้วน"),
        ("TEXTJOIN(\"|\",FALSE,TEXTSPLIT(\"Do. Or do not.\",\".\"))", "Do| Or do not|"),
        ("REGEXREPLACE(\"SoniaBrown\",\"([A-Z][a-z]+)([A-Z][a-z]+)\",\"$2, $1\")", "Brown, Sonia"),
        ("ARRAYTOTEXT(A2:B3,1)", "{\"Apple\",18;\"Pear\",12}"),
        ("ARRAYTOTEXT(GROUPBY(A2:A5,C2:C5,SUM),1)", "{\"Apple\",24;\"Cherry\",9;\"Pear\",10;\"Total\",43}"),
        (
            "ARRAYTOTEXT(PIVOTBY(A2:A5,B2:B5>13,C2:C5,SUM,,0,,0),1)",
            "{\"\",FALSE,TRUE;\"Apple\",\"\",24;\"Cherry\",9,\"\";\"Pear\",10,\"\"}",
        ),
        ("ADDRESS(2,3,2,FALSE)", "R2C[3]"),
        ("FILTERXML(\"<a><b n='1'>x</b><b n='2'>y</b></a>\",\"//b[@n='2']\")", "y"),
    ] {
        assert_eq!(value(&mut v, &format!("={formula}")), Value::Text(wanted.into()), "{formula}");
    }
    // One Writan can't ask for, and one that never ends.
    assert_eq!(error(&mut v, "=WEBSERVICE(\"https://example.com\")"), "#CONNECT!");
    assert_eq!(error(&mut v, "=LET(f,LAMBDA(g,n,g(g,n+1)+g(g,n+2)),f(f,1))"), "#NUM!");
}
