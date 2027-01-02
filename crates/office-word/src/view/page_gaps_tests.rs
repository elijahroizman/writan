//! Why pages are blank or end early: each cause, what closes it, and what isn't worth a word.

use office_engine::collab::TestRoom;
use office_engine::measure::FixedMeasurer;

use super::drawing_tests::{anchored, at, doc, OVER, PICTURE};
use super::layout_tests::{laid_out, markup, para, saved_document, LETTER};
use super::page_gaps::{PageGap, Why};
use super::*;

const BREAK: &str = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
const EMPTY: &str = "<w:p/>";

/// A paragraph of running text, `lines` long.
fn text(lines: usize) -> String {
    styled("", lines)
}

fn styled(ppr: &str, lines: usize) -> String {
    // (A line has room for about 90 letters at 11 points.)
    let words = "abcdefghij ".repeat(lines * 7);
    format!(r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#, words.trim())
}

/// A table that's `rows` of exactly this many points.
fn table(rows: &[u32]) -> String {
    let row = |h: &u32| {
        let h = h * 20;
        format!(
            r#"<w:tr><w:trPr><w:trHeight w:val="{h}" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr>"#
        )
    };
    format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid>{}</w:tbl>"#, rows.iter().map(row).collect::<String>())
}

/// A picture this many points tall.
fn picture(points: u32) -> String {
    let emu = points * 12_700;
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="2540000" cy="{emu}"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

/// A paragraph that ends a section, with `start` for how the section itself starts.
fn section(start: &str) -> String {
    format!("<w:p><w:pPr>{}</w:pPr></w:p>", sect(start))
}

/// Letter paper, of which 648 points are for text.
fn sect(start: &str) -> String {
    LETTER.replace("<w:sectPr>", &format!(r#"<w:sectPr><w:type w:val="{start}"/>"#))
}

fn open(body: &str) -> (WordView, FixedMeasurer) {
    laid_out(&markup(body, Some(LETTER)))
}

fn only(v: &WordView) -> PageGap {
    let gaps = v.find_page_gaps();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    gaps.into_iter().next().unwrap()
}

/// The one gap there is: its page, whether it's blank, and why.
#[track_caller]
fn found(body: &str) -> (WordView, FixedMeasurer, (usize, bool, Why)) {
    let (v, host) = open(body);
    let gap = only(&v);
    (v, host, (gap.page, gap.blank, gap.why))
}

#[track_caller]
fn quiet(body: &str, pages: usize) {
    let (v, _) = open(body);
    assert_eq!(v.page_count(), pages);
    assert_eq!(v.find_page_gaps(), []);
}

/// Closes the only gap, which leaves `pages` and no gap. One undo takes it back.
#[track_caller]
fn closes(v: &mut WordView, host: &mut FixedMeasurer, pages: usize) -> String {
    let (gap, was, before) = (only(v), v.page_count(), saved_document(v));
    assert!(gap.fixable, "{gap:?}");
    assert!(v.close_gap(host, gap.page));
    v.layout(host);
    assert_eq!((v.page_count(), v.find_page_gaps()), (pages, Vec::new()));
    let after = saved_document(v);
    assert!(v.undo());
    v.layout(host);
    assert_eq!((v.page_count(), only(v), saved_document(v)), (was, gap, before));
    assert!(!v.undo(), "one change");
    after
}

// ---- blank pages ----

#[test]
fn a_page_added_before_an_odd_one_is_blank_for_that() {
    let odd = LETTER.replace("<w:sectPr>", r#"<w:sectPr><w:type w:val="oddPage"/>"#);
    let (v, _) = laid_out(&markup(&format!("{}{}{}", text(3), section("nextPage"), text(3)), Some(&odd)));
    let gap = only(&v);
    assert_eq!((v.page_count(), gap.page, gap.blank, gap.why, gap.fixable, gap.path), (3, 1, true, Why::OddPage, false, vec![2]));
}

#[test]
fn the_paragraph_after_a_table_that_fills_the_page() {
    let (mut v, mut host, gap) = found(&format!("{}{EMPTY}", table(&[300, 340])));
    assert_eq!((v.page_count(), gap), (2, (1, true, Why::AfterTable)));
    let after = closes(&mut v, &mut host, 1);
    assert!(after.contains(r#"<w:sz w:val="2"/>"#), "{after}");

    // Without even that much room, it's only said.
    let (v, _) = open(&format!("{}{EMPTY}", table(&[300, 347])));
    assert_eq!((only(&v).why, only(&v).fixable), (Why::AfterTable, false));
}

#[test]
fn empty_paragraphs_at_the_end() {
    let (mut v, mut host, gap) = found(&format!("{}{}", text(4), EMPTY.repeat(60)));
    assert_eq!((v.page_count(), gap), (2, (1, true, Why::EmptyParagraphs)));
    closes(&mut v, &mut host, 1);
    // One that something refers to isn't deleted.
    let marked = r#"<w:p><w:bookmarkStart w:id="7" w:name="here"/><w:bookmarkEnd w:id="7"/></w:p>"#;
    let (v, _) = open(&format!("{}{}{marked}", text(4), EMPTY.repeat(60)));
    assert_eq!((only(&v).why, only(&v).fixable), (Why::EmptyParagraphs, false));
}

#[test]
fn a_page_break_at_the_end() {
    let (mut v, mut host, gap) = found(&format!("{}{BREAK}{EMPTY}", text(4)));
    assert_eq!((v.page_count(), gap), (2, (1, true, Why::PageBreak)));
    closes(&mut v, &mut host, 1);
    // In a paragraph with text, only the break goes.
    let ends = text(4).replace("</w:p>", r#"<w:r><w:br w:type="page"/></w:r></w:p>"#);
    let (mut v, mut host, gap) = found(&ends);
    assert_eq!(gap, (1, true, Why::PageBreak));
    let after = closes(&mut v, &mut host, 1);
    assert!(after.contains("abcdefghij") && !after.contains("<w:br"), "{after}");
}

#[test]
fn two_page_breaks_in_a_row() {
    for between in ["", EMPTY] {
        let (mut v, mut host, gap) = found(&format!("{}{BREAK}{between}{BREAK}{}", text(4), para("Next")));
        assert_eq!((v.page_count(), gap), (3, (1, true, Why::PageBreak)));
        closes(&mut v, &mut host, 2);
    }
    // The page before it isn't another gap.
    assert!(found(&format!("{}{BREAK}{BREAK}{}", text(5), text(5))).2 .1);
    let both = r#"<w:p><w:r><w:br w:type="page"/><w:br w:type="page"/></w:r></w:p>"#;
    let (mut v, mut host, gap) = found(&format!("{}{both}{}", text(4), para("Next")));
    assert_eq!(gap, (1, true, Why::PageBreak));
    closes(&mut v, &mut host, 2);
}

#[test]
fn an_empty_paragraph_set_to_start_a_page() {
    let starts = r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr></w:p>"#;
    let (mut v, mut host, gap) = found(&format!("{}{starts}", text(4)));
    assert_eq!(gap, (1, true, Why::EmptyParagraphs));
    closes(&mut v, &mut host, 1);
    // With a break in it, what's after that still starts a page.
    let both = starts.replace("</w:p>", r#"<w:r><w:br w:type="page"/></w:r></w:p>"#);
    let (mut v, mut host, gap) = found(&format!("{}{both}{}", text(4), para("Next")));
    assert_eq!(gap, (1, true, Why::PageBreak));
    closes(&mut v, &mut host, 2);
}

#[test]
fn a_page_break_that_a_full_page_pushed_on() {
    let (mut v, mut host, gap) = found(&format!("{}{BREAK}{}", table(&[300, 340]), para("Next")));
    assert_eq!((v.page_count(), gap), (3, (1, true, Why::PushedBreak)));
    // What's after it goes on starting a page.
    let after = closes(&mut v, &mut host, 2);
    assert!(after.contains("<w:pageBreakBefore/>") && !after.contains("<w:br"), "{after}");
    // As Word puts it when it's typed in front of a heading.
    let before = r#"<w:p><w:r><w:br w:type="page"/><w:t>Next</w:t></w:r></w:p>"#;
    let (mut v, mut host, gap) = found(&format!("{}{before}", table(&[300, 340])));
    assert_eq!(gap, (1, true, Why::PushedBreak));
    let after = closes(&mut v, &mut host, 2);
    assert!(after.contains("<w:pageBreakBefore/>") && !after.contains("<w:br"), "{after}");
}

#[test]
fn a_page_break_that_empty_paragraphs_pushed_on() {
    let (mut v, mut host, gap) = found(&format!("{}{}{BREAK}{}", text(4), EMPTY.repeat(60), para("Next")));
    assert_eq!((v.page_count(), gap), (3, (1, true, Why::PushedBreak)));
    closes(&mut v, &mut host, 2);
}

#[test]
fn a_section_break_on_a_page_of_its_own() {
    // It can be made small, and never goes.
    let (mut v, mut host, gap) = found(&format!("{}{}{}", table(&[300, 340]), section("nextPage"), text(3)));
    assert_eq!((v.page_count(), gap), (3, (1, true, Why::SectionBreak)));
    let after = closes(&mut v, &mut host, 2);
    assert_eq!(after.matches("<w:sectPr").count(), 2);
    let (v, _) = open(&format!("{}{}{}", table(&[300, 347]), section("nextPage"), text(3)));
    assert_eq!((only(&v).why, only(&v).fixable), (Why::SectionBreak, false));
    // With an empty paragraph before it there, that goes too.
    let (mut v, mut host, gap) = found(&format!("{}{EMPTY}{}{}", table(&[300, 340]), section("nextPage"), text(3)));
    assert_eq!(gap, (1, true, Why::SectionBreak));
    closes(&mut v, &mut host, 2);
    // Two in a row: a section with nothing in it.
    let (v, _) = open(&format!("{}{}{}{}", text(3), section("nextPage"), section("nextPage"), text(3)));
    assert_eq!((only(&v).blank, only(&v).why, only(&v).fixable), (true, Why::SectionBreak, false));
    // After a page break, which it makes up for.
    let (mut v, mut host, gap) = found(&format!("{}{BREAK}{}{}", text(3), section("nextPage"), para("Next")));
    assert_eq!(gap, (1, true, Why::PageBreak));
    let after = closes(&mut v, &mut host, 2);
    assert_eq!(after.matches("<w:sectPr").count(), 2);
}

// ---- large gaps ----

#[test]
fn paragraphs_kept_with_the_next() {
    let kept = styled("<w:keepNext/>", 5).repeat(5);
    let (mut v, mut host, gap) = found(&format!("{}{kept}{}", text(28), text(5)));
    assert_eq!((v.page_count(), gap), (2, (0, false, Why::KeepNext)));
    let gap = only(&v);
    assert_eq!((gap.count, gap.path), (5, vec![1]));
    assert!(gap.top < gap.bottom && gap.bottom <= 960.0, "{} {}", gap.top, gap.bottom);
    let after = closes(&mut v, &mut host, 2);
    assert!(!after.contains("<w:keepNext/>"), "{after}");
}

#[test]
fn lines_kept_together() {
    let (mut v, mut host, gap) = found(&format!("{}{}", text(45), styled("<w:keepLines/>", 35)));
    assert_eq!((v.page_count(), gap, only(&v).path), (2, (0, false, Why::KeepLines), vec![1]));
    let after = closes(&mut v, &mut host, 2);
    assert!(!after.contains("<w:keepLines/>"), "{after}");
}

#[test]
fn a_picture_and_a_row_that_dont_fit() {
    for (what, why) in [(picture(400), Why::Picture), (table(&[400]) + EMPTY, Why::TableRow)] {
        for before in ["".to_string(), styled("<w:keepNext/>", 1)] {
            let (v, _) = open(&format!("{}{before}{what}", text(28)));
            let gap = only(&v);
            assert_eq!((v.page_count(), gap.page, gap.blank, gap.why, gap.fixable), (2, 0, false, why, false));
        }
    }
}

#[test]
fn a_picture_stays_with_its_caption() {
    let gaps: Vec<PageGap> = (220..320)
        .step_by(5)
        .flat_map(|points| {
            let kept = picture(points).replacen("<w:p>", "<w:p><w:pPr><w:keepNext/></w:pPr>", 1);
            open(&format!("{}{kept}{}", text(28), text(3))).0.find_page_gaps()
        })
        .collect();
    assert!(gaps.iter().any(|g| g.why == Why::KeptPicture && g.path == [1]), "{gaps:?}");
    assert!(gaps.iter().all(|g| !g.fixable && matches!(g.why, Why::KeptPicture | Why::Picture)), "{gaps:?}");
}

#[test]
fn a_page_someone_ended_between_running_text() {
    let ended = [
        (BREAK.to_string(), Why::PageBreak),
        (section("nextPage"), Why::SectionBreak),
        (EMPTY.repeat(34), Why::EmptyParagraphs),
        (String::new(), Why::StartsPage),
    ];
    for (end, why) in ended {
        let ppr = if end.is_empty() { "<w:pageBreakBefore/>" } else { "" };
        let (v, _) = open(&format!("{}{end}{}", text(12), styled(ppr, 12)));
        let gap = only(&v);
        assert_eq!((gap.page, gap.blank, gap.why, gap.fixable), (0, false, why, false));
        // Before one line, which can be a heading, a name or the next question, it's as it should be.
        let (v, _) = open(&format!("{}{end}{}", text(12), styled(ppr, 1).replace("abcdefghij abcdefghij", "abc")));
        assert_eq!(v.find_page_gaps(), [], "{why:?}");
    }
}

#[test]
fn empty_paragraphs_in_the_middle_of_a_page() {
    let (v, _) = open(&format!("{}{}{}", text(5), EMPTY.repeat(20), text(5)));
    let gap = only(&v);
    assert_eq!((v.page_count(), gap.why, gap.count, gap.fixable, gap.path), (1, Why::EmptyParagraphs, 20, false, vec![1]));
}

// ---- what's as it should be ----

#[test]
fn ordinary_space_says_nothing() {
    // The end of the document, and pages that are full.
    quiet(&text(5), 1);
    quiet(&text(5).repeat(20), 3);
    quiet(EMPTY, 1);
    quiet(&EMPTY.repeat(5), 1);
    // A heading that goes with its text, and a small gap.
    quiet(&format!("{}{}{}", text(40), styled("<w:keepNext/>", 1), text(30)), 2);
    // A break with a little space below it.
    quiet(&format!("{}{BREAK}{}", text(50), text(5)), 2);
}

#[test]
fn columns_say_nothing() {
    let two = LETTER.replace("</w:sectPr>", r#"<w:cols w:num="2" w:space="720"/></w:sectPr>"#);
    let (v, _) = laid_out(&markup(&format!("{}{BREAK}{}", text(5), text(5)), Some(&two)));
    assert_eq!((v.page_count(), v.find_page_gaps()), (2, Vec::new()));
}

#[test]
fn another_paper_is_a_reason_of_its_own() {
    let turned = LETTER.replace(r#"w:w="12240" w:h="15840""#, r#"w:w="15840" w:h="12240" w:orient="landscape""#);
    let (v, _) = laid_out(&markup(&format!("{}{}{}", text(5), section("nextPage"), text(5)), Some(&turned)));
    assert_eq!((v.page_count(), v.find_page_gaps()), (2, Vec::new()));
}

#[test]
fn what_floats_there_isnt_guessed_at() {
    let float = table(&[200])
        .replace("<w:tblPr/>", r#"<w:tblPr><w:tblpPr w:vertAnchor="page" w:horzAnchor="page" w:tblpX="6000" w:tblpY="9000"/></w:tblPr>"#);
    let (v, _) = open(&format!("{float}{}{}", text(20), picture(500)));
    assert_eq!((v.page_count(), v.find_page_gaps()), (2, Vec::new()));
}

#[test]
fn a_page_with_only_a_list_number_or_a_note_isnt_blank() {
    let lined = r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="8" w:space="1" w:color="auto"/></w:pBdr></w:pPr></w:p>"#;
    quiet(&format!("{}{lined}", table(&[300, 340])), 2);
}

#[test]
fn a_page_with_artwork_in_its_header_is_there_for_that() {
    let body = format!("{BREAK}{}", para("Next"));
    for (size, blank) in [((700, 900), false), ((100, 50), true)] {
        let art = anchored(OVER, &at(("page", 0), ("page", 0)), size, PICTURE);
        let (v, _) = laid_out(&doc(&body, &art));
        assert_eq!((v.page_count(), v.find_page_gaps().iter().any(|g| g.blank)), (2, blank));
    }
}

// ---- who may, and with whom ----

#[test]
fn a_document_that_tracks_changes_keeps_what_would_be_deleted() {
    let (mut v, mut host) = open(&format!("{}{BREAK}{EMPTY}", text(4)));
    v.set_tracking(true);
    assert!(!only(&v).fixable && !v.close_gap(&mut host, 1));
    assert_eq!(v.page_count(), 2);
}

#[test]
fn it_closes_while_others_type() {
    let bodies = [
        (format!("{}{BREAK}{BREAK}{}", text(4), para("Next")), 2),
        (format!("{}{BREAK}{}", table(&[300, 340]), para("Next")), 2),
        (format!("{}{EMPTY}", table(&[300, 340])), 1),
        (format!("{}{}{}", text(28), styled("<w:keepNext/>", 5).repeat(5), text(5)), 2),
    ];
    for (body, pages) in bodies {
        let opening = markup(&body, Some(LETTER));
        let mut hosts = [FixedMeasurer::default(), FixedMeasurer::default()];
        let mut room = TestRoom::from_views((0..2).map(|_| WordView::open(&opening).unwrap()).collect());
        for (v, host) in room.views.iter_mut().zip(&mut hosts) {
            v.layout(host);
        }
        let page = only(&room.views[0]).page;
        assert!(room.views[0].close_gap(&mut hosts[0], page));
        // Before the other has heard of it.
        let start = office_engine::pos::story_start(room.views[1].blocks(StoryId::Body)).unwrap();
        room.views[1].set_selection(Selection::caret(start));
        room.views[1].insert_text("typed");
        room.sync();
        for (v, host) in room.views.iter_mut().zip(&mut hosts) {
            v.layout(host);
            assert_eq!((v.page_count(), v.find_page_gaps()), (pages, Vec::new()));
        }
        assert_eq!(saved_document(&mut room.views[0]), saved_document(&mut room.views[1]));
        // Undo takes back only this copy's part.
        assert!(room.views[0].undo());
        room.sync();
        let saved = saved_document(&mut room.views[0]);
        assert!(saved.contains("typed"));
        assert_eq!(saved, saved_document(&mut room.views[1]));
    }
}

// ---- what a fix mustn't take along ----

const PB: &str = r#"<w:r><w:br w:type="page"/></w:r>"#;

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// How often each kind of thing that someone would miss is in a saved document.
fn kept(saved: &str) -> Vec<usize> {
    let marks = ["bookmarkStart", "bookmarkEnd", "commentRangeStart", "commentRangeEnd", "commentReference", "fldCharType", "<w:sdt>"];
    let more = ["<w:tbl>", "<w:sectPr", r#"w:type="column""#, "<w:vanish/>"];
    marks.iter().chain(&more).map(|m| saved.matches(m).count()).chain([saved.split("</w:tbl><w:tbl>").count()]).collect()
}

/// What a saved document says, in order.
fn said(saved: &str) -> Vec<String> {
    let texts = saved.split("<w:t").skip(1).filter_map(|t| t.split_once('>').filter(|t| t.0.is_empty() || t.0.starts_with(' ')));
    texts.filter_map(|t| t.1.split_once("</w:t>")).map(|t| t.0.to_string()).collect()
}

/// A page break with something around it that nothing shows.
fn marked() -> [String; 6] {
    let field = |k: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{k}"/></w:r>"#);
    let code = r#"<w:r><w:instrText xml:space="preserve"> REF here \h </w:instrText></w:r>"#;
    let (begin, middle, end) = (field("begin"), field("separate"), field("end"));
    let comment = r#"<w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>"#;
    let p = |inside: String| format!("<w:p>{inside}</w:p>");
    let mark = |inside: String| format!(r#"<w:bookmarkStart w:id="7" w:name="here"/>{inside}<w:bookmarkEnd w:id="7"/>"#);
    [
        p(format!(r#"<w:commentRangeStart w:id="1"/>{}{PB}{comment}"#, run("Said"))),
        p(mark(format!("{}{PB}", run("Said")))),
        p(mark(format!("{PB}{PB}"))),
        p(format!("{begin}{code}{middle}{}{PB}{end}", run("Said"))),
        p(format!("{begin}{code}{middle}{}", run("One"))) + &p(format!("{}{PB}{end}", run("Said"))),
        p(format!("{}{PB}<w:r><w:rPr><w:vanish/></w:rPr><w:t>Secret</w:t></w:r>", run("Said"))),
    ]
}

#[test]
fn only_the_break_goes_from_a_paragraph_with_more_in_it() {
    for (n, marked) in marked().iter().enumerate() {
        for after in [String::new(), para("Next")] {
            let (mut v, mut host) = open(&format!("{}{marked}{after}", text(3)));
            let before = saved_document(&mut v);
            for gap in v.find_page_gaps().into_iter().filter(|g| g.fixable) {
                assert!(v.close_gap(&mut host, gap.page), "{n}");
                v.layout(&mut host);
                let after = saved_document(&mut v);
                assert_eq!((kept(&after), said(&after)), (kept(&before), said(&before)), "{n}");
                assert!(v.undo());
                v.layout(&mut host);
            }
        }
    }
    // One of them is a button that works.
    let (mut v, mut host) = open(&format!("{}{}", text(3), marked()[1]));
    closes(&mut v, &mut host, 1);
}

#[test]
fn tables_stay_apart() {
    let (v, _) = open(&format!("{}{EMPTY}{}{EMPTY}", table(&[300, 340]), table(&[640])));
    let gaps = v.find_page_gaps();
    assert!(gaps.iter().any(|g| g.page == 1 && g.blank && g.why == Why::EmptyParagraphs && !g.fixable), "{gaps:?}");
}

#[test]
fn what_follows_goes_on_starting_a_page() {
    let starts = r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr></w:p>"#;
    let (mut v, mut host) = open(&format!("{}{starts}{}{}", text(3), EMPTY.repeat(60), para("Next")));
    assert_eq!(v.page_count(), 3);
    assert!(only(&v).fixable && v.close_gap(&mut host, 1));
    v.layout(&mut host);
    assert_eq!(v.page_count(), 2);
}

#[test]
fn a_fix_that_cant_be_made_isnt_offered() {
    let control = r#"<w:sdt><w:sdtPr><w:alias w:val="Name"/><w:tag w:val="name"/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#;
    let column = r#"<w:p><w:r><w:br w:type="column"/></w:r></w:p>"#;
    let bodies = [
        // All there is, a control with nothing typed in it, and column breaks.
        BREAK.to_string(),
        format!("{}{}{control}{EMPTY}", text(3), EMPTY.repeat(60)),
        format!("{}{column}{EMPTY}", text(3)),
        format!("{}{column}{BREAK}{}", text(3), para("Next")),
    ];
    for body in bodies {
        let (v, _) = open(&body);
        assert!(v.page_count() > 1 && v.find_page_gaps().iter().all(|g| !g.fixable), "{body}");
    }
    // The line after this break has no room above it, for the space between the two.
    let spaced = format!(r#"<w:p><w:pPr><w:spacing w:after="400"/></w:pPr>{}{PB}</w:p>{EMPTY}"#, run("Said"));
    let (v, _) = open(&format!("{}{spaced}", table(&[300, 315])));
    assert_eq!((only(&v).why, only(&v).fixable), (Why::PageBreak, false));
    // A line on a grid can't be made small.
    let grid = LETTER.replace("</w:sectPr>", r#"<w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>"#);
    let (v, _) = laid_out(&markup(&format!("{}{EMPTY}", table(&[300, 340])), Some(&grid)));
    assert_eq!((only(&v).why, only(&v).fixable), (Why::AfterTable, false));
}

#[test]
fn a_last_section_with_nothing_in_it() {
    let (v, _) = open(&format!("{}{}{EMPTY}", text(3), section("nextPage")));
    let gap = only(&v);
    assert_eq!((gap.page, gap.blank, gap.why, gap.fixable, gap.path), (1, true, Why::NewSection, false, vec![1]));
}

#[test]
fn a_last_section_that_found_no_room_on_the_page_it_shares() {
    let goes_on = LETTER.replace("<w:sectPr>", r#"<w:sectPr><w:type w:val="continuous"/>"#);
    for (rows, pages) in [([300, 300], 1), ([300, 330], 2)] {
        let (v, _) = laid_out(&markup(&format!("{}{}{EMPTY}", table(&rows), section("nextPage")), Some(&goes_on)));
        assert_eq!((v.page_count(), v.find_page_gaps()), (pages, Vec::new()));
    }
}

#[test]
fn tracked_changes_nobody_has_settled_stay() {
    let who = r#"w:id="9" w:author="Ada" w:date="2026-12-01T10:00:00Z""#;
    let empties = EMPTY.repeat(60);
    let bodies = [
        format!("{empties}<w:p><w:pPr><w:rPr><w:del {who}/></w:rPr></w:pPr></w:p>"),
        format!("{empties}<w:p><w:pPr><w:rPr><w:ins {who}/></w:rPr></w:pPr></w:p>"),
        format!(r#"{empties}<w:p><w:del {who}><w:r><w:delText xml:space="preserve">  </w:delText></w:r></w:del></w:p>"#),
        format!("<w:p>{}<w:ins {who}>{PB}</w:ins></w:p>", run("Said")),
        format!("<w:p><w:del {who}>{PB}</w:del></w:p>"),
    ];
    for body in bodies {
        let (v, _) = open(&format!("{}{body}{EMPTY}", text(4)));
        let gaps = v.find_page_gaps();
        assert!(gaps.iter().any(|g| g.blank) && gaps.iter().all(|g| !g.fixable), "{gaps:?}\n{body}");
    }
}

#[test]
fn a_long_table_is_looked_at_once() {
    let (v, _) = open(&format!("{}{}", table(&[20; 2000]), text(3)));
    assert!(v.page_count() > 50);
    assert_eq!(v.find_page_gaps(), []);
}

/// The page each numbered paragraph starts on.
fn places(v: &WordView) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for (i, page) in v.pages.iter().enumerate() {
        for part in page.parts() {
            for b in &v.sections[part.section].flow.blocks {
                let BlockBox::Para(p) = b else { continue };
                let Some(at) = p.spec.text.find('#') else { continue };
                // (By the line its number is on, as a break can come before that.)
                let y = p.y + p.layout.lines[p.layout.line_of(at as u32, false)].top;
                if y >= part.top - 0.01 && y < part.bottom - 0.01 {
                    out.push((p.spec.text[at..].chars().take_while(|c| !c.is_whitespace()).collect(), i));
                }
            }
        }
    }
    out
}

/// Every button, in documents made up of what causes gaps and what can be lost: the page goes, all else stays where it
/// was, and one undo takes it back.
#[test]
fn random_documents_lose_only_the_gap() {
    let fixed = std::sync::atomic::AtomicUsize::new(0);
    super::layout_tests::on_seeds((1..=400).map(|s| (s, false)).collect(), |seed, _| {
        let mut next = super::layout_tests::random(seed);
        let (mut body, mut n) = (String::new(), 0);
        for _ in 0..4 + next(9) {
            n += 1;
            let lines = 1 + next(50) as usize;
            let number = |p: String| p.replacen("abcdefghij", &format!("#{n}"), 1);
            body += &match next(18) {
                0 | 1 => number(text(lines)),
                2 => number(styled("<w:keepNext/>", 1 + lines / 4)),
                3 => number(styled("<w:keepLines/>", lines)),
                4 => number(styled("<w:pageBreakBefore/>", 2)),
                5 | 6 => BREAK.to_string(),
                7 => EMPTY.to_string(),
                8 => EMPTY.repeat(lines * 2),
                9 => table(&[300, 300 + lines as u32]),
                10 => table(&[200 + lines as u32]) + EMPTY,
                11 => section("nextPage"),
                12 => r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr></w:p>"#.to_string(),
                13 => format!("<w:p>{}{PB}{}</w:p>", run(&format!("#{n}")), run("more")),
                14 => format!("<w:p>{PB}{}</w:p>", run(&format!("#{n}"))),
                15 => format!("<w:p>{}{}</w:p>", run(&format!("#{n}")), r#"<w:r><w:br/></w:r>"#.repeat(next(4) as usize) + PB),
                16 => r#"<w:sdt><w:sdtPr><w:tag w:val="name"/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#.to_string(),
                _ => marked()[next(6) as usize].clone(),
            };
        }
        let (mut v, mut host) = open(&(body.clone() + EMPTY));
        let (before, pages, was) = (saved_document(&mut v), v.page_count(), places(&v));
        let gaps = v.find_page_gaps();
        for gap in gaps.iter().filter(|g| g.fixable) {
            assert!(v.close_gap(&mut host, gap.page), "{gap:?}\n{body}");
            v.layout(&mut host);
            let (after, now) = (saved_document(&mut v), places(&v));
            assert_eq!((kept(&after), said(&after)), (kept(&before), said(&before)), "{gap:?}\n{body}");
            if gap.blank {
                // (A blank page before it can go with it.)
                let two = gaps.iter().any(|g| g.blank && g.page + 1 == gap.page) && v.page_count() + 2 == pages;
                let gone = if two { 2 } else { 1 };
                let want: Vec<_> = was.iter().map(|(t, p)| (t.clone(), if *p > gap.page { p - gone } else { *p })).collect();
                assert_eq!((v.page_count(), now), (pages - gone, want), "{gap:?}\n{body}");
            } else {
                let same = v.find_page_gaps().into_iter().any(|g| (g.page, g.why, &g.path) == (gap.page, gap.why, &gap.path));
                assert!(!same, "{gap:?}\n{body}");
            }
            assert!(v.undo());
            v.layout(&mut host);
            assert_eq!((saved_document(&mut v), v.page_count()), (before.clone(), pages), "{gap:?}\n{body}");
            fixed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    // (Enough of them have a button for this to say something.)
    assert!(fixed.into_inner() > 100);
}
