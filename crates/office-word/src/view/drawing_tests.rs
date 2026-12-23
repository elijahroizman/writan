//! Floating drawings, from documents marked up as Word saves them.

use office_core::opc::{rels::kind, Package};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::*;
use crate::Words;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;

/// A document with this body and default header, on a 600 by 800 pixel page with 100 pixel
/// margins and the header 40 from the top. `rIdPic` is a picture in both.
pub(super) fn doc(body: &str, header: &str) -> Vec<u8> {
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
pub(super) fn anchored(attrs: &str, position: &str, (w, h): (i64, i64), graphic: &str) -> String {
    format!(
        r#"<w:p><w:r><w:drawing><wp:anchor simplePos="0" {attrs}>{position}<wp:extent cx="{}" cy="{}"/><wp:wrapNone/><a:graphic>{graphic}</a:graphic></wp:anchor></w:drawing></w:r></w:p>"#,
        w * 9525,
        h * 9525
    )
}

pub(super) const OVER: &str = r#"behindDoc="0""#;

pub(super) fn at(h: (&str, i64), v: (&str, i64)) -> String {
    format!(
        r#"<wp:positionH relativeFrom="{}"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="{}"><wp:posOffset>{}</wp:posOffset></wp:positionV>"#,
        h.0,
        h.1 * 9525,
        v.0,
        v.1 * 9525
    )
}

pub(super) const PICTURE: &str = r#"<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rIdPic"/></pic:blipFill></pic:pic></a:graphicData>"#;

/// The pictures on a page, in the order they're drawn: x, y, width and height.
pub(super) fn pictures(items: &[Item]) -> Vec<(f64, f64, f64, f64)> {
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

const SHAPE: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";

pub(super) fn shape(props: &str, text: &str, body: &str) -> String {
    format!(
        r#"<a:graphicData uri="{SHAPE}"><wps:wsp xmlns:wps="{SHAPE}"><wps:cNvSpPr txBox="1"/><wps:spPr>{props}</wps:spPr>{text}<wps:bodyPr {body}/></wps:wsp></a:graphicData>"#
    )
}

pub(super) fn boxed(text: &str) -> String {
    format!("<wps:txbx><w:txbxContent>{text}</w:txbxContent></wps:txbx>")
}

pub(super) fn para(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// The text on a page where it's drawn: x, baseline and the text, in the order it's drawn.
pub(super) fn drawn_text(items: &[Item], (dx, dy): (f64, f64)) -> Vec<(f64, f64, String)> {
    items
        .iter()
        .flat_map(|i| match i {
            Item::Text { x, y, text, .. } => vec![(dx + x, dy + y, text.clone())],
            Item::Group { x, y, items, .. } => drawn_text(items, (dx + x, dy + y)),
            _ => Vec::new(),
        })
        .collect()
}

pub(super) const BOX: &str = r#"<a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="FFFF00"/></a:solidFill><a:ln w="19050"><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></a:ln>"#;

#[test]
fn text_boxes_show_their_shape_and_text() {
    let mut host = FixedMeasurer::default();
    let graphic = shape(BOX, &boxed(&(para("In the box") + &para("Second"))), r#"lIns="95250" tIns="0" rIns="0" bIns="0""#);
    let body = anchored(OVER, &at(("column", 50), ("paragraph", 100)), (200, 80), &graphic) + &para("After");
    let bytes = doc(&body, "<w:p/>");
    let mut v = WordView::open(&bytes).unwrap();
    let items = v.paint(&mut host, 0).items;
    let Some(Item::Group { x, y, w, h, items: inside, .. }) = items.iter().find(|i| matches!(i, Item::Group { x, .. } if *x == 150.0))
    else {
        panic!("no box: {items:?}")
    };
    assert_eq!((*x, *y, *w, *h), (150.0, 200.0, 200.0, 80.0));
    assert!(
        matches!(&inside[0], Item::Path { fill: Some(f), stroke: Some(s), sw, .. } if f == "#ffff00" && s == "#0000ff" && *sw == 2.0),
        "{inside:?}"
    );
    let text = drawn_text(&items, (0.0, 0.0));
    let find = |t: &str| text.iter().find(|x| x.2 == t).unwrap_or_else(|| panic!("{t} isn't drawn: {text:?}"));
    // 10 pixels in, from the inside of a 2 pixel outline.
    assert_eq!(find("In the box").0, 161.0);
    assert!(find("Second").1 > find("In the box").1);
    // Without wrapping, the text goes on under it.
    assert!(find("After").1 < 200.0);

    // It's drawn, not read into the document: editing around it leaves it as it was.
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    v.insert_text("x");
    let saved = Package::read(&v.save().unwrap()).unwrap();
    let boxes = |pkg: &Package| {
        let xml = pkg.xml("word/document.xml").unwrap();
        xml.root.descendant(ns::WP, "anchor").cloned()
    };
    assert_eq!(boxes(&Package::read(&bytes).unwrap()), boxes(&saved));
}

#[test]
fn text_goes_below_a_wide_box_and_beside_a_narrow_one() {
    let mut host = FixedMeasurer::default();
    let square = |position: String, size: (i64, i64), rest: &str| {
        let graphic = shape(BOX, &boxed("<w:p/>"), "");
        anchored(OVER, &position, size, &graphic).replace("<wp:wrapNone/>", r#"<wp:wrapSquare wrapText="bothSides"/>"#) + rest
    };
    let words = "word ".repeat(60);
    let mut paint = |body: &str| {
        let mut v = WordView::open(&doc(body, "<w:p/>")).unwrap();
        let pages: Vec<_> = (0..2).map(|i| drawn_text(&v.paint(&mut host, i).items, (0.0, 0.0))).collect();
        pages
    };

    // As wide as the text: the next paragraph starts below it.
    let wide = paint(&square(at(("column", 0), ("paragraph", 30)), (400, 200), &para("After")));
    assert!(wide[0][0].1 > 330.0, "{wide:?}");

    // Over the left half: the lines it reaches start to its right, and the ones below at the left.
    let narrow = paint(&square(at(("column", 0), ("paragraph", 0)), (200, 60), &para(&words)));
    let (first, last) = (&narrow[0][0], narrow[0].last().unwrap());
    assert!(first.0 >= 300.0 && first.1 < 160.0, "{narrow:?}");
    assert_eq!(last.0, 100.0);

    // One that doesn't fit under its paragraph takes the paragraph to the next page.
    let lines = (0..15).map(|i| para(&i.to_string())).collect::<String>();
    let moved = paint(&(lines + &square(at(("column", 0), ("paragraph", 0)), (400, 400), &para("After"))));
    assert_eq!(moved[1].last().unwrap().2, "After");
    assert!(moved[1].last().unwrap().1 > 500.0, "{moved:?}");
}

#[test]
fn boxes_linked_to_another_go_on_with_its_text() {
    let mut host = FixedMeasurer::default();
    let text = boxed(&(0..8).map(|i| para(&format!("line {i}"))).collect::<String>()).replace("<wps:txbx>", r#"<wps:txbx id="7">"#);
    let first = shape(BOX, &text, r#"tIns="0" bIns="0""#);
    let second = shape(BOX, r#"<wps:linkedTxbx id="7" seq="1"/>"#, r#"tIns="0" bIns="0""#);
    let body = anchored(OVER, &at(("column", 0), ("paragraph", 100)), (150, 60), &first)
        + &anchored(OVER, &at(("column", 200), ("paragraph", 100)), (150, 400), &second);
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    let text = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0));
    let (left, right): (Vec<_>, Vec<_>) = text.iter().partition(|t| t.0 < 300.0);
    assert!(!left.is_empty() && !right.is_empty(), "{text:?}");
    let all: Vec<&str> = left.iter().chain(&right).map(|t| t.2.as_str()).collect();
    assert_eq!(all, (0..8).map(|i| format!("line {i}")).collect::<Vec<_>>(), "every line once");
}

#[test]
fn older_markup_draws_the_same_shapes_and_watermarks() {
    let mut host = FixedMeasurer::default();
    let vml = r##"xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office""##;
    let pict = |shape: &str| format!("<w:p><w:r><w:pict {vml}>{shape}</w:pict></w:r></w:p>");
    let watermark = r##"<v:shape type="#_x0000_t136" style="position:absolute;margin-left:0;margin-top:0;width:300pt;height:75pt;rotation:315;z-index:-1;mso-position-horizontal:center;mso-position-horizontal-relative:margin;mso-position-vertical:center;mso-position-vertical-relative:margin" fillcolor="silver" stroked="f"><v:fill opacity=".5"/><v:textpath style="font-family:&quot;Calibri&quot;;font-size:1pt" string="DRAFT"/></v:shape>"##;
    let text_box = r##"<v:shape type="#_x0000_t202" style="position:absolute;margin-left:75pt;margin-top:75pt;width:150pt;height:60pt" fillcolor="#ff0" strokecolor="blue"><v:textbox inset="0,0,0,0"><w:txbxContent><w:p><w:r><w:t>Old box</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape>"##;
    let mut v = WordView::open(&doc(&pict(text_box), &pict(watermark))).unwrap();
    let items = v.paint(&mut host, 0).items;
    let text = drawn_text(&items, (0.0, 0.0));
    let old = text.iter().find(|t| t.2 == "Old box").unwrap_or_else(|| panic!("{text:?}"));
    // The page's margin, 75 pt, and half of the outline.
    assert!((old.0 - 200.5).abs() < 0.01 && old.1 > 200.0, "{old:?}");
    let Some(Item::Group { items: header, .. }) = items.first() else { panic!("{items:?}") };
    let Item::Group { x, y, w, h, items: turned, .. } = &header[0] else { panic!("{header:?}") };
    assert_eq!((*x, *y, *w, *h), (100.0, 350.0, 400.0, 100.0), "in the middle of the margins");
    assert!(matches!(&turned[0], Item::Group { rot, .. } if *rot == 315.0), "{turned:?}");
    let style = v.new_styles().into_iter().find(|s| s.color.starts_with("rgba(192, 192, 192, 0.5")).expect("half-transparent silver");
    assert!(style.font.contains("Calibri"));
}

#[test]
fn deleting_text_next_to_an_anchor_keeps_the_drawing() {
    let drawing = anchored(OVER, &at(("column", 0), ("paragraph", 90)), (100, 50), &shape(BOX, &boxed(&para("Boxed")), ""));
    let body = drawing.replacen("<w:p>", "<w:p><w:r><w:t>ab</w:t></w:r>", 1);
    let end = body.rfind("</w:p>").unwrap();
    let body = format!("{}<w:r><w:t>cd</w:t></w:r>{}", &body[..end], &body[end..]);
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    let after = 2 + text::OBJECT.len_utf8() as u32;
    for (offset, back) in [(after, true), (2, false)] {
        v.set_selection(Selection::caret(Pos::new(Path::top(0), offset)));
        if back {
            v.backspace(false);
        } else {
            v.delete_forward(false);
        }
        let saved = Package::read(&v.save().unwrap()).unwrap();
        assert!(saved.xml("word/document.xml").unwrap().root.descendant(ns::WP, "anchor").is_some(), "back: {back}");
        // The letter past the drawing goes.
        let Body::Flow { blocks } = &v.doc.body else { panic!() };
        let left = pos::para(blocks, &Path::top(0)).map(|p| text::flat(p).text.replace(text::OBJECT, "")).unwrap();
        assert_eq!(left, if back { "acd" } else { "abd" });
        v.undo();
    }
}

#[test]
fn typing_around_a_float_lays_out_as_opening_the_document_does() {
    let mut host = FixedMeasurer::default();
    let float = anchored(OVER, &at(("column", 0), ("paragraph", 20)), (200, 300), &shape(BOX, "", ""))
        .replace("<wp:wrapNone/>", r#"<wp:wrapSquare wrapText="bothSides"/>"#);
    let words = "word ".repeat(40);
    let body = para("First") + &float + &(0..12).map(|_| para(&words)).collect::<String>();
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    v.paint(&mut host, 0);
    for (block, text) in [(3, "typed "), (0, "more words "), (9, "end "), (2, "x")] {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), 0)));
        v.insert_text(text);
        v.layout(&mut host);
        let mut fresh = WordView::open(&v.save().unwrap()).unwrap();
        fresh.layout(&mut host);
        assert_eq!(v.page_count(), fresh.page_count());
        for page in 0..v.page_count() {
            let (a, b) = (v.paint(&mut host, page).items, fresh.paint(&mut host, page).items);
            assert_eq!(drawn_text(&a, (0.0, 0.0)), drawn_text(&b, (0.0, 0.0)), "page {page} after typing in {block}");
        }
    }
}

#[test]
fn embedded_objects_show_their_saved_picture_on_the_text_line() {
    let mut host = FixedMeasurer::default();
    let object = r##"<w:r><w:rPr><w:position w:val="-12"/></w:rPr><w:object xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><v:shape type="#_x0000_t75" style="width:30pt;height:15pt"><v:imagedata r:id="rIdPic"/></v:shape><o:OLEObject Type="Embed" ProgID="Equation.3"/></w:object></w:r>"##;
    let body =
        format!(r#"<w:p><w:r><w:t xml:space="preserve">where </w:t></w:r>{object}<w:r><w:t xml:space="preserve"> is</w:t></w:r></w:p>"#);
    let bytes = doc(&body, "<w:p/>");
    let mut v = WordView::open(&bytes).unwrap();
    let items = v.paint(&mut host, 0).items;
    let text = drawn_text(&items, (0.0, 0.0));
    let (before, after) = (&text[0], text.last().unwrap());
    let [(x, y, w, h)] = pictures(&items)[..] else { panic!("{items:?}") };
    assert_eq!((w, h), (40.0, 20.0));
    assert!(x > before.0 && (after.0 - x - 40.0).abs() < 0.02, "{text:?} {x}");
    // 6 pt, 8 pixels, of it are below the baseline.
    assert!((y + h - before.1 - 8.0).abs() < 0.02, "{y} {text:?}");
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
    v.insert_text("x");
    let object = |bytes: &[u8]| Package::read(bytes).unwrap().xml("word/document.xml").unwrap().root.descendant(ns::W, "object").cloned();
    assert_eq!(object(&bytes), object(&v.save().unwrap()));
}

#[test]
fn groups_place_their_shapes_and_pictures_in_the_groups_units() {
    let mut host = FixedMeasurer::default();
    let xfrm = |x: i64, y: i64, w: i64, h: i64, more: &str| {
        format!(r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/>{more}</a:xfrm>"#)
    };
    let group = format!(
        r#"<a:graphicData><wpg:wgp xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wps="{SHAPE}"><wpg:grpSpPr>{}</wpg:grpSpPr><pic:pic><pic:blipFill><a:blip r:embed="rIdPic"/></pic:blipFill><pic:spPr>{}</pic:spPr></pic:pic><wps:wsp><wps:spPr>{}<a:prstGeom prst="rect"/></wps:spPr>{}<wps:bodyPr lIns="0"/></wps:wsp></wpg:wgp></a:graphicData>"#,
        xfrm(0, 0, 1, 1, r#"<a:chOff x="1000" y="500"/><a:chExt cx="2000" cy="1000"/>"#),
        xfrm(1000, 500, 500, 1000, ""),
        xfrm(2000, 500, 1000, 500, ""),
        boxed(&para("Label")),
    );
    let old = r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:group style="position:absolute;margin-left:0;margin-top:300pt;width:150pt;height:75pt" coordorigin="100,100" coordsize="200,100"><v:rect style="position:absolute;left:200;top:100;width:100;height:100"><v:textbox inset="0,0,0,0"><w:txbxContent><w:p><w:r><w:t>Old</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></v:group></w:pict></w:r></w:p>"##;
    let body = anchored(OVER, &at(("page", 100), ("page", 200)), (400, 200), &group) + old;
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    let items = v.paint(&mut host, 0).items;
    let Some(Item::Group { items: inside, .. }) = items.iter().find(|i| matches!(i, Item::Group { y, .. } if *y == 200.0)) else {
        panic!("{items:?}")
    };
    assert_eq!(pictures(inside), [(0.0, 0.0, 100.0, 200.0)], "a quarter of the group, not all of it");
    let text = drawn_text(&items, (0.0, 0.0));
    assert_eq!(text.iter().find(|t| t.2 == "Label").map(|t| t.0), Some(300.0), "{text:?}");
    let old = text.iter().find(|t| t.2 == "Old").unwrap_or_else(|| panic!("{text:?}"));
    // Half of 150 pt from the margin, and half the outline.
    assert_eq!(old.0, 200.5);

    // In the text too, where one with a picture isn't read as that picture.
    let inline = anchored("", "", (400, 200), &group).replace("wp:anchor", "wp:inline");
    let items = WordView::open(&doc(&inline, "<w:p/>")).unwrap().paint(&mut host, 0).items;
    assert_eq!(pictures(&items)[0].2, 100.0);
    assert!(drawn_text(&items, (0.0, 0.0)).iter().any(|t| t.2 == "Label"));
}

#[test]
fn charts_are_drawn_and_other_objects_leave_a_box() {
    let mut host = FixedMeasurer::default();
    const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
    let inline = |data: &str| {
        format!(
            r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="2857500" cy="1905000"/><a:graphic>{data}</a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        )
    };
    let body = inline(&format!(r#"<a:graphicData uri="{C}"><c:chart xmlns:c="{C}" r:id="rIdChart"/></a:graphicData>"#))
        + &inline(r#"<a:graphicData uri="urn:unknown"><x:thing xmlns:x="urn:unknown"/></a:graphicData>"#);
    let mut pkg = Package::read(&doc(&body, "<w:p/>")).unwrap();
    let main = pkg.main_part().unwrap();
    let chart = format!(
        r#"<c:chartSpace xmlns:c="{C}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:cat><c:strLit><c:ptCount val="1"/><c:pt idx="0"><c:v>Apples</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>3</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
    );
    pkg.put("word/charts/chart1.xml", chart.into_bytes(), "application/vnd.openxmlformats-officedocument.drawingml.chart+xml");
    let id = pkg.relate(&main, kind::CHART, "word/charts/chart1.xml").unwrap();
    let text = String::from_utf8(pkg.part(&main).unwrap().to_vec()).unwrap().replace("rIdChart", &id);
    pkg.replace(&main, text.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let items = v.paint(&mut host, 0).items;
    assert!(drawn_text(&items, (0.0, 0.0)).iter().any(|t| t.2 == "Apples"), "{items:?}");
    let boxes = items.iter().filter(|i| matches!(i, Item::Group { items, .. } if matches!(&items[..], [Item::Path { dash: "dash", .. }])));
    assert_eq!(boxes.count(), 1);

    // It's kept as drawn while the text is edited, and drawn again when the fonts change.
    // From the first label, since what's typed before the chart moves all of it.
    let labels = |items: &[Item]| {
        let mut text = drawn_text(items, (0.0, 0.0));
        text.retain(|t| t.2 != "Typed");
        let first = text[0].0;
        text.into_iter().map(|t| (display::r(t.0 - first), t.1, t.2)).collect::<Vec<_>>()
    };
    v.insert_text("Typed");
    let before = labels(&v.paint(&mut host, 0).items);
    let mut fresh = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    fresh.insert_text("Typed");
    assert_eq!(before, labels(&fresh.paint(&mut host, 0).items));
    let mut wide = FixedMeasurer { advance: 0.9, ..Default::default() };
    v.fonts_changed();
    let after = labels(&v.paint(&mut wide, 0).items);
    assert_eq!(before.len(), after.len());
    assert_ne!(before, after, "the labels were placed by the old font");
}

#[test]
fn text_keeps_clear_of_a_box_placed_from_its_line() {
    let mut host = FixedMeasurer::default();
    let graphic = shape(BOX, &boxed("<w:p/>"), "");
    let position = r#"<wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="line"><wp:posOffset>0</wp:posOffset></wp:positionV>"#;
    let float = anchored(OVER, position, (400, 60), &graphic).replace("<wp:wrapNone/>", r#"<wp:wrapTopAndBottom/>"#);
    // The anchor a few lines into a long paragraph.
    let run = &float[float.find("<w:r>").unwrap()..float.rfind("</w:p>").unwrap()];
    let words = "word ".repeat(40);
    for props in ["", r#"<w:pPr><w:spacing w:line="480" w:lineRule="auto"/></w:pPr>"#] {
        let body = format!("<w:p>{props}<w:r><w:t xml:space=\"preserve\">{words}</w:t></w:r>{run}<w:r><w:t>{words}</w:t></w:r></w:p>");
        let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
        let items = v.paint(&mut host, 0).items;
        let Some(Item::Group { y, h, .. }) = items.iter().find(|i| matches!(i, Item::Group { x, w, .. } if *x == 100.0 && *w == 400.0))
        else {
            panic!("no box: {items:?}")
        };
        let (top, bottom) = (*y, y + h);
        assert!(top > 130.0, "on the anchor's line, not the paragraph's first: {top}");
        let text = drawn_text(&items, (0.0, 0.0));
        let covered: Vec<_> = text.iter().filter(|t| t.1 > top && t.1 - 12.0 < bottom).collect();
        assert!(covered.is_empty(), "the box at {top}..{bottom} covers {covered:?}");
        assert!(text.iter().any(|t| t.1 > bottom), "the text goes on below it");
    }
}

#[test]
fn deleting_or_typing_over_an_anchor_keeps_the_drawing() {
    let drawing = anchored(OVER, &at(("column", 0), ("paragraph", 90)), (100, 50), &shape(BOX, &boxed(&para("Boxed")), ""));
    let body = drawing.replacen("<w:p>", "<w:p><w:r><w:t>ab</w:t></w:r>", 1);
    let end = body.rfind("</w:p>").unwrap();
    let body = format!("{}<w:r><w:t>cd</w:t></w:r>{}", &body[..end], &body[end..]) + &para("ef");
    let bytes = doc(&body, "<w:p/>");
    let mut v = WordView::open(&bytes).unwrap();
    let anchors = |v: &mut WordView| {
        let saved = Package::read(&v.save().unwrap()).unwrap();
        let xml = saved.xml("word/document.xml").unwrap();
        let mut found = Vec::new();
        fn walk<'a>(e: &'a office_core::xml::Element, out: &mut Vec<&'a office_core::xml::Element>) {
            if e.is(ns::WP, "anchor") {
                out.push(e);
            }
            e.elements().for_each(|c| walk(c, out));
        }
        walk(&xml.root, &mut found);
        found.into_iter().cloned().collect::<Vec<_>>()
    };
    let original = anchors(&mut v);
    assert_eq!(original.len(), 1);
    let text_of = |v: &WordView| match &v.doc.body {
        Body::Flow { blocks } => {
            blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(text::flat(p).text) } else { None }).collect::<Vec<_>>()
        }
        _ => Vec::new(),
    };
    let before = text_of(&v);
    let object = text::OBJECT.len_utf8() as u32;
    let ranges = [
        // Within its paragraph, over the anchor.
        (Pos::new(Path::top(0), 1), Pos::new(Path::top(0), 3 + object)),
        // From it into the next paragraph.
        (Pos::new(Path::top(0), 1), Pos::new(Path::top(1), 1)),
        // All of it.
        (Pos::new(Path::top(0), 0), Pos::new(Path::top(1), 2)),
    ];
    for (from, to) in ranges {
        for how in ["delete", "type", "cut"] {
            v.set_selection(Selection { anchor: from.clone(), focus: to.clone() });
            match how {
                "delete" => v.delete_forward(false),
                "type" => v.insert_text("X"),
                _ => drop(v.cut()),
            }
            assert_eq!(anchors(&mut v), original, "{how} {from:?}..{to:?}");
            let now = text_of(&v);
            assert!(now.iter().all(|t| !t.contains('b') || from.offset == 0), "{how}: the text went: {now:?}");
            v.undo();
            assert_eq!(text_of(&v), before, "undo after {how}");
        }
    }

    // A copy leaves it out, so pasting what was cut doesn't have it twice.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 4 + object) });
    let (text, json) = v.cut();
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 1)));
    v.paste(&text, Some(&json));
    assert_eq!(anchors(&mut v), original);

    // Reopened, it's drawn.
    let mut host = FixedMeasurer::default();
    let mut fresh = WordView::open(&v.save().unwrap()).unwrap();
    assert!(drawn_text(&fresh.paint(&mut host, 0).items, (0.0, 0.0)).iter().any(|t| t.2 == "Boxed"));
}

#[test]
fn boxes_stay_when_tracked_or_mixed_with_what_is_deleted() {
    let drawing = anchored(OVER, &at(("column", 0), ("paragraph", 90)), (100, 50), &shape(BOX, &boxed(&para("Boxed")), ""));
    let run = &drawing[drawing.find("<w:r>").unwrap()..drawing.rfind("</w:p>").unwrap()];
    let mixed = run.replacen("<w:r>", "<w:r><w:t>beside</w:t>", 1);
    let mine = format!(r#"<w:ins w:id="7" w:author="Me">{run}<w:r><w:t>new</w:t></w:r></w:ins>"#);
    let control = format!("<w:sdt><w:sdtContent><w:p>{run}</w:p></w:sdtContent></w:sdt>");
    let body = |inner: &str| format!("<w:p><w:r><w:t>ab</w:t></w:r>{inner}<w:r><w:t>cd</w:t></w:r></w:p>");
    let link = format!(r#"<w:hyperlink w:anchor="x">{run}</w:hyperlink>"#);
    let cases = [body(run), body(&mixed), para("ab") + &control + &para("cd"), body(&mine), body(&link)];
    for (case, body) in cases.iter().enumerate() {
        for track in [false, true] {
            let mut v = WordView::open(&doc(body, "<w:p/>")).unwrap();
            v.set_author("Me");
            v.set_tracking(track);
            v.select_all();
            v.delete_forward(false);
            let saved = Package::read(&v.save().unwrap()).unwrap();
            let xml = String::from_utf8(saved.part("word/document.xml").unwrap().to_vec()).unwrap();
            assert_eq!(xml.matches("<wp:anchor").count(), 1, "case {case}, tracking {track}: {xml}");
            assert!(track || !xml.contains("beside"), "the text beside it goes: {xml}");
            v.resolve_revisions(true);
            let saved = Package::read(&v.save().unwrap()).unwrap();
            let xml = String::from_utf8(saved.part("word/document.xml").unwrap().to_vec()).unwrap();
            assert_eq!(xml.matches("<wp:anchor").count(), 1, "case {case}, tracking {track}, accepted: {xml}");
            assert!(!xml.contains("beside"), "{xml}");
            v.undo();
            // Copying takes the box along; cutting leaves it where it is.
            v.select_all();
            let has = |json: String| json.contains("anchor");
            assert!(case > 2 || (has(v.copy().1) && !has(v.cut().1)));
        }
    }
}

#[test]
fn a_box_placed_from_its_paragraph_stays_above_the_text_it_moved() {
    let mut host = FixedMeasurer::default();
    // Anchored at the end of a paragraph of a few lines, at the top of the page.
    let float = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (400, 100), &shape(BOX, "", "")));
    let words = "word ".repeat(40);
    let body = float.replacen("<w:p>", &format!("<w:p><w:r><w:t xml:space=\"preserve\">{words}</w:t></w:r>"), 1);
    let items = WordView::open(&doc(&body, "<w:p/>")).unwrap().paint(&mut host, 0).items;
    assert!(items.iter().any(|i| matches!(i, Item::Group { x, y, .. } if (*x, *y) == (100.0, 100.0))), "{items:?}");
    assert!(drawn_text(&items, (0.0, 0.0)).iter().all(|t| t.1 > 200.0), "{items:?}");
}

/// One that text goes around, in place of one it doesn't.
pub(super) fn square(drawing: String) -> String {
    drawing.replace("<wp:wrapNone/>", r#"<wp:wrapSquare wrapText="bothSides"/>"#)
}

#[test]
fn undoing_a_float_puts_back_the_table_it_moved() {
    let mut host = FixedMeasurer::default();
    let float = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (300, 200), &shape(BOX, "", "")));
    let table =
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let mut from = WordView::open(&doc(&float, "<w:p/>")).unwrap();
    from.select_all();
    let (text, json) = from.copy();
    let mut v = WordView::open(&doc(&format!("<w:p/>{table}<w:p/>"), "<w:p/>")).unwrap();
    let mut cell = |v: &mut WordView| {
        let text = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0));
        text.into_iter().find(|t| t.2 == "cell").unwrap().1
    };
    let before = cell(&mut v);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.paste(&text, Some(&json));
    assert!(cell(&mut v) > before + 100.0, "the table goes below the float");
    v.undo();
    assert_eq!(cell(&mut v), before);
}

#[test]
fn what_follows_on_the_page_starts_below_a_float() {
    let mut host = FixedMeasurer::default();
    // Anchored on the first of three short paragraphs, and much taller than they are.
    let float = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (150, 300), &shape(BOX, "", "")));
    let end = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="9000" w:h="12000"/><w:pgMar w:top="1500" w:right="1500" w:bottom="1500" w:left="1500" w:header="600" w:footer="600"/></w:sectPr></w:pPr></w:p>"#;
    let body = float + &para("a") + &para("b") + end + &para("next section");
    let bytes = doc(&body, "<w:p/>");
    let mut pkg = Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let last = xml.rfind("<w:pgSz").unwrap();
    pkg.replace("word/document.xml", format!(r#"{}<w:type w:val="continuous"/>{}"#, &xml[..last], &xml[last..]).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let text = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0));
    let next = text.iter().find(|t| t.2 == "next section").unwrap_or_else(|| panic!("{text:?}"));
    assert!(next.1 > 400.0, "{text:?}");
}

#[test]
fn a_box_as_tall_as_the_page_doesnt_hide_its_paragraphs_text() {
    let mut host = FixedMeasurer::default();
    let float = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (400, 595), &shape(BOX, "", "")));
    let own = float.replacen("</w:p>", "<w:r><w:t>Own text</w:t></w:r></w:p>", 1);
    // Further down, its own paragraph's line fits above it, and the next one goes to the top of
    // the next page without the space it moved down past.
    let lower = float.replace("<wp:posOffset>0</wp:posOffset></wp:positionV>", "<wp:posOffset>190500</wp:posOffset></wp:positionV>");
    let lower = lower.replace(&format!(r#"cy="{}""#, 595 * 9525), &format!(r#"cy="{}""#, 575 * 9525));
    for (body, last) in [(own + &para("After"), "Own text"), (lower + &para("After"), "After")] {
        let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
        v.layout(&mut host);
        assert_eq!(v.page_count(), 2);
        assert!(matches!(&v.paint(&mut host, 0).items[..], [.., Item::Group { x, .. }] if *x == 100.0), "the box is on the first page");
        let text = drawn_text(&v.paint(&mut host, 1).items, (0.0, 0.0));
        assert!(text.iter().any(|x| x.2 == last && x.1 < 120.0), "{last}: {text:?}");
    }
}

#[test]
fn damaged_positions_dont_hang_or_move_text() {
    let mut host = FixedMeasurer::default();
    for offset in ["NaN", "inf", "1e300", "-1e300", "9007199254740993000"] {
        for from in ["paragraph", "line"] {
            let position = format!(r#"<wp:positionV relativeFrom="{from}"><wp:posOffset>{offset}</wp:posOffset></wp:positionV>"#);
            let float = square(anchored(OVER, &position, (400, 60), &shape(BOX, "", "")));
            let mut v = WordView::open(&doc(&(float + &para("After")), "<w:p/>")).unwrap();
            let text = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0));
            assert!(text.iter().any(|t| t.2 == "After" && t.1 < 160.0), "{offset}: {text:?}");
        }
    }
}

#[test]
fn a_repeated_header_row_repeats_its_floating_picture() {
    let mut host = FixedMeasurer::default();
    let logo = anchored(OVER, &at(("column", 0), ("paragraph", 0)), (30, 20), PICTURE);
    let row = |pr: &str, content: &str| format!("<w:tr>{pr}<w:tc>{content}</w:tc></w:tr>");
    let rows: String = (0..60).map(|i| row("", &para(&i.to_string()))).collect();
    let head = row("<w:trPr><w:tblHeader/></w:trPr>", &(logo + &para("Head")));
    let body = format!(r#"<w:tbl><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid>{head}{rows}</w:tbl><w:p/>"#);
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    let first = pictures(&v.paint(&mut host, 0).items);
    assert_eq!(first.len(), 1);
    assert_eq!(pictures(&v.paint(&mut host, 1).items), first);
}

/// A table placed at the left of the text, 100 by about 60 pixels.
const FLOATING_TABLE: &str = r#"<w:tbl><w:tblPr><w:tblpPr w:horzAnchor="text" w:vertAnchor="text" w:tblpX="1" w:tblpY="1"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="0"/><w:right w:w="0"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="1500"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="900"/></w:trPr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;

/// Every line of `text` on a page: its left and right.
fn spans(items: &[Item], word: &str) -> Vec<(f64, f64, f64)> {
    items
        .iter()
        .filter_map(|i| if let Item::Text { x, y, w, text, .. } = i { text.contains(word).then_some((*y, *x, x + w)) } else { None })
        .collect()
}

#[test]
fn text_goes_between_a_floating_table_and_a_box() {
    let mut host = FixedMeasurer::default();
    // The table at 100 to 200, the box at 400 to 500.
    let float = square(anchored(OVER, &at(("column", 300), ("paragraph", 0)), (100, 60), &shape(BOX, "", "")));
    let words = "word ".repeat(60);
    let body = format!("{FLOATING_TABLE}{}", float.replacen("<w:p>", &format!("<w:p><w:r><w:t>{words}</w:t></w:r>"), 1));
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    let items = v.paint(&mut host, 0).items;
    let lines = spans(&items, "word");
    let beside: Vec<_> = lines.iter().filter(|l| l.0 < 155.0).collect();
    assert!(beside.len() >= 3 && beside.iter().all(|l| l.1 >= 200.0 && l.2 <= 403.0), "{lines:?}");
    assert!(lines.iter().any(|l| l.1 == 100.0 && l.2 > 450.0), "under both it's as wide as the page: {lines:?}");

    // Typing lays it out as opening it does, and the box is still there.
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    v.insert_text("word ");
    let typed = v.paint(&mut host, 0).items;
    let mut fresh = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(drawn_text(&typed, (0.0, 0.0)), drawn_text(&fresh.paint(&mut host, 0).items, (0.0, 0.0)));
}

#[test]
fn a_drop_cap_and_its_text_go_beside_a_box() {
    let mut host = FixedMeasurer::default();
    let float = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (120, 100), &shape(BOX, "", "")));
    let cap = r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/></w:pPr><w:r><w:rPr><w:sz w:val="80"/></w:rPr><w:t>D</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&doc(&(float + cap + &para(&"word ".repeat(60))), "<w:p/>")).unwrap();
    let items = v.paint(&mut host, 0).items;
    let letter = spans(&items, "D")[0];
    let lines = spans(&items, "word");
    assert!(letter.1 >= 220.0, "{letter:?}");
    assert!(lines[0].1 >= letter.2 - 0.01, "the text starts after the letter: {letter:?} {lines:?}");
    assert_eq!(lines.last().unwrap().1, 100.0);
}

#[test]
fn boxes_in_columns_are_placed_from_their_own_column() {
    let mut host = FixedMeasurer::default();
    let float = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (80, 60), &shape(BOX, "", "")));
    let words = "word ".repeat(30);
    let two = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="9000" w:h="12000"/><w:pgMar w:top="1500" w:right="1500" w:bottom="1500" w:left="1500" w:header="600" w:footer="600"/><w:cols w:num="2" w:space="300"/></w:sectPr></w:pPr></w:p>"#;
    let second = float.replacen("<w:p>", &format!(r#"<w:p><w:r><w:br w:type="column"/></w:r><w:r><w:t>{words}</w:t></w:r>"#), 1);
    let mut v = WordView::open(&doc(&(para(&words) + &second + two), "<w:p/>")).unwrap();
    let items = v.paint(&mut host, 0).items;
    // Columns 190 pixels wide, the second at 310.
    let boxes: Vec<f64> =
        items.iter().filter_map(|i| if let Item::Group { x, w, .. } = i { (*w == 80.0).then_some(*x) } else { None }).collect();
    assert_eq!(boxes, [310.0], "drawn once, in its own column");
    let right: Vec<_> = spans(&items, "word").into_iter().filter(|l| l.1 >= 300.0).collect();
    assert!(right.iter().filter(|l| l.0 < 155.0).all(|l| l.1 >= 390.0), "beside the box: {right:?}");
    assert!(right.iter().any(|l| l.1 == 310.0), "and under it: {right:?}");
}

#[test]
fn a_box_in_a_header_names_the_pages_heading() {
    let mut host = FixedMeasurer::default();
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let field = format!(
        "<w:p>{}<w:r><w:instrText> STYLEREF Normal </w:instrText></w:r>{}<w:r><w:t>old</w:t></w:r>{}</w:p>",
        mark("begin"),
        mark("separate"),
        mark("end")
    );
    let header = anchored(OVER, &at(("column", 0), ("paragraph", 0)), (200, 40), &shape(BOX, &boxed(&field), ""));
    let heading = |t: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Normal"/><w:pageBreakBefore/></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#);
    let mut v = WordView::open(&doc(&(heading("One") + &heading("Two")), &header)).unwrap();
    v.layout(&mut host);
    let named: Vec<bool> = [("One", 0), ("Two", 1)]
        .map(|(t, page)| {
            let items = v.paint(&mut host, page).items;
            let Some(Item::Group { items, .. }) = items.first() else { return false };
            drawn_text(items, (0.0, 0.0)).iter().any(|x| x.2 == t)
        })
        .to_vec();
    assert_eq!(named, [true, true], "{:?}", drawn_text(&v.paint(&mut host, 1).items, (0.0, 0.0)));
}

#[test]
fn a_box_after_a_page_break_in_its_paragraph_is_on_the_next_page() {
    let mut host = FixedMeasurer::default();
    let float = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (400, 100), &shape(BOX, "", "")));
    let body = float.replacen("<w:p>", r#"<w:p><w:r><w:t>before</w:t><w:br w:type="page"/></w:r>"#, 1).replacen(
        "</w:p>",
        "<w:r><w:t>after</w:t></w:r></w:p>",
        1,
    );
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    let boxes = |items: &[Item]| {
        items.iter().filter_map(|i| if let Item::Group { y, h, .. } = i { (*h == 100.0).then_some(*y) } else { None }).collect::<Vec<_>>()
    };
    let first = v.paint(&mut host, 0).items;
    let second = v.paint(&mut host, 1).items;
    assert_eq!((boxes(&first), boxes(&second)), (vec![], vec![100.0]));
    assert!(spans(&first, "before")[0].0 < 120.0 && spans(&second, "after")[0].0 > 200.0);
}

#[test]
fn a_box_isnt_in_the_way_of_text_after_a_page_or_column_break() {
    let mut host = FixedMeasurer::default();
    // One beside its paragraph, and one further down than it reaches.
    let floats = [0, 100].map(|y| square(anchored(OVER, &at(("column", 0), ("paragraph", y)), (80, 100), &shape(BOX, "", ""))));
    let words = "word ".repeat(40);
    let two = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="9000" w:h="12000"/><w:pgMar w:top="1500" w:right="1500" w:bottom="1500" w:left="1500" w:header="600" w:footer="600"/><w:cols w:num="2" w:space="300"/></w:sectPr></w:pPr></w:p>"#;
    for (kind, end, left) in [("page", "", 100.0), ("column", two, 310.0)] {
        let page = if kind == "page" { 1 } else { 0 };
        let br = format!(r#"<w:r><w:br w:type="{kind}"/></w:r>"#);
        let alone = format!("<w:p>{br}</w:p>{}", para(&words));
        let before_text = format!("<w:p>{br}<w:r><w:t>{words}</w:t></w:r></w:p>{}", para(&words));
        let after_text = format!("<w:p><w:r><w:t>x</w:t></w:r>{br}</w:p>{}", para(&words));
        for (next, float) in [&alone, &before_text, &after_text].into_iter().flat_map(|n| floats.iter().map(move |f| (n, f))) {
            let mut lines = |first: &str| {
                let mut v = WordView::open(&doc(&(first.to_string() + next + end), "<w:p/>")).unwrap();
                v.layout(&mut host);
                spans(&v.paint(&mut host, page).items, "word")
            };
            let beside = lines(float);
            assert!(beside.iter().all(|l| l.1 == left), "{kind}: {beside:?}");
            assert_eq!(beside, lines("<w:p/>"), "{kind}");
        }
        // Anchored in the paragraph the break is in: before it, and after it with a bit of room above.
        let own = format!("<w:r><w:t>{words}</w:t></w:r></w:p>");
        for float in &floats {
            let body = float.replacen("</w:p>", &(br.clone() + &own), 1) + end;
            let lines = spans(&WordView::open(&doc(&body, "<w:p/>")).unwrap().paint(&mut host, page).items, "word");
            assert!(!lines.is_empty() && lines.iter().all(|l| l.1 == left), "{kind}, before: {lines:?}");
        }
        let after = floats[0].replacen("<w:p>", &format!("<w:p>{br}"), 1).replacen("</w:p>", &own, 1);
        let after = after.replace("simplePos", r#"distT="45720" distB="45720" simplePos"#) + end;
        let lines = spans(&WordView::open(&doc(&after, "<w:p/>")).unwrap().paint(&mut host, page).items, "word");
        assert!(lines[0].0 < 120.0 && lines[0].1 >= left + 80.0, "{kind}, after: {lines:?}");
    }
}

#[test]
fn a_box_doesnt_count_as_a_line_for_widows_and_orphans() {
    let mut host = FixedMeasurer::default();
    let float = anchored(OVER, &at(("column", 0), ("paragraph", 0)), (400, 100), &shape(BOX, "", ""))
        .replace("<wp:wrapNone/>", "<wp:wrapTopAndBottom/>");
    let own = float.replacen("<w:p>", "<w:p><w:pPr><w:widowControl/></w:pPr>", 1);
    let own = own.replacen("</w:p>", &format!("<w:r><w:t>{}</w:t></w:r></w:p>", "word ".repeat(55)), 1);
    let mut split = Vec::new();
    for above in 14..24 {
        let mut v = WordView::open(&doc(&(para("line").repeat(above) + &own), "<w:p/>")).unwrap();
        v.layout(&mut host);
        let pages: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
        let lines: Vec<usize> = pages.iter().map(|p| spans(p, "word").len()).collect();
        let boxes: Vec<bool> = pages.iter().map(|p| p.iter().any(|i| matches!(i, Item::Group { h, .. } if *h == 100.0))).collect();
        let total: usize = lines.iter().sum();
        assert!(total >= 4 && lines.iter().all(|n| *n == 0 || (*n >= 2 && total - n != 1)), "{above}: {lines:?}");
        let first = lines.iter().position(|n| *n > 0);
        assert_eq!(boxes.iter().position(|b| *b), first, "{above}: the box is with its paragraph's first lines");
        split.push(lines.iter().filter(|n| **n > 0).count());
    }
    assert!(split.contains(&1) && split.contains(&2), "{split:?}");
}

#[test]
fn boxes_in_columns_of_two_widths_go_where_there_is_room() {
    let mut host = FixedMeasurer::default();
    // Columns 240 and 140 pixels wide, the second at 360, and 600 pixels tall.
    let sect = |cols: &str| {
        format!(
            r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="9000" w:h="12000"/><w:pgMar w:top="1500" w:right="1500" w:bottom="1500" w:left="1500" w:header="600" w:footer="600"/>{cols}</w:sectPr></w:pPr></w:p>"#
        )
    };
    let cols = sect(r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="3600" w:space="300"/><w:col w:w="2100"/></w:cols>"#);
    let float = |w: i64, h: i64| square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (w, h), &shape(BOX, "", "")));
    let with = |float: String, text: &str| float.replacen("</w:p>", &format!("<w:r><w:t>{text}</w:t></w:r></w:p>"), 1);
    let boxes = |items: &[Item], height: f64| -> Vec<(f64, f64)> {
        items.iter().filter_map(|i| if let Item::Group { x, y, h, .. } = i { (*h == height).then_some((*x, *y)) } else { None }).collect()
    };
    // Text beside a box low in the first column goes on in the second, across all of that.
    let body = para("above").repeat(17) + &with(float(100, 80), &"word ".repeat(60)) + &cols;
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    let items = v.paint(&mut host, 0).items;
    assert!(v.floating, "known from the start, for when an edit takes the box away");
    assert_eq!(boxes(&items, 80.0).len(), 1);
    let (left, right): (Vec<_>, Vec<_>) = spans(&items, "word").into_iter().partition(|l| l.1 < 350.0);
    assert!(!left.is_empty() && !right.is_empty(), "{left:?} {right:?}");
    assert!(right.iter().all(|l| l.1 == 360.0), "{right:?}");
    // One too tall for what's left of the first column goes to the second with its paragraph.
    let body = para("above").repeat(17) + &with(float(140, 300), "word word") + &para("after") + &cols;
    let items = WordView::open(&doc(&body, "<w:p/>")).unwrap().paint(&mut host, 0).items;
    assert_eq!(boxes(&items, 300.0), [(360.0, 100.0)]);
    let (word, after) = (spans(&items, "word")[0], spans(&items, "after")[0]);
    assert!(word.1 == 360.0 && word.0 > 400.0 && after.0 > word.0, "{word:?} {after:?}");
}

#[test]
fn boxes_placed_low_on_the_page_go_where_the_file_says() {
    let mut host = FixedMeasurer::default();
    // Pages 800 pixels tall, with margins of 100. Word lets a box go past the paper's edge.
    for (from, down) in [("page", 760), ("margin", 660), ("bottomMargin", 60)] {
        let float = anchored(OVER, &at(("page", 100), (from, down)), (200, 80), &shape(BOX, &boxed(&para("low")), ""));
        for float in [square(float.clone()), float] {
            let mut v = WordView::open(&doc(&(para("above").repeat(30) + &float + &para("after").repeat(30)), "<w:p/>")).unwrap();
            v.layout(&mut host);
            let pages: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
            let boxes: Vec<_> = pages
                .iter()
                .flatten()
                .filter_map(|i| if let Item::Group { x, y, h, .. } = i { (*h == 80.0).then_some((*x, *y)) } else { None })
                .collect();
            assert_eq!(boxes, [(100.0, 760.0)], "{from}");
            for word in ["above", "after"] {
                let lines: Vec<_> = pages.iter().flat_map(|p| spans(p, word)).collect();
                assert!(lines.len() == 30 && lines.iter().all(|l| l.0 <= 700.0), "{from}: {lines:?}");
            }
        }
    }
}

#[test]
fn a_floating_table_after_a_break_and_a_box_stays_on_its_page() {
    let mut host = FixedMeasurer::default();
    // The box is after the page break in its paragraph, and lower than that paragraph's text. The
    // table that sits in the text doesn't fit under the one that floats.
    let float = anchored(OVER, &at(("column", 50), ("paragraph", 100)), (40, 300), &shape(BOX, "", ""));
    let float = square(float).replacen("<w:p>", r#"<w:p><w:r><w:t>first</w:t></w:r><w:r><w:br w:type="page"/></w:r>"#, 1);
    let table = |pr: &str, text: &str, rows: usize| {
        let row = format!(r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{text}</w:tc></w:tr>"#);
        format!(r#"<w:tbl><w:tblPr>{pr}</w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{}</w:tbl>"#, row.repeat(rows))
    };
    let floating = table(r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="text" w:tblpX="2000" w:tblpY="9000"/>"#, &para("floats"), 20);
    let body = float + &floating + &table("", &para("sits").repeat(6), 1) + &para("after");
    let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
    v.layout(&mut host);
    let pages: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
    let lines: Vec<_> = pages.iter().flat_map(|p| spans(p, "floats")).collect();
    assert!(lines.len() == 20 && lines.iter().all(|l| l.0 <= 700.0), "{lines:?}");
}

#[test]
fn a_box_after_a_break_stays_below_the_top_of_its_page() {
    let mut host = FixedMeasurer::default();
    let tall = |items: &[Item], height: f64| -> Vec<f64> {
        items.iter().filter_map(|i| if let Item::Group { y, h, .. } = i { (*h == height).then_some(*y) } else { None }).collect()
    };
    let float = |from: &str, down: i64, h: i64, before: &str| {
        let float = anchored(OVER, &at(("column", 50), (from, down)), (450, h), &shape(BOX, "", ""));
        square(float).replacen("<w:p>", &format!("<w:p>{before}"), 1)
    };
    let mut pages = |body: &str| -> Vec<Vec<Item>> {
        let mut v = WordView::open(&doc(body, "<w:p/>")).unwrap();
        v.layout(&mut host);
        (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect()
    };
    // It reaches up a little from its line. The line before the break doesn't move for it.
    let brk = r#"<w:r><w:t>first</w:t></w:r><w:r><w:br w:type="column"/></w:r>"#;
    let p = pages(&(float("line", -4, 80, brk) + &para("after")));
    assert!(spans(&p[0], "first")[0].0 < 120.0 && tall(&p[0], 80.0).is_empty());
    assert_eq!(tall(&p[1], 80.0), [96.0]);
    // Nor is it cut off when the line it's placed from, or the one before, starts a page.
    let words = format!("<w:r><w:t>{}</w:t></w:r>", "some words of text here ".repeat(8));
    for above in 24..=38 {
        let p = pages(&(para("above").repeat(above / 2) + &float("line", -12, 180, &words) + &para("after")));
        let tops: Vec<f64> = p.iter().flat_map(|i| tall(i, 180.0)).collect();
        assert!(tops.len() == 1 && tops[0] >= 87.0, "{above}: {tops:?}");
    }
    // After a page break that ends its paragraph, it's placed from the paragraph's top, and so is the
    // room it takes.
    let brk = r#"<w:r><w:t>second</w:t></w:r><w:r><w:br w:type="page"/></w:r>"#;
    let p = pages(&(float("paragraph", 55, 214, "") + &float("paragraph", 138, 252, brk) + &para("after")));
    assert_eq!((tall(&p[0], 252.0).len(), spans(&p[1], "after").len()), (1, 1));
}

#[test]
fn text_goes_on_the_sides_the_file_says() {
    let mut host = FixedMeasurer::default();
    // In the middle of the text, which goes from 100 to 500, a little to the left.
    let float = |side: &str| {
        let float = anchored(OVER, &at(("column", 130), ("paragraph", 0)), (100, 60), &shape(BOX, "", ""));
        let float = square(float).replace("bothSides", side);
        float.replacen("</w:p>", &format!("<w:r><w:t>{}</w:t></w:r></w:p>", "word ".repeat(60)), 1)
    };
    for (side, left, right) in [("bothSides", true, true), ("left", true, false), ("right", false, true), ("largest", false, true)] {
        let items = WordView::open(&doc(&float(side), "<w:p/>")).unwrap().paint(&mut host, 0).items;
        let (beside, under): (Vec<_>, Vec<_>) = spans(&items, "word").into_iter().partition(|l| l.0 < 160.0);
        assert!(beside.iter().all(|l| l.2 <= 233.0 || l.1 >= 330.0), "{side}: {beside:?}");
        let (at_left, at_right) = (beside.iter().filter(|l| l.1 == 100.0).count(), beside.iter().filter(|l| l.1 == 330.0).count());
        assert_eq!((at_left > 2, at_right > 2), (left, right), "{side}: {beside:?}");
        assert!(under.iter().any(|l| l.1 == 100.0 && l.2 > 480.0), "{side}");
        if side == "bothSides" {
            assert_eq!((at_left, beside[0].0), (at_right, beside[1].0), "a line goes on past the box: {beside:?}");
        }
    }
}

#[test]
fn text_follows_the_outline_of_a_shape() {
    let mut host = FixedMeasurer::default();
    // A diamond 200 wide and 200 tall at the left of the text, with 10 to spare beside it.
    let wrapped = |wrap: &str| {
        let float = anchored(
            r#"distL="95250" distR="95250" distT="952500""#,
            &at(("column", 0), ("paragraph", 0)),
            (200, 200),
            &shape(BOX, "", ""),
        );
        let float = float.replace("<wp:wrapNone/>", wrap);
        float.replacen("</w:p>", &format!("<w:r><w:t>{}</w:t></w:r></w:p>", "word ".repeat(120)), 1)
    };
    let polygon = |points: &[(i32, i32)]| {
        let points: String = points.iter().map(|(x, y)| format!(r#"<wp:lineTo x="{x}" y="{y}"/>"#)).collect();
        format!("<wp:wrapPolygon>{points}</wp:wrapPolygon>")
    };
    let diamond = polygon(&[(10800, 0), (21600, 10800), (10800, 21600), (0, 10800)]);
    let tight = wrapped(&format!(r#"<wp:wrapTight wrapText="bothSides">{diamond}</wp:wrapTight>"#));
    let lines = spans(&WordView::open(&doc(&tight, "<w:p/>")).unwrap().paint(&mut host, 0).items, "word");
    let from: Vec<f64> = lines.iter().take_while(|l| l.0 < 300.0).map(|l| l.1).collect();
    let widest = from.iter().copied().fold(0.0, f64::max);
    assert!((from[0] - 210.0).abs() < 25.0 && (widest - 310.0).abs() < 1.0, "{from:?}");
    let turn = from.iter().position(|x| *x == widest).unwrap();
    assert!(from[..turn].is_sorted() && from[turn..].is_sorted_by(|a, b| a >= b), "out to the corner and back: {from:?}");

    // An arch 400 wide: text goes under it only for a wrap that goes through.
    let arch = polygon(&[(0, 0), (21600, 0), (21600, 21600), (16200, 21600), (16200, 5400), (5400, 5400), (5400, 21600), (0, 21600)]);
    for (wrap, inside) in [("wrapTight", false), ("wrapThrough", true)] {
        let body = wrapped(&format!("<wp:{wrap}>{arch}</wp:{wrap}>")).replace(r#"cx="1905000""#, r#"cx="3810000""#);
        let lines = spans(&WordView::open(&doc(&body, "<w:p/>")).unwrap().paint(&mut host, 0).items, "word");
        assert_eq!(lines[0].0 < 300.0, inside, "{wrap}: {lines:?}");
        let under: Vec<_> = lines.iter().take_while(|l| l.0 < 300.0).collect();
        assert!(under.iter().all(|l| l.0 > 150.0 && l.1 >= 210.0 && l.2 <= 393.0), "{under:?}");
    }

    // The same in older markup.
    let old = r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml" xmlns:w10="urn:schemas-microsoft-com:office:word"><v:rect style="position:absolute;margin-left:0;margin-top:0;width:150pt;height:150pt;mso-wrap-distance-right:7.5pt" wrapcoords="10800 0 21600 10800 10800 21600 0 10800"><w10:wrap type="tight"/></v:rect></w:pict></w:r></w:p>"##;
    let old = old.replacen("</w:p>", &format!("<w:r><w:t>{}</w:t></w:r></w:p>", "word ".repeat(120)), 1);
    assert_eq!(spans(&WordView::open(&doc(&old, "<w:p/>")).unwrap().paint(&mut host, 0).items, "word"), {
        spans(&WordView::open(&doc(&tight, "<w:p/>")).unwrap().paint(&mut host, 0).items, "word")
    });
}

#[test]
fn a_drawing_placed_on_the_page_is_known_from_the_paper() {
    let mut host = FixedMeasurer::default();
    let aligned = |h: (&str, &str), v: (&str, &str)| {
        format!(
            r#"<wp:positionH relativeFrom="{}"><wp:align>{}</wp:align></wp:positionH><wp:positionV relativeFrom="{}"><wp:align>{}</wp:align></wp:positionV>"#,
            h.0, h.1, v.0, v.1
        )
    };
    // Word 2010's share of the page, beside a place for older versions.
    let share = r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice><wp:positionH relativeFrom="page"><wp14:pctPosHOffset xmlns:wp14="urn:wp14">50000</wp14:pctPosHOffset></wp:positionH></mc:Choice><mc:Fallback><wp:positionH relativeFrom="page"><wp:posOffset>0</wp:posOffset></wp:positionH></mc:Fallback></mc:AlternateContent><wp:positionV relativeFrom="topMargin"><wp:posOffset>95250</wp:posOffset></wp:positionV>"#;
    for (position, x, y, moves) in [
        (at(("page", 30), ("page", 500)), 30.0, 500.0, 0.0),
        (at(("column", 30), ("margin", 20)), 130.0, 120.0, 50.0),
        (aligned(("margin", "right"), ("margin", "bottom")), 420.0, 640.0, 0.0),
        (aligned(("page", "center"), ("bottomMargin", "top")), 260.0, 700.0, 0.0),
        (share.to_string(), 300.0, 10.0, 0.0),
    ] {
        let float = square(anchored(r#"distL="95250""#, &position, (80, 60), &shape(BOX, "", "")));
        let mut v = WordView::open(&doc(&(para("Above") + &float), "<w:p/>")).unwrap();
        let items = v.paint(&mut host, 0).items;
        assert!(items.iter().any(|i| matches!(i, Item::Group { x: a, y: b, .. } if (*a, *b) == (x, y))), "{position}: {items:?}");
        let BlockBox::Para(p) = &v.sections[0].flow.blocks[1] else { panic!() };
        let want = [(x - 10.0, x + 80.0, y, y + 60.0)];
        let sides = |f: &[office_engine::para::Float]| f.iter().map(|f| (f.left, f.right, f.top, f.bottom)).collect::<Vec<_>>();
        assert_eq!((sides(&p.spec.on_paper), p.spec.drawings.len()), (want.to_vec(), 0), "{position}");
        // The same once the page is known, and there from its own margins.
        let own = pos::para(v.blocks(StoryId::Body), &p.path).unwrap();
        let mut paper = drawings::Paper {
            odd: true,
            size: (600.0, 800.0),
            margins: (100.0, 100.0, 400.0, 600.0),
            column: (100.0, 400.0),
            text: (100.0, 100.0),
        };
        assert_eq!(sides(&drawings::on_paper(own, false, &paper).into_iter().map(|f| f.0).collect::<Vec<_>>()), want, "{position}");
        (paper.margins.1, paper.margins.3) = (150.0, 550.0);
        assert_eq!(drawings::on_paper(own, false, &paper)[0].0.top, y + moves, "{position}");
    }
}

#[test]
fn a_box_after_a_page_break_in_a_cell_is_with_the_text_after_it() {
    let mut host = FixedMeasurer::default();
    let float = anchored(OVER, &at(("column", 0), ("paragraph", 0)), (150, 40), &shape(BOX, "", ""));
    for float in [square(float.clone()), float] {
        let around = float.contains("wrapSquare");
        let content = float.replacen("<w:p>", r#"<w:p><w:r><w:t>before</w:t><w:br w:type="page"/></w:r>"#, 1);
        let content = content.replacen("</w:p>", "<w:r><w:t>after</w:t></w:r></w:p>", 1);
        let body = format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/></w:tcPr>{content}</w:tc></w:tr></w:tbl><w:p/>"#
        );
        let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
        v.layout(&mut host);
        let pages: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
        let find =
            |word: &str| pages.iter().enumerate().flat_map(|(i, p)| spans(p, word).into_iter().map(move |l| (i, l.0))).collect::<Vec<_>>();
        let boxes: Vec<(usize, f64)> = pages
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                p.iter().filter_map(move |x| if let Item::Group { y, h, .. } = x { (*h == 40.0).then_some((i, *y)) } else { None })
            })
            .collect();
        let (before, after) = (find("before")[0], find("after")[0]);
        assert_eq!(boxes.len(), 1);
        // Below the first line, at the top of the second, which is beside it when text goes around.
        assert!(boxes[0] > before && boxes[0] < after, "{around}: {before:?} {boxes:?} {after:?}");
    }
}

/// The code that draws these loads on demand (`on_demand`). The app loads it before the first
/// layout of a document that `needed` picks out, so that has to know of every one that's drawn,
/// and the text around them has to be in the same place without it.
#[test]
fn what_loads_on_demand_is_known_of_on_opening_and_moves_no_text() {
    let mut host = FixedMeasurer::default();
    let boxed_shape = shape(BOX, &boxed("<w:p><w:r><w:t>Boxed</w:t></w:r></w:p>"), "");
    let over = |graphic: &str| anchored(OVER, &at(("column", 10), ("paragraph", 5)), (120, 60), graphic);
    let bordered = PICTURE.replace(
        "</pic:pic>",
        r#"<pic:spPr><a:prstGeom prst="rect"/><a:ln w="9525"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></pic:spPr></pic:pic>"#,
    );
    let chart = r#"<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="none"/></a:graphicData>"#;
    let vml = r##"<w:p><w:r><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" style="width:90pt;height:30pt" fillcolor="#ff0000"/></w:pict></w:r></w:p>"##;
    let math =
        r#"<w:p><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath></w:p>"#;
    let after = "<w:p><w:r><w:t>After</w:t></w:r></w:p>";
    let cell = |inside: &str| format!(r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{inside}</w:tc></w:tr></w:tbl>"#);
    let cases = [
        ("text", after.to_string(), String::new(), false),
        ("a floating picture", over(PICTURE), String::new(), false),
        ("a picture with a border", over(&bordered), String::new(), true),
        ("a box", over(&boxed_shape), String::new(), true),
        ("a box in the text", over(&boxed_shape).replace("wp:anchor", "wp:inline"), String::new(), true),
        ("a box in a header", String::new(), over(&boxed_shape), true),
        ("a box in a cell", cell(&over(&boxed_shape)), String::new(), true),
        ("a chart", over(chart), String::new(), true),
        ("an old drawing", vml.to_string(), String::new(), true),
        ("an equation", math.to_string(), String::new(), true),
        ("an equation in a cell", cell(math), String::new(), true),
    ];
    for (name, body, header, needs) in cases {
        let bytes = doc(&(body + after), &format!("{header}<w:p/>"));
        let mut v = WordView::open(&bytes).unwrap();
        assert_eq!(on_demand::needed(&v.doc), needs, "{name}");
        let text = |v: &mut WordView, host: &mut FixedMeasurer| {
            let mut text = drawn_text(&v.paint(host, 0).items, (0.0, 0.0));
            text.retain(|t| t.2 == "After");
            text
        };
        on_demand::set_here(false);
        let early = text(&mut v, &mut host);
        assert_eq!(early.len(), 1 + (name == "text") as usize, "{name}");
        assert!(needs || !on_demand::wanted(), "{name} asks for code it isn't known to need");
        // One that can't be drawn at all, like this chart, asks too: only its code can tell.
        assert!(!needs || on_demand::wanted(), "{name} never asks");
        let saved = v.save().unwrap();
        on_demand::arrived();
        v.fonts_changed();
        // An equation shows as text meanwhile, so its line can grow.
        if !name.starts_with("an equation") {
            assert_eq!(text(&mut v, &mut host), early, "{name}");
        }
        assert_eq!(v.save().unwrap(), saved, "{name}");
    }
}

/// Someone sharing the document may not have the code for equations yet: replacing one has to do
/// the same for them.
#[test]
fn replacing_an_equation_does_not_wait_for_its_code() {
    const M: &str = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
    let bytes = doc(&format!("<w:p><m:oMath {M}><m:r><m:t>x</m:t></m:r></m:oMath></w:p>"), "<w:p/>");
    let replaced = |here: bool| {
        let mut v = WordView::open(&bytes).unwrap();
        on_demand::set_here(here);
        let end = office_engine::text::len(pos::para(v.blocks(StoryId::Body), &Path::top(0)).unwrap());
        v.sel = Selection { anchor: Pos { path: Path::top(0), offset: 0 }, focus: Pos { path: Path::top(0), offset: end } };
        assert_eq!(v.selected_math(), Some((Path::top(0), 0)));
        assert_eq!(v.selected_math_raw().is_some(), here);
        assert!(v.update_selected_math("writan:latex:{}", &format!("<m:oMath {M}><m:r><m:t>y</m:t></m:r></m:oMath>")));
        v.save().unwrap()
    };
    assert_eq!(replaced(false), replaced(true));
}

#[test]
fn a_header_drawing_uses_its_own_sections_margins() {
    let mut host = FixedMeasurer::default();
    // 30 from the paper's left, 100 wide, with text on its right.
    let float = square(anchored(OVER, &at(("page", 30), ("paragraph", 0)), (100, 60), &shape(BOX, "", "")));
    let header = float.replacen("</w:p>", &format!("<w:r><w:t>{}</w:t></w:r></w:p>", "word ".repeat(80)), 1);
    // The first section's text starts at 20 and the second's at 100, both 400 wide.
    let first = r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="HEADER"/><w:pgSz w:w="9000" w:h="12000"/><w:pgMar w:top="1500" w:right="2700" w:bottom="1500" w:left="300" w:header="600" w:footer="600"/></w:sectPr></w:pPr></w:p>"#;
    let bytes = doc(&format!("{first}{}", para("second")), &header);
    let mut pkg = Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let id = pkg.rels("word/document.xml").unwrap().first("header").unwrap().id.clone();
    pkg.replace("word/document.xml", xml.replace("HEADER", &id).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    for (page, left) in [(0, 20.0), (1, 100.0)] {
        let Some(Item::Group { items, .. }) = v.paint(&mut host, page).items.into_iter().next() else { panic!() };
        let lines = spans(&items, "word");
        let beside: Vec<_> = lines.iter().filter(|l| l.0 < 95.0).collect();
        assert!(!beside.is_empty() && beside.iter().all(|l| l.1 == 130.0), "page {page}: {lines:?}");
        assert_eq!(lines.last().unwrap().1, left, "page {page}");
    }
}

/// The end of a section with these columns, whose next one starts as `next` says.
fn section_end(cols: &str, start: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:sectPr><w:type w:val="{start}"/><w:pgSz w:w="9000" w:h="12000"/><w:pgMar w:top="1500" w:right="1500" w:bottom="1500" w:left="1500" w:header="600" w:footer="600"/>{cols}</w:sectPr></w:pPr></w:p>"#
    )
}

#[test]
fn a_figure_with_text_above_and_below_leaves_the_other_column_alone() {
    let mut host = FixedMeasurer::default();
    // Columns 180 wide, at 100 and 320.
    let cols = section_end(r#"<w:cols w:num="2" w:space="600"/>"#, "nextPage");
    let figure = |x: &str| {
        anchored(OVER, &at((x, if x == "page" { 330 } else { 10 }), ("paragraph", 40)), (150, 90), &shape(BOX, "", ""))
            .replace("<wp:wrapNone/>", "<wp:wrapTopAndBottom/>")
            .replacen("</w:p>", "<w:r><w:t>right</w:t></w:r></w:p>", 1)
    };
    let broken = r#"<w:p><w:r><w:t>left</w:t><w:br w:type="column"/></w:r></w:p>"#;
    for (x, own) in [("column", true), ("page", true), ("page", false)] {
        // Anchored in its own column, or in the other one.
        let (left, right) = if own { (para("left"), figure(x)) } else { (figure(x).replace("right", "left"), para("right")) };
        let body = left + &para("left").repeat(12) + broken + &right + &para("right").repeat(12) + &cols + &para("next");
        let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
        let items = v.paint(&mut host, 0).items;
        let left: Vec<f64> = spans(&items, "left").windows(2).map(|l| l[1].0 - l[0].0).collect();
        assert!(left.len() == 13 && left.iter().all(|d| (d - left[0]).abs() < 0.1), "{x}, {own}: {left:?}");
        let Some(Item::Group { y, h, .. }) = items.iter().find(|i| matches!(i, Item::Group { .. })) else { panic!("{items:?}") };
        let right = spans(&items, "right");
        assert!(right.len() == 13 && right.iter().any(|l| l.0 > y + h), "{x}, {own}: {right:?}");
        assert!(right.iter().all(|l| l.0 < y + 1.0 || l.0 > y + h + 10.0), "{x}, {own}: {y} {right:?}");
    }
}

#[test]
fn text_goes_around_a_box_of_another_section_on_its_page() {
    let mut host = FixedMeasurer::default();
    let float = square(anchored(OVER, &at(("page", 100), ("page", 180)), (100, 120), &shape(BOX, "", "")));
    let words = |w: &str| para(&format!("{w} ").repeat(90));
    let end = section_end("", "continuous");
    let sections = |first: String, second: String| {
        // (What the document ends with starts on a page of its own.)
        format!("{first}{}{second}{end}{}", section_end("", "nextPage"), para("last"))
    };
    for (what, body) in
        [("after", sections(words("one"), float.clone() + &words("two"))), ("before", sections(float + &words("one"), words("two")))]
    {
        let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
        let items = v.paint(&mut host, 0).items;
        for word in ["one", "two"] {
            let lines = spans(&items, word);
            let beside: Vec<_> = lines.iter().filter(|l| l.0 > 182.0 && l.0 < 310.0).collect();
            assert!(!beside.is_empty() && beside.iter().all(|l| l.1 >= 200.0), "{what}, {word}: {lines:?}");
        }
        // Typing in either comes out as opening does.
        v.set_selection(Selection::caret(pos::Pos::new(Path::top(0), 0)));
        v.insert_text(&"one more ".repeat(12));
        let typed = v.paint(&mut host, 0).items;
        v.layout_full(&mut host);
        assert!(typed == v.paint(&mut host, 0).items, "{what}");
    }
}

/// From an appeal form of the UK Planning Inspectorate, which has an empty box to write in down a page.
#[test]
fn an_empty_paragraph_stays_with_its_box_down_the_page() {
    let mut host = FixedMeasurer::default();
    // The text is 600 tall, and the paragraph doesn't fit below its box.
    let float = square(anchored(OVER, &at(("page", 60), ("paragraph", 0)), (480, 595), &shape(BOX, "", "")));
    let break_before = float.replacen("<w:p>", "<w:p><w:pPr><w:pageBreakBefore/></w:pPr>", 1);
    let cols = |n: u32| section_end(&format!(r#"<w:cols w:num="{n}"/>"#), "nextPage");
    for (columns, pages) in [(1, 4), (2, 4)] {
        let body = para("before") + &break_before + &para("after") + &cols(columns) + &para("last");
        let mut v = WordView::open(&doc(&body, "<w:p/>")).unwrap();
        v.layout(&mut host);
        assert_eq!(v.page_count(), pages, "{columns}");
        let boxes = |v: &mut WordView, host: &mut FixedMeasurer, p: usize| {
            v.paint(host, p).items.iter().filter(|i| matches!(i, Item::Group { h, .. } if *h == 595.0)).count()
        };
        assert_eq!((0..pages).map(|p| boxes(&mut v, &mut host, p)).collect::<Vec<_>>(), [0, 1, 0, 0], "{columns}");
    }
}

/// Shapes here are filled by the code that fills a slide's.
#[test]
fn a_shape_can_be_filled_with_a_gradient_or_a_picture() {
    let drawn = |fill: &str| {
        let graphic = shape(&format!(r#"<a:prstGeom prst="ellipse"/>{fill}"#), "", "");
        let mut v = WordView::open(&doc(&anchored(OVER, "", (200, 100), &graphic), "<w:p/>")).unwrap();
        serde_json::to_string(&v.paint(&mut FixedMeasurer::default(), 0).items).unwrap()
    };
    let colors = r#"<a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs>"#;
    let gradient = drawn(&format!(r#"<a:gradFill><a:gsLst>{colors}</a:gsLst><a:lin ang="0"/></a:gradFill>"#));
    assert!(gradient.contains("linear-gradient("), "{gradient}");
    let picture = drawn(r#"<a:blipFill><a:blip r:embed="rIdPic"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"#);
    assert!(picture.contains("word/media/p.png"), "{picture}");
}
