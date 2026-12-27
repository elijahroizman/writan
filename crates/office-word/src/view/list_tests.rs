//! Changing how lists number their levels.

use office_core::opc::Package;
use office_core::xml::Element;
use office_engine::collab::{self, TestNet, TestRoom};
use office_engine::testing::each_case;
use serde_json::{json, Value};

use super::*;
use crate::ListKind;

fn open(paras: &[&str]) -> Vec<u8> {
    let mut doc = office_core::model::Document::new(office_core::Kind::Word);
    doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
    Compiler::new().with_layer(Words).write(&doc, office_core::Kind::Word).unwrap()
}

fn select(v: &mut WordView, from: u32, to: u32) {
    v.set_selection(Selection { anchor: Pos::new(Path::top(from), 0), focus: Pos::new(Path::top(to), 1) });
}

fn save(v: &mut WordView, draft: Value) {
    assert!(v.save_list(&serde_json::from_value(draft).unwrap()));
}

fn labels(v: &WordView) -> Vec<String> {
    crate::list_labels(&v.doc).into_iter().map(Option::unwrap_or_default).collect()
}

fn part(v: &mut WordView, name: &str) -> Element {
    Package::read(&v.save().unwrap()).unwrap().xml(name).unwrap().root.clone()
}

fn plain(e: &Element) -> String {
    e.to_xml_string().replace(r#" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#, "")
}

/// 1, 1.1, 1.1.1.
fn legal() -> Value {
    let text = |l: i64| (1..=l + 1).map(|n| format!("%{n}")).collect::<Vec<_>>().join(".");
    json!((0..9).map(|l| json!({ "format": "decimal", "text": text(l), "numberAt": 0, "textAt": 360 + 144 * l })).collect::<Vec<_>>())
}

#[test]
fn a_new_list_has_the_levels_asked_for() {
    let mut v = WordView::open(&open(&["One", "Under", "Two", "After"])).unwrap();
    select(&mut v, 0, 2);
    save(&mut v, json!({ "levels": legal() }));
    select(&mut v, 1, 1);
    v.indent(1);
    assert_eq!(labels(&v), ["1", "1.1", "2", ""]);
    let look = v.list_look().unwrap();
    assert_eq!((look.level, look.levels[1].text.as_deref(), look.levels[1].text_at), (1, Some("%1.%2"), Some(504)));

    // One level changed: the rest of its markup stays, and so do the others.
    let before = part(&mut v, "word/numbering.xml");
    save(
        &mut v,
        json!({ "levels": [{}, { "format": "upperLetter", "text": "(%2)", "start": 3, "after": "space", "numberAt": 720, "textAt": 720, "restart": false }] }),
    );
    assert_eq!(labels(&v), ["1", "(C)", "2", ""]);
    let after = part(&mut v, "word/numbering.xml");
    let lvl = |root: &Element, l: usize| {
        let abs = root.children_named(ns::W, "abstractNum").last().unwrap().clone();
        let lvl = plain(abs.children_named(ns::W, "lvl").nth(l).unwrap());
        lvl
    };
    assert_eq!(lvl(&before, 0), lvl(&after, 0));
    assert_eq!(
        lvl(&after, 1),
        r#"<w:lvl w:ilvl="1"><w:start w:val="3"/><w:numFmt w:val="upperLetter"/><w:lvlRestart w:val="0"/><w:suff w:val="space"/><w:lvlText w:val="(%2)"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="0"/></w:pPr></w:lvl>"#
    );
    // Opened again, it says the same.
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    select(&mut again, 1, 1);
    assert_eq!((labels(&again), again.list_look()), (labels(&v), v.list_look()));

    v.undo();
    assert_eq!(labels(&v), ["1", "1.1", "2", ""]);
    assert_eq!(plain(&part(&mut v, "word/numbering.xml")), plain(&before));
    v.undo();
    v.undo();
    assert_eq!(labels(&v), ["", "", "", ""]);
    v.redo();
    assert_eq!(labels(&v), ["1", "2", "3", ""]);
}

#[test]
fn headings_are_numbered_by_their_styles() {
    let mut v = WordView::open(&open(&["Start", "Middle", "Text"])).unwrap();
    let mut levels = legal();
    levels[0]["style"] = json!("Heading1");
    levels[1]["style"] = json!("Heading2");
    select(&mut v, 0, 0);
    save(&mut v, json!({ "levels": levels }));
    // The paragraph is the first heading, and one made one later is numbered too.
    select(&mut v, 1, 1);
    v.set_style("Heading2");
    assert_eq!(labels(&v), ["1", "1.1", ""]);
    let styles = part(&mut v, "word/styles.xml");
    let style = |id: &str| {
        let s = styles.children_named(ns::W, "style").find(|s| s.attr_ns(ns::W, "styleId") == Some(id)).unwrap();
        plain(s.path(ns::W, &["pPr", "numPr"]).unwrap())
    };
    let num = v.list_look().map(|_| crate::list_of(&v.doc, pos::para(v.blocks(StoryId::Body), &Path::top(0)).unwrap()).unwrap().0).unwrap();
    assert_eq!(style("Heading1"), format!(r#"<w:numPr><w:numId w:val="{num}"/></w:numPr>"#));
    assert_eq!(style("Heading2"), format!(r#"<w:numPr><w:ilvl w:val="1"/><w:numId w:val="{num}"/></w:numPr>"#));
    assert!(!plain(&part(&mut v, "word/document.xml")).contains("numPr"));
    // One that was in a list of its own is a heading now, and in theirs.
    select(&mut v, 2, 2);
    v.list(Some(ListKind::Numbers));
    save(&mut v, json!({ "new": true, "levels": levels }));
    assert_eq!(labels(&v), ["1", "1.1", "2"]);
    v.undo();
    v.undo();
    assert_eq!(labels(&v), ["1", "1.1", ""]);
    // Moved to another level, the style leaves the one it was at.
    select(&mut v, 0, 0);
    save(&mut v, json!({ "levels": [{}, {}, { "style": "Heading2" }] }));
    assert_eq!(labels(&v), ["1", "1.1.1", ""]);
    v.undo();
    // Unlinked, its paragraphs aren't in the list.
    select(&mut v, 0, 0);
    save(&mut v, json!({ "levels": [{}, { "style": "" }] }));
    assert_eq!(labels(&v), ["1", "", ""]);
    v.undo();
    assert_eq!(labels(&v), ["1", "1.1", ""]);
}

#[test]
fn a_list_that_has_levels_of_its_own_changes_there() {
    let mut v = WordView::open(&open(&["One", "Two"])).unwrap();
    select(&mut v, 0, 1);
    v.list(Some(ListKind::Numbers));
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("word/numbering.xml").unwrap().to_vec()).unwrap();
    let own = r#"<w:lvlOverride w:ilvl="0"><w:startOverride w:val="4"/><w:lvl w:ilvl="0"><w:start w:val="4"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1)"/></w:lvl></w:lvlOverride></w:num>"#;
    pkg.replace("word/numbering.xml", xml.replacen("</w:num>", own, 1).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    assert_eq!(labels(&v), ["IV)", "V)"]);
    select(&mut v, 0, 0);
    save(&mut v, json!({ "levels": [{ "format": "decimal", "start": 0 }] }));
    assert_eq!(labels(&v), ["0)", "1)"]);
    save(&mut v, json!({ "levels": [{ "format": "lowerLetter", "start": 2, "style": "Heading1" }] }));
    assert_eq!(labels(&v), ["b)", "c)"]);
    // A style that goes to another list leaves a level of the list's own too.
    save(&mut v, json!({ "new": true, "levels": [{ "style": "Heading1" }] }));
    assert_eq!(plain(&part(&mut v, "word/numbering.xml")).matches("pStyle").count(), 1);
    v.undo();
    v.undo();
    v.undo();
    assert_eq!(labels(&v), ["IV)", "V)"]);
}

/// The document `v` saves, with `from` in its numbering made `to`.
fn renumbered(v: &mut WordView, from: &str, to: &str) -> WordView {
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("word/numbering.xml").unwrap().to_vec()).unwrap();
    assert!(xml.contains(from), "{xml}");
    pkg.replace("word/numbering.xml", xml.replacen(from, to, 1).into_bytes()).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

#[test]
fn what_a_level_has_stays_unless_its_changed() {
    let mut v = WordView::open(&open(&["One"])).unwrap();
    select(&mut v, 0, 0);
    v.list(Some(ListKind::Bullets));
    // Word's own bullet is another character in a font of its own, and can hang in the margin.
    let mut v = renumbered(&mut v, r#"w:val="•""#, "w:val=\"\u{F0B7}\"");
    let mut v = renumbered(&mut v, r#"w:ascii="Calibri" w:hAnsi="Calibri""#, r#"w:ascii="Symbol" w:hAnsi="Symbol""#);
    let mut v = renumbered(&mut v, r#"w:left="720" w:hanging="360""#, r#"w:left="0" w:hanging="360""#);
    select(&mut v, 0, 0);
    let level = |v: &mut WordView| plain(part(v, "word/numbering.xml").path(ns::W, &["abstractNum", "lvl"]).unwrap());
    save(&mut v, json!({ "levels": [{ "after": "space" }] }));
    assert!(level(&mut v).contains("Symbol") && level(&mut v).contains(r#"w:left="0" w:hanging="360""#), "{}", level(&mut v));
    save(&mut v, json!({ "levels": [{ "text": "•" }] }));
    assert!(!level(&mut v).contains("Symbol"), "{}", level(&mut v));
    // A list of one level gets no more of them than it's given.
    let one = r#"<w:abstractNum w:abstractNumId="9"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="9"/></w:num><w:num w:numId="7">"#;
    let mut v = renumbered(&mut v, r#"<w:num w:numId="1">"#, one);
    select(&mut v, 0, 0);
    save(&mut v, json!({ "levels": [{ "text": "%1)" }, {}] }));
    let abs = |v: &mut WordView| plain(part(v, "word/numbering.xml").children_named(ns::W, "abstractNum").last().unwrap());
    assert!(abs(&mut v).contains("singleLevel") && abs(&mut v).matches("<w:lvl ").count() == 1, "{}", abs(&mut v));
    save(&mut v, json!({ "levels": [{}, { "format": "lowerLetter" }] }));
    v.indent(1);
    assert_eq!(labels(&v), ["a."]);
}

#[test]
fn a_new_list_is_recovered() {
    let b = open(&["One", "Two"]);
    let mut v = WordView::open(&b).unwrap();
    v.recovery_start();
    select(&mut v, 0, 1);
    save(&mut v, json!({ "levels": legal() }));
    save(&mut v, json!({ "levels": [{ "format": "upperRoman" }] }));
    let mut again = WordView::open(&b).unwrap();
    let collab::JournalTake::Delta(op) = v.recovery_take() else { panic!() };
    assert!(again.recovery_apply(&op));
    assert_eq!((labels(&again), again.list_look().is_some()), (labels(&v), true));
}

#[test]
fn a_bullet_takes_the_font_it_needs() {
    let mut v = WordView::open(&open(&["One"])).unwrap();
    select(&mut v, 0, 0);
    save(&mut v, json!({ "levels": [{ "format": "bullet", "text": "–" }] }));
    assert_eq!(labels(&v), ["–"]);
    let fonts = |v: &mut WordView| plain(&part(v, "word/numbering.xml")).matches("rFonts").count();
    assert_eq!(fonts(&mut v), 1);
    save(&mut v, json!({ "levels": [{ "format": "decimal", "text": "%1." }] }));
    assert_eq!((labels(&v), fonts(&mut v)), (vec!["1.".to_string()], 0));
}

#[test]
fn two_people_can_change_a_list_at_once() {
    let b = open(&["One", "Two", "Three", "Four"]);
    let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| WordView::open(&b).unwrap()).collect());
    // Each makes a list, and they're two lists.
    select(&mut room.views[0], 0, 1);
    save(&mut room.views[0], json!({ "levels": legal() }));
    select(&mut room.views[1], 2, 3);
    room.views[1].list(Some(ListKind::Bullets));
    room.sync();
    for v in &room.views {
        assert_eq!(labels(v), ["1", "2", "•", "•"]);
    }
    // Two levels of one, or two settings of one level, both count.
    select(&mut room.views[1], 0, 0);
    save(&mut room.views[0], json!({ "levels": [{ "format": "upperRoman" }] }));
    save(&mut room.views[1], json!({ "levels": [{ "text": "%1)" }, { "format": "lowerLetter" }] }));
    room.sync();
    for v in &room.views {
        assert_eq!(labels(v), ["I)", "II)", "•", "•"]);
    }
    for v in &mut room.views {
        for lvl in part(v, "word/numbering.xml").children_named(ns::W, "abstractNum").flat_map(|a| a.children_named(ns::W, "lvl")) {
            assert!(lvl.children_in_order(crate::styles::LEVEL), "{}", plain(lvl));
        }
    }
    assert_eq!(room.views[0].list_look(), {
        select(&mut room.views[1], 0, 1);
        room.views[1].list_look()
    });
    // Undo takes back only one's own.
    room.views[0].undo();
    room.sync();
    for v in &room.views {
        assert_eq!(labels(v), ["1)", "2)", "•", "•"]);
    }
}

#[test]
fn random_changes_to_lists_converge() {
    let b = open(&["One", "Two", "Three", "Four"]);
    each_case(TestNet::rounds(60), |round| {
        let mut next = layout_tests::random(round.into());
        let mut room: TestRoom<WordView> = TestRoom::from_views((0..3).map(|_| WordView::open(&b).unwrap()).collect());
        for _ in 0..30 {
            let v = &mut room.views[next(3) as usize];
            let from = next(4);
            select(v, from, from + next(4 - from));
            let level = |n: u32| {
                let (format, text) = [("decimal", "%1."), ("upperRoman", "(%1)"), ("bullet", "–")][n as usize % 3];
                let style = ["", "Heading1", "Heading2"][n as usize / 3 % 3];
                json!({ "format": format, "text": text, "start": n % 5, "textAt": 360 * (n % 4), "style": style })
            };
            match next(12) {
                0 => v.list(Some([ListKind::Bullets, ListKind::Numbers][next(2) as usize])),
                1..=3 => {
                    let mut set = level(next(60));
                    // Often only one setting of it.
                    if next(2) == 0 {
                        let keep = ["format", "text", "start", "textAt", "style"][next(5) as usize];
                        set.as_object_mut().unwrap().retain(|k, _| k == keep);
                    }
                    let levels = if next(3) == 0 { json!([{}, set]) } else { json!([set]) };
                    save(v, json!({ "new": next(4) == 0, "levels": levels }));
                }
                4 => v.indent(1),
                5 => _ = v.undo(),
                6 => _ = v.redo(),
                7 => _ = v.restart_list([None, Some(1), Some(4)][next(3) as usize]),
                8 => _ = v.save_style(&serde_json::from_value(json!({ "id": "Heading1", "take": "look" })).unwrap()),
                9 => {
                    let name = ["", "Clauses", "Points"][next(3) as usize];
                    v.save_list(&serde_json::from_value(json!({ "name": name })).unwrap());
                }
                10 => {
                    if let Some(s) = v.list_styles().first() {
                        save(v, json!({ "style": s.id }));
                    }
                }
                _ => room.sync(),
            }
        }
        room.sync();
        room.sync();
        // Each copy has them in the order it heard of them.
        let sorted = |root: Element| {
            let mut all: Vec<String> = root.elements().map(plain).collect();
            all.sort();
            all
        };
        let of = |v: &mut WordView| [labels(v), sorted(part(v, "word/numbering.xml")), sorted(part(v, "word/styles.xml"))];
        let first = of(&mut room.views[0]);
        for v in &mut room.views[1..] {
            for (a, b) in of(v).iter().zip(&first) {
                let differ: Vec<_> = a.iter().zip(b).filter(|(a, b)| a != b).collect();
                assert!(a.len() == b.len() && differ.is_empty(), "round {round}: {differ:?}");
            }
        }
    });
}

#[test]
fn a_list_starts_again_and_goes_on() {
    let mut v = WordView::open(&open(&["One", "Two", "Under", "Three", "Text", "Four"])).unwrap();
    select(&mut v, 0, 3);
    save(&mut v, json!({ "levels": legal() }));
    select(&mut v, 2, 2);
    v.indent(1);
    select(&mut v, 5, 5);
    v.list(Some(ListKind::Numbers));
    assert_eq!(labels(&v), ["1", "2", "2.1", "3", "", "1."]);
    // From the second on, at 5. What was before stays, and so does the list after.
    select(&mut v, 1, 1);
    assert_eq!(v.list_look().unwrap().number, 2);
    assert!(v.restart_list(Some(5)));
    assert_eq!(labels(&v), ["1", "5", "5.1", "6", "", "1."]);
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(labels(&again), labels(&v));
    // On from the one before again, and the last list from it too.
    select(&mut again, 1, 1);
    assert!(again.restart_list(None));
    assert_eq!(labels(&again), ["1", "2", "2.1", "3", "", "1."]);
    select(&mut again, 5, 5);
    assert!(again.restart_list(None));
    assert_eq!(labels(&again), ["1", "2", "2.1", "3", "", "4"]);
    v.undo();
    assert_eq!(labels(&v), ["1", "2", "2.1", "3", "", "1."]);
    // A level under one that started elsewhere starts again alone.
    select(&mut v, 0, 0);
    assert!(v.restart_list(Some(5)));
    select(&mut v, 2, 2);
    assert!(v.restart_list(Some(3)));
    assert_eq!(labels(&v)[..4], ["5", "6", "6.3", "7"]);
    v.undo();
    v.undo();
    // A list style that's gone takes nothing out of its list.
    assert!(!v.save_list(&serde_json::from_value(json!({ "style": "Gone" })).unwrap()));
    // There's nothing for the first to go on from.
    select(&mut v, 0, 0);
    assert!(!v.restart_list(None));
}

#[test]
fn a_style_takes_the_list_its_paragraph_is_in() {
    let mut v = WordView::open(&open(&["One", "Two", "Three"])).unwrap();
    select(&mut v, 0, 1);
    save(&mut v, json!({ "levels": legal() }));
    select(&mut v, 1, 1);
    v.indent(1);
    let style = |v: &mut WordView, draft: Value| v.save_style(&serde_json::from_value(draft).unwrap()).unwrap();
    let id = style(&mut v, json!({ "name": "Sub clause" }));
    assert_eq!(labels(&v), ["1", "1.1", ""]);
    let doc = plain(&part(&mut v, "word/document.xml"));
    assert_eq!(doc.matches("numPr>").count(), 2, "only the first has a list of its own now: {doc}");
    // Another paragraph in the style is in the list.
    select(&mut v, 2, 2);
    v.set_style(&id);
    assert_eq!(labels(&v), ["1", "1.1", "1.2"]);
    // Taken out of it, the style can be too.
    v.list(None);
    assert_eq!(labels(&v), ["1", "1.1", ""]);
    style(&mut v, json!({ "id": id, "take": "look" }));
    assert_eq!(labels(&v), ["1", "", ""]);
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(labels(&again), ["1", "", ""]);
    v.undo();
    assert_eq!(labels(&v), ["1", "1.1", ""]);
    // And one of Word's own styles takes over a list its paragraph was put in.
    select(&mut again, 2, 2);
    again.set_style("Heading1");
    again.list(Some(ListKind::Bullets));
    style(&mut again, json!({ "id": "Heading1", "take": "look" }));
    select(&mut again, 1, 1);
    again.set_style("Heading1");
    assert_eq!(labels(&again), ["1", "•", "•"]);
}

#[test]
fn a_number_has_a_look_of_its_own() {
    let mut v = WordView::open(&open(&["One"])).unwrap();
    select(&mut v, 0, 0);
    save(
        &mut v,
        json!({ "levels": [{ "format": "decimal", "text": "%1.", "font": "Georgia", "size": 28, "bold": true, "italic": false, "color": "C00000" }] }),
    );
    let rpr = |v: &mut WordView| {
        let root = part(v, "word/numbering.xml");
        root.children_named(ns::W, "abstractNum").last().and_then(|a| a.path(ns::W, &["lvl", "rPr"])).map(plain).unwrap_or_default()
    };
    assert_eq!(
        rpr(&mut v),
        r#"<w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia" w:cs="Georgia"/><w:b/><w:bCs/><w:i w:val="0"/><w:iCs w:val="0"/><w:color w:val="C00000"/><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr>"#
    );
    let first = v.list_look().unwrap().levels.swap_remove(0);
    assert_eq!(
        (first.font.as_deref(), first.size, first.bold, first.color.as_deref()),
        (Some("Georgia"), Some(28), Some(true), Some("C00000"))
    );
    save(&mut v, json!({ "levels": [{ "font": "", "size": 0, "color": "" }] }));
    assert_eq!(rpr(&mut v), r#"<w:rPr><w:b/><w:bCs/><w:i w:val="0"/><w:iCs w:val="0"/></w:rPr>"#);
}

/// A PNG twice as wide as high, as far as its size says.
fn png() -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend([0, 0, 0, 8, 0, 0, 0, 4, 8, 6, 0, 0, 0]);
    b
}

#[test]
fn a_picture_is_a_bullet() {
    let b = open(&["One", "Two"]);
    let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| WordView::open(&b).unwrap()).collect());
    let v = &mut room.views[0];
    select(v, 0, 1);
    let id = v.add_bullet_picture(png(), "image/png").unwrap();
    assert_eq!(v.add_bullet_picture(png(), "image/png"), Some(id.clone()), "the same one once");
    save(v, json!({ "levels": [{ "picture": id }] }));
    room.sync();
    for v in &mut room.views {
        select(v, 0, 0);
        let look = v.list_look().unwrap();
        assert_eq!((look.levels[0].format.as_deref(), look.levels[0].picture.as_deref()), (Some("bullet"), Some(id.as_str())));
        // Saved, opened again and drawn.
        let mut again = WordView::open(&v.save().unwrap()).unwrap();
        select(&mut again, 0, 0);
        let look = again.list_look().unwrap();
        let media = look.pictures[0].1.clone();
        assert_eq!(again.doc.package.as_ref().unwrap().part(&media).unwrap(), png());
        let mut host = office_engine::measure::FixedMeasurer::default();
        again.layout(&mut host);
        let drawn = again.paint(&mut host, 0).items;
        let image = drawn.iter().find_map(|i| if let Item::Image { w, h, media: m, .. } = i { Some((*w, *h, m.clone())) } else { None });
        let (w, h, m) = image.expect("the picture is drawn");
        assert!(m == media && (w - 2.0 * h).abs() < 0.02 && h > 10.0, "{w} {h} {m}");
    }
    // A bullet of text instead leaves none.
    let v = &mut room.views[0];
    save(v, json!({ "levels": [{ "text": "–" }] }));
    assert!(!plain(&part(v, "word/numbering.xml")).contains("lvlPicBulletId"));
    assert_eq!(labels(v), ["–", "–"]);
}

#[test]
fn levels_with_a_name_are_a_list_style() {
    let mut v = WordView::open(&open(&["One", "Two", "Three"])).unwrap();
    select(&mut v, 0, 0);
    save(&mut v, json!({ "levels": legal(), "name": "Clauses" }));
    let styles = v.list_styles();
    assert_eq!((styles.len(), styles[0].name.as_str()), (1, "Clauses"));
    let id = styles[0].id.clone();
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    assert!(plain(&part(&mut v, "word/numbering.xml")).contains(&format!(r#"<w:styleLink w:val="{id}"/>"#)));
    // Another paragraph goes in it, and a change to it is a change to both.
    select(&mut v, 2, 2);
    save(&mut v, json!({ "style": id }));
    save(&mut v, json!({ "levels": [{ "text": "%1)" }], "name": "Terms" }));
    assert_eq!(labels(&v), ["1)", "", "2)"]);
    assert_eq!(v.list_styles()[0].name, "Terms");
    assert_eq!(v.list_look().unwrap().style, Some((id.clone(), "Terms".into())));
    // A name another style has isn't free.
    assert!(!v.save_list(&serde_json::from_value(json!({ "levels": [{ "text": "x" }], "name": "Normal" })).unwrap()));
    assert_eq!(labels(&v), ["1)", "", "2)"]);
    // A list that has its levels from the style keeps them when it's no style any more.
    let num = r#"<w:abstractNum w:abstractNumId="77"><w:multiLevelType w:val="multilevel"/><w:numStyleLink w:val="ID"/></w:abstractNum><w:num w:numId="1">"#;
    let list = crate::list_of(&v.doc, pos::para(v.blocks(StoryId::Body), &Path::top(0)).unwrap()).unwrap().0;
    let own = format!(r#"<w:num w:numId="{list}">"#);
    let extra = num.replace("ID", &id).replace(r#"<w:num w:numId="1">"#, "")
        + r#"<w:num w:numId="88"><w:abstractNumId w:val="77"/></w:num>"#
        + &own;
    let mut v = renumbered(&mut v, &own, &extra);
    select(&mut v, 0, 0);
    save(&mut v, json!({ "name": "" }));
    assert!(v.list_styles().is_empty());
    let levels = word(&v.doc).unwrap().numbering.levels("88").unwrap()[0].text.clone();
    assert_eq!((labels(&v)[2].as_str(), levels.as_str()), ("2)", "%1)"));
    v.undo();
    assert_eq!(v.list_styles().len(), 1);
}
