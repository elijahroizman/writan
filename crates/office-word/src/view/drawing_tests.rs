//! Floating drawings, from documents marked up as Word saves them.

use office_core::opc::{rels::kind, Package};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::*;
use crate::Words;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;

/// A document with this body and default header, on a 600 by 800 pixel page with 100 pixel
/// margins and the header 40 from the top. `rIdPic` is a picture in both.
fn doc(body: &str, header: &str) -> Vec<u8> {
    let mut blank = Document::new(office_core::Kind::Word);
    blank.body = Body::Flow { blocks: Vec::new() };
    let bytes = Compiler::new().with_layer(Words).write(&blank, office_core::Kind::Word).unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    let main = pkg.main_part().unwrap();
    pkg.put("word/media/p.png", vec![1, 2, 3], "image/png");
    let header_type = "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
    pkg.put("word/header1.xml", format!("<w:hdr {NS}>{header}</w:hdr>").into_bytes(), header_type);
    let relate = |pkg: &mut Package, from: &str, xml: &str| {
        let id = pkg.relate(from, kind::IMAGE, "word/media/p.png").unwrap();
        let text = String::from_utf8(pkg.part(from).unwrap().to_vec()).unwrap();
        pkg.replace(from, if xml.is_empty() { text } else { xml.to_string() }.replace("rIdPic", &id).into_bytes()).unwrap();
    };
    relate(&mut pkg, "word/header1.xml", "");
    let id = pkg.relate(&main, crate::stories::HEADER, "word/header1.xml").unwrap();
    let sect = format!(
        r#"<w:sectPr><w:headerReference w:type="default" r:id="{id}"/><w:pgSz w:w="9000" w:h="12000"/><w:pgMar w:top="1500" w:right="1500" w:bottom="1500" w:left="1500" w:header="600" w:footer="600"/></w:sectPr>"#
    );
    relate(&mut pkg, &main, &format!("<w:document {NS}><w:body>{body}{sect}</w:body></w:document>"));
    pkg.to_bytes().unwrap()
}

/// A paragraph with a drawing anchored in it, `size` pixels big.
fn anchored(attrs: &str, position: &str, (w, h): (i64, i64), graphic: &str) -> String {
    format!(
        r#"<w:p><w:r><w:drawing><wp:anchor simplePos="0" {attrs}>{position}<wp:extent cx="{}" cy="{}"/><wp:wrapNone/><a:graphic>{graphic}</a:graphic></wp:anchor></w:drawing></w:r></w:p>"#,
        w * 9525,
        h * 9525
    )
}

const OVER: &str = r#"behindDoc="0""#;

fn at(h: (&str, i64), v: (&str, i64)) -> String {
    format!(
        r#"<wp:positionH relativeFrom="{}"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="{}"><wp:posOffset>{}</wp:posOffset></wp:positionV>"#,
        h.0,
        h.1 * 9525,
        v.0,
        v.1 * 9525
    )
}

const PICTURE: &str = r#"<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rIdPic"/></pic:blipFill></pic:pic></a:graphicData>"#;

/// The pictures on a page, in the order they're drawn: x, y, width and height.
fn pictures(items: &[Item]) -> Vec<(f64, f64, f64, f64)> {
    items
        .iter()
        .flat_map(|i| match i {
            Item::Image { x, y, w, h, .. } => vec![(*x, *y, *w, *h)],
            Item::Group { items, .. } => pictures(items),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn pictures_float_in_headers_and_cells_where_word_puts_them() {
    let mut host = FixedMeasurer::default();
    let header = anchored(r#"behindDoc="1""#, &at(("page", 0), ("page", 0)), (600, 800), PICTURE)
        + &anchored(OVER, &at(("column", 30), ("paragraph", 5)), (50, 20), PICTURE);
    let right = r#"<wp:positionH relativeFrom="margin"><wp:align>right</wp:align></wp:positionH><wp:positionV relativeFrom="bottomMargin"><wp:align>top</wp:align></wp:positionV>"#;
    let cell = |content: String| format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{content}</w:tc>"#);
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblCellMar><w:left w:w="0"/><w:right w:w="0"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>"#,
        cell("<w:p/>".into()),
        cell(anchored(OVER, &at(("column", 10), ("paragraph", 0)), (40, 40), PICTURE)),
    );
    let bytes = doc(&(anchored(OVER, right, (60, 30), PICTURE) + &table + "<w:p/>"), &header);
    let mut v = WordView::open(&bytes).unwrap();
    let items = v.paint(&mut host, 0).items;
    let drawn = pictures(&items);
    assert_eq!(drawn.len(), 4, "{drawn:?}");
    assert_eq!(drawn[0], (0.0, 0.0, 600.0, 800.0), "a cover behind the header, from the page's corner");
    assert_eq!((drawn[1].0, drawn[1].2), (130.0, 50.0), "in the header, from its column");
    assert!(drawn[1].1 > 45.0 && drawn[1].1 < 100.0, "{drawn:?}");
    assert_eq!(drawn[2], (440.0, 700.0, 60.0, 30.0), "against the margins");
    assert_eq!(drawn[3].0, 310.0, "in the second cell, 10 from its left");

    // Typing beside the anchors and deleting the text again leaves their markup alone.
    let before = Package::read(&bytes).unwrap();
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.insert_text("ab");
    v.backspace(false);
    v.backspace(false);
    let saved = Package::read(&v.save().unwrap()).unwrap();
    let drawings = |pkg: &Package, part: &str| {
        let text = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        text.split("<w:drawing>").skip(1).map(|d| d.split("</w:drawing>").next().unwrap().to_string()).collect::<Vec<_>>()
    };
    for part in ["word/document.xml", "word/header1.xml"] {
        assert_eq!(drawings(&before, part), drawings(&saved, part), "{part}");
    }
}
