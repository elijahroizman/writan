//! Selecting, deleting, moving, sizing, cutting and copying drawings.

use office_core::xml::Element;
use office_engine::measure::FixedMeasurer;

use super::drawing_tests::{anchored, at, boxed, doc, drawn_text, para, shape, square, BOX, OVER, PICTURE};
use super::*;

/// A document, laid out.
fn open(body: &str, header: &str) -> (WordView, FixedMeasurer) {
    let mut v = WordView::open(&doc(body, header)).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    (v, host)
}

fn saved(v: &mut WordView, part: &str) -> String {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap()
}

fn body(v: &mut WordView) -> String {
    saved(v, "word/document.xml")
}

/// Clicks a point on a page: the frame of the drawing that selects, if one is.
fn click(v: &mut WordView, host: &mut FixedMeasurer, page: usize, x: f64, y: f64) -> Option<(f64, f64, f64, f64)> {
    v.click(host, page, x, y, false, 1);
    frame(v, host).map(|f| f.1)
}

fn frame(v: &mut WordView, host: &mut FixedMeasurer) -> Option<(usize, (f64, f64, f64, f64))> {
    v.overlay_core(host).drawing.map(|DrawingBox(page, x, y, w, h, ..)| (page, (x, y, w, h)))
}

fn text_box(x: i64, y: i64) -> String {
    anchored(OVER, &at(("column", x), ("paragraph", y)), (100, 50), &shape(BOX, &boxed(&para("Boxed")), ""))
}

/// The same box in Word's older markup, which it saves beside the newer for older Words.
const OLD: &str = r##"<w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:rect id="old" style="position:absolute;left:0;margin-left:15pt;margin-top:75pt;width:75pt;height:37.5pt;mso-position-horizontal:absolute"><v:textbox><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict>"##;

fn both(newer: &str) -> String {
    let (a, b) = (newer.find("<w:drawing>").unwrap(), newer.find("</w:drawing>").unwrap() + "</w:drawing>".len());
    format!(
        r#"{}<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback>{OLD}</mc:Fallback></mc:AlternateContent>{}"#,
        &newer[..a],
        &newer[a..b],
        &newer[b..]
    )
}

#[test]
fn a_click_selects_a_drawing_and_delete_removes_it() {
    for newer in [text_box(20, 100), both(&text_box(20, 100)), format!("<w:p><w:r>{OLD}</w:r></w:p>")] {
        let with_text = newer.replacen("<w:p>", "<w:p><w:r><w:t>before</w:t></w:r>", 1);
        let end = with_text.rfind("</w:p>").unwrap();
        let source = format!("{}<w:r><w:t>after</w:t></w:r></w:p>{}", &with_text[..end], para("next"));
        let (mut v, mut host) = open(&source, "<w:p/>");
        let was = body(&mut v);
        assert_eq!(click(&mut v, &mut host, 0, 300.0, 105.0), None, "text beside it");
        let there = click(&mut v, &mut host, 0, 170.0, 225.0);
        assert_eq!(there, Some((120.0, 200.0, 100.0, 50.0)));
        assert!(v.state().drawing && !v.state().has_selection);
        // Nothing is typed over it.
        v.insert_text("x");
        v.enter();
        assert_eq!(body(&mut v), was);
        for forward in [true, false] {
            if forward {
                v.delete_forward(false);
            } else {
                v.backspace(false);
            }
            let now = body(&mut v);
            assert!(!now.contains("txbxContent") && now.contains("before") && now.contains("after"), "{now}");
            assert_eq!(frame(&mut v, &mut host), None);
            v.undo();
            assert_eq!(body(&mut v), was);
            assert_eq!(frame(&mut v, &mut host).map(|f| f.1), there, "it's selected again");
        }
        // Without a click, deleting what's around it still leaves it.
        v.set_selection(v.selection().clone());
        v.select_all();
        v.delete_forward(false);
        assert_eq!(body(&mut v).matches("txbxContent").count(), was.matches("txbxContent").count());
    }
}

#[test]
fn deleting_a_drawing_is_tracked() {
    for source in [text_box(20, 100), both(&text_box(20, 100))] {
        let source = source + &para("next");
        let (mut v, mut host) = open(&source, "<w:p/>");
        let was = body(&mut v);
        v.set_author("Me");
        v.set_tracking(true);
        click(&mut v, &mut host, 0, 170.0, 225.0).unwrap();
        v.delete_forward(false);
        let xml = body(&mut v);
        assert!(xml.contains("<w:del ") && xml.contains("<w:t>Boxed</w:t>") && !xml.contains("delText"), "{xml}");
        let changes = v.revisions();
        assert_eq!((changes.len(), changes[0].text.as_str(), changes[0].kind), (1, "Boxed", crate::RevisionKind::Deletion));
        // It shows until it's accepted, or the marks are hidden.
        let shown =
            |v: &mut WordView, host: &mut FixedMeasurer| drawn_text(&v.paint(host, 0).items, (0.0, 0.0)).iter().any(|t| t.2 == "Boxed");
        assert!(shown(&mut v, &mut host));
        v.show_markup(false);
        assert!(!shown(&mut v, &mut host));
        v.show_markup(true);
        v.resolve_revisions(false);
        assert_eq!(body(&mut v).matches("<wp:anchor").count(), 1);
        assert_eq!(body(&mut v).matches("Boxed").count(), was.matches("Boxed").count());
        v.undo();
        v.resolve_revisions(true);
        assert!(!body(&mut v).contains("anchor"));
        v.undo();
        v.undo();
        assert_eq!(body(&mut v), was);
        // One that was put in here goes at once.
        click(&mut v, &mut host, 0, 170.0, 225.0).unwrap();
        let (text, json) = v.copy();
        v.paste(&text, Some(&json));
        assert_eq!((body(&mut v).matches("<wp:anchor").count(), v.revisions().len()), (2, 1));
        v.delete_forward(false);
        assert_eq!((body(&mut v).matches("<wp:anchor").count(), v.revisions().len()), (1, 0));
    }
}

#[test]
fn a_drawing_moves_where_its_dropped() {
    let mut host = FixedMeasurer::default();
    let lines: String = (0..60).map(|i| para(&format!("line {i}"))).collect();
    for (what, source) in [
        ("new", text_box(20, 100)),
        ("both", both(&text_box(20, 100))),
        ("old", format!("<w:p><w:r>{OLD}</w:r></w:p>")),
        ("around", square(text_box(20, 100))),
        ("line", text_box(20, 100).replace(r#""paragraph""#, r#""line""#)),
        ("page", anchored(OVER, &at(("page", 120), ("page", 200)), (100, 50), &shape(BOX, "", ""))),
        ("aligned", {
            let position = r#"<wp:positionH relativeFrom="margin"><wp:align>left</wp:align></wp:positionH><wp:positionV relativeFrom="margin"><wp:align>top</wp:align></wp:positionV>"#;
            anchored(OVER, position, (100, 50), &shape(BOX, "", ""))
        }),
    ] {
        let mut v = WordView::open(&doc(&(source + &lines), "<w:p/>")).unwrap();
        v.layout(&mut host);
        let was = body(&mut v);
        let start = if what == "aligned" { (150.0, 125.0) } else { (170.0, 225.0) };
        click(&mut v, &mut host, 0, start.0, start.1).unwrap_or_else(|| panic!("{what}"));
        // Down the page, up it, on the next one and back, and past the text.
        for (page, x, y) in [(0, 250.0, 420.0), (0, 130.0, 110.0), (1, 200.0, 300.0), (0, 20.0, 650.0), (0, 480.0, 20.0)] {
            v.place_drawing(&mut host, page, (x, y), (100.0, 50.0));
            let (on, at) = frame(&mut v, &mut host).unwrap_or_else(|| panic!("{what} to {page} {x} {y}"));
            assert!(on == page && (at.0 - x).abs() < 0.6 && (at.1 - y).abs() < 0.6, "{what} to {page} {x} {y}: {on} {at:?}");
            // The same when it's opened again, and Word's older markup says so too.
            let mut fresh = WordView::open(&v.save().unwrap()).unwrap();
            fresh.layout(&mut host);
            assert_eq!(click(&mut fresh, &mut host, page, x + 50.0, y + 25.0), Some(at), "{what}, opened again");
            if what == "both" {
                let xml = body(&mut v);
                let old = &xml[xml.find("<mc:Fallback>").unwrap()..xml.find("</mc:Fallback>").unwrap()];
                assert!(old.contains("txbxContent") && !old.contains("margin-left:15pt"), "{old}");
            }
        }
        for _ in 0..5 {
            v.undo();
        }
        assert_eq!(body(&mut v), was, "{what}");
        assert!(frame(&mut v, &mut host).is_some());
        // A little at a time, as one change.
        for _ in 0..3 {
            v.nudge_drawing(&mut host, 1.0, 0.0);
        }
        let x = if what == "aligned" { 103.0 } else { 123.0 };
        assert_eq!(frame(&mut v, &mut host).unwrap().1 .0, x, "{what}");
        v.undo();
        assert_eq!(body(&mut v), was, "{what}");
    }
}

#[test]
fn a_drawing_is_sized_in_all_its_markup() {
    let sized = shape(&format!(r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="476250"/></a:xfrm>{BOX}"#), "", "");
    let source = both(&anchored(OVER, &at(("column", 20), ("paragraph", 100)), (100, 50), &sized)) + &para("next");
    let (mut v, mut host) = open(&source, "<w:p/>");
    let was = body(&mut v);
    click(&mut v, &mut host, 0, 170.0, 225.0).unwrap();
    // From its top left corner: the other corner stays.
    v.place_drawing(&mut host, 0, (110.0, 190.0), (110.0, 60.0));
    assert_eq!(frame(&mut v, &mut host), Some((0, (110.0, 190.0, 110.0, 60.0))));
    let xml = body(&mut v);
    assert_eq!(xml.matches(r#"cx="1047750" cy="571500""#).count(), 2, "the anchor's and the shape's: {xml}");
    assert!(xml.contains("width:82.5pt") && xml.contains("height:45pt"), "{xml}");
    v.undo();
    assert_eq!(body(&mut v), was);

    // A line in older markup says where it ends, and a drawing in the text only has a size.
    let line = r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:line style="position:absolute" from="0,75pt" to="75pt,37.5pt"/></w:pict></w:r></w:p>"##;
    let (mut v, mut host) = open(&(line.to_string() + &para("next")), "<w:p/>");
    assert_eq!(click(&mut v, &mut host, 0, 100.0, 150.0), None, "beside the line, in its box");
    assert_eq!(click(&mut v, &mut host, 0, 150.0, 175.0), Some((100.0, 150.0, 100.0, 50.0)));
    v.place_drawing(&mut host, 0, (120.0, 150.0), (200.0, 50.0));
    assert!(body(&mut v).contains(r#"from="15pt,75pt" to="165pt,37.5pt""#), "{}", body(&mut v));
    let inline = anchored("", "", (100, 50), &sized).replace("wp:anchor", "wp:inline");
    let (mut v, mut host) = open(&(inline + &para("next")), "<w:p/>");
    let there = click(&mut v, &mut host, 0, 150.0, 120.0).unwrap();
    assert_eq!((there.0, there.2, there.3), (100.0, 100.0, 50.0));
    v.place_drawing(&mut host, 0, (there.0, there.1), (200.0, 80.0));
    let now = frame(&mut v, &mut host).unwrap().1;
    assert_eq!((now.2, now.3), (200.0, 80.0));
    v.delete_forward(false);
    assert!(!body(&mut v).contains("wp:inline"));
}

#[test]
fn cutting_and_copying_a_drawing_takes_it_along() {
    let picture = anchored(OVER, &at(("column", 20), ("paragraph", 100)), (100, 50), PICTURE)
        .replace("<wp:wrapNone/>", r#"<wp:wrapNone/><wp:docPr id="7" name="Picture 7"/>"#);
    let (mut v, mut host) = open(&(picture + &para("next") + &para("last")), &para("Header"));
    click(&mut v, &mut host, 0, 170.0, 225.0).unwrap();
    let (text, json) = v.copy();
    // A copy pasted beside it is next to it, and selected.
    v.paste(&text, Some(&json));
    assert_eq!(frame(&mut v, &mut host).unwrap().1, (132.0, 212.0, 100.0, 50.0));
    v.paste(&text, Some(&json));
    assert_eq!(frame(&mut v, &mut host).unwrap().1, (144.0, 224.0, 100.0, 50.0));
    let xml = body(&mut v);
    let ids: Vec<&str> = xml.match_indices("docPr id=\"").map(|(i, m)| xml[i + m.len()..].split('"').next().unwrap()).collect();
    assert_eq!(ids, ["7", "8", "9"], "Word wants them different");
    assert!(!xml.contains("writanParts"));
    // Cut, and pasted in another paragraph.
    let (text, json) = v.cut();
    assert_eq!(body(&mut v).matches("<wp:anchor").count(), 2);
    v.set_selection(Selection::caret(Pos::new(Path::top(2), 4)));
    v.paste(&text, Some(&json));
    let xml = body(&mut v);
    assert!(xml.matches("<wp:anchor").count() == 3 && xml.rfind("<wp:anchor") > xml.find("last"), "{xml}");
    assert!(frame(&mut v, &mut host).is_some());

    // In the header the picture's name is another one.
    v.edit_header_footer(0, StoryKind::Header);
    v.paste(&text, Some(&json));
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let header = pkg.xml("word/header1.xml").unwrap();
    let id = header.root.descendant(ns::A, "blip").and_then(|b| b.attr_ns(ns::R, "embed")).unwrap().to_string();
    let rels = pkg.rels("word/header1.xml").unwrap();
    assert_eq!(pkg.target("word/header1.xml", rels.get(&id).unwrap()).as_deref(), Some("word/media/p.png"));
    v.layout(&mut host);
    assert!(frame(&mut v, &mut host).is_some(), "and it's selected there");

    // A document without the picture gets none, rather than one Word can't open.
    let mut other = office_core::opc::Package::read(&doc(&para("other"), "<w:p/>")).unwrap();
    other.put("word/media/p.png", vec![9, 9], "image/png");
    let mut other = WordView::open(&other.to_bytes().unwrap()).unwrap();
    other.paste(&text, Some(&json));
    assert!(!body(&mut other).contains("anchor"));
}

#[test]
fn drawings_are_picked_as_they_look() {
    let hollow = shape(r#"<a:prstGeom prst="rect"/><a:noFill/><a:ln><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln>"#, "", "");
    let turned = shape(&format!(r#"<a:xfrm rot="5400000"/>{BOX}"#), "", "");
    let source = anchored(OVER, &at(("page", 100), ("page", 300)), (200, 100), &hollow)
        + &anchored(OVER, &at(("page", 350), ("page", 300)), (100, 20), &turned)
        + &anchored(r#"behindDoc="1""#, &at(("page", 0), ("page", 0)), (600, 800), PICTURE)
        + &anchored(r#"behindDoc="0" relativeHeight="5""#, &at(("page", 100), ("page", 500)), (100, 100), PICTURE)
        + &anchored(r#"behindDoc="0" relativeHeight="9""#, &at(("page", 150), ("page", 500)), (100, 100), PICTURE)
        + &para("Some text");
    let (mut v, mut host) = open(&source, "<w:p/>");
    let mut at = |x, y| click(&mut v, &mut host, 0, x, y);
    let back = Some((0.0, 0.0, 600.0, 800.0));
    assert_eq!(at(101.0, 350.0), Some((100.0, 300.0, 200.0, 100.0)), "on its edge");
    assert_eq!(at(200.0, 350.0), back, "through a shape with no fill");
    assert_eq!(at(400.0, 350.0), Some((350.0, 300.0, 100.0, 20.0)), "turned, it's tall");
    assert_eq!(at(360.0, 310.0), back, "and not wide");
    assert_eq!(at(175.0, 550.0), Some((150.0, 500.0, 100.0, 100.0)), "the top one of two");
    let text = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0));
    let (x, y) = text.iter().find(|t| t.2 == "Some text").map(|t| (t.0 + 5.0, t.1 - 4.0)).unwrap();
    assert_eq!(click(&mut v, &mut host, 0, x, y), None, "the text over a picture behind it can be clicked");
}

#[test]
fn a_header_drawing_is_edited_with_the_header() {
    let logo = anchored(OVER, &at(("column", 0), ("paragraph", 10)), (60, 30), PICTURE);
    let (mut v, mut host) = open(&para("Body"), &(logo + &para("Header")));
    assert_eq!(click(&mut v, &mut host, 0, 130.0, 65.0), None, "while the body is edited");
    v.edit_header_footer(0, StoryKind::Header);
    let there = click(&mut v, &mut host, 0, 130.0, 65.0).unwrap();
    v.place_drawing(&mut host, 0, (300.0, 20.0), (60.0, 30.0));
    let (_, now) = frame(&mut v, &mut host).unwrap();
    assert!((now.0 - 300.0).abs() < 0.6 && (now.1 - 20.0).abs() < 0.6, "{there:?} {now:?}");
    v.delete_forward(false);
    assert!(!saved(&mut v, "word/header1.xml").contains("anchor"));
    v.undo();
    assert!(saved(&mut v, "word/header1.xml").contains("anchor"));
}

#[test]
fn one_drawing_of_several_in_a_run_goes_alone() {
    let (a, b) = (text_box(20, 100), text_box(200, 100).replace("Boxed", "Other"));
    let inner = |s: &str| s[s.find("<w:drawing>").unwrap()..s.find("</w:drawing>").unwrap() + "</w:drawing>".len()].to_string();
    let source = format!("<w:p><w:r><w:rPr><w:b/></w:rPr>{}{}</w:r></w:p>{}", inner(&a), inner(&b), para("next"));
    for track in [false, true] {
        let (mut v, mut host) = open(&source, "<w:p/>");
        v.set_author("Me");
        v.set_tracking(track);
        assert_eq!(click(&mut v, &mut host, 0, 350.0, 225.0), Some((300.0, 200.0, 100.0, 50.0)));
        v.place_drawing(&mut host, 0, (300.0, 260.0), (100.0, 50.0));
        assert_eq!(frame(&mut v, &mut host).unwrap().1 .1, 260.0);
        v.undo();
        click(&mut v, &mut host, 0, 170.0, 225.0).unwrap();
        v.delete_forward(false);
        let left: Vec<String> = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0)).into_iter().map(|t| t.2).collect();
        assert!(left.contains(&"Other".into()) && left.contains(&"Boxed".into()) == track, "{left:?}");
        v.resolve_revisions(true);
        let xml = body(&mut v);
        assert!(xml.matches("<wp:anchor").count() == 1 && xml.contains("Other"), "{xml}");
    }
}

/// Every drawing's markup in a document.
fn anchors(v: &mut WordView) -> usize {
    fn walk(e: &Element) -> usize {
        usize::from(e.is(ns::WP, "anchor")) + e.elements().map(walk).sum::<usize>()
    }
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    walk(&pkg.xml("word/document.xml").unwrap().root)
}

#[test]
fn random_documents_keep_their_drawings_as_theyre_moved_and_edited() {
    super::layout_tests::on_seeds((1..=150).flat_map(|s| [(s, false), (s, true)]).collect(), |seed, more| {
        let mut next = super::layout_tests::random(seed);
        let (bytes, paras) = super::layout_tests::random_document(&mut next, more, true);
        let mut host = FixedMeasurer::default();
        let mut v = WordView::open(&bytes).unwrap();
        v.layout(&mut host);
        let mut want = anchors(&mut v);
        for step in 0..8 {
            let tag = format!("seed {seed}, {more}, step {step}");
            let page = next(v.page_count() as u32) as usize;
            let (x, y) = (f64::from(next(816)), f64::from(next(600)));
            let picked = click(&mut v, &mut host, page, x, y);
            assert_eq!(v.selected_drawing().is_some(), picked.is_some(), "{tag}: a selected drawing has a frame");
            match next(8) {
                0 => drop(v.undo()),
                1 if picked.is_some() => {
                    v.delete_forward(false);
                    want -= 1;
                    assert_eq!(anchors(&mut v), want, "{tag}: deleted");
                    v.undo();
                    want += 1;
                }
                2 if picked.is_some() => {
                    v.begin_group();
                    let (text, json) = v.cut();
                    v.paste(&text, Some(&json));
                    v.end_group();
                }
                3 => v.insert_text("more words in it "),
                4 if picked.is_none() => v.backspace(true),
                _ if picked.is_some() => {
                    let to = next(v.page_count() as u32) as usize;
                    let size = (20.0 + f64::from(next(200)), 20.0 + f64::from(next(100)));
                    v.place_drawing(&mut host, to, (f64::from(next(700)), f64::from(next(500))), size);
                }
                _ => {}
            }
            assert_eq!(anchors(&mut v), want, "{tag}: a drawing came or went");
            v.layout(&mut host);
            let shown =
                |v: &mut WordView, host: &mut FixedMeasurer| (0..v.page_count()).map(|p| v.paint(host, p).items).collect::<Vec<_>>();
            let edited = shown(&mut v, &mut host);
            v.layout_full(&mut host);
            assert!(edited == shown(&mut v, &mut host), "{tag}: an edit lays out differently from opening");
        }
        let _ = paras;
    });
}
