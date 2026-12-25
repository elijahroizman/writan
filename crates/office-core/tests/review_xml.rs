use office_core::{
    model::*,
    opc::{content_types::types, rels::kind, Package},
    xml::{self, ns, Element},
};

fn word(xml: &str) -> Document {
    let mut pkg = Package::new();
    pkg.put("word/document.xml", xml.as_bytes().to_vec(), types::DOCX_MAIN);
    pkg.relate("", kind::OFFICE_DOCUMENT, "word/document.xml").unwrap();
    office_core::read(&pkg.to_bytes().unwrap(), Some("test.docx")).unwrap()
}

#[test]
fn detached_raw_xml_keeps_prefixes_used_in_attribute_values() {
    let src = format!(
        r#"<w:document xmlns:w="{}" xmlns:mc="{}" xmlns:w14="urn:w14"><w:body><mc:AlternateContent><mc:Choice Requires="w14"><w:p/></mc:Choice><mc:Fallback><w:p/></mc:Fallback></mc:AlternateContent></w:body></w:document>"#,
        ns::W,
        ns::MC
    );
    let root = xml::parse_element(&src).unwrap();
    let raw = root.descendant(ns::MC, "AlternateContent").unwrap();
    let serialized = raw.to_xml_string();
    assert!(serialized.contains("xmlns:w14="));
}

#[test]
fn streaming_sheet_data_selection_uses_namespace() {
    let src = format!(
        r#"<worksheet xmlns="{}" xmlns:e="urn:extension" xmlns:mc="{}" mc:Ignorable="e"><e:sheetData/><sheetData><row r="1"><c r="A1"><v>42</v></c></row></sheetData></worksheet>"#,
        ns::X,
        ns::MC
    );
    let mut pkg = Package::read(&office_core::write(&Document::new(Kind::Sheets), Kind::Sheets).unwrap()).unwrap();
    pkg.put("xl/worksheets/sheet1.xml", src.as_bytes().to_vec(), types::XLSX_SHEET);
    let doc = office_core::read(&pkg.to_bytes().unwrap(), Some("test.xlsx")).unwrap();
    assert_eq!(doc.sheet_value(CellRef::new(0, 0)), Some(&Value::Number(42.0)));
}

#[test]
fn strict_docx_edit_keeps_strict_run_namespaces() {
    let strict = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let mut doc = word(&format!(r#"<w:document xmlns:w="{strict}"><w:body><w:p><w:r><w:t>old</w:t></w:r></w:p></w:body></w:document>"#));
    if let Body::Flow { blocks } = &mut doc.body {
        if let Block::Paragraph(p) = &mut blocks[0] {
            p.runs_mut().next().unwrap().text = "new".into();
        }
    }
    let pkg = Package::read(&office_core::write(&doc, Kind::Word).unwrap()).unwrap();
    let xml = pkg.xml("word/document.xml").unwrap();
    assert_eq!(xml.root.descendant(ns::W, "r").unwrap().ns.as_deref(), Some(strict));
}

#[test]
fn attributes_cannot_rebind_each_other() {
    let mut root = xml::parse_element(r#"<root xmlns:r="urn:first"><child/></root>"#).unwrap();
    let child = root.child_mut("", "child").unwrap();
    child.set_attr("urn:first", "one", "1");
    child.attrs[0].prefix = Some("r".into());
    child.set_attr(ns::R, "id", "rId1");
    let back = xml::parse_element(&root.to_xml_string()).unwrap();
    let child = back.child("", "child").unwrap();
    assert_eq!(child.attr_ns("urn:first", "one"), Some("1"));
    assert_eq!(child.attr_ns(ns::R, "id"), Some("rId1"));
}
