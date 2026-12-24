use office_core::model::{CellRef, Origin, Range, Value};
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_engine::display::Item;
use office_engine::measure::{FixedMeasurer, Font, Measurer, Metrics};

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
    for row in 900_000..900_300 {
        view.sheets_mut()[0].set(CellRef::new(row, 16_383), Value::Number(1.));
    }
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
fn grid_measures_only_text_that_needs_an_advance() {
    use office_engine::measure::{Font, Metrics};

    #[derive(Default)]
    struct Host(Vec<String>);
    impl Measurer for Host {
        fn width(&mut self, font: &Font, text: &str) -> f64 {
            self.0.push(text.to_owned());
            FixedMeasurer::default().width(font, text)
        }

        fn metrics(&mut self, font: &Font) -> Metrics {
            FixedMeasurer::default().metrics(font)
        }
    }

    let mut view = SheetsView::blank(Kind::Sheets);
    for (row, text) in ["left", "a long label that spills", "123456789", "center", "right", "wrap these words"].iter().enumerate() {
        view.set_input(0, CellRef::new(row as u32, 0), text);
    }
    view.set_column_width(0, 0, Some(42.0));
    for (row, align) in [(3, Some("center")), (4, Some("right")), (5, None)] {
        let at = CellRef::new(row, 0);
        view.format(
            0,
            Range { start: at, end: at },
            &FormatPatch { align: align.map(str::to_owned), wrap: Some(row == 5), ..Default::default() },
        );
    }

    let mut host = Host::default();
    let json = view.paint_grid(&mut host, 0, 0..6, 0..4, "s");
    let measured = |text: &str| host.0.iter().any(|t| t == text);
    assert!(!measured("left") && !measured("a long label that spills") && !measured("wrap these words"), "{:?}", host.0);
    assert!(measured("123456789") && measured("center") && measured("right"));
    assert!(json.contains("1E+08"));
    let display = view.paint(&mut host, 0, 0, 6, 0, 4);
    assert!(host.0.iter().any(|s| s == "left"));
    assert!(display.items.iter().any(|item| matches!(item, Item::Group { items, .. }
        if matches!(items.as_slice(), [Item::Text { text, w, .. }] if text == "left" && *w > 0.0))));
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
fn a_german_bank_export_opens_as_numbers_and_dates() {
    let src = "\u{feff}Buchungstag;Empfänger;Betrag\r\n01.07.2026;Bäckerei Schäfer;-1.240,00\r\n02.07.2026;Gehalt;3.100,50\r\n".as_bytes();
    let mut v = SheetsView::open(src, "Umsaetze.csv").unwrap();
    assert_eq!(v.save().unwrap(), src);
    assert_eq!(v.cell_info(0, CellRef::new(1, 0)).display, "01.07.2026");
    v.set_input(0, CellRef::new(3, 2), "=SUM(C2:C3)");
    assert_eq!(v.cell_info(0, CellRef::new(3, 2)).display, "1860.5");
    let out = String::from_utf8(v.save().unwrap()).unwrap();
    assert!(out.ends_with(";;1860,5\r\n"), "{out}");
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
fn a_string_formula_saved_without_its_result_shows_on_open() {
    // Report generators write a string formula as `t="str"` with an empty `v` when they
    // never worked it out; it is not a stored empty-text result, so `="Lost"` has to show
    // its text like Excel does instead of staying blank.
    let bytes = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut package = Package::read(&bytes).unwrap();
    let source = format!(
        r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1" t="str"><f>"Lost"</f><v/></c><c r="B1" t="str"><f>"x"&amp;NOPE()</f><v></v></c><c r="C1" t="str"><f>LEN(B1)</f><v></v></c></row></sheetData></worksheet>"#,
        ns::X
    );
    package.replace("xl/worksheets/sheet1.xml", source.into_bytes()).unwrap();
    let bytes = package.to_bytes().unwrap();
    let mut view = SheetsView::open(&bytes, "report.xlsx").unwrap();
    view.set_now(46000.5);
    assert_eq!(view.cell_info(0, CellRef::new(0, 0)).display, "Lost");
    // One the evaluator cannot reproduce stays the empty text it is in Excel, without a mark,
    // and what reads it isn't worked out from a guess either.
    for col in [1, 2] {
        assert_eq!(view.sheets()[0].value(CellRef::new(0, col)), &Value::Text("".into()));
        assert!(!view.kept(0, CellRef::new(0, col)));
    }

    // Saved, the worked-out result is cached, so it shows on the next open before the
    // clock is set.
    let saved = view.save().unwrap();
    let xml = sheet_xml(&saved, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<c r="A1" t="str"><f>"Lost"</f><v>Lost</v></c>"#), "{xml}");
    assert!(xml.contains(r#"<c r="B1" t="str"><f>"x"&amp;NOPE()</f><v></v></c>"#), "{xml}");
    assert!(sheet_xml(&saved, "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#), "nor may it have been worked out");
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

    // Formatting an empty cell leaves it blank: COUNTBLANK counts the whole column as Excel does.
    let blanks = CellRef::new(0, 6);
    v.set_input(0, blanks, "=COUNTBLANK(F:F)");
    let before = v.cell_info(0, blanks).display;
    let far = CellRef::new(9, 5);
    v.format(0, Range { start: far, end: far }, &FormatPatch { bold: Some(true), ..Default::default() });
    assert_eq!(v.cell_info(0, blanks).display, before, "F10 is still blank");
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
fn csv_columns_fit_whole_dates_and_amounts() {
    let csv = "2026-12-22,\"1,234,567.89 €\",0.12345678901\n";
    let mut v = SheetsView::open(csv.as_bytes(), "a.csv").unwrap();
    let mut host = FixedMeasurer::default();
    v.fit_columns(&mut host, 0);
    let texts: Vec<String> = v
        .paint(&mut host, 0, 0, 1, 0, 3)
        .items
        .iter()
        .filter_map(|i| if let Item::Group { items, .. } = i { items.first() } else { None })
        .filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None })
        .collect();
    assert_eq!(texts[..2], ["2026-12-22", "1,234,567.89 €"]);
    // A long number gives up decimals before it takes more room.
    assert!(texts[2].starts_with("0.123") && texts[2].len() < 12, "{texts:?}");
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
    assert_eq!(v.refusal(0, CellRef::new(5, 0), "Lost", false).map(|r| r.message), Some(Some("Pick Open, Late or Done".into())));
    assert!(v.refusal(0, CellRef::new(5, 0), "late", false).is_none());
    assert!(v.refusal(0, CellRef::new(5, 1), "anything", false).is_none());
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
    // A formula of a blank cell is 0, as in Excel, so COUNTA counts it.
    v.set_input(0, CellRef::new(0, 0), "=Z1");
    v.set_input(0, CellRef::new(0, 1), "=COUNTA(A1)");
    assert_eq!(show(&v, 0, 1), "1");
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

#[test]
fn a_count_to_the_bottom_of_another_sheet_survives_inserting_and_deleting_rows() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.add_sheet();
    v.rename_sheet(0, "Summary");
    v.rename_sheet(1, "Transactions");
    for r in 1..=25 {
        v.set_input(1, CellRef::new(r, 0), &format!("T{r}"));
    }
    v.set_input(0, CellRef::new(9, 1), "=COUNTA(Transactions!A2:A1048576)");
    v.set_input(0, CellRef::new(10, 1), "=COUNTA(Transactions!A:A)");
    assert_eq!(v.cell_info(0, CellRef::new(9, 1)).display, "25");
    v.shift_rows(1, 5, 1);
    assert_eq!(v.cell_info(0, CellRef::new(9, 1)).input, "=COUNTA(Transactions!A2:A1048576)");
    assert_eq!(v.cell_info(0, CellRef::new(9, 1)).display, "25");
    v.shift_rows(1, 5, -1);
    assert_eq!(v.cell_info(0, CellRef::new(9, 1)).input, "=COUNTA(Transactions!A2:A1048575)");
    assert_eq!(v.cell_info(0, CellRef::new(9, 1)).display, "25");
    v.shift_rows(1, 5, 1);
    assert_eq!(v.cell_info(0, CellRef::new(9, 1)).input, "=COUNTA(Transactions!A2:A1048576)");
    assert_eq!(v.cell_info(0, CellRef::new(10, 1)).input, "=COUNTA(Transactions!A:A)");
    v.shift_cols(1, 0, 1);
    assert_eq!(v.cell_info(0, CellRef::new(10, 1)).input, "=COUNTA(Transactions!B:B)");
    assert_eq!(v.cell_info(0, CellRef::new(10, 1)).display, "25");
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
fn an_empty_text_result_writan_cannot_work_out_stays_empty_after_an_edit() {
    let bytes = workbook_with(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1" t="str"><f>MyMacro(A1)</f><v></v></c><c r="C1"><f>IF(B1="",A1,0)</f><v>1</v></c></row>"#,
    );
    // The clock is known at open in the app, and set later elsewhere.
    for now in [None, Some(46000.5)] {
        let mut view = SheetsView::open_with_now(&bytes, "macro.xlsx", now).unwrap();
        view.set_now(46000.5);
        assert_eq!(number(&view, "B1"), Value::Text("".into()));
        view.set_input(0, CellRef::parse("A1").unwrap(), "5");
        assert_eq!(number(&view, "B1"), Value::Text("".into()));
        // A new formula in the cell has no stored result.
        view.set_input(0, CellRef::parse("B1").unwrap(), "=MyMacro(2)");
        assert_eq!(number(&view, "B1"), Value::Error("#NAME?".into()));
    }
}

#[test]
fn a_workbook_writan_works_out_whole_is_saved_without_asking_excel_to_recalculate() {
    let bytes = workbook_with(r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>A1*2</f><v>2</v></c></row>"#);
    let mut view = SheetsView::open(&bytes, "plain.xlsx").unwrap();
    view.set_input(0, CellRef::parse("A1").unwrap(), "4");
    assert_eq!(number(&view, "B1"), Value::Number(8.0));
    assert!(!sheet_xml(&view.save().unwrap(), "xl/workbook.xml").contains("fullCalcOnLoad"));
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
fn a_new_circular_formulas_zero_doesnt_reach_another_cell() {
    let rows = r#"<row r="1"><c r="A1"><f>A2+1</f><v>10</v></c></row><row r="2"><c r="A2"><f>A1*0.9</f><v>9</v></c></row>"#;
    let open = || SheetsView::open_with_now(&iterating(&["", rows]), "loop.xlsx", Some(46000.5)).unwrap();
    let stored = |view: &SheetsView, sheet: usize, at: &str| view.sheets()[sheet].value(CellRef::parse(at).unwrap()).clone();
    let a1 = CellRef::new(0, 0);

    let mut view = open();
    view.set_input(0, a1, "=A1+1");
    assert_eq!(view.circular(), &[(0, a1)]);
    view.delete_sheet(0);
    assert_eq!((stored(&view, 0, "A1"), stored(&view, 0, "A2")), (Value::Number(10.0), Value::Number(9.0)));
    assert!(view.circular().is_empty());
    view.undo();
    assert_eq!((stored(&view, 1, "A1"), stored(&view, 1, "A2")), (Value::Number(10.0), Value::Number(9.0)));

    // The same on one sheet: the warning goes with its cell, and the loop that takes its place keeps its results.
    let mut view = open();
    view.set_input(1, CellRef::new(0, 1), "=B1+1");
    view.shift_rows(1, 0, 1);
    assert_eq!(view.circular(), &[(1, CellRef::new(1, 1))]);
    view.shift_cols(1, 1, -1);
    assert!(view.circular().is_empty());
    assert_eq!((stored(&view, 1, "A2"), stored(&view, 1, "A3")), (Value::Number(10.0), Value::Number(9.0)));
}

#[test]
fn what_reads_a_result_writan_cannot_work_out_is_kept_and_marked() {
    // C1 reads the loop A1, and F1 the macro's empty text E1. Neither B1 nor D1 is in those.
    let rows = r#"<row r="1"><c r="A1"><f>A2+1</f><v>10</v></c><c r="B1"><v>1</v></c><c r="C1"><f>A1+B1</f><v>11</v></c><c r="D1"><v>1</v></c><c r="E1" t="str"><f>MyMacro(H1)</f><v></v></c><c r="F1"><f>IF(E1="",D1,0)</f><v>1</v></c></row><row r="2"><c r="A2"><f>A1*0.9</f><v>9</v></c></row>"#;
    for now in [None, Some(46000.5)] {
        let mut view = SheetsView::open_with_now(&iterating(&[rows]), "kept.xlsx", now).unwrap();
        view.set_now(46000.5);
        let marked = |view: &SheetsView| {
            ["A1", "A2", "C1", "E1", "F1"].into_iter().filter(|at| view.kept(0, CellRef::parse(at).unwrap())).collect::<Vec<_>>()
        };
        assert!(marked(&view).is_empty());
        for (input, reader, result) in [("B1", "C1", 11.0), ("D1", "F1", 1.0)] {
            view.set_input(0, CellRef::parse(input).unwrap(), "5");
            assert_eq!(number(&view, reader), Value::Number(result), "{reader} isn't worked out from what may be out of date");
        }
        assert_eq!(marked(&view), ["C1", "F1"], "and the results they read are still the file's");
    }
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

#[test]
fn a_formula_writan_cannot_read_keeps_its_result() {
    // Excel wrote it, so a formula Writan can't parse keeps Excel's result.
    let bytes = workbook_with(
        r#"<row r="1"><c r="A1"><v>3</v></c><c r="B1"><f>SUM(A1:A2)+)</f><v>9</v></c><c r="C1"><f>B1+A1</f><v>12</v></c></row>"#,
    );
    let mut view = SheetsView::open(&bytes, "unread.xlsx").unwrap();
    view.set_input(0, CellRef::parse("A1").unwrap(), "4");
    assert_eq!(number(&view, "B1"), Value::Number(9.0));
    assert_eq!(number(&view, "C1"), Value::Number(12.0));
    assert!(view.kept(0, CellRef::parse("C1").unwrap()));
}

#[test]
fn a_new_formula_with_a_missing_function_still_shows_name_error() {
    let mut view = SheetsView::blank(Kind::Sheets);
    view.set_input(0, CellRef::new(0, 0), "=NOPE(1)");
    view.set_input(0, CellRef::new(0, 1), "=A1+1");
    assert_eq!(number(&view, "A1"), Value::Error("#NAME?".into()), "there is no stored result to keep");
    assert_eq!(number(&view, "B1"), Value::Error("#NAME?".into()));
    assert!(view.kept(0, CellRef::new(0, 0)), "marked all the same: Writan can't work it out");
}

#[test]
fn recalculating_a_document_keeps_results_writan_cannot_work_out() {
    let bytes = workbook_with(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>NOPE(A1)</f><v>42</v></c><c r="C1"><f>B1*2</f><v>84</v></c><c r="D1"><f>A1+1</f><v>5</v></c></row>"#,
    );
    let mut doc = office_core::Compiler::new().with_layer(crate::Sheets).read(&bytes, Some("book.xlsx")).unwrap();
    let report = crate::recalculate_with_report(&mut doc, None);
    let Body::Workbook { sheets } = &doc.body else { unreachable!() };
    assert_eq!(sheets[0].value(CellRef::parse("B1").unwrap()), &Value::Number(42.0));
    assert_eq!(sheets[0].value(CellRef::parse("C1").unwrap()), &Value::Number(84.0));
    assert_eq!(sheets[0].value(CellRef::parse("D1").unwrap()), &Value::Number(2.0));
    assert_eq!(report.kept, vec![(0, CellRef::parse("B1").unwrap()), (0, CellRef::parse("C1").unwrap())]);
    assert!(crate::excel(&doc).unwrap().recalc_on_open);
}

#[test]
fn a_kept_formula_has_a_corner_mark() {
    let bytes = workbook_with(r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>NOPE(A1)</f><v>42</v></c></row>"#);
    let mut view = SheetsView::open(&bytes, "mark.xlsx").unwrap();
    let mut host = FixedMeasurer::default();
    let marks = |view: &mut SheetsView, host: &mut FixedMeasurer| {
        view.paint(host, 0, 0, 5, 0, 5).items.iter().filter(|i| matches!(i, Item::Path { fill: Some(f), .. } if f == KEPT_MARK)).count()
    };
    assert_eq!(marks(&mut view, &mut host), 0);
    view.set_input(0, CellRef::parse("A1").unwrap(), "2");
    assert_eq!(marks(&mut view, &mut host), 1);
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

#[test]
fn a_volatile_formula_is_worked_out_on_every_edit() {
    let bytes = workbook_with(r#"<row r="1"><c r="A1"><f>NOW()</f><v>1</v></c></row>"#);
    let mut view = SheetsView::open_with_now(&bytes, "volatile.xlsx", Some(46000.5)).unwrap();
    view.set_input(0, CellRef::parse("H9").unwrap(), "1");
    assert_eq!(number(&view, "A1"), Value::Number(46000.5));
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

#[test]
fn a_workbooks_own_date_formats_give_its_date_order() {
    let bytes = workbook_with(r#"<row r="1"><c r="A1"><v>26</v></c><c r="B1"><f>("20/09/20"&amp;A1)-1</f><v>0</v></c></row>"#);
    let mut package = Package::read(&bytes).unwrap();
    let styles = String::from_utf8(package.part("xl/styles.xml").unwrap().to_vec()).unwrap();
    let styles = styles.replacen("<fonts", r#"<numFmts count="1"><numFmt numFmtId="181" formatCode="dd/mm/yy;@"/></numFmts><fonts"#, 1);
    package.replace("xl/styles.xml", styles.into_bytes()).unwrap();
    let mut view = SheetsView::open_with_now(&package.to_bytes().unwrap(), "au.xlsx", Some(46000.5)).unwrap();
    // The computer says month first, but the workbook's own formats say day first.
    view.set_date_order(crate::eval::DateOrder::Mdy);
    view.set_input(0, CellRef::parse("A1").unwrap(), "27");
    assert_eq!(view.cell_info(0, CellRef::parse("B1").unwrap()).display, "46649");
}

/// A spilling formula whose last operation is an addition, as LONGRUN MT!BN75 in the PBO model.
#[test]
fn a_spilling_sum_fills_every_cell() {
    let bytes = workbook_with(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><v>3</v></c></row><row r="2"><c r="A2"><v>10</v></c><c r="B2" cm="1"><f t="array" ref="B2:C2">(D2-A2)/5*B$1:C$1+A2</f><v>0</v></c><c r="C2"><v>0</v></c><c r="D2"><v>20</v></c></row>"#,
    );
    let mut doc = office_core::Compiler::new().with_layer(crate::Sheets).read(&bytes, Some("s.xlsx")).unwrap();
    crate::recalculate_raw(&mut doc, None);
    let Body::Workbook { sheets } = &doc.body else { unreachable!() };
    let v = |a: &str| sheets[0].value(CellRef::parse(a).unwrap()).clone();
    assert_eq!((v("B2"), v("C2")), (Value::Number(14.0), Value::Number(16.0)));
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
fn a_number_with_a_footnote_mark_stays_text_with_its_mark() {
    use office_core::model::{Baseline, Run, RunProps};
    let run = |text: &str, baseline| Run { text: text.into(), props: RunProps { baseline, ..Default::default() }, ..Default::default() };
    let mut view = SheetsView::blank(Kind::Sheets);
    let a1 = CellRef::new(0, 0);
    let label = |text: &str| Value::Rich(vec![run(text, None), run("4", Some(Baseline::Superscript))].into());
    view.sheets_mut()[0].set(a1, label("123"));
    view.set_input(0, a1, "2234");
    assert_eq!(view.sheets()[0].value(a1), &label("223"));
    // The same through a replacement, and in what a rule for the cell is asked.
    view.replace(&[(0, a1)], "22", "9");
    assert_eq!(view.sheets()[0].value(a1), &label("93"));
    // Something else altogether is what it says.
    view.set_input(0, a1, "57.5");
    assert_eq!(view.sheets()[0].value(a1), &Value::Number(57.5));
    // Unless the mark was left as the rest was changed around it.
    view.sheets_mut()[0].set(a1, label("Total assets"));
    view.edit_input(0, a1, "Net income4");
    assert_eq!(view.sheets()[0].value(a1), &label("Net income"));
    view.edit_input(0, a1, "57.54");
    assert_eq!(view.sheets()[0].value(a1), &label("57.5"));
    view.edit_input(0, a1, "8.2");
    assert_eq!(view.sheets()[0].value(a1), &Value::Number(8.2));
}

#[test]
fn fitting_a_column_measures_a_short_heading_in_large_type() {
    use office_core::model::{Run, RunProps};
    let text = |text: &str, points: f64| {
        let props = RunProps { size: Some(FontSize::from_points(points)), ..Default::default() };
        Value::Rich(vec![Run { text: text.into(), props, ..Default::default() }].into())
    };
    let mut host = FixedMeasurer::default();
    let mut fitted = |heading: bool| {
        let mut view = SheetsView::blank(Kind::Sheets);
        for row in 1..=150 {
            view.sheets_mut()[0].set(CellRef::new(row, 0), text(&format!("a label, no. {row:03}"), 8.0));
        }
        if heading {
            view.sheets_mut()[0].set(CellRef::new(0, 0), text("HEADINGS", 48.0));
        }
        view.fit_width(&mut host, 0, 0, 0);
        view.grid(0).width(0)
    };
    assert!(fitted(true) > fitted(false) * 1.5);
}

#[test]
fn uncached_date_uses_the_locale_on_open() {
    let bytes = workbook_with(r#"<row r="1"><c r="A1"><f>"20/09/2026"+1</f></c></row>"#);
    let view = SheetsView::open_with_locale_arc(bytes.into(), "dates.xlsx", Some(46000.5), Some(crate::eval::DateOrder::Dmy)).unwrap();
    assert_eq!(number(&view, "A1"), Value::Number(46286.0));
}

#[test]
fn numeric_equality_agrees_with_cold_and_warm_indexes() {
    for (formula, expected) in [
        ("A1=0.3", Value::Bool(true)),
        ("COUNTIF(A1:A2,0.3)", Value::Number(1.0)),
        ("COUNTIFS(A1:A2,0.3)", Value::Number(1.0)),
        ("SUMIF(A1:A2,0.3,B1:B2)", Value::Number(7.0)),
        ("AVERAGEIF(A1:A2,0.3,B1:B2)", Value::Number(7.0)),
        ("SUMIFS(B1:B2,A1:A2,0.3)", Value::Number(7.0)),
        ("AVERAGEIFS(B1:B2,A1:A2,0.3)", Value::Number(7.0)),
        ("MATCH(0.3,A1:A2,0)", Value::Number(1.0)),
        ("VLOOKUP(0.3,A1:B2,2,FALSE)", Value::Number(7.0)),
        ("XLOOKUP(0.3,A1:A2,B1:B2)", Value::Number(7.0)),
    ] {
        // The two identical formulas share one evaluation pass and its indexes.
        let bytes = workbook_with(&format!(
            r#"<row r="1"><c r="A1"><f>0.1+0.2</f></c><c r="B1"><v>7</v></c><c r="C1"><f>{formula}</f></c><c r="D1"><f>{formula}</f></c></row>
            <row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>9</v></c></row>"#
        ));
        let view = SheetsView::open_with_now(&bytes, "lookup.xlsx", Some(46000.5)).unwrap();
        assert_eq!(number(&view, "C1"), expected, "cold {formula}");
        assert_eq!(number(&view, "D1"), expected, "warm {formula}");
    }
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
    v.toggle_merge(0, Range::parse("G1:H1").unwrap());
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
fn large_paste_replays_cells_and_preserves_row_markup() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let at = CellRef::new(0, 1);
    let last = CellRef::new(9_999, 2);
    v.set_row_height(0, 5000, Some(32.0));
    v.set_input(0, CellRef::new(10_000, 0), "after");
    v.set_input(0, CellRef::new(20, 0), "left");
    v.set_input(0, CellRef::new(20, 4), "right");
    let before = v.sheets()[0].rows.clone();
    let origin = before[1].origin.id();
    v.paste(0, Range { start: at, end: at }, &"one\ttwo\n".repeat(10_000), None);
    let pasted = v.sheets()[0].rows.clone();
    assert_eq!(pasted.len(), 10_001);
    assert_eq!(v.sheets()[0].value(last).display(), "two");
    assert!(v.undo());
    assert_eq!(v.sheets()[0].rows, before);
    assert_eq!(v.sheets()[0].rows[1].origin.id(), origin);
    assert_eq!(crate::row_height(&v.doc, 0, 5000), Some(24.0));
    assert_eq!(crate::row_height(&v.doc, 0, 4999), None);
    assert!(v.redo());
    assert_eq!(v.sheets()[0].rows, pasted);
    v.clear(0, Range { start: at, end: last });
    assert!(v.sheets()[0].value(last).is_empty());
    assert!(v.undo());
    assert_eq!(v.sheets()[0].rows, pasted);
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
fn autofill_replays_across_empty_rows_and_existing_cells() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "Item 1");
    v.set_input(0, CellRef::new(300, 0), "previous");
    v.set_row_height(0, 499, Some(40.0));
    let before = v.sheets()[0].rows.clone();
    assert!(v.autofill(0, Range::parse("A1").unwrap(), Range::parse("A1:A1000").unwrap()));
    let after = v.sheets()[0].rows.clone();
    assert_eq!(v.sheets()[0].value(CellRef::new(999, 0)).display(), "Item 1000");
    assert!(v.undo());
    assert_eq!(v.sheets()[0].rows, before);
    assert_eq!(crate::row_height(&v.doc, 0, 499), Some(30.0));
    assert!(v.redo());
    assert_eq!(v.sheets()[0].rows, after);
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
fn column_widths_are_in_digits_of_the_default_font_and_numbers_that_fit_in_excel_show() {
    // Arial 12, whose digits are 9 pixels wide: 7.05 characters are 63 pixels, and a column that
    // says nothing is 80.
    let mut package = Package::read(&workbook_with(r#"<row r="1"><c r="A1" s="0"><v>123456</v></c></row>"#)).unwrap();
    let styles = String::from_utf8(package.part("xl/styles.xml").unwrap().to_vec()).unwrap();
    let arial = with_first_font(&styles, r#"<font><sz val="12"/><name val="Arial"/></font>"#);
    package.replace("xl/styles.xml", arial.into_bytes()).unwrap();
    let sheet = String::from_utf8(package.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
    let cols = r#"<cols><col min="1" max="1" width="7.0546875" customWidth="1"/></cols><sheetData>"#;
    package.replace("xl/worksheets/sheet1.xml", sheet.replace("<sheetData>", cols).into_bytes()).unwrap();
    let mut view = SheetsView::open(&package.to_bytes().unwrap(), "arial.xlsx").unwrap();
    assert_eq!((view.grid(0).width(0), view.grid(0).width(1)), (63.0, 80.0));
    // The font is the Normal style's, wherever it is in the list, and the theme's if it goes by that.
    let mut package = Package::read(&view.save().unwrap()).unwrap();
    let xml = String::from_utf8(package.part("xl/styles.xml").unwrap().to_vec()).unwrap();
    let from = |tag: &str| xml.find(&format!("<{tag} ")).or(xml.find(&format!("<{tag}>"))).unwrap();
    let to = |tag: &str| xml.find(&format!("</{tag}>")).unwrap() + tag.len() + 3;
    let styled = |normal: &str| {
        let fonts = format!(r#"<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font>{normal}</fonts>"#);
        let base = r#"<cellStyleXfs count="2"><xf fontId="0"/><xf fontId="1"/></cellStyleXfs>"#;
        let named = r#"<cellStyles count="1"><cellStyle name="Normal" xfId="1" builtinId="0"/></cellStyles>"#;
        let xml = xml.replace(&xml[from("fonts")..to("fonts")], &fonts);
        let xml = xml.replace(&xml[xml.find("<cellStyleXfs").unwrap()..xml.find("</cellStyleXfs>").unwrap() + 15], base);
        xml.replace(&xml[xml.find("<cellStyles").unwrap()..xml.find("</cellStyles>").unwrap() + 13], named)
    };
    for (normal, theme, wide) in [
        (r#"<font><sz val="12"/><name val="Arial"/></font>"#, None, 63.0),
        (r#"<font><sz val="12"/><name val="Calibri"/><scheme val="minor"/></font>"#, Some("Arial"), 63.0),
        (r#"<font><sz val="12"/><name val="Calibri"/><scheme val="minor"/></font>"#, None, 56.0),
    ] {
        package.replace("xl/styles.xml", styled(normal).into_bytes()).unwrap();
        let mut view = SheetsView::open(&package.to_bytes().unwrap(), "normal.xlsx").unwrap();
        if let Some(name) = theme {
            let mut fonts = office_core::drawing::Theme::office();
            fonts.fonts.minor.latin = name.into();
            view.doc_mut().theme = Some(fonts);
        }
        assert_eq!(view.grid(0).width(0), wide, "{normal} {theme:?}");
        view.set_column_width(0, 0, Some(90.0));
        assert_eq!(crate::column_width(&view.doc, 0, 0), Some(if wide == 63.0 { 10.0 } else { 11.25 }));
        assert_eq!(view.grid(0).width(0), 90.0);
    }
    view.set_column_width(0, 1, Some(200.0));
    let mut back = SheetsView::open(&view.save().unwrap(), "arial.xlsx").unwrap();
    assert_eq!((back.grid(0).width(0), back.grid(0).width(1), back.grid(0).width(2)), (63.0, 200.0, 80.0));

    // Calibri 11: ten digits are 74 pixels here and 70 in Excel, whose column for them is 75.
    struct Calibri;
    impl Measurer for Calibri {
        fn width(&mut self, font: &Font, text: &str) -> f64 {
            text.chars().count() as f64 * font.px() * 0.507
        }
        fn metrics(&mut self, font: &Font) -> Metrics {
            FixedMeasurer::default().metrics(font)
        }
    }
    let mut view = SheetsView::blank(Kind::Sheets);
    view.set_input(0, CellRef::new(0, 0), "1234567890");
    let shown = |view: &mut SheetsView, px: f64| {
        view.set_column_width(0, 0, Some(px));
        let paint = view.paint(&mut Calibri, 0, 0, 1, 0, 1);
        let Some(Item::Group { x, w, items, .. }) = paint.items.iter().find(|i| matches!(i, Item::Group { .. })) else { panic!() };
        let [Item::Text { x: at, w: text_w, text, .. }] = items.as_slice() else { panic!() };
        assert!(*at >= -0.5 && at + text_w <= w + 0.5 && x + w <= px + 0.5, "{px}: {text} isn't cut");
        text.clone()
    };
    assert_eq!(shown(&mut view, 75.0), "1234567890");
    // Nor does a number that needs more than its cell run out of it, however it's aligned.
    for align in ["right", "left", "center"] {
        view.format(
            0,
            Range::parse("A1").unwrap(),
            &FormatPatch { align: Some(align.into()), number_format: Some("0".into()), ..Default::default() },
        );
        assert_eq!(shown(&mut view, 75.0), "1234567890");
        assert!(shown(&mut view, 72.0).starts_with("##"), "{align}");
    }
}

/// A style sheet with its first font replaced.
fn with_first_font(styles: &str, font: &str) -> String {
    let start = styles.find("<font>").unwrap();
    let end = styles.find("</font>").unwrap() + "</font>".len();
    format!("{}{font}{}", &styles[..start], &styles[end..])
}

#[test]
fn sparse_grid_handles_far_rows_hidden_shift_undo_frozen_and_print() {
    let base = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut pkg = Package::read(&base).unwrap();
    let xml = format!(
        r#"<worksheet xmlns="{}"><sheetViews><sheetView tabSelected="1" workbookViewId="0"><pane ySplit="2" xSplit="1" topLeftCell="B3" activePane="bottomRight" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="3" width="20" customWidth="1"/><col min="2" max="2" width="10" customWidth="1"/><col min="4" max="4" hidden="1" width="10"/></cols><sheetData><row r="1" ht="30" customHeight="1"><c r="A1"><v>1</v></c></row><row r="2" hidden="1"><c r="A2"><v>2</v></c></row><row r="100001" ht="45" customHeight="1"><c r="A100001"><v>99</v></c></row></sheetData></worksheet>"#,
        ns::X
    );
    pkg.replace("xl/worksheets/sheet1.xml", xml.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "sparse.xlsx").unwrap();
    let g = v.grid(0);
    assert_eq!(g.rows, 100_001 + 200);
    assert_eq!(g.frozen, (2, 1));
    // Overlapping `<col>` preserves last-wins (`col 1` = width 10 -> 70px, `col 0` & `2` = width 20 -> 140px, `col 3` hidden = 0px).
    assert_eq!(g.width(0), 140.0);
    assert_eq!(g.width(1), 70.0);
    assert_eq!(g.width(2), 140.0);
    assert_eq!(g.width(3), 0.0);
    assert_eq!(g.x(4), 140.0 + 70.0 + 140.0);
    assert_eq!(g.col_at(140.0 + 70.0 + 140.0), 4, "hidden col 3 is skipped");
    // Row 0 = 40px, row 1 = 0px (hidden), rows 2..100000 = 20px each, row 100000 = 60px.
    assert_eq!(g.height(0), 40.0);
    assert_eq!(g.height(1), 0.0);
    assert_eq!(g.height(100_000), 60.0);
    let expected_y_100k = 40.0 + 0.0 + 99_998.0 * 20.0;
    assert_eq!(g.y(100_000), expected_y_100k);
    assert_eq!(g.y(100_001), expected_y_100k + 60.0);
    assert_eq!(g.row_at(expected_y_100k + 10.0), 100_000);
    assert_eq!(g.row_at(40.0), 2, "hidden row 1 is skipped");
    // Only 3 custom heights stored instead of 100,202 dense floats.
    assert_eq!(g.heights.len(), 3);

    // Resize, insert row, delete row, and undo/redo keep sparse coordinates exact.
    v.set_row_height(0, 5, Some(50.0));
    assert_eq!(v.grid(0).height(5), 50.0);
    assert_eq!(v.grid(0).y(100_000), expected_y_100k + 30.0);
    v.shift_rows(0, 0, 2);
    assert_eq!(v.grid(0).height(2), 40.0);
    assert_eq!(v.grid(0).height(3), 0.0);
    assert_eq!(v.grid(0).height(7), 50.0);
    assert_eq!(v.grid(0).height(100_002), 60.0);
    assert!(v.undo());
    assert_eq!(v.grid(0).height(5), 50.0);
    assert_eq!(v.grid(0).y(100_000), expected_y_100k + 30.0);
    assert!(v.undo());
    assert_eq!(v.grid(0).y(100_000), expected_y_100k);
    assert!(v.redo());
    assert_eq!(v.grid(0).height(5), 50.0);

    // PDF print_page works with sparse hidden/resized rows.
    let mut small = SheetsView::blank(Kind::Sheets);
    for r in 0..10 {
        small.set_input(0, CellRef::new(r, 0), &format!("r{r}"));
    }
    small.set_row_height(0, 2, Some(48.0));
    let mut host = FixedMeasurer::default();
    let (bytes, _) = small.print_page(&mut host, 0, 0..10, 0..1).expect("print_page succeeds with sparse Grid");
    assert!(bytes.windows(2).any(|w| w == b"r9"));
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

/// Saves `v`, puts `rules` after the `<sheetData>` of `part`, and opens the result.
fn reopen_with_cf(mut v: SheetsView, part: &str, rules: &str) -> SheetsView {
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let text = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    let text = text.replace("<sheetData/>", "<sheetData></sheetData>");
    let at = text.find("</sheetData>").unwrap() + "</sheetData>".len();
    let text = format!("{}{rules}{}", &text[..at], &text[at..]);
    pkg.replace(part, text.into_bytes()).unwrap();
    SheetsView::open(&pkg.to_bytes().unwrap(), "cf_table.xlsx").unwrap()
}

fn cf_fill(v: &mut SheetsView, host: &mut FixedMeasurer, sheet: usize, at: &str) -> Option<String> {
    let at = CellRef::parse(at).unwrap();
    let p = v.paint(host, sheet, 0, 6, 0, 6);
    let g = v.grid(sheet);
    let (tx, ty) = (g.x(at.col), g.y(at.row));
    p.items.iter().find_map(|i| match i {
        Item::Rect { x, y, fill: Some(f), .. } if (*x - tx).abs() < 0.5 && (*y - ty).abs() < 0.5 => Some(f.clone()),
        _ => None,
    })
}

const GRAY_SCALE: &str = r#"<color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting>"#;

#[test]
fn cf_range_holding_a_table_formula_follows_edits_to_the_table() {
    let mut host = FixedMeasurer::default();
    let mut v = SheetsView::blank(Kind::Sheets);
    for (at, text) in [("A1", "Qty"), ("A2", "10"), ("A3", "30"), ("C1", "0"), ("C2", "=SUM(Table1[Qty])"), ("C3", "80")] {
        v.set_input(0, CellRef::parse(at).unwrap(), text);
    }
    assert_eq!(v.create_table(0, Range::parse("A1:A3").unwrap()).unwrap(), "Table1");
    let rules = format!(
        r#"<conditionalFormatting sqref="C1:C3"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="max"/>{GRAY_SCALE}"#
    );
    let mut v = reopen_with_cf(v, "xl/worksheets/sheet1.xml", &rules);

    // C2 = 40 in [0, 80] is half way.
    assert_eq!(v.cell_info(0, CellRef::parse("C2").unwrap()).display, "40");
    assert_eq!(cf_fill(&mut v, &mut host, 0, "C2").as_deref(), Some("#808080"));
    assert!(v.cf_cache[&0].has_populated_value_caches());

    // A3 is outside C1:C3, but the table dependency recalculates C2 to 160, the new maximum,
    // so C3 = 80 drops to half way and C2 is white.
    v.set_input(0, CellRef::parse("A3").unwrap(), "150");
    assert_eq!(v.cell_info(0, CellRef::parse("C2").unwrap()).display, "160");
    assert_eq!(cf_fill(&mut v, &mut host, 0, "C2").as_deref(), Some("#ffffff"));
    assert_eq!(cf_fill(&mut v, &mut host, 0, "C3").as_deref(), Some("#808080"));

    assert!(v.undo());
    assert_eq!(cf_fill(&mut v, &mut host, 0, "C2").as_deref(), Some("#808080"));
    assert_eq!(cf_fill(&mut v, &mut host, 0, "C3").as_deref(), Some("#ffffff"));
}

#[test]
fn a_new_chart_goes_past_filled_cells_and_other_charts() {
    let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
    let rows = [["Item", "Budget", "Actual", "Variance"], ["Rent", "900", "911", "-11"], ["Food", "120", "145", "-25"]];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            v.set_input(0, CellRef::new(r as u32, c as u32), text);
        }
    }
    let range = Range::parse("A1:C3").unwrap();
    v.add_chart(0, range, office_core::model::ChartKind::Column).unwrap();
    assert!(v.charts(0)[0].x >= v.grid(0).x(4), "past the Variance column");
    assert!(v.covering_charts(0).is_empty());
    v.add_chart(0, range, office_core::model::ChartKind::Column).unwrap();
    let charts = v.charts(0);
    assert!(charts[1].x >= charts[0].x + charts[0].w, "beside the first");

    // Moved over the cells, it's listed with what it covers and where it covers nothing.
    let (x, y) = (v.grid(0).x(3), v.grid(0).y(0));
    v.move_chart(0, 0, x, y, 300.0, 200.0);
    let found = v.covering_charts(0);
    assert_eq!((found.len(), found[0].index, found[0].cells.as_str()), (1, 0, "D1:D3"));
    v.move_chart(0, 0, found[0].x, y, 300.0, 200.0);
    assert!(v.covering_charts(0).is_empty());
    // A merged heading shows across all its cells, though only the first holds it.
    v.set_input(0, CellRef::new(30, 5), "Heading");
    v.toggle_merge(0, Range::parse("F31:I31").unwrap());
    let (hx, hy) = (v.grid(0).x(7), v.grid(0).y(30));
    v.move_chart(0, 1, hx, hy, 60.0, 60.0);
    let found = v.covering_charts(0);
    assert_eq!((found.len(), found[0].cells.as_str()), (1, "F31:I31"));
    assert!(found[0].x >= v.grid(0).x(9));
    v.delete_chart(0, 1);
    // An edge that only touches a cell doesn't cover it, and neither does one over empty cells.
    let x = v.grid(0).x(4);
    v.move_chart(0, 0, x, y, 100.0, 100.0);
    assert!(v.covering_charts(0).is_empty());
}

#[test]
fn text_centered_across_a_selection_uses_the_empty_cells_after_it() {
    let mut view = SheetsView::blank(Kind::Sheets);
    let title = "A title wider than its own column";
    for (at, text) in [("A1", title), ("E1", "next"), ("A2", "short"), ("C2", "stop")] {
        view.set_input(0, CellRef::parse(at).unwrap(), text);
    }
    let across = FormatPatch { align: Some("centerContinuous".into()), ..Default::default() };
    view.format(0, Range::parse("A1:F2").unwrap(), &across);
    let mut boxes = |c0: u32, c1: u32| -> Vec<(String, f64, f64)> {
        let paint = view.paint(&mut FixedMeasurer::default(), 0, 0, 2, c0, c1);
        let group = |i: &Item| match i {
            Item::Group { x, w, items, .. } => match items.as_slice() {
                [Item::Text { x: at, w: text_w, text, .. }] => {
                    // Its middle is the middle of the cells it has.
                    assert!((at + text_w / 2.0 - w / 2.0).abs() < 1.0, "{text}");
                    Some((text.clone(), *x, *w))
                }
                _ => None,
            },
            _ => None,
        };
        paint.items.iter().filter_map(group).collect()
    };
    // The title has A to D, and "short" stops at C2.
    let all = boxes(0, 6);
    assert_eq!(all[0], (title.to_string(), 0.0, 256.0));
    assert_eq!(all[2], ("short".to_string(), 0.0, 128.0));
    // Scrolled so that only the title's last cell shows, it's still drawn in the same place.
    assert!(boxes(3, 6).contains(&all[0]));
}

/// A sheet whose cells have these fills and borders, in turn along the first row, with `cells` in it.
fn looks(fills: &str, borders: &str, xfs: &str, cells: &str) -> SheetsView {
    let mut pkg = Package::read(&SheetsView::blank(Kind::Sheets).save().unwrap()).unwrap();
    let styles = format!(
        r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts><font><sz val="11"/><name val="Calibri"/></font></fonts><fills><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>{fills}</fills><borders><border/>{borders}</borders><cellXfs><xf/>{xfs}</cellXfs></styleSheet>"#
    );
    pkg.replace("xl/styles.xml", styles.into_bytes()).unwrap();
    let sheet = sheet_xml(&pkg.to_bytes().unwrap(), "xl/worksheets/sheet1.xml");
    let start = sheet.find("<sheetData").unwrap();
    let end = sheet[start..].find("</sheetData>").map_or_else(|| start + sheet[start..].find("/>").unwrap() + 2, |i| start + i + 12);
    let sheet = format!("{}<sheetData><row r=\"1\">{cells}</row></sheetData>{}", &sheet[..start], &sheet[end..]);
    pkg.replace("xl/worksheets/sheet1.xml", sheet.into_bytes()).unwrap();
    SheetsView::open(&pkg.to_bytes().unwrap(), "looks.xlsx").unwrap()
}

const GRADIENT: &str = r#"<fill><gradientFill degree="90"><stop position="0"><color rgb="FFFF0000"/></stop><stop position="1"><color rgb="FF0000FF"/></stop></gradientFill></fill>"#;

#[test]
fn restyling_a_cell_keeps_its_gradient_and_diagonal_borders() {
    let line = |which: &str| format!(r#"<border {which}="1"><left/><right/><top/><bottom/><diagonal style="thin"/></border>"#);
    let mut v = looks(
        GRADIENT,
        &(line("diagonalUp") + &line("diagonalDown")),
        r#"<xf fillId="2" applyFill="1"/><xf borderId="1" applyBorder="1"/><xf borderId="2" applyBorder="1"/>"#,
        r#"<c r="A1" s="1"/><c r="B1" s="2"/><c r="C1" s="3"/>"#,
    );
    let row = Range::parse("A1:C1").unwrap();
    v.format(0, row, &FormatPatch { bold: Some(true), ..Default::default() });
    // The other edges change, so the borders are written again.
    v.format(0, Range::parse("C1").unwrap(), &FormatPatch { borders: Some("bottom".into()), ..Default::default() });
    let xml = sheet_xml(&v.save().unwrap(), "xl/styles.xml");
    let doc = office_core::xml::parse(xml.as_bytes()).unwrap();
    let bold: Vec<_> = doc.root.child(ns::X, "cellXfs").unwrap().elements().filter(|x| x.attr("fontId") == Some("1")).collect();
    let part = |list: &str, xf: &Element, id: &str| {
        let i: usize = xf.attr(id).unwrap().parse().unwrap();
        doc.root.child(ns::X, list).unwrap().elements().nth(i).unwrap().to_xml_string()
    };
    assert!(part("fills", bold[0], "fillId").contains(r#"degree="90""#), "{xml}");
    assert!(part("borders", bold[1], "borderId").contains(r#"diagonalUp="1""#), "{xml}");
    let last = part("borders", bold.last().unwrap(), "borderId");
    assert!(last.contains(r#"diagonalDown="1""#) && last.contains("thin"), "{last}");
}

#[test]
fn pattern_and_gradient_fills_and_diagonal_borders_show() {
    let pattern = r#"<fill><patternFill patternType="lightHorizontal"><fgColor rgb="FFFF0000"/></patternFill></fill>"#;
    let middle = r#"<fill><gradientFill type="path" left="0.5" right="0.5" top="0.5" bottom="0.5"><stop position="0"><color rgb="FFFF0000"/></stop><stop position="1"><color rgb="FF0000FF"/></stop></gradientFill></fill>"#;
    let cross = r#"<border diagonalUp="1" diagonalDown="1"><diagonal style="thin"/></border><border><diagonal style="thin"/></border>"#;
    let mut v = looks(
        &format!("{pattern}{GRADIENT}{middle}"),
        cross,
        r#"<xf fillId="2"/><xf fillId="3"/><xf fillId="4"/><xf borderId="1"/><xf borderId="2"/>"#,
        r#"<c r="A1" s="1"/><c r="B1" s="2"/><c r="C1" s="3"/><c r="D1" s="4"/><c r="E1" s="5"/>"#,
    );
    let items = v.paint(&mut FixedMeasurer::default(), 0, 0, 1, 0, 6).items;
    let (w, h) = (v.grid(0).width(0), v.grid(0).height(0));
    let fill = |i: &Item| match i {
        Item::Rect { fill, .. } => fill.clone().unwrap(),
        _ => panic!("{i:?}"),
    };
    let dots = items.iter().find_map(|i| match i {
        Item::Group { x: 0.0, items, .. } => Some(items),
        _ => None,
    });
    let [back, Item::Layer(front)] = &dots.unwrap()[..] else { panic!("{items:?}") };
    assert_eq!((fill(back).as_str(), fill(&front.items[0]).as_str(), front.tile), ("#ffffff", "#ff0000", 8.0));
    assert_eq!(front.path.as_deref(), Some("M0 0H8V1H0ZM0 4H8V5H0Z"));
    let rects: Vec<String> = items.iter().filter(|i| matches!(i, Item::Rect { .. })).map(fill).collect();
    let across = "linear-gradient(90deg, #0000ff 0%, #ff0000 50%, #ff0000 50%, #0000ff 100%)";
    assert_eq!(rects, ["linear-gradient(180deg, #ff0000 0%, #0000ff 100%)", across]);
    let slanted: Vec<_> = items
        .iter()
        .filter_map(|i| match i {
            Item::Line { x1, y1, x2, y2, .. } if x1 != x2 && y1 != y2 => Some((*x1, *y1, *x2, *y2)),
            _ => None,
        })
        .collect();
    assert_eq!(slanted, [(3.0 * w, h, 4.0 * w, 0.0), (3.0 * w, 0.0, 4.0 * w, h)], "and none for a border that names no direction");
}

#[test]
fn shrink_to_fit_makes_text_and_numbers_smaller() {
    let long = "a label much longer than its column";
    let mut v = looks(
        "",
        "",
        r#"<xf numFmtId="1"><alignment shrinkToFit="1"/></xf><xf><alignment shrinkToFit="1" wrapText="1"/></xf>"#,
        &format!(
            r#"<c r="A1" s="1" t="inlineStr"><is><t>{long}</t></is></c><c r="C1" s="1"><v>12345678901234567890</v></c><c r="E1" s="1" t="inlineStr"><is><t>ok</t></is></c><c r="F1" s="2" t="inlineStr"><is><t>as it was</t></is></c>"#
        ),
    );
    let items = v.paint(&mut FixedMeasurer::default(), 0, 0, 1, 0, 6).items;
    let width = v.grid(0).width(0);
    let at = |text: &str| {
        items
            .iter()
            .find_map(|i| match i {
                Item::Group { w, items, .. } => items.iter().find_map(|t| match t {
                    Item::Text { x, w: tw, s, text: t, .. } if t.starts_with(text) => {
                        Some((*w, x + tw, v.styles.get(para::StyleId(*s)).font.px()))
                    }
                    _ => None,
                }),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{text}: {items:?}"))
    };
    let (_, _, usual) = at("ok");
    for text in [long, "12345678901234567"] {
        let (clip, end, px) = at(text);
        assert!(px < usual && end <= width && clip <= width, "{text}: {clip} {end} {px}");
    }
    assert_eq!(at("as").2, usual);
}
