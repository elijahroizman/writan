use office_core::drawing::{Color, Rgb};
use office_core::{
    model::*,
    opc::{content_types::types, rels::kind, Package},
    xml::{ns, Element},
};

fn word(xml: &str) -> Document {
    let mut pkg = Package::new();
    pkg.put("word/document.xml", xml.as_bytes().to_vec(), types::DOCX_MAIN);
    pkg.relate("", kind::OFFICE_DOCUMENT, "word/document.xml").unwrap();
    office_core::read(&pkg.to_bytes().unwrap(), Some("test.docx")).unwrap()
}

#[test]
fn merging_runs_must_keep_unmodeled_formatting() {
    let src = format!(
        r#"<w:document xmlns:w="{}"><w:body><w:p><w:r><w:rPr><w:spacing w:val="0"/></w:rPr><w:t>a</w:t></w:r><w:r><w:rPr><w:spacing w:val="40"/></w:rPr><w:t>b</w:t></w:r></w:p></w:body></w:document>"#,
        ns::W
    );
    let mut doc = word(&src);
    let Body::Flow { blocks } = &mut doc.body else { unreachable!() };
    let Block::Paragraph(p) = &mut blocks[0] else { unreachable!() };
    p.merge_runs();
    let pkg = Package::read(&office_core::write(&doc, Kind::Word).unwrap()).unwrap();
    let out = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(out.contains(r#"w:val="40""#));
}

#[test]
fn font_size_saturates_in_hostile_docx() {
    let src = format!(
        r#"<w:document xmlns:w="{}"><w:body><w:p><w:r><w:rPr><w:sz w:val="4294967295"/></w:rPr><w:t>a</w:t></w:r></w:p></w:body></w:document>"#,
        ns::W
    );
    let _ = word(&src);
}
