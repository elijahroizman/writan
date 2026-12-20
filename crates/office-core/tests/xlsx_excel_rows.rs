//! Workbooks as Excel saves them: `x14ac:dyDescent`, heights and styles on every row, shared
//! formulas, rich and phonetic shared strings. Editing one cell keeps the rest of that markup,
//! and the shared string table is copied as written with only new strings added.

use office_core::model::{Body, CellRef, Document, Kind, Sheet, Value};
use office_core::opc::content_types::types;
use office_core::opc::rels::kind;
use office_core::opc::Package;
use office_core::xml::{ns, Element, XmlDoc};

const X14AC: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac";

/// The shared strings Excel wrote: plain, rich, phonetic, spaced, and a duplicate of the first.
fn own_strings() -> String {
    [
        "<si><t>Item</t></si>",
        r#"<si><r><rPr><b/><sz val="11"/><color theme="1"/><rFont val="Calibri"/><family val="2"/><scheme val="minor"/></rPr><t>Bold</t></r><r><rPr><sz val="11"/><color theme="1"/><rFont val="Calibri"/><family val="2"/><scheme val="minor"/></rPr><t xml:space="preserve"> rest</t></r></si>"#,
        r#"<si><t>東京</t><rPh sb="0" eb="2"><t>トウキョウ</t></rPh><phoneticPr fontId="1"/></si>"#,
        r#"<si><t xml:space="preserve"> spaced </t></si>"#,
        "<si><t>Item</t></si>",
        "<si><t>a&amp;b_x000D_</t></si>",
    ]
    .concat()
}

fn sheet_rows() -> String {
    [
        r#"<row r="1" spans="1:4" s="2" customFormat="1" ht="21" customHeight="1" x14ac:dyDescent="0.35"><c r="A1" s="2" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c><c r="D1" t="s"><v>3</v></c></row>"#,
        r#"<row r="2" spans="1:4" x14ac:dyDescent="0.25"><c r="A2"><v>10</v></c><c r="B2"><f t="shared" ref="B2:B4" si="0">A2*2</f><v>20</v></c><c r="C2" t="s"><v>4</v></c><c r="D2" t="inlineStr"><is><r><rPr><i/></rPr><t>inline</t></r></is></c></row>"#,
        r#"<row r="3" spans="1:4" x14ac:dyDescent="0.25"><c r="A3"><v>11</v></c><c r="B3"><f t="shared" si="0"/><v>22</v></c><c r="C3" t="s"><v>5</v></c></row>"#,
        r#"<row r="4" spans="1:4" hidden="1" outlineLevel="1" x14ac:dyDescent="0.25"><c r="A4"><v>12</v></c><c r="B4"><f t="shared" si="0"/><v>24</v></c><c r="D4" s="1"/></row>"#,
        r#"<row r="5" spans="1:2" ht="30" customHeight="1" x14ac:dyDescent="0.25"><c r="A5"><f>SUM(A2:A4)</f><v>33</v></c><extLst><ext uri="{78C0D931-6437-407d-A8EE-F0AAD7539E65}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:conditionalFormattings/></ext></extLst></row>"#,
    ]
    .concat()
}

/// An Excel-style workbook in SpreadsheetML's namespace `x` (Transitional or Strict).
fn workbook(x: &str, sst: &[u8]) -> Vec<u8> {
    let mut pkg = Package::new();
    let mut wb = Element::new(ns::X, "workbook");
    wb.declare(None, x);
    wb.declare(Some("r"), ns::R);
    let mut sheets = Element::new(ns::X, "sheets");
    sheets.push(Element::new(ns::X, "sheet").with_attr("", "name", "Budget").with_attr("", "sheetId", "1").with_attr(ns::R, "id", "rId1"));
    wb.push(sheets);
    pkg.put_xml("xl/workbook.xml", &XmlDoc::new(wb), types::XLSX_MAIN);
    pkg.relate("", kind::OFFICE_DOCUMENT, "xl/workbook.xml").unwrap();
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="{x}" xmlns:r="{}" xmlns:mc="{}" mc:Ignorable="x14ac" xmlns:x14ac="{X14AC}"><dimension ref="A1:D5"/><sheetFormatPr defaultRowHeight="15" x14ac:dyDescent="0.25"/><sheetData>{}</sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>"#,
        ns::R,
        ns::MC,
        sheet_rows()
    );
    pkg.put("xl/worksheets/sheet1.xml", sheet.into_bytes(), types::XLSX_SHEET);
    pkg.relate("xl/workbook.xml", kind::WORKSHEET, "xl/worksheets/sheet1.xml").unwrap();
    pkg.put("xl/sharedStrings.xml", sst.to_vec(), types::XLSX_SHARED_STRINGS);
    pkg.relate("xl/workbook.xml", kind::SHARED_STRINGS, "xl/sharedStrings.xml").unwrap();
    pkg.to_bytes().unwrap()
}

fn sst(x: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="{x}" count="7" uniqueCount="6">{}</sst>"#,
        own_strings()
    )
}

fn sheet(doc: &mut Document) -> &mut Sheet {
    match &mut doc.body {
        Body::Workbook { sheets } => &mut sheets[0],
        _ => unreachable!(),
    }
}

fn part(bytes: &[u8], name: &str) -> String {
    String::from_utf8(Package::read(bytes).unwrap().part(name).unwrap().to_vec()).unwrap()
}

fn values(doc: &mut Document) -> Vec<(CellRef, Value, Option<String>)> {
    let sheet = sheet(doc);
    sheet
        .rows
        .iter()
        .flat_map(|r| r.cells.iter().map(move |c| (CellRef::new(r.index, c.col), c.value.clone(), c.formula.as_deref().cloned())))
        .collect()
}

fn check(x: &str) {
    let bytes = workbook(x, sst(x).as_bytes());
    let mut doc = office_core::read(&bytes, Some("budget.xlsx")).unwrap();
    let before = values(&mut doc);
    assert_eq!(before.len(), 15);
    assert_eq!(doc.sheet_value(CellRef::new(0, 2)), Some(&Value::Text("東京".into())));
    assert_eq!(doc.sheet_value(CellRef::new(2, 2)), Some(&Value::Text("a&b\r".into())));
    {
        let s = sheet(&mut doc);
        // Every row keeps its Excel attributes; plain cells keep nothing of their own.
        for row in &s.rows {
            let origin = row.origin.get().expect("an Excel row keeps its start tag");
            assert!(origin.attr_ns(X14AC, "dyDescent").is_some());
        }
        assert_eq!(s.rows[4].origin.get().unwrap().children.len(), 1, "the row's extLst");
        assert!(s.rows[1].cells[0].origin.get().is_none());
        // The shared formula's cells and the duplicate string keep their markup.
        assert!(s.rows[1].cells[1].origin.get().is_some() && s.rows[2].cells[1].origin.get().is_some());
        assert!(s.rows[1].cells[2].origin.get().is_some(), "Item's second entry");
    }

    // Saved unchanged: the same bytes.
    assert_eq!(office_core::write(&doc, Kind::Sheets).unwrap(), bytes);

    // A number changed: the sheet is written, the string table is left alone.
    sheet(&mut doc).set(CellRef::new(1, 0), Value::Number(15.0));
    let saved = office_core::write(&doc, Kind::Sheets).unwrap();
    assert_eq!(part(&saved, "xl/sharedStrings.xml"), sst(x));
    let rows = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(rows.contains(r#"<row r="2" spans="1:4" x14ac:dyDescent="0.25"><c r="A2"><v>15</v></c><c r="B2"><f t="shared" ref="B2:B4" si="0">A2*2</f><v>20</v></c><c r="C2" t="s"><v>4</v></c>"#), "{rows}");
    assert!(rows.contains(r#"<row r="1" spans="1:4" s="2" customFormat="1" ht="21" customHeight="1" x14ac:dyDescent="0.35"><c r="A1" s="2" t="s"><v>0</v></c>"#), "{rows}");
    assert!(rows.contains(r#"<row r="4" spans="1:4" hidden="1" outlineLevel="1" x14ac:dyDescent="0.25">"#), "{rows}");
    assert!(
        rows.contains(r#"<c r="A5"><f>SUM(A2:A4)</f><v>33</v></c><extLst><ext uri="{78C0D931-6437-407d-A8EE-F0AAD7539E65}""#),
        "{rows}"
    );

    // New text, a cell added past the row's span, and one emptied: new strings go after the
    // table's own, which is copied as Excel wrote it.
    sheet(&mut doc).set(CellRef::new(4, 5), Value::Text("New & <next>".into()));
    sheet(&mut doc).set(CellRef::new(3, 2), Value::Text("Item".into()));
    sheet(&mut doc).set(CellRef::new(0, 3), Value::Text(" pad ".into()));
    let saved = office_core::write(&doc, Kind::Sheets).unwrap();
    let table = part(&saved, "xl/sharedStrings.xml");
    let head = format!(r#"<sst xmlns="{x}" count="8" uniqueCount="8">{}"#, own_strings());
    assert!(table.contains(&head), "{table}");
    assert!(table.ends_with(r#"<si><t xml:space="preserve"> pad </t></si><si><t>New &amp; &lt;next&gt;</t></si></sst>"#), "{table}");
    let rows = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(rows.contains(r#"<row r="5" spans="1:6" ht="30" customHeight="1" x14ac:dyDescent="0.25"><c r="A5"><f>SUM(A2:A4)</f><v>33</v></c><c r="F5" t="s"><v>7</v></c><extLst>"#), "{rows}");
    assert!(rows.contains(r#"<c r="C4" t="s"><v>0</v></c>"#), "{rows}");

    let mut back = office_core::read(&saved, Some("budget.xlsx")).unwrap();
    let mut expected = before;
    expected[3].1 = Value::Text(" pad ".into());
    expected[4].1 = Value::Number(15.0);
    expected.insert(13, (CellRef::new(3, 2), Value::Text("Item".into()), None));
    expected.push((CellRef::new(4, 5), Value::Text("New & <next>".into()), None));
    assert_eq!(values(&mut back), expected);
    assert_eq!(back.sheet_value(CellRef::new(0, 1)), doc.sheet_value(CellRef::new(0, 1)), "the rich string");
    assert_eq!(sheet(&mut back).rows[3].origin.get().unwrap().attr("hidden"), Some("1"));
}

#[test]
fn transitional_excel_rows_and_strings_survive_an_edit() {
    check(ns::X);
}

#[test]
fn strict_excel_rows_and_strings_survive_an_edit() {
    check(ns::strict(ns::X));
}

#[test]
fn a_utf16_string_table_is_saved_as_utf8_with_its_strings() {
    let text = format!(
        r#"<?xml version="1.0" encoding="UTF-16" standalone="yes"?><sst xmlns="{}" count="7" uniqueCount="6">{}</sst>"#,
        ns::X,
        own_strings()
    );
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let bytes = workbook(ns::X, &utf16);
    let mut doc = office_core::read(&bytes, Some("budget.xlsx")).unwrap();
    sheet(&mut doc).set(CellRef::new(1, 0), Value::Text("new".into()));
    let saved = office_core::write(&doc, Kind::Sheets).unwrap();
    let table = part(&saved, "xl/sharedStrings.xml");
    assert!(table.starts_with(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#), "{table}");
    assert!(table.ends_with(&format!(r#"count="7" uniqueCount="7">{}<si><t>new</t></si></sst>"#, own_strings())), "{table}");
    let back = office_core::read(&saved, Some("budget.xlsx")).unwrap();
    assert_eq!(back.sheet_value(CellRef::new(1, 0)), Some(&Value::Text("new".into())));
    assert_eq!(back.sheet_value(CellRef::new(0, 2)), Some(&Value::Text("東京".into())));
}

#[test]
fn a_big_rich_string_table_gains_one_string() {
    // Thousands of rich and phonetic strings, one cell edited: the table comes back as it was
    // plus the one new string.
    let mut own = String::new();
    for i in 0..20_000 {
        own.push_str(&match i % 3 {
            0 => format!("<si><t>plain {i}</t></si>"),
            1 => format!(r#"<si><r><rPr><b/></rPr><t>bold {i}</t></r><r><t xml:space="preserve"> rest</t></r></si>"#),
            _ => format!(r#"<si><t>漢字{i}</t><rPh sb="0" eb="2"><t>カンジ</t></rPh><phoneticPr fontId="1" type="noConversion"/></si>"#),
        });
    }
    let table = format!(r#"<sst xmlns="{}" count="20000" uniqueCount="20000">{own}</sst>"#, ns::X);
    let mut doc = office_core::read(&workbook(ns::X, table.as_bytes()), Some("big.xlsx")).unwrap();
    sheet(&mut doc).set(CellRef::new(1, 0), Value::Text("plain 3".into()));
    sheet(&mut doc).set(CellRef::new(2, 0), Value::Text("brand new".into()));
    let saved = office_core::write(&doc, Kind::Sheets).unwrap();
    let out = part(&saved, "xl/sharedStrings.xml");
    assert!(out.contains(&format!(r#"count="20001" uniqueCount="20001">{own}<si><t>brand new</t></si></sst>"#)));
    let rows = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(rows.contains(r#"<c r="A2" t="s"><v>3</v></c>"#) && rows.contains(r#"<c r="A3" t="s"><v>20000</v></c>"#), "{rows}");
}
