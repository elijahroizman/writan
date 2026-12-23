use office_core::model::{Block, Body, Document, Paragraph, Run, RunProps};
use office_core::units::Emu;
use office_core::{Compiler, Kind};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::*;
use crate::{NoteKind, Words};

fn doc_bytes(paras: &[&str]) -> Vec<u8> {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
    Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap()
}

fn block_control_doc(bytes: &[u8], content: &str) -> office_core::opc::Package {
    let mut pkg = office_core::opc::Package::read(bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let at = xml.find("</w:p>").unwrap() + "</w:p>".len();
    let control = format!(
        r#"<w:sdt><w:sdtPr><w:alias w:val="Contents"/><w:lock w:val="sdtContentLocked"/></w:sdtPr>
            <w:sdtContent>{content}</w:sdtContent></w:sdt>"#
    );
    let text = format!("{}{control}{}", &xml[..at], &xml[at..]);
    pkg.replace("word/document.xml", text.into_bytes()).unwrap();
    pkg
}

#[test]
fn block_content_control_shows_cached_toc_without_rewriting_xml() {
    let pkg = block_control_doc(
        &doc_bytes(&["Before", "After"]),
        r#"<w:p>
             <w:pPr><w:tabs><w:tab w:val="right" w:pos="6000"/></w:tabs></w:pPr>
             <w:r><w:fldChar w:fldCharType="begin"/></w:r>
             <w:r><w:instrText>TOC</w:instrText></w:r>
             <w:r><w:fldChar w:fldCharType="separate"/></w:r>
             <w:hyperlink w:anchor="_Toc1">
               <w:r><w:t>First chapter</w:t><w:tab/></w:r>
               <w:r><w:fldChar w:fldCharType="begin"/></w:r>
               <w:r><w:instrText>PAGEREF _Toc1</w:instrText></w:r>
               <w:r><w:fldChar w:fldCharType="separate"/></w:r>
               <w:r><w:t>iii</w:t></w:r>
               <w:r><w:fldChar w:fldCharType="end"/></w:r>
             </w:hyperlink>
           </w:p>
           <w:customXml w:element="section">
             <w:sdt><w:sdtContent><w:p><w:r><w:t>Nested control</w:t></w:r></w:p></w:sdtContent></w:sdt>
           </w:customXml>
           <w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    );
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let page = v.paint(&mut host, 0);
    let drawn: Vec<_> = page
        .items
        .iter()
        .filter_map(|i| if let Item::Text { text, x, y, .. } = i { Some((text.as_str(), *x, *y)) } else { None })
        .collect();
    assert_eq!(drawn.iter().map(|(text, ..)| *text).collect::<Vec<_>>(), ["Before", "First chapter", "iii", "Nested control", "After"]);
    let (_, title_x, title_y) = drawn[1];
    let (_, number_x, number_y) = drawn[2];
    assert_eq!(number_y, title_y);
    assert!(number_x - title_x > 300.0, "the cached page number should use the TOC tab stop");
    assert!(v.hit(&mut host, 0, title_x, title_y).is_none(), "the preview is not editable");

    v.set_selection(Selection::caret(Pos::start()));
    v.enter();
    v.insert_text("Edited ");
    let saved_page = v.paint(&mut host, 0);
    assert!(saved_page.items.iter().any(|i| matches!(i, Item::Text {text, ..} if text == "First chapter")));
    assert_eq!(texts(&v), ["", "Edited Before", "[raw]", "After"]);
    let saved = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let original_xml = pkg.xml("word/document.xml").unwrap();
    let saved_xml = saved.xml("word/document.xml").unwrap();
    assert_eq!(original_xml.root.path(ns::W, &["body", "sdt"]), saved_xml.root.path(ns::W, &["body", "sdt"]));
}

/// A document with `body` as its text.
fn doc_with(body: &str) -> Vec<u8> {
    let mut pkg = office_core::opc::Package::read(&doc_bytes(&["Before"])).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<w:p>").unwrap(), xml.find("</w:p>").unwrap() + "</w:p>".len());
    pkg.replace("word/document.xml", format!("{}{body}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

/// The text drawn on the first page, joined.
fn drawn(v: &mut WordView) -> String {
    let items = v.paint(&mut FixedMeasurer::default(), 0).items;
    items.into_iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text) } else { None }).collect()
}

#[test]
fn letters_in_symbol_fonts_show_what_the_font_draws() {
    let bytes = doc_with(
        r#"<w:p><w:r><w:sym w:font="Symbol" w:char="F067"/></w:r><w:r><w:t>, </w:t></w:r><w:r><w:t>D</w:t><w:sym w:font="Symbol" w:char="0067"/></w:r><w:r><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr><w:t>&#xF061;q</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr><w:sym w:font="Symbol" w:char="F0B4"/></w:r></w:p>"#,
    );
    let mut v = WordView::open(&bytes).unwrap();
    assert_eq!(drawn(&mut v), "γ, Dγαθ×");
    v.insert_text("Hi ");
    let saved = office_core::opc::Package::read(&v.save().unwrap()).unwrap().xml("word/document.xml").unwrap();
    assert_eq!(
        (saved.root.text().as_str(), saved.root.descendant(ns::W, "sym").unwrap().attr_ns(ns::W, "char")),
        ("Hi , D\u{F061}q", Some("F067"))
    );
}

#[test]
fn text_in_a_control_or_a_tracked_change_wraps_with_its_own_formatting() {
    let long = "words in a control that wrap ".repeat(12);
    let run = |t: &str| format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let bytes = markup_bytes(&format!(
        r#"<w:p>{}<w:sdt><w:sdtPr/><w:sdtContent><w:r><w:rPr><w:b/></w:rPr><w:t>{long}</w:t></w:r>{}</w:sdtContent></w:sdt>{}</w:p>
           <w:p><w:ins w:id="1" w:author="A">{}<w:hyperlink w:anchor="x">{}</w:hyperlink></w:ins></w:p>"#,
        run("Before "),
        run("plain"),
        run(" after"),
        run("in"),
        run("serted")
    ));
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    let items = v.paint(&mut host, 0).items;
    let shown: Vec<(&str, f64, f64, f64, u32)> = items
        .iter()
        .filter_map(|i| if let Item::Text { text, x, y, w, s, .. } = i { Some((text.as_str(), *x, *y, *w, *s)) } else { None })
        .collect();
    let text: String = shown.iter().map(|t| t.0).collect();
    assert_eq!(text, format!("Before {long}plain afterinserted"));
    let right = v.pages[0].body_x + v.sections[0].section.text_width().0 as f64 / 9525.0;
    assert!(shown.iter().all(|t| t.1 + t.0.trim_end().len() as f64 / t.0.len() as f64 * t.3 <= right + 0.1), "{shown:?}");
    let of = |w: &str| *shown.iter().find(|t| t.0 == w).unwrap();
    assert!(of("wrap ").4 != of("plain").4 && of("plain").2 > of("Before ").2);
    // A word with a link starting inside it stays whole.
    assert_eq!(of("in").1 + of("in").3, of("serted").1);

    // The caret before the control is where it starts, and Down goes past it.
    let caret = |v: &mut WordView, host: &mut FixedMeasurer| v.overlay(host).caret.map(|c| (c.1, c.2)).unwrap();
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 7)));
    let before = caret(&mut v, &mut host);
    assert!((before.0 - of("words ").1).abs() < 0.1, "{before:?}");
    v.move_caret(&mut host, Move::Down, false);
    assert!(v.selection().focus.path == Path::top(1) || v.selection().focus.offset > 7, "{:?}", v.selection());
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 7), focus: Pos::new(Path::top(0), 10) });
    let covered: f64 = v.overlay(&mut host).rects.iter().map(|r| r.3).sum();
    let drawn: f64 = shown.iter().filter(|t| long.contains(t.0) || t.0 == "plain").map(|t| t.3).sum();
    assert!(covered > drawn * 0.95, "{covered} of {drawn}");
}

#[test]
fn end_stops_before_a_line_break_inside_a_control() {
    let run = |t: &str| format!("<w:r>{t}</w:r>");
    let inside = run("<w:t>one</w:t><w:br/><w:t>two</w:t>");
    let body = format!("<w:p>{}<w:sdt><w:sdtContent>{inside}</w:sdtContent></w:sdt></w:p>", run("<w:t>é</w:t>"));
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    v.layout(&mut host);
    let top = |v: &mut WordView, host: &mut FixedMeasurer| v.overlay(host).caret.unwrap().2;
    let first = top(&mut v, &mut host);
    v.move_caret(&mut host, Move::LineEnd, false);
    assert_eq!((v.selection().focus.offset, top(&mut v, &mut host)), (2, first));
}

#[test]
fn a_selected_right_to_left_control_is_highlighted_on_all_its_lines() {
    let long = "מילים בתוך פקד ".repeat(20);
    let run = |t: &str| format!(r#"<w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let body = format!("<w:p><w:pPr><w:bidi/></w:pPr>{}<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt></w:p>", run("לפני "), run(&long));
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    let drawn: f64 = v.paint(&mut host, 0).items.iter().map(|i| if let Item::Text { w, .. } = i { *w } else { 0.0 }).sum();
    v.select_all();
    let covered: f64 = v.overlay(&mut host).rects.iter().map(|r| r.3).sum();
    assert!(covered > drawn * 0.95, "{covered} of {drawn}");
}

#[test]
fn block_content_control_flows_across_pages() {
    let content: String = (0..140).map(|i| format!("<w:p><w:r><w:t>Entry {i:03}</w:t></w:r></w:p>")).collect();
    let mut v = WordView::open(&block_control_doc(&doc_bytes(&["Before", "After"]), &content).to_bytes().unwrap()).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    assert!(v.page_count() > 1);
    let entries: Vec<_> = (0..v.page_count())
        .flat_map(|page| v.paint(&mut host, page).items)
        .filter_map(|i| match i {
            Item::Text { text, .. } if text.starts_with("Entry ") => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(entries, (0..140).map(|i| format!("Entry {i:03}")).collect::<Vec<_>>());
}

#[test]
fn block_content_control_continues_the_surrounding_list() {
    let mut original = WordView::open(&doc_bytes(&["Before", "After"])).unwrap();
    let list = crate::add_list(&mut original.doc, crate::ListKind::Numbers);
    crate::set_list(&mut original.doc, 0, Some((&list, 0)));
    crate::set_list(&mut original.doc, 1, Some((&list, 0)));
    let pkg = block_control_doc(
        &original.save().unwrap(),
        &format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{list}"/></w:numPr></w:pPr>
                <w:r><w:t>Inside</w:t></w:r></w:p>"#
        ),
    );
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let mut host = FixedMeasurer::default();
    let page = v.paint(&mut host, 0);
    let drawn: Vec<_> =
        page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
    assert_eq!(drawn, ["1.", "Before", "2.", "Inside", "3.", "After"]);
}

fn texts(v: &WordView) -> Vec<String> {
    v.blocks(StoryId::Body)
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => p.plain_text(),
            Block::Table(_) => "[table]".into(),
            Block::Raw { .. } => "[raw]".into(),
        })
        .collect()
}

/// The body's paragraphs as they read with tracked deletions left out.
fn shown(v: &WordView) -> Vec<String> {
    v.blocks(StoryId::Body)
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => p.runs().filter(|r| r.tracked.deleted.is_none()).map(|r| r.text.as_str()).collect(),
            _ => String::new(),
        })
        .collect()
}

#[test]
fn opens_lays_out_and_paints() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Hello world", "Second paragraph"])).unwrap();
    v.layout(&mut host);
    assert_eq!(v.page_count(), 1);
    let (w, h) = v.page_size(0);
    // A4 at 96 px per inch.
    assert!((w - 793.7).abs() < 1.0 && (h - 1122.5).abs() < 1.0, "{w} x {h}");
    let page = v.paint(&mut host, 0);
    let texts: Vec<&str> =
        page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
    assert_eq!(texts, vec!["Hello world", "Second paragraph"]);
    assert!(!v.new_styles().is_empty());
}

#[test]
fn paragraph_styles_render_without_reopening() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::blank(false);
    v.insert_text("Title");
    v.enter();
    v.insert_text("Body");
    v.set_selection(Selection::caret(Pos::start()));
    v.layout(&mut host);
    assert!(v.outline().is_empty());
    for (id, size, headings) in [("Heading1", 1600, 1), ("Heading2", 1300, 1), ("Title", 2800, 0), ("Normal", 1100, 0)] {
        v.set_style(id);
        v.layout(&mut host);
        let p = pos::para(v.current_blocks(), &Path::top(0)).unwrap();
        assert_eq!(crate::resolved_run(&v.doc, p, p.runs().next().unwrap()).size.unwrap().0, size, "{id}");
        assert_eq!(v.outline().len(), headings, "{id}");
        let mut page = v.paint(&mut host, 0);
        let mut reopened = WordView::open(&v.save().unwrap()).unwrap();
        reopened.layout(&mut host);
        let mut back = reopened.paint(&mut host, 0);
        assert_eq!(page.items.len(), back.items.len());
        for (a, b) in page.items.iter_mut().zip(&mut back.items) {
            if let (Item::Text { s: sa, .. }, Item::Text { s: sb, .. }) = (&mut *a, &mut *b) {
                assert_eq!(v.styles.get(office_engine::para::StyleId(*sa)), reopened.styles.get(office_engine::para::StyleId(*sb)), "{id}");
                *sa = 0;
                *sb = 0;
            }
            assert_eq!(a, b, "{id}");
        }
    }
}

#[test]
fn paragraph_styles_on_empty_paragraphs_and_unknown_styles() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::blank(false);
    v.layout(&mut host);
    v.set_style("Heading1");
    v.layout(&mut host);
    assert_eq!(v.outline(), vec![(String::new(), 0, Path::top(0))]);
    assert_eq!(v.extras.para_styles["Heading1"].keep_next, Some(true));
    v.undo();
    v.layout(&mut host);
    assert!(v.outline().is_empty());
    v.redo();
    v.layout(&mut host);
    assert_eq!(v.outline().len(), 1);
    let before = word(&v.doc).unwrap().styles.styles.clone();
    v.set_style("UnknownStyle");
    v.layout(&mut host);
    assert!(v.outline().is_empty());
    assert_eq!(word(&v.doc).unwrap().styles.styles, before);
    v.set_style("Heading1");
    v.layout(&mut host);
    assert_eq!(word(&v.doc).unwrap().styles.styles, before, "existing styles are not replaced or duplicated");
}

#[test]
fn style_nexts_cover_offered_and_unlisted_styles() {
    let v = WordView::blank(false);
    let nexts = v.style_nexts();
    assert_eq!(nexts.get("Heading1").map(String::as_str), Some("Normal"));
    assert_eq!(nexts.get("Quote").map(String::as_str), Some("Normal"));
    // A style that isn't a quick style still chains, as Enter would.
    let mut v = WordView::blank(false);
    let w = crate::word_mut(&mut v.doc);
    let mut body = w.styles.styles.iter().find(|s| s.kind == crate::StyleKind::Paragraph && s.default).unwrap().clone();
    body.id = "HeadingBody".into();
    body.name = "Heading Body".into();
    body.next = Some("Normal".into());
    body.default = false;
    body.quick = false;
    w.styles.styles.push(body);
    assert!(!v.style_options().iter().any(|o| o.style_id == "HeadingBody"));
    assert_eq!(v.style_nexts().get("HeadingBody").map(String::as_str), Some("Normal"));
}

#[test]
fn many_paragraphs_make_pages() {
    let mut host = FixedMeasurer::default();
    let lines: Vec<String> = (0..200).map(|i| format!("Paragraph number {i}")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut v = WordView::open(&doc_bytes(&refs)).unwrap();
    v.layout(&mut host);
    assert!(v.page_count() > 2, "{}", v.page_count());
    // Every paragraph is drawn on exactly one page.
    let mut seen = 0;
    for i in 0..v.page_count() {
        seen += v.paint(&mut host, i).items.iter().filter(|i| matches!(i, Item::Text { .. })).count();
    }
    assert_eq!(seen, 200);
}

#[test]
fn progressive_prefix_expands_to_the_same_document() {
    let mut host = FixedMeasurer::default();
    let lines: Vec<String> = (0..200).map(|i| format!("Paragraph number {i}")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut v = WordView::open(&doc_bytes(&refs)).unwrap();
    v.layout_prefix(&mut host, 100);
    let prefix_pages = v.page_count();
    assert!(prefix_pages > 0);
    let first = format!("{:?}", v.paint(&mut host, 0).items);
    v.layout_full(&mut host);
    assert!(v.page_count() > prefix_pages, "prefix {prefix_pages}, full {}", v.page_count());
    assert_eq!(first, format!("{:?}", v.paint(&mut host, 0).items), "the first settled page is unchanged");
}

#[test]
fn typing_enter_undo_and_save() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Hello"])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
    for c in [",", " ", "w", "o", "r", "l", "d"] {
        v.insert_text(c);
    }
    assert_eq!(texts(&v), vec!["Hello, world"]);
    v.enter();
    v.insert_text("Next");
    assert_eq!(texts(&v), vec!["Hello, world", "Next"]);
    assert!(v.is_dirty());
    v.undo();
    v.undo();
    assert_eq!(texts(&v), vec!["Hello, world"]);
    v.undo();
    assert_eq!(texts(&v), vec!["Hello,"]);
    v.redo();
    assert_eq!(texts(&v), vec!["Hello, world"]);
    let bytes = v.save().unwrap();
    let back = WordView::open(&bytes).unwrap();
    assert_eq!(texts(&back), vec!["Hello, world"]);
}

#[test]
fn caret_moves_and_overlay() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["abc", "defgh"])).unwrap();
    v.layout(&mut host);
    v.move_caret(&mut host, Move::Right, false);
    v.move_caret(&mut host, Move::Right, false);
    assert_eq!(v.selection().focus, Pos::new(Path::top(0), 2));
    v.move_caret(&mut host, Move::Down, false);
    assert_eq!(v.selection().focus.path, Path::top(1));
    v.move_caret(&mut host, Move::LineEnd, true);
    assert_eq!(v.selection().focus, Pos::new(Path::top(1), 5));
    let ov = v.overlay(&mut host);
    assert!(!ov.rects.is_empty());
    assert!(ov.caret.is_some());
    v.move_caret(&mut host, Move::DocStart, false);
    assert_eq!(v.selection().focus, Pos::new(Path::top(0), 0));
}

#[test]
fn focus_band_follows_the_caret_paragraph_across_pages() {
    let mut host = FixedMeasurer::default();
    let long = "A paragraph long enough to cross a page. ".repeat(400);
    let mut v = WordView::open(&doc_bytes(&[&long, "Last paragraph"])).unwrap();
    v.layout(&mut host);
    let bands = v.overlay(&mut host).paragraph;
    assert!(bands.len() > 1);
    assert!(bands.iter().all(|b| b.3 > 0.0 && b.4 > 0.0));
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    let ov = v.overlay(&mut host);
    assert_eq!(ov.paragraph.len(), 1);
    let (page, _, y, _, h) = ov.paragraph[0];
    let (caret_page, _, caret_y, _) = ov.caret.unwrap();
    assert_eq!(page, caret_page);
    assert!(caret_y >= y && caret_y <= y + h);
}

#[test]
fn clicking_places_the_caret() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Hello world"])).unwrap();
    v.layout(&mut host);
    let page = v.pages[0].clone();
    // Calibri 11 pt (default) is about 14.67 px: 7.33 px a character here.
    let x = page.body_x + 7.33 * 4.0 + 1.0;
    assert!(v.click(&mut host, 0, x, page.body_y + 5.0, false, 1));
    assert_eq!(v.selection().focus, Pos::new(Path::top(0), 4));
    v.click(&mut host, 0, x, page.body_y + 5.0, false, 2);
    assert_eq!(v.selection().ordered(), (Pos::new(Path::top(0), 0), Pos::new(Path::top(0), 5)));
}

#[test]
fn formatting_and_state() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Hello world"])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 5) });
    assert!(!v.state().bold);
    v.toggle(Toggle::Bold);
    assert!(v.state().bold);
    v.set_size(28);
    assert_eq!(v.state().size, Some(28));
    v.set_color("FF0000");
    assert_eq!(v.state().color.as_deref(), Some("FF0000"));
    v.align("center");
    assert_eq!(v.state().align, Some("center"));
    v.toggle(Toggle::Bold);
    assert!(!v.state().bold);
    // With a caret, formatting applies to what's typed next.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 11)));
    v.toggle(Toggle::Italic);
    v.insert_text("!");
    let Block::Paragraph(p) = &v.blocks(StoryId::Body)[0] else { panic!() };
    assert_eq!(p.runs().last().unwrap().text, "!");
    assert_eq!(p.runs().last().unwrap().props.italic, Some(true));
}

#[test]
fn page_breaks_tables_and_lists() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["one", "two"])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
    v.page_break();
    v.layout(&mut host);
    assert_eq!(v.page_count(), 2);
    v.undo();
    v.layout(&mut host);
    assert_eq!(v.page_count(), 1);

    v.set_selection(Selection::caret(Pos::new(Path::top(1), 3)));
    v.insert_table(2, 3);
    assert_eq!(texts(&v), vec!["one", "two", "[table]", ""]);
    assert_eq!(v.state().table.as_ref().map(|t| (t.rows, t.columns)), Some((2, 3)));
    v.insert_text("cell");
    v.tab(false);
    v.insert_text("next");
    v.table_op(super::commands::TableOp::InsertRow { below: true });
    assert_eq!(v.state().table.as_ref().map(|t| t.rows), Some(3));
    v.layout(&mut host);
    let items = v.paint(&mut host, 0).items;
    assert!(items.iter().any(|i| matches!(i, Item::Line { .. })), "table borders drawn");

    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.list(Some(crate::ListKind::Numbers));
    assert_eq!(v.state().list.as_deref(), Some("numbered"));
    v.layout(&mut host);
    let items = v.paint(&mut host, 0).items;
    assert!(items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "1.")), "{items:?}");
    let bytes = v.save().unwrap();
    let mut back = WordView::open(&bytes).unwrap();
    back.layout(&mut host);
    assert_eq!(back.state().list.as_deref(), Some("numbered"));
    assert!(back.paint(&mut host, 0).items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "1.")));
}

#[test]
fn list_enter_continues_labels_and_undoes() {
    for (kind, labels) in [(crate::ListKind::Numbers, vec!["1.", "2.", "3."]), (crate::ListKind::Bullets, vec!["•", "•", "•"])] {
        let mut host = FixedMeasurer::default();
        let mut v = WordView::open(&doc_bytes(&["one"])).unwrap();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
        v.list(Some(kind));
        v = WordView::open(&v.save().unwrap()).unwrap();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
        for text in ["two", "three"] {
            v.enter();
            v.insert_text(text);
        }
        v.layout(&mut host);
        for (i, label) in labels.iter().enumerate() {
            assert_eq!(v.labels.get(&Path::top(i as u32)).map(String::as_str), Some(*label));
        }
        let expected: Vec<_> = labels.iter().map(|s| Some(s.to_string())).collect();
        assert_eq!(crate::list_labels(&v.doc), expected);
        let back = WordView::open(&v.save().unwrap()).unwrap();
        assert_eq!(crate::list_labels(&back.doc), expected);
        v.undo();
        v.undo();
        assert_eq!(texts(&v), vec!["one", "two"]);
        v.redo();
        assert_eq!(crate::list_labels(&v.doc), expected);
    }
}

#[test]
fn leaving_a_saved_list_restores_its_base_style() {
    let mut v = WordView::open(&doc_bytes(&[""])).unwrap();
    v.list(Some(crate::ListKind::Numbers));
    v = WordView::open(&v.save().unwrap()).unwrap();
    v.enter();
    let p = pos::para(v.blocks(StoryId::Body), &Path::top(0)).unwrap();
    assert_eq!(p.props.style.as_deref(), Some("Normal"));
    let props = word(&v.doc).unwrap().styles.resolve_para(&p.props);
    assert!(props.indent_start.is_none_or(|e| e.0 == 0));
    assert!(props.indent_first_line.is_none_or(|e| e.0 == 0));
    v.undo();
    assert_eq!(v.state().list.as_deref(), Some("numbered"));
    v.redo();
    v.enter();
    let back = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(crate::list_labels(&back.doc), vec![None, None]);
}

#[test]
fn leaving_lists_resets_indent_and_is_undoable() {
    use office_core::units::Emu;
    use office_core::xml::{ns, Element};
    for kind in [crate::ListKind::Numbers, crate::ListKind::Bullets] {
        for exit in 0..3 {
            let mut v = WordView::open(&doc_bytes(&[if exit == 0 { "" } else { "item" }])).unwrap();
            v.list(Some(kind));
            let path = Path::top(0);
            let mut listed = pos::para(v.blocks(StoryId::Body), &path).unwrap().clone();
            listed.props.indent_start = Some(Emu::from_twips(720));
            listed.props.indent_first_line = Some(Emu::from_twips(-360));
            let mut origin = listed.origin.get().unwrap().clone();
            origin.child_or_insert(ns::W, "pPr").push(Element::new(ns::W, "ind").with_attr(ns::W, "left", "720").with_attr(
                ns::W,
                "hanging",
                "360",
            ));
            listed.origin = office_core::model::Origin::new(origin);
            v.blocks_mut(StoryId::Body)[0] = Block::Paragraph(listed.clone());
            match exit {
                0 => v.enter(),
                1 => v.list(Some(kind)),
                _ => v.backspace(false),
            }
            let normal = pos::para(v.blocks(StoryId::Body), &path).unwrap().clone();
            assert_eq!(crate::list_labels(&v.doc), vec![None]);
            assert_eq!(normal.props.indent_start, None);
            assert_eq!(normal.props.indent_first_line, None);
            assert_eq!(normal.props.style, None);
            v.undo();
            let restored = pos::para(v.blocks(StoryId::Body), &path).unwrap();
            assert_eq!(restored.props, listed.props);
            assert_eq!(crate::list_of(&v.doc, restored), crate::list_of(&v.doc, &listed));
            v.redo();
            v.set_selection(Selection::caret(Pos::new(path, if exit == 0 { 0 } else { 4 })));
            v.enter();
            v.insert_text("normal");
            let back = WordView::open(&v.save().unwrap()).unwrap();
            assert_eq!(crate::list_labels(&back.doc), vec![None, None]);
            for block in back.blocks(StoryId::Body) {
                let Block::Paragraph(p) = block else { panic!("paragraph") };
                assert_eq!(p.props.indent_start, None);
                assert_eq!(p.props.indent_first_line, None);
            }
        }
    }
}

#[test]
fn headers_with_page_numbers() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["body"])).unwrap();
    v.layout(&mut host);
    assert!(v.edit_header_footer(0, crate::StoryKind::Footer));
    v.insert_text("Page ");
    v.insert_page_field("PAGE_X_OF_Y");
    v.exit_header_footer();
    v.layout(&mut host);
    let items = v.paint(&mut host, 0).items;
    let footer: String = items
        .iter()
        .filter_map(|i| if let Item::Group { items, .. } = i { Some(items) } else { None })
        .flatten()
        .filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None })
        .collect();
    assert_eq!(footer, "Page 1 of 1");
    let bytes = v.save().unwrap();
    let mut back = WordView::open(&bytes).unwrap();
    back.layout(&mut host);
    assert!(back.pages[0].footer.is_some());
}

#[test]
fn find_and_replace() {
    let mut v = WordView::open(&doc_bytes(&["the cat sat", "a cat"])).unwrap();
    let m = v.find("cat", false, false);
    assert_eq!(m.len(), 2);
    v.replace(&m, "dog");
    assert_eq!(texts(&v), vec!["the dog sat", "a dog"]);
    v.undo();
    assert_eq!(texts(&v), vec!["the cat sat", "a cat"]);
    assert_eq!(v.find("CAT", true, false).len(), 0);
    assert_eq!(v.find("ca", false, true).len(), 0);
}

#[test]
fn copy_and_paste_keep_formatting() {
    let mut doc = Document::new(Kind::Word);
    let mut p = Paragraph::text("plain ");
    p.content.push(office_core::model::Inline::Text(Run::new("bold").with_props(RunProps { bold: Some(true), ..Default::default() })));
    doc.body = Body::Flow { blocks: vec![Block::Paragraph(p), Block::Paragraph(Paragraph::text("end"))] };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut v = WordView::open(&bytes).unwrap();
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 10) });
    let (text, json) = v.copy();
    assert_eq!(text, "plain bold");
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 3)));
    v.paste(&text, Some(&json));
    assert_eq!(texts(&v)[1], "endplain bold");
    let Block::Paragraph(p) = &v.blocks(StoryId::Body)[1] else { panic!() };
    assert_eq!(p.runs().last().unwrap().props.bold, Some(true));
}

/// Laying out only what changed must give the same pages as laying out everything.
#[test]
fn incremental_layout_matches_full_layout() {
    let mut host = FixedMeasurer::default();
    let lines: Vec<String> =
        (0..120).map(|i| format!("Paragraph {i} with some words to wrap across the line when it gets long enough")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut v = WordView::open(&doc_bytes(&refs)).unwrap();
    v.layout(&mut host);
    // A fixed sequence of edits of every kind: typing, Enter, deleting across paragraphs,
    // a table, a page break, a list, undo and redo.
    let mut seed = 7u64;
    let mut rand = |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n.max(1)
    };
    for step in 0..60 {
        let n = v.blocks(StoryId::Body).len() as u64;
        let b = rand(n) as u32;
        let len = match &v.blocks(StoryId::Body)[b as usize] {
            Block::Paragraph(p) => office_engine::text::len(p),
            _ => 0,
        };
        let at = Pos::new(Path::top(b), rand(len as u64 + 1) as u32);
        if !matches!(v.blocks(StoryId::Body)[b as usize], Block::Paragraph(_)) {
            continue;
        }
        v.set_selection(Selection::caret(at.clone()));
        match rand(9) {
            0..=2 => v.insert_text("typed text "),
            3 => v.enter(),
            4 => v.backspace(false),
            5 => {
                let to = Pos::new(Path::top((b + 2).min(n as u32 - 1)), 0);
                if matches!(v.blocks(StoryId::Body)[to.path.block() as usize], Block::Paragraph(_)) {
                    v.set_selection(Selection { anchor: at, focus: to });
                    v.backspace(false);
                }
            }
            6 => v.page_break(),
            7 => {
                v.undo();
            }
            _ => {
                v.redo();
            }
        }
        if step == 20 {
            v.insert_table(2, 2);
        }
        if step == 30 {
            v.list(Some(crate::ListKind::Numbers));
        }
        v.layout(&mut host);
        let mut fresh = WordView::from_document(v.doc.clone());
        fresh.layout(&mut host);
        assert_eq!(v.page_count(), fresh.page_count(), "page count after step {step}");
        for page in 0..v.page_count() {
            let a = serde_json::to_string(&v.paint(&mut host, page).items).unwrap();
            let b = serde_json::to_string(&fresh.paint(&mut host, page).items).unwrap();
            assert!(a == b, "page {page} differs after step {step}");
        }
    }
}

#[test]
fn typing_a_list_marker_starts_a_list() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["", ""])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    for c in ["-", " ", "a"] {
        v.insert_text(c);
    }
    assert_eq!(texts(&v)[0], "a");
    assert_eq!(v.state().list.as_deref(), Some("bullet"));
    v.undo();
    v.undo();
    assert_eq!(texts(&v)[0], "- ");
    assert_eq!(v.state().list, None);
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    for c in ["1", ")", " "] {
        v.insert_text(c);
    }
    assert_eq!(texts(&v)[1], "");
    assert_eq!(v.state().list.as_deref(), Some("numbered"));
    // Mid-paragraph, a dash and a space are only text.
    v.insert_text("x");
    v.insert_text("-");
    v.insert_text(" ");
    assert_eq!(texts(&v)[1], "x- ");
}

#[test]
fn a_workbook_named_docx_is_an_error_not_a_crash() {
    // The app picks the editor by extension; the view once panicked on a workbook's body.
    let book = Compiler::new().write(&Document::new(Kind::Sheets), Kind::Sheets).unwrap();
    let e = WordView::open(&book).err().expect("a workbook isn't a Word document");
    assert_eq!(e.to_string(), "this is an Excel workbook, not a Word document");
}

/// A Word file whose body is `body` (Word markup), as Word would have saved it.
fn markup_bytes(body: &str) -> Vec<u8> {
    let bytes = doc_bytes(&[]);
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let text = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let text = text.replacen("<w:body>", &format!("<w:body>{body}"), 1);
    pkg.replace("word/document.xml", text.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

fn saved_body(v: &mut WordView) -> String {
    let bytes = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
}

/// The page's text items: (text, x, width, right to left).
fn text_items(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<(String, f64, f64, bool)> {
    v.paint(host, 0)
        .items
        .into_iter()
        .filter_map(|i| if let Item::Text { text, x, w, rtl, .. } = i { Some((text, x, w, rtl)) } else { None })
        .collect()
}

#[test]
fn hebrew_typed_into_an_empty_paragraph_makes_it_right_to_left() {
    use office_core::model::Align;
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&[""])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    for c in ["ש", "ל", "ו", "ם"] {
        v.insert_text(c);
    }
    let para = |v: &WordView| match &v.blocks(StoryId::Body)[0] {
        Block::Paragraph(p) => p.clone(),
        _ => unreachable!(),
    };
    assert_eq!(para(&v).props.rtl, Some(true));
    let st = v.state();
    assert!(st.rtl);
    assert_eq!(st.align, Some("right"));
    // Drawn right to left against the right margin.
    let (w, _) = v.page_size(0);
    let items = text_items(&mut v, &mut host);
    assert_eq!(items.len(), 1, "{items:?}");
    let (text, x, width, rtl) = &items[0];
    assert!(text == "שלום" && *rtl && x + width > w / 2.0 && (w - (x + width) - 96.0).abs() < 2.0, "{items:?} on {w}");

    // The arrows swap: left goes on through the text.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.move_caret(&mut host, Move::Left, false);
    assert_eq!(v.selection().focus.offset, 2);
    v.move_caret(&mut host, Move::Right, false);
    assert_eq!(v.selection().focus.offset, 0);

    // Word's left and right mean start and end: aligned right on the page is "left".
    v.align("left");
    assert_eq!((para(&v).props.align, v.state().align), (Some(Align::Right), Some("left")));
    let body = saved_body(&mut v);
    assert!(body.contains("<w:bidi/>") && body.contains(r#"<w:jc w:val="right"/>"#), "{body}");
    v.align("right");
    assert_eq!((para(&v).props.align, v.state().align), (Some(Align::Left), Some("right")));

    // Back to left to right: the direction goes, and the paragraph's start is the left again.
    v.set_direction(false);
    assert_eq!(para(&v).props.rtl, None);
    assert_eq!(v.state().align, Some("left"));
    // Typed English doesn't turn an empty paragraph right to left.
    v.enter();
    v.insert_text("a");
    assert_eq!(para(&v).props.rtl, None);
}

#[test]
fn right_to_left_documents_from_word() {
    let mut host = FixedMeasurer::default();
    // Word's markup: a right-to-left paragraph of a Hebrew run with complex-script size and bold,
    // an English run, and a right-to-left table.
    let body = r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/><w:sz w:val="20"/><w:szCs w:val="40"/><w:bCs/></w:rPr><w:t xml:space="preserve">אבג </w:t></w:r><w:r><w:rPr><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr><w:t>abc</w:t></w:r></w:p><w:tbl><w:tblPr><w:bidiVisual/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>first</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>second</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.layout(&mut host);
    let items = text_items(&mut v, &mut host);
    let find = |t: &str| items.iter().find(|i| i.0 == t).unwrap_or_else(|| panic!("{t} in {items:?}")).clone();
    let (hebrew, english) = (find("אבג "), find("abc"));
    // The Hebrew is twice the size (20 pt against 10) and starts the line at the right; the
    // English follows to its left.
    assert!(hebrew.3 && !english.3);
    // (Three letters and a space, which is half a letter wide.)
    assert!((hebrew.2 / 3.5 - 2.0 * (english.2 / 3.0)).abs() < 0.01 * hebrew.2, "{hebrew:?} {english:?}");
    assert!((english.1 + english.2 - hebrew.1).abs() < 0.05, "{english:?} left of {hebrew:?}");
    // The table's first column is at the right.
    let (first, second) = (find("first"), find("second"));
    assert!(first.1 > second.1, "{first:?} {second:?}");
    // Saving leaves the Hebrew run's formatting as it was.
    let body = saved_body(&mut v);
    assert!(body.contains(r#"<w:szCs w:val="40"/>"#) && body.contains("<w:rtl/>") && body.contains("<w:bidiVisual/>"), "{body}");
}

#[test]
fn paragraph_and_text_shading_and_borders_as_word_draws_them() {
    let mut host = FixedMeasurer::default();
    let sides =
        ["top", "left", "bottom", "right"].map(|s| format!(r#"<w:{s} w:val="single" w:sz="6" w:space="5" w:color="auto"/>"#)).concat();
    let boxed = format!(r#"<w:pBdr>{sides}</w:pBdr><w:spacing w:after="150"/><w:ind w:left="300"/>"#);
    let p =
        |ppr: &str, rpr: &str, text: &str| format!(r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t>{text}</w:t></w:r></w:p>"#);
    let navy = r#"<w:shd w:val="clear" w:color="auto" w:fill="002060"/>"#;
    let body = [
        p(&boxed, "", "one"),
        p(&boxed, "", "two"),
        p(navy, r#"<w:color w:val="FFFFFF"/>"#, "title"),
        p(
            "",
            r#"<w:bdr w:val="single" w:sz="4" w:space="0" w:color="FF0000"/><w:shd w:val="clear" w:color="auto" w:fill="FFE599"/>"#,
            "note",
        ),
    ]
    .concat();
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    let items = v.paint(&mut host, 0).items;
    let text = |t: &str| {
        items.iter().find_map(|i| match i {
            Item::Text { x, y, w, s, text, .. } if text == t => Some((*x, *y, *w, *s)),
            _ => None,
        })
    };
    let lines: Vec<(f64, f64, f64, f64)> = items
        .iter()
        .filter_map(|i| match i {
            Item::Line { x1, y1, x2, y2, color, .. } if color == "#000000" => Some((*x1, *y1, *x2, *y2)),
            _ => None,
        })
        .collect();
    let (one, two, title, note) = (text("one").unwrap(), text("two").unwrap(), text("title").unwrap(), text("note").unwrap());
    // The two paragraphs share a box: one line above, one below, and sides that meet in between.
    let across: Vec<_> = lines.iter().filter(|l| l.1 == l.3).collect();
    let down: Vec<_> = lines.iter().filter(|l| l.0 == l.2).collect();
    assert_eq!((across.len(), down.len()), (2, 4), "{lines:?}");
    assert!(across[0].1 < one.1 && across[1].1 > two.1);
    assert!((down[0].3 - down[2].1).abs() < 0.02, "{down:?}");
    // Word's distance from the text to the middle of the line: 1.44 pt, the space, half the line.
    let gap = (1.44 + 5.0 + 0.375) * 96.0 / 72.0;
    assert!((one.0 - down[0].0 - gap).abs() < 0.02, "{} {}", one.0, down[0].0);
    let Some(Item::Rect { x, y, h, .. }) = items.iter().find(|i| matches!(i, Item::Rect { fill: Some(f), .. } if f == "#002060")) else {
        panic!("no shading: {items:?}")
    };
    assert!((title.0 - x - 1.92).abs() < 0.02 && *y < title.1 && y + h > title.1);
    assert!((y - across[1].1 - 10.5).abs() < 0.02, "the space after the box is outside it: {y} {}", across[1].1);
    // Text's own shading and box.
    let shade = items.iter().find_map(|i| match i {
        Item::Rect { x, w, fill: Some(f), .. } if f == "#ffe599" => Some((*x, *w)),
        _ => None,
    });
    assert_eq!(shade, Some((note.0, note.2)));
    let red: Vec<_> = items.iter().filter(|i| matches!(i, Item::Line { color, .. } if color == "#ff0000")).collect();
    assert_eq!(red.len(), 4);
    assert_eq!(saved_body(&mut v).matches("w:pBdr>").count(), 4);

    // Rules only between paragraphs, and a box a page cuts, which is closed on both.
    let between = r#"<w:pBdr><w:between w:val="single" w:sz="4" w:space="1" w:color="auto"/></w:pBdr>"#;
    let long = "word ".repeat(9000);
    let mut v = WordView::open(&markup_bytes(&[p(between, "", "a"), p(between, "", "b"), p("", "", "c")].concat())).unwrap();
    let mut across = |v: &mut WordView, page: usize| {
        let mut ys: Vec<f64> = Vec::new();
        for i in v.paint(&mut host, page).items {
            if let Item::Line { y1, y2, .. } = i {
                if y1 == y2 {
                    ys.push(y1);
                }
            }
        }
        ys
    };
    assert_eq!(across(&mut v, 0).len(), 1);
    let mut v = WordView::open(&markup_bytes(&p(&boxed, "", &long))).unwrap();
    assert_eq!((across(&mut v, 0).len(), across(&mut v, 1).len()), (2, 2));
}

#[test]
fn automatic_text_is_white_on_dark_colors_as_in_word() {
    let mut host = FixedMeasurer::default();
    let shd = |fill: &str| format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#);
    let p =
        |ppr: &str, rpr: &str, text: &str| format!(r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t>{text}</w:t></w:r></w:p>"#);
    let cell = |fill: &str, content: String| format!("<w:tc><w:tcPr>{}</w:tcPr>{content}</w:tc>", shd(fill));
    let grid = |cells: String| {
        format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{cells}</w:tr></w:tbl>"#
        )
    };
    // 80% black turns text white and 75% doesn't; pure red is light enough for black text.
    let body = [
        p(&shd("002060"), "", "band"),
        p("", "", "plain"),
        p(&shd("002060"), &shd("FFFFFF"), "patch"),
        p("", &shd("002060"), "run"),
        p(&shd("002060"), r#"<w:color w:val="FF0000"/>"#, "own"),
        grid(cell("333333", p("", "", "eighty")) + &cell("404040", p("", "", "less")) + &cell("FF0000", p("", "", "red"))),
        grid(cell(
            "1F3864",
            p(&shd("FFFFFF"), "", "light") + &p("", "", "cell") + &grid(format!("<w:tc>{}</w:tc>", p("", "", "in"))) + "<w:p/>",
        )),
    ]
    .concat();
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    let items = v.paint(&mut host, 0).items;
    let styles = v.new_styles();
    let color = |t: &str| {
        let style = items.iter().find_map(|i| match i {
            Item::Text { s, text, .. } if text == t => Some(*s),
            _ => None,
        });
        styles[style.unwrap_or_else(|| panic!("{t} isn't drawn")) as usize].color.as_str()
    };
    for t in ["band", "run", "eighty", "cell", "in"] {
        assert_eq!(color(t), "#ffffff", "{t}");
    }
    for t in ["plain", "patch", "less", "red", "light"] {
        assert_eq!(color(t), "#000000", "{t}");
    }
    assert_eq!(color("own"), "#ff0000");
}

#[test]
fn cells_show_their_pattern_shading_and_diagonal_lines() {
    let mut host = FixedMeasurer::default();
    let body = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcBorders><w:tl2br w:val="single" w:sz="8" w:color="FF0000"/></w:tcBorders><w:shd w:val="pct25" w:color="FFFF00" w:fill="auto"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    let items = v.paint(&mut host, 0).items;
    let Some(Item::Rect { x, y, w, h, .. }) = items.iter().find(|i| matches!(i, Item::Rect { fill: Some(f), .. } if f == "#ffffbf")) else {
        panic!("no fill: {items:?}")
    };
    let Some(Item::Line { x1, y1, x2, y2, .. }) = items.iter().find(|i| matches!(i, Item::Line { color, .. } if color == "#ff0000")) else {
        panic!("no diagonal: {items:?}")
    };
    assert!((x1 - x).abs() + (y1 - y).abs() + (x2 - x - w).abs() + (y2 - y - h).abs() < 0.1, "{items:?}");
    // Reading a pattern as a color doesn't rewrite it.
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 0, 0, 0]), 0)));
    v.insert_text("typed");
    let saved = saved_body(&mut v);
    assert!(saved.contains(r#"<w:shd w:val="pct25" w:color="FFFF00" w:fill="auto"/>"#) && saved.contains("typed"), "{saved}");
}

#[test]
fn a_runs_own_complex_script_size_beats_its_styles() {
    let mut host = FixedMeasurer::default();
    // A character style with a big complex-script size; one run sets its own, equal to its
    // other size (10 pt), as Word writes it.
    let style = r#"<w:style w:type="character" w:styleId="Big"><w:name w:val="Big"/><w:rPr><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr></w:style>"#;
    let body = r#"<w:p><w:r><w:rPr><w:rStyle w:val="Big"/></w:rPr><w:t>אב</w:t></w:r></w:p><w:p><w:r><w:rPr><w:rStyle w:val="Big"/><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr><w:t>גד</w:t></w:r></w:p>"#;
    let mut pkg = office_core::opc::Package::read(&markup_bytes(body)).unwrap();
    let styles = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    pkg.replace("word/styles.xml", styles.replacen("</w:styles>", &format!("{style}</w:styles>"), 1).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    let items = text_items(&mut v, &mut host);
    let width = |t: &str| items.iter().find(|i| i.0 == t).unwrap_or_else(|| panic!("{t} in {items:?}")).2;
    // 20 pt and 10 pt: two letters of 26.67 and 13.33 px.
    assert!((width("אב") - 2.0 * width("גד")).abs() < 0.05, "{items:?}");
}

#[test]
fn pasting_lines_into_an_empty_paragraph_leaves_their_direction() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&[""])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.paste("שלום\nworld wide", None);
    let rtl: Vec<Option<bool>> = v
        .blocks(StoryId::Body)
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => p.props.rtl,
            _ => None,
        })
        .collect();
    assert_eq!(rtl, vec![None, None]);
}

/// The accents from LibreOffice's `math-accents.docx` (CORPUS-008), in one inline equation.
const MATH_ACCENTS: &str = r#"<w:p><w:r><w:rPr></w:rPr></w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:acc><m:accPr><m:chr m:val="&#x301;"/></m:accPr><m:e><m:r><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t xml:space="preserve">a</m:t></m:r></m:e></m:acc><m:acc><m:accPr><m:chr m:val="&#x2D9;"/></m:accPr><m:e><m:r><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t xml:space="preserve">a</m:t></m:r></m:e></m:acc><m:bar><m:barPr><m:pos m:val="bot"/></m:barPr><m:e><m:r><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t xml:space="preserve">a</m:t></m:r></m:e></m:bar></m:oMath></w:p>"#;

fn painted_text(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    for page in 0..v.page_count() {
        for i in v.paint(host, page).items {
            if let Item::Text { text, s, .. } = i {
                out.push((text, s));
            }
        }
    }
    out
}

/// Each equation drawn on the pages: its box (x, y, width, height) and how many paths it has.
fn painted_equations(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<([f64; 4], usize)> {
    let mut out = Vec::new();
    for page in 0..v.page_count() {
        for i in v.paint(host, page).items {
            if let Item::Group { x, y, w, h, items, .. } = i {
                let paths = items.iter().filter(|p| matches!(p, Item::Path { ink: true, .. })).count();
                if paths > 0 {
                    out.push(([x, y, w, h], paths));
                }
            }
        }
    }
    out
}

#[test]
fn office_math_equations_are_drawn_and_survive_saving() {
    math_font();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&markup_bytes(MATH_ACCENTS)).unwrap();
    for _ in 0..2 {
        v.layout(&mut host);
        // Built-up math, drawn as the math font's outlines rather than as text.
        assert!(painted_text(&mut v, &mut host).is_empty());
        let eqs = painted_equations(&mut v, &mut host);
        assert_eq!(eqs.len(), 1, "{eqs:?}");
        assert!(eqs[0].0[2] > 10.0 && eqs[0].0[3] > 10.0, "{eqs:?}");
        let body = saved_body(&mut v);
        assert_eq!(body.matches("<m:acc>").count(), 2, "{body}");
        assert!(body.contains("<m:bar>"), "{body}");
        v = WordView::open(&v.save().unwrap()).unwrap();
    }
}

#[test]
fn tracked_text_and_characters_the_math_font_lacks_show_in_equations() {
    math_font();
    let m = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let body = format!(r#"<w:p><m:oMath xmlns:m="{m}"><m:r><w:ins w:id="1" w:author="A"><m:t>v=距离</m:t></w:ins></m:r></m:oMath></w:p>"#);
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    let mut host = FixedMeasurer::default();
    let page = v.paint(&mut host, 0);
    let Some(Item::Group { items, w, .. }) = page.items.iter().find(|i| matches!(i, Item::Group { .. })) else { panic!("an equation") };
    let text: Vec<&str> = items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
    assert_eq!(text, ["距", "离"]);
    assert!(*w > 40.0, "{w}");
}

#[test]
fn equations_show_as_text_until_the_math_font_arrives() {
    let eq = office_core::xml::parse_element(&format!(
        r#"<m:oMath xmlns:m="{}"><m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath>"#,
        office_core::xml::ns::M
    ))
    .unwrap();
    // The linear form shown meanwhile.
    assert_eq!(super::math::linear(&eq), "x²");
}

#[test]
fn display_equations_and_equations_in_content_controls_are_drawn() {
    math_font();
    let mut host = FixedMeasurer::default();
    let m = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let body = format!(
        r#"<w:p><m:oMathPara xmlns:m="{m}"><m:oMath><m:r><m:t>E=m</m:t></m:r><m:sSup><m:e><m:r><m:t>c</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath></m:oMathPara></w:p><w:p><w:sdt><w:sdtContent><m:oMath xmlns:m="{m}"><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>x</m:t></m:r></m:den></m:f></m:oMath></w:sdtContent></w:sdt></w:p>"#
    );
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    v.layout(&mut host);
    assert!(painted_text(&mut v, &mut host).is_empty());
    let eqs = painted_equations(&mut v, &mut host);
    assert_eq!(eqs.len(), 2, "{eqs:?}");
    // The display equation is centred on its line; the inline fraction starts the next.
    let page = v.pages[0].clone();
    let [x, _, w, _] = eqs[0].0;
    // The test document's margins are even, so the body's middle is the page's.
    assert!((x + w / 2.0 - page.width / 2.0).abs() < 1.0, "{eqs:?} {page:?}");
    assert!((eqs[1].0[0] - page.body_x).abs() < 0.5, "{eqs:?}");
    // A fraction stacks: its box is taller than a line of 16 px text.
    assert!(eqs[1].0[3] > 16.0, "{eqs:?}");
}

#[test]
fn a_display_equation_keeps_its_own_justification() {
    math_font();
    let mut host = FixedMeasurer::default();
    let m = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let body = format!(
        r#"<w:p><m:oMathPara xmlns:m="{m}"><m:oMathParaPr><m:jc m:val="left"/></m:oMathParaPr><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara></w:p>"#
    );
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    assert!(v.has_math());
    v.layout(&mut host);
    let eqs = painted_equations(&mut v, &mut host);
    assert!((eqs[0].0[0] - v.pages[0].body_x).abs() < 0.5, "{eqs:?}");
}

#[test]
fn original_corpus_math_accents_are_drawn() {
    let Some(dir) = std::env::var_os("CORPUS_FILES") else { return };
    let bytes = std::fs::read(std::path::Path::new(&dir).join("lo-math-accents.docx")).unwrap();
    math_font();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    v.layout(&mut host);
    assert!(!painted_equations(&mut v, &mut host).is_empty());
}

#[test]
fn text_under_a_phonetic_guide_shows_at_its_own_size() {
    let run = |size: u32, t: &str| format!(r#"<w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{t}</w:t></w:r>"#);
    let guide = run(12, "とう");
    let plain = format!("<w:p><w:r><w:t>駅</w:t></w:r><w:r><w:ruby><w:rt>{guide}</w:rt><w:rubyBase><w:r><w:t>東京</w:t></w:r></w:rubyBase></w:ruby></w:r></w:p>");
    let sized = format!(
        "<w:p>{}<w:r><w:ruby><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby></w:r></w:p>",
        run(24, "駅"),
        guide,
        run(24, "東京")
    );
    for body in [plain, sized] {
        let mut v = WordView::open(&markup_bytes(&body)).unwrap();
        let mut host = FixedMeasurer::default();
        v.layout(&mut host);
        let height = v.sections[0].flow.height;
        let items = v.paint(&mut host, 0).items;
        let shown: Vec<(&str, u32, f64, f64, f64)> = items
            .iter()
            .filter_map(|i| if let Item::Text { text, s, x, y, w, .. } = i { Some((text.as_str(), *s, *x, *y, *w)) } else { None })
            .collect();
        let [(a, sa, ..), (b, sb, bx, by, bw), (drawn, sg, gx, gy, gw)] = shown[..] else { panic!("{shown:?}") };
        assert_eq!([(a, sa), (b, sb)], [("駅", sa), ("東京", sa)]);
        // The guide is small, centered over the text it's for, and the line makes room for it.
        assert_eq!(drawn, "とう");
        assert_ne!(sg, sb);
        assert!(gw < bw && ((gx + gw / 2.0) - (bx + bw / 2.0)).abs() < 0.02, "{shown:?}");
        assert!(gy < by - 10.0 && gy > 0.0, "{shown:?}");
        let mut bare = WordView::open(&markup_bytes(&body.replace(&format!("<w:rt>{guide}</w:rt>"), ""))).unwrap();
        bare.layout(&mut host);
        assert!(height > bare.sections[0].flow.height);
    }
}

#[test]
fn a_phonetic_guide_goes_where_its_alignment_says() {
    let run = |size: u32, t: &str| format!(r#"<w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{t}</w:t></w:r>"#);
    let shown = |align: &str, guide: &str, base: &str| -> Vec<(String, f64, f64, f64)> {
        let ruby = format!(
            r#"<w:ruby><w:rubyPr><w:rubyAlign w:val="{align}"/></w:rubyPr><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby>"#,
            run(12, guide),
            run(24, base)
        );
        let body = format!("<w:p>{}<w:r>{ruby}</w:r>{}</w:p>", run(24, "駅"), run(24, "前"));
        let mut v = WordView::open(&markup_bytes(&body)).unwrap();
        let mut host = FixedMeasurer::default();
        let items = v.paint(&mut host, 0).items;
        items.into_iter().filter_map(|i| if let Item::Text { text, x, w, y, .. } = i { Some((text, x, x + w, y)) } else { None }).collect()
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.05, "{a} {b}");
    for align in ["left", "right", "center", "distributeLetter", "distributeSpace"] {
        let all = shown(align, "とう", "東京都");
        let (base, next) = (all[1].clone(), all[all.len() - 1].clone());
        let guide = &all[2..all.len() - 1];
        let (from, to) = (guide[0].1 - base.1, base.2 - guide[guide.len() - 1].2);
        assert_eq!(
            (base.0.as_str(), next.0.as_str(), guide.len()),
            ("東京都", "前", if align.starts_with('d') { 2 } else { 1 }),
            "{align}"
        );
        near(base.2, next.1);
        match align {
            "left" | "distributeLetter" => near(from, 0.0),
            _ => assert!(from > 3.9, "{align}: {from}"),
        }
        match align {
            "right" | "distributeLetter" => near(to, 0.0),
            "left" => assert!(to > 4.0),
            _ => near(from, to),
        }
        if align == "distributeSpace" {
            near(guide[1].1 - guide[0].2, from * 2.0);
        }
    }
    // One wider than its text makes room for itself, with the text in the middle.
    let all = shown("center", "とうきょうとちょう", "都");
    near(all[2].1 - all[0].2, 0.0);
    near(all[3].1, all[2].2);
    near(all[1].1 - all[2].1, all[2].2 - all[1].2);
}

#[test]
fn text_has_words_shadow_and_glow() {
    let w14 = r#"xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml""#;
    let run = |effects: &str| format!("<w:p><w:r><w:rPr><w:outline/>{effects}</w:rPr><w:t>Hollow</w:t></w:r></w:p>");
    let shadow = format!(
        r#"<w14:shadow {w14} w14:blurRad="38100" w14:dist="19050" w14:dir="5400000" w14:sx="100000" w14:sy="100000"><w14:srgbClr w14:val="000000"><w14:alpha w14:val="60000"/></w14:srgbClr></w14:shadow>"#
    );
    let glow = format!(r#"<w14:glow {w14} w14:rad="63500"><w14:schemeClr w14:val="accent1"/></w14:glow>"#);
    let none = format!(r#"<w14:shadow {w14} w14:blurRad="0" w14:dist="0" w14:dir="0"><w14:srgbClr w14:val="000000"/></w14:shadow>"#);
    let style = |effects: &str| {
        let mut v = WordView::open(&markup_bytes(&run(effects))).unwrap();
        let mut host = FixedMeasurer::default();
        let items = v.paint(&mut host, 0).items;
        let Some(Item::Text { s, .. }) = items.iter().find(|i| matches!(i, Item::Text { .. })) else { panic!() };
        v.new_styles()[*s as usize].clone()
    };
    // 4 px of blur, 2 px straight down, and 60% of what's under it showing through.
    let shadows = style(&shadow).shadows;
    let [(x, y, blur, color)] = &shadows[..] else { panic!("{shadows:?}") };
    assert_eq!((*x, *y, *blur), (0.0, 2.0, 4.0));
    assert!(color.contains("0.4"), "{color}");
    let shadows = style(&glow).shadows;
    assert!(shadows.len() == 2 && shadows.iter().all(|s| (s.0, s.1) == (0.0, 0.0) && (s.2 - 6.67).abs() < 0.01), "{shadows:?}");
    assert!(style(&none).shadows.is_empty() && style(&(shadow + &glow)).shadows.len() == 3);
}

#[test]
fn any_selected_equation_opens_in_the_latex_editor() {
    math_font();
    let m = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let body = format!(
        r#"<w:p><m:oMath xmlns:m="{m}"><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>x</m:t></m:r></m:den></m:f></m:oMath></w:p>"#
    );
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 3) });
    let tag = v.state().math_tag.expect("a Word equation gets a LaTeX tag");
    assert!(tag.contains(r#""latex":"\\frac{1}{x}""#), "{tag}");
}

#[test]
fn a_form_field_is_edited_from_outside() {
    let run = |x: &str| format!("<w:r>{x}</w:r>");
    let field = r#"<w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="C"/><w:checkBox><w:default w:val="1"/></w:checkBox></w:ffData></w:fldChar></w:r><w:r><w:instrText> FORMCHECKBOX </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let body = format!("<w:p>{}{field}{}</w:p>", run("<w:t>ab</w:t>"), run("<w:t>cd</w:t>"));
    let open = || WordView::open(&markup_bytes(&body)).unwrap();
    let mut host = FixedMeasurer::default();
    let saved = |v: &mut WordView| saved_body(v).replace(" xml:space=\"preserve\"", "");
    // A click on either half of the box, then typing: beside the field, which stays as it was.
    for (share, before) in [(0.2, true), (0.8, false)] {
        let mut v = open();
        let items = v.paint(&mut host, 0).items;
        let (x, y, w) = items
            .iter()
            .find_map(|i| if let Item::Text { text, x, y, w, .. } = i { (text == "☒").then_some((*x, *y, *w)) } else { None })
            .unwrap();
        let to = v.hit(&mut host, 0, x + w * share, y - 2.0).unwrap();
        v.set_selection(Selection::caret(to));
        v.insert_text("X");
        let xml = saved(&mut v);
        assert_eq!(xml.find('X') < xml.find(field), before, "{xml}");
        assert!(xml.contains(field), "{xml}");
    }
    // One key steps over it, or deletes all of it.
    let mut v = open();
    let after = 2 + 4 * office_engine::text::OBJECT.len_utf8() as u32;
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 2)));
    v.move_caret(&mut host, Move::Right, false);
    assert_eq!(v.selection().focus.offset, after);
    v.move_caret(&mut host, Move::Left, false);
    assert_eq!(v.selection().focus.offset, 2);
    v.delete_forward(false);
    assert_eq!(last_text(&v), "abcd");
    assert!(v.undo() && saved(&mut v).contains(field));
    v.set_selection(Selection::caret(Pos::new(Path::top(0), after)));
    v.backspace(false);
    assert!(last_text(&v) == "abcd" && !saved(&mut v).contains("fldChar"));
}

#[test]
fn old_form_fields_show_their_value() {
    let field = |data: &str, result: &str| {
        let mark = |kind: &str, data: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}">{data}</w:fldChar></w:r>"#);
        format!(
            "{}<w:r><w:instrText>FORM</w:instrText></w:r>{}{result}{}",
            mark("begin", &format!("<w:ffData>{data}</w:ffData>")),
            mark("separate", ""),
            mark("end", "")
        )
    };
    let list = r#"<w:ddList><w:result w:val="1"/><w:listEntry w:val="Alpha"/><w:listEntry w:val="Beta"/></w:ddList>"#;
    let body = format!(
        "<w:p>{}{}{}{}{}{}</w:p>",
        field(r#"<w:checkBox><w:default w:val="1"/></w:checkBox>"#, r#"<w:r><w:sym w:font="Wingdings" w:char="F0FC"/></w:r>"#),
        field(r#"<w:checkBox><w:default w:val="1"/><w:checked w:val="0"/></w:checkBox>"#, ""),
        field(r#"<w:checkBox><w:default w:val="1"/></w:checkBox>"#, ""),
        field(r#"<w:checkBox><w:default w:val="0"/><w:checked/></w:checkBox>"#, ""),
        field(list, ""),
        field(list, "<w:r><w:t>Gamma</w:t></w:r>")
    );
    let mut v = WordView::open(&markup_bytes(&body)).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    assert_eq!(painted_text(&mut v, &mut host).into_iter().map(|t| t.0).collect::<String>(), "✓☐☒☒BetaGamma");
}

#[test]
fn external_steps_undo_redo_and_follow_dirty_state() {
    let mut v = WordView::open(&markup_bytes("<w:p><w:r><w:t>Text</w:t></w:r></w:p>")).unwrap();
    assert!(!v.is_dirty());
    v.record_external("one".into());
    assert!(v.is_dirty());
    assert!(v.undo());
    assert_eq!(v.take_external_steps(), vec!["one"]);
    assert!(!v.is_dirty());
    assert!(v.redo());
    assert_eq!(v.take_external_steps(), vec!["one"]);
    assert!(v.is_dirty());
}

#[test]
fn accepting_and_rejecting_tracked_changes_undoes_as_one_step() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">Keep </w:t></w:r><w:ins w:id="1" w:author="Ann"><w:r><w:t>new</w:t></w:r></w:ins><w:del w:id="2" w:author="Bob"><w:r><w:delText>old</w:delText></w:r></w:del></w:p>"#;
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.layout(&mut host);
    let kinds: Vec<_> = v.revisions().iter().map(|r| (r.kind, r.author.clone(), r.text.clone())).collect();
    assert_eq!(
        kinds,
        vec![(crate::RevisionKind::Insertion, "Ann".into(), "new".into()), (crate::RevisionKind::Deletion, "Bob".into(), "old".into())]
    );

    assert_eq!(v.resolve_revisions(true), 2);
    v.layout(&mut host);
    assert!(v.revisions().is_empty());
    assert_eq!(texts(&v)[0], "Keep new");
    assert!(v.is_dirty());
    let saved = saved_body(&mut v);
    assert!(!saved.contains("w:ins") && !saved.contains("w:del") && saved.contains("new") && !saved.contains("old"), "{saved}");

    assert!(v.undo());
    v.layout(&mut host);
    assert_eq!(v.revisions().len(), 2);
    assert!(v.redo());
    assert!(v.revisions().is_empty());
    assert!(v.undo());

    assert_eq!(v.resolve_revisions(false), 2);
    v.layout(&mut host);
    assert!(v.revisions().is_empty());
    assert_eq!(texts(&v)[0], "Keep old");
    // Nothing left to resolve: no change is recorded.
    assert_eq!(v.resolve_revisions(true), 0);
    assert!(v.undo());
    assert_eq!(v.revisions().len(), 2);
}

#[test]
fn accepting_or_rejecting_one_tracked_change_leaves_the_rest() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">Keep </w:t></w:r><w:ins w:id="1" w:author="Ann"><w:r><w:t>new</w:t></w:r></w:ins><w:del w:id="2" w:author="Bob"><w:r><w:delText>old</w:delText></w:r></w:del><w:r><w:rPr><w:b/><w:rPrChange w:id="3" w:author="Ann"><w:rPr/></w:rPrChange></w:rPr><w:t>bold</w:t></w:r></w:p>"#;
    let mut host = FixedMeasurer::default();

    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.layout(&mut host);
    assert_eq!(v.revisions().len(), 3);
    assert_eq!(v.resolve_revision(0, true), 1);
    v.layout(&mut host);
    assert_eq!(shown(&v)[0], "Keep newbold");
    assert_eq!(
        v.revisions().iter().map(|r| r.kind).collect::<Vec<_>>(),
        vec![crate::RevisionKind::Deletion, crate::RevisionKind::Formatting]
    );
    let xml = saved_body(&mut v);
    assert!(!xml.contains(r#"<w:ins"#) && xml.contains(r#"<w:del"#) && xml.contains("rPrChange"), "{xml}");
    assert!(v.undo());
    assert_eq!(v.revisions().len(), 3);
    assert!(v.redo());
    assert_eq!(v.revisions().len(), 2);

    assert_eq!(v.resolve_revision(1, false), 1);
    v.layout(&mut host);
    assert_eq!(shown(&v)[0], "Keep newbold");
    assert_eq!(v.revisions().iter().map(|r| r.kind).collect::<Vec<_>>(), vec![crate::RevisionKind::Deletion]);
    let xml = saved_body(&mut v);
    assert!(!xml.contains("rPrChange") && !xml.contains("<w:b/>"), "{xml}");
    assert!(v.undo());
    assert_eq!(v.revisions().len(), 2);
    assert_eq!(v.resolve_revision(0, false), 1);
    v.layout(&mut host);
    assert_eq!(shown(&v)[0], "Keep newoldbold");
    assert_eq!(v.revisions().iter().map(|r| r.kind).collect::<Vec<_>>(), vec![crate::RevisionKind::Formatting]);
}

#[test]
fn resolving_only_paragraph_marks_or_rows_takes_effect() {
    let mut host = FixedMeasurer::default();
    let marks = r#"<w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="Ann"/></w:rPr></w:pPr><w:r><w:t>One</w:t></w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p>"#;
    let mut v = WordView::open(&markup_bytes(marks)).unwrap();
    v.layout(&mut host);
    assert_eq!(v.revisions().len(), 1);
    assert_eq!(v.resolve_revisions(true), 1);
    assert!(v.revisions().is_empty());
    assert_eq!(texts(&v), vec!["One", "Two"]);
    assert!(v.undo());
    assert_eq!(v.revisions().len(), 1);

    // A table whose only row was deleted: accepting removes the table and leaves somewhere to type.
    let rows = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:del w:id="1" w:author="Bob"/></w:trPr><w:tc><w:p><w:r><w:t>gone</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let mut v = WordView::open(&markup_bytes(rows)).unwrap();
    v.layout(&mut host);
    let kinds: Vec<_> = v.revisions().iter().map(|r| r.kind).collect();
    assert_eq!(kinds, vec![crate::RevisionKind::Row]);
    assert_eq!(v.resolve_revisions(true), 1);
    v.layout(&mut host);
    assert!(v.revisions().is_empty());
    v.insert_text("typed");
    assert_eq!(texts(&v), vec!["typed"]);
}

#[test]
fn smartart_in_text_is_drawn_and_takes_its_room() {
    let mut host = FixedMeasurer::default();
    let bytes = office_core::formats::diagram::test_diagram(&doc_bytes(&["After"]), "word/document.xml", true, |xml, data| {
        let run = format!(
            r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="{}"><wp:extent cx="3048000" cy="1524000"/><wp:docPr id="1" name="Diagram 1"/><a:graphic xmlns:a="{}">{data}</a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            ns::WP,
            ns::A
        );
        xml.replacen("<w:body>", &format!("<w:body>{run}"), 1)
    });
    let mut v = WordView::open(&bytes).unwrap();
    let page = v.paint(&mut host, 0);
    fn walk(items: &[Item], dy: f64, out: &mut Vec<(String, f64)>) {
        for i in items {
            match i {
                Item::Text { text, y, .. } => out.push((text.clone(), dy + y)),
                Item::Group { items, y, .. } => walk(items, dy + y, out),
                _ => {}
            }
        }
    }
    let mut texts = Vec::new();
    walk(&page.items, 0.0, &mut texts);
    let names: Vec<&str> = texts.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(names, vec!["Cached", "After"]);
    // The diagram is 160 px tall, so the next paragraph starts below it.
    assert!(texts[1].1 - texts[0].1 > 80.0, "{texts:?}");
    assert!(office_core::opc::Package::read(&v.save().unwrap()).unwrap().has("word/diagrams/drawing1.xml"));
}

/// Its code loads on demand (`on_demand`): until it has, a box the diagram's size holds its place.
#[test]
fn smartart_waits_for_its_code_without_moving_the_text() {
    fn shown(page: &PagePaint) -> (Vec<(String, f64)>, usize) {
        fn walk(items: &[Item], dy: f64, texts: &mut Vec<(String, f64)>, boxes: &mut usize) {
            for i in items {
                match i {
                    Item::Text { text, y, .. } => texts.push((text.clone(), dy + y)),
                    Item::Group { items, y, .. } => walk(items, dy + y, texts, boxes),
                    Item::Path { dash: "dash", .. } => *boxes += 1,
                    _ => {}
                }
            }
        }
        let (mut texts, mut boxes) = (Vec::new(), 0);
        walk(&page.items, 0.0, &mut texts, &mut boxes);
        (texts, boxes)
    }
    let mut host = FixedMeasurer::default();
    let bytes = office_core::formats::diagram::test_diagram(&doc_bytes(&["After"]), "word/document.xml", true, |xml, data| {
        let run = format!(
            r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="{}"><wp:extent cx="3048000" cy="1524000"/><wp:docPr id="1" name="Diagram 1"/><a:graphic xmlns:a="{}">{data}</a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            ns::WP,
            ns::A
        );
        xml.replacen("<w:body>", &format!("<w:body>{run}"), 1)
    });
    let mut v = WordView::open(&bytes).unwrap();
    assert!(on_demand::needed(&v.doc));
    assert!(!on_demand::needed(&WordView::open(&doc_bytes(&["Text"])).unwrap().doc));

    on_demand::set_here(false);
    let (early, boxes) = shown(&v.paint(&mut host, 0));
    assert_eq!(early.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["After"]);
    assert_eq!(boxes, 1);
    assert!(on_demand::wanted());
    let saved = v.save().unwrap();

    on_demand::arrived();
    assert!(!on_demand::wanted());
    v.fonts_changed();
    let (late, boxes) = shown(&v.paint(&mut host, 0));
    assert_eq!(late.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Cached", "After"]);
    assert_eq!(boxes, 0);
    assert_eq!(early[0], late[1]);
    assert_eq!(v.save().unwrap(), saved);
}

#[test]
fn smartart_in_a_block_content_control_is_drawn() {
    let mut host = FixedMeasurer::default();
    let bytes = office_core::formats::diagram::test_diagram(&doc_bytes(&["After"]), "word/document.xml", true, |xml, data| {
        let control = format!(
            r#"<w:sdt><w:sdtPr/><w:sdtContent><w:p><w:r><w:drawing><wp:inline xmlns:wp="{}"><wp:extent cx="3048000" cy="1524000"/><wp:docPr id="1" name="Diagram 1"/><a:graphic xmlns:a="{}">{data}</a:graphic></wp:inline></w:drawing></w:r></w:p></w:sdtContent></w:sdt>"#,
            ns::WP,
            ns::A
        );
        xml.replacen("<w:body>", &format!("<w:body>{control}"), 1)
    });
    let mut v = WordView::open(&bytes).unwrap();
    let page = v.paint(&mut host, 0);
    fn walk(items: &[Item], out: &mut Vec<String>) {
        for i in items {
            match i {
                Item::Text { text, .. } => out.push(text.clone()),
                Item::Group { items, .. } => walk(items, out),
                _ => {}
            }
        }
    }
    let mut texts = Vec::new();
    walk(&page.items, &mut texts);
    assert_eq!(texts, vec!["Cached", "After"]);
}

/// A document whose body is `body` (Word markup) with `notes` (footnote bodies, by id) in
/// `word/footnotes.xml`, as Word saves them: separators first, each note starting with its mark.
fn footnoted_doc(body: &str, notes: &[(&str, &str)]) -> Vec<u8> {
    noted_doc(body, "footnote", notes)
}

/// [`footnoted_doc`] for `kind` notes (`footnote` or `endnote`).
pub(super) fn noted_doc(body: &str, kind: &str, notes: &[(&str, &str)]) -> Vec<u8> {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let mut pkg = office_core::opc::Package::read(&doc_bytes(&[])).unwrap();
    let text = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    pkg.replace("word/document.xml", text.replacen("<w:body>", &format!("<w:body>{body}"), 1).into_bytes()).unwrap();
    let mut xml = format!(
        r#"<w:{kind}s xmlns:w="{W}"><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>"#
    );
    for (id, note) in notes {
        xml += &format!(
            r#"<w:{kind} w:id="{id}"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Ref/></w:r><w:r><w:t xml:space="preserve"> {note}</w:t></w:r></w:p></w:{kind}>"#
        );
    }
    xml += &format!("</w:{kind}s>");
    let part = format!("word/{kind}s.xml");
    pkg.put(&part, xml.into_bytes(), &format!("application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}s+xml"));
    pkg.relate("word/document.xml", &format!("{kind}s"), &part).unwrap();
    pkg.to_bytes().unwrap()
}

fn endnote_para(text: &str, id: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t>{text}</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteReference w:id="{id}"/></w:r></w:p>"#
    )
}

fn footnote_para(text: &str, id: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t>{text}</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r></w:p>"#
    )
}

fn page_texts(items: &[Item]) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for i in items {
        match i {
            Item::Text { text, y, .. } => out.push((text.clone(), *y)),
            Item::Group { items, .. } => out.extend(page_texts(items)),
            _ => {}
        }
    }
    out
}

#[test]
fn footnote_bodies_paint_at_the_bottom_of_their_page() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&footnoted_doc(&footnote_para("Foo", "1"), &[("1", "bar")])).unwrap();
    v.layout(&mut host);
    assert_eq!(v.page_count(), 1);
    let page = v.paint(&mut host, 0);
    let texts = page_texts(&page.items);
    let y = |t: &str| texts.iter().find(|(s, _)| s.trim() == t).map(|(_, y)| *y).unwrap_or_else(|| panic!("{t:?} in {texts:?}"));
    // The body's reference mark, then the note's own mark and its text.
    assert_eq!(texts.iter().filter(|(s, _)| s == "1").count(), 2, "{texts:?}");
    let (foo, bar) = (y("Foo"), y("bar"));
    assert!(bar > page.height * 0.75 && bar < page.height, "the note sits at the bottom of the page: {bar} of {}", page.height);
    assert!(bar > foo);
    let separator = page.items.iter().find_map(|i| match i {
        Item::Line { y1, y2, .. } if y1 == y2 => Some(*y1),
        _ => None,
    });
    assert!(separator.is_some_and(|s| s > foo && s < bar), "a separator line above the note: {separator:?}");
}

#[test]
fn footnotes_take_space_from_the_body_and_stay_on_their_page() {
    let mut host = FixedMeasurer::default();
    let body: String = (1..=40).map(|i| footnote_para(&format!("Paragraph {i}"), &i.to_string())).collect();
    let notes: Vec<(String, String)> = (1..=40).map(|i| (i.to_string(), format!("Note {i} text"))).collect();
    let notes: Vec<(&str, &str)> = notes.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut v = WordView::open(&footnoted_doc(&body, &notes)).unwrap();
    let mut plain = WordView::open(&doc_bytes(
        &(1..=40).map(|i| format!("Paragraph {i}")).collect::<Vec<_>>().iter().map(|s| s.as_str()).collect::<Vec<_>>(),
    ))
    .unwrap();
    plain.layout(&mut host);
    v.layout(&mut host);
    assert!(v.page_count() > plain.page_count(), "{} pages with notes, {} without", v.page_count(), plain.page_count());
    let mut seen = Vec::new();
    for p in 0..v.page_count() {
        let texts = page_texts(&v.paint(&mut host, p).items);
        let paras: Vec<(u32, f64)> =
            texts.iter().filter_map(|(t, y)| Some((t.strip_prefix("Paragraph ")?.trim().parse().ok()?, *y))).collect();
        let notes: Vec<(u32, f64)> =
            texts.iter().filter_map(|(t, y)| Some((t.trim().strip_prefix("Note ")?.strip_suffix(" text")?.parse().ok()?, *y))).collect();
        let mut on_page: Vec<u32> = paras.iter().map(|(n, _)| *n).collect();
        on_page.dedup();
        assert_eq!(notes.iter().map(|(n, _)| *n).collect::<Vec<_>>(), on_page, "page {p}: each note with its reference");
        let lowest = paras.iter().map(|(_, y)| *y).fold(f64::MIN, f64::max);
        assert!(notes.iter().all(|(_, y)| *y > lowest), "page {p}: notes below the body");
        seen.extend(notes.iter().map(|(n, _)| *n));
    }
    assert_eq!(seen, (1..=40).collect::<Vec<_>>());
}

#[test]
fn footnotes_referenced_in_content_controls_are_painted() {
    let mut host = FixedMeasurer::default();
    let body = format!("<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>", footnote_para("Foo", "1"));
    let mut v = WordView::open(&footnoted_doc(&body, &[("1", "bar")])).unwrap();
    v.layout(&mut host);
    let texts = page_texts(&v.paint(&mut host, 0).items);
    assert!(texts.iter().any(|(t, _)| t.trim() == "Foo"), "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t.trim() == "bar"), "{texts:?}");
}

#[test]
fn endnotes_follow_the_last_line_with_roman_marks() {
    let mut host = FixedMeasurer::default();
    let body = format!("{}<w:p><w:r><w:t>Last line</w:t></w:r></w:p>", endnote_para("Foo", "1"));
    let mut v = WordView::open(&noted_doc(&body, "endnote", &[("1", "bar")])).unwrap();
    v.layout(&mut host);
    assert_eq!(v.page_count(), 1);
    let page = v.paint(&mut host, 0);
    let texts = page_texts(&page.items);
    let y = |t: &str| texts.iter().find(|(s, _)| s.trim() == t).map(|(_, y)| *y).unwrap_or_else(|| panic!("{t:?} in {texts:?}"));
    // Word numbers endnotes i, ii, iii: the body's mark and the note's own.
    assert_eq!(texts.iter().filter(|(s, _)| s == "i").count(), 2, "{texts:?}");
    let (last, bar) = (y("Last line"), y("bar"));
    assert!(bar > last && bar < page.height * 0.5, "the note follows the last line, not the page bottom: {bar}");
    let separator = page.items.iter().find_map(|i| match i {
        Item::Line { y1, y2, .. } if y1 == y2 => Some(*y1),
        _ => None,
    });
    assert!(separator.is_some_and(|s| s > last && s < bar), "a separator line above the note: {separator:?}");
}

#[test]
fn endnotes_that_dont_fit_go_on_new_pages_in_order() {
    let mut host = FixedMeasurer::default();
    let body: String = (1..=20).map(|i| endnote_para(&format!("Paragraph {i}"), &i.to_string())).collect();
    let long = "word ".repeat(60);
    let notes: Vec<(String, String)> = (1..=20).map(|i| (i.to_string(), format!("Note {i} {long}"))).collect();
    let notes: Vec<(&str, &str)> = notes.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut v = WordView::open(&noted_doc(&body, "endnote", &notes)).unwrap();
    v.layout(&mut host);
    assert!(v.page_count() > 1, "{} pages", v.page_count());
    let mut seen = Vec::new();
    let mut last_body_page = 0;
    for p in 0..v.page_count() {
        let texts = page_texts(&v.paint(&mut host, p).items);
        if texts.iter().any(|(t, _)| t.starts_with("Paragraph ")) {
            last_body_page = p;
        }
        for (t, _) in &texts {
            if let Some(n) = t.trim().strip_prefix("Note ").and_then(|t| t.split_whitespace().next()).and_then(|n| n.parse::<u32>().ok()) {
                assert!(p >= last_body_page, "note {n} on page {p}, before the body ends");
                seen.push(n);
            }
        }
    }
    assert_eq!(seen, (1..=20).collect::<Vec<_>>());
    assert!(v.page_count() > last_body_page + 1, "endnotes continue on pages of their own");
}

#[test]
fn huge_note_ids_show_as_written() {
    let extras = Extras { endnote_format: Some("lowerLetter".into()), ..Default::default() };
    assert_eq!(extras.note_label(crate::NoteKind::Endnote, "4294967295"), "4294967295");
    assert_eq!(extras.note_label(crate::NoteKind::Endnote, "28"), "bb");
}

#[test]
fn the_last_section_sets_the_endnote_format() {
    let mut host = FixedMeasurer::default();
    let bytes = noted_doc(&endnote_para("Foo", "1"), "endnote", &[("1", "bar")]);
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let text = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(text.contains("<w:sectPr>"), "{text}");
    let text = text.replacen("<w:sectPr>", r#"<w:sectPr><w:endnotePr><w:numFmt w:val="decimal"/></w:endnotePr>"#, 1);
    pkg.replace("word/document.xml", text.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    let texts = page_texts(&v.paint(&mut host, 0).items);
    assert_eq!(texts.iter().filter(|(s, _)| s == "1").count(), 2, "{texts:?}");
}

#[test]
fn the_settings_set_the_endnote_format() {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let mut host = FixedMeasurer::default();
    let bytes = noted_doc(&endnote_para("Foo", "1"), "endnote", &[("1", "bar")]);
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let settings = format!(r#"<w:settings xmlns:w="{W}"><w:endnotePr><w:numFmt w:val="upperLetter"/></w:endnotePr></w:settings>"#);
    if pkg.part("word/settings.xml").is_ok() {
        pkg.replace("word/settings.xml", settings.into_bytes()).unwrap();
    } else {
        pkg.put("word/settings.xml", settings.into_bytes(), "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml");
        pkg.relate("word/document.xml", "settings", "word/settings.xml").unwrap();
    }
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    let texts = page_texts(&v.paint(&mut host, 0).items);
    assert_eq!(texts.iter().filter(|(s, _)| s == "A").count(), 2, "{texts:?}");
}

/// The numbered words (`t1`, `t2`, …) painted on each page, and each page's widest separator.
fn note_words(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<(Vec<u32>, f64)> {
    (0..v.page_count())
        .map(|p| {
            let page = v.paint(host, p);
            let words = page_texts(&page.items)
                .iter()
                .flat_map(|(t, _)| t.split_whitespace().filter_map(|w| w.strip_prefix('t')?.parse().ok()).collect::<Vec<u32>>())
                .collect();
            let line = page
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::Line { x1, x2, y1, y2, .. } if y1 == y2 => Some(x2 - x1),
                    _ => None,
                })
                .fold(0.0, f64::max);
            (words, line)
        })
        .collect()
}

#[test]
fn a_footnote_too_long_for_its_page_continues_on_the_next() {
    let mut host = FixedMeasurer::default();
    let long: String = (1..=1500).map(|i| format!("t{i} ")).collect();
    let body = format!("{}<w:p><w:r><w:t>After</w:t></w:r></w:p>", footnote_para("Foo", "1"));
    let mut v = WordView::open(&footnoted_doc(&body, &[("1", &long)])).unwrap();
    v.layout(&mut host);
    let pages = note_words(&mut v, &mut host);
    assert!(pages.len() >= 2, "{} pages", pages.len());
    // The reference stays with the note's start; the rest follows in order, once.
    let first = page_texts(&v.paint(&mut host, 0).items);
    assert!(first.iter().any(|(t, _)| t.trim() == "Foo"), "{first:?}");
    assert!(pages[0].0.first() == Some(&1) && !pages[1].0.is_empty(), "{:?}", pages.iter().map(|p| p.0.len()).collect::<Vec<_>>());
    let all: Vec<u32> = pages.iter().flat_map(|p| p.0.clone()).collect();
    assert_eq!(all, (1..=1500).collect::<Vec<_>>());
    // A continuation separator runs across the text.
    assert!(pages[1].1 > pages[0].1 * 1.5, "separators {} then {}", pages[0].1, pages[1].1);
}

#[test]
fn an_endnote_too_long_for_its_page_continues_on_the_next() {
    let mut host = FixedMeasurer::default();
    let long: String = (1..=1500).map(|i| format!("t{i} ")).collect();
    let mut v = WordView::open(&noted_doc(&endnote_para("Foo", "1"), "endnote", &[("1", &long)])).unwrap();
    v.layout(&mut host);
    let pages = note_words(&mut v, &mut host);
    assert!(pages.len() >= 2, "{} pages", pages.len());
    assert!(!pages[0].0.is_empty(), "the note starts after the last line, on its page");
    let all: Vec<u32> = pages.iter().flat_map(|p| p.0.clone()).collect();
    assert_eq!(all, (1..=1500).collect::<Vec<_>>());
}

#[test]
fn a_long_footnote_on_the_last_line_continues_on_the_very_next_page() {
    let mut host = FixedMeasurer::default();
    let long: String = (1..=1500).map(|i| format!("t{i} ")).collect();
    let mut v = WordView::open(&footnoted_doc(&footnote_para("Foo", "1"), &[("1", &long)])).unwrap();
    v.layout(&mut host);
    let pages = note_words(&mut v, &mut host);
    assert!(pages.iter().all(|p| !p.0.is_empty()), "no blank page: {:?}", pages.iter().map(|p| p.0.len()).collect::<Vec<_>>());
    let all: Vec<u32> = pages.iter().flat_map(|p| p.0.clone()).collect();
    assert_eq!(all, (1..=1500).collect::<Vec<_>>());
}

#[test]
fn notes_referenced_while_a_long_one_continues_wait_their_turn() {
    let mut host = FixedMeasurer::default();
    let long: String = (1..=4000).map(|i| format!("t{i} ")).collect();
    let body = format!("{}{}", footnote_para("Foo", "1"), footnote_para("Bar", "2"));
    let mut v = WordView::open(&footnoted_doc(&body, &[("1", &long), ("2", "t4001")])).unwrap();
    v.layout(&mut host);
    let pages = note_words(&mut v, &mut host);
    let all: Vec<u32> = pages.iter().flat_map(|p| p.0.clone()).collect();
    assert_eq!(all, (1..=4001).collect::<Vec<_>>());
}

#[test]
fn notes_queued_behind_a_long_one_show_once_when_their_line_moves() {
    let mut host = FixedMeasurer::default();
    let long: String = (1..=4000).map(|i| format!("t{i} ")).collect();
    let mut body = footnote_para("Foo", "1");
    for i in 2..=60 {
        body += &footnote_para(&format!("Para {i}"), &i.to_string());
    }
    let notes: Vec<(String, String)> =
        std::iter::once(("1".to_string(), long)).chain((2..=60).map(|i| (i.to_string(), format!("t{}", 4000 + i - 1)))).collect();
    let notes: Vec<(&str, &str)> = notes.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut v = WordView::open(&footnoted_doc(&body, &notes)).unwrap();
    v.layout(&mut host);
    let all: Vec<u32> = note_words(&mut v, &mut host).iter().flat_map(|p| p.0.clone()).collect();
    assert_eq!(all, (1..=4059).collect::<Vec<_>>());
}

#[test]
fn footnote_text_can_be_edited_undone_and_saved() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&footnoted_doc(&footnote_para("Foo", "1"), &[("1", "bar")])).unwrap();
    v.layout(&mut host);
    let p = v.pages[0].clone();
    let n = super::note_places(&p)[0];
    let (s, oy) = (n.slice, n.y);
    let y = oy + (s.top + s.bottom) / 2.0;
    assert_eq!(v.note_at(0, p.width - 1.0, y), Some(0));
    assert_eq!(v.note_at(0, p.width - 1.0, p.body_y + 1.0), None);
    assert!(v.edit_note(&mut host, 0, p.width - 1.0, y));
    assert_eq!(v.state().note, Some(0));
    assert!(v.overlay(&mut host).caret.is_some_and(|c| c.0 == 0 && c.2 > oy));
    v.insert_text(" baz");
    let shown = |v: &mut WordView, host: &mut FixedMeasurer| {
        v.layout(host);
        page_texts(&v.paint(host, 0).items).iter().map(|(t, _)| t.clone()).collect::<String>()
    };
    assert!(shown(&mut v, &mut host).contains("baz"));
    v.undo();
    assert!(!shown(&mut v, &mut host).contains("baz"));
    v.redo();
    v.exit_header_footer();
    assert_eq!(v.state().note, None);
    let bytes = v.save().unwrap();
    let mut back = WordView::open(&bytes).unwrap();
    let text = shown(&mut back, &mut host);
    assert!(text.contains("Foo") && text.contains("bar baz"), "{text}");
}

#[test]
fn selecting_all_in_a_footnote_and_typing_keeps_its_mark() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&footnoted_doc(&footnote_para("Foo", "1"), &[("1", "bar")])).unwrap();
    v.layout(&mut host);
    let p = v.pages[0].clone();
    let n = super::note_places(&p)[0];
    let (s, oy) = (n.slice, n.y);
    let y = oy + (s.top + s.bottom) / 2.0;
    assert!(v.edit_note(&mut host, 0, p.width - 1.0, y));
    // Cmd+A in the note, then typing: the note's own mark stays, the text is replaced.
    v.select_all();
    v.insert_text("baz");
    let shown = |v: &mut WordView, host: &mut FixedMeasurer| {
        v.layout(host);
        page_texts(&v.paint(host, 0).items)
    };
    let texts = shown(&mut v, &mut host);
    assert_eq!(texts.iter().filter(|(t, _)| t.trim() == "1").count(), 2, "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t.trim() == "baz"), "{texts:?}");
    v.undo();
    assert!(shown(&mut v, &mut host).iter().any(|(t, _)| t.trim() == "bar"), "undo brings the note's text back");
    v.redo();
    // And the mark is still there in the saved file.
    let bytes = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/footnotes.xml").unwrap().to_vec()).unwrap();
    assert!(xml.contains("<w:footnoteRef"), "{xml}");
    let mut back = WordView::open(&bytes).unwrap();
    let texts = shown(&mut back, &mut host);
    assert_eq!(texts.iter().filter(|(t, _)| t.trim() == "1").count(), 2, "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t.trim() == "baz"), "{texts:?}");
}

fn smartart_paint(bytes: &[u8]) -> (Vec<String>, Vec<String>) {
    fn walk(items: &[Item], texts: &mut Vec<String>, fills: &mut Vec<String>) {
        for i in items {
            match i {
                Item::Text { text, .. } => texts.push(text.clone()),
                Item::Path { fill: Some(fill), .. } | Item::Rect { fill: Some(fill), .. } => fills.push(fill.clone()),
                Item::Group { items, .. } => walk(items, texts, fills),
                Item::Layer(l) => walk(&l.items, texts, fills),
                _ => {}
            }
        }
    }
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(bytes).unwrap();
    let (mut texts, mut fills) = (Vec::new(), Vec::new());
    walk(&v.paint(&mut host, 0).items, &mut texts, &mut fills);
    (texts, fills)
}

#[test]
fn office_smartart_in_documents_draws_its_cached_shapes() {
    // Aspose's SmartArt.docx: a grid of six boxes and a three-column list.
    let (texts, fills) = smartart_paint(include_bytes!("../../../office-core/src/formats/test_data/aspose-SmartArt.docx"));
    assert!(texts.iter().any(|t| t == "Lorem"), "{texts:?}");
    assert!(fills.iter().filter(|f| f.starts_with("linear-gradient(") && f.contains(",#a3c1e5 50%,")).count() >= 6, "{fills:?}");
    assert!(fills.len() >= 12, "{fills:?}");
    // docx4j's smartart.docx: three labels on one arrow.
    let (texts, fills) = smartart_paint(include_bytes!("../../../office-core/src/formats/test_data/docx4j-smartart.docx"));
    for label in ["build", "test", "deploy"] {
        assert!(texts.iter().any(|t| t == label), "{texts:?}");
    }
    assert!(!fills.is_empty(), "{fills:?}");
}

#[test]
fn a_new_list_hangs_its_label_at_its_levels_indent() {
    let mut host = FixedMeasurer::default();
    for kind in [crate::ListKind::Numbers, crate::ListKind::Bullets] {
        let mut v = WordView::open(&doc_bytes(&["Thing", "Thing"])).unwrap();
        v.layout(&mut host);
        v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(1), 5) });
        v.list(Some(kind));
        v.layout(&mut host);
        let new: Vec<(String, f64)> = text_items(&mut v, &mut host).into_iter().map(|(t, x, ..)| (t, x)).collect();
        // The same document reopened reads the list's indents from its numbering part.
        let mut back = WordView::open(&v.save().unwrap()).unwrap();
        back.layout(&mut host);
        let saved: Vec<(String, f64)> = text_items(&mut back, &mut host).into_iter().map(|(t, x, ..)| (t, x)).collect();
        assert_eq!(new, saved, "{kind:?}");
        // Word's list: the label at a quarter inch past the margin, the text at half an inch.
        let x = |s: &str| new.iter().find(|(t, _)| t == s).map(|(_, x)| *x).unwrap();
        let label = if kind == crate::ListKind::Numbers { "1." } else { "•" };
        assert!((x("Thing") - x(label) - 24.0).abs() < 0.5, "{new:?}");
    }
}

#[test]
fn cropping_a_picture_put_in_here_shows_and_saves() {
    // A 1×1 PNG.
    let png = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f,
        0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 0x05, 0x00, 0x01, 0xff,
        0x89, 0x99, 0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Before"])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 6)));
    v.insert_image(png, "image/png", 200.0, 100.0);
    // Select the picture: the one character after "Before".
    let at = "Before".len() as u32;
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), at), focus: Pos::new(Path::top(0), at + "\u{FFFC}".len() as u32) });
    assert!(v.state().image.is_some(), "the new picture is selected");
    v.crop_image([0.0, 0.0, 50.0, 0.0], 952_500, 952_500);
    let crop = v.state().image.expect("still selected").crop;
    assert_eq!((crop.left, crop.right), (0.0, 50.0));
    let back = WordView::open(&v.save().unwrap()).unwrap();
    let img = back
        .blocks(StoryId::Body)
        .iter()
        .find_map(|b| match b {
            Block::Paragraph(p) => p.content.iter().find_map(|i| match i {
                office_core::model::Inline::Image(img) => Some(img.clone()),
                _ => None,
            }),
            _ => None,
        })
        .expect("the picture was saved");
    assert_eq!(image_crop(&img), Some([0.0, 0.0, 0.5, 0.0]));
    assert_eq!(img.width.0, 952_500);
    // Word wants the picture's parts in schema order, before and after the file has XML for it.
    let in_order = |bytes: &[u8]| {
        let pkg = office_core::opc::Package::read(bytes).unwrap();
        let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
        let at = |tag: &str| xml.find(tag).unwrap_or_else(|| panic!("{tag} is in {xml}"));
        assert!(at("<pic:nvPicPr") < at("<pic:blipFill") && at("<pic:blipFill") < at("<pic:spPr"), "{xml}");
        assert!(at("<a:blip ") < at("<a:srcRect") && at("<a:srcRect") < at("<a:stretch"), "{xml}");
    };
    let saved = v.save().unwrap();
    in_order(&saved);
    let mut again = WordView::open(&saved).unwrap();
    again.layout(&mut host);
    again.set_selection(Selection { anchor: Pos::new(Path::top(0), at), focus: Pos::new(Path::top(0), at + "\u{FFFC}".len() as u32) });
    again.crop_image([10.0, 0.0, 20.0, 0.0], 952_500, 952_500);
    assert_eq!(again.state().image.expect("the saved picture is selected").crop.left, 10.0);
    in_order(&again.save().unwrap());
}

#[test]
fn an_edited_picture_replaces_the_old_one_in_one_undoable_step() {
    // A 1×1 PNG.
    let png = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f,
        0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 0x05, 0x00, 0x01, 0xff,
        0x89, 0x99, 0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Before"])).unwrap();
    v.layout(&mut host);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 6)));
    v.insert_image(png.clone(), "image/png", 200.0, 100.0);
    let at = "Before".len() as u32;
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), at), focus: Pos::new(Path::top(0), at + "\u{FFFC}".len() as u32) });
    v.crop_image([0.0, 0.0, 50.0, 0.0], 952_500, 952_500);
    let before = v.state().image.expect("selected");
    let picture = |v: &WordView| {
        v.blocks(StoryId::Body)
            .iter()
            .find_map(|b| match b {
                Block::Paragraph(p) => p.content.iter().find_map(|i| match i {
                    office_core::model::Inline::Image(img) => Some(img.clone()),
                    _ => None,
                }),
                _ => None,
            })
            .expect("the picture is there")
    };

    // The same shape: size and crop stay.
    let edited = v.replace_media(&before.media, png.clone(), "image/png", None).expect("the picture was found");
    let img = picture(&v);
    assert_eq!(img.media, edited);
    assert_eq!((img.width.0, img.height.0), (952_500, 952_500));
    assert_eq!(image_crop(&img), Some([0.0, 0.0, 0.5, 0.0]));

    // A new shape (cropped in the image editor): the width stays, the height follows, the crop goes.
    v.replace_media(&edited, png, "image/jpeg", Some(0.5)).expect("found again by its new id");
    let img = picture(&v);
    assert_eq!((img.width.0, img.height.0), (952_500, 476_250));
    assert_eq!(image_crop(&img), None);
    assert_eq!(v.doc.media(&img.media).map(|m| m.content_type.as_str()), Some("image/jpeg"));
    let back = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(picture(&back).height.0, 476_250);

    // Each edit is one undo.
    assert!(v.undo());
    assert_eq!(picture(&v).media, edited);
    assert!(v.undo());
    assert_eq!(picture(&v).media, before.media);
    assert!(v.replace_media("word/media/missing.png", vec![1], "image/png", None).is_none());
}

#[test]
fn linked_excel_table_and_image_round_trip_update_and_unlink() {
    let mut v = WordView::open(&doc_bytes(&["Intro"])).unwrap();
    let tag = format!("{EXCEL_LINK_PREFIX}tbl-1");
    let rows1 = vec![vec![
        LinkedCell { text: "Q1".into(), bold: true, ..Default::default() },
        LinkedCell { text: "100".into(), align: Some("right".into()), ..Default::default() },
    ]];
    v.insert_linked_table(&tag, &rows1);
    assert_eq!(v.linked_tags(), vec![tag.clone()]);

    let rows2 = vec![vec![
        LinkedCell { text: "Q1".into(), bold: true, ..Default::default() },
        LinkedCell { text: "250".into(), align: Some("right".into()), ..Default::default() },
    ]];
    assert!(v.update_linked_table(&tag, &rows2));

    let img_tag = format!("{EXCEL_LINK_PREFIX}chart-1");
    let png1 = vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4];
    let png2 = vec![0x89, b'P', b'N', b'G', 9, 8, 7, 6];
    v.insert_linked_image(&img_tag, png1, "image/png", 320.0, 180.0, "Sales Chart");
    assert!(v.update_linked_image(&img_tag, png2, "image/png"));

    let saved = v.save().unwrap();
    let mut reopened = WordView::open(&saved).unwrap();
    let tags = reopened.linked_tags();
    assert!(tags.contains(&tag), "table tag survives save/reload: {tags:?}");
    assert!(tags.contains(&img_tag), "image tag survives save/reload: {tags:?}");

    assert!(reopened.clear_link_tag(&tag));
    assert!(!reopened.linked_tags().contains(&tag));
    assert!(!reopened.update_linked_table(&tag, &[]));
}

#[test]
fn inline_latex_math_insert_update_undo_and_round_trip() {
    let mut v = WordView::open(&doc_bytes(&["Equation: "])).unwrap();
    // Move caret to end of paragraph.
    v.set_selection(Selection::caret(Pos::new(Path(vec![0]), 10)));
    let tag1 = format!(
        "{LATEX_MATH_PREFIX}{{\"v\":1,\"latex\":\"E=mc^2\",\"display\":false,\"fontSizePt\":12,\"color\":\"#000000\",\"w\":64,\"h\":20}}"
    );
    let omml1 = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>E=mc</m:t></m:r><m:sSup><m:e><m:r><m:t>c</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath>"#;
    assert!(v.insert_math(&tag1, omml1));

    // Select the inserted inline equation (at UTF-8 offset 10..13 since U+FFFC is 3 bytes).
    v.set_selection(Selection { anchor: Pos::new(Path(vec![0]), 10), focus: Pos::new(Path(vec![0]), 13) });
    assert_eq!(v.state().math_tag.as_deref(), Some(tag1.as_str()));

    let tag2 = format!(
        "{LATEX_MATH_PREFIX}{{\"v\":1,\"latex\":\"\\\\frac{{1}}{{x}}\",\"display\":true,\"fontSizePt\":16,\"color\":\"#112233\",\"w\":80,\"h\":36}}"
    );
    let omml2 = r#"<m:oMathPara xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:oMath><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>x</m:t></m:r></m:den></m:f></m:oMath></m:oMathPara>"#;
    assert!(v.update_selected_math(&tag2, omml2));
    assert_eq!(v.state().math_tag.as_deref(), Some(tag2.as_str()));

    // Undo restores the first equation tag.
    assert!(v.undo());
    assert_eq!(v.state().math_tag.as_deref(), Some(tag1.as_str()));
    // Redo restores the updated equation tag.
    assert!(v.redo());
    assert_eq!(v.state().math_tag.as_deref(), Some(tag2.as_str()));

    // Save writes real Office Math (<m:oMath>) with zero embedded PNG pictures, and reopen preserves math_tag.
    let saved = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&saved).unwrap();
    let doc_xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(doc_xml.contains("<m:oMathPara"), "saved docx should contain native m:oMathPara: {doc_xml}");
    assert!(doc_xml.contains("<m:oMath"), "saved docx should contain native m:oMath: {doc_xml}");
    assert!(doc_xml.contains("<m:f>"), "saved docx should contain native fraction m:f: {doc_xml}");
    assert!(pkg.part("word/media/image1.png").is_err(), "equations must not be saved as PNG pictures");

    let mut reopened = WordView::open(&saved).unwrap();
    reopened.set_selection(Selection { anchor: Pos::new(Path(vec![0]), 10), focus: Pos::new(Path(vec![0]), 13) });
    assert_eq!(reopened.state().math_tag.as_deref(), Some(tag2.as_str()));
}

/// The math font the app sends, so equations lay out as built-up math.
pub(super) fn math_font() {
    office_math::set_font(include_bytes!("../../../../src/engine/fonts/math/latinmodern-math.otf").to_vec());
}

#[test]
fn double_click_math_image_beside_punctuation_keeps_math_tag() {
    math_font();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["()"])).unwrap();
    // Insert equation between "(" and ")".
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 1)));
    let tag = format!(
        "{LATEX_MATH_PREFIX}{{\"v\":1,\"latex\":\"E=mc^2\",\"display\":false,\"fontSizePt\":12,\"color\":\"#000000\",\"w\":64,\"h\":20}}"
    );
    let omml = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>E=mc^2</m:t></m:r></m:oMath>"#;
    assert!(v.insert_math(&tag, omml));
    v.layout(&mut host);

    let page = v.pages[0].clone();
    // "(" is ~7.33 px wide, so x = body_x + 30 lands squarely on the 64 px wide equation object.
    let x = page.body_x + 30.0;
    let y = page.body_y + 10.0;
    assert!(v.click(&mut host, 0, x, y, false, 2));
    assert_eq!(v.selection().ordered(), (Pos::new(Path::top(0), 1), Pos::new(Path::top(0), 4)));
    assert_eq!(v.state().math_tag.as_deref(), Some(tag.as_str()));
}

#[test]
fn a_header_growing_moves_the_body_down() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["body"])).unwrap();
    v.layout(&mut host);
    assert!(v.edit_header_footer(0, crate::StoryKind::Header));
    v.insert_text("Header");
    v.exit_header_footer();
    v.layout(&mut host);
    let before = v.pages[0].body_y;
    assert!(v.edit_header_footer(0, crate::StoryKind::Header));
    for _ in 0..12 {
        v.enter();
        v.insert_text("more header");
    }
    v.exit_header_footer();
    v.layout(&mut host);
    assert!(v.pages[0].body_y > before, "body_y stayed at {before}");
}

#[test]
fn stale_marks_inside_a_character_are_not_drawn() {
    let mut host = FixedMeasurer::default();
    let text = "start —zzqmisspell end";
    let mut v = WordView::open(&doc_bytes(&[text])).unwrap();
    let start = text.as_bytes().windows(3).position(|w| w == b"zzq").unwrap() as u32;
    let end = start + "zzqmisspell".len() as u32;
    v.set_marks("spelling", vec![("0".into(), Pos::new(Path::top(0), start), Pos::new(Path::top(0), end))]);
    assert!(!v.overlay(&mut host).marks.is_empty());

    v.set_selection(Selection::caret(Pos::start()));
    v.insert_text("x");
    assert!(v.overlay(&mut host).marks.is_empty(), "the stale start now falls inside the shifted em dash");
}

#[test]
fn formatting_leaves_text_marks_in_place() {
    let mut host = FixedMeasurer::default();
    let text = "start — zzqmisspell end";
    let mut v = WordView::open(&doc_bytes(&[text])).unwrap();
    let start = text.as_bytes().windows(3).position(|w| w == b"zzq").unwrap() as u32;
    let end = start + "zzqmisspell".len() as u32;
    v.set_marks("spelling", vec![("0".into(), Pos::new(Path::top(0), start), Pos::new(Path::top(0), end))]);
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), start), focus: Pos::new(Path::top(0), end) });
    v.toggle(Toggle::Bold);
    assert!(!v.overlay(&mut host).marks.is_empty(), "formatting does not move the text a mark addresses");
}

#[test]
fn marks_inside_a_character_are_dropped() {
    let text = "start — zzqmisspell end";
    let mut v = WordView::open(&doc_bytes(&[text])).unwrap();
    let inside_dash = text.find('—').unwrap() as u32 + 1;
    let end = text.len() as u32;
    v.set_marks("spelling", vec![("0".into(), Pos::new(Path::top(0), inside_dash), Pos::new(Path::top(0), end))]);
    assert!(v.overlay(&mut FixedMeasurer::default()).marks.is_empty());
}

#[test]
fn a_list_item_added_in_the_middle_renumbers_the_ones_after_it() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["one"])).unwrap();
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
    v.list(Some(crate::ListKind::Numbers));
    for text in ["two", "three"] {
        v.enter();
        v.insert_text(text);
    }
    v.layout(&mut host);
    v.paint(&mut host, 0);
    // A new item after "one": "two" and "three" move down and must draw as 3. and 4.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
    v.enter();
    v.insert_text("new");
    v.layout(&mut host);
    fn all(items: &[Item], out: &mut Vec<String>) {
        for i in items {
            match i {
                Item::Text { text, .. } => out.push(text.clone()),
                Item::Group { items, .. } => all(items, out),
                _ => {}
            }
        }
    }
    let mut drawn = Vec::new();
    all(&v.paint(&mut host, 0).items, &mut drawn);
    let labels: Vec<&str> = drawn.iter().map(String::as_str).filter(|t| t.ends_with('.') && t.len() <= 3).collect();
    assert_eq!(labels, ["1.", "2.", "3.", "4."], "{drawn:?}");
}

#[test]
fn deleting_row_below_merged_cell_moves_caret_to_merge_owner() {
    use office_core::model::{Cell, Table};
    use office_core::units::Emu;
    let mut doc = Document::new(Kind::Word);
    let mut t = Table::from_text(&[vec!["a".into(), String::new()], vec!["b".into(), "c".into()]], Emu::from_inches(4.0));
    t.rows[0].cells[0].col_span = 2;
    t.rows[0].cells[1] = Cell { covered: true, ..Default::default() };
    doc.body = Body::Flow { blocks: vec![Block::Table(t)] };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut v = WordView::open(&bytes).unwrap();
    // Place caret in row 1, col 1 (directly below the covered cell at row 0, col 1).
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 1, 1, 0]), 0)));
    v.table_op(TableOp::DeleteRow);
    // Caret must land in the merge owner (0, 0), not stay at the deleted row (1, 1).
    assert_eq!(v.selection().focus.path, Path(vec![0, 0, 0, 0]));
    v.table_op(TableOp::InsertRow { below: false });
    assert_eq!(v.selection().focus.path, Path(vec![0, 0, 0, 0]));
}

#[test]
fn spell_delta_tracks_edits_splits_merges_undo_redo_and_unrecorded_mutations() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["alpha", "brwon", "gamma", "delta"])).unwrap();
    // Freshly opened document starts Full.
    assert_eq!(v.spell_delta(), SpellDelta::Full { block_count: 4 });
    v.ack_spell_dirty();
    assert_eq!(v.spell_delta(), SpellDelta::Clean { block_count: 4 });

    // Single-paragraph edit dirties only that block, even after layout() clears layout dirty.
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 5)));
    v.insert_text("x");
    v.layout(&mut host);
    assert_eq!(v.spell_delta(), SpellDelta::Blocks { first: 1, end: 2, old_end: 2, delta: 0, block_count: 4 });
    // Peek does not clear dirty state: editing block 2 expands the dirty window to 1..3.
    v.set_selection(Selection::caret(Pos::new(Path::top(2), 0)));
    v.insert_text("z");
    assert_eq!(v.spell_delta(), SpellDelta::Blocks { first: 1, end: 3, old_end: 3, delta: 0, block_count: 4 });
    v.ack_spell_dirty();
    assert_eq!(v.spell_delta(), SpellDelta::Clean { block_count: 4 });

    // Paragraph split via Enter: replaces block 1 with blocks 1..3 (delta +1).
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 2)));
    v.enter();
    assert_eq!(v.spell_delta(), SpellDelta::Blocks { first: 1, end: 3, old_end: 2, delta: 1, block_count: 5 });
    v.ack_spell_dirty();

    // Paragraph merge via Backspace at start of block 2: replaces blocks 1..3 with block 1 (delta -1).
    v.set_selection(Selection::caret(Pos::new(Path::top(2), 0)));
    v.backspace(false);
    assert_eq!(v.spell_delta(), SpellDelta::Blocks { first: 1, end: 2, old_end: 3, delta: -1, block_count: 4 });
    v.ack_spell_dirty();

    // Undo restores the split (delta +1), redo merges again (delta -1).
    assert!(v.undo());
    assert_eq!(v.spell_delta(), SpellDelta::Blocks { first: 1, end: 3, old_end: 2, delta: 1, block_count: 5 });
    v.ack_spell_dirty();
    assert!(v.redo());
    assert_eq!(v.spell_delta(), SpellDelta::Blocks { first: 1, end: 2, old_end: 3, delta: -1, block_count: 4 });
    v.ack_spell_dirty();

    // Unrecorded body mutation promotes to Full before and after layout().
    let _ = v.blocks_mut(StoryId::Body);
    assert_eq!(v.spell_delta(), SpellDelta::Full { block_count: 4 });
    v.layout(&mut host);
    assert_eq!(v.spell_delta(), SpellDelta::Full { block_count: 4 });
}

#[test]
fn incremental_patch_marks_matches_full_scan_across_edits_splits_merges_and_undo() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&[
        "hello zzqone world",
        "second zzqtwo line",
        "third clean paragraph",
        "fourth zzqfour end",
        "fifth zzqfive tail",
    ]))
    .unwrap();

    // Deterministic fake spellchecker: words starting with "zzq" are misspelled.
    let mut next_id = 0u64;
    let mut find_bad = |paras: &[(Vec<u32>, String)]| -> Vec<(String, Pos, Pos)> {
        let mut out = Vec::new();
        for (path, text) in paras {
            let mut at = 0usize;
            for part in text.split_inclusive(|c: char| !c.is_alphanumeric()) {
                let word = part.trim_end_matches(|c: char| !c.is_alphanumeric());
                if word.starts_with("zzq") {
                    next_id += 1;
                    let from = Pos::new(Path(path.clone()), at as u32);
                    let to = Pos::new(Path(path.clone()), (at + word.len()) as u32);
                    out.push((next_id.to_string(), from, to));
                }
                at += part.len();
            }
        }
        out
    };

    let mut sync_incremental = |v: &mut WordView| match v.spell_delta() {
        SpellDelta::Clean { .. } => {}
        SpellDelta::Full { block_count } => {
            let paras = v.paragraphs_in_blocks(0, block_count);
            v.set_marks("spelling", find_bad(&paras));
            v.ack_spell_dirty();
        }
        SpellDelta::Blocks { first, end, old_end, delta, .. } => {
            let paras = v.paragraphs_in_blocks(first, end);
            v.patch_marks("spelling", first, old_end, delta, &[], find_bad(&paras));
            v.ack_spell_dirty();
        }
    };

    let assert_matches_full = |v: &mut WordView, host: &mut FixedMeasurer, step: &str| {
        let inc_overlay = v.overlay(host).marks;
        let inc_spans: Vec<(Path, u32, u32)> = {
            let mut s: Vec<_> =
                v.marks.iter().filter(|m| m.set == "spelling").map(|m| (m.from.path.clone(), m.from.offset, m.to.offset)).collect();
            s.sort();
            s
        };
        let all_paras = v.paragraphs_in_blocks(0, v.body_block_count() as u32);
        let mut full_spans: Vec<(Path, u32, u32)> = Vec::new();
        for (path, text) in &all_paras {
            let mut at = 0usize;
            for part in text.split_inclusive(|c: char| !c.is_alphanumeric()) {
                let word = part.trim_end_matches(|c: char| !c.is_alphanumeric());
                if word.starts_with("zzq") {
                    full_spans.push((Path(path.clone()), at as u32, (at + word.len()) as u32));
                }
                at += part.len();
            }
        }
        full_spans.sort();
        assert_eq!(inc_spans, full_spans, "incremental spans diverged at step: {step}");
        assert_eq!(inc_overlay.len(), full_spans.len(), "overlay mark count diverged at step: {step}");
    };

    sync_incremental(&mut v);
    assert_matches_full(&mut v, &mut host, "initial");

    // Sequence of edits, splits, merges, multi-block deletes, inserts, undos, redos, and learn-word removals.
    v.set_selection(Selection::caret(Pos::new(Path::top(2), 6)));
    v.insert_text("zzqadded ");
    sync_incremental(&mut v);
    assert_matches_full(&mut v, &mut host, "insert typo in middle");

    // Split paragraph 1 in the middle of "zzqtwo".
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 10)));
    v.enter();
    sync_incremental(&mut v);
    assert_matches_full(&mut v, &mut host, "split paragraph");

    // Combine two edits before syncing (split + insert in another block).
    v.set_selection(Selection::caret(Pos::new(Path::top(4), 0)));
    v.insert_text("zzqmulti ");
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
    v.enter();
    sync_incremental(&mut v);
    assert_matches_full(&mut v, &mut host, "batched multi-block edit + split");

    // Merge paragraphs back via Backspace.
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    v.backspace(false);
    sync_incremental(&mut v);
    assert_matches_full(&mut v, &mut host, "merge paragraph");

    // Delete blocks in the middle.
    v.delete_blocks(&[], 1, 2).unwrap();
    sync_incremental(&mut v);
    assert_matches_full(&mut v, &mut host, "delete_blocks");

    // Insert new paragraphs.
    v.insert_paragraphs(&[], 1, &[0], &[("zzqins1 ok".into(), None), ("ok zzqins2".into(), None)]).unwrap();
    sync_incremental(&mut v);
    assert_matches_full(&mut v, &mut host, "insert_paragraphs");

    // Multiple undos and redos.
    for i in 0..5 {
        if v.undo() {
            sync_incremental(&mut v);
            assert_matches_full(&mut v, &mut host, &format!("undo #{i}"));
        }
    }
    for i in 0..5 {
        if v.redo() {
            sync_incremental(&mut v);
            assert_matches_full(&mut v, &mut host, &format!("redo #{i}"));
        }
    }

    // Remove specific mark ids (simulating Learn Spelling / Ignore Spelling).
    let target_id = v.marks[0].id.clone();
    let before_count = v.marks.len();
    v.patch_marks("spelling", 0, 0, 0, std::slice::from_ref(&target_id), Vec::new());
    assert_eq!(v.marks.len(), before_count - 1);
    assert!(v.marks.iter().all(|m| m.id != target_id));
    assert_eq!(v.overlay(&mut host).marks.len(), before_count - 1);
}

#[test]
fn page_block_range_locates_visible_blocks_on_multi_page_doc() {
    let mut host = FixedMeasurer::default();
    let texts: Vec<String> = (0..120).map(|i| format!("paragraph number {i} with enough text to span pages")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut v = WordView::open(&doc_bytes(&refs)).unwrap();
    v.layout(&mut host);
    assert!(v.page_count() >= 2, "expected multiple pages, got {}", v.page_count());
    let (s0, e0) = v.page_block_range(0, 0).expect("page 0 range");
    let (s1, e1) = v.page_block_range(1, 1).expect("page 1 range");
    assert_eq!(s0, 0);
    assert!(e0 > s0 && e0 < 120);
    assert!(s1 >= e0.saturating_sub(1) && e1 > s1);
}

#[test]
fn overlay_mark_cache_reuses_rects_across_caret_moves_and_invalidates_on_edit() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["hello zzqbad world", "second line"])).unwrap();
    v.layout(&mut host);
    v.set_marks("spelling", vec![("1".into(), Pos::new(Path::top(0), 6), Pos::new(Path::top(0), 12))]);
    let o1 = v.overlay(&mut host);
    assert_eq!(o1.marks.len(), 1);
    assert!(v.marks[0].cached.is_some());
    let key1 = v.marks_key();
    assert!(key1.is_some());

    // Caret move preserves revision and marks_version, keeping marks_key and cached mark rects identical.
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 3)));
    assert_eq!(v.marks_key(), key1);
    let o2 = v.overlay(&mut host);
    assert_eq!(o2.marks, o1.marks);

    // Editing shifts text and bumps revision, invalidating marks_key and cached mark rects cleanly.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.insert_text("prefix ");
    let o3 = v.overlay(&mut host);
    assert_ne!(v.marks_key(), key1);
    assert_ne!(o3.marks[0].1, o1.marks[0].1);
}

#[test]
fn windowed_marks_in_pages_matches_full_overlay_across_sets_and_spans() {
    let mut host = FixedMeasurer::default();
    let texts: Vec<String> =
        (0..150).map(|i| format!("Paragraph {i:03} with repeated target phrase and zzqtypo word to span multiple pages.")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut v = WordView::open(&doc_bytes(&refs)).unwrap();
    v.layout(&mut host);
    let page_count = v.page_count();
    assert!(page_count >= 4, "expected at least 4 pages, got {page_count}");

    // Seed Find marks, spelling squiggles, and both single-paragraph and multi-paragraph comment marks.
    let search_marks: Vec<_> = v
        .find("target", false, false)
        .into_iter()
        .enumerate()
        .map(|(i, (p, a, b))| (format!("s{i}"), Pos::new(p.clone(), a), Pos::new(p, b)))
        .collect();
    v.set_marks("search", search_marks);

    let spell_marks: Vec<_> = (0..150)
        .step_by(2)
        .map(|i| {
            let at = texts[i].find("zzqtypo").unwrap() as u32;
            (format!("sp{i}"), Pos::new(Path::top(i as u32), at), Pos::new(Path::top(i as u32), at + 7))
        })
        .collect();
    v.set_marks("spelling", spell_marks);

    v.set_marks(
        "comments",
        vec![
            ("c0".into(), Pos::new(Path::top(0), 0), Pos::new(Path::top(0), 13)),
            ("c_span".into(), Pos::new(Path::top(20), 5), Pos::new(Path::top(90), 15)),
        ],
    );

    let core = v.overlay_core(&mut host);
    assert!(core.marks.is_empty(), "overlay_core must omit body marks");
    assert!(core.caret.is_some());
    let key_before = v.marks_key();
    assert!(key_before.is_some());

    let full = v.overlay(&mut host);
    assert!(full.marks.len() > 200);

    // Every single-page and multi-page window must match filtering full.marks exactly.
    for p in 0..page_count {
        let got = v.marks_in_pages(&mut host, p, p);
        let expected: Vec<_> = full.marks.iter().filter(|m| m.0 == p).cloned().collect();
        assert_eq!(got, expected, "page {p} marks mismatch");
    }
    for lo in 0..page_count {
        for hi in lo..page_count {
            let got = v.marks_in_pages(&mut host, lo, hi);
            let expected: Vec<_> = full.marks.iter().filter(|m| m.0 >= lo && m.0 <= hi).cloned().collect();
            assert_eq!(got, expected, "window {lo}..={hi} marks mismatch");
        }
    }

    // Moving the caret preserves marks_key so JS skips re-fetching marks.
    v.set_selection(Selection::caret(Pos::new(Path::top(50), 4)));
    let core2 = v.overlay_core(&mut host);
    assert!(core2.marks.is_empty());
    assert_ne!(core2.caret, core.caret);
    assert_eq!(v.marks_key(), key_before);

    // Editing a body paragraph updates marks_key and stays exact against full overlay.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.insert_text("Updated ");
    assert_ne!(v.marks_key(), key_before);
    let full_after = v.overlay(&mut host);
    let win01 = v.marks_in_pages(&mut host, 0, 1);
    let expected01: Vec<_> = full_after.marks.iter().filter(|m| m.0 <= 1).cloned().collect();
    assert_eq!(win01, expected01);
}

#[test]
fn patch_marks_drops_multi_paragraph_span_crossing_dirty_block() {
    let mut v = WordView::open(&doc_bytes(&["zero", "one", "two"])).unwrap();
    v.set_marks("comment", vec![("c1".into(), Pos::new(Path::top(0), 0), Pos::new(Path::top(2), 3))]);
    assert_eq!(v.marks.len(), 1);
    // Replacing interior block 1 invalidates the span crossing blocks 0..=2.
    v.patch_marks("comment", 1, 2, 0, &[], Vec::new());
    assert!(v.marks.is_empty());
}

#[test]
fn page_block_range_returns_none_past_end_or_on_empty_body_slice() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["only one paragraph"])).unwrap();
    v.layout(&mut host);
    assert_eq!(v.page_block_range(0, 0), Some((0, 1)));
    assert_eq!(v.page_block_range(5, 6), None);
    // Simulate a notes-only continuation page whose body slice is empty (top == bottom).
    let mut empty_page = v.pages[0].clone();
    empty_page.top = empty_page.bottom;
    v.pages.push(empty_page);
    assert_eq!(v.page_block_range(1, 1), None);
}

#[test]
fn split_paragraphs_lists_each_page_a_paragraph_is_on() {
    let mut host = FixedMeasurer::default();
    let long = "word ".repeat(2500);
    let mut v = WordView::open(&doc_bytes(&["intro", &long, "outro"])).unwrap();
    v.layout(&mut host);
    assert!(v.page_count() >= 2, "expected the long paragraph to need two pages");
    let split = v.split_paragraphs();
    assert_eq!(split.len(), 1, "{split:?}");
    let (path, parts) = (&split[0].path, &split[0].pages);
    assert_eq!(path.0, vec![1]);
    assert!(!split[0].fits, "a paragraph longer than a page never fits on one");
    assert!(parts.len() >= 2);
    assert!(parts.windows(2).all(|w| w[1].0 == w[0].0 + 1), "{parts:?}");
    // Widow control is on by default: no part is a single line.
    assert!(parts.iter().all(|&(_, lines)| lines >= 2), "{parts:?}");
}

#[test]
fn direct_looks_count_characters_per_font() {
    let v = WordView::open(&doc_bytes(&["plain text", "", "more"])).unwrap();
    let looks = v.direct_looks();
    assert_eq!(looks.len(), 2, "empty paragraphs are left out");
    assert_eq!(looks[0].chars, 9);
    assert_eq!(looks[0].fonts, vec![(None, 9)]);
}

#[test]
fn an_empty_font_or_zero_size_takes_the_direct_one_away() {
    let mut v = WordView::open(&doc_bytes(&["some text"])).unwrap();
    v.select_all();
    v.set_font("Georgia");
    v.set_size(30);
    assert_eq!(v.direct_looks()[0].fonts, vec![(Some("Georgia".to_string()), 8)]);
    v.set_font("");
    v.set_size(0);
    let look = &v.direct_looks()[0];
    assert_eq!(look.fonts, vec![(None, 8)]);
    assert_eq!(look.sizes, vec![(None, 8)]);
}

#[test]
fn blank_documents_start_on_a4_or_letter() {
    let mut host = FixedMeasurer::default();
    for (letter, size) in [(false, (11_906, 16_838)), (true, (12_240, 15_840))] {
        let mut v = WordView::blank(letter);
        v.layout(&mut host);
        let s = v.page_setup_state();
        assert_eq!((s.page_width_twips, s.page_height_twips), size);
        assert_eq!((s.margins_twips.top, s.margins_twips.left), (1440, 1440));
        assert!(!v.can_undo(), "the paper is part of the new document, not an edit");
        let saved = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let xml = String::from_utf8(saved.part("word/document.xml").unwrap().to_vec()).unwrap();
        assert!(xml.contains(&format!(r#"<w:pgSz w:w="{}" w:h="{}"/>"#, size.0, size.1)), "{xml}");
    }
}

fn assert_view_matches_full(v: &mut WordView, host: &mut FixedMeasurer, ctx: &str) {
    v.layout(host);
    let inc_pages: Vec<PagePaint> = (0..v.page_count()).map(|p| v.paint(host, p)).collect();
    let inc_overlay = v.overlay(host);
    let inc_labels = v.labels.clone();

    let mut fresh = WordView::from_document(v.doc.clone());
    fresh.set_selection(v.selection().clone());
    fresh.layout_full(host);
    let full_pages: Vec<PagePaint> = (0..fresh.page_count()).map(|p| fresh.paint(host, p)).collect();
    let full_overlay = fresh.overlay(host);

    assert_eq!(inc_pages.len(), full_pages.len(), "{ctx}: page count mismatch");
    for (p, (a, b)) in inc_pages.iter().zip(&full_pages).enumerate() {
        assert_eq!(a.width, b.width, "{ctx}: page {p} width");
        assert_eq!(a.height, b.height, "{ctx}: page {p} height");
        assert_eq!(a.items, b.items, "{ctx}: page {p} items");
    }
    assert_eq!(inc_overlay.caret, full_overlay.caret, "{ctx}: caret");
    assert_eq!(inc_overlay.rects, full_overlay.rects, "{ctx}: selection rects");
    assert_eq!(inc_labels, fresh.labels, "{ctx}: list labels");
}

#[test]
fn table_cell_typing_preserves_pagination_and_matches_full_layout() {
    use office_core::model::{Cell, Row, Table};
    use office_core::units::Emu;

    let mut doc = Document::new(Kind::Word);
    let rows: Vec<Row> =
        (0..80).map(|r| Row { cells: (0..4).map(|c| Cell::text(format!("R{r}C{c}"))).collect(), ..Default::default() }).collect();
    let tbl = Table { columns: vec![Emu::from_inches(1.4); 4], rows, ..Default::default() };
    doc.body = Body::Flow {
        blocks: vec![
            Block::Paragraph(Paragraph::text("Heading above table")),
            Block::Table(tbl),
            Block::Paragraph(Paragraph::text("Tail")),
        ],
    };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    v.layout(&mut host);
    assert!(v.page_count() >= 2, "expected multi-page table, got {}", v.page_count());

    // 1. Typing in a cell without changing row height keeps pagination_version unchanged.
    let v0 = v.pagination_version();
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 5, 1, 0]), 4)));
    v.insert_text("a");
    v.layout(&mut host);
    assert_eq!(v.pagination_version(), v0, "same-height cell edit must not repaginate");
    assert_view_matches_full(&mut v, &mut host, "same-height edit page 0");

    // 2. Typing on page 1 without changing row height also keeps pagination_version unchanged.
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 60, 2, 0]), 5)));
    v.insert_text("b");
    v.layout(&mut host);
    assert_eq!(v.pagination_version(), v0, "same-height cell edit on page 1 must not repaginate");
    assert_view_matches_full(&mut v, &mut host, "same-height edit page 1");

    // 3. Typing in the paragraph right above the table skips table relayout and repagination.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.insert_text("X ");
    v.layout(&mut host);
    assert_eq!(v.pagination_version(), v0, "same-height paragraph edit above table must not repaginate");
    assert_view_matches_full(&mut v, &mut host, "paragraph above table");

    // 4. Growing a cell so it wraps onto multiple lines updates row heights & pagination.
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 5, 1, 0]), 5)));
    v.insert_text(&" wrapped".repeat(25));
    v.layout(&mut host);
    assert!(v.pagination_version() > v0, "row height growth must update pagination");
    assert_view_matches_full(&mut v, &mut host, "cell row grew");

    // 5. Undoing shrinks the row back cleanly and matches full layout.
    let v1 = v.pagination_version();
    assert!(v.undo());
    v.layout(&mut host);
    assert!(v.pagination_version() > v1, "row height shrink must update pagination");
    assert_view_matches_full(&mut v, &mut host, "cell row shrank via undo");
}

#[test]
fn vertically_merged_table_spanning_page_break_paints_hits_and_selects() {
    use office_core::model::{Cell, Row, Table};
    use office_core::units::Emu;

    let mut doc = Document::new(Kind::Word);
    // Build enough rows so row 40..48 straddles the break between page 0 and page 1.
    let mut rows: Vec<Row> = Vec::new();
    for r in 0..65 {
        if r == 28 {
            rows.push(Row {
                cells: vec![
                    Cell { row_span: 20, ..Cell::text("SPAN_CELL_TOKEN") },
                    Cell { col_span: 2, ..Cell::text("HMERGED_ROW28") },
                    Cell { covered: true, ..Cell::text("") },
                ],
                ..Default::default()
            });
        } else if (29..48).contains(&r) {
            rows.push(Row {
                cells: vec![Cell { covered: true, ..Cell::text("") }, Cell::text(format!("side-{r}-1")), Cell::text(format!("side-{r}-2"))],
                ..Default::default()
            });
        } else {
            rows.push(Row {
                cells: vec![Cell::text(format!("r{r}c0")), Cell::text(format!("r{r}c1")), Cell::text(format!("r{r}c2"))],
                ..Default::default()
            });
        }
    }
    let tbl = Table { columns: vec![Emu::from_inches(1.8); 3], rows, ..Default::default() };
    doc.body = Body::Flow { blocks: vec![Block::Table(tbl), Block::Paragraph(Paragraph::text("After"))] };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    v.layout(&mut host);
    assert!(v.page_count() >= 2, "expected table to span pages");

    // Verify the vertically merged cell actually starts on page 0 and continues onto page 1.
    let (hit_x, hit_y) = {
        let p0 = &v.pages[0];
        let p1 = &v.pages[1];
        let BlockBox::Table(tbox) = &v.sections[0].flow.blocks[0] else { panic!() };
        let span_cell = tbox.cell(28, 0).expect("merged cell");
        assert!(tbox.y + span_cell.y < p0.bottom, "merged cell should start on page 0");
        assert!(tbox.y + span_cell.y + span_cell.height > p1.top + 10.0, "merged cell should extend onto page 1");
        (p1.body_x + tbox.x + span_cell.x + 10.0, p1.body_y + 10.0)
    };

    // Paint matches full layout on every page (vertically merged cell borders/content on page 1 included).
    assert_view_matches_full(&mut v, &mut host, "initial vertical merge across break");

    // Hit-testing on page 1 inside column 0 (covered row on page 1) lands in the merged cell [0, 28, 0, 0].
    let hit_pos = v.hit(&mut host, 1, hit_x, hit_y).expect("hit inside merged cell on page 1");
    assert_eq!(hit_pos.path, Path(vec![0, 28, 0, 0]));

    // Click and select inside the merged cell and edit it; also edit an adjacent covered-row cell.
    assert!(v.click(&mut host, 1, hit_x, hit_y, false, 1));
    v.insert_text(" edited");
    assert_view_matches_full(&mut v, &mut host, "edited vertical merge cell");

    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 46, 1, 0]), 0)));
    v.insert_text(&"grow ".repeat(20));
    assert_view_matches_full(&mut v, &mut host, "grew cell beside vertical merge");
}

#[test]
fn nested_table_and_rtl_table_incremental_edit_hit_and_paint() {
    use office_core::model::{Cell, Row, Table};
    use office_core::units::Emu;

    // 1. Nested table inside an outer table cell.
    let inner = Table {
        columns: vec![Emu::from_inches(1.0); 2],
        rows: vec![
            Row { cells: vec![Cell::text("in00"), Cell::text("in01")], ..Default::default() },
            Row { cells: vec![Cell::text("in10"), Cell::text("in11")], ..Default::default() },
        ],
        ..Default::default()
    };
    let outer = Table {
        columns: vec![Emu::from_inches(2.5), Emu::from_inches(2.5)],
        rows: vec![
            Row {
                cells: vec![
                    Cell { blocks: vec![Block::Paragraph(Paragraph::text("outer-top")), Block::Table(inner)], ..Default::default() },
                    Cell::text("outer-right"),
                ],
                ..Default::default()
            },
            Row { cells: vec![Cell::text("outer-b0"), Cell::text("outer-b1")], ..Default::default() },
        ],
        ..Default::default()
    };
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: vec![Block::Table(outer), Block::Paragraph(Paragraph::text("end"))] };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    v.layout(&mut host);

    // Edit inside nested table cell [0, 0, 0, 1, 1, 1, 0]: same height, then grow.
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 0, 0, 1, 1, 1, 0]), 4)));
    v.insert_text("!");
    assert_view_matches_full(&mut v, &mut host, "nested table same-height edit");
    v.insert_text(&" wrap".repeat(20));
    assert_view_matches_full(&mut v, &mut host, "nested table grown edit");

    // 2. RTL table (`w:bidiVisual`).
    let rtl_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:tbl>
      <w:tblPr><w:bidiVisual/></w:tblPr>
      <w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid>
      <w:tr><w:tc><w:p><w:r><w:t>right-col</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>left-col</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>r1c0</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>r1c1</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl>
    <w:p><w:r><w:t>after</w:t></w:r></w:p>
    <w:sectPr/>
  </w:body>
</w:document>"#;
    let mut pkg = office_core::opc::Package::read(&doc_bytes(&["placeholder"])).unwrap();
    pkg.replace("word/document.xml", rtl_xml.as_bytes().to_vec()).unwrap();
    let mut rv = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    rv.layout(&mut host);

    let ((x0, y0), (x1, y1)) = {
        let BlockBox::Table(rt) = &rv.sections[0].flow.blocks[0] else { panic!() };
        let c0 = rt.cell(0, 0).unwrap();
        let c1 = rt.cell(0, 1).unwrap();
        assert!(c0.x > c1.x, "RTL col 0 should sit to the right of col 1");
        let p0 = &rv.pages[0];
        ((p0.body_x + rt.x + c0.x + 10.0, p0.body_y + rt.y + c0.y + 5.0), (p0.body_x + rt.x + c1.x + 10.0, p0.body_y + rt.y + c1.y + 5.0))
    };
    let hit0 = rv.hit(&mut host, 0, x0, y0).unwrap();
    let hit1 = rv.hit(&mut host, 0, x1, y1).unwrap();
    assert_eq!(hit0.path, Path(vec![0, 0, 0, 0]));
    assert_eq!(hit1.path, Path(vec![0, 0, 1, 0]));

    rv.set_selection(Selection::caret(hit0));
    rv.insert_text(" edit");
    assert_view_matches_full(&mut rv, &mut host, "RTL table incremental edit");
}

#[test]
fn lists_in_document_with_tables_update_soundly_and_skip_when_unchanged() {
    use office_core::model::{Cell, Row, Table};
    use office_core::units::Emu;

    let mut doc = Document::new(Kind::Word);
    let tbl = Table {
        columns: vec![Emu::from_inches(2.0); 2],
        rows: vec![
            Row { cells: vec![Cell::text("cell A"), Cell::text("cell B")], ..Default::default() },
            Row { cells: vec![Cell::text("cell C"), Cell::text("cell D")], ..Default::default() },
        ],
        ..Default::default()
    };
    doc.body = Body::Flow {
        blocks: vec![Block::Paragraph(Paragraph::text("item one")), Block::Table(tbl), Block::Paragraph(Paragraph::text("item two"))],
    };
    let list = crate::add_list(&mut doc, crate::ListKind::Numbers);
    crate::set_list(&mut doc, 0, Some((&list, 0)));
    crate::set_list(&mut doc, 2, Some((&list, 0)));

    let mut host = FixedMeasurer::default();
    let mut v = WordView::from_document(doc);
    v.layout(&mut host);
    assert_eq!(v.labels.get(&Path::top(0)).map(String::as_str), Some("1."));
    assert_eq!(v.labels.get(&Path::top(2)).map(String::as_str), Some("2."));
    assert!(v.labels_ready);
    assert!(!v.all_plain_lists);

    // 1. Typing in a body paragraph with a table present keeps `labels_unchanged = true`.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 4)));
    v.insert_text(" edited");
    assert!(matches!(v.dirty, Dirty::Blocks { labels_unchanged: true, .. }));
    assert_view_matches_full(&mut v, &mut host, "body list edit with table");

    // 2. Typing inside a table cell also keeps `labels_unchanged = true`.
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 1, 0]), 4)));
    v.insert_text(" ok");
    assert!(matches!(v.dirty, Dirty::Blocks { labels_unchanged: true, cell: Some(_), .. }));
    assert_view_matches_full(&mut v, &mut host, "table cell edit with lists in doc");

    // 3. Toggling a numbered list inside a table cell invalidates labels soundly.
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 0, 0]), 0)));
    v.list(Some(crate::ListKind::Numbers));
    assert!(matches!(v.dirty, Dirty::Blocks { labels_unchanged: false, .. }));
    assert_view_matches_full(&mut v, &mut host, "list toggled inside table cell");
    assert!(v.labels.contains_key(&Path(vec![1, 0, 0, 0])));

    // 4. Pressing Enter in body list item 0 renumbers downstream item accurately.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 8)));
    v.enter();
    assert_view_matches_full(&mut v, &mut host, "enter in list before table");
}

#[test]
fn table_change_bars_across_pages_match_tracked_changes() {
    use office_core::model::{Cell, Row, Table};
    use office_core::units::Emu;

    let mut doc = Document::new(Kind::Word);
    let mut rows: Vec<Row> = Vec::new();
    for r in 0..65 {
        if r == 28 {
            rows.push(Row { cells: vec![Cell { row_span: 20, ..Cell::text("vspan-tracked") }, Cell::text("r28c1")], ..Default::default() });
        } else if (29..48).contains(&r) {
            rows.push(Row { cells: vec![Cell { covered: true, ..Cell::text("") }, Cell::text(format!("r{r}c1"))], ..Default::default() });
        } else {
            rows.push(Row { cells: vec![Cell::text(format!("r{r}c0")), Cell::text(format!("r{r}c1"))], ..Default::default() });
        }
    }
    let tbl = Table { columns: vec![Emu::from_inches(2.5); 2], rows, ..Default::default() };
    doc.body = Body::Flow { blocks: vec![Block::Table(tbl), Block::Paragraph(Paragraph::text("Tail"))] };
    let bytes = Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    v.layout(&mut host);
    assert!(v.page_count() >= 2);

    v.set_tracking(true);
    v.set_author("Tester");
    // Tracked edit on page 0.
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 2, 0, 0]), 4)));
    v.insert_text(" INS0");
    // Tracked edit on page 1.
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 58, 1, 0]), 5)));
    v.insert_text(" INS1");
    // Tracked edit in vertically merged cell spanning the page break.
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 28, 0, 0]), 13)));
    v.insert_text(" INSMERGE");

    assert_view_matches_full(&mut v, &mut host, "tracked change bars across multi-page table");

    let count_bars = |items: &[Item]| {
        items.iter().filter(|i| matches!(i, Item::Line { color, x1, x2, .. } if color == "#6b6b6b" && (x1 - x2).abs() < 0.01)).count()
    };
    let bars0 = count_bars(&v.paint(&mut host, 0).items);
    let bars1 = count_bars(&v.paint(&mut host, 1).items);
    assert!(bars0 >= 1, "page 0 should show change bars, got {bars0}");
    assert!(bars1 >= 1, "page 1 should show change bars, got {bars1}");
}

fn body_texts(v: &WordView) -> Vec<String> {
    v.body()
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => office_engine::text::flat(p).text,
            Block::Table(_) => "[table]".into(),
            Block::Raw { .. } => "[raw]".into(),
        })
        .collect()
}

fn para_at(v: &WordView, i: usize) -> &Paragraph {
    let Block::Paragraph(p) = &v.body()[i] else { panic!("not a paragraph") };
    p
}

/// Where the first line of a body page starts.
fn top_of_page(v: &WordView) -> f64 {
    emu_px(v.sections[0].section.margin_top)
}

#[test]
fn a_page_break_starts_a_new_paragraph_as_one_step() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Title page", "Chapter"])).unwrap();
    v.sel = Selection::caret(Pos::new(Path::top(0), 10));
    v.page_break();
    v.insert_text("Intro");
    v.set_style("Heading1");
    assert_eq!(body_texts(&v), ["Title page\u{c}", "Intro", "Chapter"]);
    assert_eq!(para_at(&v, 0).props.style, None);
    assert_eq!(para_at(&v, 1).props.style.as_deref(), Some("Heading1"));
    // The new paragraph starts at the top of the second page.
    v.layout(&mut host);
    let caret = v.overlay(&mut host).caret.unwrap();
    assert_eq!(caret.0, 1);
    assert!((caret.2 - top_of_page(&v)).abs() < 0.1, "{caret:?}");

    // Before a heading's text, the break doesn't take the heading's style with it.
    v.sel = Selection::caret(Pos::new(Path::top(1), 0));
    v.page_break();
    assert_eq!(body_texts(&v), ["Title page\u{c}", "\u{c}", "Intro", "Chapter"]);
    assert_eq!(para_at(&v, 1).props.style, None);
    assert_eq!(para_at(&v, 2).props.style.as_deref(), Some("Heading1"));
    v.undo();
    assert_eq!(body_texts(&v), ["Title page\u{c}", "Intro", "Chapter"]);
    v.redo();
    assert_eq!(body_texts(&v), ["Title page\u{c}", "\u{c}", "Intro", "Chapter"]);

    // Saved and opened again, it's the same.
    let again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(body_texts(&again), body_texts(&v));
}

#[test]
fn tables_and_headers_start_in_the_documents_font() {
    let times = |v: &WordView| {
        let s = v.state_now();
        (s.font.unwrap(), s.size.unwrap())
    };
    let want = ("Times New Roman".to_string(), 24);
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Heading", "A paragraph of body text", ""])).unwrap();
    v.sel = Selection { anchor: Pos::new(Path::top(1), 0), focus: Pos::new(Path::top(2), 0) };
    v.set_font("Times New Roman");
    v.set_size(24);
    v.sel = Selection::caret(Pos::new(Path::top(0), 7));
    v.set_style("Heading1");
    v.layout(&mut host);

    // From a heading, a table takes the body text's font rather than the heading's.
    v.insert_table(1, 1);
    assert_eq!(times(&v), want);
    v.table_op(TableOp::InsertRow { below: true });
    assert_eq!(times(&v), want);
    v.table_op(TableOp::InsertColumn { right: true });
    assert_eq!(times(&v), want);
    v.layout(&mut host);
    assert!(v.edit_header_footer(0, StoryKind::Header));
    assert_eq!(times(&v), want);
    v.insert_text("Running head");
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    again.layout(&mut host);
    assert!(again.edit_header_footer(0, StoryKind::Header));
    assert_eq!(times(&again), want);

    // A document in its style's font sets nothing on them.
    let mut plain = WordView::open(&doc_bytes(&["Text"])).unwrap();
    plain.layout(&mut host);
    plain.insert_table(1, 1);
    let at = plain.sel.focus.path.clone();
    assert_eq!(office_engine::pos::para(plain.body(), &at).unwrap().mark, None);
}

#[test]
fn a_page_break_that_ends_a_document_still_makes_a_page() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["one", "two"])).unwrap();
    v.sel = Selection::caret(Pos::new(Path::top(1), 3));
    v.page_break();
    v.backspace(false);
    assert_eq!(body_texts(&v), ["one", "two\u{c}"]);
    v.layout(&mut host);
    assert_eq!(v.page_count(), 2);
}

#[test]
fn indents_and_spacing_are_set_as_words_dialog_shows_them() {
    let at = |v: &WordView| v.state_now().indents;
    let set = |left, first_line, before, after| ParaIndents { left, first_line, before, after, right: None };
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Works cited entry", "Body", "Item"])).unwrap();
    v.layout(&mut host);
    v.sel = Selection::caret(Pos::new(Path::top(0), 0));
    // A hanging indent moves the other lines in and leaves the first where it was.
    v.set_indents(set(None, Some(-720), Some(0), Some(0)));
    let p = para_at(&v, 0);
    assert_eq!((p.props.indent_start, p.props.indent_first_line), (Some(Emu::from_twips(720)), Some(Emu::from_twips(-720))));
    assert_eq!(at(&v), ParaIndents { left: Some(0), right: Some(0), first_line: Some(-720), before: Some(0), after: Some(0) });
    v.layout(&mut host);
    // Moving it keeps the hang; taking the hang away leaves the edge.
    v.set_indents(set(Some(360), None, None, None));
    assert_eq!(para_at(&v, 0).props.indent_start, Some(Emu::from_twips(1080)));
    v.set_indents(set(None, Some(0), None, None));
    assert_eq!(para_at(&v, 0).props.indent_start, Some(Emu::from_twips(360)));
    v.undo();
    assert_eq!((at(&v).left, at(&v).first_line), (Some(360), Some(-720)));

    // Over several paragraphs, only what they share shows.
    v.sel = Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(1), 1) };
    assert_eq!((at(&v).left, at(&v).first_line, at(&v).right), (None, None, Some(0)));
    v.set_indents(set(None, None, None, Some(240)));
    assert_eq!((at(&v).after, at(&v).left), (Some(240), None));

    // A list item's own indents are its list's until they're set.
    v.sel = Selection::caret(Pos::new(Path::top(2), 0));
    v.list(Some(crate::ListKind::Numbers));
    assert_eq!((at(&v).left, at(&v).first_line), (Some(360), Some(-360)));
    v.set_indents(set(Some(0), None, None, None));
    v.indent(1);
    assert_eq!(at(&v).left, Some(720), "a level deeper moves an item with an indent of its own too");
    v.indent(-1);
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    again.sel = v.sel.clone();
    assert_eq!((at(&again).left, at(&again).first_line), (Some(0), Some(-360)));
    again.sel = Selection::caret(Pos::new(Path::top(0), 0));
    assert_eq!(at(&again), ParaIndents { left: Some(360), right: Some(0), first_line: Some(-720), before: Some(0), after: Some(240) });

    // The indent buttons go on from where the paragraph's edge is.
    again.indent(-1);
    assert_eq!((at(&again).left, at(&again).first_line), (Some(0), Some(-720)));

    // Left is the left of the page in a right-to-left paragraph too.
    again.set_direction(true);
    again.set_indents(set(Some(360), None, None, None));
    let p = para_at(&again, 0);
    assert_eq!((p.props.indent_start, p.props.indent_end), (Some(Emu::from_twips(720)), Some(Emu::from_twips(360))));
    assert_eq!((at(&again).left, at(&again).right), (Some(360), Some(0)));
}

#[test]
fn increasing_the_indent_goes_on_from_the_level_a_style_gives() {
    let mut v = WordView::open(&doc_bytes(&["Item"])).unwrap();
    v.list(Some(crate::ListKind::Numbers));
    let (num, _) = crate::list_of(&v.doc, para_at(&v, 0)).unwrap();
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let mut edit = |part: &str, from: &str, to: &str| {
        let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        assert!(xml.contains(from), "{xml}");
        pkg.replace(part, xml.replacen(from, to, 1).into_bytes()).unwrap();
    };
    // As a numbered heading is: the style names the list, and the list's level names the style.
    let style = format!(
        r#"<w:style w:type="paragraph" w:styleId="Clause"><w:name w:val="Clause"/><w:pPr><w:numPr><w:numId w:val="{num}"/></w:numPr></w:pPr></w:style></w:styles>"#
    );
    edit("word/styles.xml", "</w:styles>", &style);
    edit("word/numbering.xml", r#"<w:lvl w:ilvl="1">"#, r#"<w:lvl w:ilvl="1"><w:pStyle w:val="Clause"/>"#);
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (a, b) = (xml.find("<w:pPr>").unwrap(), xml.find("</w:pPr>").unwrap());
    let own = r#"<w:pPr><w:pStyle w:val="Clause"/><w:ind w:left="1000" w:hanging="360"/>"#;
    pkg.replace("word/document.xml", format!("{}{own}{}", &xml[..a], &xml[b..]).into_bytes()).unwrap();

    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.indent(1);
    assert_eq!(crate::list_of(&v.doc, para_at(&v, 0)), Some((num, 2)));
    assert_eq!(para_at(&v, 0).props.indent_start, Some(Emu::from_twips(1720)));
}

#[test]
fn a_headers_text_names_its_page_fields_however_they_are_written() {
    let xml =
        |s: &str| Inline::Raw { xml: office_core::xml::parse_element(&s.replacen('>', &format!(" xmlns:w=\"{}\">", ns::W), 1)).unwrap() };
    let run = |inner: &str| xml(&format!("<w:r>{inner}</w:r>"));
    let field = |instr: &str, shows: &str| {
        vec![
            run(r#"<w:fldChar w:fldCharType="begin"/>"#),
            run(&format!("<w:instrText> {instr} </w:instrText>")),
            run(r#"<w:fldChar w:fldCharType="separate"/>"#),
            Inline::Text(office_core::model::Run { text: shows.into(), ..Default::default() }),
            run(r#"<w:fldChar w:fldCharType="end"/>"#),
        ]
    };
    let mut p = Paragraph::text("Page ");
    p.content.extend(field("PAGE \\* MERGEFORMAT", "7"));
    p.content.push(Inline::Text(office_core::model::Run { text: " of ".into(), ..Default::default() }));
    p.content.push(xml(r#"<w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>9</w:t></w:r></w:fldSimple>"#));
    p.content.push(Inline::Text(office_core::model::Run { text: ", see ".into(), ..Default::default() }));
    p.content.extend(field("PAGEREF intro", "3"));
    assert_eq!(super::resolve::text_with_page_fields(&p), "Page {page} of {pages}, see 3");
}

/// The marks drawn for notes on every page: references in the text and the notes' own.
fn drawn_marks(v: &mut WordView, host: &mut FixedMeasurer) -> Vec<String> {
    v.layout(host);
    (0..v.page_count())
        .flat_map(|page| v.paint(host, page).items)
        .filter_map(|i| match i {
            Item::Text { text, .. } if !text.trim().is_empty() && text.trim().chars().all(|c| c.is_ascii_digit()) => {
                Some(text.trim().to_string())
            }
            _ => None,
        })
        .collect()
}

fn note_texts(v: &WordView) -> Vec<String> {
    let numbers = &v.extras.note_numbers[crate::NoteKind::Footnote as usize];
    let mut notes: Vec<(u32, String)> = word(&v.doc)
        .unwrap()
        .notes
        .iter()
        .filter_map(|n| Some((*numbers.get(&n.id)?, office_core::model::blocks_text(&n.blocks).replace('\u{fffc}', "").trim().to_string())))
        .collect();
    notes.sort();
    notes.into_iter().map(|(_, t)| t).collect()
}

fn footnote(v: &mut WordView, host: &mut FixedMeasurer, block: u32, offset: u32, text: &str) {
    v.set_selection(Selection::caret(Pos::new(Path::top(block), offset)));
    assert!(v.insert_note(host, NoteKind::Footnote));
    v.insert_text(text);
    v.exit_header_footer();
}

#[test]
fn footnotes_are_numbered_in_the_order_of_the_text_and_saved() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["First", "Second", "Third"])).unwrap();
    v.layout(&mut host);
    footnote(&mut v, &mut host, 1, 6, "about the second");
    // Back in the text, just after the mark.
    assert_eq!(v.sel.focus, Pos::new(Path::top(1), 9));
    assert_eq!(drawn_marks(&mut v, &mut host), ["1", "1"]);
    // One put in before it takes its number.
    footnote(&mut v, &mut host, 0, 5, "about the first");
    footnote(&mut v, &mut host, 2, 5, "about the third");
    v.layout(&mut host);
    assert_eq!(note_texts(&v), ["about the first", "about the second", "about the third"]);
    assert_eq!(drawn_marks(&mut v, &mut host), ["1", "2", "3", "1", "2", "3"]);
    let (pages, _) = paginate::paginate_full(&mut v, &mut host);
    assert_eq!(pages[0].footnotes, v.pages[0].footnotes);

    // Deleting a mark takes its note away and renumbers the rest; undo brings it back.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 8)));
    v.backspace(false);
    v.layout(&mut host);
    assert_eq!(note_texts(&v), ["about the second", "about the third"]);
    assert_eq!(drawn_marks(&mut v, &mut host), ["1", "2", "1", "2"]);
    v.undo();
    v.layout(&mut host);
    assert_eq!(note_texts(&v), ["about the first", "about the second", "about the third"]);

    // Undoing the insertion leaves no note in the file.
    v.undo();
    v.undo();
    let bytes = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    let part = |name: &str| String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    let notes = part("word/footnotes.xml");
    assert_eq!(notes.matches("<w:footnote ").count(), 4, "two separators and two notes: {notes}");
    assert!(!notes.contains("third"), "{notes}");
    assert!(part("word/settings.xml").contains(r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr>"#));
    assert!(part("word/styles.xml").contains(r#"w:styleId="FootnoteText""#));
    assert!(part("word/_rels/document.xml.rels").contains("footnotes.xml"));
    assert!(pkg.content_type("word/footnotes.xml").is_some_and(|t| t.contains("footnotes+xml")));

    let mut again = WordView::open(&bytes).unwrap();
    again.layout(&mut host);
    assert_eq!(note_texts(&again), ["about the first", "about the second"]);
    // Adding to a file that has notes keeps them.
    footnote(&mut again, &mut host, 2, 5, "a new third");
    // LibreOffice pairs the references, in order, with the notes in the order of their ids.
    let in_id_order = |bytes: &[u8]| {
        let pkg = office_core::opc::Package::read(bytes).unwrap();
        let xml = String::from_utf8(pkg.part("word/footnotes.xml").unwrap().to_vec()).unwrap();
        let ids: Vec<i32> = xml
            .split("<w:footnote ")
            .skip(3)
            .map(|n| n.split("w:id=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap())
            .collect();
        assert!(ids.is_sorted(), "{xml}");
        let body = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
        let refs: Vec<i32> =
            body.split("<w:footnoteReference w:id=\"").skip(1).map(|r| r.split('"').next().unwrap().parse().unwrap()).collect();
        assert_eq!(refs, ids[..refs.len()], "{body}");
        ["first", "second", "third"].map(|t| xml.find(t).unwrap())
    };
    let bytes = again.save().unwrap();
    assert!(in_id_order(&bytes).is_sorted());
    let mut again = WordView::open(&bytes).unwrap();
    again.layout(&mut host);
    assert_eq!(note_texts(&again), ["about the first", "about the second", "a new third"]);
    // A note whose reference is deleted goes last, and undo after saving still finds it.
    again.set_selection(Selection { anchor: Pos::new(Path::top(0), 5), focus: Pos::new(Path::top(0), 8) });
    again.backspace(false);
    let [first, second, third] = in_id_order(&again.save().unwrap());
    assert!(second < third && third < first);
    again.undo();
    again.layout(&mut host);
    assert_eq!(note_texts(&again), ["about the first", "about the second", "a new third"]);
    assert_eq!(drawn_marks(&mut again, &mut host), ["1", "2", "3", "1", "2", "3"]);
    assert!(in_id_order(&again.save().unwrap()).is_sorted());
}

#[test]
fn a_copied_footnote_reference_gets_a_note_of_its_own() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["First", "Second"])).unwrap();
    v.layout(&mut host);
    footnote(&mut v, &mut host, 0, 5, "note");
    let all = Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 8) };
    let end = |v: &WordView| Selection::caret(Pos::new(Path::top(1), office_engine::text::len(para_at(v, 1))));
    v.set_selection(all.clone());
    let (_, json) = v.copy();
    v.set_selection(end(&v));
    v.paste("", Some(&json));
    v.layout(&mut host);
    assert_eq!(note_texts(&v), ["note", "note"]);
    let saved = String::from_utf8(office_core::opc::Package::read(&v.save().unwrap()).unwrap().part("word/document.xml").unwrap().to_vec())
        .unwrap();
    assert!(!saved.contains("writanNote"), "{saved}");
    v.undo();

    // Cut and pasted, it keeps its note.
    v.set_selection(all);
    let (_, json) = v.cut();
    v.set_selection(end(&v));
    v.paste("", Some(&json));
    v.layout(&mut host);
    assert_eq!(note_texts(&v), ["note"]);
    assert_eq!(word(&v.doc).unwrap().notes.len(), 2);

    // Into a document without the notes' styles, which come along.
    let mut blank = WordView::open(&doc_bytes(&["Text"])).unwrap();
    blank.paste("", Some(&json));
    let saved = office_core::opc::Package::read(&blank.save().unwrap()).unwrap();
    let styles = String::from_utf8(saved.part("word/styles.xml").unwrap().to_vec()).unwrap();
    assert!(styles.contains(r#""FootnoteText""#) && styles.contains(r#""FootnoteReference""#));

    // Into another document, whose own note has the same id.
    let mut other = WordView::open(&doc_bytes(&["Text"])).unwrap();
    other.layout(&mut host);
    footnote(&mut other, &mut host, 0, 0, "its own");
    other.set_selection(Selection::caret(Pos::new(Path::top(0), 7)));
    other.paste("", Some(&json));
    other.layout(&mut host);
    assert_eq!(note_texts(&other), ["its own", "note"]);
    // A header can't have footnotes.
    assert!(other.edit_header_footer(0, StoryKind::Header));
    other.paste("", Some(&json));
    assert_eq!(office_core::model::blocks_text(other.blocks(other.story)), "First");
    assert!(!other.insert_note(&mut host, NoteKind::Footnote));
}

#[test]
fn saving_renumbers_references_inside_content_controls_too() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["First", "Second"])).unwrap();
    v.layout(&mut host);
    footnote(&mut v, &mut host, 0, 5, "note one");
    footnote(&mut v, &mut host, 1, 6, "note two");
    let bytes = v.save().unwrap();
    // The second paragraph in a block control, whose content is kept whole.
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (a, b) = (xml.rfind("<w:p ").unwrap(), xml.rfind("</w:p>").unwrap() + 6);
    let control = format!("{}<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt><w:p/>{}", &xml[..a], &xml[a..b], &xml[b..]);
    pkg.replace("word/document.xml", control.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    footnote(&mut v, &mut host, 0, 0, "note zero");
    let bytes = v.save().unwrap();
    // What's drawn for the control changes along with its markup.
    assert_eq!(drawn_marks(&mut v, &mut host), ["1", "2", "3", "1", "2", "3"]);
    let mut again = WordView::open(&bytes).unwrap();
    again.layout(&mut host);
    assert_eq!(note_texts(&again), ["note zero", "note one", "note two"]);
}

#[test]
fn a_footnote_in_one_cell_renumbers_the_mark_in_the_next() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["Text"])).unwrap();
    v.layout(&mut host);
    v.insert_table(1, 2);
    let first = v.sel.clone();
    v.tab(false);
    for sel in [v.sel.clone(), first] {
        v.set_selection(sel);
        v.layout(&mut host);
        assert!(v.insert_note(&mut host, NoteKind::Footnote));
        v.exit_header_footer();
    }
    assert_eq!(drawn_marks(&mut v, &mut host), ["1", "2", "1", "2"]);
}

/// A contract: clauses 1. and 1.1 and (a), each with a bookmark named after what it says, then
/// paragraphs of plain text with `{instruction|result}` for fields.
fn contract(clauses: &[(u8, &str)], text: &[&str]) -> WordView {
    let mut v = WordView::open(&doc_bytes(&["x"])).unwrap();
    v.list(Some(crate::ListKind::Numbers));
    let (num, _) = crate::list_of(&v.doc, para_at(&v, 0)).unwrap();
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let numbering = String::from_utf8(pkg.part("word/numbering.xml").unwrap().to_vec()).unwrap();
    let mut levels = String::new();
    for (i, (format, text)) in [("decimal", "%1."), ("decimal", "%1.%2"), ("lowerLetter", "(%3)")].iter().enumerate() {
        levels += &format!(
            r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/></w:lvl>"#
        );
    }
    let (a, b) = (numbering.find("<w:lvl ").unwrap(), numbering.rfind("</w:lvl>").unwrap() + 8);
    pkg.replace("word/numbering.xml", format!("{}{levels}{}", &numbering[..a], &numbering[b..]).into_bytes()).unwrap();
    let mut body = String::new();
    for (i, (level, says)) in clauses.iter().enumerate() {
        body += &format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:bookmarkStart w:id="{i}" w:name="{says}"/><w:r><w:t>{says}</w:t></w:r><w:bookmarkEnd w:id="{i}"/></w:p>"#
        );
    }
    for t in text {
        let mut runs = String::new();
        for (k, piece) in t.split(['{', '}']).enumerate() {
            runs += &match piece.split_once('|').filter(|_| k % 2 == 1) {
                Some((instr, result)) => format!(
                    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
                ),
                None => format!(r#"<w:r><w:t xml:space="preserve">{piece}</w:t></w:r>"#),
            };
        }
        body += &format!("<w:p>{runs}</w:p>");
    }
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let (a, b) = (xml.find("<w:p ").unwrap(), xml.rfind("</w:p>").unwrap() + 6);
    pkg.replace("word/document.xml", format!("{}{body}{}", &xml[..a], &xml[b..]).into_bytes()).unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

/// What the last paragraph says, its fields' results without their codes.
fn last_text(v: &WordView) -> String {
    let Some(Block::Paragraph(p)) = v.body().last() else { panic!() };
    super::resolve::text_with_page_fields(p)
}

const CLAUSES: [(u8, &str); 6] = [(0, "Fees"), (1, "Invoices"), (2, "Late"), (2, "Early"), (0, "Term"), (1, "Renewal")];

#[test]
fn cross_references_follow_renumbered_clauses() {
    let mut host = FixedMeasurer::default();
    let text = r"See {REF Renewal \r \h|2.1}, {REF Early \w|1.1(b)}, {REF Early \n|(b)}, {REF Fees \r|1}, {REF Late|Late} on page {PAGEREF Term|1}.";
    let mut v = contract(&CLAUSES, &[text]);
    let same = "See 2.1, 1.1(b), (b), 1, Late on page 1.";
    assert_eq!(v.update_fields(&mut host), FieldsUpdated { found: 6, ..Default::default() }, "{}", last_text(&v));
    assert_eq!(last_text(&v), same);
    assert!(!v.can_undo());

    // A new clause before the rest, and clause (a) gone.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.enter();
    v.delete_blocks(&[], 3, 3).unwrap();
    let caret = v.sel.clone();
    let done = v.update_fields(&mut host);
    assert_eq!((done.updated, done.missing, done.skipped), (4, 1, 0));
    assert_eq!(last_text(&v), "See 3.1, 2.1(a), (a), 2, Late on page 1.");
    // The one whose clause is gone is selected, with its text as it was.
    let (from, to) = v.sel.ordered();
    let Some(Block::Paragraph(p)) = v.body().last() else { panic!() };
    assert_eq!(&office_engine::text::flat(p).text[from.offset as usize..to.offset as usize], "Late");
    assert!(p.runs().find(|r| r.text == "3.1").is_some_and(|r| r.props.bold == Some(true)), "it keeps its formatting");
    v.undo();
    assert_eq!(last_text(&v), same);
    assert_eq!(v.sel, caret);
    v.redo();
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(last_text(&again), "See 3.1, 2.1(a), (a), 2, Late on page 1.");
    assert_eq!(again.update_fields(&mut host).updated, 0);
}

#[test]
fn a_relative_cross_reference_leaves_out_the_levels_it_is_in() {
    let mut host = FixedMeasurer::default();
    let mut v = contract(&CLAUSES, &[r"{REF Early \r|?}"]);
    // The same reference from clause 1.1(a), beside the one it points to, and from clause 2.1.
    let Some(Block::Paragraph(p)) = v.body().last().cloned() else { panic!() };
    for i in [2, 5] {
        v.set_selection(Selection::caret(Pos::new(Path::top(i), 0)));
        v.paste_inline(Paragraph { content: p.content.clone(), ..Default::default() });
    }
    assert_eq!(v.update_fields(&mut host).updated, 3);
    let shown = |i: usize| super::resolve::text_with_page_fields(para_at(&v, i));
    assert_eq!((shown(2), shown(5), shown(6)), ("(b)Late".into(), "1.1(b)Renewal".into(), "1.1(b)".into()));
}

#[test]
fn updating_cross_references_with_tracking_on_is_tracked() {
    let mut host = FixedMeasurer::default();
    let mut v = contract(&CLAUSES, &[r"Clause {REF Term \r|7}, {REF Term \p|above}."]);
    v.set_tracking(true);
    assert_eq!(v.update_fields(&mut host), FieldsUpdated { found: 2, updated: 1, missing: 0, skipped: 1, ..Default::default() });
    assert_eq!(v.revisions().len(), 2);
    assert_eq!(v.update_fields(&mut host).updated, 0, "the deleted number doesn't count");
    v.resolve_revisions(true);
    assert_eq!(last_text(&v), "Clause 2, above.");
}

#[test]
fn a_simple_field_updates_too() {
    let mut host = FixedMeasurer::default();
    let v = contract(&CLAUSES, &["Clause !"]);
    let mut pkg = office_core::opc::Package::read(&{ v }.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let field = r#"Clause </w:t></w:r><w:fldSimple w:instr=" REF Term \r "><w:r><w:t>9</w:t></w:r></w:fldSimple><w:fldSimple w:instr=" REF Gone \r "><w:r><w:t>, 4</w:t></w:r></w:fldSimple><w:r><w:t>"#;
    pkg.replace("word/document.xml", xml.replacen("Clause ", field, 1).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let done = v.update_fields(&mut host);
    assert_eq!((done.updated, done.missing), (1, 1));
    // The one beside it, whose clause is gone, is what's selected.
    let (from, to) = v.sel.ordered();
    let Some(Block::Paragraph(p)) = v.body().last() else { panic!() };
    let selected = office_engine::text::slice(p, from.offset, to.offset);
    assert!(matches!(&selected[..], [Inline::Raw { xml }] if xml.is(ns::W, "fldSimple")), "{selected:?}");
    let v = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(last_text(&v), "Clause 2, 4!");
}

#[test]
fn cross_references_that_cant_be_worked_out_are_left_and_counted() {
    let mut host = FixedMeasurer::default();
    let begin = r#"<w:fldChar w:fldCharType="begin"/>"#;
    for (part, from, to) in [
        // Locked against updating, by whoever wrote it.
        ("word/document.xml", begin, r#"<w:fldChar w:fldCharType="begin" w:fldLock="1"/>"#),
        // Page numbers with the chapter's in front, and clause numbers in Thai letters, aren't drawn yet.
        ("word/document.xml", "<w:pgSz ", r#"<w:pgNumType w:chapStyle="1"/><w:pgSz "#),
        ("word/numbering.xml", r#"<w:numFmt w:val="decimal"/>"#, r#"<w:numFmt w:val="thaiLetters"/>"#),
        // Past the last letter its format has.
        (
            "word/numbering.xml",
            r#"<w:start w:val="1"/><w:numFmt w:val="decimal"/>"#,
            r#"<w:start w:val="21"/><w:numFmt w:val="decimalEnclosedCircle"/>"#,
        ),
        // A comment on the number would go with it.
        ("word/document.xml", "<w:t>9</w:t></w:r>", r#"<w:t>9</w:t></w:r><w:commentRangeEnd w:id="1"/>"#),
    ] {
        let instr = if from == "<w:pgSz " { "PAGEREF Term" } else { r"REF Renewal \r" };
        let mut v = contract(&CLAUSES, &[&format!("See {{{instr}|9}}.")]);
        let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        assert!(xml.contains(from), "{xml}");
        pkg.replace(part, xml.replacen(from, to, 1).into_bytes()).unwrap();
        let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
        assert_eq!(v.update_fields(&mut host), FieldsUpdated { found: 1, skipped: 1, ..Default::default() }, "{to}");
        assert_eq!(last_text(&v), "See 9.");
    }
}

/// "Annex 2", where Word works the 2 out as it draws it: the file doesn't have it to copy.
#[test]
fn a_reference_to_a_heading_numbered_by_a_field_keeps_its_number() {
    let mut host = FixedMeasurer::default();
    let mut v = contract(&CLAUSES, &[r"See {REF Term|Annex 2 Term} and {REF Term \r|2}."]);
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let number = r#"<w:r><w:t xml:space="preserve">Annex </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> LISTNUM Annexes </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>Term</w:t></w:r>"#;
    let numbered = xml.replacen("<w:r><w:t>Term</w:t></w:r>", number, 1);
    assert_ne!(numbered, xml);
    pkg.replace("word/document.xml", numbered.into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    assert_eq!(v.update_fields(&mut host), FieldsUpdated { found: 2, skipped: 2, ..Default::default() });
    assert_eq!(last_text(&v), "See Annex 2 Term and 2.");
}

#[test]
fn the_first_missing_cross_reference_is_selected() {
    let mut host = FixedMeasurer::default();
    let mut v = contract(&CLAUSES, &[r"{REF Renewal \r|a long number}, {PAGEREF Gone|one}, {REF Lost \r|two}."]);
    let done = v.update_fields(&mut host);
    assert_eq!((done.updated, done.missing), (1, 2));
    let (from, to) = v.sel.ordered();
    let Some(Block::Paragraph(p)) = v.body().last() else { panic!() };
    assert_eq!(&office_engine::text::flat(p).text[from.offset as usize..to.offset as usize], "one");
}

#[test]
fn endnotes_are_numbered_apart_from_footnotes_and_come_at_the_end() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&doc_bytes(&["First", "Second"])).unwrap();
    v.layout(&mut host);
    for (kind, block, text) in [(NoteKind::Endnote, 1, "later"), (NoteKind::Footnote, 0, "foot"), (NoteKind::Endnote, 0, "earlier")] {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), 5)));
        assert!(v.insert_note(&mut host, kind));
        assert_eq!(v.state_now().size, Some(20));
        v.insert_text(text);
        v.exit_header_footer();
    }
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    for v in [&mut v, &mut again] {
        v.layout(&mut host);
        let notes = &word(&v.doc).unwrap().notes;
        let text = |s: &NoteSlice| office_core::model::blocks_text(&notes[s.note].blocks).trim().to_string();
        let page = v.pages.last().unwrap();
        assert_eq!(page.footnotes.iter().map(text).collect::<Vec<_>>(), ["foot"]);
        assert_eq!(page.endnotes.iter().map(text).collect::<Vec<_>>(), ["earlier", "later"]);
        let drawn: Vec<String> = v
            .paint(&mut host, 0)
            .items
            .into_iter()
            .filter_map(|i| if let Item::Text { text, .. } = i { Some(text) } else { None })
            .collect();
        assert_eq!(["1", "i", "ii"].map(|m| drawn.iter().filter(|t| t.trim() == m).count()), [2, 2, 2], "{drawn:?}");
    }
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let part = |name: &str| String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    assert!(part("word/settings.xml").contains("<w:endnotePr>") && part("word/styles.xml").contains(r#"w:styleId="EndnoteText""#));
}

/// Where each of the body's top-level paragraphs starts in its section's flow.
fn paragraph_tops(v: &WordView) -> Vec<f64> {
    v.sections.iter().flat_map(|s| &s.flow.blocks).map(BlockBox::top_y).collect()
}

#[test]
fn paragraphs_are_apart_by_the_larger_of_their_spacings() {
    let para = |before: u32, after: u32| {
        format!(r#"<w:p><w:pPr><w:spacing w:before="{before}" w:after="{after}"/></w:pPr><w:r><w:t>Text</w:t></w:r></w:p>"#)
    };
    let bytes = markup_bytes(&(para(0, 120) + &para(240, 240) + &para(120, 0)));
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&bytes).unwrap();
    v.layout(&mut host);
    let line = v.sections[0].flow.blocks[0].bottom_y();
    // 120 twips after and 240 before: 240 twips, 16 px.
    assert_eq!(paragraph_tops(&v)[..3], [0.0, line + 16.0, 2.0 * line + 32.0]);
    // The same after an edit laid out in place.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 4)));
    v.enter();
    v.undo();
    v.layout(&mut host);
    assert_eq!(paragraph_tops(&v)[..3], [0.0, line + 16.0, 2.0 * line + 32.0]);

    v.extras.adds_spacing = true;
    v.fonts_changed();
    v.layout(&mut host);
    assert_eq!(paragraph_tops(&v)[..3], [0.0, line + 24.0, 2.0 * line + 48.0]);
}

#[test]
fn a_table_styles_spacing_counts_over_the_documents_and_under_the_paragraphs() {
    // Word's Table Grid sets no space after; the document's defaults have some.
    let para = |ppr: &str| format!("<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t>Text</w:t></w:r></w:p>");
    let row = |ppr: &str| format!("<w:tr><w:tc><w:tcPr/>{}</w:tc></w:tr>", para(ppr));
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/><w:tblLook w:firstRow="1"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{}{}{}{}</w:tbl>{}"#,
        row(""),
        row(""),
        row(r#"<w:pStyle w:val="Airy"/>"#),
        row(r#"<w:spacing w:after="60"/>"#),
        para("")
    );
    let styles = r#"<w:docDefaults><w:pPrDefault><w:pPr><w:spacing w:after="160"/></w:pPr></w:pPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="Airy"><w:pPr><w:spacing w:after="300"/></w:pPr></w:style>
        <w:style w:type="table" w:styleId="Grid"><w:pPr><w:spacing w:after="0"/></w:pPr>
          <w:tblStylePr w:type="firstRow"><w:pPr><w:spacing w:before="120"/></w:pPr></w:tblStylePr></w:style>"#;
    let mut pkg = office_core::opc::Package::read(&markup_bytes(&body)).unwrap();
    pkg.replace("word/styles.xml", format!(r#"<w:styles xmlns:w="{}">{styles}</w:styles>"#, ns::W).into_bytes()).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    let spacing = |path: Path| {
        let (p, ..) = v.sections[0].flow.find(&path).unwrap();
        ((p.spec.space_before * 15.0).round(), (p.spec.space_after * 15.0).round())
    };
    let cell = |row| spacing(Path(vec![0, row, 0, 0]));
    assert_eq!([cell(0), cell(1), cell(2), cell(3)], [(120.0, 0.0), (0.0, 0.0), (0.0, 300.0), (0.0, 60.0)]);
    assert_eq!(spacing(Path::top(1)), (0.0, 160.0));
    // The spacing boxes show what's drawn.
    v.set_selection(Selection::caret(Pos::new(Path(vec![0, 1, 0, 0]), 0)));
    assert_eq!(v.state_now().indents.after, Some(0));
}

#[test]
fn even_pages_have_their_own_header_only_when_the_document_says_so() {
    // Three pages, with a header for even pages and one for the others.
    let page = |t: &str| format!(r#"<w:p><w:r><w:t>{t}</w:t></w:r><w:r><w:br w:type="page"/></w:r></w:p>"#);
    let mut pkg = office_core::opc::Package::read(&markup_bytes(&(page("One") + &page("Two")))).unwrap();
    let main = "word/document.xml";
    let mut rels = pkg.rels(main).unwrap();
    let mut refs = String::new();
    for kind in ["default", "even"] {
        let part = format!("header_{kind}.xml");
        let xml = format!(r#"<w:hdr xmlns:w="{}"><w:p><w:r><w:t>{kind}</w:t></w:r></w:p></w:hdr>"#, ns::W);
        pkg.put(&format!("word/{part}"), xml.into_bytes(), "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml");
        let id = rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", &part, false);
        refs += &format!(r#"<w:headerReference xmlns:r="{}" w:type="{kind}" r:id="{id}"/>"#, ns::R);
    }
    pkg.put_rels(main, &rels);
    let text = String::from_utf8(pkg.part(main).unwrap().to_vec()).unwrap();
    let at = text.rfind("<w:sectPr").and_then(|i| Some(i + text[i..].find('>')? + 1)).unwrap();
    pkg.replace(main, format!("{}{refs}{}", &text[..at], &text[at..]).into_bytes()).unwrap();

    let headers = |pkg: &office_core::opc::Package| -> Vec<Option<String>> {
        let mut host = FixedMeasurer::default();
        let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
        v.layout(&mut host);
        v.pages
            .iter()
            .map(|p| {
                Some(match &v.blocks(StoryId::Story(p.header?))[0] {
                    Block::Paragraph(p) => p.plain_text(),
                    _ => unreachable!(),
                })
            })
            .collect()
    };
    let shown = |kinds: [&str; 3]| kinds.map(|k| Some(k.to_string())).to_vec();
    assert_eq!(headers(&pkg), shown(["default"; 3]));
    let settings = format!(r#"<w:settings xmlns:w="{}"><w:evenAndOddHeaders/></w:settings>"#, ns::W);
    pkg.put("word/settings.xml", settings.into_bytes(), "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml");
    pkg.relate(main, "settings", "word/settings.xml").unwrap();
    assert_eq!(headers(&pkg), shown(["default", "even", "default"]));
}

#[test]
fn lines_sit_on_the_sections_grid() {
    // 480 twips a line: 32 px.
    let para = |ppr: &str| format!("<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t>Text</w:t></w:r></w:p>");
    let paras = [
        r#"<w:spacing w:line="240" w:lineRule="auto"/>"#,
        r#"<w:spacing w:line="360" w:lineRule="auto"/>"#,
        r#"<w:spacing w:line="300" w:lineRule="exact"/>"#,
    ];
    let body: String = paras.iter().map(|p| para(p)).collect::<String>()
        + &para(r#"<w:snapToGrid w:val="0"/><w:spacing w:line="240" w:lineRule="auto"/>"#);
    let table =
        format!("<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"3000\"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", para(paras[0]));
    let mut pkg = office_core::opc::Package::read(&markup_bytes(&(body + &table))).unwrap();
    let text = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let at = text.rfind("</w:sectPr>").unwrap();
    let grid = |kind: &str| format!(r#"{}<w:docGrid {kind} w:linePitch="480"/>{}"#, &text[..at], &text[at..]);
    let mut heights = |kind: &str, in_tables: bool| -> Vec<f64> {
        pkg.replace("word/document.xml", grid(kind).into_bytes()).unwrap();
        let mut host = FixedMeasurer::default();
        let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
        v.extras.grid_in_tables = in_tables;
        v.layout(&mut host);
        let paths = (0..4).map(Path::top).chain([Path(vec![4, 0, 0, 0])]);
        paths.map(|p| v.sections[0].flow.find(&p).unwrap().0.layout.height).collect()
    };
    // A pitch with no kind of grid named isn't a grid.
    let plain = heights("", true)[0];
    assert!(plain < 32.0);
    assert_eq!(heights(r#"w:type="lines""#, true), [32.0, 48.0, 20.0, plain, 32.0]);
    assert_eq!(heights(r#"w:type="lines""#, false)[4], plain);
}

#[test]
fn a_header_names_its_pages_heading_and_counts_its_sections_pages() {
    let run = |style: &str, t: &str| format!(r#"<w:r><w:rPr><w:rStyle w:val="{style}"/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let heading = |t: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Head"/></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#);
    let clause = |n: &str| format!("<w:p>{}{}<w:r><w:t> Clause text</w:t></w:r></w:p>", run("ClauseNo", &n[..1]), run("ClauseNo", &n[1..]));
    let page = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let field = |instr: &str| {
        let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
        let code = format!(r#"<w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r>"#);
        format!("<w:p>{}{code}{}<w:r><w:t>saved</w:t></w:r>{}</w:p>", mark("begin"), mark("separate"), mark("end"))
    };
    // Page 1 has two headings, page 2 none, page 3 one, in a section of its own.
    let sect = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHead"/></w:sectPr>"#;
    let body = [
        &heading("First part"),
        &clause("10"),
        &clause("11"),
        &heading("Second part"),
        page,
        "<w:p><w:r><w:t>Goes on</w:t></w:r></w:p>",
        &format!("<w:p><w:pPr>{sect}</w:pPr></w:p>"),
        &heading("Third part"),
        // A run of spaces: this part has no clauses.
        &format!("<w:p>{}</w:p>", run("ClauseNo", " ")),
    ];
    let mut pkg = office_core::opc::Package::read(&markup_bytes(&body.map(String::from).concat())).unwrap();
    let main = "word/document.xml";
    let mut rels = pkg.rels(main).unwrap();
    let id = rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", "head.xml", false);
    pkg.put_rels(main, &rels);
    let text = String::from_utf8(pkg.part(main).unwrap().to_vec()).unwrap().replace("rIdHead", &id);
    let text = text.replacen("<w:document ", &format!(r#"<w:document xmlns:r="{}" "#, ns::R), usize::from(!text.contains("xmlns:r=")));
    pkg.replace(main, text.into_bytes()).unwrap();
    let fields =
        [r#"STYLEREF "The Head""#, r"STYLEREF Head2 \l", "STYLEREF ClauseNo", "STYLEREF Unknown", "SECTIONPAGES", r"PAGE \* roman"];
    let header = format!(r#"<w:hdr xmlns:w="{}">{}</w:hdr>"#, ns::W, fields.map(field).concat());
    pkg.put("word/head.xml", header.into_bytes(), "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml");
    let styles = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let own = r#"<w:style w:type="paragraph" w:styleId="Head"><w:name w:val="The Head,Head2"/></w:style>
        <w:style w:type="character" w:styleId="ClauseNo"><w:name w:val="ClauseNo"/></w:style></w:styles>"#;
    pkg.replace("word/styles.xml", styles.replacen("</w:styles>", own, 1).into_bytes()).unwrap();

    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let mut header = |v: &mut WordView, page: usize| -> Vec<String> {
        let items = v.paint(&mut host, page).items;
        let Item::Group { items, .. } = &items[0] else { panic!("no header") };
        let mut lines: Vec<(f64, String)> = Vec::new();
        for i in items {
            let Item::Text { text, y, .. } = i else { continue };
            match lines.last_mut().filter(|l| l.0 == *y) {
                Some(l) => l.1.push_str(text),
                None => lines.push((*y, text.clone())),
            }
        }
        lines.into_iter().map(|l| l.1).collect()
    };
    assert_eq!(header(&mut v, 0), ["First part", "Second part", "10", "saved", "2", "i"]);
    // Nothing on the page: the last before it.
    assert_eq!(header(&mut v, 1), ["Second part", "Second part", "11", "saved", "2", "ii"]);
    assert_eq!(header(&mut v, 2), ["Third part", "Third part", "saved", "1", "iii"]);
    // It follows an edit.
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    v.insert_text("Very ");
    assert_eq!(header(&mut v, 0)[0], "Very First part");
    // Blocks added and taken away before and between headings (`index_styles` checks itself).
    for (block, delete) in [(0, false), (3, false), (2, true), (6, false), (1, true)] {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), 0)));
        if delete {
            v.backspace(false);
        } else {
            v.enter();
        }
        header(&mut v, 0);
    }
    for _ in 0..5 {
        assert!(v.undo());
        header(&mut v, 0);
    }
    assert_eq!(header(&mut v, 0)[0], "Very First part");
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    // A heading that takes several lines gets room for them above the text.
    v.insert_text(&"long ".repeat(200));
    let lines = header(&mut v, 0).len();
    let bottom = v.paint(&mut host, 0).items.iter().find_map(|i| match i {
        Item::Group { items, .. } => {
            Some(items.iter().filter_map(|i| if let Item::Text { y, .. } = i { Some(*y) } else { None }).fold(0.0, f64::max))
        }
        _ => None,
    });
    assert!(lines > 6 && bottom.unwrap() < v.pages[0].body_y, "{lines} lines to {bottom:?}, body at {}", v.pages[0].body_y);
}

#[test]
fn page_numbers_can_have_the_chapters_number_in_front() {
    let mut original = WordView::open(&doc_bytes(&["One", "Two", "Text"])).unwrap();
    let list = crate::add_list(&mut original.doc, crate::ListKind::Numbers);
    let mut host = FixedMeasurer::default();
    for i in 0..2 {
        original.set_selection(Selection::caret(Pos::new(Path::top(i), 0)));
        original.set_style("Heading1");
        crate::set_list(&mut original.doc, i as usize, Some((&list, 0)));
    }
    let mut v = WordView::open(&original.save().unwrap()).unwrap();
    v.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
    v.page_break();
    v.layout(&mut host);
    assert_eq!((v.page_count(), v.chapter(1)), (2, None));
    v.sections[0].section.page_chapter = Some((1, '.'));
    v.index_styles(None);
    assert_eq!([v.chapter(0), v.chapter(1)], [Some("1.".to_string()), Some("2.".to_string())]);
    // Only the number, whatever words the list writes around it.
    for levels in crate::word_mut(&mut v.doc).numbering.instances.values_mut() {
        levels[0].text = "%1 — Chapter".into();
    }
    v.labels_ready = false;
    v.unrecorded = true;
    v.stale = true;
    v.layout(&mut host);
    v.sections[0].section.page_chapter = Some((1, '.'));
    v.index_styles(None);
    assert!(v.labels.values().any(|l| l == "2 — Chapter"));
    assert_eq!(v.chapter(1), Some("2.".to_string()));
}

#[test]
fn a_header_shows_a_headings_number_and_place_as_its_switches_say() {
    let level = |i: u32, text: &str| {
        format!(
            r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{}"/><w:lvlText w:val="{text}"/></w:lvl>"#,
            ["decimal", "lowerLetter"][i as usize]
        )
    };
    let head = |style: &str, text: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#);
    let page = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let sect = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHead"/><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>"#;
    let body = [
        head("Part", "one part"),
        head("Clause", "first clause"),
        head("Clause", "second clause"),
        page.into(),
        "<w:p/>".into(),
        sect.into(),
    ]
    .concat();
    let mut pkg = office_core::opc::Package::read(&super::layout_tests::with_header(
        &markup_bytes(&body),
        &[
            r"STYLEREF Part \n",
            r"STYLEREF Part \n \t",
            r"STYLEREF Clause \w \l",
            r"STYLEREF Clause \n \p",
            r"STYLEREF Part \p",
            r"STYLEREF Part \* Upper",
            r"STYLEREF Part \* Caps",
        ],
    ))
    .unwrap();
    let numbering = format!(
        r#"<w:numbering xmlns:w="{0}"><w:abstractNum w:abstractNumId="0">{1}{2}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
        ns::W,
        level(0, "Section %1."),
        level(1, "(%2)")
    );
    let main = "word/document.xml";
    let mut rels = pkg.rels(main).unwrap();
    rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering", "numbers.xml", false);
    pkg.put_rels(main, &rels);
    pkg.put("word/numbers.xml", numbering.into_bytes(), "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml");
    let styles = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let own = |name: &str, level: u32| {
        format!(
            r#"<w:style w:type="paragraph" w:styleId="{name}"><w:name w:val="{name}"/><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr></w:pPr></w:style>"#
        )
    };
    pkg.replace("word/styles.xml", styles.replacen("</w:styles>", &(own("Part", 0) + &own("Clause", 1) + "</w:styles>"), 1).into_bytes())
        .unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    let header = |v: &WordView, page: usize| -> Vec<String> {
        let parts: Vec<PagePart> = v.pages[page].parts().collect();
        v.style_refs(0, &parts, usize::MAX).into_iter().map(|r| r.1).collect()
    };
    assert_eq!(header(&v, 0), ["Section 1", "1", "Section 1.(b)", "(a) below", "below", "ONE PART", "One Part"]);
    assert_eq!(header(&v, 1)[3..5], ["(b) above", "above"]);
}

#[test]
fn raised_wide_spaced_and_outlined_text_is_drawn_so() {
    let run = |rpr: &str, t: &str| format!(r#"<w:r><w:rPr>{rpr}</w:rPr><w:t>{t}</w:t></w:r>"#);
    let body = format!(
        "<w:p>{}{}{}{}{}{}</w:p>",
        run("", "plain"),
        run(r#"<w:position w:val="12"/>"#, "up"),
        run(r#"<w:position w:val="-6"/>"#, "down"),
        run(r#"<w:w w:val="150"/>"#, "plain"),
        run(r#"<w:spacing w:val="60"/>"#, "spaced"),
        run(r#"<w:rStyle w:val="Hollow"/>"#, "hollow"),
    );
    let mut pkg = office_core::opc::Package::read(&markup_bytes(&body)).unwrap();
    let styles = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    let own = r#"<w:style w:type="character" w:styleId="Hollow"><w:rPr><w:outline/></w:rPr></w:style></w:styles>"#;
    pkg.replace("word/styles.xml", styles.replacen("</w:styles>", own, 1).into_bytes()).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.layout(&mut host);
    let items = v.paint(&mut host, 0).items;
    let styles = v.new_styles();
    let text: Vec<(&str, f64, f64, office_engine::style::PaintStyle)> = items
        .iter()
        .filter_map(|i| match i {
            Item::Text { text, y, w, s, .. } => Some((text.as_str(), *y, *w, styles[*s as usize].clone())),
            _ => None,
        })
        .collect();
    let [plain, up, down, wide, spaced, hollow] = &text[..] else { panic!("{text:?}") };
    // 6 points up and 3 down: 8 and 4 pixels.
    assert_eq!((up.3.shift, down.3.shift), (8.0, -4.0));
    assert!(plain.1 == up.1 && plain.3.shift == 0.0);
    assert!(wide.3.scale == 1.5 && (wide.2 - plain.2 * 1.5).abs() < 0.02, "{wide:?}");
    // 3 points after each letter: 4 pixels.
    assert_eq!(spaced.3.letter_spacing, 4.0);
    assert!(hollow.3.outline > 0.0 && plain.3.outline == 0.0 && plain.3.scale == 1.0);
    // The line makes room for raised text.
    let mut flat = WordView::open(&markup_bytes(&format!("<w:p>{}</w:p>", run("", "plain")))).unwrap();
    flat.layout(&mut host);
    assert!(v.sections[0].flow.height > flat.sections[0].flow.height);
}

#[test]
fn tracked_changes_made_before_theres_a_name_are_signed_when_it_comes() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&markup_bytes("<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>-</w:t></w:r></w:p>")).unwrap();
    v.layout(&mut host);
    let caret = |b, at| Selection::caret(Pos::new(Path::top(b), at));
    let made = |v: &WordView| v.revisions().into_iter().map(|r| (r.author, r.text)).collect::<Vec<_>>();
    v.set_selection(caret(0, 3));
    v.insert_text(" two");
    v.set_tracking(true);
    v.insert_image(vec![0u8; 4], "image/png", 10.0, 10.0);
    assert!(!v.state().unsigned, "nothing tracked has been changed yet");
    v.undo();

    // Bold text keeps its look, and undo and redo keep the name.
    v.set_selection(caret(0, 7));
    v.toggle(Toggle::Bold);
    v.insert_text("!");
    assert!(v.state().unsigned);
    v.set_author("Ada");
    assert!(!v.state().unsigned);
    assert_eq!(made(&v), [("Ada".to_string(), "!".to_string())]);
    assert_eq!(text::props_at(pos::para(v.body(), &Path::top(0)).unwrap(), 8).bold, Some(true));
    v.undo();
    assert!(made(&v).is_empty());
    v.redo();
    assert_eq!(made(&v), [("Ada".to_string(), "!".to_string())]);
    v.undo();

    // A space that starts a list leaves the list there.
    v.set_author("");
    v.set_selection(caret(1, 1));
    v.insert_text(" ");
    let listed = |v: &WordView| crate::list_of(&v.doc, pos::para(v.body(), &Path::top(1)).unwrap()).is_some();
    assert!(listed(&v) && v.state().unsigned);
    v.set_author("Ada");
    assert!(listed(&v));
    assert!(!made(&v).is_empty() && made(&v).iter().all(|(a, _)| a == "Ada"), "{:?}", made(&v));

    // A new paragraph's mark is signed too, though the list of changes doesn't show it.
    v.set_author("");
    v.set_selection(caret(0, 3));
    v.enter();
    v.set_author("Bea");
    let saved = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(saved.part("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(xml.contains(r#"w:author="Bea""#) && !xml.contains(r#"w:author="Author""#), "{xml}");
}

#[test]
fn a_change_signed_author_in_the_file_isnt_yours_for_having_no_name() {
    // Word signs changes "Author" when it leaves out who made them.
    let body = r#"<w:p><w:ins w:id="5" w:author="Author"><w:r><w:t>draft</w:t></w:r></w:ins></w:p>"#;
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&markup_bytes(body)).unwrap();
    v.layout(&mut host);
    v.set_tracking(true);
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
    v.insert_text(" te");
    v.insert_text("xt");
    assert!(v.state().unsigned);
    // Deleting it marks it, and takes what was typed here right out.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 7) });
    v.backspace(false);
    v.set_author("Ada");
    let mark = |c: &Option<Box<office_core::model::Change>>| c.as_ref().map(|c| c.author.clone());
    let runs: Vec<_> = (pos::para(v.body(), &Path::top(0)).unwrap().content.iter())
        .filter_map(|i| match i {
            office_core::model::Inline::Text(r) => Some((r.text.clone(), mark(&r.tracked.inserted), mark(&r.tracked.deleted))),
            _ => None,
        })
        .collect();
    let (author, ada) = (Some("Author".to_string()), Some("Ada".to_string()));
    assert_eq!(runs, [("draft".to_string(), author, ada.clone()), ("ext".to_string(), ada, None)]);
}

#[test]
fn chapter_numbers_come_back_with_their_section() {
    let mut original = WordView::open(&doc_bytes(&["One", "Text", "Tail"])).unwrap();
    let list = crate::add_list(&mut original.doc, crate::ListKind::Numbers);
    original.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
    original.set_style("Heading1");
    crate::set_list(&mut original.doc, 0, Some((&list, 0)));
    let w = |name: &str| office_core::xml::Element::new(ns::W, name);
    let numbers = w("pgNumType").with_attr(ns::W, "chapStyle", "1").with_attr(ns::W, "chapSep", "period");
    let Body::Flow { blocks } = &mut original.doc.body else { panic!() };
    let Block::Paragraph(p) = &mut blocks[1] else { panic!() };
    let mut origin = p.origin.get().cloned().unwrap_or_else(|| w("p"));
    origin.child_or_insert(ns::W, "pPr").push(w("sectPr").with_child(numbers));
    p.origin = office_core::model::Origin::new(origin);

    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&original.save().unwrap()).unwrap();
    v.layout(&mut host);
    assert_eq!((v.sections.len(), v.chapter(0)), (2, Some("1.".to_string())));
    // The section goes, and an edit to the header forgets what its page numbers looked for.
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 3), focus: Pos::new(Path::top(2), 0) });
    v.backspace(false);
    v.layout(&mut host);
    assert_eq!((v.sections.len(), v.chapter(0)), (1, None));
    assert!(v.edit_header_footer(0, crate::StoryKind::Header));
    v.insert_text("Header");
    v.exit_header_footer();
    v.layout(&mut host);
    while v.sections.len() == 1 && v.undo() {
        v.layout(&mut host);
    }
    assert_eq!((v.sections.len(), v.chapter(0)), (2, Some("1.".to_string())));
}
