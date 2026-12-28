use office_core::formats::xlsx::chart::DRAWING_TYPE;
use office_core::model::{CellRef, Kind, Range};
use office_core::opc::Package;
use office_engine::collab::TestRoom;
use office_engine::measure::FixedMeasurer;
use serde_json::{json, Value};

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot a real one";

fn ask(v: &mut SheetsView, mut ask: Value) -> Value {
    ask["ask"] = json!("shapes");
    ask["sheet"] = json!(0);
    serde_json::from_str(&crate::view::pivot::ask::answer(v, &mut FixedMeasurer::default(), &ask.to_string())).unwrap()
}

fn done(v: &mut SheetsView, what: Value) -> Value {
    let out = ask(v, what.clone());
    assert!(out.get("error").is_none(), "{what}: {out}");
    out
}

/// A sheet as Excel writes one: a picture, a rectangle and an ellipse of one number, a line, and a chart.
fn book() -> Vec<u8> {
    let mut v = SheetsView::blank(Kind::Sheets);
    for row in 0..4 {
        v.set_input(0, CellRef::new(row, 0), &format!("{}", row + 1));
    }
    v.add_chart(0, Range { start: CellRef::new(0, 0), end: CellRef::new(3, 0) }, office_core::model::ChartKind::Column).unwrap();
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let chart = String::from_utf8(pkg.part("xl/drawings/drawing1.xml").unwrap().to_vec()).unwrap();
    let chart = &chart[chart.find("<xdr:twoCellAnchor").unwrap()..chart.find("</xdr:wsDr>").unwrap()];
    pkg.put("xl/media/image1.png", PNG.to_vec(), "image/png");
    let rid = pkg.relate("xl/drawings/drawing1.xml", "image", "xl/media/image1.png").unwrap();
    let link = pkg.relate_external("xl/drawings/drawing1.xml", "hyperlink", "https://example.com/").unwrap();
    let anchor = |row: u32, says: &str, inside: &str| {
        let at = |tag: &str, col: u32, row: u32| {
            format!(
                "<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>"
            )
        };
        format!("<xdr:twoCellAnchor{says}>{}{}{inside}<xdr:clientData/></xdr:twoCellAnchor>", at("from", 1, row), at("to", 3, row + 2))
    };
    let sp = |id: u32, name: &str, preset: &str| {
        format!(
            r#"<xdr:sp macro="" textlink=""><xdr:nvSpPr><xdr:cNvPr id="{id}" name="{name}"><a:hlinkClick r:id="{link}"/></xdr:cNvPr><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm><a:prstGeom prst="{preset}"><a:avLst/></a:prstGeom></xdr:spPr><xdr:style><a:lnRef idx="2"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></xdr:style><xdr:txBody><a:bodyPr vertOverflow="clip"/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1100"/><a:t>{name}</a:t></a:r></a:p></xdr:txBody></xdr:sp>"#
        )
    };
    let pic = format!(
        r#"<xdr:pic><xdr:nvPicPr><xdr:cNvPr id="2" name="Picture 1" descr="A cat"/><xdr:cNvPicPr><a:picLocks noChangeAspect="1"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>"#
    );
    let xml = format!(
        r#"<xdr:wsDr xmlns:xdr="{}" xmlns:a="{}" xmlns:r="{}">{}{}{chart}{}</xdr:wsDr>"#,
        ns::XDR,
        ns::A,
        ns::R,
        anchor(1, r#" editAs="oneCell""#, &pic),
        anchor(4, "", &sp(3, "Box", "rect")),
        anchor(7, r#" editAs="absolute""#, &sp(3, "Round", "ellipse")),
    );
    pkg.put("xl/drawings/drawing1.xml", xml.into_bytes(), DRAWING_TYPE);
    pkg.to_bytes().unwrap()
}

fn open(bytes: &[u8]) -> SheetsView {
    SheetsView::open(bytes, "shapes.xlsx").unwrap()
}

fn drawing(bytes: &[u8]) -> String {
    String::from_utf8(Package::read(bytes).unwrap().part("xl/drawings/drawing1.xml").unwrap().to_vec()).unwrap()
}

/// Each one's number, name and place, back to front, and `|` where the charts are.
fn all(v: &mut SheetsView) -> String {
    let mut front = false;
    let places = v.pictures(0);
    let of = |p: &crate::view::PictureView| {
        let bar = if p.front && !std::mem::replace(&mut front, p.front) { "| " } else { "" };
        format!("{bar}{} {} {},{} {}x{}", p.id, p.name.clone().unwrap_or_default(), p.x.round(), p.y.round(), p.w.round(), p.h.round())
    };
    places.iter().map(of).collect::<Vec<_>>().join("; ")
}

const AS_READ: &str = "2 A cat 64,20 128x40; 3 Box 64,80 128x40; | 6 Round 64,140 128x40";

fn read_as(v: &mut SheetsView) -> String {
    // The second one of a number gets the next.
    let id = v.pictures(0)[2].id;
    AS_READ.replace("| 6 ", &format!("| {id} "))
}

#[test]
fn changed_shapes_are_the_same_after_saving_and_undo_leaves_the_file_as_it_was() {
    let bytes = book();
    let mut v = open(&bytes);
    let was = read_as(&mut v);
    assert_eq!(all(&mut v), was);
    let round = v.pictures(0)[2].id;

    done(&mut v, json!({ "shape": "place", "places": [{ "id": 2, "x": 200.0, "y": 100.0, "w": 60.0, "h": 30.0 }] }));
    done(&mut v, json!({ "shape": "place", "places": [{ "id": 3, "x": 10.0, "y": 80.0, "w": 100.0, "h": 40.0, "rot": 90.0 }] }));
    let red = json!({ "looks": { "fill": { "kind": "color", "hex": "#FF0000" }, "line": { "width": 3.0 } }, "alt": { "text": "A box", "decorative": false } });
    done(&mut v, json!({ "shape": "set", "ids": [3], "patch": red }));
    done(&mut v, json!({ "shape": "restack", "ids": [2], "how": "front" }));
    done(&mut v, json!({ "shape": "set", "ids": [round], "patch": { "moves": "withCells" } }));
    let look = |v: &mut SheetsView| done(v, json!({ "shape": "look", "ids": [3] }));
    let is = look(&mut v);
    assert_eq!((&is["looks"]["fill"]["hex"], &is["looks"]["line"]["width"]), (&json!("#FF0000"), &json!(3.0)));
    let one = &is["shapes"][0];
    assert_eq!((&one["x"], &one["w"], &one["h"], &one["rot"]), (&json!(10.0), &json!(100.0), &json!(40.0), &json!(90.0)));
    assert_eq!((&one["alt"]["text"], &is["restack"]), (&json!("A box"), &json!(["front", "forward"])));
    // Turned on its side, it's anchored to the cells it covers.
    let now = format!("3 A box 40,50 40x100; | {round} Round 64,140 128x40; 2 A cat 200,100 60x30");
    assert_eq!(all(&mut v), now);

    let saved = v.save().unwrap();
    let mut back = open(&saved);
    assert_eq!(all(&mut back), now);
    assert_eq!(look(&mut back), is);
    let xml = drawing(&saved);
    let of = |name: &str| {
        let at = xml.find(name).unwrap();
        &xml[xml[..at].rfind("<xdr:twoCellAnchor").unwrap()..at + xml[at..].find("</xdr:twoCellAnchor>").unwrap()]
    };
    assert!(of("\"Box\"").contains(r#"<a:srgbClr val="FF0000"/>"#) && of("\"Box\"").contains("hlinkClick"), "{}", of("\"Box\""));
    assert!(!xml.contains("nvPr/") && !xml.contains("media:") && !xml.contains("rel:"), "{xml}");
    assert_eq!(xml.matches("<xdr:twoCellAnchor").count(), 4);
    assert!(of("\"Round\"").contains(r#"editAs="twoCell""#));
    let pkg = Package::read(&saved).unwrap();
    assert_eq!(pkg.rels("xl/drawings/drawing1.xml").unwrap().0.len(), 3, "each picture, link and chart is related once");

    while v.undo() {}
    assert_eq!(all(&mut v), was);
    assert_eq!(drawing(&v.save().unwrap()), drawing(&bytes));
    while v.redo() {}
    assert_eq!(all(&mut v), now);
}

#[test]
fn a_new_picture_is_in_the_file_and_a_deleted_one_isnt() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let media = v.add_sheet_picture("image/png", PNG);
    let add = json!({ "shape": "picture", "media": media, "name": "", "x": 70.0, "y": 25.0, "w": 100.0, "h": 50.0 });
    let id = done(&mut v, add)["id"].as_u64().unwrap();
    assert_eq!(all(&mut v), format!("{id} Picture 1 70,25 100x50"));
    let at = json!({ "id": id, "x": 80.0, "y": 25.0, "w": 90.0, "h": 50.0 });
    done(&mut v, json!({ "shape": "crop", "crop": [0.1, 0.0, 0.0, 0.0], "to": at }));
    let saved = v.save().unwrap();
    let mut back = open(&saved);
    assert_eq!(all(&mut back), format!("{id} Picture 1 80,25 90x50"));
    assert_eq!(back.pictures(0)[0].crop, Some([0.1, 0.0, 0.0, 0.0]));
    let media = back.pictures(0)[0].media.clone();
    assert_eq!(&*back.media(&media).unwrap().0, PNG);
    assert_eq!(back.sheets()[0].pictures[0].moves, office_core::model::Moves::ButKeepsSize);

    done(&mut back, json!({ "shape": "delete", "ids": [id] }));
    let pkg = Package::read(&back.save().unwrap()).unwrap();
    assert!(!pkg.part_names().any(|p| p.contains("media") || p.contains("drawing")), "{:?}", pkg.part_names().collect::<Vec<_>>());

    // The one that's left still has its picture, as the chart does its place.
    let mut v = open(&book());
    done(&mut v, json!({ "shape": "delete", "ids": [2] }));
    let mut back = open(&v.save().unwrap());
    assert!(all(&mut back).starts_with("3 Box 64,80 128x40; | "));
    assert_eq!(back.charts(0).len(), 1);
}

/// Two people change one shape, stack another, delete one and put in rows, all at once.
#[test]
fn shapes_changed_by_two_people_at_once_keep_both_changes() {
    for first in 0..2 {
        let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
        let red = json!({ "looks": { "fill": { "kind": "color", "hex": "#FF0000" } } });
        done(&mut room.views[0], json!({ "shape": "set", "ids": [3], "patch": red }));
        done(&mut room.views[0], json!({ "shape": "place", "places": [{ "id": 2, "x": 0.0, "y": 40.0, "w": 64.0, "h": 40.0 }] }));
        let named = json!({ "looks": { "line": { "width": 4.0 } }, "alt": { "text": "Mine", "decorative": false } });
        done(&mut room.views[1], json!({ "shape": "set", "ids": [3], "patch": named }));
        done(&mut room.views[1], json!({ "shape": "place", "places": [{ "id": 3, "x": 128.0, "y": 80.0, "w": 128.0, "h": 40.0 }] }));
        room.views[1].shift_rows(0, 0, 1);
        room.send(first);
        room.send(1 - first);
        room.sync();
        for v in room.views.iter_mut() {
            let now = all(v);
            assert!(now.starts_with("2 A cat 0,60 64x40; 3 Mine 128,100 128x40; | "), "{first} first: {now}");
            let is = done(v, json!({ "shape": "look", "ids": [3] }));
            assert_eq!((&is["looks"]["fill"]["hex"], &is["looks"]["line"]["width"]), (&json!("#FF0000"), &json!(4.0)), "{first} first");
        }
        // One's undo leaves the other's.
        assert!(room.views[0].undo() && room.views[0].undo());
        room.sync();
        for v in room.views.iter_mut() {
            assert!(all(v).starts_with("2 A cat 64,40 128x40; 3 Mine 128,100 128x40; | "), "{first} first: {}", all(v));
            let is = done(v, json!({ "shape": "look", "ids": [3] }));
            assert_eq!(is["looks"]["line"]["width"], 4.0, "{first} first");
            assert_ne!(is["looks"]["fill"]["hex"], "#FF0000", "{first} first");
        }
    }
}

/// Undo takes back one's own change, not what someone made of it since.
#[test]
fn undo_leaves_what_someone_changed_since() {
    let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
    let paint = |hex: &str| json!({ "shape": "set", "ids": [3], "patch": { "looks": { "fill": { "kind": "color", "hex": hex } } } });
    let to = |x: f64| json!({ "shape": "place", "places": [{ "id": 3, "x": x, "y": 80.0, "w": 128.0, "h": 40.0 }] });
    done(&mut room.views[0], to(10.0));
    done(&mut room.views[0], paint("#FF0000"));
    room.sync();
    done(&mut room.views[1], paint("#00FF00"));
    done(&mut room.views[1], to(20.0));
    room.sync();
    room.views[0].undo();
    room.views[0].undo();
    room.sync();
    for v in room.views.iter_mut() {
        let is = done(v, json!({ "shape": "look", "ids": [3] }));
        assert_eq!((&is["looks"]["fill"]["hex"], &is["shapes"][0]["x"]), (&json!("#00FF00"), &json!(20.0)));
    }
}

/// A drawing's markup without what can be said otherwise: where namespaces are declared, and numbers.
fn plain(xml: &str) -> String {
    let mut parts = xml.split(" xmlns:");
    let mut out = parts.next().unwrap_or_default().to_string();
    // Each is a prefix and an address in quotes.
    out.extend(parts.filter_map(|p| p.splitn(3, '"').nth(2)));
    for number in ["\"rId", "cNvPr id=\""] {
        let mut parts = out.split(number);
        let first = parts.next().unwrap_or_default().to_string();
        out = first + &parts.map(|p| p.trim_start_matches(|c: char| c.is_ascii_digit())).collect::<String>();
    }
    out
}

/// What's done after a save comes back after a crash, or the workbook is kept whole. And so does taking it back.
#[test]
fn shapes_are_there_after_a_crash() {
    use office_engine::collab::JournalTake;
    let place = |id: u32| json!({ "shape": "place", "places": [{ "id": id, "x": 320.0, "y": 25.0, "w": 100.0, "h": 50.0, "rot": 30.0 }] });
    let red = json!({ "looks": { "fill": { "kind": "color", "hex": "#FF0000" } }, "alt": { "text": "Red", "decorative": false } });
    let changes = [
        place(2),
        place(3),
        json!({ "shape": "set", "ids": [3], "patch": red }),
        json!({ "shape": "set", "ids": [2], "patch": { "moves": "not" } }),
        json!({ "shape": "restack", "ids": [3], "how": "front" }),
        json!({ "shape": "delete", "ids": [2] }),
        json!({ "shape": "delete", "ids": [3] }),
        json!({ "shape": "picture", "media": "new", "name": "", "x": 0.0, "y": 0.0, "w": 10.0, "h": 10.0 }),
        json!({ "shape": "new", "preset": "ellipse", "x": 8.0, "y": 8.0, "w": 96.0, "h": 40.0, "text": "Hello" }),
        json!({ "shape": "group", "ids": [2, 3] }),
    ];
    // The file's own shapes, some of them changed, and a new picture that was saved.
    let changed = |v: &mut SheetsView| {
        let media = v.add_sheet_picture("image/png", b"another");
        done(v, json!({ "shape": "delete", "ids": [2] }));
        done(v, json!({ "shape": "picture", "media": media, "name": "", "x": 300.0, "y": 25.0, "w": 100.0, "h": 50.0 }));
        let id = v.pictures(0).iter().map(|p| p.id).max().unwrap();
        v.change_shapes(0, |all| all.iter_mut().filter(|p| p.id == id).for_each(|p| p.id = 2));
        done(v, json!({ "shape": "set", "ids": [3], "patch": { "looks": { "line": { "width": 4.0 } } } }));
        let media = v.add_sheet_picture("image/png", b"a fill");
        done(v, json!({ "shape": "set", "ids": [3], "patch": { "looks": { "fill": { "kind": "picture", "media": media } } } }));
    };
    for (own, change) in [false, true].into_iter().flat_map(|own| changes.iter().map(move |c| (own, c.clone()))) {
        let mut v = open(&book());
        if own {
            changed(&mut v);
        }
        let mut crash = |what: &str, act: &dyn Fn(&mut SheetsView)| {
            v.recovery_start();
            let mut back = open(&v.save().unwrap());
            act(&mut v);
            match v.recovery_take() {
                JournalTake::Delta(log) => assert!(back.recovery_apply(&log), "{own} {change} {what}"),
                JournalTake::Invalidated => return false,
                JournalTake::Empty => panic!("{change} changed nothing"),
            }
            assert_eq!(all(&mut back), all(&mut v), "{own} {change} {what}");
            let [is, was] = [&mut back, &mut v].map(|v| plain(&drawing(&v.save().unwrap())));
            assert_eq!(is, was, "{own} {change} {what}");
            let media = |v: &mut SheetsView| {
                let pkg = Package::read(&v.save().unwrap()).unwrap();
                let mut names: Vec<String> = pkg.part_names().filter(|n| n.starts_with("xl/media/")).map(str::to_string).collect();
                names.sort();
                names
            };
            assert_eq!(media(&mut back), media(&mut v), "{own} {change} {what}");
            true
        };
        let logged = crash("made", &|v| {
            let mut change = change.clone();
            if change["media"] == "new" {
                change["media"] = json!(v.add_sheet_picture("image/png", b"a third"));
            }
            done(v, change);
        });
        assert!(logged || change["shape"] == "picture" || change["shape"] == "group", "{change}");
        crash("undone", &|v| assert!(v.undo()));
        crash("again", &|v| assert!(v.redo()));
    }
}

/// One that keeps its size does when a column gets wider, and one that doesn't move stays, in one undo step.
#[test]
fn shapes_go_with_their_cells_as_they_say() {
    let mut v = open(&book());
    let was = all(&mut v);
    v.around_shapes(0, |v| v.set_column_width(0, 0, Some(100.0)));
    v.around_shapes(0, |v| v.set_column_width(0, 2, Some(200.0)));
    let wide = all(&mut v);
    assert!(wide.starts_with("2 A cat 100,20 128x40; 3 Box 100,80 264x40; | ") && wide.ends_with("64,140 128x40"), "{wide}");
    assert!(v.undo() && v.undo());
    assert_eq!(all(&mut v), was);
}

/// Two people fill and outline one shape at once: it has one of the fills, and both see it.
#[test]
fn a_shape_filled_two_ways_at_once_has_one_fill() {
    // Set out over lines, as some apps write it.
    let mut pkg = Package::read(&book()).unwrap();
    let xml = drawing(&book()).replace("<xdr:spPr>", "<xdr:spPr>\n  ").replace("<xdr:style>", "\n  <xdr:style>");
    pkg.put("xl/drawings/drawing1.xml", xml.into_bytes(), DRAWING_TYPE);
    let book = pkg.to_bytes().unwrap();
    for first in 0..2 {
        let mut room = TestRoom::from_views(vec![open(&book), open(&book)]);
        let gradient = json!({ "kind": "gradient", "stops": [[0, "#FFFFFF"], [100, "#FFFF99"]] });
        for (i, looks) in [json!({ "fill": { "kind": "color", "hex": "#FF0000" }, "line": { "width": 4.0 } }), json!({ "fill": gradient })]
            .into_iter()
            .enumerate()
        {
            done(&mut room.views[i], json!({ "shape": "set", "ids": [3], "patch": { "looks": looks } }));
        }
        room.send(first);
        room.send(1 - first);
        room.sync();
        let [a, b] = [0, 1].map(|i| drawing(&room.views[i].save().unwrap()));
        let props = &a[a.find("<xdr:spPr").unwrap()..];
        let props = props.split("</xdr:spPr>").find(|p| p.contains("<a:ln ")).unwrap();
        let shape = &props[props.rfind("<a:prstGeom").unwrap()..props.rfind("<a:ln ").unwrap()];
        assert_eq!(shape.matches("Fill").count() / 2, 1, "{first} first: {shape}");
        assert_eq!(a, b, "{first} first");
    }
}

/// Someone's undo of a restack leaves where someone else has put the shape since.
#[test]
fn undo_leaves_a_shape_someone_restacked_since() {
    let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
    done(&mut room.views[0], json!({ "shape": "restack", "ids": [3], "how": "front" }));
    room.sync();
    done(&mut room.views[1], json!({ "shape": "restack", "ids": [3], "how": "back" }));
    room.sync();
    room.views[0].undo();
    room.sync();
    for v in room.views.iter_mut() {
        assert!(all(v).starts_with("3 Box 64,80 128x40; 2 A cat"), "{}", all(v));
    }
}

/// Those in the file that are anchored to one cell or none can be told how to go with the cells, and one that keeps its
/// size does when a tall row under it is deleted.
#[test]
fn how_shapes_go_with_cells_is_in_the_file() {
    let mut pkg = Package::read(&book()).unwrap();
    let xml = drawing(&book());
    let to = &xml[xml.find("<xdr:to>").unwrap()..xml.find("</xdr:to>").unwrap() + "</xdr:to>".len()];
    let one = xml
        .replacen(r#"<xdr:twoCellAnchor editAs="oneCell">"#, "<xdr:oneCellAnchor>", 1)
        .replacen(to, r#"<xdr:ext cx="1219200" cy="381000"/>"#, 1)
        .replacen("</xdr:twoCellAnchor>", "</xdr:oneCellAnchor>", 1);
    pkg.put("xl/drawings/drawing1.xml", one.into_bytes(), DRAWING_TYPE);
    let mut v = open(&pkg.to_bytes().unwrap());
    assert_eq!(all(&mut v), read_as(&mut v));
    done(&mut v, json!({ "shape": "set", "ids": [2], "patch": { "moves": "withCells" } }));
    done(&mut v, json!({ "shape": "set", "ids": [3], "patch": { "moves": "butKeepsSize" } }));
    let mut back = open(&v.save().unwrap());
    assert_eq!(all(&mut back), read_as(&mut v));
    back.around_shapes(0, |v| v.set_column_width(0, 1, Some(164.0)));
    assert!(all(&mut back).starts_with("2 A cat 64,20 228x40; 3 Box 64,80 128x40; "), "{}", all(&mut back));
    back.around_shapes(0, |v| v.set_row_height(0, 4, Some(30.0)));
    back.around_shapes(0, |v| v.shift_rows(0, 4, -1));
    assert!(all(&mut back).contains("3 Box 64,80 128x40"), "{}", all(&mut back));
}

/// A new picture's number is none of the charts', a crop is undone at once, and a turned picture is all printed.
#[test]
fn a_picture_beside_charts_is_cropped_turned_and_printed() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "1");
    for _ in 0..2 {
        v.add_chart(0, Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) }, office_core::model::ChartKind::Column).unwrap();
    }
    let mut v = open(&v.save().unwrap());
    let media = v.add_sheet_picture("image/png", PNG);
    let add = json!({ "shape": "picture", "media": media, "name": "", "x": 0.0, "y": 0.0, "w": 40.0, "h": 200.0 });
    let id = done(&mut v, add)["id"].as_u64().unwrap();
    let xml = drawing(&v.save().unwrap());
    assert_eq!(xml.matches(&format!(r#"cNvPr id="{id}""#)).count(), 1, "{xml}");

    let was = all(&mut v);
    done(&mut v, json!({ "shape": "crop", "crop": [0.0, 0.5, 0.0, 0.0], "to": { "id": id, "x": 0.0, "y": 100.0, "w": 40.0, "h": 100.0 } }));
    assert!(v.undo());
    assert_eq!((all(&mut v), v.pictures(0)[0].crop), (was, None));

    while !v.sheets()[0].charts.is_empty() {
        v.delete_chart(0, 0);
    }
    let mut host = FixedMeasurer::default();
    let last = |v: &mut SheetsView, host: &mut FixedMeasurer| v.print_ranges(host, 0)[0].range.end.col;
    assert_eq!(last(&mut v, &mut host), 0);
    done(&mut v, json!({ "shape": "place", "places": [{ "id": id, "x": 12.0, "y": 0.0, "w": 40.0, "h": 200.0, "rot": 30.0 }] }));
    assert_eq!(last(&mut v, &mut host), 1);
}

/// Shapes restacked together land together for everyone, and undoing it leaves what someone else did to one of them.
#[test]
fn restacked_shapes_land_in_the_same_order_everywhere() {
    let restack = |ids: &[u32], how: &str| json!({ "shape": "restack", "ids": ids, "how": how });
    let ids = |v: &mut SheetsView| v.pictures(0).iter().map(|p| p.id).collect::<Vec<_>>();
    let mut v = open(&book());
    let round = v.pictures(0)[2].id;
    let new =
        json!({ "shape": "picture", "media": v.add_sheet_picture("image/png", PNG), "name": "", "x": 0.0, "y": 0.0, "w": 9.0, "h": 9.0 });
    let last = done(&mut v, new)["id"].as_u64().unwrap() as u32;
    done(&mut v, restack(&[2, 3], "front"));
    let bytes = v.save().unwrap();
    let mut room = TestRoom::from_views(vec![open(&bytes), open(&bytes)]);
    assert_eq!(ids(&mut room.views[0]), [round, last, 2, 3]);
    done(&mut room.views[0], restack(&[2, 3], "back"));
    room.sync();
    assert_eq!([0, 1].map(|i| ids(&mut room.views[i])), [[2, 3, round, last]; 2]);
    assert!(room.views[0].undo());
    room.sync();
    assert_eq!([0, 1].map(|i| ids(&mut room.views[i])), [[round, last, 2, 3]; 2]);

    // One brings the first over the rest. The other takes out the one that was under it, and sends it back again.
    done(&mut room.views[0], restack(&[last], "front"));
    room.sync();
    done(&mut room.views[1], json!({ "shape": "delete", "ids": [round] }));
    done(&mut room.views[1], restack(&[last], "backward"));
    room.sync();
    room.views[0].undo();
    room.sync();
    assert_eq!([0, 1].map(|i| ids(&mut room.views[i])), [[2, last, 3]; 2]);
}

/// A column that's made wider keeps a picture's size, but not in the place someone has moved it from meanwhile.
#[test]
fn a_moved_shape_stays_where_it_was_moved_when_columns_change() {
    for first in 0..2 {
        let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
        room.views[0].around_shapes(0, |v| v.set_column_width(0, 1, Some(100.0)));
        done(&mut room.views[1], json!({ "shape": "place", "places": [{ "id": 2, "x": 0.0, "y": 300.0, "w": 60.0, "h": 40.0 }] }));
        room.send(first);
        room.send(1 - first);
        room.sync();
        for v in room.views.iter_mut() {
            assert!(all(v).starts_with("2 A cat 0,300 60x40; "), "{first} first: {}", all(v));
        }
    }
}

/// A new chart is under what's over the charts there, in the file too.
#[test]
fn a_new_chart_goes_under_the_shapes_over_charts() {
    let mut v = open(&book());
    v.add_chart(0, Range { start: CellRef::new(0, 0), end: CellRef::new(3, 0) }, office_core::model::ChartKind::Line).unwrap();
    let xml = drawing(&v.save().unwrap());
    let at = |what: &str| xml.rfind(what).unwrap();
    assert!(at("<c:chart ") < at("\"Round\"") && xml.matches("<c:chart ").count() == 2, "{xml}");
    // One that only goes over or under the charts is in the file as well.
    let round = v.pictures(0)[2].id;
    let mut v = open(&v.save().unwrap());
    done(&mut v, json!({ "shape": "restack", "ids": [round], "how": "backward" }));
    let now = all(&mut v);
    assert!(!now.contains('|'), "{now}");
    assert_eq!(all(&mut open(&v.save().unwrap())), now);
    // Several next to each other cross the charts together.
    let ids: Vec<u32> = v.pictures(0).iter().map(|p| p.id).collect();
    for how in ["forward", "backward"] {
        done(&mut v, json!({ "shape": "restack", "ids": ids, "how": how }));
        assert!(v.pictures(0).iter().all(|p| p.front == (how == "forward")), "{how}: {}", all(&mut v));
    }
}

/// Undoing one step forward leaves a shape at the front that someone else brought there since, and the others with it.
/// Undoing a change to alt text leaves it out where someone took it out since.
#[test]
fn undo_leaves_what_someone_did_to_the_same_shape() {
    let restack = |id: u32, how: &str| json!({ "shape": "restack", "ids": [id], "how": how });
    let ids = |v: &mut SheetsView| v.pictures(0).iter().map(|p| p.id).collect::<Vec<_>>();
    let mut v = open(&book());
    let round = v.pictures(0)[2].id;
    let new =
        json!({ "shape": "picture", "media": v.add_sheet_picture("image/png", PNG), "name": "", "x": 0.0, "y": 0.0, "w": 9.0, "h": 9.0 });
    let last = done(&mut v, new)["id"].as_u64().unwrap() as u32;
    for id in [round, last] {
        done(&mut v, restack(id, "back"));
    }
    let bytes = v.save().unwrap();
    let mut room = TestRoom::from_views(vec![open(&bytes), open(&bytes)]);
    assert_eq!(ids(&mut room.views[0]), [last, round, 2, 3]);
    done(&mut room.views[0], restack(round, "forward"));
    room.sync();
    done(&mut room.views[1], restack(round, "front"));
    room.sync();
    assert!(!room.views[0].undo() || ids(&mut room.views[0]) == [last, 2, 3, round]);
    room.sync();
    assert_eq!([0, 1].map(|i| ids(&mut room.views[i])), [[last, 2, 3, round]; 2]);

    let alt = |text: &str| json!({ "shape": "set", "ids": [2], "patch": { "alt": { "text": text, "decorative": false } } });
    done(&mut room.views[0], alt("A dog"));
    room.sync();
    done(&mut room.views[1], alt(""));
    room.sync();
    room.views[0].undo();
    room.sync();
    for v in room.views.iter_mut() {
        assert_eq!(done(v, json!({ "shape": "look", "ids": [2] }))["shapes"][0]["alt"]["text"], "");
    }
}

/// What someone does to a picture that's gone doesn't happen to the one put in for it.
#[test]
fn a_new_picture_never_gets_the_number_of_a_deleted_one() {
    let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
    let add = |v: &mut SheetsView, bytes: &[u8]| {
        let media = v.add_sheet_picture("image/png", bytes);
        let new = json!({ "shape": "picture", "media": media, "name": "", "x": 0.0, "y": 300.0, "w": 60.0, "h": 40.0 });
        done(v, new)["id"].as_u64().unwrap()
    };
    let wrong = add(&mut room.views[0], b"the wrong one");
    room.sync();
    done(&mut room.views[0], json!({ "shape": "delete", "ids": [wrong] }));
    let right = add(&mut room.views[0], b"the right one");
    done(&mut room.views[1], json!({ "shape": "delete", "ids": [wrong] }));
    room.sync();
    for v in room.views.iter_mut() {
        assert!(v.pictures(0).iter().any(|p| u64::from(p.id) == right), "{wrong} {right}: {}", all(v));
    }
}

/// New ones say what Excel's own do, and what PowerPoint has that Excel doesn't stays out.
#[test]
fn new_shapes_and_text_boxes_are_as_excel_makes_them() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let new = |preset: Value, x: f64| json!({ "shape": "new", "preset": preset, "x": x, "y": 20.0, "w": 96.0, "h": 40.0, "text": "Hello" });
    let ids: Vec<u64> = [new(json!(null), 64.0), new(json!("ellipse"), 192.0), new(json!("straightConnector1"), 320.0)]
        .map(|n| done(&mut v, n)["id"].as_u64().unwrap())
        .into();
    let xml = drawing(&v.save().unwrap());
    let white = r#"<a:solidFill><a:schemeClr val="lt1"/></a:solidFill><a:ln w="9525" cmpd="sng"><a:solidFill><a:schemeClr val="lt1"><a:shade val="50000"/></a:schemeClr></a:solidFill></a:ln>"#;
    for has in [
        r#"<xdr:cNvSpPr txBox="1"/>"#,
        white,
        r#"<a:bodyPr vertOverflow="clip" horzOverflow="clip" wrap="square" rtlCol="0" anchor="t"/>"#,
        r#"<a:bodyPr vertOverflow="clip" horzOverflow="clip" rtlCol="0" anchor="t"/>"#,
        r#"<a:prstGeom prst="ellipse">"#,
        r#"macro="" textlink="""#,
        r#"sz="1100""#,
        "<xdr:cxnSp macro=\"\">",
    ] {
        assert!(xml.contains(has) || xml.contains(&has.replace(r#"macro="" textlink="""#, r#"textlink="" macro="""#)), "{has} in {xml}");
    }
    assert!(!xml.contains("nvPr>") && !xml.contains("<p:"), "{xml}");
    done(&mut v, json!({ "shape": "group", "ids": ids }));
    assert_eq!(v.pictures(0).len(), 1);
    assert!(v.undo());
    assert_eq!(v.pictures(0).len(), 3);
    let copied = done(&mut v, json!({ "shape": "copy", "ids": ids }));
    let pasted = done(&mut v, json!({ "shape": "paste", "shapes": copied, "x": 0.0, "y": 100.0 }));
    assert_eq!(pasted["ids"].as_array().unwrap().len(), 3);
    let numbers: std::collections::HashSet<u32> = v.pictures(0).iter().map(|p| p.id).collect();
    assert_eq!(numbers.len(), 6);
    let first = &v.pictures(0)[3];
    assert_eq!((first.x.round(), first.y.round()), (0.0, 100.0));
}

/// Typing is one step to undo, and goes on from where the caret was.
#[test]
fn text_is_typed_where_the_caret_is() {
    let mut v = open(&book());
    let mut held = json!({ "id": 3, "anchor": [[0], 3], "focus": [[0], 3] });
    for act in [
        json!({ "cmd": "insertText", "text": "e" }),
        json!({ "cmd": "insertText", "text": "s" }),
        json!({ "cmd": "enter" }),
        json!({ "cmd": "insertText", "text": "New" }),
        json!({ "cmd": "moveCaret", "to": "lineStart", "extend": true }),
        json!({ "cmd": "textStyle", "patch": { "bold": true } }),
    ] {
        let out = done(&mut v, json!({ "shape": "write", "held": held, "act": act }));
        held = out["held"].clone();
        assert!(out["overlay"]["caret"].is_array() || !out["overlay"]["rects"].as_array().unwrap().is_empty(), "{out}");
    }
    let says = |v: &mut SheetsView| done(v, json!({ "shape": "look", "ids": [3] }))["shapes"][0]["text"].clone();
    assert_eq!(says(&mut v), "Boxes\nNew");
    let xml = drawing(&v.save().unwrap());
    assert!(xml.contains("<a:t>Boxes</a:t>") && xml.contains(r#"b="1""#), "{xml}");
    for now in ["Boxes\nNew", "Boxes\n", "Boxes", "Box"] {
        assert!(v.undo());
        assert_eq!(says(&mut v).as_str().unwrap().trim_end(), now.trim_end());
    }
    assert!(done(
        &mut v,
        json!({ "shape": "write", "held": { "id": 99, "anchor": [[0], 0], "focus": [[0], 0] }, "act": { "cmd": "look" } })
    )
    .is_null());
}

/// Two people group the same shape at once, and one restyles what the other groups.
#[test]
fn a_shape_is_never_in_two_groups() {
    for first in 0..2 {
        let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
        let round = room.views[0].pictures(0)[2].id;
        done(&mut room.views[0], json!({ "shape": "group", "ids": [2, 3] }));
        done(&mut room.views[1], json!({ "shape": "group", "ids": [3, round] }));
        room.send(first);
        room.send(1 - first);
        room.sync();
        for v in room.views.iter_mut() {
            assert_eq!(v.pictures(0).len(), 2, "{first} first: {}", all(v));
        }

        let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
        done(&mut room.views[0], json!({ "shape": "group", "ids": [2, 3] }));
        let red = json!({ "looks": { "fill": { "kind": "color", "hex": "#FF0000" } } });
        done(&mut room.views[1], json!({ "shape": "set", "ids": [3], "patch": red }));
        room.send(first);
        room.send(1 - first);
        room.sync();
        for v in room.views.iter_mut() {
            assert_eq!(v.pictures(0).len(), 2);
            let xml = drawing(&v.save().unwrap());
            assert!(xml.contains("<xdr:grpSp>") && xml.contains("FF0000") && xml.matches("xmlns:a=").count() == 1, "{xml}");
        }
        // Once someone changes the group, taking it back would leave its shapes twice.
        let group = room.views[0].pictures(0).iter().map(|p| p.id).find(|id| *id != round).unwrap();
        done(&mut room.views[1], json!({ "shape": "set", "ids": [group], "patch": { "alt": { "text": "Both", "decorative": false } } }));
        room.sync();
        room.views[0].undo();
        room.sync();
        for v in room.views.iter_mut() {
            assert_eq!(v.pictures(0).len(), 2);
        }
    }
}

/// A line between two shapes goes along when one of them moves, as on a slide.
#[test]
fn attached_lines_follow_their_shapes() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let new = |preset: &str, x: f64, y: f64, w: f64, h: f64| json!({ "shape": "new", "preset": preset, "x": x, "y": y, "w": w, "h": h });
    let [a, b, line] =
        [new("rect", 64.0, 100.0, 64.0, 40.0), new("rect", 256.0, 100.0, 64.0, 40.0), new("straightConnector1", 128.0, 120.0, 128.0, 0.0)]
            .map(|n| done(&mut v, n)["id"].as_u64().unwrap());
    let ends = format!(r#"<a:stCxn id="{a}" idx="3" xmlns:a="{0}"/><a:endCxn id="{b}" idx="1" xmlns:a="{0}"/>"#, ns::A);
    v.change_shapes(0, |all| {
        let p = all.iter_mut().find(|p| u64::from(p.id) == line).unwrap();
        let xml = p.xml.get().unwrap().to_xml_string().replace("<xdr:cNvCxnSpPr/>", &format!("<xdr:cNvCxnSpPr>{ends}</xdr:cNvCxnSpPr>"));
        assert!(xml.contains("stCxn"), "{xml}");
        p.xml = Origin::new(parse_element(&xml).unwrap());
    });
    done(&mut v, json!({ "shape": "place", "places": [{ "id": b, "x": 256.0, "y": 200.0, "w": 64.0, "h": 40.0 }] }));
    let places = |v: &mut SheetsView| {
        let all = v.pictures(0);
        let of = |id: u64| all.iter().find(|p| u64::from(p.id) == id).map(|p| [p.x, p.y, p.w, p.h].map(f64::round)).unwrap();
        [of(a), of(b), of(line)]
    };
    assert_eq!(places(&mut v), [[64.0, 100.0, 64.0, 40.0], [256.0, 200.0, 64.0, 40.0], [128.0, 120.0, 128.0, 100.0]]);
    assert!(v.undo());
    assert_eq!(places(&mut v)[1..], [[256.0, 100.0, 64.0, 40.0], [128.0, 120.0, 128.0, 0.0]]);
}

/// Two people write in one text box at once, in paragraphs of their own, and one undoes that.
#[test]
fn two_people_write_in_one_shape() {
    for first in 0..2 {
        let mut v = SheetsView::blank(Kind::Sheets);
        let new = json!({ "shape": "new", "preset": null, "x": 0.0, "y": 0.0, "w": 90.0, "h": 90.0, "text": "One\nTwo\nThree" });
        let id = done(&mut v, new)["id"].clone();
        let bytes = v.save().unwrap();
        let mut room = TestRoom::from_views(vec![open(&bytes), open(&bytes)]);
        let write = |at: u32, text: &str| json!({ "shape": "write", "held": { "id": id, "anchor": [[at], 0], "focus": [[at], 0] }, "act": { "cmd": "insertText", "text": text } });
        done(&mut room.views[0], write(0, "A"));
        done(&mut room.views[1], write(2, "B"));
        room.send(first);
        room.send(1 - first);
        room.sync();
        let says = |v: &mut SheetsView| done(v, json!({ "shape": "look", "ids": [id] }))["shapes"][0]["text"].clone();
        assert_eq!([0, 1].map(|i| says(&mut room.views[i])), ["AOne\nTwo\nBThree"; 2], "{first} first");
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!([0, 1].map(|i| says(&mut room.views[i])), ["One\nTwo\nBThree"; 2], "{first} first");
    }
}

/// Of one paragraph, one types in the middle, and the other makes all of it bold and starts another. All of it counts,
/// whoever's came first, and each takes back only their own.
#[test]
fn two_people_change_one_paragraph_of_a_shape() {
    for first in 0..2 {
        let mut v = SheetsView::blank(Kind::Sheets);
        let new = json!({ "shape": "new", "preset": null, "x": 0.0, "y": 0.0, "w": 90.0, "h": 90.0, "text": "One two" });
        let id = done(&mut v, new)["id"].clone();
        let bytes = v.save().unwrap();
        let mut room = TestRoom::from_views(vec![open(&bytes), open(&bytes)]);
        let held = |at: u32| json!({ "id": id, "anchor": [[0], at], "focus": [[0], at] });
        done(&mut room.views[0], json!({ "shape": "write", "held": held(3), "act": { "cmd": "insertText", "text": "!" } }));
        done(&mut room.views[1], json!({ "shape": "text", "ids": [id], "patch": { "bold": true } }));
        done(&mut room.views[1], json!({ "shape": "write", "held": held(4), "act": { "cmd": "enter" } }));
        room.send(first);
        room.send(1 - first);
        room.sync();
        let says = |v: &mut SheetsView| done(v, json!({ "shape": "look", "ids": [id] }))["shapes"][0]["text"].clone();
        assert_eq!([0, 1].map(|i| says(&mut room.views[i])), ["One! \ntwo"; 2], "{first} first");
        let xml = [0, 1].map(|i| drawing(&room.views[i].save().unwrap()));
        assert_eq!(xml[0], xml[1]);
        assert!(xml[0].contains("b=\"1\"") && !xml[0].contains("xml:space"), "{}", xml[0]);
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!([0, 1].map(|i| says(&mut room.views[i])), ["One \ntwo"; 2], "{first} first");
        let xml = drawing(&room.views[0].save().unwrap());
        assert!(xml.contains("b=\"1\""), "{xml}");
    }
}

/// Every shape in a drawing has a number of its own, in groups too, and none is lost when someone takes a group apart
/// while someone else makes one.
#[test]
fn groups_keep_every_shape_and_number_apart() {
    let numbers = |v: &mut SheetsView| {
        let xml = drawing(&v.save().unwrap());
        let mut all: Vec<String> = xml.split("cNvPr id=\"").skip(1).map(|p| p.split('"').next().unwrap().to_string()).collect();
        all.sort();
        all
    };
    let mut v = open(&book());
    let round = v.pictures(0)[2].id;
    let new = json!({ "shape": "new", "preset": "ellipse", "x": 8.0, "y": 8.0, "w": 96.0, "h": 40.0 });
    let fourth = done(&mut v, new)["id"].as_u64().unwrap();
    let group = done(&mut v, json!({ "shape": "group", "ids": [3, round] }))["ids"][0].clone();
    let bytes = v.save().unwrap();
    for first in 0..2 {
        let mut room = TestRoom::from_views(vec![open(&bytes), open(&bytes)]);
        done(&mut room.views[0], json!({ "shape": "group", "ids": [2, fourth] }));
        done(&mut room.views[1], json!({ "shape": "ungroup", "ids": [group] }));
        room.send(first);
        room.send(1 - first);
        room.sync();
        for v in room.views.iter_mut() {
            assert_eq!(v.pictures(0).len(), 3, "{first} first: {}", all(v));
            let mut all = numbers(v);
            // The chart's, the four shapes' and the new group's.
            assert_eq!(all.len(), 6, "{all:?}");
            all.dedup();
            assert_eq!(all.len(), 6, "{all:?}");
        }
    }
}

/// Moving and restacking a shape as one change does both for everyone.
#[test]
fn several_changes_to_one_shape_all_reach_others() {
    let mut room = TestRoom::from_views(vec![open(&book()), open(&book())]);
    let place = json!({ "shape": "place", "places": [{ "id": 2, "x": 200.0, "y": 100.0, "w": 60.0, "h": 30.0 }] });
    let red = json!({ "shape": "set", "ids": [2], "patch": { "alt": { "text": "Cat", "decorative": false } } });
    done(&mut room.views[0], json!({ "shape": "all", "ops": [place, red, { "shape": "restack", "ids": [2], "how": "front" }] }));
    room.sync();
    let [a, b] = [0, 1].map(|i| all(&mut room.views[i]));
    assert!(a == b && a.ends_with("2 Cat 200,100 60x30"), "{a}\n{b}");
}

/// The caret stays in the text, between letters, when someone else changes it.
#[test]
fn the_caret_goes_to_what_is_left_of_the_text() {
    let mut v = open(&book());
    let write = |held: Value, act: Value| json!({ "shape": "write", "held": held, "act": act });
    for (text, caret) in [("日本語", json!([[0], 0])), ("", json!([[0], 0])), ("Bo", json!([[0], 2]))] {
        done(&mut v, json!({ "shape": "text", "ids": [3], "patch": {}, "says": text }));
        let held = json!({ "id": 3, "anchor": [[0], 2], "focus": [[0], 2] });
        assert_eq!(done(&mut v, write(held, json!({ "cmd": "look" })))["held"]["anchor"], caret, "{text}");
    }
    let held = json!({ "id": 3, "anchor": [[4], 9], "focus": [[4], 9] });
    let out = done(&mut v, write(held, json!({ "cmd": "insertText", "text": "x" })));
    assert_eq!(
        (&out["held"]["anchor"], done(&mut v, json!({ "shape": "look", "ids": [3] }))["shapes"][0]["text"].clone()),
        (&json!([[0], 3]), json!("Box"))
    );
}

/// What a sheet can't have doesn't go on one, and a line's copy is attached to the copies.
#[test]
fn only_what_a_sheet_can_have_is_pasted() {
    let mut deck = SlidesView::blank();
    deck.insert_table(2, 2);
    let table = deck.copy_frames();
    let mut v = open(&book());
    let was = all(&mut v);
    assert!(ask(&mut v, json!({ "shape": "paste", "shapes": table, "x": 0.0, "y": 0.0 })).get("error").is_some());
    assert_eq!(all(&mut v), was);
}

#[test]
fn pasting_from_slides_keeps_the_shape_beside_a_chart_and_table() {
    use office_core::model::{ChartGrouping, ChartKind};

    let mut deck = SlidesView::blank();
    let table = deck.insert_table(2, 2);
    let chart = deck.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let shape = deck.insert_shape("rect", false, [false; 2]);
    deck.select_frames(vec![table, chart, shape]);

    let mut v = open(&book());
    let was = all(&mut v);
    let pasted = done(&mut v, json!({ "shape": "paste", "shapes": deck.copy_frames(), "x": 0.0, "y": 0.0 }));
    assert_eq!(pasted["ids"].as_array().unwrap().len(), 1);
    assert!(v.undo());
    assert_eq!(all(&mut v), was);
}
