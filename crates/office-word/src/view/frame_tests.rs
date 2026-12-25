//! Text frames (`w:framePr`): where they go, what goes around them, and typing in them.

use office_engine::flow::BlockBox;
use office_engine::pos::{Path, Pos, Selection};

use super::layout_tests::*;
use super::*;

const TEXT: &str = "prose that runs on and on beside the frame and then under it ";

/// Paragraphs of a frame, or not in one without anything in `frame`.
fn framed(frame: &str, texts: &[&str]) -> String {
    let frame = if frame.is_empty() { String::new() } else { format!("<w:framePr {frame}/>") };
    texts.iter().map(|t| format!(r#"<w:p><w:pPr>{frame}</w:pPr><w:r><w:t xml:space="preserve">{t}</w:t></w:r></w:p>"#)).collect()
}

/// Where the frame that starts at a block is on the first page: left, top, width and height.
fn frame_at(v: &WordView, block: usize) -> (f64, f64, f64, f64) {
    let t = body_table(v, block);
    assert!(t.frame().is_some());
    (v.pages[0].body_x + t.x, v.pages[0].body_y + t.y, t.width, t.height)
}

#[test]
fn text_goes_around_a_frame_that_can_be_clicked_and_typed_in() {
    let at = r#"w:w="3000" w:hSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:xAlign="right" w:y="450""#;
    let body = para("Before") + &framed(at, &["Inside one", "Inside two"]) + &para(&TEXT.repeat(16)) + &para("After");
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let left = v.pages[0].body_x;
    let BlockBox::Para(p) = &v.sections[0].flow.blocks[3] else { panic!() };
    let above = v.pages[0].body_y + p.y;
    let (x, y, w, h) = frame_at(&v, 1);
    assert!((x - left - 424.0).abs() < 0.1 && (y - above - 30.0).abs() < 0.1 && w == 200.0, "{x} {y} {w}");
    let lines = body_lines(&mut v, &mut host, "prose");
    let beside: Vec<_> = lines.iter().filter(|l| l.3 > y + 12.0 && l.3 < y + h).collect();
    assert!(beside.len() >= 2 && beside.iter().all(|l| l.2 <= x - 11.9), "{beside:?}");
    assert!(lines.iter().any(|l| l.3 < y && l.2 > x) && lines.iter().any(|l| l.3 > y + h + 16.0 && l.2 > x), "{lines:?}");
    // Its second paragraph is one of the text's like the others.
    let inside = Pos::new(Path::top(2), 3);
    v.set_selection(Selection::caret(inside.clone()));
    let (page, cx, cy, ch) = v.overlay(&mut host).caret.unwrap();
    assert!(cx > x && cy > y && cy < y + h, "{cx} {cy}");
    assert_eq!(v.hit(&mut host, page, cx, cy + ch / 2.0), Some(inside));
    v.insert_text(&"more words that wrap in it ".repeat(3));
    v.layout(&mut host);
    assert!(frame_at(&v, 1).3 > h + 20.0);
    // Split, joined with what's after the frame, and put back.
    v.enter();
    v.layout(&mut host);
    assert_eq!(body_table(&v, 1).frame().unwrap().blocks.len(), 3);
    v.undo();
    v.undo();
    v.layout(&mut host);
    assert_eq!(frame_at(&v, 1), (x, y, w, h));
    assert_eq!(saved_document(&mut v).matches(at).count(), 2);
}

/// Puts some of the paragraphs of a body in frames.
fn random_frames(next: &mut dyn FnMut(u32) -> u32, body: String) -> String {
    let (mut out, mut frame) = (String::new(), String::new());
    for (i, part) in body.split("<w:pPr>").enumerate() {
        if i > 0 {
            out += "<w:pPr>";
            // (Some go on in the frame before.)
            if frame.is_empty() || next(2) == 0 {
                let mut pick = |of: &[&str]| of[next(of.len() as u32) as usize].to_string();
                let size = pick(&["", r#"w:w="2600""#, r#"w:w="5000" w:h="900""#, r#"w:w="1800" w:h="700""#]);
                let wrap = pick(&["around", "around", "auto", "notBeside", "none"]);
                let (v, h) = (pick(&["text", "text", "margin", "page"]), pick(&["text", "margin", "page"]));
                let x = pick(&["", r#"w:xAlign="right""#, r#"w:xAlign="center""#, r#"w:x="1500""#]);
                let y = pick(&["", r#"w:y="1""#, r#"w:y="900""#, r#"w:y="4000""#, r#"w:yAlign="bottom""#]);
                frame =
                    format!(r#"<w:framePr {size} w:hSpace="120" w:vSpace="60" w:wrap="{wrap}" w:vAnchor="{v}" w:hAnchor="{h}" {x} {y}/>"#);
                if next(3) > 0 {
                    frame.clear();
                }
            }
            if !part.starts_with("<w:framePr") {
                out += &frame;
            }
        }
        out += part;
    }
    out
}

#[test]
fn random_documents_with_frames_lay_out_the_same_after_edits_and_cover_nothing() {
    // (The last ones broke a frame's text in letters after a drop cap, and a row to level its columns,
    // and one in what's left of a page. In 17881 a drop cap in the margin goes past what's in the text.)
    let seeds = (1..=250u64).chain([4779, 7813, 12223, 17881, 33080]).flat_map(|s| [(s, false), (s, true)]);
    on_seeds(seeds.collect(), |seed, more| {
        let mut next = random(seed);
        let document = random_document_with(&mut next, more, false, random_frames);
        edits_lay_out_as_opening_does(&mut next, document, (seed, more));
    });
}
