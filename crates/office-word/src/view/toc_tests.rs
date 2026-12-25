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
