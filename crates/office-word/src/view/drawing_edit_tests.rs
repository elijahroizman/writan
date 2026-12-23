//! Selecting, deleting, moving, sizing, cutting and copying drawings.

use office_core::xml::Element;
use office_engine::measure::FixedMeasurer;

use super::drawing_tests::{anchored, at, boxed, doc, drawn_text, para, pictures, shape, square, BOX, OVER, PICTURE};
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
        let there = click(&mut v, &mut host, 0, 121.0, 225.0);
        assert_eq!(there, Some((120.0, 200.0, 100.0, 50.0)));
        assert!(v.state().drawing && !v.state().has_selection);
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
        click(&mut v, &mut host, 0, 121.0, 225.0).unwrap();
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
        click(&mut v, &mut host, 0, 121.0, 225.0).unwrap();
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
        let start = if what == "aligned" { (101.0, 125.0) } else { (121.0, 225.0) };
        click(&mut v, &mut host, 0, start.0, start.1).unwrap_or_else(|| panic!("{what}"));
        // Down the page, up it, on the next one and back, and past the text.
        for (page, x, y) in [(0, 250.0, 420.0), (0, 130.0, 110.0), (1, 200.0, 300.0), (0, 20.0, 650.0), (0, 480.0, 20.0)] {
            v.place_drawing(&mut host, page, (x, y), (100.0, 50.0));
            let (on, at) = frame(&mut v, &mut host).unwrap_or_else(|| panic!("{what} to {page} {x} {y}"));
            assert!(on == page && (at.0 - x).abs() < 0.6 && (at.1 - y).abs() < 0.6, "{what} to {page} {x} {y}: {on} {at:?}");
            // The same when it's opened again, and Word's older markup says so too.
            let mut fresh = WordView::open(&v.save().unwrap()).unwrap();
            fresh.layout(&mut host);
            assert_eq!(click(&mut fresh, &mut host, page, x + 1.0, y + 25.0), Some(at), "{what}, opened again");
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
    click(&mut v, &mut host, 0, 121.0, 225.0).unwrap();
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
    click(&mut v, &mut host, 0, 121.0, 225.0).unwrap();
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
    // Nothing is typed over it.
    let was = saved(&mut v, "word/header1.xml");
    v.insert_text("x");
    v.enter();
    assert_eq!(saved(&mut v, "word/header1.xml"), was);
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
        assert_eq!(click(&mut v, &mut host, 0, 301.0, 225.0), Some((300.0, 200.0, 100.0, 50.0)));
        v.place_drawing(&mut host, 0, (300.0, 260.0), (100.0, 50.0));
        assert_eq!(frame(&mut v, &mut host).unwrap().1 .1, 260.0);
        v.undo();
        click(&mut v, &mut host, 0, 121.0, 225.0).unwrap();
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
    // (In the last one a box is two pages before the line its anchor is in.)
    let seeds = (1..=150).flat_map(|s| [(s, false), (s, true)]).chain([(10343, true)]);
    super::layout_tests::on_seeds(seeds.collect(), |seed, more| {
        let mut next = super::layout_tests::random(seed);
        let (bytes, paras) = super::layout_tests::random_document(&mut next, more, true);
        let mut host = FixedMeasurer::default();
        let mut v = WordView::open(&bytes).unwrap();
        v.layout(&mut host);
        let mut want = anchors(&mut v);
        let was = body(&mut v);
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
                // In a box, and out of it again.
                3 => {
                    let text: Vec<_> = drawn_text(&v.paint(&mut host, page).items, (0.0, 0.0));
                    let boxed: Vec<_> = text.iter().filter(|t| t.2.starts_with('b') && t.2.ends_with('z')).collect();
                    if let Some(t) = boxed.get(next(3) as usize) {
                        click(&mut v, &mut host, page, t.0 + 4.0, t.1 - 3.0);
                    }
                    let inside = v.state().text_box;
                    let was = body(&mut v);
                    v.insert_text(&format!("more words {step} in it "));
                    if next(2) == 0 {
                        v.enter();
                        v.backspace(false);
                    }
                    if inside {
                        v.set_tracking(next(2) == 0);
                        v.insert_text("tracked");
                        v.set_tracking(false);
                        assert_eq!(
                            body(&mut v).matches(&format!("more words {step} in it ")).count(),
                            was.matches(&format!("more words {step} in it ")).count() + 1,
                            "{tag}"
                        );
                    }
                }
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
        while v.undo() {}
        assert!(body(&mut v) == was, "seed {seed}, {more}: undone, it isn't as it was");
    });
}

/// Where a word is drawn on a page: its left and its baseline.
fn at_text(v: &mut WordView, host: &mut FixedMeasurer, page: usize, word: &str) -> (f64, f64) {
    let text = drawn_text(&v.paint(host, page).items, (0.0, 0.0));
    text.iter().find(|t| t.2.contains(word)).map(|t| (t.0, t.1)).unwrap_or_else(|| panic!("{word}: {text:?}"))
}

/// Clicks just after the start of a word.
fn click_text(v: &mut WordView, host: &mut FixedMeasurer, word: &str) {
    let (x, y) = at_text(v, host, 0, word);
    assert_eq!(click(v, host, 0, x + 1.0, y - 3.0), None);
    assert!(v.state().text_box, "in the box");
}

#[test]
fn the_text_in_a_box_is_edited_in_place() {
    for source in [text_box(20, 100), both(&text_box(20, 100)), format!("<w:p><w:r>{OLD}</w:r></w:p>")] {
        let (mut v, mut host) = open(&(source + &para("next")), "<w:p/>");
        let was = body(&mut v);
        let versions = was.matches("Boxed").count();
        let (x, y) = at_text(&mut v, &mut host, 0, "Boxed");
        assert_eq!(v.over_drawing(&mut host, 0, x + 6.0, y - 3.0), 2);
        assert_eq!(click(&mut v, &mut host, 0, x + 6.0, y - 3.0), None);
        assert!(v.state().text_box && !v.state().drawing);
        assert_eq!(v.selection().focus, Pos::new(Path::top(0), 1));
        let shown = v.overlay_core(&mut host);
        let (page, cx, cy, h) = shown.caret.unwrap();
        assert!(page == 0 && cx > x + 1.0 && cx < x + 12.0 && cy < y && cy + h > y, "{shown:?} {x} {y}");
        assert_eq!(shown.editing.map(|b| (b.1, b.2, b.3, b.4)), Some((120.0, 200.0, 100.0, 50.0)));
        for c in ["u", "n"] {
            v.insert_text(c);
        }
        let now = body(&mut v);
        assert_eq!(now.matches("Bunoxed").count(), versions, "in every version: {now}");
        // It lays out as opening it does.
        let typed = v.paint(&mut host, 0).items;
        let mut fresh = WordView::open(&v.save().unwrap()).unwrap();
        assert!(typed == fresh.paint(&mut host, 0).items);
        // Another paragraph, bold, and one undo for each.
        v.enter();
        v.toggle(Toggle::Bold);
        v.insert_text("new");
        assert_eq!(v.current_blocks().len(), 2);
        assert_eq!(v.selection().focus, Pos::new(Path::top(1), 3));
        assert!(body(&mut v).contains("<w:b/>"));
        v.undo();
        v.undo();
        assert_eq!((v.current_blocks().len(), v.state().text_box), (1, true));
        v.undo();
        assert_eq!(body(&mut v), was);
        assert!(v.state().text_box && v.selection().focus.offset == 1, "the caret is back in it");
        v.redo();
        assert!(body(&mut v).contains("Bunoxed"));
        // Deleting all of it leaves a box to type in. A click beside it goes back to the text.
        v.select_all();
        v.backspace(false);
        assert!(!body(&mut v).contains("oxed"));
        v.insert_text("again");
        assert_eq!(body(&mut v).matches("again").count(), versions);
        assert_eq!(click(&mut v, &mut host, 0, 105.0, 118.0), None);
        assert!(!v.state().text_box && v.story() == StoryId::Body);
        // Typing on a selected box goes at its end, and leaving it selects it again.
        assert!(click(&mut v, &mut host, 0, 121.0, 225.0).is_some());
        v.insert_text("!");
        assert!(v.state().text_box && body(&mut v).contains("again!"));
        v.leave_box(true);
        assert!(frame(&mut v, &mut host).is_some());
    }
}

#[test]
fn text_in_a_box_keeps_its_links_pictures_and_tables() {
    let picture = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="190500" cy="190500"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rIdPic"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let table =
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="1200"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let content = format!("{}{picture}{table}{}", para("top"), para("end"));
    let source = anchored(OVER, &at(("column", 20), ("paragraph", 100)), (200, 200), &shape(BOX, &boxed(&content), ""));
    let (mut v, mut host) = open(&(source + &para("next")), "<w:p/>");
    let drawn = |v: &mut WordView, host: &mut FixedMeasurer| pictures(&v.paint(host, 0).items).len();
    assert_eq!(drawn(&mut v, &mut host), 1);
    click_text(&mut v, &mut host, "cell");
    assert_eq!(v.selection().focus, Pos::new(Path(vec![2, 0, 0, 0]), 0));
    v.insert_text("my ");
    v.table_op(TableOp::InsertRow { below: true });
    let xml = body(&mut v);
    assert!(xml.contains("my cell") && xml.matches("<w:tr").count() == 2 && xml.contains("r:embed"), "{xml}");
    assert_eq!(drawn(&mut v, &mut host), 1);
    // A picture put in is saved with the document, and goes with undo.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
    v.insert_image(vec![5, 6, 7], "image/png", 20.0, 20.0);
    v.insert_text("after");
    assert_eq!(drawn(&mut v, &mut host), 2);
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let images = pkg.related("word/document.xml", office_core::opc::rels::kind::IMAGE).unwrap();
    assert_eq!(images.iter().filter(|(_, part)| pkg.has(part)).count(), 2);
    v.undo();
    v.undo();
    assert_eq!(drawn(&mut v, &mut host), 1);
}

#[test]
fn changes_to_the_text_in_a_box_are_tracked() {
    use crate::RevisionKind::{Deletion, Insertion};
    for source in [text_box(20, 100), both(&text_box(20, 100))] {
        let (mut v, mut host) = open(&(source + &para("next")), "<w:p/>");
        let was = body(&mut v);
        let shown = |v: &mut WordView, host: &mut FixedMeasurer| {
            let text = drawn_text(&v.paint(host, 0).items, (0.0, 0.0));
            text.into_iter().filter(|t| t.0 > 115.0 && t.0 < 220.0 && t.1 > 200.0).map(|t| t.2).collect::<String>()
        };
        v.set_author("Me");
        v.set_tracking(true);
        click_text(&mut v, &mut host, "Boxed");
        v.insert_text("New ");
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), 4), focus: Pos::new(Path::top(0), 7) });
        v.delete_forward(false);
        let xml = body(&mut v);
        assert!(xml.contains("<w:ins ") && xml.contains(">Box</w:delText>"), "{xml}");
        let found: Vec<(crate::RevisionKind, String)> = v.revisions().into_iter().map(|r| (r.kind, r.text)).collect();
        assert_eq!(found, [(Insertion, "New ".into()), (Deletion, "Box".into())]);
        // One at a time, and all of them, either way.
        assert_eq!(v.resolve_revision(1, true), 1);
        let xml = body(&mut v);
        assert!(!xml.contains("delText") && xml.contains("<w:ins ") && xml.contains("ed</w:t>"), "{xml}");
        v.undo();
        assert_eq!(v.resolve_revisions(false), 2);
        let xml = body(&mut v);
        assert_eq!(xml.matches("txbxContent").count(), was.matches("txbxContent").count(), "{xml}");
        assert_eq!((v.revisions().len(), shown(&mut v, &mut host)), (0, "Boxed".into()));
        v.undo();
        assert_eq!(v.resolve_revisions(true), 2);
        assert_eq!((v.revisions().len(), shown(&mut v, &mut host)), (0, "New ed".into()));
    }
}

#[test]
fn a_box_that_fits_its_text_grows_and_shrinks_with_it() {
    let fits = shape(&format!(r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="285750"/></a:xfrm>{BOX}"#), &boxed(&para("one")), "")
        .replace("<wps:bodyPr />", "<wps:bodyPr><a:spAutoFit/></wps:bodyPr>");
    assert!(fits.contains("spAutoFit"));
    let source = square(anchored(OVER, &at(("column", 0), ("paragraph", 0)), (100, 30), &fits)) + &para(&"word ".repeat(60));
    let (mut v, mut host) = open(&source, "<w:p/>");
    let was = body(&mut v);
    let height = |v: &mut WordView, host: &mut FixedMeasurer| v.overlay_core(host).editing.unwrap().4;
    click_text(&mut v, &mut host, "one");
    let first = height(&mut v, &mut host);
    assert_eq!(body(&mut v), was, "clicking in it changes nothing");
    v.insert_text("a\nb\nc\nd ");
    let grown = height(&mut v, &mut host);
    assert!(grown > first + 30.0, "{first} {grown}");
    // The text around it makes room, now and when it's opened.
    let text = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0));
    let beside: Vec<_> = text.iter().filter(|t| t.2.contains("word") && t.1 < 100.0 + grown).collect();
    assert!(!beside.is_empty() && beside.iter().all(|t| t.0 >= 200.0), "{beside:?}");
    let mut fresh = WordView::open(&v.save().unwrap()).unwrap();
    assert!(v.paint(&mut host, 0).items == fresh.paint(&mut host, 0).items);
    v.undo();
    assert_eq!(body(&mut v), was, "with the text, in one step");
}

#[test]
fn a_box_in_a_header_or_a_group_is_edited_where_it_shows() {
    // In a header, and still editing that.
    let (mut v, mut host) = open(&para("Body"), &(text_box(200, 0) + &para("Header")));
    v.edit_header_footer(0, StoryKind::Header);
    click_text(&mut v, &mut host, "Boxed");
    v.insert_text("Not ");
    assert!(saved(&mut v, "word/header1.xml").contains("Not Boxed"));
    assert_eq!(v.editing_header_footer(), Some(StoryKind::Header));
    v.exit_header_footer();
    assert_eq!(v.story(), StoryId::Body);

    // The second box of a group.
    let inner = |x: i64, text: &str| {
        format!(
            r#"<wps:wsp><wps:spPr><a:xfrm><a:off x="{x}" y="0"/><a:ext cx="1000" cy="1000"/></a:xfrm><a:prstGeom prst="rect"/></wps:spPr>{}<wps:bodyPr lIns="0" tIns="0"/></wps:wsp>"#,
            boxed(&para(text))
        )
    };
    let group = format!(
        r#"<a:graphicData><wpg:wgp xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wpg:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1" cy="1"/><a:chOff x="0" y="0"/><a:chExt cx="2000" cy="1000"/></a:xfrm></wpg:grpSpPr>{}{}</wpg:wgp></a:graphicData>"#,
        inner(0, "Left"),
        inner(1000, "Right")
    );
    let (mut v, mut host) = open(&(anchored(OVER, &at(("page", 100), ("page", 300)), (200, 100), &group) + &para("Body")), "<w:p/>");
    click_text(&mut v, &mut host, "Right");
    v.insert_text("The ");
    let xml = body(&mut v);
    assert!(xml.contains("The Right") && xml.contains(">Left<"), "{xml}");

    // One in the text, like a picture.
    let inline = anchored("", "", (100, 50), &shape(BOX, &boxed(&para("Inline")), "")).replace("wp:anchor", "wp:inline");
    let (mut v, mut host) = open(&(inline + &para("Body")), "<w:p/>");
    click_text(&mut v, &mut host, "Inline");
    v.insert_text("In ");
    assert!(body(&mut v).contains("In Inline"));
}

#[test]
fn a_box_is_picked_at_its_edge_even_where_its_text_starts_there() {
    let filled = shape(BOX, &boxed(&para("Boxed")), r#"lIns="0" tIns="0" rIns="0" bIns="0""#);
    let (mut v, mut host) = open(&anchored(OVER, &at(("column", 20), ("paragraph", 100)), (100, 50), &filled), "<w:p/>");
    assert!(click(&mut v, &mut host, 0, 122.0, 210.0).is_some());
    assert_eq!(click(&mut v, &mut host, 0, 130.0, 210.0), None);
    assert!(v.state().text_box);
}

#[test]
fn turned_text_in_a_box_is_edited_where_it_shows() {
    let turned = shape(&format!(r#"<a:xfrm rot="5400000"/>{BOX}"#), &boxed(&para("Turned")), "");
    let up = shape(BOX, &boxed(&para("Turned")), r#"vert="vert270""#);
    // A box in the lower half of a group, which is turned.
    let all = r#"<a:off x="0" y="0"/><a:ext cx="1905000" cy="952500"/>"#;
    let half = format!(r#"<a:xfrm><a:off x="0" y="476250"/><a:ext cx="1905000" cy="476250"/></a:xfrm>{BOX}"#);
    let child = shape(&half, &boxed(&para("Turned")), "");
    let (from, to) = (child.find("<wps:wsp").unwrap(), child.rfind("</a:graphicData>").unwrap());
    let all = all.to_string() + &all.replace("a:off", "a:chOff").replace("a:ext", "a:chExt");
    let group = format!(
        r#"<a:graphicData><wpg:wgp xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><wpg:grpSpPr><a:xfrm rot="5400000">{all}</a:xfrm></wpg:grpSpPr>{}</wpg:wgp></a:graphicData>"#,
        &child[from..to]
    );
    for (graphic, degrees) in [(turned, 90.0), (up, -90.0), (group, 90.0)] {
        let (mut v, mut host) = open(&(anchored(OVER, &at(("page", 100), ("page", 300)), (200, 100), &graphic) + &para("Body")), "<w:p/>");
        // The point where a click goes after the third letter.
        let points = (100..300).step_by(3).flat_map(|x| (240..460).step_by(3).map(move |y| (f64::from(x), f64::from(y))));
        let mut hit = None;
        for (x, y) in points {
            if hit.is_none() && v.over_drawing(&mut host, 0, x, y) == 2 {
                click(&mut v, &mut host, 0, x, y);
                hit = (v.selection().focus.offset == 3).then_some((x, y));
                v.leave_box(false);
            }
        }
        let (x, y) = hit.unwrap_or_else(|| panic!("{degrees}"));
        click(&mut v, &mut host, 0, x, y);
        let shown = v.overlay_core(&mut host);
        let (_, cx, cy, h) = shown.caret.unwrap();
        let (bx, by, bw, bh, rot) = shown.turned.unwrap();
        assert!((rot - degrees).abs() < 0.01, "{rot}");
        // Turned around the middle of the text, the caret is at the letter clicked, along the line.
        let (sin, cos) = f64::to_radians(rot).sin_cos();
        let (dx, dy) = (cx - bx - bw / 2.0, cy + h / 2.0 - by - bh / 2.0);
        let on_page = (bx + bw / 2.0 + dx * cos - dy * sin, by + bh / 2.0 + dx * sin + dy * cos);
        assert!((on_page.1 - y).abs() < 4.0, "{degrees}: clicked {x} {y}, the caret is at {on_page:?}");
        v.insert_text("x");
        assert!(body(&mut v).contains("Turxned"));
    }
}

/// Two copies of a shared document, and the relay between them.
fn share(body: &str, header: &str) -> office_engine::collab::TestRoom<WordView> {
    let bytes = doc(body, header);
    let mut views: Vec<WordView> = (0..2).map(|_| WordView::open(&bytes).unwrap()).collect();
    views.iter_mut().for_each(|v| v.layout(&mut FixedMeasurer::default()));
    office_engine::collab::TestRoom::from_views(views)
}

#[test]
fn a_box_is_edited_and_moved_together() {
    let picture = anchored(OVER, &at(("column", 250), ("paragraph", 100)), (60, 50), PICTURE);
    let source = para("First") + &both(&text_box(20, 100)) + &picture + &para("Last");
    let mut room = share(&source, &para("Header"));
    let mut host = FixedMeasurer::default();
    click_text(&mut room.views[0], &mut host, "Boxed");
    room.views[0].insert_text("My ");
    room.sync();
    assert!(body(&mut room.views[1]).contains("My Boxed"));
    // Someone adds paragraphs above it and changes its paragraph: the caret stays in the box.
    room.views[1].set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
    room.views[1].enter();
    room.views[1].insert_text("above");
    room.views[1].set_selection(Selection::caret(Pos::new(Path::top(2), 0)));
    room.views[1].insert_text("beside ");
    room.sync();
    assert!(room.views[0].state().text_box);
    room.views[0].insert_text("own ");
    room.sync();
    let xml = body(&mut room.views[0]);
    assert!(xml.matches("My own Boxed").count() == 2 && xml.contains("beside "), "{xml}");
    assert_eq!(body(&mut room.views[1]), xml);
    // Someone deletes the box: its text can't be typed in any more.
    room.views[1].layout(&mut host);
    let (page, x, y) = (0..1)
        .find_map(|p| {
            let text = drawn_text(&room.views[1].paint(&mut host, p).items, (0.0, 0.0));
            text.iter().find(|t| t.2.contains("Boxed")).map(|t| (p, t.0 - 10.0, t.1))
        })
        .unwrap();
    click(&mut room.views[1], &mut host, page, x, y).unwrap();
    room.views[1].delete_forward(false);
    room.sync();
    room.views[0].layout(&mut host);
    assert_eq!(room.views[0].story(), StoryId::Body);
    assert!(!body(&mut room.views[0]).contains("txbxContent"));
    room.views[1].undo();
    room.sync();
    assert_eq!(body(&mut room.views[0]).matches("My own Boxed").count(), 2);

    // A picture pasted into the header shows in both, though only one of them pasted it.
    let (x, y, ..) = pictures(&room.views[0].paint(&mut host, 0).items).into_iter().find(|p| p.2 == 60.0).unwrap();
    click(&mut room.views[0], &mut host, 0, x + 5.0, y + 5.0).unwrap();
    let (text, json) = room.views[0].copy();
    room.views[0].edit_header_footer(0, StoryKind::Header);
    room.views[0].paste(&text, Some(&json));
    room.sync();
    for v in &mut room.views {
        assert_eq!(pictures(&v.paint(&mut host, 0).items).len(), 2);
    }
    assert_eq!(saved(&mut room.views[0], "word/header1.xml"), saved(&mut room.views[1], "word/header1.xml"));
    // Two people put a picture in boxes at once: each keeps the one it is.
    room.views[0].exit_header_footer();
    click_text(&mut room.views[1], &mut host, "Boxed");
    room.views[1].move_caret(&mut host, Move::DocEnd, false);
    room.views[1].enter();
    room.sync();
    click_text(&mut room.views[0], &mut host, "Boxed");
    for (i, byte) in [(0, 11), (1, 22)] {
        room.views[i].insert_image(vec![byte], "image/png", 10.0, 10.0);
    }
    room.sync();
    let parts: Vec<Vec<Vec<u8>>> = (0..2)
        .map(|i| {
            let pkg = office_core::opc::Package::read(&room.views[i].save().unwrap()).unwrap();
            let xml = pkg.xml("word/document.xml").unwrap();
            let content = xml.root.descendant(ns::W, "txbxContent").unwrap().clone();
            let mut found = Vec::new();
            super::drawing_edit::each_relation(&mut content.clone(), &mut |id| {
                let part = pkg.target("word/document.xml", pkg.rels("word/document.xml").unwrap().get(id).unwrap()).unwrap();
                found.push(pkg.part(&part).unwrap().to_vec());
            });
            found.sort();
            found
        })
        .collect();
    assert_eq!(parts[0], [[11], [22]]);
    assert_eq!(parts[0], parts[1]);
    // One moves the box as the other types in it, and someone types elsewhere: all of it counts.
    room.views[0].leave_box(true);
    let (page, was) = frame(&mut room.views[0], &mut host).unwrap();
    room.views[1].insert_text("typed meanwhile");
    room.views[0].place_drawing(&mut host, page, (was.0 + 30.0, was.1), (was.2, was.3));
    room.sync();
    assert!(body(&mut room.views[0]).contains("typed meanwhile"));
    assert_eq!(frame(&mut room.views[1], &mut host), None);
    room.views[1].leave_box(true);
    assert!((frame(&mut room.views[1], &mut host).unwrap().1 .0 - was.0 - 30.0).abs() < 0.6);
    room.views[0].set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    room.views[0].insert_text("top ");
    room.sync();
    assert_eq!(body(&mut room.views[0]), body(&mut room.views[1]));
}

/// What an edit does to a drawing in Word 2007's markup is the same whether or not the code that reads
/// all of it is here (`on_demand`): people editing together may differ in that.
#[test]
fn edits_around_old_drawings_do_not_wait_for_their_code() {
    let old = |shape: &str| format!(r#"<w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml">{shape}</w:pict></w:r>"#);
    let there = "position:absolute;width:30pt;height:30pt";
    let shapes = [
        format!(r#"<v:rect style="{there}"/>"#),
        format!(r#"<v:group style="{there}" coordsize="10,10"><v:oval style="width:5;height:5"/></v:group>"#),
        format!(r##"<v:shape type="#_x0000_t136" style="{there}"><v:textpath string="DRAFT"/></v:shape>"##),
        format!(r##"<v:shape type="#_x0000_t15" style="{there}"/>"##),
        // Nothing that's drawn, so it's the text's.
        format!(r##"<v:shape type="#_x0000_t999" style="{there}"/>"##),
        format!(r#"<v:shape style="{there}"><v:imagedata/></v:shape>"#),
        r#"<v:rect style="position:absolute"/>"#.to_string(),
        r#"<v:rect style="width:30pt;height:30pt"/>"#.to_string(),
    ];
    let mut kept = Vec::new();
    for shape in &shapes {
        let source = format!("<w:p><w:r><w:t>before</w:t></w:r>{}<w:r><w:t>after</w:t></w:r></w:p>{}", old(shape), para("next"));
        let edited = |here: bool| {
            let mut v = WordView::open(&doc(&source, "<w:p/>")).unwrap();
            on_demand::set_here(here);
            v.select_all();
            v.insert_text("x");
            v.save().unwrap()
        };
        let (without, with) = (edited(false), edited(true));
        assert_eq!(without, with, "{shape}");
        let pkg = office_core::opc::Package::read(&with).unwrap();
        kept.push(String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap().contains("w:pict"));
    }
    assert_eq!(kept, [true, true, true, true, false, false, false, false]);
}

#[test]
fn typing_in_an_old_box_does_not_wait_for_its_code() {
    let source = format!("<w:p><w:r>{OLD}</w:r></w:p>{}", para("next"));
    let edited = |here: bool| {
        let mut v = WordView::open(&doc(&source, "<w:p/>")).unwrap();
        on_demand::set_here(here);
        v.layout(&mut FixedMeasurer::default());
        v.pick(super::drawing_edit::DrawingId { path: Path::top(0), inline: 0, nth: 0 });
        assert!(v.open_selected());
        v.insert_text(" and\nmore");
        v.set_tracking(true);
        v.insert_text(" tracked");
        v.layout(&mut FixedMeasurer::default());
        v.save().unwrap()
    };
    let with = edited(true);
    assert_eq!(edited(false), with);
    let pkg = office_core::opc::Package::read(&with).unwrap();
    assert!(String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap().contains("Boxed and"));
}

#[test]
fn two_people_paste_different_pictures_at_once() {
    let picture = |x: i64, id: &str| anchored(OVER, &at(("column", x), ("paragraph", 100)), (60, 50), &PICTURE.replace("rIdPic", id));
    let mut pkg = office_core::opc::Package::read(&doc(&(picture(0, "rIdOne") + &picture(200, "rIdTwo")), &para("Header"))).unwrap();
    let mut xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    // (The header has neither.)
    for (name, bytes, id) in [("word/media/q.png", [4, 5, 6], "rIdOne"), ("word/media/r.png", [7, 8, 9], "rIdTwo")] {
        pkg.put(name, bytes.to_vec(), "image/png");
        xml = xml.replace(id, &pkg.relate("word/document.xml", office_core::opc::rels::kind::IMAGE, name).unwrap());
    }
    pkg.replace("word/document.xml", xml.into_bytes()).unwrap();
    let bytes = pkg.to_bytes().unwrap();
    let views: Vec<WordView> = (0..2).map(|_| WordView::open(&bytes).unwrap()).collect();
    let mut room = office_engine::collab::TestRoom::from_views(views);
    let mut host = FixedMeasurer::default();
    for (view, nth) in room.views.iter_mut().zip(0..) {
        let (x, y, ..) = pictures(&view.paint(&mut host, 0).items)[nth];
        click(view, &mut host, 0, x + 5.0, y + 5.0).unwrap();
        let (text, json) = view.copy();
        view.edit_header_footer(0, StoryKind::Header);
        view.paste(&text, Some(&json));
    }
    room.sync();
    for view in &mut room.views {
        let pkg = office_core::opc::Package::read(&view.save().unwrap()).unwrap();
        let mut found = Vec::new();
        for part in pkg.part_names().filter(|n| n.starts_with("word/header") && n.ends_with(".xml")) {
            let rels = pkg.rels(part).unwrap();
            drawings_in(&pkg.xml(part).unwrap().root, &mut |id| {
                found.push(pkg.part(&pkg.target(part, rels.get(id).unwrap()).unwrap()).unwrap().to_vec());
            });
        }
        found.sort();
        assert_eq!(found, [vec![4, 5, 6], vec![7, 8, 9]]);
    }
}

/// The relationship of each picture in some markup.
fn drawings_in(el: &Element, f: &mut dyn FnMut(&str)) {
    if let Some(id) = el.attr_ns(ns::R, "embed") {
        f(id);
    }
    el.elements().for_each(|e| drawings_in(e, f));
}

#[test]
fn two_people_type_in_the_same_paragraph_of_a_box() {
    let source = para("First") + &both(&text_box(20, 100)) + &para("Last");
    let mut room = share(&source, "<w:p/>");
    let mut host = FixedMeasurer::default();
    for v in &mut room.views {
        click_text(v, &mut host, "Boxed");
    }
    let at = |v: &mut WordView, offset: u32| v.set_selection(Selection::caret(Pos::new(Path::top(0), offset)));
    at(&mut room.views[0], 0);
    at(&mut room.views[1], 5);
    room.views[0].insert_text("One ");
    room.views[1].insert_text(" two");
    room.sync();
    // Each goes on where they were.
    room.views[0].insert_text("more ");
    room.views[1].insert_text("!");
    room.sync();
    let (a, b) = (body(&mut room.views[0]), body(&mut room.views[1]));
    assert_eq!(a, b);
    assert_eq!(a.replace("</w:t></w:r><w:r><w:t xml:space=\"preserve\">", "").matches("One more Boxed two!").count(), 2, "{a}");
    // One makes a paragraph above: the other one's caret goes down with its text.
    at(&mut room.views[0], 4);
    room.views[0].enter();
    room.sync();
    room.views[1].insert_text("?");
    assert!(body(&mut room.views[1]).contains("two!?"), "{}", body(&mut room.views[1]));
    room.views[0].backspace(false);
    room.sync();
    // In the middle of a word, in the same place, and over what the other one changed.
    for (one, two) in [((6, "x"), (12, "y")), ((9, "here"), (9, "there")), ((9, "same"), (9, "same")), ((0, "a\nb"), (14, "c"))] {
        let (kept, was) = (body(&mut room.views[0]), room.views[0].revisions().len());
        for (v, (offset, text)) in room.views.iter_mut().zip([one, two]) {
            at(v, offset);
            v.insert_text(text);
        }
        room.sync();
        let (a, b) = (body(&mut room.views[0]), body(&mut room.views[1]));
        assert_eq!(a, b, "{one:?} {two:?}");
        assert_eq!(a.matches("txbxContent").count(), kept.matches("txbxContent").count());
        assert_eq!(room.views[0].revisions().len(), was);
        let letters = |xml: &str| {
            xml.split("<w:t").skip(1).filter_map(|t| t.split_once('>')?.1.split_once("</w:t>")).map(|t| t.0.len()).sum::<usize>()
        };
        let typed = one.1.replace('\n', "").len() + two.1.len();
        assert_eq!(letters(&a), letters(&kept) + 2 * typed, "{one:?} {two:?}");
    }
}

/// Beside a tab, in a link and with changes tracked, by two people of the same name or not.
#[test]
fn what_two_people_type_at_once_beside_other_markup_is_kept() {
    let tab = "<w:p><w:r><w:t>Bo</w:t><w:tab/><w:t>xed</w:t></w:r></w:p>";
    let link = r#"<w:p><w:hyperlink w:anchor="here"><w:r><w:t>Boxed</w:t></w:r></w:hyperlink></w:p>"#;
    let count = |xml: &str, what: &str| xml.matches(what).count();
    for (inside, click_on, tracked) in
        [(tab, "xed", false), (link, "Boxed", false), (&para("Boxed"), "Boxed", true), (link, "Boxed", true), (tab, "xed", true)]
    {
        for names in [["Me", "Me"], ["Me", "You"]] {
            for (places, letters) in [([1, 4], ["q", "z"]), ([2, 2], ["q", "z"]), ([2, 2], ["q", "q"]), ([1, 4], ["q", "q"])] {
                let what = format!("{inside} {tracked} {names:?} {places:?} {letters:?}");
                let newer = text_box(20, 100).replace(&para("Boxed"), inside);
                assert!(newer.contains(inside));
                let source = para("First")
                    + &both(&newer).replace(
                        r#"<w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox>"#,
                        &format!("{inside}</w:txbxContent></v:textbox>"),
                    );
                let mut room = share(&source, "<w:p/>");
                let mut host = FixedMeasurer::default();
                let was = body(&mut room.views[0]);
                for i in 0..2 {
                    let v = &mut room.views[i];
                    v.set_author(names[i]);
                    click_text(v, &mut host, click_on);
                    if tracked {
                        v.set_tracking(true);
                    }
                }
                room.sync();
                for (v, (at, text)) in room.views.iter_mut().zip(places.into_iter().zip(letters)) {
                    v.set_selection(Selection::caret(Pos::new(Path::top(0), at)));
                    v.insert_text(text);
                }
                room.sync();
                let (a, b) = (body(&mut room.views[0]), body(&mut room.views[1]));
                assert_eq!(a, b, "{what}");
                // (In both versions of the markup.)
                let typed: usize = ["q", "z"].iter().map(|l| count(&a, l) - count(&was, l)).sum();
                assert!(typed == 4 && letters.iter().all(|l| a.contains(l)), "{what}: {a}");
                for same in ["<w:tab/>", "<w:hyperlink "] {
                    assert_eq!(count(&a, same), count(&was, same), "{what}: {a}");
                }
                assert_eq!(count(&a, "<w:ins "), if tracked { 4 } else { 0 }, "{what}: {a}");
                assert_eq!(count(&a, r#"w:author="You""#), if tracked && names[1] == "You" { 2 } else { 0 }, "{what}: {a}");
                assert!((0..2).all(|i| room.views[i].collab_lost().as_array().unwrap().is_empty()), "{what}");
                room.views[0].resolve_revisions(false);
                assert!(!tracked || !body(&mut room.views[0]).contains("q<"), "{what}");
            }
        }
    }
}

#[test]
fn text_in_a_box_is_typed_deleted_and_formatted_at_once() {
    let source = para("First") + &text_box(20, 100) + &para("Last");
    let pick = |v: &mut WordView, from: u32, to: u32| {
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), from), focus: Pos::new(Path::top(0), to) })
    };
    type Edit = fn(&mut WordView);
    let (delete, bold): (Edit, Edit) = (|v| v.backspace(false), |v| v.toggle(Toggle::Bold));
    let (typed, enter): (Edit, Edit) = (|v| v.insert_text("!"), |v| v.enter());
    let (middle, right): (Edit, Edit) = (|v| v.align("center"), |v| v.align("right"));
    // What each does to which letters of "Boxed", and what's there then, with what's bold in brackets.
    for (one, two, want) in [
        ((0, 3, delete), (5, 5, typed), "ed!"),
        ((0, 4, delete), (2, 2, typed), "!d"),
        ((0, 3, delete), (2, 4, delete), "d"),
        ((0, 5, bold), (2, 2, typed), "[Bo]![xed]"),
        ((0, 5, bold), (1, 3, delete), "[Bed]"),
        ((0, 3, bold), (0, 0, middle), "[Box]ed"),
        ((5, 5, enter), (0, 0, middle), "Boxed|"),
        ((2, 2, enter), (4, 4, typed), "Bo|xe!d"),
        ((2, 2, enter), (0, 0, middle), "Bo|xed"),
        ((0, 0, middle), (0, 0, right), "Boxed"),
        ((0, 5, delete), (3, 3, typed), "!"),
    ] {
        for (one, two) in [(one, two), (two, one)] {
            let mut room = share(&source, "<w:p/>");
            let mut host = FixedMeasurer::default();
            for (v, (from, to, edit)) in room.views.iter_mut().zip([one, two]) {
                click_text(v, &mut host, "Boxed");
                pick(v, from, to);
                edit(v);
            }
            room.sync();
            let (a, b) = (body(&mut room.views[0]), body(&mut room.views[1]));
            assert_eq!(a, b, "{want}");
            let inside = a.split_once("<w:txbxContent>").unwrap().1.split_once("</w:txbxContent>").unwrap().0;
            let mut got = String::new();
            for p in inside.split("</w:p>").filter(|p| p.contains("<w:p")) {
                got += if got.is_empty() { "" } else { "|" };
                for r in p.split("<w:r>").skip(1).filter(|r| r.contains("<w:t")) {
                    let text = r.split_once("<w:t").unwrap().1.split_once('>').unwrap().1.split_once('<').unwrap().0;
                    got += &if r.contains("<w:b/>") { format!("[{text}]") } else { text.to_string() };
                }
            }
            assert_eq!(got.replace("][", ""), want, "{inside}");
            let centered = inside.contains("<w:jc ");
            assert_eq!(centered, [one, two].iter().any(|e| (e.0, e.1) == (0, 0)), "{inside}");
        }
    }
}

#[test]
fn a_picture_turned_by_two_people_is_turned_once() {
    let picture = anchored(OVER, &at(("column", 20), ("paragraph", 100)), (100, 50), PICTURE);
    let mut room = share(&(picture + &para("next")), "<w:p/>");
    let mut host = FixedMeasurer::default();
    for (v, by) in room.views.iter_mut().zip([30.0, 60.0]) {
        click(v, &mut host, 0, 121.0, 225.0).unwrap();
        v.turn_drawing(by);
    }
    room.sync();
    let (a, b) = (body(&mut room.views[0]), body(&mut room.views[1]));
    assert_eq!(a, b);
    assert_eq!((a.matches("<a:xfrm").count(), a.matches("rot=").count()), (1, 1), "{a}");
}

#[test]
fn nothing_typed_in_a_box_at_once_gets_lost() {
    let source = para("First") + &both(&text_box(20, 100)) + &para("Last");
    let letters = |xml: &str| {
        xml.split("<w:t").skip(1).filter_map(|t| t.split_once('>')?.1.split_once("</w:t>")).map(|t| t.0.chars().count()).sum::<usize>()
    };
    // (Then with deleting and formatting too, where both copies only have to be the same.)
    super::layout_tests::on_seeds((1..=120).flat_map(|s| [(s, false), (s, true)]).collect(), |seed, more| {
        let mut next = super::layout_tests::random(seed);
        let mut room = share(&source, "<w:p/>");
        let mut host = FixedMeasurer::default();
        for v in &mut room.views {
            click_text(v, &mut host, "Boxed");
        }
        let mut want = letters(&body(&mut room.views[0]));
        for round in 0..8 {
            for (who, v) in room.views.iter_mut().enumerate() {
                for _ in 0..next(3) {
                    let blocks = v.blocks(v.story());
                    let path = Path::top(next(blocks.len() as u32));
                    let len = pos::para(blocks, &path).map_or(0, office_engine::text::len);
                    v.set_selection(Selection::caret(Pos::new(path, next(len + 1))));
                    if more && next(2) == 0 {
                        let end = Pos::new(v.selection().focus.path.clone(), next(len + 1));
                        v.set_selection(Selection { anchor: end, ..v.selection().clone() });
                        match next(3) {
                            0 => v.toggle(Toggle::Bold),
                            1 => v.align(["center", "right"][who]),
                            _ => v.backspace(false),
                        }
                        continue;
                    }
                    let text = ["a", "bc", "def ", "\n"][next(4) as usize];
                    if text == "\n" {
                        v.enter();
                    } else {
                        v.insert_text(text);
                        // (In both versions of the markup.)
                        want += 2 * text.len();
                    }
                }
            }
            room.sync();
            let (a, b) = (body(&mut room.views[0]), body(&mut room.views[1]));
            assert_eq!(a, b, "seed {seed}, round {round}");
            assert!(more || letters(&a) == want, "seed {seed}, round {round}: {a}");
        }
    });
}

#[test]
fn a_drawing_is_turned_in_every_version_of_its_markup() {
    let picture = anchored(OVER, &at(("column", 20), ("paragraph", 100)), (100, 50), PICTURE);
    for (what, source, writes) in [
        ("new", text_box(20, 100), vec![r#"rot="5400000""#]),
        ("both", both(&text_box(20, 100)), vec![r#"rot="5400000""#, "rotation:90"]),
        ("old", format!("<w:p><w:r>{OLD}</w:r></w:p>"), vec!["rotation:90"]),
        ("picture", picture, vec![r#"rot="5400000""#]),
    ] {
        let (mut v, mut host) = open(&(source + &para("next")), "<w:p/>");
        let was = body(&mut v);
        let place = click(&mut v, &mut host, 0, 121.0, 225.0).unwrap();
        v.turn_drawing(450.0);
        let DrawingBox(_, x, y, w, h, rot, _) = v.overlay_core(&mut host).drawing.unwrap();
        // About its middle: its box stays where it is.
        assert_eq!(((x, y, w, h), rot), (place, 90.0), "{what}");
        let xml = body(&mut v);
        assert!(writes.iter().all(|s| xml.contains(s)), "{what}: {xml}");
        // (Word doesn't open it otherwise.)
        assert!(xml.find("<a:xfrm").zip(xml.find("<a:prstGeom")).is_none_or(|(place, look)| place < look), "{what}: {xml}");
        // It's clicked where it shows now, which is taller.
        v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
        assert!(click(&mut v, &mut host, 0, 147.0, 252.0).is_some() || v.state().text_box, "{what}");
        v.leave_box(false);
        assert_eq!(click(&mut v, &mut host, 0, 121.0, 225.0), None, "{what}");
        v.undo();
        assert_eq!(body(&mut v), was, "{what}");
    }
    // Text goes around what it covers now.
    let float = square(anchored(OVER, &at(("column", 100), ("paragraph", 0)), (100, 40), &shape(BOX, "", "")));
    let source = float.replacen("</w:p>", &format!("<w:r><w:t>{}</w:t></w:r></w:p>", "word ".repeat(150)), 1);
    let (mut v, mut host) = open(&source, "<w:p/>");
    click(&mut v, &mut host, 0, 201.0, 120.0).unwrap();
    v.turn_drawing(90.0);
    let lines = drawn_text(&v.paint(&mut host, 0).items, (0.0, 0.0));
    // (From 230 to 270 across, and down to 170.)
    let beside: Vec<_> = lines.iter().filter(|t| t.1 < 165.0).collect();
    assert!(beside.iter().any(|t| t.0 >= 270.0 && t.0 < 275.0) && beside.iter().all(|t| t.0 < 230.0 || t.0 >= 270.0), "{beside:?}");
}

/// People type the same letters in a box on connections of different speeds.
#[test]
fn nothing_typed_in_a_box_on_slow_connections_gets_lost() {
    let source = para("First") + &both(&text_box(20, 100)) + &para("Last");
    let letters = |xml: &str| {
        xml.split("<w:t").skip(1).filter_map(|t| t.split_once('>')?.1.split_once("</w:t>")).map(|t| t.0.chars().count()).sum::<usize>()
    };
    let bytes = doc(&source, "<w:p/>");
    super::layout_tests::on_seeds((1..=30).flat_map(|s| [(s, false), (s, true)]).collect(), |seed, three| {
        let mut next = super::layout_tests::random(seed);
        let mut host = FixedMeasurer::default();
        let mut views: Vec<WordView> = (0..if three { 3 } else { 2 }).map(|_| WordView::open(&bytes).unwrap()).collect();
        for v in &mut views {
            v.layout(&mut host);
            click_text(v, &mut host, "Boxed");
        }
        let mut want = letters(&body(&mut views[0]));
        let mut room = office_engine::collab::TestRoom::from_views(views);
        let mut net = office_engine::collab::TestNet::new(&[0.1, 60.0, 250.0][..room.views.len()]);
        for _ in 0..16 {
            net.until(&mut room, net.now + f64::from(next(150)));
            let who = next(room.views.len() as u32) as usize;
            let v = &mut room.views[who];
            let blocks = v.blocks(v.story());
            let path = Path::top(next(blocks.len() as u32));
            let len = pos::para(blocks, &path).map_or(0, office_engine::text::len);
            v.set_selection(Selection::caret(Pos::new(path, next(len + 1))));
            let text = ["a", "a", "aa", "b", ""][next(5) as usize];
            if text.is_empty() {
                v.enter();
            } else {
                v.insert_text(text);
                want += 2 * text.len();
            }
            net.flush(&mut room, who);
        }
        net.settle(&mut room);
        let a = body(&mut room.views[0]);
        for v in &mut room.views[1..] {
            assert_eq!(body(v), a, "seed {seed}");
        }
        assert_eq!(letters(&a), want, "seed {seed}: {a}");
    });
}

#[test]
fn text_an_agent_deleted_in_a_box_and_a_person_put_back_is_there_once() {
    let mut room = share(&(para("First") + &text_box(20, 100)), "<w:p/>");
    let mut host = FixedMeasurer::default();
    room.views[0].collab_watch("c1");
    for v in &mut room.views {
        click_text(v, &mut host, "Boxed");
    }
    let at = |from, to| Selection { anchor: Pos::new(Path::top(0), from), focus: Pos::new(Path::top(0), to) };
    room.views[1].set_selection(at(1, 3));
    room.views[1].backspace(false);
    room.sync();
    room.views[0].set_selection(at(1, 1));
    room.views[0].insert_text("ox");
    room.sync();
    room.views[0].collab_undo("c1", 0, false);
    room.sync();
    for v in &mut room.views {
        let xml = body(v).replace("</w:t></w:r><w:r><w:t xml:space=\"preserve\">", "");
        assert!(xml.contains(">Boxed<"), "{xml}");
    }
}
