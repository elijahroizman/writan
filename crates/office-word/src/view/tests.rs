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
        r#"<w:sdt><w:sdtPr><w:alias w:val="Contents"/><w:lock w:val="sdtContentLocked"/><w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj></w:sdtPr>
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
    let of = |w: &str| *shown.iter().find(|t| t.0.starts_with(w)).unwrap();
    assert!(of("words ").4 != of("plain").4 && of("plain").2 > of("Before ").2, "{shown:?}");
    // A word with a link starting inside it stays whole.
    assert_eq!(of("in").1 + of("in").3, of("serted").1);

    // The caret before the control is where it starts, and Down goes past it.
    let caret = |v: &mut WordView, host: &mut FixedMeasurer| v.overlay(host).caret.map(|c| (c.1, c.2)).unwrap();
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 7)));
    let before = caret(&mut v, &mut host);
    assert!((before.0 - of("words ").1).abs() < 0.1, "{before:?}");
    v.move_caret(&mut host, Move::Down, false);
    assert!(v.selection().focus.path == Path::top(1) || v.selection().focus.offset > 7, "{:?}", v.selection());
    v.set_selection(Selection { anchor: Pos::new(Path::top(0), 7), focus: Pos::new(Path::top(0), 7 + 3 + long.len() as u32 + 5) });
    let covered: f64 = v.overlay(&mut host).rects.iter().map(|r| r.3).sum();
    let drawn: f64 = shown.iter().filter(|t| long.contains(t.0.trim_end()) || t.0 == "plain").map(|t| t.3).sum();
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
            assert_eq!(normal.props.style.as_deref(), Some("Normal"));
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
fn find_ignores_case_in_every_alphabet() {
    let v = WordView::open(&doc_bytes(&["Le CAFÉ, un café", "ОТЧЁТ отчёт", "ΟΔΟΣ οδός οδος", "İzmir CAFÉS"])).unwrap();
    let found = |q: &str, case: bool, word: bool| v.find(q, case, word).into_iter().map(|(p, a, b)| (p.0[0], a, b)).collect::<Vec<_>>();
    assert_eq!(found("café", false, false), [(0, 3, 8), (0, 13, 18), (3, 7, 12)]);
    assert_eq!(found("café", false, true), [(0, 3, 8), (0, 13, 18)]);
    assert_eq!(found("café", true, false), [(0, 13, 18)]);
    assert_eq!(found("Отчёт", false, false), [(1, 0, 10), (1, 11, 21)]);
    assert_eq!(found("οδος", false, false).len(), 2);
    assert_eq!(found("cafés", false, false), [(3, 7, 13)]);
}

#[test]
fn enter_before_a_section_break_stays_in_the_section() {
    let body = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="8000" w:h="9000"/></w:sectPr></w:pPr><w:r><w:t>One two</w:t></w:r></w:p>
        <w:p><w:r><w:t>Next section</w:t></w:r></w:p>"#;
    let breaks = |v: &WordView| {
        let ends = |b: &Block| matches!(b, Block::Paragraph(p) if p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).is_some());
        v.blocks(StoryId::Body).iter().map(ends).collect::<Vec<_>>()
    };
    for (at, now) in [(7, ["One two", ""]), (3, ["One", " two"])] {
        let mut v = WordView::open(&markup_bytes(body)).unwrap();
        v.set_selection(Selection::caret(Pos::new(Path(vec![0]), at)));
        v.enter();
        assert_eq!((texts(&v)[..2].to_vec(), breaks(&v)), (now.map(String::from).to_vec(), vec![false, true, false]));
        v.insert_text("x");
        let saved = v.save().unwrap();
        assert_eq!(breaks(&WordView::open(&saved).unwrap()), [false, true, false]);
        v.backspace(false);
        v.backspace(false);
        assert_eq!((texts(&v)[0].as_str(), breaks(&v)), ("One two", vec![true, false]), "joining them keeps the break");
        while v.undo() {}
        assert_eq!((texts(&v)[0].as_str(), breaks(&v)), ("One two", vec![true, false]));
    }
}

#[test]
fn the_more_specific_part_of_a_table_style_sets_the_text() {
    let cell = |t: &str| format!("<w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>");
    let row = |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", cell(a), cell(b));
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Parts"/><w:tblLook w:firstRow="1" w:firstColumn="1" w:noHBand="0" w:noVBand="0"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid>{}{}</w:tbl><w:p/>"#,
        row("a", "header"),
        row("b", "body")
    );
    let mut pkg = office_core::opc::Package::read(&markup_bytes(&table)).unwrap();
    let part =
        |kind: &str, color: &str| format!(r#"<w:tblStylePr w:type="{kind}"><w:rPr><w:color w:val="{color}"/></w:rPr></w:tblStylePr>"#);
    let style = format!(
        r#"<w:style w:type="table" w:styleId="Parts"><w:name w:val="Parts"/>{}{}</w:style></w:styles>"#,
        part("firstRow", "FF0000"),
        part("band1Vert", "0000FF")
    );
    let styles = String::from_utf8(pkg.part("word/styles.xml").unwrap().to_vec()).unwrap();
    pkg.replace("word/styles.xml", styles.replacen("</w:styles>", &style, 1).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    let drawn = painted_text(&mut v, &mut host);
    let color = |t: &str| v.styles.get(office_engine::para::StyleId(drawn.iter().find(|d| d.0 == t).unwrap().1)).color.rgb.hex();
    assert_eq!((color("header").as_str(), color("body").as_str()), ("FF0000", "0000FF"));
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
fn a_workbook_named_docx_is_an_error_not_a_crash() {
    // The app picks the editor by extension; the view once panicked on a workbook's body.
    let book = Compiler::new().write(&Document::new(Kind::Sheets), Kind::Sheets).unwrap();
    let e = WordView::open(&book).err().expect("a workbook isn't a Word document");
    assert_eq!(e.to_string(), "this is an Excel workbook, not a Word document");
}

/// A Word file whose body is `body` (Word markup), as Word would have saved it.
pub(super) fn markup_bytes(body: &str) -> Vec<u8> {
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
    let drawn: Vec<String> = page_texts(&v.paint(&mut host, 0).items).into_iter().map(|(t, _)| t).collect();
    let labels: Vec<&str> = drawn.iter().map(String::as_str).filter(|t| t.ends_with('.') && t.len() <= 3).collect();
    assert_eq!(labels, ["1.", "2.", "3.", "4."], "{drawn:?}");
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
fn updating_cross_references_with_tracking_on_is_tracked() {
    let mut host = FixedMeasurer::default();
    let mut v = contract(&CLAUSES, &[r"Clause {REF Term \r|7}, {REF Term \f|above}."]);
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
        // Locked against updating, by whoever wrote it, which Word goes by too.
        ("word/document.xml", begin, r#"<w:fldChar w:fldCharType="begin" w:fldLock="1"/>"#),
        // Clause numbers in a custom format aren't drawn yet.
        ("word/numbering.xml", r#"<w:numFmt w:val="decimal"/>"#, r#"<w:numFmt w:val="custom"/>"#),
        // Past the last letter its format has.
        (
            "word/numbering.xml",
            r#"<w:start w:val="1"/><w:numFmt w:val="decimal"/>"#,
            r#"<w:start w:val="21"/><w:numFmt w:val="decimalEnclosedCircle"/>"#,
        ),
        // A comment on the number would go with it.
        ("word/document.xml", "<w:t>9</w:t></w:r>", r#"<w:t>9</w:t></w:r><w:commentRangeEnd w:id="1"/>"#),
    ] {
        let mut v = contract(&CLAUSES, &[r"See {REF Renewal \r|9}."]);
        let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        assert!(xml.contains(from), "{xml}");
        pkg.replace(part, xml.replacen(from, to, 1).into_bytes()).unwrap();
        let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
        assert_eq!(
            v.update_fields(&mut host),
            FieldsUpdated { found: 1, skipped: usize::from(from != begin), ..Default::default() },
            "{to}"
        );
        assert_eq!(last_text(&v), "See 9.");
    }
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
fn tracked_changes_made_before_theres_a_name_are_signed_when_it_comes() {
    let mut host = FixedMeasurer::default();
    let mut v = WordView::open(&markup_bytes("<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>-</w:t></w:r></w:p>")).unwrap();
    v.layout(&mut host);
    let caret = |b, at| Selection::caret(Pos::new(Path::top(b), at));
    let made = |v: &WordView| v.revisions().into_iter().map(|r| (r.author, r.text)).collect::<Vec<_>>();
    v.set_selection(caret(0, 3));
    v.insert_text(" two");
    v.set_tracking(true);
    assert!(!v.state().unsigned, "nothing tracked has been changed yet");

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

#[test]
fn a_new_document_doesnt_open_in_compatibility_mode() {
    let settings = |bytes: &[u8]| {
        let pkg = office_core::opc::Package::read(bytes).unwrap();
        pkg.part("word/settings.xml").map(|p| String::from_utf8(p.to_vec()).unwrap()).unwrap_or_default()
    };
    const MODE: &str =
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#;
    let mut v = WordView::blank(false);
    v.insert_text("Hello");
    let bytes = v.save().unwrap();
    assert!(settings(&bytes).contains(MODE), "{}", settings(&bytes));
    // With another setting, it's among them in the order Word has them.
    v.set_tracking(true);
    let both = settings(&v.save().unwrap());
    assert!(both.find("<w:trackRevisions").unwrap() < both.find(MODE).unwrap(), "{both}");

    // A document Writan made before gets it, and another app's stays as it is.
    let without = |app: bool| {
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let kind = pkg.content_type("word/settings.xml").unwrap().to_string();
        pkg.put("word/settings.xml", settings(&bytes).replace(MODE, "").into_bytes(), &kind);
        if app {
            pkg.put("docProps/app.xml", b"<Properties/>".to_vec(), "application/vnd.openxmlformats-officedocument.extended-properties+xml");
        }
        settings(&WordView::open(&pkg.to_bytes().unwrap()).unwrap().save().unwrap())
    };
    assert!(without(false).contains(MODE) && !without(true).contains("compat"));
}
