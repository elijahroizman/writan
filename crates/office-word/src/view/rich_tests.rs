use office_core::model::{Body, Document, Kind};
use office_core::Compiler;
use office_engine::pos::{Path, Pos, Selection};

use super::*;
use crate::Words;

fn open(paras: &[&str]) -> WordView {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
    WordView::open(&Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap()).unwrap()
}

fn all(v: &mut WordView) {
    let last = v.blocks(StoryId::Body).len() as u32 - 1;
    let end = pos::para(v.blocks(StoryId::Body), &Path::top(last)).map_or(0, text::len);
    v.set_selection(Selection { anchor: Pos::start(), focus: Pos::new(Path::top(last), end) });
}

fn run(text: &str) -> RichRun {
    RichRun { text: text.into(), ..Default::default() }
}

/// What came from a slide: formatted words, a link and lists.
fn from_slide() -> Vec<RichPara> {
    let red = RichRun {
        bold: Some(true),
        italic: Some(true),
        color: Some("FF0000".into()),
        size: Some(32.0),
        font: Some("Arial".into()),
        ..run("red")
    };
    let link = RichRun { link: Some("https://example.com/".into()), ..run("site") };
    let item =
        |text: &str, numbered, level| RichPara { list: Some(RichList { numbered, level }), runs: vec![run(text)], ..Default::default() };
    let first = RichPara { runs: vec![run("Some "), red, link], align: Some("center".into()), list: None };
    vec![first, item("One", false, 0), item("Two", false, 1), item("First", true, 0)]
}

#[test]
fn text_from_a_slide_keeps_its_formatting() {
    let mut v = open(&[""]);
    v.paste_rich(&from_slide());
    let bytes = v.save().unwrap();
    for v in [&mut v, &mut WordView::open(&bytes).unwrap()] {
        all(v);
        let back = v.copy_rich();
        let words = |p: &RichPara| p.runs.iter().map(|r| r.text.as_str()).collect::<String>();
        assert_eq!(back.iter().map(words).collect::<Vec<_>>(), ["Some redsite", "One", "Two", "First"]);
        assert_eq!(back.iter().map(|p| p.list).collect::<Vec<_>>(), from_slide().iter().map(|p| p.list).collect::<Vec<_>>());
        assert_eq!(back[0].align.as_deref(), Some("center"));
        let red = &back[0].runs[1];
        assert!(red.bold == Some(true) && red.italic == Some(true) && back[0].runs[0].bold == Some(false));
        assert_eq!((red.color.as_deref(), red.size, red.font.as_deref()), (Some("FF0000"), Some(32.0), Some("Arial")));
        assert_eq!(back[0].runs[2].link.as_deref(), Some("https://example.com/"));
        assert!(back[0].runs[2].underline == Some(true));
    }
    assert!(v.undo());
    assert_eq!(v.blocks(StoryId::Body).len(), 1);
}

#[test]
fn words_from_a_slide_go_in_the_line() {
    let mut v = open(&["Start end"]);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 6)));
    v.paste_rich(&[RichPara { runs: vec![RichRun { bold: Some(true), ..run("bold ") }], ..Default::default() }]);
    all(&mut v);
    let back = v.copy_rich();
    assert_eq!(back.len(), 1);
    assert_eq!(
        back[0].runs.iter().map(|r| (r.text.as_str(), r.bold)).collect::<Vec<_>>(),
        [("Start ", Some(false)), ("bold ", Some(true)), ("end", Some(false))]
    );
}

#[test]
fn a_style_counts_in_what_is_copied() {
    let mut v = open(&["Heading", "Text"]);
    v.set_selection(Selection::caret(Pos::start()));
    v.set_style("Heading1");
    all(&mut v);
    let back = v.copy_rich();
    assert!(back[0].runs[0].size > back[1].runs[0].size, "{back:?}");
    // Its own ink is the page's, not black.
    assert_eq!(back[1].runs[0].color, None);
}

#[test]
fn a_list_item_replaces_a_line_with_its_bullet() {
    let mut v = open(&["Old words", "Next"]);
    v.set_selection(Selection { anchor: Pos::start(), focus: Pos::new(Path::top(0), 9) });
    v.paste_rich(&from_slide()[1..2]);
    all(&mut v);
    let back = v.copy_rich();
    assert_eq!((back.len(), back[0].runs[0].text.as_str(), back[0].list), (2, "One", Some(RichList { numbered: false, level: 0 })));
}

#[test]
fn text_that_isnt_bold_stays_so_in_a_heading() {
    let mut v = open(&["Heading"]);
    all(&mut v);
    v.toggle(crate::view::Toggle::Bold);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 7)));
    v.paste_rich(&[RichPara { runs: vec![RichRun { bold: Some(false), ..run(" plain") }], ..Default::default() }]);
    all(&mut v);
    assert_eq!(v.copy_rich()[0].runs.iter().map(|r| r.bold).collect::<Vec<_>>(), [Some(true), Some(false)]);
}
