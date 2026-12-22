//! Layout as Word does it, from markup: wide and floating tables, drop caps, turned text in
//! cells, page borders, line numbers, and footnotes on pages that are short of room.

use office_core::model::{Block, Body, Document, Paragraph};
use office_core::{Compiler, Kind};
use office_engine::display::Item;
use office_engine::flow::BlockBox;
use office_engine::measure::FixedMeasurer;

use super::*;
use crate::Words;

/// A Word file whose body is `body` (Word markup), ending with `sect` as its last section's
/// properties when given.
fn markup(body: &str, sect: Option<&str>) -> Vec<u8> {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: vec![Block::Paragraph(Paragraph::text(""))] };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<w:body>").unwrap() + "<w:body>".len(), xml.find("</w:body>").unwrap());
    let old = &xml[from..to];
    let sect = sect.map(str::to_string).unwrap_or_else(|| old[old.find("<w:sectPr").unwrap()..].to_string());
    pkg.replace("word/document.xml", format!("{}{body}{sect}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

fn saved_document(v: &mut WordView) -> String {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
}

fn para(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// A table of one row, its cells `widths` twips wide, with `tbl_pr` in its properties.
fn table(tbl_pr: &str, widths: &[u32], cell: &str) -> String {
    let grid: String = widths.iter().map(|w| format!(r#"<w:gridCol w:w="{w}"/>"#)).collect();
    let cells: String = widths.iter().map(|w| format!(r#"<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/></w:tcPr>{cell}</w:tc>"#)).collect();
    format!(r#"<w:tbl><w:tblPr>{tbl_pr}</w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl>"#)
}

/// Letter paper with one-inch margins: 624 px of text across.
const LETTER: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

fn laid_out(bytes: &[u8]) -> (WordView, FixedMeasurer) {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(bytes).unwrap();
    v.layout(&mut host);
    (v, host)
}

fn body_table(v: &WordView, block: usize) -> &office_engine::flow::TableBox {
    match &v.sections[0].flow.blocks[block] {
        BlockBox::Table(t) => t,
        other => panic!("not a table: {other:?}"),
    }
}

#[test]
fn a_table_wider_than_the_text_sticks_out_as_in_word() {
    // 7200 + 3600 twips = 720 px, against 624 px of text.
    let nested = table("", &[6000, 6000], &para("inside"));
    let body = [
        table(r#"<w:tblW w:w="10800" w:type="dxa"/><w:tblInd w:w="-300" w:type="dxa"/>"#, &[7200, 3600], &para("wide")),
        para("between"),
        table(r#"<w:tblW w:w="2500" w:type="pct"/>"#, &[9000], &para("half")),
        para("between"),
        table("", &[4000], &nested),
        para("after"),
    ]
    .concat();
    let (v, _) = laid_out(&markup(&body, Some(LETTER)));
    let wide = body_table(&v, 0);
    assert!((wide.width - 720.0).abs() < 0.5, "keeps its columns: {}", wide.width);
    assert!((wide.x + 20.0).abs() < 0.5, "and its indent into the margin: {}", wide.x);
    let half = body_table(&v, 2);
    assert!((half.width - 312.0).abs() < 0.5, "a share of the text's width is that share: {}", half.width);
    let outer = body_table(&v, 4);
    let BlockBox::Table(inner) = &outer.cells[0].content.blocks[0] else { panic!() };
    assert!(inner.width <= outer.cells[0].width, "a table in a cell still fits it: {} in {}", inner.width, outer.cells[0].width);
}

/// [`markup`] with footnotes (bodies by id).
fn with_notes(body: &str, notes: &[(&str, &str)], sect: &str) -> Vec<u8> {
    let bytes = super::tests::noted_doc(body, "footnote", notes);
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (from, to) = (xml.rfind("<w:sectPr").unwrap(), xml.rfind("</w:sectPr>").unwrap() + "</w:sectPr>".len());
    pkg.replace("word/document.xml", format!("{}{sect}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

fn noted_para(text: &str, id: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r></w:p>"#
    )
}

/// Every piece of text drawn on every page, in order.
fn all_text(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<String> {
    fn walk(items: &[Item], out: &mut Vec<String>) {
        for i in items {
            match i {
                Item::Text { text, .. } => out.push(text.clone()),
                Item::Group { items, .. } => walk(items, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for p in 0..v.page_count() {
        walk(&v.paint(host, p).items, &mut out);
    }
    out
}

/// A table row `twips` high exactly, with `cell` in its one cell, repeated on each page as a
/// header row with `header`.
fn row(twips: u32, header: bool, cell: &str) -> String {
    let header = if header { "<w:tblHeader/>" } else { "" };
    format!(
        r#"<w:tr><w:trPr>{header}<w:trHeight w:val="{twips}" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr>{cell}</w:tc></w:tr>"#
    )
}

#[test]
fn a_repeated_header_leaves_room_for_the_first_rows_footnote() {
    // 864 px of body: the header (400 px) and the row with the note (440 px) fit, but not with
    // the note's first line under them.
    let rows = [row(6000, true, &para("Header")), row(750, false, &para("Short")), row(6600, false, &noted_para("Noted", "1"))].concat();
    let body = format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid>{rows}</w:tbl>{}"#, para("After"));
    let note = format!("{} END", "word ".repeat(30));
    let (mut v, mut host) = laid_out(&with_notes(&body, &[("1", &note)], LETTER));
    assert!(v.page_count() >= 2);
    for (i, p) in v.pages.clone().iter().enumerate() {
        let notes_end = super::note_places(p).iter().map(|n| n.y + n.slice.bottom).fold(0.0, f64::max);
        assert!(notes_end <= p.notes_bottom + 0.5, "page {i}: footnotes end at {notes_end}, below the body's bottom {}", p.notes_bottom);
    }
    let text = all_text(&mut v, &mut host).concat();
    assert!(text.contains("END"), "{text}");
    // The page with the note's row shows its reference and the note's first line.
    let page = v.pages.iter().position(|p| !p.footnotes.is_empty()).unwrap();
    assert_eq!(v.pages[page].footnotes[0].top, 0.0);
}

#[test]
fn page_borders_are_drawn_on_the_pages_the_section_says() {
    let borders = |attrs: &str| {
        let side = |s: &str| format!(r#"<w:{s} w:val="single" w:sz="8" w:space="24" w:color="C00000"/>"#);
        format!(r#"<w:pgBorders {attrs}>{}</w:pgBorders>"#, ["top", "left", "bottom", "right"].map(side).concat())
    };
    let red = |v: &mut WordView, host: &mut FixedMeasurer, page: usize| -> Vec<(f64, f64, f64, f64)> {
        v.paint(host, page)
            .items
            .into_iter()
            .filter_map(|i| match i {
                Item::Line { x1, y1, x2, y2, color, .. } if color == "#c00000" => Some((x1, y1, x2, y2)),
                _ => None,
            })
            .collect()
    };
    let body: String = (0..80).map(|i| para(&format!("Paragraph {i}"))).collect();
    // From the page's edge: 24 pt is 32 px, and the line is 1 pt wide.
    let sect = LETTER.replace("</w:sectPr>", &format!("{}</w:sectPr>", borders(r#"w:offsetFrom="page""#)));
    let (mut v, mut host) = laid_out(&markup(&body, Some(&sect)));
    assert!(v.page_count() >= 2);
    let lines = red(&mut v, &mut host, 1);
    assert_eq!(lines.len(), 4, "{lines:?}");
    let top = lines[0];
    assert!((top.1 - 32.67).abs() < 0.1 && (top.0 - 32.0).abs() < 0.1 && (top.2 - (816.0 - 32.0)).abs() < 0.1, "{top:?}");
    // From the text, on the first page only.
    let sect = LETTER.replace("</w:sectPr>", &format!("{}</w:sectPr>", borders(r#"w:display="firstPage""#)));
    let (mut v, mut host) = laid_out(&markup(&body, Some(&sect)));
    let lines = red(&mut v, &mut host, 0);
    assert!((lines[0].1 - (96.0 - 32.67)).abs() < 0.1, "{lines:?}");
    assert!(red(&mut v, &mut host, 1).is_empty());
}

#[test]
fn line_numbers_are_drawn_beside_the_lines_word_counts() {
    // Every second line, starting again on each page, a quarter inch left of the text.
    let body: String = (0..70)
        .map(|i| {
            if i == 1 {
                r#"<w:p><w:pPr><w:suppressLineNumbers/></w:pPr><w:r><w:t>Not counted</w:t></w:r></w:p>"#.to_string()
            } else {
                para(&format!("Line {i}"))
            }
        })
        .collect::<String>()
        + &table("", &[4000], &para("In a table"));
    let numbered = |attrs: &str| LETTER.replace("</w:sectPr>", &format!(r#"<w:lnNumType {attrs}/></w:sectPr>"#));
    let numbers = |v: &mut WordView, host: &mut FixedMeasurer, page: usize| -> Vec<(String, f64, f64)> {
        let items = v.paint(host, page).items;
        items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, x, y, w, .. } if text.parse::<u32>().is_ok() && x + w < 96.0 => Some((text.clone(), x + w, *y)),
                _ => None,
            })
            .collect()
    };
    let (mut v, mut host) = laid_out(&markup(&body, Some(&numbered(r#"w:countBy="2""#))));
    assert!(v.page_count() >= 2);
    let first = numbers(&mut v, &mut host, 0);
    assert_eq!(first.iter().take(3).map(|n| n.0.as_str()).collect::<Vec<_>>(), ["2", "4", "6"], "{first:?}");
    assert!(first.iter().all(|n| (n.1 - 72.0).abs() < 0.02), "ends a quarter inch left of the text: {first:?}");
    // "Line 0" is 1 and "Line 2" is 2: the paragraph between isn't counted.
    let page = v.paint(&mut host, 0).items;
    let y_of = |t: &str| {
        page.iter().find_map(|i| match i {
            Item::Text { text, y, .. } if text == t => Some(*y),
            _ => None,
        })
    };
    assert_eq!(Some(first[0].2), y_of("Line 2"));
    let second = numbers(&mut v, &mut host, 1);
    assert_eq!(second[0].0, "2", "starts again on the next page: {second:?}");

    // Going on through the document, from 10.
    let (mut v, mut host) = laid_out(&markup(&body, Some(&numbered(r#"w:countBy="1" w:start="9" w:restart="continuous""#))));
    let first = numbers(&mut v, &mut host, 0);
    let second = numbers(&mut v, &mut host, 1);
    assert_eq!(first[0].0, "10");
    let last: u32 = first.last().unwrap().0.parse().unwrap();
    assert_eq!(second[0].0, (last + 1).to_string());
    let all: Vec<String> = (0..v.page_count()).flat_map(|p| numbers(&mut v, &mut host, p)).map(|n| n.0).collect();
    assert_eq!(
        all,
        (10..79).map(|n| n.to_string()).collect::<Vec<_>>(),
        "every body paragraph's line but the one that turns numbering off, none in the table"
    );
}

/// The x and baseline of each piece of text drawn on the first page that starts with `prefix`.
fn texts_at(v: &mut WordView, host: &mut FixedMeasurer, prefix: &str) -> Vec<(String, f64, f64)> {
    v.paint(host, 0)
        .items
        .into_iter()
        .filter_map(|i| match i {
            Item::Text { text, x, y, .. } if text.starts_with(prefix) => Some((text, x, y)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_drop_cap_sits_beside_the_first_lines_of_its_paragraph() {
    use office_engine::pos::{Path, Pos, Selection};
    let cap = r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/><w:spacing w:after="0" w:line="900" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="96"/></w:rPr><w:t>D</w:t></w:r></w:p>"#;
    let words = "rop cap text that runs on for a good many lines so that some of them are below the letter ".repeat(8);
    let body = format!("{}{cap}{}{}", para("Before"), para(&words), para("After"));
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let left = v.pages[0].body_x;
    let d = texts_at(&mut v, &mut host, "D")[0].clone();
    let lines = texts_at(&mut v, &mut host, "");
    let text_lines: Vec<&(String, f64, f64)> =
        lines.iter().filter(|(t, _, _)| t.contains("cap") || t.contains("lines") || t.contains("letter")).collect();
    assert!((d.1 - left).abs() < 0.01, "the letter starts the column: {d:?}");
    assert!(text_lines.len() > 4, "{text_lines:?}");
    let indent = text_lines[0].1 - left;
    assert!(indent > 20.0, "the first line goes beside the letter: {text_lines:?}");
    assert!(
        text_lines[..3].iter().all(|l| (l.1 - left - indent).abs() < 0.01) && (text_lines[3].1 - left).abs() < 0.01,
        "three lines beside it: {text_lines:?}"
    );
    let before = texts_at(&mut v, &mut host, "Before")[0].2;
    assert!(
        d.2 > text_lines[0].2 && d.2 < text_lines[3].2 && before < text_lines[0].2,
        "the letter drops down beside them: {d:?} {text_lines:?}"
    );

    // A click on the letter goes into it; one beside it, into the paragraph.
    let page_y = |flow_y: f64, v: &WordView| v.pages[0].body_y + flow_y - v.pages[0].top;
    let BlockBox::Para(cap_box) = &v.sections[0].flow.blocks[1] else { panic!() };
    let cap_mid = page_y(cap_box.y + 10.0, &v);
    assert_eq!(v.hit(&mut host, 0, left + 2.0, cap_mid).map(|p| p.path), Some(Path::top(1)));
    assert_eq!(v.hit(&mut host, 0, left + indent + 60.0, cap_mid).map(|p| p.path), Some(Path::top(2)));

    // Typing in the drop cap makes room for the wider letters.
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 1)));
    v.insert_text("WW");
    v.layout(&mut host);
    let wider = texts_at(&mut v, &mut host, "").into_iter().find(|(t, _, _)| t.contains("cap")).map(|l| l.1 - left).unwrap();
    assert!(wider > indent + 10.0, "{wider} after typing, {indent} before");
    let saved = saved_document(&mut v);
    assert!(saved.contains(r#"w:dropCap="drop""#) && saved.contains(">DWW<"), "{saved}");
}

/// A one-row table: a cell `twips` wide with turned text (`dir`) and one beside it with `beside`.
fn turned_table(dir: &str, twips: u32, tr_pr: &str, text: &str, beside: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="{twips}"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:trPr>{tr_pr}</w:trPr><w:tc><w:tcPr><w:tcW w:w="{twips}" w:type="dxa"/><w:textDirection w:val="{dir}"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{beside}</w:tc></w:tr></w:tbl>"#,
        para(text)
    )
}

#[test]
fn turned_text_in_a_cell_is_drawn_clicked_and_typed_in_where_it_shows() {
    use office_engine::pos::{Path, Pos, Selection};
    for (dir, rot) in [("btLr", -90.0), ("tbRl", 90.0)] {
        let body = turned_table(dir, 1500, "", "Vertical words", &para("Beside")) + &para("After");
        let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
        let cell = body_table(&v, 0).cells[0].clone();
        assert!(cell.height > 40.0 && cell.height < 120.0, "tall enough for its longest word, not for one line: {}", cell.height);
        let groups: Vec<f64> =
            v.paint(&mut host, 0).items.iter().filter_map(|i| if let Item::Group { rot, .. } = i { Some(*rot) } else { None }).collect();
        assert_eq!(groups, [rot], "{dir}");
        // The caret lies across, inside the cell, and a click on it comes back to it.
        let at = Path(vec![0, 0, 0, 0]);
        let (left, top) = (v.pages[0].body_x, v.pages[0].body_y);
        let mut along = Vec::new();
        for offset in [0, 3, 8, 10, 14] {
            v.set_selection(Selection::caret(Pos::new(at.clone(), offset)));
            let o = v.overlay(&mut host);
            let (page, x, y, h) = o.caret.unwrap();
            assert!(o.caret_w > 5.0 && h == 0.0, "{o:?}");
            assert!(x >= left && x + o.caret_w <= left + cell.width && y >= top && y <= top + cell.height, "{dir} {offset}: {o:?}");
            assert_eq!(v.hit(&mut host, page, x + o.caret_w / 2.0, y), Some(Pos::new(at.clone(), offset)), "{dir} {offset}");
            along.push(y);
        }
        assert_eq!(along[1] > along[0], dir == "tbRl", "reads down or up: {along:?}");
        // The arrow that points along the text goes on by a letter.
        v.set_selection(Selection::caret(Pos::new(at.clone(), 3)));
        v.move_caret(&mut host, if dir == "tbRl" { Move::Down } else { Move::Up }, false);
        assert_eq!(v.sel.focus, Pos::new(at.clone(), 4));
        v.move_caret(&mut host, if dir == "tbRl" { Move::Left } else { Move::Right }, false);
        assert!(v.sel.focus.offset > 8, "and the one across to the next line: {:?}", v.sel.focus);
        // Typing keeps the layout a full one would give, and the direction is still in the file.
        for text in ["Extraordinarily ", "x"] {
            v.insert_text(text);
            v.layout(&mut host);
            let typed = body_table(&v, 0).cells[0].height;
            v.layout_full(&mut host);
            assert_eq!(typed, body_table(&v, 0).cells[0].height);
            assert!(typed > cell.height, "a longer word needs more room");
        }
        let saved = saved_document(&mut v);
        assert!(saved.contains(&format!(r#"<w:textDirection w:val="{dir}"/>"#)) && saved.contains("Extraordinarily"), "{saved}");
    }
}

#[test]
fn a_row_with_turned_text_follows_the_other_cells_and_its_set_height() {
    let long = "words that would make a very long line ".repeat(3);
    let six: String = (0..6).map(|i| para(&format!("Line {i}"))).collect();
    let height = |tr: &str, twips: u32, text: &str, beside: &str| {
        let (v, _) = laid_out(&markup(&(turned_table("btLr", twips, tr, text, beside) + &para("After")), Some(LETTER)));
        body_table(&v, 0).rows[0].height
    };
    let plain = height("", 1500, "a", &six);
    assert_eq!(height("", 4000, &long, &six), plain, "it wraps when it fits across the cell");
    assert!(height("", 700, &long, &six) > plain, "and the row grows when it doesn't");
    let exact = r#"<w:trHeight w:val="600" w:hRule="exact"/>"#;
    assert!((height(exact, 1500, &long, &para("a")) - 40.0).abs() < 0.01, "an exact height stays");
}
