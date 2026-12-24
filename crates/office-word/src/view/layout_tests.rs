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
pub(super) fn markup(body: &str, sect: Option<&str>) -> Vec<u8> {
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

pub(super) fn saved_document(v: &mut WordView) -> String {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
}

pub(super) fn para(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// A table of one row, its cells `widths` twips wide, with `tbl_pr` in its properties.
pub(super) fn table(tbl_pr: &str, widths: &[u32], cell: &str) -> String {
    let grid: String = widths.iter().map(|w| format!(r#"<w:gridCol w:w="{w}"/>"#)).collect();
    let cells: String = widths.iter().map(|w| format!(r#"<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/></w:tcPr>{cell}</w:tc>"#)).collect();
    format!(r#"<w:tbl><w:tblPr>{tbl_pr}</w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl>"#)
}

/// A paragraph's start, without space around it.
const TIGHT: &str = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr>"#;

/// Letter paper with one-inch margins: 624 px of text across.
pub(super) const LETTER: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

pub(super) fn laid_out(bytes: &[u8]) -> (WordView, FixedMeasurer) {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(bytes).unwrap();
    v.layout(&mut host);
    (v, host)
}

pub(super) fn body_table(v: &WordView, block: usize) -> &office_engine::flow::TableBox {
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
pub(super) fn with_notes(body: &str, notes: &[(&str, &str)], sect: &str) -> Vec<u8> {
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
pub(super) fn all_text(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<String> {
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

/// The text drawn past the top or bottom edge of its page, on screen, in print and in a PDF.
pub(super) fn off_paper(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<String> {
    let mut out = Vec::new();
    for p in 0..v.page_count() {
        let height = v.pages[p].height;
        // (`y` is a line's baseline. A turned cell is a group turned about its middle.)
        let past = |from: f64, to: f64| from < -0.6 || to > height + 0.6;
        for i in &v.paint(host, p).items {
            match i {
                Item::Text { text, y, .. } if !text.trim().is_empty() && past(*y, *y) => out.push(format!("{text:?} on page {p}")),
                Item::Group { y, w, h, rot, .. } => {
                    let half = if rot.abs() == 90.0 { w / 2.0 } else { h / 2.0 };
                    if past(y + h / 2.0 - half, y + h / 2.0 + half) {
                        out.push(format!(
                            "a turned cell on page {p}, from {:.1} to {:.1} of {height}",
                            y + h / 2.0 - half,
                            y + h / 2.0 + half
                        ));
                    }
                }
                _ => {}
            }
        }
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
fn a_footnote_at_the_end_of_a_nearly_full_row_starts_on_its_page() {
    // 864 px of body, and a row of 52 or 53 lines of 15.8 px, with a note from the last of them.
    for lines in [51, 52, 53] {
        let cell: String = (1..lines).map(|i| para(&format!("Line{i}")).replace("<w:p>", TIGHT)).collect();
        let last = noted_para("Noted", "1").replace("<w:p>", TIGHT);
        let body = format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr>{cell}{last}</w:tc></w:tr></w:tbl>{}"#,
            para("After")
        );
        let note = format!("{} END", "word ".repeat(300));
        let (mut v, mut host) = laid_out(&with_notes(&body, &[("1", &note)], LETTER));
        let pages = |v: &mut WordView, host: &mut _, word: &str| body_lines(v, host, word).iter().map(|l| l.0).collect::<Vec<_>>();
        let on = pages(&mut v, &mut host, "Noted");
        assert_eq!(v.pages.iter().position(|p| !p.footnotes.is_empty()), Some(on[0]), "{lines}: the note starts with its reference");
        assert_eq!((on.len(), pages(&mut v, &mut host, "END").len()), (1, 1), "{lines}");
        // Every line of the row shows once, above the notes on its page.
        assert_eq!(pages(&mut v, &mut host, "Line").len(), lines - 1, "{lines}");
        for p in &v.pages.clone() {
            let part = p.last_part();
            let notes = super::note_places(p).iter().map(|n| n.y + n.slice.top).fold(p.notes_bottom, f64::min);
            assert!(part.body_y + part.content_bottom - part.top <= notes + 0.5, "{lines}");
        }
    }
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

/// The paths drawn around the first page, each with its color and how far it goes: left, top, right, bottom.
fn art_around(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<(String, [f64; 4])> {
    let far = |d: &str| {
        let n: Vec<f64> = d.split(|c: char| c.is_alphabetic() || c == ' ').filter_map(|n| n.parse().ok()).collect();
        let (x, y): (Vec<f64>, Vec<f64>) = n.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).unzip();
        let (least, most) =
            (|v: &[f64]| v.iter().copied().fold(f64::MAX, f64::min), |v: &[f64]| v.iter().copied().fold(f64::MIN, f64::max));
        [least(&x), least(&y), most(&x), most(&y)]
    };
    let paths = v.paint(host, 0).items.into_iter();
    let path = |i| if let Item::Path { d, fill, stroke, .. } = i { Some((fill.or(stroke)?, far(&d))) } else { None };
    paths.filter_map(path).collect()
}

fn bordered(sides: &str) -> Vec<u8> {
    markup(
        &para("Body"),
        Some(&LETTER.replace("</w:sectPr>", &format!(r#"<w:pgBorders w:offsetFrom="page">{sides}</w:pgBorders></w:sectPr>"#))),
    )
}

#[test]
fn a_page_border_of_art_is_its_pictures_all_around() {
    let sides = |name: &str, color: &str| {
        let side = |s: &str| format!(r#"<w:{s} w:val="{name}" w:sz="18" w:space="24" w:color="{color}"/>"#);
        ["top", "left", "bottom", "right"].map(side).concat()
    };
    let (mut v, mut host) = laid_out(&bordered(&sides("basicBlackSquares", "336699")));
    assert!(on_demand::needed(&v.doc));
    let art = art_around(&mut v, &mut host);
    assert_eq!(art.len(), 1, "one path for all of them");
    // 24 px wide (its size is in points), 32 px in from the paper's edges, with 6 of 32 parts free around it.
    assert_eq!(art[0], ("#336699".to_string(), [36.5, 36.5, 779.5, 1019.5]));
    // Until its code is here, there's nothing, not lines as thick as the pictures.
    on_demand::set_here(false);
    assert!(art_around(&mut v, &mut host).is_empty() && on_demand::wanted());
    assert!(!v.paint(&mut host, 0).items.iter().any(|i| matches!(i, Item::Line { .. })));
    on_demand::set_here(true);
    // Beside lines, and by itself.
    let mixed = r#"<w:top w:val="hearts" w:sz="12" w:space="10"/><w:left w:val="single" w:sz="8" w:space="10" w:color="C00000"/>"#;
    let (mut v, mut host) = laid_out(&bordered(mixed));
    let art = art_around(&mut v, &mut host);
    assert!(art.len() == 1 && art[0].1[3] < 30.0, "{art:?}");
    assert_eq!(v.paint(&mut host, 0).items.iter().filter(|i| matches!(i, Item::Line { .. })).count(), 1);
    // Lines and names that aren't Word's stay lines, no thicker than those.
    for name in ["thinThickSmallGap", "dotDash", "doubleWave", "nothingLikeIt"] {
        let (mut v, mut host) = laid_out(&bordered(&sides(name, "336699")));
        assert!(art_around(&mut v, &mut host).is_empty(), "{name}");
        let thick = |i: Item| if let Item::Line { w, .. } = i { Some(w) } else { None };
        let lines: Vec<f64> = v.paint(&mut host, 0).items.into_iter().filter_map(thick).collect();
        assert!(lines.len() == 4 && lines.iter().all(|w| *w <= 9.0), "{name} {lines:?}");
    }
}

/// A PNG's start, which says how big it is.
fn png(w: u32, h: u32) -> Vec<u8> {
    [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &w.to_be_bytes(), &h.to_be_bytes(), &[8, 6, 0, 0, 0]].concat()
}

#[test]
fn a_page_border_can_be_the_documents_own_pictures() {
    // A side twice as wide as high, a corner of its own, and one whose picture isn't there.
    let sides = [
        r#"<w:top w:val="custom" w:sz="15" w:space="0" r:id="rIdSide" r:topRight="rIdCorner"/>"#,
        r#"<w:left w:val="custom" w:sz="15" w:space="0" r:id="rIdSide"/>"#,
        r#"<w:bottom w:val="custom" w:sz="15" w:space="0" r:id="rIdGone"/>"#,
        r#"<w:right w:val="basicBlackDots" w:sz="15" w:space="0" r:id="rIdGone"/>"#,
    ];
    let mut pkg = office_core::opc::Package::read(&bordered(&sides.concat())).unwrap();
    let main = "word/document.xml";
    let mut rels = pkg.rels(main).unwrap();
    let mut text = String::from_utf8(pkg.part(main).unwrap().to_vec()).unwrap();
    for (name, w, h) in [("Side", 200, 100), ("Corner", 50, 50)] {
        let id = rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/image", format!("media/{name}.png"), false);
        text = text.replace(&format!("rId{name}"), &id);
        pkg.put(&format!("word/media/{name}.png"), png(w, h), "image/png");
    }
    pkg.put_rels(main, &rels);
    let text = text.replacen("<w:document ", &format!(r#"<w:document xmlns:r="{}" "#, ns::R), usize::from(!text.contains("xmlns:r=")));
    pkg.replace(main, text.into_bytes()).unwrap();
    let (mut v, mut host) = laid_out(&pkg.to_bytes().unwrap());
    assert!(on_demand::needed(&v.doc));
    let pictures: Vec<(String, [f64; 4])> = v
        .paint(&mut host, 0)
        .items
        .into_iter()
        .filter_map(|i| if let Item::Image { media, x, y, w, h, .. } = i { Some((media, [x, y, x + w, y + h])) } else { None })
        .collect();
    let of = |name: &str| pictures.iter().filter(|p| p.0.ends_with(&format!("{name}.png"))).map(|p| p.1).collect::<Vec<_>>();
    // 15 points are 20 px. The top's is 40 px long there and the left's 10, and both fill the top left corner.
    assert_eq!(of("Corner"), [[796.0, 0.0, 816.0, 20.0]]);
    let sides = of("Side");
    assert!(sides.contains(&[0.0, 0.0, 20.0, 20.0]), "{sides:?}");
    let (top, left): (Vec<[f64; 4]>, Vec<[f64; 4]>) = sides.iter().filter(|p| **p != [0.0, 0.0, 20.0, 20.0]).partition(|p| p[1] == 0.0);
    assert!(top.len() == 19 && top.iter().all(|p| (p[2] - p[0] - 40.0).abs() < 0.01 && p[3] == 20.0 && p[2] <= 796.0), "{top:?}");
    assert!(left.len() == 101 && left.iter().all(|p| p[2] == 20.0 && (p[3] - p[1] - 10.0).abs() < 0.01), "{left:?}");
    // The right has the border it names instead, and the bottom nothing.
    let art = art_around(&mut v, &mut host);
    assert!(art.len() == 1 && art[0].1[0] > 796.0, "{art:?}");
    assert!(!v.paint(&mut host, 0).items.iter().any(|i| matches!(i, Item::Line { .. })));
}

#[test]
fn every_page_border_word_names_has_its_picture() {
    let names: Vec<_> = border_art::names().collect();
    assert_eq!(names.len(), 165);
    for name in names {
        let art = border_art::Art { name: name.to_string(), size: 20.0, color: "#000000".into(), own: Default::default() };
        let items = border_art::paint(&[0; 4].map(|_| Some(art.clone())), (0.0, 0.0, 400.0, 300.0)).unwrap();
        assert!(!items.is_empty(), "{name}");
        for i in items {
            let Item::Path { d, fill, stroke, sw, .. } = i else { panic!("{name}") };
            let n: Vec<f64> = d.split(|c: char| c.is_alphabetic() || c == ' ').filter_map(|n| n.parse().ok()).collect();
            assert!(n.len() >= 4 && n.len().is_multiple_of(2), "{name}: {d}");
            // (Curves are drawn inside their handles.)
            assert!(n.as_chunks::<2>().0.iter().all(|p| p[0] > -6.0 && p[0] < 406.0 && p[1] > -6.0 && p[1] < 306.0), "{name}: {d}");
            let color = fill.as_ref().or(stroke.as_ref()).unwrap();
            assert!(color.len() == 7 && color[1..].chars().all(|c| c.is_ascii_hexdigit()), "{name}: {color}");
            assert_eq!(stroke.is_some(), sw > 0.0, "{name}");
        }
    }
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
    // Too narrow for even one line: as long as that line, wherever its alignment puts it. (NIST
    // SP 800-53 has 70 of these, 25 px wide.)
    let aligned = |jc: &str| {
        let row = turned_table("btLr", 374, "", "withdrawn", &para("a")).replacen(
            "<w:p>",
            &format!(r#"<w:p><w:pPr><w:jc w:val="{jc}"/></w:pPr>"#),
            1,
        );
        let (v, _) = laid_out(&markup(&(row + &para("After")), Some(LETTER)));
        body_table(&v, 0).rows[0].height
    };
    let left = aligned("left");
    assert!(left > 40.0 && left < 80.0, "{left}");
    for jc in ["center", "right", "both"] {
        assert!((aligned(jc) - left).abs() < 1.0, "{jc}: {} not {left}", aligned(jc));
    }
    let exact = r#"<w:trHeight w:val="600" w:hRule="exact"/>"#;
    assert!((height(exact, 1500, &long, &para("a")) - 40.0).abs() < 0.01, "an exact height stays");
}

/// A table with text around it, `rows` rows of one cell `twips` wide, each holding `text`.
fn floating(tblp: &str, twips: u32, rows: usize, text: &str) -> String {
    let cells: String = (0..rows)
        .map(|_| format!(r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="{twips}" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#, para(text)))
        .collect();
    format!(r#"<w:tbl><w:tblPr><w:tblpPr {tblp}/></w:tblPr><w:tblGrid><w:gridCol w:w="{twips}"/></w:tblGrid>{cells}</w:tbl>"#)
}

/// The page, left, right and baseline of each line with `word` in it, from its text items.
pub(super) fn body_lines(v: &mut WordView, host: &mut FixedMeasurer, word: &str) -> Vec<(usize, f64, f64, f64)> {
    fn walk(items: &[Item], at: (f64, f64), f: &mut dyn FnMut(&str, f64, f64, f64)) {
        for i in items {
            match i {
                Item::Text { text, x, y, w, .. } => f(text, at.0 + x, at.0 + x + w, at.1 + y),
                Item::Group { items, x, y, rot, .. } if *rot == 0.0 => walk(items, (at.0 + x, at.1 + y), f),
                _ => {}
            }
        }
    }
    let mut out: Vec<(usize, f64, f64, f64)> = Vec::new();
    for p in 0..v.page_count() {
        walk(&v.paint(host, p).items, (0.0, 0.0), &mut |text, from, to, y| {
            if text.contains(word) {
                out.push((p, from, to, y));
            }
        });
    }
    out
}

const PROSE: &str = "prose that runs on and on beside the table and then under it ";

#[test]
fn text_goes_around_a_floating_table() {
    use office_engine::pos::{Path, Pos, Selection};
    // At the right, 30 px below the paragraph's top, 200 px wide, 12 px from the text.
    let tblp = r#"w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="margin" w:tblpXSpec="right" w:tblpY="450""#;
    let body = para("Before") + &floating(tblp, 3000, 4, "Inside") + &para(&PROSE.repeat(16)) + &para("After");
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let (left, right) = (v.pages[0].body_x, v.pages[0].body_x + 624.0);
    let t = body_table(&v, 1).clone();
    assert!((t.x - 424.0).abs() < 0.1, "{}", t.x);
    let BlockBox::Para(p) = &v.sections[0].flow.blocks[2] else { panic!() };
    assert!((t.y - p.y - 30.0).abs() < 0.1, "30 px below its paragraph: {} {}", t.y, p.y);
    let top = v.pages[0].body_y + t.y;
    let lines = body_lines(&mut v, &mut host, "prose");
    let beside: Vec<_> = lines.iter().filter(|l| l.3 > top + 12.0 && l.3 < top + t.height).collect();
    assert!(beside.len() >= 3 && beside.iter().all(|l| l.2 <= left + 412.1), "stop short of the table: {beside:?}");
    assert!(lines.iter().any(|l| l.3 < top && l.2 > left + 412.0), "the line above goes the whole way: {lines:?}");
    assert!(lines.iter().any(|l| l.3 > top + t.height + 16.0 && l.2 > left + 412.0) && lines.iter().all(|l| l.2 <= right + 9.0));
    // It's drawn once, takes no room of its own, and can be clicked and typed in.
    assert_eq!(body_lines(&mut v, &mut host, "Inside").len(), 4);
    let cell = Pos::new(Path(vec![1, 2, 0, 0]), 3);
    v.set_selection(Selection::caret(cell.clone()));
    let (page, x, y, h) = v.overlay(&mut host).caret.unwrap();
    assert!(x > left + 424.0 && y > top && y < top + t.height);
    assert_eq!(v.hit(&mut host, page, x, y + h / 2.0), Some(cell));
    assert_eq!(v.hit(&mut host, 0, left + 100.0, y + h / 2.0).map(|p| p.path), Some(Path::top(2)), "beside it is the paragraph");
    v.insert_text(&"more text that wraps in its cell ".repeat(4));
    v.layout(&mut host);
    assert!(body_table(&v, 1).height > t.height + 20.0);
    let saved = saved_document(&mut v);
    assert!(saved.contains(r#"w:tblpXSpec="right""#) && saved.contains("Insmore text"), "{saved}");
}

#[test]
fn a_table_placed_on_the_page_goes_there() {
    let filler: String = (0..70).map(|i| para(&format!("Filler {i}"))).collect();
    // Bottom right of its page's margins, and in the page's top margin.
    let low = r#"w:vertAnchor="margin" w:horzAnchor="margin" w:tblpXSpec="right" w:tblpYSpec="bottom""#;
    let high = r#"w:vertAnchor="page" w:horzAnchor="page" w:tblpX="300" w:tblpY="300""#;
    let body =
        filler.clone() + &floating(low, 3000, 3, "Low") + &para("Here") + &floating(high, 3000, 1, "High") + &para("There") + &filler;
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let at = |v: &mut WordView, host: &mut FixedMeasurer, t: &str| body_lines(v, host, t);
    let here = at(&mut v, &mut host, "Here")[0].0;
    assert!(here > 0);
    let lows = at(&mut v, &mut host, "Low");
    assert_eq!(lows.len(), 3);
    assert!(lows.iter().all(|l| l.0 == here && l.1 > 500.0 && l.3 > 850.0 && l.3 < 960.0), "{lows:?}");
    let highs = at(&mut v, &mut host, "High");
    assert_eq!(highs.len(), 1);
    assert!(highs[0].0 == here && highs[0].1 < 40.0 && highs[0].3 < 45.0, "{highs:?}");
    // A caret and a click there stay on that page.
    let cell = office_engine::pos::Pos::new(office_engine::pos::Path(vec![72, 0, 0, 0]), 2);
    v.set_selection(Selection::caret(cell.clone()));
    let (page, x, y, h) = v.overlay(&mut host).caret.unwrap();
    assert!(page == here && y < 45.0, "{page} {y}");
    assert_eq!(v.hit(&mut host, page, x, y + h / 2.0), Some(cell));
}

/// A table of lines, 208 px wide, placed on the page. Each row is 26.5 px high, the first `name`.
fn placed(name: &str, from: &str, y: i32, rows: usize) -> String {
    let row = |i: usize| {
        format!(r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#, para(&format!("{name}{i}.")))
    };
    let tblp = format!(r#"<w:tblpPr w:vertAnchor="{from}" w:horzAnchor="margin" w:tblpY="{y}"/>"#);
    let rows: String = (1..=rows).map(row).collect();
    format!(r#"<w:tbl><w:tblPr>{tblp}</w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#)
}

#[test]
fn a_table_placed_past_the_papers_edge_moves_up_onto_the_page() {
    // Where each table is, from the top of its page and in pages, and how many of its rows are drawn on paper.
    let tables = |body: &str, sect: &str| {
        let (mut v, mut host) = laid_out(&markup(body, Some(sect)));
        assert_eq!(off_paper(&mut v, &mut host), [""; 0]);
        let mut out = Vec::new();
        for b in &v.sections[0].flow.blocks {
            let BlockBox::Table(t) = b else { continue };
            let (page, part) = v.part_at(0, t.anchor.unwrap_or(t.y));
            out.push((t.floating().is_some(), page, part.body_y + t.y - part.top, t.height));
        }
        let text = all_text(&mut v, &mut host).concat();
        let rows = |name: &str| (1..=60).filter(|i| text.matches(&format!("{name}{i}.")).count() == 1).count();
        (out, rows("a"), rows("b"))
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.1, "{a} isn't {b}");
    let one = |from: &str, y: i32, rows: usize| {
        let (t, a, _) = tables(&(placed("a", from, y, rows) + &para("After")), LETTER);
        assert_eq!(a, rows, "{from} {y}");
        t[0]
    };
    // 600 px down, it would go past the paper's edge (1056): it goes on on the next page.
    let (floats, page, y, height) = one("page", 9000, 24);
    assert!(floats && page == 0 && 600.0 + height > 1056.0);
    near(y, 600.0);
    // It fits on the paper: it stays where the file says, even in the bottom margin.
    let (_, _, y, height) = one("page", 9000, 16);
    assert!(600.0 + height > 960.0 && 600.0 + height < 1056.0, "{height}");
    near(y, 600.0);
    let (_, _, y, _) = one("margin", 6000, 12);
    near(y, 496.0);
    // Past the paper's edge from the bottom margin on, it ends at the text's bottom.
    let (_, _, y, height) = one("page", 14500, 6);
    near(y + height, 960.0);
    // Above the paper's top: down to the top margin. In the top margin, it stays.
    near(one("page", -600, 5).2, 96.0);
    near(one("margin", -3000, 5).2, 96.0);
    near(one("page", 300, 5).2, 20.0);
    // Taller than the page, it goes on over several.
    assert!(one("page", 9000, 60).0);
    // Two on one page don't cover each other: the second goes on where there's room for it.
    for (a, b, rows) in [(10000, 11500, (16, 12)), (9000, 11000, (20, 12)), (9000, 11000, (24, 14))] {
        let body = placed("a", "page", a, rows.0) + &placed("b", "page", b, rows.1) + &para("After");
        let (t, a, b) = tables(&body, LETTER);
        assert_eq!((a, b), rows);
        assert!(t.iter().all(|t| t.0), "{t:?}");
        let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
        assert_eq!(misplaced(&mut v, &mut host, 0), None);
        let mut lines: Vec<(usize, f64)> = ["a", "b"].iter().flat_map(|w| body_lines(&mut v, &mut host, w)).map(|l| (l.0, l.3)).collect();
        lines.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(lines.windows(2).all(|w| w[0].0 < w[1].0 || w[1].1 - w[0].1 > 10.0), "{lines:?}");
    }
}

#[test]
fn a_table_floats_when_the_one_in_its_way_ends_up_on_another_page() {
    // Until the first takes its room, both are on one page.
    let wide = |t: String| t.replace("3000", "9360");
    for between in [14, 18, 24] {
        let body =
            wide(placed("a", "page", 9000, 24)) + &para("text").repeat(between) + &wide(placed("b", "page", 11000, 14)) + &para("After");
        let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
        assert_eq!(misplaced(&mut v, &mut host, 0), None, "{between}");
        assert!(v.sections[0].flow.floats.contains(&(between + 1)), "{between}: {:?}", v.sections[0].flow.floats);
    }
}

#[test]
fn a_table_that_moves_onto_the_page_is_clear_of_its_notes() {
    // Where it is, with this many words in the page's note, when it floats. (It's 636 px high, at the left.)
    let place = |kind: &str, words: usize, sect: &str| {
        let body = placed("a", "page", 9000, 24) + &noted_para("After", "1").replace("footnote", kind);
        let bytes = super::tests::noted_doc(&(body + sect), kind, &[("1", &"note words ".repeat(words))]);
        let (mut v, mut host) = laid_out(&bytes);
        assert_eq!(misplaced(&mut v, &mut host, 0), None, "{kind}, {words}");
        let (t, part) = (body_table(&v, 0), v.pages[0].part());
        let ((from, to), x) = (t.piece_in((part.top, part.bottom))?, part.body_x + t.x);
        let (top, height) = (part.body_y + from - part.top, to - from);
        for n in super::note_places(&v.pages[0]) {
            let beside = n.x + n.width <= x || n.x >= x + t.width;
            assert!(
                beside || n.y + n.slice.bottom <= top || n.y + n.slice.top - super::NOTE_SEPARATOR >= top + height - 0.01 || height < 0.01,
                "{kind}, {words}: {n:?} at {top}"
            );
        }
        Some((top + height).round())
    };
    // Its part on the page ends above the footnotes, however long.
    assert!(place("footnote", 60, LETTER).is_some_and(|bottom| bottom < 960.0));
    place("footnote", 900, LETTER);
}

#[test]
fn a_table_beside_a_row_leaves_it_whole_and_loses_nothing() {
    let row = |lines: usize| table("", &[4000], &para("in the row").repeat(lines));
    let float = |from: &str, y: u32, lines: usize| {
        table(&format!(r#"<w:tblpPr w:vertAnchor="{from}" w:horzAnchor="margin" w:tblpY="{y}"/>"#), &[4000], &para("floats").repeat(lines))
    };
    for (from, y, floats, lines) in [("text", 1500, 28, 6), ("text", 9000, 28, 3), ("page", 3000, 20, 16), ("margin", 9000, 20, 20)] {
        let (mut v, mut host) = laid_out(&markup(&(float(from, y, floats) + &row(lines) + &para("After")), Some(LETTER)));
        assert_eq!(misplaced(&mut v, &mut host, 0), None, "{from} {y}");
        let texts = all_text(&mut v, &mut host).concat();
        assert_eq!((texts.matches("floats").count(), texts.matches("in the row").count()), (floats, lines));
        assert_eq!(v.sections[0].flow.floats, [0], "{from} {y}");
    }
}

#[test]
fn a_table_after_a_page_break_starts_below_what_floated_before_it() {
    // A table floating far below the paragraph with the break, then on the next page another one and
    // a table in the text that doesn't fit under it.
    let rows = |n: usize| table("", &[4000], &para("in the text").repeat(n));
    let brk = r#"<w:p><w:r><w:t>Break</w:t><w:br w:type="page"/></w:r></w:p>"#;
    let float = |down: u32, lines: usize| {
        let tblp = format!(r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpY="{down}"/>"#);
        table(&tblp, &[4000], &para("floats").repeat(lines))
    };
    let body = format!("{}{brk}{}{}{}", float(8000, 2), float(3000, 12), rows(16), para("After"));
    let columns = LETTER.replace("</w:sectPr>", r#"<w:cols w:num="2" w:space="720"/></w:sectPr>"#);
    for sect in [LETTER, &columns] {
        let (mut v, mut host) = laid_out(&markup(&body, Some(sect)));
        assert_eq!(off_paper(&mut v, &mut host), [""; 0]);
        let parts: Vec<PagePart> = v.pages.iter().flat_map(Page::parts).collect();
        assert!(parts.iter().all(|p| p.bottom >= p.top - 0.01), "a column ends above its top: {parts:?}");
        let texts = all_text(&mut v, &mut host).concat();
        assert_eq!((texts.matches("floats").count(), texts.matches("in the text").count()), (14, 16));
    }
}

#[test]
fn a_floating_table_moves_to_the_next_page_with_its_paragraph() {
    let tblp = r#"w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="text" w:tblpX="0" w:tblpY="0""#;
    for before in 40..56 {
        let filler: String = (0..before).map(|i| para(&format!("Filler {i}"))).collect();
        let body = filler + &floating(tblp, 3000, 6, "Inside") + &para(&PROSE.repeat(8)) + &para("After");
        let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
        let inside = body_lines(&mut v, &mut host, "Inside");
        assert_eq!(inside.len(), 6, "{before}");
        let first = body_lines(&mut v, &mut host, "prose")[0];
        assert!(inside.iter().all(|l| l.0 == first.0 && l.3 < 960.0), "{before}: {inside:?} {first:?}");
        assert!(body_lines(&mut v, &mut host, "After")[0].3 > inside[5].3 || body_lines(&mut v, &mut host, "After")[0].0 > first.0);
    }
}

#[test]
fn a_floating_table_with_no_room_beside_it_goes_on_over_pages() {
    let tblp = r#"w:vertAnchor="text" w:horzAnchor="margin" w:tblpXSpec="center" w:tblpY="1""#;
    let body = floating(tblp, 9000, 90, "Inside") + &para("After");
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let inside = body_lines(&mut v, &mut host, "Inside");
    assert_eq!(inside.len(), 90);
    assert!(inside[89].0 > 0 && inside.iter().all(|l| l.3 < 962.0), "{inside:?}");
    // So does one that's taller than the page it's placed on.
    let narrow = r#"w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="1000""#;
    let (mut v, mut host) = laid_out(&markup(&(floating(narrow, 3000, 90, "Inside") + &para("After")), Some(LETTER)));
    assert!(body_lines(&mut v, &mut host, "Inside").iter().all(|l| l.3 < 962.0));
}

#[test]
fn a_floating_table_goes_on_over_pages_with_text_beside_it() {
    // At the right from halfway down, with a heading that repeats.
    let tblp = r#"w:vertAnchor="text" w:horzAnchor="margin" w:tblpXSpec="right" w:tblpY="1""#;
    let table = floating(tblp, 3000, 60, "Inside").replacen(&para("Inside"), &para("Heading"), 1);
    let table = table.replacen("<w:tr>", "<w:tr><w:trPr><w:tblHeader/></w:trPr>", 1);
    let body = para(&PROSE.repeat(30)) + &table + &para(&PROSE.repeat(16)).repeat(14);
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    assert_eq!(misplaced(&mut v, &mut host, 0), None);
    let inside = body_lines(&mut v, &mut host, "Inside");
    let headings: Vec<usize> = body_lines(&mut v, &mut host, "Heading").iter().map(|l| l.0).collect();
    assert_eq!((inside.len(), &headings[..]), (59, &[0, 1, 2][..]), "{inside:?}");
    for page in 0..3 {
        let rows: Vec<f64> = inside.iter().filter(|l| l.0 == page).map(|l| l.3).collect();
        let lines = body_lines(&mut v, &mut host, "prose");
        let beside = lines.iter().filter(|l| l.0 == page && l.3 > rows[0] && l.3 < rows[rows.len() - 1]).collect::<Vec<_>>();
        assert!(beside.len() + 2 >= rows.len() && beside.iter().all(|l| l.2 <= inside[0].1), "page {page}: {beside:?} by {rows:?}");
    }
}

#[test]
fn tables_float_in_headers_notes_and_cells() {
    let at = |x: &str| format!(r#"w:vertAnchor="text" w:horzAnchor="{x}" w:tblpX="2400" w:tblpY="1""#);
    let float = |x: &str| floating(&at(x), 1500, 2, "Inside");
    let text = |n: usize| para(&PROSE.repeat(n));
    let change = |bytes: &[u8], part: &str, from: &str, to: &str| {
        let mut pkg = office_core::opc::Package::read(bytes).unwrap();
        let was = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        assert!(was.contains(from), "{was}");
        pkg.replace(part, was.replacen(from, to, 1).into_bytes()).unwrap();
        pkg.to_bytes().unwrap()
    };
    let headed = LETTER.replace("<w:sectPr>", r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHead"/>"#);
    let header =
        change(&with_header(&markup("", Some(&headed)), &[]), "word/head.xml", "</w:hdr>", &(float("margin") + &text(6) + "</w:hdr>"));
    let noted = super::tests::noted_doc(&(noted_para("Body", "1") + LETTER), "footnote", &[("1", "NOTE")]);
    let note = change(
        &noted,
        "word/footnotes.xml",
        r#"<w:footnote w:id="1">"#,
        &(r#"<w:footnote w:id="1">"#.to_string() + &float("margin") + &text(6)),
    );
    let cell = markup(&(self::table("", &[9000], &(float("text") + &text(6))) + &para("After")), Some(LETTER));
    for (place, bytes) in [("header", header), ("note", note), ("cell", cell)] {
        let (mut v, mut host) = laid_out(&bytes);
        let (rows, lines) = (body_lines(&mut v, &mut host, "Inside"), body_lines(&mut v, &mut host, "prose"));
        assert_eq!(rows.len(), 2, "{place}: {rows:?}");
        // Text goes on past it, on both sides.
        let beside: Vec<_> = lines.iter().filter(|l| (l.3 - rows[0].3).abs() < 6.0).collect();
        assert!(
            beside.iter().any(|l| l.2 <= rows[0].1 + 0.1) && beside.iter().any(|l| l.1 > rows[0].1 + 60.0),
            "{place}: {rows:?} {beside:?}"
        );
        assert!(
            lines.iter().all(|l| l.2 <= rows[0].1 + 0.1 || l.1 > rows[0].1 + 60.0 || l.3 > rows[1].3 + 6.0 || l.3 < rows[0].3 - 9.0),
            "{place}: {lines:?}"
        );
    }
}

#[test]
fn a_footnote_in_or_beside_a_floating_table_stays_below_it() {
    let tblp = r#"w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="text" w:tblpX="0" w:tblpY="0""#;
    let note = "word ".repeat(120) + "END";
    for before in 30..50 {
        let filler: String = (0..before).map(|i| para(&format!("Filler {i}"))).collect();
        let table = floating(tblp, 3000, 5, "Inside");
        let noted = table.replacen(&para("Inside"), &noted_para("Inside", "1"), 1);
        for (table, beside) in [(noted, para("Beside")), (table, noted_para("Beside", "1"))] {
            let body = filler.clone() + &table + &beside + &para("After");
            let (mut v, mut host) = laid_out(&with_notes(&body, &[("1", &note)], LETTER));
            let inside = body_lines(&mut v, &mut host, "Inside");
            for (i, p) in v.pages.iter().enumerate().filter(|(_, p)| !p.footnotes.is_empty()) {
                let places = super::note_places(p);
                let y = places.iter().map(|n| n.y + n.slice.top).fold(f64::MAX, f64::min);
                let end = places.iter().map(|n| n.y + n.slice.bottom).fold(0.0, f64::max);
                assert!(end <= p.notes_bottom + 0.5, "{before}: off the page");
                assert!(inside.iter().all(|l| l.0 != i || l.3 < y), "{before}: over the table: {inside:?} {y}");
            }
            assert!(all_text(&mut v, &mut host).concat().contains("END"), "{before}");
        }
    }
}

#[test]
fn a_footnote_in_turned_or_cut_off_text_is_on_the_page_of_its_cell() {
    let float = r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="text" w:tblpX="0" w:tblpY="0"/>"#;
    let turned = |to: &str| format!(r#"<w:textDirection w:val="{to}"/>"#);
    let exact = r#"<w:trPr><w:trHeight w:val="500" w:hRule="exact"/></w:trPr>"#;
    let turns = [(float, "", "btLr", 1), (float, "", "tbRl", 1), ("", "", "btLr", 1), (float, exact, "", 12)];
    // (Turned text in a cell that goes on down the rows after it too, and under another such cell.)
    let merged = turns.into_iter().filter(|t| t.1.is_empty()).map(|t| (t, true));
    for ((tblp, height, turn, words), merged) in turns.into_iter().map(|t| (t, false)).chain(merged) {
        for before in 24..42 {
            let turn = if turn.is_empty() { String::new() } else { turned(turn) };
            let row = |i: usize| {
                let text = format!("inside{i} {}", "words of text ".repeat(words));
                let text = match i {
                    2 => noted_para(&text, "1"),
                    3.. if merged => para(""),
                    _ => para(&text),
                };
                let merge = match i {
                    2 if merged => r#"<w:vMerge w:val="restart"/>"#,
                    3.. if merged => "<w:vMerge/>",
                    _ => "",
                };
                let cell = |pr: &str, text: &str| format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/>{pr}</w:tcPr>{text}</w:tc>"#);
                format!("<w:tr>{height}{}{}</w:tr>", cell(&format!("{merge}{turn}"), &text), cell("", &para("Beside")))
            };
            let above = if merged {
                row(2).replace("inside2", "stretchesitsrows").replace(r#"<w:footnoteReference w:id="1"/>"#, "") + &row(3)
            } else {
                String::new()
            };
            let rows: String = (1..=5).map(row).collect();
            let table = format!(
                r#"<w:tbl><w:tblPr>{tblp}</w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{above}{rows}</w:tbl>"#
            );
            let filler: String = (0..before).map(|i| para(&format!("Filler {i}"))).collect();
            let (mut v, mut host) = laid_out(&with_notes(&(filler + &table + &para("After")), &[("1", "noted")], LETTER));
            let pages: Vec<_> = (0..v.page_count()).map(|p| format!("{:?}", v.paint(&mut host, p).items)).collect();
            let on = |s: &str| (0..pages.len()).filter(|&p| pages[p].contains(s)).collect::<Vec<_>>();
            assert_eq!((on("inside2").len(), on("noted")), (1, on("inside2")), "{tblp} {height} {turn} {merged} {before}");
        }
    }
}

/// Letter paper in two columns of 288 px, 48 px apart.
fn two_columns(more: &str) -> String {
    LETTER.replace("</w:sectPr>", &format!(r#"{more}<w:cols w:num="2" w:space="720"/></w:sectPr>"#))
}

#[test]
fn drop_caps_tables_and_line_numbers_keep_to_their_columns() {
    let cap = r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/><w:spacing w:after="0" w:line="900" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="96"/></w:rPr><w:t>D</w:t></w:r></w:p>"#;
    let tblp = r#"w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="page" w:tblpXSpec="right" w:tblpY="300""#;
    let wide = table(r#"<w:tblW w:w="9000" w:type="dxa"/>"#, &[6000, 3000], &para("Wide"));
    let one = cap.to_string() + &para(&PROSE.repeat(8)) + &floating(tblp, 1800, 3, "Inside") + &para(&PROSE.repeat(10)) + &wide;
    let body = one.repeat(4) + &para("End");
    let sect = two_columns(r#"<w:lnNumType w:countBy="1" w:restart="continuous"/>"#);
    let (mut v, mut host) = laid_out(&markup(&body, Some(&sect)));
    let columns = [(96.0, 384.0), (432.0, 720.0)];
    let column = |x: f64| if x < 408.0 { columns[0] } else { columns[1] };
    let mut used = [false; 2];
    // (The table is placed at the paper's right edge, whichever column it's in.)
    assert!(body_lines(&mut v, &mut host, "Inside").iter().all(|l| l.1 > 690.0 && l.2 < 816.0));
    for word in ["prose", "Wide", "D"] {
        let found = body_lines(&mut v, &mut host, word);
        assert!(!found.is_empty());
        for l in &found {
            let (a, b) = column(l.1);
            used[usize::from(a > 100.0)] = true;
            assert!(l.1 >= a - 0.1 && l.2 <= b + 8.0 && l.3 < 962.0, "{word}: {l:?} out of {a}..{b}");
        }
    }
    assert_eq!(used, [true; 2]);
    // Text beside a table stops short of it, in its own column.
    let prose = body_lines(&mut v, &mut host, "prose");
    for t in body_lines(&mut v, &mut host, "Inside") {
        let beside = prose.iter().filter(|l| l.0 == t.0 && column(l.1) == column(t.1) && (l.3 - t.3).abs() < 8.0);
        assert!(beside.into_iter().all(|l| l.2 <= t.1 - 10.0), "{t:?}");
    }
    // Numbers go on down the first column, then the second, each left of its own.
    let numbers: Vec<(u32, f64, f64)> = v
        .paint(&mut host, 0)
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Text { text, x, y, w, .. } => Some((text.parse().ok()?, x + w, *y)),
            _ => None,
        })
        .collect();
    assert_eq!(numbers.iter().map(|n| n.0).collect::<Vec<_>>(), (1..=numbers.len() as u32).collect::<Vec<_>>());
    assert!(numbers.windows(2).all(|w| w[0].1 < w[1].1 - 1.0 || w[0].2 < w[1].2 - 8.0), "the drop cap isn't counted: {numbers:?}");
    let second = numbers.iter().position(|n| n.1 > 200.0).expect("the second column has numbers");
    assert!(numbers[..second].iter().all(|n| (n.1 - 83.52).abs() < 0.1) && numbers[second..].iter().all(|n| (n.1 - 419.52).abs() < 0.1));
}

/// `bytes` with a header on its last section's pages (`rIdHead` in the markup), showing these fields.
pub(super) fn with_header(bytes: &[u8], fields: &[&str]) -> Vec<u8> {
    let mut pkg = office_core::opc::Package::read(bytes).unwrap();
    let main = "word/document.xml";
    let mut rels = pkg.rels(main).unwrap();
    let id = rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", "head.xml", false);
    pkg.put_rels(main, &rels);
    let text = String::from_utf8(pkg.part(main).unwrap().to_vec()).unwrap().replace("rIdHead", &id);
    let text = text.replacen("<w:document ", &format!(r#"<w:document xmlns:r="{}" "#, ns::R), usize::from(!text.contains("xmlns:r=")));
    pkg.replace(main, text.into_bytes()).unwrap();
    let field = |f: &&str| format!(r#"<w:p><w:fldSimple w:instr="{f}"><w:r><w:t>saved</w:t></w:r></w:fldSimple></w:p>"#);
    let header = format!(r#"<w:hdr xmlns:w="{}">{}</w:hdr>"#, ns::W, fields.iter().map(field).collect::<String>());
    pkg.put("word/head.xml", header.into_bytes(), "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml");
    let styles = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let own = r#"<w:style w:type="paragraph" w:styleId="Head"><w:name w:val="Head"/></w:style></w:styles>"#;
    pkg.replace("word/styles.xml", styles.replacen("</w:styles>", own, 1).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

/// Headings of any length named in the header of the pages they're on, in sections that start anywhere, on odd
/// or on even pages: every page has the room its own header takes, and no more.
#[test]
fn random_headers_have_the_room_their_headings_take() {
    use office_engine::pos::{Path, Pos};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let (pages, exact) = (AtomicUsize::new(0), AtomicUsize::new(0));
    on_seeds((1..=150).map(|s| (s, false)).chain((1..=150).map(|s| (s, true))).collect(), |seed, columns| {
        let mut next = random(seed);
        let head = |n: u32| {
            let text = "long heading words ".repeat(n as usize);
            format!(r#"<w:p><w:pPr><w:pStyle w:val="Head"/></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
        };
        let mut body = String::new();
        let sections = 1 + next(4);
        for si in 0..sections {
            for _ in 0..next(9) {
                body += &if next(3) == 0 { head(1 + next(30)) } else { para(&"text ".repeat(1 + next(400) as usize)) };
            }
            let ty = ["", "oddPage", "evenPage", "continuous"][next(4) as usize];
            let ty = if ty.is_empty() { String::new() } else { format!(r#"<w:type w:val="{ty}"/>"#) };
            let cols = if columns && next(2) == 0 { r#"<w:cols w:num="2" w:space="720"/>"# } else { "" };
            let start = if next(4) == 0 { format!(r#"<w:pgNumType w:start="{}"/>"#, 1 + next(5)) } else { String::new() };
            let sect = format!(
                r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHead"/>{ty}<w:pgSz w:w="12240" w:h="9000"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1000" w:left="1440" w:header="500" w:footer="500"/>{start}{cols}</w:sectPr>"#
            );
            body += &if si + 1 < sections { format!("<w:p><w:pPr>{sect}</w:pPr></w:p>") } else { sect };
        }
        let fields = [&["STYLEREF Head"][..], &["STYLEREF Head", r"STYLEREF Head \l"]][next(2) as usize];
        let (mut v, mut host) = laid_out(&with_header(&markup(&body, None), fields));
        let check = |v: &mut WordView, host: &mut FixedMeasurer, label: &str| {
            let mut before: Option<Page> = None;
            for (i, p) in v.pages.clone().into_iter().enumerate() {
                let shown = before.as_ref().map(|b| b.shown);
                assert!(!p.blank || p.header.is_none() && p.content_bottom <= p.top, "{label}: page {i}");
                let starts = v.sections[p.section].section.start.clone();
                if before.as_ref().is_some_and(|b| b.section != p.section) && !p.blank && matches!(&*starts, "oddPage" | "evenPage") {
                    assert_eq!(p.shown % 2, u32::from(starts == "oddPage"), "{label}: page {i}");
                    assert_ne!(shown.unwrap() % 2, p.shown % 2, "{label}: page {i}");
                }
                if let Some(header) = p.header {
                    let height = v.story_flow(host, header, i).unwrap().height;
                    let (top, low) = (p.body_y, (emu_px(office_core::units::Emu::from_twips(500)) + height).max(66.66));
                    assert!(top >= low - 0.1, "{label}: page {i}'s text at {top} is under its header, down to {low}");
                    pages.fetch_add(1, Relaxed);
                    exact.fetch_add(usize::from(top <= low + 0.1), Relaxed);
                }
                before = Some(p);
            }
        };
        check(&mut v, &mut host, &format!("seed {seed}, {columns}"));
        for step in 0..5 {
            let block = next(v.body_block_count() as u32);
            v.set_selection(Selection::caret(Pos::new(Path::top(block), 0)));
            match next(5) {
                0 => drop(v.undo()),
                1 => v.enter(),
                2 => v.insert_text(&"more words in it ".repeat(1 + next(30) as usize)),
                3 => v.backspace(false),
                _ => v.insert_text("x"),
            }
            v.layout(&mut host);
            let typed: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
            v.layout_full(&mut host);
            let opened: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
            assert!(typed == opened, "seed {seed}, {columns}, step {step}: an edit lays out differently from opening");
            check(&mut v, &mut host, &format!("seed {seed}, {columns}, step {step}"));
        }
    });
    // (A heading that goes to the next page for want of the room it needs leaves it behind.)
    let (pages, exact) = (pages.into_inner(), exact.into_inner());
    assert!(exact * 20 > pages * 19, "{exact} of {pages} pages have just the room their header takes");
}

#[test]
fn headers_find_headings_and_count_pages_in_columns() {
    let head = |t: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Head"/></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#);
    let lines = |n: usize| -> String { (0..n).map(|i| para(&format!("Line {i}"))).collect() };
    let page = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let column = r#"<w:p><w:r><w:br w:type="column"/></w:r></w:p>"#;
    let tblp = r#"w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="9000""#;
    let table = floating(tblp, 2000, 1, "x").replace(&para("x"), &head("Tabled"));
    let turned = turned_table("btLr", 1500, "", "x", &para("Beside")).replace(&para("x"), &head("Turned"));
    let more = r#"<w:headerReference w:type="default" r:id="rIdHead"/>"#;
    let sect = two_columns(r#"<w:pgNumType w:start="5"/>"#).replace("<w:sectPr>", &format!("<w:sectPr>{more}"));
    // Its columns share the page with a section that goes on under them.
    let under = LETTER.replace("<w:sectPr>", r#"<w:sectPr><w:type w:val="continuous"/>"#);
    let body = [
        lines(3) + column + &head("Second column") + page,
        lines(3) + page,
        table + &lines(2) + column + &turned + &lines(1) + page,
        head("Above") + &format!(r#"<w:p><w:pPr>{sect}</w:pPr></w:p>"#) + &head("Under"),
    ]
    .concat();
    let fields = ["STYLEREF Head", r"STYLEREF Head \l", "PAGE", "SECTIONPAGES"];
    let (mut v, mut host) = laid_out(&with_header(&markup(&body, Some(&under)), &fields));
    let mut header = |page: usize| -> Vec<String> {
        let items = v.paint(&mut host, page).items;
        let group = items.into_iter().find_map(|i| if let Item::Group { items, id: Some(_), .. } = i { Some(items) } else { None });
        let mut lines: Vec<(f64, String)> = Vec::new();
        for i in group.unwrap() {
            let Item::Text { text, y, .. } = i else { continue };
            match lines.last_mut().filter(|l| l.0 == y) {
                Some(l) => l.1.push_str(&text),
                None => lines.push((y, text)),
            }
        }
        lines.into_iter().map(|l| l.1).collect()
    };
    assert_eq!(header(0), ["Second column", "Second column", "5", "4"]);
    assert_eq!(header(1), ["Second column", "Second column", "6", "4"], "none on the page: the last before it");
    assert_eq!(header(2), ["Tabled", "Turned", "7", "4"]);
    assert_eq!(header(3), ["Above", "Under", "8", "4"]);
}

#[test]
fn a_repeated_header_leaves_room_for_the_footnote_in_a_column() {
    let rows = [row(6000, true, &para("Header")), row(750, false, &para("Short")), row(6600, false, &noted_para("Noted", "1"))].concat();
    let body = format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>{rows}</w:tbl>{}"#, para("After"));
    let note = "word ".repeat(30) + "END";
    let (mut v, mut host) = laid_out(&with_notes(&body, &[("1", &note)], &two_columns("")));
    for p in &v.pages {
        for n in super::note_places(p) {
            assert!(n.y + n.slice.bottom <= p.notes_bottom + 0.5, "the note runs off the page");
        }
    }
    assert!(all_text(&mut v, &mut host).concat().contains("END"));
}

#[test]
fn a_line_kept_short_by_a_table_under_it_leaves_the_rest_and_its_footnote_to_the_next_page() {
    // With the rest of the paragraph its last line on the page is a bit taller, and would reach down into the table.
    let text = r#"<w:p><w:pPr><w:widowControl w:val="0"/></w:pPr>"#;
    let text = noted_para(&"word ".repeat(33), "1").replacen("<w:p>", text, 1);
    for gap in [156, 159, 162] {
        let tblp = format!(r#"w:topFromText="{gap}" w:vertAnchor="margin" w:horzAnchor="margin" w:tblpXSpec="right" w:tblpYSpec="bottom""#);
        let body = floating(&tblp, 4000, 1, "Table") + &para("Line").repeat(30) + &text + &para("After");
        let (mut v, mut host) = laid_out(&with_notes(&body, &[("1", "The note")], LETTER));
        assert!(all_text(&mut v, &mut host).concat().contains("The note"), "{gap}");
        assert!(body_lines(&mut v, &mut host, "word").iter().any(|l| l.0 == 1), "{gap}");
    }
}

#[test]
fn a_footnote_from_a_wider_section_on_a_shared_page_keeps_all_its_lines() {
    let narrow = LETTER.replace(r#"w:right="1440""#, r#"w:right="3600""#).replace(r#"w:left="1440""#, r#"w:left="3600""#);
    let body = format!(r#"<w:p><w:pPr>{narrow}</w:pPr><w:r><w:t>Narrow</w:t></w:r></w:p>{}"#, noted_para("Wide", "1"));
    let sect = LETTER.replace("<w:sectPr>", r#"<w:sectPr><w:type w:val="continuous"/>"#);
    let note = "word ".repeat(80) + "END";
    let (mut v, mut host) = laid_out(&with_notes(&body, &[("1", &note)], &sect));
    assert_eq!(v.page_count(), 1);
    let text = all_text(&mut v, &mut host).concat();
    assert!(text.contains("END") && text.matches("word").count() == 80, "{text}");
}

#[test]
fn tables_float_beside_columns_of_different_widths() {
    let uneven = LETTER.replace(
        "</w:sectPr>",
        r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols></w:sectPr>"#,
    );
    // On the page, over the space between its columns, a third of the way down.
    let tblp = r#"w:vertAnchor="page" w:horzAnchor="page" w:tblpX="5760" w:tblpY="4800""#;
    let body = (para(&PROSE.repeat(20)) + &floating(tblp, 2400, 3, "Inside") + &para(&PROSE.repeat(20))).repeat(4) + &para("End");
    let (mut v, mut host) = laid_out(&markup(&body, Some(&uneven)));
    assert_eq!(v.sections[0].flow.floats, [1, 4, 7, 10]);
    assert_eq!(misplaced(&mut v, &mut host, 0), None);
    let inside = body_lines(&mut v, &mut host, "Inside");
    assert!(inside.iter().all(|l| l.1 >= 384.0 && l.1 < 400.0 && l.3 > 320.0), "{inside:?}");
}

#[test]
fn what_floats_beside_a_paragraph_that_starts_a_page_sits_in_the_text() {
    let page = |text: &str| format!(r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#);
    let tblp = r#"w:vertAnchor="text" w:horzAnchor="text" w:tblpX="0" w:tblpY="900""#;
    let cap = r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3"/></w:pPr><w:r><w:t>D</w:t></w:r></w:p>"#;
    let body = para("Before") + &floating(tblp, 3000, 2, "Inside") + &page("One") + cap + &page("Two");
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let at = |v: &mut WordView, host: &mut FixedMeasurer, word: &str| body_lines(v, host, word)[0];
    let (before, inside) = (at(&mut v, &mut host, "Before"), at(&mut v, &mut host, "Inside"));
    assert!(inside.0 == 0 && inside.3 - before.3 < 40.0, "right under the text before it: {inside:?}");
    let (one, letter, two) = (at(&mut v, &mut host, "One"), at(&mut v, &mut host, "D"), at(&mut v, &mut host, "Two"));
    assert!(one.0 == 1 && letter.0 == 1 && letter.3 > one.3, "{one:?} {letter:?}");
    assert!(two.0 == 2 && (two.1 - 96.0).abs() < 0.1, "no room left for a letter that isn't there: {two:?}");
}

#[test]
fn a_drop_cap_with_too_much_text_is_an_ordinary_paragraph() {
    for kind in ["drop", "margin"] {
        let cap =
            |text: &str| format!(r#"<w:p><w:pPr><w:framePr w:dropCap="{kind}" w:lines="3"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#);
        for (text, is) in [("D", true), ("Several words typed where only a letter goes, and then more", false)] {
            let (mut v, mut host) = laid_out(&markup(&(cap(text) + &para("Beside")), Some(LETTER)));
            let (letter, beside) = (body_lines(&mut v, &mut host, text)[0], body_lines(&mut v, &mut host, "Beside")[0]);
            assert!(letter.1 >= 0.0, "{kind}: on the page: {letter:?}");
            assert_eq!(beside.3 - letter.3 < 12.0, is, "{kind}: {letter:?} {beside:?}");
        }
    }
}

#[test]
fn text_stays_below_a_table_at_the_top_of_a_page() {
    let tblp = r#"w:vertAnchor="margin" w:horzAnchor="margin" w:tblpY="0""#;
    let body = para("Below") + &floating(tblp, 9360, 4, "Inside") + &para("Anchor");
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    let inside = body_lines(&mut v, &mut host, "Inside");
    let below = body_lines(&mut v, &mut host, "Below")[0];
    assert!((inside[0].3 - 112.0).abs() < 8.0, "the table is at the top: {inside:?}");
    assert!(below.0 == 0 && below.3 > inside[3].3 + 10.0, "{below:?} {inside:?}");
}

#[test]
fn a_table_that_pushes_its_own_paragraph_to_the_next_page_goes_with_it() {
    // At its place the text goes under it, which pushes its own paragraph to the next page. That
    // starts there with the table, and the text before it stays.
    let tblp = r#"w:vertAnchor="margin" w:horzAnchor="margin" w:tblpY="1440""#;
    let body = para(&PROSE.repeat(28)) + &floating(tblp, 9360, 24, "Inside") + &para("Anchor");
    let (mut v, mut host) = laid_out(&markup(&body, Some(LETTER)));
    assert_eq!(misplaced(&mut v, &mut host, 0), None);
    let (prose, inside) = (body_lines(&mut v, &mut host, "prose"), body_lines(&mut v, &mut host, "Inside"));
    let anchor = body_lines(&mut v, &mut host, "Anchor")[0];
    assert!(prose.iter().all(|l| l.0 == 0) && inside.iter().all(|l| l.0 == 1) && anchor.0 == 1, "{inside:?} {anchor:?}");
    // The ones after it don't mind.
    let tables = [(2800, 4200, 9, 39), (7300, 4900, 7, 33), (2900, 3200, 8, 34), (2600, 4600, 4, 12), (9500, 4000, 9, 12)];
    let one = |&(y, w, rows, text): &(u32, u32, usize, usize)| {
        let tblp = format!(
            r#"w:leftFromText="180" w:rightFromText="180" w:vertAnchor="page" w:horzAnchor="margin" w:tblpXSpec="right" w:tblpY="{y}""#
        );
        floating(&tblp, w, rows, "Inside") + &para(&PROSE.repeat(text))
    };
    let page = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let five = tables.iter().map(one).collect::<String>() + page;
    let (mut v, mut host) = laid_out(&markup(&five.repeat(20), Some(LETTER)));
    assert_eq!(v.sections[0].flow.floats.len(), 100);
    assert_eq!(misplaced(&mut v, &mut host, 0), None);
}

#[test]
fn editing_a_cell_moves_the_floating_tables_of_other_sections_with_their_page() {
    use office_engine::pos::{Path, Pos};
    // The second section goes on under the first, which grows until it fills the page.
    let tblp = r#"w:vertAnchor="margin" w:horzAnchor="margin" w:tblpY="4320""#;
    let first = table("", &[4000], &para("Cell")) + &format!(r#"<w:p><w:pPr>{LETTER}</w:pPr></w:p>"#);
    let sect = LETTER.replace("<w:sectPr>", r#"<w:sectPr><w:type w:val="continuous"/>"#);
    for lines in [20, 24, 28] {
        let body = first.clone() + &para(&PROSE.repeat(lines)) + &floating(tblp, 9360, 24, "Inside") + &para("Anchor");
        let (mut v, mut host) = laid_out(&markup(&body, Some(&sect)));
        v.set_selection(Selection::caret(Pos::new(Path(vec![0, 0, 0, 0]), 0)));
        for _ in 0..8 {
            v.insert_text(&"a cell that grows ".repeat(20));
            v.layout(&mut host);
            let typed: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
            v.layout_full(&mut host);
            let opened: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
            assert!(typed == opened, "{lines}: an edit lays out differently from opening");
            assert_eq!(misplaced(&mut v, &mut host, 0), None, "{lines}");
        }
    }
}

/// A small random document with every layout here in it, and how many paragraphs it numbers. Each
/// starts with its number, as `p7q`. With `boxes`, some paragraphs have a text box that text goes
/// around, which says `b7z` in paragraph 7.
/// `more`: with page and column breaks in paragraphs, and tables in the text with a repeated header row.
pub(super) fn random_document(next: &mut dyn FnMut(u32) -> u32, more: bool, boxes: bool) -> (Vec<u8>, u32) {
    random_document_with(next, more, boxes, |_, body| body)
}

/// A [`random_document`] with its body changed by `change`.
pub(super) fn random_document_with(
    next: &mut dyn FnMut(u32) -> u32,
    more: bool,
    boxes: bool,
    change: impl Fn(&mut dyn FnMut(u32) -> u32, String) -> String,
) -> (Vec<u8>, u32) {
    let (mut id, mut notes, mut body, mut last) = (0, Vec::new(), String::new(), String::new());
    let p = |ppr: &str, id: &mut u32, n: u32, note: Option<usize>| {
        *id += 1;
        let note = note.map_or(String::new(), |i| format!(r#"<w:r><w:footnoteReference w:id="{i}"/></w:r>"#));
        let text = "some words of text here ".repeat(n as usize);
        format!(r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t xml:space="preserve">p{id}q {text}</w:t></w:r>{note}</w:p>"#)
    };
    let sections = 1 + next(3);
    for si in 0..sections {
        let cols = [
            "",
            "",
            r#"<w:cols w:num="2" w:space="720"/>"#,
            r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="5760" w:space="720"/><w:col w:w="2880"/></w:cols>"#,
        ][if next(4) == 0 { 3 } else { next(3) as usize }];
        let ty = ["", r#"<w:type w:val="continuous"/>"#][next(2) as usize];
        let m = [1440, 2200][next(2) as usize];
        let sect = format!(
            r#"<w:sectPr>{ty}<w:pgSz w:w="12240" w:h="9000"/><w:pgMar w:top="1000" w:right="{m}" w:bottom="1000" w:left="{m}" w:header="500" w:footer="500" w:gutter="0"/><w:lnNumType w:countBy="1" w:restart="continuous"/>{cols}</w:sectPr>"#
        );
        for _ in 0..2 + next(if more { 14 } else { 9 }) {
            if more && next(6) == 0 {
                let row = |pr: &str, text: String| {
                    let cell = format!(r#"<w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p>"#);
                    format!("<w:tr>{pr}<w:tc>{cell}</w:tc></w:tr>")
                };
                let head = row("<w:trPr><w:tblHeader/></w:trPr>", "heading words that wrap ".repeat(1 + next(3) as usize));
                if next(3) == 0 {
                    // Under one nearly as tall as the page.
                    let y = [0, 1500, 9000][next(3) as usize];
                    let tblp = format!(r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpY="{y}"/>"#);
                    let rows: String = (0..6 + next(9)).map(|_| (id += 1, row("", format!("p{id}q tall"))).1).collect();
                    body += &format!(r#"<w:tbl><w:tblPr>{tblp}</w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#);
                }
                let rows: String = (0..1 + next(12)).map(|_| (id += 1, row("", format!("p{id}q row"))).1).collect();
                body += &format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{head}{rows}</w:tbl>"#);
                continue;
            }
            let note = (next(7) == 0).then(|| {
                notes.push("note words ".repeat(1 + next(30) as usize));
                notes.len()
            });
            match next(9) {
                0..=2 => {
                    let mut pick = |of: &[&'static str]| of[next(of.len() as u32) as usize];
                    let (v, h) = (pick(&["text", "text", "margin", "page"]), pick(&["text", "margin", "page"]));
                    let x = pick(&["", r#"w:tblpXSpec="right""#, r#"w:tblpXSpec="center""#]);
                    let y = pick(&["", "", r#"w:tblpYSpec="bottom""#]);
                    let (w, gap) = ([1500, 3000, 5000, 11000][next(4) as usize], next(300));
                    let rows: String = (0..1 + next(7))
                        .map(|i| {
                            let turn =
                                ["", "", r#"<w:textDirection w:val="btLr"/>"#, r#"<w:textDirection w:val="tbRl"/>"#][next(4) as usize];
                            let cell = p("", &mut id, 1 + next(2), note.filter(|_| i == 1));
                            format!(r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/>{turn}</w:tcPr>{cell}</w:tc></w:tr>"#)
                        })
                        .collect();
                    let (dx, dy) = (next(6000), next(6000));
                    body += &format!(
                        r#"<w:tbl><w:tblPr><w:tblpPr w:leftFromText="{gap}" w:rightFromText="{gap}" w:topFromText="{gap}" w:vertAnchor="{v}" w:horzAnchor="{h}" w:tblpX="{dx}" w:tblpY="{dy}" {x} {y}/></w:tblPr><w:tblGrid><w:gridCol w:w="{w}"/></w:tblGrid>{rows}</w:tbl>"#
                    );
                }
                3 => {
                    let kind = ["drop", "margin"][next(2) as usize];
                    body += &p(&format!(r#"<w:framePr w:dropCap="{kind}" w:lines="{}"/>"#, 1 + next(5)), &mut id, 0, None);
                }
                k => {
                    let ppr = ["", "<w:keepNext/>", "<w:pageBreakBefore/>", r#"<w:jc w:val="both"/>"#, "<w:keepLines/>"][k as usize - 4];
                    let mut para = p(ppr, &mut id, 1 + next(25), note);
                    if boxes && next(2) == 0 {
                        let at = [para.find("<w:r>").unwrap(), para.rfind("</w:p>").unwrap()][next(2) as usize];
                        para.insert_str(at, &random_box(next, id));
                    }
                    body += &para;
                    if more && next(5) == 0 {
                        let kind = ["page", "page", "column"][next(3) as usize];
                        body.truncate(body.len() - "</w:p>".len());
                        body += &format!(r#"<w:r><w:br w:type="{kind}"/></w:r></w:p>"#);
                    }
                }
            }
        }
        body += &p(if si + 1 < sections { &sect } else { "" }, &mut id, 0, None);
        last = sect;
    }
    let notes: Vec<(String, String)> = notes.into_iter().enumerate().map(|(i, n)| ((i + 1).to_string(), n)).collect();
    let notes: Vec<(&str, &str)> = notes.iter().map(|(i, n)| (i.as_str(), n.as_str())).collect();
    (with_notes(&change(next, body), &notes, &last), id)
}

/// A text box anchored in paragraph `id`, sometimes after a page or column break.
fn random_box(next: &mut dyn FnMut(u32) -> u32, id: u32) -> String {
    let br = ["", "", "", r#"<w:r><w:br w:type="page"/></w:r>"#, r#"<w:r><w:br w:type="column"/></w:r>"#][next(5) as usize];
    let from = ["paragraph", "paragraph", "line"][next(3) as usize];
    let side = ["bothSides", "bothSides", "left", "right", "largest"][next(5) as usize];
    let points =
        ["", "10800 0 21600 10800 10800 21600 0 10800", "0 0 21600 0 21600 21600 14400 21600 14400 7200 7200 7200 7200 21600 0 21600"];
    let points = points[next(3) as usize].split(' ').collect::<Vec<_>>();
    let points: String = points.as_chunks::<2>().0.iter().map(|p| format!(r#"<wp:lineTo x="{}" y="{}"/>"#, p[0], p[1])).collect();
    let polygon = format!("<wp:wrapPolygon>{points}</wp:wrapPolygon>");
    let wrap = match next(5) {
        0 | 1 => format!(r#"<wp:wrapSquare wrapText="{side}"/>"#),
        2 => format!(r#"<wp:wrapTight wrapText="{side}">{polygon}</wp:wrapTight>"#),
        3 => format!(r#"<wp:wrapThrough wrapText="{side}">{polygon}</wp:wrapThrough>"#),
        _ => "<wp:wrapTopAndBottom/>".to_string(),
    };
    let (x, y) = (i64::from(next(400)) - 20, i64::from(next(160)) - 20);
    let (w, h) = ([40, 120, 250][next(3) as usize], 20 + next(200));
    let gap = next(12) * 9525;
    let (wp, a) =
        ("http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing", "http://schemas.openxmlformats.org/drawingml/2006/main");
    let wps = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
    format!(
        r#"{br}<w:r><w:drawing><wp:anchor xmlns:wp="{wp}" distT="{gap}" distB="{gap}" distL="{gap}" distR="{gap}" behindDoc="0"><wp:positionH relativeFrom="column"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="{from}"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx="{}" cy="{}"/>{wrap}<a:graphic xmlns:a="{a}"><a:graphicData uri="{wps}"><wps:wsp xmlns:wps="{wps}"><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>b{id}z</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#,
        x * 9525,
        y * 9525,
        w * 9525,
        h * 9525
    )
}

/// Where a line has text, from and to: more than one place where it goes on past something.
fn stretches(l: &office_engine::para::Line) -> Vec<(f64, f64)> {
    let ends = l.splits.iter().copied().chain([l.frags.len()]);
    let starts = [0].into_iter().chain(l.splits.iter().copied());
    // (A space at the end hangs past it.)
    let across =
        |frags: &[office_engine::para::Frag]| frags.iter().fold((f64::MAX, f64::MIN), |x, f| (x.0.min(f.x), x.1.max(f.x + f.width - 8.0)));
    starts.zip(ends).map(|(a, b)| across(&l.frags[a..b])).filter(|x| x.0 < x.1).collect()
}

/// Runs a check on many seeds, a few at a time. `SEEDS=20000 cargo test random_documents` does more,
/// `SEEDS=5000-9000` some, and `ONLY=12t` one.
pub(super) fn on_seeds(mut seeds: Vec<(u64, bool)>, check: impl Fn(u64, bool) + Sync) {
    if let Ok(o) = std::env::var("ONLY") {
        seeds = vec![(o.trim_end_matches(['t', 'f']).parse().unwrap(), o.ends_with('t'))];
    }
    if let Ok(n) = std::env::var("SEEDS") {
        let (from, to) = n.split_once('-').unwrap_or(("301", &n));
        seeds.extend((from.parse().unwrap()..=to.parse().unwrap()).flat_map(|s: u64| [(s, false), (s, true)]));
    }
    // (All of them, to say which fail.)
    let (next, check, failed) = (std::sync::atomic::AtomicUsize::new(0), &check, std::sync::Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(&(seed, more)) = seeds.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(seed, more))).is_err() {
                        failed.lock().unwrap().push((seed, more));
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "{} seeds fail: {:?}", failed.len(), &failed[..failed.len().min(20)]);
}

/// Random numbers below the one asked for, the same ones for a seed each time.
pub(super) fn random(seed: u64) -> impl FnMut(u32) -> u32 {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    move |n: u32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) % u64::from(n)) as u32
    }
}

/// What's wrong with where the boxes of a [`random_document`] went, if anything is.
pub(super) fn misplaced_boxes(v: &mut WordView, host: &mut FixedMeasurer, paras: u32) -> Option<String> {
    let text = all_text(v, host).concat();
    let boxes = v.sections.iter().flat_map(|s| &s.flow.blocks).filter(|b| matches!(b, BlockBox::Para(p) if !p.spec.drawings.is_empty()));
    let (want, got) = (boxes.count(), (1..=paras).map(|i| text.matches(&format!("b{i}z")).count()).collect::<Vec<_>>());
    if got.iter().sum::<usize>() != want || got.iter().any(|n| *n > 1) {
        return Some(format!("{want} boxes, drawn {got:?} times"));
    }
    for (si, s) in v.sections.iter().enumerate() {
        for (k, b) in s.flow.blocks.iter().enumerate() {
            let BlockBox::Para(own) = b else { continue };
            let (spec, layout) = (&own.spec, &own.layout);
            for ((n, f), placed) in spec.drawings.iter().enumerate().zip(spec.placed_floats(&layout.anchor_lines)) {
                let part = v.part_at(si, own.y + layout.anchor_top(spec, layout.float_line(n, f)));
                let gaps: Vec<_> = placed.down(own.y).gaps().collect();
                // (Text before the paragraph a box is anchored in doesn't go around it.)
                for p in s.flow.blocks[k..].iter().filter_map(|b| if let BlockBox::Para(p) = b { Some(p) } else { None }) {
                    for (i, l) in p.layout.lines.iter().enumerate() {
                        let y = p.y + l.top;
                        let covers = |g: &office_engine::para::Gap| {
                            let beside = stretches(l).iter().all(|x| x.1 <= g.x.0 + 0.5 || x.0 >= g.x.1 - 0.5);
                            !beside && y + l.height > g.y.0 + 1.0 && y < g.y.1 - 1.0
                        };
                        if gaps.iter().any(covers) && v.part_at(si, y) == part {
                            return Some(format!("the box in {:?} of section {si} covers {:?}, line {i}", own.path, p.path));
                        }
                    }
                }
            }
        }
    }
    None
}

#[test]
fn random_documents_with_boxes_lay_out_the_same_after_edits_and_cover_nothing() {
    use office_engine::pos::{Path, Pos};
    let in_uneven = std::sync::atomic::AtomicUsize::new(0);
    // (The last ones are rare: boxes that push the line before theirs, or a line placed from below an
    // earlier box, and a table with no room to float after one that does. In 568 and 3380 a line before the
    // page's end met what's on the next page, and in 12326 and 16015 a box pushes its own paragraph. In 75293 a
    // line took back the text after it, which goes on on the next page.)
    let seeds =
        (1..=300u64).chain([385, 393, 856, 1781, 2643, 6391, 3380, 6658, 8456, 19480, 22527, 34386, 36324, 38476]).map(|s| (s, false));
    on_seeds(
        seeds
            .chain(
                (1..=300)
                    .chain([436, 1408, 4907, 6187, 568, 10419, 11017, 12326, 5902, 16015, 24522, 15774, 7490, 44878, 49242, 75293])
                    .map(|s| (s, true)),
            )
            .collect(),
        |seed, more| {
            let mut next = random(seed);
            let (bytes, paras) = random_document(&mut next, more, true);
            let (mut v, mut host) = laid_out(&bytes);
            let boxed = |s: &&SectionFlow| s.flow.blocks.iter().any(|b| matches!(b, BlockBox::Para(p) if !p.spec.drawings.is_empty()));
            let boxed = v.sections.iter().filter(|s| uneven(&s.section)).filter(boxed).count();
            in_uneven.fetch_add(boxed, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(misplaced(&mut v, &mut host, paras), None, "seed {seed}, {more}");
            assert_eq!(misplaced_boxes(&mut v, &mut host, paras), None, "seed {seed}, {more}");
            let covered = under_boxes(&mut v, &mut host).into_iter().find(|u| u.0 == "text");
            assert_eq!(covered, None, "seed {seed}, {more}");
            for step in 0..4 {
                let block = next(v.body_block_count() as u32);
                let path = match v.blocks(StoryId::Body)[block as usize] {
                    Block::Table(_) => Path(vec![block, 0, 0, 0]),
                    _ => Path::top(block),
                };
                v.set_selection(Selection::caret(Pos::new(path, 0)));
                match next(4) {
                    0 => drop(v.undo()),
                    1 => v.enter(),
                    2 => v.insert_text(&"more words in it ".repeat(1 + next(12) as usize)),
                    _ => v.insert_text("x"),
                }
                v.layout(&mut host);
                let typed: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
                v.layout_full(&mut host);
                let opened: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
                assert!(typed == opened, "seed {seed}, {more}, step {step}: an edit lays out differently from opening");
            }
        },
    );
    let in_uneven = in_uneven.into_inner();
    assert!(in_uneven > 100, "only {in_uneven} sections with boxes in columns of different widths");
}

/// What's wrong with where a laid-out document's text went, if anything is.
pub(super) fn misplaced(v: &mut WordView, host: &mut FixedMeasurer, paras: u32) -> Option<String> {
    let text = all_text(v, host).concat();
    if let Some(i) = (1..=paras).find(|i| text.matches(&format!("p{i}q")).count() != 1) {
        return Some(format!("p{i}q isn't drawn once but {} times", text.matches(&format!("p{i}q")).count()));
    }
    for (si, s) in v.sections.iter().enumerate() {
        for &i in &s.flow.floats {
            let BlockBox::Table(t) = &s.flow.blocks[i] else { continue };
            let (float, at) = t.floating().unwrap();
            let next = |b: &BlockBox| !matches!(b, BlockBox::Table(t) if t.floating().is_some()) && !matches!(b, BlockBox::Empty { .. });
            let more = s.flow.blocks[i + 1..].iter().position(next).unwrap_or(0);
            let anchor = s.flow.blocks.get(i + 1 + more);
            let cuts = |b: &BlockBox| if let BlockBox::Table(t) = b { t.cuts.len() } else { 0 };
            let hangs = s.flow.blocks[..i + 1 + more].iter().rev().take(12).map(cuts).sum::<usize>();
            // (When the tables at the top of a page leave their paragraph no room, or the ones after them,
            // it's on a later one. So it is when it has to go below parts of them on more pages.)
            let on = |y: f64| v.part_at(si, y).0;
            if anchor.is_some_and(|a| !(on(at)..=on(at) + 1 + more + hangs).contains(&on(a.top_y()))) {
                return Some(format!("table {i} of section {si} isn't on its paragraph's page"));
            }
            let mut rows = 0.0;
            for (page, part) in v.pages.iter().enumerate().flat_map(|(n, p)| p.parts().map(move |q| (n, q))).filter(|q| q.1.section == si) {
                let Some((top, bottom)) = t.piece_in((part.top, part.bottom)) else { continue };
                rows += bottom - top;
                if bottom - top < 0.5 {
                    // (All of it is on the next.)
                    continue;
                }
                // One placed on the page can end in its bottom margin.
                let on_paper = |y: f64| part.body_y + y - part.top;
                let low = if float.y_on_paper { v.pages[page].height } else { part.notes_bottom };
                if on_paper(bottom) > low + 0.6 || on_paper(top) < -0.6 {
                    return Some(format!("table {i} of section {si} runs off page {page}, {:.1}..{:.1}", on_paper(top), on_paper(bottom)));
                }
                if float.through {
                    continue;
                }
                // Text in any column of the page goes around it.
                let across = (part.body_x + t.x, part.body_x + t.x + t.width);
                for q in v.pages[page].parts() {
                    for b in &v.sections[q.section].flow.blocks {
                        let BlockBox::Para(p) = b else { continue };
                        for l in &p.layout.lines {
                            let y = p.y + l.top;
                            if y < q.top - 0.1 || y >= q.bottom - 0.01 {
                                continue;
                            }
                            let (from, to) = (q.body_y + y - q.top, q.body_y + y - q.top + l.height);
                            let covers = stretches(l)
                                .iter()
                                .any(|x| q.section == si && q.body_x + x.1 - 8.0 > across.0 + 0.5 && q.body_x + x.0 < across.1 - 0.5);
                            if covers && to > on_paper(top) + 1.0 && from < on_paper(bottom) - 1.0 {
                                return Some(format!(
                                    "table {i} of section {si} covers {:?} on page {page}, column {} at {from:.1}..{to:.1} {:?}, itself in column {} at {:.1}..{:.1} {across:?}",
                                    p.path,
                                    q.column,
                                    stretches(l),
                                    part.column,
                                    on_paper(top),
                                    on_paper(bottom)
                                ));
                            }
                        }
                    }
                }
            }
            let gaps: f64 = t.cuts.iter().map(|c| c.y - c.end).sum();
            if (rows - (t.height - gaps)).abs() > 0.6 {
                return Some(format!("{rows:.1} of table {i} of section {si} shows of {:.1}", t.height - gaps));
            }
        }
    }
    let over = |p: &PagePart| p.body_y + p.content_bottom - p.top > p.notes_bottom + 0.6;
    if let Some(i) = v.pages.iter().position(|p| p.parts().any(|q| over(&q))) {
        return Some(format!("page {i} runs past its bottom margin"));
    }
    if let Some(t) = off_paper(v, host).first() {
        return Some(format!("{t} is off the paper"));
    }
    let ids = crate::word(&v.doc).unwrap().notes.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
    let mut noted = Vec::new();
    super::units::block_notes(super::paginate::doc_blocks(&v.doc), super::units::FOOTNOTE, &ids, &mut noted);
    if let Some(n) = noted.iter().find(|n| !v.pages.iter().flat_map(|p| &p.footnotes).any(|s| s.note == **n)) {
        return Some(format!("footnote {n} isn't on any page"));
    }
    let low = |p: &Page| super::note_places(p).iter().any(|n| n.y + n.slice.bottom > p.notes_bottom + 12.0);
    v.pages.iter().any(low).then(|| "a footnote runs off its page".to_string())
}

/// Edits a random document, checking that each edit gives the same pages as opening it.
pub(super) fn edits_lay_out_as_opening_does(next: &mut dyn FnMut(u32) -> u32, (bytes, paras): (Vec<u8>, u32), (seed, more): (u64, bool)) {
    use office_engine::pos::{Path, Pos};
    let (mut v, mut host) = laid_out(&bytes);
    assert_eq!(misplaced(&mut v, &mut host, paras), None, "seed {seed}, {more}");
    for step in 0..6 {
        let block = next(v.body_block_count() as u32);
        let path = match v.blocks(StoryId::Body)[block as usize] {
            Block::Table(_) => Path(vec![block, 0, 0, 0]),
            _ => Path::top(block),
        };
        v.set_selection(Selection::caret(Pos::new(path, 0)));
        match next(4) {
            0 => drop(v.undo()),
            1 => v.enter(),
            2 => v.insert_text(&"more words in it ".repeat(1 + next(12) as usize)),
            _ => v.insert_text("x"),
        }
        let items = |v: &mut WordView, host: &mut FixedMeasurer| (0..v.page_count()).map(|p| v.paint(host, p).items).collect::<Vec<_>>();
        v.layout(&mut host);
        let typed = items(&mut v, &mut host);
        v.layout_full(&mut host);
        assert!(typed == items(&mut v, &mut host), "seed {seed}, {more}, step {step}: an edit lays out differently from opening");
        assert_eq!(misplaced(&mut v, &mut host, 0), None, "seed {seed}, {more}, step {step}");
    }
}

#[test]
fn random_documents_lay_out_the_same_after_edits_and_cover_nothing() {
    // (The last ones are rare: an edit in the next section left tables where they were, and a block
    // looked at for one column kept that column's width in the next. In 956, a continuous section with
    // columns of two widths starts with a page break, and in 1377 a table is only in the way of drop caps
    // in the margin. In 6837 and 8624 one goes back and forth between two columns, and in 68965 a line
    // before a page's end reaches down to what the next starts with.)
    let seeds = (1..=300u64).chain([1253, 11249, 5381, 8793, 956, 8624, 6812, 68965]).map(|s| (s, false));
    on_seeds(seeds.chain((1..=300).chain([1377, 6837, 8728, 28060]).map(|s| (s, true))).collect(), |seed, more| {
        let mut next = random(seed);
        let document = random_document(&mut next, more, false);
        edits_lay_out_as_opening_does(&mut next, document, (seed, more));
    });
}

/// A [`random_document`] with boxes, most of them placed from the page or its margins instead.
fn with_boxes_on_the_page(bytes: &[u8], next: &mut dyn FnMut(u32) -> u32) -> Vec<u8> {
    let mut pkg = office_core::opc::Package::read(bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (mut out, mut rest) = (String::new(), xml.as_str());
    while let Some(at) = rest.find("<wp:positionH") {
        let end = rest.find("</wp:positionV>").unwrap() + "</wp:positionV>".len();
        out += &rest[..at];
        if next(4) == 0 {
            out += &rest[at..end];
        } else {
            let place = |axis: &str, from: &str, aligned: Option<&str>, offset: u32| {
                let place = match aligned {
                    Some(to) => format!("<wp:align>{to}</wp:align>"),
                    None => format!("<wp:posOffset>{}</wp:posOffset>", (i64::from(offset) - 20) * 9525),
                };
                format!(r#"<wp:position{axis} relativeFrom="{from}">{place}</wp:position{axis}>"#)
            };
            let across = [None, None, None, Some("left"), Some("center"), Some("right")][next(6) as usize];
            let down = [None, None, None, Some("top"), Some("center"), Some("bottom")][next(6) as usize];
            out += &place("H", ["column", "page", "margin"][next(3) as usize], across, next(600));
            // (Far below its paragraph, a box would be off the page.)
            let (from, down, most) = [("page", down, 600), ("margin", down, 600), ("paragraph", None, 160)][next(3) as usize];
            out += &place("V", from, down, next(most));
        }
        rest = &rest[end..];
    }
    // Anchored at the start of the paragraph, as Word does it. (One at the end could push its own line off
    // the page it's on.)
    let (mut xml, mut from) = (out + rest, 0);
    while let Some(at) = xml[from..].find("<w:r><w:drawing>").map(|i| from + i) {
        let end = at + xml[at..].find("</w:drawing></w:r>").unwrap() + "</w:drawing></w:r>".len();
        let run = xml[at..end].to_string();
        let start = xml[..at].rfind("<w:p>").unwrap() + "<w:p>".len();
        let start = xml[start..at].rfind("</w:pPr>").map_or(start, |i| start + i + "</w:pPr>".len());
        xml.replace_range(at..end, "");
        xml.insert_str(start, &run);
        from = end;
    }
    pkg.replace("word/document.xml", xml.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

/// Whether some markup has `text` as one piece.
fn says(el: &office_core::xml::Element, text: &str) -> bool {
    el.local == "t" && el.text() == text || el.elements().any(|e| says(e, text))
}

/// The lines of text that boxes are drawn over, by where both are on the page.
fn covered(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<String> {
    fn text(items: &[Item], out: &mut String) {
        for i in items {
            match i {
                Item::Text { text, .. } => out.push_str(text),
                Item::Group { items, .. } => text_in(items, out),
                _ => {}
            }
        }
    }
    use text as text_in;
    let xml = {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
    };
    let mut found = Vec::new();
    for page in 0..v.page_count() {
        let items = v.paint(host, page).items;
        for item in &items {
            let Item::Group { x, y, w, h, items, .. } = item else { continue };
            let mut name = String::new();
            text(items, &mut name);
            let Some(at) = xml.find(&format!("<w:t>{name}</w:t>")).filter(|_| name.starts_with('b') && name.ends_with('z')) else {
                continue;
            };
            let anchor = &xml[xml[..at].rfind("<wp:anchor").unwrap()..at];
            // (One that text goes around by its outline is smaller than its box.)
            if anchor.contains("<wp:lineTo") {
                continue;
            }
            let gap: f64 = anchor.split("distT=\"").nth(1).unwrap().split('"').next().unwrap().parse::<f64>().unwrap() / 9525.0;
            let across = (x - gap, x + w + gap);
            // (Text above and below only is so in the columns it's in.)
            let only = anchor.contains("wrapTopAndBottom");
            // (One placed from its paragraph, over the text before that, would move with the text it moved.)
            let from_text = ["paragraph", "line"].iter().any(|f| anchor.contains(&format!(r#"<wp:positionV relativeFrom="{f}""#)));
            let holds = |b: &Block| matches!(b, Block::Paragraph(p) if p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if says(xml, &name))));
            let own = v.blocks(StoryId::Body).iter().position(holds);
            let own = own.filter(|_| from_text).map(|k| Path::top(k as u32));
            let p = v.pages[page].clone();
            for part in p.parts() {
                let column = v.sections[part.section].section.column_boxes()[part.column as usize].1;
                let across = match only {
                    true if part.body_x < across.1 && across.0 < part.body_x + emu_px(column) => (f64::MIN, f64::MAX),
                    true => continue,
                    false => across,
                };
                let down = |y: f64| y - part.body_y + part.top;
                let (top, bottom) = (down(y - gap), down(y + h + gap));
                for b in &v.sections[part.section].flow.blocks {
                    let BlockBox::Para(b) = b else { continue };
                    if own.as_ref().is_some_and(|own| b.path < *own) {
                        continue;
                    }
                    for (i, l) in b.layout.lines.iter().enumerate() {
                        let y = b.y + l.top;
                        let here = y >= part.top - 0.01 && y < part.bottom - 0.01;
                        let beside = |s: &(f64, f64)| part.body_x + s.1 <= across.0 + 0.5 || part.body_x + s.0 >= across.1 - 0.5;
                        if here && y + l.height > top + 1.0 && y < bottom - 1.0 && !stretches(l).iter().all(beside) {
                            found.push(format!("{name} on page {page} covers {:?}, line {i}", b.path));
                        }
                    }
                }
            }
        }
    }
    found
}

/// What the text at a place on a page is in: a table that floats, a footnote, or the page's text.
fn kind_at(v: &WordView, page: usize, (x, y): (f64, f64)) -> &'static str {
    let p = &v.pages[page];
    if super::note_places(p).iter().any(|n| y > n.y + n.slice.top - 1.0 && y < n.y + n.slice.bottom + 1.0 && x > n.slice.x - 40.0) {
        return "footnote";
    }
    let floats = p.parts().any(|part| {
        let flow = &v.sections[part.section].flow;
        let tables = flow.floats.iter().filter_map(|&i| if let BlockBox::Table(t) = &flow.blocks[i] { Some(t) } else { None });
        tables.filter(|t| t.anchor.is_some()).any(|t| {
            let on = |y: f64| part.body_y + y - part.top;
            let piece = t.piece_in((part.top, part.bottom));
            let left = part.body_x + t.x;
            piece.is_some_and(|(a, b)| (left - 1.0..left + t.width + 1.0).contains(&x) && (on(a) - 1.0..on(b) + 1.0).contains(&y))
        })
    });
    if floats {
        "floating"
    } else {
        "text"
    }
}

/// The text that's drawn under a box on the page, with the box: `b7z on page 0 covers "p9q some words"`. One that text
/// goes around by its outline covers what's inside that.
fn under_boxes(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<(&'static str, String)> {
    type Text = (f64, f64, f64, String);
    fn walk(items: &[Item], (dx, dy): (f64, f64), texts: &mut Vec<Text>, boxes: &mut Vec<(String, [f64; 4])>) {
        for i in items {
            match i {
                Item::Text { x, y, w, text, .. } => texts.push((x + dx, y + dy, *w, text.clone())),
                Item::Group { x, y, w, h, items, rot, .. } => {
                    let (mut inside, mut more) = (Vec::new(), Vec::new());
                    walk(items, (x + dx, y + dy), &mut inside, &mut more);
                    let name: String = inside.iter().map(|t| t.3.as_str()).collect();
                    if name.starts_with('b') && name.ends_with('z') && !name.contains(' ') {
                        boxes.push((name, [x + dx, y + dy, *w, *h]));
                    } else if *rot == 0.0 {
                        texts.extend(inside);
                        boxes.extend(more);
                    }
                }
                _ => {}
            }
        }
    }
    let xml = {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
    };
    let mut found = Vec::new();
    for page in 0..v.page_count() {
        let (mut texts, mut boxes) = (Vec::new(), Vec::new());
        walk(&v.paint(host, page).items, (0.0, 0.0), &mut texts, &mut boxes);
        for (name, [x, y, w, h]) in &boxes {
            let at = xml.find(&format!("<w:t>{name}</w:t>")).unwrap();
            let anchor = &xml[xml[..at].rfind("<wp:anchor").unwrap()..at];
            let number = |s: &str| s.split('"').next().unwrap().parse::<f64>().unwrap() / 21600.0;
            let mut outline: Vec<(f64, f64)> =
                anchor.split("<wp:lineTo x=\"").skip(1).map(|p| (number(p), number(p.split("y=\"").nth(1).unwrap()))).collect();
            if outline.is_empty() {
                outline = vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
            }
            let points: Vec<_> = outline.iter().map(|p| (x + p.0 * w, y + p.1 * h)).collect();
            let inside = |px: f64, py: f64| {
                let sides = points.iter().zip(points.iter().cycle().skip(1));
                sides.filter(|(a, b)| (a.1 > py) != (b.1 > py) && px < a.0 + (py - a.1) * (b.0 - a.0) / (b.1 - a.1)).count() % 2 == 1
            };
            for (tx, ty, tw, text) in &texts {
                // (Line numbers go beside the text, whatever's there.)
                if text.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let across = (0..=(tw / 4.0) as usize).map(|k| tx + 1.0 + k as f64 * 4.0).filter(|px| *px < tx + tw - 8.0);
                // (One line of each kind is enough.)
                let kind = kind_at(v, page, (tx + 2.0, ty - 5.0));
                if found.last().is_some_and(|f: &(&str, String)| f.0 == kind && f.1.starts_with(&format!("{name} "))) {
                    continue;
                }
                if across.flat_map(|px| [2.0, 5.0, 9.0].map(|up| (px, ty - up))).any(|p| inside(p.0, p.1)) {
                    let from = anchor.split("<wp:positionV relativeFrom=\"").nth(1).unwrap().split('"').next().unwrap();
                    let wrap = anchor.split("<wp:wrap").nth(1).unwrap().split(['/', ' ']).next().unwrap();
                    found.push((kind, format!("{name} on page {page} covers {text:?} ({from}, {wrap})")));
                }
            }
        }
    }
    found
}

#[test]
fn random_documents_with_boxes_on_the_page_cover_nothing() {
    // (The last ones are rare: a drop cap in the margin that got wider, or was put back without its paragraph,
    // or that its paragraph's own box went down along with; a box that was taken to the next page still in the
    // way on this one, or that took its section along page after page; and one between two columns.)
    let caps = [(13902, true), (13564, false), (19804, true), (17550, true), (52551, true), (60327, true), (67576, true)];
    // (And these had text under a box: rows of a table that goes on, its repeated heading, a drop cap, the section
    // above, a line in the column before, a box between two columns over a wider section, and after an edit there.)
    let text = [(1069, true), (1281, true), (1376, true), (1482, true), (1606, false), (2137, false), (2165, true), (2409, false)];
    let more_text = [(1292, true), (2620, false), (4820, false), (5020, true), (5799, true), (6959, false), (17667, false)];
    // (Here a section that had a box over the one above starts a page after all.)
    let moved = [(3743, false)];
    // (And here a drop cap in the margin, of a paragraph that was moved down or of the section above; and a heading that
    // was repeated in a column with no room for a row.)
    let margin = [(21118, false), (46251, true), (26963, false), (30130, false), (42342, true)];
    let boxes = [(7307, false), (19226, false), (44273, false), (46160, false), (60108, false), (31462, true), (56538, true)];
    let seeds =
        (1..=300u64).flat_map(|s| [(s, false), (s, true)]).chain(caps).chain(boxes).chain(text).chain(more_text).chain(moved).chain(margin);
    boxes_on_the_page(seeds.collect(), false);
}

#[test]
fn letters_typed_one_after_another_never_end_up_under_a_box() {
    // (In the first, a box is back in the second column after it was tried in the first again.)
    let seeds = (1..=30).flat_map(|s| [(s, false), (s, true)]);
    boxes_on_the_page([(43, true)].into_iter().chain(seeds).collect(), true);
}

/// Checks documents with boxes on the page as they open and after edits: of all kinds, or `letters` in one place.
fn boxes_on_the_page(seeds: Vec<(u64, bool)>, letters: bool) {
    use office_engine::pos::{Path, Pos};
    let (all, close) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new(Vec::new()));
    let under = std::sync::Mutex::new(std::collections::BTreeMap::new());
    on_seeds(seeds, |seed, more| {
        let mut next = random(seed);
        let (bytes, paras) = random_document(&mut next, more, true);
        let bytes = with_boxes_on_the_page(&bytes, &mut next);
        let (mut v, mut host) = laid_out(&bytes);
        let text = all_text(&mut v, &mut host).concat();
        let boxes = |v: &mut WordView| {
            let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
            String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap().matches("<wp:anchor").count()
        };
        assert_eq!((1..=paras).filter(|i| text.contains(&format!("b{i}z"))).count(), boxes(&mut v), "seed {seed}, {more}");
        let mut spot = 0;
        for step in 0..if letters { 40usize } else { 5 } {
            let tag = format!("seed {seed}, {more}, step {step}");
            // (A box can be placed off the paper. Text can't.)
            let wrong = misplaced(&mut v, &mut host, if step == 0 { paras } else { 0 });
            assert_eq!(wrong.filter(|w| !w.ends_with("off the paper")), None, "{tag}");
            all.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let over = covered(&mut v, &mut host);
            // (A table that floats is where the file has it, as the box is, and Word lets the two overlap.)
            for (kind, what) in under_boxes(&mut v, &mut host) {
                assert!(kind != "text", "{tag}: {what}");
                *under.lock().unwrap().entry(kind).or_insert(0) += 1;
            }
            if !over.is_empty() {
                close.lock().unwrap().push(format!("{tag}: {}", over[0]));
            }
            // (Letters near the start, where sections share a page.)
            let blocks = v.body_block_count() as u32;
            let block = if letters && step > 0 { spot } else { next(if letters { (blocks / 3).max(1) } else { blocks }) };
            spot = block;
            let path = match v.blocks(StoryId::Body)[block as usize] {
                Block::Table(_) => Path(vec![block, 0, 0, 0]),
                _ => Path::top(block),
            };
            v.set_selection(Selection::caret(Pos::new(path, 0)));
            match if letters { 3 } else { next(4) } {
                0 => drop(v.undo()),
                1 => v.enter(),
                2 => v.insert_text(&"more words in it ".repeat(1 + next(12) as usize)),
                _ => v.insert_text(if letters { ["x", "y", " ", "z", "w"][step % 5] } else { "x" }),
            }
            let items =
                |v: &mut WordView, host: &mut FixedMeasurer| (0..v.page_count()).map(|p| v.paint(host, p).items).collect::<Vec<_>>();
            v.layout(&mut host);
            let typed = items(&mut v, &mut host);
            v.layout_full(&mut host);
            assert!(typed == items(&mut v, &mut host), "{tag}: an edit lays out differently from opening");
        }
    });
    // Text can be closer to one than the box asks for.
    let (all, close) = (all.into_inner(), close.into_inner().unwrap());
    eprintln!("of {all}: {} closer than the box's own margin, and boxes over {:?}", close.len(), under.into_inner().unwrap());
    assert!(close.len() * 1000 <= all, "{} of {all} are too close to a box:\n{}", close.len(), close.join("\n"));
}

#[test]
fn an_edit_beside_what_floats_levels_columns_as_opening_does() {
    use office_engine::pos::{Path, Pos};
    // The paragraph goes around something in level columns, and has as many lines after the edit.
    let (bytes, _) = random_document(&mut random(978), false, true);
    let (mut v, mut host) = laid_out(&bytes);
    v.set_selection(Selection::caret(Pos::new(Path::top(12), 40)));
    v.insert_text("more words in it ");
    let parts = |v: &WordView| v.pages.iter().flat_map(Page::parts).collect::<Vec<_>>();
    v.layout(&mut host);
    let typed = parts(&v);
    v.layout_full(&mut host);
    assert_eq!(typed, parts(&v));
}

#[test]
fn tables_and_text_in_content_controls_are_never_under_a_box() {
    on_seeds((1..=150u64).flat_map(|s| [(s, false), (s, true)]).chain([(504, true), (636, true)]).collect(), |seed, more| {
        let mut next = random(seed);
        // Every table in the text, and some text after it, in one.
        let (bytes, _) = random_document_with(&mut next, more, true, |_, body| {
            let text = "<w:p><w:r><w:t>words in a control here</w:t></w:r></w:p>".repeat(3);
            let mut parts = body.split("<w:tbl><w:tblPr/>");
            let mut out = parts.next().unwrap().to_string();
            for part in parts {
                let (table, rest) = part.split_once("</w:tbl>").unwrap();
                out += &format!("<w:sdt><w:sdtContent><w:tbl><w:tblPr/>{table}</w:tbl>{text}</w:sdtContent></w:sdt>{rest}");
            }
            out
        });
        let (mut v, mut host) = laid_out(&with_boxes_on_the_page(&bytes, &mut next));
        let covered = under_boxes(&mut v, &mut host).into_iter().find(|u| u.0 == "text");
        assert_eq!(covered, None, "seed {seed}, {more}");
    });
}

#[test]
fn a_key_in_a_long_newsletter_only_fills_the_columns_near_it() {
    use office_engine::pos::{Path, Pos};
    let para = |i: usize, more: &str| {
        let words = "some words of text here ".repeat(4 + i * 7 % 13);
        format!(r#"<w:p>{more}<w:r><w:t xml:space="preserve">{words}</w:t></w:r></w:p>"#)
    };
    let sect = |cols: u32| {
        format!(
            r#"<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="9000"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1000" w:left="1440"/><w:cols w:num="{cols}" w:space="720"/></w:sectPr>"#
        )
    };
    // A box in the columns that's beside the title, over the section above, and one on some of the pages.
    let place = |at: &str| {
        let bx = random_box(&mut |n| if n == 400 { 300 } else { 0 }, 7);
        let from = bx.find("<wp:positionH").unwrap()..bx.find("</wp:positionV>").unwrap() + "</wp:positionV>".len();
        let h = format!(r#"<wp:positionH relativeFrom="margin"><wp:align>{at}</wp:align></wp:positionH>"#);
        let v = r#"<wp:positionV relativeFrom="margin"><wp:align>top</wp:align></wp:positionV>"#;
        format!("{}{h}{v}{}", &bx[..from.start], &bx[from.end..])
    };
    let mut body = para(0, "") + &format!("<w:p><w:pPr>{}</w:pPr></w:p>", sect(1));
    for i in 0..500 {
        body += &para(i, &if i % 40 == 0 { place(if i == 0 { "right" } else { "center" }) } else { String::new() });
    }
    let (mut v, mut host) = laid_out(&with_notes(&body, &[], &sect(2)));
    let pages = v.page_count();
    assert!(pages > 25 && !v.pagination_cache.later.is_empty(), "{pages} pages");
    for block in [0u32, 3, 250, 480] {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), 3)));
        // (The first can move the box's page.)
        for text in ["x", "y"] {
            v.pagination_cache.filled = 0;
            v.insert_text(text);
            v.layout(&mut host);
        }
        let filled = v.pagination_cache.filled;
        assert!(filled < 30, "a key in block {block} filled {filled} columns of {pages} pages");
        let typed: Vec<_> = (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect();
        v.layout_full(&mut host);
        assert!(typed == (0..v.page_count()).map(|p| v.paint(&mut host, p).items).collect::<Vec<_>>(), "block {block}");
    }
}

#[test]
fn a_line_that_grows_under_a_box_of_the_section_below_moves_that() {
    use office_engine::pos::{Path, Pos};
    let sect = |more: &str| {
        format!(
            r#"<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="9000"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1000" w:left="1440"/>{more}</w:sectPr>"#
        )
    };
    // The box of the second section's first paragraph starts 40 pixels above that, 300 across: past the end of the line there.
    let bx = random_box(&mut |_| 0, 7);
    let place = |s: String, axis: &str, to: i64| {
        let from = s.find(&format!("<wp:position{axis} ")).unwrap();
        let at = from + s[from..].find("<wp:posOffset>").unwrap() + "<wp:posOffset>".len();
        let end = at + s[at..].find('<').unwrap();
        format!("{}{}{}", &s[..at], to * 9525, &s[end..])
    };
    let bx = place(place(bx, "H", 300), "V", -40);
    let text = "some words of text here ".repeat(12);
    let body = format!(
        r#"<w:p><w:r><w:t>Title</w:t></w:r></w:p><w:p><w:pPr>{}</w:pPr><w:r><w:t>Short</w:t></w:r></w:p><w:p>{bx}<w:r><w:t>{text}</w:t></w:r></w:p>"#,
        sect("")
    );
    let (mut v, mut host) = laid_out(&with_notes(&body, &[], &sect("")));
    assert_eq!(v.page_count(), 1);
    let start = |v: &WordView| v.sections[1].flow.blocks[0].top_y();
    let was = start(&v);
    for n in 0..70u32 {
        v.set_selection(Selection::caret(Pos::new(Path::top(1), 5 + n)));
        v.insert_text("x");
        v.layout(&mut host);
        assert_eq!(under_boxes(&mut v, &mut host), vec![], "{n} letters");
        let typed = v.paint(&mut host, 0).items;
        v.layout_full(&mut host);
        assert!(typed == v.paint(&mut host, 0).items, "{n} letters: an edit lays out differently from opening");
    }
    assert!(start(&v) > was + 20.0 || v.page_count() > 1, "the box never got in the way");
}
