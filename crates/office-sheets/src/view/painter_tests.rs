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

/// The sheet's rules as `kind formula on cells`, in the order they count.
fn rules(v: &SheetsView) -> Vec<String> {
    v.conditional_rules(0).iter().map(|r| format!("{} {} {}", r.spec.kind, r.spec.value1, r.spec.range)).collect()
}

fn rule(kind: &str, value: &str, on: &str) -> crate::rules::RuleSpec {
    let colors = if kind == "colorScale" { vec!["F8696B".into(), "63BE7B".into()] } else { Vec::new() };
    crate::rules::RuleSpec {
        kind: kind.into(),
        operator: "greaterThan".into(),
        value1: value.into(),
        range: on.into(),
        fill: colors.is_empty().then(|| "FFC7CE".into()),
        colors,
        ..Default::default()
    }
}

#[test]
fn conditional_formatting_goes_along_and_takes_the_place_of_what_was_there() {
    let mut v = book();
    v.set_conditional(0, None, &rule("expression", "=B2>A$1", "B2:B3")).unwrap();
    v.set_conditional(0, None, &rule("colorScale", "", "D1:D9")).unwrap();
    // The same rule covers the new cells, and what was on them goes.
    paint(&mut v, "B2", "D2:D4");
    assert_eq!(rules(&v), ["colorScale  D1 D5:D9", "expression =B2>A$1 B2:B3 D2:D4"]);
    paint(&mut v, "B2", "D2:D4");
    assert_eq!(rules(&v).len(), 2, "again changes nothing");
    v.undo();
    assert_eq!(rules(&v), ["colorScale  D1:D9", "expression =B2>A$1 B2:B3"]);
    // Above where it starts, it's a rule of its own, so its references can't be read two ways.
    paint(&mut v, "B3", "F1");
    assert_eq!(rules(&v)[2], "expression =F1>E$1 F1");
    v.undo();
    // Rows scaled one at a time each have a scale of their own, after the others.
    paint(&mut v, "D1:D9", "F1");
    paint(&mut v, "D1:D9", "H1:I9");
    assert_eq!(rules(&v), ["colorScale  D1:D9", "expression =B2>A$1 B2:B3", "colorScale  F1:F9", "colorScale  H1:I9"]);
    // From a cell with none, there's none left.
    paint(&mut v, "A9", "A1:I9");
    assert!(rules(&v).is_empty());

    // On another sheet and in another workbook its references are to the cells beside it there.
    let mut v = book();
    v.set_conditional(0, None, &rule("expression", "=B2>A$1", "B2:B3")).unwrap();
    let look = v.copy_format(0, range("A2:B3"), false).unwrap();
    let mut other = SheetsView::blank(Kind::Sheets);
    other.set_conditional(0, None, &crate::rules::RuleSpec { fill: Some("00FF00".into()), ..rule("cellIs", "1", "Z1") }).unwrap();
    assert!(other.paint_format(0, range("D7:E10"), &look, false));
    let again = SheetsView::open(&other.save().unwrap(), "a.xlsx").unwrap();
    assert_eq!(rules(&again)[1], "expression =E7>D$1 E7:E10");
    assert_eq!(again.conditional_rules(0)[1].spec.fill.as_deref(), Some("FFC7CE"));
}

#[test]
fn a_data_bar_and_its_other_half_go_along_with_an_id_of_their_own() {
    let mut v = book();
    let x14 = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
    let xml = format!(
        r#"<worksheet xmlns="{x}" xmlns:x14="{x14}"><sheetData/><conditionalFormatting sqref="B2:B3"><cfRule type="dataBar" priority="1"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar><extLst><ext uri="{{B025F937-C7B1-47D3-B67F-A62EFF666E3E}}"><x14:id>{{11111111-1111-4111-8111-111111111111}}</x14:id></ext></extLst></cfRule></conditionalFormatting><extLst><ext uri="{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}"><x14:conditionalFormattings><x14:conditionalFormatting xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:cfRule type="dataBar" id="{{11111111-1111-4111-8111-111111111111}}"><x14:dataBar gradient="0"/></x14:cfRule><x14:cfRule type="iconSet" priority="2" id="{{22222222-2222-4222-8222-222222222222}}"><x14:iconSet iconSet="3Stars"/></x14:cfRule><xm:sqref>B2:B3</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst></worksheet>"#,
        x = office_core::xml::ns::X
    );
    v.sheets_mut()[0].origin = office_core::model::Origin::new(office_core::xml::parse_element(&xml).unwrap());
    paint(&mut v, "B2:B3", "D2");
    let after = v.sheets()[0].origin.get().unwrap().to_xml_string();
    assert_eq!(v.conditional_rules(0).len(), 4, "{after}");
    let ids: Vec<&str> = after.split("<x14:id").skip(1).map(|s| &s[s.find('>').unwrap() + 1..][..38]).collect();
    assert_ne!(ids[0], ids[1]);
    assert!(ids.iter().all(|id| after.contains(&format!(r#"id="{id}""#))), "{after}");
    assert!(after.contains(">D2:D3</xm:sqref>"), "{after}");
    // So does the rule beside its other half.
    assert_eq!((after.matches("3Stars").count(), after.matches("22222222-2222").count()), (2, 1), "{after}");
}

#[test]
fn merged_cells_go_along_and_keep_whats_under_them() {
    let mut v = book();
    v.toggle_merge(0, range("A5:B5"));
    for at in ["D5", "E5", "D6"] {
        v.set_input(0, cell(at), at);
    }
    let merges = |v: &SheetsView| v.sheets()[0].merges.iter().map(Range::to_string).collect::<Vec<_>>();
    // One click takes the whole block, and as in Excel the cells keep what's in them.
    paint(&mut v, "A5", "D5");
    assert_eq!(merges(&v), ["A5:B5", "D5:E5"]);
    assert_eq!(v.selection().range(), range("D5:E5"));
    assert_eq!(v.sheets()[0].value(cell("E5")), &Value::Text("E5".into()));
    // Row after row.
    paint(&mut v, "A5:B5", "D6:E8");
    assert_eq!(merges(&v), ["A5:B5", "D5:E5", "D6:E6", "D7:E7", "D8:E8"]);
    // Cells that aren't merged take merged ones apart, also from a click on them.
    paint(&mut v, "A1", "D5");
    assert_eq!((merges(&v).len(), format(&v, "E5")), (4, format(&v, "A1")));
    v.undo();
    paint(&mut v, "A1", "D5:E8");
    assert_eq!(merges(&v), ["A5:B5"]);
    v.undo();
    assert_eq!(merges(&v).len(), 5);
    // An agent that copies one cell's look leaves them alone.
    let look = v.copy_format(0, range("A1"), true).unwrap();
    v.paint_format(0, range("D5:E8"), &look, true);
    assert_eq!(merges(&v).len(), 5);
    // Not into a table, which can't have any.
    v.create_table(0, range("A1:B3")).unwrap();
    paint(&mut v, "A5:B5", "A2");
    assert_eq!(merges(&v).len(), 5);
}

#[test]
fn whole_columns_and_rows_take_their_size_along() {
    let mut v = book();
    v.set_column_width(0, 0, Some(200.0));
    v.set_row_height(0, 1, Some(50.0));
    v.toggle_merge(0, range("A5:B5"));
    v.set_conditional(0, None, &rule("cellIs", "9", "A1:A1048576")).unwrap();
    paint(&mut v, "A1:B1048576", "D1:E1048576");
    let width = |v: &SheetsView, c| crate::column_width(&v.doc, 0, c);
    assert_eq!((width(&v, 3), width(&v, 4)), (width(&v, 0), None));
    assert!(v.sheets()[0].merges.contains(&range("D5:E5")));
    assert_eq!(rules(&v), ["cellIs 9 A1:A1048576 D1:D1048576"]);
    paint(&mut v, "A2:XFD2", "A7:XFD8");
    let height = |v: &SheetsView, r| crate::row_height(&v.doc, 0, r);
    assert_eq!((height(&v, 6), height(&v, 7)), (height(&v, 1), height(&v, 1)));
    v.undo();
    v.undo();
    assert_eq!((width(&v, 3), height(&v, 6), v.sheets()[0].merges.len()), (None, None, 1));
}

#[test]
fn one_look_all_over_goes_as_far_as_its_asked_to() {
    // An agent's range that happens to be as long as the grid is only those cells.
    let mut v = book();
    let rows = v.grid(0).rows;
    let look = v.copy_format(0, range("A1"), true).unwrap();
    assert!(v.paint_format(0, range(&format!("H1:H{rows}")), &look, true));
    assert_eq!((format(&v, "H9"), format(&v, &format!("H{}", rows + 300))), (format(&v, "A1"), format(&v, "Z99")));
    // A column picked in the grid is all of the sheet's.
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_conditional(0, None, &rule("cellIs", "9", "A1:A1048576")).unwrap();
    paint(&mut v, &format!("A1:A{rows}"), &format!("D1:D{rows}"));
    assert_eq!(rules(&v), ["cellIs 9 A1:A1048576 D1:D1048576"]);
    // A block goes on whole and is selected, also when it's all alike.
    paint(&mut v, "F1:G1", "D10");
    assert_eq!(v.selection().range(), range("D10:E10"));
}

#[test]
fn a_rule_goes_to_a_workbook_that_has_every_sheet_it_names() {
    let mut v = book();
    for name in ["Rates", "Old"] {
        v.add_sheet();
        let last = v.sheets().len() - 1;
        v.rename_sheet(last, name);
    }
    let goes = |v: &mut SheetsView, formula: &str| {
        v.set_conditional(0, None, &rule("expression", formula, "A1")).unwrap();
        let look = v.copy_format(0, range("A1"), false).unwrap();
        v.undo();
        let mut other = SheetsView::blank(Kind::Sheets);
        other.add_sheet();
        other.rename_sheet(1, "Rates");
        other.paint_format(0, range("B2"), &look, false);
        !rules(&other).is_empty()
    };
    assert!(goes(&mut v, "=Rates!A1>1"));
    assert!(!goes(&mut v, "=Rates!A1>Old!A1"));
    assert!(goes(&mut v, "=A1=\"!\""));

    // Of two in one element, only the one that names it stays behind.
    let xml = format!(
        r#"<worksheet xmlns="{}"><sheetData/><conditionalFormatting sqref="A1"><cfRule type="expression" priority="1"><formula>Old!A1</formula></cfRule><cfRule type="expression" priority="2"><formula>A1&gt;1</formula></cfRule></conditionalFormatting></worksheet>"#,
        office_core::xml::ns::X
    );
    v.sheets_mut()[0].origin = office_core::model::Origin::new(office_core::xml::parse_element(&xml).unwrap());
    let look = v.copy_format(0, range("A1"), false).unwrap();
    let mut other = SheetsView::blank(Kind::Sheets);
    other.paint_format(0, range("B2"), &look, false);
    assert_eq!(rules(&other), ["expression =B2>1 B2"]);
}

#[test]
fn a_row_doesnt_go_on_a_column() {
    let mut v = book();
    v.set_row_height(0, 6, Some(50.0));
    let g = v.grid(0);
    let (rows, last) = (g.rows, CellRef::column_name(g.cols - 1));
    let before = v.save().unwrap();
    let look = v.copy_format(0, range(&format!("A7:{last}7")), false).unwrap();
    assert!(!v.paint_format(0, range(&format!("D1:D{rows}")), &look, false));
    assert_eq!(v.save().unwrap(), before);
    // All of the sheet takes it on every row it has.
    assert!(v.paint_format(0, range(&format!("A1:{last}{rows}")), &look, false));
    assert_eq!(crate::row_height(&v.doc, 0, 3), crate::row_height(&v.doc, 0, 6));
}
