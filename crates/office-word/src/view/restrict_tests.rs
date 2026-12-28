//! What a document lets people do with it: each restriction, the parts it leaves open, and changing it.

use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_engine::collab::TestRoom;
use office_engine::pos::{Path, Pos, Selection};
use serde_json::json;

use super::layout_tests::para;
use super::tests::markup_bytes;
use super::*;
use crate::{NoteKind, Restriction};

fn open(body: &str, edit: &str) -> WordView {
    let mut pkg = Package::read(&markup_bytes(body)).unwrap();
    let main = pkg.main_part().unwrap();
    let el = Element::new(ns::W, "documentProtection").with_attr(ns::W, "edit", edit).with_attr(ns::W, "enforcement", "1");
    crate::edit_settings(&mut pkg, &main, &mut |s| crate::place_setting(s, el.clone())).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}
fn r(t: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#)
}
fn sdt(pr: &str, inside: &str) -> String {
    format!("<w:sdt><w:sdtPr>{pr}</w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>")
}
const START: &str = r#"<w:permStart w:id="1" w:edGrp="everyone"/>"#;
const END: &str = r#"<w:permEnd w:id="1"/>"#;

fn says(v: &WordView) -> String {
    let one = |b: &Block| match b {
        Block::Paragraph(p) => p.plain_text(),
        Block::Table(t) => t.rows[0].cells.iter().map(|c| c.plain_text()).collect::<Vec<_>>().join(","),
        Block::Raw { .. } => "raw".into(),
    };
    v.blocks(StoryId::Body).iter().map(one).collect::<Vec<_>>().join("|")
}
/// Puts the caret after `text` in the paragraph at `path`.
fn caret(v: &mut WordView, path: &[u32], text: &str) {
    let flat = office_engine::text::flat(pos::para(v.blocks(StoryId::Body), &Path(path.to_vec())).unwrap()).text;
    let at = (flat.find(text).unwrap() + text.len()) as u32;
    v.set_selection(Selection::caret(Pos::new(Path(path.to_vec()), at)));
}
fn settings(v: &mut WordView) -> String {
    let pkg = Package::read(&v.save().unwrap()).unwrap();
    String::from_utf8(pkg.part("word/settings.xml").unwrap().to_vec()).unwrap()
}

#[test]
fn a_document_to_read_changes_only_where_it_is_left_open() {
    let named = r#"<w:permStart w:id="2" w:ed="ann@example.com"/>"#;
    let body = format!(
        "<w:p>{}{START}{}{END}{}</w:p>{}<w:p>{named}{}</w:p><w:p>{}<w:permEnd w:id=\"2\"/></w:p>",
        r("ab "),
        r("open"),
        r(" cd"),
        para("shut"),
        r("hers"),
        r("too")
    );
    for edit in ["readOnly", "comments"] {
        let mut v = open(&body, edit);
        let was = says(&v);
        for (path, text) in [([0], "ab"), ([1], "shut"), ([2], "hers")] {
            caret(&mut v, &path, text);
            v.insert_text("X");
            v.backspace(false);
            v.enter();
        }
        v.select_all();
        v.toggle(Toggle::Bold);
        v.paste("all", None);
        assert_eq!((says(&v), v.refused(), v.can_undo()), (was, 11, false), "{edit}");
        assert_eq!(v.may_comment(), edit == "comments");

        caret(&mut v, &[0], "op");
        assert!(v.state().restriction.unwrap().open);
        v.insert_text("X");
        v.enter();
        v.toggle(Toggle::Bold);
        assert_eq!((says(&v).as_str(), v.refused()), ("ab opX|en cd|shut|hers|too", 11));
        // The caret right outside the open text is taken for in it, since nothing shows where it ends.
        caret(&mut v, &[1], "en");
        let end = v.sel.focus.offset + 3;
        v.set_selection(Selection::caret(Pos::new(Path::top(1), end)));
        v.insert_text("!");
        assert_eq!(says(&v), "ab opX|en! cd|shut|hers|too");
        assert!(v.undo());
        // What it is about a style, a section, a note or a header is closed too.
        assert!(!v.insert_note(&mut office_engine::measure::FixedMeasurer::default(), NoteKind::Footnote));
        on_demand::change_layout(&mut v, &json!({ "change": "page", "to": "document", "page": { "landscape": true } }));
        assert!(!v.page_setup_state().orientation.contains("landscape"));
        assert!(settings(&mut v).contains(&format!(r#"w:edit="{edit}""#)));
    }
}

#[test]
fn a_form_is_filled_in_and_not_changed() {
    let field = |data: &str, says: &str| {
        let mark = |kind: &str, inside: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}">{inside}</w:fldChar></w:r>"#);
        mark("begin", data) + "<w:r><w:instrText> X </w:instrText></w:r>" + &mark("separate", "") + &r(says) + &mark("end", "")
    };
    let text = field("<w:ffData><w:textInput/></w:ffData>", "old");
    let tc = |inside: &str| format!("<w:tc><w:tcPr/>{inside}</w:tc>");
    let list = r#"<w:dropDownList><w:listItem w:value="A"/><w:listItem w:value="B"/></w:dropDownList>"#;
    let row = format!("<w:tr>{}{}</w:tr>", tc(&para("Size")), sdt(list, &tc(&para("A"))));
    let body = format!(
        "<w:p>{}{}{}{text}{}</w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"9\"/><w:gridCol w:w=\"9\"/></w:tblGrid>{row}</w:tbl><w:p>{}</w:p>{}",
        r("Name: "),
        sdt("", &r("Bo")),
        r(" and "),
        r("."),
        field("", "7"),
        para("end")
    );
    let mut v = open(&body, "forms");
    let was = says(&v);
    for (path, text) in [(&[0][..], "Na"), (&[0], " an"), (&[1, 0, 0, 0], "Size"), (&[2], "7"), (&[3], "end")] {
        caret(&mut v, path, text);
        v.insert_text("X");
    }
    caret(&mut v, &[0], "Bo");
    for draft in [json!({ "do": "remove" }), json!({ "do": "change", "set": { "title": "T" } }), json!({ "do": "insert", "kind": "date" })]
    {
        assert!(!on_demand::change_control(&mut v, &draft) || says(&v) == was, "{draft}");
    }
    v.table_op(TableOp::InsertRow { below: true });
    assert_eq!((says(&v), v.can_undo()), (was, false));

    caret(&mut v, &[0], "Bo");
    v.insert_text("b");
    v.backspace(false);
    v.insert_text("nnie");
    caret(&mut v, &[0], "old");
    v.insert_text("er");
    caret(&mut v, &[1, 0, 1, 0], "A");
    assert!(on_demand::change_control(&mut v, &json!({ "do": "choose", "text": "B" })));
    assert_eq!(says(&v), "Name: Bonnie and older.|Size,B|7|end");
}

#[test]
fn a_section_can_be_left_out_of_a_form() {
    let left = r#"<w:p><w:pPr><w:sectPr><w:formProt w:val="0"/></w:sectPr></w:pPr>"#.to_string() + &r("free") + "</w:p>";
    let mut v = open(&(para("one") + &left + &para("shut")), "forms");
    caret(&mut v, &[0], "one");
    v.insert_text("X");
    caret(&mut v, &[2], "shut");
    v.insert_text("X");
    assert_eq!((says(&v).as_str(), v.refused()), ("oneX|free|shut", 1));
    // What's in the form isn't reached from the section that's left out, nor joined to it.
    v.select_all();
    v.backspace(false);
    v.insert_text("X");
    caret(&mut v, &[1], "free");
    v.delete_forward(false);
    assert_eq!((says(&v).as_str(), v.refused()), ("oneX|free|shut", 4));
}

#[test]
fn a_restriction_isnt_undone_past() {
    let mut v = WordView::open(&markup_bytes(&(para("some text") + &para("end")))).unwrap();
    caret(&mut v, &[1], "end");
    v.insert_text("X");
    caret(&mut v, &[0], "some ");
    let from = v.sel.focus.clone();
    v.set_selection(Selection { focus: Pos::new(Path::top(0), from.offset + 4), anchor: from });
    assert!(on_demand::restrict(&mut v, &json!({ "kind": "readOnly", "except": true })));
    assert!(!v.undo() && v.is_dirty());
    caret(&mut v, &[0], "te");
    v.insert_text("X");
    assert_eq!(says(&v), "some teXxt|endX");
    assert!(v.undo() && !v.undo());
    caret(&mut v, &[0], "te");
    assert!(v.state().restriction.unwrap().open);
    assert_eq!(says(&v), "some text|endX");
}

#[test]
fn text_around_paragraphs_in_a_form_can_grow_and_shrink() {
    let page = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
    let field = format!("<w:p>{}{page}{}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>{}</w:p>", r("on "), r("7"), r(" or so"));
    let mut v = open(&(sdt("", &(para("one") + &field + &para("two"))) + &para("end")), "forms");
    caret(&mut v, &[0], "one");
    v.enter();
    v.insert_text("more");
    assert!(v.insert_paragraphs(&[], 1, &[0], &[("new".into(), None)]).is_ok());
    caret(&mut v, &[3], "7");
    v.insert_text("0");
    caret(&mut v, &[3], " or");
    v.insert_text("X");
    assert_eq!((says(&v).as_str(), v.refused()), ("one|new|more|on 70 orX so|two|end", 0));
    assert!(v.delete_blocks(&[], 3, 3).is_ok());
    assert_eq!(says(&v), "one|new|more|two|end");
    // But not away.
    assert!(v.delete_blocks(&[], 0, 3).is_ok());
    assert_eq!((says(&v).as_str(), v.refused()), ("one|new|more|two|end", 1));
}

#[test]
fn everything_is_tracked_where_only_that_is_allowed() {
    let mut v = open(&para("text"), "trackedChanges");
    v.set_author("Ann");
    caret(&mut v, &[0], "te");
    v.insert_text("X");
    v.set_tracking(false);
    assert_eq!((v.resolve_revisions(true), v.revisions().len(), v.refused()), (0, 1, 2));
    assert!(v.tracking());
    assert!(!settings(&mut v).contains("trackRevisions"), "the document's own setting stays");
}

#[test]
fn a_restriction_is_put_on_changed_and_taken_off_for_everyone() {
    let mut room: TestRoom<WordView> =
        TestRoom::from_views((0..2).map(|_| WordView::open(&markup_bytes(&(para("some text") + &para("end")))).unwrap()).collect());
    caret(&mut room.views[0], &[0], "some ");
    let from = room.views[0].sel.focus.clone();
    let to = Pos::new(Path::top(0), from.offset + 4);
    room.views[0].set_selection(Selection { anchor: from, focus: to });
    let draft = json!({ "kind": "readOnly", "hash": "aGFzaA==", "salt": "c2FsdA==", "spins": 100000, "except": true });
    assert!(on_demand::restrict(&mut room.views[0], &draft));
    assert!(!room.views[0].state().unsigned, "it's no tracked change, for which a name is asked");
    room.sync();
    for v in &mut room.views {
        let state = v.state().restriction.unwrap();
        assert!(state.kind == Restriction::ReadOnly && state.password);
        caret(v, &[1], "end");
        v.insert_text("X");
        caret(v, &[0], "te");
        v.insert_text("X");
        assert_eq!(says(v), "some teXxt|end");
        v.undo();
        let said = settings(v);
        let is = r#"<w:documentProtection w:edit="readOnly" w:enforcement="1" w:cryptProviderType="rsaAES" w:cryptAlgorithmClass="hash" w:cryptAlgorithmType="typeAny" w:cryptAlgorithmSid="14" w:cryptSpinCount="100000" w:hash="aGFzaA==" w:salt="c2FsdA=="/>"#;
        assert!(said.contains(is), "{said}");
    }
    room.sync();
    // Changing it again doesn't go by the rules there were.
    assert!(on_demand::restrict(&mut room.views[1], &json!({ "kind": "forms" })));
    room.sync();
    assert_eq!(room.views[0].restriction(), Some(Restriction::Forms));
    assert!(on_demand::restrict(&mut room.views[0], &json!({})));
    room.sync();
    for v in &mut room.views {
        assert!(v.restriction().is_none() && !settings(v).contains("documentProtection"));
        caret(v, &[1], "end");
        v.insert_text("!");
    }
}

#[test]
fn the_password_is_checked_as_the_file_says() {
    let mut v = open(&para("a"), "forms");
    assert!(v.password_check().is_none() && !v.state().restriction.unwrap().password);
    let el = |xml: &str| {
        office_core::xml::parse_element(&format!(r#"<w:documentProtection xmlns:w="{}" w:edit="forms" {xml}/>"#, ns::W)).unwrap()
    };
    // What Word 2010 wrote, and the way ISO 29500 has it.
    v.take_restriction(Some(el(r#"w:cryptAlgorithmSid="4" w:cryptSpinCount="100000" w:hash="aA==" w:salt="cw==""#)));
    assert_eq!(v.password_check().unwrap(), json!({ "hash": "aA==", "salt": "cw==", "spins": 100000, "algorithm": "SHA-1" }));
    v.take_restriction(Some(el(r#"w:algorithmName="SHA-512" w:spinCount="5" w:hashValue="aA==" w:saltValue="cw==""#)));
    assert_eq!(v.password_check().unwrap(), json!({ "hash": "aA==", "salt": "cw==", "spins": 5, "algorithm": "SHA-512" }));
}
