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
