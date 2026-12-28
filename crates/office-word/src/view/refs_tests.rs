//! Captions, cross-references and bookmarks: what putting one in, changing it and taking it out does to the file.

use office_core::model::Block;
use office_engine::collab;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{self, Path, Pos, Selection};
use serde_json::{json, Value};

use super::resolve::text_with_page_fields;
use super::toc_tests::{begin, caret, code, doc, edited, heading, lines, on_new_page, para, run, saved, update};
use super::*;

fn act(v: &mut WordView, draft: Value) -> bool {
    on_demand::change_references(v, &mut FixedMeasurer::default(), &draft)
}

fn refs(v: &WordView) -> Value {
    serde_json::from_str(&on_demand::references(v).unwrap()).unwrap()
}

/// What each paragraph of some blocks says, tables' too.
fn says_in(blocks: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    fields::each_para(blocks, &mut Vec::new(), &mut |_, p| out.push(text_with_page_fields(p)));
    out
}

fn says(v: &WordView) -> Vec<String> {
    says_in(v.body())
}

/// Saved and opened again.
fn again(v: &mut WordView) -> WordView {
    WordView::open(&v.save().unwrap()).unwrap()
}

const TABLE: &str = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
const EQUATION: &str = r#"<w:p><m:oMathPara xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:oMath><m:r><m:t>x=1</m:t></m:r></m:oMath></m:oMathPara></w:p>"#;

/// A 1 × 1 picture.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\rIDATx\x9cc\xf8\xcf\xc0\xf0\x1f\0\x05\0\x01\xff\x89\x99=\x1d\0\0\0\0IEND\xaeB`\x82";

/// Puts a picture in at the end of a paragraph, and selects it.
fn picture(v: &mut WordView, block: u32) {
    let at = office_engine::text::len(pos::para(v.body(), &Path::top(block)).unwrap());
    v.set_selection(caret(block, at));
    v.insert_image(PNG, "image/png", 40.0, 40.0);
    let end = v.sel.focus.offset;
    v.set_selection(Selection { anchor: Pos::new(Path::top(block), at), focus: Pos::new(Path::top(block), end) });
}

#[test]
fn captions_count_by_label_and_follow_what_moves() {
    let mut v = doc(&[para("Normal", ""), run_para("Between"), TABLE.into(), EQUATION.into(), run_para("End")].concat());
    picture(&mut v, 0);
    assert_eq!(refs(&v)["item"], "picture");
    let before = saved(&mut v);
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "text": "A dog" })));
    assert_eq!(says(&v)[..3], ["\u{fffc}", "Figure 1 A dog", "Between"]);
    // One step, which goes back whole and comes again.
    v.undo();
    assert_eq!(saved(&mut v), before);
    v.redo();
    assert_eq!(says(&v)[1], "Figure 1 A dog");
    let xml = saved(&mut v);
    for part in [
        r#"<w:pStyle w:val="Caption"/>"#,
        r#"<w:instrText xml:space="preserve"> SEQ Figure \* ARABIC </w:instrText>"#,
        // The picture stays with it.
        "<w:keepNext/>",
    ] {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    assert!(word(&v.doc).unwrap().styles.get("Caption").is_some());

    // Above a table, and another figure before the first.
    v.set_selection(Selection::caret(Pos::new(Path(vec![3, 0, 0, 0]), 1)));
    assert_eq!(refs(&v)["item"], "table");
    assert!(act(&mut v, json!({ "do": "caption", "label": "Table", "text": ": Cells", "above": true })));
    assert_eq!(says(&v)[3..5], ["Table 1: Cells", "Cell"]);
    v.set_selection(caret(5, 0));
    v.set_selection(Selection { anchor: Pos::new(Path::top(5), 0), focus: Pos::new(Path::top(5), 3) });
    assert_eq!(refs(&v)["item"], "equation");
    assert!(act(&mut v, json!({ "do": "caption", "label": "Equation" })));
    assert_eq!(says(&v)[6], "Equation 1");
    v.set_selection(caret(0, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "text": "First", "above": true })));
    assert_eq!(says(&v)[0..3], ["Figure 1 First", "\u{fffc}", "Figure 2 A dog"]);

    // Words changed, then another label.
    let mut v = again(&mut v);
    v.set_selection(caret(2, 2));
    assert_eq!(refs(&v)["caption"], json!({ "label": "Figure", "bare": false, "text": "A dog" }));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "text": "Two dogs", "change": true })));
    assert_eq!(says(&v)[2], "Figure 2 Two dogs");
    assert!(act(&mut v, json!({ "do": "caption", "label": "Photo plate", "text": "Two dogs", "change": true })));
    assert_eq!(says(&v)[2], "Photo plate 1 Two dogs");
    assert!(saved(&mut v).contains(r" SEQ Photo_plate \* ARABIC "));
    assert!(refs(&v)["labels"].as_array().unwrap().iter().any(|l| l["label"] == "Photo plate"));
    // Without its label, and taken out.
    assert!(act(&mut v, json!({ "do": "caption", "label": "Photo plate", "bare": true, "text": "Two dogs", "change": true })));
    assert_eq!(says(&v)[2], "1 Two dogs");
    v.set_selection(caret(0, 2));
    assert!(act(&mut v, json!({ "do": "removeCaption" })));
    assert_eq!(says(&v)[0..2], ["\u{fffc}", "1 Two dogs"]);
}

fn run_para(text: &str) -> String {
    para("Normal", &run(text))
}

#[test]
fn a_label_is_numbered_one_way_everywhere() {
    let mut v = doc(&[heading(1, "One"), run_para("a"), run_para("b"), heading(1, "Two"), run_para("c")].concat());
    let list = crate::add_list(&mut v.doc, crate::ListKind::Numbers);
    for block in [0, 3] {
        crate::set_list(&mut v.doc, block, Some((&list, 0)));
    }
    let mut v = again(&mut v);
    for block in [4, 2, 1] {
        v.set_selection(caret(block, 0));
        assert!(act(&mut v, json!({ "do": "caption", "label": "Figure" })));
    }
    let numbers = json!({ "format": "upperLetter", "chapter": 1, "between": "-" });
    v.set_selection(caret(2, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "numbers": numbers, "change": true })));
    let all: Vec<String> = says(&v).into_iter().filter(|s| s.starts_with("Figure")).collect();
    assert_eq!(all, ["Figure 1\u{2011}A", "Figure 1\u{2011}B", "Figure 2\u{2011}A"]);
    let mut v = again(&mut v);
    let label = &refs(&v)["labels"][0];
    assert_eq!((&label["label"], &label["numbers"]), (&json!("Figure"), &numbers));
    let xml = saved(&mut v);
    assert!(
        xml.contains(r" STYLEREF 1 \s ") && xml.contains(r" SEQ Figure \* ALPHABETIC \s 1 ") && xml.contains("<w:noBreakHyphen/>"),
        "{xml}"
    );
    // The next goes along.
    v.set_selection(caret(7, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure" })));
    assert_eq!(says(&v)[8], "Figure 2\u{2011}B");
}

#[test]
fn find_reads_over_a_fields_marks() {
    let mut v = doc(&[run_para("Figure"), run_para("Figure 1 is here")].concat());
    v.set_selection(caret(0, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "text": "One" })));
    for (query, whole, want) in
        [("Figure 1", false, vec![1, 2]), ("1 one", true, vec![1]), ("e 1", false, vec![1, 2]), ("e 1", true, vec![])]
    {
        let found = v.find(query, false, whole);
        assert_eq!(found.iter().map(|(p, ..)| p.0[0]).collect::<Vec<_>>(), want, "{query}");
    }
    // The match has no more of the paragraph than what shows. Replacing it takes the field whole.
    let (path, a, b) = v.find("1 One", true, false).remove(0);
    let p = pos::para(v.body(), &path).unwrap();
    assert_eq!(office_engine::text::flat(p).text[a as usize..b as usize].replace('\u{fffc}', ""), "1 One");
    let all = v.find("Figure 1", false, false);
    v.replace(&all, "Plate 9");
    assert_eq!(says(&v), ["Figure", "Plate 9 One", "Plate 9 is here"]);
    assert!(!saved(&mut v).contains("fldChar"));
}

/// A document with something of each kind to refer to, and an empty paragraph at the end.
fn all_kinds() -> WordView {
    let mut v =
        doc(&[heading(1, "Start"), run_para("Word with a note"), on_new_page(1, "Later"), run_para("Item"), run_para("x"), run_para("")]
            .concat());
    let mut host = FixedMeasurer::default();
    v.set_selection(caret(4, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "text": ": Dog" })));
    v.set_selection(caret(1, 4));
    assert!(v.insert_note(&mut host, crate::NoteKind::Footnote));
    v.insert_text("Said");
    v.exit_header_footer();
    v.set_selection(Selection { anchor: Pos::new(Path::top(4), 0), focus: Pos::new(Path::top(4), 1) });
    assert!(act(&mut v, json!({ "do": "bookmark", "name": "Here" })));
    v.set_selection(caret(3, 0));
    v.list(Some(crate::ListKind::Numbers));
    let last = v.body().len() as u32 - 1;
    v.set_selection(caret(last, 0));
    v.layout(&mut host);
    v
}

#[test]
fn cross_references_say_what_word_has_them_say() {
    let mut v = all_kinds();
    let r = refs(&v);
    let texts = |k: &str| r[k].as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(
        (texts("headings"), texts("numbered"), texts("bookmarks")),
        (vec!["Start".into(), "Later".into()], vec!["Item".into()], vec!["x".into()])
    );
    assert_eq!((r["footnotes"][0]["number"].as_str(), r["footnotes"][0]["text"].as_str()), (Some("1"), Some("Said")));
    let (heading, item, mark, note, figure) = (
        &r["headings"][1]["to"],
        &r["numbered"][0]["to"],
        &r["bookmarks"][0]["to"],
        &r["footnotes"][0]["to"],
        &r["labels"][0]["captions"][0]["to"],
    );
    let last = v.body().len() - 1;
    for (to, part, show, place, want, instr) in [
        (heading, "whole", "text", false, "Later", r"REF _Ref200000001 \h"),
        // (With text, "above" would be all it says once it's updated.)
        (heading, "whole", "text", true, "Later", r"REF _Ref200000001 \h"),
        (heading, "whole", "page", false, "2", r"PAGEREF _Ref200000001 \h"),
        (heading, "whole", "place", false, "above", r"REF _Ref200000001 \p \h"),
        (heading, "whole", "page", true, "above", r"PAGEREF _Ref200000001 \p \h"),
        (&r["headings"][0]["to"], "whole", "page", true, "on page 1", r"PAGEREF _Ref200000001 \p \h"),
        (item, "whole", "relativeNumber", false, "1", r"REF _Ref200000001 \r \h"),
        (item, "whole", "fullNumber", true, "1 above", r"REF _Ref200000001 \w \p \h"),
        (mark, "whole", "text", false, "x", r"REF Here \h"),
        (note, "whole", "note", false, "1", r"NOTEREF _Ref200000001 \h"),
        // (Word's note references say a number or the place, not both.)
        (note, "whole", "note", true, "1", r"NOTEREF _Ref200000001 \h"),
        (note, "whole", "raisedNote", false, "1", r"NOTEREF _Ref200000001 \f \h"),
        (figure, "whole", "text", false, "Figure 1: Dog", r"REF _Ref200000001 \h"),
        (figure, "label", "text", false, "Figure 1", r"REF _Ref200000001 \h"),
        (figure, "text", "text", false, "Dog", r"REF _Ref200000001 \h"),
    ] {
        let before = saved(&mut v);
        assert!(
            act(&mut v, json!({ "do": "reference", "to": to, "part": part, "show": show, "place": place, "link": true })),
            "{to} {show}"
        );
        assert_eq!(says(&v)[last], want, "{instr}");
        let xml = saved(&mut v);
        assert!(xml.contains(&format!("> {instr} </w:instrText>")), "{instr}: {xml}");
        // It's found again, by the bookmark it has.
        let mut opened = again(&mut v);
        opened.set_selection(caret(last as u32, 3));
        let now = refs(&opened)["reference"].clone();
        assert_eq!((&now["to"], now["part"].as_str(), now["show"].as_str()), (to, Some(part), Some(show)));
        assert_eq!(update(&mut opened), FieldsUpdated { found: 1, ..Default::default() }, "it's up to date: {want}");
        v.undo();
        assert_eq!(saved(&mut v), before);
    }
}

#[test]
fn references_share_a_bookmark_and_change_in_place() {
    let mut v = all_kinds();
    let to = refs(&v)["headings"][0]["to"].clone();
    v.insert_text("See ");
    assert!(act(&mut v, json!({ "do": "reference", "to": to, "show": "text", "link": true })));
    v.insert_text(" and ");
    assert!(act(&mut v, json!({ "do": "reference", "to": to, "show": "page", "link": true })));
    v.insert_text(".");
    let last = v.body().len() - 1;
    assert_eq!(says(&v)[last], "See Start and 1.");
    assert_eq!(saved(&mut v).matches("w:name=\"_Ref").count(), 1);
    // The second shows something else, then goes.
    let end = v.sel.focus.offset;
    v.set_selection(caret(last as u32, end - 2));
    assert!(act(&mut v, json!({ "do": "reference", "to": to, "show": "place", "change": true })));
    assert_eq!(says(&v)[last], "See Start and above.");
    // It can't show a number the heading hasn't got, and stays.
    let before = saved(&mut v);
    assert!(!act(&mut v, json!({ "do": "reference", "to": to, "show": "number", "change": true })));
    assert_eq!(saved(&mut v), before);
    assert!(act(&mut v, json!({ "do": "removeReference" })));
    assert_eq!(says(&v)[last], "See Start and .");
    assert_eq!(saved(&mut v).matches("PAGEREF").count(), 0);
    // The heading says something else, and is gone.
    // (After its bookmark's start, and before its end.)
    v.set_selection(caret(0, 8));
    v.insert_text("s");
    update(&mut v);
    assert_eq!(says(&v)[last], "See Starts and .");
    v.delete_blocks(&[], 0, 0).unwrap();
    assert_eq!(update(&mut v).missing, 1);
}

#[test]
fn a_field_goes_whole_when_all_it_says_does() {
    let field = format!("{}{}{}", begin(r"REF x \h"), run("12"), code("end"));
    let v = || doc(&para("Normal", &format!("{}{field}{}", run("ab"), run("cd"))));
    let len = |v: &WordView| office_engine::text::len(pos::para(v.body(), &Path::top(0)).unwrap());
    let left = |v: &mut WordView| saved(v).matches("fldChar ").count();
    // Backspace from after it, and Delete from before it: a letter at a time, then all of it.
    let mut a = v();
    let end = len(&a) - 2;
    a.set_selection(caret(0, end));
    a.backspace(false);
    assert_eq!((says(&a)[0].as_str(), left(&mut a)), ("ab1cd", 3));
    a.backspace(false);
    assert_eq!((says(&a)[0].as_str(), left(&mut a)), ("abcd", 0));
    let mut b = v();
    b.set_selection(caret(0, 2));
    b.delete_forward(false);
    b.delete_forward(false);
    assert_eq!((says(&b)[0].as_str(), left(&mut b)), ("abcd", 0));
    b.delete_forward(false);
    assert_eq!(says(&b)[0], "abd");
    // A selection that cuts into it from outside takes all of it, and one right beside it none.
    for (from, to, want, marks) in
        [(1, end - 4, "acd", 0), (end - 4, end + 1, "abd", 0), (end - 3, end + 1, "ab12d", 3), (1, 5, "a12cd", 3)]
    {
        let mut v = v();
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), from), focus: Pos::new(Path::top(0), to) });
        v.backspace(false);
        assert_eq!((says(&v)[0].as_str(), left(&mut v)), (want, marks), "{from}..{to}");
    }
}

#[test]
fn captions_and_references_are_tracked() {
    let mut v = doc(&[run_para("a"), heading(1, "Head"), run_para("b")].concat());
    v.set_author("Ann");
    v.set_tracking(true);
    let before = saved(&mut v);
    v.set_selection(caret(0, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "text": "One" })));
    assert_eq!(says(&v)[1], "Figure 1 One");
    let to = refs(&v)["labels"][0]["captions"][0]["to"].clone();
    v.set_selection(caret(3, 1));
    assert!(act(&mut v, json!({ "do": "reference", "to": to, "part": "label", "show": "text" })));
    assert_eq!(says(&v)[3], "bFigure 1");
    // One put in before it counts, and the tracked ones follow.
    v.set_selection(caret(0, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "above": true })));
    assert_eq!((says(&v)[0].as_str(), says(&v)[2].as_str()), ("Figure 1", "Figure 2 One"));
    assert_eq!(update(&mut v).updated, 1);
    assert_eq!(says(&v)[4], "bFigure 2");
    let mut kept = again(&mut v);
    kept.resolve_revisions(true);
    assert_eq!(says(&kept), ["Figure 1", "a", "Figure 2 One", "Head", "bFigure 2"]);
    assert_eq!(kept.revisions().len(), 0);
    v.resolve_revisions(false);
    assert_eq!(says(&v), ["a", "Head", "b"]);
    // Only the bookmark is more than there was.
    assert!(!saved(&mut v).contains("fldChar") && !before.contains("fldChar"));
}

#[test]
fn captions_in_text_boxes_count_and_can_be_referred_to() {
    let caption =
        para("Caption", &format!("{}{}{}{}", run("Figure "), begin(r"SEQ Figure \* ARABIC"), run("1"), code("end")).replace("</w:p>", ""));
    let content = format!("<w:txbxContent>{caption}</w:txbxContent>");
    let shape = format!(
        concat!(
            r#"<w:r><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" Requires="wps"><w:drawing>"#,
            r#"<wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1900000" cy="500000"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="7" name="Box"/>"#,
            r#"<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1900000" cy="500000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx>{0}</wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice>"#,
            r#"<mc:Fallback><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" style="position:absolute;width:150pt;height:40pt"><v:textbox>{0}</v:textbox></v:rect></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#
        ),
        content
    );
    let mut v = doc(&[para("Normal", &(shape + &run("Beside"))), run_para("After"), run_para("")].concat());
    v.set_selection(caret(1, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure" })));
    assert_eq!(says(&v)[2], "Figure 2", "the one in the box comes first");
    let all = refs(&v)["labels"][0]["captions"].clone();
    assert_eq!((all[0]["text"].as_str(), all[1]["text"].as_str()), (Some("Figure 1"), Some("Figure 2")));
    v.set_selection(caret(3, 0));
    assert!(act(&mut v, json!({ "do": "reference", "to": all[0]["to"], "part": "label", "show": "text", "link": true })));
    assert_eq!(says(&v)[3], "Figure 1");
    // One before both: the box's number changes in both versions of its markup, and the reference with it.
    v.set_selection(caret(0, 0));
    assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "above": true })));
    assert_eq!(update(&mut v).updated, 1);
    let mut v = again(&mut v);
    assert_eq!((says(&v)[0].as_str(), says(&v)[4].as_str()), ("Figure 1", "Figure 2"));
    let xml = saved(&mut v);
    let boxes: Vec<&str> = xml.split("<w:txbxContent>").skip(1).map(|s| s.split("</w:txbxContent>").next().unwrap()).collect();
    assert_eq!(boxes.len(), 2);
    assert!(boxes.iter().all(|b| b.contains("<w:t>2</w:t>") && b.contains("_Ref2000")), "{boxes:?}");
    // A second bookmark in it can be gone to, moved out and taken out.
    let place = v.boxes_of(StoryId::Body, &Path::top(1), pos::para(v.body(), &Path::top(1)).unwrap(), "p").remove(0).0;
    v.story = v.box_story(&place).unwrap();
    v.set_selection(caret(0, 0));
    assert!(act(&mut v, json!({ "do": "bookmark", "name": "Boxed" })));
    v.leave_box(false);
    v.set_selection(caret(3, 0));
    assert!(v.go_to_mark("Boxed") && v.sel.focus.path == Path::top(1));
    v.set_selection(caret(3, 0));
    assert!(act(&mut v, json!({ "do": "bookmark", "name": "Boxed" })));
    let xml = saved(&mut v);
    assert_eq!(xml.matches(r#"w:name="Boxed""#).count(), 1, "{xml}");
    assert!(act(&mut v, json!({ "do": "removeBookmark", "name": "Boxed" })) && !saved(&mut v).contains("Boxed"));
}

#[test]
fn fields_word_wrote_inside_others_are_updated_too() {
    let field = |instr: &str, says: &str| format!("{}{}{}", begin(instr), run(says), code("end"));
    let within = |tag: &str, attrs: &str, x: &str| format!("<w:{tag} {attrs}>{x}</w:{tag}>");
    let who = r#"w:id="90" w:author="Bo" w:date="2026-01-01T00:00:00Z""#;
    let mark = |x: &str| format!(r#"<w:bookmarkStart w:id="1" w:name="_Ref1"/>{x}<w:bookmarkEnd w:id="1"/>"#);
    let body = [
        para("Caption", &within("ins", who, &(run("Figure ") + &field(r"SEQ Figure \* ARABIC", "7") + &run(" New")))),
        para("Caption", &(mark(&(run("Figure ") + &field(r"SEQ Figure \* ARABIC", "7"))) + &run(" Old"))),
        para(
            "Normal",
            &within("ins", who, &(run("See ") + &field(r"REF _ref1 \h", "Figure 9") + &run(", twice: ") + &field("REF _Ref1", "x"))),
        ),
        para("Normal", &within("hyperlink", r#"w:anchor="_Ref1""#, &field(r"REF _Ref1 \* Upper", "y"))),
    ];
    let mut v = doc(&body.concat());
    let done = update(&mut v);
    assert_eq!((done.captions, done.updated, done.skipped), (2, 3, 0));
    assert_eq!(says(&v), ["Figure 1 New", "Figure 2 Old", "See Figure 2, twice: Figure 2", "FIGURE 2"]);
    assert_eq!(v.revisions().len(), 2, "they stay Bo's");
    assert_eq!(update(&mut again(&mut v)), FieldsUpdated { found: 3, ..Default::default() });
}

#[test]
fn a_bookmark_on_a_whole_paragraph_ends_in_the_next() {
    let start = r#"<w:bookmarkStart w:id="1" w:name="All"/>"#;
    let field = |instr: &str| format!("{}{}{}", begin(instr), run("x"), code("end"));
    for (next, want) in
        [(r#"<w:bookmarkEnd w:id="1"/>"#.to_string() + &run("Next"), "One"), (run("Next") + r#"<w:bookmarkEnd w:id="1"/>"#, "x")]
    {
        let mut v =
            doc(&[para("Normal", &(start.to_string() + &run("One"))), para("Normal", &next), para("Normal", &field("REF All"))].concat());
        update(&mut v);
        assert_eq!(says(&v)[2], want);
    }
}

/// How Word 365 writes these, from files it updated: docx4j's clause-numbers probes.
#[test]
fn clause_numbers_are_put_together_as_word_does() {
    let levels = |texts: &[(&str, &str)]| {
        let one = |(i, (format, text)): (usize, &(&str, &str))| {
            format!(r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/></w:lvl>"#)
        };
        texts.iter().enumerate().map(one).collect::<String>()
    };
    let legal = levels(&[("decimal", "%1."), ("decimalZero", "%1.%2"), ("lowerLetter", "(%3)"), ("lowerRoman", "(%4)")]);
    let outline = levels(&[("decimal", "%1."), ("lowerLetter", "%2."), ("lowerRoman", "%3.")]);
    let words = levels(&[("decimal", "Step %1:"), ("lowerLetter", "%2.")]);
    let deleted = r#"<w:rPr><w:del w:id="7" w:author="Bo"/></w:rPr>"#;
    // The levels of a list's paragraphs, whether each is deleted, and what references after it say of one of them:
    // relative to the last in the list, and in full.
    for (list, items, nth, relative, full) in [
        // Each level counts, though nothing is at 1.01, and the reference leaves that out.
        (&legal, &[(0, false), (2, false), (3, false), (1, false), (3, false)][..], 1, "(a)", "1(a)"),
        (&legal, &[(0, false), (2, false), (3, false), (1, false), (3, false)], 2, "(a)(i)", "1(a)(i)"),
        (&legal, &[(0, false), (2, false), (3, false), (1, false), (3, false)], 3, "1.02", "1.02"),
        (&legal, &[(0, false), (2, false), (3, false), (1, false), (3, false)], 4, "(i)", "1.02(i)"),
        // The stop between two letters or digits stays.
        (&outline, &[(0, false), (1, false), (0, false), (1, false)], 1, "1.a", "1.a"),
        (&outline, &[(0, false), (1, false), (0, false), (1, false)], 3, "a", "2.a"),
        (&words, &[(0, false), (1, false)], 0, "Step 1:", "Step 1:"),
        (&words, &[(0, false), (1, false)], 1, "a", "Step 1:a"),
        // One that's deleted isn't counted, and what's left of it is the next one's.
        (&legal, &[(0, false), (0, true), (2, false), (0, false)], 1, "1(a)", "1(a)"),
        (&legal, &[(0, false), (0, true), (2, false), (0, false)], 3, "2", "2"),
    ] {
        let mut v = doc(&run_para("x"));
        let num = crate::add_list(&mut v.doc, crate::ListKind::Numbers);
        let mut body = String::new();
        for (i, (level, gone)) in items.iter().enumerate() {
            let mark = if i == nth { r#"<w:bookmarkStart w:id="1" w:name="It"/><w:bookmarkEnd w:id="1"/>"# } else { "" };
            let ppr =
                format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr>{}"#, if *gone { deleted } else { "" });
            body += &format!("<w:p><w:pPr>{ppr}</w:pPr>{mark}{}</w:p>", run("item"));
        }
        for instr in [r"REF It \r", r"REF It \w"] {
            body += &para("Normal", &format!("{}{}{}", begin(instr), run("?"), code("end")));
        }
        crate::set_list(&mut v.doc, 0, Some((&num, 0)));
        let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let part = |pkg: &office_core::opc::Package, name: &str| String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
        let numbering = part(&pkg, "word/numbering.xml");
        let (a, b) = (numbering.find("<w:lvl ").unwrap(), numbering.find("</w:abstractNum>").unwrap());
        pkg.replace("word/numbering.xml", format!("{}{list}{}", &numbering[..a], &numbering[b..]).into_bytes()).unwrap();
        let xml = part(&pkg, "word/document.xml");
        let (a, b) = (xml.find("<w:p ").unwrap(), xml.rfind("</w:p>").unwrap() + 6);
        pkg.replace("word/document.xml", format!("{}{body}{}", &xml[..a], &xml[b..]).into_bytes()).unwrap();
        let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
        update(&mut v);
        assert_eq!(says(&v)[items.len()..], [relative, full], "{items:?} {nth}");
    }
}

#[test]
fn page_numbers_come_with_their_chapters() {
    let mark = r#"<w:bookmarkStart w:id="1" w:name="There"/><w:bookmarkEnd w:id="1"/>"#;
    let field = format!("{}{}{}", begin("PAGEREF There"), run("9"), code("end"));
    let mut v = doc(&[heading(1, "One"), on_new_page(1, "Two"), para("Normal", mark), para("Normal", &field)].concat());
    let list = crate::add_list(&mut v.doc, crate::ListKind::Numbers);
    for block in [0, 1] {
        crate::set_list(&mut v.doc, block, Some((&list, 0)));
    }
    let mut v = edited(&mut v, |xml| xml.replacen("<w:pgSz ", r#"<w:pgNumType w:chapStyle="1" w:chapSep="period"/><w:pgSz "#, 1));
    assert_eq!(update(&mut v).updated, 1);
    assert_eq!(says(&v)[3], "2.2");
}

#[test]
fn a_table_of_figures_lists_captions_as_asked() {
    let mut v = doc(&[run_para("Top"), run_para("a"), on_new_page(2, "b")].concat());
    for (block, text) in [(2, ": Cat"), (1, ": Dog")] {
        v.set_selection(caret(block, 0));
        assert!(act(&mut v, json!({ "do": "caption", "label": "Figure", "text": text })));
    }
    v.set_selection(caret(0, 0));
    let before = saved(&mut v);
    assert!(act(&mut v, json!({ "do": "figures", "label": "Figure" })));
    assert_eq!(lines(&v, 0), ["Figure 1: Dog\t1", "Figure 2: Cat\t2", ""]);
    assert!(saved(&mut v).contains(r#" TOC \h \z \c "Figure" "#));
    // Changed from inside, and taken out again.
    v.set_selection(caret(0, 0));
    assert_eq!(refs(&v)["figures"]["look"], json!({ "bare": false, "links": true, "pages": true, "right": true }));
    assert!(act(&mut v, json!({ "do": "figures", "label": "Figure", "bare": true, "right": false, "change": true })));
    assert_eq!(lines(&v, 0), ["Dog 1", "Cat 2", ""]);
    assert!(act(&mut v, json!({ "do": "figures", "label": "Figure", "pages": false, "change": true })));
    assert_eq!(lines(&v, 0), ["Figure 1: Dog", "Figure 2: Cat", ""]);
    while v.undo() && lines(&v, 0).len() > 1 {}
    assert_eq!(saved(&mut v), before);
}

#[test]
fn tables_of_contents_take_marked_entries_cells_and_prefixes() {
    let tc = |x: &str| format!("{}<w:r><w:instrText> TC {x} </w:instrText></w:r>{}", code("begin"), code("end"));
    let toc = |instr: &str| format!("<w:p>{}</w:p><w:p>{}</w:p>", begin(instr), code("end"));
    let text = [
        heading(1, "One"),
        para("Normal", &(tc(r#""Marked" \l 2"#) + &run("Text") + &tc(r#""Picture" \f i"#) + &tc(r#""Bare" \n"#))),
        on_new_page(1, "Two"),
    ]
    .concat();
    for (instr, want) in [
        (r"TOC \f \h", vec!["Marked\t1", "Bare", ""]),
        (r"TOC \f i", vec!["Picture\t1", ""]),
        (r#"TOC \o "1-1" \f \l "2-3""#, vec!["One\t1", "Marked\t1", "Two\t2", ""]),
    ] {
        let mut v = doc(&(toc(instr) + &text));
        assert_eq!((update(&mut v).tables, lines(&v, 0)), (1, want.iter().map(|s| s.to_string()).collect()), "{instr}");
        let (all, marks) = (saved(&mut v), saved(&mut v).matches("bookmarkStart").count());
        update(&mut v);
        assert_eq!((saved(&mut v) == all, saved(&mut v).matches("bookmarkStart").count()), (true, marks), "{instr}");
    }
    // In a table's cell, as wide as the cell.
    let cell = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
        toc(r#"TOC \o "1-1" \h"#)
    );
    let mut v = doc(&(cell + &text));
    let done = update(&mut v);
    assert_eq!((done.tables, done.tables_skipped, lines(&v, 0)), (1, 0, vec!["One\t1".to_string(), "Two\t2".into(), String::new()]));
    assert!(saved(&mut v).contains(r#"w:pos="2774""#), "{}", saved(&mut v));
    assert!(v.remove_table(&mut FixedMeasurer::default(), 0));
    assert_eq!(says(&v)[0], "");
    // The number of a sequence before the page's.
    let seq = |n: u32| format!("{}{}{}", begin(r"SEQ Chapter \* ARABIC"), run(&n.to_string()), code("end"));
    let body =
        [toc(r#"TOC \o "1-1" \s Chapter \d ".""#), para("Heading1", &(seq(1) + &run(" One"))), para("Heading1", &(seq(2) + &run(" Two")))];
    let mut v = doc(&body.concat());
    update(&mut v);
    assert_eq!(lines(&v, 0), ["1 One\t1.1", "2 Two\t2.1", ""]);
}

#[test]
fn bookmarks_go_on_text_move_and_go() {
    let mut v = doc(&[run_para("First words"), run_para("Second")].concat());
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 6), focus: Pos::new(Path::top(1), 3) });
    assert!(act(&mut v, json!({ "do": "bookmark", "name": "Spot_1" })));
    for bad in ["", "1st", "two words", "_Ref1", &"x".repeat(41)] {
        assert!(!act(&mut v, json!({ "do": "bookmark", "name": bad })), "{bad}");
    }
    let mut v = again(&mut v);
    v.set_selection(caret(1, 0));
    assert!(v.go_to_mark("spot_1"));
    assert_eq!(v.sel, caret(0, 6));
    // Somewhere else: the name is only there.
    v.set_selection(Selection { anchor: Pos::new(Path::top(1), 0), focus: Pos::new(Path::top(1), 6) });
    assert!(act(&mut v, json!({ "do": "bookmark", "name": "Spot_1" })));
    assert_eq!(refs(&v)["bookmarks"], json!([{ "to": { "mark": "Spot_1" }, "text": "Sec" }]));
    assert!(act(&mut v, json!({ "do": "removeBookmark", "name": "Spot_1" })));
    assert!(!saved(&mut v).contains("bookmark") && says(&v) == ["First words", "Second"]);
}

#[test]
fn a_caption_with_its_chapter_in_one_tracked_change_can_be_read() {
    let field = |instr: &str| [begin(instr), run("1"), code("end")].concat();
    let both = field(r" STYLEREF 1 \s ") + &run("-") + &field(r" SEQ Figure \* ARABIC \s 1 ");
    let mut v = doc(&(heading(1, "One") + &para("Caption", &format!(r#"<w:ins w:id="1" w:author="Bo">{}{both}</w:ins>"#, run("Figure ")))));
    v.set_selection(caret(1, 0));
    let there = refs(&v);
    assert_eq!((&there["labels"][0]["numbers"]["chapter"], &there["caption"]), (&json!(1), &Value::Null));
    update(&mut v);
    assert_eq!(says(&v)[1], "Figure 1-1");
}

#[test]
fn two_people_put_references_in_at_once() {
    let bytes = all_kinds().save().unwrap();
    let mut room = collab::TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    let to = refs(&room.views[0])["headings"][0]["to"].clone();
    let other = refs(&room.views[0])["headings"][1]["to"].clone();
    let last = room.views[0].body().len() as u32 - 1;
    room.views[0].set_selection(caret(last, 0));
    assert!(act(&mut room.views[0], json!({ "do": "reference", "to": to, "show": "text", "link": true })));
    room.views[1].set_selection(caret(1, 0));
    assert!(act(&mut room.views[1], json!({ "do": "reference", "to": other, "show": "text", "link": true })));
    assert!(act(&mut room.views[1], json!({ "do": "caption", "label": "Figure" })));
    room.sync();
    let all = says(&room.views[0]);
    assert_eq!(all, says(&room.views[1]));
    assert!(all.last().unwrap() == "Start" && all[1].starts_with("Later"), "{all:?}");
    let xml = saved(&mut room.views[0]);
    let names: Vec<&str> = xml.split("w:name=\"_Ref").skip(1).map(|s| s.split('"').next().unwrap()).collect();
    assert!(names.len() == 2 && names[0] != names[1], "{names:?}");
    // Each takes back only their own.
    room.views[1].undo();
    room.views[1].undo();
    room.sync();
    for v in &mut room.views {
        assert!(says(v).last().unwrap() == "Start" && says(v)[1].starts_with("Word"));
    }
}

/// One change to a document's references, or its text, picked by `next`.
fn any_act(v: &mut WordView, next: &mut dyn FnMut(u32) -> u32) -> String {
    if v.story() != StoryId::Body {
        v.exit_header_footer();
    }
    let n = v.body().len() as u32;
    let block = next(n);
    let len = pos::para(v.body(), &Path::top(block)).map_or(0, office_engine::text::len);
    v.set_selection(caret(block, next(len + 1)));
    let what = next(19);
    match what {
        0 | 1 => v.insert_text(["a", " b", "c "][next(3) as usize]),
        2 => v.enter(),
        3 => v.backspace(false),
        4 => _ = v.undo(),
        5 => _ = update(v),
        6 => _ = act(v, json!({ "do": "caption", "label": (["Figure", "Table"][next(2) as usize]), "text": "x", "above": next(2) == 0 })),
        7 => _ = act(v, json!({ "do": "removeCaption" })),
        11 => _ = act(v, json!({ "do": "indexEntry", "levels": [(["o", "one"][next(2) as usize])], "all": next(2) == 0 })),
        12 => {
            let there = refs(v)["entries"][0]["levels"].clone();
            if there.is_array() {
                act(v, json!({ "do": "indexEntry", "levels": ["two", "three"], "change": { "nth": 0, "levels": there } }));
            }
        }
        13 => _ = act(v, json!({ "do": "index", "columns": 1 + next(2), "change": refs(v)["index"].is_object() })),
        14 => _ = act(v, json!({ "do": "removeIndex" })),
        15 => {
            let source = json!({ "kind": "Book", "fields": { "Title": (["One", "Two"][next(2) as usize]), "Year": "2001" } });
            act(v, json!({ "do": "cite", "cited": [{}], "source": source }));
        }
        16 => {
            let sources = refs(v)["cites"]["sources"].as_array().unwrap().clone();
            if !sources.is_empty() {
                let mut source = sources[next(sources.len() as u32) as usize].clone();
                source["fields"][["Year", "City"][next(2) as usize]] = ["", "1999", "Rome"][next(3) as usize].into();
                let tag = source["tag"].clone();
                act(v, json!({ "do": "source", "source": source, "change": tag }));
            }
        }
        17 => _ = act(v, json!({ "do": "citeStyle", "name": (["APA", "IEEE"][next(2) as usize]) })),
        18 => _ = act(v, json!({ "do": "bibliography" })),
        8 => _ = act(v, json!({ "do": "bookmark", "name": (["One", "Two"][next(2) as usize]) })),
        _ => {
            let there = refs(v);
            let kind = ["headings", "numbered", "bookmarks"][next(3) as usize];
            let mut all = there[kind].as_array().unwrap().clone();
            all.extend(there["labels"].as_array().unwrap().iter().flat_map(|l| l["captions"].as_array().unwrap().clone()));
            if !all.is_empty() {
                let to = &all[next(all.len() as u32) as usize]["to"];
                act(
                    v,
                    json!({ "do": "reference", "to": to, "part": "label", "show": (["text", "place"][next(2) as usize]), "link": true }),
                );
            }
        }
    }
    format!("{what} at {block}: {:?}", says(v))
}

fn some_text() -> Vec<u8> {
    doc(&[heading(1, "Start"), run_para("one"), heading(2, "Middle"), run_para("two"), run_para("three")].concat()).save().unwrap()
}

#[test]
fn people_changing_references_at_once_end_up_with_the_same() {
    let b = some_text();
    office_engine::testing::each_case(collab::TestNet::rounds(150), |round| {
        let mut next = layout_tests::random(u64::from(round) + 1);
        let mut room = collab::TestRoom::from_views((0..3).map(|_| WordView::open(&b).unwrap()).collect());
        for (v, name) in room.views.iter_mut().zip(["Ada", "Bo", "Cy"]) {
            v.set_author(name);
            v.set_tracking(round % 3 == 0);
        }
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
        let first = saved(&mut room.views[0]);
        for v in &mut room.views[1..] {
            assert!(saved(v) == first, "round {round}");
        }
        WordView::open(&room.views[0].save().unwrap()).unwrap();
    });
}

#[test]
fn a_crash_loses_no_references() {
    let b = some_text();
    office_engine::testing::each_case(0..120u32, |round| {
        let mut next = layout_tests::random(u64::from(round) + 7);
        let (mut v, mut kept) = (WordView::open(&b).unwrap(), WordView::open(&b).unwrap());
        v.recovery_start();
        v.set_tracking(round % 3 == 0);
        kept.set_tracking(round % 3 == 0);
        let mut did = Vec::new();
        for _ in 0..8 {
            did.push(any_act(&mut v, &mut |n| next(n.max(1))));
            match v.recovery_take() {
                collab::JournalTake::Delta(op) => assert!(kept.recovery_apply(&op), "round {round}: {did:#?}"),
                collab::JournalTake::Invalidated => panic!("round {round}: it fits what came before: {did:#?}"),
                _ => {}
            }
        }
        let document = |v: &mut WordView| office_core::xml::parse(saved(v).as_bytes()).unwrap().root;
        cells_tests::same(&document(&mut kept), &document(&mut v), &format!("round {round}: {did:#?}"));
    });
}
