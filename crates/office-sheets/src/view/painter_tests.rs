//! The format painter: cells' whole format on other cells, blocks, rows and columns.

use office_core::model::{CellRef, Range, Value};

use super::commands::FormatPatch;
use super::*;

fn range(s: &str) -> Range {
    Range::parse(s).unwrap()
}

fn cell(s: &str) -> CellRef {
    range(s).start
}

fn book() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (at, text) in [("A1", "Name"), ("B1", "Paid"), ("A2", "Ann"), ("B2", "1200"), ("A3", "Bo"), ("B3", "=B2*2")] {
        v.set_input(0, cell(at), text);
    }
    v.format(
        0,
        range("A1:B1"),
        &FormatPatch { bold: Some(true), fill: Some("DDEBF7".into()), borders: Some("all".into()), ..Default::default() },
    );
    v.format(
        0,
        range("B2"),
        &FormatPatch { number_format: Some("$#,##0.00".into()), align: Some("center".into()), wrap: Some(true), ..Default::default() },
    );
    v
}

fn format(v: &SheetsView, at: &str) -> crate::CellFormat {
    crate::excel(&v.doc).unwrap().styles.format(super::lines::style_at(&v.sheets()[0], cell(at)))
}

fn paint(v: &mut SheetsView, from: &str, to: &str) {
    let look = v.copy_format(0, range(from), false).unwrap();
    assert!(v.paint_format(0, range(to), &look, false));
}

#[test]
fn a_cells_whole_format_goes_on_a_range_and_nothing_else_does() {
    let mut v = book();
    let before = v.save().unwrap();
    paint(&mut v, "B2", "A3:C4");
    for at in ["A3", "B3", "C4"] {
        assert_eq!(format(&v, at), format(&v, "B2"), "{at}");
    }
    assert_eq!(v.cell_info(0, cell("B3")).display, "$2,400.00");
    assert_eq!(v.cell_info(0, cell("B3")).input, "=B2*2");
    // It's there in the file as well.
    let saved = SheetsView::open(&v.save().unwrap(), "a.xlsx").unwrap();
    assert_eq!(format(&saved, "C4"), format(&v, "B2"));
    assert!(v.undo());
    assert_eq!(SheetsView::open(&v.save().unwrap(), "a.xlsx").unwrap().sheets(), SheetsView::open(&before, "a.xlsx").unwrap().sheets());
}

#[test]
fn a_block_goes_on_as_a_paste_does() {
    let mut v = book();
    paint(&mut v, "A1:B2", "D1");
    assert_eq!((format(&v, "D1"), format(&v, "E1"), format(&v, "E2")), (format(&v, "A1"), format(&v, "B1"), format(&v, "B2")));
    // Over and over in a whole number of blocks, as one change.
    paint(&mut v, "A1:B2", "D5:G8");
    assert_eq!((format(&v, "F7"), format(&v, "G8")), (format(&v, "A1"), format(&v, "B2")));
    assert!(v.sheets()[0].cell(cell("D6")).is_none(), "a plain cell isn't made");
    v.undo();
    assert_eq!(format(&v, "F7"), format(&v, "Z99"));
    assert_eq!(format(&v, "E2"), format(&v, "B2"));
    // A block that looks the same all over covers as much.
    paint(&mut v, "A1:B1", "D10");
    assert_eq!(format(&v, "E10"), format(&v, "B1"));
    // One cell's reaches the end of a big selection.
    paint(&mut v, "A1", "A20:Z1020");
    assert_eq!(format(&v, "Z1020"), format(&v, "A1"));
}

#[test]
fn whole_columns_take_the_columns_format_and_its_cells() {
    let mut v = book();
    let last = v.grid(0).rows;
    let whole = |c: &str, d: &str| format!("{c}1:{d}{last}");
    v.format(0, range(&whole("B", "B")), &FormatPatch { italic: Some(true), ..Default::default() });
    v.set_input(0, cell("D3"), "x");
    paint(&mut v, &whole("B", "B"), &whole("D", "D"));
    for row in ["1", "2", "3", "500"] {
        assert_eq!(format(&v, &format!("D{row}")), format(&v, &format!("B{row}")), "{row}");
    }
    assert!(v.sheets()[0].rows.len() < 10, "no cell in every row");
    v.undo();
    assert!(!format(&v, "D500").font.italic);
    // As cells, a whole column is a block like any other.
    let look = v.copy_format(0, range(&whole("B", "B")), true).unwrap();
    assert!(v.paint_format(0, range(&format!("H2:H{}", last + 1)), &look, true));
    assert_eq!((format(&v, "H1"), format(&v, "H2")), (format(&v, "Z1"), format(&v, "B1")));
    v.undo();
    let look = v.copy_format(0, range("B1:B7"), true).unwrap();
    assert!(v.paint_format(0, range(&whole("H", "H")), &look, true));
    assert_eq!(format(&v, "H197"), format(&v, "B1"), "to the end of its 203 rows");
    v.undo();
    // One cell's goes on whole columns too.
    paint(&mut v, "A1", &whole("F", "G"));
    assert_eq!(format(&v, "G700"), format(&v, "A1"));
}

#[test]
fn formatting_inside_a_cell_gives_way() {
    use office_core::model::{Run, RunProps};
    let mut v = book();
    let runs = vec![Run::new("red"), Run::new(" dot").with_props(RunProps { italic: Some(true), ..Default::default() })];
    v.sheets_mut()[0].cell_mut(cell("C1")).value = Value::Rich(runs.into());
    paint(&mut v, "A1", "C1");
    let Value::Rich(runs) = &v.sheets()[0].cell(cell("C1")).unwrap().value else { panic!() };
    assert!(runs.iter().all(|r| r.props.is_empty()));
    assert!(SheetsView::open(b"a,b\n", "a.csv").unwrap().copy_format(0, range("A1"), false).is_none());
}

/// While shared, the formats reach the other copy, on cells and on whole columns.
#[test]
fn painting_goes_to_the_others() {
    let bytes = book().save().unwrap();
    let mut room =
        office_engine::collab::TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "a.xlsx").unwrap()).collect::<Vec<_>>());
    paint(&mut room.views[0], "A1:B2", "D1");
    let last = room.views[0].grid(0).rows;
    paint(&mut room.views[0], "B2", &format!("F1:F{last}"));
    room.views[1].set_input(0, cell("D2"), "typed");
    room.sync();
    for at in ["D1", "E2", "F1", "F400"] {
        assert_eq!(format(&room.views[1], at), format(&room.views[0], at), "{at}");
    }
    assert_eq!(format(&room.views[1], "F400"), format(&room.views[1], "B2"));
    assert_eq!(room.views[0].cell_info(0, cell("D2")).input, "typed");
}
