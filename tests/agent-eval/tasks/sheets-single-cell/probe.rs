// Hidden probe for the sheets-single-cell task. Copied into crates/office-sheets/tests/ at grading
// time only; the agent never sees it. Each #[test] is one rubric point.
use office_core::model::{CellRef, Kind};
use office_sheets::view::SheetsView;

fn sheet(cells: &[(u32, u32, &str)]) -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for &(r, c, s) in cells {
        v.set_input(0, CellRef::new(r, c), s);
    }
    v
}
fn shown(v: &SheetsView, r: u32, c: u32) -> String {
    v.cell_info(0, CellRef::new(r, c)).display
}

#[test]
fn p1_xlookup_single_cell_return() {
    let v = sheet(&[(0, 0, "1"), (0, 1, "7"), (0, 2, "=XLOOKUP(1,A1,B1)")]);
    assert_eq!(shown(&v, 0, 2), "7");
}

#[test]
fn p2_sumif_single_cell_sum() {
    let v = sheet(&[(0, 0, "1"), (0, 1, "7"), (0, 2, "=SUMIF(A1,1,B1)")]);
    assert_eq!(shown(&v, 0, 2), "7");
}

#[test]
fn p3_averageif_single_cell_average() {
    let v = sheet(&[(0, 0, "1"), (0, 1, "7"), (0, 2, "=AVERAGEIF(A1,1,B1)")]);
    assert_eq!(shown(&v, 0, 2), "7");
}

#[test]
fn p4_single_cell_misses_and_criteria() {
    let v = sheet(&[
        (0, 0, "1"),
        (0, 1, "7"),
        (0, 2, "=XLOOKUP(2,A1,B1)"),
        (0, 3, "=SUMIF(A1,2,B1)"),
        (0, 4, "=SUMIF(A1,\">0\",B1)"),
        (0, 5, "=XLOOKUP(2,A1,B1,\"none\")"),
    ]);
    assert_eq!(shown(&v, 0, 2), "#N/A");
    assert_eq!(shown(&v, 0, 3), "0");
    assert_eq!(shown(&v, 0, 4), "7");
    assert_eq!(shown(&v, 0, 5), "none");
}

#[test]
fn p5_ranges_still_work() {
    let v = sheet(&[
        (0, 0, "apple"),
        (0, 1, "3"),
        (1, 0, "pear"),
        (1, 1, "4"),
        (2, 0, "apple"),
        (2, 1, "5"),
        (0, 2, "=XLOOKUP(\"pear\",A1:A3,B1:B3)"),
        (1, 2, "=SUMIF(A1:A3,\"apple\",B1:B3)"),
        (2, 2, "=AVERAGEIF(A1:A3,\"apple\",B1:B3)"),
        (3, 2, "=XLOOKUP(\"plum\",A1:A3,B1:B3)"),
        (4, 2, "=XLOOKUP(\"pear\",A1:A3,B1:B2)"),
    ]);
    assert_eq!(shown(&v, 0, 2), "4");
    assert_eq!(shown(&v, 1, 2), "8");
    assert_eq!(shown(&v, 2, 2), "4");
    assert_eq!(shown(&v, 3, 2), "#N/A");
    assert_eq!(shown(&v, 4, 2), "#VALUE!");
}

#[test]
fn p6_single_cell_results_recalculate() {
    let mut v = sheet(&[(0, 0, "1"), (0, 1, "7"), (0, 2, "=XLOOKUP(1,A1,B1)"), (0, 3, "=SUMIF(A1,1,B1)")]);
    v.set_input(0, CellRef::new(0, 1), "9");
    assert_eq!(shown(&v, 0, 2), "9");
    assert_eq!(shown(&v, 0, 3), "9");
    v.set_input(0, CellRef::new(0, 0), "2");
    assert_eq!(shown(&v, 0, 2), "#N/A");
    assert_eq!(shown(&v, 0, 3), "0");
}
