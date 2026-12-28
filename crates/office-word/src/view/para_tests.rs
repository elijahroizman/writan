//! Tab stops, borders, shading and what keeps paragraphs together, set and taken off.

use office_core::opc::Package;
use office_core::xml::Element;
use office_engine::collab::TestRoom;
use serde_json::{json, Value};

use super::*;

/// A document of `body`, with a style Framed that has some of each.
fn bytes(body: &str) -> Vec<u8> {
    let mut doc = office_core::model::Document::new(office_core::Kind::Word);
    doc.body = Body::Flow { blocks: vec![Block::Paragraph(Paragraph::text("x"))] };
    let made = Compiler::new().with_layer(Words).write(&doc, office_core::Kind::Word).unwrap();
    let mut pkg = Package::read(&made).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<w:p>").or(xml.find("<w:p ")).unwrap(), xml.find("</w:p>").unwrap() + 6);
    pkg.replace("word/document.xml", format!("{}{body}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    let styles = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let framed = concat!(
        r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Framed"><w:name w:val="Framed"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/>"#,
        r#"<w:pBdr><w:top w:val="double" w:sz="6" w:space="1" w:color="C00000"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="FFF2CC"/>"#,
        r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9000"/><w:tab w:val="left" w:pos="1440"/></w:tabs></w:pPr></w:style></w:styles>"#
    );
    pkg.replace("word/styles.xml", styles.replace("</w:styles>", framed).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

const TWO: &str = r#"<w:p><w:r><w:t>One</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Framed"/></w:pPr><w:r><w:t>Two</w:t></w:r></w:p>"#;

fn select(v: &mut WordView, from: u32, to: u32) {
    v.set_selection(Selection { anchor: Pos::new(Path::top(from), 0), focus: Pos::new(Path::top(to), 1) });
}

fn set(v: &mut WordView, set: Value) {
    v.set_para_format(&serde_json::from_value(set).unwrap());
}

fn format(v: &WordView) -> Value {
    serde_json::to_value(v.para_format()).unwrap()
}

/// A saved paragraph's `w:pPr`, without the namespace it only declares on its own.
fn ppr(v: &mut WordView, n: usize) -> String {
    let doc = Package::read(&v.save().unwrap()).unwrap().xml("word/document.xml").unwrap().root.clone();
    let p = doc.path(ns::W, &["body"]).unwrap().children_named(ns::W, "p").nth(n).unwrap().clone();
    let xml = p.child(ns::W, "pPr").map(Element::to_xml_string).unwrap_or_default();
    xml.replace(r#" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#, "")
}

#[test]
fn a_paragraph_takes_and_loses_each() {
    let mut v = WordView::open(&bytes(TWO)).unwrap();
    select(&mut v, 0, 0);
    let was = ppr(&mut v, 0);
    let side = |side: &str| json!({ "side": side, "line": "single", "size": 8, "color": "2F5496" });
    let tabs = json!([{ "at": 1440, "kind": "center", "leader": "none" }, { "at": 720, "kind": "decimal", "leader": "dot" }]);
    set(&mut v, json!({ "tabs": tabs, "borders": [side("left"), side("top")], "shading": "DDEBF7", "keepNext": true }));
    let line = |side: &str, space: u32| format!(r#"<w:{side} w:val="single" w:sz="8" w:space="{space}" w:color="2F5496"/>"#);
    assert_eq!(
        ppr(&mut v, 0),
        format!(
            r#"<w:pPr><w:keepNext/><w:pBdr>{}{}</w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="DDEBF7"/><w:tabs><w:tab w:val="decimal" w:leader="dot" w:pos="720"/><w:tab w:val="center" w:pos="1440"/></w:tabs></w:pPr>"#,
            line("top", 1),
            line("left", 4)
        )
    );
    // Opened again, it says the same.
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    select(&mut again, 0, 0);
    assert_eq!(format(&again), format(&v));
    assert_eq!((&format(&v)["shading"], &format(&v)["tabs"][0]["at"]), (&json!("DDEBF7"), &json!(720)));

    let none = |side: &str| json!({ "side": side, "line": "none" });
    set(&mut v, json!({ "tabs": [], "borders": [none("left"), none("top")], "shading": "", "keepNext": false }));
    assert_eq!(ppr(&mut v, 0), was);
    v.undo();
    assert_eq!(format(&v), format(&again));
    v.undo();
    assert_eq!(ppr(&mut v, 0), was);
}

#[test]
fn what_the_style_says_is_turned_off_only_where_it_has_to_be() {
    let mut v = WordView::open(&bytes(TWO)).unwrap();
    select(&mut v, 1, 1);
    let styled = format(&v);
    assert_eq!(
        (&styled["keepNext"], &styled["shading"], &styled["borders"][0]["line"]),
        (&json!(true), &json!("FFF2CC"), &json!("double"))
    );
    // The same again changes nothing.
    set(&mut v, json!({ "keepNext": true, "tabs": styled["tabs"], "borders": styled["borders"], "shading": styled["shading"] }));
    assert_eq!(ppr(&mut v, 1), r#"<w:pPr><w:pStyle w:val="Framed"/></w:pPr>"#);
    set(
        &mut v,
        json!({ "keepNext": false, "shading": "", "borders": [{ "side": "top", "line": "none" }], "tabs": [styled["tabs"][1], { "at": 2880, "kind": "left", "leader": "none" }] }),
    );
    assert_eq!(
        ppr(&mut v, 1),
        concat!(
            r#"<w:pPr><w:pStyle w:val="Framed"/><w:keepNext w:val="0"/><w:pBdr><w:top w:val="nil"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="auto"/>"#,
            r#"<w:tabs><w:tab w:val="clear" w:pos="1440"/><w:tab w:val="left" w:pos="2880"/></w:tabs></w:pPr>"#
        )
    );
    // Back as the style has it, it's the style's again.
    let off = ppr(&mut v, 1);
    set(&mut v, json!({ "keepNext": true, "tabs": styled["tabs"], "borders": styled["borders"], "shading": styled["shading"] }));
    assert_eq!(ppr(&mut v, 1), r#"<w:pPr><w:pStyle w:val="Framed"/></w:pPr>"#);
    v.undo();
    assert_eq!(ppr(&mut v, 1), off);
    let now = format(&v);
    assert_eq!((&now["keepNext"], &now["shading"], &now["borders"]), (&json!(false), &json!(""), &json!([])));
    // The same lines are the same, whichever of them the style has.
    let lines = json!([{ "side": "top", "line": "single", "size": 4, "color": "2f5496" }, { "side": "bottom", "line": "single", "size": 4, "color": "auto" }]);
    select(&mut v, 0, 1);
    set(&mut v, json!({ "borders": lines }));
    assert_eq!(format(&v)["borders"].as_array().map(Vec::len), Some(2));
    v.undo();
    // Two that differ say so by saying nothing, and which stops they share.
    select(&mut v, 0, 1);
    let both = format(&v);
    assert_eq!((&both["borders"], &both["shading"], &both["keepLines"]), (&json!([]), &json!(""), &json!(false)));
    assert_eq!((&both["tabs"], &both["tabsDiffer"]), (&json!([]), &json!(true)));
    // A stop more for both leaves the ones only the second has, and so does taking it off.
    let was = [ppr(&mut v, 0), ppr(&mut v, 1)];
    set(&mut v, json!({ "tabs": [{ "at": 4320, "kind": "left", "leader": "none" }] }));
    assert_eq!(format(&v)["tabs"], json!([{ "at": 4320, "kind": "left", "leader": "none" }]));
    select(&mut v, 1, 1);
    assert_eq!(format(&v)["tabs"].as_array().unwrap().iter().map(|t| t["at"].as_i64().unwrap()).collect::<Vec<_>>(), [2880, 4320, 9000]);
    select(&mut v, 0, 1);
    set(&mut v, json!({ "tabs": [] }));
    assert_eq!([ppr(&mut v, 0), ppr(&mut v, 1)], was);
}

#[test]
fn changes_are_tracked_and_shared() {
    let mut v = WordView::open(&bytes(TWO)).unwrap();
    v.set_author("Ada");
    v.set_tracking(true);
    select(&mut v, 0, 0);
    // Nothing to change is no change.
    set(&mut v, json!({ "tabs": [], "shading": "", "borders": [{ "side": "top", "line": "none" }] }));
    assert!(!ppr(&mut v, 0).contains("pPrChange") && !v.state_now().can_undo);
    set(&mut v, json!({ "keepNext": true }));
    let marked = ppr(&mut v, 0);
    assert!(marked.starts_with("<w:pPr><w:keepNext/><w:pPrChange ") && marked.ends_with("<w:pPr/></w:pPrChange></w:pPr>"), "{marked}");
    v.resolve_revisions(false);
    assert!(!ppr(&mut v, 0).contains("keepNext"));

    let b = bytes(TWO);
    let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| WordView::open(&b).unwrap()).collect());
    select(&mut room.views[0], 0, 0);
    set(&mut room.views[0], json!({ "shading": "DDEBF7" }));
    room.views[1].set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
    room.views[1].insert_text("!");
    room.sync();
    for v in &mut room.views {
        assert!(ppr(v, 0).contains("DDEBF7"));
        assert_eq!(office_engine::text::flat(pos::para(v.blocks(StoryId::Body), &Path::top(0)).unwrap()).text, "One!");
    }
    room.views[0].undo();
    room.sync();
    assert!(!ppr(&mut room.views[1], 0).contains("DDEBF7"));
}

/// "Update to match selection" gives a style the selection's, and the paragraph then has none of its own.
#[test]
fn a_style_takes_them_over() {
    let mut v = WordView::open(&bytes(TWO)).unwrap();
    select(&mut v, 1, 1);
    let side = json!({ "side": "bottom", "line": "dashed", "size": 8, "color": "2F5496" });
    set(
        &mut v,
        json!({ "borders": [side], "shading": "DDEBF7", "keepLines": true, "tabs": [{ "at": 2880, "kind": "left", "leader": "none" }] }),
    );
    let look = format(&v);
    v.save_style(&serde_json::from_value(json!({ "id": "Framed", "take": "look" })).unwrap()).unwrap();
    assert_eq!(ppr(&mut v, 1), r#"<w:pPr><w:pStyle w:val="Framed"/></w:pPr>"#);
    assert_eq!(format(&v), look);
}

#[test]
fn a_borders_color_stays_as_word_wrote_it() {
    // (Word cuts 35% off to A5 at times, and rounds it to A6 at others.)
    let borders = r#"<w:p><w:pPr><w:pBdr><w:top w:val="single" w:sz="4" w:space="1" w:color="5A5A5A" w:themeColor="text1" w:themeTint="A5"/></w:pBdr></w:pPr><w:r><w:t>One</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&bytes(borders)).unwrap();
    select(&mut v, 0, 0);
    let mut side = format(&v)["borders"][0].clone();
    assert_eq!(side["color"], "5A5A5A@tx1+35");
    side["size"] = json!(8);
    set(&mut v, json!({ "borders": [side] }));
    let xml = ppr(&mut v, 0);
    assert!(xml.contains(r#"w:sz="8""#) && xml.contains(r#"w:themeTint="A5""#) && xml.contains(r#"w:color="5A5A5A""#), "{xml}");
}

#[test]
fn colors_can_be_the_themes() {
    // As Word writes them: a lighter one is a tint, a darker one a shade, and what it comes to is there too.
    let table = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>"#;
    let mut v = WordView::open(&bytes(&(TWO.to_string() + table))).unwrap();
    let (light, dark) = ("8FAADC@accent1+40", "2F5597@accent1-25");
    select(&mut v, 0, 0);
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    v.set_color(light);
    assert_eq!(v.state().color.as_deref(), Some(light));
    set(&mut v, json!({ "borders": [{ "side": "top", "line": "single", "size": 8, "color": dark }], "shading": "FFF2CC@accent4+80" }));
    let now = format(&v);
    assert_eq!((&now["borders"][0]["color"], &now["shading"]), (&json!(dark), &json!("FFF2CC@accent4+80")));
    let xml = |v: &mut WordView| {
        String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part("word/document.xml").unwrap().to_vec()).unwrap()
    };
    let there = |v: &mut WordView, what: &str| {
        let xml = xml(v);
        assert!(xml.contains(what), "{what} isn't in {xml}");
    };
    there(&mut v, r#"w:themeColor="accent1" w:themeTint="99"/>"#);
    there(&mut v, r#"w:color="2F5597" w:themeColor="accent1" w:themeShade="BF"/>"#);
    there(&mut v, r#"w:fill="FFF2CC" w:themeFill="accent4" w:themeFillTint="33"/>"#);
    // Read back, they say the same, though the file only has 255ths.
    let mut back = WordView::open(&v.save().unwrap()).unwrap();
    back.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    assert!(back.state().color.unwrap().ends_with("@accent1+40"));
    assert_eq!((format(&back)["borders"].clone(), format(&back)["shading"].clone()), (now["borders"].clone(), now["shading"].clone()));
    // Another color leaves nothing of the theme's.
    v.set_color("C00000");
    set(&mut v, json!({ "borders": [{ "side": "top", "line": "single", "size": 8, "color": "C00000" }], "shading": "FFF2CC" }));
    assert!(!ppr(&mut v, 0).contains("theme") && !xml(&mut v).contains("themeColor"));
    // A cell's.
    v.set_selection(Selection::caret(Pos::new(Path([2, 0, 0, 0].into()), 0)));
    v.table_op(TableOp::Fill(Some("000000@tx1".into())));
    there(&mut v, r#"w:fill="000000" w:themeFill="text1"/>"#);
    // Read back it's still the theme's, until it's given the same color as one of its own.
    let mut back = WordView::open(&v.save().unwrap()).unwrap();
    back.set_selection(Selection::caret(Pos::new(Path([2, 0, 0, 0].into()), 0)));
    back.table_op(TableOp::Fill(Some("000000".into())));
    assert!(!xml(&mut back).contains("themeFill="));
    // Black that's the theme's and black that isn't are one color where they're together.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 1) });
    v.set_color("000000");
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 1), focus: Pos::new(Path::top(0), 3) });
    v.set_color("000000@tx1");
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    assert_eq!(v.state().color.as_deref(), Some("000000"));
}
