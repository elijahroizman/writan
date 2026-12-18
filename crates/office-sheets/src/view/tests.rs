use office_core::model::{CellRef, Origin, Range, Value};
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_engine::display::Item;
use office_engine::measure::FixedMeasurer;

use super::*;

fn texts(items: &[Item]) -> Vec<String> {
    let mut out = Vec::new();
    for i in items {
        match i {
            Item::Text { text, .. } => out.push(text.clone()),
            Item::Group { items, .. } => out.extend(texts(items)),
            _ => {}
        }
    }
    out
}

#[test]
fn export_csv_uses_live_values_without_marking_saved() {
    let mut view = SheetsView::blank(Kind::Sheets);
    view.set_input(0, CellRef::new(0, 0), "tea, coffee");
    view.set_input(0, CellRef::new(0, 1), "=2+3");
    let revision = view.revision();
    assert_eq!(view.export_csv().unwrap().unwrap(), b"\xef\xbb\xbf\"tea, coffee\",5\r\n");
    assert!(view.is_dirty());
    assert_eq!(view.revision(), revision);
    view.undo();
    assert!(!String::from_utf8(view.export_csv().unwrap().unwrap()).unwrap().contains('5'));
}

#[test]
fn export_csv_defers_sparse_expansion_and_missing_results() {
    let mut view = SheetsView::blank(Kind::Sheets);
    view.set_input(0, CellRef::new(0, 0), "=2+3");
    view.sheets_mut()[0].cell_mut(CellRef::new(0, 0)).value = Value::Empty;
    assert!(view.export_csv().unwrap().is_none());
    assert!(view.export_markdown().unwrap().is_none());
    let mut view = SheetsView::blank(Kind::Sheets);
    view.sheets_mut()[0].set(CellRef::new(900_000, 0), Value::Number(1.));
    assert!(view.export_csv().unwrap().is_none());
    assert!(view.export_markdown().unwrap().is_none());
}

#[test]
fn export_markdown_uses_live_values_without_marking_saved() {
    let mut view = SheetsView::blank(Kind::Sheets);
    view.set_input(0, CellRef::new(0, 0), "tea|coffee");
    view.set_input(0, CellRef::new(0, 1), "=2+3");
    view.set_input(0, CellRef::new(2, 1), "a\r\nb");
    let revision = view.revision();
    assert_eq!(view.export_markdown().unwrap().unwrap(), "| tea\\|coffee | 5 |\n| --- | --- |\n|  |  |\n|  | a<br>b |\n");
    assert!(view.is_dirty());
    assert_eq!(view.revision(), revision);
}

#[test]
fn export_markdown_counts_repeated_text_and_defers_rich_cells() {
    let mut view = SheetsView::blank(Kind::Sheets);
    let text = Value::Text("x".repeat(24_000).into());
    for row in 0..100 {
        view.sheets_mut()[0].set(CellRef::new(row, 0), text.clone());
    }
    assert!(view.export_markdown().unwrap().is_none());
    let mut view = SheetsView::blank(Kind::Sheets);
    view.sheets_mut()[0].set(CellRef::new(0, 0), Value::Rich(vec![office_core::model::Run::default()].into()));
    assert!(view.export_markdown().unwrap().is_none());
}

#[test]
fn export_markdown_bounds_all_visible_rectangles() {
    let mut view = SheetsView::blank(Kind::Sheets);
    view.sheets_mut()[0].set(CellRef::new(999, 299), Value::Number(1.));
    view.sheets_mut().push(Sheet::new("Second"));
    view.sheets_mut()[1].set(CellRef::new(999, 299), Value::Number(1.));
    assert!(view.export_markdown().unwrap().is_none());
    view.sheets_mut()[1].hidden = true;
    assert!(view.export_markdown().unwrap().is_some());
}

#[test]
fn csv_opens_draws_edits_and_saves() {
    let mut host = FixedMeasurer::default();
    let mut v = SheetsView::open(b"name,qty\nApple,3\nPear,4\n", "fruit.csv").unwrap();
    assert_eq!(v.kind, Kind::Csv);
    let p = v.paint(&mut host, 0, 0, 10, 0, 5);
    assert_eq!(texts(&p.items), vec!["name", "qty", "Apple", "3", "Pear", "4"]);
    v.set_input(0, CellRef::new(3, 0), "Total");
    v.set_input(0, CellRef::new(3, 1), "=SUM(B2:B3)");
    assert_eq!(v.cell_info(0, CellRef::new(3, 1)).display, "7");
    assert_eq!(v.cell_info(0, CellRef::new(3, 1)).input, "=SUM(B2:B3)");
    v.set_input(0, CellRef::new(1, 1), "10");
    assert_eq!(v.cell_info(0, CellRef::new(3, 1)).display, "14");
    v.undo();
    assert_eq!(v.cell_info(0, CellRef::new(3, 1)).display, "7");
    let out = String::from_utf8(v.save().unwrap()).unwrap();
    assert!(out.contains("Total,7"), "{out}");
}

#[test]
fn setting_the_clock_preserves_imported_formula_caches() {
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut package = Package::read(&bytes).unwrap();
    let source = format!(
        r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1"><f>_xlfn.ANCHORARRAY(B1)</f><v>42</v></c><c r="B1"><f>A1*2</f><v>84</v></c><c r="C1"><f>NOW()</f><v>40000</v></c></row></sheetData></worksheet>"#,
        ns::X
    );
    package.replace("xl/worksheets/sheet1.xml", source.into_bytes()).unwrap();
    let bytes = package.to_bytes().unwrap();
    let mut view = SheetsView::open(&bytes, "cached.xlsx").unwrap();
    view.set_now(46000.5);
    assert!(!view.is_dirty());
    for (col, expected) in [(0, 42.0), (1, 84.0), (2, 40000.0)] {
        assert_eq!(view.sheets()[0].value(CellRef::new(0, col)), &Value::Number(expected));
    }
    let saved = Package::read(&view.save().unwrap()).unwrap();
    for part in package.part_names() {
        assert_eq!(saved.part(part).unwrap(), package.part(part).unwrap(), "{part} changed on open/save");
    }

    // A new formula still uses the clock supplied by the app.
    let mut view = SheetsView::blank(Kind::Sheets);
    view.set_now(46000.5);
    view.set_input(0, CellRef::new(0, 0), "=NOW()");
    assert_eq!(view.sheets()[0].value(CellRef::new(0, 0)), &Value::Number(46000.5));
}

#[test]
fn setting_the_clock_calculates_formulas_without_cached_results() {
    // As openpyxl writes them: formulas with no result, or an empty `v`. B1's cached result
    // is kept even though it is wrong; C1's `v` under `t="str"` is empty, so it is worked
    // out like the rest — and shows the error its unsupported formula comes to.
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut package = Package::read(&bytes).unwrap();
    let source = format!(
        r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1*100</f><v>7</v></c><c r="C1" t="str"><f>"x"&amp;NOPE()</f><v></v></c></row><row r="2"><c r="A2"><v>3</v></c><c r="B2"><f>SUM(A1:A2)</f></c><c r="C2"><f>B2+B1</f><v></v></c><c r="D2"><f>NOW()</f></c></row></sheetData></worksheet>"#,
        ns::X
    );
    package.replace("xl/worksheets/sheet1.xml", source.into_bytes()).unwrap();
    let bytes = package.to_bytes().unwrap();
    let mut view = SheetsView::open(&bytes, "openpyxl.xlsx").unwrap();
    let revision = view.revision();
    view.set_now(46000.5);
    assert!(!view.is_dirty());
    assert!(view.revision() > revision, "the grid is drawn again with the new results");
    assert_eq!(view.cell_info(0, CellRef::new(1, 1)).display, "5");
    assert_eq!(view.cell_info(0, CellRef::new(1, 2)).display, "12", "uses B1's cached result");
    assert_eq!(view.sheets()[0].value(CellRef::new(1, 3)), &Value::Number(46000.5));
    assert_eq!(view.sheets()[0].value(CellRef::new(0, 1)), &Value::Number(7.0));
    assert_eq!(view.sheets()[0].value(CellRef::new(0, 2)), &Value::Error("#NAME?".into()));

    // Saved, the results are stored, so they show on the next open before the clock is set.
    let saved = view.save().unwrap();
    let xml = sheet_xml(&saved, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<c r="C1" t="e"><f>"x"&amp;NOPE()</f><v>#NAME?</v></c>"#), "{xml}");
    let mut back = SheetsView::open(&saved, "openpyxl.xlsx").unwrap();
    assert_eq!(back.cell_info(0, CellRef::new(1, 1)).input, "=SUM(A1:A2)");
    assert_eq!(back.cell_info(0, CellRef::new(1, 1)).display, "5");
    assert_eq!(back.cell_info(0, CellRef::new(1, 2)).display, "12");
    assert_eq!(back.sheets()[0].value(CellRef::new(0, 1)), &Value::Number(7.0));
    back.set_now(46000.5);
    assert_eq!(back.sheets()[0].value(CellRef::new(0, 2)), &Value::Error("#NAME?".into()));
}

#[test]
fn a_string_formula_saved_without_its_result_shows_on_open() {
    // Report generators write a string formula as `t="str"` with an empty `v` when they
    // never worked it out; it is not a stored empty-text result, so `="Lost"` has to show
    // its text like Excel does instead of staying blank.
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut package = Package::read(&bytes).unwrap();
    let source = format!(
        r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1" t="str"><f>"Lost"</f><v/></c><c r="B1" t="str"><f>"x"&amp;NOPE()</f><v></v></c></row></sheetData></worksheet>"#,
        ns::X
    );
    package.replace("xl/worksheets/sheet1.xml", source.into_bytes()).unwrap();
    let bytes = package.to_bytes().unwrap();
    let mut view = SheetsView::open(&bytes, "report.xlsx").unwrap();
    view.set_now(46000.5);
    assert_eq!(view.cell_info(0, CellRef::new(0, 0)).display, "Lost");
    // A formula the evaluator cannot reproduce gets the same answer every other uncached
    // formula gets.
    assert_eq!(view.sheets()[0].value(CellRef::new(0, 1)), &Value::Error("#NAME?".into()));

    // Saved, the worked-out result is cached, so it shows on the next open before the
    // clock is set.
    let saved = view.save().unwrap();
    let xml = sheet_xml(&saved, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<c r="A1" t="str"><f>"Lost"</f><v>Lost</v></c>"#), "{xml}");
    assert!(xml.contains(r#"<c r="B1" t="e"><f>"x"&amp;NOPE()</f><v>#NAME?</v></c>"#), "{xml}");
    let back = SheetsView::open(&saved, "report.xlsx").unwrap();
    assert_eq!(back.cell_info(0, CellRef::new(0, 0)).display, "Lost");
    assert_eq!(back.cell_info(0, CellRef::new(0, 0)).input, "=\"Lost\"");
}

#[test]
fn workbook_formats_columns_and_sheets() {
    let mut host = FixedMeasurer::default();
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "12%");
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "12%");
    v.set_input(0, CellRef::new(1, 0), "2026-01-31");
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "2026-01-31");
    let a1 = Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) };
    v.format(0, a1, &FormatPatch { bold: Some(true), fill: Some("FFFF00".into()), ..Default::default() });
    let info = v.cell_info(0, CellRef::new(0, 0));
    assert!(info.bold);
    assert_eq!(info.fill.as_deref(), Some("FFFF00"));
    v.set_column_width(0, 0, Some(120.0));
    assert_eq!(v.grid(0).width(0), 120.0);
    v.shift_rows(0, 0, 1);
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "12%");
    v.toggle_merge(0, Range { start: CellRef::new(5, 0), end: CellRef::new(6, 2) });
    assert!(v.cell_info(0, CellRef::new(6, 1)).merged);
    v.add_sheet();
    v.rename_sheet(1, "Data");
    assert_eq!(v.sheets()[1].name, "Data");
    v.paste(1, Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) }, "a\tb\n1\t2\n", None);
    let (text, clipboard) = v.copy(1, Range { start: CellRef::new(0, 0), end: CellRef::new(1, 1) }, None);
    assert_eq!(text, "a\tb\n1\t2\n");
    assert!(clipboard.is_none());
    let found = v.find("b");
    assert_eq!(found, vec![(1, CellRef::new(0, 1))]);
    let bytes = v.save().unwrap();
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    assert_eq!(back.sheets().len(), 2);
    assert!(back.cell_info(0, CellRef::new(1, 0)).bold);
    assert_eq!(back.grid(0).width(0), 120.0);
    assert!(!back.paint(&mut host, 0, 0, 10, 0, 5).items.is_empty());
}

#[test]
fn formatting_only_edits_skip_recalculation() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_now(46000.5);
    let rand = CellRef::new(0, 0);
    let source = CellRef::new(1, 0);
    let dependent = CellRef::new(1, 1);
    v.set_input(0, rand, "=RAND()");
    v.set_input(0, source, "2");
    v.set_input(0, dependent, "=A2*10");
    let rolled = v.sheets()[0].value(rand).clone();
    assert!(matches!(rolled, Value::Number(_)));
    assert_eq!(v.cell_info(0, dependent).display, "20");

    // Formatting can't change what a formula comes to, so nothing is worked out again: RAND
    // keeps the number it rolled (a recalculation would roll it again).
    let at = Range { start: rand, end: rand };
    for patch in [
        FormatPatch { bold: Some(true), ..Default::default() },
        FormatPatch { number_format: Some("0.00".into()), ..Default::default() },
        FormatPatch { borders: Some("all".into()), ..Default::default() },
    ] {
        v.format(0, at, &patch);
        assert_eq!(v.sheets()[0].value(rand), &rolled);
    }
    v.set_column_width(0, 0, Some(140.0));
    v.set_row_height(0, 3, Some(30.0));
    assert_eq!(v.sheets()[0].value(rand), &rolled);
    // Undo and redo do work it out again: the history holds A1 with the number RAND had then,
    // which a later edit rolls again. A formula reading A1 must still agree with it.
    let follower = CellRef::new(0, 2);
    v.set_input(0, follower, "=A1");
    v.format(0, at, &FormatPatch { bold: Some(false), ..Default::default() });
    v.set_input(0, CellRef::new(2, 0), "7");
    assert!(v.undo());
    assert!(v.undo());
    assert_eq!(v.sheets()[0].value(rand), v.sheets()[0].value(follower), "after undoing the formatting");
    assert!(v.redo());
    assert!(v.redo());
    assert_eq!(v.sheets()[0].value(rand), v.sheets()[0].value(follower), "after redoing it");
    let rolled = v.sheets()[0].value(rand).clone();

    // A value edit still works the dependent formulas out again — and again on undo and redo.
    v.set_input(0, source, "3");
    assert_eq!(v.cell_info(0, dependent).display, "30");
    assert_ne!(v.sheets()[0].value(rand), &rolled, "the edit recalculated, rolling RAND again");
    assert!(v.undo());
    assert_eq!(v.cell_info(0, dependent).display, "20");
    assert!(v.redo());
    assert_eq!(v.cell_info(0, dependent).display, "30");

    // Formatting an empty cell adds it, which stretches the used range that A:A reads.
    let blanks = CellRef::new(0, 6);
    v.set_input(0, blanks, "=COUNTBLANK(F:F)");
    let before = v.cell_info(0, blanks).display;
    let far = CellRef::new(9, 5);
    v.format(0, Range { start: far, end: far }, &FormatPatch { bold: Some(true), ..Default::default() });
    assert_ne!(v.cell_info(0, blanks).display, before, "F10 now counts");
}

#[test]
fn clipboard_copies_formula_blocks_and_keeps_tab_separated_values() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let source = CellRef::new(1, 1);
    let dest = CellRef::new(3, 3);
    v.set_input(0, CellRef::new(0, 0), "3");
    v.set_input(0, source, "=A1+$A1+A$1+$A$1");
    v.set_input(0, CellRef::new(1, 2), "4");
    v.set_input(0, CellRef::new(2, 1), "line one\nline two");
    v.set_input(0, CellRef::new(4, 4), "old");

    let (text, clipboard) = v.copy(0, Range { start: source, end: CellRef::new(2, 2) }, None);
    // Quoted, so other apps keep the two lines in one cell.
    assert_eq!(text, "12\t4\n\"line one\nline two\"\t\n");
    v.paste(0, Range { start: dest, end: dest }, &text, clipboard);
    assert_eq!(crate::formula(&v.doc, 0, dest).as_deref(), Some("C3+$A3+C$1+$A$1"));
    assert_eq!(v.cell_info(0, CellRef::new(3, 4)).input, "4");
    assert_eq!(v.cell_info(0, CellRef::new(4, 3)).input, "line one\nline two");
    assert_eq!(v.cell_info(0, CellRef::new(4, 4)).input, "");
    assert!(v.undo());
    assert_eq!(v.cell_info(0, CellRef::new(4, 4)).input, "old");
    assert!(v.redo());
    assert_eq!(crate::formula(&v.doc, 0, dest).as_deref(), Some("C3+$A3+C$1+$A$1"));
}

#[test]
fn pasting_one_copied_formula_shifts_it_for_every_selected_cell() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let source = CellRef::new(1, 1);
    v.set_input(0, source, "=B1");
    let (text, clipboard) = v.copy(0, Range { start: source, end: source }, None);
    v.paste(0, Range { start: CellRef::new(2, 2), end: CellRef::new(3, 2) }, &text, clipboard);
    assert_eq!(crate::formula(&v.doc, 0, CellRef::new(2, 2)).as_deref(), Some("C2"));
    assert_eq!(crate::formula(&v.doc, 0, CellRef::new(3, 2)).as_deref(), Some("C3"));
}

#[test]
fn cutting_a_formula_keeps_its_original_references() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let source = CellRef::new(0, 1);
    let dest = CellRef::new(0, 2);
    let source_range = Range { start: source, end: source };
    v.set_input(0, CellRef::new(0, 0), "5");
    v.set_input(0, source, "=A1");

    let (text, clipboard) = v.copy(0, source_range, Some("cut"));
    v.cut(0, source_range, "cut".into());
    v.paste(0, Range { start: dest, end: dest }, &text, clipboard);
    assert_eq!(crate::formula(&v.doc, 0, source), None);
    assert_eq!(crate::formula(&v.doc, 0, dest).as_deref(), Some("A1"));
    v.set_input(0, CellRef::new(0, 0), "9");
    assert_eq!(v.cell_info(0, dest).display, "9");
}

#[test]
fn cutting_a_formula_across_sheets_keeps_unmoved_dependencies_on_the_source_sheet() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.rename_sheet(0, "Owner's Data");
    let a1 = CellRef::new(0, 0);
    let b1 = CellRef::new(0, 1);
    let c1 = CellRef::new(0, 2);
    let d1 = CellRef::new(0, 3);
    let source = Range { start: b1, end: b1 };
    v.set_input(0, a1, "5");
    v.set_input(0, b1, "=$A$1");
    v.set_input(0, d1, "=B1");
    let (text, clipboard) = v.copy(0, source, Some("cut"));
    v.cut(0, source, "cut".into());
    v.add_sheet();
    v.rename_sheet(1, "New totals");
    v.set_input(0, a1, "7");
    v.set_input(1, a1, "99");
    v.paste(1, Range { start: c1, end: c1 }, &text, clipboard);

    assert_eq!(v.cell_info(1, c1).input, "='Owner''s Data'!$A$1");
    assert_eq!(v.cell_info(1, c1).display, "7");
    assert_eq!(v.cell_info(0, d1).input, "='New totals'!C1");
    assert_eq!(v.cell_info(0, d1).display, "7");
}

#[test]
fn replacing_cut_source_leaves_its_dependents_at_that_address() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let a1 = CellRef::new(0, 0);
    let b1 = CellRef::new(0, 1);
    let source = Range::parse("A1").unwrap();
    v.set_input(0, a1, "5");
    v.set_input(0, b1, "=A1");
    let (text, clipboard) = v.copy(0, source, Some("cut"));
    v.cut(0, source, "cut".into());
    v.set_input(0, a1, "7");
    v.clear(0, source);
    v.paste(0, Range::parse("C1").unwrap(), &text, clipboard);
    assert_eq!(v.cell_info(0, b1).input, "=A1");
}

#[test]
fn cutting_a_block_remaps_absolute_and_range_dependencies_and_updates_other_formulas() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.add_sheet();
    let source = Range { start: CellRef::new(0, 0), end: CellRef::new(1, 1) };
    let dest = CellRef::new(1, 0);
    let stationary = CellRef::new(0, 5);
    v.set_input(0, CellRef::new(0, 0), "5");
    v.set_input(0, CellRef::new(1, 0), "7");
    v.set_input(0, CellRef::new(0, 1), "=sum($A$1:A2)");
    v.set_input(0, stationary, "=B1");
    v.set_input(1, stationary, "=Sheet1!$B$1");

    let (text, clipboard) = v.copy(0, source, Some("cut"));
    v.cut(0, source, "cut".into());
    v.paste(0, Range { start: dest, end: dest }, &text, clipboard);

    assert_eq!(v.cell_info(0, CellRef::new(1, 1)).input, "=sum($A$2:A3)");
    assert_eq!(v.cell_info(0, stationary).input, "=B2");
    assert_eq!(v.cell_info(1, stationary).input, "=Sheet1!$B$2");
    assert_eq!(v.cell_info(1, stationary).display, "12");
    assert!(v.undo());
    assert_eq!(v.cell_info(1, stationary).input, "=Sheet1!$B$1");
    assert_eq!(v.cell_info(0, CellRef::new(1, 1)).input, "");
    assert!(v.redo());
    assert_eq!(v.cell_info(1, stationary).display, "12");
}

#[test]
fn cutting_values_retargets_formula_dependents_across_sheets_once() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.add_sheet();
    let a1 = CellRef::new(0, 0);
    let b1 = CellRef::new(0, 1);
    let c3 = CellRef::new(2, 2);
    let d4 = CellRef::new(3, 3);
    let source = Range { start: a1, end: a1 };
    let selection = Range { start: c3, end: d4 };
    v.set_input(0, a1, "0.125");
    v.format(0, source, &FormatPatch { number_format: Some("0%".into()), ..Default::default() });
    v.set_input(0, b1, "=A1");
    v.set_input(1, b1, "=Sheet1!A1");
    let (text, clipboard) = v.copy(0, source, Some("cut"));
    let (_, repeated) = v.copy(0, source, Some("cut"));
    v.cut(0, source, "cut".into());
    v.paste(1, selection, &text, clipboard);
    assert_eq!(v.cell_info(0, b1).input, "=Sheet2!C3");
    assert_eq!(v.cell_info(1, b1).input, "=Sheet2!C3");
    assert_eq!(v.cell_info(0, b1).display, "0.125");
    assert_eq!(v.cell_info(1, c3).number_format, "0%");
    assert_eq!(v.cell_info(1, d4).input, "");
    v.paste(1, Range { start: d4, end: d4 }, &text, repeated);
    assert_eq!(v.cell_info(0, b1).input, "=Sheet2!C3");
    v.set_input(1, c3, "2");
    assert_eq!(v.cell_info(0, b1).display, "2");
    assert_eq!(v.sheets()[1].value(d4), &Value::Number(0.125));
}

#[test]
fn cutting_all_bounds_of_a_nested_range_preserves_its_value() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.add_sheet();
    let source = Range::parse("A1:C1").unwrap();
    let dest = Range::parse("D1").unwrap();
    let dependent = CellRef::new(0, 3);
    for col in 0..3 {
        v.set_input(0, CellRef::new(0, col), "2");
    }
    v.set_input(0, dependent, "=SUM((A1:B1):C1)");
    assert_eq!(v.cell_info(0, dependent).display, "6");
    let (text, clipboard) = v.copy(0, source, Some("cut"));
    v.cut(0, source, "cut".into());
    v.paste(1, dest, &text, clipboard);
    assert_eq!(v.cell_info(0, dependent).input, "=SUM((Sheet2!D1:E1):Sheet2!F1)");
    assert_eq!(v.cell_info(0, dependent).display, "6");
}

#[test]
fn cutting_dates_between_workbooks_preserves_the_calendar_date() {
    use crate::DateSystem::{From1900, From1904};
    for (from, to, serial, expected) in [(From1900, From1904, 45_000.5, 43_538.5), (From1904, From1900, 43_538.5, 45_000.5)] {
        let mut source = SheetsView::blank(Kind::Sheets);
        let mut target = SheetsView::blank(Kind::Sheets);
        crate::excel_mut(&mut source.doc).date_system = from;
        crate::excel_mut(&mut target.doc).date_system = to;
        let a1 = CellRef::new(0, 0);
        let a2 = CellRef::new(1, 0);
        let a3 = CellRef::new(2, 0);
        for (at, value, format) in [(a1, serial, "yyyy-mm-dd hh:mm"), (a2, 1.5, "[h]:mm"), (a3, 0.5, "hh:mm")] {
            source.set_input(0, at, &value.to_string());
            source.format(0, Range { start: at, end: at }, &FormatPatch { number_format: Some(format.into()), ..Default::default() });
        }
        let range = Range { start: a1, end: a3 };
        let (text, clipboard) = source.copy(0, range, Some("cut"));
        source.cut(0, range, "cut".into());
        target.paste(0, Range { start: a1, end: a1 }, &text, clipboard);
        assert_eq!(target.cell_info(0, a1).display, "2023-03-15 12:00");
        assert_eq!(target.sheets()[0].value(a1), &Value::Number(expected));
        assert_eq!(target.sheets()[0].value(a2), &Value::Number(1.5));
        assert_eq!(target.sheets()[0].value(a3), &Value::Number(0.5));
    }
}

#[test]
fn cutting_a_shared_formula_leaves_its_followers_working() {
    let mut v = SheetsView::blank(Kind::Sheets);
    put_shared(&mut v, CellRef::new(0, 1), Value::Number(0.0), Some("A1+1"), "0", Some("B1:B2"));
    put_shared(&mut v, CellRef::new(1, 1), Value::Number(0.0), None, "0", None);
    let leader = Range::parse("B1").unwrap();
    let (text, clipboard) = v.copy(0, leader, Some("cut"));
    v.cut(0, leader, "cut".into());
    v.paste(0, Range::parse("D1").unwrap(), &text, clipboard);
    let follower = CellRef::parse("B2").unwrap();
    assert_eq!(formula_text(&v, follower).as_deref(), Some("A2+1"));
    v.set_input(0, CellRef::parse("A2").unwrap(), "3");
    assert_eq!(v.cell_info(0, follower).display, "4");
}

#[test]
fn clipboard_copies_shared_formula_followers_without_the_leader() {
    let mut v = SheetsView::blank(Kind::Sheets);
    put_shared(&mut v, CellRef::new(0, 1), Value::Number(0.0), Some("A1+1"), "0", Some("B1:B3"));
    put_shared(&mut v, CellRef::new(1, 1), Value::Number(0.0), None, "0", None);
    put_shared(&mut v, CellRef::new(2, 1), Value::Number(0.0), None, "0", None);
    let dest = CellRef::new(1, 3);
    let (text, clipboard) = v.copy(0, Range { start: CellRef::new(1, 1), end: CellRef::new(2, 1) }, None);
    v.paste(0, Range { start: dest, end: dest }, &text, clipboard);
    assert_eq!(formula_text(&v, dest).as_deref(), Some("C2+1"));
    assert_eq!(formula_text(&v, CellRef::new(2, 3)).as_deref(), Some("C3+1"));
}

#[test]
fn typed_currency_uses_that_symbol_and_impossible_dates_stay_text() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "€5");
    v.set_input(0, CellRef::new(0, 1), "£2.5");
    v.set_input(0, CellRef::new(0, 2), "$9");
    v.set_input(0, CellRef::new(1, 0), "-€5");
    v.set_input(0, CellRef::new(1, 1), "(£4)");
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "€5.00");
    assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "£2.50");
    assert_eq!(v.cell_info(0, CellRef::new(0, 2)).display, "$9.00");
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "-€5.00");
    assert_eq!(v.cell_info(0, CellRef::new(1, 1)).display, "-£4.00");
    assert_eq!(crate::format_of(&v.doc, 0, CellRef::new(0, 0)).number_format, "\"€\"#,##0.00");
    assert_eq!(crate::format_of(&v.doc, 0, CellRef::new(0, 1)).number_format, "\"£\"#,##0.00");
    assert_eq!(crate::format_of(&v.doc, 0, CellRef::new(0, 2)).number_format, "\"$\"#,##0.00");

    v.set_input(0, CellRef::new(2, 0), "2/31/2026");
    v.set_input(0, CellRef::new(2, 1), "1900-02-29");
    v.set_input(0, CellRef::new(2, 2), "2024-02-29");
    v.set_input(0, CellRef::new(3, 0), "2026-02-29");
    v.set_input(0, CellRef::new(3, 1), "4/31/2026");
    assert_eq!(v.sheets()[0].value(CellRef::new(2, 0)), &Value::Text("2/31/2026".into()));
    assert_eq!(v.sheets()[0].value(CellRef::new(2, 1)), &Value::Text("1900-02-29".into()));
    assert_eq!(v.sheets()[0].value(CellRef::new(3, 0)), &Value::Text("2026-02-29".into()));
    assert_eq!(v.sheets()[0].value(CellRef::new(3, 1)), &Value::Text("4/31/2026".into()));
    assert!(matches!(v.sheets()[0].value(CellRef::new(2, 2)), Value::Number(_)));
    assert_eq!(v.cell_info(0, CellRef::new(2, 2)).display, "2024-02-29");
}

#[test]
fn fit_columns_truncates_on_character_boundaries() {
    let sample = crate::numfmt::format(&Value::Number(123.45), "0.00 \"€\"", crate::DateSystem::default()).text;
    assert_eq!(sample, "123.45 €");
    assert!(sample.len() > 9 && !sample.is_char_boundary(9), "byte 9 sits inside the euro sign");

    let mut v = SheetsView::blank(Kind::Sheets);
    let wide = CellRef::new(0, 0);
    let euro = CellRef::new(0, 1);
    v.sheets_mut()[0].set(wide, Value::Number(1_234_567.89));
    v.sheets_mut()[0].set(euro, Value::Number(123.45));
    for at in [wide, euro] {
        let mut f = crate::format_of(&v.doc, 0, at);
        f.number_format = "0.00 \"€\"".into();
        crate::set_format(&mut v.doc, 0, at, &f);
    }
    let mut host = FixedMeasurer::default();
    v.fit_columns(&mut host, 0);
    assert!(v.grid(0).width(0) > v.grid(0).default_width);
}

#[test]
fn fit_column_measures_the_widest_text_and_skips_merged_cells() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let mut host = FixedMeasurer::default();
    assert_eq!(v.fit_column(&mut host, 0, 0), None);
    v.set_input(0, CellRef::new(0, 0), "short");
    v.set_input(0, CellRef::new(5, 0), "a much longer piece of text");
    let wide = v.fit_column(&mut host, 0, 0).unwrap();
    v.set_input(0, CellRef::new(5, 0), "mid length");
    let mid = v.fit_column(&mut host, 0, 0).unwrap();
    assert!(wide > mid, "{wide} > {mid}");
    // Text in a cell merged across columns doesn't widen the first one.
    v.set_input(0, CellRef::new(7, 0), "merged across two columns and much wider still");
    v.toggle_merge(0, Range { start: CellRef::new(7, 0), end: CellRef::new(7, 1) });
    assert_eq!(v.fit_column(&mut host, 0, 0), Some(mid));
}

#[test]
fn ctrl_enter_fills_a_range_in_one_step_and_moves_formulas() {
    let mut v = SheetsView::blank(Kind::Sheets);
    for r in 0..3 {
        v.set_input(0, CellRef::new(r, 0), &(r + 1).to_string());
    }
    let b = Range { start: CellRef::new(0, 1), end: CellRef::new(2, 1) };
    v.fill_input(0, b, CellRef::new(0, 1), "=A1*10");
    let col = |v: &SheetsView, c: u32| (0..3).map(|r| v.cell_info(0, CellRef::new(r, c)).display).collect::<Vec<_>>();
    assert_eq!(col(&v, 1), ["10", "20", "30"]);
    assert_eq!(v.cell_info(0, CellRef::new(2, 1)).input, "=A3*10");
    v.fill_input(0, b, CellRef::new(2, 1), "same");
    assert_eq!(col(&v, 1), ["same", "same", "same"]);
    // One undo takes the whole fill back.
    assert!(v.undo());
    assert_eq!(col(&v, 1), ["10", "20", "30"]);
}

#[test]
fn deleting_a_sheet_selects_a_shown_one_and_keeps_one_shown() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.add_sheet();
    v.add_sheet();
    // Sheet1, a hidden Sheet2, Sheet3: deleting Sheet3 goes back past the hidden one.
    v.sheets_mut()[1].hidden = true;
    v.delete_sheet(2);
    assert_eq!(v.sheets().len(), 2);
    assert_eq!(v.selection().sheet, 0);
    // Sheet1 is the only one shown, so it stays.
    v.delete_sheet(0);
    assert_eq!(v.sheets().len(), 2);
    // With the first sheet hidden, deleting the second selects the one after it.
    v.add_sheet();
    v.sheets_mut()[0].hidden = true;
    v.sheets_mut()[1].hidden = false;
    v.delete_sheet(1);
    assert_eq!(v.sheets()[v.selection().sheet].name, "Sheet3");
    assert!(!v.sheets()[v.selection().sheet].hidden);
}

#[test]
fn a_cut_stays_pending_until_its_cells_change() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "x");
    let a1 = Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) };
    v.cut(0, a1, "first".into());
    assert_eq!(v.pending_cut_id(), Some("first"));
    v.set_input(0, CellRef::new(0, 0), "y");
    assert_eq!(v.pending_cut_id(), None);
}

fn put_shared(v: &mut SheetsView, at: CellRef, value: Value, formula: Option<&str>, si: &str, range: Option<&str>) {
    let cell = v.sheets_mut()[0].cell_mut(at);
    cell.value = value;
    cell.formula = formula.map(|s| Box::new(s.to_string()));
    let mut f = Element::new(ns::X, "f").with_attr("", "t", "shared").with_attr("", "si", si);
    if let Some(range) = range {
        f.set_attr("", "ref", range);
    }
    let f = match formula {
        Some(text) => f.with_text(text),
        None => f,
    };
    cell.origin = Origin::new(Element::new(ns::X, "c").with_child(f));
}

fn put_formula(v: &mut SheetsView, at: CellRef, formula: &str) {
    let cell = v.sheets_mut()[0].cell_mut(at);
    cell.formula = Some(Box::new(formula.to_string()));
    cell.value = Value::Number(0.0);
}

fn formula_text(v: &SheetsView, at: CellRef) -> Option<String> {
    v.sheets()[0].cell(at).and_then(|c| c.formula.as_deref().cloned())
}

fn sheet_xml(bytes: &[u8], part: &str) -> String {
    String::from_utf8(Package::read(bytes).unwrap().part(part).unwrap().to_vec()).unwrap()
}

#[test]
fn shift_rows_keeps_shared_formulas_and_moves_references() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.add_sheet();
    v.rename_sheet(1, "Other");
    v.sheets_mut()[1].set(CellRef::new(0, 0), Value::Number(3.0));
    v.sheets_mut()[0].set(CellRef::new(0, 1), Value::Number(10.0));
    v.sheets_mut()[0].set(CellRef::new(1, 1), Value::Number(20.0));
    v.sheets_mut()[0].set(CellRef::new(9, 0), Value::Number(5.0));
    v.sheets_mut()[0].set(CellRef::new(10, 0), Value::Number(6.0));
    v.sheets_mut()[0].set(CellRef::new(11, 0), Value::Number(7.0));
    v.sheets_mut()[0].set(CellRef::new(0, 4), Value::Number(100.0));
    v.sheets_mut()[0].set(CellRef::new(5, 25), Value::Number(1.0));
    v.sheets_mut()[0].set(CellRef::new(6, 25), Value::Number(2.0));
    v.sheets_mut()[0].set(CellRef::new(7, 25), Value::Number(4.0));
    // Above the insertion, so the group and its references stay shared.
    put_shared(&mut v, CellRef::new(0, 0), Value::Number(0.0), Some("B1+1"), "0", Some("A1:A2"));
    put_shared(&mut v, CellRef::new(1, 0), Value::Number(0.0), None, "0", None);
    // Below the insertion: every cell of the group has to become its own formula.
    put_shared(&mut v, CellRef::new(9, 2), Value::Number(0.0), Some("A10+1"), "1", Some("C10:C12"));
    put_shared(&mut v, CellRef::new(10, 2), Value::Number(0.0), None, "1", None);
    put_shared(&mut v, CellRef::new(11, 2), Value::Number(0.0), None, "1", None);
    put_formula(&mut v, CellRef::new(1, 6), "SUM(Z6:Z8)");
    put_formula(&mut v, CellRef::new(9, 3), "$E$1+A10");
    put_formula(&mut v, CellRef::new(9, 5), "Other!A1+A10");

    v.shift_rows(0, 5, 1);

    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).input, "=B1+1");
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).input, "=B2+1");
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "11");
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "21");
    assert_eq!(formula_text(&v, CellRef::new(10, 2)).as_deref(), Some("A11+1"));
    assert_eq!(formula_text(&v, CellRef::new(11, 2)).as_deref(), Some("A12+1"));
    assert_eq!(formula_text(&v, CellRef::new(12, 2)).as_deref(), Some("A13+1"));
    assert_eq!(v.cell_info(0, CellRef::new(10, 2)).display, "6");
    assert_eq!(v.cell_info(0, CellRef::new(11, 2)).display, "7");
    assert_eq!(v.cell_info(0, CellRef::new(12, 2)).display, "8");
    assert_eq!(formula_text(&v, CellRef::new(1, 6)).as_deref(), Some("SUM(Z7:Z9)"));
    assert_eq!(v.cell_info(0, CellRef::new(1, 6)).display, "7");
    assert_eq!(formula_text(&v, CellRef::new(10, 3)).as_deref(), Some("$E$1+A11"));
    assert_eq!(v.cell_info(0, CellRef::new(10, 3)).display, "105");
    assert_eq!(formula_text(&v, CellRef::new(10, 5)).as_deref(), Some("Other!A1+A11"));
    assert_eq!(v.cell_info(0, CellRef::new(10, 5)).display, "8");

    let part = v.sheets()[0].part.clone().unwrap();
    let bytes = v.save().unwrap();
    let xml = sheet_xml(&bytes, &part);
    assert!(xml.contains(r#"t="shared""#), "{xml}");
    assert!(xml.contains("<f>A11+1</f>"), "{xml}");
    assert!(xml.contains("<f>A13+1</f>"), "{xml}");
    assert!(!xml.contains(r#"si="1""#), "the moved group is no longer shared\n{xml}");

    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    crate::recalculate(&mut back.doc, None);
    assert_eq!(back.cell_info(0, CellRef::new(1, 0)).input, "=B2+1");
    assert_eq!(back.cell_info(0, CellRef::new(1, 0)).display, "21");
    assert_eq!(formula_text(&back, CellRef::new(10, 2)).as_deref(), Some("A11+1"));
    assert_eq!(back.cell_info(0, CellRef::new(10, 2)).display, "6");
    assert_eq!(back.cell_info(0, CellRef::new(12, 2)).display, "8");
    assert_eq!(back.cell_info(0, CellRef::new(10, 5)).input, "=Other!A1+A11");
    assert_eq!(back.cell_info(0, CellRef::new(10, 5)).display, "8");
}

#[test]
fn deleting_a_shared_leader_keeps_follower_formulas() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.sheets_mut()[0].set(CellRef::new(9, 0), Value::Number(100.0));
    v.sheets_mut()[0].set(CellRef::new(10, 0), Value::Number(200.0));
    v.sheets_mut()[0].set(CellRef::new(11, 0), Value::Number(300.0));
    put_shared(&mut v, CellRef::new(0, 1), Value::Number(0.0), Some("A10*2"), "0", Some("B1:B3"));
    put_shared(&mut v, CellRef::new(1, 1), Value::Number(0.0), None, "0", None);
    put_shared(&mut v, CellRef::new(2, 1), Value::Number(0.0), None, "0", None);

    v.shift_rows(0, 0, -1);

    assert!(v.sheets()[0].cell(CellRef::new(0, 1)).unwrap().formula.is_some(), "the follower that lost its leader still has a formula");
    assert_eq!(formula_text(&v, CellRef::new(0, 1)).as_deref(), Some("A10*2"));
    assert_eq!(formula_text(&v, CellRef::new(1, 1)).as_deref(), Some("A11*2"));
    assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "400");
    assert_eq!(v.cell_info(0, CellRef::new(1, 1)).display, "600");

    let part = v.sheets()[0].part.clone().unwrap();
    let bytes = v.save().unwrap();
    let xml = sheet_xml(&bytes, &part);
    assert!(xml.contains("<f>A10*2</f>"), "{xml}");
    assert!(xml.contains("<f>A11*2</f>"), "{xml}");
    assert!(!xml.contains(r#"t="shared""#), "{xml}");

    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    crate::recalculate(&mut back.doc, None);
    assert_eq!(formula_text(&back, CellRef::new(0, 1)).as_deref(), Some("A10*2"));
    assert_eq!(formula_text(&back, CellRef::new(1, 1)).as_deref(), Some("A11*2"));
    assert_eq!(back.cell_info(0, CellRef::new(0, 1)).display, "400");
    assert_eq!(back.cell_info(0, CellRef::new(1, 1)).display, "600");
}

#[test]
fn shift_cols_keeps_shared_formulas_and_moves_references() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.sheets_mut()[0].set(CellRef::new(20, 0), Value::Number(3.0));
    put_shared(&mut v, CellRef::new(20, 1), Value::Number(0.0), Some("A21*10"), "0", Some("B21:D21"));
    put_shared(&mut v, CellRef::new(20, 2), Value::Number(0.0), None, "0", None);
    put_shared(&mut v, CellRef::new(20, 3), Value::Number(0.0), None, "0", None);

    v.shift_cols(0, 1, 1);

    assert_eq!(formula_text(&v, CellRef::new(20, 2)).as_deref(), Some("A21*10"));
    assert_eq!(formula_text(&v, CellRef::new(20, 3)).as_deref(), Some("C21*10"));
    assert_eq!(formula_text(&v, CellRef::new(20, 4)).as_deref(), Some("D21*10"));
    assert_eq!(v.cell_info(0, CellRef::new(20, 2)).display, "30");
    assert_eq!(v.cell_info(0, CellRef::new(20, 3)).display, "300");
    assert_eq!(v.cell_info(0, CellRef::new(20, 4)).display, "3000");

    let bytes = v.save().unwrap();
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    crate::recalculate(&mut back.doc, None);
    assert_eq!(formula_text(&back, CellRef::new(20, 2)).as_deref(), Some("A21*10"));
    assert_eq!(formula_text(&back, CellRef::new(20, 3)).as_deref(), Some("C21*10"));
    assert_eq!(formula_text(&back, CellRef::new(20, 4)).as_deref(), Some("D21*10"));
    assert_eq!(back.cell_info(0, CellRef::new(20, 4)).display, "3000");
}

#[test]
fn shared_follower_range_expands_when_the_leader_does_not() {
    // A1's range ends above the insertion; A2's copied range includes it. Keeping them shared
    // would leave A2 one row short.
    let mut v = SheetsView::blank(Kind::Sheets);
    for (row, n) in [1.0, 10.0, 100.0, 1_000.0, 10_000.0].into_iter().enumerate() {
        v.sheets_mut()[0].set(CellRef::new(row as u32, 25), Value::Number(n));
    }
    put_shared(&mut v, CellRef::new(0, 0), Value::Number(0.0), Some("SUM(Z1:Z4)"), "0", Some("A1:A2"));
    put_shared(&mut v, CellRef::new(1, 0), Value::Number(0.0), None, "0", None);

    v.shift_rows(0, 4, 1);

    assert_eq!(formula_text(&v, CellRef::new(0, 0)).as_deref(), Some("SUM(Z1:Z4)"));
    assert_eq!(formula_text(&v, CellRef::new(1, 0)).as_deref(), Some("SUM(Z2:Z6)"));
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "1111");
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "11110");

    let bytes = v.save().unwrap();
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    crate::recalculate(&mut back.doc, None);
    assert_eq!(formula_text(&back, CellRef::new(1, 0)).as_deref(), Some("SUM(Z2:Z6)"));
    assert_eq!(back.cell_info(0, CellRef::new(1, 0)).display, "11110");
}

fn other_formula(v: &SheetsView, sheet: usize, at: &str) -> Option<String> {
    v.sheets()[sheet].cell(CellRef::parse(at).unwrap()).and_then(|c| c.formula.as_deref().cloned())
}

fn name_formulas(v: &SheetsView) -> Vec<String> {
    crate::names(&v.doc).iter().map(|n| n.formula.clone()).collect()
}

#[test]
fn shifting_rows_and_columns_moves_references_on_other_sheets_and_in_names() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.rename_sheet(0, "Data");
    v.add_sheet();
    v.rename_sheet(1, "Summary");
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let workbook = String::from_utf8(pkg.part("xl/workbook.xml").unwrap().to_vec()).unwrap();
    assert!(workbook.contains("</sheets>"), "{workbook}");
    let workbook = workbook.replace(
        "</sheets>",
        r#"</sheets><definedNames><definedName name="Rate">Data!$B$2</definedName><definedName name="Inputs">'Data'!$A$1:$A$3</definedName></definedNames>"#,
    );
    pkg.replace("xl/workbook.xml", workbook.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap();
    for (at, input) in [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B2", "0.5")] {
        v.set_input(0, CellRef::parse(at).unwrap(), input);
    }
    for (at, input) in [("A1", "=SUM(Data!A1:A3)"), ("A2", "=Rate*10"), ("A3", "=SUM(Inputs)"), ("A4", "=A1"), ("B1", "=Data!B2*2")] {
        v.set_input(1, CellRef::parse(at).unwrap(), input);
    }
    // A shared group on Summary whose references to Data move.
    for (row, text, range) in [(0, Some("Data!A1*100"), Some("C1:C2")), (1, None, None)] {
        let cell = v.sheets_mut()[1].cell_mut(CellRef::new(row, 2));
        cell.formula = text.map(|s| Box::new(s.to_string()));
        let mut f = Element::new(ns::X, "f").with_attr("", "t", "shared").with_attr("", "si", "0");
        if let Some(range) = range {
            f.set_attr("", "ref", range);
        }
        if let Some(text) = text {
            f = f.with_text(text);
        }
        cell.origin = Origin::new(Element::new(ns::X, "c").with_child(f));
    }

    // A row inserted above Data's row 2.
    v.shift_rows(0, 1, 1);

    assert_eq!(other_formula(&v, 1, "A1").as_deref(), Some("SUM(Data!A1:A4)"));
    assert_eq!(other_formula(&v, 1, "A4").as_deref(), Some("A1"), "a reference on its own sheet stays");
    assert_eq!(other_formula(&v, 1, "B1").as_deref(), Some("Data!B3*2"));
    assert_eq!(other_formula(&v, 1, "C1").as_deref(), Some("Data!A1*100"));
    assert_eq!(other_formula(&v, 1, "C2").as_deref(), Some("Data!A3*100"));
    assert_eq!(name_formulas(&v), ["Data!$B$3", "'Data'!$A$1:$A$4"]);
    for (at, shown) in [("A1", "6"), ("A2", "5"), ("A3", "6"), ("A4", "6"), ("B1", "1"), ("C1", "100"), ("C2", "200")] {
        assert_eq!(v.cell_info(1, CellRef::parse(at).unwrap()).display, shown, "Summary!{at}");
    }

    let bytes = v.save().unwrap();
    let workbook = sheet_xml(&bytes, "xl/workbook.xml");
    assert!(workbook.contains(r#"<definedName name="Rate">Data!$B$3</definedName>"#), "{workbook}");
    assert!(workbook.contains(r#"<definedName name="Inputs">'Data'!$A$1:$A$4</definedName>"#), "{workbook}");
    let part = v.sheets()[1].part.clone().unwrap();
    let xml = sheet_xml(&bytes, &part);
    assert!(xml.contains("<f>SUM(Data!A1:A4)</f>"), "{xml}");
    assert!(xml.contains("<f>Data!A3*100</f>"), "{xml}");
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    crate::recalculate(&mut back.doc, None);
    assert_eq!(name_formulas(&back), ["Data!$B$3", "'Data'!$A$1:$A$4"]);
    for (at, shown) in [("A1", "6"), ("A2", "5"), ("A3", "6"), ("B1", "1"), ("C2", "200")] {
        assert_eq!(back.cell_info(1, CellRef::parse(at).unwrap()).display, shown, "reopened Summary!{at}");
    }

    v.undo();
    assert_eq!(other_formula(&v, 1, "A1").as_deref(), Some("SUM(Data!A1:A3)"));
    assert_eq!(other_formula(&v, 1, "B1").as_deref(), Some("Data!B2*2"));
    assert_eq!(other_formula(&v, 1, "C2"), None, "the shared follower is back");
    assert_eq!(v.cell_info(1, CellRef::parse("C2").unwrap()).display, "200");
    assert_eq!(name_formulas(&v), ["Data!$B$2", "'Data'!$A$1:$A$3"]);
    let workbook = sheet_xml(&v.save().unwrap(), "xl/workbook.xml");
    assert!(workbook.contains(r#"<definedName name="Rate">Data!$B$2</definedName>"#), "{workbook}");
    v.redo();
    assert_eq!(other_formula(&v, 1, "A1").as_deref(), Some("SUM(Data!A1:A4)"));
    assert_eq!(name_formulas(&v), ["Data!$B$3", "'Data'!$A$1:$A$4"]);
    v.undo();

    // Deleting Data's first row, and inserting a column before its first.
    v.shift_rows(0, 0, -1);
    assert_eq!(other_formula(&v, 1, "A1").as_deref(), Some("SUM(Data!A1:A2)"));
    assert_eq!(other_formula(&v, 1, "B1").as_deref(), Some("Data!B1*2"));
    assert_eq!(other_formula(&v, 1, "C1").as_deref(), Some("#REF!*100"));
    assert_eq!(name_formulas(&v), ["Data!$B$1", "'Data'!$A$1:$A$2"]);
    assert_eq!(v.cell_info(1, CellRef::parse("A3").unwrap()).display, "5");
    v.shift_cols(0, 0, 1);
    assert_eq!(other_formula(&v, 1, "A1").as_deref(), Some("SUM(Data!B1:B2)"));
    assert_eq!(other_formula(&v, 1, "B1").as_deref(), Some("Data!C1*2"));
    assert_eq!(other_formula(&v, 1, "A4").as_deref(), Some("A1"));
    assert_eq!(name_formulas(&v), ["Data!$C$1", "'Data'!$B$1:$B$2"]);
    assert_eq!(v.cell_info(1, CellRef::parse("A2").unwrap()).display, "5");

    // Shifting Summary leaves Data's references and the names alone.
    v.shift_rows(1, 0, 1);
    assert_eq!(other_formula(&v, 1, "B2").as_deref(), Some("Data!C1*2"));
    assert_eq!(other_formula(&v, 1, "A5").as_deref(), Some("A2"));
    assert_eq!(name_formulas(&v), ["Data!$C$1", "'Data'!$B$1:$B$2"]);
}

#[test]
fn shifting_rows_keeps_other_sheets_array_shared_and_external_formulas() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.rename_sheet(0, "Data");
    v.add_sheet();
    v.rename_sheet(1, "Summary");
    let mut v = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    let markup = |t: &str, range: Option<&str>, si: Option<&str>, text: Option<&str>| {
        let mut f = Element::new(ns::X, "f").with_attr("", "t", t);
        if let Some(range) = range {
            f.set_attr("", "ref", range);
        }
        if let Some(si) = si {
            f.set_attr("", "si", si);
        }
        if let Some(text) = text {
            f = f.with_text(text);
        }
        Origin::new(Element::new(ns::X, "c").with_child(f))
    };
    let s = &mut v.sheets_mut()[1];
    let cell = s.cell_mut(CellRef::parse("D1").unwrap());
    cell.formula = Some(Box::new("Data!A1:A3*2".into()));
    cell.origin = markup("array", Some("D1:D3"), None, Some("Data!A1:A3*2"));
    let cell = s.cell_mut(CellRef::parse("E1").unwrap());
    cell.formula = Some(Box::new("[1]Data!A1".into()));
    let cell = s.cell_mut(CellRef::parse("F1").unwrap());
    cell.formula = Some(Box::new("Data!A2+Table1[Col]".into()));
    cell.origin = markup("shared", Some("F1:F2"), Some("0"), Some("Data!A2+Table1[Col]"));
    s.cell_mut(CellRef::parse("F2").unwrap()).origin = markup("shared", None, Some("0"), None);

    v.shift_rows(0, 1, 1);

    assert_eq!(other_formula(&v, 1, "D1").as_deref(), Some("Data!A1:A4*2"));
    assert_eq!(other_formula(&v, 1, "E1").as_deref(), Some("[1]Data!A1"), "another workbook's Data stays");
    assert_eq!(other_formula(&v, 1, "F1").as_deref(), Some("Data!A3+Table1[Col]"));
    let bytes = v.save().unwrap();
    let part = v.sheets()[1].part.clone().unwrap();
    let xml = sheet_xml(&bytes, &part);
    assert!(xml.contains(r#"<f t="array" ref="D1:D3">Data!A1:A4*2</f>"#), "{xml}");
    assert!(xml.contains("[1]Data!A1"), "{xml}");
    assert!(xml.contains(r#"<f t="shared" ref="F1:F2" si="0">Data!A3+Table1[Col]</f>"#), "the shared leader stays: {xml}");

    v.undo();
    assert_eq!(other_formula(&v, 1, "D1").as_deref(), Some("Data!A1:A3*2"));
    let xml = sheet_xml(&v.save().unwrap(), &part);
    assert!(xml.contains(r#"<f t="array" ref="D1:D3">Data!A1:A3*2</f>"#), "{xml}");
}

#[test]
fn sheet_size_is_kept_in_a_hidden_name_and_follows_the_sheet() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "a");
    // Without a size, room past what's used.
    assert_eq!((v.grid(0).rows, v.grid(0).cols), (201, 52));
    v.set_sheet_size(0, 30, 8);
    assert_eq!((v.grid(0).rows, v.grid(0).cols), (30, 8));
    v.undo();
    assert_eq!(v.sheets()[0].size, None);
    v.redo();
    // Never fewer than what's there.
    v.set_input(0, CellRef::new(39, 9), "far");
    assert_eq!((v.grid(0).rows, v.grid(0).cols), (40, 10));
    // Inserting and deleting rows and columns carry the size along.
    v.shift_rows(0, 0, 2);
    v.shift_cols(0, 0, -1);
    assert_eq!(v.sheets()[0].size, Some((32, 7)));

    v.add_sheet();
    v.set_sheet_size(1, 5000, 40);
    v.rename_sheet(1, "Big one");
    let bytes = v.save().unwrap();
    let workbook = sheet_xml(&bytes, "xl/workbook.xml");
    assert!(workbook.contains(r#"<definedName name="Writan.SheetSize" localSheetId="1" hidden="1">{5000,40}</definedName>"#), "{workbook}");
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    assert_eq!(back.sheets()[0].size, Some((32, 7)));
    assert_eq!((back.grid(1).rows, back.grid(1).cols), (5000, 40));

    // Deleting the first sheet moves the second's size to its new place; saving again keeps one name.
    back.delete_sheet(0);
    let again = back.save().unwrap();
    let workbook = sheet_xml(&again, "xl/workbook.xml");
    assert_eq!(workbook.matches("Writan.SheetSize").count(), 1, "{workbook}");
    assert!(workbook.contains(r#"localSheetId="0" hidden="1">{5000,40}"#), "{workbook}");
    let back = SheetsView::open(&again, "Book.xlsx").unwrap();
    assert_eq!(back.sheets()[0].size, Some((5000, 40)));
}

#[test]
fn a_row_numbered_past_excel_stops_at_its_last_row() {
    // A damaged sheet's row 2147483648 once asked for 16 GB of row positions.
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    let xml = sheet_xml(&bytes, "xl/worksheets/sheet1.xml");
    let rows = r#"<sheetData><row r="2147483648"><c r="A1"><v>1</v></c></row><row><c r="ZZZ2"><v>2</v></c></row></sheetData>"#;
    let xml = xml.replace("<sheetData></sheetData>", rows);
    assert!(xml.contains("2147483648"), "{xml}");
    pkg.replace("xl/worksheets/sheet1.xml", xml.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap();
    let g = v.grid(0);
    assert_eq!((g.rows, g.cols), (crate::MAX_ROWS, crate::MAX_COLS));
    assert!(g.content.0 <= g.rows && g.content.1 <= g.cols);
    let mut host = FixedMeasurer::default();
    v.paint(&mut host, 0, 0, 20, 0, 10);
}

#[test]
fn other_kinds_of_file_are_an_error_not_a_crash() {
    let word = office_core::Compiler::new().write(&Document::new(Kind::Word), Kind::Word).unwrap();
    let e = SheetsView::open(&word, "renamed.xlsx").err().expect("a Word file isn't a workbook");
    assert_eq!(e.to_string(), "this is a Word document, not an Excel workbook");
}

#[test]
fn a_circular_reference_is_reported_and_saves_zero() {
    let a1 = CellRef::new(0, 0);
    let mut v = SheetsView::blank(Kind::Sheets);
    assert!(v.circular().is_empty());
    v.set_input(0, a1, "=A1+1");
    assert_eq!(v.cell_info(0, a1).display, "0", "not what one step round the loop gives");
    assert_eq!(v.circular(), &[(0, a1)]);

    let part = v.sheets()[0].part.clone().unwrap();
    let bytes = v.save().unwrap();
    let xml = sheet_xml(&bytes, &part);
    assert!(xml.contains("<f>A1+1</f><v>0</v>"), "{xml}");

    // Reopened, it's still reported, before any edit.
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    assert_eq!(back.circular(), &[(0, a1)]);
    assert_eq!(back.cell_info(0, a1).display, "0");

    back.set_input(0, a1, "=5");
    assert!(back.circular().is_empty());
    assert_eq!(back.cell_info(0, a1).display, "5");
    back.undo();
    assert_eq!(back.circular(), &[(0, a1)]);
}

#[test]
fn a_circular_reference_saved_with_a_result_opens_as_zero() {
    let a1 = CellRef::new(0, 0);
    let mut v = SheetsView::blank(Kind::Sheets);
    let b1 = CellRef::new(0, 1);
    v.set_input(0, a1, "=A1+1");
    v.set_input(0, b1, "=A1+1");
    // As 0.10.10 saved it: one step round the loop, and B1 with no result yet.
    if let Body::Workbook { sheets } = &mut v.doc.body {
        sheets[0].cell_mut(a1).value = Value::Number(1.0);
        sheets[0].cell_mut(b1).value = Value::Empty;
    }
    let bytes = v.save().unwrap();
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    back.set_now(46000.0);
    assert_eq!(back.circular(), &[(0, a1)]);
    assert_eq!(back.cell_info(0, a1).display, "0");
    assert_eq!(back.cell_info(0, b1).display, "1", "worked out from the loop at 0");

    // Only circular without the clock: it keeps its result.
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_now(46000.0);
    v.set_input(0, a1, "=IFERROR(NOW(),A1)");
    let bytes = v.save().unwrap();
    let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
    back.set_now(46001.0);
    assert!(back.circular().is_empty());
    assert_ne!(back.cell_info(0, a1).display, "0");
}

/// CORPUS-010: conditional formatting, data validation and pictures show.
#[test]
fn conditional_formats_validation_and_pictures_show() {
    let bytes = include_bytes!("../../../../tests/stress/samples/S2-xlsx-cf-validation-picture.xlsx");
    let mut v = SheetsView::open(bytes, "visuals.xlsx").unwrap();
    let mut host = FixedMeasurer::default();
    let p = v.paint(&mut host, 0, 0, 6, 0, 6);
    let grid = v.grid(0).clone();
    let fill_at = |row: u32, col: u32| {
        p.items.iter().find_map(|i| match i {
            Item::Rect { x, y, fill: Some(f), .. } if (*x - grid.x(col)).abs() < 0.5 && (*y - grid.y(row)).abs() < 0.5 => Some(f.clone()),
            _ => None,
        })
    };
    assert_eq!(fill_at(1, 0).as_deref(), Some("#c6efce"));
    assert_eq!(fill_at(2, 0), None);
    assert_eq!(fill_at(2, 1).as_deref(), Some("#ffc7ce"));
    assert_eq!(fill_at(1, 1), None);
    // The color scale runs from red at the lowest score to green at the highest.
    assert_eq!(fill_at(4, 2).as_deref(), Some("#f8696b"));
    assert_eq!(fill_at(1, 2).as_deref(), Some("#63be7b"));
    let bars: Vec<f64> = p
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Rect { x, w, fill: Some(f), .. } if f.starts_with("linear-gradient") && (*x - grid.x(3) - 2.0).abs() < 0.5 => Some(*w),
            _ => None,
        })
        .collect();
    assert_eq!(bars.len(), 4);
    assert!(bars[0] > bars[2] && bars[2] > bars[1] && bars[1] > bars[3], "{bars:?}");
    let icons = p.items.iter().filter(|i| matches!(i, Item::Path { .. })).count();
    assert_eq!(icons, 4);
    let info = v.cell_info(0, CellRef::new(5, 0));
    let validation = info.validation.unwrap();
    assert_eq!(validation.list, Some(vec!["Open".to_string(), "Late".into(), "Done".into()]));
    assert_eq!(validation.prompt.as_deref(), Some("Pick a status"));
    assert_eq!(v.refusal(0, CellRef::new(5, 0), "Lost").map(|r| r.message), Some(Some("Pick Open, Late or Done".into())));
    assert!(v.refusal(0, CellRef::new(5, 0), "late").is_none());
    assert!(v.refusal(0, CellRef::new(5, 1), "anything").is_none());
    let pictures = v.pictures(0);
    assert_eq!(pictures.len(), 1);
    assert_eq!(pictures[0].media, "xl/media/image1.png");
    assert_eq!((pictures[0].x, pictures[0].y), (grid.x(6), grid.y(1)));
    assert!(v.media(&pictures[0].media).is_some_and(|(b, _)| b.starts_with(b"\x89PNG")));
    // Saving keeps the rules and the picture.
    v.set_input(0, CellRef::new(6, 0), "Done");
    let back = SheetsView::open(&v.save().unwrap(), "visuals.xlsx").unwrap();
    assert_eq!(back.sheets()[0].pictures.len(), 1);
    assert!(back.cell_info(0, CellRef::new(5, 0)).validation.is_some());
}

#[test]
fn conditional_formats_reach_cells_that_hold_nothing() {
    use crate::conditional::tests::{book, row, s};
    let rules = r#"<conditionalFormatting sqref="A1:B3"><cfRule type="containsBlanks" dxfId="0" priority="1"><formula>LEN(TRIM(A1))=0</formula></cfRule></conditionalFormatting>"#;
    let green = r#"<dxf><fill><patternFill><bgColor rgb="FF00B050"/></patternFill></fill></dxf>"#;
    let doc = book(&row(1, &[s("A1", "x")]), rules, "", green);
    let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, office_core::Kind::Sheets).unwrap();
    let mut v = SheetsView::open(&bytes, "blanks.xlsx").unwrap();
    let mut host = FixedMeasurer::default();
    let p = v.paint(&mut host, 0, 0, 10, 0, 10);
    let greens = p.items.iter().filter(|i| matches!(i, Item::Rect { fill: Some(f), .. } if f == "#00b050")).count();
    assert_eq!(greens, 5);
}

/// Deleting a row moves conditional formatting, validation and pictures with the cells.
#[test]
fn rules_and_pictures_follow_deleted_rows() {
    let bytes = include_bytes!("../../../../tests/stress/samples/S2-xlsx-cf-validation-picture.xlsx");
    let mut v = SheetsView::open(bytes, "visuals.xlsx").unwrap();
    v.shift_rows(0, 0, -1);
    let check = |v: &mut SheetsView| {
        let mut host = FixedMeasurer::default();
        let p = v.paint(&mut host, 0, 0, 6, 0, 6);
        let grid = v.grid(0).clone();
        let fill_at = |row: u32, col: u32| {
            p.items.iter().find_map(|i| match i {
                Item::Rect { x, y, fill: Some(f), .. } if (*x - grid.x(col)).abs() < 0.5 && (*y - grid.y(row)).abs() < 0.5 => {
                    Some(f.clone())
                }
                _ => None,
            })
        };
        assert_eq!(fill_at(0, 0).as_deref(), Some("#c6efce"));
        assert_eq!(fill_at(3, 1).as_deref(), Some("#ffc7ce"));
        assert_eq!(fill_at(4, 1), None);
        assert!(v.cell_info(0, CellRef::new(0, 0)).validation.is_some());
        assert!(v.cell_info(0, CellRef::new(9, 0)).validation.is_none());
        let pictures = v.pictures(0);
        assert_eq!((pictures[0].x, pictures[0].y), (grid.x(6), grid.y(0)));
    };
    check(&mut v);
    let mut back = SheetsView::open(&v.save().unwrap(), "visuals.xlsx").unwrap();
    check(&mut back);
    // Deleting every row a rule covers takes the rule with it.
    back.shift_rows(0, 0, -10);
    assert!(back.cell_info(0, CellRef::new(0, 0)).validation.is_none());
}

#[test]
fn renaming_sheet_keeps_workbook_references_on_save_and_undo() {
    use crate::conditional::tests::{book, n, row, s};
    let cells = r#"<row r="1"><c r="B1"><f>Other!B1</f></c><c r="C1"><f>Rate*2</f></c><c r="D1"><f>LocalRate*2</f></c><c r="E1"><f t="array" ref="E1">Other!B1*3</f></c><c r="F1"><f t="shared" si="0" ref="F1:F2">Other!B1*4</f></c></row><row r="2"><c r="F2"><f t="shared" si="0"/></c></row>"#;
    let rules = r#"<conditionalFormatting sqref="B1"><cfRule type="expression" dxfId="0" priority="1"><formula>Other!$B$1&gt;0</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="list" sqref="A1"><formula1>Other!$A$1:$A$2</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="A3" location="Other!A1"/></hyperlinks><extLst><ext uri="{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:dataValidations count="1"><x14:dataValidation type="list"><x14:formula1><xm:f>Other!$A$1:$A$2</xm:f></x14:formula1><xm:sqref>A2</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"#;
    let other = row(1, &[s("A1", "North"), n("B1", 8.0)]) + &row(2, &[s("A2", "South"), n("B2", 10.0)]);
    let doc = book(cells, rules, &other, r#"<dxf><fill><patternFill><bgColor rgb="FF00B050"/></patternFill></fill></dxf>"#);
    let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, Kind::Sheets).unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    let workbook = sheet_xml(&bytes, "xl/workbook.xml").replace(
        "</sheets>",
        r#"</sheets><definedNames><definedName name="Rate">Other!$B$1</definedName><definedName name="LocalRate" localSheetId="0" hidden="1">'OTHER'!$B$2</definedName></definedNames>"#,
    );
    pkg.replace("xl/workbook.xml", workbook.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "Rename.xlsx").unwrap();
    v.sheets_mut()[0].charts.push(office_core::model::Chart {
        series: vec![office_core::model::ChartSeries {
            name_ref: Some("Other!$A$1".into()),
            categories: Some("Other!$A$1:$A$2".into()),
            values: "Other!$B$1:$B$2".into(),
            ..Default::default()
        }],
        ..Default::default()
    });

    let assert_values_and_rules = |v: &SheetsView| {
        for (at, shown) in [("B1", "8"), ("C1", "16"), ("D1", "20"), ("E1", "24"), ("F1", "32"), ("F2", "40")] {
            assert_eq!(v.cell_info(0, CellRef::parse(at).unwrap()).display, shown, "{at}");
        }
        for row in [0, 1] {
            let list = v.cell_info(0, CellRef::new(row, 0)).validation.and_then(|i| i.list).unwrap();
            assert_eq!(list, ["North", "South"]);
        }
        assert!(crate::conditional::format_at(&v.doc, 0, CellRef::new(0, 1), None).fill.fg.is_some());
    };
    let assert_renamed = |v: &SheetsView| {
        assert_eq!(v.sheets()[1].name, "Bob's Data");
        assert_eq!(other_formula(v, 0, "B1").as_deref(), Some("'Bob''s Data'!B1"));
        assert_eq!(name_formulas(v), ["'Bob''s Data'!$B$1", "'Bob''s Data'!$B$2"]);
        assert_eq!(crate::names(&v.doc)[1].sheet, Some(0));
        assert!(crate::names(&v.doc)[1].hidden);
        let series = &v.sheets()[0].charts[0].series[0];
        assert_eq!(series.name_ref.as_deref(), Some("'Bob''s Data'!$A$1"));
        assert_eq!(series.categories.as_deref(), Some("'Bob''s Data'!$A$1:$A$2"));
        assert_eq!(series.values, "'Bob''s Data'!$B$1:$B$2");
        assert_values_and_rules(v);
    };

    v.rename_sheet(1, "Bob's Data");
    assert_renamed(&v);
    assert!(v.undo());
    assert_eq!(v.sheets()[1].name, "Other");
    assert_eq!(other_formula(&v, 0, "B1").as_deref(), Some("Other!B1"));
    assert_eq!(name_formulas(&v), ["Other!$B$1", "'OTHER'!$B$2"]);
    assert_values_and_rules(&v);
    assert!(v.redo());
    assert_renamed(&v);

    let saved = v.save().unwrap();
    let part = v.sheets()[0].part.as_deref().unwrap();
    let xml = sheet_xml(&saved, part);
    assert!(xml.contains(r#"<f t="array" ref="E1">'Bob''s Data'!B1*3</f>"#), "{xml}");
    assert!(xml.contains(r#"<f t="shared" si="0" ref="F1:F2">'Bob''s Data'!B1*4</f>"#), "{xml}");
    assert!(xml.contains(r#"location="'Bob''s Data'!A1""#), "{xml}");
    let mut back = SheetsView::open(&saved, "Rename.xlsx").unwrap();
    crate::recalculate(&mut back.doc, None);
    assert_renamed(&back);
}

#[test]
fn renaming_sheet_updates_imported_table_formulas_and_pivot_sources() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.add_sheet();
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let table = "xl/tables/table1.xml";
    let pivot = "xl/pivotCache/pivotCacheDefinition1.xml";
    pkg.put(
        table,
        format!(r#"<table xmlns="{}"><tableColumns count="1"><tableColumn id="1" name="Rate"><calculatedColumnFormula>Sheet2!B2</calculatedColumnFormula></tableColumn></tableColumns></table>"#, ns::X).into_bytes(),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml",
    );
    pkg.put(
        pivot,
        format!(r#"<pivotCacheDefinition xmlns="{}"><cacheSource type="worksheet"><worksheetSource ref="B1:B5" sheet="Sheet2"/></cacheSource></pivotCacheDefinition>"#, ns::X).into_bytes(),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml",
    );
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "Rename.xlsx").unwrap();
    let assert_parts = |v: &mut SheetsView, sheet: &str, reference: &str| {
        let saved = v.save().unwrap();
        assert!(sheet_xml(&saved, pivot).contains(&format!(r#"sheet="{sheet}""#)));
        assert!(sheet_xml(&saved, table).contains(&format!("<calculatedColumnFormula>{reference}</calculatedColumnFormula>")));
    };
    v.rename_sheet(1, "Bob's Data");
    assert_parts(&mut v, "Bob's Data", "'Bob''s Data'!B2");
    assert!(v.undo());
    assert_parts(&mut v, "Sheet2", "Sheet2!B2");
    assert!(v.redo());
    assert_parts(&mut v, "Bob's Data", "'Bob''s Data'!B2");
}

/// Rules on one sheet that read another follow rows deleted there, and undo puts them back.
#[test]
fn rules_follow_rows_deleted_on_the_sheet_they_read() {
    use crate::conditional::tests::{book, n, row, s};
    let rules = r#"<dataValidations count="1"><dataValidation type="list" sqref="A1"><formula1>Other!$A$1:$A$3</formula1></dataValidation></dataValidations>"#;
    let other = row(1, &[s("A1", "North")]) + &row(2, &[s("A2", "South")]) + &row(3, &[n("A3", 3.0)]);
    let doc = book("", rules, &other, "");
    let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, office_core::Kind::Sheets).unwrap();
    let mut v = SheetsView::open(&bytes, "lists.xlsx").unwrap();
    let list = |v: &SheetsView| v.cell_info(0, CellRef::new(0, 0)).validation.and_then(|i| i.list);
    assert_eq!(list(&v).map(|l| l.len()), Some(3));
    v.shift_rows(1, 0, -1);
    assert_eq!(list(&v), Some(vec!["South".to_string(), "3".into()]));
    assert!(v.undo());
    assert_eq!(list(&v).map(|l| l.len()), Some(3));
}

/// Shifting rows keeps the 2010 extension list's `<x14:formula1><xm:f>` shape.
#[test]
fn shifting_rows_keeps_extension_list_formulas_whole() {
    use crate::conditional::tests::{book, n, row, s};
    let rules = r#"<extLst><ext uri="{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:dataValidations count="1"><x14:dataValidation type="list"><x14:formula1><xm:f>Other!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>A5</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"#;
    let other = row(1, &[s("A1", "North")]) + &row(2, &[s("A2", "South")]) + &row(3, &[n("A3", 3.0)]);
    let doc = book("", rules, &other, "");
    let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, office_core::Kind::Sheets).unwrap();
    let mut v = SheetsView::open(&bytes, "lists.xlsx").unwrap();
    v.shift_rows(0, 0, 1);
    let back = SheetsView::open(&v.save().unwrap(), "lists.xlsx").unwrap();
    assert_eq!(back.cell_info(0, CellRef::new(5, 0)).validation.and_then(|i| i.list).map(|l| l.len()), Some(3));
    assert!(back.cell_info(0, CellRef::new(4, 0)).validation.is_none());
}

/// A rule over a whole column survives a row insert, and deleting the first row a relative rule
/// covers leaves its formula written for the new first row.
#[test]
fn rule_ranges_clamp_and_rebase() {
    let bytes = include_bytes!("../../../../tests/stress/samples/S2-xlsx-cf-validation-picture.xlsx");
    let mut v = SheetsView::open(bytes, "visuals.xlsx").unwrap();
    // A2:A5 is green where `$A2="Done"`: rows 2 and 4. Deleting row 2 leaves A2:A4 with Done in A3.
    v.shift_rows(0, 1, -1);
    let green = |v: &SheetsView, row: u32| crate::conditional::format_at(&v.doc, 0, CellRef::new(row, 0), None).fill.fg.is_some();
    assert!(!green(&v, 1));
    assert!(green(&v, 2));
    assert!(!green(&v, 3));

    use crate::conditional::tests::{book, row, s};
    let rules = r#"<dataValidations count="1"><dataValidation type="list" sqref="A1:A1048576"><formula1>"x,y"</formula1></dataValidation></dataValidations>"#;
    let doc = book(&row(1, &[s("A1", "x")]), rules, "", "");
    let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, office_core::Kind::Sheets).unwrap();
    let mut v = SheetsView::open(&bytes, "column.xlsx").unwrap();
    v.shift_rows(0, 3, 2);
    let back = SheetsView::open(&v.save().unwrap(), "column.xlsx").unwrap();
    assert!(back.cell_info(0, CellRef::new(0, 0)).validation.is_some());
    assert!(back.cell_info(0, CellRef::new(1_048_575, 0)).validation.is_some());
}

#[test]
fn spans_grow_shrink_and_go() {
    use super::commands::shift_span;
    assert_eq!(shift_span(1, 4, 3, 2, 100), Some((1, 6)));
    assert_eq!(shift_span(1, 99, 3, 2, 100), Some((1, 99)));
    assert_eq!(shift_span(1, 4, 1, -1, 100), Some((1, 3)));
    assert_eq!(shift_span(1, 4, 0, -2, 100), Some((0, 2)));
    assert_eq!(shift_span(2, 3, 1, -5, 100), None);
    assert_eq!(shift_span(98, 99, 3, 2, 100), None);
}

/// When the first range of a rule is deleted, its formulas are rewritten for the next range's
/// first cell along both axes.
#[test]
fn rules_rebase_onto_a_range_in_another_column() {
    use crate::conditional::tests::{book, row, s};
    let rules = r#"<conditionalFormatting sqref="A2 C5"><cfRule type="expression" dxfId="0" priority="1"><formula>B2="y"</formula></cfRule></conditionalFormatting>"#;
    let green = r#"<dxf><fill><patternFill><bgColor rgb="FF00B050"/></patternFill></fill></dxf>"#;
    let doc = book(&row(5, &[s("C5", "x"), s("D5", "y")]), rules, "", green);
    let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, office_core::Kind::Sheets).unwrap();
    let mut v = SheetsView::open(&bytes, "rebase.xlsx").unwrap();
    let on = |v: &SheetsView, at: &str| crate::conditional::format_at(&v.doc, 0, CellRef::parse(at).unwrap(), None).fill.fg.is_some();
    assert!(on(&v, "C5"));
    v.shift_rows(0, 1, -1);
    assert!(on(&v, "C4"));
}

#[test]
fn range_snapshot_evaluates_formulas_and_preserves_alignment() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "Item");
    v.set_input(0, CellRef::new(0, 1), "Price");
    v.set_input(0, CellRef::new(1, 0), "Apple");
    v.set_input(0, CellRef::new(1, 1), "12");
    v.set_input(0, CellRef::new(2, 0), "Total");
    v.set_input(0, CellRef::new(2, 1), "=B2*2");
    let snap = v.range_snapshot(0, Range::parse("A1:B3").unwrap()).unwrap();
    assert_eq!(snap.range, "A1:B3");
    assert_eq!(snap.rows.len(), 3);
    assert_eq!(snap.rows[0][0].text, "Item");
    assert_eq!(snap.rows[1][1].text, "12");
    assert_eq!(snap.rows[1][1].align.as_deref(), Some("right"));
    assert_eq!(snap.rows[2][1].text, "24");
}

#[test]
fn overwriting_circular_formula_with_plain_value_clears_circular() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "=A1+1");
    assert_eq!(v.circular(), vec![(0, CellRef::new(0, 0))]);
    v.set_input(0, CellRef::new(0, 0), "5");
    assert!(v.circular().is_empty(), "circular list should clear when formula is replaced: {:?}", v.circular());
}

#[test]
fn mixed_paste_recalculates_formulas_without_overwriting_plain_inputs() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let start = Range::parse("A1").unwrap();
    v.paste(0, start, "=1+1\t3\t4\t=SUM(A1:C1)\t=D1+B1", None);
    let row = |v: &SheetsView| (0..5).map(|c| v.cell_info(0, CellRef::new(0, c)).display).collect::<Vec<_>>();
    assert_eq!(row(&v), ["2", "3", "4", "9", "12"]);
    v.paste(0, start, "5\t=A1*2\t7", None);
    assert_eq!(row(&v), ["5", "10", "7", "22", "32"]);
    assert!(v.undo());
    assert_eq!(row(&v), ["2", "3", "4", "9", "12"]);
}

#[test]
fn edits_recalculate_like_a_full_pass() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let show = |v: &SheetsView, r: u32, c: u32| v.cell_info(0, CellRef::new(r, c)).display;
    // A formula of a blank cell is blank to COUNTA, though its stored result is 0.
    v.set_input(0, CellRef::new(0, 0), "=Z1");
    v.set_input(0, CellRef::new(0, 1), "=COUNTA(A1)");
    assert_eq!(show(&v, 0, 1), "0");
    // A range made of two references (A1):(A3) depends on the cells between them.
    v.set_input(0, CellRef::new(0, 5), "1");
    v.set_input(0, CellRef::new(1, 5), "2");
    v.set_input(0, CellRef::new(2, 5), "3");
    v.set_input(0, CellRef::new(0, 6), "=SUM((F1):(F3))");
    assert_eq!(show(&v, 0, 6), "6");
    v.set_input(0, CellRef::new(1, 5), "20");
    assert_eq!(show(&v, 0, 6), "24");
}

#[test]
fn exact_lookup_through_a_chain_deeper_than_the_depth_limit() {
    let mut v = SheetsView::blank(Kind::Sheets);
    // B1 reads B2, which reads B3 … down to B301: deeper than one pass works out at once.
    for r in 0..300 {
        v.set_input(0, CellRef::new(r, 1), &format!("=B{}", r + 2));
    }
    v.set_input(0, CellRef::new(300, 1), "41");
    v.set_input(0, CellRef::new(0, 0), "=MATCH(42,B1:B2,0)");
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "#N/A");
    v.set_input(0, CellRef::new(300, 1), "42");
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "1");
}

#[test]
fn open_uncached_formula_reads_stored_cached_dependency() {
    let blank = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut pkg = Package::read(&blank).unwrap();
    let sheet_xml = String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
    let rows = r#"<row r="1"><c r="A1"><f>1+1</f><v>50</v></c><c r="B1"><f>A1+1</f></c></row>"#;
    let patched = sheet_xml
        .replace("<sheetData/>", &format!("<sheetData>{rows}</sheetData>"))
        .replace("<sheetData></sheetData>", &format!("<sheetData>{rows}</sheetData>"));
    assert_ne!(patched, sheet_xml);
    pkg.replace("xl/worksheets/sheet1.xml", patched.into_bytes()).unwrap();
    let bytes = pkg.to_bytes().unwrap();

    // Opening directly with a clock exercises `open_evaluate` with `now.is_some()`.
    let v = SheetsView::open_with_now(&bytes, "cached.xlsx", Some(46000.0)).unwrap();
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "50");
    assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "51");

    // Opening without a clock and supplying `set_now` later must agree.
    let mut v2 = SheetsView::open(&bytes, "cached.xlsx").unwrap();
    v2.set_now(46000.0);
    assert_eq!(v2.cell_info(0, CellRef::new(0, 0)).display, "50");
    assert_eq!(v2.cell_info(0, CellRef::new(0, 1)).display, "51");
}

#[test]
fn doc_mut_formula_addition_is_not_bypassed() {
    let mut v = SheetsView::blank(Kind::Sheets);
    if let Body::Workbook { sheets } = &mut v.doc_mut().body {
        let c = sheets[0].cell_mut(CellRef::new(0, 1));
        c.formula = Some(Box::new("A1*3".into()));
    }
    v.set_input(0, CellRef::new(0, 0), "7");
    assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "21");
}

#[test]
fn incremental_recalc_matches_full_recalculate_across_sheets_and_undo() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_now(46000.5);
    v.add_sheet(); // Sheet2 = Lookup
    v.add_sheet(); // Sheet3 = Summary
    v.rename_sheet(0, "Dept");
    v.rename_sheet(1, "Lookup");
    v.rename_sheet(2, "Summary");

    // Populate Lookup
    v.set_input(1, CellRef::new(0, 0), "SKU1");
    v.set_input(1, CellRef::new(0, 1), "10");
    v.set_input(1, CellRef::new(1, 0), "SKU2");
    v.set_input(1, CellRef::new(1, 1), "25");

    // Populate Dept with formulas using VLOOKUP, INDEX/MATCH, XLOOKUP, SUMIFS, IF
    v.set_input(0, CellRef::new(0, 0), "SKU1");
    v.set_input(0, CellRef::new(0, 1), "North");
    v.set_input(0, CellRef::new(0, 2), "4");
    v.set_input(0, CellRef::new(0, 3), "=VLOOKUP(A1,Lookup!$A$1:$B$2,2,FALSE)*C1");
    v.set_input(0, CellRef::new(0, 4), "=INDEX(Lookup!$B$1:$B$2,MATCH(A1,Lookup!$A$1:$A$2,0))");
    v.set_input(0, CellRef::new(0, 5), "=XLOOKUP(A1,Lookup!$A$1:$A$2,Lookup!$B$1:$B$2)");
    v.set_input(0, CellRef::new(1, 0), "SKU2");
    v.set_input(0, CellRef::new(1, 1), "South");
    v.set_input(0, CellRef::new(1, 2), "3");
    v.set_input(0, CellRef::new(1, 3), "=VLOOKUP(A2,Lookup!$A$1:$B$2,2,FALSE)*C2");
    v.set_input(0, CellRef::new(2, 3), "=SUMIFS(D1:D2,B1:B2,\"North\",C1:C2,\">2\")");

    // Summary cross-sheet
    v.set_input(2, CellRef::new(0, 0), "=SUM(Dept!D1:D2)");
    v.set_input(2, CellRef::new(0, 1), "=Dept!D3");
    v.set_input(2, CellRef::new(0, 2), "=IF(A1>100,\"High\",\"Low\")");

    let assert_matches_full = |v: &SheetsView| {
        let mut full = v.doc().clone();
        let report = crate::recalculate_with_report(&mut full, Some(46000.5));
        assert_eq!(v.circular(), report.circular.as_slice());
        let Body::Workbook { sheets: inc_sheets } = &v.doc().body else { unreachable!() };
        let Body::Workbook { sheets: full_sheets } = &full.body else { unreachable!() };
        for (si, (a, b)) in inc_sheets.iter().zip(full_sheets.iter()).enumerate() {
            for r in &a.rows {
                for c in &r.cells {
                    let at = CellRef::new(r.index, c.col);
                    assert_eq!(&c.value, b.value(at), "mismatch at sheet {si} {at}");
                }
            }
        }
    };

    assert_matches_full(&v);

    // Local edit
    v.set_input(0, CellRef::new(0, 2), "10");
    assert_eq!(v.cell_info(2, CellRef::new(0, 0)).display, "175");
    assert_eq!(v.cell_info(2, CellRef::new(0, 2)).display, "High");
    assert_matches_full(&v);

    // Lookup edit cascading across sheets
    v.set_input(1, CellRef::new(0, 1), "5");
    assert_eq!(v.cell_info(0, CellRef::new(0, 3)).display, "50");
    assert_eq!(v.cell_info(0, CellRef::new(0, 4)).display, "5");
    assert_eq!(v.cell_info(0, CellRef::new(0, 5)).display, "5");
    assert_eq!(v.cell_info(2, CellRef::new(0, 0)).display, "125");
    assert_matches_full(&v);

    // Introduce and then undo a circular reference
    v.set_input(2, CellRef::new(1, 0), "=B2+1");
    v.set_input(2, CellRef::new(1, 1), "=A2+1");
    assert_eq!(v.circular().len(), 2);
    assert_matches_full(&v);

    assert!(v.undo());
    assert!(v.circular().is_empty());
    assert_matches_full(&v);

    assert!(v.undo());
    assert!(v.undo());
    assert_matches_full(&v);
    assert!(v.redo());
    assert_matches_full(&v);
}

#[test]
fn indexed_eq_aggregate_matches_sumif_countif_averageif() {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (r, (cat, val)) in [("North", "10"), ("south", "20"), ("NORTH", "30"), ("East", "text"), ("North", "50")].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 0), cat);
        v.set_input(0, CellRef::new(r as u32, 1), val);
    }
    v.set_input(0, CellRef::new(0, 3), "=COUNTIF($A$1:$A$5,\"north\")");
    v.set_input(0, CellRef::new(1, 3), "=SUMIF($A$1:$A$5,\"NORTH\",$B$1:$B$5)");
    v.set_input(0, CellRef::new(2, 3), "=AVERAGEIF($A$1:$A$5,\"North\",$B$1:$B$5)");
    v.set_input(0, CellRef::new(3, 3), "=SUMIF($A$1:$A$5,\"East\",$B$1:$B$5)");
    v.set_input(0, CellRef::new(4, 3), "=COUNTIF($A$1:$A$5,\"Missing\")");
    assert_eq!(v.cell_info(0, CellRef::new(0, 3)).display, "3");
    assert_eq!(v.cell_info(0, CellRef::new(1, 3)).display, "90");
    assert_eq!(v.cell_info(0, CellRef::new(2, 3)).display, "30");
    assert_eq!(v.cell_info(0, CellRef::new(3, 3)).display, "0");
    assert_eq!(v.cell_info(0, CellRef::new(4, 3)).display, "0");
    // Edit a matching row and verify incremental recalc updates all three aggregates.
    v.set_input(0, CellRef::new(0, 1), "40");
    assert_eq!(v.cell_info(0, CellRef::new(1, 3)).display, "120");
    assert_eq!(v.cell_info(0, CellRef::new(2, 3)).display, "40");
}

#[test]
fn sol_review_excel_regressions() {
    // Finding #1: SUMIF / AVERAGEIF must not falsely mark self circular when unrelated row overlaps sum_range.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "y");
        v.set_input(0, CellRef::new(1, 0), "x");
        v.set_input(0, CellRef::new(1, 1), "7");
        v.set_input(0, CellRef::new(0, 1), "=SUMIF(A1:A2,\"x\",B1:B2)");
        assert!(v.circular().is_empty(), "SUMIF must not report false circular: {:?}", v.circular());
        assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "7");
        v.set_input(0, CellRef::new(0, 2), "=AVERAGEIF(A1:A2,\"x\",B1:B2)");
        assert!(v.circular().is_empty());
        assert_eq!(v.cell_info(0, CellRef::new(0, 2)).display, "7");
    }

    // Finding #3: Reopening a saved blank formula (=D1) and reading ISBLANK/COUNTA incrementally.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "=D1");
        let saved = v.save().unwrap();
        let mut reopened = SheetsView::open_with_now(&saved, "blank.xlsx", Some(46000.0)).unwrap();
        reopened.set_input(0, CellRef::new(0, 1), "=ISBLANK(A1)");
        reopened.set_input(0, CellRef::new(0, 2), "=COUNTA(A1)");
        assert_eq!(reopened.cell_info(0, CellRef::new(0, 1)).display, "TRUE");
        assert_eq!(reopened.cell_info(0, CellRef::new(0, 2)).display, "0");
    }

    // Finding #4: XLOOKUP/XMATCH with FALSE matches a blank cell just like the fallback evaluator.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(1, 0), "FALSE");
        v.set_input(0, CellRef::new(0, 1), "10");
        v.set_input(0, CellRef::new(1, 1), "20");
        v.set_input(0, CellRef::new(0, 2), "=XLOOKUP(FALSE,A1:A2,B1:B2)");
        v.set_input(0, CellRef::new(1, 2), "=XMATCH(FALSE,A1:A2)");
        assert_eq!(v.cell_info(0, CellRef::new(0, 2)).display, "10");
        assert_eq!(v.cell_info(0, CellRef::new(1, 2)).display, "1");
    }

    // Finding #12: Spaced whole-row ranges like SUM(1 : 3) parse and evaluate identically to SUM(1:3).
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "4");
        v.set_input(0, CellRef::new(1, 0), "5");
        v.set_input(0, CellRef::new(2, 0), "6");
        v.set_input(0, CellRef::new(4, 0), "=SUM(1:3)");
        v.set_input(0, CellRef::new(5, 0), "=SUM(1 : 3)");
        assert_eq!(v.cell_info(0, CellRef::new(4, 0)).display, "15");
        assert_eq!(v.cell_info(0, CellRef::new(5, 0)).display, "15");
    }

    // Finding #5: Deep flat conditional formatting formula shifts across rows without stack overflow.
    {
        let deep_expr = format!("A1+{}", vec!["1"; 4000].join("+"));
        let doc = crate::conditional::tests::book(
            r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
            &format!(
                r#"<conditionalFormatting sqref="A1:A2"><cfRule type="expression" dxfId="0" priority="1"><formula>{deep_expr}</formula></cfRule></conditionalFormatting>"#
            ),
            "",
            r#"<dxf><fill><patternFill><bgColor rgb="FFFF0000"/></patternFill></fill></dxf>"#,
        );
        let rules = crate::conditional::Rules::read(&doc, 0, None);
        assert!(rules.look(&doc, CellRef::new(0, 0)).is_some());
        assert!(rules.look(&doc, CellRef::new(1, 0)).is_some());
    }

    // Finding #2: progressive prefix formulas (A2=SUM(A$1:A1), ..., A5000=SUM(A$1:A4999))
    // must open in linear time without exhausting the static cycle budget or reporting false cycles.
    {
        let mut rows = String::from(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
        let mut running = 1.0_f64;
        for r in 2..=5000 {
            rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><f>SUM(A$1:A{})</f><v>{running}</v></c></row>"#, r - 1));
            running += running;
            if !running.is_finite() {
                running = 1.0;
            }
        }
        let mut doc = crate::conditional::tests::book(&rows, "", "", "");
        let (has_formulas, circular, engine) = crate::open_evaluate_with_engine(&mut doc, Some(46000.0));
        assert!(has_formulas);
        assert!(circular.is_empty(), "progressive prefix column must not report false cycles");
        assert!(
            !engine.expect("calc engine").may_have_cycles(),
            "5000-row acyclic prefix column must be proven acyclic statically without budget exhaustion"
        );
    }

    // Re-review #4: XLOOKUP(FALSE, A1:A2, B1:B2) where A1=1, A2=FALSE, B2=7 must not falsely mark B1 circular.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "1");
        v.set_input(0, CellRef::new(1, 0), "FALSE");
        v.set_input(0, CellRef::new(1, 1), "7");
        v.set_input(0, CellRef::new(0, 1), "=XLOOKUP(FALSE,A1:A2,B1:B2)");
        assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "7");
        assert!(v.circular().is_empty(), "XLOOKUP fallback must not read unmatched B1: {:?}", v.circular());
    }

    // Re-review #1: SUMIF with blank-matching criterion (0) must not read unmatched B1.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "1");
        v.set_input(0, CellRef::new(1, 1), "7");
        v.set_input(0, CellRef::new(0, 1), "=SUMIF(A1:A2,0,B1:B2)");
        assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "7");
        assert!(v.circular().is_empty(), "SUMIF fallback must not read unmatched B1: {:?}", v.circular());
    }

    // Re-review #3a: Stale cached 0 on disk stays order-independent across repeated references.
    {
        let doc = crate::conditional::tests::book(r#"<row r="1"><c r="A1"><f>B1</f><v>0</v></c><c r="B1"><v>2</v></c></row>"#, "", "", "");
        let bytes = office_core::write(&doc, Kind::Sheets).unwrap();
        let mut v = SheetsView::open_with_now(&bytes, "stale_zero.xlsx", Some(46000.0)).unwrap();
        v.set_input(0, CellRef::new(0, 2), "=A1");
        v.set_input(0, CellRef::new(0, 3), "=A1");
        assert_eq!(v.cell_info(0, CellRef::new(0, 2)).display, "0");
        assert_eq!(v.cell_info(0, CellRef::new(0, 3)).display, "0");
    }

    // Re-review #3b: Uncached ISBLANK(A1) evaluated on open agrees with ISBLANK(A1) entered after open.
    {
        let doc = crate::conditional::tests::book(
            r#"<row r="1"><c r="A1"><f>Z1</f><v>0</v></c><c r="B1"><f>ISBLANK(A1)</f></c></row>"#,
            "",
            "",
            "",
        );
        let bytes = office_core::write(&doc, Kind::Sheets).unwrap();
        let mut v = SheetsView::open_with_now(&bytes, "open_isblank.xlsx", Some(46000.0)).unwrap();
        assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "TRUE");
        v.set_input(0, CellRef::new(0, 2), "=ISBLANK(A1)");
        assert_eq!(v.cell_info(0, CellRef::new(0, 2)).display, "TRUE");
    }

    // Final check: single-cell return/sum references in XLOOKUP, SUMIF, and AVERAGEIF keep working.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "1");
        v.set_input(0, CellRef::new(0, 1), "7");
        v.set_input(0, CellRef::new(0, 2), "=XLOOKUP(1,A1,B1)");
        v.set_input(0, CellRef::new(0, 3), "=SUMIF(A1,1,B1)");
        v.set_input(0, CellRef::new(0, 4), "=AVERAGEIF(A1,1,B1)");
        assert_eq!(v.cell_info(0, CellRef::new(0, 2)).display, "7");
        assert_eq!(v.cell_info(0, CellRef::new(0, 3)).display, "7");
        assert_eq!(v.cell_info(0, CellRef::new(0, 4)).display, "7");
    }
}

#[test]
fn freezing_panes_saves_reopens_and_undoes() {
    let mut v = SheetsView::blank(office_core::Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "Name");
    v.freeze(0, 1, 2);
    assert_eq!(v.grid(0).frozen, (1, 2));
    let bytes = v.save().unwrap();
    let xml = sheet_xml(&bytes, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains(r#"<sheetViews><sheetView workbookViewId="0"><pane xSplit="2" ySplit="1" topLeftCell="C2" activePane="bottomRight" state="frozen"/></sheetView></sheetViews>"#),
        "{xml}"
    );
    let mut again = SheetsView::open(&bytes, "frozen.xlsx").unwrap();
    assert_eq!(again.grid(0).frozen, (1, 2));
    // Only the top row, then none: the pane goes, the view stays.
    again.freeze(0, 1, 0);
    assert_eq!(again.grid(0).frozen, (1, 0));
    let xml = sheet_xml(&again.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>"#), "{xml}");
    again.freeze(0, 0, 0);
    let xml = sheet_xml(&again.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(!xml.contains("<pane"), "{xml}");
    assert!(again.undo());
    assert_eq!(again.grid(0).frozen, (1, 0));
}

#[test]
fn sorting_moves_rows_with_their_formulas_and_keeps_blanks_last() {
    let mut v = SheetsView::blank(office_core::Kind::Sheets);
    for (r, (name, n)) in [("Name", ""), ("pear", "3"), ("apple", ""), ("Fig", "1"), ("kiwi", "2")].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 0), name);
        v.set_input(0, CellRef::new(r as u32, 1), n);
        let total = if r == 0 { "Total".to_string() } else { format!("=B{}*10", r + 1) };
        v.set_input(0, CellRef::new(r as u32, 2), &total);
    }
    // One cell picks its block, less the header row.
    let range = v.sort_range(0, CellRef::new(2, 1));
    assert_eq!(range, Range { start: CellRef::new(1, 0), end: CellRef::new(4, 2) });
    assert!(v.sort(0, range, 1, false));
    let col = |v: &SheetsView, c: u32| (1..=4).map(|r| v.cell_info(0, CellRef::new(r, c)).display).collect::<Vec<_>>();
    assert_eq!(col(&v, 0), ["Fig", "kiwi", "pear", "apple"]);
    assert_eq!(col(&v, 2), ["10", "20", "30", "0"]);
    assert_eq!(v.cell_info(0, CellRef::new(1, 2)).input, "=B2*10");
    // Text sorts without case; descending keeps the blank last.
    assert!(v.sort(0, range, 0, true));
    assert_eq!(col(&v, 0), ["pear", "kiwi", "Fig", "apple"]);
    assert!(v.undo());
    assert_eq!(col(&v, 0), ["Fig", "kiwi", "pear", "apple"]);
    // Merged cells across the range refuse.
    v.toggle_merge(0, Range { start: CellRef::new(1, 0), end: CellRef::new(2, 0) });
    assert!(!v.sort(0, range, 1, false));
}

#[test]
fn filtering_hides_other_rows_saves_and_shows_them_again() {
    let mut v = SheetsView::blank(office_core::Kind::Sheets);
    for (r, fruit) in ["Fruit", "pear", "fig", "pear", "kiwi"].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 0), fruit);
    }
    let range = Range { start: CellRef::new(0, 0), end: CellRef::new(4, 0) };
    v.filter(0, range, 0, Some("pear"));
    let heights = |v: &mut SheetsView| (0..5).map(|r| v.grid(0).height(r) > 0.).collect::<Vec<_>>();
    assert_eq!(heights(&mut v), [true, true, false, true, false]);
    let bytes = v.save().unwrap();
    let xml = sheet_xml(&bytes, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains(
            r#"<autoFilter ref="A1:A5"><filterColumn colId="0"><filters><filter val="pear"/></filters></filterColumn></autoFilter>"#
        ),
        "{xml}"
    );
    assert!(xml.contains(r#"<row hidden="1" r="3">"#), "{xml}");
    let mut again = SheetsView::open(&bytes, "filtered.xlsx").unwrap();
    assert_eq!(again.filter_range(0), Some(range));
    assert_eq!(heights(&mut again), [true, true, false, true, false]);
    assert_eq!(again.active_filter(0, CellRef::new(3, 0)), Some(range));
    again.filter(0, range, 0, None);
    assert_eq!(heights(&mut again), [true; 5]);
    // Clearing keeps the filter's buttons, as Excel's Clear Filter does, and filters nothing.
    assert_eq!(again.filter_range(0), Some(range));
    assert_eq!(again.active_filter(0, CellRef::new(3, 0)), None);
    let xml = sheet_xml(&again.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<autoFilter ref="A1:A5"/>"#), "{xml}");
    assert!(again.undo());
    assert_eq!(heights(&mut again), [true, true, false, true, false]);
    // A filter somewhere else on the sheet replaces this one and shows its rows.
    for (r, n) in ["N", "1", "2"].iter().enumerate() {
        again.set_input(0, CellRef::new(r as u32, 3), n);
    }
    let other = Range { start: CellRef::new(0, 3), end: CellRef::new(2, 3) };
    again.filter(0, other, 3, Some("2"));
    assert_eq!(heights(&mut again), [true, false, true, true, true]);
    assert_eq!(again.filter_range(0), Some(other));
}

#[test]
fn a_table_filters_and_sorts_in_its_own_part() {
    let mut v = SheetsView::blank(office_core::Kind::Sheets);
    for (r, (fruit, n)) in [("Fruit", "N"), ("pear", "3"), ("fig", "1"), ("pear", "2")].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 0), fruit);
        v.set_input(0, CellRef::new(r as u32, 1), n);
    }
    let table = Range { start: CellRef::new(0, 0), end: CellRef::new(3, 1) };
    v.create_table(0, table).unwrap();
    // A cell in the table picks the table, header row first, and sorting skips the header.
    assert_eq!(v.filter_region(0, CellRef::new(2, 1)), table);
    let rows = v.sort_range(0, CellRef::new(2, 1));
    assert_eq!(rows, Range { start: CellRef::new(1, 0), end: CellRef::new(3, 1) });
    assert!(v.sort(0, rows, 1, false));
    let fruit = |v: &SheetsView| (1..=3).map(|r| v.cell_info(0, CellRef::new(r, 0)).display).collect::<Vec<_>>();
    assert_eq!(fruit(&v), ["fig", "pear", "pear"]);
    v.filter(0, table, 0, Some("pear"));
    let heights = |v: &mut SheetsView| (0..4).map(|r| v.grid(0).height(r) > 0.).collect::<Vec<_>>();
    assert_eq!(heights(&mut v), [true, false, true, true]);
    assert_eq!(v.active_filter(0, CellRef::new(1, 0)), Some(table));
    let bytes = v.save().unwrap();
    // Excel refuses a sheet filter over a table: the filter goes in the table's own part.
    let sheet = sheet_xml(&bytes, "xl/worksheets/sheet1.xml");
    assert!(!sheet.contains("<autoFilter"), "{sheet}");
    let part = sheet_xml(&bytes, "xl/tables/table1.xml");
    assert!(
        part.contains(
            r#"<autoFilter ref="A1:B4"><filterColumn colId="0"><filters><filter val="pear"/></filters></filterColumn></autoFilter>"#
        ),
        "{part}"
    );
    v.filter(0, table, 0, None);
    assert_eq!(heights(&mut v), [true; 4]);
    assert_eq!(v.active_filter(0, CellRef::new(1, 0)), None);
    assert!(v.undo());
    assert_eq!(heights(&mut v), [true, false, true, true]);
    let part = sheet_xml(&v.save().unwrap(), "xl/tables/table1.xml");
    assert!(part.contains("<filterColumn"), "{part}");
}

#[test]
fn clipboard_text_quotes_cells_with_tabs_breaks_and_quotes_as_excel_does() {
    use super::commands::parse_tsv;
    // Excel and LibreOffice write these; Windows apps end lines with CR LF.
    assert_eq!(parse_tsv("a\tb\r\nc\td\r\n"), [vec!["a", "b"], vec!["c", "d"]]);
    assert_eq!(parse_tsv("\"two\nlines\"\tx\n\"say \"\"hi\"\"\"\t\n"), [vec!["two\nlines", "x"], vec!["say \"hi\"", ""]]);
    // A quote that doesn't close a cell is text.
    assert_eq!(parse_tsv("\"6\" ruler\t2"), [vec!["\"6\" ruler", "2"]]);
    assert_eq!(parse_tsv("only"), [vec!["only"]]);
    // Copying writes the same, and pasting it back gives the cells.
    let mut v = SheetsView::blank(office_core::Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "two\nlines");
    v.set_input(0, CellRef::new(0, 1), "say \"hi\"");
    let range = Range { start: CellRef::new(0, 0), end: CellRef::new(0, 1) };
    let (text, _) = v.copy(0, range, None);
    assert_eq!(text, "\"two\nlines\"\t\"say \"\"hi\"\"\"\n");
    v.paste(0, Range { start: CellRef::new(2, 0), end: CellRef::new(2, 0) }, &text, None);
    assert_eq!(v.cell_info(0, CellRef::new(2, 0)).input, "two\nlines");
    assert_eq!(v.cell_info(0, CellRef::new(2, 1)).input, "say \"hi\"");
}
