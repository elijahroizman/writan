//! Making, changing and deleting styles.

use office_core::model::{Body, Document, RunProps};
use office_core::opc::Package;
use office_core::units::Emu;
use office_core::xml::Element;
use office_core::{Compiler, Kind};
use office_engine::collab::{self, TestNet, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::Selection;
use office_engine::testing::each_case;
use serde_json::{json, Value};

use super::*;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:latentStyles w:defLockedState="0" w:count="376"><w:lsdException w:name="Normal" w:qFormat="1"/></w:latentStyles><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:link w:val="Heading1Char"/><w:uiPriority w:val="9"/><w:qFormat/><w:rsid w:val="00A77B3E"/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="0"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:b/><w:bCs/><w:color w:val="2F5496" w:themeColor="accent1" w:themeShade="BF"/><w:kern w:val="28"/><w:sz w:val="32"/><w:szCs w:val="32"/></w:rPr></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:semiHidden/></w:style><w:style w:type="character" w:customStyle="1" w:styleId="Heading1Char"><w:name w:val="Heading 1 Char"/><w:basedOn w:val="DefaultParagraphFont"/><w:link w:val="Heading1"/><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:b/><w:bCs/><w:color w:val="2F5496" w:themeColor="accent1" w:themeShade="BF"/><w:kern w:val="28"/><w:sz w:val="32"/><w:szCs w:val="32"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Clause"><w:name w:val="Clause"/><w:basedOn w:val="Heading1"/><w:rPr><w:i/></w:rPr></w:style></w:styles>"#;

/// A document with these paragraphs and [`STYLES`].
fn bytes(paras: &str) -> Vec<u8> {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: vec![Block::Paragraph(Paragraph::text("x"))] };
    let made = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut pkg = Package::read(&made).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<w:p>").or(xml.find("<w:p ")).unwrap(), xml.find("</w:p>").unwrap() + 6);
    pkg.replace("word/document.xml", format!("{}{paras}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    pkg.replace("word/styles.xml", STYLES.as_bytes().to_vec()).unwrap();
    pkg.to_bytes().unwrap()
}

const TWO: &str = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p><w:p><w:pPr><w:keepNext/><w:shd w:val="clear" w:color="auto" w:fill="FFF2CC"/><w:spacing w:before="120"/><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/><w:w w:val="90"/><w:sz w:val="28"/></w:rPr><w:t>Look </w:t></w:r><w:r><w:rPr><w:b/><w:i/><w:w w:val="90"/><w:sz w:val="28"/></w:rPr><w:t>here</w:t></w:r></w:p><w:p><w:r><w:t>Plain</w:t></w:r></w:p>"#;

fn open() -> WordView {
    WordView::open(&bytes(TWO)).unwrap()
}

fn select(v: &mut WordView, block: u32, from: u32, to: u32) {
    v.set_selection(Selection { anchor: Pos::new(Path::top(block), from), focus: Pos::new(Path::top(block), to) });
}

fn draft(v: Value) -> StyleDraft {
    serde_json::from_value(v).unwrap()
}

fn info(v: &WordView, id: &str) -> StyleInfo {
    v.style_info(&draft(json!({ "id": id }))).unwrap()
}

fn saved(v: &mut WordView, part: &str) -> Element {
    Package::read(&v.save().unwrap()).unwrap().xml(part).unwrap().root.clone()
}

fn style(root: &Element, id: &str) -> Option<String> {
    let el = root.children_named(ns::W, "style").find(|s| s.attr_ns(ns::W, "styleId") == Some(id))?;
    let xml = el.to_xml_string();
    // Without the namespace, which it only declares on its own.
    Some(xml.replace(r#" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#, ""))
}

/// The styles after a save, as strings.
fn sheet(v: &mut WordView) -> Vec<Option<String>> {
    let root = saved(v, "word/styles.xml");
    root.children_named(ns::W, "style").map(|s| style(&root, s.attr_ns(ns::W, "styleId").unwrap())).collect()
}

#[test]
fn a_new_style_takes_over_the_selections_look() {
    let mut v = open();
    let mut host = FixedMeasurer::default();
    select(&mut v, 1, 0, 0);
    let first = v.paint(&mut host, 0).items.len();
    let made = v.style_info(&draft(json!({}))).unwrap();
    assert_eq!((made.look.size, made.look.bold, made.look.align.as_deref()), (Some(28), Some(true), Some("center")));
    assert_eq!((made.based_on.as_deref(), made.look.indents.before), (Some("Normal"), Some(120)));
    let before = sheet(&mut v);

    assert_eq!(
        v.save_style(&draft(
            json!({ "name": " Call out ", "next": "Normal", "look": { "smallCaps": true, "spacing": 30, "color": "C00000" } })
        )),
        Ok("Callout".into())
    );
    let root = saved(&mut v, "word/styles.xml");
    assert_eq!(
        style(&root, "Callout").unwrap(),
        concat!(
            r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Callout"><w:name w:val="Call out"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/>"#,
            r#"<w:pPr><w:keepNext/><w:shd w:val="clear" w:color="auto" w:fill="FFF2CC"/><w:spacing w:before="120"/><w:jc w:val="center"/></w:pPr>"#,
            r#"<w:rPr><w:b/><w:bCs/><w:smallCaps/><w:color w:val="C00000"/><w:spacing w:val="30"/><w:w w:val="90"/><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr></w:style>"#
        )
    );
    // Every other style is as it was, and so is the rest of the sheet.
    assert_eq!(sheet(&mut v)[..before.len()], before[..]);
    assert!(root.child(ns::W, "latentStyles").is_some());
    // The paragraph has only the style, and what's its own: one word's italics.
    let p = saved(&mut v, "word/document.xml").path(ns::W, &["body"]).unwrap().children_named(ns::W, "p").nth(1).unwrap().clone();
    let ppr = p.child(ns::W, "pPr").unwrap();
    assert_eq!(ppr.elements().map(|e| e.local.to_string()).collect::<Vec<_>>(), ["pStyle"]);
    let left: Vec<String> = p
        .children_named(ns::W, "r")
        .flat_map(|r| r.child(ns::W, "rPr").into_iter().flat_map(Element::elements))
        .map(|e| e.local.to_string())
        .collect();
    assert_eq!(left, ["i"], "{}", p.to_xml_string());
    assert_eq!(v.paint(&mut host, 0).items.len(), first);
    assert!(v.style_options().iter().any(|o| o.name == "Call out" && o.custom));

    // Reopened, it's the same, and undo takes both back at once.
    let again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(info(&again, "Callout"), info(&v, "Callout"));
    assert!(v.undo());
    assert_eq!(sheet(&mut v), before);
    assert!(!v.can_undo());
    assert!(v.redo());
    assert_eq!(info(&again, "Callout"), info(&v, "Callout"));
}

#[test]
fn changing_a_style_touches_only_what_changed() {
    let mut v = open();
    let change = |v: &mut WordView, look: Value| v.save_style(&draft(json!({ "id": "Heading1", "look": look }))).unwrap();
    // The same again changes nothing.
    let now = serde_json::to_value(info(&v, "Heading1").look).unwrap();
    change(&mut v, now);
    assert!(!v.can_undo());
    assert!(Package::read(&v.save().unwrap()).unwrap().part("word/styles.xml").unwrap() == STYLES.as_bytes(), "the part is as it was");

    // Back to what Normal has, for size and bold: nothing said about them.
    change(&mut v, json!({ "size": 22, "bold": false, "italic": true, "indents": { "before": 480 } }));
    let root = saved(&mut v, "word/styles.xml");
    assert_eq!(
        style(&root, "Heading1").unwrap(),
        concat!(
            r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:link w:val="Heading1Char"/><w:uiPriority w:val="9"/><w:qFormat/><w:rsid w:val="00A77B3E"/>"#,
            r#"<w:pPr><w:keepNext/><w:spacing w:before="480" w:after="0"/><w:outlineLvl w:val="0"/></w:pPr>"#,
            r#"<w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:i/><w:iCs/><w:color w:val="2F5496" w:themeColor="accent1" w:themeShade="BF"/><w:kern w:val="28"/></w:rPr></w:style>"#
        )
    );
    // Its half for text looks the same.
    assert!(style(&root, "Heading1Char").unwrap().contains("<w:i/><w:iCs/>"));
    // Clause has italics of its own, which over italics are off: as Word has it.
    assert_eq!(info(&v, "Clause").look.italic, Some(false));
    v.save_style(&draft(json!({ "id": "Clause", "look": { "italic": true } }))).unwrap();
    assert_eq!(info(&v, "Clause").look.italic, Some(true));
    assert!(!style(&saved(&mut v, "word/styles.xml"), "Clause").unwrap().contains("<w:i"));
    // What a style is based on can't be based on it, or be for text.
    assert_eq!(v.save_style(&draft(json!({ "id": "Clause", "basedOn": "Heading1Char" }))), Err("missing"));
    assert_eq!(v.save_style(&draft(json!({ "id": "Heading1", "basedOn": "Clause" }))), Err("missing"));
}

#[test]
fn names_are_words_to_give() {
    let mut v = open();
    for name in ["", "  ", "clause", "HEADING 1", "Heading 5", "Strong", "a, b"] {
        assert_eq!(v.save_style(&draft(json!({ "name": name }))), Err("name"), "{name}");
    }
    // One of Word's own keeps its name.
    v.save_style(&draft(json!({ "id": "Heading1", "name": "Mine" }))).unwrap();
    assert_eq!(info(&v, "Heading1").name, "Heading 1");
    v.save_style(&draft(json!({ "id": "Clause", "name": "Terms" }))).unwrap();
    assert_eq!(info(&v, "Clause").name, "Terms");
    // Letters an id can't have, twice.
    assert_eq!(v.save_style(&draft(json!({ "name": "見出し" }))), Ok("Style".into()));
    assert_eq!(v.save_style(&draft(json!({ "name": "本文" }))), Ok("Style1".into()));
}

#[test]
fn matching_a_style_to_the_selection_moves_its_look_there() {
    let mut v = open();
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 1)));
    v.save_style(&draft(json!({ "id": "Normal", "take": "look" }))).unwrap();
    // The plain paragraph is Normal too.
    let look = info(&v, "Normal").look;
    assert_eq!((look.bold, look.size, look.align.as_deref()), (Some(true), Some(28), Some("center")));
    let Body::Flow { blocks } = &v.doc.body else { panic!() };
    let Block::Paragraph(p) = &blocks[1] else { panic!() };
    assert_eq!(p.props, Default::default());
    // Bold over Normal's bold would be off, so the heading's own bold turns it off, as in Word.
    assert_eq!(info(&v, "Heading1").look.bold, Some(false));
    v.undo();
    assert_eq!(info(&v, "Normal").look.bold, Some(false));
}

#[test]
fn styles_for_text_go_on_text() {
    let mut v = open();
    select(&mut v, 2, 0, 3);
    v.format(&|r| (r.bold, r.spacing) = (Some(true), Some(Emu::from_twips(40))));
    assert_eq!(v.save_style(&draft(json!({ "name": "Term", "character": true, "look": { "italic": true } }))), Ok("Term".into()));
    assert_eq!((v.state().text_style.as_deref(), v.state().style.as_deref()), (Some("Term"), Some("Normal")));
    let xml = saved(&mut v, "word/document.xml").to_xml_string();
    assert!(xml.contains(r#"<w:r><w:rPr><w:rStyle w:val="Term"/></w:rPr><w:t>Pla</w:t></w:r>"#), "{xml}");
    let root = saved(&mut v, "word/styles.xml");
    assert!(style(&root, "Term").unwrap().ends_with(r#"<w:basedOn w:val="DefaultParagraphFont"/><w:qFormat/><w:rPr><w:b/><w:bCs/><w:i/><w:iCs/><w:spacing w:val="40"/></w:rPr></w:style>"#));
    select(&mut v, 0, 0, 5);
    v.set_style("Term");
    assert!(!v.state().bold, "bold over a bold heading is off");
    // Unset settings stay unset.
    assert_eq!((info(&v, "Term").look.size, info(&v, "Term").look.color), (None, None));

    v.delete_style("Term").unwrap();
    let xml = saved(&mut v, "word/document.xml").to_xml_string();
    assert!(!xml.contains("Term"), "{xml}");
    v.undo();
    assert_eq!(v.state().text_style.as_deref(), Some("Term"));
}

#[test]
fn deleting_a_style_leaves_nothing_of_it() {
    let mut v = open();
    select(&mut v, 2, 0, 0);
    v.save_style(&draft(json!({ "name": "Base", "look": { "bold": true } }))).unwrap();
    v.save_style(&draft(json!({ "id": "Clause", "basedOn": "Base", "next": "Base" }))).unwrap();
    assert_eq!(v.delete_style("Heading1"), Err("missing"), "Word's own stay");
    let before = v.save().unwrap();
    v.delete_style("Base").unwrap();
    let root = saved(&mut v, "word/styles.xml");
    assert_eq!(style(&root, "Base"), None);
    assert!(style(&root, "Clause").unwrap().contains(r#"<w:basedOn w:val="Normal"/><w:rPr>"#), "{:?}", style(&root, "Clause"));
    assert_eq!(v.state().style.as_deref(), Some("Normal"));
    v.undo();
    assert!(v.save().unwrap() == before);
}

#[test]
fn small_caps_and_spacing_are_set_and_taken_off() {
    let mut v = open();
    select(&mut v, 2, 0, 5);
    v.toggle(Toggle::SmallCaps);
    v.set_spacing(-15);
    assert_eq!((v.state().small_caps, v.state().spacing), (true, Some(-15)));
    let xml = saved(&mut v, "word/document.xml").to_xml_string();
    assert!(xml.contains(r#"<w:rPr><w:smallCaps/><w:spacing w:val="-15"/></w:rPr>"#), "{xml}");
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    select(&mut again, 2, 0, 5);
    assert_eq!((again.state().small_caps, again.state().spacing), (true, Some(-15)));
    again.toggle(Toggle::SmallCaps);
    again.set_spacing(0);
    let xml = saved(&mut again, "word/document.xml").to_xml_string();
    assert!(!xml.contains("smallCaps") && !xml.contains("w:spacing w:val"), "{xml}");
}

fn room(n: usize) -> TestRoom<WordView> {
    let b = bytes(TWO);
    TestRoom::from_views((0..n).map(|_| WordView::open(&b).unwrap()).collect())
}

fn agree(room: &mut TestRoom<WordView>) -> Vec<Option<String>> {
    let first = sheet(&mut room.views[0]);
    let paras = room.views[0].paragraph_states();
    for v in &mut room.views[1..] {
        assert_eq!(sheet(v), first);
        assert_eq!(v.paragraph_states(), paras);
    }
    first
}

#[test]
fn two_people_changing_a_style_both_keep_theirs() {
    let mut room = room(2);
    let change = |v: &mut WordView, look: Value| v.save_style(&draft(json!({ "id": "Heading1", "look": look }))).unwrap();
    change(&mut room.views[0], json!({ "size": 40, "indents": { "before": 480 } }));
    change(&mut room.views[1], json!({ "color": "C00000", "indents": { "after": 120 } }));
    // A second change waits behind the first.
    change(&mut room.views[1], json!({ "italic": true }));
    room.sync();
    agree(&mut room);
    let look = info(&room.views[0], "Heading1").look;
    assert_eq!((look.size, look.color.as_deref(), look.italic), (Some(40), Some("C00000"), Some(true)));
    assert_eq!((look.indents.before, look.indents.after), (Some(480), Some(120)));
    // Undo takes back only one's own.
    assert!(room.views[0].undo());
    room.sync();
    agree(&mut room);
    let look = info(&room.views[1], "Heading1").look;
    assert_eq!((look.size, look.indents.before, look.color.as_deref()), (Some(32), Some(240), Some("C00000")));

    // The same setting at once: the first counts, and the second is told.
    change(&mut room.views[0], json!({ "size": 50 }));
    change(&mut room.views[1], json!({ "size": 60 }));
    room.sync();
    agree(&mut room);
    assert_eq!(info(&room.views[1], "Heading1").look.size, Some(50));
    let lost: Vec<Value> = room.views.iter().flat_map(|v| v.collab_lost().as_array().unwrap().clone()).collect();
    assert_eq!(
        (lost.len(), &lost[0]["what"], &lost[0]["text"], &lost[0]["restore"]),
        (1, &json!("style"), &json!("Heading 1"), &json!(false))
    );
}

#[test]
fn a_style_someone_uses_stays() {
    let mut room = room(2);
    select(&mut room.views[0], 1, 0, 0);
    room.views[0].save_style(&draft(json!({ "name": "Mine" }))).unwrap();
    room.sync();
    agree(&mut room);
    select(&mut room.views[1], 2, 0, 0);
    room.views[1].set_style("Mine");
    room.sync();
    room.views[0].undo();
    room.sync();
    agree(&mut room);
    assert_eq!(room.views[1].state().style.as_deref(), Some("Mine"));
    assert_eq!(info(&room.views[0], "Mine").name, "Mine");
    // Deleted while someone puts another paragraph in it: the one the relay has second is lost, or its
    // paragraph is in a style that's gone. Either way the copies agree.
    room.views[0].delete_style("Mine").unwrap();
    select(&mut room.views[1], 0, 0, 0);
    room.views[1].set_style("Mine");
    room.sync();
    agree(&mut room);
    assert_eq!(dangling(&room.views[0]).concat(), Vec::<String>::new());
}

#[test]
fn an_agents_style_goes_unless_someone_uses_it() {
    for used in [false, true] {
        let mut room = room(2);
        room.views.iter_mut().for_each(|v| v.collab_watch("c1"));
        select(&mut room.views[1], 2, 0, 0);
        room.views[1].save_style(&draft(json!({ "name": "Agents" }))).unwrap();
        room.views[1].save_style(&draft(json!({ "id": "Heading1", "look": { "size": 60 } }))).unwrap();
        room.sync();
        select(&mut room.views[0], 1, 0, 0);
        room.views[0].save_style(&draft(json!({ "id": "Heading1", "look": { "color": "C00000" } }))).unwrap();
        if used {
            room.views[0].set_style("Agents");
        }
        room.sync();
        let done = room.views[0].collab_undo("c1", 0, false);
        assert!(done.changed > 0);
        assert_eq!(done.kept, usize::from(used));
        room.sync();
        agree(&mut room);
        let look = info(&room.views[1], "Heading1").look;
        assert_eq!((look.size, look.color.as_deref()), (Some(32), Some("C00000")));
        assert_eq!(room.views[1].style_info(&draft(json!({ "id": "Agents" }))).is_some(), used);
    }
}

#[test]
fn recovery_brings_styles_back() {
    let b = bytes(TWO);
    let mut v = WordView::open(&b).unwrap();
    v.recovery_start();
    select(&mut v, 1, 0, 0);
    v.save_style(&draft(json!({ "name": "Mine", "look": { "font": "Georgia" } }))).unwrap();
    v.save_style(&draft(json!({ "id": "Quote", "look": { "bold": true } }))).unwrap();
    v.delete_style("Clause").unwrap();
    let collab::JournalTake::Delta(op) = v.recovery_take() else { panic!() };
    let mut again = WordView::open(&b).unwrap();
    assert!(again.recovery_apply(&op));
    // (Word's own styles that were added come first.)
    let sorted = |v: &mut WordView| {
        let mut all = sheet(v);
        all.sort();
        all
    };
    assert_eq!(sorted(&mut again), sorted(&mut v));
    assert_eq!(again.paragraph_states(), v.paragraph_states());
}

/// The styles that others are based on or text is in, but that aren't there. Word shows such text as Normal.
fn dangling(v: &WordView) -> [Vec<String>; 2] {
    let styles = &word(&v.doc).unwrap().styles;
    let others: Vec<Option<String>> = styles.styles.iter().map(|s| s.based_on.clone()).collect();
    let mut ids = Vec::new();
    for story in v.stories() {
        for b in v.blocks(story) {
            let Block::Paragraph(p) = b else { continue };
            ids.push(p.props.style.clone());
            ids.extend(p.runs().map(|r| r.props.style.clone()));
        }
    }
    assert!(styles.styles.iter().all(|s| s.based_on.as_ref().is_none_or(|b| styles.chain(b).iter().all(|c| c.id != s.id))), "a loop");
    [others, ids].map(|ids| ids.into_iter().flatten().filter(|id| styles.get(id).is_none()).collect())
}

#[test]
fn a_linked_style_keeps_what_is_its_own() {
    let hidden = STYLES.replacen(r#"<w:link w:val="Heading1"/><w:rPr>"#, r#"<w:link w:val="Heading1"/><w:rPr><w:vanish/>"#, 1).replacen(
        r#"<w:sz w:val="32"/><w:szCs w:val="32"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle"#,
        r#"<w:sz w:val="30"/><w:szCs w:val="30"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle"#,
        1,
    );
    let mut pkg = Package::read(&bytes(TWO)).unwrap();
    pkg.replace("word/styles.xml", hidden.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.save_style(&draft(json!({ "id": "Heading1", "look": { "size": 40 } }))).unwrap();
    let char = style(&saved(&mut v, "word/styles.xml"), "Heading1Char").unwrap();
    assert!(char.contains("<w:vanish/>") && char.contains(r#"<w:sz w:val="40"/>"#), "{char}");
}

#[test]
fn toggles_and_spacing_from_text_styles_can_be_taken_off() {
    let mut v = open();
    select(&mut v, 2, 0, 5);
    v.save_style(&draft(
        json!({ "name": "Loud", "character": true, "look": { "smallCaps": true, "bold": true, "strike": true, "spacing": 40 } }),
    ))
    .unwrap();
    // Over a paragraph whose style says none of it.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(2), 5) });
    v.set_spacing(0);
    let on = |s: &WordState| [s.small_caps, s.strike, s.bold];
    for (i, t) in [Toggle::SmallCaps, Toggle::Strike, Toggle::Bold].into_iter().enumerate() {
        // One that isn't on in all of it goes on first.
        if !on(&v.state())[i] {
            v.toggle(t);
        }
        v.toggle(t);
    }
    for block in 0..3 {
        select(&mut v, block, 0, 4);
        let s = v.state();
        assert_eq!((s.small_caps, s.bold, s.strike, s.spacing), (false, false, false, Some(0)), "{block}");
    }
}

#[test]
fn a_style_for_text_starts_from_and_takes_over_its_own() {
    let mut v = open();
    select(&mut v, 2, 0, 5);
    v.save_style(&draft(json!({ "name": "One", "character": true, "look": { "bold": true, "color": "C00000" } }))).unwrap();
    v.save_style(&draft(json!({ "name": "Two", "character": true }))).unwrap();
    assert_eq!(info(&v, "Two").based_on.as_deref(), Some("One"));
    assert_eq!((v.state().bold, v.state().color.as_deref()), (true, Some("C00000")));
    // Matched to italics, the text has them from the style only.
    v.toggle(Toggle::Italic);
    v.save_style(&draft(json!({ "id": "Two", "take": "look" }))).unwrap();
    assert!(v.state().italic);
    v.save_style(&draft(json!({ "id": "Two", "look": { "italic": false } }))).unwrap();
    assert!(!v.state().italic);
}

#[test]
fn deleting_leaves_the_caret_and_linked_styles_whole() {
    let mut v = open();
    select(&mut v, 2, 2, 2);
    v.save_style(&draft(json!({ "name": "Typed", "character": true, "look": { "bold": true } }))).unwrap();
    v.delete_style("Typed").unwrap();
    v.insert_text("x");
    assert_eq!(dangling(&v).concat(), Vec::<String>::new());

    let linked = STYLES.replacen(
        "</w:styles>",
        concat!(
            r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="P"><w:name w:val="P"/><w:basedOn w:val="Clause"/><w:link w:val="PChar"/></w:style>"#,
            r#"<w:style w:type="character" w:customStyle="1" w:styleId="PChar"><w:name w:val="P Char"/><w:basedOn w:val="DefaultParagraphFont"/><w:link w:val="P"/></w:style>"#,
            r#"<w:style w:type="character" w:customStyle="1" w:styleId="C"><w:name w:val="C"/><w:basedOn w:val="PChar"/></w:style></w:styles>"#
        ),
        1,
    );
    let mut pkg = Package::read(&bytes(TWO)).unwrap();
    pkg.replace("word/styles.xml", linked.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.delete_style("P").unwrap();
    assert_eq!(info(&v, "C").based_on.as_deref(), Some("DefaultParagraphFont"));
}

#[test]
fn a_style_anothers_is_based_on_stays() {
    for agent in [false, true] {
        let mut room = room(2);
        room.views.iter_mut().for_each(|v| v.collab_watch("c0"));
        room.views[0].save_style(&draft(json!({ "name": "Base", "take": "nothing", "look": { "size": 42 } }))).unwrap();
        room.sync();
        room.views[1].save_style(&draft(json!({ "id": "Clause", "basedOn": "Base" }))).unwrap();
        room.sync();
        if agent {
            assert_eq!(room.views[1].collab_undo("c0", 0, false).kept, 1);
        } else {
            room.views[0].undo();
        }
        room.sync();
        agree(&mut room);
        assert_eq!(info(&room.views[1], "Clause").look.size, Some(42), "agent: {agent}");
    }
}

#[test]
fn an_empty_paragraph_counts_by_its_mark() {
    let mut v = open();
    v.set_selection(Selection::caret(Pos::new(Path::top(2), 5)));
    v.enter();
    v.save_style(&draft(json!({ "name": "Loud", "character": true, "look": { "smallCaps": true, "spacing": 40, "color": "C00000" } })))
        .unwrap();
    select(&mut v, 0, 0, 0);
    v.set_selection(Selection::caret(Pos::new(Path::top(3), 0)));
    v.save_style(&draft(json!({ "name": "Louder", "character": true }))).unwrap();
    assert_eq!(info(&v, "Louder").look.color.as_deref(), Some("C00000"));
    v.set_selection(Selection { anchor: Pos::new(Path::top(2), 0), focus: Pos::new(Path::top(3), 0) });
    for _ in 0..1 + usize::from(!v.state().small_caps) {
        v.toggle(Toggle::SmallCaps);
    }
    v.set_spacing(0);
    v.set_selection(Selection::caret(Pos::new(Path::top(3), 0)));
    v.insert_text("x");
    assert_eq!((v.state().small_caps, v.state().spacing), (false, Some(0)));
}

#[test]
fn enter_after_a_heading_goes_on_in_the_default_style_whatever_its_id() {
    let german = STYLES.replace(r#"w:default="1" w:styleId="Normal""#, r#"w:default="1" w:styleId="Standard""#);
    let mut pkg = Package::read(&bytes(TWO)).unwrap();
    pkg.replace("word/styles.xml", german.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
    v.enter();
    assert_eq!(v.state().style.as_deref(), Some("Standard"));
}

#[test]
fn what_the_dialog_says_counts_over_the_texts_own() {
    let mut v = open();
    select(&mut v, 2, 0, 5);
    v.toggle(Toggle::Bold);
    v.save_style(&draft(json!({ "name": "Calm", "character": true, "look": { "bold": false } }))).unwrap();
    assert!(!v.state().bold);
    // In each paragraph, only what its own style needs stays on the text.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(2), 5) });
    v.format(&|r| *r = RunProps { bold: Some(true), bold_complex: Some(true), ..Default::default() });
    v.save_style(&draft(json!({ "name": "Strong too", "character": true }))).unwrap();
    let bold = |v: &WordView, i: usize| match &v.blocks(StoryId::Body)[i] {
        Block::Paragraph(p) => p.runs().next().unwrap().props.bold,
        _ => None,
    };
    assert_eq!((bold(&v, 0), bold(&v, 2)), (Some(true), None));
}

/// A style made here and refused, since its base was deleted at once, leaves nothing here that the other
/// copies don't have; one that comes back from the relay is still what's typed in.
#[test]
fn a_refused_style_is_forgotten_and_a_made_one_kept() {
    let mut room = room(2);
    select(&mut room.views[0], 2, 0, 5);
    room.views[0].save_style(&draft(json!({ "name": "Base", "character": true, "take": "nothing", "look": { "bold": true } }))).unwrap();
    room.sync();
    room.views[1].delete_style("Base").unwrap();
    room.send(1);
    select(&mut room.views[0], 2, 0, 5);
    room.views[0].save_style(&draft(json!({ "name": "Made", "character": true, "basedOn": "Base" }))).unwrap();
    let (text, blocks) = room.views[0].copy();
    room.sync();
    room.views[0].set_selection(Selection::caret(Pos::new(Path::top(2), 5)));
    room.views[0].paste(&text, Some(&blocks));
    room.sync();
    room.views[1].insert_text("y");
    room.sync();
    agree(&mut room);

    room.views[0].set_selection(Selection::caret(Pos::new(Path::top(2), 2)));
    room.views[0].save_style(&draft(json!({ "name": "Typed", "character": true, "look": { "italic": true } }))).unwrap();
    room.sync();
    room.views[0].insert_text("z");
    room.sync();
    agree(&mut room);
    assert_eq!(room.views[0].state().text_style.as_deref(), Some("Typed"));
}

#[test]
fn an_agents_styles_go_and_come_back_in_order() {
    let mut room = room(2);
    room.views[0].save_style(&draft(json!({ "name": "Kept", "take": "nothing", "look": { "size": 50 } }))).unwrap();
    select(&mut room.views[0], 1, 0, 0);
    room.views[0].set_style("Kept");
    room.sync();
    room.views[0].collab_watch("c1");
    let was = sheet(&mut room.views[0]).len();
    let v = &mut room.views[1];
    v.save_style(&draft(json!({ "name": "Base", "take": "nothing" }))).unwrap();
    v.save_style(&draft(json!({ "name": "Derived", "take": "nothing", "basedOn": "Base" }))).unwrap();
    v.save_style(&draft(json!({ "id": "Base", "next": "Derived" }))).unwrap();
    v.delete_style("Kept").unwrap();
    room.sync();
    assert!(room.views[0].collab_undo("c1", 0, false).changed > 0);
    room.sync();
    agree(&mut room);
    assert_eq!(sheet(&mut room.views[1]).len(), was);
    select(&mut room.views[1], 1, 0, 0);
    assert_eq!(room.views[1].state().style.as_deref(), Some("Kept"));
    assert!(room.views[0].collab_lost().as_array().unwrap().is_empty());
}

#[test]
fn an_agents_rearranging_goes_back_however_the_styles_were_based() {
    const IDS: [&str; 3] = ["One", "Two", "Three"];
    // What each of the three is based on, by number, or 3 for Normal; and whether that goes round.
    let bases = |n: usize| [n % 4, n / 4 % 4, n / 16];
    let round = |b: [usize; 3]| (0..3).any(|i| b[i] == i || b[i] < 3 && (b[b[i]] == i || b[b[i]] < 3 && b[b[b[i]]] == i));
    let all: Vec<_> = (0..64).map(bases).filter(|b| !round(*b)).collect();
    assert_eq!(all.len(), 16);
    let based = |v: &mut WordView, bases: [usize; 3]| {
        for id in IDS {
            v.save_style(&draft(json!({ "id": id, "basedOn": "Normal" }))).unwrap();
        }
        // One whose base is on nothing else to come goes first; any order works from Normal.
        for (i, id) in IDS.into_iter().enumerate() {
            v.save_style(&draft(json!({ "id": id, "basedOn": IDS.get(bases[i]).unwrap_or(&"Normal") }))).unwrap();
        }
    };
    each_case((0..all.len() * all.len()).collect::<Vec<_>>(), |n| {
        let mut room = room(2);
        for id in IDS {
            room.views[0].save_style(&draft(json!({ "name": id, "take": "nothing" }))).unwrap();
        }
        based(&mut room.views[0], all[n / all.len()]);
        room.sync();
        room.views[0].collab_watch("c1");
        let was = sheet(&mut room.views[0]);
        based(&mut room.views[1], all[n % all.len()]);
        room.sync();
        room.views[0].collab_undo("c1", 0, false);
        room.sync();
        assert_eq!(sheet(&mut room.views[0]), was);
        agree(&mut room);
    });
}

#[test]
fn undo_goes_by_the_styles_there_are_now() {
    // Back to a style someone deleted since: only out of the one it's in.
    let mut room = room(2);
    select(&mut room.views[0], 1, 0, 0);
    room.views[0].save_style(&draft(json!({ "name": "Mine" }))).unwrap();
    room.views[0].set_style("Heading1");
    room.sync();
    room.views[1].delete_style("Mine").unwrap();
    room.sync();
    assert!(room.views[0].undo());
    room.sync();
    agree(&mut room);
    assert_eq!(dangling(&room.views[1]).concat(), Vec::<String>::new());

    // An agent turned round which of two is based on the other.
    let mut room = super::style_tests::room(2);
    room.views[0].save_style(&draft(json!({ "name": "B", "take": "nothing" }))).unwrap();
    room.views[0].save_style(&draft(json!({ "name": "A", "take": "nothing", "basedOn": "B" }))).unwrap();
    room.sync();
    room.views[0].collab_watch("c1");
    room.views[1].save_style(&draft(json!({ "id": "A", "basedOn": "Normal" }))).unwrap();
    room.views[1].save_style(&draft(json!({ "id": "B", "basedOn": "A" }))).unwrap();
    room.sync();
    assert_eq!(room.views[0].collab_undo("c1", 0, false).changed, 2);
    room.sync();
    agree(&mut room);
    assert_eq!(info(&room.views[1], "A").based_on.as_deref(), Some("B"));

    // With one between them that nobody changed, and text in one whose base a person deletes.
    let mut room = super::style_tests::room(2);
    let make = |v: &mut WordView, name: &str, base: &str| v.save_style(&draft(json!({ "name": name, "take": "nothing", "basedOn": base })));
    for (name, base) in [("C", "Normal"), ("B", "C"), ("A", "B"), ("E", "Normal"), ("D", "E")] {
        make(&mut room.views[0], name, base).unwrap();
    }
    select(&mut room.views[0], 1, 0, 0);
    room.views[0].set_style("D");
    room.sync();
    room.views[0].collab_watch("c1");
    room.views[1].save_style(&draft(json!({ "id": "A", "basedOn": "Normal" }))).unwrap();
    room.views[1].save_style(&draft(json!({ "id": "C", "basedOn": "A" }))).unwrap();
    room.views[1].delete_style("D").unwrap();
    room.sync();
    room.views[0].delete_style("E").unwrap();
    room.sync();
    room.views[0].collab_undo("c1", 0, false);
    room.sync();
    agree(&mut room);
    assert_eq!(info(&room.views[1], "A").based_on.as_deref(), Some("B"));
    assert_eq!(dangling(&room.views[1]).concat(), Vec::<String>::new());
}

/// Copies making, changing, using, deleting and undoing styles at random always end up the same, and
/// no style is left based on one that isn't there, or in a loop.
#[test]
fn random_style_changes_converge() {
    each_case(TestNet::rounds(60), |round| {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64 ^ (u64::from(round) + 1).wrapping_mul(0x2545_f491_4f6c_dd1d);
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut room = room(3);
        for _ in 0..50 {
            let i = next(3) as usize;
            let v = &mut room.views[i];
            let block = next(3) as u32;
            let ids = ["Heading1", "Clause", "Normal", "A", "B"];
            let id = ids[next(5) as usize];
            match next(12) {
                0 => {
                    select(v, block, 0, next(3) as u32);
                    let _ = v.save_style(&draft(
                        json!({ "name": (["A", "B"][next(2) as usize]), "character": next(2) == 0, "look": { "size": 20 + next(5) } }),
                    ));
                }
                1..=3 => {
                    let look = match next(4) {
                        0 => json!({ "size": 20 + next(9) }),
                        1 => json!({ "bold": next(2) == 0 }),
                        2 => json!({ "color": (["C00000", "2F5496"][next(2) as usize]) }),
                        _ => json!({ "indents": { "before": next(4) * 100 } }),
                    };
                    let _ = v.save_style(&draft(json!({ "id": id, "look": look })));
                }
                4 => {
                    let _ = v.save_style(&draft(json!({ "id": id, "basedOn": (ids[next(5) as usize]) })));
                }
                5 => _ = v.delete_style(id),
                6 => {
                    select(v, block, 0, 2);
                    v.toggle(Toggle::Bold);
                    let _ = v.save_style(&draft(json!({ "id": id, "take": (["look", "all"][next(2) as usize]) })));
                }
                7 => {
                    select(v, block, 0, 0);
                    if v.style_info(&draft(json!({ "id": id }))).is_some() {
                        v.set_style(id);
                    }
                }
                8 => _ = v.undo(),
                9 => _ = v.redo(),
                10 => room.send(i),
                _ => {
                    if !room.queue.is_empty() {
                        let op = room.queue.remove(0);
                        room.views.iter_mut().for_each(|v| _ = v.collab_receive(&op));
                    }
                }
            }
        }
        room.sync();
        let all = |v: &mut WordView| {
            let mut all = sheet(v);
            all.sort();
            (all, v.paragraph_states())
        };
        let first = all(&mut room.views[0]);
        assert_eq!(dangling(&room.views[0])[0], Vec::<String>::new(), "round {round}");
        for v in &mut room.views[1..] {
            assert!(all(v) == first, "round {round}");
        }
    });
}
