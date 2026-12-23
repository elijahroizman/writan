//! Columns of text (`w:cols`): how pages are cut into them, drawn, clicked and edited.

use office_core::model::{Document, Kind};
use office_engine::display::Item;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::commands::LATEX_MATH_PREFIX;
use super::*;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// US Letter with one-inch margins: 624 px of text across, 864 down.
fn sect(extra: &str) -> String {
    format!(
        r#"<w:sectPr>{extra}<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>"#
    )
}

fn para(text: &str) -> String {
    format!(r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// A paragraph ending a section with these properties.
fn ends(text: &str, sect_pr: &str) -> String {
    format!(r#"<w:p><w:pPr><w:spacing w:after="0"/>{sect_pr}</w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

fn lines(prefix: &str, n: usize) -> String {
    (0..n).map(|i| para(&format!("{prefix} {i}"))).collect()
}

/// A document whose body is `body` (its last section's properties included).
fn open(body: &str) -> WordView {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: Vec::new() };
    let bytes = office_core::Compiler::new().with_layer(crate::Words).write(&doc, Kind::Word).unwrap();
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (start, end) = (xml.find("<w:body>").unwrap(), xml.find("</w:body>").unwrap());
    let xml = format!("{}<w:body>{body}{}", &xml[..start], &xml[end..]);
    assert!(xml.contains(W));
    pkg.replace("word/document.xml", xml.into_bytes()).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

fn laid(body: &str) -> (WordView, FixedMeasurer) {
    let mut host = FixedMeasurer::default();
    let mut v = open(body);
    v.layout(&mut host);
    (v, host)
}

/// Each page's parts as (section, column, body x).
fn columns(v: &WordView) -> Vec<Vec<(usize, u32, f64)>> {
    v.pages.iter().map(|p| p.parts().map(|q| (q.section, q.column, q.body_x)).collect()).collect()
}

/// The text drawn on a page, with each run's x.
fn texts(v: &mut WordView, host: &mut FixedMeasurer, page: usize) -> Vec<(String, f64, f64)> {
    fn walk(items: &[Item], dx: f64, dy: f64, out: &mut Vec<(String, f64, f64)>) {
        for it in items {
            match it {
                Item::Text { x, y, text, .. } => out.push((text.clone(), dx + x, dy + y)),
                Item::Group { x, y, items, .. } => walk(items, dx + x, dy + y, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&v.paint(host, page).items, 0.0, 0.0, &mut out);
    out
}

#[test]
fn reads_column_settings() {
    let s = |cols: &str| {
        crate::Section::parse(&office_core::xml::parse_element(&format!(r#"<w:sectPr xmlns:w="{W}"><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>{cols}</w:sectPr>"#)).unwrap())
    };
    let px =
        |b: Vec<(office_core::units::Emu, office_core::units::Emu)>| b.into_iter().map(|(x, w)| (x.twips(), w.twips())).collect::<Vec<_>>();
    assert_eq!(px(s("").column_boxes()), [(0, 9360)]);
    let two = s(r#"<w:cols w:num="2" w:space="720" w:sep="1"/>"#);
    assert!(two.column_line);
    assert_eq!(px(two.column_boxes()), [(0, 4320), (5040, 4320)]);
    // Word's half inch between them when the file doesn't say.
    assert_eq!(px(s(r#"<w:cols w:num="3"/>"#).column_boxes()), [(0, 2640), (3360, 2640), (6720, 2640)]);
    let unequal = s(r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#);
    assert_eq!(px(unequal.column_boxes()), [(0, 5760), (6480, 2880)]);
    // Set widths count only while the columns aren't said to be equal.
    let equal = s(r#"<w:cols w:num="2" w:space="720" w:equalWidth="1"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#);
    assert_eq!(px(equal.column_boxes()), [(0, 4320), (5040, 4320)]);
    // Columns too narrow for any text are one column.
    assert_eq!(px(s(r#"<w:cols w:num="2" w:space="12000"/>"#).column_boxes()), [(0, 9360)]);

    // Choosing a number of columns makes them equal again.
    let mut el = office_core::xml::parse_element(&format!(
        r#"<w:sectPr xmlns:w="{W}"><w:cols w:num="2" w:space="720" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols></w:sectPr>"#
    ))
    .unwrap();
    let mut three = crate::Section::parse(&el);
    three.columns = 3;
    three.patch(&mut el);
    let back = crate::Section::parse(&el);
    assert_eq!((back.columns, back.column_widths.len(), back.column_space.twips()), (3, 0, 720));
}

#[test]
fn text_runs_down_one_column_and_on_into_the_next() {
    let cols = r#"<w:cols w:num="2" w:space="720"/>"#;
    let (mut v, mut host) = laid(&format!("{}{}", lines("Line", 150), sect(cols)));
    let x0 = emu_px(office_core::units::Emu::from_twips(1440));
    let x1 = x0 + emu_px(office_core::units::Emu::from_twips(5040));
    assert_eq!(columns(&v)[0], [(0, 0, x0), (0, 1, x1)], "{:?}", columns(&v));
    // The second column goes on from where the first stops, and the next page from the second.
    let p = &v.pages[0];
    let parts: Vec<PagePart> = p.parts().collect();
    assert!((parts[1].top - parts[0].bottom).abs() < 1e-6 && parts[0].bottom > parts[0].top);
    assert!((v.pages[1].top - parts[1].bottom).abs() < 1e-6);
    assert_eq!(parts[1].body_y, parts[0].body_y);
    // Text is laid out across a column, not the page.
    let BlockBox::Para(pb) = &v.sections[0].flow.blocks[0] else { panic!() };
    assert!((pb.layout.width - emu_px(office_core::units::Emu::from_twips(4320))).abs() < 0.01);
    // And drawn in both columns.
    let shown = texts(&mut v, &mut host, 0);
    assert!(shown.iter().any(|(_, x, _)| (*x - x0).abs() < 1.0));
    assert!(shown.iter().any(|(_, x, _)| (*x - x1).abs() < 1.0), "{shown:?}");
    // Headers, footers and the page number keep to the page.
    assert_eq!(v.pages[0].number, 1);
    assert_eq!(v.pages[1].number, 2);
    // A one-column document has one part per page.
    let (one, _) = laid(&format!("{}{}", lines("Line", 150), sect("")));
    assert!(one.pages.iter().all(|p| p.more.is_empty()));
}

#[test]
fn a_column_break_goes_on_in_the_next_column_and_a_page_break_on_the_next_page() {
    let cols = r#"<w:cols w:num="2" w:space="720"/>"#;
    let col_break = r#"<w:p><w:r><w:t>Before</w:t><w:br w:type="column"/><w:t>After</w:t></w:r></w:p>"#;
    let (v, _) = laid(&format!("{}{col_break}{}{}", para("Top"), para("More"), sect(cols)));
    assert_eq!(v.page_count(), 1);
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    assert_eq!(parts.len(), 2);
    // "Top" and "Before" in the first column, "After" and "More" in the second.
    let unit = parts[0].bottom - parts[0].top;
    assert!(parts[1].content_bottom - parts[1].top > unit * 0.9, "{parts:?}");

    // Two column breaks in a row leave the page.
    let both = r#"<w:p><w:r><w:t>A</w:t><w:br w:type="column"/><w:t>B</w:t><w:br w:type="column"/><w:t>C</w:t></w:r></w:p>"#;
    let (v, _) = laid(&format!("{both}{}", sect(cols)));
    assert_eq!(columns(&v).iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);

    // A page break skips the columns left.
    let page_break = r#"<w:p><w:r><w:t>A</w:t><w:br w:type="page"/><w:t>B</w:t></w:r></w:p>"#;
    let (v, _) = laid(&format!("{page_break}{}", sect(cols)));
    assert_eq!(columns(&v).iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);

    // In one column, a column break starts a page, as in Word.
    let (v, _) = laid(&format!("{col_break}{}", sect("")));
    assert_eq!(v.page_count(), 2);
}

#[test]
fn a_continuous_break_puts_columns_under_a_heading_and_levels_them_before_the_next() {
    let two = sect(r#"<w:type w:val="continuous"/><w:cols w:num="2" w:space="720"/>"#);
    let one = sect(r#"<w:type w:val="continuous"/>"#);
    let body = format!(
        "{}{}{}{}{}",
        ends("Heading across the page", &sect("")),
        lines("Two", 9),
        ends("Last of two", &two),
        lines("After", 2),
        one,
    );
    let (v, _) = laid(&body);
    assert_eq!(v.page_count(), 1, "{:?}", columns(&v));
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    assert_eq!(parts.iter().map(|p| (p.section, p.column)).collect::<Vec<_>>(), [(0, 0), (1, 0), (1, 1), (2, 0)]);
    // The columns start under the heading, side by side.
    assert!(parts[1].body_y > parts[0].body_y && parts[1].body_y == parts[2].body_y);
    // Ten lines in two columns: five each.
    let height = |p: &PagePart| p.content_bottom - p.top;
    assert!((height(&parts[1]) - height(&parts[2])).abs() < 0.01, "{parts:?}");
    // The text after them goes on under the longer.
    assert!((parts[3].body_y - (parts[1].body_y + parts[1].bottom - parts[1].top)).abs() < 0.01, "{parts:?}");

    // An odd number of lines: the first column takes the extra one.
    let body = format!("{}{}{}{}{}", ends("Heading", &sect("")), lines("Two", 8), ends("Last", &two), lines("After", 2), one);
    let (v, _) = laid(&body);
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    assert!(height(&parts[1]) > height(&parts[2]));

    // The document's last section's columns aren't levelled.
    let body = format!("{}{}{two}", ends("Heading", &sect("")), lines("Two", 9));
    let (v, _) = laid(&body);
    assert_eq!(v.pages[0].parts().count(), 2, "{:?}", columns(&v));
}

#[test]
fn columns_of_different_widths_each_wrap_their_own_text() {
    let cols = r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#;
    let long = "word ".repeat(60);
    let body: String = (0..30).map(|i| para(&format!("{i} {long}"))).collect();
    let (v, _) = laid(&format!("{body}{}", sect(cols)));
    let (wide, narrow) = (emu_px(office_core::units::Emu::from_twips(5760)), emu_px(office_core::units::Emu::from_twips(2880)));
    let p = &v.pages[0];
    let parts: Vec<PagePart> = p.parts().collect();
    assert_eq!(parts.len(), 2);
    let flow = &v.sections[0].flow;
    // Each paragraph is laid out across the narrowest column it's in, so none runs past its column.
    for b in &flow.blocks {
        let BlockBox::Para(pb) = b else { continue };
        let top = pb.y;
        let bottom = pb.y + pb.layout.height;
        let widths: Vec<f64> = parts
            .iter()
            .filter(|q| q.top < bottom - 0.01 && q.bottom > top + 0.01)
            .map(|q| if q.column == 0 { wide } else { narrow })
            .collect();
        if let Some(w) = widths.iter().copied().reduce(f64::min) {
            assert!((pb.layout.width - w).abs() < 0.01, "{} in {widths:?}", pb.layout.width);
        }
    }
    // The first paragraph fills the wide column.
    let BlockBox::Para(first) = &flow.blocks[0] else { panic!() };
    assert!((first.layout.width - wide).abs() < 0.01);
}

#[test]
fn the_line_between_columns_is_drawn_in_the_middle_of_the_space() {
    let (mut v, mut host) = laid(&format!("{}{}", lines("Line", 80), sect(r#"<w:cols w:num="2" w:space="720" w:sep="1"/>"#)));
    let x = emu_px(office_core::units::Emu::from_twips(1440 + 4320 + 360));
    let found = v
        .paint(&mut host, 0)
        .items
        .iter()
        .any(|it| matches!(it, Item::Line { x1, x2, y1, y2, .. } if (x1 - x).abs() < 0.5 && x1 == x2 && y2 > y1));
    assert!(found);
    let (mut v, mut host) = laid(&format!("{}{}", lines("Line", 80), sect(r#"<w:cols w:num="2" w:space="720"/>"#)));
    let found = v.paint(&mut host, 0).items.iter().any(|it| matches!(it, Item::Line { x1, x2, .. } if (x1 - x).abs() < 0.5 && x1 == x2));
    assert!(!found);
}

#[test]
fn clicking_typing_and_moving_the_caret_work_in_every_column() {
    let (mut v, mut host) = laid(&format!("{}{}", lines("Line", 150), sect(r#"<w:cols w:num="2" w:space="720"/>"#)));
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    let (left, right) = (parts[0], parts[1]);
    // A click at the top of the second column lands in the paragraph that starts it.
    let at = v.hit(&mut host, 0, right.body_x + 2.0, right.body_y + 2.0).unwrap();
    let first_right = v.sections[0].flow.blocks.iter().position(|b| b.top_y() >= right.top - 0.01).unwrap();
    assert_eq!(at.path, Path::top(first_right as u32));
    let at_left = v.hit(&mut host, 0, left.body_x + 2.0, left.body_y + 2.0).unwrap();
    assert_eq!(at_left.path, Path::top(0));
    // The caret shows there, in the second column.
    v.set_selection(Selection::caret(at.clone()));
    let caret = v.overlay(&mut host).caret.unwrap();
    assert_eq!(caret.0, 0);
    assert!(caret.1 >= right.body_x - 0.01 && (caret.2 - right.body_y).abs() < 2.0, "{caret:?} {right:?}");
    // Up from there goes to the bottom of the first column.
    v.move_caret(&mut host, super::commands::Move::Up, false);
    let up = v.overlay(&mut host).caret.unwrap();
    assert!(up.1 < right.body_x && up.2 > right.body_y + 100.0, "{up:?}");
    // Typing there reflows the columns.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.insert_text(&"many more words ".repeat(40));
    v.layout(&mut host);
    let after: Vec<PagePart> = v.pages[0].parts().collect();
    let now_right = v.sections[0].flow.blocks.iter().position(|b| b.top_y() >= after[1].top - 0.01).unwrap();
    assert!(now_right < first_right, "{now_right} {first_right}");
    // A selection from one column into the next is drawn in both.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(first_right as u32 + 20), 0) });
    let rects = v.overlay(&mut host).rects;
    assert!(rects.iter().any(|r| r.0 == 0 && r.1 < after[1].body_x) && rects.iter().any(|r| r.0 == 0 && r.1 >= after[1].body_x - 0.01));
}

#[test]
fn footnotes_go_at_the_bottom_of_their_column() {
    let note_ref = |i: usize, id: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>Ref {i}</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r></w:p>"#
        )
    };
    let mut body = String::new();
    for i in 0..120 {
        body += &if i == 3 {
            note_ref(i, "1")
        } else if i == 70 {
            note_ref(i, "2")
        } else {
            para(&format!("Line {i}"))
        };
    }
    body += &sect(r#"<w:cols w:num="2" w:space="720"/>"#);
    let bytes = {
        let v = open(&body);
        let mut pkg =
            office_core::opc::Package::read(&office_core::Compiler::new().with_layer(crate::Words).write(&v.doc, Kind::Word).unwrap())
                .unwrap();
        let xml = format!(
            r#"<w:footnotes xmlns:w="{W}"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:t>first note</w:t></w:r></w:p></w:footnote><w:footnote w:id="2"><w:p><w:r><w:t>second note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
        );
        pkg.put("word/footnotes.xml", xml.into_bytes(), "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml");
        pkg.relate("word/document.xml", "footnotes", "word/footnotes.xml").unwrap();
        pkg.to_bytes().unwrap()
    };
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    v.layout(&mut host);
    let p = v.pages[0].clone();
    let parts: Vec<PagePart> = p.parts().collect();
    assert_eq!(parts.len(), 2);
    let places = note_places(&p);
    assert_eq!(places.len(), 2, "{places:?}");
    let col_w = emu_px(office_core::units::Emu::from_twips(4320));
    assert!((places[0].x - parts[0].body_x).abs() < 0.01 && (places[0].width - col_w).abs() < 0.01);
    assert!((places[1].x - parts[1].body_x).abs() < 0.01, "{places:?}");
    // Both at the bottom of the page, above the margin.
    assert!(places.iter().all(|n| n.y + n.slice.bottom <= p.notes_bottom + 0.01 && n.y > p.height / 2.0));
    // Each column stops above its own notes.
    for (part, n) in parts.iter().zip(&places) {
        assert!(part.body_y + part.content_bottom - part.top <= n.y + n.slice.top - NOTE_SEPARATOR + 0.01);
    }
    // Clicking a note picks the one in that column.
    let y = places[1].y + (places[1].slice.top + places[1].slice.bottom) / 2.0;
    assert_eq!(v.note_at(0, parts[1].body_x + 5.0, y), Some(places[1].slice.note));
    assert!(v.edit_note(&mut host, 0, parts[1].body_x + 5.0, y));
    assert!(v.overlay(&mut host).caret.is_some_and(|c| c.1 >= parts[1].body_x - 0.01));
}

/// A part's section, column, and stretch and place in hundredths of a pixel.
type Placed = (usize, u32, i64, i64, i64, i64);

#[test]
fn pages_kept_while_typing_match_pages_made_again() {
    use super::paginate::paginate_full;
    let two = sect(r#"<w:type w:val="continuous"/><w:cols w:num="2" w:space="720"/>"#);
    let three = sect(r#"<w:type w:val="continuous"/><w:cols w:num="3" w:space="360"/>"#);
    let col_break = r#"<w:p><w:r><w:t>Before</w:t><w:br w:type="column"/><w:t>After</w:t></w:r></w:p>"#;
    let body = format!(
        "{}{}{col_break}{}{}{}{}{}",
        ends("Heading", &sect("")),
        lines("Two", 130),
        lines("Two more", 20),
        ends("Last of two", &two),
        lines("Three", 200),
        ends("Last of three", &three),
        sect(r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#),
    );
    let mut host = FixedMeasurer::default();
    let mut v = open(&body);
    let check = |v: &mut WordView, host: &mut FixedMeasurer, label: &str| {
        v.layout(host);
        let kept = v.pages.clone();
        let (full, _) = paginate_full(v, host);
        let shape = |pages: &[Page]| -> Vec<Vec<Placed>> {
            let r = |x: f64| (x * 100.0).round() as i64;
            pages
                .iter()
                .map(|p| p.parts().map(|q| (q.section, q.column, r(q.top), r(q.bottom), r(q.body_x), r(q.body_y))).collect())
                .collect()
        };
        assert_eq!(shape(&kept), shape(&full), "{label}");
        assert_eq!(kept.iter().map(|p| p.number).collect::<Vec<_>>(), full.iter().map(|p| p.number).collect::<Vec<_>>(), "{label}");
    };
    check(&mut v, &mut host, "opened");
    for (step, block) in [5u32, 60, 140, 160, 200, 300, 380].into_iter().enumerate() {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), 0)));
        v.insert_text(&"typing that wraps ".repeat(12));
        check(&mut v, &mut host, &format!("typed {step}"));
        v.enter();
        check(&mut v, &mut host, &format!("enter {step}"));
        v.backspace(false);
        check(&mut v, &mut host, &format!("backspace {step}"));
    }
    v.undo();
    check(&mut v, &mut host, "undo");
}

#[test]
fn columns_with_footnotes_still_end_level_before_a_continuous_break() {
    let two = sect(r#"<w:type w:val="continuous"/><w:cols w:num="2" w:space="720"/>"#);
    let one = sect(r#"<w:type w:val="continuous"/>"#);
    let reference =
        r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>Noted</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let body = format!("{}{reference}{}{}{}{one}", ends("Heading", &sect("")), lines("Two", 9), ends("Last", &two), lines("After", 2));
    let bytes = super::tests::noted_doc("", "footnote", &[("1", "the note")]);
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (start, end) = (xml.find("<w:body>").unwrap(), xml.find("</w:body>").unwrap());
    pkg.replace("word/document.xml", format!("{}<w:body>{body}{}", &xml[..start], &xml[end..]).into_bytes()).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    assert_eq!(v.page_count(), 1, "{:?}", columns(&v));
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    assert_eq!(parts.iter().map(|p| (p.section, p.column)).collect::<Vec<_>>(), [(0, 0), (1, 0), (1, 1), (2, 0)]);
    // Within a line of each other (the line with the reference is taller).
    let height = |p: &PagePart| p.content_bottom - p.top;
    assert!((height(&parts[1]) - height(&parts[2])).abs() < 17.0, "{parts:?}");
    // The note stays at the bottom of the first column.
    let places = note_places(&v.pages[0]);
    assert_eq!(places.len(), 1);
    assert!((places[0].x - parts[1].body_x).abs() < 0.01 && places[0].y > parts[3].body_y);
    // Only its own column's clicks go to it, those in the space beside it too.
    let y = places[0].y + (places[0].slice.top + places[0].slice.bottom) / 2.0;
    assert_eq!(v.note_at(0, parts[1].body_x + 280.0, y), Some(places[0].slice.note));
    assert_eq!(v.note_at(0, parts[2].body_x + 5.0, y), None);
}

/// Each block's width in section `si`.
fn block_widths(v: &WordView, si: usize) -> Vec<i64> {
    let width = |b: &BlockBox| match b {
        BlockBox::Para(p) => p.layout.width,
        BlockBox::Table(t) => t.width,
        _ => 0.0,
    };
    v.sections[si].flow.blocks.iter().map(|b| width(b).round() as i64).collect()
}

#[test]
fn text_in_uneven_columns_never_passes_its_column_and_an_edit_lays_out_as_opening_does() {
    let uneven =
        r#"<w:type w:val="continuous"/><w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#;
    // Long enough that widening one paragraph after another doesn't come to an end by itself.
    let text: String = (0..400).map(|i| para(&format!("{i} {}", "word ".repeat(20 + (i * 37) % 90)))).collect();
    let mut host = FixedMeasurer::default();
    let mut v = open(&format!("{}{text}{}", ends("Heading", &sect("")), sect(uneven)));
    let check = |v: &mut WordView, host: &mut FixedMeasurer, label: &str| {
        v.layout(host);
        let blocks = &v.sections[1].flow.blocks;
        for part in v.pages.iter().flat_map(Page::parts).filter(|q| q.section == 1) {
            let column = [384.0, 192.0][part.column as usize];
            for b in blocks.iter().filter(|b| b.top_y() < part.bottom - 0.01 && b.bottom_y() > part.top + 0.01) {
                assert!(!wider(b, 0.0, &part, column), "{label}: {:?} is wider than its column, {column}", b.path());
            }
        }
        let edited = block_widths(v, 1);
        v.fonts_changed();
        v.layout(host);
        assert_eq!(edited, block_widths(v, 1), "{label}");
    };
    check(&mut v, &mut host, "opened");
    // In the columns, and in the section above them, which moves where they start.
    for (block, text) in [(3, "wide text "), (200, "wide text "), (0, "a longer heading that wraps ")] {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), 0)));
        v.insert_text(&text.repeat(12));
        check(&mut v, &mut host, &format!("typed in {block}"));
    }
}

#[test]
fn a_table_in_uneven_columns_is_as_wide_as_the_column_it_is_in() {
    let cols = r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#;
    let table = r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/></w:tblPr><w:tblGrid><w:gridCol w:w="4680"/><w:gridCol w:w="4680"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl>"#;
    let (v, _) =
        laid(&format!("{}{table}<w:p><w:r><w:br w:type=\"column\"/></w:r></w:p>{table}{}{}", para("Top"), para("End"), sect(cols)));
    let widths = block_widths(&v, 0);
    assert_eq!((widths[1], widths[3]), (384, 192), "{widths:?}");
}

/// [`open`] with `kind` notes (`footnote` or `endnote`), numbered from 1.
fn open_noted(body: &str, kind: &str, notes: &[&str]) -> WordView {
    let ids: Vec<String> = (1..=notes.len()).map(|i| i.to_string()).collect();
    let notes: Vec<(&str, &str)> = ids.iter().map(String::as_str).zip(notes.iter().copied()).collect();
    let mut pkg = office_core::opc::Package::read(&super::tests::noted_doc("", kind, &notes)).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (start, end) = (xml.find("<w:body>").unwrap(), xml.find("</w:body>").unwrap());
    pkg.replace("word/document.xml", format!("{}<w:body>{body}{}", &xml[..start], &xml[end..]).into_bytes()).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

fn noted_para(text: &str, kind: &str, id: usize) -> String {
    format!(r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>{text}</w:t></w:r><w:r><w:{kind}Reference w:id="{id}"/></w:r></w:p>"#)
}

/// Whether what a column shows of a block, which is `dy` further down, is wider than it: a paragraph's
/// lines there, in a content control too, or a table that starts there.
fn wider(b: &BlockBox, dy: f64, part: &PagePart, width: f64) -> bool {
    match b {
        BlockBox::Para(p) => p.layout.lines.iter().any(|l| {
            let here = dy + p.y + l.top >= part.top - 0.01 && dy + p.y + l.top < part.bottom - 0.01;
            // (The space after a line's last word hangs over its end.)
            let text = |f: &&office_engine::para::Frag| f.x + f.width - 12.0 > width;
            here && l.frags.iter().any(|f| text(&f))
        }),
        BlockBox::Preview { y, flow, .. } => flow.blocks.iter().any(|b| wider(b, dy + y, part, width)),
        BlockBox::Table(t) => dy + t.y >= part.top - 0.01 && b.across().is_some_and(|w| w > width + 0.01),
        BlockBox::Empty { .. } => false,
    }
}

/// Lays `v` out and checks that its pages are the ones made from scratch, that every line and note
/// is above the bottom margin, and that no note is drawn over another.
fn check_pages(v: &mut WordView, host: &mut FixedMeasurer, label: &str) {
    let widths = |v: &WordView| -> Vec<Option<f64>> { v.sections.iter().flat_map(|s| &s.flow.blocks).map(BlockBox::across).collect() };
    v.layout(host);
    let (kept, kept_widths) = (v.pages.clone(), widths(v));
    let (full, _) = super::paginate::paginate_full(v, host);
    let r = |x: f64| (x * 100.0).round() as i64;
    let shape = |pages: &[Page]| -> Vec<Vec<Vec<i64>>> {
        let part = |p: &Page, q: PagePart| {
            let mut out = vec![q.section as i64, q.column as i64, r(q.top), r(q.bottom), r(q.body_x), r(q.body_y)];
            let notes = p.footnotes[q.footnotes.0 as usize..q.footnotes.1 as usize].iter();
            let notes = notes.chain(&p.endnotes[q.endnotes.0 as usize..q.endnotes.1 as usize]);
            out.extend(notes.flat_map(|n| [n.note as i64, r(n.top), r(n.bottom)]));
            out
        };
        pages.iter().map(|p| p.parts().map(|q| part(p, q)).collect()).collect()
    };
    assert_eq!(shape(&kept), shape(&full), "{label}");
    // And as on opening, with nothing left of the layout before the edit.
    v.dirty = Dirty::Full;
    v.layout_full(host);
    assert_eq!(shape(&kept), shape(&v.pages), "{label}: laid out differently on opening");
    assert_eq!(kept_widths, widths(v), "{label}: other widths on opening");
    // Each column starts at the top of a block, or partway through one.
    // (One that notes fill, as they do from the page before, has only a little of the flow.)
    for part in v.pages.iter().flat_map(Page::parts).filter(|p| p.bottom > p.top + 0.21) {
        let starts = |b: &BlockBox| b.top_y() <= part.top + 0.01 && b.bottom_y() > part.top + 0.01;
        assert!(v.sections[part.section].flow.blocks.iter().any(starts), "{label}: a column starts at {}", part.top);
    }
    // They go on where the one before ends, and nothing in them is wider.
    for (si, s) in v.sections.iter().enumerate() {
        let parts: Vec<PagePart> = v.pages.iter().flat_map(Page::parts).filter(|p| p.section == si).collect();
        assert!(parts.windows(2).all(|p| (p[0].bottom - p[1].top).abs() < 0.01), "{label}: section {si}'s columns don't follow on");
        let columns: Vec<f64> = s.section.column_boxes().iter().map(|c| emu_px(c.1).max(24.0)).collect();
        for part in parts {
            // (A drop cap can be left above its paragraph, though they're beside each other.)
            let blocks = s.flow.blocks.iter().filter(|b| !matches!(b, BlockBox::Para(p) if p.spec.floats));
            let mut inside = blocks.filter(|b| b.top_y() < part.bottom - 0.01 && b.bottom_y() > part.top + 0.01);
            let wide = inside.find(|b| wider(b, 0.0, &part, columns[part.column as usize]));
            assert!(wide.is_none(), "{label}: {:?} is wider than its column", wide.map(BlockBox::path));
        }
    }
    // Every note goes on where it stopped, to its end, across the width of the column it's in.
    let slices: Vec<NoteSlice> = kept.iter().flat_map(|p| p.footnotes.iter().chain(&p.endnotes)).copied().collect();
    for n in slices.iter().map(|s| s.note).collect::<std::collections::BTreeSet<_>>() {
        let of: Vec<&NoteSlice> = slices.iter().filter(|s| s.note == n).collect();
        let note = v.note_shown(host, n, None).unwrap();
        assert!(of[0].top == 0.0 && of.windows(2).all(|s| s[0].bottom == s[1].top), "{label}: {of:?}");
        assert!((of[of.len() - 1].bottom - note.flow.height).abs() < 0.01, "{label}: {of:?} of {}", note.flow.height);
        for s in &of {
            let part = PagePart { top: s.top, bottom: s.bottom, ..kept[0].part() };
            let wide = note.flow.blocks.iter().find(|b| wider(b, 0.0, &part, s.width));
            assert!(wide.is_none(), "{label}: note {n} is wider than its column: {of:?}");
        }
    }
    for (i, p) in kept.iter().enumerate() {
        let bottom = p.height - 96.0 + 0.01;
        assert!(p.parts().all(|q| q.body_y + q.content_bottom - q.top <= bottom), "{label}: text past page {i}");
        for q in p.parts().filter(|q| q.footnotes.0 < q.footnotes.1) {
            let notes = p.footnotes[q.footnotes.0 as usize..q.footnotes.1 as usize].chunk_by(|a, b| a.x == b.x);
            let notes = notes.map(|n| n.iter().map(|n| n.bottom - n.top).sum::<f64>()).fold(0.0, f64::max);
            let end = q.body_y + q.content_bottom - q.top + NOTE_SEPARATOR + notes;
            assert!(end <= q.notes_bottom + 11.0, "{label}: text over the notes on page {i}");
        }
        let places = note_places(p);
        for (k, a) in places.iter().enumerate() {
            let (top, end) = (a.y + a.slice.top, a.y + a.slice.bottom);
            // The space after a note's last paragraph can go past the page; its lines can't.
            assert!(end <= bottom + 11.0, "{label}: note past page {i}: {a:?}");
            for b in &places[..k] {
                let beside = a.x >= b.x + b.width - 0.01 || b.x >= a.x + a.width - 0.01;
                assert!(beside || top >= b.y + b.slice.bottom - 0.01 || end <= b.y + b.slice.top + 0.01, "{label}: {a:?} over {b:?}");
            }
        }
    }
}

const TWO: &str = r#"<w:type w:val="continuous"/><w:cols w:num="2" w:space="720"/>"#;
const THREE: &str = r#"<w:type w:val="continuous"/><w:cols w:num="3" w:space="720"/>"#;
const ONE: &str = r#"<w:type w:val="continuous"/>"#;
const CAP: &str = r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="2" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/><w:spacing w:after="0"/></w:pPr><w:r><w:t>T</w:t></w:r></w:p>"#;
const COLUMN_BREAK: &str = r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>Before</w:t><w:br w:type="column"/></w:r></w:p>"#;

fn type_at(v: &mut WordView, block: u32, text: &str) {
    v.set_selection(Selection::caret(Pos::new(Path::top(block), 0)));
    v.insert_text(text);
}

#[test]
fn an_edit_above_columns_moves_every_one_of_them() {
    let mut host = FixedMeasurer::default();
    let above = format!("{}{}", lines("Above", 3), ends("Last above", &sect("")));
    let mut v = open(&format!("{above}{COLUMN_BREAK}{}{}", lines("Right", 3), sect(TWO)));
    check_pages(&mut v, &mut host, "opened");
    type_at(&mut v, 0, &"a longer heading that wraps ".repeat(12));
    check_pages(&mut v, &mut host, "heading wrapped");
}

#[test]
fn a_section_that_found_no_room_above_keeps_a_page_of_its_own() {
    // The columns' first paragraph doesn't fit under the lines above, so all of them move.
    let tall = r#"<w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>one</w:t><w:br/><w:t>two</w:t><w:br/><w:t>three</w:t><w:br/><w:t>four</w:t></w:r></w:p>"#;
    let mut host = FixedMeasurer::default();
    let above = format!("{}{}", lines("Above", 51), ends("Last above", &sect("")));
    let mut v = open(&format!("{above}{tall}{COLUMN_BREAK}{}{}", lines("Right", 30), sect(TWO)));
    check_pages(&mut v, &mut host, "opened");
    assert!(!v.pages[1].joins && v.pages[1].section == 1, "{:?}", columns(&v));
    type_at(&mut v, 70, &"typing that wraps ".repeat(12));
    check_pages(&mut v, &mut host, "typed in the second column");
}

#[test]
fn level_columns_are_levelled_again_after_an_edit_before_a_column_break() {
    let mut host = FixedMeasurer::default();
    let body =
        format!("{}{COLUMN_BREAK}{}{}{}{}", lines("Left", 2), lines("Rest", 10), ends("Last", &sect(THREE)), para("After"), sect(ONE));
    let mut v = open(&body);
    check_pages(&mut v, &mut host, "opened");
    type_at(&mut v, 0, &"typing that wraps ".repeat(14));
    check_pages(&mut v, &mut host, "typed in the first column");
}

#[test]
fn notes_and_rows_that_dont_fit_a_short_column_go_on_to_a_full_one() {
    let mut host = FixedMeasurer::default();
    let above = |n: usize| format!("{}{}", lines("Above", n), ends("Last above", &sect("")));
    let long = "note words ".repeat(400);
    for kind in ["footnote", "endnote"] {
        for n in [20, 40, 46, 48, 49, 50] {
            let body = format!("{}{}{}{}", above(n), noted_para("Noted", kind, 1), para("End"), sect(TWO));
            let mut v = open_noted(&body, kind, &[&long]);
            check_pages(&mut v, &mut host, &format!("{kind} under {n} lines"));
            type_at(&mut v, 0, &"a longer line that wraps ".repeat(12));
            check_pages(&mut v, &mut host, &format!("{kind} under {n} lines, typed above"));
        }
    }
    // A row too tall for what's left of the second column.
    let tall = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="6000" w:hRule="exact"/></w:trPr><w:tc><w:p/></w:tc></w:tr></w:tbl>"#;
    let mut v = open(&format!("{}{COLUMN_BREAK}{tall}{}{}", above(40), para("End"), sect(TWO)));
    check_pages(&mut v, &mut host, "tall row");
}

#[test]
fn notes_of_three_sections_on_a_page_dont_cover_each_other() {
    let mut host = FixedMeasurer::default();
    let part =
        |id: usize, s: &str| format!("{}{}", noted_para("Noted", "footnote", id), if id < 3 { ends("Last", &sect(s)) } else { sect(s) });
    let body = format!("{}{}{}", part(1, ""), part(2, TWO), part(3, ONE));
    let mut v = open_noted(&body, "footnote", &["first note", "second note", "third note"]);
    check_pages(&mut v, &mut host, "opened");
    assert_eq!((v.page_count(), note_places(&v.pages[0]).len()), (1, 3));
}

#[test]
fn a_note_that_goes_on_in_the_next_column_is_clicked_where_it_is() {
    let mut host = FixedMeasurer::default();
    let long = "note words ".repeat(300);
    let body = format!(
        "{}{}{}{}",
        lines("Line", 45),
        noted_para("Noted", "footnote", 1),
        lines("Right", 5),
        sect(r#"<w:cols w:num="2" w:space="720"/>"#)
    );
    let mut v = open_noted(&body, "footnote", &[&long]);
    check_pages(&mut v, &mut host, "opened");
    let places = note_places(&v.pages[0]);
    assert_eq!(places.len(), 2, "{places:?}");
    let (x, y) = (places[1].x + 5.0, places[1].y + places[1].slice.top + 4.0);
    assert!(v.edit_note(&mut host, 0, x, y));
    let caret = v.overlay(&mut host).caret.unwrap();
    assert!(caret.1 >= places[1].x - 0.01 && (caret.2 - y).abs() < 20.0, "{caret:?} for a click at {x}, {y}");
}

#[test]
fn a_picture_after_a_column_break_in_its_paragraph_can_be_clicked() {
    super::tests::math_font();
    let mut host = FixedMeasurer::default();
    let paragraph = r#"<w:p><w:r><w:t>Before</w:t><w:br w:type="column"/><w:t>()</w:t></w:r></w:p>"#;
    let mut v = open(&format!("{}{paragraph}{}", lines("Line", 20), sect(r#"<w:cols w:num="2" w:space="720"/>"#)));
    v.set_selection(Selection::caret(Pos::new(Path::top(20), 8)));
    let tag = format!("{}{{\"v\":1,\"latex\":\"x\",\"w\":64,\"h\":20}}", LATEX_MATH_PREFIX);
    let omml = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#;
    assert!(v.insert_math(&tag, omml));
    v.layout(&mut host);
    let right = v.pages[0].more[0];
    assert!(v.click(&mut host, 0, right.body_x + 12.0, right.body_y + 10.0, false, 2));
    assert_eq!(v.state().math_tag.as_deref(), Some(tag.as_str()));
}

#[test]
fn a_levelled_column_has_room_for_the_header_rows_it_repeats() {
    let mut host = FixedMeasurer::default();
    let row = |pr: &str, text: &str| format!(r#"<w:tr>{pr}<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{text}</w:tc></w:tr>"#);
    // A table at the foot of the first column and text in the second, which between them fill the page.
    let table = row("<w:trPr><w:tblHeader/></w:trPr>", &lines("Header", 4)) + &row("", &para("row")).repeat(20);
    let mut repeats = 0;
    for after in 30..=54 {
        let grid = r#"<w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>"#;
        let text = format!("{}<w:tbl>{grid}{table}</w:tbl>{}", lines("Above", 30), lines("After", after));
        let cols = r#"<w:cols w:num="2" w:space="720"/>"#;
        let mut v = open(&format!("{text}{}{}{}", ends("Last", &sect(cols)), para("Next"), sect(ONE)));
        check_pages(&mut v, &mut host, &format!("{after} lines after"));
        repeats += v.pages[0].parts().filter(|p| p.section == 0 && p.repeat.is_some()).count();
    }
    assert!(repeats > 5, "{repeats} columns repeat the header");
}

/// A section's end with `more` after its columns: right to left, or footnotes across the page.
fn sect_with(cols: &str, more: &str) -> String {
    sect(cols).replace("</w:sectPr>", &format!("{more}</w:sectPr>"))
}

fn notes_across(n: u32) -> String {
    format!(r#"<w15:footnoteColumns xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" w15:val="{n}"/>"#)
}

#[test]
fn right_to_left_columns_start_at_the_right() {
    let cols = r#"<w:cols w:num="2" w:equalWidth="0" w:sep="1"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#;
    let (mut v, mut host) = laid(&format!("{}{COLUMN_BREAK}{}{}", lines("First", 4), lines("Second", 3), sect_with(cols, "<w:bidi/>")));
    // Six and three inches of text on 8.5, with half an inch between: the wide one first, on the right.
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    assert_eq!((parts[0].body_x, parts[1].body_x), (96.0 + 192.0 + 48.0, 96.0));
    let shown = texts(&mut v, &mut host, 0);
    assert!(shown.iter().all(|t| t.0.starts_with("Second") == (t.1 < 288.0)), "{shown:?}");
    let line = v.paint(&mut host, 0).items.into_iter().find_map(|i| if let Item::Line { x1, .. } = i { Some(x1) } else { None });
    assert_eq!(line, Some(96.0 + 192.0 + 24.0));
    // Saved as it was.
    let section = v.sections[0].section.clone();
    assert!(section.rtl && section.note_columns == 0);
}

#[test]
fn footnotes_go_across_the_page_when_the_file_says_so() {
    let mut host = FixedMeasurer::default();
    let note = "note words ".repeat(120);
    let text = |n: usize| format!("{}{}{}", lines("Line", 60), noted_para("Noted", "footnote", 1), lines("After", n));
    let two = r#"<w:cols w:num="2" w:space="720"/>"#;
    for n in [1, 3] {
        let mut v = open_noted(&(text(80) + &sect_with(two, &notes_across(n))), "footnote", &[&note]);
        check_pages(&mut v, &mut host, &format!("{n} columns of notes"));
        // The note is referenced in the second column, and both end above it.
        let places = note_places(&v.pages[0]);
        let width = (624.0 - 48.0 * f64::from(n - 1)) / f64::from(n);
        assert_eq!(places.len(), n as usize, "{places:?}");
        assert!(places.iter().all(|p| (p.width - width).abs() < 0.1) && places[0].x == 96.0, "{places:?}");
        let top = places.iter().map(|p| p.y + p.slice.top).fold(f64::INFINITY, f64::min);
        assert!(places.iter().all(|p| (p.y + p.slice.top - top).abs() < 0.01), "level: {places:?}");
        let ends: Vec<f64> = v.pages[0].parts().map(|p| p.body_y + p.content_bottom - p.top).collect();
        assert!(ends.len() == 2 && ends.iter().all(|e| *e <= top && *e > top - 45.0), "{ends:?} above {top}");
    }
}

#[test]
fn a_note_that_goes_on_in_another_column_has_its_width() {
    let mut host = FixedMeasurer::default();
    let cols = r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#;
    let body = format!("{}{}{}{}", lines("Line", 45), noted_para("Noted", "footnote", 1), lines("After", 20), sect(cols));
    let mut v = open_noted(&body, "footnote", &[&"note words ".repeat(300)]);
    check_pages(&mut v, &mut host, "opened");
    let places = note_places(&v.pages[0]);
    assert_eq!(places.iter().map(|p| p.width).collect::<Vec<_>>(), [384.0, 192.0], "{places:?}");
    // The first part fills its column: laid out as narrow as the second, half of it was empty.
    let longest = |v: &mut WordView, host: &mut FixedMeasurer, x: f64| {
        texts(v, host, 0).into_iter().filter(|t| t.0.contains("note") && t.1 == x).map(|t| t.0.len()).max()
    };
    let (wide, narrow) = (longest(&mut v, &mut host, places[0].x), longest(&mut v, &mut host, places[1].x));
    assert!(wide > narrow.map(|n| n * 3 / 2), "{wide:?} letters across the first, {narrow:?} across the second");
}

#[test]
fn columns_end_level_above_a_note_from_the_page_before() {
    let mut host = FixedMeasurer::default();
    let cols = r#"<w:cols w:num="2" w:space="720"/>"#;
    // The note starts on the first page and goes on on the next, where the section ends.
    let mut goes_on = 0;
    for words in (100..1100).step_by(100) {
        let text = format!("{}{}{}", lines("Line", 45), noted_para("Noted", "footnote", 1), lines("More", 62));
        let body = format!("{text}{}{}{}", ends("Last", &sect(cols)), para("Under"), sect(ONE));
        let mut v = open_noted(&body, "footnote", &[&"note words ".repeat(words)]);
        check_pages(&mut v, &mut host, &format!("{words} words"));
        let page = v.pages.iter().rfind(|p| p.section == 0).unwrap();
        let columns: Vec<PagePart> = page.parts().filter(|p| p.section == 0 && p.content_bottom > p.top).collect();
        if page.footnotes.first().is_some_and(|n| n.top > 0.0) && columns.len() == 2 {
            let heights = columns.iter().map(|p| p.content_bottom - p.top).collect::<Vec<_>>();
            // (Unless the note leaves its column no more room.)
            let note: f64 = page.footnotes.iter().filter(|n| n.x == 96.0).map(|n| n.bottom - n.top).sum();
            let full = heights[0] + note > 864.0 - 48.0;
            assert!(full || (heights[0] - heights[1]).abs() < 32.0, "{words} words: {heights:?} {:?}", page.footnotes);
            goes_on += usize::from(!full);
        }
    }
    assert!(goes_on > 0, "no page had both");
}

#[test]
fn columns_end_level_on_a_page_that_ends_with_endnotes() {
    let mut host = FixedMeasurer::default();
    let lines: String = (0..21).map(|i| para(&format!("Line {i}"))).collect();
    let noted = |id: &str| format!(r#"<w:r><w:endnoteReference w:id="{id}"/></w:r></w:p>"#);
    // Notes in the columns and after them, which all come under the text at the end.
    let columns =
        lines.replacen("</w:p>", &noted("1"), 1).replace("Line 20</w:t></w:r></w:p>", &format!("Line 20</w:t></w:r>{}", noted("2")));
    let two = sect(r#"<w:type w:val="continuous"/><w:cols w:num="2" w:space="720"/>"#);
    let last = para("After").replace("</w:p>", &noted("3")) + &sect(r#"<w:type w:val="continuous"/>"#);
    let body = columns + &ends("End", &two) + &last;
    let mut v = open_noted(&body, "endnote", &["one ".repeat(60).as_str(), "two", "three"]);
    check_pages(&mut v, &mut host, "endnotes");
    assert_eq!(v.pages.len(), 1);
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    let tall = |p: &PagePart| p.content_bottom - p.top;
    assert_eq!(parts.len(), 3);
    assert!((tall(&parts[0]) - tall(&parts[1])).abs() < 20.0, "{} and {}", tall(&parts[0]), tall(&parts[1]));
    let end = parts[2].body_y + tall(&parts[2]);
    let places = note_places(&v.pages[0]);
    assert!(places.len() == 3 && places.iter().all(|n| n.y + n.slice.top >= end - 0.01), "{places:?} under {end}");
}

/// What's wrong with where the text of a page is, if anything is: off the paper, or over other text.
fn hidden(v: &mut WordView, host: &mut FixedMeasurer) -> Option<String> {
    for page in 0..v.page_count() {
        let paper = v.pages[page].width;
        // (Turned text is in a box of its own. A space at the end hangs past it.)
        let mut at: Vec<(f64, f64, f64, String)> = Vec::new();
        for i in v.paint(host, page).items {
            match i {
                Item::Text { x, y, w, text, .. } if !text.trim().is_empty() => at.push((x, x + w - 8.0, y, text)),
                Item::Group { x, w, h, rot, .. } if rot != 0.0 && (x + w / 2.0 - h / 2.0 < -0.5 || x + w / 2.0 + h / 2.0 > paper + 0.5) => {
                    return Some(format!("turned text is off page {page}"));
                }
                _ => {}
            }
        }
        if let Some(t) = at.iter().find(|t| t.0 < -0.5 || t.1 > paper + 0.5) {
            return Some(format!("{:?} is off page {page}: {:.1}..{:.1}", t.3, t.0, t.1));
        }
        for (k, a) in at.iter().enumerate() {
            let over = |b: &&(f64, f64, f64, String)| (a.2 - b.2).abs() < 11.0 && a.0 < b.1 - 0.5 && b.0 < a.1 - 0.5;
            if let Some(b) = at[k + 1..].iter().find(over) {
                return Some(format!("{:?} covers {:?} on page {page} at {:.1},{:.1}", a.3, b.3, a.0, a.2));
            }
        }
    }
    None
}

/// A character for a cell to be found by. (A narrow cell breaks words up.)
fn mark(id: u32) -> char {
    char::from_u32(0x4E00 + id).unwrap()
}

/// A table of any width, with cells that go on over columns and tables and turned text in some of them.
fn random_table(next: &mut dyn FnMut(u32) -> u32, id: &mut u32, notes: &mut Vec<String>, deep: bool) -> String {
    let cols = 1 + next(if deep { 2 } else { 4 });
    let total = [1500, 3000, 5000, 5760, 8000, 11000][next(6) as usize] / if deep { 4 } else { 1 };
    let grid: String = (0..cols).map(|_| format!(r#"<w:gridCol w:w="{}"/>"#, total / cols)).collect();
    let width = if next(4) == 0 { r#"w:w="5000" w:type="pct""#.to_string() } else { format!(r#"w:w="{total}" w:type="dxa""#) };
    let mut rows = String::new();
    if !deep && next(2) == 0 {
        let head = format!("<w:tc>{}</w:tc>", para("a heading")).repeat(cols as usize);
        rows += &format!("<w:tr><w:trPr><w:tblHeader/></w:trPr>{head}</w:tr>");
    }
    for _ in 0..1 + next(if deep { 3 } else { 14 }) {
        rows += "<w:tr>";
        let turned = !deep && next(12) == 0;
        for _ in 0..cols {
            *id += 1;
            let words = if turned { next(4) } else { next(8) * next(8) };
            let mut text = para(&format!("{} {}", mark(*id), "word ".repeat(words as usize)));
            if !deep && !turned && next(20) == 0 {
                notes.push("note ".repeat(1 + next(30) as usize));
                text += &noted_para("N", "footnote", notes.len());
            }
            let inner = if !deep && !turned && next(10) == 0 { random_table(next, id, notes, true) + &para("") } else { String::new() };
            let turn = if turned { r#"<w:tcPr><w:textDirection w:val="btLr"/></w:tcPr>"# } else { "" };
            rows += &format!("<w:tc>{turn}{text}{inner}</w:tc>");
        }
        rows += "</w:tr>";
    }
    format!("<w:tbl><w:tblPr><w:tblW {width}/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>")
}

/// Whether two drawings are the same, but for numbers less than 0.05 apart.
fn alike(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value::{Array, Number, Object};
    match (a, b) {
        (Number(a), Number(b)) => a == b || (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 0.05,
        (Array(a), Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b)),
        (Object(a), Object(b)) => a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| alike(a, b))),
        _ => a == b,
    }
}

#[test]
fn random_tables_in_columns_of_different_widths_hide_no_text() {
    // (The last ones are rare: a row that's high in the column before, with room for the heading above it here,
    // and turned cells whose height rounds another way after an edit.)
    let all = (1..=300u64).map(|s| (s, false)).chain([(32421, true), (4585, true), (7711, true), (13508, true)]);
    super::layout_tests::on_seeds(all.collect(), |seed, more| {
        let mut next = super::layout_tests::random(seed * 2 + u64::from(more));
        let (mut body, mut id, mut notes) = (String::new(), 0, Vec::new());
        for _ in 0..3 + next(6) {
            body += &match next(5) {
                0 => {
                    id += 1;
                    para(&format!("{} {}", mark(id), "word ".repeat(next(200) as usize)))
                }
                1 => format!(
                    "<w:sdt><w:sdtContent>{}{}</w:sdtContent></w:sdt>",
                    random_table(&mut next, &mut id, &mut notes, false),
                    para("in it")
                ),
                _ => random_table(&mut next, &mut id, &mut notes, false) + &para(""),
            };
        }
        let widths: [&[u32]; 5] = [&[5760, 2880], &[2880, 5760], &[4000, 2600, 1960], &[2000, 3500, 3000], &[7000, 1640]];
        let cols: String = widths[next(5) as usize].iter().map(|w| format!(r#"<w:col w:w="{w}" w:space="400"/>"#)).collect();
        let body = body
            + &para("End")
            + &sect(&format!(r#"<w:cols w:num="{}" w:equalWidth="0">{cols}</w:cols>"#, cols.matches("<w:col ").count()));
        let mut host = FixedMeasurer::default();
        let mut v = open_noted(&body, "footnote", &notes.iter().map(String::as_str).collect::<Vec<_>>());
        v.layout(&mut host);
        for step in 0..5 {
            let label = format!("seed {seed}, {more}, step {step}");
            assert_eq!(hidden(&mut v, &mut host), None, "{label}");
            let text = super::layout_tests::all_text(&mut v, &mut host).concat();
            let times = (1..=id).map(|i| (i, text.matches(mark(i)).count())).find(|t| t.1 != 1);
            assert_eq!(times, None, "{label}: cell and how often it shows");
            assert_eq!(text.matches('w').count(), body.matches("word ").count(), "{label}: words");
            let block = next(v.body_block_count() as u32);
            let path = match &v.blocks(StoryId::Body)[block as usize] {
                Block::Table(t) => Path(vec![block, next(t.rows.len() as u32), 0, 0]),
                Block::Raw { .. } => continue,
                _ => Path::top(block),
            };
            v.set_selection(Selection::caret(Pos::new(path, 0)));
            v.insert_text(&"more ".repeat(1 + next(30) as usize));
            v.layout(&mut host);
            let items =
                |v: &mut WordView, host: &mut FixedMeasurer| (0..v.page_count()).map(|p| v.paint(host, p).items).collect::<Vec<_>>();
            let typed = items(&mut v, &mut host);
            v.layout_full(&mut host);
            let opened = items(&mut v, &mut host);
            // (A height halfway between two hundredths can round either way.)
            let same = typed == opened || alike(&serde_json::to_value(&typed).unwrap(), &serde_json::to_value(&opened).unwrap());
            assert!(same, "{label}: an edit lays out differently from opening");
        }
    });
}

#[test]
fn a_content_control_is_as_wide_as_each_column_it_goes_on_in() {
    let inside = [para(&"control ".repeat(200)), para(&"more ".repeat(500)), para("last")].concat();
    let cols = r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#;
    let body = para("Before") + &format!("<w:sdt><w:sdtContent>{inside}</w:sdtContent></w:sdt>") + &para("After") + &sect(cols);
    let mut host = FixedMeasurer::default();
    let mut v = open_noted(&body, "footnote", &[]);
    check_pages(&mut v, &mut host, "control");
    let BlockBox::Preview { y, flow, .. } = &v.sections[0].flow.blocks[1] else { panic!() };
    // How far the lines go across in each column of the first page.
    let far = |part: PagePart| {
        let paras = flow.blocks.iter().filter_map(|b| if let BlockBox::Para(p) = b { Some(p) } else { None });
        let lines = paras.flat_map(|p| p.layout.lines.iter().map(move |l| (y + p.y + l.top, l)));
        let here = lines.filter(|(top, _)| *top >= part.top - 0.01 && *top < part.bottom - 0.01);
        here.flat_map(|(_, l)| &l.frags).map(|f| f.x + f.width).fold(0.0, f64::max)
    };
    let across: Vec<f64> = v.pages[0].parts().map(far).collect();
    assert!((330.0..400.0).contains(&across[0]) && (140.0..205.0).contains(&across[1]), "{across:?}");
}

#[test]
fn a_row_of_one_line_is_not_cut_to_level_columns() {
    let cell = r#"<w:tcPr><w:tcMar><w:top w:w="300" w:type="dxa"/><w:bottom w:w="300" w:type="dxa"/></w:tcMar></w:tcPr>"#;
    let row = format!("<w:tr><w:tc>{cell}<w:p><w:r><w:t>only</w:t></w:r></w:p></w:tc></w:tr>");
    let table = format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{row}</w:tbl>"#);
    let body = table + &ends("End", &sect(TWO)) + &para("After") + &sect(ONE);
    let mut host = FixedMeasurer::default();
    let mut v = open_noted(&body, "footnote", &[]);
    check_pages(&mut v, &mut host, "row");
    let BlockBox::Table(t) = &v.sections[0].flow.blocks[0] else { panic!() };
    assert!(t.cuts.is_empty(), "{:?}", t.cuts);
}

/// A table with a heading row and 70 more, `width` wide, in columns of `cols` (twentieths of a point).
fn long_table(width: &str, cols: &[u32]) -> String {
    let row = |t: String| format!(r#"<w:tr>{t}<w:tc><w:p/></w:tc></w:tr>"#);
    let cell = |t: String| format!("<w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>");
    let head = row("<w:trPr><w:tblHeader/></w:trPr>".to_string() + &cell("a heading".into()));
    let rows: String = (0..90).map(|i| row(cell(format!("row {i}")))).collect();
    let half = width.split('"').nth(1).and_then(|w| w.parse::<u32>().ok()).unwrap() / 2;
    let grid = format!(r#"<w:tblGrid><w:gridCol w:w="{half}"/><w:gridCol w:w="{half}"/></w:tblGrid>"#);
    let of: String = cols.iter().map(|w| format!(r#"<w:col w:w="{w}" w:space="400"/>"#)).collect();
    let cols = format!(r#"<w:cols w:num="{}" w:equalWidth="0">{of}</w:cols>"#, cols.len());
    format!("<w:tbl><w:tblPr><w:tblW {width}/></w:tblPr>{grid}{head}{rows}</w:tbl>") + &para(&"after it ".repeat(40)) + &sect(&cols)
}

#[test]
fn a_table_keeps_its_width_in_a_narrower_column_while_that_hides_nothing() {
    let (own, share) = (|w: u32| format!(r#"w:w="{w}" w:type="dxa""#), r#"w:w="5000" w:type="pct""#.to_string());
    // The table's width, the columns' and how wide the table is in the first three it's in.
    let cases: [(String, &[u32], [f64; 3]); 7] = [
        // It would go off the paper.
        (own(5760), &[5760, 2880], [384.0, 192.0, 384.0]),
        (share.clone(), &[5760, 2880], [384.0, 192.0, 384.0]),
        // It sticks out into the margin.
        (own(4000), &[5760, 2880], [4000.0 / 15.0; 3]),
        // It would cover the next column, and then there's room again.
        (own(3400), &[3400, 1960, 3200], [3400.0 / 15.0, 1960.0 / 15.0, 3400.0 / 15.0]),
        // It fits a wider one.
        (share.clone(), &[2880, 5760], [192.0; 3]),
        // It's too wide where it starts already: in columns it's made to fit, and in one it isn't.
        (own(9000), &[4000, 4000], [4000.0 / 15.0; 3]),
        (own(20000), &[9360], [20000.0 / 15.0; 3]),
    ];
    for (width, cols, wide) in cases {
        let mut host = FixedMeasurer::default();
        let mut v = open_noted(&long_table(&width, cols), "footnote", &[]);
        check_pages(&mut v, &mut host, &width);
        let parts: Vec<PagePart> = v.pages.iter().flat_map(|p| p.parts()).collect();
        let BlockBox::Table(t) = &v.sections[0].flow.blocks[0] else { panic!() };
        // (Its cells, and those of the heading row above.)
        let row = |t: &office_engine::flow::TableBox, y: f64| {
            let mut to = 0.0f64;
            t.for_each_cell_in_y_range(y + 2.0, y + 3.0, |c| to = to.max(c.across(y + 2.0).0 + c.across(y + 2.0).1));
            to
        };
        for (k, part) in parts.iter().take(3).enumerate().filter(|(_, p)| p.top < t.y + t.height) {
            let y = part.top - t.y;
            let head = t.head_at(y).map_or_else(|| row(t, 0.0), |t| row(t, 0.0));
            for got in [row(t, y), head] {
                assert!((got - wide[k]).abs() < 0.5, "{width} in {cols:?}, column {k}: {got} for {}", wide[k]);
            }
        }
        let after = &v.sections[0].flow.blocks[1];
        // What comes after it is as wide as its own column.
        let y = after.top_y() + 1.0;
        let on = parts.iter().find(|p| p.top <= y && y < p.bottom).unwrap().column;
        assert!((after.across().unwrap() - f64::from(cols[on as usize]) / 15.0).abs() < 0.01, "{width} in {cols:?}");
        assert!(cols.len() == 1 || hidden(&mut v, &mut host).is_none(), "{width} in {cols:?}");
    }
}

/// Random sections of one, two, three and uneven columns with breaks, notes, tables and headings,
/// opened and edited: [`check_pages`] after each step. Then mostly of two or three columns of
/// different widths, with drop caps, content controls and paragraphs longer than a column too.
#[test]
fn random_documents_with_columns_keep_their_pages_right() {
    // (The last ones are rare: levelling a page that starts partway through a paragraph, a drop cap with no
    // room beside it in its column, blocks that were tried in a column of another width, and notes across a
    // page whose next column has no room for a section that starts on it.)
    let all = (1..=250u64).chain([16281]).map(|s| (s, false)).chain((1..=250).chain([6077, 9032, 12259]).map(|s| (s, true)));
    super::layout_tests::on_seeds(all.collect(), |seed, uneven| {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut random = move |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let kind = if random(3) == 0 { "endnote" } else { "footnote" };
        let (mut body, mut notes, mut blocks) = (String::new(), Vec::new(), 0);
        let sections = 1 + random(4);
        for section in 0..sections {
            for i in 0..random(60) {
                blocks += 1;
                body += &match random(if uneven { 18 } else { 14 }) {
                    0 => COLUMN_BREAK.to_string(),
                    1 => r#"<w:p><w:r><w:t>P</w:t><w:br w:type="page"/><w:t>Q</w:t></w:r></w:p>"#.to_string(),
                    2 | 3 => {
                        let most = if random(4) == 0 { 300 } else { 20 };
                        notes.push("note words ".repeat(1 + random(most) as usize));
                        noted_para("N", kind, notes.len())
                    }
                    4 => {
                        let row = r#"<w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr>"#;
                        let head = r#"<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>a head</w:t><w:br/><w:t>of two lines</w:t></w:r></w:p></w:tc></w:tr>"#;
                        let rows = if uneven { head } else { "" }.to_string() + &row.repeat(1 + random(8) as usize);
                        format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#)
                    }
                    5 => r#"<w:p><w:pPr><w:keepNext/><w:keepLines/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>"#.to_string(),
                    14 => CAP.to_string(),
                    15 => format!(
                        "<w:sdt><w:sdtContent>{}{}</w:sdtContent></w:sdt>",
                        para(&"control ".repeat(random(40) as usize)),
                        para("more")
                    ),
                    16 => {
                        let text = "keep ".repeat(random(60) as usize);
                        format!(r#"<w:p><w:pPr><w:keepLines/><w:spacing w:before="300"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
                    }
                    17 => para(&"long ".repeat(random(900) as usize)),
                    _ => para(&format!("{section}.{i} {}", "word ".repeat(random(70) as usize))),
                };
            }
            blocks += 1;
            let start = if section > 0 && random(4) > 0 { ONE } else { "" };
            let widths: &[[u32; 3]] = &[[2000, 3500, 3000], [4000, 2600, 1960], [4000, 1960, 2600], [5760, 2880, 0], [2880, 5760, 0]];
            let cols = match random(4) {
                _ if uneven && random(8) > 0 => {
                    let of = widths[random(5) as usize].iter().filter(|&&w| w > 0);
                    let cols: String = of.clone().map(|w| format!(r#"<w:col w:w="{w}" w:space="400"/>"#)).collect();
                    format!(r#"<w:cols w:num="{}" w:equalWidth="0">{cols}</w:cols>"#, of.count())
                }
                0 => String::new(),
                1 => r#"<w:cols w:num="2" w:space="720"/>"#.to_string(),
                2 => r#"<w:cols w:num="3" w:space="360"/>"#.to_string(),
                _ => r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#.to_string(),
            };
            // Some go from right to left, and some have their footnotes across the page.
            let rtl = if (seed + section) % 5 == 0 { "<w:bidi/>" } else { "" };
            let across = match (seed / 3 + section) % 7 {
                n @ 0..3 => format!(
                    r#"<w15:footnoteColumns xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" w15:val="{}"/>"#,
                    n + 1
                ),
                _ => String::new(),
            };
            let properties = sect(&format!("{start}{cols}")).replace("</w:sectPr>", &format!("{rtl}{across}</w:sectPr>"));
            body += &if section + 1 < sections { ends("End", &properties) } else { format!("{}{properties}", para("End")) };
        }
        let mut host = FixedMeasurer::default();
        let mut v = open_noted(&body, kind, &notes.iter().map(String::as_str).collect::<Vec<_>>());
        for step in 0..8 {
            check_pages(&mut v, &mut host, &format!("seed {seed}, {uneven}, step {step}"));
            if random(5) == 0 {
                v.undo();
                continue;
            }
            let block = random(blocks) as u32;
            if !matches!(v.blocks(StoryId::Body).get(block as usize), Some(Block::Paragraph(_))) {
                continue;
            }
            match random(3) {
                0 => type_at(&mut v, block, "wraps on and on "),
                1 => type_at(&mut v, block, &"wraps on ".repeat(40)),
                _ => {
                    type_at(&mut v, block, "x");
                    v.enter();
                }
            }
        }
    });
}

#[test]
fn a_floating_picture_is_drawn_once_and_placed_from_its_own_column() {
    let mut host = FixedMeasurer::default();
    let picture = |align: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" behindDoc="0"><wp:positionH relativeFrom="column"><wp:align>{align}</wp:align></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="190500" cy="95250"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="rPic"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#
        )
    };
    // Under four lines, one at the bottom of the first column and one in the second.
    let above = format!("{}{}", lines("Above", 3), ends("Last above", &sect("")));
    let columns = format!("{}{}{COLUMN_BREAK}{}{}", lines("Left", 8), picture("left"), picture("right"), sect(TWO));
    let bytes = super::tests::noted_doc("", "footnote", &[]);
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (start, end) = (xml.find("<w:body>").unwrap(), xml.find("</w:body>").unwrap());
    pkg.put("word/media/dot.png", vec![0; 8], "image/png");
    let id = pkg.relate("word/document.xml", "image", "word/media/dot.png").unwrap();
    let xml = format!("{}<w:body>{above}{columns}{}", &xml[..start], &xml[end..]).replace("rPic", &id);
    pkg.replace("word/document.xml", xml.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    let parts: Vec<PagePart> = v.pages[0].parts().collect();
    let items = v.paint(&mut host, 0).items;
    let drawn: Vec<f64> = items.iter().filter_map(|it| if let Item::Image { x, .. } = it { Some(*x) } else { None }).collect();
    // The second at the right edge of a column 288 px wide.
    assert_eq!(drawn, [parts[1].body_x, parts[2].body_x + 288.0 - 20.0]);
}

#[test]
fn blocks_in_a_long_section_are_as_wide_as_their_column() {
    let heading = r#"<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>"#;
    let row =
        |i: usize| format!(r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#, para(&"cell ".repeat(i)));
    let table = |i: usize| {
        let rows: String = (i..i + 9).map(row).collect();
        format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#)
    };
    let control = format!("<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>", para("in a control that wraps in one of the columns"));
    let cols = r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#;
    // What each document has among its paragraphs, how often, and how long the paragraphs are.
    for (name, every, long) in
        [("short", 0, 4), ("long", 0, 40), ("headings", 9, 9), ("tables", 60, 9), ("caps", 6, 9), ("notes", 7, 9), ("controls", 5, 9)]
    {
        let mut notes = Vec::new();
        let body: String = (0..600)
            .map(|i| {
                let text = "words that wrap ".repeat(1 + i * 7 % long);
                match name {
                    _ if every == 0 || i % every > 0 => para(&text),
                    "headings" => heading.to_string(),
                    "tables" => table(i % 7),
                    "caps" => CAP.to_string(),
                    "controls" => control.clone(),
                    _ => {
                        notes.push("note words ".repeat(1 + i % 90));
                        noted_para(&text, "footnote", notes.len())
                    }
                }
            })
            .collect();
        let notes: Vec<&str> = notes.iter().map(String::as_str).collect();
        let mut host = FixedMeasurer::default();
        let mut v = open_noted(&(body + &sect(cols)), "footnote", &notes);
        for (step, block) in [None, Some(1u32), Some(298), Some(596)].into_iter().enumerate() {
            if let Some(block) = block {
                type_at(&mut v, block, &"typing that wraps ".repeat(step * 9));
            }
            check_pages(&mut v, &mut host, &format!("{name}, step {step}"));
            let (mut narrow, blocks) = (0, &v.sections[0].flow.blocks);
            for b in blocks {
                let on = v.pages.iter().flat_map(Page::parts).filter(|q| b.top_y() < q.bottom - 0.01 && b.bottom_y() > q.top + 0.01);
                let column = on.map(|q| if q.column == 0 { 384.0 } else { 192.0 }).fold(f64::INFINITY, f64::min);
                narrow += usize::from(b.across().is_some_and(|w| w < column));
            }
            // (One that would go on into the narrow column otherwise can end just above it.)
            assert!(narrow <= v.pages.len() / 10, "{name}, step {step}: {narrow} of {} blocks are too narrow", blocks.len());
        }
        assert!(v.pages.len() > 8, "{name}: {}", v.pages.len());
    }
}
