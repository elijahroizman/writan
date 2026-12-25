use office_core::model::{CellRef, Kind};
use office_sheets::view::SheetsView;

#[test]
fn conditional_aggregates_filter_before_reading_results() {
    let mut view = SheetsView::blank(Kind::Sheets);
    let rows = [
        ["West", "7", "10", "TRUE"],
        ["WEST", "7", "20", "FALSE"],
        ["East", "7", "=1/0", "TRUE"],
        ["West", "8", "", "TRUE"],
        ["W*", "=\"7\"", "-4", "TRUE"],
        ["", "0", "3", ""],
        ["=1/0", "", "5", "FALSE"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, input) in row.iter().enumerate() {
            if !input.is_empty() {
                view.set_input(0, CellRef::new(r as u32, c as u32), input);
            }
        }
    }
    let cases = [
        (r#"SUMIFS(C1:C7,A1:A7,"west",B1:B7,"=7")"#, "30"),
        (r#"AVERAGEIFS(C1:C7,A1:A7,"W??t",B1:B7,"7")"#, "15"),
        (r#"COUNTIFS(A1:A7,"w*",D1:D7,TRUE)"#, "3"),
        (r#"MAXIFS(C1:C7,B1:B7,">6",A1:A7,"WEST")"#, "20"),
        (r#"MINIFS(C1:C7,A1:A7,"West")"#, "0"),
        (r#"SUMIFS(C1:C7,A1:A7,"W~*")"#, "-4"),
        (r#"COUNTIFS(A1:A7,"")"#, "1"),
        (r#"COUNTIFS(B1:B7,0)"#, "2"),
        (r#"COUNTIFS(B1:B7,"7")"#, "3"),
        (r#"COUNTIFS(D1:D7,FALSE)"#, "2"),
        (r#"COUNTIFS(A1:A7,"West",D1:D7,"TRUE")"#, "2"),
        (r#"SUMIFS(C1:C7,A1:A7,"East")"#, "#DIV/0!"),
        (r#"SUMIFS(C1:C7,A1:A7,"West",D1:D6,TRUE)"#, "#VALUE!"),
        (r#"COUNTIFS(A1:A7,1/0)"#, "#DIV/0!"),
        (r#"AVERAGEIFS(C1:C7,A1:A7,"absent")"#, "#DIV/0!"),
        (r#"MAXIFS(C1:C7,A1:A7,"absent")"#, "0"),
        (r#"COUNTIFS(A1:B7,7)"#, "3"),
        (r#"SUMIFS(B1:C2,A1:B2,7)"#, "30"),
    ];
    for (i, (formula, expected)) in cases.iter().enumerate() {
        let at = CellRef::new(i as u32, 5);
        view.set_input(0, at, &format!("={formula}"));
        assert_eq!(view.cell_info(0, at).display, *expected, "{formula}");
    }
    view.set_input(0, CellRef::new(0, 0), "East");
    assert_eq!(view.cell_info(0, CellRef::new(0, 5)).display, "20");
}

#[test]
fn excluded_rows_do_not_create_circular_references() {
    let mut view = SheetsView::blank(Kind::Sheets);
    for (cell, input) in [("A1", "0"), ("A2", "1"), ("B2", "yes"), ("C2", "12")] {
        view.set_input(0, CellRef::parse(cell).unwrap(), input);
    }
    for cell in ["C1", "B1"] {
        let at = CellRef::parse(cell).unwrap();
        view.set_input(0, at, r#"=SUMIFS(C1:C2,A1:A2,">0",B1:B2,"yes")"#);
        assert_eq!(view.cell_info(0, at).display, "12", "{cell}");
    }
}
