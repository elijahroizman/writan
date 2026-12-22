//! Tables of contents: what updating, putting in and taking out one does to it and to the rest.

use office_core::model::Block;
use office_engine::collab;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{self, Path, Pos, Selection};

use super::resolve::link_parts;
use super::toc::tables;
use super::*;

/// What a table says, a line for each paragraph.
fn lines(v: &WordView, nth: usize) -> Vec<String> {
    let all = tables(v.body());
    let Some(t) = all.get(nth) else { return Vec::new() };
    let says = |p: &office_core::xml::Element| {
        let mut flat = office_core::xml::Element::new(ns::W, "p");
        for e in p.elements() {
            if e.is(ns::W, "hyperlink") {
                flat.children.extend(e.children.iter().cloned());
            } else {
                flat.push(e.clone());
            }
        }
        link_parts(&flat).into_iter().map(|(t, _)| t).collect::<String>()
    };
    v.table_markup(t).unwrap().iter().map(says).collect()
}

/// A document with `body` as its text, in markup.
fn doc(body: &str) -> WordView {
    with_text(&mut WordView::blank(false), body)
}

fn with_text(v: &mut WordView, body: &str) -> WordView {
    let mut v = edited(v, |xml| {
        let a = xml.find("<w:body>").unwrap() + 8;
        let b = xml.rfind("<w:sectPr").or(xml.find("</w:body>")).unwrap();
        format!("{}{body}{}", &xml[..a], &xml[b..])
    });
    // Saving adds the built-in styles it uses.
    WordView::open(&v.save().unwrap()).unwrap()
}

fn para(style: &str, inside: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{inside}</w:p>"#)
}

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn heading(level: u8, text: &str) -> String {
    para(&format!("Heading{level}"), &run(text))
}

/// A heading at the top of a page.
fn on_new_page(level: u8, text: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading{level}"/><w:pageBreakBefore/></w:pPr>{}</w:p>"#, run(text))
}

fn code(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}

fn field(instr: &str, result: &str) -> String {
    let begin = begin(instr);
    format!("{begin}{}{}", run(result), code("end"))
}

fn begin(instr: &str) -> String {
    format!(r#"{}<w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r>{}"#, code("begin"), code("separate"))
}

/// A table of contents with nothing in it yet, as paragraphs of the text.
fn table(instr: &str) -> String {
    format!("<w:p>{}</w:p><w:p>{}</w:p>", begin(instr), code("end"))
}

/// Changes the markup of the saved document.
fn edited(v: &mut WordView, f: impl Fn(String) -> String) -> WordView {
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    pkg.replace("word/document.xml", f(xml).into_bytes()).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

fn saved(v: &mut WordView) -> String {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
}

fn update(v: &mut WordView) -> FieldsUpdated {
    v.update_fields(&mut FixedMeasurer::default())
}

fn caret(block: u32, offset: u32) -> Selection {
    Selection::caret(Pos::new(Path::top(block), offset))
}

#[test]
fn a_table_put_in_lists_the_headings_and_follows_them() {
    let mut host = FixedMeasurer::default();
    let body =
        [heading(1, "One"), heading(2, "One a"), on_new_page(1, "Two"), heading(4, "Too deep"), para("Normal", &run("Text"))].concat();
    let mut v = doc(&body);
    let before = saved(&mut v);
    v.set_selection(caret(0, 0));
    assert!(v.insert_table_of_contents(&mut host));
    assert_eq!(lines(&v, 0), ["Contents", "One\t1", "One a\t1", "Two\t2", ""]);
    // The caret stays with what it was in front of.
    assert_eq!(v.sel, caret(1, 0));
    // One step back takes it out whole, bookmarks too.
    assert!(v.undo() && !v.can_undo());
    assert_eq!(saved(&mut v), before);
    v.redo();

    // Word finds what it needs: the control, the field, the styles, and a link for each entry.
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    let xml = saved(&mut v);
    for part in
        [r#"<w:docPartGallery w:val="Table of Contents"/>"#, r#" TOC \o "1-3" \h \z \u "#, r#"<w:pStyle w:val="TOC2"/>"#, "TOCHeading"]
    {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    for style in ["TOC1", "TOC2", "TOCHeading", "Hyperlink"] {
        assert!(word(&v.doc).unwrap().styles.get(style).is_some(), "{style}");
    }
    for mark in ["_Toc200000001", "_Toc200000002", "_Toc200000003"] {
        assert!(xml.contains(&format!(r#"w:name="{mark}""#)) && xml.contains(&format!(r#"w:anchor="{mark}""#)), "{xml}");
    }

    // Renamed, moved, added and deleted headings.
    let end = |v: &WordView, i: u32| caret(i, office_engine::text::len(pos::para(v.body(), &Path::top(i)).unwrap()));
    v.set_selection(end(&v, 3));
    v.insert_text(" renamed");
    v.delete_blocks(&[], 2, 2).unwrap();
    v.set_selection(end(&v, 1));
    v.enter();
    v.set_style("Heading1");
    v.insert_text("New");
    assert_eq!(update(&mut v).tables, 1);
    assert_eq!(lines(&v, 0), ["Contents", "One\t1", "New\t1", "Two renamed\t2", ""]);
    let all = saved(&mut v);
    update(&mut v);
    assert_eq!(saved(&mut v), all, "it has nothing more to change");
}

#[test]
fn what_someone_made_of_an_entry_stays_while_its_heading_does() {
    let mut v = doc(&[table(r#"TOC \o "1-3" \h"#), heading(1, "One"), on_new_page(1, "Two")].concat());
    update(&mut v);
    let mut v = edited(&mut v, |xml| {
        xml.replacen(
            "<w:noProof/></w:rPr><w:t xml:space=\"preserve\">One",
            "<w:noProof/><w:color w:val=\"FF0000\"/></w:rPr><w:t xml:space=\"preserve\">One",
            1,
        )
    });
    assert_eq!(saved(&mut v).matches("FF0000").count(), 1);
    // Its number changes, and nothing else about it.
    v.set_selection(caret(3, 0));
    v.page_break();
    update(&mut v);
    assert_eq!(lines(&v, 0), ["One\t2", "Two\t3", ""]);
    assert_eq!(saved(&mut v).matches("FF0000").count(), 1);
}

#[test]
fn the_levels_and_options_of_the_field_count() {
    let mut v = doc(&[
        table(r#"TOC \o "2-3" \t "Title,1" \n "3-3" \p "-""#),
        para("Title", &run("Report")),
        heading(1, "One"),
        heading(2, "One a"),
        heading(3, "One a i"),
    ]
    .concat());
    assert_eq!(update(&mut v).tables, 1);
    // Without \h, the entries aren't links.
    assert_eq!(lines(&v, 0), ["Report-1", "One a-1", "One a i", ""]);
    assert!(!saved(&mut v).contains("<w:hyperlink"));

    // By outline level, in one's own style or on the paragraph.
    let own = r#"<w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Mine</w:t></w:r></w:p>"#;
    let mut v = doc(&[table(r#"TOC \o "1-2" \u"#), heading(1, "One"), own.to_string(), own.replace("\"1\"", "\"4\"")].concat());
    update(&mut v);
    assert_eq!(lines(&v, 0), ["One\t1", "Mine\t1", ""]);

    // Only what's in a bookmark.
    let mark = |kind: &str| format!(r#"<w:bookmark{kind} w:id="7" w:name="part"/>"#);
    let body = [
        table(r#"TOC \o "1-2" \b part"#),
        heading(1, "One"),
        para("Heading1", &(mark("Start") + &run("Two"))),
        para("Heading2", &(run("Two a") + r#"<w:bookmarkEnd w:id="7"/>"#)),
        heading(1, "Three"),
    ];
    let mut v = doc(&body.concat());
    update(&mut v);
    assert_eq!(lines(&v, 0), ["Two\t1", "Two a\t1", ""]);
}

#[test]
fn a_table_with_options_not_followed_stays_as_it_is() {
    let entry = |instr: &str| format!("<w:p>{}{}</w:p><w:p>{}</w:p>", begin(instr), run("Old\u{2003}7"), code("end"));
    for instr in [r#"TOC \o "1-3" \f A"#, r#"TOC \l "1-2""#, r"TOC \s chapter", r"TOC \o nonsense", r#"TOC \o "1-3" \b nowhere"#] {
        let mut v = doc(&[entry(instr), heading(1, "One")].concat());
        let before = saved(&mut v);
        let done = update(&mut v);
        assert_eq!((done.tables, done.tables_skipped), (0, 1), "{instr}");
        assert_eq!(saved(&mut v), before);
        assert!(!v.can_undo());
    }
    // In a table's cell, or with a heading numbered by a field.
    let cell = format!("<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", entry("TOC"));
    let listnum = format!("{}{}{}", code("begin"), r"<w:r><w:instrText> LISTNUM </w:instrText></w:r>", code("end"));
    for body in [cell + &heading(1, "One"), entry("TOC") + &para("Heading1", &(listnum + &run("One")))] {
        let mut v = doc(&body);
        let before = saved(&mut v);
        assert_eq!(update(&mut v).tables_skipped, 1, "{body}");
        assert_eq!(saved(&mut v), before);
    }
}

#[test]
fn an_entry_says_what_its_heading_shows() {
    let partly = r#"<w:r><w:br/><w:t xml:space="preserve">A </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>Book</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r><w:r><w:br/><w:t xml:space="preserve">of it </w:t></w:r>"#;
    let whole = r#"<w:r><w:rPr><w:i/><w:color w:val="00FF00"/></w:rPr><w:t>All slanted</w:t></w:r>"#;
    let page = field("REF nowhere", "shown");
    let body = [table(r"TOC \o \h"), para("Heading1", partly), para("Heading1", whole), para("Heading1", &page), heading(1, "")].concat();
    let mut v = doc(&body);
    update(&mut v);
    assert_eq!(lines(&v, 0), ["A Book of it\t1", "All slanted\t1", "shown\t1", ""]);
    let xml = saved(&mut v);
    let entries = &xml[..xml.find("Heading1").unwrap()];
    assert_eq!(entries.matches("<w:i/>").count(), 1, "what covers a whole heading stays with it: {entries}");
    assert!(!entries.contains("00FF00"));
}

#[test]
fn a_table_can_end_in_the_next_heading() {
    let ends = |rest: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>{}{rest}</w:p>"#, code("end"));
    let mut v = doc(&[format!("<w:p>{}</w:p>", begin("TOC \\o \\h")), ends(&run("First")), heading(1, "Second")].concat());
    update(&mut v);
    assert_eq!(lines(&v, 0), ["First\t1", "Second\t1", "First"]);
    update(&mut v);
    assert_eq!(lines(&v, 0), ["First\t1", "Second\t1", "First"]);
    let mut host = FixedMeasurer::default();
    assert!(v.remove_table(&mut host, 0));
    let text: Vec<String> = v.body().iter().map(|b| if let Block::Paragraph(p) = b { p.plain_text() } else { panic!() }).collect();
    assert_eq!(text, ["First", "Second"]);
}

#[test]
fn page_numbers_are_as_the_pages_show_them() {
    let sect = |inside: &str| format!(r#"<w:p><w:pPr><w:sectPr>{inside}<w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr></w:p>"#);
    let front = sect(r#"<w:pgNumType w:fmt="lowerRoman"/>"#);
    let body = sect(r#"<w:pgNumType w:start="1"/>"#);
    let mut v = doc(&[table(r"TOC \o \h"), on_new_page(1, "Preface"), front, heading(1, "One"), on_new_page(1, "Two"), body].concat());
    update(&mut v);
    assert_eq!(lines(&v, 0), ["Preface\tii", "One\t1", "Two\t2", ""]);
}

#[test]
fn captions_are_numbered_again_and_listed() {
    let caption = |n: &str, says: &str| para("Caption", &format!("{}{}{}", run("Figure "), field(r"SEQ Figure \* ARABIC", n), run(says)));
    let mut v = doc(&[table(r#"TOC \h \z \c "Figure""#), caption("1", ": A"), caption("1", ": B"), caption("9", ": C")].concat());
    let done = update(&mut v);
    assert_eq!((done.tables, done.captions), (1, 2));
    assert_eq!(lines(&v, 0), ["Figure 1: A\t1", "Figure 2: B\t1", "Figure 3: C\t1", ""]);
    assert!(saved(&mut v).contains(r#"<w:pStyle w:val="TableofFigures"/>"#));

    // By chapter: the chapter's number, and the count from 1 in each.
    let mut v = WordView::blank(false);
    let list = crate::add_list(&mut v.doc, crate::ListKind::Numbers);
    let numbered = |says: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{list}"/></w:numPr></w:pPr>{}</w:p>"#,
            run(says)
        )
    };
    let caption = || {
        para("Caption", &format!("{}-{}", field(r"STYLEREF 1 \s", "0"), field(r"SEQ Table \* ARABIC \s 1", "0")).replace("-", &run("-")))
    };
    let body = [numbered("One"), caption(), caption(), numbered("Two"), caption()].concat();
    let mut v = with_text(&mut v, &body);
    assert_eq!(update(&mut v).captions, 6);
    let says = |i: usize| if let Block::Paragraph(p) = &v.body()[i] { super::resolve::text_with_page_fields(p) } else { panic!() };
    assert_eq!([says(1), says(2), says(4)], ["1-1", "1-2", "2-1"]);
}

#[test]
fn a_numbered_heading_brings_its_number() {
    let mut v = WordView::blank(false);
    let list = crate::add_list(&mut v.doc, crate::ListKind::Numbers);
    let num = format!(r#"<w:pPr><w:pStyle w:val="Heading1"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{list}"/></w:numPr></w:pPr>"#);
    let body = [table(r"TOC \o \h"), heading(1, "One").replacen(r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#, &num, 1)].concat();
    let mut v = with_text(&mut v, &body);
    update(&mut v);
    assert_eq!(lines(&v, 0), ["1.\tOne\t1", ""]);
    let xml = saved(&mut v);
    assert!(xml.contains(r#"<w:tab w:val="left" w:pos="440"/><w:tab w:val="right" w:leader="dot""#), "{xml}");
}

#[test]
fn updating_a_table_is_not_a_tracked_change() {
    let mut host = FixedMeasurer::default();
    let mut v = doc(&[heading(1, "One"), para("Normal", &run("Text"))].concat());
    v.set_tracking(true);
    v.set_selection(caret(1, 0));
    v.insert_table_of_contents(&mut host);
    update(&mut v);
    assert!(v.revisions().is_empty());
}

#[test]
fn one_table_updates_on_its_own_or_only_its_pages() {
    let mut host = FixedMeasurer::default();
    let mut v = doc(&[table(r"TOC \o \h"), table(r"TOC \o \h"), heading(1, "One")].concat());
    update(&mut v);
    let end = v.body().len() as u32 - 1;
    v.set_selection(caret(end, 0));
    v.page_break();
    let end = v.body().len() as u32 - 1;
    let len = office_engine::text::len(pos::para(v.body(), &Path::top(end)).unwrap());
    v.set_selection(caret(end, len));
    v.insert_text(" more");
    assert_eq!(v.update_table(&mut host, 0, true).tables, 1);
    assert_eq!((lines(&v, 0), lines(&v, 1)), (vec!["One\t2".into(), "".into()], vec!["One\t1".to_string(), "".into()]));
    v.update_table(&mut host, 2, false);
    assert_eq!((lines(&v, 0), lines(&v, 1)), (vec!["One\t2".into(), "".into()], vec!["One more\t2".to_string(), "".into()]));
    // The menu for the one under the pointer.
    v.layout(&mut host);
    let y = v.pages[0].body_y + 1.0;
    assert_eq!((v.table_at(0, 200.0, y), v.table_at(1, 200.0, y)), (Some(0), None));
}

#[test]
fn a_link_in_a_table_goes_to_its_heading() {
    let mut v = doc(&[table(r"TOC \o \h"), heading(1, "One")].concat());
    update(&mut v);
    assert!(v.go_to_mark("_Toc200000001") && !v.go_to_mark("_Toc1"));
    assert_eq!(v.sel, caret(2, 0));
    // The entries are links on the page, in a content control too.
    let mut host = FixedMeasurer::default();
    v.set_selection(caret(0, 0));
    v.insert_table_of_contents(&mut host);
    v.layout(&mut host);
    let linked = |i: &Item| matches!(i, Item::Text { link: Some(to), text, .. } if to == "#_Toc200000001" && text == "One");
    assert_eq!(v.paint(&mut host, 0).items.iter().filter(|i| linked(i)).count(), 2);
}

#[test]
fn removing_a_table_keeps_what_shares_its_paragraphs() {
    let mut host = FixedMeasurer::default();
    let first = format!("<w:p>{}{}</w:p>", run("See: "), begin(r"TOC \o \h"));
    let last = format!(r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr>{}</w:p>"#, code("end"));
    let mut v = doc(&[first, last, heading(1, "One")].concat());
    update(&mut v);
    let before = saved(&mut v);
    assert!(v.remove_table(&mut host, 0));
    let xml = saved(&mut v);
    assert!(xml.contains("See: ") && xml.contains(r#"<w:pgSz w:w="11906" w:h="16838"/>"#) && !xml.contains("fldChar"), "{xml}");
    v.undo();
    assert_eq!(saved(&mut v), before);
    // The only thing in the document.
    let mut v = doc(&table("TOC"));
    assert!(v.remove_table(&mut host, 0) && !v.remove_table(&mut host, 0));
    assert_eq!(v.body().len(), 1);
}

#[test]
fn people_sharing_a_document_get_the_same_table() {
    let bytes = doc(&[table(r"TOC \o \h"), heading(1, "One"), heading(1, "Two")].concat()).save().unwrap();
    let mut room = collab::TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    room.views[1].set_selection(caret(3, 3));
    room.views[1].insert_text(" more");
    update(&mut room.views[0]);
    room.sync();
    let table = lines(&room.views[0], 0);
    assert_eq!(table, lines(&room.views[1], 0));
    assert_eq!((table.len(), table[0].as_str()), (3, "One\t1"));
    update(&mut room.views[1]);
    room.sync();
    for v in &room.views {
        assert_eq!(lines(v, 0), ["One\t1", "Two more\t1", ""]);
    }
}

#[test]
fn a_reference_beside_a_table_stays() {
    let mut host = FixedMeasurer::default();
    let first = format!("<w:p>{}{}</w:p>", field("REF nowhere", "clause 9"), begin(r"TOC \o \h"));
    let mut v = doc(&[first, format!("<w:p>{}</w:p>", code("end")), heading(1, "One")].concat());
    let clean = |v: &mut WordView| {
        let xml = saved(v);
        let n = |kind: &str| xml.matches(&format!(r#"w:fldCharType="{kind}""#)).count();
        (xml.contains("clause 9"), n("begin"), n("separate"), n("end"))
    };
    update(&mut v);
    assert_eq!(lines(&v, 0), ["clause 9One\t1", ""]);
    assert_eq!(clean(&mut v), (true, 3, 3, 3));
    assert!(v.remove_table(&mut host, 0));
    assert_eq!(clean(&mut v), (true, 1, 1, 1));
}

#[test]
fn removing_a_table_leaves_the_rest_of_a_content_control() {
    let mut host = FixedMeasurer::default();
    let control = |inside: &str| format!("<w:sdt><w:sdtPr/><w:sdtContent>{inside}</w:sdtContent></w:sdt>");
    let text = para("Normal", &run("Keep me"));
    let mut v = doc(&[control(&(text.clone() + &table(r"TOC \o \h") + &text)), heading(1, "One")].concat());
    update(&mut v);
    assert!(v.remove_table(&mut host, 0));
    let xml = saved(&mut v);
    assert_eq!((xml.matches("Keep me").count(), xml.matches("fldChar").count(), xml.matches("<w:sdt>").count()), (2, 0, 1), "{xml}");
    // Two in one control: neither is taken for the other.
    let mut v = doc(&[control(&(table("TOC") + &text + &table("TOC"))), heading(1, "One")].concat());
    assert!(!v.remove_table(&mut host, 0));
}

#[test]
fn where_two_tables_share_a_paragraph_the_one_starting_there_is_meant() {
    let mut host = FixedMeasurer::default();
    let shared = format!("<w:p>{}{}</w:p>", code("end"), begin(r"TOC \o 2 \h"));
    let first = format!("<w:p>{}</w:p>", begin(r"TOC \o 1 \h"));
    let last = para("Heading1", &(code("end") + &run("One")));
    let mut v = doc(&[first, shared, last, heading(2, "Two")].concat());
    let done = v.update_table(&mut host, 1, false);
    assert_eq!((done.tables, lines(&v, 0)[0].as_str(), lines(&v, 1)[0].as_str()), (1, "", "Two\t1"));
    // The heading the second ends in isn't part of it.
    assert_eq!(v.update_table(&mut host, 2, false).tables, 0);
    assert!(!v.remove_table(&mut host, 2) && v.remove_table(&mut host, 1));
    update(&mut v);
    assert_eq!(lines(&v, 0)[0], "One\t1");
}

#[test]
fn a_table_that_would_come_out_empty_stays() {
    let mut v = doc(&[table(r#"TOC \o "1-3" \n"#), heading(1, "One")].concat());
    update(&mut v);
    assert_eq!(lines(&v, 0), ["One", ""]);
    v.delete_blocks(&[], 2, 2).unwrap_or_else(|_| v.set_selection(caret(2, 0)));
    if v.body().len() > 2 {
        v.set_style("Normal");
    }
    assert_eq!(update(&mut v).tables_skipped, 1);
    assert_eq!(lines(&v, 0), ["One", ""]);
}

#[test]
fn page_numbers_with_the_chapters_in_front_are_left_alone() {
    let mut host = FixedMeasurer::default();
    let mut v = doc(&[table(r"TOC \o \h"), heading(1, "One"), on_new_page(1, "Two")].concat());
    update(&mut v);
    let mut v = edited(&mut v, |xml| {
        xml.replace("<w:t>1</w:t>", "<w:t>9</w:t>").replacen("<w:pgSz ", r#"<w:pgNumType w:chapStyle="1"/><w:pgSz "#, 1)
    });
    let before = lines(&v, 0);
    assert_eq!(v.update_table(&mut host, 0, true).tables_skipped, 1);
    assert_eq!(lines(&v, 0), before);
}

#[test]
fn emphasis_added_to_an_entry_stays() {
    let partly = r#"<w:r><w:t xml:space="preserve">A </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>Book</w:t></w:r>"#;
    let mut v = doc(&[table(r"TOC \o \h"), para("Heading1", partly)].concat());
    update(&mut v);
    let mut v = edited(&mut v, |xml| {
        let at = xml.find("A </w:t>").unwrap();
        let run = xml[..at].rfind("<w:noProof/>").unwrap();
        format!("{}<w:i/>{}", &xml[..run], &xml[run..])
    });
    let before = saved(&mut v);
    assert!(before.contains("<w:i/>"));
    update(&mut v);
    assert_eq!(saved(&mut v), before);
}

#[test]
fn two_people_updating_different_tables_mark_headings_apart() {
    let bytes = doc(&[table(r"TOC \o 1 \h"), table(r"TOC \o 2 \h"), heading(1, "One"), heading(2, "Two")].concat()).save().unwrap();
    let mut host = FixedMeasurer::default();
    let mut room = collab::TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    room.views[0].update_table(&mut host, 0, false);
    room.views[1].update_table(&mut host, 2, false);
    room.sync();
    for v in &mut room.views {
        assert_eq!((lines(v, 0)[0].as_str(), lines(v, 1)[0].as_str()), ("One\t1", "Two\t1"));
        let xml = saved(v);
        for what in ["w:name=\"_Toc", "<w:bookmarkStart w:id=\""] {
            let all: Vec<&str> = xml.split(what).skip(1).map(|s| s.split('"').next().unwrap()).collect();
            assert!(all.len() == 2 && all[0] != all[1], "{what}: {all:?}");
        }
    }
}

#[test]
fn text_in_a_run_with_a_field_mark_stays() {
    let mut host = FixedMeasurer::default();
    let ends = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:fldChar w:fldCharType="end"/><w:t>One</w:t></w:r></w:p>"#;
    let starts = r#"<w:p><w:r><w:t>See: </w:t><w:fldChar w:fldCharType="begin"/><w:instrText> TOC \o \h </w:instrText><w:fldChar w:fldCharType="separate"/><w:t>Old</w:t></w:r></w:p>"#;
    let mut v = doc(&[starts.to_string(), ends.to_string(), heading(1, "Two")].concat());
    update(&mut v);
    assert_eq!(lines(&v, 0), ["See: Two\t1", "One"]);
    assert!(v.remove_table(&mut host, 0));
    let text: Vec<String> = v.body().iter().map(|b| if let Block::Paragraph(p) = b { p.plain_text() } else { panic!() }).collect();
    assert_eq!(text, ["See: ", "One", "Two"]);
}

#[test]
fn a_table_whose_field_is_partly_in_a_link_is_left_alone() {
    let mut host = FixedMeasurer::default();
    let link = |inside: &str| format!(r#"<w:hyperlink w:anchor="x">{inside}{}</w:hyperlink>"#, run("Linked words"));
    let instr = r"<w:r><w:instrText> TOC \o \h </w:instrText></w:r>";
    let gallery = r#"<w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj></w:sdtPr>"#;
    for odd in ["begin", "separate", "end"] {
        let mark = |kind: &str| if kind == odd { link(&code(kind)) } else { code(kind) };
        let table = format!("<w:p>{}{instr}{}</w:p><w:p>{}</w:p>", mark("begin"), mark("separate"), mark("end"));
        for table in [table.clone(), format!("<w:sdt>{gallery}<w:sdtContent>{table}</w:sdtContent></w:sdt>")] {
            let mut v = doc(&(table + &heading(1, "One")));
            let before = saved(&mut v);
            assert!(!v.remove_table(&mut host, 0), "{odd}");
            assert_eq!(update(&mut v).tables_skipped, 1, "{odd}");
            assert_eq!(v.update_table(&mut host, 0, true).tables_skipped, 1, "{odd}");
            assert_eq!(saved(&mut v), before);
        }
    }
}

#[test]
fn updating_a_tables_pages_leaves_a_reference_beside_it() {
    let mut host = FixedMeasurer::default();
    let first = format!("<w:p>{}{}</w:p>", field("PAGEREF there", "9"), begin(r"TOC \o \h"));
    let there = para("Normal", &(r#"<w:bookmarkStart w:id="7" w:name="there"/><w:bookmarkEnd w:id="7"/>"#.to_string() + &run("There")));
    let mut v = doc(&[first, format!("<w:p>{}</w:p>", code("end")), on_new_page(1, "One"), there].concat());
    v.update_table(&mut host, 0, false);
    assert_eq!(lines(&v, 0)[0], "9One\t2");
    v.update_table(&mut host, 0, true);
    assert_eq!(lines(&v, 0)[0], "9One\t2");
}

#[test]
fn a_field_ending_in_a_tables_last_paragraph_isnt_its_end() {
    let mut host = FixedMeasurer::default();
    // An entry's own field runs on into the last paragraph, where the table's end is after it.
    let first = format!("<w:p>{}{}</w:p>", begin(r"TOC \o \h"), begin("REF x"));
    let last = |end: String| format!("<w:p>{}{end}{}</w:p>", code("end"), run("After"));
    let mut v = doc(&[first.clone(), last(code("end")), heading(1, "One")].concat());
    assert_eq!(update(&mut v).tables, 1);
    let xml = saved(&mut v);
    let n = |kind: &str| xml.matches(&format!(r#"w:fldCharType="{kind}""#)).count();
    assert_eq!((n("begin"), n("separate"), n("end"), xml.contains("After")), (2, 2, 2, true), "{xml}");
    assert!(v.remove_table(&mut host, 0));
    let xml = saved(&mut v);
    assert!(xml.contains("After") && !xml.contains("fldChar"), "{xml}");
    let link = format!(r#"<w:hyperlink w:anchor="x">{}{}</w:hyperlink>"#, code("end"), run("Linked"));
    let mut v = doc(&[first, last(link), heading(1, "One")].concat());
    let before = saved(&mut v);
    assert!(!v.remove_table(&mut host, 0));
    assert_eq!(update(&mut v).tables_skipped, 1);
    assert_eq!(saved(&mut v), before);
}
