use office_core::model::{CellRef, Origin, Range, Value};
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_engine::display::{texts, Item};
use office_engine::measure::FixedMeasurer;

use super::*;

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
fn a_csv_file_is_read_again_in_the_encoding_chosen() {
    use office_core::formats::csv::Encoding;
    let first = |v: &SheetsView| v.cell_info(0, CellRef::new(0, 0)).display;
    // ﾀﾅｶ,1 which could be Western text.
    let src = b"\xC0\xC5\xB6,1\r\n";
    let mut v = SheetsView::open(src, "names.csv").unwrap();
    let mut host = FixedMeasurer::default();
    assert_eq!(texts(&v.paint(&mut host, 0, 0, 1, 0, 2).items), ["ÀÅ¶", "1"]);
    assert_eq!((first(&v), v.encodings().unwrap().0), ("ÀÅ¶".into(), Encoding::Windows1252));
    let revision = v.revision();
    v.set_encoding(Encoding::ShiftJis).unwrap();
    assert_eq!((first(&v), v.encodings().unwrap().0), ("ﾀﾅｶ".into(), Encoding::ShiftJis));
    assert!(v.revision() > revision && !v.is_dirty(), "nothing to save");
    v.fit_columns(&mut host, 0);
    assert_eq!(texts(&v.paint(&mut host, 0, 0, 1, 0, 2).items), ["ﾀﾅｶ", "1"]);
    assert_eq!(v.save().unwrap(), src);
    // What reads the bytes again would find the wrong encoding, so it gets Unicode, and crash
    // recovery the whole file.
    assert_eq!(v.export_csv().unwrap().unwrap(), "\u{FEFF}ﾀﾅｶ,1\r\n".as_bytes());
    v.recovery_start();
    v.set_input(0, CellRef::new(1, 0), "東京");
    assert!(matches!(v.recovery_take(), office_engine::collab::JournalTake::Invalidated));
    // What was typed stays, and stays unsaved.
    let typed = [&src[..], b"\x93\x8C\x8B\x9E\r\n"].concat();
    assert_eq!(v.save().unwrap(), typed);
    v.set_encoding(Encoding::Windows1252).unwrap();
    assert!(v.is_dirty());
    assert_eq!(v.save().unwrap(), typed);
    // Japanese can't be typed into a Western file, so there's no reading it as another.
    v.set_input(0, CellRef::new(2, 0), "東京");
    assert!(v.set_encoding(Encoding::ShiftJis).is_err());
    v.undo();
    v.set_encoding(Encoding::ShiftJis).unwrap();
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "東京");
    // Workbooks and new files have no encoding to choose.
    assert!(SheetsView::blank(Kind::Csv).encodings().is_none());
}

#[test]
fn a_bank_export_opens_as_numbers_and_dates_like_pasting_it() {
    let src = b"Posting Date,Description,Amount,Balance\r\n03/15/2026,PAYROLL,4250.00,\"5,312.30\"\r\n03/16/2026,RENT,-1850.00,\"3,462.30\"\r\n03/17/2026,GROCERY,-62.30,\"3,400.00\"\r\n03/18/2026,ZIP,02134,+3\r\n";
    let mut v = SheetsView::open(src, "Chase_Activity.CSV").unwrap();
    assert_eq!(v.save().unwrap(), src, "nothing edited, nothing changes");
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "3/15/2026");
    assert_eq!(v.cell_info(0, CellRef::new(4, 2)).display, "02134", "a ZIP code stays text");
    v.set_input(0, CellRef::new(5, 2), "=SUM(C2:C4)");
    assert_eq!(v.cell_info(0, CellRef::new(5, 2)).display, "2337.7");
    v.set_input(0, CellRef::new(5, 3), "=MONTH(A2)+SUM(D2:D5)");
    assert_eq!(v.cell_info(0, CellRef::new(5, 3)).display, "12180.6");
    // Pasting the same fields gives the same values.
    let at = CellRef::new(1, 5);
    v.paste(0, Range { start: at, end: at }, "03/15/2026\t4250.00\t5,312.30\n03/17/2026\t-62.30\t3,400.00\n", None);
    v.set_input(0, CellRef::new(1, 8), "=AND(F2=A2,G2=C2,H2=D2,F3=A4,G3=C4,H3=D4)");
    assert_eq!(v.cell_info(0, CellRef::new(1, 8)).display, "TRUE");
    // What was pasted or typed is saved as it was written.
    let out = String::from_utf8(v.save().unwrap()).unwrap();
    let pasted = "03/15/2026,PAYROLL,4250.00,\"5,312.30\",,03/15/2026,4250.00,\"5,312.30\",TRUE\r\n";
    assert!(out.starts_with(&format!("Posting Date,Description,Amount,Balance\r\n{pasted}")), "{out}");
    v.set_input(0, CellRef::new(2, 2), "-1,900.50");
    assert_eq!(v.cell_info(0, CellRef::new(5, 2)).display, "2287.2");
    assert!(String::from_utf8(v.save().unwrap()).unwrap().contains("RENT,\"-1,900.50\","));
}

#[test]
fn setting_the_clock_preserves_imported_formula_caches() {
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut package = Package::read(&bytes).unwrap();
    let source = format!(
        r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1"><f>_xlfn.NOSUCHFUNCTION(B1)</f><v>42</v></c><c r="B1"><f>A1*2</f><v>84</v></c><c r="C1"><f>NOW()</f><v>40000</v></c></row></sheetData></worksheet>"#,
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
    // is kept even though it is wrong; C1 has no `v` either, so it is worked out like the
    // rest — and shows the error its unsupported formula comes to.
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut package = Package::read(&bytes).unwrap();
    let source = format!(
        r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1*100</f><v>7</v></c><c r="C1" t="str"><f>"x"&amp;NOPE()</f></c></row><row r="2"><c r="A2"><v>3</v></c><c r="B2"><f>SUM(A1:A2)</f></c><c r="C2"><f>B2+B1</f><v></v></c><c r="D2"><f>NOW()</f></c></row></sheetData></worksheet>"#,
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
    assert_eq!(info.fill.as_deref(), Some("#FFFF00"));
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
    assert!(clipboard.is_some());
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
    assert_eq!(text, "12\t4\nline one\nline two\t\n");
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
    assert_eq!(v.refusal(0, CellRef::new(5, 0), "Lost", false, None).map(|r| r.message), Some(Some("Pick Open, Late or Done".into())));
    assert!(v.refusal(0, CellRef::new(5, 0), "late", false, None).is_none());
    assert!(v.refusal(0, CellRef::new(5, 1), "anything", false, None).is_none());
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
fn renaming_sheet_keeps_workbook_references_on_save_and_undo() {
    use crate::conditional::tests::{book, n, row, s};
    let cells = r#"<row r="1"><c r="B1"><f>Other!B1</f></c><c r="C1"><f>Rate*2</f></c><c r="D1"><f>LocalRate*2</f></c><c r="E1"><f t="array" ref="E1">Other!B1*3</f></c><c r="F1"><f t="shared" si="0" ref="F1:F2">Other!B1*4</f></c></row><row r="2"><c r="F2"><f t="shared" si="0"/></c><c r="G2"><f>OTHER!Rate*5</f></c></row>"#;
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
    // What merging would drop, F2 being one of the formulas F1 shares.
    let drops = v.merge_drops(0, Range::parse("E1:F2").unwrap());
    assert_eq!(v.stored(0, &drops), ["=Other!B1*4", "=Other!B2*4"]);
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
        for (at, shown) in [("B1", "8"), ("C1", "16"), ("D1", "20"), ("E1", "24"), ("F1", "32"), ("F2", "40"), ("G2", "40")] {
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
        assert_eq!(other_formula(v, 0, "G2").as_deref(), Some("'Bob''s Data'!Rate*5"));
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

    // Finding #3: Reopening a saved formula of a blank cell (=D1) and reading ISBLANK/COUNTA
    // incrementally. A formula cell is never blank in Excel.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "=D1");
        let saved = v.save().unwrap();
        let mut reopened = SheetsView::open_with_now(&saved, "blank.xlsx", Some(46000.0)).unwrap();
        reopened.set_input(0, CellRef::new(0, 1), "=ISBLANK(A1)");
        reopened.set_input(0, CellRef::new(0, 2), "=COUNTA(A1)");
        assert_eq!(reopened.cell_info(0, CellRef::new(0, 1)).display, "FALSE");
        assert_eq!(reopened.cell_info(0, CellRef::new(0, 2)).display, "1");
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
            engine.expect("calc engine").cycle_keys().is_none(),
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

    // Re-review #1: SUMIF with blank-matching criterion ("") must not read unmatched B1.
    {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "1");
        v.set_input(0, CellRef::new(1, 1), "7");
        v.set_input(0, CellRef::new(0, 1), "=SUMIF(A1:A2,\"\",B1:B2)");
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
        // A formula cell is never blank in Excel, whatever it comes to.
        assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "FALSE");
        v.set_input(0, CellRef::new(0, 2), "=ISBLANK(A1)");
        assert_eq!(v.cell_info(0, CellRef::new(0, 2)).display, "FALSE");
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
fn formulas_that_give_dates_show_and_save_as_dates() {
    let src = b"Date,Amount\r\n03/15/2026,4250.00\r\n03/16/2026,-62.30\r\n";
    let mut v = SheetsView::open(src, "bank.csv").unwrap();
    v.set_input(0, CellRef::new(1, 2), "=A2+30");
    v.set_input(0, CellRef::new(1, 3), "=DATE(2026,12,31)");
    v.set_input(0, CellRef::new(1, 4), "=A3-A2");
    v.set_input(0, CellRef::new(1, 5), "=YEAR(A2)");
    v.set_input(0, CellRef::new(1, 6), "=B2+1");
    let shown: Vec<String> = (2..7).map(|c| v.cell_info(0, CellRef::new(1, c)).display).collect();
    assert_eq!(shown, ["4/14/2026", "12/31/2026", "1", "2026", "4251"]);
    let out = String::from_utf8(v.save().unwrap()).unwrap();
    assert!(out.contains("03/15/2026,4250.00,4/14/2026,12/31/2026,1,2026,4251\r\n"), "{out}");
    // Opened again, the dates are dates.
    let mut back = SheetsView::open(out.as_bytes(), "bank.csv").unwrap();
    back.set_input(0, CellRef::new(5, 0), "=C2-A2");
    assert_eq!(back.cell_info(0, CellRef::new(5, 0)).display, "30");

    // A German file's dates come back in its own order.
    let mut v = SheetsView::open("Datum;Betrag\r\n01.07.2026;1,50\r\n".as_bytes(), "de.csv").unwrap();
    v.set_input(0, CellRef::new(1, 2), "=A2+1");
    assert!(String::from_utf8(v.save().unwrap()).unwrap().contains("01.07.2026;1,50;02.07.2026\r\n"));

    // The Chromium test's French statement: euro signs after amounts, narrow spaces between
    // thousands, day-first dates.
    let fr = "Date;Libellé;Montant;Solde\r\n31/07/2026;Boulangerie;-62,30 €;1\u{202f}240,00 €\r\n01/08/2026;Salaire;2 500,00 €;3\u{202f}740,00 €\r\n";
    let mut v = SheetsView::open(fr.as_bytes(), "releve.csv").unwrap();
    assert_eq!(v.save().unwrap(), fr.as_bytes());
    v.set_input(0, CellRef::new(3, 2), "=SUM(C2:C3)");
    v.set_input(0, CellRef::new(3, 0), "=A2+1");
    assert_eq!(
        (v.cell_info(0, CellRef::new(3, 2)).display, v.cell_info(0, CellRef::new(3, 0)).display),
        ("2437.7".into(), "01/08/2026".into())
    );
    assert!(String::from_utf8(v.save().unwrap()).unwrap().ends_with("01/08/2026;;2437,7\r\n"));

    // A workbook's dates go to CSV as dates too.
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "2026-03-15");
    v.set_input(0, CellRef::new(0, 1), "=A1+1");
    assert_eq!(v.export_csv().unwrap().unwrap(), b"\xef\xbb\xbf2026-03-15,2026-03-16\r\n");
    // A number no date can show is written as itself.
    v.set_input(0, CellRef::new(0, 1), "=A1-100000");
    assert_eq!(v.export_csv().unwrap().unwrap(), b"\xef\xbb\xbf2026-03-15,-53904\r\n");
}

/// A one-sheet workbook whose `sheetData` is `rows`, as Excel saves it: formulas with results.
fn workbook_with(rows: &str) -> Vec<u8> {
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut package = Package::read(&bytes).unwrap();
    let source = format!(r#"<worksheet xmlns="{}"><sheetData>{rows}</sheetData></worksheet>"#, ns::X);
    package.replace("xl/worksheets/sheet1.xml", source.into_bytes()).unwrap();
    package.to_bytes().unwrap()
}

fn number(view: &SheetsView, at: &str) -> Value {
    view.sheets()[0].value(CellRef::parse(at).unwrap()).clone()
}

#[test]
fn a_formula_writan_cannot_work_out_keeps_excels_result_and_so_do_its_readers() {
    // B1 calls a function Writan doesn't have; C1 reads it; D1 reads only A1; E1 catches B1's
    // error, which in Excel there isn't; F1 looks it up.
    let bytes = workbook_with(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>NOPE(A1)</f><v>42</v></c><c r="C1"><f>B1*2</f><v>84</v></c><c r="D1"><f>A1+1</f><v>2</v></c><c r="E1"><f>IFERROR(NOPE(A1),0)</f><v>7</v></c><c r="F1"><f>VLOOKUP(42,B1:C1,2,FALSE)</f><v>84</v></c></row>"#,
    );
    let mut view = SheetsView::open(&bytes, "model.xlsx").unwrap();
    view.set_now(46000.5);
    assert!(!view.kept(0, CellRef::parse("B1").unwrap()), "nothing is marked before anything is worked out");

    view.set_input(0, CellRef::parse("A1").unwrap(), "5");
    assert_eq!(number(&view, "B1"), Value::Number(42.0), "keeps Excel's result, not #NAME?");
    assert_eq!(number(&view, "C1"), Value::Number(84.0), "a reader keeps its result too");
    assert_eq!(number(&view, "D1"), Value::Number(6.0), "a formula Writan can work out is worked out");
    assert_eq!(number(&view, "E1"), Value::Number(7.0), "IFERROR doesn't turn the missing function into 0");
    assert_eq!(number(&view, "F1"), Value::Number(84.0), "a lookup through a kept cell keeps its result");
    for at in ["B1", "C1", "E1", "F1"] {
        assert!(view.kept(0, CellRef::parse(at).unwrap()), "{at} is marked");
        assert!(view.cell_info(0, CellRef::parse(at).unwrap()).kept);
    }
    assert!(!view.kept(0, CellRef::parse("D1").unwrap()));
    assert!(!view.cell_info(0, CellRef::parse("D1").unwrap()).kept);

    // Saved, the file keeps Excel's results and asks Excel to work everything out on open.
    let saved = view.save().unwrap();
    let sheet = sheet_xml(&saved, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains(r#"<c r="B1"><f>NOPE(A1)</f><v>42</v></c>"#), "{sheet}");
    assert!(sheet.contains(r#"<c r="C1"><f>B1*2</f><v>84</v></c>"#), "{sheet}");
    let workbook = sheet_xml(&saved, "xl/workbook.xml");
    assert!(workbook.contains(r#"fullCalcOnLoad="1""#), "{workbook}");

    // Undone, every result is the file's again.
    assert!(view.undo());
    for (at, n) in [("A1", 1.0), ("B1", 42.0), ("C1", 84.0), ("D1", 2.0), ("E1", 7.0), ("F1", 84.0)] {
        assert_eq!(number(&view, at), Value::Number(n), "{at} after undo");
    }
}

#[test]
fn a_model_that_iterates_keeps_its_circular_results() {
    // Excel settled the loop A2 -> A3 -> A2 with iterative calculation on. A4 reads it, and
    // would be an error if it were 0.
    let rows = r#"<row r="1"><c r="A1"><v>100</v></c><c r="B1"><f>A1*2</f><v>200</v></c></row><row r="2"><c r="A2"><f>A1+A3</f><v>111.11</v></c></row><row r="3"><c r="A3"><f>A2*0.1</f><v>11.11</v></c></row><row r="4"><c r="A4"><f>1/A2</f><v>0.009</v></c></row>"#;
    let mut package = Package::read(&workbook_with(rows)).unwrap();
    let workbook = String::from_utf8(package.part("xl/workbook.xml").unwrap().to_vec()).unwrap();
    let workbook = workbook.replace("</workbook>", r#"<calcPr calcId="191029" iterate="1"/></workbook>"#);
    package.replace("xl/workbook.xml", workbook.into_bytes()).unwrap();
    let bytes = package.to_bytes().unwrap();
    let loop_results = [("A2", 111.11), ("A3", 11.11), ("A4", 0.009)];
    // The clock is known at open in the app, and set later elsewhere.
    for now in [None, Some(46000.5)] {
        let mut view = SheetsView::open_with_now(&bytes, "model.xlsx", now).unwrap();
        view.set_now(46000.5);
        assert!(view.circular().is_empty(), "nothing to warn about");
        assert!(!view.kept(0, CellRef::parse("A2").unwrap()), "nor to mark, before an edit");
        let saved = view.save().unwrap();
        assert!(sheet_xml(&saved, "xl/worksheets/sheet1.xml").contains("<v>111.11</v>"));

        // An edit the loop reads: Writan leaves the loop, and what reads it, to Excel.
        view.set_input(0, CellRef::parse("A1").unwrap(), "200");
        assert_eq!(number(&view, "B1"), Value::Number(400.0));
        for (at, n) in loop_results {
            assert_eq!(number(&view, at), Value::Number(n), "{at}");
            assert!(view.kept(0, CellRef::parse(at).unwrap()), "{at} is marked");
        }
        assert!(view.circular().is_empty());
        let workbook = sheet_xml(&view.save().unwrap(), "xl/workbook.xml");
        assert!(workbook.contains(r#"fullCalcOnLoad="1""#) && workbook.contains(r#"iterate="1""#), "{workbook}");

        // A circular formula typed here has no result to keep: it's 0, and says so until it's gone.
        view.set_input(0, CellRef::parse("C1").unwrap(), "=C1+1");
        view.set_input(0, CellRef::parse("A1").unwrap(), "300");
        view.recalculate();
        assert_eq!(view.circular(), &[(0, CellRef::parse("C1").unwrap())]);
        assert_eq!(number(&view, "C1"), Value::Number(0.0));
        assert_eq!(number(&view, "A2"), Value::Number(111.11));
    }
}

/// A workbook with iterative calculation on, with these rows on each sheet.
pub(super) fn iterating(sheets: &[&str]) -> Vec<u8> {
    let mut view = SheetsView::blank(Kind::Sheets);
    for _ in 1..sheets.len() {
        view.add_sheet();
    }
    let mut package = Package::read(&view.save().unwrap()).unwrap();
    for (i, rows) in sheets.iter().enumerate() {
        let xml = format!(r#"<worksheet xmlns="{}"><sheetData>{rows}</sheetData></worksheet>"#, ns::X);
        package.replace(&format!("xl/worksheets/sheet{}.xml", i + 1), xml.into_bytes()).unwrap();
    }
    let workbook = String::from_utf8(package.part("xl/workbook.xml").unwrap().to_vec()).unwrap();
    let workbook = workbook.replace("</workbook>", r#"<calcPr calcId="191029" iterate="1"/></workbook>"#);
    package.replace("xl/workbook.xml", workbook.into_bytes()).unwrap();
    package.to_bytes().unwrap()
}

#[test]
fn undo_puts_back_results_writan_cannot_work_out() {
    let rows = r#"<row r="1"><c r="A1"><f>A2+1</f><v>10</v></c><c r="B1"><f>A2*2</f><v>18</v></c><c r="C1" t="str"><f>MyMacro(1)</f><v></v></c><c r="D1"><f>LEN(C1)+5</f><v>5</v></c></row><row r="2"><c r="A2"><f>A1*0.9</f><v>9</v></c></row>"#;
    let mut view = SheetsView::open_with_now(&iterating(&[rows]), "loop.xlsx", Some(46000.5)).unwrap();
    let all = |view: &SheetsView| ["A1", "A2", "B1", "C1", "D1"].map(|at| number(view, at));
    let opened = all(&view);
    let edited = |view: &mut SheetsView| {
        view.set_input(0, CellRef::new(0, 0), "100");
        view.set_input(0, CellRef::new(0, 2), "abc");
        assert_eq!(
            (number(view, "A2"), number(view, "B1"), number(view, "D1")),
            (Value::Number(90.0), Value::Number(180.0), Value::Number(8.0))
        );
        all(view)
    };
    let after = edited(&mut view);
    view.undo();
    view.undo();
    assert_eq!(all(&view), opened);
    assert!(sheet_xml(&view.save().unwrap(), "xl/worksheets/sheet1.xml").contains("<f>A1*0.9</f><v>9</v>"));
    view.redo();
    view.redo();
    assert_eq!(all(&view), after);

    // Nor does it take a workbook that iterates.
    let rows = r#"<row r="1"><c r="B1"><f>NOPE(1)</f><v>42</v></c><c r="C1"><f>B1*2</f><v>84</v></c></row>"#;
    let mut view = SheetsView::open_with_now(&workbook_with(rows), "model.xlsx", Some(46000.5)).unwrap();
    view.set_input(0, CellRef::new(0, 1), "5");
    assert_eq!(number(&view, "C1"), Value::Number(10.0));
    view.undo();
    assert_eq!(number(&view, "C1"), Value::Number(84.0));
}

/// Like the PBO budget's DataQ sheet: quarterly figures, each under its year in row 2, then a
/// column per year adding up its quarters with a whole-row SUMIFS that includes its own cell.
/// The years come from a 250-step chain in row 7, so working out the first total goes too deep
/// and is worked out again; the attempt cut short saw an empty year, which picks the total's
/// own blank cell in row 2. Excel works it out, and it isn't circular.
#[test]
fn a_whole_row_sumifs_that_never_picks_its_own_cell_is_not_circular() {
    const LOOP: &str = r#"<row r="9"><c r="A9"><f>A9+1</f><v>0</v></c></row>"#;
    let years = 250u32;
    let col = |c: u32| CellRef::column_name(c);
    let (mut r1, mut r2, mut r6) = (String::new(), String::new(), String::new());
    for q in 0..years * 4 {
        let year = 2000 + q / 4;
        r2.push_str(&format!(r#"<c r="{}2"><v>{year}</v></c>"#, col(q)));
        r6.push_str(&format!(r#"<c r="{}6"><v>{}</v></c>"#, col(q), q + 1));
    }
    for y in 0..years {
        let c = years * 4 + y;
        // The last year is typed in; each other year is the one after it less one, so working
        // out the first goes 250 formulas deep.
        if y == years - 1 {
            r1.push_str(&format!(r#"<c r="{}7"><v>{}</v></c>"#, col(c), 2000 + y));
        } else {
            r1.push_str(&format!(r#"<c r="{}7"><f>{}7-1</f><v>{}</v></c>"#, col(c), col(c + 1), 2000 + y));
        }
        // The four quarters of year y hold 4y+1 .. 4y+4.
        let total = 16 * y + 10;
        r6.push_str(&format!(r#"<c r="{0}6"><f>SUMIFS(6:6,$2:$2,{0}$7)</f><v>{total}</v></c>"#, col(c)));
    }
    let bytes = workbook_with(&format!(r#"<row r="2">{r2}</row><row r="6">{r6}</row><row r="7">{r1}</row>{LOOP}"#));
    let mut view = SheetsView::open_with_now(&bytes, "dataq.xlsx", Some(46000.5)).unwrap();
    // A9 refers to itself, so the pass that finds loops runs; it finds only that one.
    let only_a9 = vec![(0, CellRef::parse("A9").unwrap())];
    assert_eq!(view.circular(), only_a9);
    let last = CellRef::new(5, years * 5 - 1);
    assert_eq!(number(&view, &last.to_string()), Value::Number(f64::from(16 * (years - 1) + 10)));

    // Changing a quarter works out its year's total and nothing turns circular.
    view.set_input(0, CellRef::new(5, (years - 1) * 4), "1000");
    assert_eq!(view.circular(), only_a9);
    assert_eq!(number(&view, &last.to_string()), Value::Number(f64::from(16 * (years - 1) + 10 - ((years - 1) * 4 + 1) + 1000)));
    // So does the year chain: moving the last year moves every year before it.
    view.set_input(0, CellRef::new(6, years * 5 - 1), &(2000 + years - 2).to_string());
    assert_eq!(view.circular(), only_a9);
    assert_eq!(number(&view, &last.to_string()), Value::Number(f64::from(16 * (years - 2) + 10)));
    view.undo();
    view.undo();
    assert_eq!(number(&view, &last.to_string()), Value::Number(f64::from(16 * (years - 1) + 10)));
}

/// [`workbook_with`], with defined names (`name`, formula) in the workbook.
fn workbook_with_names(rows: &str, names: &[(&str, &str)]) -> Vec<u8> {
    let bytes = workbook_with(rows);
    let mut package = Package::read(&bytes).unwrap();
    let book = String::from_utf8(package.part("xl/workbook.xml").unwrap().to_vec()).unwrap();
    let defined: String = names.iter().map(|(n, f)| format!(r#"<definedName name="{n}">{f}</definedName>"#)).collect();
    let book = book.replacen("</sheets>", &format!("</sheets><definedNames>{defined}</definedNames>"), 1);
    package.replace("xl/workbook.xml", book.into_bytes()).unwrap();
    package.to_bytes().unwrap()
}

#[test]
fn an_edit_works_out_only_the_formulas_that_read_it() {
    // Each formula's stored result is off by 1000, so one worked out again shows it.
    let bytes = workbook_with_names(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>5</v></c><c r="C1"><f>Rate*2</f><v>1010</v></c><c r="D1"><f>SUM(A:A)</f><v>1003</v></c><c r="E1"><f>SUM((A1:A2,B1))</f><v>1008</v></c><c r="F1"><f>ROWS(A:A)</f><v>1002</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
        &[("Rate", "Sheet1!$B$1")],
    );
    let mut view = SheetsView::open_with_now(&bytes, "deps.xlsx", Some(46000.5)).unwrap();
    // B2 is outside every range those formulas read, and inside the sheet's used area.
    view.set_input(0, CellRef::parse("B2").unwrap(), "9");
    assert_eq!(number(&view, "C1"), Value::Number(1010.0), "a name's formula waits for its cells");
    assert_eq!(number(&view, "D1"), Value::Number(1003.0), "a whole column's formula waits for its column");
    assert_eq!(number(&view, "E1"), Value::Number(1008.0), "a union's formula waits for its ranges");

    view.set_input(0, CellRef::parse("B1").unwrap(), "6");
    assert_eq!(number(&view, "C1"), Value::Number(12.0), "changing the name's cell works it out");
    assert_eq!(number(&view, "E1"), Value::Number(9.0), "and the union, which reads B1");
    assert_eq!(number(&view, "D1"), Value::Number(1003.0));
    view.set_input(0, CellRef::parse("A5").unwrap(), "4");
    assert_eq!(number(&view, "D1"), Value::Number(7.0), "a cell in the column works out its sum");
    assert_eq!(number(&view, "F1"), Value::Number(1_048_576.0), "and ROWS(A:A), which reads it, as the sheet's height");
}

/// Dynamic arrays as Excel 365 saves them: B1 spills A1:A3 into B1:B3, and C1 spills twice
/// B1's spill (`B1#`). Only the formula cells hold formulas; the cells they fill hold values.
#[test]
fn dynamic_arrays_fill_their_cells_and_spill_references_read_them() {
    let bytes = workbook_with(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1" cm="1"><f t="array" ref="B1:B3">A1:A3</f><v>1</v></c><c r="C1" cm="1"><f t="array" ref="C1:C3">_xlfn.ANCHORARRAY($B1)*2</f><v>2</v></c><c r="D1"><f>SUM(C1:C3)</f><v>12</v></c><c r="E1"><f>B2+C3</f><v>8</v></c></row><row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>2</v></c><c r="C2"><v>4</v></c></row><row r="3"><c r="A3"><v>3</v></c><c r="B3"><v>3</v></c><c r="C3"><v>6</v></c></row>"#,
    );
    let mut doc = office_core::Compiler::new().with_layer(crate::Sheets).read(&bytes, Some("s.xlsx")).unwrap();
    crate::recalculate_raw(&mut doc, None);
    let Body::Workbook { sheets } = &doc.body else { unreachable!() };
    let v = |a: &str| sheets[0].value(CellRef::parse(a).unwrap()).clone();
    assert_eq!((v("B2"), v("C3"), v("D1"), v("E1")), (Value::Number(2.0), Value::Number(6.0), Value::Number(12.0), Value::Number(8.0)));
    let mut view = SheetsView::open_with_now(&bytes, "s.xlsx", Some(46000.5)).unwrap();
    view.set_input(0, CellRef::parse("A3").unwrap(), "10");
    assert_eq!(
        (number(&view, "B3"), number(&view, "C3"), number(&view, "D1"), number(&view, "E1")),
        (Value::Number(10.0), Value::Number(20.0), Value::Number(26.0), Value::Number(22.0))
    );
    assert!(view.undo());
    assert_eq!(
        (number(&view, "B3"), number(&view, "C3"), number(&view, "D1"), number(&view, "E1")),
        (Value::Number(3.0), Value::Number(6.0), Value::Number(12.0), Value::Number(8.0))
    );
    // Saved, the filled cells keep their values and the formula its range.
    let xml = sheet_xml(&view.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<f t="array" ref="C1:C3">_xlfn.ANCHORARRAY($B1)*2</f>"#), "{xml}");
    assert!(xml.contains(r#"<c r="C3"><v>6</v></c>"#), "{xml}");
}

/// A cell's texts as they're drawn, each with its style.
fn drawn(view: &mut SheetsView, at: &str) -> Vec<(String, TextStyle)> {
    let at = CellRef::parse(at).unwrap();
    let paint = view.paint(&mut FixedMeasurer::default(), 0, at.row, at.row + 1, at.col, at.col + 1);
    let mut out = Vec::new();
    for item in &paint.items {
        let Item::Group { items, .. } = item else { continue };
        for item in items {
            let Item::Text { s, text, .. } = item else { continue };
            out.push((text.clone(), view.styles.get(para::StyleId(*s)).clone()));
        }
    }
    out
}

#[test]
fn formatting_inside_a_cell_shows_saves_and_follows_edits() {
    use office_core::model::Baseline::{Subscript, Superscript};
    // "Race" in the cell's own bold and a raised 3; a red word whose run leaves bold out, so it
    // isn't; and a cell of its own style with a format that puts room around text.
    let strings = r#"<si><r><t>Race</t></r><r><rPr><vertAlign val="superscript"/><sz val="11"/><rFont val="Arial"/><family val="2"/></rPr><t>3</t></r></si><si><r><rPr><sz val="20"/><color rgb="FFFF0000"/><rFont val="Arial"/></rPr><t>CO</t></r><r><rPr><vertAlign val="subscript"/><sz val="11"/><rFont val="Arial"/></rPr><t xml:space="preserve">2 </t></r></si>"#;
    let mut package = Package::read(&workbook_with("")).unwrap();
    let mut view = SheetsView::blank(Kind::Sheets);
    let bold = Range::parse("A1:A2").unwrap();
    view.format(0, bold, &FormatPatch { bold: Some(true), number_format: Some("_(@_)".into()), ..Default::default() });
    let styled = Package::read(&view.save().unwrap()).unwrap();
    package.replace("xl/styles.xml", styled.part("xl/styles.xml").unwrap().to_vec()).unwrap();
    let is = strings.replace("<si>", "<is>").replace("</si>", "</is>");
    let (a, b) = is.split_at(is.find("</is>").unwrap() + 5);
    let sheet = format!(
        r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1" s="1" t="inlineStr">{a}</c><c r="B1"><v>1</v></c></row><row r="2"><c r="A2" s="1" t="inlineStr">{b}</c></row></sheetData></worksheet>"#,
        ns::X
    );
    package.replace("xl/worksheets/sheet1.xml", sheet.into_bytes()).unwrap();
    let bytes = package.to_bytes().unwrap();
    let mut view = SheetsView::open(&bytes, "rich.xlsx").unwrap();

    let race = drawn(&mut view, "A1");
    let text = |d: &[(String, TextStyle)]| d.iter().map(|(t, _)| t.trim().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>();
    assert_eq!(text(&race), ["Race", "3"]);
    let find = |d: &[(String, TextStyle)], t: &str| d.iter().find(|x| x.0.contains(t)).unwrap().1.clone();
    assert!(find(&race, "Race").font.bold && find(&race, "Race").baseline.is_none());
    assert!(!find(&race, "3").font.bold && find(&race, "3").baseline == Some(Superscript));
    let co2 = drawn(&mut view, "A2");
    assert!(!find(&co2, "CO").font.bold && find(&co2, "CO").color.rgb == Rgb(255, 0, 0) && find(&co2, "CO").full_px > 26.0);
    assert_eq!(find(&co2, "2").baseline, Some(Subscript));

    // Another cell's edit leaves the markup as it was.
    view.set_input(0, CellRef::parse("B1").unwrap(), "2");
    assert!(sheet_xml(&view.save().unwrap(), "xl/worksheets/sheet1.xml").contains(a));

    // Entering the same text again changes nothing. A changed word keeps the mark after it, and
    // new text has only the cell's format.
    let a1 = CellRef::parse("A1").unwrap();
    let edits = view.history.version();
    view.set_input(0, a1, "Race3");
    assert_eq!(view.history.version(), edits);
    view.set_input(0, a1, "Races and more3");
    assert_eq!(text(&drawn(&mut view, "A1")), ["Races and more", "3"]);
    assert_eq!(find(&drawn(&mut view, "A1"), "3").baseline, Some(Superscript));
    // The mark alone, taken away.
    view.set_input(0, a1, "Races and more");
    assert!(drawn(&mut view, "A1").iter().all(|(_, s)| s.baseline.is_none()));
    view.undo();

    // A change to the cell's font reaches every part, and can be undone.
    view.format(0, bold, &FormatPatch { italic: Some(true), color: Some("0000FF".into()), ..Default::default() });
    for at in ["A1", "A2"] {
        assert!(drawn(&mut view, at).iter().all(|(_, s)| s.font.italic && s.color.rgb == Rgb(0, 0, 255)), "{at}");
    }
    let mut back = SheetsView::open(&view.save().unwrap(), "rich.xlsx").unwrap();
    assert_eq!(drawn(&mut back, "A2"), drawn(&mut view, "A2"), "and is saved");
    view.undo();
    assert_eq!(find(&drawn(&mut view, "A2"), "CO").color.rgb, Rgb(255, 0, 0));
    view.set_input(0, a1, "Total");
    assert_eq!(view.sheets()[0].value(a1), &Value::Text("Total".into()));
}

#[test]
fn oversized_spills_keep_only_the_anchor() {
    for range in ["A1:A1048576", "A1:B500001"] {
        let bytes = workbook_with(&format!(r#"<row r="1"><c r="A1"><f t="array" ref="{range}">1</f></c></row>"#));
        let doc = Compiler::new().with_layer(Sheets).read(&bytes, Some("spill.xlsx")).unwrap();
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        let mut arrays = crate::Arrays::default();
        arrays.note((0, 0, 0), sheets[0].cell(CellRef::new(0, 0)).unwrap());
        assert!(arrays.children.is_empty(), "{range}");
        assert_eq!(arrays.anchors[&(0, 0, 0)].0, (0, 0, 0, 0));
    }
    assert!(crate::array_fits(1, crate::MAX_ARRAY_CELLS));
    assert!(!crate::array_fits(1, crate::MAX_ARRAY_CELLS + 1));
    assert!(!crate::array_fits(usize::MAX, 2));
}

#[test]
fn lightweight_steps_round_trip_undo_redo_and_preserve_calc() {
    use crate::rules::{RuleSpec, ValidationSpec};
    use office_engine::collab::JournalTake;

    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_now(46000.5);
    // Populate a sheet with formulas so `self.calc` is built and active.
    for r in 0..200u32 {
        v.set_input(0, CellRef::new(r, 0), &format!("{}", r + 1));
    }
    v.set_input(0, CellRef::new(0, 1), "=SUM(A1:A200)");
    assert_eq!(v.cell_info(0, CellRef::new(0, 1)).display, "20100");
    assert!(v.calc.is_some());
    let calc_ptr = v.calc.as_ref().unwrap() as *const crate::calc::CalcEngine;

    // 1. Column width: undo/redo + calc preserved.
    v.set_column_width(0, 0, Some(150.0));
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!((v.grid(0).width(0) - 150.0).abs() <= 1.0);
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(crate::column_width(&v.doc, 0, 0).is_none());
    assert!(v.redo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!((v.grid(0).width(0) - 150.0).abs() <= 1.0);

    // 2. Row height on an existing row with cells: undo keeps cells, restores origin.
    v.set_row_height(0, 0, Some(40.0));
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!((v.grid(0).height(0) - 40.0).abs() <= 1.0);
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(crate::row_height(&v.doc, 0, 0).is_none());
    assert_eq!(v.sheets()[0].value(CellRef::new(0, 0)), &Value::Number(1.0));
    assert!(v.redo());
    assert!((v.grid(0).height(0) - 40.0).abs() <= 1.0);

    // 3. Row height on an empty row that did not exist: undo removes empty row, redo recreates it.
    let empty_row = 250u32;
    assert!(v.sheets()[0].rows.binary_search_by_key(&empty_row, |r| r.index).is_err());
    v.set_row_height(0, empty_row, Some(36.0));
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(v.sheets()[0].rows.binary_search_by_key(&empty_row, |r| r.index).is_ok());
    assert!((v.grid(0).height(empty_row) - 36.0).abs() <= 1.0);
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(
        v.sheets()[0].rows.binary_search_by_key(&empty_row, |r| r.index).is_err(),
        "undoing row height on a previously absent row removes the empty row"
    );
    assert!(v.redo());
    assert!(v.sheets()[0].rows.binary_search_by_key(&empty_row, |r| r.index).is_ok());
    assert!((v.grid(0).height(empty_row) - 36.0).abs() <= 1.0);

    // 4. Sheet size: undo/redo + calc preserved.
    v.set_sheet_size(0, 300, 12);
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert_eq!(v.sheets()[0].size, Some((300, 12)));
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert_eq!(v.sheets()[0].size, None);
    assert!(v.redo());
    assert_eq!(v.sheets()[0].size, Some((300, 12)));

    // 5. Conditional formatting and data validation edits: undo/redo + calc preserved.
    let cf = RuleSpec {
        range: "A1:A10".into(),
        kind: "cellIs".into(),
        operator: "greaterThan".into(),
        value1: "5".into(),
        fill: Some("FFC7CE".into()),
        ..Default::default()
    };
    v.set_conditional(0, None, &cf).unwrap();
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert_eq!(v.conditional_rules(0).len(), 1);
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(v.conditional_rules(0).is_empty());
    assert!(v.redo());
    assert_eq!(v.conditional_rules(0).len(), 1);

    let dv = ValidationSpec {
        kind: "list".into(),
        value1: "Yes, No".into(),
        show_error: true,
        error_style: "stop".into(),
        ..Default::default()
    };
    v.set_validation(0, Range::parse("D1:D5").unwrap(), &dv).unwrap();
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(v.validation_spec(0, CellRef::parse("D2").unwrap()).is_some());
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(v.validation_spec(0, CellRef::parse("D2").unwrap()).is_none());
    assert!(v.redo());
    assert!(v.validation_spec(0, CellRef::parse("D2").unwrap()).is_some());

    // 6. Toggle merge on an empty range and unmerge: zero cells cleared, calc preserved.
    let empty_merge = Range::parse("E1:F2").unwrap();
    v.toggle_merge(0, empty_merge);
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert_eq!(v.sheets()[0].merges, vec![empty_merge]);
    v.toggle_merge(0, empty_merge);
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(v.sheets()[0].merges.is_empty());
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert_eq!(v.sheets()[0].merges, vec![empty_merge]);
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr));
    assert!(v.sheets()[0].merges.is_empty());

    // 7. Toggle merge over non-empty and formula cells: clears non-top-left cells and updates calc incrementally.
    v.set_input(0, CellRef::parse("G1").unwrap(), "10");
    v.set_input(0, CellRef::parse("H1").unwrap(), "=G1*2");
    v.set_input(0, CellRef::parse("I1").unwrap(), "=H1+5");
    assert_eq!(v.cell_info(0, CellRef::parse("I1").unwrap()).display, "25");
    let calc_ptr_before_merge = v.calc.as_ref().unwrap() as *const crate::calc::CalcEngine;
    assert_eq!(v.merge_drops(0, Range::parse("G1:I2").unwrap()), [CellRef::parse("H1").unwrap(), CellRef::parse("I1").unwrap()]);
    assert_eq!(v.merge_drops(0, Range::parse("I1:J3").unwrap()), []);
    v.toggle_merge(0, Range::parse("G1:H1").unwrap());
    assert_eq!(v.merge_drops(0, Range::parse("G1:I1").unwrap()), []); // It would unmerge them.
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr_before_merge));
    assert_eq!(v.cell_info(0, CellRef::parse("G1").unwrap()).display, "10");
    assert_eq!(v.cell_info(0, CellRef::parse("H1").unwrap()).display, "");
    assert_eq!(v.cell_info(0, CellRef::parse("I1").unwrap()).display, "5");
    assert!(v.undo());
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr_before_merge));
    assert_eq!(v.cell_info(0, CellRef::parse("H1").unwrap()).display, "20");
    assert_eq!(v.cell_info(0, CellRef::parse("I1").unwrap()).display, "25");
    assert!(v.redo());
    assert_eq!(v.cell_info(0, CellRef::parse("I1").unwrap()).display, "5");

    // 8. add_sheet + move_sheet keep calc intact across forward, undo, and redo.
    let calc_ptr_before_tabs = v.calc.as_ref().unwrap() as *const crate::calc::CalcEngine;
    v.add_sheet();
    assert_eq!(v.sheets().len(), 2);
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr_before_tabs));
    v.move_sheet(1, 0);
    assert_eq!(v.sheets()[0].name, "Sheet2");
    assert_eq!(v.sheets()[1].name, "Sheet1");
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr_before_tabs));
    // Editing Sheet1 (now at index 1) must still incrementally update SUM(A1:A200).
    v.set_input(1, CellRef::new(0, 0), "11");
    assert_eq!(v.cell_info(1, CellRef::new(0, 1)).display, "20110");
    assert!(v.undo()); // undo edit
    assert_eq!(v.cell_info(1, CellRef::new(0, 1)).display, "20100");
    assert!(v.undo()); // undo move_sheet
    assert_eq!(v.sheets()[0].name, "Sheet1");
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr_before_tabs));
    assert!(v.undo()); // undo add_sheet
    assert_eq!(v.sheets().len(), 1);
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr_before_tabs));
    assert!(v.redo()); // redo add_sheet
    assert_eq!(v.sheets().len(), 2);
    assert!(v.calc.is_some() && std::ptr::eq(v.calc.as_ref().unwrap(), calc_ptr_before_tabs));

    // 9. Recovery WAL payloads stay tiny on a large sheet.
    let mut big = SheetsView::blank(Kind::Sheets);
    for r in 0..1000u32 {
        big.sheets_mut()[0].set(CellRef::new(r, 0), Value::Text(format!("row-{r}-payload-text-for-size-check").into()));
        big.sheets_mut()[0].set(CellRef::new(r, 1), Value::Number(f64::from(r)));
    }
    let saved = big.save().unwrap();
    let mut live = SheetsView::open(&saved, "big.xlsx").unwrap();
    live.recovery_start();
    live.set_column_width(0, 0, Some(140.0));
    live.set_row_height(0, 5, Some(32.0));
    live.set_row_height(0, 1100, Some(28.0));
    live.set_sheet_size(0, 1200, 10);
    live.toggle_merge(0, Range::parse("C1:D2").unwrap());
    live.set_conditional(0, None, &cf).unwrap();
    live.set_validation(0, Range::parse("E1:E5").unwrap(), &dv).unwrap();
    live.add_sheet();
    live.move_sheet(1, 0);
    live.rename_sheet(0, "Summary");
    let JournalTake::Delta(op) = live.recovery_take() else { panic!("expected recovery delta") };
    let serialized = op.to_string();
    assert!(
        serialized.len() < 4096,
        "lightweight recovery WAL payload should stay tiny (not proportional to 1000 rows), got {} bytes",
        serialized.len()
    );
    // Replay onto a fresh copy of the base file and verify exact state match.
    let mut recovered = SheetsView::open(&saved, "big.xlsx").unwrap();
    assert!(recovered.recovery_apply(&op));
    assert_eq!(recovered.sheets().len(), 2);
    assert_eq!(recovered.sheets()[0].name, "Summary");
    assert_eq!(recovered.sheets()[1].name, "Sheet1");
    assert!((recovered.grid(1).width(0) - 140.0).abs() <= 1.0);
    assert!((recovered.grid(1).height(5) - 32.0).abs() <= 1.0);
    assert!((recovered.grid(1).height(1100) - 28.0).abs() <= 1.0);
    assert_eq!(recovered.sheets()[1].size, Some((1200, 10)));
    assert_eq!(recovered.sheets()[1].merges, vec![Range::parse("C1:D2").unwrap()]);
    assert_eq!(recovered.conditional_rules(1).len(), 1);
    assert!(recovered.validation_spec(1, CellRef::parse("E2").unwrap()).is_some());
}

#[test]
fn sheet_tab_formula_edge_cases_unresolved_refs_delete_and_move() {
    // 1. Unresolved sheet reference resolves when a sheet with that name is added, and reverts on undo.
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::parse("A1").unwrap(), "=Sheet2!A1");
    v.set_input(0, CellRef::parse("B1").unwrap(), "=A1+10");
    v.set_input(0, CellRef::parse("C1").unwrap(), "=SUM(Sheet2!A1:A5)+1");
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "#REF!");
    assert_eq!(v.cell_info(0, CellRef::parse("B1").unwrap()).display, "#REF!");
    assert_eq!(v.cell_info(0, CellRef::parse("C1").unwrap()).display, "#REF!");

    v.add_sheet(); // adds Sheet2
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "0");
    assert_eq!(v.cell_info(0, CellRef::parse("B1").unwrap()).display, "10");
    assert_eq!(v.cell_info(0, CellRef::parse("C1").unwrap()).display, "1");

    // Subsequent edit on Sheet2 propagates incrementally to Sheet1!A1, B1, and C1.
    v.set_input(1, CellRef::parse("A1").unwrap(), "7");
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "7");
    assert_eq!(v.cell_info(0, CellRef::parse("B1").unwrap()).display, "17");
    assert_eq!(v.cell_info(0, CellRef::parse("C1").unwrap()).display, "8");

    // Undo the edit and undo add_sheet: Sheet1 formulas return to #REF!.
    assert!(v.undo());
    assert!(v.undo());
    assert_eq!(v.sheets().len(), 1);
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "#REF!");
    assert_eq!(v.cell_info(0, CellRef::parse("B1").unwrap()).display, "#REF!");
    assert_eq!(v.cell_info(0, CellRef::parse("C1").unwrap()).display, "#REF!");

    // Redo add_sheet and edit: Sheet1 formulas resolve again.
    assert!(v.redo());
    assert!(v.redo());
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "7");
    assert_eq!(v.cell_info(0, CellRef::parse("B1").unwrap()).display, "17");
    assert_eq!(v.cell_info(0, CellRef::parse("C1").unwrap()).display, "8");

    // 2. Delete and undo a sheet referenced by another sheet.
    v.delete_sheet(1);
    assert_eq!(v.sheets().len(), 1);
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "#REF!");
    assert_eq!(v.cell_info(0, CellRef::parse("B1").unwrap()).display, "#REF!");
    assert!(v.undo());
    assert_eq!(v.sheets().len(), 2);
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "7");
    assert_eq!(v.cell_info(0, CellRef::parse("B1").unwrap()).display, "17");
    assert!(v.redo());
    assert_eq!(v.sheets().len(), 1);
    assert_eq!(v.cell_info(0, CellRef::parse("A1").unwrap()).display, "#REF!");
    assert!(v.undo());

    // 3. Circular reference sheet indices remap when sheets move.
    v.set_input(1, CellRef::parse("B1").unwrap(), "=C1+1");
    v.set_input(1, CellRef::parse("C1").unwrap(), "=B1+1");
    assert_eq!(v.circular(), &[(1, CellRef::parse("B1").unwrap()), (1, CellRef::parse("C1").unwrap())]);
    v.move_sheet(1, 0);
    assert_eq!(v.circular(), &[(0, CellRef::parse("B1").unwrap()), (0, CellRef::parse("C1").unwrap())]);
    assert!(v.undo());
    assert_eq!(v.circular(), &[(1, CellRef::parse("B1").unwrap()), (1, CellRef::parse("C1").unwrap())]);
}

#[test]
fn move_sheet_preserves_spilled_array_and_defined_name_recalculation() {
    use crate::conditional::tests::{book, n, row};
    let cells = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c>"#,
        r#"<c r="B1" cm="1"><f t="array" ref="B1:B3">A1:A3*Rate</f><v>2</v></c>"#,
        r#"<c r="C1"><f>SUM(_xlfn.ANCHORARRAY(B1))</f><v>12</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>4</v></c></row>"#,
        r#"<row r="3"><c r="A3"><v>3</v></c><c r="B3"><v>6</v></c></row>"#,
    );
    let other = row(1, &[n("A1", 2.0)]);
    let doc = book(cells, "", &other, "");
    let bytes = Compiler::new().with_layer(Sheets).write(&doc, Kind::Sheets).unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    let wb = sheet_xml(&bytes, "xl/workbook.xml")
        .replace("</sheets>", r#"</sheets><definedNames><definedName name="Rate">Other!$A$1</definedName></definedNames>"#);
    pkg.replace("xl/workbook.xml", wb.into_bytes()).unwrap();

    let mut v = SheetsView::open_with_now(&pkg.to_bytes().unwrap(), "MoveArray.xlsx", Some(46000.5)).unwrap();
    let calc_ptr = v.calc.as_ref().expect("calc built") as *const crate::calc::CalcEngine;
    v.move_sheet(0, 1);
    assert_eq!(v.calc.as_ref().map(|c| c as *const _), Some(calc_ptr), "move_sheet keeps CalcEngine intact");

    // Edit Rate's source cell (Other!A1, now sheet 0) and verify spilled array + SUM(B1#) update.
    v.set_input(0, CellRef::parse("A1").unwrap(), "4");
    assert_eq!(v.cell_info(1, CellRef::parse("B1").unwrap()).display, "4");
    assert_eq!(v.cell_info(1, CellRef::parse("B3").unwrap()).display, "12");
    assert_eq!(v.cell_info(1, CellRef::parse("C1").unwrap()).display, "24");

    assert!(v.undo());
    assert_eq!(v.cell_info(1, CellRef::parse("C1").unwrap()).display, "12");
    assert!(v.undo());
    assert_eq!(v.sheets()[0].name, "Data");
    assert_eq!(v.cell_info(0, CellRef::parse("C1").unwrap()).display, "12");
}

#[test]
fn batch_replay_matches_single_cell_writes_with_gaps_and_duplicates() {
    use office_core::model::{SheetCell, SheetRow};
    let mut v = SheetsView::blank(Kind::Sheets);
    let sheet = &mut v.sheets_mut()[0];
    for row in (0..100).step_by(2) {
        for col in (0..100).step_by(2) {
            sheet.set(CellRef::new(row, col), Value::Number(1.0));
        }
    }
    // This empty row was never touched by the edit.
    sheet.rows.push(SheetRow { index: 105, ..Default::default() });
    let mut expected = sheet.clone();
    let mut changes = Vec::new();
    for row in (0..100).rev().chain([3, 70]) {
        for col in (0..96).rev().chain([10, 11]) {
            let at = CellRef::new(row, col);
            let old = sheet.cell(at).cloned();
            let new = (changes.len() % 3 != 0).then(|| SheetCell { col, value: Value::Number(changes.len() as f64), ..Default::default() });
            changes.push((at, old, new));
        }
    }
    let step = CStep::Cells { sheet: 0, cells: changes };
    let CStep::Cells { cells, .. } = &step else { unreachable!() };
    for undo in [false, true, false] {
        for (at, old, new) in cells {
            commands::put_cell(&mut expected, *at, if undo { old } else { new }.clone());
        }
        v.apply(&step, undo);
        assert_eq!(v.sheets()[0].rows, expected.rows);
    }
}

#[test]
fn shared_formula_lookup_and_replace_respect_group_and_offset() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let at = |s| CellRef::parse(s).unwrap();
    let n = Value::Number(12.0);
    put_shared(&mut v, at("B1"), n.clone(), Some("A1+12"), "1", Some("B1:C3"));
    put_shared(&mut v, at("B3"), n.clone(), None, "1", None);
    put_shared(&mut v, at("C3"), n.clone(), None, "1", None);
    put_shared(&mut v, at("E3"), n.clone(), None, "2", None);
    put_shared(&mut v, at("E4"), n.clone(), Some("D4+12"), "2", Some("E3:E4"));
    put_shared(&mut v, at("B50000"), n.clone(), Some("A50000+12"), "3", Some("B50000:B50001"));
    put_shared(&mut v, at("B50001"), n.clone(), None, "3", None);
    v.sheets_mut()[0].set(at("G1"), n);
    for (addr, text) in [("B3", "A3+12"), ("C3", "B3+12"), ("E3", "D3+12"), ("B50001", "A50001+12")] {
        assert_eq!(crate::formula(&v.doc, 0, at(addr)).as_deref(), Some(text));
    }
    let matches = v.find("12");
    assert_eq!(matches.len(), 8);
    assert_eq!(v.replace(&matches, "12", "34"), 1);
    assert_eq!(v.sheets()[0].value(at("G1")), &Value::Number(34.0));
    assert_eq!(crate::formula(&v.doc, 0, at("C3")).as_deref(), Some("B3+12"));
    assert!(v.undo());
    assert_eq!(v.sheets()[0].value(at("G1")), &Value::Number(12.0));
}

#[test]
fn sparse_axis_matches_dense_oracle_across_hidden_custom_and_boundaries() {
    fn dense_edges(count: u32, default_size: f64, custom: &[(u32, f64)]) -> Vec<f64> {
        let map: std::collections::HashMap<u32, f64> = custom.iter().copied().collect();
        let mut edges = Vec::with_capacity(count as usize + 1);
        let mut acc = 0.0;
        for i in 0..=count {
            edges.push(acc);
            acc += map.get(&i).copied().unwrap_or(default_size);
        }
        edges
    }

    fn dense_index_at(edges: &[f64], v: f64) -> u32 {
        if edges.len() <= 1 || v.is_nan() || v < 0.0 {
            return 0;
        }
        let mut lo = 0usize;
        let mut hi = edges.len() - 2;
        while lo < hi {
            let mid = (lo + hi + 1) >> 1;
            if edges[mid] <= v {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo as u32
    }

    fn dense_locate(edges: &[f64], default: f64, v: f64) -> (u32, f64) {
        if !v.is_finite() || v <= 0.0 {
            return (0, 0.0);
        }
        let last = edges.len().saturating_sub(1);
        let end = edges.get(last).copied().unwrap_or(0.0);
        if v >= end && default > 0.0 {
            let extra = ((v - end) / default).floor();
            let idx = (last as u32).saturating_add(extra.min(u32::MAX as f64) as u32);
            return (idx, end + extra * default);
        }
        let i = edges.partition_point(|&e| e <= v).saturating_sub(1);
        (i as u32, edges.get(i).copied().unwrap_or(0.0))
    }

    type AxisCase<'a> = (u32, f64, &'a [(u32, f64)]);
    let cases: &[AxisCase<'_>] = &[
        (20, 20.0, &[]),
        // Leading hidden row 0, middle consecutive hidden rows, trailing hidden rows at end.
        (12, 20.0, &[(0, 0.0), (2, 0.0), (3, 0.0), (4, 55.0), (7, 12.0), (10, 0.0), (11, 0.0)]),
        // All custom sizes, alternating zero and tall.
        (10, 64.0, &[(0, 0.0), (1, 100.0), (2, 0.0), (3, 0.0), (4, 15.0), (5, 200.0), (6, 0.0), (7, 30.0), (8, 0.0), (9, 44.0)]),
        // Single custom entry far from 0.
        (60, 20.0, &[(45, 80.0)]),
        // Non-integer default and custom sizes to exercise rounding guards.
        (25, 19.75, &[(1, 0.0), (5, 33.25), (6, 0.0), (18, 12.5), (24, 41.0)]),
    ];

    for &(count, default_size, custom) in cases {
        let dense = dense_edges(count, default_size, custom);
        let sparse = SparseAxis::from_sorted_unique(count, default_size, custom);
        assert!((sparse.total() - dense[count as usize]).abs() < 1e-9);
        for i in 0..=count + 5 {
            let expected = if i <= count { dense[i as usize] } else { dense[count as usize] + f64::from(i - count) * default_size };
            assert!((sparse.pos(i) - expected).abs() < 1e-9, "pos({i}) mismatch");
            let expected_size = if i < count { dense[i as usize + 1] - dense[i as usize] } else { default_size };
            assert!((sparse.size(i) - expected_size).abs() < 1e-9, "size({i}) mismatch");
        }
        // Probe every boundary, epsilon around boundaries, negatives, beyond end, NaN, and Infinity.
        let mut probes = vec![-10.0, -0.01, 0.0, 0.001, f64::NAN, f64::INFINITY, dense[count as usize] + 500.0];
        for &e in &dense {
            probes.push((e - 0.01).max(0.0));
            probes.push(e);
            probes.push(e + 0.01);
            probes.push(e + default_size * 0.5);
        }
        for &v in &probes {
            assert_eq!(sparse.index_at(v), dense_index_at(&dense, v), "index_at({v}) mismatch for count={count}");
            let (si, sp) = sparse.locate(v);
            let (di, dp) = dense_locate(&dense, default_size, v);
            assert_eq!(si, di, "locate({v}) idx mismatch");
            assert!((sp - dp).abs() < 1e-9, "locate({v}) pos mismatch");
        }
        // Verify for_each_pos_in matches dense slice partition_point used by print_page.
        for low in [-25.0, 0.0, 19.0, 20.0, 40.0, 95.0, dense[count as usize] - 10.0, dense[count as usize] + 10.0] {
            for high in [low - 1.0, low, low + 50.0, low + 250.0, dense[count as usize] + 50.0] {
                let mut got = Vec::new();
                sparse.for_each_pos_in(count, low, high, |y| got.push(y));
                let expected: Vec<f64> = if high < low {
                    Vec::new()
                } else {
                    dense[dense.partition_point(|&y| y < low)..].iter().copied().take_while(|&y| y <= high).collect()
                };
                assert_eq!(got.len(), expected.len(), "for_each_pos_in({low}, {high}) len mismatch");
                for (a, b) in got.iter().zip(&expected) {
                    assert!((a - b).abs() < 1e-9);
                }
            }
        }
    }
}

#[test]
fn targeted_cf_invalidation_keeps_parsed_rules_and_updates_affected_ranges_and_formulas() {
    use crate::conditional::tests::{book, n, row};
    let mut host = FixedMeasurer::default();

    // 1. Sheet with NO CF rules keeps its cached empty Rules entry across cell edits.
    let mut plain = SheetsView::blank(Kind::Sheets);
    plain.set_input(0, CellRef::new(0, 0), "1");
    plain.paint(&mut host, 0, 0, 10, 0, 4);
    let empty_ptr = plain.cf_cache.get(&0).expect("cached") as *const crate::conditional::Rules;
    plain.set_input(0, CellRef::new(0, 0), "2");
    assert_eq!(plain.cf_cache.get(&0).map(|r| r as *const _), Some(empty_ptr), "empty CF cache entry stays warm on edit");

    // 2. Sheet with two disjoint colorScales, a fixed-formula CFVO, and a formula inside range 1.
    let rules = concat!(
        r#"<conditionalFormatting sqref="A1:A3"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="max"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting>"#,
        r#"<conditionalFormatting sqref="B1:B3"><cfRule type="colorScale" priority="2"><colorScale><cfvo type="num" val="0"/><cfvo type="formula" val="$D$1"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting>"#,
        r#"<conditionalFormatting sqref="C1:C3"><cfRule type="colorScale" priority="3"><colorScale><cfvo type="num" val="0"/><cfvo type="formula" val="Other!$A$1"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting>"#,
    );
    let cells = concat!(
        r#"<row r="1"><c r="A1"><v>0</v></c><c r="B1"><v>50</v></c><c r="C1"><v>50</v></c><c r="D1"><v>100</v></c><c r="E1"><v>100</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>50</v></c><c r="B2"><v>100</v></c><c r="C2"><v>100</v></c></row>"#,
        r#"<row r="3"><c r="A3"><f>E1</f><v>100</v></c></row>"#,
    );
    let other = row(1, &[n("A1", 100.0)]);
    let doc = book(cells, rules, &other, "");
    let bytes = Compiler::new().with_layer(Sheets).write(&doc, Kind::Sheets).unwrap();
    let mut v = SheetsView::open(&bytes, "cf_inval.xlsx").unwrap();

    let cell_fill = |v: &mut SheetsView, host: &mut FixedMeasurer, r: u32, c: u32| -> Option<String> {
        let p = v.paint(host, 0, 0, 5, 0, 6);
        let g = v.grid(0);
        let (tx, ty) = (g.x(c), g.y(r));
        p.items.iter().find_map(|i| match i {
            Item::Rect { x, y, fill: Some(f), .. } if (*x - tx).abs() < 0.5 && (*y - ty).abs() < 0.5 => Some(f.clone()),
            _ => None,
        })
    };

    // Initial fills: A2=50 in [0..100] -> #808080, B1=50 in [0..$D$1=100] -> #808080, C1=50 in [0..Other!A1=100] -> #808080.
    assert_eq!(cell_fill(&mut v, &mut host, 1, 0).as_deref(), Some("#808080"));
    assert_eq!(cell_fill(&mut v, &mut host, 0, 1).as_deref(), Some("#808080"));
    assert_eq!(cell_fill(&mut v, &mut host, 0, 2).as_deref(), Some("#808080"));
    let rules_ptr = v.cf_cache.get(&0).expect("cached") as *const crate::conditional::Rules;

    // Editing unrelated cell Z1 keeps parsed Rules in cf_cache intact and keeps value caches populated.
    v.set_input(0, CellRef::parse("Z1").unwrap(), "42");
    assert_eq!(v.cf_cache.get(&0).map(|r| r as *const _), Some(rules_ptr), "parsed Rules stay cached across cell edits");
    assert!(v.cf_cache[&0].has_populated_value_caches());

    // Editing E1 (outside A1:A3!) triggers incremental recalc of A3=E1 -> 200, which MUST invalidate A1:A3's colorScale!
    v.set_input(0, CellRef::parse("E1").unwrap(), "200");
    assert_eq!(v.cf_cache.get(&0).map(|r| r as *const _), Some(rules_ptr));
    assert_eq!(cell_fill(&mut v, &mut host, 1, 0).as_deref(), Some("#404040"), "A2=50 in [0..200] is 25% gray");

    // Editing D1 (fixed formula CFVO target for B1:B3) to 50 makes B1=50 reach 100% (#ffffff).
    v.set_input(0, CellRef::parse("D1").unwrap(), "50");
    assert_eq!(cell_fill(&mut v, &mut host, 0, 1).as_deref(), Some("#ffffff"));

    // Editing Other!A1 (cross-sheet formula CFVO target for C1:C3) to 50 makes C1=50 reach 100% (#ffffff).
    v.set_input(1, CellRef::parse("A1").unwrap(), "50");
    assert_eq!(cell_fill(&mut v, &mut host, 0, 2).as_deref(), Some("#ffffff"));

    // Undo restores Other!A1 = 100 -> C1 goes back to #808080.
    assert!(v.undo());
    assert_eq!(cell_fill(&mut v, &mut host, 0, 2).as_deref(), Some("#808080"));
}

/// A chart's alt text is in its frame: the chart's own part stays as it was, byte for byte.
#[test]
fn a_charts_alt_text_leaves_its_part_alone() {
    use super::charts::ChartPatch;
    use office_core::drawing::AltText;
    let source = include_bytes!("../../tests/poi-simple-monthly-budget.xlsx");
    let mut v = SheetsView::open(source, "budget.xlsx").unwrap();
    let sheet = v.sheets().iter().position(|s| !s.charts.is_empty()).unwrap();
    let set = |v: &mut SheetsView, i: usize, text: &str, decorative| {
        v.set_chart(sheet, i, &ChartPatch { alt: Some(AltText { text: text.into(), decorative }), ..Default::default() })
    };
    let drawings = |bytes: &[u8]| sheet_xml(bytes, "xl/drawings/drawing1.xml");
    set(&mut v, 0, "Spending by month", false);
    let bytes = v.save().unwrap();
    assert!(drawings(&bytes).contains(r#"descr="Spending by month""#), "{}", drawings(&bytes));
    assert_eq!(sheet_xml(&bytes, "xl/charts/chart1.xml"), sheet_xml(source, "xl/charts/chart1.xml"));
    let mut again = SheetsView::open(&bytes, "budget.xlsx").unwrap();
    assert_eq!(again.sheets()[sheet].charts[0].alt.text, "Spending by month");
    set(&mut again, 0, "ignored", true);
    let xml = drawings(&again.save().unwrap());
    assert!(xml.contains("adec:decorative") && !xml.contains("Spending by month") && !xml.contains("ignored"), "{xml}");
    assert!(again.undo());
    assert_eq!(again.sheets()[sheet].charts[0].alt.text, "Spending by month");

    // And on a chart made here.
    let index = again.add_chart(sheet, Range::parse("A1:B4").unwrap(), office_core::model::ChartKind::Column).unwrap();
    set(&mut again, index, "New", false);
    let read = SheetsView::open(&again.save().unwrap(), "budget.xlsx").unwrap();
    assert!(read.sheets()[sheet].charts.iter().any(|c| c.alt.text == "New"));
}

#[test]
fn a_new_chart_keeps_its_id_in_the_file() {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (i, text) in ["Sales", "1", "2"].iter().enumerate() {
        v.set_input(0, CellRef::new(i as u32, 0), text);
    }
    let id = "{1E5C0A6B-0A0B-4C0D-8E0F-101112131415}";
    let column = office_core::model::ChartKind::Column;
    v.add_chart_as(0, Range::parse("A1:A3").unwrap(), column, false, Some(id.into())).unwrap();
    v.set_chart(0, 0, &crate::view::ChartPatch { alt: Some(office_core::drawing::AltText::new(None, true)), ..Default::default() });
    let mut read = SheetsView::open(&v.save().unwrap(), "book.xlsx").unwrap();
    read.set_chart(0, 0, &crate::view::ChartPatch { title: Some("Revenue".into()), ..Default::default() });
    // Logs for crash recovery from before there were ids check charts by their whole content.
    assert!(!serde_json::to_string(&read.sheets()[0].charts).unwrap().contains(id));
    let read = SheetsView::open(&read.save().unwrap(), "book.xlsx").unwrap();
    let known = &read.known_charts(0)[0];
    assert_eq!((known.id.as_deref(), known.title.as_deref()), (Some(id), Some("Revenue")));
    assert!(known.number.is_some() && known.cells == "Sheet1!$A$2" && read.sheets()[0].charts[0].alt.decorative, "{known:?}");

    // Two frames that share a chart are told apart, until one goes.
    let bytes = v.save().unwrap();
    let drawing = sheet_xml(&bytes, "xl/drawings/drawing1.xml");
    let (from, to) = (drawing.find("<xdr:twoCellAnchor").unwrap(), drawing.rfind("</xdr:wsDr>").unwrap());
    let other = drawing[from..to].replace(id, "{2}").replace(r#"id="1""#, r#"id="7""#);
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace("xl/drawings/drawing1.xml", format!("{}{other}</xdr:wsDr>", &drawing[..to]).into_bytes()).unwrap();
    let mut both = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    let ids = |v: &SheetsView| v.known_charts(0).into_iter().map(|c| (c.id, c.number)).collect::<Vec<_>>();
    assert_eq!(ids(&both), [(Some(id.into()), Some(1)), (Some("{2}".into()), Some(7))]);
    both.delete_chart(0, 0);
    assert_eq!(ids(&both), [(None, None)]);
}

#[test]
fn a_linked_range_says_when_its_cut() {
    let v = SheetsView::blank(Kind::Sheets);
    let of = |range: &str| {
        let s = v.range_snapshot(0, Range::parse(range).unwrap()).unwrap();
        (s.rows.len(), s.rows[0].len(), s.range, s.cut)
    };
    assert_eq!(of("B2:BL201"), (200, 63, "B2:BL201".into(), None));
    assert_eq!(of("B2:BM301"), (200, 63, "B2:BM301".into(), Some([300, 64])));
}

#[test]
fn a_cell_formatted_as_text_keeps_whats_typed() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let at = |a: &str| CellRef::parse(a).unwrap();
    v.set_input(0, at("A1"), "7");
    v.format(0, Range::parse("A1:A9").unwrap(), &FormatPatch { number_format: Some("@".into()), ..Default::default() });
    let typed = ["58,021.50", "00123", "3/15/2026", "TRUE", "=1+1", " 5%"];
    for (i, text) in typed.iter().enumerate() {
        v.set_input(0, CellRef::new(i as u32 + 1, 0), text);
    }
    v.set_input(0, at("B1"), "=SUM(A1:A9)");
    v.set_input(0, at("B2"), "58,021.50");
    let shows = |v: &SheetsView| (1..=typed.len() as u32).map(|r| v.cell_info(0, CellRef::new(r, 0)).input).collect::<Vec<_>>();
    assert_eq!(shows(&v), typed);
    // What was a number before stays one, as in Excel, and the rest don't add up.
    assert_eq!((v.cell_info(0, at("B1")).display.as_str(), v.sheets()[0].value(at("B2"))), ("7", &Value::Number(58021.5)));
    assert_eq!(shows(&SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap()), typed);
    v.set_input(0, at("A2"), "");
    assert_eq!(v.sheets()[0].value(at("A2")), &Value::Empty);
}

#[test]
fn a_rules_newer_functions_are_marked_in_the_file() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let on = Range::parse("A1:A3").unwrap();
    let spec =
        crate::rules::RuleSpec { kind: "expression".into(), value1: "=XLOOKUP(A1,$B$1:$B$3,$C$1:$C$3)>2".into(), ..Default::default() };
    v.set_conditional(0, None, &crate::rules::RuleSpec { range: "A1:A3".into(), ..spec.clone() }).unwrap();
    let rule = crate::rules::ValidationSpec { kind: "custom".into(), value1: "=ISTEXT(TEXTJOIN(A1,TRUE,B1))".into(), ..Default::default() };
    v.set_validation(0, on, &rule).unwrap();
    let xml = sheet_xml(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<formula>_xlfn.XLOOKUP(A1,") && xml.contains("<formula1>ISTEXT(_xlfn.TEXTJOIN(A1,"), "{xml}");
    assert_eq!(v.conditional_rules(0)[0].spec.value1, spec.value1);
    assert_eq!(v.cell_info(0, CellRef::new(0, 0)).validation_rule.unwrap().value1, rule.value1);

    let from = [("num", "=IFNA(5,1)"), ("percent", "80")].map(|(kind, value)| crate::rules::IconFrom {
        kind: kind.into(),
        value: value.into(),
        over: false,
    });
    let icons = crate::rules::Icons { set: "3Arrows".into(), from: from.into(), ..Default::default() };
    let spec = crate::rules::RuleSpec { kind: "iconSet".into(), range: "B1:B3".into(), icons: Some(icons), ..Default::default() };
    v.set_conditional(0, None, &spec).unwrap();
    let bytes = v.save().unwrap();
    let xml = sheet_xml(&bytes, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"val="_xlfn.IFNA(5,1)""#), "{xml}");

    // A file Writan saved without them gets them.
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace("xl/worksheets/sheet1.xml", xml.replace("_xlfn.", "").into_bytes()).unwrap();
    let mut old = SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap();
    assert!(old.conditional_rules(0).iter().any(|r| r.spec.icons.as_ref().is_some_and(|i| i.from[0].value == "IFNA(5,1)")));
    let marks = |bytes: &[u8]| sheet_xml(bytes, "xl/worksheets/sheet1.xml").matches("_xlfn.").count();
    let old_bytes = pkg.to_bytes().unwrap();
    let saved = old.save().unwrap();
    assert_eq!(marks(&saved), 3);

    // Edits kept for recovery go back on the file as it was, and on the one that was saved.
    let widen = |v: &mut SheetsView, width: f64| {
        v.recovery_start();
        v.set_column_width(0, 0, Some(width));
        let office_engine::collab::JournalTake::Delta(op) = v.recovery_take() else { panic!("no edits kept") };
        op
    };
    let mut fresh = SheetsView::open(&old_bytes, "Book.xlsx").unwrap();
    for (bytes, op) in [(&old_bytes, widen(&mut fresh, 20.0)), (&saved, widen(&mut old, 30.0))] {
        let mut back = SheetsView::open(bytes, "Book.xlsx").unwrap();
        back.recovery_start();
        assert!(back.recovery_apply(&op));
        assert_eq!(marks(&back.save().unwrap()), 3);
    }
}
