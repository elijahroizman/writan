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

/// Every line of `text` on a page: its left and right.
fn spans(items: &[Item], word: &str) -> Vec<(f64, f64, f64)> {
    items
        .iter()
        .filter_map(|i| if let Item::Text { x, y, w, text, .. } = i { text.contains(word).then_some((*y, *x, x + w)) } else { None })
        .collect()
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
    let dashed_bordered = PICTURE.replace(
        "</pic:pic>",
        r#"<pic:spPr><a:prstGeom prst="rect"/><a:ln w="9525"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:prstDash val="dash"/></a:ln></pic:spPr></pic:pic>"#,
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
        ("a picture with a plain border", over(&bordered), String::new(), false),
        ("a picture with a dashed border", over(&dashed_bordered), String::new(), true),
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

#[test]
fn plain_solid_bordered_picture_renders_without_on_demand_and_fancy_ones_trigger_it() {
    let mut host = FixedMeasurer::default();
    // Explicit unit-suffixed width (`w="4pt"` -> 5.33 px) and omitted `w` (default 1.0 px) must
    // match `Line::parse` + `office_slides::view::draw::line_css`.
    let four_pt = PICTURE.replace(
        "</pic:pic>",
        r#"<pic:spPr><a:prstGeom prst="rect"/><a:ln w="4pt"><a:solidFill><a:srgbClr val="336699"/></a:solidFill></a:ln></pic:spPr></pic:pic>"#,
    );
    let bytes = doc(&anchored(OVER, &at(("column", 10), ("paragraph", 5)), (120, 60), &four_pt), "<w:p/>");
    let mut v = WordView::open(&bytes).unwrap();
    assert!(!on_demand::needed(&v.doc));
    on_demand::set_here(false);
    let items = v.paint(&mut host, 0).items;
    let json = serde_json::to_string(&items).unwrap().to_lowercase();
    assert!(!on_demand::wanted(), "plain solid bordered picture must not request on_demand");
    assert!(json.contains("#336699") && json.contains("\"sw\":5.33"), "4pt border must paint at 5.33 px: {json}");
    on_demand::set_here(true);

    let default_w = PICTURE.replace(
        "</pic:pic>",
        r#"<pic:spPr><a:prstGeom prst="rect"/><a:ln><a:solidFill><a:srgbClr val="112233"/></a:solidFill></a:ln></pic:spPr></pic:pic>"#,
    );
    let default_bytes = doc(&anchored(OVER, &at(("column", 10), ("paragraph", 5)), (120, 60), &default_w), "<w:p/>");
    let mut default_view = WordView::open(&default_bytes).unwrap();
    assert!(!on_demand::needed(&default_view.doc));
    on_demand::set_here(false);
    let default_json = serde_json::to_string(&default_view.paint(&mut host, 0).items).unwrap().to_lowercase();
    assert!(default_json.contains("#112233") && default_json.contains("\"sw\":1.0"), "omitted width must default to 1 px: {default_json}");
    on_demand::set_here(true);

    // Any non-empty effect list (such as `a:blur`) routes through `cut_out`, so `on_demand::needed`
    // must agree and return true.
    let blurred = PICTURE.replace(
        "</pic:pic>",
        r#"<pic:spPr><a:prstGeom prst="rect"/><a:ln w="9525"><a:solidFill><a:srgbClr val="336699"/></a:solidFill></a:ln><a:effectLst><a:blur rad="50800"/></a:effectLst></pic:spPr></pic:pic>"#,
    );
    let blurred_bytes = doc(&anchored(OVER, &at(("column", 10), ("paragraph", 5)), (120, 60), &blurred), "<w:p/>");
    let blurred_view = WordView::open(&blurred_bytes).unwrap();
    assert!(on_demand::needed(&blurred_view.doc), "a:blur on a solid-bordered picture requires on_demand");

    // Inline pictures (`Inline::Image`) must also agree between `on_demand::needed` and `framed`.
    let inline_pic = |pic: &str| {
        format!(
            r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:extent cx="1143000" cy="571500"/><wp:docPr id="1" name="Pic"/><a:graphic>{pic}</a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        )
    };
    let inline_plain = WordView::open(&doc(&inline_pic(&default_w), "<w:p/>")).unwrap();
    assert!(!on_demand::needed(&inline_plain.doc), "inline plain solid-bordered image does not need on_demand");
    let inline_blurred = WordView::open(&doc(&inline_pic(&blurred), "<w:p/>")).unwrap();
    assert!(on_demand::needed(&inline_blurred.doc), "inline image with a:blur requires on_demand");

    let oval = PICTURE.replace("</pic:pic>", r#"<pic:spPr><a:prstGeom prst="ellipse"/></pic:spPr></pic:pic>"#);
    let oval_bytes = doc(&anchored(OVER, &at(("column", 10), ("paragraph", 5)), (120, 60), &oval), "<w:p/>");
    let oval_view = WordView::open(&oval_bytes).unwrap();
    assert!(on_demand::needed(&oval_view.doc));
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
