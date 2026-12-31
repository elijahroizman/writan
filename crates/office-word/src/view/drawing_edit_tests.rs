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

/// Two copies of a shared document, and the relay between them.
fn share(body: &str, header: &str) -> office_engine::collab::TestRoom<WordView> {
    let bytes = doc(body, header);
    let mut views: Vec<WordView> = (0..2).map(|_| WordView::open(&bytes).unwrap()).collect();
    views.iter_mut().for_each(|v| v.layout(&mut FixedMeasurer::default()));
    office_engine::collab::TestRoom::from_views(views)
}

/// A picture put in a box goes to the others as part of the box, and can be copied out of it again.
#[test]
fn a_picture_copied_out_of_a_box_reaches_everyone() {
    let mut room = share(&(para("First") + &both(&text_box(20, 100)) + &para("Last")), &para("Header"));
    let mut host = FixedMeasurer::default();
    // Two changes wait as it's put in, and the first of them goes before it.
    for (at, text) in [(0, "a"), (2, "b")] {
        let v = &mut room.views[0];
        v.set_selection(Selection::caret(Pos::new(Path::top(at), 0)));
        v.insert_text(text);
        room.send(0);
    }
    let v = &mut room.views[0];
    click_text(v, &mut host, "Boxed");
    v.insert_image(vec![7, 7], "image/png", 10.0, 10.0);
    v.select_all();
    let (text, json) = v.copy();
    v.leave_box(true);
    room.sync();
    let v = &mut room.views[0];
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.paste(&text, Some(&json));
    room.sync();
    assert_eq!(body(&mut room.views[0]), body(&mut room.views[1]));
    let pkg = office_core::opc::Package::read(&room.views[1].save().unwrap()).unwrap();
    assert!(pkg.part_names().any(|p| p.starts_with("word/media/") && pkg.part(p).unwrap() == [7, 7]));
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
                let source = para("First") + &both(&text_box(20, 100)).replace(&para("Boxed"), inside);
                assert_eq!(count(&source, inside), 2);
                let mut room = share(&source, "<w:p/>");
                let mut host = FixedMeasurer::default();
                let was = body(&mut room.views[0]);
                for (v, name) in room.views.iter_mut().zip(names) {
                    v.set_author(name);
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
                assert!(room.views.iter().all(|v| v.collab_lost().as_array().unwrap().is_empty()), "{what}");
            }
        }
    }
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

/// Alt text is read, written and cleared on a drawing, in the version for older Words too, and on a
/// picture in the text, and the rest of the file stays.
#[test]
fn alt_text_is_written_as_word_writes_it() {
    use office_core::drawing::AltText;
    let alt = |text: &str, decorative| AltText { text: text.into(), decorative };
    let (mut v, _) = open(
        &(para("First") + &both(&text_box(20, 100)) + &para("Last"))
            .replace("<wp:wrapNone/>", r#"<wp:wrapNone/><wp:docPr id="7" name="Box 6"/>"#),
        "",
    );
    assert_eq!(v.alt_text(), None, "text has none");
    assert!(pick_first(&mut v));
    let was = body(&mut v);
    assert_eq!(v.alt_text(), Some(alt("", false)));
    v.set_alt_text(&alt("  A box of tea ", false));
    let xml = body(&mut v);
    assert_eq!((xml.matches(r#"descr="A box of tea""#).count(), xml.matches(r#" alt="A box of tea""#).count()), (1, 1), "{xml}");
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    pick_first(&mut again);
    assert_eq!(again.alt_text(), Some(alt("A box of tea", false)));
    v.set_alt_text(&alt("A box of tea", true));
    let xml = body(&mut v);
    assert!(xml.contains("decorative") && !xml.contains("A box of tea"), "{xml}");
    assert_eq!(v.alt_text(), Some(alt("", true)));
    v.undo();
    assert_eq!(v.alt_text(), Some(alt("A box of tea", false)));
    v.set_alt_text(&alt("", false));
    assert_eq!(body(&mut v), was, "cleared, it's as it was");

    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.insert_image(vec![0u8; 4], "image/png", 10.0, 10.0);
    let end = v.selection().focus.offset;
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), end) });
    for want in [alt("", true), alt("A dog", false)] {
        v.set_alt_text(&want);
        assert_eq!(v.state().alt, Some(want.clone()));
        let mut again = WordView::open(&v.save().unwrap()).unwrap();
        again.set_selection(v.selection().clone());
        assert_eq!(again.alt_text(), Some(want));
        // One read from a file changes too.
        again.set_alt_text(&alt("Two dogs", false));
        assert!(body(&mut again).contains(r#"descr="Two dogs""#));
    }

    // Word can say it in the picture too, which then goes along.
    let mark = r#"<a:extLst><a:ext uri="{C183D7F6-B498-43B3-948B-1728B52AA6E4}"><adec:decorative xmlns:adec="http://schemas.microsoft.com/office/drawing/2017/decorative" val="1"/></a:ext></a:extLst>"#;
    let picture = |props: &str| PICTURE.replace("<pic:pic>", &format!("<pic:pic><pic:nvPicPr>{props}</pic:nvPicPr>"));
    let marked = picture(&format!(r#"<pic:cNvPr id="1" name="P">{mark}</pic:cNvPr>"#));
    let floating = anchored(OVER, &at(("column", 20), ("paragraph", 100)), (200, 200), &marked);
    let inline = |docpr: &str, picture: &str| {
        format!(
            r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="95250" cy="95250"/>{docpr}<a:graphic>{picture}</a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        )
    };
    let docpr = format!(r#"<wp:docPr id="1" name="P">{mark}</wp:docPr>"#);
    // An object takes three bytes in the text.
    let whole = Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) };
    for source in [inline(&docpr, &marked), floating.replace("<a:graphic>", &format!("{docpr}<a:graphic>"))] {
        let (mut v, _) = open(&source, "");
        v.set_selection(whole.clone());
        v.pick_selected();
        assert_eq!((v.alt_text(), v.alt_texts(&Path::top(0))), (Some(alt("", true)), vec![vec![serde_json::json!(alt("", true))]]));
        v.set_alt_text(&alt("A dog", false));
        let xml = body(&mut v);
        assert!(!xml.contains("decorative") && xml.contains(r#"descr="A dog""#), "{xml}");
    }
    // What only the picture says stays until its alt text changes.
    let (mut v, _) = open(&inline(r#"<wp:docPr id="1" name="P"/>"#, &picture(r#"<pic:cNvPr id="1" name="P" descr="Old words"/>"#)), "");
    v.set_selection(whole.clone());
    v.set_image_size(95_250, 190_500);
    assert!(body(&mut v).contains("Old words"));

    // A shape from an older Word has no way to be decorative.
    let (mut v, _) = open(&format!("<w:p><w:r>{OLD}</w:r></w:p>"), "");
    v.set_selection(whole);
    v.pick_selected();
    v.set_alt_text(&alt("A box", false));
    v.set_alt_text(&alt("", true));
    assert!(!v.state().decorates && v.alt_text() == Some(alt("A box", false)));
}

#[test]
fn alt_text_goes_on_tables_and_on_each_drawing_of_a_run() {
    use office_core::drawing::AltText;
    let alt = |text: &str| AltText { text: text.into(), decorative: false };
    let table = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblCaption w:val="Old title"/></w:tblPr><w:tblGrid><w:gridCol w:w="1200"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let (mut v, _) = open(&(table.to_string() + &para("after")), "");
    let was = body(&mut v);
    let cell = Path(vec![0, 0, 0, 0]);
    v.set_selection(Selection::caret(Pos::new(cell.clone(), 2)));
    assert_eq!((v.alt_text(), v.state().decorates), (Some(alt("")), false));
    v.set_alt_text(&alt(" What it costs "));
    assert!(body(&mut v).contains(r#"<w:tblCaption w:val="Old title"/><w:tblDescription w:val="What it costs"/></w:tblPr>"#));
    assert_eq!(v.selection().focus, Pos::new(cell.clone(), 2));
    assert_eq!(WordView::open(&v.save().unwrap()).unwrap().table_alt_text(&cell), Some(alt("What it costs")));
    v.set_alt_text(&alt(""));
    assert_eq!(body(&mut v), was);
    v.undo();
    assert_eq!(v.alt_text(), Some(alt("What it costs")));
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    assert_eq!(v.alt_text(), None);

    let inner = |s: String| s[s.find("<w:drawing>").unwrap()..s.find("</w:drawing>").unwrap() + "</w:drawing>".len()].to_string();
    let named = |id: u8| {
        inner(text_box(20 * id as i64, 100)).replace("<wp:wrapNone/>", &format!(r#"<wp:wrapNone/><wp:docPr id="{id}" name="Box"/>"#))
    };
    let (mut v, _) = open(&format!("<w:p><w:r>{}{}</w:r></w:p>", named(1), named(2)), "");
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    v.pick_anchored(1);
    v.set_alt_text(&alt("The second"));
    assert_eq!(v.alt_texts(&Path::top(0)), [[serde_json::json!(alt("")), serde_json::json!(alt("The second"))]]);
    v.pick_anchored(2);
    assert_eq!(v.alt_text(), None, "there's no third");
}

/// Selects the drawing in the first paragraph that has one.
fn pick_first(v: &mut WordView) -> bool {
    let at = |b: &Block| match b {
        Block::Paragraph(p) => p.content.iter().position(|i| matches!(i, Inline::Raw { xml } if super::drawings::count(xml) > 0)),
        _ => None,
    };
    let Some((block, inline)) = v.body().iter().enumerate().find_map(|(i, b)| Some((i as u32, at(b)?))) else { return false };
    v.pick(DrawingId { path: Path::top(block), inline, nth: 0 });
    true
}

/// Paints the first drawing of `to` with what's copied from the first of `from`, and gives its paragraph.
fn painted(from: &str, to: &str) -> (WordView, String) {
    let (mut v, _) = open(from, "");
    assert!(pick_first(&mut v));
    let look = v.copy_format().unwrap();
    let (mut v, _) = open(to, "");
    let was = body(&mut v);
    assert!(pick_first(&mut v));
    assert!(v.paint_format(&look, true));
    let xml = body(&mut v);
    assert!(v.selected_drawing().is_some());
    v.undo();
    assert_eq!(body(&mut v), was);
    v.redo();
    (v, xml)
}

/// A shape with this look.
fn looking(props: &str, style: &str) -> String {
    text_box(20, 100).replace(BOX, &format!(r#"<a:prstGeom prst="rect"/>{props}"#)).replace("</wps:spPr>", &format!("</wps:spPr>{style}"))
}

const LOOKS: &str = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="112233"/></a:gs><a:gs pos="100000"><a:srgbClr val="445566"/></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill><a:ln w="38100"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill><a:prstDash val="dash"/></a:ln><a:effectLst><a:outerShdw dist="25400" dir="0"><a:srgbClr val="FF0000"/></a:outerShdw></a:effectLst>"#;

#[test]
fn the_painter_gives_a_shape_anothers_look_in_both_of_its_versions() {
    let (_, xml) = painted(&looking(LOOKS, ""), &both(&looking(r#"<a:solidFill><a:srgbClr val="999999"/></a:solidFill>"#, "")));
    let (new, old) = xml.split_once("<mc:Fallback>").unwrap();
    assert!(new.contains(LOOKS) && !new.contains("999999") && new.contains("Boxed"), "{new}");
    for part in [
        r##"fillcolor="#112233""##,
        r##"color2="#445566""##,
        r#"type="gradient""#,
        r##"strokecolor="#00ff00""##,
        r#"strokeweight="3pt""#,
        r#"dashstyle="dash""#,
        r#"offset="2pt,0pt""#,
        "margin-left:15pt",
        "Boxed",
    ] {
        assert!(old.contains(part), "{part}: {old}");
    }
    // What a theme's style gives goes along as that, and as colors for older Words.
    let style = r#"<wps:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:srgbClr val="ABCDEF"/></a:fillRef><a:effectRef idx="0"/><a:fontRef idx="minor"/></wps:style>"#;
    let (_, xml) = painted(&looking("", style), &both(&looking("", "")));
    assert!(xml.contains(r#"<a:fillRef idx="1"><a:srgbClr val="ABCDEF"/>"#) && xml.contains(r##"fillcolor="#abcdef""##), "{xml}");
}

#[test]
fn the_painter_reaches_old_shapes_groups_and_pictures() {
    let old = format!("<w:p><w:r>{OLD}</w:r></w:p>").replace("<v:rect ", r##"<v:rect fillcolor="#ff8800" strokeweight="2pt" "##);
    // From an old shape, on a new one and back.
    let (_, xml) = painted(&old, &looking("", ""));
    assert!(xml.contains(r#"<a:solidFill><a:srgbClr val="FF8800"/></a:solidFill><a:ln w="25400">"#), "{xml}");
    let (mut v, xml) = painted(&looking(LOOKS, ""), &old);
    assert!(xml.contains(r##"fillcolor="#112233""##) && !xml.contains("ff8800"), "{xml}");
    assert!(pick_first(&mut v) && v.copy_format().unwrap().contains("445566"));
    // Every shape in a group; a picture has no fill to take.
    let shape = |id: u8| format!(r#"<wps:wsp><wps:cNvPr id="{id}" name="S"/><wps:cNvSpPr/><wps:spPr/><wps:bodyPr/></wps:wsp>"#);
    let group = |inner: &str| {
        let data = format!(
            r#"<a:graphicData uri="g"><wpg:wgp xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wpg:grpSpPr/>{inner}</wpg:wgp></a:graphicData>"#
        );
        anchored(OVER, &at(("column", 20), ("paragraph", 100)), (200, 200), &data)
    };
    let (_, xml) = painted(&looking(LOOKS, ""), &group(&(shape(1) + &shape(2))));
    assert_eq!(xml.matches("112233").count(), 2, "{xml}");
    let floating =
        anchored(OVER, &at(("column", 20), ("paragraph", 100)), (200, 200), &PICTURE.replace("</pic:pic>", "<pic:spPr/></pic:pic>"));
    let (_, xml) = painted(&looking(LOOKS, ""), &floating);
    assert!(xml.contains("00FF00") && !xml.contains("112233") && xml.contains("r:embed"), "{xml}");
}

#[test]
fn a_picture_in_the_text_takes_a_line_and_shows_it() {
    let (mut v, _) = open(&looking(LOOKS, ""), "");
    pick_first(&mut v);
    let look = v.copy_format().unwrap();
    // One just put in, before it has markup of its own, and the same one from the file.
    let (mut v, mut host) = open(&para(""), "");
    v.insert_image(vec![0u8; 4], "image/png", 40.0, 30.0);
    let whole = Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) };
    v.set_selection(whole.clone());
    let plain = v.copy_format().unwrap();
    assert!(v.paint_format(&look, false));
    let line = r#"<a:ln w="38100"><a:solidFill><a:srgbClr val="00FF00"/>"#;
    let xml = body(&mut v);
    assert!(xml.contains(line) && xml.contains(r#"<a:prstGeom prst="rect">"#) && !xml.contains("112233"), "{xml}");
    let shows_color = |v: &mut WordView, host: &mut FixedMeasurer, hex: &str| {
        serde_json::to_string(&v.paint(host, 0).items).unwrap().to_lowercase().contains(hex)
    };
    let shows = |v: &mut WordView, host: &mut FixedMeasurer| {
        serde_json::to_string(&v.paint(host, 0).items).unwrap().to_lowercase().contains("#00ff00")
    };
    assert!(shows(&mut v, &mut host));
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    assert!(shows(&mut again, &mut host));
    again.set_selection(whole);
    assert!(again.paint_format(&plain, true));
    assert!(!body(&mut again).contains("00FF00") && !shows(&mut again, &mut host));
    // A line from the theme is spelled out: a picture's markup has no place for a style.
    let style = r#"<wps:style><a:lnRef idx="2"><a:srgbClr val="ABCDEF"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"/><a:fontRef idx="minor"/></wps:style>"#;
    let floating =
        anchored(OVER, &at(("column", 20), ("paragraph", 100)), (200, 200), &PICTURE.replace("</pic:pic>", "<pic:spPr/></pic:pic>"));
    let (_, xml) = painted(&looking("", style), &floating);
    assert!(xml.contains(r#"<a:srgbClr val="ABCDEF"/>"#) && !xml.contains("lnRef") && !xml.contains("pic:style"), "{xml}");
    let (mut v, _) = open(&looking("", style), "");
    pick_first(&mut v);
    let themed = v.copy_format().unwrap();
    assert!(again.paint_format(&themed, false) && shows_color(&mut again, &mut host, "#abcdef"));
    // Text isn't a drawing, nor the other way round.
    again.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    assert!(!again.paint_format(&look, false));
}

#[test]
fn a_picture_is_asked_about_without_clicking() {
    let picture = |attrs: &str, x| anchored(attrs, &at(("column", x), ("paragraph", 100)), (120, 60), PICTURE);
    let inline = format!(
        r#"<w:p><w:r><w:t>before </w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1143000" cy="571500"/><wp:docPr id="1" name="P"/><a:graphic>{PICTURE}</a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    );
    let lines = (0..12).map(|i| para(&format!("line {i} of the text"))).collect::<String>();
    let behind = r#"behindDoc="1""#;
    let two_pages = para("one") + r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"# + &para("two");
    // A header has a picture in its text, and one behind its text.
    let header = inline.clone()
        + &anchored(behind, &at(("column", 150), ("paragraph", 0)), (120, 60), PICTURE)
        + &para("over the picture, a line that goes on past it").repeat(3);
    let mut pictures = 0;
    for (body, header, page, start) in [
        (inline.clone() + &text_box(300, 100), "", 0, ""),
        (inline + &text_box(300, 100), "", 0, "box"),
        (picture(OVER, 20) + &text_box(200, 100) + &lines, "", 0, ""),
        (picture(OVER, 20) + &text_box(200, 100) + &lines, "", 0, "box"),
        (picture(behind, 20) + &text_box(60, 110) + &lines, "", 0, ""),
        (picture(behind, 20) + &text_box(60, 110) + &lines, "", 0, "box"),
        // The header is being edited on the first page, and is on the second too.
        (two_pages, &*header, 1, "header"),
    ] {
        let mut here = 0;
        for (x, y) in (0..24).flat_map(|i| (0..19).map(move |j| (100.0 + 20.0 * i as f64, 42.0 + 16.0 * j as f64))) {
            let (mut v, mut host) = open(&body, header);
            match start {
                "box" => click_text(&mut v, &mut host, "Boxed"),
                "header" => assert!(v.edit_header_footer(0, StoryKind::Header)),
                _ => {}
            }
            let state = |v: &WordView| (v.story, v.story_page, v.selection().clone(), v.open.is_some());
            let was = state(&v);
            let over = v.over_picture(&mut host, page, x, y);
            assert_eq!(state(&v), was, "asking changes nothing");
            v.click(&mut host, page, x, y, false, 1);
            assert_eq!(over, v.state().image.is_some(), "{start} at {x}, {y} in {body}");
            here += over as usize;
        }
        assert!(here > 0, "{start} in {body}");
        pictures += here;
    }
    assert!(pictures > 60, "{pictures}");
}
