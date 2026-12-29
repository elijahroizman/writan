use office_engine::collab::TestRoom;
use office_engine::measure::FixedMeasurer;

use super::super::tests::{deck, slide_xml, themed};
use super::*;

/// How each paragraph on a frame looks once everything it inherits counts, runs apart by `|`.
fn looks(v: &mut SlidesView, id: u32) -> Vec<String> {
    let active = v.selection().active;
    v.set_active(active);
    v.select_frames(vec![id]);
    let copied = v.copy_rich().map(|c| c.rich).unwrap_or_default();
    let run = |r: &RichRun| {
        let on = [(r.bold, "b"), (r.italic, "i"), (r.underline, "u"), (r.strike, "s")];
        let on: String = on.iter().filter(|(on, _)| *on == Some(true)).map(|(_, l)| *l).collect();
        let color = r.color.as_deref().unwrap_or("");
        format!("{}[{on} {} {color} {}]", r.text, r.size.unwrap_or(0.0), r.link.as_deref().unwrap_or(""))
    };
    let list = |p: &RichPara| p.list.map_or(String::new(), |l| format!("{}{} ", if l.numbered { "#" } else { "*" }, l.level));
    copied.iter().map(|p| list(p) + &p.runs.iter().map(run).collect::<Vec<_>>().join("|")).collect()
}

fn select(v: &mut SlidesView, id: u32, from: (u32, u32), to: (u32, u32)) {
    let at = |(p, o): (u32, u32)| Pos::new(Path::top(p), o);
    assert!(v.select_text(id, Selection { anchor: at(from), focus: at(to) }));
}

/// The clipboard as the page carries it.
fn copy(v: &SlidesView) -> (Vec<RichPara>, Value) {
    let c: Value = serde_json::from_str(&serde_json::to_string(&v.copy_rich().unwrap()).unwrap()).unwrap();
    (serde_json::from_value(c["rich"].clone()).unwrap(), c["text"].clone())
}

fn run(text: &str) -> RichRun {
    RichRun { text: text.into(), ..Default::default() }
}

fn para(runs: Vec<RichRun>) -> RichPara {
    RichPara { runs, ..Default::default() }
}

fn listed(text: &str, numbered: bool, level: u8) -> RichPara {
    RichPara { list: Some(RichList { numbered, level }), ..para(vec![run(text)]) }
}

/// Formatted text in one box: bold red words, a link, and a list.
fn formatted() -> (SlidesView, u32) {
    let mut v = SlidesView::open(&deck(&[&["x"], &["Other text"]])).unwrap();
    let id = v.slides()[0].frames[0].id;
    let red = RichRun {
        bold: Some(true),
        italic: Some(true),
        underline: Some(true),
        color: Some("FF0000".into()),
        size: Some(32.0),
        ..run("red")
    };
    let link = RichRun { link: Some("https://example.com/".into()), ..run("site") };
    let rich =
        [para(vec![run("Some "), red, run(" words, "), link]), listed("One", false, 0), listed("Two", false, 1), listed("First", true, 0)];
    select(&mut v, id, (0, 0), (0, 1));
    v.paste_rich(&mut FixedMeasurer::default(), &rich, None);
    v.end_edit();
    (v, id)
}

const FORMATTED: [&str; 4] = [
    "Some [ 18  ]|red[biu 32 FF0000 ]| words, [ 18  ]|site[ 18  https://example.com/]",
    "*0 One[ 18  ]",
    "*1 Two[ 18  ]",
    "#0 First[ 18  ]",
];

#[test]
fn text_from_another_app_keeps_its_formatting() {
    let (mut v, id) = formatted();
    assert_eq!(looks(&mut v, id), FORMATTED);
    let saved = v.save().unwrap();
    assert_eq!(looks(&mut SlidesView::open(&saved).unwrap(), id), FORMATTED);
    let xml = slide_xml(&saved, 0);
    assert!(xml.contains("buAutoNum") && xml.contains("hlinkClick") && xml.contains(r#"sz="3200""#), "{xml}");
    assert!(v.undo());
    assert_eq!(looks(&mut v, id), ["x[ 18  ]"]);
}

#[test]
fn text_between_slides_keeps_its_formatting() {
    let mut host = FixedMeasurer::default();
    let (mut v, id) = formatted();
    v.begin_edit(&mut host, id, None);
    v.select_all_text();
    let (rich, text) = copy(&v);
    v.end_edit();
    // On another slide, over its text, in a new box, and in another presentation.
    v.set_active(1);
    let there = v.slides()[1].frames[0].id;
    v.begin_edit(&mut host, there, None);
    v.select_all_text();
    v.paste_rich(&mut host, &rich, Some(&text));
    v.end_edit();
    assert_eq!(looks(&mut v, there), FORMATTED);
    v.select_frames(Vec::new());
    let n = v.slides()[1].frames.len();
    v.paste_rich(&mut host, &rich, Some(&text));
    assert_eq!(v.slides()[1].frames.len(), n + 1);
    let new = v.selection().frames[0];
    assert_eq!(looks(&mut v, new), FORMATTED);
    v.undo();
    assert_eq!(v.slides()[1].frames.len(), n);
    let mut other = SlidesView::blank();
    other.paste_rich(&mut host, &rich, Some(&text));
    let new = other.selection().frames[0];
    let saved = other.save().unwrap();
    assert_eq!(looks(&mut SlidesView::open(&saved).unwrap(), new), FORMATTED);
}

#[test]
fn words_go_in_the_middle_of_a_line() {
    let mut host = FixedMeasurer::default();
    let (mut v, id) = formatted();
    select(&mut v, id, (0, 5), (0, 8));
    let (rich, text) = copy(&v);
    v.set_active(1);
    let there = v.slides()[1].frames[0].id;
    select(&mut v, there, (0, 5), (0, 5));
    v.paste_rich(&mut host, &rich, Some(&text));
    let caret = v.selection().editing.as_ref().unwrap().sel.focus.clone();
    assert_eq!(caret, Pos::new(Path::top(0), 8));
    v.insert_text("!");
    v.end_edit();
    assert_eq!(looks(&mut v, there), ["Other[ 18  ]|red![biu 32 FF0000 ]| text[ 18  ]"]);
    // More paragraphs split it, and what came after goes on behind the last.
    select(&mut v, there, (0, 5), (0, 9));
    v.paste_rich(&mut host, &[para(vec![run("A")]), listed("B", false, 0), para(vec![run("C")])], None);
    v.end_edit();
    assert_eq!(looks(&mut v, there), ["OtherA[ 18  ]", "*0 B[ 18  ]", "C text[ 18  ]"]);
    // At the start of a bullet's words, the bullet stays.
    select(&mut v, there, (1, 0), (1, 0));
    v.paste_rich(&mut host, &[para(vec![run("X")]), para(vec![run("Y ")])], None);
    v.end_edit();
    assert_eq!(looks(&mut v, there)[1..3], ["X[ 18  ]", "*0 Y B[ 18  ]"]);
}

#[test]
fn text_follows_the_box_its_put_in_and_a_new_one_looks_the_same() {
    let mut host = FixedMeasurer::default();
    let mut v = themed();
    v.set_active(1);
    let [title, body] = [0, 1].map(|i| v.slides()[1].frames[i].id);
    let own = looks(&mut v, title);
    v.begin_edit(&mut host, title, None);
    v.select_all_text();
    let (rich, text) = copy(&v);
    v.end_edit();
    // The body's own size, and its bullet.
    let bullet = looks(&mut v, body)[0].clone();
    v.begin_edit(&mut host, body, None);
    v.select_all_text();
    v.paste_rich(&mut host, &rich, Some(&text));
    v.end_edit();
    let size = |s: &str| s.split_once('[').unwrap().1.to_string();
    assert_eq!(size(&looks(&mut v, body)[0]), size(&bullet));
    v.select_frames(Vec::new());
    v.paste_rich(&mut host, &rich, Some(&text));
    let new = v.selection().frames[0];
    assert_eq!(
        size(&looks(&mut v, new)[0]).split_once(' ').unwrap().1.split(' ').next(),
        size(&own[0]).split_once(' ').unwrap().1.split(' ').next()
    );

    // A bullet that's from the layout comes along to a new box.
    let mut v = themed();
    v.set_active(1);
    v.begin_edit(&mut host, body, None);
    v.select_all_text();
    let (rich, text) = copy(&v);
    assert!(rich[0].list.is_some(), "{rich:?}");
    v.end_edit();
    v.select_frames(Vec::new());
    v.paste_rich(&mut host, &rich, Some(&text));
    let new = v.selection().frames[0];
    assert!(looks(&mut v, new)[0].starts_with("*0 "));
}

#[test]
fn a_tables_cells_become_lines_with_tabs() {
    let mut v = SlidesView::blank();
    v.set_active(1);
    let id = v.insert_table(2, 2);
    v.begin_edit(&mut FixedMeasurer::default(), id, None);
    for text in ["a", "b", "c", "d"] {
        v.insert_text(text);
        v.tab(false);
    }
    v.end_edit();
    v.select_frames(vec![id]);
    let (rich, text) = copy(&v);
    let words = |p: &RichPara| p.runs.iter().map(|r| r.text.as_str()).collect::<String>();
    assert_eq!(rich.iter().map(words).collect::<Vec<_>>()[..2], ["a\tb", "c\td"]);
    v.select_frames(Vec::new());
    v.paste_rich(&mut FixedMeasurer::default(), &rich, Some(&text));
    let new = v.selection().frames[0];
    assert_eq!(v.frame(new).unwrap().paragraphs()[0].plain_text(), "a\tb");
}

#[test]
fn formatted_text_reaches_everyone() {
    let bytes = deck(&[&["One"], &["Two"]]);
    let mut r = TestRoom::from_views((0..2).map(|_| SlidesView::open(&bytes).unwrap()).collect());
    let (source, id) = formatted();
    let mut source = source;
    source.select_frames(vec![id]);
    let (rich, text) = copy(&source);
    let there = r.views[0].slides()[0].frames[0].id;
    select(&mut r.views[0], there, (0, 3), (0, 3));
    r.views[0].enter();
    r.views[0].paste_rich(&mut FixedMeasurer::default(), &rich, Some(&text));
    r.views[0].end_edit();
    r.views[1].set_active(1);
    r.views[1].insert_text_box();
    r.views[1].insert_text("Meanwhile");
    (0..2).for_each(|i| r.send(i));
    r.sync();
    for v in &mut r.views {
        v.set_active(0);
        assert_eq!(looks(v, there)[1..], FORMATTED);
        let saved = v.save().unwrap();
        assert_eq!(looks(&mut SlidesView::open(&saved).unwrap(), there)[1..], FORMATTED);
    }
}

/// Run with `cargo test -- --ignored fit_offices_formats`.
#[test]
#[ignore]
fn pasted_text_fits_offices_formats() {
    let (mut v, id) = formatted();
    v.select_frames(vec![id]);
    let (rich, text) = copy(&v);
    v.select_frames(Vec::new());
    v.paste_rich(&mut FixedMeasurer::default(), &rich, Some(&text));
    office_engine::testing::fits_office("text.pptx", &v.save().unwrap());
}
