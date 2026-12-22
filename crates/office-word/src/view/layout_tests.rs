//! Layout as Word does it, from markup: wide and floating tables, drop caps, turned text in
//! cells, page borders, line numbers, and footnotes on pages that are short of room.

use office_core::model::{Block, Body, Document, Paragraph};
use office_core::{Compiler, Kind};
use office_engine::flow::BlockBox;
use office_engine::measure::FixedMeasurer;

use super::*;
use crate::Words;

/// A Word file whose body is `body` (Word markup), ending with `sect` as its last section's
/// properties when given.
fn markup(body: &str, sect: Option<&str>) -> Vec<u8> {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: vec![Block::Paragraph(Paragraph::text(""))] };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<w:body>").unwrap() + "<w:body>".len(), xml.find("</w:body>").unwrap());
    let old = &xml[from..to];
    let sect = sect.map(str::to_string).unwrap_or_else(|| old[old.find("<w:sectPr").unwrap()..].to_string());
    pkg.replace("word/document.xml", format!("{}{body}{sect}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

fn para(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// A table of one row, its cells `widths` twips wide, with `tbl_pr` in its properties.
fn table(tbl_pr: &str, widths: &[u32], cell: &str) -> String {
    let grid: String = widths.iter().map(|w| format!(r#"<w:gridCol w:w="{w}"/>"#)).collect();
    let cells: String = widths.iter().map(|w| format!(r#"<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/></w:tcPr>{cell}</w:tc>"#)).collect();
    format!(r#"<w:tbl><w:tblPr>{tbl_pr}</w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl>"#)
}

/// Letter paper with one-inch margins: 624 px of text across.
const LETTER: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

fn laid_out(bytes: &[u8]) -> (WordView, FixedMeasurer) {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(bytes).unwrap();
    v.layout(&mut host);
    (v, host)
}

fn body_table(v: &WordView, block: usize) -> &office_engine::flow::TableBox {
    match &v.sections[0].flow.blocks[block] {
        BlockBox::Table(t) => t,
        other => panic!("not a table: {other:?}"),
    }
}

#[test]
fn a_table_wider_than_the_text_sticks_out_as_in_word() {
    // 7200 + 3600 twips = 720 px, against 624 px of text.
    let nested = table("", &[6000, 6000], &para("inside"));
    let body = [
        table(r#"<w:tblW w:w="10800" w:type="dxa"/><w:tblInd w:w="-300" w:type="dxa"/>"#, &[7200, 3600], &para("wide")),
        para("between"),
        table(r#"<w:tblW w:w="2500" w:type="pct"/>"#, &[9000], &para("half")),
        para("between"),
        table("", &[4000], &nested),
        para("after"),
    ]
    .concat();
    let (v, _) = laid_out(&markup(&body, Some(LETTER)));
    let wide = body_table(&v, 0);
    assert!((wide.width - 720.0).abs() < 0.5, "keeps its columns: {}", wide.width);
    assert!((wide.x + 20.0).abs() < 0.5, "and its indent into the margin: {}", wide.x);
    let half = body_table(&v, 2);
    assert!((half.width - 312.0).abs() < 0.5, "a share of the text's width is that share: {}", half.width);
    let outer = body_table(&v, 4);
    let BlockBox::Table(inner) = &outer.cells[0].content.blocks[0] else { panic!() };
    assert!(inner.width <= outer.cells[0].width, "a table in a cell still fits it: {} in {}", inner.width, outer.cells[0].width);
}
