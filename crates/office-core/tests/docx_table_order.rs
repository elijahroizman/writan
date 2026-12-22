//! Table rows and cells in content controls are read, edited and saved in their own controls.
use office_core::model::{Block, Body, Cell, Paragraph, Row, Table};
use office_core::opc::Package;
use office_core::xml::{ns, parse_element, Element, Node, XmlDoc};
use office_core::{Document, Kind};

const SAMPLE: &[u8] = include_bytes!("../../../tests/stress/samples/table-content-controls.docx");

fn table_mut(doc: &mut Document) -> &mut Table {
    let Body::Flow { blocks } = &mut doc.body else { panic!() };
    let Block::Table(table) = &mut blocks[0] else { panic!() };
    table
}

fn saved_table(bytes: &[u8]) -> Element {
    Package::read(bytes).unwrap().xml("word/document.xml").unwrap().root.descendant(ns::W, "tbl").unwrap().clone()
}

fn names(el: &Element) -> Vec<&str> {
    el.elements().filter(|e| !e.is(ns::W, "trPr")).map(|e| e.local.as_str()).collect()
}

fn assert_order(before: &Element, after: &Element) {
    assert_eq!(names(after), names(before));
    for (old, new) in before.elements().zip(after.elements()) {
        if old.is(ns::W, "tr") {
            assert_eq!(names(new), names(old));
            let raw = |row: &Element| {
                row.children
                    .iter()
                    .filter(|n| !matches!(n, Node::Element(e) if e.is(ns::W, "tc") || e.is(ns::W, "trPr")))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            assert_eq!(raw(new), raw(old));
        } else if old.is(ns::W, "sdt") {
            assert_eq!(new, old, "a row in a control must survive unchanged");
        }
    }
}

#[test]
fn unchanged_table_keeps_cell_and_row_content_control_order() {
    let original = saved_table(SAMPLE);
    let mut bytes = SAMPLE.to_vec();
    for _ in 0..2 {
        let doc = office_core::read(&bytes, Some("order.docx")).unwrap();
        bytes = office_core::write(&doc, Kind::Word).unwrap();
        assert_order(&original, &saved_table(&bytes));
    }
}

#[test]
fn edited_table_keeps_raw_siblings_and_merged_cell_order() {
    let mut doc = office_core::read(SAMPLE, Some("order.docx")).unwrap();
    let table = table_mut(&mut doc);
    table.rows[1].cells[0].blocks = vec![Block::Paragraph(Paragraph::text("Edited label"))];
    table.rows[1].header = true;
    assert_eq!(table.rows[4].cells[0].col_span, 2);
    assert!(table.rows[4].cells[1].covered);
    let saved = office_core::write(&doc, Kind::Word).unwrap();
    let out = saved_table(&saved);
    assert_order(&saved_table(SAMPLE), &out);
    assert_eq!(out.children_named(ns::W, "tr").next().unwrap().child(ns::W, "tc").unwrap().text(), "Edited label");
    let mut back = office_core::read(&saved, Some("order.docx")).unwrap();
    let table = table_mut(&mut back);
    assert!(table.rows[1].header);
    assert_eq!(table.rows[4].cells[0].col_span, 2);
}

/// The table as nested names and the text of its cells: `tr(tc:A1 sdt(tc:B1))`.
fn outline(el: &Element) -> String {
    let part = |e: &Element| match e.local.as_str() {
        "tc" => format!("tc:{}", e.text()),
        "sdt" => format!("sdt({})", outline(e.child(ns::W, "sdtContent").unwrap())),
        "tr" => format!("tr({})", outline(e)),
        name => name.to_string(),
    };
    el.elements().filter(|e| !e.local.ends_with("Pr") && !e.is(ns::W, "tblGrid")).map(part).collect::<Vec<_>>().join(" ")
}

/// A document of one table with these rows, and an edit made to it, saved.
fn edited(rows: &str, edit: impl FnOnce(&mut Table)) -> Element {
    let xml = format!(
        r#"<w:document xmlns:w="{}" xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w:body><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid>{rows}</w:tbl></w:body></w:document>"#,
        ns::W
    );
    let mut pkg = Package::read(SAMPLE).unwrap();
    pkg.put_xml(
        "word/document.xml",
        &XmlDoc::new(parse_element(&xml).unwrap()),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    );
    let mut doc = office_core::read(&pkg.to_bytes().unwrap(), Some("a.docx")).unwrap();
    edit(table_mut(&mut doc));
    let bytes = office_core::write(&doc, Kind::Word).unwrap();
    assert!(!String::from_utf8_lossy(Package::read(&bytes).unwrap().part("word/document.xml").unwrap()).contains("writan"));
    saved_table(&bytes)
}

fn tc(text: &str) -> String {
    format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
}

fn sdt(inside: &str) -> String {
    format!("<w:sdt><w:sdtPr><w:showingPlcHdr/><w:dataBinding w:xpath=\"/a\"/></w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>")
}

fn bindings(el: &Element) -> usize {
    el.elements().map(bindings).sum::<usize>() + el.is(ns::W, "dataBinding") as usize
}

#[test]
fn cells_in_controls_stay_in_their_own_when_columns_change() {
    let row = format!("<w:tr>{}{}{}</w:tr>", tc("A"), sdt(&tc("B")), sdt(&(tc("C") + &tc("D"))));
    let t = edited(&row, |t| assert_eq!(t.rows[0].cells.len(), 4));
    assert_eq!((outline(&t).as_str(), bindings(&t)), ("tr(tc:A sdt(tc:B) sdt(tc:C tc:D))", 2));
    let remove = |i: usize| edited(&row, |t| drop(t.rows[0].cells.remove(i)));
    assert_eq!(outline(&remove(0)), "tr(sdt(tc:B) sdt(tc:C tc:D))");
    assert_eq!(outline(&remove(1)), "tr(tc:A sdt(tc:C tc:D))");
    assert_eq!(outline(&remove(2)), "tr(tc:A sdt(tc:B) sdt(tc:D))");
    let add = |i: usize| edited(&row, |t| t.rows[0].cells.insert(i, Cell::text("New")));
    assert_eq!(outline(&add(0)), "tr(tc:New tc:A sdt(tc:B) sdt(tc:C tc:D))");
    assert_eq!(outline(&add(2)), "tr(tc:A sdt(tc:B) tc:New sdt(tc:C tc:D))");
    assert_eq!(outline(&add(3)), "tr(tc:A sdt(tc:B) sdt(tc:C tc:New tc:D))");
    let swap = |a: usize, b: usize| outline(&edited(&row, |t| t.rows[0].cells.swap(a, b)));
    assert_eq!(swap(0, 1), "tr(sdt(tc:B) tc:A sdt(tc:C tc:D))");
    assert_eq!(swap(2, 3), "tr(tc:A sdt(tc:B) sdt(tc:D tc:C))");
    assert_eq!(outline(&edited(&row, |t| t.rows[0].cells.rotate_left(2))), "tr(sdt(tc:C tc:D) tc:A sdt(tc:B))");
    assert_eq!(outline(&add(4)), "tr(tc:A sdt(tc:B) sdt(tc:C tc:D) tc:New)");
}

#[test]
fn rows_in_controls_stay_in_their_own_when_rows_change() {
    let tr = |t: &str| format!("<w:tr>{}</w:tr>", tc(t));
    let item = |t: &str| format!("<w:sdt><w:sdtPr><w15:repeatingSectionItem/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>", tr(t));
    let rows = format!(
        "{}<w:sdt><w:sdtPr><w15:repeatingSection/></w:sdtPr><w:sdtContent>{}{}</w:sdtContent></w:sdt>{}",
        sdt(&tr("1")),
        item("2"),
        item("3"),
        tr("4")
    );
    let new = || Row { cells: vec![Cell::text("New")], ..Default::default() };
    let t = |edit: &dyn Fn(&mut Table)| outline(&edited(&rows, |t| edit(t)));
    assert_eq!(t(&|_| {}), "sdt(tr(tc:1)) sdt(sdt(tr(tc:2)) sdt(tr(tc:3))) tr(tc:4)");
    assert_eq!(t(&|t| t.rows.insert(0, new())), "tr(tc:New) sdt(tr(tc:1)) sdt(sdt(tr(tc:2)) sdt(tr(tc:3))) tr(tc:4)");
    assert_eq!(t(&|t| t.rows.insert(1, new())), "sdt(tr(tc:1)) tr(tc:New) sdt(sdt(tr(tc:2)) sdt(tr(tc:3))) tr(tc:4)");
    // A repeating section holds only its items, so the row joins the item above.
    assert_eq!(t(&|t| t.rows.insert(2, new())), "sdt(tr(tc:1)) sdt(sdt(tr(tc:2) tr(tc:New)) sdt(tr(tc:3))) tr(tc:4)");
    assert_eq!(t(&|t| drop(t.rows.remove(1))), "sdt(tr(tc:1)) sdt(sdt(tr(tc:3))) tr(tc:4)");
    assert_eq!(t(&|t| drop(t.rows.drain(0..3))), "tr(tc:4)");
    assert_eq!(t(&|t| t.rows.swap(0, 3)), "tr(tc:4) sdt(sdt(tr(tc:2)) sdt(tr(tc:3))) sdt(tr(tc:1))");
    assert_eq!(t(&|t| t.rows.swap(1, 2)), "sdt(tr(tc:1)) sdt(sdt(tr(tc:3)) sdt(tr(tc:2))) tr(tc:4)");
}

/// Word fills a control again from the data it's bound to when it opens the file.
#[test]
fn an_edited_control_lets_go_of_its_data() {
    let row = format!("<w:tr>{}{}</w:tr>", sdt(&tc("A")), sdt(&tc("B")));
    let t = edited(&row, |t| t.rows[0].cells[1].blocks = vec![Block::Paragraph(Paragraph::text("Typed"))]);
    assert_eq!(outline(&t), "tr(sdt(tc:A) sdt(tc:Typed))");
    let left = |i: usize| {
        t.descendant(ns::W, "tr").unwrap().children_named(ns::W, "sdt").nth(i).unwrap().child(ns::W, "sdtPr").unwrap().elements().count()
    };
    assert_eq!((left(0), left(1)), (2, 0));
}

/// A line break, tab or paragraph is an edit too.
#[test]
fn a_line_break_in_a_control_is_an_edit() {
    let row = format!("<w:tr>{}</w:tr>", sdt(&tc("A")));
    let left = |text: &str| bindings(&edited(&row, |t| t.rows[0].cells[0].blocks = vec![Block::Paragraph(Paragraph::text(text))]));
    assert_eq!((left("A"), left("A\n"), left("\tA")), (1, 0, 0));
    assert_eq!(bindings(&edited(&row, |t| t.rows[0].cells[0].blocks.push(Block::Paragraph(Paragraph::text(""))))), 0);
}

/// What the model doesn't read about a tracked change stays while nobody touches the cell.
#[test]
fn an_untouched_control_is_saved_as_it_was() {
    let ins = r#"<w:tc><w:p w:rsidR="1"><w:ins w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z" w15:x="keep"><w:r><w:t>one</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>two</w:t></w:r></w:ins></w:p></w:tc>"#;
    let row = format!("<w:tr>{}{}</w:tr>", tc("plain"), sdt(ins));
    let control = |t: &Element| t.descendant(ns::W, "sdt").unwrap().to_xml_string();
    let same = control(&edited(&row, |t| t.rows[0].cells[0].blocks = vec![Block::Paragraph(Paragraph::text("typed"))]));
    assert!(same.contains("keep") && same.matches("<w:ins ").count() == 1, "{same}");
    let bold = control(&edited(&row, |t| {
        let Block::Paragraph(p) = &mut t.rows[0].cells[1].blocks[0] else { panic!() };
        let office_core::model::Inline::Text(r) = &mut p.content[0] else { panic!() };
        r.props.bold = Some(true);
    }));
    assert_eq!(bold.matches("<w:b/>").count(), 2, "{bold}");
}
