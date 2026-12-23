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

#[test]
fn typing_far_into_a_frame_lays_all_of_it_out_again() {
    let at = r#"w:w="3000" w:wrap="around" w:vAnchor="text" w:hAnchor="text" w:y="1""#;
    let body = para("Before") + &framed(at, &["One", "Two", "Three", "Four"]) + &para(&TEXT.repeat(16));
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let h = frame_at(&v, 1).3;
    let items = |v: &mut WordView, host: &mut office_engine::measure::FixedMeasurer| v.paint(host, 0).items;
    // Its first block, which has all of its text, is neither the one typed in nor beside it.
    for (block, offset) in [(4, 4), (3, 0)] {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), offset)));
        v.insert_text(&" and words that wrap in it".repeat(3));
        v.layout(&mut host);
        let typed = items(&mut v, &mut host);
        v.layout_full(&mut host);
        assert!(typed == items(&mut v, &mut host), "{block}");
    }
    assert!(frame_at(&v, 1).3 > h + 40.0);
}

#[test]
fn a_page_number_in_a_frame_is_on_its_headers_line() {
    let at = |wrap: &str| format!(r#"w:wrap="{wrap}" w:vAnchor="text" w:hAnchor="margin" w:xAlign="right" w:y="1""#);
    let headed = LETTER.replace("<w:sectPr>", r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHead"/>"#);
    let number = framed(&at("around"), &["77"]);
    // Word on a Mac puts it in a content control.
    let control = format!("<w:sdt><w:sdtPr/><w:sdtContent>{}</w:sdtContent></w:sdt>", framed(&at("none"), &["77"]));
    let height = |header: &str| {
        let bytes = with_header(&markup(&para("Body"), Some(&headed)), &[]);
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let was = String::from_utf8(pkg.part("word/head.xml").unwrap().to_vec()).unwrap();
        pkg.replace("word/head.xml", was.replace("</w:hdr>", &format!("{header}</w:hdr>")).into_bytes()).unwrap();
        let (mut v, mut host) = laid_out(&pkg.to_bytes().unwrap());
        let story = v.story_height_cached(&mut host, Some(0), 624.0);
        (story, body_lines(&mut v, &mut host, "77"), body_lines(&mut v, &mut host, "Report"))
    };
    let plain = height(&para("Report")).0;
    for number in [number, control] {
        let (story, number, title) = height(&(number + &para("Report")));
        assert!((story - plain).abs() < 0.5, "{story} for {plain}");
        assert!((number[0].3 - title[0].3).abs() < 0.5 && (number[0].2 - 720.0).abs() < 1.0 && title[0].1 == 96.0, "{number:?} {title:?}");
    }
}

#[test]
fn a_frame_goes_where_its_style_and_its_own_markup_say() {
    let styles = [
        ("Foot", r#"<w:framePr w:w="3000" w:wrap="notBeside" w:vAnchor="page" w:hAnchor="page" w:xAlign="center" w:y="12000"/>"#),
        // As Word writes a style that isn't in a frame though the one it's based on is.
        ("Plain", r#"<w:framePr w:hSpace="0" w:wrap="auto" w:vAnchor="margin" w:hAnchor="text" w:xAlign="left" w:yAlign="inline"/>"#),
    ];
    let styles: String = styles
        .iter()
        .map(|(id, f)| format!(r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{id}"/><w:pPr>{f}</w:pPr></w:style>"#))
        .collect();
    let p = |style: &str, own: &str, text: &str| {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{own}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    };
    let body = p("Foot", "", "Centered")
        + &p("Foot", r#"<w:framePr w:w="1500" w:h="600" w:hRule="exact" w:y="13000"/>"#, "Own")
        + &p("Plain", "", "Plain")
        + &para("After");
    let mut pkg = office_core::opc::Package::read(&markup(&body, Some(LETTER))).unwrap();
    let was = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    pkg.replace("word/styles.xml", was.replace("</w:styles>", &(styles + "</w:styles>")).into_bytes()).unwrap();
    let (v, _) = laid_out(&pkg.to_bytes().unwrap());
    let (x, y, w, _) = frame_at(&v, 0);
    assert_eq!((x, y, w), (308.0, 800.0, 200.0));
    let (x, y, w, h) = frame_at(&v, 1);
    assert_eq!((x, w, h), (358.0, 100.0, 40.0));
    assert!((y - 13000.0 / 15.0).abs() < 0.01, "{y}");
    let blocks = &v.sections[0].flow.blocks;
    assert!(matches!(&blocks[2], BlockBox::Para(p) if p.y == 0.0) && matches!(blocks[3], BlockBox::Para(_)));
}

#[test]
fn a_frame_after_a_drop_cap_leaves_no_room_for_it() {
    let at = r#"w:w="3000" w:wrap="around" w:vAnchor="text" w:hAnchor="text" w:x="1500" w:y="1""#;
    let cap = r#"w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text""#;
    let body = framed(cap, &["T"]) + &framed(at, &["Inside"]) + &para(&TEXT.repeat(4));
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let (x, ..) = frame_at(&v, 1);
    assert_eq!(body_lines(&mut v, &mut host, "Inside")[0].1, x);
}

#[test]
fn nothing_goes_beside_a_frame_that_says_so_and_text_goes_through_another() {
    let tops = |wrap: &str| {
        let at = format!(r#"w:w="3000" w:wrap="{wrap}" w:vAnchor="text" w:hAnchor="text" w:y="1""#);
        let (mut v, mut host) = laid_out(&markup(&(framed(&at, &["Inside"]) + &para(&TEXT.repeat(4))), Some(LETTER)));
        let (_, y, w, h) = frame_at(&v, 0);
        let first = body_lines(&mut v, &mut host, "prose")[0];
        (first.1 - v.pages[0].body_x, first.3 > y + h, w)
    };
    assert_eq!(tops("notBeside"), (0.0, true, 200.0));
    assert_eq!(tops("none"), (0.0, false, 200.0));
    assert_eq!(tops("around"), (200.0, false, 200.0));
}

#[test]
fn text_keeps_clear_of_a_frames_border() {
    let border = r#"<w:pBdr><w:left w:val="single" w:sz="8" w:space="6"/><w:right w:val="single" w:sz="8" w:space="6"/></w:pBdr>"#;
    let frame = framed(r#"w:w="3000" w:hSpace="150" w:wrap="around" w:vAnchor="text" w:hAnchor="text" w:y="1""#, &["Inside"]);
    let body = frame.replace("</w:pPr>", &format!("{border}</w:pPr>")) + &para(&TEXT.repeat(4));
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let first = body_lines(&mut v, &mut host, "prose")[0].1 - v.pages[0].body_x;
    // 200 px of frame, 8 px and a line of 1.33 px to its border, and 10 px more.
    assert!((first - 219.33).abs() < 0.1, "{first}");
}

#[test]
fn a_frames_markup_in_a_cell_is_its_tables() {
    let at = r#"w:hSpace="180" w:wrap="around" w:vAnchor="page" w:hAnchor="margin" w:y="2837""#;
    let (v, _) = laid_out(&markup(&(table("", &[3000], &framed(at, &["Inside"])) + &para("After")), Some(LETTER)));
    assert!(matches!(body_table(&v, 0).cells[0].content.blocks[0], BlockBox::Para(_)));
}

#[test]
fn a_frame_that_ends_a_section_shows() {
    let sect = LETTER.replace("<w:sectPr>", r#"<w:framePr w:w="3000" w:hAnchor="text" w:x="900"/><w:sectPr>"#);
    let body = para("Before") + &format!("<w:p><w:pPr>{sect}</w:pPr><w:r><w:t>Inside</w:t></w:r></w:p>") + &para("After");
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    assert_eq!(body_lines(&mut v, &mut host, "Inside").iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(), [(0, 156.0)]);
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
