//! Wrapping, looks, new shapes and shapes in a group: what changing them does to the file.

use office_engine::collab::TestRoom;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};
use serde_json::{json, Value};

use super::drawing_tests::{anchored, at, boxed, doc, para, shape, BOX, OVER};
use super::*;

fn open(body: &str) -> (WordView, FixedMeasurer) {
    let mut v = WordView::open(&doc(body, "<w:p/>")).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    (v, host)
}

fn body(v: &mut WordView) -> String {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
}

fn act(v: &mut WordView, draft: Value) -> bool {
    on_demand::change_shape(v, &mut FixedMeasurer::default(), &draft)
}

fn info(v: &WordView) -> Value {
    on_demand::shape_info(v).map_or(Value::Null, |i| serde_json::from_str(&i).unwrap())
}

fn frame(v: &mut WordView) -> Option<DrawingBox> {
    v.overlay_core(&mut FixedMeasurer::default()).drawing
}

fn wrap(to: &str) -> Value {
    json!({ "do": "wrap", "to": to })
}

/// A 1 × 1 picture.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\rIDATx\x9cc\xf8\xcf\xc0\xf0\x1f\0\x05\0\x01\xff\x89\x99=\x1d\0\0\0\0IEND\xaeB`\x82";

fn with_picture() -> WordView {
    let (mut v, _) = open(&(para("Some text before") + &para("and after")));
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
    v.insert_image(PNG, "image/png", 80.0, 40.0);
    let at = v.selection().focus.offset;
    let end = |o| Pos::new(Path::top(0), o);
    v.set_selection(Selection { anchor: end(at - 3), focus: end(at) });
    v
}

#[test]
fn a_picture_in_the_text_floats_and_goes_back() {
    let mut v = with_picture();
    assert_eq!((&info(&v)["kind"], &info(&v)["wrap"]), (&json!("picture"), &json!("inline")));
    let before = body(&mut v);
    let there = v.object_box(&mut FixedMeasurer::default(), &Path::top(0), 1).unwrap();
    assert!(act(&mut v, wrap("square")));
    // It stays where it was on the page, and selected.
    let DrawingBox(page, x, y, w, h, _, kind) = frame(&mut v).unwrap();
    assert!((x - there.1).abs() < 1.0 && (y - there.2).abs() < 1.0, "{x} {y} {there:?}");
    assert!((page, w, h) == (0, 80.0, 40.0) && kind.floating && kind.picture);
    let xml = body(&mut v);
    assert!(xml.contains(r#"<wp:wrapSquare wrapText="bothSides"/><wp:docPr "#), "{xml}");
    assert!(xml.contains(r#"relativeFrom="column""#) && xml.contains(r#"behindDoc="0""#));
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let rels = pkg.rels("word/document.xml").unwrap();
    let id = xml.split("r:embed=\"").nth(1).unwrap().split('"').next().unwrap();
    assert_eq!(rels.get(id).unwrap().rel_type, "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image");
    assert_eq!(pkg.part(&pkg.target("word/document.xml", rels.get(id).unwrap()).unwrap()).unwrap(), PNG);

    // Each way, from one to the next.
    for (to, has) in [
        ("tight", r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon edited="0"><wp:start x="0" y="0"/><wp:lineTo x="0" y="21600"/>"#),
        ("topAndBottom", "<wp:wrapTopAndBottom/>"),
        ("behind", "<wp:wrapNone/>"),
        ("inFront", "<wp:wrapNone/>"),
        ("square", "<wp:wrapSquare "),
    ] {
        assert!(act(&mut v, wrap(to)));
        let xml = body(&mut v);
        assert!(xml.contains(has) && xml.matches("<wp:wrap").count() - xml.matches("<wp:wrapPolygon").count() == 1, "{to}: {xml}");
        assert_eq!(xml.contains(r#"behindDoc="1""#), to == "behind");
        assert_eq!(info(&v)["wrap"], to);
    }
    assert!(act(&mut v, json!({ "do": "wrap", "to": "square", "side": "largest" })));
    assert_eq!(info(&v)["side"], "largest");

    // Back in the text it's a picture as any other, and undo takes back each.
    assert!(act(&mut v, wrap("inline")));
    assert!(v.state().image.is_some());
    let xml = body(&mut v);
    assert!(xml.contains("<wp:inline ") && !xml.contains("<wp:wrap") && !xml.contains("positionH"), "{xml}");
    for _ in 0..8 {
        v.undo();
    }
    assert_eq!(body(&mut v), before);
    let mut again = WordView::open(&{
        (0..8).for_each(|_| _ = v.redo());
        v.save().unwrap()
    })
    .unwrap();
    assert_eq!(body(&mut again), xml);
}

#[test]
fn a_shape_takes_a_look() {
    let source =
        anchored(OVER, &at(("column", 20), ("paragraph", 100)), (100, 50), &shape(BOX, &boxed(&para("Boxed")), "")) + &para("next");
    // (With the copy for older Words that Word writes, which wouldn't look the same any more.)
    let old = r#"<mc:Fallback><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="position:absolute;width:75pt;height:37pt" fillcolor="red"/></w:pict></mc:Fallback>"#;
    let both = r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="wps"><w:drawing>"#;
    let source =
        source.replace("<w:drawing>", both).replace("</w:drawing>", &format!("</w:drawing></mc:Choice>{old}</mc:AlternateContent>"));
    let (mut v, mut host) = open(&source);
    assert!(body(&mut v).contains("fillcolor"));
    v.click(&mut host, 0, 121.0, 225.0, false, 1);
    assert_eq!(info(&v)["kind"], "shape");
    let look =
        json!({ "fill": { "kind": "color", "hex": "#FFEE00" }, "line": { "width": 3.0, "dash": "dash" }, "effects": { "soft": 5.0 } });
    assert!(act(&mut v, json!({ "do": "looks", "patch": look })));
    let looks = info(&v)["looks"].clone();
    assert_eq!((&looks["fill"]["hex"], &looks["line"]["width"], &looks["effects"]["soft"]), (&json!("#FFEE00"), &json!(3.0), &json!(5.0)));
    let xml = body(&mut v);
    assert!(xml.contains(r#"<a:srgbClr val="FFEE00"/>"#) && xml.contains(r#"w="38100""#) && xml.contains("<a:softEdge "), "{xml}");
    assert!(xml.contains("Boxed") && xml.contains("mc:Choice") && !xml.contains("fillcolor"), "{xml}");
    // The same while its text is edited.
    v.click(&mut host, 0, 170.0, 225.0, false, 1);
    assert!(v.state().text_box);
    v.insert_text("!");
    assert!(act(&mut v, json!({ "do": "looks", "patch": { "fill": { "kind": "none" } } })));
    v.insert_text("?");
    let xml = body(&mut v);
    assert!(xml.contains("Boxed!?") && xml.contains("<a:noFill/>") && !xml.contains("FFEE00"), "{xml}");
    assert!(act(&mut v, json!({ "do": "change", "preset": "ellipse" })));
    assert!(act(&mut v, wrap("tight")) || v.state().text_box);
    assert!(!act(&mut v, json!({ "do": "change", "preset": "nothing" })));
}

#[test]
fn new_shapes_and_text_boxes_are_as_word_makes_them() {
    let (mut v, _) = open(&(para("Some text") + &para("next")));
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 4)));
    let before = body(&mut v);
    assert!(act(&mut v, json!({ "do": "insert" })));
    assert!(v.state().text_box);
    v.insert_text("Typed");
    let xml = body(&mut v);
    for part in [
        r#"<mc:Choice Requires="wps""#,
        r#"<wps:cNvSpPr txBox="1"/>"#,
        r#"<wp:wrapSquare wrapText="bothSides"/>"#,
        "<a:spAutoFit/>",
        "Typed",
    ] {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    assert!(xml.contains("xmlns:wps="));
    v.undo();
    v.undo();
    assert_eq!(body(&mut v), before);

    assert!(act(&mut v, json!({ "do": "insert", "preset": "ellipse", "square": true })));
    let made = info(&v);
    assert_eq!(
        (&made["kind"], &made["preset"], &made["wrap"], &made["empty"]),
        (&json!("shape"), &json!("ellipse"), &json!("inFront"), &json!(false))
    );
    let DrawingBox(_, _, _, w, h, ..) = frame(&mut v).unwrap();
    assert_eq!((w, h), (96.0, 96.0));
    // Text goes closely around an oval: its outline isn't a box.
    assert!(act(&mut v, wrap("tight")));
    let xml = body(&mut v);
    let polygon = xml.split("<wp:wrapPolygon").nth(1).unwrap().split("</wp:wrapPolygon>").next().unwrap();
    assert!(polygon.matches("<wp:lineTo").count() > 12 && polygon.contains(r#"y="10800""#), "{polygon}");
    // A light fill gets dark text.
    assert!(act(&mut v, json!({ "do": "looks", "patch": { "fill": { "kind": "color", "hex": "#FFFFFF" } } })));
    assert!(body(&mut v).contains(r#"<a:fontRef idx="minor"><a:schemeClr val="dk1"/>"#));

    assert!(act(&mut v, json!({ "do": "insert", "preset": "straightConnector1", "ends": [false, true] })));
    let xml = body(&mut v);
    assert!(xml.contains("<wps:cNvCnPr/>") && xml.contains(r#"<a:tailEnd type="triangle"/>"#), "{xml}");
    assert_eq!((&info(&v)["kind"], &info(&v)["looks"]["fill"]), (&json!("line"), &Value::Null));
    let ids: Vec<&str> = xml.split("<wp:docPr id=\"").skip(1).map(|s| s.split('"').next().unwrap()).collect();
    assert!(ids.len() == 2 && ids[0] != ids[1], "{ids:?}");
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(body(&mut again), xml);
}

#[test]
fn text_is_back_where_it_was_once_a_box_is_gone() {
    // The first in a content control, which starts the page, and what's below the box in a cell.
    let spaced = para("Contents").replace("<w:p>", r#"<w:p><w:pPr><w:spacing w:before="240"/></w:pPr>"#);
    let cell = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{}{}</w:tc></w:tr></w:tbl>"#,
        para("cell"),
        para("below")
    );
    let (mut v, mut host) = open(&format!("<w:sdt><w:sdtContent>{spaced}</w:sdtContent></w:sdt>{cell}{}", para("next")));
    let tops = |v: &mut WordView, host: &mut FixedMeasurer| -> Vec<Value> {
        v.layout(host);
        let items = serde_json::to_value(v.paint(host, 0).items).unwrap();
        items.as_array().unwrap().iter().filter(|i| i["t"] == "text").map(|i| json!([i["text"], i["y"]])).collect()
    };
    let before = tops(&mut v, &mut host);
    v.set_selection(Selection::caret(Pos::new(Path([1, 0, 0, 0].into()), 0)));
    assert!(act(&mut v, json!({ "do": "insert" })));
    let with = tops(&mut v, &mut host);
    assert!(with[0] == before[0] && with != before, "{with:?}");
    v.undo();
    assert_eq!(tops(&mut v, &mut host), before);
}

/// A group 200 by 100, turned by `rot` degrees, with a box at its left and one turned at its right.
fn group(rot: i64) -> String {
    let e = 9525;
    let one = |x: i64, name: &str, rot: i64, text: &str| {
        format!(
            r#"<wps:wsp><wps:cNvPr id="{x}" name="{name}"/><wps:cNvSpPr/><wps:spPr><a:xfrm rot="{}"><a:off x="{x}" y="100"/><a:ext cx="800" cy="800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></wps:spPr>{text}<wps:bodyPr/></wps:wsp>"#,
            rot * 60_000
        )
    };
    let text = r#"<wps:txbx><w:txbxContent><w:p><w:r><w:t>In</w:t></w:r></w:p></w:txbxContent></wps:txbx>"#;
    let content = format!(
        r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><wpg:wgp xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm rot="{}"><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/><a:chOff x="0" y="0"/><a:chExt cx="2000" cy="1000"/></a:xfrm></wpg:grpSpPr>{}{}</wpg:wgp></a:graphicData>"#,
        rot * 60_000,
        200 * e,
        100 * e,
        one(100, "Left", 0, ""),
        one(1100, "Right", 90, text)
    );
    anchored(OVER, &at(("column", 0), ("paragraph", 0)), (200, 100), &content) + &para("next")
}

#[test]
fn a_shape_in_a_group_is_picked_changed_and_deleted() {
    let (mut v, mut host) = open(&group(0));
    // The text's column starts at 96, 96: the left box is from 106, 106 to 186, 186.
    v.click(&mut host, 0, 120.0, 120.0, false, 1);
    let whole = frame(&mut v).unwrap();
    assert_eq!((whole.3, whole.4, whole.6.inside), (200.0, 100.0, false));
    assert_eq!((&info(&v)["kind"], &info(&v)["looks"]["fill"]["hex"]), (&json!("group"), &json!("#FF0000")));
    assert!(v.pick_inside(&mut host, 0, 120.0, 120.0));
    let one = frame(&mut v).unwrap();
    assert_eq!((one.1 - whole.1, one.2 - whole.2, one.3, one.4), (10.0, 10.0, 80.0, 80.0));
    assert!(one.6.inside && !one.6.floating);
    assert_eq!((&info(&v)["kind"], &info(&v)["wrap"]), (&json!("shape"), &Value::Null));
    assert!(act(&mut v, json!({ "do": "looks", "patch": { "fill": { "kind": "color", "hex": "#00FF00" } } })));
    let xml = body(&mut v);
    assert_eq!((xml.matches("00FF00").count(), xml.matches("FF0000").count()), (1, 1));
    assert!(frame(&mut v).unwrap().6.inside, "it's still picked");
    // All of them have no one fill now.
    v.click(&mut host, 0, 120.0, 120.0, false, 1);
    assert_eq!(info(&v)["looks"]["fill"], Value::Null);
    assert!(v.pick_inside(&mut host, 0, 120.0, 120.0));
    v.delete_forward(false);
    let xml = body(&mut v);
    assert!(!xml.contains("name=\"Left\"") && xml.contains("name=\"Right\""), "{xml}");
    v.undo();
    assert!(body(&mut v).contains("name=\"Left\""));
    // The one with text, from its text.
    let id = v.selected_drawing().unwrap();
    assert!(v.enter_box(box_text::BoxPlace { story: StoryId::Body, id, text: 0 }));
    v.leave_box(true);
    let right = frame(&mut v).unwrap();
    assert_eq!((right.1 - whole.1, right.5), (110.0, 90.0));

    // By number, and text goes in the one that's picked.
    assert_eq!(info(&v)["parts"], 0);
    v.click(&mut host, 0, 120.0, 120.0, false, 1);
    assert_eq!(info(&v)["parts"], 2);
    assert!(act(&mut v, json!({ "do": "pick", "part": 1 })) && !act(&mut v, json!({ "do": "pick", "part": 2 })));
    assert_eq!((info(&v)["empty"].clone(), frame(&mut v).unwrap().5), (json!(false), 90.0));
    v.pick_anchored(0);
    assert_eq!(info(&v)["parts"], 2, "another pick is of the whole");
    assert!(act(&mut v, json!({ "do": "pick", "part": 0 })) && act(&mut v, json!({ "do": "text" })));
    v.insert_text("Mine");
    let xml = body(&mut v);
    let (left, right) = xml.split_once("name=\"Right\"").unwrap();
    assert!(left.contains("Mine") && right.contains(">In<") && !right.contains("Mine"), "{xml}");

    // In one that's mirrored, what was at its right is at its left.
    let (mut v, mut host) = open(&group(0).replacen(r#"<a:xfrm rot="0">"#, r#"<a:xfrm flipH="1">"#, 1));
    v.click(&mut host, 0, 120.0, 120.0, false, 1);
    assert!(v.pick_inside(&mut host, 0, 120.0, 120.0));
    let one = frame(&mut v).unwrap();
    assert_eq!((one.1 - whole.1, one.5), (10.0, 270.0));
    v.delete_forward(false);
    assert!(!body(&mut v).contains("name=\"Right\""));

    // And in a group in that one.
    let source = group(0).replacen(r#"<a:xfrm rot="0">"#, r#"<a:xfrm flipH="1">"#, 1);
    let nested = r#"<wpg:grpSp><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2000" cy="1000"/><a:chOff x="0" y="0"/><a:chExt cx="2000" cy="1000"/></a:xfrm></wpg:grpSpPr>"#;
    let source = source.replacen("</wpg:grpSpPr>", &format!("</wpg:grpSpPr>{nested}"), 1).replace("</wpg:wgp>", "</wpg:grpSp></wpg:wgp>");
    let (mut v, mut host) = open(&source);
    v.click(&mut host, 0, 120.0, 120.0, false, 1);
    assert!(v.pick_inside(&mut host, 0, 120.0, 120.0));
    let one = frame(&mut v).unwrap();
    assert_eq!((one.1 - whole.1, one.5), (10.0, 270.0));

    // In a group that's turned, a point is looked for where it's drawn.
    let (mut v, mut host) = open(&group(90));
    v.click(&mut host, 0, 196.0, 60.0, false, 1);
    let whole = frame(&mut v).unwrap();
    let middle = (whole.1 + 100.0, whole.2 + 50.0);
    // What was at its left is at its top.
    assert!(v.pick_inside(&mut host, 0, middle.0, middle.1 - 50.0));
    let one = frame(&mut v).unwrap();
    assert!((one.1 + 40.0 - middle.0).abs() < 0.01 && (one.2 + 40.0 - (middle.1 - 50.0)).abs() < 0.01 && one.5 == 90.0, "{one:?}");
}

/// The frame of what's picked, and that of the whole group.
fn frames(v: &mut WordView) -> ([f64; 4], [f64; 4]) {
    let of = |b: DrawingBox| [b.1, b.2, b.3, b.4];
    let one = of(frame(v).unwrap());
    let inside = std::mem::take(&mut v.picked_in);
    let whole = of(frame(v).unwrap());
    v.picked_in = inside;
    (one, whole)
}

fn close(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.2)
}

fn place([x, y, w, h]: [f64; 4]) -> Value {
    json!({ "do": "place", "x": x, "y": y, "w": w, "h": h })
}

#[test]
fn a_shape_in_a_group_moves_and_sizes_and_the_group_goes_on_fitting() {
    let nested = |source: String| {
        let inner = r#"<wpg:grpSp><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm rot="1800000"><a:off x="0" y="0"/><a:ext cx="2000" cy="1000"/><a:chOff x="0" y="0"/><a:chExt cx="2000" cy="1000"/></a:xfrm></wpg:grpSpPr>"#;
        let (a, b) = source.split_once(r#"<wps:wsp><wps:cNvPr id="1100""#).unwrap();
        let (b, c) = b.split_once("</wpg:wgp>").unwrap();
        format!(r#"{a}{inner}<wps:wsp><wps:cNvPr id="1100"{b}</wpg:grpSp></wpg:wgp>{c}"#)
    };
    let flipped = |rot: i64| {
        let rot = rot * 60_000;
        group(rot / 60_000).replacen(&format!(r#"<a:xfrm rot="{rot}">"#), &format!(r#"<a:xfrm rot="{rot}" flipH="1">"#), 1)
    };
    for source in [group(0), group(90), group(30), flipped(0), flipped(40), nested(group(0)), nested(flipped(20))] {
        for part in [0, 1] {
            for by in [[25.0, 5.0, 0.0, 0.0], [-60.0, 40.0, 0.0, 0.0], [0.0, 0.0, 30.0, -20.0], [300.0, 0.0, 10.0, 10.0]] {
                let (mut v, _) = open(&source);
                v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
                v.pick_anchored(0);
                assert!(act(&mut v, json!({ "do": "pick", "part": 1 - part })));
                let other = frame(&mut v).unwrap();
                assert!(act(&mut v, json!({ "do": "pick", "part": part })));
                let before = body(&mut v);
                let (was, _) = frames(&mut v);
                let to: [f64; 4] = std::array::from_fn(|i| was[i] + by[i]);
                assert!(act(&mut v, place(to)));
                // It's where it was put, the other hasn't moved, and both are in the group's frame.
                let (now, whole) = frames(&mut v);
                assert!(close(now, to), "{now:?} isn't {to:?} in {source}");
                assert!(act(&mut v, json!({ "do": "pick", "part": 1 - part })));
                let there = frame(&mut v).unwrap();
                assert!(close([other.1, other.2, other.3, other.4], [there.1, there.2, there.3, there.4]), "{other:?} went to {there:?}");
                assert!((other.5 - there.5).abs() < 0.01);
                // The file says the group's size in both places, and it's as big as what's in it.
                let xml = body(&mut v);
                let emu = |n: f64| (n * 9525.0).round() as i64;
                assert_eq!(xml.matches(&format!(r#"cx="{}" cy="{}""#, emu(whole[2]), emu(whole[3]))).count(), 2, "{xml}");
                v.undo();
                assert_eq!(body(&mut v), before);
            }
        }
    }
    // In a group in the text, it only has a size of its own.
    let (mut v, _) = open(&group(0));
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    v.pick_anchored(0);
    assert!(act(&mut v, wrap("inline")) && act(&mut v, json!({ "do": "pick", "part": 0 })));
    let (was, _) = frames(&mut v);
    assert!(act(&mut v, place([was[0], was[1], 160.0, 80.0])));
    let (now, whole) = frames(&mut v);
    assert_eq!(([now[2], now[3]], whole[2]), ([160.0, 80.0], 180.0));
    // Nothing for one that's where it is, or for the whole group.
    assert!(!act(&mut v, place(now)));
    v.pick_anchored(0);
    assert!(!act(&mut v, place([0.0, 0.0, 10.0, 10.0])));
}

#[test]
fn a_picture_fills_a_shape() {
    let bytes = doc(&group(0), "<w:p/>");
    let mut room = TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    let v = &mut room.views[0];
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    v.pick_anchored(0);
    assert!(act(v, json!({ "do": "pick", "part": 0 })));
    let media = v.add_picture(PNG.to_vec(), "image/png").unwrap();
    let fill = |media: &str, alpha: i64| {
        let look = json!({ "kind": "picture", "media": media, "alpha": alpha, "offsets": [0, 0, 0, 0], "turns": true });
        json!({ "do": "looks", "patch": { "fill": look } })
    };
    assert!(act(v, fill(&media, 100)));
    // It's read back by its part, and goes on being that as it's changed.
    let part = info(v)["looks"]["fill"]["media"].as_str().unwrap().to_string();
    assert!(part.starts_with("word/media/picture"), "{part}");
    assert!(act(v, fill(&part, 50)));
    assert_eq!(info(v)["looks"]["fill"]["alpha"], 50.0);
    // Another shape's fill, by its part.
    assert!(act(v, json!({ "do": "pick", "part": 1 })) && act(v, fill(&part, 100)));
    room.sync();
    for v in &mut room.views {
        let xml = body(v);
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let rels = pkg.rels("word/document.xml").unwrap();
        let ids: Vec<&str> = xml.split("r:embed=\"").skip(1).map(|s| s.split('"').next().unwrap()).collect();
        assert_eq!(ids.len(), 2, "{xml}");
        for id in ids {
            let r = rels.get(id).unwrap();
            assert_eq!(r.rel_type, "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image");
            assert_eq!(pkg.part(&pkg.target("word/document.xml", r).unwrap()).unwrap(), PNG);
        }
        assert!(xml.contains(r#"<a:alphaModFix amt="50000"/>"#), "{xml}");
    }
    assert!(!act(&mut room.views[0], fill("nothing", 100)));
    room.views[0].undo();
    assert_eq!(body(&mut room.views[0]).matches("r:embed").count(), 1);
}

#[test]
fn people_put_shapes_in_at_once() {
    let bytes = doc(&(para("One") + &para("Two")), "<w:p/>");
    let mut room = TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    room.views[0].set_selection(Selection::caret(Pos::new(Path::top(0), 1)));
    assert!(act(&mut room.views[0], json!({ "do": "insert", "preset": "star5" })));
    room.views[1].set_selection(Selection::caret(Pos::new(Path::top(1), 1)));
    room.views[1].insert_image(PNG, "image/png", 80.0, 40.0);
    let end = |o| Pos::new(Path::top(1), o);
    room.views[1].set_selection(Selection { anchor: end(1), focus: end(4) });
    assert!(act(&mut room.views[1], wrap("square")));
    room.sync();
    let all: Vec<String> = room.views.iter_mut().map(body).collect();
    assert!(all[0] == all[1] && all[0].contains("star5") && all[0].contains("wrapSquare"), "{all:#?}");
    // Both have the picture's bytes.
    for v in &mut room.views {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        assert!(pkg.part_names().any(|n| n.starts_with("word/media/picture")), "{:?}", pkg.part_names().collect::<Vec<_>>());
    }
}

/// One change to a document's drawings, or its text, picked by `next`.
fn any_act(v: &mut WordView, next: &mut dyn FnMut(u32) -> u32) -> String {
    let mut host = FixedMeasurer::default();
    if v.editing_box() {
        v.leave_box(false);
    }
    let block = next(v.body().len() as u32);
    let p = pos::para(v.body(), &Path::top(block)).unwrap();
    let text = office_engine::text::flat(p).text;
    let drawn: Vec<usize> = text.match_indices('\u{FFFC}').map(|(i, _)| i).collect();
    let at = |o: usize| Pos::new(Path::top(block), o as u32);
    let what = next(14);
    if what > 5 && !drawn.is_empty() {
        let o = drawn[next(drawn.len() as u32) as usize];
        v.set_selection(Selection { anchor: at(o), focus: at(o + 3) });
        v.pick_anchored(0);
    } else {
        v.set_selection(Selection::caret(at([0, text.len()][next(2) as usize])));
    }
    match what {
        0 => v.insert_text("ab"),
        1 => v.enter(),
        2 => _ = v.undo(),
        3 => v.insert_image(PNG, "image/png", 80.0, 40.0),
        4 | 5 => {
            let preset = [None, Some("ellipse"), Some("line")][next(3) as usize];
            act(v, json!({ "do": "insert", "preset": preset }));
        }
        6 | 7 => {
            let to = ["inline", "square", "tight", "topAndBottom", "behind", "inFront"][next(6) as usize];
            act(v, json!({ "do": "wrap", "to": to, "side": (["left", "bothSides"][next(2) as usize]) }));
        }
        8 => {
            let fill = json!({ "kind": "color", "hex": (["#FF0000", "#FFFFFF"][next(2) as usize]) });
            act(v, json!({ "do": "looks", "patch": { "fill": fill } }));
        }
        9 => {
            let patch = json!({ "line": { "width": f64::from(1 + next(3)) }, "effects": { "soft": f64::from(1 + next(3)) } });
            act(v, json!({ "do": "looks", "patch": patch }));
        }
        10 => _ = act(v, json!({ "do": "change", "preset": (["star5", "rect"][next(2) as usize]) })),
        11 => v.crop_picture(&mut host, [f64::from(next(3) * 10), 0.0, 0.0, 0.0], (50 * 9525, 40 * 9525), (i64::from(next(3)) * 9525, 0)),
        12 => {
            if let Some(img) = v.state().image {
                let edited = [PNG, &[next(3) as u8]].concat();
                v.replace_media(&img.media, edited, "image/png", [None, Some(0.8)][next(2) as usize]);
            }
        }
        _ if act(v, json!({ "do": "text" })) => v.insert_text("in"),
        _ => v.nudge_drawing(&mut host, 5.0, 3.0),
    }
    format!("{what} at {block}")
}

#[test]
fn people_changing_drawings_at_once_end_up_with_the_same() {
    let b = doc(&(para("One") + &group(0) + &para("Two")), "<w:p/>");
    office_engine::testing::each_case(office_engine::collab::TestNet::rounds(100), |round| {
        let mut next = layout_tests::random(u64::from(round) + 1);
        let mut room = TestRoom::from_views((0..3).map(|_| WordView::open(&b).unwrap()).collect());
        room.views.iter_mut().for_each(|v| v.set_tracking(round % 3 == 0));
        for _ in 0..20 {
            let v = &mut room.views[next(3) as usize];
            if next(4) == 0 {
                room.sync();
            } else {
                any_act(v, &mut |n| next(n.max(1)));
            }
        }
        room.sync();
        room.sync();
        let first = body(&mut room.views[0]);
        for v in &mut room.views[1..] {
            assert!(body(v) == first, "round {round}");
        }
        WordView::open(&room.views[0].save().unwrap()).unwrap();
    });
}

#[test]
fn a_crash_loses_no_drawings() {
    let b = doc(&(para("One") + &group(0) + &para("Two")), "<w:p/>");
    office_engine::testing::each_case(0..80u32, |round| {
        let mut next = layout_tests::random(u64::from(round) + 7);
        let (mut v, mut kept) = (WordView::open(&b).unwrap(), WordView::open(&b).unwrap());
        v.recovery_start();
        let mut did = Vec::new();
        for _ in 0..8 {
            did.push(any_act(&mut v, &mut |n| next(n.max(1))));
            match v.recovery_take() {
                office_engine::collab::JournalTake::Delta(op) => assert!(kept.recovery_apply(&op), "round {round}: {did:#?}"),
                office_engine::collab::JournalTake::Invalidated => panic!("round {round}: it fits what came before: {did:#?}"),
                _ => {}
            }
        }
        let document = |v: &mut WordView| office_core::xml::parse(body(v).as_bytes()).unwrap().root;
        cells_tests::same(&document(&mut kept), &document(&mut v), &format!("round {round}: {did:#?}"));
    });
}

#[test]
fn a_shape_picked_in_a_group_is_the_one_keys_and_changes_go_to() {
    let floats = group(0);
    let inline = floats.replace("<wp:anchor simplePos=\"0\" behindDoc=\"0\">", "<wp:inline>").replace("</wp:anchor>", "</wp:inline>");
    let inline = [("<wp:positionH", "</wp:positionH>"), ("<wp:positionV", "</wp:positionV>"), ("<wp:wrapNone", "/>")].iter().fold(
        inline,
        |s, (from, to)| {
            let (a, rest) = s.split_once(from).unwrap();
            a.to_string() + rest.split_once(to).unwrap().1
        },
    );
    for source in [&floats, &inline] {
        let (mut v, mut host) = open(source);
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
        v.pick_anchored(0);
        // The one with no text: typing goes nowhere, and not in the other.
        assert!(act(&mut v, json!({ "do": "pick", "part": 0 })));
        v.insert_text("x");
        v.enter();
        assert!(!v.state().text_box && !body(&mut v).contains(">x<"));
        let word = serde_json::to_string(&[Block::Paragraph(Default::default())]).unwrap();
        v.paste("", Some(&word));
        assert!(body(&mut v).contains("name=\"Right\""));
        v.undo();
        // Nor is the group what's pasted or put in goes in place of.
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
        v.pick_anchored(0);
        assert!(act(&mut v, json!({ "do": "pick", "part": 0 })));
        v.insert_image(PNG, "image/png", 8.0, 8.0);
        assert!(body(&mut v).contains("name=\"Right\"") && body(&mut v).contains("pic:pic"));
        v.undo();
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
        v.pick_anchored(0);
        // The caret of the other's text is where the text is.
        assert!(act(&mut v, json!({ "do": "pick", "part": 1 })));
        v.insert_text("x");
        let caret = v.overlay_core(&mut host).caret.unwrap();
        v.leave_box(false);
        let id = DrawingId { path: Path::top(0), inline: 0, nth: 0 };
        assert!(v.enter_box(box_text::BoxPlace { story: StoryId::Body, id: id.clone(), text: 0 }));
        assert_eq!(v.overlay_core(&mut host).caret.unwrap(), caret);
        v.leave_box(true);
        v.backspace(false);
        let xml = body(&mut v);
        assert!(xml.contains("name=\"Left\"") && !xml.contains("name=\"Right\""), "{xml}");
        v.undo();
        assert!(body(&mut v).contains("name=\"Right\""));
    }
}

#[test]
fn a_picked_shape_is_followed_when_someone_else_changes_the_group() {
    let bytes = doc(&group(0), "<w:p/>");
    let mut room = TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    let pick = |v: &mut WordView, part: usize| {
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
        v.pick_anchored(0);
        assert!(act(v, json!({ "do": "pick", "part": part })));
    };
    pick(&mut room.views[0], 1);
    pick(&mut room.views[1], 0);
    room.views[1].delete_forward(false);
    room.sync();
    let red = json!({ "do": "looks", "patch": { "fill": { "kind": "color", "hex": "#123456" } } });
    assert!(act(&mut room.views[0], red.clone()));
    let xml = body(&mut room.views[0]);
    assert!(xml.contains("name=\"Right\"") && xml.contains("123456"), "{xml}");
    // Once it's gone it's not picked, and the next key doesn't take the rest.
    let mut room = TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    pick(&mut room.views[0], 0);
    pick(&mut room.views[1], 0);
    room.views[1].delete_forward(false);
    room.sync();
    assert!(!act(&mut room.views[0], red));
    room.views[0].delete_forward(false);
    assert!(body(&mut room.views[0]).contains("name=\"Right\""));
}

#[test]
fn a_shape_without_a_name_can_be_typed_in() {
    let (mut v, _) = open(&group(0).replace(r#"<wps:cNvPr id="1100" name="Right"/>"#, ""));
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    v.pick_anchored(0);
    assert!(act(&mut v, json!({ "do": "pick", "part": 1 })) && act(&mut v, json!({ "do": "text" })));
    v.insert_text("a");
    v.insert_text("b");
    assert!(body(&mut v).contains(">Inab<"));
}

#[test]
fn a_box_being_typed_in_can_be_wrapped() {
    let (mut v, _) = open(&(para("Some text") + &para("next")));
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    assert!(act(&mut v, json!({ "do": "insert" })));
    v.insert_text("Typed");
    assert!(act(&mut v, wrap("topAndBottom")));
    v.insert_text(" on");
    let xml = body(&mut v);
    assert!(xml.contains("<wp:wrapTopAndBottom/>") && xml.contains("Typed on"), "{xml}");
    // A new shape's outline is what text goes closely around, and a picture that floats has an id of its own.
    v.leave_box(true);
    assert!(act(&mut v, wrap("tight")) && act(&mut v, json!({ "do": "change", "preset": "ellipse" })));
    assert!(body(&mut v).matches("<wp:lineTo").count() > 12);
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    v.insert_image(PNG, "image/png", 80.0, 40.0);
    v.set_selection(Selection { anchor: Pos::new(Path::top(1), 0), focus: Pos::new(Path::top(1), 3) });
    assert!(act(&mut v, wrap("square")));
    let xml = body(&mut v);
    let ids: Vec<&str> = xml.split("<wp:docPr id=\"").skip(1).map(|s| s.split('"').next().unwrap()).collect();
    assert!(ids.len() == 2 && ids[0] != ids[1], "{ids:?}");
}

#[test]
fn a_group_shows_its_effects() {
    let (mut v, mut host) = open(&group(0));
    v.click(&mut host, 0, 120.0, 120.0, false, 1);
    let shown = |v: &mut WordView, host: &mut FixedMeasurer| {
        v.layout(host);
        serde_json::to_string(&v.paint(host, 0).items).unwrap()
    };
    let before = shown(&mut v, &mut host);
    assert!(act(&mut v, json!({ "do": "looks", "patch": { "effects": { "glow": { "color": "#FF0000", "size": 8.0 } } } })));
    assert_ne!(shown(&mut v, &mut host), before);
}

#[test]
fn typing_in_a_group_stops_when_someone_else_deletes_that_shape() {
    let (a, b) = (
        r#"<wps:cNvPr id="100" name="Left"/>"#,
        r#"<wps:txbx><w:txbxContent><w:p><w:r><w:t>In</w:t></w:r></w:p></w:txbxContent></wps:txbx>"#,
    );
    let source = group(0);
    let (head, rest) = source.split_once(a).unwrap();
    let both = head.to_string() + a + &rest.replacen("<wps:bodyPr/>", &(b.replace("In", "Mine") + "<wps:bodyPr/>"), 1);
    let bytes = doc(&both, "<w:p/>");
    for (typed, taken) in [(0, 0), (1, 0)] {
        let mut room = TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
        for v in &mut room.views {
            v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
            v.pick_anchored(0);
        }
        assert!(act(&mut room.views[0], json!({ "do": "pick", "part": typed })) && act(&mut room.views[0], json!({ "do": "text" })));
        assert!(act(&mut room.views[1], json!({ "do": "pick", "part": taken })));
        room.views[1].delete_forward(false);
        room.sync();
        assert_eq!(room.views[0].editing_box(), typed != taken);
        room.views[0].insert_text("x");
        assert_eq!(body(&mut room.views[0]).contains(">Inx<"), typed != taken);
        // Undo goes back to that shape's text too, and not to one that's where it was.
        room.views[0].undo();
        room.views[0].insert_text("y");
        let xml = body(&mut room.views[0]);
        assert!(xml.contains(if typed == taken { ">In<" } else { ">Iny<" }), "{xml}");
    }
}

fn crop_of(v: &WordView) -> [f64; 4] {
    let c = v.state().image.expect("a picture is selected").crop;
    [c.left, c.top, c.right, c.bottom]
}

#[test]
fn a_picture_beside_the_text_is_cropped_and_sized() {
    for to in ["square", "tight", "topAndBottom", "behind", "inFront"] {
        let mut v = with_picture();
        let mut host = FixedMeasurer::default();
        assert!(act(&mut v, wrap(to)));
        let DrawingBox(_, x, y, ..) = frame(&mut v).unwrap();
        let before = body(&mut v);
        // A quarter off the left: what's left of it stays where it was.
        v.crop_picture(&mut host, [25.0, 0.0, 0.0, 0.0], (60 * 9525, 40 * 9525), (20 * 9525, 0));
        assert_eq!(crop_of(&v), [25.0, 0.0, 0.0, 0.0], "{to}");
        let DrawingBox(_, nx, ny, w, h, ..) = frame(&mut v).unwrap();
        assert!(close([nx, ny, w, h], [x + 20.0, y, 60.0, 40.0]), "{to}: {nx} {ny} {w} {h} from {x} {y}");

        // The same in the file, where it can be cropped again and has its own size back.
        let mut again = WordView::open(&v.save().unwrap()).unwrap();
        again.layout(&mut host);
        again.set_selection(v.selection().clone());
        again.pick_anchored(0);
        assert_eq!(crop_of(&again), [25.0, 0.0, 0.0, 0.0], "{to}");
        again.crop_picture(&mut host, [25.0, 50.0, 0.0, 0.0], (60 * 9525, 20 * 9525), (0, 20 * 9525));
        assert_eq!(crop_of(&again), [25.0, 50.0, 0.0, 0.0], "{to}");
        let xml = body(&mut again);
        assert!(xml.contains(r#"<a:srcRect l="25000" t="50000"/><a:stretch>"#), "{xml}");
        assert_eq!(xml.matches(r#"cx="571500" cy="190500""#).count(), 2, "{xml}");
        again.set_image_size(100 * 9525, 50 * 9525);
        assert_eq!(again.state().image.unwrap().width_emu, 100 * 9525);
        again.reset_image_size();
        assert_eq!(again.state().image.unwrap().width_emu, 9525, "its own size is one pixel");

        // Undo takes the whole crop back at once.
        v.undo();
        assert_eq!(body(&mut v), before, "{to}");
    }
}

#[test]
fn whats_left_of_an_aligned_picture_stays_where_it_is() {
    let to = |axis: &str, from: &str, to: &str| {
        format!(r#"<wp:position{axis} relativeFrom="{from}"><wp:align>{to}</wp:align></wp:position{axis}>"#)
    };
    let body = anchored(OVER, &(to("H", "margin", "right") + &to("V", "margin", "bottom")), (80, 40), super::drawing_tests::PICTURE);
    let (mut v, mut host) = open(&body);
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    v.pick_anchored(0);
    let DrawingBox(_, x, y, ..) = frame(&mut v).unwrap();
    v.crop_picture(&mut host, [0.0, 0.0, 50.0, 50.0], (40 * 9525, 20 * 9525), (0, 0));
    let DrawingBox(_, nx, ny, w, h, ..) = frame(&mut v).unwrap();
    assert!(close([nx, ny, w, h], [x, y, 40.0, 20.0]), "{nx} {ny} {w} {h} from {x} {y}");
}

#[test]
fn a_picture_beside_the_text_takes_an_edited_one() {
    let edited = |n: u8| [PNG, &[n]].concat();
    let shown = |v: &mut WordView| {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
        let id = xml.split("r:embed=\"").nth(1).unwrap().split('"').next().unwrap();
        let part = pkg.target("word/document.xml", pkg.rels("word/document.xml").unwrap().get(id).unwrap()).unwrap();
        pkg.part(&part).unwrap().to_vec()
    };
    let mut v = with_picture();
    let in_text = v.state().image.unwrap().media;
    assert!(act(&mut v, wrap("square")));
    v.crop_picture(&mut FixedMeasurer::default(), [25.0, 0.0, 0.0, 0.0], (60 * 9525, 40 * 9525), (0, 0));
    // Its editor was opened while it was in the text, and it's turned there: a new shape, without the old crop.
    let first = v.replace_media(&in_text, edited(1), "image/png", Some(2.0)).expect("it's found by the name it had");
    let now = v.state().image.expect("still selected");
    assert_eq!((now.media.as_str(), now.width_emu, now.height_emu), (first.as_str(), 60 * 9525, 120 * 9525));
    assert_eq!(crop_of(&v), [0.0; 4]);
    assert_eq!(shown(&mut v), edited(1));
    v.undo();
    assert_eq!(crop_of(&v), [25.0, 0.0, 0.0, 0.0]);
    assert_eq!(shown(&mut v), PNG);
    v.redo();

    // Saved again from the same editor, after going back into the text and after the file is opened again.
    assert!(act(&mut v, wrap("inline")));
    let second = v.replace_media(&first, edited(2), "image/png", None).expect("in the text it goes by the same name");
    assert_eq!(shown(&mut v), edited(2));
    assert!(act(&mut v, wrap("behind")));
    assert!(v.replace_media(&second, edited(3), "image/png", None).is_some());
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    again.layout(&mut FixedMeasurer::default());
    again.set_selection(v.selection().clone());
    again.pick_anchored(0);
    let media = again.state().image.unwrap().media;
    assert!(again.replace_media(&media, edited(4), "image/png", None).is_some());
    assert_eq!(shown(&mut again), edited(4));
    assert!(again.replace_media("word/media/none.png", edited(5), "image/png", None).is_none());

    // A copy in the text shows the same picture, so it takes the edited one too, whichever was picked.
    let mut v = with_picture();
    let copied = v.copy();
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    v.paste(&copied.0, Some(&copied.1));
    let pictures = |v: &WordView, media: &str| {
        super::commands::find_inlines(v.body(), &|i| matches!(i, Inline::Image(img) if img.media == media)).len()
    };
    let end = |o| Pos::new(Path::top(0), o);
    v.set_selection(Selection { anchor: end(5), focus: end(8) });
    assert!(act(&mut v, wrap("square")));
    assert_eq!(pictures(&v, &in_text), 1);
    let beside = v.state().image.unwrap().media;
    let new = v.replace_media(&beside, edited(6), "image/png", None).unwrap();
    assert_eq!((pictures(&v, &new), shown(&mut v)), (1, edited(6)));
}

/// The bytes of the picture a paragraph's first `a:blip` shows in the saved file, and all of the document's markup.
fn saved_picture(v: &mut WordView) -> (Vec<u8>, String) {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let id = xml.split("r:embed=\"").nth(1).unwrap().split('"').next().unwrap();
    let part = pkg.target("word/document.xml", pkg.rels("word/document.xml").unwrap().get(id).unwrap()).unwrap();
    (pkg.part(&part).unwrap().to_vec(), xml)
}

#[test]
fn a_linked_chart_stays_linked_with_text_around_it() {
    let tag = format!("{EXCEL_LINK_PREFIX}chart-1");
    let chart = |n: u8| [PNG, &[n]].concat();
    let (mut v, mut host) = open(&para("Some text before"));
    v.insert_linked_image(&tag, chart(1), "image/png", 80.0, 40.0, "Sales");
    let at = |o| Pos::new(Path::top(0), o);
    v.set_selection(Selection { anchor: at(0), focus: at(3) });
    assert!(act(&mut v, wrap("square")));
    assert_eq!((v.linked_tags(), v.state().link_tag), (vec![tag.clone()], Some(tag.clone())));
    let size = |v: &mut WordView| frame(v).map(|b| (b.3, b.4));
    let was = size(&mut v);
    assert!(v.update_linked_image(&tag, chart(2), "image/png"));
    assert_eq!((saved_picture(&mut v).0, size(&mut v)), (chart(2), was));
    v.undo();
    assert_eq!(saved_picture(&mut v).0, chart(1), "one undo takes it back");
    v.redo();

    // Opened again, it can still be updated, go back in the text, and be let go.
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    v.layout(&mut host);
    assert_eq!(v.linked_tags(), vec![tag.clone()]);
    assert!(v.update_linked_image(&tag, chart(3), "image/png"));
    assert_eq!(saved_picture(&mut v).0, chart(3));
    v.set_selection(Selection { anchor: at(0), focus: at(3) });
    v.pick_anchored(0);
    assert!(act(&mut v, wrap("inline")));
    assert_eq!((v.linked_tags(), v.state().link_tag), (vec![tag.clone()], Some(tag.clone())));
    assert!(act(&mut v, wrap("behind")));
    assert!(v.clear_link_tag(&tag));
    assert!(v.linked_tags().is_empty() && !saved_picture(&mut v).1.contains(EXCEL_LINK_PREFIX));
    assert!(!v.update_linked_image(&tag, chart(4), "image/png"));
}

#[test]
fn a_file_has_only_the_linked_chart_it_shows() {
    let tag = format!("{EXCEL_LINK_PREFIX}chart-1");
    let chart = |n: u8| [PNG, &[n]].concat();
    let (mut v, _) = open(&para("Some text before"));
    v.insert_linked_image(&tag, chart(0), "image/png", 80.0, 40.0, "Sales");
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    assert!(act(&mut v, wrap("square")));
    for n in 1..4 {
        assert!(v.update_linked_image(&tag, chart(n), "image/png"));
    }
    let charts = |bytes: &[u8]| {
        let pkg = office_core::opc::Package::read(bytes).unwrap();
        let parts = pkg.part_names().filter(|p| pkg.part(p).unwrap().starts_with(PNG)).count();
        (parts, pkg.rels("word/document.xml").unwrap().0.iter().filter(|r| r.target.contains("media/picture")).count())
    };
    let saved = v.save().unwrap();
    assert_eq!(charts(&saved), (1, 1));
    // Undo still has the others. Crash recovery goes on from a file that hasn't, so it starts over.
    v.recovery_start();
    v.undo();
    assert_eq!(saved_picture(&mut v).0, chart(2));
    assert!(matches!(v.recovery_take(), office_engine::collab::JournalTake::Invalidated));
}

#[test]
fn a_linked_range_keeps_the_place_word_gave_it() {
    let tag = format!("{EXCEL_LINK_PREFIX}range-1");
    let cell = |t: &str| vec![vec![LinkedCell { text: t.into(), ..Default::default() }]];
    let (mut v, _) = open(&(para("Before") + &para("After")));
    v.insert_linked_table(&tag, &cell("100"));
    let place = r#"<w:tblpPr w:leftFromText="180" w:horzAnchor="page" w:tblpXSpec="center" w:tblpY="200"/><w:tblOverlap w:val="never"/><w:tblW w:w="1250" w:type="pct"/>"#;
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(xml.contains("<w:tblPr>"));
    pkg.replace("word/document.xml", xml.replace(r#"<w:tblPr><w:tblW w:w="0" w:type="auto"/>"#, &format!("<w:tblPr>{place}")).into_bytes())
        .unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    assert!(v.update_linked_table(&tag, &cell("250")));
    let xml = body(&mut v);
    assert!(xml.contains(place) && xml.contains("250") && !xml.contains(">100<"), "{xml}");
    assert_eq!(v.linked_tags(), vec![tag]);
}

#[test]
fn a_picture_in_a_header_takes_an_edited_one_and_a_flipped_one_isnt_cropped() {
    let pic = anchored(OVER, &at(("page", 20), ("page", 20)), (80, 40), super::drawing_tests::PICTURE);
    let mut v =
        WordView::open(&doc(&pic.replace("</pic:blipFill>", r#"</pic:blipFill><pic:spPr><a:xfrm flipH="1"/></pic:spPr>"#), &pic)).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    v.pick_anchored(0);
    let img = v.state().image.unwrap();
    assert_eq!((img.media.as_str(), img.can_crop), ("word/media/p.png", false));
    let before = v.save().unwrap();
    assert!(v.replace_media("word/media/p.png", PNG, "image/png", Some(1.0)).is_some());
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    for part in ["word/document.xml", "word/header1.xml"] {
        let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        let id = xml.split("r:embed=\"").nth(1).unwrap().split('"').next().unwrap();
        let to = pkg.target(part, pkg.rels(part).unwrap().get(id).unwrap()).unwrap();
        assert_eq!(pkg.part(&to).unwrap(), PNG, "{part}");
        assert!(xml.contains(r#"cx="762000" cy="762000""#), "{xml}");
    }
    v.undo();
    let was = |bytes: &[u8]| office_core::opc::Package::read(bytes).unwrap().part("word/header1.xml").unwrap().to_vec();
    assert_eq!(was(&v.save().unwrap()), was(&before), "one undo takes back both");
}

#[test]
fn a_picture_in_a_header_footer_or_note_is_picked_and_cropped() {
    // Low enough for a page that is mostly margins: the footer's picture reaches above the bottom one.
    for place in ["header", "footer", "footnote", "endnote"] {
        let (mut v, mut host) = open(&para("Some text"));
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 4)));
        match place {
            "header" => assert!(v.edit_header_footer(0, crate::StoryKind::Header)),
            "footer" => assert!(v.edit_header_footer(0, crate::StoryKind::Footer)),
            "footnote" => assert!(v.insert_note(&mut host, crate::NoteKind::Footnote)),
            _ => assert!(v.insert_note(&mut host, crate::NoteKind::Endnote)),
        }
        v.insert_image(PNG, "image/png", 120.0, 110.0);
        let to = v.selection().focus.clone();
        v.set_selection(Selection { anchor: Pos::new(to.path.clone(), to.offset - 3), focus: to });
        let (page, x, y, w, h) = v.overlay_core(&mut host).image.unwrap_or_else(|| panic!("{place}: no box around it"));
        let drawn = pictures_on(&mut v, page);
        assert!(
            drawn.iter().any(|d| close([d.0, d.1, d.2, d.3], [x, y, w, h])),
            "{place}: {x} {y} {w} {h} isn't where it's drawn: {drawn:?}"
        );
        if place.starts_with(['h', 'f']) && !place.ends_with("note") {
            assert!(v.in_header_footer(page, y + 5.0).is_some(), "{place}: a click at the picture's top leaves it");
        }

        // A click anywhere on it picks it.
        for down in [5.0, h - 5.0] {
            let end = v.selection().focus.clone();
            v.set_selection(Selection::caret(end));
            v.click(&mut host, page, x + w / 2.0, y + down, false, 1);
            assert!(v.state().image.is_some(), "{place}: a click {down} down it");
        }
        v.crop_picture(&mut host, [50.0, 0.0, 0.0, 0.0], (60 * 9525, 110 * 9525), (0, 0));
        assert_eq!(crop_of(&v), [50.0, 0.0, 0.0, 0.0], "{place}");
        assert_eq!(v.overlay_core(&mut host).image.map(|b| b.3), Some(60.0), "{place}");
    }
}

#[test]
fn a_footers_picture_is_picked_on_whichever_page_its_clicked() {
    let (mut v, mut host) = open(&(para("One") + r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"# + &para("Two")));
    assert!(v.page_count() == 2 && v.edit_header_footer(0, crate::StoryKind::Footer));
    v.insert_image(PNG, "image/png", 120.0, 110.0);
    v.layout(&mut host);
    for page in [1, 0] {
        let (x, y, w, h) = pictures_on(&mut v, page)[0];
        v.click(&mut host, page, x + w / 2.0, y + h / 2.0, false, 1);
        let picked = v.overlay_core(&mut host).image.unwrap_or_else(|| panic!("page {page}: it isn't picked"));
        assert!(picked.0 == page && close([picked.1, picked.2, picked.3, picked.4], [x, y, w, h]), "page {page}: {picked:?}");
    }
}

#[test]
fn a_picture_in_a_low_cell_is_picked_anywhere_on_it() {
    let (mut v, mut host) = open(&para("Some text"));
    assert!(v.edit_header_footer(0, crate::StoryKind::Header));
    v.insert_table(4, 2);
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 3, 1, 0]), 0)));
    v.insert_image(PNG, "image/png", 60.0, 40.0);
    v.layout(&mut host);
    let (x, y, w, h) = pictures_on(&mut v, 0)[0];
    for down in [2.0, h - 2.0] {
        v.set_selection(Selection::caret(Pos::new(Path(vec![0, 0, 0, 0]), 0)));
        v.click(&mut host, 0, x + w / 2.0, y + down, false, 1);
        assert!(v.state().image.is_some(), "a click {down} down it");
    }
}

fn pictures_on(v: &mut WordView, page: usize) -> Vec<(f64, f64, f64, f64)> {
    super::drawing_tests::pictures(&v.paint(&mut FixedMeasurer::default(), page).items)
}

#[test]
fn an_edited_picture_loses_its_drawing_in_svg() {
    let twin = r#"<a:extLst><a:ext uri="{28A0092B-C50C-407E-A947-70E740481C1C}"/><a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rIdPic"/></a:ext></a:extLst>"#;
    let picture = super::drawing_tests::PICTURE
        .replace(r#"<a:blip r:embed="rIdPic"/>"#, &format!(r#"<a:blip r:embed="rIdPic" r:link="rIdPic">{twin}</a:blip>"#));
    let floats = anchored(OVER, &at(("column", 0), ("paragraph", 0)), (80, 40), &picture);
    let inline = format!(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="762000" cy="381000"/><a:graphic>{picture}</a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    );
    for markup in [inline, floats] {
        // Untouched, it keeps it, also when another relationship to the picture comes first.
        let mut pkg = office_core::opc::Package::read(&doc(&markup, "<w:p/>")).unwrap();
        let mut rels = pkg.rels("word/document.xml").unwrap();
        let own = rels.0.iter().find(|r| r.target.ends_with("p.png")).unwrap().clone();
        rels.0.insert(0, office_core::opc::rels::Relationship { id: "rIdFirst".into(), ..own });
        pkg.put_rels("word/document.xml", &rels);
        let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
        v.insert_text("a");
        assert!(body(&mut v).contains("svgBlip"));

        let new = v.replace_media("word/media/p.png", PNG, "image/png", None);
        assert!(new.is_some());
        let xml = body(&mut v);
        assert!(!xml.contains("svgBlip") && !xml.contains("r:link=") && xml.contains("{28A0092B-C50C-407E-A947-70E740481C1C}"), "{xml}");
        v.undo();
        assert!(body(&mut v).contains("svgBlip"), "undo brings back both");
    }
}

#[test]
fn a_picture_in_a_text_box_is_framed_and_cropped() {
    let text = |turn: &str| shape(&format!("{turn}{BOX}"), &boxed(&(para("Words") + "<w:p/>")), "");
    let open_box = |turn: &str| {
        let (mut v, mut host) = open(&anchored(OVER, &at(("column", 60), ("paragraph", 80)), (300, 200), &text(turn)));
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
        v.pick_anchored(0);
        assert!(act(&mut v, json!({ "do": "text" })) && v.editing_box());
        v.insert_image(PNG, "image/png", 120.0, 60.0);
        let to = v.selection().focus.clone();
        v.set_selection(Selection { anchor: Pos::new(to.path.clone(), to.offset - 3), focus: to });
        (v, host)
    };
    let (mut v, mut host) = open_box("");
    let shown = v.overlay_core(&mut host);
    let (page, x, y, w, h) = shown.image.expect("a box around it");
    assert!(shown.editing.is_some(), "the text box is still being edited");
    let drawn = pictures_in(&v.paint(&mut host, page).items, (0.0, 0.0));
    assert!(drawn.iter().any(|d| close(*d, [x, y, w, h])), "{x} {y} {w} {h} isn't where it's drawn: {drawn:?}");
    v.crop_picture(&mut host, [0.0, 0.0, 50.0, 0.0], (60 * 9525, 60 * 9525), (0, 0));
    assert_eq!((crop_of(&v), v.overlay_core(&mut host).image.map(|b| b.3)), ([0.0, 0.0, 50.0, 0.0], Some(60.0)));
    assert!(v.editing_box() && body(&mut v).contains(r#"<a:srcRect r="50000"/>"#));
    v.undo();
    assert_eq!(crop_of(&v), [0.0; 4]);

    // In a box that's turned it has none, as in a turned cell: its handles would lie beside it.
    let (mut v, mut host) = open_box(r#"<a:xfrm rot="2700000"/>"#);
    assert!(v.state().image.is_some() && v.overlay_core(&mut host).image.is_none());
}

/// Where pictures are drawn on the page, in shapes too.
fn pictures_in(items: &[Item], (dx, dy): (f64, f64)) -> Vec<[f64; 4]> {
    let one = |i: &Item| match i {
        Item::Image { x, y, w, h, .. } => vec![[dx + x, dy + y, *w, *h]],
        Item::Group { x, y, items, .. } => pictures_in(items, (dx + x, dy + y)),
        _ => Vec::new(),
    };
    items.iter().flat_map(one).collect()
}
