//! Indexes and what's marked for them: what Word makes of the same entries, and bringing them up to date.

use office_engine::measure::FixedMeasurer;

use super::toc_tests::{begin, caret, code, doc, para, run, saved, update};
use super::*;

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
fn an_indexs_change_isnt_tracked_and_the_sections_around_it_stay() {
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
    v.set_selection(caret(0, 4));
    v.insert_text("s");
    update(&mut v);
    let xml = saved(&mut v);
    assert!(!xml.contains("<w:del ") && xml.matches("landscape").count() == 1 && places(&v) == [2], "{xml}");
}

#[test]
fn an_index_with_nothing_marked_says_so_and_counts_footnotes() {
    let index = format!("{}{}{}", begin(r#"INDEX \c "1""#), run("old"), code("end"));
    let mut v = doc(&[para("Normal", &run("Word")), para("Normal", &index)].concat());
    update(&mut v);
    assert_eq!(lines(&v)[1], "No index entries found.");
    // One in a footnote counts where its number is.
    v.set_selection(caret(0, 4));
    assert!(v.insert_note(&mut FixedMeasurer::default(), crate::NoteKind::Footnote));
    v.insert_text("Note");
    v.exit_header_footer();
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let notes = String::from_utf8(pkg.part("word/footnotes.xml").unwrap().to_vec()).unwrap();
    let at = notes.rfind("</w:p>").unwrap();
    pkg.replace("word/footnotes.xml", format!("{}{}{}", &notes[..at], entry("\"note\""), &notes[at..]).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    update(&mut v);
    assert_eq!(lines(&v)[1], "note, 1");
}
