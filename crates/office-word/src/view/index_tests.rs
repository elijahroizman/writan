//! Indexes and what's marked for them: what Word makes of the same entries, and putting them in, changing them and
//! taking them out.

use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};
use serde_json::{json, Value};

use super::toc_tests::{begin, caret, code, doc, para, run, saved, update};
use super::*;

fn act(v: &mut WordView, draft: Value) -> bool {
    on_demand::change_references(v, &mut FixedMeasurer::default(), &draft)
}

fn refs(v: &WordView) -> Value {
    serde_json::from_str(&on_demand::references(v).unwrap()).unwrap()
}

fn entry(instr: &str) -> String {
    format!(r#"{}<w:r><w:instrText xml:space="preserve"> XE {instr} </w:instrText></w:r>{}"#, code("begin"), code("end"))
}

fn on_new_page(content: &str) -> String {
    format!("<w:p><w:pPr><w:pageBreakBefore/></w:pPr>{content}</w:p>")
}

/// What each paragraph of the body says.
fn lines(v: &WordView) -> Vec<String> {
    let mut out = Vec::new();
    fields::each_para(v.body(), &mut Vec::new(), &mut |_, p| out.push(text::flat(p).text.replace(text::OBJECT, "")));
    out
}

/// What the index a field with these switches makes says, with the entries of docx4j's test file for them.
fn index_of(switches: &str) -> Vec<String> {
    let first = [
        "\"Apple\"",
        "\"Banana:Yellow\"",
        "\"cherry\"",
        "\"Dog\" \\t \"See Cat\"",
        "\"Egg\" \\b",
        "\"10 items\"",
        "\"2 items\"",
        "\"éclair\"",
        "\"Apple\"",
    ];
    let second = [
        "\"Apple\"",
        "\"Banana:Green\"",
        "\"Grape\" \\r Grapes",
        "\"apple\"",
        "\"Banana\"",
        "\"Kiwi\" \\f \"b\"",
        "\"Melon:Water:Honeydew\"",
    ];
    let third = ["\"Apple\"", "\"Orange\" \\t \"See also Apple\"", "\"Dog\""];
    let of = |all: &[&str]| all.iter().map(|e| entry(e)).collect::<String>();
    let mark = |kind: &str, name: &str| format!(r#"<w:bookmark{kind} w:id="7"{name}/>"#);
    let body = [
        para("Normal", &format!("{}{}", run("One"), of(&first))),
        on_new_page(&format!("{}{}{}", mark("Start", r#" w:name="Grapes""#), run("Two"), of(&second))),
        on_new_page(&format!("{}{}{}", run("Three"), of(&third), mark("End", ""))),
        para("Normal", &format!("{}{}{}{}", run("Index: "), begin(&format!("INDEX {switches}")), run("old"), code("end"))),
    ];
    let mut v = doc(&body.concat());
    update(&mut v);
    lines(&v)[4..].to_vec()
}

#[test]
fn an_index_reads_as_word_makes_it() {
    let plain = [
        "10 items, 1",
        "2 items, 1",
        "apple, 2",
        "Apple, 1, 2, 3",
        "Banana, 2",
        "Green, 2",
        "Yellow, 1",
        "cherry, 1",
        "Dog, 3, See Cat",
        "éclair, 1",
        "Egg, 1",
        "Grape, 2–3",
        "Melon",
        "Water",
        "Honeydew, 2",
        "Orange. See also Apple",
    ];
    assert_eq!(index_of(""), plain);
    assert_eq!(
        index_of(r#"\e ": " \h "A" \l "; " \g " to ""#),
        [
            "1",
            "10 items: 1",
            "2",
            "2 items: 1",
            "A",
            "apple: 2",
            "Apple: 1; 2; 3",
            "B",
            "Banana: 2",
            "Green: 2",
            "Yellow: 1",
            "C",
            "cherry: 1",
            "D",
            "Dog: 3; See Cat",
            "E",
            "éclair: 1",
            "Egg: 1",
            "G",
            "Grape: 2 to 3",
            "M",
            "Melon",
            "Water",
            "Honeydew: 2",
            "O",
            "Orange: See also Apple",
        ]
    );
    assert_eq!(index_of(r#"\f "b""#), ["Kiwi, 2"]);
    assert_eq!(index_of(r#"\p "a-c""#), ["apple, 2", "Apple, 1, 2, 3", "Banana, 2", "Green, 2", "Yellow, 1", "cherry, 1"]);
    let run_in = index_of(r"\r");
    assert_eq!(run_in[4..6], ["Banana, 2; Green, 2; Yellow, 1", "cherry, 1"]);
    assert_eq!(run_in[10], "Melon: Water; Honeydew, 2");
    // Only what's in a bookmark, and a type nothing has.
    assert_eq!(index_of(r"\b Grapes")[..3], ["apple, 2", "Apple, 2, 3", "Banana, 2"]);
    assert_eq!(index_of(r#"\f "none""#), ["No index entries found."]);
}

#[test]
fn entries_are_marked_changed_and_taken_out() {
    let mut v =
        doc(&[para("Normal", &run("A cat and a Cat, a cat.")), para("Normal", &run("Concatenate the cat")), para("Normal", &run("End"))]
            .concat());
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 2), focus: Pos::new(Path::top(0), 5) });
    assert_eq!(refs(&v)["selected"], "cat");
    let before = saved(&mut v);
    assert!(act(&mut v, json!({ "do": "indexEntry", "levels": ["Animals: small", "a \"cat\""], "bold": true })));
    let xml = saved(&mut v);
    assert!(xml.contains(r#"<w:instrText xml:space="preserve"> XE "Animals\: small:a \"cat\"" \b </w:instrText>"#), "{xml}");
    let said = json!([{ "levels": ["Animals: small", "a \"cat\""], "see": null, "range": null, "bold": true, "italic": false }]);
    assert_eq!((&refs(&v)["entries"], &refs(&v)["entry"]), (&said, &json!(0)));
    v.undo();
    assert_eq!(saved(&mut v), before);

    // The first in every paragraph, in the same case, and only whole words. Not twice.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 2), focus: Pos::new(Path::top(0), 5) });
    let all = json!({ "do": "indexEntry", "levels": ["cat"], "all": true });
    assert!(act(&mut v, all.clone()));
    assert_eq!(refs(&v)["entries"].as_array().unwrap().len(), 2);
    assert_eq!(refs(&v)["selected"], "cat");
    assert!(!act(&mut v, all));
    assert!(text::flat(pos::para(v.body(), &Path::top(1)).unwrap()).text.starts_with("Concatenate the cat\u{fffc}"));

    // Changed where it is, with Word's italics for "See", and taken out.
    let at = json!({ "nth": 1, "levels": ["cat"] });
    assert!(act(&mut v, json!({ "do": "indexEntry", "levels": ["cat"], "see": "See also Dog", "change": at })));
    let xml = saved(&mut v);
    assert!(xml.contains(r#"<w:rPr><w:i/><w:iCs/></w:rPr><w:instrText xml:space="preserve">See also</w:instrText>"#), "{xml}");
    assert_eq!(refs(&v)["entries"][1]["see"], "See also Dog");
    assert!(act(&mut v, json!({ "do": "removeIndexEntry", "entry": at })));
    assert!(act(&mut v, json!({ "do": "removeIndexEntry", "entry": { "nth": 0, "levels": ["cat"] } })));
    assert_eq!(saved(&mut v), before);
    assert!(!act(&mut v, json!({ "do": "removeIndexEntry", "entry": at })));
}

#[test]
fn what_an_entry_has_that_the_app_doesnt_show_stays() {
    let mut v = doc(&para("Normal", &format!("{}{}", run("x"), entry(r#""1984;nineteen:part" \f "b" \y "sound""#))));
    let change = json!({ "do": "indexEntry", "levels": ["1984", "end"], "change": { "nth": 0, "levels": ["1984", "part"] } });
    assert!(act(&mut v, change));
    assert!(saved(&mut v).contains(r#" XE "1984;nineteen:end" \f "b" \y "sound" </w:instrText>"#));
}

#[test]
fn an_index_has_columns_of_its_own() {
    let words = ["pear", "Apple", "plum"].map(|w| para("Normal", &format!("{}{}", run(w), entry(&format!("\"{w}\"")))));
    let mut v = doc(&words.concat());
    let before = saved(&mut v);
    v.set_selection(caret(2, 4));
    let look = json!({ "columns": 2, "runIn": false, "right": true, "leader": "hyphen", "headings": true });
    let index = |look: &Value, change: bool| {
        let mut draft = look.clone();
        (draft["do"], draft["change"]) = ("index".into(), change.into());
        draft
    };
    assert!(act(&mut v, index(&look, false)));
    let made = ["A", "Apple\t1", "P", "pear\t1", "plum\t1"];
    let shown = |v: &WordView| lines(v).into_iter().skip(3).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    assert_eq!(shown(&v), made);
    let xml = saved(&mut v);
    // As Word writes it: its tab in the code, and a section with two columns between two breaks.
    assert!(xml.contains(r#"<w:instrText xml:space="preserve"> INDEX \e "</w:instrText><w:tab/><w:instrText xml:space="preserve">" \h "A" \c "2" </w:instrText>"#), "{xml}");
    assert!(xml.contains(r#"<w:tab w:val="right" w:leader="hyphen" w:pos=""#), "{xml}");
    let sections: Vec<&str> = xml.split("<w:sectPr").skip(1).collect();
    assert_eq!(sections.len(), 3);
    assert!(
        sections[1].contains(r#"w:num="2""#)
            && !sections[0].contains("w:num=")
            && !sections[2].split("</w:sectPr>").next().unwrap().contains("w:num=")
    );
    assert_eq!(refs(&v)["index"], json!({ "look": look, "block": 3 }));
    // Up to date already, and the same once it's opened again.
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    update(&mut again);
    assert_eq!(shown(&again), made);
    assert_eq!(saved(&mut again).matches("<w:sectPr").count(), 3);

    // Set another way, its section goes, and comes back.
    let plain = json!({ "columns": 1, "runIn": false, "right": false, "leader": "dot", "headings": false });
    assert!(act(&mut v, index(&plain, true)));
    assert_eq!(shown(&v), ["Apple, 1", "pear, 1", "plum, 1"]);
    assert_eq!(refs(&v)["index"]["look"], plain);
    assert_eq!(saved(&mut v).matches("<w:sectPr").count(), 1);
    assert!(act(&mut v, index(&json!({ "columns": 3 }), true)));
    assert!(saved(&mut v).contains(r#"w:num="3""#));
    assert!(act(&mut v, json!({ "do": "removeIndex" })));
    assert_eq!(saved(&mut v).matches("<w:sectPr").count(), 1);
    assert_eq!(shown(&v), Vec::<String>::new());
    // Each was one step.
    for _ in 0..5 {
        v.undo();
    }
    assert_eq!(saved(&mut v), before);
    for _ in 0..5 {
        v.redo();
    }
    assert_eq!(shown(&v), Vec::<String>::new());
}

#[test]
fn an_indexs_sections_arent_tracked_and_the_ones_around_it_stay() {
    // All of it in the paragraph that ends a landscape section.
    let section = r#"<w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/></w:sectPr>"#;
    let index = format!("{}{}{}", begin(r#"INDEX \c "1""#), run("old"), code("end"));
    let mut v = doc(&[
        para("Normal", &format!("{}{}", run("pear"), entry("\"pear\""))),
        format!("<w:p><w:pPr>{section}</w:pPr>{index}</w:p>"),
        para("Normal", &run("End")),
    ]
    .concat());
    update(&mut v);
    assert_eq!(lines(&v), ["pear", "pear, 1", "", "End"]);
    let places = |v: &WordView| -> Vec<usize> { crate::section_places(&v.doc).into_iter().flatten().collect() };
    assert_eq!(places(&v), [2]);
    v.set_tracking(true);
    for (columns, ends) in [(3, vec![1, 3, 4]), (1, vec![2]), (2, vec![1, 3, 4])] {
        let at = lines(&v).iter().position(|l| l == "pear, 1").unwrap() as u32;
        v.set_selection(caret(at, 1));
        assert!(act(&mut v, json!({ "do": "index", "columns": columns, "change": true })));
        assert_eq!((columns, places(&v)), (columns, ends), "{:?}", lines(&v));
        let xml = saved(&mut v);
        assert!(!xml.contains("<w:del ") && xml.matches("landscape").count() == places(&v).len(), "{xml}");
    }
}

#[test]
fn a_new_index_waits_for_entries() {
    let mut v = doc(&para("Normal", &run("Word")));
    v.set_selection(caret(0, 4));
    assert!(act(&mut v, json!({ "do": "index", "columns": 1 })));
    assert_eq!(lines(&v)[1], "No index entries found.");
    // One in a footnote counts where its number is.
    v.set_selection(caret(0, 4));
    assert!(v.insert_note(&mut FixedMeasurer::default(), crate::NoteKind::Footnote));
    v.insert_text("Note");
    assert!(act(&mut v, json!({ "do": "indexEntry", "levels": ["note"] })));
    v.exit_header_footer();
    update(&mut v);
    assert_eq!(lines(&v)[1], "note, 1");
}

#[test]
fn a_marked_entry_is_tracked() {
    let mut v = doc(&para("Normal", &run("Word")));
    v.set_tracking(true);
    v.set_selection(caret(0, 4));
    assert!(act(&mut v, json!({ "do": "indexEntry", "levels": ["word"] })));
    let xml = saved(&mut v);
    assert!(
        xml.contains("<w:ins ") && xml.contains(r#" XE "word" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:ins>"#),
        "{xml}"
    );
    assert_eq!(refs(&v)["entries"][0]["levels"], json!(["word"]));
    assert!(act(&mut v, json!({ "do": "removeIndexEntry", "entry": { "nth": 0, "levels": ["word"] } })));
    assert_eq!(refs(&v)["entries"], json!([]));
    assert!(!saved(&mut v).contains("XE"));
}
