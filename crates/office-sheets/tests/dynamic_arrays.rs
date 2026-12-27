//! Formulas that fill more cells than their own: typing, resizing, blocking, undoing, moving and
//! saving them.
use office_core::model::{CellRef, Kind, Range, Spilled, Value};
use office_core::opc::Package;
use office_sheets::view::SheetsView;

fn at(s: &str) -> CellRef {
    CellRef::parse(s).unwrap()
}

fn book(inputs: &[(&str, &str)]) -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_now(46000.0);
    set(&mut v, inputs);
    v
}

fn set(v: &mut SheetsView, inputs: &[(&str, &str)]) {
    inputs.iter().for_each(|(cell, text)| v.set_input(0, at(cell), text));
}

/// What a range shows: columns by spaces, rows by bars, and `.` for an empty cell.
fn shown(v: &SheetsView, range: &str) -> String {
    let r = Range::parse(range).unwrap();
    let cell = |row, col| {
        let text = v.cell_info(0, CellRef::new(row, col)).display;
        if text.is_empty() {
            ".".to_string()
        } else {
            text
        }
    };
    let row = |row| (r.start.col..=r.end.col).map(|col| cell(row, col)).collect::<Vec<_>>().join(" ");
    (r.start.row..=r.end.row).map(row).collect::<Vec<_>>().join("|")
}

fn formula(v: &SheetsView, cell: &str) -> String {
    v.cell_info(0, at(cell)).input
}

fn part(bytes: &[u8], name: &str) -> String {
    String::from_utf8(Package::read(bytes).unwrap().part(name).unwrap().to_vec()).unwrap()
}

#[test]
fn a_result_fills_cells_and_follows_what_it_reads() {
    let mut v = book(&[
        ("A1", "3"),
        ("A2", "1"),
        ("A3", "2"),
        ("C1", "=SORT(FILTER(A1:A9,A1:A9>1))"),
        ("E1", "=SUM(C1:C9)"),
        ("F1", "=COUNT(C1#)"),
    ]);
    assert_eq!(shown(&v, "C1:F3"), "2 . 5 2|3 . . .|. . . .");
    // Longer, then shorter: what reads the cells it came to or left is worked out again.
    set(&mut v, &[("A4", "9"), ("A5", "4")]);
    assert_eq!(shown(&v, "C1:F5"), "2 . 18 4|3 . . .|4 . . .|9 . . .|. . . .");
    set(&mut v, &[("A1", ""), ("A5", "0")]);
    assert_eq!(shown(&v, "C1:F4"), "2 . 11 2|9 . . .|. . . .|. . . .");
    // One array feeding another, and that one a third.
    set(&mut v, &[("H1", "=SEQUENCE(A2)"), ("I1", "=H1#*10"), ("J1", "=SUM(I1#)")]);
    set(&mut v, &[("A2", "4")]);
    assert_eq!(shown(&v, "H1:J5"), "1 10 100|2 20 .|3 30 .|4 40 .|. . .");
    set(&mut v, &[("A2", "2")]);
    assert_eq!(shown(&v, "H1:J3"), "1 10 30|2 20 .|. . .");
    assert!(v.undo());
    assert_eq!(shown(&v, "H1:J5"), "1 10 100|2 20 .|3 30 .|4 40 .|. . .");
}

#[test]
fn something_in_the_way_stops_it_until_its_gone() {
    let mut v = book(&[("B3", "x"), ("B1", "=SEQUENCE(4)"), ("D1", "=IFERROR(SUM(B1:B4),\"no\")")]);
    assert_eq!(shown(&v, "B1:D4"), "#SPILL! . no|. . .|x . .|. . .");
    set(&mut v, &[("B3", "")]);
    assert_eq!(shown(&v, "B1:D4"), "1 . 10|2 . .|3 . .|4 . .");
    // Typing over a cell it fills, and taking that back.
    set(&mut v, &[("B2", "5")]);
    assert_eq!(shown(&v, "B1:D4"), "#SPILL! . no|5 . .|. . .|. . .");
    assert!(v.undo());
    assert_eq!(shown(&v, "B1:D4"), "1 . 10|2 . .|3 . .|4 . .");
    assert!(v.redo());
    assert_eq!(shown(&v, "B1:B4"), "#SPILL!|5|.|.");
    assert!(v.undo());
    // Emptying one does nothing, and neither does leaving it as it was.
    v.clear(0, Range::parse("B2:B3").unwrap());
    assert_eq!(shown(&v, "B1:B4"), "1|2|3|4");
    set(&mut v, &[("B2", "2")]);
    assert_eq!(shown(&v, "B1:B4"), "1|2|3|4");
    // Another array is in the way too, and a merge.
    set(&mut v, &[("A3", "=SEQUENCE(1,3)")]);
    assert_eq!(shown(&v, "A1:C4"), ". 1 .|. 2 .|#SPILL! 3 .|. 4 .", "the first in the sheet has it");
    set(&mut v, &[("E3", "=SEQUENCE(1,2)"), ("F2", "=SEQUENCE(2)")]);
    assert_eq!(shown(&v, "E2:F3"), ". 1|#SPILL! 2", "typed first or not");
    set(&mut v, &[("B1", "7")]);
    assert_eq!(shown(&v, "A1:C4"), ". 7 .|. . .|1 2 3|. . .");
    v.toggle_merge(0, Range::parse("B3:C4").unwrap());
    assert_eq!(shown(&v, "A3:C3"), "#SPILL! . .");
    v.toggle_merge(0, Range::parse("B3:B3").unwrap());
    assert_eq!(shown(&v, "A3:C3"), "1 2 3");
    // Off the sheet's edge.
    set(&mut v, &[("A1048576", "=SEQUENCE(2)")]);
    assert_eq!(shown(&v, "A1048576:A1048576"), "#SPILL!");
}

#[test]
fn deleting_the_formula_empties_what_it_filled() {
    let mut v = book(&[("A1", "=SEQUENCE(3)"), ("C1", "=SUM(A:A)")]);
    set(&mut v, &[("A1", "")]);
    assert_eq!(shown(&v, "A1:C3"), ". . 0|. . .|. . .");
    assert!(v.undo());
    assert_eq!(shown(&v, "A1:C3"), "1 . 6|2 . .|3 . .");
    set(&mut v, &[("A1", "=5")]);
    assert_eq!(shown(&v, "A1:C3"), "5 . 5|. . .|. . .");
    assert!(v.undo());
    assert_eq!(shown(&v, "A1:C3"), "1 . 6|2 . .|3 . .");
    assert!(v.redo());
    assert_eq!(shown(&v, "A1:C3"), "5 . 5|. . .|. . .");
}

#[test]
fn one_that_reads_what_it_fills_comes_to_rest() {
    // Each would make itself longer for ever.
    let v = book(&[("A1", "=SEQUENCE(COUNT(A2:A99)+2)"), ("C1", "=SEQUENCE(COUNT(E1:E99)+1)"), ("E1", "=SEQUENCE(COUNT(C1:C99)+1)")]);
    for cell in ["A1", "C1", "E1"] {
        assert!(["#SPILL!", "0", "1"].contains(&v.cell_info(0, at(cell)).display.as_str()), "{}", shown(&v, "A1:E5"));
    }
}

#[test]
fn rows_and_columns_move_it_whole() {
    let mut v = book(&[("B2", "=SEQUENCE(3)"), ("D2", "=SUM(B2:B4)")]);
    v.shift_rows(0, 0, 2);
    assert_eq!(shown(&v, "B1:D7"), ". . .|. . .|. . .|1 . 6|2 . .|3 . .|. . .");
    // Through the middle of it: Excel moves only the formula's cell.
    v.shift_rows(0, 4, 1);
    assert_eq!(shown(&v, "B4:D7"), "1 . 6|2 . .|3 . .|. . .");
    v.shift_cols(0, 0, 1);
    assert_eq!(shown(&v, "B4:E6"), ". 1 . 6|. 2 . .|. 3 . .");
    v.shift_rows(0, 3, -1);
    assert_eq!(shown(&v, "C3:E6"), ". . .|. . .|. . .|. . .", "its row deleted");
    for _ in 0..4 {
        assert!(v.undo());
    }
    assert_eq!(shown(&v, "B2:D5"), "1 . 6|2 . .|3 . .|. . .");
}

#[test]
fn copies_are_arrays_too() {
    let mut v = book(&[("A1", "1"), ("A2", "2"), ("B1", "=A1:A2*2")]);
    let source = Range::parse("B1:B2").unwrap();
    let (text, held) = v.copy(0, source, None);
    v.paste(0, Range::parse("C1").unwrap(), &text, held);
    assert_eq!(formula(&v, "C1"), "=B1:B2*2");
    assert_eq!(shown(&v, "A1:C3"), "1 2 4|2 4 8|. . .");
    // Its values alone, from cells without the formula.
    let (text, held) = v.copy(0, Range::parse("B2").unwrap(), None);
    v.paste(0, Range::parse("E1").unwrap(), &text, held);
    assert_eq!((formula(&v, "E1"), shown(&v, "E1:E2")), ("4".into(), "4|.".into()));
}

#[test]
fn it_saves_as_excel_does() {
    let mut v = book(&[
        ("A1", "=SEQUENCE(2,2)"),
        ("D1", "=SUM(A1#)"),
        ("E1", "=XLOOKUP(1,A1:A2,B1:B2)"),
        ("F1", "x"),
        ("F2", "=LET(n,2,TAKE(A1#,n))"),
    ]);
    set(&mut v, &[("G3", "in the way")]);
    let bytes = v.save().unwrap();
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    for wanted in [
        r#"<c cm="1" r="A1"><f t="array" ref="A1:B2">_xlfn.SEQUENCE(2,2)</f><v>1</v></c><c r="B1"><v>2</v></c>"#,
        r#"<f t="array" ref="D1">SUM(_xlfn.ANCHORARRAY(A1))</f><v>10</v>"#,
        r#"<c r="E1"><f>_xlfn.XLOOKUP(1,A1:A2,B1:B2)</f>"#,
        r#"<f t="array" ref="F2">_xlfn.LET(_xlpm.n,2,_xlfn.TAKE(_xlfn.ANCHORARRAY(A1),_xlpm.n))</f><v>#VALUE!</v>"#,
    ] {
        assert!(sheet.contains(wanted), "{wanted}\n{sheet}");
    }
    let metadata = part(&bytes, "xl/metadata.xml");
    assert!(metadata.contains(r#"<xda:dynamicArrayProperties fDynamic="1" fCollapsed="0"/>"#), "{metadata}");
    assert!(metadata.contains(r#"<cellMetadata count="1"><bk><rc t="1" v="0"/></bk></cellMetadata>"#), "{metadata}");
    assert!(Package::read(&bytes).unwrap().content_type("xl/metadata.xml").unwrap().ends_with("sheetMetadata+xml"));
    assert!(part(&bytes, "xl/_rels/workbook.xml.rels").contains("relationships/sheetMetadata"));
    assert!(part(&bytes, "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#), "for the one that's blocked");

    let mut back = SheetsView::open_with_now(&bytes, "back.xlsx", Some(46000.0)).unwrap();
    assert_eq!(shown(&back, "A1:G3"), shown(&v, "A1:G3"));
    assert_eq!(formula(&back, "F2"), "=LET(n,2,TAKE(A1#,n))");
    // The cells it fills are still its own.
    set(&mut back, &[("G3", ""), ("A1", "=SEQUENCE(1,2)")]);
    assert_eq!(shown(&back, "A1:G3"), "1 2 . 3 2 x .|. . . . . 1 2|. . . . . . .");
    let again = part(&back.save().unwrap(), "xl/metadata.xml");
    assert_eq!(again, metadata, "once is enough");
}

#[test]
fn formulas_from_before_keep_taking_one_value() {
    let mut v = book(&[("A1", "1"), ("A2", "2"), ("B1", "=@A1:A2*2"), ("B2", "=@A1:A2*2")]);
    assert_eq!((shown(&v, "A1:B3"), formula(&v, "B2")), ("1 2|2 4|. .".into(), "=@A1:A2*2".into()));
    let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(sheet.contains(r#"<c r="B2"><f>A1:A2*2</f><v>4</v></c>"#), "{sheet}");
    set(&mut v, &[("D2", "=@A1:A2")]);
    assert_eq!((shown(&v, "D1:D3"), formula(&v, "D2")), (".|2|.".into(), "=@A1:A2".into()));
    // Copied, it's still the row it's in.
    let (text, held) = v.copy(0, Range::parse("B1").unwrap(), None);
    v.paste(0, Range::parse("C2").unwrap(), &text, held);
    assert_eq!(formula(&v, "C2"), "=@B2:B3*2");
    assert_eq!(shown(&v, "C2:C3"), "8|.");
}

#[test]
fn totals_leave_out_what_a_filter_hides() {
    let mut v = book(&[("A1", "Qty"), ("A2", "1"), ("A3", "2"), ("A4", "3"), ("C1", "=SUBTOTAL(9,A2:A4)"), ("C2", "=SUM(A2:A4)")]);
    set(&mut v, &[("C3", "=AGGREGATE(9,5,A2:A4)"), ("C4", "=SUBTOTAL(9,A2:A4,C1:C3)")]);
    assert_eq!(shown(&v, "C1:C4"), "6|6|6|12", "and other totals");
    v.toggle_filter(0, Range::parse("A1:A4").unwrap()).unwrap();
    v.set_filter(0, at("A1"), &["2".into()], None).unwrap();
    assert_eq!(shown(&v, "C1:C2"), "4|6");
    v.clear_filter(0, at("A1")).unwrap();
    assert_eq!(shown(&v, "C1:C3"), "6|6|6");
}

/// What `formula` shows in Z1 and the cells it fills, up to four each way.
fn result(v: &mut SheetsView, formula: &str) -> String {
    set(v, &[("Z1", formula)]);
    let rows = shown(v, "Z1:AC4");
    let rows: Vec<&str> = rows.split('|').map(|r| r.trim_end_matches([' ', '.'])).collect();
    let last = rows.iter().rposition(|r| !r.is_empty()).map_or(0, |i| i + 1);
    rows[..last].join("|")
}

fn check(inputs: &[(&str, &str)], cases: &[(&str, &str)]) {
    let mut v = book(inputs);
    let wrong: Vec<String> = cases
        .iter()
        .map(|(formula, wanted)| (formula, wanted, result(&mut v, formula)))
        .filter(|(_, wanted, got)| got != *wanted)
        .map(|(formula, wanted, got)| format!("{formula} gave {got}, not {wanted}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn several_areas_at_once_arent_an_array() {
    let mut v = book(&[("A1", "10"), ("B1", "20"), ("A2", "30"), ("B2", "40"), ("C1", "5"), ("E2", "keep")]);
    set(&mut v, &[("D1", "=(C1,A1:B2)")]);
    assert_eq!(shown(&v, "D1:E3"), "#VALUE! .|. keep|. .");
    let data = [("A1", "10"), ("B1", "20"), ("A2", "30"), ("B2", "40"), ("C1", "5")];
    check(&data, &[("=TAKE((A1:B2,C1),3,2)", "#VALUE!"), ("=SORT((A1:B2,C1),2)", "#VALUE!"), ("=SUM((A1:B2,C1))", "105")]);
    // Nor is one of areas as wide as each other, or in anything that works on arrays.
    let cases = [
        ("=(A1:A2,C1:C2)", "#VALUE!"),
        ("=(A1:B2,C1)+1", "#VALUE!"),
        ("=IF((A1:B2,C1),1,2)", "#VALUE!"),
        ("=ABS((A1:B2,C1))", "#VALUE!"),
        // Those that take several.
        ("=LARGE((A1:B2,C1),2)", "30"),
        ("=MEDIAN((A1:B2,C1))", "20"),
        ("=COUNT((A1:B2,C1:C2))", "5"),
        ("=RANK(5,(A1:B2,C1))", "5"),
        ("=AND((A1:B2,C1))", "TRUE"),
        ("=LET(u,(A1:B2,C1),SUM(u))", "105"),
        ("=AREAS((A1:B2,C1))", "2"),
        ("=INDEX((A1:B2,C1),1,1,2)", "5"),
    ];
    check(&data, &cases);
}

#[test]
fn a_choice_gives_what_it_chose_whole() {
    let data = [("A1", "1"), ("B1", "10"), ("B2", "20"), ("B3", "30"), ("C1", "100"), ("C2", "200"), ("C3", "300")];
    let cases = [
        ("=SUM(IF(A1>0,B1:B3,C1:C3))", "60"),
        ("=SUM(CHOOSE(2,B1:B3,C1:C3))", "600"),
        ("=SUM(IFERROR(1/0,B1:B3))", "60"),
        ("=SUM(IFNA(#N/A,B1:B3))", "60"),
        ("=SUM(IFS(A1=2,C1:C3,TRUE,B1:B3))", "60"),
        ("=SUM(SWITCH(A1,1,B1:B3,C1:C3))", "60"),
        ("=IFS(TRUE,B1:B3)", "10|20|30"),
        ("=SWITCH(1,1,B1:B3)", "10|20|30"),
        ("=TYPE(LET(x,1,IFS(x=1,10)))", "1"),
        ("=IF({TRUE;FALSE;FALSE},{10;20},{100;200;300})", "10|200|300"),
        ("=IF({TRUE;FALSE},1/0,5)", "#DIV/0!|5"),
        ("=IFS({TRUE;FALSE},1,{FALSE;TRUE},2)", "1|2"),
        ("=IFS({TRUE;FALSE},1)", "1|#N/A"),
        ("=SWITCH({1;2;3},1,\"a\",2,\"b\")", "a|b|#N/A"),
        ("=SWITCH({1;2;3},1,\"a\",2,\"b\",\"c\")", "a|b|c"),
        ("=CHOOSE({1,2},B1:B2,C1:C2)", "10 100|20 200"),
        ("=IFERROR(B1:B3/{1;0;1},\"-\")", "10|-|30"),
        // Only what's chosen is worked out.
        ("=LET(f,LAMBDA(self,n,IFS(n<=0,0,TRUE,n+self(self,n-1))),f(f,5))", "15"),
        ("=LET(f,LAMBDA(self,n,SWITCH(n,0,0,n+self(self,n-1))),f(f,5))", "15"),
    ];
    check(&data, &cases);
    // It's the range itself, for what wants one. IFERROR gives only values.
    let mut v = book(&data);
    for (cell, wanted) in [("Z2", "20"), ("Z5", "#VALUE!")] {
        for formula in
            ["=SUM(@IF(A1>0,B1:B3,C1:C3))", "=LET(x,1,@IF(x>0,B1:B3,C1:C3))", "=SUM(@CHOOSE(1,B1:B3,C1:C3))", "=SUM(@LET(x,B1:B3,x))"]
        {
            set(&mut v, &[(cell, formula)]);
            assert_eq!(shown(&v, cell), wanted, "{formula} in {cell}");
        }
    }
    let cases = [
        ("=ROW(IF(TRUE,B1:B3,C1:C3))", "1|2|3"),
        ("=COLUMN(CHOOSE(2,B1:B3,C1:C3))", "3"),
        ("=ROW(LET(x,B1:B3,x))", "1|2|3"),
        ("=ROW(LET(x,1,IF(x=1,B2,C1)))", "2"),
        ("=ROW(IF(TRUE,5,B1))", "#VALUE!"),
        ("=SEQUENCE(2)+@IF(TRUE,,5)", "1|2"),
        ("=ROW(IF(TRUE,,B1))", "#VALUE!"),
        ("=SUM(B1:IF(TRUE,B3,C3))", "60"),
        ("=ISREF(IF(TRUE,B1,C1))", "TRUE"),
        ("=ISREF(IFERROR(B1,C1))", "FALSE"),
        ("=ISREF(IFERROR(1/0,C1))", "FALSE"),
        ("=SUM(B1:IFERROR(1/0,C1))", "#VALUE!"),
    ];
    check(&data, &cases);
    // In a formula from before too, where one alone is still the row it's in.
    let mut v = book(&data);
    set(&mut v, &[("D2", "=@IF(A1>0,B1:B3,C1:C3)"), ("D5", "=SUM(IF(A1>0,B1:B3,C1:C3))")]);
    let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(sheet.contains(r#"<c r="D5"><f>SUM(IF(A1&gt;0,B1:B3,C1:C3))</f><v>60</v></c>"#), "{sheet}");
    assert_eq!(shown(&v, "D2:D3"), "20|.");
}

#[test]
fn a_blank_in_an_array_isnt_left_out() {
    let cases = [
        ("=LOG(100,A1:B1)", "2 #NUM!"),
        ("=FIXED(12.345,A1:B1)", "12.3450000000 12"),
        ("=WEEKDAY(DATE(2026,1,1),A1:B1)", "#NUM! #NUM!"),
        ("=A1:B1&\"\"", "10"),
        ("=LET(f,LAMBDA(x,x+1),ISBLANK(f))", "FALSE"),
        ("=LET(f,LAMBDA(x,x+1),ABS(f))", "#VALUE!"),
        ("=LET(f,LAMBDA(x,x+1),ISERROR(f))", "FALSE"),
        ("=LET(f,LAMBDA(x,x+1),ISERR(f))", "FALSE"),
        ("=LET(f,LAMBDA(x,x+1),ERROR.TYPE(f))", "#N/A"),
        ("=XLOOKUP({\"a\";\"b\"},{\"x\";\"y\"},{1;2},{\"missA\";\"missB\"})", "missA|missB"),
        ("=XLOOKUP(A1:A1,{\"x\";\"y\"},{1;2},{\"missA\";\"missB\"})", "missA|missB"),
        ("=XLOOKUP(LET(k,\"a\",k),{\"x\";\"y\"},{1;2},{\"missA\";\"missB\"})", "missA|missB"),
        ("=XLOOKUP({\"a\";\"b\"},{\"x\";\"y\"},{1;2},{\"m1\",\"m2\"})", "m1 m2|m1 m2"),
    ];
    check(&[("A1", "10")], &cases);
}

#[test]
fn odd_inputs_are_errors() {
    let data = [("A1", "1"), ("A3", "3"), ("C1", "=1/0"), ("D1", "=A1+1")];
    let cases = [
        ("=REGEXTEST(\"a\",\"[[:]\")", "FALSE"),
        ("=FORECAST.ETS(10,{1,2,3},{0,1,1E30})", "#NUM!"),
        ("=FORECAST.ETS(1E20,{1,2,3,4},{1,2,3,4})", "#NUM!"),
        ("=FORECAST.ETS.CONFINT(1000000000,{1,2,3,4},{1,2,3,4})", "#NUM!"),
        ("=GROUPBY(A1:A3,A1:A3,SUM,0,1,4294967296,,1)", "#VALUE!"),
        ("=ROUND(CUMIPMT(1E-10,1000000000,1000,1,1000000000,0),2)", "-50.83"),
        // Too many payments to add up one by one, at the end and the start of each period.
        ("=ROUND(CUMIPMT(0.0001,200000,1000,1,200000,0),4)", "-19000"),
        ("=ROUND(CUMIPMT(0.0001,200000,1000,1,200000,1),4)", "-18998.0002"),
        ("=ROUND(SUM(CUMIPMT(0.0001,200000,1000,{1,99999},{99998,200000},1)),4)", "-18998.0002"),
        ("=ROUND(CUMPRINC(0.0001,200000,1000,1,200000,1),4)", "-1000"),
        ("=ROUND(CUMPRINC(1E-5,200000,1000,2,200000,1)-SUM(CUMPRINC(1E-5,200000,1000,{2,100001},{100000,200000},1)),4)", "0"),
        ("=REGEXEXTRACT(\"a1 b2 c3\",\"\\d+\",1)", "1 2 3"),
        ("=FORMULATEXT(C1:D1)", "=1/0 =A1+1"),
        ("=ISFORMULA(B1:C1)", "FALSE TRUE"),
        ("=SERIESSUM(2,0,1,A1:A3)", "13"),
        ("=SERIESSUM(2,0,1,C1:C1)", "#DIV/0!"),
        ("=ADDRESS(0,1,1,FALSE)", "#VALUE!"),
        ("=ADDRESS(1,1,1,TRUE,)", "$A$1"),
        ("=ADDRESS(1,1,1,TRUE,\"\")", "$A$1"),
        ("=ADDRESS(0,-2,4,FALSE)", "RC[-2]"),
        ("=ARABIC(\"-\")", "#VALUE!"),
        ("=ROUND(12,-1E100)", "0"),
        ("=OFFSET(A1,1E308,1)", "#REF!"),
        ("=ISNUMBER(BETA.INV(0.5,1E16,1))", "TRUE"),
        // Too many to add up one by one.
        ("=ROUND(HYPGEOM.DIST(1E17,2E17,2E17,4E17,TRUE),6)", "0.5"),
        ("=ROUND(HYPGEOM.DIST(900,1000,1000,1000000,TRUE),6)", "1"),
        ("=ROUND(HYPGEOM.DIST(30,100,400,1000,TRUE),10)", "0.019323401"),
        ("=ROUND(HYPGEOM.DIST(45,100,400,1000,TRUE)-SUM(HYPGEOM.DIST(SEQUENCE(46,,0),100,400,1000,FALSE)),12)", "0"),
        // What Microsoft's page for it says.
        ("=TAKE(A1:A3,0)", "#CALC!"),
        ("=LET(x,A1:B5,ROWS(_xlfn._TRO_ALL(x)))", "3"),
    ];
    check(&data, &cases);
}

#[test]
fn a_hash_is_only_for_what_fills_cells() {
    let mut v = book(&[("A1", "5"), ("A2", "6"), ("A3", "7"), ("B1", "=SEQUENCE(3)")]);
    assert_eq!(result(&mut v, "=A1#"), "#REF!");
    assert_eq!(result(&mut v, "=SUM(A1:B1#)"), "24");
    assert_eq!(formula(&v, "Z1"), "=SUM(A1:B1#)");
    v.rename_sheet(0, "v1.0");
    set(&mut v, &[("Z1", "=SUM('v1.0'!A1:.B5)")]);
    assert_eq!((shown(&v, "Z1"), formula(&v, "Z1")), ("24".into(), "=SUM('v1.0'!A1:.B5)".into()));
}

#[test]
fn a_place_in_a_cell_can_ask_for_a_whole_row() {
    let mut v = book(&[("A1", "1"), ("B1", "10"), ("A2", "2"), ("B2", "20"), ("D1", "0"), ("E1", "=INDEX(A1:B2,D1,2)")]);
    assert_eq!(shown(&v, "E1:E2"), "10|20");
    set(&mut v, &[("D1", "2")]);
    assert_eq!(shown(&v, "E1:E2"), "20|.");
}

#[test]
fn values_of_an_array_can_be_pasted() {
    use office_sheets::view::PasteKind;
    let mut v = book(&[("B1", "=SEQUENCE(3)")]);
    for (to, kind) in [("D1", PasteKind::Values), ("F1", PasteKind::All)] {
        let (text, held) = v.copy(0, Range::parse("B1:B3").unwrap(), None);
        v.paste_as(0, Range::parse(to).unwrap(), &text, held, kind);
    }
    assert_eq!(shown(&v, "B1:F4"), "1 . 1 . 1|2 . 2 . 2|3 . 3 . 3|. . . . .");
    assert_eq!((formula(&v, "D1"), formula(&v, "D2"), formula(&v, "F1")), ("1".into(), "2".into(), "=SEQUENCE(3)".into()));
    // Pasted whole, it's one array again, and leaves nothing behind.
    set(&mut v, &[("F1", "")]);
    assert_eq!(shown(&v, "D1:F3"), "1 . .|2 . .|3 . .");
    let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(!sheet.contains(r#"r="F2""#), "{sheet}");
}

#[test]
fn errors_excel_has_no_name_for_in_files_are_saved_as_value() {
    let inputs = [
        ("A1", "1"),
        ("B2", "x"),
        ("B1", "=SEQUENCE(3)"),
        ("C1", "=B1"),
        ("D1", "=FILTER(A1:A2,A1:A2>99)"),
        ("E1", "=D1"),
        ("F1", "=PY(\"1+1\",0)"),
        ("H1", "=MAP(A1:A2,LAMBDA(x,TAKE(A1:A2,0)))"),
    ];
    let mut v = book(&inputs);
    assert_eq!(shown(&v, "B1:H1"), "#SPILL! #SPILL! #CALC! #CALC! #CONNECT! . #CALC!");
    let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
    for name in ["#SPILL!", "#CALC!", "#CONNECT!"] {
        assert!(!sheet.contains(name), "{sheet}");
    }
    assert!(sheet.contains(r#"<c r="C1" t="e"><f>B1</f><v>#VALUE!</v></c>"#), "{sheet}");
    assert!(sheet.contains("<f>_xlfn._xlws.PY("), "{sheet}");
}

#[test]
fn emptying_a_filled_cell_isnt_a_step() {
    let mut v = book(&[("B1", "=SEQUENCE(3)")]);
    v.clear(0, Range::parse("B2:B3").unwrap());
    assert!(v.undo(), "typing it");
    assert!(!v.undo(), "nothing else");
    assert!(v.redo());
    v.clear(0, Range::parse("B2:B3").unwrap());
    set(&mut v, &[("B1", "")]);
    let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(!sheet.contains(r#"r="B2""#), "{sheet}");
}

#[test]
fn a_collapsed_arrays_mark_isnt_used() {
    let bytes = book(&[("A1", "=SEQUENCE(2)")]).save().unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    let collapsed = part(&bytes, "xl/metadata.xml").replace(r#"fCollapsed="0""#, r#"fCollapsed="1""#);
    pkg.replace("xl/metadata.xml", collapsed.into_bytes()).unwrap();
    let mut v = SheetsView::open_with_now(&pkg.to_bytes().unwrap(), "x.xlsx", Some(46000.0)).unwrap();
    set(&mut v, &[("C1", "=SEQUENCE(3)")]);
    let saved = v.save().unwrap();
    assert!(part(&saved, "xl/worksheets/sheet1.xml").contains(r#"<c cm="2" r="C1">"#));
    let metadata = part(&saved, "xl/metadata.xml");
    let (first, second) = (metadata.find(r#"fCollapsed="1""#), metadata.find(r#"fCollapsed="0""#));
    assert!(first.is_some() && first < second, "{metadata}");
    assert!(metadata.contains(r#"<rc t="1" v="0"/></bk><bk><rc t="1" v="1"/></bk></cellMetadata>"#), "{metadata}");
}

#[test]
fn a_name_can_be_several_lookups() {
    let data = [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "10"), ("B2", "20"), ("B3", "30")];
    let cases = [
        ("=LET(x,XLOOKUP(A1:A2,A1:A3,B1:B3),SUM(x))", "30"),
        ("=LET(x,INDEX(B1:B3,{1;2}),SUM(x))", "30"),
        ("=LAMBDA(x,SUM(x))(XLOOKUP(A1:A2,A1:A3,B1:B3))", "30"),
        ("=MAP(XLOOKUP(A1:A2,A1:A3,B1:B3),LAMBDA(x,x+1))", "11|21"),
        ("=MAP(XLOOKUP(4,A1:A3,B1:B3,5),LAMBDA(x,x+1))", "6"),
        // One is still a cell.
        ("=LET(n,2,x,INDEX(B1:B3,n),ROW(x))", "2"),
        ("=LET(n,2,SUM(B1:INDEX(B1:B3,n)))", "30"),
        ("=LARGE(B1:B3,ROW(INDIRECT(\"1:3\")))", "30|20|10"),
        ("=ROW(OFFSET(B1,0,0,3,1))", "1|2|3"),
        ("=COLUMN(OFFSET(B1,0,0,1,2))", "2 3"),
    ];
    check(&data, &cases);
}

#[test]
fn an_at_takes_one_cell_of_what_a_function_gives() {
    let formulas = ["=@INDEX($B$1:$B$3,0)", "=@OFFSET($B$1,0,0,3,1)", "=@INDIRECT(\"B1:B3\")"];
    for typed in formulas {
        let mut v = book(&[("B1", "10"), ("B2", "20"), ("B3", "30"), ("E2", typed), ("E5", typed)]);
        assert_eq!((shown(&v, "E2:E3"), formula(&v, "E2")), ("20|.".into(), typed.into()));
        assert_eq!(shown(&v, "E5"), "#VALUE!");
        let mut v = SheetsView::open_with_now(&v.save().unwrap(), "x.xlsx", Some(46000.0)).unwrap();
        assert_eq!(formula(&v, "E2"), typed);
        let (text, held) = v.copy(0, Range::parse("E2").unwrap(), None);
        v.paste(0, Range::parse("F2").unwrap(), &text, held);
        assert_eq!((shown(&v, "F1:F3"), formula(&v, "F2")), (".|20|.".into(), typed.into()));
    }
}

#[test]
fn what_reads_by_address_follows_an_array() {
    let mut v = book(&[("C1", "=SUM(INDIRECT(\"A1:A3\"))"), ("D1", "=INDIRECT(\"A2\")"), ("B1", "1"), ("A1", "=SEQUENCE(B1)")]);
    assert_eq!(shown(&v, "C1:D1"), "1 0");
    set(&mut v, &[("B1", "3")]);
    assert_eq!(shown(&v, "A1:D3"), "1 3 6 2|2 . . .|3 . . .");
    set(&mut v, &[("B1", "2")]);
    assert_eq!(shown(&v, "C1:D1"), "3 2");
}

#[test]
fn filling_an_array_right_makes_another() {
    let mut v = book(&[("A1", "=SEQUENCE(3)")]);
    assert!(v.autofill(0, Range::parse("A1:A3").unwrap(), Range::parse("A1:B3").unwrap()));
    assert_eq!((shown(&v, "A1:B3"), formula(&v, "B1")), ("1 1|2 2|3 3".into(), "=SEQUENCE(3)".into()));
    set(&mut v, &[("B1", "")]);
    assert_eq!(shown(&v, "A1:B3"), "1 .|2 .|3 .");
}

#[test]
fn big_and_deep_groups_come_to_an_end() {
    let cases = [
        ("=ROWS(GROUPBY(SEQUENCE(40000),SEQUENCE(40000),SUM,0,0))", "40000"),
        ("=ROWS(GROUPBY(SEQUENCE(40000),SEQUENCE(40000),PERCENTOF,0,0))", "40000"),
        ("=SUM(DROP(GROUPBY(SEQUENCE(4),SEQUENCE(4),PERCENTOF,0,0),0,1))", "1"),
        ("=ISERROR(ROWS(GROUPBY(SEQUENCE(1,12000),1,SUM,0,0)))", "TRUE"),
        ("=CHOOSEROWS({1,2},{1;1})", "1 2|1 2"),
        ("=CHOOSECOLS({1,2,3;4,5,6},{1,3})", "1 3|4 6"),
        ("=CHOOSECOLS({1,2,3;4,5,6},-1,{1;2})", "3 1 2|6 4 5"),
        ("=GROUPBY({\"a\",1;\"b\",2;\"a\",2},{5;6;7},SUM,0,0,{-2,1})", "a 2 7|a 1 5|b 2 6"),
        ("=GROUPBY({\"a\",1;\"b\",2;\"a\",2},{5;6;7},SUM,0,0,{-1,2})", "b 2 6|a 1 5|a 2 7"),
        ("=PIVOTBY({\"a\";\"b\"},{1;2},{5;6},SUM,0,0,{-1},0,{-1})", ". 2 1|b 6|a . 5"),
        ("=AGGREGATE(14,6,A1:B2,{1;2})", "40|30"),
        ("=AGGREGATE(9,6,A1:B1,A2:B2)", "100"),
        ("=SUM(CHOOSEROWS(SEQUENCE(1,1000),SEQUENCE(1500,1,1,0)))", "#NUM!"),
        ("=ROWS(CHOOSEROWS(SEQUENCE(1,1000),SEQUENCE(1500,1,1,0)))", "#NUM!"),
        ("=ISNUMBER(LET(pop,2^75,nn,pop-2^54,HYPGEOM.DIST(nn/pop*nn,nn,nn,pop,TRUE)))", "TRUE"),
        ("=SUMIFS((C1,A1:B2),A1:A3,\">0\")", "#VALUE!"),
        ("=SUMIFS((C1,A1:B2),(C1,A1:B2),\">10\")", "90"),
    ];
    check(&[("A1", "10"), ("B1", "20"), ("A2", "30"), ("B2", "40"), ("C1", "5")], &cases);
}

const HISTORY: &str = "_xlfn.STOCKHISTORY(\"MSFT\",45000,45002,0,0,1)";

/// A workbook Excel saved with a formula Writan can't work out, in A1 with what it fills.
fn with_history() -> Vec<u8> {
    saved_by_excel(&[("A1", "=SEQUENCE(3)"), ("C1", "=SUM(A1:A3)"), ("E1", "=SORT(A1#,,-1)")], HISTORY)
}

/// A workbook with `formula` where SEQUENCE(3) was, and what that came to.
fn saved_by_excel(inputs: &[(&str, &str)], formula: &str) -> Vec<u8> {
    let bytes = book(inputs).save().unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    let own = sheet.replace("_xlfn.SEQUENCE(3)", formula);
    assert_ne!(own, sheet);
    pkg.replace("xl/worksheets/sheet1.xml", own.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

#[test]
fn an_array_only_excel_works_out_keeps_its_cells() {
    let open = || SheetsView::open_with_now(&with_history(), "x.xlsx", Some(46000.0)).unwrap();
    let all = "1 . 6 . 3|2 . . . 2|3 . . . 1";
    let mut v = open();
    assert_eq!(shown(&v, "A1:E3"), all);
    v.shift_rows(0, 9, 1);
    v.shift_cols(0, 20, 1);
    assert_eq!(shown(&v, "A1:E3"), all);
    v.shift_rows(0, 0, 2);
    assert_eq!(shown(&v, "A3:E5"), all);
    let saved = v.save().unwrap();
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains(r#"ref="A3:A5""#) && !sheet.contains("held"), "{sheet}");
    assert_eq!(shown(&SheetsView::open_with_now(&saved, "x.xlsx", Some(46000.0)).unwrap(), "A3:E5"), all);
    while v.undo() {}
    assert_eq!(shown(&v, "A1:E3"), all);

    // Replaced, and put back.
    let mut v = open();
    set(&mut v, &[("A1", "7")]);
    assert_eq!(shown(&v, "A1:C3"), "7 . 7|. . .|. . .");
    assert!(v.undo());
    assert_eq!(shown(&v, "A1:E3"), all);
    // Something in its way, and gone again.
    set(&mut v, &[("A2", "x")]);
    assert_eq!(shown(&v, "A1:A3"), "#SPILL!|x|.");
    set(&mut v, &[("A2", "")]);
    assert_eq!(shown(&v, "A1:E3"), all);
}

#[test]
fn what_reads_an_array_only_excel_works_out_stays_right() {
    let formulas = [
        ("=A2", "2"),
        ("=A2:A3*2", "4|6"),
        ("=SORT(A2:A3,,-1)", "3|2"),
        ("=SORT(INDIRECT(\"A1:A3\"),,-1)", "3|2|1"),
        ("=SORT(OFFSET(B1,0,-1,3,1),,-1)", "3|2|1"),
        ("=SUM(INDIRECT(\"A2:A3\"))", "5"),
    ];
    let wanted = |rows: &str| (0..3).map(|i| rows.split('|').nth(i).unwrap_or(".")).collect::<Vec<_>>().join("|");
    for (formula, result) in formulas {
        let bytes = saved_by_excel(&[("A1", "=SEQUENCE(3)"), ("E1", formula)], HISTORY);
        let mut v = SheetsView::open_with_now(&bytes, "x.xlsx", Some(46000.0)).unwrap();
        v.shift_rows(0, 9, 1);
        assert_eq!((shown(&v, "A1:A3"), shown(&v, "E1:E3")), ("1|2|3".into(), wanted(result)), "{formula}");
        let v = SheetsView::open_with_now(&v.save().unwrap(), "x.xlsx", Some(46000.0)).unwrap();
        assert_eq!(shown(&v, "E1:E3"), wanted(result), "{formula}, saved");
    }
    // One typed since, too.
    let bytes = saved_by_excel(&[("A1", "=SEQUENCE(3)")], HISTORY);
    let mut v = SheetsView::open_with_now(&bytes, "x.xlsx", Some(46000.0)).unwrap();
    set(&mut v, &[("C1", "=SORT(A1#,,-1)"), ("D1", "=SUM(A1:A3)")]);
    assert_eq!(shown(&v, "C1:D3"), "3 6|2 .|1 .");
    v.shift_rows(0, 0, 1);
    assert_eq!(shown(&v, "A2:D4"), "1 . 3 6|2 . 2 .|3 . 1 .");
}

#[test]
fn results_come_back_whole_from_another_branch() {
    let inputs = [("B1", "1"), ("A1", "=IF(B1,SEQUENCE(3),SEQUENCE(3,1,10))"), ("C1", "=SUM(A1:A3)")];
    let mut v = SheetsView::open_with_now(&saved_by_excel(&inputs, HISTORY), "x.xlsx", Some(46000.0)).unwrap();
    assert_eq!(shown(&v, "A1:C3"), "1 1 6|2 . .|3 . .");
    set(&mut v, &[("B1", "0")]);
    assert_eq!(shown(&v, "A1:C3"), "10 0 33|11 . .|12 . .");
    assert!(v.undo());
    assert_eq!(shown(&v, "A1:C3"), "1 1 6|2 . .|3 . .");
    for (formula, all) in [("=SUM(A1#)", "6|.|."), ("=A1#", "1|2|3"), ("=SORT(A1#,,-1)", "3|2|1")] {
        let bytes = saved_by_excel(&[inputs[0], inputs[1], ("E1", formula)], HISTORY);
        let mut v = SheetsView::open_with_now(&bytes, "x.xlsx", Some(46000.0)).unwrap();
        set(&mut v, &[("B1", "0")]);
        assert!(v.undo());
        assert_eq!(shown(&v, "E1:E3"), all, "{formula}");
    }
    // Merged cells are in its way too.
    v.toggle_merge(0, Range::parse("A2:B2").unwrap());
    assert_eq!(shown(&v, "A1:A3"), "#SPILL!|.|.");
    assert!(v.undo());
    assert_eq!(shown(&v, "A1:C3"), "1 1 6|2 . .|3 . .");
}

#[test]
fn results_are_held_whatever_couldnt_be_worked_out() {
    let formulas = [
        "_xlfn.SEQUENCE(3)+0*LEN(CELL(\"filename\",B1))",
        "_xlfn.SEQUENCE(3)+0*LEN(INFO(\"system\"))",
        "_xlfn.SEQUENCE(3)+0*LEN(PHONETIC(B1))",
        "Prices",
    ];
    for formula in formulas {
        let bytes = saved_by_excel(&[("A1", "=SEQUENCE(3)"), ("B1", "漢字")], formula);
        let mut pkg = Package::read(&bytes).unwrap();
        let name = format!("</sheets><definedNames><definedName name=\"Prices\">{HISTORY}</definedName></definedNames>");
        pkg.replace("xl/workbook.xml", part(&bytes, "xl/workbook.xml").replace("</sheets>", &name).into_bytes()).unwrap();
        let mut v = SheetsView::open_with_now(&pkg.to_bytes().unwrap(), "x.xlsx", Some(46000.0)).unwrap();
        v.shift_rows(0, 9, 1);
        assert_eq!(shown(&v, "A1:A3"), "1|2|3", "{formula}");
    }
}

#[test]
fn an_at_reads_only_its_cell() {
    for typed in ["=@INDEX(B1:B3,0)", "=@OFFSET(B1,0,0,3,1)", "=@INDIRECT(\"B1:B3\")", "=SUM(@INDEX(B1:B3,0))"] {
        let v = book(&[("B1", "10"), ("B2", "20"), ("E2", typed), ("B3", "=E2+1")]);
        assert_eq!((shown(&v, "E2"), shown(&v, "B3")), ("20".into(), "21".into()), "{typed}");
    }
}

#[test]
fn arrays_come_through_whatever_theyre_in() {
    let data = [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "10"), ("B2", "20"), ("B3", "30"), ("C1", "14"), ("C2", "2"), ("C3", "3")];
    let cases = [
        ("=ROWS(XLOOKUP(A1:A2,A1:A3,B1:B3))", "2"),
        ("=ROWS(INDEX(B1:B3,{1;2}))", "2"),
        ("=INDEX(XLOOKUP(A1:A2,A1:A3,B1:B3),2)", "20"),
        ("=INDEX(INDEX(B1:B3,{1;2}),2)", "20"),
        ("=INDEX(XLOOKUP(7,A1:A3,B1:B3,B1:B2),2)", "20"),
        ("=SUM(@XLOOKUP(99,A1:A3,B1:B3,0))", "0"),
        ("=SUM(B1:XLOOKUP(2,A1:A3,B1:B3))", "30"),
        ("=OFFSET(INDIRECT(\"B1:B3\"),0,0)", "10|20|30"),
        ("=OFFSET(OFFSET(B1,0,0,3,1),0,0)", "10|20|30"),
        ("=XLOOKUP(1,A1:A3,OFFSET(B1,0,0,3,2))", "10 14"),
        ("=INDEX(OFFSET(B1,0,0,3,2),1)", "10 14"),
        ("=ROW((OFFSET(B1,0,0,3,1)))", "1|2|3"),
        ("=ROW(IF(TRUE,OFFSET(B1,0,0,3,1)))", "1|2|3"),
        ("=SUM(AGGREGATE(14,6,B1:B3,{1;2}))", "50"),
        ("=SUM(ABS(AGGREGATE(14,6,B1:B3,SEQUENCE(2))))", "50"),
        ("=AGGREGATE(C1,6,B1:B3,{1;2})", "30|20"),
        ("=AGGREGATE(14,6,B1:B3,ROW(INDIRECT(\"1:2\")))", "30|20"),
        ("=LET(x,INDEX(B1:B3,AGGREGATE(14,6,A1:A3,{1;2})),SUM(x))", "50"),
        ("=AGGREGATE(9,6,B1:B3,A1:A3)", "66"),
        ("=SUMPRODUCT(N(A1:A3>1))", "2"),
        ("=SUMPRODUCT(N(A1:A3>1),B1:B3)", "50"),
        ("=SUM(N({TRUE;TRUE;FALSE}))", "2"),
        ("=N(B1:B3)", "10"),
        ("=T({\"a\";1})", "a"),
        ("=CELL(\"width\",A1)", "8 TRUE"),
        ("=COLUMNS(PIVOTBY(SEQUENCE(300000,1,1,0),MOD(SEQUENCE(300000),15000),SEQUENCE(300000),SUM,0,0,,0))", "15001"),
        ("=SUM(DROP(PIVOTBY({1;1;2},{1;2;1},{5;6;7},PERCENTOF,0,0,,0,,,3),1,1))", "2"),
    ];
    check(&data, &cases);
    let days = [
        ("=NETWORKDAYS.INTL(45000,45002,\"1111111\")", "0"),
        ("=NETWORKDAYS.INTL(45000,45002,{1;7})", "3|2"),
        // Whole arrays even in a formula that isn't one.
        ("=MATCH(1,(A1:A3=2)*1,0)", "2"),
        ("=MATCH(1,(A1:A3=2)*(B1:B3=20),0)", "2"),
        ("=COLUMNS(A1:A3&\"x\")", "1"),
        ("=ROWS(A1:A3&\"x\")", "3"),
        ("=VLOOKUP(\"2x\",A1:A3&\"x\",1,FALSE)", "2x"),
        ("=SLOPE(A1:A3*2,A1:A3)", "2"),
        ("=INDEX(TRANSPOSE(A1:A3*2),1,3)", "6"),
        ("=INDEX(A1:A3*2,3)", "6"),
        ("=SUMPRODUCT(INDEX(B1:B3,{1;2}))", "30"),
        ("=MATCH(20,INDEX(B1:B3,{1;2}),0)", "2"),
        ("=SUMPRODUCT(XLOOKUP(A1:A2,A1:A3,B1:B3))", "30"),
        ("=XMATCH(20,XLOOKUP(A1:A2,A1:A3,B1:B3))", "2"),
        ("=VLOOKUP(20,INDEX(B1:B3,{1;2}),1,FALSE)", "20"),
        ("=SUM(MMULT(TRANSPOSE(A1:A3*1),A1:A3*1))", "14"),
    ];
    check(&data, &days);
    check(&data, &[("=WORKDAY.INTL(45000,2,\"1111111\")", "#VALUE!")]);
}

#[test]
fn what_reads_an_array_read_by_address_follows() {
    for formula in ["=INDIRECT(\"A1:A3\")", "=OFFSET(A1,0,0,3,1)"] {
        let mut v = book(&[("B1", "1"), ("A1", "=SEQUENCE(B1)"), ("E1", formula), ("G1", "=E2")]);
        set(&mut v, &[("B1", "3")]);
        assert_eq!((shown(&v, "E1:E3"), shown(&v, "G1")), ("1|2|3".into(), "2".into()), "{formula}");
    }
}

#[test]
fn whatever_reads_a_blocked_array_reads_its_error() {
    for formula in ["=INDIRECT(\"A1:A3\")", "=OFFSET(A1,0,0,3,1)", "=A1:A3", "=SEQUENCE(3)"] {
        let mut v = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("F2", formula), ("H1", "=F2"), ("H2", "=IFERROR(F2,99)")]);
        set(&mut v, &[("H3", "=SUM(F2#)"), ("H4", "=SUM(F2:F4)")]);
        assert_eq!(shown(&v, "H1:H4"), "1|1|6|6", "{formula}");
        for text in ["block", "again"] {
            set(&mut v, &[("F3", text)]);
            assert_eq!(shown(&v, "H1:H4"), "#SPILL!|99|#SPILL!|#SPILL!", "{formula}");
        }
        set(&mut v, &[("A1", "5")]);
        assert_eq!(shown(&v, "H1:H2"), "#SPILL!|99", "{formula}");
        set(&mut v, &[("F3", ""), ("A1", "1")]);
        assert_eq!(shown(&v, "H1:H4"), "1|1|6|6", "{formula}");
    }
}

#[test]
fn whole_columns_stop_where_the_sheet_does() {
    let data = [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "10"), ("B2", "20"), ("B3", "30"), ("C1", "14"), ("C2", "2"), ("C3", "3")];
    // From the second row they'd go past the last one, which is Microsoft's own example.
    for formula in ["=VLOOKUP(A:A,A:C,2,FALSE)", "=A:A", "=SORT(A:A)", "=XLOOKUP(A:A,A:A,B:B)", "=A:A*2", "=1:1"] {
        let mut v = book(&data);
        set(&mut v, &[("E2", formula)]);
        assert_eq!(shown(&v, "E1:E6"), ".|#SPILL!|.|.|.|.", "{formula}");
    }
    // From the first they don't, and don't grow with each edit. Shorter ones fit anywhere.
    let cases = [
        ("E1", "=A:A*2", "2|4|6|.|.|."),
        ("E1", "=VLOOKUP(A:A,A:C,2,FALSE)", "10|20|30|.|.|."),
        ("E2", "=FILTER(A:A,A:A<>\"\")", ".|1|2|3|.|."),
        ("E2", "=UNIQUE(A:A)", ".|1|2|3|0|."),
        ("E2", "=@A:A", ".|2|.|.|.|."),
        ("E2", "=SUM(A:A*2)", ".|12|.|.|.|."),
    ];
    for (cell, formula, wanted) in cases {
        let mut v = book(&data);
        set(&mut v, &[(cell, formula), ("G1", "=SUM(E:E)")]);
        let total = shown(&v, "G1");
        for text in ["7", "8", "14"] {
            set(&mut v, &[("C1", text)]);
            assert_eq!(shown(&v, "E1:E6"), wanted, "{formula}");
        }
        assert_eq!(shown(&v, "G1"), total, "{formula}");
    }
    // One that reads another's.
    let mut v = book(&data);
    set(&mut v, &[("E2", "=UNIQUE(A:A)"), ("F2", "=FILTER(E:E,E:E<>\"\")"), ("C1", "5"), ("C1", "6")]);
    assert_eq!(shown(&v, "E2:F7"), "1 1|2 2|3 3|0 0|. .|. .");
}

#[test]
fn a_random_size_is_the_same_throughout() {
    let mut v = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "10"), ("B2", "20"), ("B3", "30")]);
    let formulas = [
        "=XLOOKUP(2,{1;2},SEQUENCE(RANDBETWEEN(1,2)))",
        "=XLOOKUP(3,A1:A3,TAKE(B1:B3,RANDBETWEEN(2,3)))",
        "=XLOOKUP(3,A1:A3,FILTER(B1:B3,RANDARRAY(3)>0.3))",
        "=XLOOKUP({2;3},A1:A3,TAKE(B1:B3,RANDBETWEEN(2,3)))",
    ];
    for formula in formulas {
        for _ in 0..60 {
            let got = result(&mut v, formula);
            assert!(["2", "20", "30", "#VALUE!", "20|30", "#VALUE!|#VALUE!", "#CALC!"].contains(&&*got), "{formula} gave {got}");
        }
    }
}

#[test]
fn row_numbers_are_whole_in_other_functions() {
    let cases = [
        ("=MAX(ROW(B5:D14))", "14"),
        ("=MAX(COLUMN(B5:D14))", "4"),
        ("=ADDRESS(MAX(ROW(B5:D14)),MAX(COLUMN(B5:D14)))", "$D$14"),
        ("=SUM(ROW(1:10))", "55"),
        ("=MATCH(2,ROW(1:3),0)", "2"),
        ("=XMATCH(2,ROW(A1:A3))", "2"),
        ("=SUMPRODUCT(ROW(A1:A4))", "10"),
        ("=INDEX({1,2;3,4},2)", "3 4"),
        ("=XLOOKUP(2,{1;2;3},{10,11;20,21;30,31})", "20 21"),
        ("=SUM(XLOOKUP(7,A1:A3,B1:B3,B1:B2))", "30"),
        ("=SUM(XLOOKUP(7,A1:A3,B1:B3,{12;13}))", "25"),
        ("=COLUMNS(PIVOTBY(SEQUENCE(100000,1,1,0),MOD(SEQUENCE(100000),15000),SEQUENCE(100000),PERCENTOF,0,0,,0,,,3))", "15001"),
        ("=SUM(DROP(PIVOTBY({1;1;2},HSTACK({1;1;2},{1;2;1}),{5;6;7},PERCENTOF,0,0,,0,,,3),2,1))", "2"),
    ];
    check(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "10"), ("B2", "20"), ("B3", "30")], &cases);
}

#[test]
fn pasting_over_an_array_makes_its_values_cells() {
    use office_sheets::view::PasteKind;
    let own = |v: &mut SheetsView, how: &str| {
        assert_eq!(shown(v, "A1:C3"), "1 . 6|2 . .|3 . .", "{how}");
        assert_eq!([formula(v, "A1"), formula(v, "A2")], ["1", "2"], "{how}");
        let back = SheetsView::open_with_now(&v.save().unwrap(), "x.xlsx", Some(46000.0)).unwrap();
        assert_eq!(shown(&back, "A1:C3"), "1 . 6|2 . .|3 . .", "{how}, saved");
        assert!(v.undo());
        assert_eq!((shown(v, "A1:C3"), formula(v, "A1")), ("1 . 6|2 . .|3 . .".into(), "=SEQUENCE(3)".into()), "{how}, undone");
        assert!(v.redo());
        assert_eq!([formula(v, "A1"), formula(v, "A3")], ["1", "3"], "{how}, redone");
        assert!(v.undo());
    };
    let new = book(&[("A1", "=SEQUENCE(3)"), ("C1", "=SUM(A1:A3)")]);
    let mut views = vec![new];
    let bytes = views[0].save().unwrap();
    views.push(SheetsView::open_with_now(&bytes, "x.xlsx", Some(46000.0)).unwrap());
    for v in &mut views {
        let range = Range::parse("A1:A3").unwrap();
        let (text, held) = v.copy(0, range, None);
        v.paste_as(0, range, &text, held, PasteKind::Values);
        own(v, "as values");
        v.paste(0, Range::parse("A1").unwrap(), "1\n2\n3", None);
        own(v, "as text");
    }
}

#[test]
fn whole_columns_are_told_by_what_a_formula_does() {
    let mut v = book(&[("D1", "1"), ("D2", "2"), ("D3", "3"), ("D4", "1"), ("D5", "2")]);
    v.add_sheet();
    for (cell, text) in [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "10"), ("B2", "20"), ("B3", "30")] {
        v.set_input(1, at(cell), text);
    }
    let other = v.sheets()[1].name.clone();
    let formulas = [
        "=XLOOKUP(D1:D5,S!A:A,S!B:B,\"missing\")",
        "=VLOOKUP(D1:D5,S!A:B,2,FALSE)",
        "=SUMIF(S!A:A,D1:D5,S!B:B)",
        "=LET(all,S!A:A,XLOOKUP(D1:D5,all,S!B:B))",
    ];
    for formula in formulas.map(|f| f.replace('S', &other).replace(&format!("{other}UM"), "SUM").replace(&format!("FAL{other}E"), "FALSE"))
    {
        for (cell, wanted) in [("F1", "10|20|30|10|20|."), ("F2", ".|10|20|30|10|20")] {
            set(&mut v, &[(cell, &formula)]);
            assert_eq!(shown(&v, "F1:F6"), wanted, "{formula}");
            set(&mut v, &[(cell, "")]);
        }
    }
    let data = [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "7"), ("B2", "8"), ("B3", "9")];
    let cases = [
        ("E2", "=SEQUENCE(4,1,MAX(A:A)+1)", ".|4|5|6|7|."),
        ("E2", "=LET(a,A:A,b,a*2,b)", ".|#SPILL!|.|.|.|."),
        ("E2", "=LET(a,A:A,FILTER(a,a<>\"\"))", ".|1|2|3|.|."),
        ("E2", "=CHOOSECOLS(A:B,2)", ".|#SPILL!|.|.|.|."),
        ("E1", "=CHOOSECOLS(A:B,2)", "7|8|9|.|.|."),
        ("E1", "=INDEX(A:B,,2)", "7|8|9|.|.|."),
        ("E2", "=TAKE(A:A,4)", ".|1|2|3|0|."),
        ("E2", "=TAKE(A:A,-3)", ".|0|0|0|.|."),
        ("E2", "=ROWS(TAKE(A:A,10))", ".|10|.|.|.|."),
        ("E2", "=COUNTA(UNIQUE(A:A))-1", ".|3|.|.|.|."),
        ("E2", "=MAX(IF(A:A<>\"\",ROW(A:A)))", ".|3|.|.|.|."),
        ("E2", "=MATCH(2,ROW(A:A),0)", ".|2|.|.|.|."),
        ("E2", "=FILTER(ROW(A:A),A:A<>\"\")", ".|1|2|3|.|."),
        ("E2", "=SUMPRODUCT((A:A<>\"\")*ROW(A:A))", ".|6|.|.|.|."),
        ("E2", "=MAX(ROW(A1:A1000001))", ".|#NUM!|.|.|.|."),
    ];
    for (cell, formula, wanted) in cases {
        let mut v = book(&data);
        set(&mut v, &[(cell, formula)]);
        assert_eq!(shown(&v, "E1:E6"), wanted, "{formula}");
    }
}

#[test]
fn whole_columns_are_as_long_on_every_sheet() {
    let mut v = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("C10", "x")]);
    v.add_sheet();
    for (cell, text) in [("B1", "10"), ("B2", "20"), ("B3", "30")] {
        v.set_input(1, at(cell), text);
    }
    let other = v.sheets()[1].name.clone();
    let cases = [
        ("=XLOOKUP(2,A:A,@B:B)", "20|.|."),
        ("=FILTER(@B:B,A:A<>\"\")", "10|20|30"),
        ("=SUMIFS(@B:B,A:A,2)", "20|.|."),
        ("=SUMPRODUCT(A:A,@B:B)", "140|.|."),
    ];
    for (formula, wanted) in cases {
        set(&mut v, &[("E2", &formula.replace('@', &format!("{other}!")))]);
        assert_eq!(shown(&v, "E2:E4"), wanted, "{formula}");
    }
}

#[test]
fn groups_in_groups_have_subtotals_unless_told() {
    let cases = [
        ("=TAKE(GROUPBY({1,1;1,2;2,1;2,2},{10;20;30;40},SUM,0),,-1)", "10|20|30|30"),
        ("=TAKE(GROUPBY({1,1;1,2;2,1;2,2},{10;20;30;40},SUM,0),-4,-1)", "30|40|70|100"),
        ("=TAKE(PIVOTBY({1,1;1,2;2,1;2,2},{1;1;1;1},{10;20;30;40},SUM,0),-4,-1)", "30|40|70|100"),
        ("=ROWS(GROUPBY({1,1;1,2;2,1;2,2},{10;20;30;40},SUM,0,1))", "5"),
        ("=ROWS(GROUPBY({1;2},{10;20},SUM,0))", "3"),
        (
            "=COLUMNS(PIVOTBY(SEQUENCE(100000,1,1,0),HSTACK(MOD(SEQUENCE(100000),5001),MOD(SEQUENCE(100000),2)),SEQUENCE(100000),PERCENTOF,0,0,,2,,,3))",
            "15005",
        ),
    ];
    check(&[], &cases);
}

/// OFFSET and INDEX read as far as the array's first value would say, which takes in their own cell,
/// only until it's known that something is in the array's way.
#[test]
fn what_reads_as_far_as_a_blocked_array_says_isnt_circular() {
    for formula in ["=SUM(OFFSET(A1,0,0,A2,1))", "=SUM(A1:INDEX(A1:A20,A2))"] {
        let mut v = book(&[("A2", "=SEQUENCE(3,1,9)"), ("A3", "x"), ("A5", formula), ("B5", "=A5")]);
        let wanted = "#SPILL! .|x .|. .|#SPILL! #SPILL!";
        assert_eq!(shown(&v, "A2:B5"), wanted, "{formula}");
        let mut back = SheetsView::open_with_now(&v.save().unwrap(), "x.xlsx", Some(46000.0)).unwrap();
        assert_eq!(shown(&back, "A2:B5"), wanted, "{formula}, opened");
        // Once nothing is in its way, they are.
        set(&mut back, &[("A3", "")]);
        assert_eq!(back.circular().first(), Some(&(0, at("A5"))), "{formula}, unblocked");
        v.doc_mut();
        v.set_now(46001.0);
        assert_eq!((shown(&v, "A2:B5").as_str(), v.circular()), (wanted, &[][..]), "{formula}, worked out again");
    }
}

/// Every cell with something in it: where, what it shows and what typing it again would be.
fn everything(v: &SheetsView) -> Vec<((usize, CellRef), String, String)> {
    let cells = (0..v.sheets().len()).flat_map(|s| (0..22).flat_map(move |r| (0..14).map(move |c| (s, CellRef::new(r, c)))));
    let read = cells.map(|at| (at, v.cell_info(at.0, at.1))).filter(|(_, info)| !info.input.is_empty());
    // An error with no name in files, as a value, is another one once it's saved.
    let name = |text: String| if matches!(&*text, "#SPILL!" | "#CALC!") { "#VALUE!".to_string() } else { text };
    read.map(
        |(at, info)| if info.input.starts_with('=') { (at, info.display, info.input) } else { (at, name(info.display), name(info.input)) },
    )
    .collect()
}

/// Whether an error with no name in files was pasted as a value: a formula that reads it shows another
/// one once it's saved.
fn unnamed_values(v: &SheetsView) -> bool {
    let mut cells = v.sheets().iter().flat_map(|s| &s.rows).flat_map(|r| &r.cells);
    cells.any(|c| {
        let own = c.formula.is_none() && c.spilled == Spilled::No;
        own && matches!(&c.value, Value::Error(e) if matches!(&**e, "#SPILL!" | "#CALC!"))
    })
}

/// Whatever is done around arrays, undoing and redoing it, opening the file again and working all of
/// it out from scratch show the same. Run more with `ROUNDS=2000`, others from `FIRST=1000` on.
#[test]
fn random_edits_around_arrays_hold() {
    use office_sheets::view::PasteKind;
    const FORMULAS: [&str; 26] = [
        "=SORT(Sheet2!A1:A4)",
        "=Sheet2!A1:B2",
        "=IFERROR(SUM(A1#),\"none\")",
        "=COUNTA(D1:G9)",
        "=VLOOKUP(A1:A3,A:B,COLUMN(B:B),FALSE)",
        "=SUM(E:E)",
        "=SEQUENCE(3)",
        "=SEQUENCE(2,2)",
        "=A1:A3",
        "=SORT(A1:A3,,-1)",
        "=UNIQUE(B1:B3)",
        "=FILTER(A:A,A:A>1)",
        "=INDIRECT(\"A1:A3\")",
        "=A1#",
        "=SUM(A:A)",
        "=D1:D3*2",
        "=TRANSPOSE(A1:B3)",
        "=IF(A1=1,SEQUENCE(4),5)",
        "=OFFSET(A1,0,0,A2,1)",
        "=A:A",
        "=VSTACK(A1:A3,D1:D2)",
        "=LET(x,A1:A3,x+1)",
        "=SEQUENCE(A2)",
        "=XLOOKUP(A1:A2,A1:A3,B1:B3)",
        "=GROUPBY(B1:B3,A1:A3,SUM)",
        "=@A1:A3",
    ];
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let first = number("FIRST").unwrap_or(0);
    for round in first..first + number("ROUNDS").unwrap_or(40) {
        let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % u64::from(n)) as u32
        };
        let mut v = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "b"), ("B2", "a"), ("B3", "b")]);
        v.add_sheet();
        for (cell, text) in [("A1", "10"), ("A2", "20"), ("A3", "30"), ("A4", "40"), ("B1", "x"), ("B2", "y")] {
            v.set_input(1, at(cell), text);
        }
        let mut done = Vec::new();
        for _ in 0..8 {
            let before = everything(&v);
            let mut cell = CellRef::new(next(9), next(9));
            let range = Range { start: cell, end: CellRef::new(cell.row + next(3), cell.col + next(3)) };
            let to = CellRef::new(next(9), next(9));
            let to = Range { start: to, end: to };
            let kind = next(18);
            let mut text = String::new();
            match kind {
                0..=5 => {
                    text = FORMULAS[next(26) as usize].into();
                    // One in a column it reads all of is in itself.
                    if (text.contains("A:") || text.contains("D1")) && cell.col < 3 {
                        cell.col += 5;
                    } else if text.contains("E:E") || text.contains("G9") {
                        cell.col += 8;
                    }
                    v.set_input(0, cell, &text);
                }
                6 | 7 => {
                    text = ["1", "2", "3", "x", "", "4"][next(6) as usize].into();
                    v.set_input(0, cell, &text);
                }
                8 => v.clear(0, range),
                9..=11 => {
                    let (copied, held) = v.copy(0, range, None);
                    let how = if kind == 10 { PasteKind::Values } else { PasteKind::All };
                    v.paste_as(0, to, &copied, held.filter(|_| kind != 11), how);
                }
                12 => v.shift_rows(0, cell.row, [1, -1, 2][next(3) as usize]),
                15 => v.shift_rows(1, next(6), [1, -1][next(2) as usize]),
                16 => v.set_input(1, CellRef::new(next(5), next(2)), ["5", "", "z"][next(3) as usize]),
                13 => v.shift_cols(0, cell.col, [1, -1][next(2) as usize]),
                14 => {
                    v.autofill(0, range, Range { start: range.start, end: CellRef::new(range.end.row + 2, range.end.col) });
                }
                _ => v.toggle_merge(0, range),
            }
            done.push(format!("{kind} {cell} {text} {range:?} {to:?}"));
            let after = everything(&v);
            if after != before {
                assert!(v.undo());
                assert_eq!(everything(&v), before, "round {round}, undone: {done:#?}");
                assert!(v.redo());
                assert_eq!(everything(&v), after, "round {round}, redone: {done:#?}");
            }
            if unnamed_values(&v) {
                assert!(v.undo());
                continue;
            }
            let bytes = v.save().unwrap();
            let mut back = SheetsView::open_with_now(&bytes, "x.xlsx", Some(46000.0)).unwrap();
            assert_eq!(everything(&back), after, "round {round}, opened again: {done:#?}");
            back.doc_mut();
            back.set_now(46001.0);
            assert_eq!(everything(&back), after, "round {round}, worked out again: {done:#?}");
        }
    }
}

#[test]
fn undoing_a_deletion_works_out_what_reads_an_array() {
    let mut v = book(&[]);
    v.add_sheet();
    for (cell, text) in [("A1", "10"), ("A2", "20"), ("A3", "30"), ("A4", "40")] {
        v.set_input(1, at(cell), text);
    }
    let other = v.sheets()[1].name.clone();
    set(&mut v, &[("A1", &format!("=SORT({other}!A1:A4)")), ("C1", "=SUM(A:A)"), ("C2", "=SUM(A1:A9)"), ("C3", "=COUNTA(A:A)")]);
    v.shift_rows(1, 1, -1);
    assert_eq!((shown(&v, "A1:A4"), shown(&v, "C1:C3")), ("10|30|40|.".into(), "80|80|3".into()));
    assert!(v.undo());
    assert_eq!((shown(&v, "A1:A4"), shown(&v, "C1:C3")), ("10|20|30|40".into(), "100|100|4".into()));
}

#[test]
fn undo_puts_back_what_there_was_before_all_of_a_change() {
    let mut v = book(&[("A1", "=SEQUENCE(3)"), ("A2", "x"), ("C1", "=SUM(A1)"), ("C2", "=IFERROR(SUM(A1#),\"blocked\")")]);
    v.shift_rows(0, 20, 1);
    set(&mut v, &[("E9", "1")]);
    assert!(v.undo());
    assert_eq!((shown(&v, "A1"), shown(&v, "C1:C2")), ("#SPILL!".into(), "#SPILL!|blocked".into()));
}

#[test]
fn merging_over_an_array_is_in_its_way_at_once() {
    let mut v = book(&[("A1", "=SEQUENCE(3)")]);
    v.add_sheet();
    v.shift_rows(1, 5, -1);
    v.toggle_merge(0, Range::parse("A1:A2").unwrap());
    assert_eq!(shown(&v, "A1:A3"), "#SPILL!|.|.");
}

#[test]
fn cells_a_choice_gives_are_still_cells() {
    let data =
        [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "4"), ("B2", "5"), ("B3", "6"), ("D1", "1"), ("D2", "2"), ("D3", "3"), ("D4", "1")];
    let cases = [
        ("=COUNTA(IF(A1=1,A1:A10,B1:B10))", "3"),
        ("=COUNTA(CHOOSE(2,A1:A10,B1:B10))", "3"),
        ("=COUNTA(IFS(TRUE,A1:A10))", "3"),
        ("=COUNTA(SWITCH(1,1,A1:A10))", "3"),
        ("=COUNTA(LET(x,A1:A10,x))", "3"),
        ("=COUNTA(IF({TRUE,FALSE},A1:A10,B1:B10))", "20"),
        ("=COUNTA(LET(r,A1:A10,c,IF(1,r),c))", "3"),
        ("=COUNTA(UNIQUE(A:A))-1", "3"),
        // Nothing found is one error, and no numbers.
        ("=COUNTA(FILTER(A1:A3,B1:B3=\"done\"))", "1"),
        ("=COUNTA(UNIQUE(FILTER(A1:A3,B1:B3=\"done\")))", "1"),
        ("=COUNT(FILTER(A1:A3,B1:B3=\"done\"))", "0"),
        ("=COUNT(1,1/0,2)", "2"),
        ("=COUNTA(1,1/0,\"\")", "3"),
        ("=SUM(FILTER(A1:A3,B1:B3=\"done\"))", "#CALC!"),
        // One result for each key, however many rows are used.
        ("=VLOOKUP(D1:D4,A:B,COLUMN(B:B),FALSE)", "4|5|6|4"),
        ("=OFFSET(A:A,0,0,4)", "1|2|3|0"),
    ];
    check(&data, &cases);
    for (formula, wanted) in &cases[cases.len() - 2..] {
        let mut v = book(&data[..6]);
        set(&mut v, &[("D1", "1"), ("D2", "2"), ("D3", "3"), ("D4", "1"), ("F2", formula)]);
        assert_eq!(shown(&v, "F2:F5"), *wanted, "{formula}");
    }
}

#[test]
fn lookarounds_and_names_come_to_an_end_and_stay_cells() {
    let cases = [
        // `\\K` isn't allowed in one, as in PCRE2.
        ("=REGEXEXTRACT(\"ab\",\"(?<=\\Ka)\",1)", "#VALUE!"),
        ("=REGEXREPLACE(\"aab\",\"a|(?<=\\Kaa)b\",\"X\")", "#VALUE!"),
        ("=REGEXREPLACE(\"foobar\",\"foo\\Kbar\",\"X\")", "fooX"),
        ("=REGEXREPLACE(\"aab\",\"(?<=a)\",\"-\")", "a-a-b"),
        ("=LET(r,IF(TRUE,B1:B3,C1:C3),ROW(r))", "1|2|3"),
        ("=LET(r,LET(q,CHOOSE(2,B1:B3,C1:C3),q),SUM(r)+COLUMN(r))", "603"),
        ("=LET(r,IF(FALSE,B1:B3),r)", "FALSE"),
        ("=LET(r,IF(1/0,B1,C1),IFERROR(r,7))", "7"),
        ("=XLOOKUP({\"a\";\"b\"},{\"x\";\"y\"},{1;2},{\"missA\";\"missB\"},0,2)", "missA|missB"),
        ("=XLOOKUP({\"y\";\"b\"},{\"x\";\"y\"},{1;2},{\"missA\";\"missB\"},0,2)", "2|missB"),
        ("=ROUND(HYPGEOM.DIST(99999900000099984,100000000000000000,100000000000000000,100000100000000000,TRUE),2)", "0.48"),
    ];
    let data = [("B1", "10"), ("B2", "20"), ("B3", "30"), ("C1", "100"), ("C2", "200"), ("C3", "300")];
    check(&data, &cases);
    let v = book(&[data[0], data[1], data[2], ("E2", "=LET(r,IF(TRUE,B1:B3,C1:C3),@r)")]);
    assert_eq!(shown(&v, "E2:E3"), "20|.");
}

/// No function crashes, whatever it's given. Run more with `ROUNDS=100000`, others from `FIRST` on.
#[test]
fn functions_take_anything() {
    const ANY: [&str; 72] = [
        "0",
        "1",
        "-1",
        "2",
        "3",
        "0.5",
        "-0.5",
        "10",
        "256",
        "1000",
        "1E9",
        "-1E9",
        "1E16",
        "2^53",
        "-1E100",
        "1E308",
        "1E-300",
        "45000",
        "2958465",
        "2958466",
        "TRUE",
        "FALSE",
        "",
        "\"\"",
        "\"a\"",
        "\"1\"",
        "\"é漢🙂\"",
        "\"1/2/2020\"",
        "\"3+4i\"",
        "\"XIV\"",
        "\"FF\"",
        "\"1010\"",
        "\"(a|b)*\"",
        "\"[a\"",
        "\"(?<=\\Ka)\"",
        "\"=1\"",
        "\">0\"",
        "\"$#,##0.00\"",
        "\"yyyy\"",
        "\"<a>1</a>\"",
        "\"//a\"",
        "A1:A5",
        "B1:B5",
        "A1:C5",
        "A1",
        "Z9",
        "A:A",
        "1:1",
        "(A1,B2)",
        "A1#",
        "{1,2,3}",
        "{1;2;3}",
        "{1,2;3,4}",
        "{\"a\",\"b\"}",
        "{0,0,0}",
        "{1,\"x\";TRUE,#N/A}",
        "1/0",
        "NA()",
        "SEQUENCE(3)",
        "SEQUENCE(1,20)",
        "LAMBDA(x,x)",
        "LAMBDA(x,y,x+y)",
        "SUM",
        "E1:E5",
        "F1:F5",
        "\"m\"",
        "\"km\"",
        "12",
        "7",
        "360",
        "1.5",
        "-7",
    ];
    let listed = include_str!("../../../src/engine/sheets/functions.ts");
    let names: Vec<&str> = listed.lines().filter_map(|l| l.trim_start().strip_prefix("f('")?.split('\'').nth(2)).collect();
    let inputs = [
        ("A1", "1"),
        ("A2", "2"),
        ("A3", "5"),
        ("A4", "-3"),
        ("B1", "x"),
        ("B2", "3"),
        ("B4", "TRUE"),
        ("B5", "x"),
        ("C1", "45000"),
        ("C2", "45100"),
        ("C3", "45200"),
        ("E1", "-100"),
        ("E2", "20"),
        ("E3", "30"),
        ("E4", "40"),
        ("F1", "Name"),
        ("F2", "1"),
    ];
    let mut v = book(&inputs);
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let first = number("FIRST").unwrap_or(0);
    for round in first..first + number("ROUNDS").unwrap_or(3000) {
        let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let name = names[next(names.len())];
        let args: Vec<&str> = (0..next(8)).map(|_| ANY[next(ANY.len())]).collect();
        set(&mut v, &[("H1", &format!("={name}({})", args.join(","))), ("H1", "")]);
    }
}
