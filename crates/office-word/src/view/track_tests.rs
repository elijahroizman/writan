//! Recording tracked changes: marking edits, saving them as Word does, undo, and showing them.

use office_core::model::{Block, Body, Document, Paragraph};
use office_core::{Compiler, Kind};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::*;
use crate::{NoteKind, RevisionKind, Words};

fn doc_bytes(paras: &[&str]) -> Vec<u8> {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
    Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap()
}

fn part(bytes: &[u8], name: &str) -> String {
    let pkg = office_core::opc::Package::read(bytes).unwrap();
    pkg.part(name).map(|b| String::from_utf8(b.to_vec()).unwrap()).unwrap_or_default()
}

/// A view of `paras` with tracking on, as Ann, at a fixed time.
fn tracked(paras: &[&str]) -> WordView {
    let mut v = WordView::open(&doc_bytes(paras)).unwrap();
    v.set_tracking(true);
    v.set_author("Ann");
    v.set_now("2026-12-01T09:30:00Z");
    v
}

fn caret(v: &mut WordView, block: u32, offset: u32) {
    v.set_selection(Selection::caret(Pos::new(Path::top(block), offset)));
}

fn select(v: &mut WordView, block: u32, from: u32, to: u32) {
    v.set_selection(Selection { anchor: Pos::new(Path::top(block), from), focus: Pos::new(Path::top(block), to) });
}

/// Each paragraph's text, with inserted text in `[+ ]` and deleted text in `[- ]`.
fn marked(v: &WordView) -> Vec<String> {
    v.body()
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => p
                .runs()
                .map(|r| match (&r.tracked.inserted, &r.tracked.deleted) {
                    (_, Some(_)) => format!("[-{}]", r.text),
                    (Some(_), None) => format!("[+{}]", r.text),
                    _ => r.text.clone(),
                })
                .collect(),
            _ => "[block]".into(),
        })
        .collect()
}

fn kinds(v: &WordView) -> Vec<(RevisionKind, String, String)> {
    v.revisions().into_iter().map(|r| (r.kind, r.author, r.text)).collect()
}

#[test]
fn typing_with_tracking_on_marks_the_text_inserted() {
    let mut v = tracked(&["Payment is due on delivery."]);
    caret(&mut v, 0, 15);
    for c in ["i", "n", " ", "f", "u", "l", "l", " "] {
        v.insert_text(c);
    }
    assert_eq!(marked(&v), vec!["Payment is due [+in full ]on delivery."]);
    // One change, however many keys it took.
    assert_eq!(kinds(&v), vec![(RevisionKind::Insertion, "Ann".into(), "in full ".into())]);
    let r = &v.revisions()[0];
    assert_eq!(r.date.as_deref(), Some("2026-12-01T09:30:00Z"));

    // Saved as Word marks it, and read back the same.
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "word/document.xml");
    assert!(
        xml.contains(
            r#"<w:ins w:id="1" w:author="Ann" w:date="2026-12-01T09:30:00Z"><w:r><w:t xml:space="preserve">in full </w:t></w:r></w:ins>"#
        ),
        "{xml}"
    );
    let settings = part(&bytes, "word/settings.xml");
    assert!(settings.contains("<w:trackRevisions/>"), "{settings}");
    let again = WordView::open(&bytes).unwrap();
    assert!(again.tracking());
    assert_eq!(marked(&again), marked(&v));
    assert_eq!(kinds(&again), kinds(&v));
}

#[test]
fn deleting_with_tracking_on_keeps_the_text_marked_deleted() {
    let mut v = tracked(&["within 30 days"]);
    // Backspace twice after "30": the caret moves back over the deleted text.
    caret(&mut v, 0, 9);
    v.backspace(false);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["within [-30] days"]);
    assert_eq!(v.selection().focus.offset, 7);
    assert_eq!(kinds(&v), vec![(RevisionKind::Deletion, "Ann".into(), "30".into())]);
    // Typing there is an insertion beside the deletion.
    v.insert_text("1");
    v.insert_text("4");
    assert_eq!(marked(&v), vec!["within [+14][-30] days"]);

    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(
        xml.contains(r#"<w:del w:id="1" w:author="Ann" w:date="2026-12-01T09:30:00Z"><w:r><w:delText>30</w:delText></w:r></w:del>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<w:ins w:id="2" w:author="Ann""#), "{xml}");

    // Delete moves past text it marks; a selection typed over is deleted, then typed after.
    let mut v = tracked(&["one two three"]);
    caret(&mut v, 0, 4);
    v.delete_forward(true);
    assert_eq!(marked(&v), vec!["one [-two] three"]);
    assert_eq!(v.selection().focus.offset, 7);
    select(&mut v, 0, 8, 13);
    v.insert_text("4");
    assert_eq!(marked(&v), vec!["one [-two] [-three][+4]"]);
}

#[test]
fn deleting_text_you_inserted_removes_it() {
    let mut v = tracked(&["Keep this."]);
    caret(&mut v, 0, 4);
    v.insert_text(" all");
    assert_eq!(marked(&v), vec!["Keep[+ all] this."]);
    v.backspace(false);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["Keep[+ a] this."]);
    // A selection across your insertion and the original text: only the original is marked.
    select(&mut v, 0, 4, 11);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["Keep[- this]."]);
    assert_eq!(v.revisions().len(), 1);

    // Someone else's insertion is marked deleted, not removed.
    let mut v = tracked(&["Text"]);
    v.set_author("Bob");
    caret(&mut v, 0, 4);
    v.insert_text("!");
    v.set_author("Ann");
    caret(&mut v, 0, 5);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["Text[-!]"]);
    let kinds: Vec<_> = v.revisions().into_iter().map(|r| (r.kind, r.author)).collect();
    assert_eq!(kinds, vec![(RevisionKind::Insertion, "Bob".into()), (RevisionKind::Deletion, "Ann".into())]);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(
        xml.contains(r#"w:author="Bob""#) && xml.contains(r#"<w:del w:id="2" w:author="Ann""#) && xml.contains("<w:delText>!</w:delText>"),
        "{xml}"
    );
    // Rejecting Bob's insertion takes it away, deletion and all.
    let bytes = v.save().unwrap();
    let mut again = WordView::open(&bytes).unwrap();
    assert_eq!(again.resolve_revision(0, false), 1);
    assert_eq!(marked(&again), vec!["Text"]);
}

#[test]
fn tracked_edits_undo_and_redo() {
    let mut v = tracked(&["Alpha beta"]);
    caret(&mut v, 0, 5);
    v.insert_text("!");
    select(&mut v, 0, 7, 11);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["Alpha[+!] [-beta]"]);
    assert!(v.undo());
    assert_eq!(marked(&v), vec!["Alpha[+!] beta"]);
    assert!(v.undo());
    assert_eq!(marked(&v), vec!["Alpha beta"]);
    assert!(v.redo());
    assert!(v.redo());
    assert_eq!(marked(&v), vec!["Alpha[+!] [-beta]"]);
    assert_eq!(v.revisions().len(), 2);
}

#[test]
fn new_changes_are_accepted_and_rejected_one_at_a_time() {
    let mut v = tracked(&["Alpha beta gamma"]);
    caret(&mut v, 0, 5);
    v.insert_text(" one");
    select(&mut v, 0, 10, 15);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["Alpha[+ one] [-beta ]gamma"]);
    let before = v.revisions();
    assert_eq!(before.len(), 2);
    // Reject the deletion: the text is back, the insertion stays.
    assert_eq!(v.resolve_revision(1, false), 1);
    assert_eq!(marked(&v), vec!["Alpha[+ one] beta gamma"]);
    // Accept the insertion.
    assert_eq!(v.resolve_revision(0, true), 1);
    assert_eq!(marked(&v), vec!["Alpha one beta gamma"]);
    assert!(v.revisions().is_empty());
    assert!(v.undo());
    assert!(v.undo());
    assert_eq!(v.revisions(), before);
    // Accept all and reject all take both.
    assert_eq!(v.resolve_revisions(true), 2);
    assert_eq!(marked(&v), vec!["Alpha one gamma"]);
    assert!(v.undo());
    assert_eq!(v.resolve_revisions(false), 2);
    assert_eq!(marked(&v), vec!["Alpha beta gamma"]);
}

#[test]
fn formatting_with_tracking_on_records_the_old_formatting() {
    let mut v = tracked(&["Either party may end it."]);
    select(&mut v, 0, 0, 12);
    v.toggle(Toggle::Bold);
    assert_eq!(kinds(&v), vec![(RevisionKind::Formatting, "Ann".into(), String::new())]);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(
        xml.contains(
            r#"<w:rPr><w:b/><w:bCs/><w:rPrChange w:id="1" w:author="Ann" w:date="2026-12-01T09:30:00Z"><w:rPr/></w:rPrChange></w:rPr>"#
        ),
        "{xml}"
    );
    // Formatting again keeps the first record of what it was.
    v.toggle(Toggle::Italic);
    assert_eq!(v.revisions().len(), 1);
    // Rejecting puts the old formatting back.
    assert_eq!(v.resolve_revision(0, false), 1);
    let p = match &v.body()[0] {
        Block::Paragraph(p) => p.clone(),
        _ => unreachable!(),
    };
    assert!(p.runs().all(|r| r.props.bold.is_none() && r.props.italic.is_none()), "{p:?}");
    // Your own inserted text needs no record when you format it.
    let mut v = tracked(&["Text"]);
    caret(&mut v, 0, 4);
    v.insert_text(" more");
    select(&mut v, 0, 4, 9);
    v.toggle(Toggle::Bold);
    assert_eq!(kinds(&v), vec![(RevisionKind::Insertion, "Ann".into(), " more".into())]);
}

#[test]
fn enter_and_joining_paragraphs_are_tracked() {
    let mut v = tracked(&["One two"]);
    caret(&mut v, 0, 3);
    v.enter();
    assert_eq!(marked(&v), vec!["One", " two"]);
    assert_eq!(kinds(&v), vec![(RevisionKind::Paragraph, "Ann".into(), String::new())]);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(xml.contains(r#"<w:pPr><w:rPr><w:ins w:id="1" w:author="Ann" w:date="2026-12-01T09:30:00Z"/></w:rPr></w:pPr>"#), "{xml}");
    // Backspace at the start of the second takes your own paragraph mark away.
    v.backspace(false);
    assert_eq!(marked(&v), vec!["One two"]);
    assert!(v.revisions().is_empty());

    // Someone else's paragraph mark is marked deleted; accepting joins the paragraphs.
    let mut v = tracked(&["One", "two"]);
    caret(&mut v, 1, 0);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["One", "two"]);
    assert_eq!(kinds(&v), vec![(RevisionKind::Paragraph, "Ann".into(), String::new())]);
    assert_eq!(v.resolve_revisions(true), 1);
    assert_eq!(marked(&v), vec!["Onetwo"]);

    // Deleting across paragraphs marks the text and the marks between.
    let mut v = tracked(&["Alpha", "Beta", "Gamma"]);
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 2), focus: Pos::new(Path::top(2), 2) });
    v.delete_forward(false);
    assert_eq!(marked(&v), vec!["Al[-pha]", "[-Beta]", "[-Ga]mma"]);
    assert_eq!(v.selection().focus, Pos::new(Path::top(2), 2));
    // Three stretches of text and two paragraph marks.
    assert_eq!(v.resolve_revisions(true), 5);
    assert_eq!(marked(&v), vec!["Almma"]);

    // Typing paragraphs marks them all.
    let mut v = tracked(&["End"]);
    caret(&mut v, 0, 3);
    v.paste("\nNew line", None);
    assert_eq!(marked(&v), vec!["End", "[+New line]"]);
    assert_eq!(v.revisions().iter().map(|r| r.kind).collect::<Vec<_>>(), vec![RevisionKind::Paragraph, RevisionKind::Insertion]);
    assert_eq!(v.resolve_revisions(false), 2);
    assert_eq!(marked(&v), vec!["End"]);
}

#[test]
fn edits_with_tracking_off_are_not_marked() {
    let mut v = tracked(&["Text"]);
    caret(&mut v, 0, 4);
    v.insert_text(" new");
    v.set_tracking(false);
    // Typing inside someone's insertion with tracking off is plain text.
    caret(&mut v, 0, 6);
    v.insert_text("X");
    assert_eq!(marked(&v), vec!["Text[+ n]X[+ew]"]);
    v.backspace(false);
    select(&mut v, 0, 0, 2);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["xt[+ new]"]);
    let settings = part(&v.save().unwrap(), "word/settings.xml");
    assert!(!settings.contains("trackRevisions"), "{settings}");
}

#[test]
fn the_tracking_setting_is_read_and_saving_it_marks_the_document_changed() {
    let mut v = WordView::open(&doc_bytes(&["Text"])).unwrap();
    assert!(!v.tracking());
    v.set_tracking(true);
    assert!(v.is_dirty());
    let bytes = v.save().unwrap();
    v.mark_saved();
    assert!(!v.is_dirty());
    let settings = part(&bytes, "word/settings.xml");
    assert_eq!(settings.matches("trackRevisions").count(), 1, "{settings}");
    // Before the settings that come after it in Word's schema.
    if let (Some(a), Some(b)) = (settings.find("trackRevisions"), settings.find("defaultTabStop")) {
        assert!(a < b, "{settings}");
    }
    let mut again = WordView::open(&bytes).unwrap();
    assert!(again.tracking());
    again.set_tracking(false);
    assert!(!WordView::open(&again.save().unwrap()).unwrap().tracking());
}

#[test]
fn copying_leaves_tracked_deletions_out() {
    let mut v = tracked(&["one two three"]);
    select(&mut v, 0, 4, 8);
    v.backspace(false);
    select(&mut v, 0, 0, 13);
    let (text, json) = v.copy();
    assert_eq!(text, "one three");
    assert!(!json.contains("tracked"), "{json}");
}

#[test]
fn marks_show_on_the_page_and_go_with_no_markup() {
    let mut host = FixedMeasurer::default();
    let mut v = tracked(&["Keep old"]);
    select(&mut v, 0, 5, 8);
    v.insert_text("new");
    v.layout(&mut host);
    let page = v.paint(&mut host, 0);
    let texts: Vec<String> = page
        .items
        .iter()
        .filter_map(|i| match i {
            office_engine::display::Item::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.concat().contains("old") && texts.concat().contains("new"), "{texts:?}");
    let bars = page.items.iter().filter(|i| matches!(i, office_engine::display::Item::Line { .. })).count();
    assert_eq!(bars, 1, "a change bar beside the changed line");
    let styles = v.new_styles();
    let deco = |d: &str| styles.iter().any(|s| s.decoration.as_deref().is_some_and(|x| x.contains(d)));
    assert!(deco("line-through"), "deleted text is struck through");
    assert!(deco("underline"), "inserted text is underlined");

    v.show_markup(false);
    v.layout(&mut host);
    let page = v.paint(&mut host, 0);
    let texts: String = page
        .items
        .iter()
        .filter_map(|i| match i {
            office_engine::display::Item::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(!texts.contains("old") && texts.contains("new"), "{texts}");
    assert!(!page.items.iter().any(|i| matches!(i, office_engine::display::Item::Line { .. })));
}

#[test]
fn selecting_a_revision_goes_to_its_text() {
    let mut v = tracked(&["First", "Second paragraph"]);
    caret(&mut v, 1, 7);
    v.insert_text("long ");
    caret(&mut v, 0, 0);
    assert!(v.select_revision(0));
    let sel = v.selection().clone();
    assert_eq!((sel.anchor, sel.focus), (Pos::new(Path::top(1), 7), Pos::new(Path::top(1), 12)));
    assert!(!v.select_revision(5));
}

fn markup_bytes(body: &str) -> Vec<u8> {
    let bytes = doc_bytes(&[]);
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let text = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let text = text.replacen("<w:body>", &format!("<w:body>{body}"), 1);
    pkg.replace("word/document.xml", text.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

/// Every `w:id` on a revision element in some saved markup.
fn revision_ids(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tag in ["<w:ins ", "<w:del ", "<w:rPrChange "] {
        for (at, _) in xml.match_indices(tag) {
            let rest = &xml[at..];
            if let Some(i) = rest.find("w:id=\"") {
                let rest = &rest[i + 6..];
                out.push(rest[..rest.find('"').unwrap()].to_string());
            }
        }
    }
    out
}

#[test]
fn every_revision_element_has_its_own_id() {
    let mut v = tracked(&["Alpha", "Beta", "Gamma"]);
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 2), focus: Pos::new(Path::top(2), 2) });
    v.delete_forward(false);
    select(&mut v, 2, 3, 5);
    v.toggle(Toggle::Bold);
    caret(&mut v, 2, 0);
    v.insert_text("x");
    let xml = part(&v.save().unwrap(), "word/document.xml");
    let mut ids = revision_ids(&xml);
    assert_eq!(ids.len(), 7, "{xml}");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 7, "{xml}");
}

#[test]
fn accepting_a_change_leaves_links_elsewhere_as_they_were() {
    let body = r#"<w:p><w:hyperlink w:anchor="top" w:tgtFrame="_blank"><w:r><w:t>link</w:t></w:r></w:hyperlink></w:p><w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="5" w:author="Ann"><w:rPr/></w:rPrChange></w:rPr><w:t>bold</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    assert_eq!(v.resolve_revision(0, true), 1);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(xml.contains(r#"w:tgtFrame="_blank""#) && !xml.contains("rPrChange"), "{xml}");
    assert!(v.undo());
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(xml.contains(r#"w:tgtFrame="_blank""#) && xml.contains("rPrChange"), "{xml}");
}

#[test]
fn tracked_edits_inside_a_link_survive_saving() {
    let body = r#"<w:p><w:hyperlink w:anchor="top"><w:r><w:t>linked</w:t></w:r></w:hyperlink></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.set_tracking(true);
    v.set_author("Ann");
    select(&mut v, 0, 1, 3);
    v.backspace(false);
    assert_eq!(v.revisions().len(), 1);
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "word/document.xml");
    assert!(xml.contains("<w:hyperlink") && xml.contains("<w:delText>in</w:delText>"), "{xml}");
    let mut again = WordView::open(&bytes).unwrap();
    assert_eq!(kinds(&again), vec![(RevisionKind::Deletion, "Ann".into(), "in".into())]);
    assert_eq!(again.resolve_revision(0, true), 1);
    assert_eq!(marked(&again), vec!["lked"]);
    let xml = part(&again.save().unwrap(), "word/document.xml");
    assert!(xml.contains(r#"<w:hyperlink w:anchor="top"><w:r><w:t>l</w:t></w:r><w:r><w:t>ked</w:t></w:r></w:hyperlink>"#), "{xml}");
}

#[test]
fn rejecting_paragraph_marks_puts_the_paragraphs_back() {
    // Bob splits a paragraph; Ann deletes the mark Bob inserted. Rejecting everything leaves
    // the one paragraph it was.
    let mut v = tracked(&["Original"]);
    v.set_author("Bob");
    caret(&mut v, 0, 3);
    v.enter();
    v.set_author("Ann");
    caret(&mut v, 1, 0);
    v.backspace(false);
    assert_eq!(marked(&v), vec!["Ori", "ginal"]);
    assert_eq!(v.revisions().len(), 2);
    v.resolve_revisions(false);
    assert_eq!(marked(&v), vec!["Original"]);
    // Accepting everything joins them too: the mark was inserted, then deleted.
    assert!(v.undo());
    v.resolve_revisions(true);
    assert_eq!(marked(&v), vec!["Original"]);

    // Enter after a heading, rejected: the heading stays a heading.
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.set_tracking(true);
    caret(&mut v, 0, 5);
    v.enter();
    v.insert_text("Body");
    v.resolve_revisions(false);
    assert_eq!(marked(&v), vec!["Title"]);
    let Block::Paragraph(p) = &v.body()[0] else { unreachable!() };
    assert_eq!(p.props.style.as_deref(), Some("Heading1"));
}

#[test]
fn rejecting_bold_takes_it_off_the_paragraph_mark_too() {
    let mut v = tracked(&["abc"]);
    select(&mut v, 0, 0, 3);
    v.toggle(Toggle::Bold);
    v.resolve_revisions(false);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(!xml.contains("<w:b/>"), "{xml}");
}

#[test]
fn pasting_copied_changes_pastes_plain_text() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">Keep </w:t></w:r><w:ins w:id="7" w:author="Bob"><w:bookmarkStart w:id="0" w:name="b"/><w:r><w:t>new</w:t></w:r><w:bookmarkEnd w:id="0"/></w:ins><w:r><w:rPr><w:b/><w:rPrChange w:id="8" w:author="Bob"><w:rPr/></w:rPrChange></w:rPr><w:t>bold</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    assert_eq!(v.revisions().len(), 2);
    select(&mut v, 0, 0, 12);
    let (text, json) = v.copy();
    caret(&mut v, 0, 0);
    v.paste(&text, Some(&json));
    assert_eq!(v.revisions().len(), 2, "{:?}", v.revisions());
}

#[test]
fn accepting_a_change_keeps_a_link_whose_run_has_a_change_of_its_own() {
    let body = r#"<w:p><w:hyperlink w:anchor="top" w:tgtFrame="_blank"><w:r><w:rPr><w:i/><w:rPrChange w:id="1" w:author="Ann"><w:rPr/></w:rPrChange></w:rPr><w:t>link</w:t></w:r></w:hyperlink></w:p><w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="5" w:author="Ann"><w:rPr/></w:rPrChange></w:rPr><w:t>bold</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    assert_eq!(v.resolve_revision(1, true), 1);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(xml.contains(r#"w:tgtFrame="_blank""#) && xml.contains(r#"<w:rPrChange w:id="1""#) && !xml.contains(r#"w:id="5""#), "{xml}");
}

#[test]
fn ids_stay_apart_across_links_and_in_the_saved_file() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">plain </w:t></w:r><w:hyperlink w:anchor="top"><w:r><w:t>linked</w:t></w:r></w:hyperlink></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.set_tracking(true);
    v.set_author("Ann");
    select(&mut v, 0, 2, 9);
    v.backspace(false);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    let mut ids = revision_ids(&xml);
    assert_eq!(ids.len(), 2, "{xml}");
    ids.dedup();
    assert_eq!(ids.len(), 2, "{xml}");

    // Two changes that came with one id (two copies picked it at once) are saved apart.
    let body = r#"<w:p><w:ins w:id="4" w:author="Ann"><w:r><w:t>one</w:t></w:r></w:ins></w:p><w:p><w:ins w:id="4" w:author="Bob"><w:r><w:t>two</w:t></w:r></w:ins></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    let xml = part(&v.save().unwrap(), "word/document.xml");
    let ids = revision_ids(&xml);
    assert_eq!(ids.len(), 2, "{xml}");
    assert_ne!(ids[0], ids[1], "{xml}");
}

#[test]
fn rejecting_one_inserted_mark_keeps_the_next() {
    let mut v = tracked(&["ABC"]);
    caret(&mut v, 0, 1);
    v.enter();
    caret(&mut v, 1, 1);
    v.enter();
    assert_eq!(marked(&v), vec!["A", "B", "C"]);
    assert_eq!(v.revisions().len(), 2);
    assert_eq!(v.resolve_revision(0, false), 1);
    assert_eq!(marked(&v), vec!["AB", "C"]);
    assert_eq!(kinds(&v), vec![(RevisionKind::Paragraph, "Ann".into(), String::new())]);
    v.resolve_revisions(false);
    assert_eq!(marked(&v), vec!["ABC"]);
}

#[test]
fn bold_on_an_empty_paragraph_is_tracked() {
    let mut v = tracked(&["Text", ""]);
    caret(&mut v, 1, 0);
    v.toggle(Toggle::Bold);
    assert_eq!(kinds(&v), vec![(RevisionKind::Formatting, "Ann".into(), String::new())]);
    v.resolve_revisions(false);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(!xml.contains("<w:b/>") && !xml.contains("rPrChange"), "{xml}");
}

#[test]
fn pasting_an_insertion_with_markup_inside_pastes_no_changes() {
    let body = r#"<w:p><w:ins w:id="7" w:author="Bob"><w:bookmarkStart w:id="0" w:name="b"/><w:r><w:rPr><w:b/><w:rPrChange w:id="9" w:author="Bob"><w:rPr/></w:rPrChange></w:rPr><w:t>new</w:t></w:r><w:bookmarkEnd w:id="0"/></w:ins></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    let before = v.revisions().len();
    v.select_all();
    let (text, json) = v.copy();
    caret(&mut v, 0, 0);
    v.paste(&text, Some(&json));
    assert_eq!(v.revisions().len(), before, "{:?}", v.revisions());
}

#[test]
fn rejecting_an_inserted_mark_beside_other_paragraph_changes() {
    // An inserted mark on a paragraph with its own property change, then a paragraph whose
    // mark is deleted: rejecting the insertion leaves the other two as they were.
    let body = r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:ins w:id="1" w:author="Ann"/></w:rPr><w:pPrChange w:id="2" w:author="Ann"><w:pPr/></w:pPrChange></w:pPr><w:r><w:t>One</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:del w:id="3" w:author="Bob"/><w:b/><w:rPrChange w:id="4" w:author="Bob"><w:rPr/></w:rPrChange></w:rPr></w:pPr><w:r><w:t>Two</w:t></w:r></w:p><w:p><w:r><w:t>Three</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    let ids = |v: &WordView| v.revisions().into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(ids(&v), vec!["1", "2", "3", "4"]);
    assert_eq!(v.resolve_revision(0, false), 1);
    assert_eq!(marked(&v), vec!["OneTwo", "Three"]);
    // The paragraph change stays; the mark left is Two's, deleted and formatted.
    assert_eq!(ids(&v), vec!["3", "2", "4"]);
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(!xml.contains(r#"<w:ins w:id="1""#) && xml.contains(r#"<w:del w:id="3""#) && xml.contains(r#"<w:rPrChange w:id="4""#), "{xml}");
}

#[test]
fn rejecting_bold_on_an_empty_paragraph_keeps_its_inserted_mark() {
    let mut v = tracked(&["Text"]);
    caret(&mut v, 0, 4);
    v.enter();
    v.toggle(Toggle::Bold);
    let kinds: Vec<_> = v.revisions().into_iter().map(|r| r.kind).collect();
    assert_eq!(kinds, vec![RevisionKind::Paragraph, RevisionKind::Formatting]);
    assert_eq!(v.resolve_revision(1, false), 1);
    assert_eq!(v.revisions().into_iter().map(|r| r.kind).collect::<Vec<_>>(), vec![RevisionKind::Paragraph]);
}

#[test]
fn a_deletion_beside_a_link_takes_no_id_from_across_it() {
    let body = r#"<w:p><w:r><w:t>ABC</w:t></w:r><w:hyperlink w:anchor="top"><w:r><w:t>DEF</w:t></w:r></w:hyperlink></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.set_tracking(true);
    v.set_author("Ann");
    select(&mut v, 0, 5, 6);
    v.backspace(false);
    select(&mut v, 0, 2, 5);
    v.backspace(false);
    let list = v.revisions();
    assert_eq!(list.len(), 3, "{list:?}");
    let mut ids: Vec<_> = list.iter().map(|r| r.id.clone()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3, "{list:?}");
    // Accepting F's deletion leaves C's.
    let f = list.iter().position(|r| r.text == "F").unwrap();
    assert_eq!(v.resolve_revision(f, true), 1);
    assert_eq!(marked(&v), vec!["AB[-C][-DE]"]);
}

#[test]
fn saved_ids_are_apart_as_numbers() {
    let body = r#"<w:p><w:ins w:id="14" w:author="A"><w:r><w:t>a</w:t></w:r></w:ins><w:ins w:id="14" w:author="B"><w:r><w:t>b</w:t></w:r></w:ins><w:ins w:id="014" w:author="C"><w:r><w:t>c</w:t></w:r></w:ins><w:bookmarkStart w:id="15" w:name="x"/><w:bookmarkEnd w:id="15"/></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    let xml = part(&v.save().unwrap(), "word/document.xml");
    let ids: Vec<u64> = revision_ids(&xml).iter().map(|i| i.parse().unwrap()).collect();
    assert_eq!(ids.len(), 3, "{xml}");
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "{xml}");
    assert!(!ids.contains(&15), "{xml}");
}

#[test]
fn deleted_objects_survive_save_and_resolve_independently() {
    let mut v = WordView::open(&doc_bytes(&["AB"])).unwrap();
    caret(&mut v, 0, 1);
    v.insert_image(vec![1, 2, 3], "image/png", 40., 20.);
    v.page_break();
    // Back in one paragraph, so the three objects are next to each other.
    v.backspace(false);
    v.insert_page_field("PAGE");
    v.set_tracking(true);
    select(&mut v, 0, 1, 8);
    v.delete_forward(false);
    assert_eq!(v.revisions().len(), 3);
    assert_eq!(v.selection().focus.offset, 8);
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "word/document.xml");
    assert_eq!(xml.matches("<w:del ").count(), 3, "{xml}");
    assert!(xml.contains("w:drawing") && xml.contains("w:br") && xml.contains("w:delInstrText"), "{xml}");
    let mut v = WordView::open(&bytes).unwrap();
    assert_eq!(v.resolve_revision(1, true), 1);
    assert_eq!(v.resolve_revision(0, false), 1);
    assert_eq!(v.resolve_revision(0, false), 1);
    assert!(v.revisions().is_empty());
    let Block::Paragraph(p) = &v.body()[0] else { panic!() };
    assert!(matches!(p.content[1], Inline::Image(_)));
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(xml.contains("w:instrText") && !xml.contains("w:br") && !xml.contains("w:del"), "{xml}");
}

#[test]
fn paragraph_format_rejection_restores_the_first_properties_and_preserves_text_changes() {
    let mut v = WordView::open(&doc_bytes(&["abc"])).unwrap();
    v.align("right");
    v.set_tracking(true);
    v.align("center");
    v.indent(1);
    v.list(Some(crate::ListKind::Bullets));
    v.insert_text("x");
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "word/document.xml");
    assert_eq!(xml.matches("<w:pPrChange ").count(), 1, "{xml}");
    let mut v = WordView::open(&bytes).unwrap();
    assert_eq!(v.resolve_revision(0, false), 1);
    let Block::Paragraph(p) = &v.body()[0] else { panic!() };
    assert_eq!(p.props.align, Some(office_core::model::Align::Right));
    assert!(p.props.indent_start.is_none() && crate::list_of(&v.doc, p).is_none());
    assert_eq!(v.revisions()[0].text, "x");
}

#[test]
fn tracked_rows_keep_their_cells_until_resolved() {
    let mut v = WordView::open(&doc_bytes(&[""])).unwrap();
    v.insert_table(2, 1);
    v.insert_text("old");
    v.set_tracking(true);
    v.table_op(TableOp::DeleteRow);
    v.table_op(TableOp::InsertRow { below: true });
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "word/document.xml");
    assert!(xml.contains("<w:trPr><w:del ") && xml.contains("<w:trPr><w:ins "), "{xml}");
    let mut v = WordView::open(&bytes).unwrap();
    assert_eq!(v.revisions().len(), 2);
    let mut host = FixedMeasurer::default();
    let visible = |v: &mut WordView, host: &mut FixedMeasurer| {
        let (_, _, html) = v.paint_html(host, 0, "test", &mut |_| None);
        html.contains("old")
    };
    assert!(visible(&mut v, &mut host));
    v.show_markup(false);
    assert!(!visible(&mut v, &mut host));
    assert_eq!(v.resolve_revision(0, false), 1);
    assert!(visible(&mut v, &mut host));
    assert_eq!(v.resolve_revision(0, true), 1);
    assert!(v.revisions().is_empty());
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(xml.contains("old") && xml.matches("<w:tr>").count() == 3, "{xml}");
}

#[test]
fn review_in_headers_footers_and_notes_uses_the_right_story() {
    for kind in ["footnote", "endnote"] {
        let body = format!(r#"<w:p><w:r><w:{kind}Reference w:id="1"/></w:r></w:p>"#);
        let mut v = WordView::open(&super::tests::noted_doc(&body, kind, &[("1", "note")])).unwrap();
        v.set_tracking(true);
        v.insert_text("body");
        v.layout(&mut FixedMeasurer::default());
        for (story, text) in [(StoryKind::Header, "head"), (StoryKind::Footer, "foot")] {
            assert!(v.edit_header_footer(0, story));
            v.insert_text(text);
            v.exit_header_footer();
        }
        v.story = StoryId::Note(0);
        select(&mut v, 0, 0, 8);
        v.backspace(false);
        let bytes = v.save().unwrap();
        let relationships = part(&bytes, "word/_rels/document.xml.rels");
        for name in ["header", "footer"] {
            let uri = office_core::opc::rels::kind::uri(name);
            assert!(relationships.contains(&format!("Type=\"{uri}\"")), "{relationships}");
        }
        let xml = part(&bytes, &format!("word/{kind}s.xml"));
        assert!(xml.contains("<w:delText") && xml.find(&format!("<w:{kind}Ref")).unwrap() < xml.find("<w:del ").unwrap(), "{xml}");
        let mut v = WordView::open(&bytes).unwrap();
        assert_eq!(v.revisions().iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["body", "head", "foot", " note"]);
        assert!(v.select_revision(2));
        assert_eq!(v.editing_header_footer(), Some(StoryKind::Footer));
        assert_eq!(v.resolve_revision(1, false), 1);
        assert_eq!(v.resolve_revisions(true), 3);
        assert!(v.revisions().is_empty());
        assert!(v.undo());
        assert_eq!(v.revisions().len(), 3);
        assert!(v.redo());
        let bytes = v.save().unwrap();
        assert!(WordView::open(&bytes).unwrap().revisions().is_empty());
        assert!(part(&bytes, &format!("word/{kind}s.xml")).contains(&format!("<w:{kind}Ref")));
    }
}

#[test]
fn selecting_either_end_of_a_move_resolves_only_its_named_pair() {
    let half = |side: &str, name: &str, id: u32, text: &str| {
        format!(
            r#"<w:move{side}RangeStart w:id="{id}" w:name="{name}" w:author="A" w:date="2026-01-01T00:00:00Z"/><w:move{side} w:id="{}" w:author="A"><w:r><w:t>{text}</w:t></w:r></w:move{side}><w:move{side}RangeEnd w:id="{id}"/>"#,
            id + 1
        )
    };
    let body = format!(
        "<w:p>{}{}<w:r><w:t>middle</w:t></w:r>{}{}</w:p>",
        half("From", "x", 1, "X"),
        half("From", "y", 3, "Y"),
        half("To", "y", 5, "Y"),
        half("To", "x", 7, "X")
    );
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    assert_eq!(v.resolve_revision(3, false), 2);
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "word/document.xml");
    assert!(!xml.contains("w:name=\"x\"") && xml.contains("w:name=\"y\""), "{xml}");
    let mut v = WordView::open(&bytes).unwrap();
    assert_eq!(v.resolve_revision(0, true), 2);
    assert_eq!(marked(&v), ["XmiddleY"]);
    assert!(!part(&v.save().unwrap(), "word/document.xml").contains("w:move"));
}

#[test]
fn a_new_table_tracks_each_row_and_keeps_the_caret_in_the_first_cell() {
    let mut v = tracked(&["After"]);
    v.insert_table(2, 2);
    assert_eq!(v.revisions().len(), 2);
    assert_eq!(v.table_at_caret().unwrap().1, 0);
    v.table_op(TableOp::DeleteRow);
    assert_eq!(v.revisions().len(), 1);
    assert_eq!(v.resolve_revision(0, false), 1);
    assert_eq!(marked(&v), ["After"]);
}

#[test]
fn accepting_header_formatting_saves_even_when_only_the_revision_mark_changed() {
    let mut v = tracked(&["Body"]);
    v.layout(&mut FixedMeasurer::default());
    assert!(v.edit_header_footer(0, StoryKind::Header));
    v.align("center");
    v.insert_page_field("PAGE");
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(v.revisions().len(), 2);
    assert_eq!(v.resolve_revision(0, true), 1);
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "word/header1.xml");
    assert!(xml.contains("center") && !xml.contains("pPrChange") && xml.contains("instrText"), "{xml}");
    let mut v = WordView::open(&bytes).unwrap();
    assert_eq!(v.resolve_revision(0, false), 1);
    assert!(!part(&v.save().unwrap(), "word/header1.xml").contains("instrText"));
}

#[test]
fn moving_whole_paragraphs_resolves_their_marks() {
    let side = |kind: &str, id: u32| {
        // Word can end a move on either side of the paragraph boundary.
        let end = format!(r#"<w:{kind}RangeEnd w:id="{id}"/>"#);
        let boundary = if kind == "moveFrom" { format!("{end}</w:p><w:p>") } else { format!("</w:p><w:p>{end}") };
        format!(
            r#"
        <w:p><w:pPr><w:rPr><w:{kind} w:id="{}" w:author="A"/></w:rPr></w:pPr>
        <w:{kind}RangeStart w:id="{id}" w:name="pair" w:author="A" w:date="2026-01-01T00:00:00Z"/>
        <w:{kind} w:id="{}" w:author="A"><w:r><w:t>Moved</w:t></w:r></w:{kind}>{boundary}<w:r><w:t>Next</w:t></w:r></w:p>"#,
            id + 1,
            id + 2
        )
    };
    let body = format!("{}{}", side("moveFrom", 1), side("moveTo", 4));
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    assert_eq!(v.resolve_revision(0, true), 4);
    assert_eq!(marked(&v), ["Next", "Moved", "Next"]);
    assert!(!part(&v.save().unwrap(), "word/document.xml").contains("w:move"));
    assert!(v.undo());
    assert_eq!(v.resolve_revision(1, false), 4);
    assert_eq!(marked(&v), ["Moved", "Next", "Next"]);
}

#[test]
fn rejecting_a_table_rejoins_the_paragraph_it_split() {
    for offset in [2, 5] {
        let mut v = tracked(&["After"]);
        caret(&mut v, 0, offset);
        v.insert_table(1, 1);
        assert!(v.table_at_caret().is_some());
        let bytes = v.save().unwrap();
        let mut v = WordView::open(&bytes).unwrap();
        v.resolve_revisions(false);
        assert_eq!(marked(&v), ["After"]);
    }
}

#[test]
fn a_pasted_table_tracks_its_rows() {
    let mut source = tracked(&[""]);
    source.insert_table(2, 1);
    source.insert_text("Contents");
    let json = serde_json::to_string(&source.body()[..1]).unwrap();
    let mut v = tracked(&["After"]);
    caret(&mut v, 0, 2);
    v.paste("", Some(&json));
    assert_eq!(v.revisions().iter().filter(|r| r.kind == RevisionKind::Row).count(), 2);
    v.resolve_revisions(false);
    assert_eq!(marked(&v), ["After"]);
}

#[test]
fn reviewing_the_only_row_assigns_the_replacement_paragraph_id_before_redo() {
    let body = r#"<w:tbl><w:tblGrid><w:gridCol w:w="2400"/></w:tblGrid><w:tr>
        <w:trPr><w:del w:id="1" w:author="Ann"/></w:trPr><w:tc><w:p/></w:tc></w:tr></w:tbl>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    assert_eq!(v.resolve_revision(0, true), 1);
    let after = v.paragraph_states();
    assert_eq!(after.len(), 1);
    assert!(v.undo());
    assert!(v.redo());
    assert_eq!(v.paragraph_states(), after);
}

/// Watches `revisions_version` against a fresh `revisions()` after each step.
struct Watch {
    version: u64,
    list: Vec<crate::Revision>,
}

impl Watch {
    fn new(v: &mut WordView) -> Watch {
        Watch { version: v.revisions_version(), list: v.revisions() }
    }

    /// Checks the version went up if the list changed; returns whether the version went up.
    fn step(&mut self, v: &mut WordView, what: &str) -> bool {
        let list = v.revisions();
        let version = v.revisions_version();
        if list != self.list {
            assert_ne!(version, self.version, "{what}: the list changed but the version stayed");
        }
        let bumped = version != self.version;
        (self.version, self.list) = (version, list);
        bumped
    }

    fn same(&mut self, v: &mut WordView, what: &str) {
        assert!(!self.step(v, what), "{what}: the version went up though nothing tracked changed");
    }

    fn changed(&mut self, v: &mut WordView, what: &str) {
        assert!(self.step(v, what), "{what}: the version should have gone up");
    }
}

#[test]
fn revisions_version_stays_while_a_document_without_changes_is_edited() {
    let mut v = WordView::open(&doc_bytes(&["Alpha beta", "Gamma delta"])).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    let mut w = Watch::new(&mut v);
    caret(&mut v, 0, 5);
    w.same(&mut v, "caret");
    for c in ["x", "y", "z"] {
        v.insert_text(c);
        v.layout(&mut host);
        w.same(&mut v, "typing");
    }
    select(&mut v, 1, 0, 5);
    w.same(&mut v, "selecting");
    v.toggle(Toggle::Bold);
    w.same(&mut v, "bold");
    v.backspace(false);
    w.same(&mut v, "deleting");
    v.enter();
    w.same(&mut v, "enter");
    v.paste("one\ntwo", None);
    w.same(&mut v, "paste");
    assert!(v.undo());
    w.same(&mut v, "undo");
    assert!(v.redo());
    w.same(&mut v, "redo");
    v.layout(&mut host);
    w.same(&mut v, "layout");
    assert!(v.revisions().is_empty());
}

#[test]
fn revisions_version_follows_every_change_to_tracked_changes() {
    let mut v = tracked(&["Alpha beta gamma", "Second paragraph", "Third"]);
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    let mut w = Watch::new(&mut v);

    // Tracked typing, deleting and formatting.
    caret(&mut v, 0, 5);
    v.insert_text(" one");
    w.changed(&mut v, "tracked insert");
    v.insert_text("!");
    w.changed(&mut v, "typing more into the insertion");
    select(&mut v, 0, 11, 16);
    v.backspace(false);
    w.changed(&mut v, "tracked delete");
    select(&mut v, 1, 0, 6);
    v.toggle(Toggle::Bold);
    w.changed(&mut v, "tracked bold");
    caret(&mut v, 2, 5);
    v.paste("pasted", None);
    w.changed(&mut v, "tracked paste");
    v.enter();
    w.changed(&mut v, "tracked enter");
    v.layout(&mut host);
    w.same(&mut v, "layout");

    // Caret moves, selections and showing markup leave it.
    caret(&mut v, 1, 2);
    w.same(&mut v, "caret");
    select(&mut v, 0, 0, 3);
    w.same(&mut v, "selection");
    v.show_markup(false);
    w.same(&mut v, "no markup");
    v.show_markup(true);
    w.same(&mut v, "all markup");

    // Tracking off: edits away from any change, even in a paragraph holding one, leave it.
    v.set_tracking(false);
    w.same(&mut v, "tracking off");
    caret(&mut v, 0, 0);
    v.insert_text("Before ");
    w.same(&mut v, "typing before a change in its paragraph");
    caret(&mut v, 1, 16);
    v.insert_text(" end");
    w.same(&mut v, "typing after a change in its paragraph");
    v.backspace(false);
    w.same(&mut v, "deleting untracked text");
    // Typing inside an insertion with tracking off splits it: the list changes.
    let at = v.revisions()[0].text.len() as u32;
    assert_eq!(v.revisions()[0].text, " one!");
    caret(&mut v, 0, 7 + 5 + at / 2);
    v.insert_text("X");
    w.step(&mut v, "typing inside an insertion");
    // Deleting a tracked change's text outright with tracking off.
    select(&mut v, 1, 0, 6);
    v.backspace(false);
    w.step(&mut v, "deleting formatted text");
    v.set_tracking(true);
    w.same(&mut v, "tracking on");

    // Undo and redo of all of it.
    while v.undo() {
        w.step(&mut v, "undo");
    }
    assert!(v.revisions().is_empty());
    while v.redo() {
        w.step(&mut v, "redo");
    }
    assert!(!v.revisions().is_empty());

    // Resolving one, then all, both ways.
    let n = v.revisions().len();
    v.resolve_revision(0, true);
    w.changed(&mut v, "accept one");
    v.resolve_revision(0, false);
    w.changed(&mut v, "reject one");
    assert!(v.undo());
    w.changed(&mut v, "undo reject one");
    v.resolve_revisions(true);
    w.changed(&mut v, "accept all");
    assert!(v.revisions().is_empty());
    assert!(v.undo());
    w.changed(&mut v, "undo accept all");
    assert!(!v.revisions().is_empty() && v.revisions().len() < n);
    v.resolve_revisions(false);
    w.changed(&mut v, "reject all");
    assert!(v.undo());
    w.changed(&mut v, "undo reject all");
    assert!(v.redo());
    w.changed(&mut v, "redo reject all");
    assert!(v.revisions().is_empty());
}

#[test]
fn revisions_version_follows_page_setup_and_opened_changes() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">Keep </w:t></w:r><w:ins w:id="7" w:author="Bob"><w:r><w:t>new</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>Plain</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    let mut w = Watch::new(&mut v);
    assert_eq!(v.revisions().len(), 1);
    caret(&mut v, 1, 5);
    v.insert_text(" more");
    w.same(&mut v, "untracked typing in another paragraph");
    v.set_page_setup(&|s| s.landscape = !s.landscape);
    w.step(&mut v, "page setup");
    assert!(v.undo());
    w.step(&mut v, "undo page setup");
    v.resolve_revisions(true);
    w.changed(&mut v, "accept all");
}

#[test]
fn rejecting_changes_keeps_the_style_of_a_heading_a_page_break_was_put_before() {
    let mut v = WordView::open(&doc_bytes(&["Chapter"])).unwrap();
    caret(&mut v, 0, 0);
    v.set_style("Heading1");
    v.set_tracking(true);
    v.page_break();
    v.resolve_revisions(false);
    let Some(Block::Paragraph(p)) = v.body().last() else { panic!() };
    assert_eq!((p.plain_text().as_str(), p.props.style.as_deref()), ("Chapter", Some("Heading1")));
}

#[test]
fn a_footnote_put_in_with_tracking_on_can_be_rejected() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Text"])).unwrap();
    v.set_author("Ada");
    v.set_tracking(true);
    v.layout(&mut host);
    caret(&mut v, 0, 4);
    assert!(v.insert_note(&mut host, NoteKind::Footnote));
    v.insert_text("Source");
    let xml = part(&v.save().unwrap(), "word/document.xml");
    assert!(xml.contains("<w:ins ") && xml.contains("w:footnoteReference"), "{xml}");
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    v.layout(&mut host);
    assert_eq!(v.pages[0].footnotes.len(), 1);
    v.resolve_revisions(false);
    v.layout(&mut host);
    assert!(v.pages[0].footnotes.is_empty());
    assert!(!part(&v.save().unwrap(), "word/document.xml").contains("footnoteReference"));
}
