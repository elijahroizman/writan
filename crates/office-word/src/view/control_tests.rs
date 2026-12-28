//! Content controls: typing in them, their placeholders and locks, and filling, making and changing them.

use office_core::formats::docx::controls as marks;
use office_core::model::Block;
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_engine::collab::TestRoom;
use office_engine::pos::{Path, Pos, Selection};

use super::layout_tests::para;
use super::tests::markup_bytes;
use super::*;

const PROMPT: &str = r#"<w:r><w:rPr><w:rStyle w:val="PlaceholderText"/></w:rPr><w:t>Your name</w:t></w:r>"#;

fn r(t: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#)
}
fn p(inside: &str) -> String {
    format!("<w:p>{inside}</w:p>")
}
fn sdt(pr: &str, inside: &str) -> String {
    format!("<w:sdt><w:sdtPr>{pr}</w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>")
}
fn open(body: &str) -> WordView {
    WordView::open(&markup_bytes(body)).unwrap()
}

/// What the document says with its controls in brackets, as saved, and as undo and redo leave it.
fn shown(v: &mut WordView) -> String {
    fn walk(e: &Element, out: &mut String) {
        for c in e.elements() {
            match &*c.local {
                "sdt" => {
                    out.push('[');
                    walk(c.child(ns::W, "sdtContent").unwrap(), out);
                    out.push(']');
                }
                "p" => {
                    walk(c, out);
                    out.push('|');
                }
                "tc" => {
                    out.push('(');
                    walk(c, out);
                    out.push(')');
                }
                "t" => out.push_str(&c.text()),
                "delText" => out.push_str(&format!("-{}-", c.text())),
                "br" => out.push('/'),
                "drawing" => out.push('@'),
                name if name.ends_with("Pr") => {}
                _ => walk(c, out),
            }
        }
    }
    let xml = saved(v);
    let mut out = String::new();
    walk(xml.child(ns::W, "body").unwrap(), &mut out);
    out
}
fn saved(v: &mut WordView) -> Element {
    let bytes = v.save().unwrap();
    let root = Package::read(&bytes).unwrap().xml("word/document.xml").unwrap().root.clone();
    assert!(!root.to_xml_string().contains("writan:"), "nothing of Writan's own is in the file");
    root
}
fn caret(v: &mut WordView, path: &[u32], text: &str) {
    let flat = office_engine::text::flat(pos::para(v.blocks(StoryId::Body), &Path(path.to_vec())).unwrap()).text;
    let at = (flat.find(text).unwrap() + text.len()) as u32;
    v.set_selection(Selection::caret(Pos::new(Path(path.to_vec()), at)));
}
fn select(v: &mut WordView, from: (u32, &str), to: (u32, &str)) {
    caret(v, &[to.0], to.1);
    let end = v.sel.focus.clone();
    caret(v, &[from.0], from.1);
    v.set_selection(Selection { anchor: v.sel.focus.clone(), focus: end });
}
fn undone(v: &mut WordView, was: &str) {
    let now = shown(v);
    assert!(v.undo());
    assert_eq!(shown(v), was);
    assert!(v.redo());
    assert_eq!(shown(v), now);
}
fn run(v: &mut WordView, draft: serde_json::Value) -> bool {
    on_demand::change_control(v, &draft)
}

#[test]
fn text_in_a_control_is_edited_in_place() {
    let mut v = open(&(p(&(r("ab ") + &sdt("", &r("cd")) + &r(" ef"))) + &sdt("", &(para("one") + &para("two"))) + &para("end")));
    let was = shown(&mut v);
    assert_eq!(was, "ab [cd] ef|[one|two|]end|");
    caret(&mut v, &[0], "c");
    v.insert_text("X");
    assert_eq!(shown(&mut v), "ab [cXd] ef|[one|two|]end|");
    undone(&mut v, &was);
    // Enter in a line's control breaks the line, and in one around paragraphs makes another in it.
    v.enter();
    caret(&mut v, &[2], "two");
    v.enter();
    v.insert_text("three");
    assert_eq!(shown(&mut v), "ab [cX/d] ef|[one|two|three|]end|");
    // Deleting past an edge leaves the control around what's left of it.
    select(&mut v, (0, "X\n"), (0, " e"));
    v.backspace(false);
    assert_eq!(shown(&mut v), "ab [cX/]f|[one|two|three|]end|");
    select(&mut v, (0, "a"), (0, "c"));
    v.backspace(false);
    assert_eq!(shown(&mut v), "a[X/]f|[one|two|three|]end|");
    select(&mut v, (2, "tw"), (4, "e"));
    v.backspace(false);
    assert_eq!(shown(&mut v), "a[X/]f|[one|twnd|]");
    // One that's all in what's deleted goes.
    select(&mut v, (0, "a"), (0, "f"));
    v.backspace(false);
    assert_eq!(shown(&mut v), "a|[one|twnd|]");
}

#[test]
fn a_placeholder_goes_when_typed_over_and_comes_back() {
    let control = |inside: &str| sdt("<w:showingPlcHdr/>", inside);
    for body in [p(&(r("Name: ") + &control(PROMPT))), control(&p(PROMPT))] {
        let mut v = open(&(body + &para("end")));
        let was = shown(&mut v);
        caret(&mut v, &[0], "Your");
        v.insert_text("B");
        v.insert_text("o");
        assert_eq!(shown(&mut v), was.replace("Your name", "Bo"));
        let run = saved(&mut v).descendant(ns::W, "sdtContent").unwrap().descendant(ns::W, "r").unwrap().clone();
        assert!(run.descendant(ns::W, "rStyle").is_none() && saved(&mut v).descendant(ns::W, "showingPlcHdr").is_none());
        v.backspace(false);
        v.backspace(false);
        // (The document has no building block for it, so it's the one for any text.)
        assert_eq!(shown(&mut v), was.replace("Your name", "Enter text"));
        assert!(saved(&mut v).descendant(ns::W, "showingPlcHdr").is_some());
        while v.undo() {}
        assert_eq!(shown(&mut v), was);
        assert!(saved(&mut v).descendant(ns::W, "showingPlcHdr").is_some());
    }
}

#[test]
fn locks_hold_what_they_say() {
    let lock = |l: &str, t: &str| sdt(&format!(r#"<w:lock w:val="{l}"/>"#), &r(t));
    let mut v = open(&(p(&(r("a") + &lock("contentLocked", "text") + &r("b") + &lock("sdtLocked", "keep") + &r("c"))) + &para("end")));
    let was = shown(&mut v);
    caret(&mut v, &[0], "te");
    v.insert_text("X");
    v.backspace(false);
    assert_eq!((shown(&mut v), v.refused(), v.can_undo()), (was.clone(), 2, false));
    // How it looks isn't locked.
    select(&mut v, (0, "a"), (0, "b"));
    v.toggle(Toggle::Bold);
    assert_eq!(shown(&mut v), was);
    assert!(v.can_undo());
    // The first can go whole, and the second can't.
    select(&mut v, (0, "a"), (0, "ke"));
    v.backspace(false);
    assert_eq!(shown(&mut v), "a[ep]c|end|");
    select(&mut v, (0, "a"), (1, "en"));
    v.backspace(false);
    assert_eq!((shown(&mut v).as_str(), v.refused()), ("a[ep]c|end|", 3));
    // Neither can a box or a list be typed in.
    let mut v = open(&p(&sdt("<w:dropDownList/>", &r("Pick"))));
    caret(&mut v, &[0], "Pi");
    v.insert_text("X");
    assert_eq!((shown(&mut v).as_str(), v.refused()), ("[Pick]|", 1));
}

#[test]
fn a_control_around_a_cell_stays_with_it() {
    let tc = |inside: &str| format!("<w:tc><w:tcPr/>{inside}</w:tc>");
    let date = r#"<w:date><w:dateFormat w:val="d/M/yyyy"/></w:date>"#;
    let row = format!("<w:tr>{}{}</w:tr>", tc(&para("Date")), sdt(date, &tc(&para("soon"))));
    let mut v = open(&format!(
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"99\"/><w:gridCol w:w=\"99\"/></w:tblGrid>{row}</w:tbl>{}",
        para("end")
    ));
    let was = shown(&mut v);
    assert_eq!(was, "(Date|)[(soon|)]end|");
    caret(&mut v, &[0, 0, 1, 0], "soon");
    assert_eq!(v.control_state().unwrap().kind, ControlKind::Date);
    assert!(run(&mut v, serde_json::json!({ "do": "date", "date": "2026-12-28", "text": "28/12/2026" })));
    assert_eq!(shown(&mut v), "(Date|)[(28/12/2026|)]end|");
    assert!(saved(&mut v).to_xml_string().contains(r#"w:fullDate="2026-12-28T00:00:00Z""#));
    undone(&mut v, &was);
    v.table_op(TableOp::InsertRow { below: true });
    assert_eq!(shown(&mut v), "(Date|)[(28/12/2026|)](|)(|)end|");
}

#[test]
fn every_kind_is_made_filled_changed_and_taken_away() {
    let mut v = open(&para("ab"));
    caret(&mut v, &[0], "a");
    assert!(run(&mut v, serde_json::json!({ "do": "insert", "kind": "dropDown" })));
    assert_eq!(shown(&mut v), "a[Choose an item]b|");
    let set = serde_json::json!({ "title": "Size", "placeholder": "Pick a size", "choices": ["S", " M ", "S", ""], "noDelete": true });
    assert!(run(&mut v, serde_json::json!({ "do": "change", "set": set })));
    assert_eq!(shown(&mut v), "a[Pick a size]b|");
    assert!(!run(&mut v, serde_json::json!({ "do": "choose", "text": "XL" })));
    assert!(run(&mut v, serde_json::json!({ "do": "choose", "text": "M" })));
    assert_eq!(shown(&mut v), "a[M]b|");
    let info: serde_json::Value = serde_json::from_str(&on_demand::controls(&v, false).unwrap()).unwrap();
    assert_eq!(
        (info["title"].as_str(), &info["choices"], info["noDelete"].as_bool()),
        (Some("Size"), &serde_json::json!(["S", "M"]), Some(true))
    );
    assert!(run(&mut v, serde_json::json!({ "do": "clear" })));
    assert_eq!(shown(&mut v), "a[Pick a size]b|");
    // The placeholder is where Word looks for it, and Writan too when it's opened again.
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    caret(&mut again, &[0], "Pick");
    assert!(run(&mut again, serde_json::json!({ "do": "choose", "text": "S" })) && run(&mut again, serde_json::json!({ "do": "clear" })));
    assert_eq!(shown(&mut again), "a[Pick a size]b|");
    assert!(!run(&mut v, serde_json::json!({ "do": "remove" })), "it can't be deleted");
    assert!(run(&mut v, serde_json::json!({ "do": "change", "set": { "noDelete": false } })));
    assert!(run(&mut v, serde_json::json!({ "do": "remove" })));
    assert_eq!(shown(&mut v), "ab|");

    assert!(run(&mut v, serde_json::json!({ "do": "insert", "kind": "checkBox" })));
    assert_eq!(shown(&mut v), "a[☐]b|");
    assert!(run(&mut v, serde_json::json!({ "do": "check", "on": true })));
    assert_eq!(shown(&mut v), "a[☒]b|");
    assert!(saved(&mut v).to_xml_string().contains(r#"<w14:checked w14:val="1"/>"#));
    undone(&mut v, "a[☐]b|");
    // The next isn't put in the box.
    assert!(run(&mut v, serde_json::json!({ "do": "insert", "kind": "picture" })));
    assert!(on_demand::fill_picture(&mut v, None, vec![1], "image/png", (200.0, 100.0)));
    assert_eq!(shown(&mut v), "a[☒][@]b|");
    assert!(on_demand::fill_picture(&mut v, None, vec![2], "image/png", (100.0, 100.0)));
    let ids: Vec<_> = v.all_controls().iter().map(|f| f.control.path(ns::W, &["sdtPr", "id"]).unwrap().clone()).collect();
    assert!(ids[0] != ids[1]);

    let mut v = open(&(para("one") + &para("two") + &para("three")));
    select(&mut v, (0, "o"), (1, "tw"));
    assert!(run(&mut v, serde_json::json!({ "do": "insert", "kind": "text" })));
    assert_eq!(shown(&mut v), "[one|two|]three|");
    assert!(run(&mut v, serde_json::json!({ "do": "remove" })));
    assert_eq!(shown(&mut v), "one|two|three|");
    select(&mut v, (0, "o"), (0, "on"));
    assert!(run(&mut v, serde_json::json!({ "do": "insert", "kind": "text" })));
    assert_eq!(shown(&mut v), "o[n]e|two|three|");
}

#[test]
fn filling_one_in_is_tracked() {
    let mut v = open(&p(&(sdt(r#"<w:dropDownList><w:listItem w:value="A"/><w:listItem w:value="B"/></w:dropDownList>"#, &r("A"))
        + &sdt("<w:showingPlcHdr/>", PROMPT))));
    v.set_author("Ann");
    v.set_tracking(true);
    caret(&mut v, &[0], "A");
    assert!(run(&mut v, serde_json::json!({ "do": "choose", "text": "B" })));
    caret(&mut v, &[0], "Your");
    v.insert_text("Bo");
    assert_eq!(shown(&mut v), "[-A-B][Bo]|");
    v.resolve_revisions(false);
    assert_eq!(shown(&mut v), "[A][Enter text]|");

    // One around a paragraph or a cell too, and a date that isn't there any more.
    let day = r#"<w:showingPlcHdr/><w:date><w:dateFormat w:val="d/M/yyyy"/></w:date>"#;
    let row = format!("<w:tr>{}</w:tr>", sdt("<w:showingPlcHdr/>", &format!("<w:tc><w:tcPr/>{}</w:tc>", para("ask"))));
    let table = format!("<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"99\"/></w:tblGrid>{row}</w:tbl>");
    let mut v = open(&(sdt(day, &para("when")) + &table + &para("end")));
    v.set_author("Ann");
    v.set_tracking(true);
    caret(&mut v, &[0], "when");
    assert!(run(&mut v, serde_json::json!({ "do": "date", "date": "2026-12-28", "text": "28/12/2026" })));
    caret(&mut v, &[1, 0, 0, 0], "ask");
    v.insert_text("Bo");
    assert_eq!(shown(&mut v), "[28/12/2026|][(Bo|)]end|");
    v.resolve_revisions(false);
    assert_eq!(shown(&mut v), "[Enter a date|][(Enter text|)]end|");
    let xml = saved(&mut v).to_xml_string();
    assert!(xml.matches("<w:showingPlcHdr/>").count() == 2 && !xml.contains("fullDate"), "{xml}");
}

#[test]
fn a_control_that_is_filled_in_lets_go_of_its_data() {
    let bound = r#"<w:showingPlcHdr/><w:dataBinding w:xpath="/a" w:storeItemID="{1}"/>"#;
    let list = format!(r#"{bound}<w:dropDownList><w:listItem w:value="A"/></w:dropDownList>"#);
    let mut v = open(&p(&(sdt(&list, &r("Pick")) + &sdt(bound, &r("Type")) + &sdt(bound, &r("Leave")))));
    caret(&mut v, &[0], "Pick");
    assert!(run(&mut v, serde_json::json!({ "do": "choose", "text": "A" })));
    caret(&mut v, &[0], "Type");
    v.insert_text("B");
    // Word would put the data back over what was filled in.
    assert_eq!(shown(&mut v), "[A][B][Leave]|");
    assert_eq!(saved(&mut v).to_xml_string().matches("<w:dataBinding").count(), 1);
}

#[test]
fn nothing_is_put_in_a_locked_control() {
    let mut v = open(&(sdt(r#"<w:lock w:val="contentLocked"/>"#, &(para("one") + &para("two"))) + &para("end")));
    let was = shown(&mut v);
    caret(&mut v, &[0], "one");
    v.enter();
    assert!(v.insert_paragraphs(&[], 1, &[0], &[("new".into(), None)]).is_ok());
    assert!(!run(&mut v, serde_json::json!({ "do": "insert", "kind": "checkBox" })));
    assert_eq!((shown(&mut v), v.refused()), (was, 3));
}

#[test]
fn copies_have_keys_of_their_own() {
    let mut v = open(&(p(&(r("a") + &sdt("", &r("bc")) + &r("d"))) + &para("end")));
    select(&mut v, (0, "a"), (0, "d"));
    let (text, json) = v.copy();
    caret(&mut v, &[0], "d");
    v.paste(&text, Some(&json));
    v.paste(&text, Some(&json));
    assert_eq!(shown(&mut v), "a[bc]d[bc]d[bc]d|end|");
    let Block::Paragraph(p) = &v.blocks(StoryId::Body)[0] else { unreachable!() };
    let mut keys: Vec<_> = p.content.iter().filter_map(marks::starts).filter_map(marks::key).collect();
    keys.dedup();
    assert_eq!(keys.len(), 3);
    // Half of one is its text.
    select(&mut v, (0, "b"), (0, "d"));
    let (text, json) = v.copy();
    caret(&mut v, &[1], "end");
    v.paste(&text, Some(&json));
    assert!(shown(&mut v).ends_with("endcd|"));
}

#[test]
fn text_is_not_joined_across_the_edge_of_a_control() {
    let mut v = open(&(para("ab") + &p("") + &sdt("", &(para("one") + &para("two"))) + &p("") + &para("end")));
    let was = shown(&mut v);
    v.set_selection(Selection::caret(Pos::new(Path::top(2), 0)));
    v.backspace(false);
    assert_eq!(shown(&mut v), "ab|[one|two|]|end|");
    v.backspace(false);
    assert_eq!(shown(&mut v), "ab|[one|two|]|end|");
    caret(&mut v, &[2], "two");
    v.delete_forward(false);
    v.delete_forward(false);
    assert_eq!(shown(&mut v), "ab|[one|two|]end|");
    v.undo();
    v.undo();
    assert_eq!(shown(&mut v), was);
}

#[test]
fn two_people_can_fill_in_one_line_at_once_and_a_crash_loses_nothing() {
    let control = |t: &str| sdt("<w:showingPlcHdr/>", &r(t));
    let body = p(&(r("A ") + &control("one") + &r(" B ") + &control("two"))) + &para("end");
    let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| open(&body)).collect());
    caret(&mut room.views[0], &[0], "one");
    room.views[0].insert_text("Ann");
    caret(&mut room.views[1], &[0], "two");
    room.views[1].insert_text("Bo");
    select(&mut room.views[1], (0, "A"), (1, "e"));
    assert!(run(&mut room.views[1], serde_json::json!({ "do": "insert", "kind": "text" })));
    room.sync();
    for v in &mut room.views {
        assert_eq!(shown(v), "[A [Ann] B [Bo]|end|]");
    }
    assert!(room.views[0].undo());
    room.sync();
    for v in &mut room.views {
        assert_eq!(shown(v), "[A [one] B [Bo]|end|]");
        assert_eq!(saved(v).to_xml_string().matches("<w:showingPlcHdr/>").count(), 1);
    }

    let (mut v, mut copy) = (open(&body), open(&body));
    v.recovery_start();
    copy.recovery_start();
    caret(&mut v, &[0], "one");
    v.insert_text("Ann");
    v.backspace(true);
    assert!(run(&mut v, serde_json::json!({ "do": "change", "set": { "title": "Name", "noDelete": true } })));
    let office_engine::collab::JournalTake::Delta(op) = v.recovery_take() else { panic!("there's nothing to recover") };
    assert!(copy.recovery_apply(&op), "{op}");
    assert!(office_engine::merge::alike(&saved(&mut copy), &saved(&mut v)));
}

#[test]
fn a_version_of_a_paragraph_comes_back_with_its_controls() {
    let id = |n: u32| format!(r#"<w:id w:val="{n}"/>"#);
    let mut v = open(&(p(&(sdt(&id(7), &r("first")) + &r(" x"))) + &p(&(r("a ") + &sdt(&id(8), &r("old")) + &r(" b")))));
    let version = v.save().unwrap();
    let id = super::history::para_id(pos::para(v.blocks(StoryId::Body), &Path::top(1)).unwrap()).unwrap().to_string();
    caret(&mut v, &[0], "x");
    v.set_selection(Selection { anchor: Pos::start(), focus: v.sel.focus.clone() });
    v.backspace(false);
    caret(&mut v, &[1], "old");
    v.insert_text("er");
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(shown(&mut again), "|a [older] b|");
    assert_eq!(again.restore_paragraph(&version, &id).ok(), Some(true));
    assert_eq!(shown(&mut again), "|a [old] b|");
    assert_eq!(again.restore_paragraph(&version, &id).ok(), Some(false));
}

#[test]
fn controls_in_a_text_box_hold_too() {
    use super::drawing_tests::{anchored, at, boxed, doc, shape, BOX, OVER};
    let control = sdt(r#"<w:lock w:val="contentLocked"/>"#, &r("fixed")) + &sdt("<w:showingPlcHdr/>", &r("Name"));
    let place = at(("column", 0), ("paragraph", 0));
    let mut v = WordView::open(&doc(&anchored(OVER, &place, (300, 50), &shape(BOX, &boxed(&p(&control)), "")), "<w:p/>")).unwrap();
    let mut host = office_engine::measure::FixedMeasurer::default();
    v.layout(&mut host);
    let (x, y) = (v.pages[0].body_x + 100.0, v.pages[0].body_y + 25.0);
    v.click(&mut host, 0, x, y, false, 1);
    v.enter();
    assert!(v.editing_box());
    let says = |v: &mut WordView| {
        let text = saved(v).descendant(ns::W, "txbxContent").unwrap().clone();
        (text.text(), text.to_xml_string().matches("<w:sdt>").count())
    };
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
    v.insert_text("X");
    assert_eq!((says(&mut v), v.refused()), (("fixedName".into(), 2), 1));
    let end = office_engine::text::len(pos::para(v.current_blocks(), &Path::top(0)).unwrap());
    v.set_selection(Selection::caret(Pos::new(Path::top(0), end - 3)));
    v.insert_text("Bo");
    assert_eq!(says(&mut v), ("fixedBo".into(), 2));
}

#[test]
fn nothing_in_a_control_changes_until_its_code_is_here() {
    let page = sdt(r#"<w:docPartObj><w:docPartGallery w:val="Page Numbers (Top of Page)"/></w:docPartObj>"#, &para("1"));
    let mut v = open(&(para("before") + &page + &para("end")));
    assert!(!on_demand::needed(&v.doc));
    office_engine::on_demand::set_here(false);
    // What's beside one isn't in it.
    assert!(v.delete_blocks(&[], 0, 0).is_ok() && v.refused() == 0);
    caret(&mut v, &[0], "1");
    v.insert_text("X");
    assert!(v.refused() == 1 && on_demand::wanted());
    caret(&mut v, &[1], "end");
    let control = r#"[{"type":"paragraph","content":[{"type":"raw","xml":XML}]}]"#;
    let mark = serde_json::to_value(sdt_mark()).unwrap().to_string();
    v.paste("", Some(&control.replace("XML", &mark)));
    v.insert_text("!");
    office_engine::on_demand::set_here(true);
    assert_eq!(shown(&mut v), "[1|]end!|");
}

fn sdt_mark() -> Element {
    let mut el = Element::new(ns::W, "sdt");
    marks::set_key(&mut el, "1");
    el
}

#[test]
fn a_lock_holds_the_controls_in_it() {
    let boxed = r#"<w14:checkbox><w14:checked w14:val="0"/></w14:checkbox>"#;
    let inner = p(&(r("a ") + &sdt(boxed, &r("☐")) + &sdt("<w:showingPlcHdr/>", &r("Name"))));
    let mut v = open(&(sdt(r#"<w:lock w:val="contentLocked"/>"#, &inner) + &para("end")));
    let was = shown(&mut v);
    caret(&mut v, &[0], "☐");
    assert!(!run(&mut v, serde_json::json!({ "do": "check", "on": true })));
    caret(&mut v, &[0], "Name");
    assert!(!run(&mut v, serde_json::json!({ "do": "text", "text": "Ann" })));
    v.insert_text("Ann");
    assert_eq!(shown(&mut v), was);
    // What it asks for is in there too, but not what it's called.
    assert!(!run(&mut v, serde_json::json!({ "do": "change", "set": { "placeholder": "Who?" } })));
    assert!(!run(&mut v, serde_json::json!({ "do": "remove" })));
    assert_eq!(shown(&mut v), was);
    assert!(run(&mut v, serde_json::json!({ "do": "change", "set": { "title": "Name" } })));
    // Nor does filling in one take out another that can't be deleted.
    let mut v = open(&p(&sdt("", &(r("a ") + &sdt(r#"<w:lock w:val="sdtLocked"/>"#, &r("kept"))))));
    let was = shown(&mut v);
    caret(&mut v, &[0], "a ");
    assert!(!run(&mut v, serde_json::json!({ "do": "clear" })));
    assert_eq!(shown(&mut v), was);
    // Tracked, that one stays, and so it does once it's accepted.
    v.set_author("Ann");
    v.set_tracking(true);
    assert!(run(&mut v, serde_json::json!({ "do": "text", "text": "new" })));
    v.resolve_revisions(true);
    assert!(saved(&mut v).to_xml_string().contains(r#"<w:lock w:val="sdtLocked"/>"#));
    // Its text would be deleted, which its own lock doesn't allow.
    let mut v = open(&p(&sdt("", &(r("a ") + &sdt(r#"<w:lock w:val="sdtContentLocked"/>"#, &r("kept"))))));
    v.set_author("Ann");
    v.set_tracking(true);
    caret(&mut v, &[0], "a ");
    assert!(!run(&mut v, serde_json::json!({ "do": "text", "text": "new" })));
}

#[test]
fn a_control_made_after_a_crash_is_not_taken_for_one_made_before() {
    let body = p(&r("one two"));
    let (mut v, mut copy) = (open(&body), open(&body));
    v.recovery_start();
    copy.recovery_start();
    caret(&mut v, &[0], "one");
    assert!(run(&mut v, serde_json::json!({ "do": "insert", "kind": "checkBox" })));
    let office_engine::collab::JournalTake::Delta(op) = v.recovery_take() else { panic!("there's nothing to recover") };
    assert!(copy.recovery_apply(&op));
    caret(&mut copy, &[0], "two");
    assert!(run(&mut copy, serde_json::json!({ "do": "insert", "kind": "checkBox" })));
    let keys: Vec<_> = copy.all_controls().iter().map(|f| marks::key(&f.control).unwrap().to_string()).collect();
    assert!(keys.len() == 2 && keys[0] != keys[1], "{keys:?}");
}

#[test]
fn a_control_does_not_go_around_part_of_another() {
    let mut v = open(&p(&(r("a b ") + &sdt("", &r("c d")) + &r(" e"))));
    let was = shown(&mut v);
    for (from, to) in [((0, "a"), (0, "c")), ((0, "c"), (0, " e"))] {
        select(&mut v, from, to);
        assert!(!run(&mut v, serde_json::json!({ "do": "insert", "kind": "text" })));
        assert_eq!(shown(&mut v), was);
    }
    select(&mut v, (0, "a"), (0, " e"));
    assert!(run(&mut v, serde_json::json!({ "do": "insert", "kind": "text" })));
    assert_eq!(shown(&mut v), "a[ b [c d] e]|");
}

#[test]
fn a_date_that_is_rejected_is_not_the_controls_any_more() {
    let day = r#"<w:date w:fullDate="2026-01-02T00:00:00Z"><w:dateFormat w:val="d/M/yyyy"/></w:date>"#;
    let mut v = open(&p(&sdt(day, &r("2/1/2026"))));
    v.set_author("Ann");
    v.set_tracking(true);
    caret(&mut v, &[0], "2/1");
    assert!(run(&mut v, serde_json::json!({ "do": "date", "date": "2026-12-28", "text": "28/12/2026" })));
    v.resolve_revisions(false);
    assert_eq!(shown(&mut v), "[2/1/2026]|");
    assert!(!saved(&mut v).to_xml_string().contains("2026-12-28"));
    // Nor when only taking out the old one is rejected.
    caret(&mut v, &[0], "2/1");
    assert!(run(&mut v, serde_json::json!({ "do": "date", "date": "2026-12-28", "text": "28/12/2026" })));
    let old = v.revisions().iter().position(|r| r.kind == crate::RevisionKind::Deletion).unwrap();
    v.resolve_revision(old, false);
    assert!(!saved(&mut v).to_xml_string().contains("2026-12-28T"));
    // Nor one that looks the same.
    let month = r#"<w:date w:fullDate="2026-12-02T00:00:00Z"><w:dateFormat w:val="MMMM yyyy"/></w:date>"#;
    let mut v = open(&(p(&sdt(month, &r("December 2026"))) + &p(&sdt(month, &r("December 2026")))));
    v.set_author("Ann");
    v.set_tracking(true);
    caret(&mut v, &[0], "Dec");
    assert!(run(&mut v, serde_json::json!({ "do": "date", "date": "2026-12-28", "text": "December 2026" })));
    v.resolve_revisions(false);
    let xml = saved(&mut v).to_xml_string();
    // (The other date, which nobody changed, keeps its own.)
    assert!(!xml.contains("2026-12-28") && xml.matches("2026-12-02").count() == 1, "{xml}");
}
