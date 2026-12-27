//! The format painter: what's copied, where it goes, and what stays as it was.

use office_core::opc::Package;
use office_core::xml::parse_element;
use office_engine::pos::{Path, Pos, Selection};

use super::*;

const HEAD: &str = r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#;

/// A document with `body`, in the styles a new one has, a heading and a character style among them.
fn doc(body: &str) -> WordView {
    let mut v = WordView::blank(false);
    v.set_style("Heading1");
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let sheet = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let loud = r#"<w:style w:type="character" w:styleId="Loud"><w:name w:val="Loud"/><w:rPr><w:b/><w:spacing w:val="40"/></w:rPr></w:style></w:styles>"#;
    let sheet = sheet.replace("</w:styles>", loud);
    pkg.replace("word/styles.xml", sheet.into_bytes()).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<w:body>").unwrap() + 8, xml.find("<w:sectPr").unwrap());
    pkg.replace("word/document.xml", format!("{}{body}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

fn select(v: &mut WordView, block: u32, from: u32, to: u32) {
    v.set_selection(Selection { anchor: Pos::new(Path::top(block), from), focus: Pos::new(Path::top(block), to) });
}

/// The paragraphs as they're saved.
fn saved(v: &mut WordView) -> Vec<String> {
    let bytes = v.save().unwrap();
    let pkg = Package::read(&bytes).unwrap();
    let doc = pkg.xml("word/document.xml").unwrap();
    let body = doc.root.child(office_core::xml::ns::W, "body").unwrap();
    let mut out: Vec<String> = body.elements().filter(|e| e.local == "p").map(|p| p.to_xml_string()).collect();
    for p in &mut out {
        *p = p.split_once('>').unwrap().1.trim_end_matches("</w:p>").to_string();
    }
    out
}

fn paint(v: &mut WordView, from: (u32, u32, u32), to: (u32, u32, u32)) {
    select(v, from.0, from.1, from.2);
    let look = v.copy_format().unwrap();
    select(v, to.0, to.1, to.2);
    assert!(v.paint_format(&look, false));
}

fn run(rpr: &str, text: &str) -> String {
    let rpr = if rpr.is_empty() { String::new() } else { format!("<w:rPr>{rpr}</w:rPr>") };
    format!("<w:r>{rpr}<w:t>{text}</w:t></w:r>")
}

/// Everything goes along, the properties the model doesn't read as well.
#[test]
fn text_takes_all_of_the_formatting_and_one_undo_takes_it_back() {
    let look = r#"<w:b/><w:color w:val="C00000"/><w:spacing w:val="30"/><w:position w:val="6"/><w14:glow xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" w14:rad="63500"/>"#;
    let mut v = doc(&format!(
        "<w:p>{}{}</w:p><w:p>{}</w:p>",
        run(look, "Loud"),
        run("", " plain"),
        run(r#"<w:i/><w:lang w:val="fr-FR"/>"#, "one two three")
    ));
    let before = saved(&mut v);
    // Some of the letters of a word are enough to copy from.
    paint(&mut v, (0, 1, 3), (1, 4, 7));
    let after = saved(&mut v);
    assert_eq!(after[0], before[0]);
    let has = |s: &str| after[1].contains(s);
    assert!(
        has(r#"<w:t xml:space="preserve">one </w:t>"#) && has("<w:t>two</w:t>") && has(r#"<w:t xml:space="preserve"> three</w:t>"#),
        "{}",
        after[1]
    );
    let two = &after[1][after[1].find("one ").unwrap()..after[1].find("two").unwrap()];
    for part in [r#"<w:b/>"#, r#"w:val="C00000""#, r#"<w:spacing w:val="30"/>"#, r#"<w:position w:val="6"/>"#, "glow", r#"w:val="fr-FR""#] {
        assert!(two.contains(part), "{part} in {two}");
    }
    assert!(!two.contains("<w:i/>"));
    assert!(v.undo());
    assert_eq!(saved(&mut v), before);
    assert!(v.redo());
    assert_eq!(saved(&mut v), after);
}

/// A caret copies the paragraph's formatting too, and one in another paragraph gives it that and the
/// word there the text's.
#[test]
fn a_caret_copies_and_paints_the_paragraph() {
    let ppr = r#"<w:pPr><w:pStyle w:val="Heading1"/><w:pBdr><w:bottom w:val="single" w:sz="8" w:space="1" w:color="C00000"/></w:pBdr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs><w:jc w:val="center"/></w:pPr>"#;
    let mut v = doc(&format!(
        r#"<w:p>{ppr}{}</w:p><w:p><w:pPr><w:pageBreakBefore/><w:ind w:left="720"/><w:rPr><w:i/></w:rPr></w:pPr>{}</w:p>"#,
        run("<w:u w:val=\"double\"/>", "Title"),
        run("", "some body text")
    ));
    paint(&mut v, (0, 2, 2), (1, 7, 7));
    let after = saved(&mut v);
    for part in
        ["Heading1", "<w:pBdr>", r#"<w:tab w:val="left" w:pos="720"/>"#, r#"<w:jc w:val="center"/>"#, r#"<w:rPr><w:i/></w:rPr></w:pPr>"#]
    {
        assert!(after[1].contains(part), "{part} in {}", after[1]);
    }
    assert!(!after[1].contains("pageBreakBefore") && !after[1].contains("w:ind"));
    assert_eq!(after[1].matches("double").count(), 1);
    assert!(after[1].contains(r#"<w:u w:val="double"/></w:rPr><w:t>body</w:t>"#), "{}", after[1]);
}

/// Part of a heading painted on part of a paragraph makes the text look like it, not the paragraph
/// a heading. And the other way around.
#[test]
fn text_looks_the_same_under_another_style() {
    let body = || doc(&format!("<w:p>{HEAD}{}</w:p><w:p>{}</w:p>", run("", "A heading"), run("", "and its text")));
    let looks = |v: &WordView, block: usize, at: u32| {
        let Block::Paragraph(p) = &v.body()[block] else { panic!() };
        crate::resolved_run(&v.doc, p, office_engine::text::run_at(p, at + 1).unwrap())
    };
    let mut v = body();
    paint(&mut v, (0, 2, 9), (1, 4, 7));
    let Block::Paragraph(p) = &v.body()[1] else { panic!() };
    assert_eq!(p.props.style, None);
    assert_eq!(looks(&v, 1, 4), looks(&v, 0, 2));
    assert_eq!(looks(&v, 1, 0).size, looks(&v, 1, 8).size);

    let mut v = body();
    paint(&mut v, (1, 0, 3), (0, 2, 9));
    let (now, like) = (looks(&v, 0, 2), looks(&v, 1, 0));
    assert_eq!((now.size, now.font, now.bold), (like.size, like.font, like.bold));
    // The style's blue is off: black, by the theme's name for it.
    assert_eq!(now.color, Some(office_core::drawing::Color::scheme("tx1")));

    // A bold character style is plain in a bold paragraph, and the other way around.
    let bold = r#"<w:pPr><w:pStyle w:val="Strong1"/></w:pPr>"#;
    let mut v = doc(&format!("<w:p>{}</w:p><w:p>{bold}{}</w:p>", run(r#"<w:rStyle w:val="Loud"/>"#, "loud"), run("", "some text")));
    paint(&mut v, (0, 0, 2), (1, 0, 4));
    assert_eq!(looks(&v, 1, 0).bold, looks(&v, 0, 0).bold);
}

/// Across paragraphs, only those selected whole take the paragraph's formatting.
#[test]
fn a_paragraph_selected_in_part_stays_as_it_is() {
    let p = |text| format!("<w:p>{}</w:p>", run("", text));
    let mut v = doc(&format!("<w:p>{HEAD}{}</w:p>{}{}{}", run("", "Title"), p("one two"), p("whole"), p("three four")));
    select(&mut v, 0, 0, 5);
    let look = v.copy_format().unwrap();
    v.set_selection(Selection { anchor: Pos::new(Path::top(1), 4), focus: Pos::new(Path::top(3), 5) });
    assert!(v.paint_format(&look, false));
    let after = saved(&mut v);
    assert_eq!([1, 2, 3].map(|i: usize| after[i].contains("Heading1")), [false, true, false]);
    assert!(after[1].contains(r#"<w:sz w:val="32"/>"#) && after[3].contains(r#"<w:sz w:val="32"/>"#));
    // Only the break between two paragraphs has no text, and neither of them whole.
    v.set_selection(Selection { anchor: Pos::new(Path::top(1), 7), focus: Pos::new(Path::top(2), 0) });
    assert!(v.paint_format(&look, false));
    assert_eq!(saved(&mut v), after);
    // Copied from part of one to part of another, it's only the text's.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 2), focus: Pos::new(Path::top(1), 2) });
    assert!(v.copy_format().unwrap().contains(r#""para":null"#));
}

/// Painting what's there already isn't a change.
#[test]
fn the_same_formatting_again_changes_nothing() {
    let mut v = doc(&format!("<w:p>{HEAD}{}</w:p><w:p>{HEAD}{}</w:p>", run("<w:i/>", "One"), run("<w:i/>", "Two")));
    paint(&mut v, (0, 1, 1), (1, 1, 1));
    assert!(!v.can_undo());
}

/// Links keep looking like links, and lists go along within a document.
#[test]
fn links_stay_links_and_lists_go_along() {
    let list = r#"<w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="1"/><w:numId w:val="3"/></w:numPr></w:pPr>"#;
    let link = format!(r#"<w:hyperlink w:anchor="there">{}</w:hyperlink>"#, run(r#"<w:rStyle w:val="Hyperlink"/>"#, "link"));
    let mut v = doc(&format!("<w:p>{list}{}</w:p><w:p>{link}</w:p>", run(r#"<w:color w:val="00B050"/><w:sz w:val="40"/>"#, "Item")));
    select(&mut v, 0, 0, 4);
    let look = v.copy_format().unwrap();
    select(&mut v, 1, 0, 4);
    assert!(v.paint_format(&look, false));
    let after = saved(&mut v);
    assert!(after[1].contains(r#"<w:numId w:val="3"/>"#) && after[1].contains(r#"<w:ilvl w:val="1"/>"#), "{}", after[1]);
    assert!(after[1].contains(r#"<w:rStyle w:val="Hyperlink"/>"#) && after[1].contains(r#"<w:sz w:val="40"/>"#));
    assert!(after[1].contains("w:hyperlink") && !after[1].split_once("w:hyperlink").unwrap().1.contains("00B050"));

    // A style comes to another document only with a paragraph.
    let mut other = doc(&format!("<w:p>{}</w:p>", run("", "some text")));
    select(&mut other, 0, 0, 4);
    assert!(other.paint_format(&look.replace("ListParagraph", "Quote"), true));
    assert!(crate::word(&other.doc).unwrap().styles.get("Quote").is_none() && !saved(&mut other)[0].contains("pStyle"));

    // In another document that number could be any list, or none.
    let mut other = doc(&format!("<w:p>{}</w:p>", run("", "text")));
    select(&mut other, 0, 0, 4);
    assert!(other.paint_format(&look, true));
    let after = saved(&mut other);
    assert!(after[0].contains("ListParagraph") && !after[0].contains("numPr"), "{}", after[0]);
}

/// A style the other document doesn't have leaves its look behind.
#[test]
fn a_style_of_another_document_goes_along_as_what_it_looks_like() {
    let mut v = doc(&format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="right"/></w:pPr>{}</w:p>"#, run("", "Title")));
    select(&mut v, 0, 0, 5);
    let look = v.copy_format().unwrap().replace("Heading1", "Unknown1");
    let mut other = doc(&format!("<w:p>{}</w:p>", run("", "text")));
    select(&mut other, 0, 0, 4);
    assert!(other.paint_format(&look, true));
    let after = saved(&mut other);
    assert!(!after[0].contains("pStyle"), "{}", after[0]);
    assert!(
        after[0].contains(r#"<w:jc w:val="right"/>"#)
            && after[0].contains(r#"w:before="240""#)
            && after[0].contains(r#"<w:sz w:val="32"/>"#)
    );
}

/// With tracking on, both the paragraph's and the text's old formatting is kept, and rejecting puts
/// it back, what the model doesn't read included.
#[test]
fn painting_is_tracked_and_can_be_rejected() {
    let old = r#"<w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr>"#;
    let mut v = doc(&format!(
        "<w:p>{HEAD}{}</w:p><w:p>{old}{}</w:p><w:p/>",
        run(r#"<w:spacing w:val="30"/>"#, "Title"),
        run(r#"<w:position w:val="6"/>"#, "body")
    ));
    let before = saved(&mut v);
    v.set_tracking(true);
    v.set_author("Ann");
    select(&mut v, 0, 0, 5);
    let look = v.copy_format().unwrap();
    v.set_selection(Selection { anchor: Pos::new(Path::top(1), 0), focus: Pos::new(Path::top(2), 0) });
    assert!(v.paint_format(&look, false));
    let after = saved(&mut v);
    let p = parse_element(&format!(r#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{}</w:p>"#, after[1]))
        .unwrap();
    let w = office_core::xml::ns::W;
    assert!(p.path(w, &["pPr", "pPrChange", "pPr", "tabs"]).is_some(), "{}", after[1]);
    assert!(p.path(w, &["r", "rPr", "rPrChange", "rPr", "position"]).is_some() && p.path(w, &["r", "rPr", "spacing"]).is_some());
    assert_eq!(v.resolve_revisions(false), 2);
    assert_eq!(saved(&mut v)[1], before[1]);
}

/// While shared, what's painted reaches the other copy whole, beside what they type in the paragraph.
#[test]
fn painting_goes_to_the_others_beside_their_typing() {
    let look = r#"<w:b/><w:position w:val="6"/>"#;
    let bytes = doc(&format!("<w:p>{}</w:p><w:p>{}</w:p>", run(look, "Loud"), run("", "one two three"))).save().unwrap();
    let mut room = office_engine::collab::TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    paint(&mut room.views[0], (0, 0, 4), (1, 4, 7));
    room.views[1].set_selection(Selection::caret(Pos::new(Path::top(1), 13)));
    room.views[1].insert_text(" four");
    room.sync();
    let (a, b) = (saved(&mut room.views[0]), saved(&mut room.views[1]));
    assert_eq!(a, b);
    assert!(b[1].contains(r#"<w:position w:val="6"/></w:rPr><w:t>two</w:t>"#) && b[1].contains("four"), "{}", b[1]);
    assert!(room.views[0].undo());
    room.sync();
    let after = saved(&mut room.views[1]);
    assert!(!after[1].contains("w:position") && after[1].contains("four"), "{}", after[1]);
}

/// A two by two table in this style, whose cells have these `w:tcPr`s, a row at a time.
fn table(tbl_pr: &str, cells: [&str; 4]) -> String {
    let cell = |i: usize| format!("<w:tc><w:tcPr>{}</w:tcPr><w:p>{}</w:p></w:tc>", cells[i], run("", &format!("cell{i}")));
    format!(
        r#"<w:tbl><w:tblPr>{tbl_pr}</w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl><w:p/>"#,
        cell(0),
        cell(1),
        cell(2),
        cell(3)
    )
}

/// A document with a table style whose header is white on navy, with lines around every cell.
fn with_banner(body: &str) -> WordView {
    let mut v = doc(body);
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let sheet = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let sides =
        ["top", "left", "bottom", "right", "insideH", "insideV"].map(|s| format!(r#"<w:{s} w:val="single" w:sz="8" w:color="4472C4"/>"#));
    let banner = format!(
        r#"<w:style w:type="table" w:styleId="Banner"><w:name w:val="Banner"/><w:tblPr><w:tblBorders>{}</w:tblBorders><w:tblCellMar><w:left w:w="200" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblStylePr w:type="firstRow"><w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="1F3864"/></w:tcPr></w:tblStylePr></w:style></w:styles>"#,
        sides.concat()
    );
    pkg.replace("word/styles.xml", sheet.replace("</w:styles>", &banner).into_bytes()).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

const BANNER: &str =
    r#"<w:tblStyle w:val="Banner"/><w:tblLook w:val="0020" w:firstRow="1" w:firstColumn="0" w:noHBand="1" w:noVBand="1"/>"#;

fn at_cell(v: &mut WordView, table: u32, (r, c): (u32, u32), from: u32, to: u32) {
    let path = Path(vec![table, r, c, 0]);
    v.set_selection(Selection { anchor: Pos::new(path.clone(), from), focus: Pos::new(path, to) });
}

/// Each cell's `w:tcPr` as it's saved, table by table.
fn cells(v: &mut WordView) -> Vec<String> {
    let xml = String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part("word/document.xml").unwrap().to_vec()).unwrap();
    xml.split("<w:tc>").skip(1).map(|tc| tc[..tc.find("<w:p").unwrap()].to_string()).collect()
}

#[test]
fn a_cell_takes_anothers_look_with_what_its_table_gives_it() {
    let width = r#"<w:tcW w:w="2000" w:type="dxa"/>"#;
    let green = format!(r#"{width}<w:shd w:val="clear" w:color="auto" w:fill="00FF00"/>"#);
    let mut v = with_banner(&(table(BANNER, [width; 4]) + &table("", [width, width, width, &green])));
    let was = cells(&mut v);
    at_cell(&mut v, 0, (0, 0), 2, 2);
    let look = v.copy_format().unwrap();
    at_cell(&mut v, 2, (1, 0), 2, 2);
    assert!(v.paint_format(&look, false));
    // The table's style isn't on the other table, so its share is written out, beside the cell's width.
    let now = cells(&mut v);
    let painted = &now[6];
    for part in
        [width, r#"w:fill="1F3864""#, r#"<w:left w:val="single" w:sz="8" w:color="4472C4"/>"#, r#"<w:left w:w="200" w:type="dxa"/>"#]
    {
        assert!(painted.contains(part), "{part}: {painted}");
    }
    assert!(now[7].contains(r#"<w:left w:val="single" w:sz="8""#) && now[7].contains("00FF00"), "the line between them is one: {}", now[7]);
    assert_eq!(now[..4], was[..4]);
    let text = v.save().unwrap();
    let text = String::from_utf8(Package::read(&text).unwrap().part("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(text.contains(r#"<w:b w:val="1"/><w:color w:val="FFFFFF"/></w:rPr><w:t>cell2"#), "{text}");
    v.undo();
    assert_eq!(cells(&mut v), was);
    // In the same place of a table in the same style there's nothing to say.
    at_cell(&mut v, 0, (0, 1), 0, 5);
    assert!(v.paint_format(&look, false));
    assert_eq!(cells(&mut v), was);
    // A plain cell takes the color and lines off.
    at_cell(&mut v, 2, (0, 0), 0, 5);
    let plain = v.copy_format().unwrap();
    at_cell(&mut v, 0, (0, 0), 0, 5);
    v.paint_format(&plain, false);
    let bare = &cells(&mut v)[0];
    assert!(bare.contains(r#"w:fill="auto""#) && bare.contains(r#"<w:top w:val="nil"/>"#), "{bare}");
    // Some of a cell's text is only text.
    at_cell(&mut v, 2, (1, 1), 0, 2);
    let part = v.copy_format().unwrap();
    at_cell(&mut v, 2, (0, 0), 1, 1);
    v.paint_format(&part, false);
    assert!(!cells(&mut v)[4].contains("00FF00"));
}

#[test]
fn a_part_of_a_table_gives_its_cells_its_own_sides() {
    // Only the header's outside has a line, so its first cell has none on the right.
    let mut v = with_banner(&(table(BANNER, [""; 4]) + &table("", [""; 4])));
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let sheet = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let red = ["top", "left", "bottom", "right"].map(|s| format!(r#"<w:{s} w:val="single" w:sz="24" w:color="FF0000"/>"#)).concat();
    let sides = format!(r#"<w:tcPr><w:tcBorders>{red}<w:insideV w:val="nil"/></w:tcBorders><w:shd"#);
    assert!(sheet.contains("<w:tcPr><w:shd"));
    pkg.replace("word/styles.xml", sheet.replace("<w:tcPr><w:shd", &sides).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    at_cell(&mut v, 0, (0, 0), 0, 5);
    let look = v.copy_format().unwrap();
    at_cell(&mut v, 2, (0, 0), 0, 5);
    v.paint_format(&look, false);
    let painted = &cells(&mut v)[4];
    assert_eq!(painted.matches("FF0000").count(), 3, "{painted}");
    assert!(!painted.contains("<w:right w:val=\"single\""), "{painted}");
}

#[test]
fn a_painted_cells_side_replaces_what_the_next_cell_says_about_it() {
    let red = r#"<w:tcBorders><w:left w:val="single" w:sz="24" w:color="FF0000"/><w:right w:val="single" w:sz="24" w:color="FF0000"/></w:tcBorders>"#;
    let mut v = doc(&table("", ["", red, "", ""]));
    at_cell(&mut v, 0, (1, 0), 0, 5);
    let plain = v.copy_format().unwrap();
    at_cell(&mut v, 0, (0, 0), 0, 5);
    v.paint_format(&plain, false);
    let next = &cells(&mut v)[1];
    assert!(next.contains(r#"<w:left w:val="nil"/>"#) && next.contains(r#"<w:right w:val="single" w:sz="24""#), "{next}");
}

#[test]
fn painting_a_cell_is_tracked() {
    let mut v = doc(&table("", [r#"<w:shd w:val="clear" w:color="auto" w:fill="00FF00"/>"#, "", "", ""]));
    v.set_author("Me");
    v.set_tracking(true);
    let was = cells(&mut v);
    at_cell(&mut v, 0, (0, 0), 0, 5);
    let look = v.copy_format().unwrap();
    at_cell(&mut v, 0, (1, 1), 0, 5);
    v.paint_format(&look, false);
    let now = &cells(&mut v)[3];
    assert!(now.contains("00FF00") && now.contains(r#"<w:tcPrChange w:id=""#) && now.contains(r#"w:author="Me""#), "{now}");
    v.set_tracking(false);
    v.resolve_revisions(false);
    assert_eq!(cells(&mut v)[3], was[3]);
}
