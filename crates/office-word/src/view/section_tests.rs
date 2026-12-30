//! Section breaks, columns, which headers and footers pages have, and watermarks.

use office_core::opc::Package;
use office_core::xml::{parse_element, Element};
use office_engine::collab::{JournalTake, TestNet, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::testing::each_case;
use serde_json::{json, Value};

use super::cells_tests::same;
use super::*;

fn open(paras: &[&str]) -> WordView {
    let mut doc = office_core::model::Document::new(office_core::Kind::Word);
    doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
    let mut v = WordView::open(&Compiler::new().with_layer(Words).write(&doc, office_core::Kind::Word).unwrap()).unwrap();
    change(&mut v, json!({ "change": "page", "to": "all", "page": { "widthTwips": 12240, "heightTwips": 15840 } }));
    reopen(&mut v)
}

fn laid(mut v: WordView) -> WordView {
    v.layout(&mut FixedMeasurer::default());
    v
}

fn reopen(v: &mut WordView) -> WordView {
    laid(WordView::open(&v.save().unwrap()).unwrap())
}

fn caret(v: &mut WordView, block: u32, offset: u32) {
    v.set_selection(Selection::caret(Pos::new(Path(vec![block]), offset)));
}

fn change(v: &mut WordView, draft: Value) -> bool {
    let done = v.save_layout(&serde_json::from_value(draft).unwrap());
    v.layout(&mut FixedMeasurer::default());
    done
}

fn turn(v: &mut WordView) {
    change(v, json!({ "change": "page", "to": "all", "page": { "landscape": true } }));
}

fn track(v: &mut WordView) {
    v.set_tracking(true);
    v.set_author("Ada");
    v.set_now("2026-12-01T10:00:00Z");
}

fn document(v: &mut WordView) -> Element {
    Package::read(&v.save().unwrap()).unwrap().xml("word/document.xml").unwrap().root.clone()
}

/// The document's sections as they read: their text, what differs from a plain page, and what their headers say.
fn sections(v: &WordView) -> Vec<String> {
    let list = crate::sections(&v.doc);
    let mut blocks = v.blocks(StoryId::Body).iter();
    let mut out = Vec::new();
    for (i, s) in list.iter().enumerate() {
        let mut text = Vec::new();
        for b in blocks.by_ref() {
            text.push(if let Block::Paragraph(p) = b { p.plain_text() } else { "table".into() });
            if section_edit::ends_section(b).is_some() {
                break;
            }
        }
        let mut said = text.join("/");
        if s.start != "nextPage" {
            said += &format!(" ({})", s.start);
        }
        if s.columns > 1 {
            said += &format!(" {} columns", s.columns);
        }
        if s.landscape {
            said += " landscape";
        }
        let kinds = [Some("default"), s.title_page.then_some("first"), v.extras.even_headers.then_some("even")];
        for kind in kinds.into_iter().flatten() {
            for (which, mark) in [(StoryKind::Header, "^"), (StoryKind::Footer, "_")] {
                if let Some(story) = v.header_of(i, which, kind) {
                    let text: Vec<String> = v
                        .blocks(StoryId::Story(story))
                        .iter()
                        .map(|b| if let Block::Paragraph(p) = b { p.plain_text() } else { String::new() })
                        .collect();
                    said += &format!(" {}{mark}{}", if kind == "default" { "" } else { kind }, text.join("/"));
                }
            }
        }
        out.push(said);
    }
    out
}

/// What Word needs of sections: their settings in order, and references to headers that are there.
fn check(v: &mut WordView) {
    let bytes = v.save().unwrap();
    let pkg = Package::read(&bytes).unwrap();
    let root = pkg.xml("word/document.xml").unwrap().root.clone();
    let rels = pkg.rels("word/document.xml").unwrap();
    let body = root.child(ns::W, "body").unwrap();
    let own: Vec<_> = body.children_named(ns::W, "p").filter_map(|p| p.path(ns::W, &["pPr", "sectPr"])).collect();
    // (The last one needn't say anything.)
    let count = own.len() + 1;
    for sect in own.into_iter().chain(body.child(ns::W, "sectPr")) {
        assert!(sect.children_in_order(crate::sections::ORDER), "{}", sect.to_xml_string());
        let mut seen = Vec::new();
        for r in sect.elements().filter(|e| e.local.ends_with("Reference")) {
            let slot = (r.local.clone(), r.attr_ns(ns::W, "type").unwrap().to_string());
            assert!(!seen.contains(&slot), "{}", sect.to_xml_string());
            seen.push(slot);
            let to = rels.get(r.attr_ns(ns::R, "id").unwrap()).expect("a relationship");
            assert!(pkg.has(&office_core::opc::names::resolve("word/document.xml", &to.target)), "{}", to.target);
        }
    }
    let now = sections(v);
    assert_eq!(now.len(), count);
    assert_eq!(sections(&laid(WordView::open(&bytes).unwrap())), now);
    // As laid out here, piece by piece, or all at once.
    v.layout(&mut FixedMeasurer::default());
    let pages = |v: &WordView| v.pages.iter().map(|p| (p.section, p.shown, p.header, p.footer, p.top.round() as i64)).collect::<Vec<_>>();
    let was = pages(v);
    v.dirty = Dirty::Full;
    v.story_cache.clear();
    v.pagination_cache.pages.clear();
    v.layout_full(&mut FixedMeasurer::default());
    assert_eq!(pages(v), was);
}

/// Types a header or footer for `page`.
fn head(v: &mut WordView, page: usize, kind: StoryKind, text: &str) {
    v.layout(&mut FixedMeasurer::default());
    assert!(v.edit_header_footer(page, kind));
    v.insert_text(text);
    v.exit_header_footer();
    v.layout(&mut FixedMeasurer::default());
}

#[test]
fn a_break_splits_a_section_and_going_takes_it_back() {
    let mut v = open(&["One two", "Three"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    caret(&mut v, 0, 3);
    assert!(change(&mut v, json!({ "change": "break", "start": "nextPage" })));
    assert_eq!(sections(&v), ["One ^Head", " two/Three ^Head"]);
    assert_eq!(v.pages.len(), 2);
    assert_eq!(v.sel.focus, Pos::new(Path(vec![1]), 0));
    check(&mut v);
    // In the middle of the text: one that goes on the same page, in the section before it.
    caret(&mut v, 2, 0);
    assert!(change(&mut v, json!({ "change": "break", "start": "continuous" })));
    assert_eq!(sections(&v), ["One ^Head", " two ^Head", "Three (continuous) ^Head"]);
    assert_eq!(v.page_setup_state().sections, 3);
    assert_eq!((v.page_setup_state().section, v.page_setup_state().start.as_str()), (2, "continuous"));
    check(&mut v);
    v.undo();
    v.undo();
    assert_eq!(sections(&v), ["One two/Three ^Head"]);
    v.redo();
    v.redo();
    assert_eq!(sections(&v).len(), 3);
    // Backspace at the start of a section takes its break out, and then joins the paragraphs.
    caret(&mut v, 1, 0);
    v.backspace(false);
    assert_eq!(sections(&v), ["One/ two ^Head", "Three (continuous) ^Head"]);
    check(&mut v);
    v.backspace(false);
    assert_eq!(sections(&v), ["One two ^Head", "Three (continuous) ^Head"]);
    // So does Delete at the end of one.
    caret(&mut v, 0, 7);
    v.delete_forward(false);
    assert_eq!(sections(&v), ["One two/Three ^Head"]);
    check(&mut v);
    v.undo();
    caret(&mut v, 1, 0);
    assert!(change(&mut v, json!({ "change": "removeBreak" })));
    assert_eq!(sections(&v), ["One two/Three ^Head"]);
    assert!(!change(&mut v, json!({ "change": "removeBreak" })));
}

#[test]
fn deleting_text_over_breaks_keeps_what_the_next_section_said() {
    let mut v = open(&["One", "Two", "Three", "Four"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    for at in [1, 2, 3] {
        caret(&mut v, at, 0);
        change(&mut v, json!({ "change": "break", "start": "oddPage" }));
    }
    caret(&mut v, 2, 0);
    change(&mut v, json!({ "change": "page", "to": "section", "page": { "landscape": true } }));
    assert_eq!(sections(&v), ["One ^Head", "Two (oddPage) ^Head", "Three (oddPage) landscape ^Head", "Four (oddPage) ^Head"]);
    v.set_selection(Selection { anchor: Pos::new(Path(vec![0]), 1), focus: Pos::new(Path(vec![2]), 2) });
    v.insert_text("-");
    assert_eq!(sections(&v), ["O-ree landscape ^Head", "Four (oddPage) ^Head"]);
    check(&mut v);
    v.undo();
    assert_eq!(sections(&v).len(), 4);
    v.redo();
    v.undo();
    v.select_all();
    v.delete_forward(false);
    assert_eq!(sections(&v), [" ^Head"]);
    check(&mut v);
    v.undo();
    assert_eq!(sections(&v)[2], "Three (oddPage) landscape ^Head");
    check(&mut v);
}

#[test]
fn a_header_made_later_stays_when_what_came_before_is_undone() {
    let mut v = open(&["One", "Two"]);
    caret(&mut v, 1, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    turn(&mut v);
    caret(&mut v, 0, 0);
    v.insert_text("x");
    head(&mut v, 0, StoryKind::Header, "Head");
    assert_eq!(sections(&v), ["xOne landscape ^Head", "Two landscape ^Head"]);
    // The header's text, then what was typed, then the page setup.
    v.undo();
    v.undo();
    v.undo();
    assert_eq!(sections(&v), ["One ^", "Two ^"]);
    v.undo();
    assert_eq!(sections(&v), ["One/Two"]);
    while v.redo() {}
    assert_eq!(sections(&v), ["xOne landscape ^Head", "Two landscape ^Head"]);
    check(&mut v);
}

#[test]
fn columns_for_a_section_the_document_or_the_selected_text() {
    let mut v = open(&["One", "Two", "Three", "Four"]);
    assert!(change(&mut v, json!({ "change": "columns", "to": "section", "count": 2, "space": 400, "line": true })));
    let c = v.page_setup_state().columns;
    assert_eq!((c.count, c.space_twips, c.line), (2, 400, true));
    v.undo();
    v.layout(&mut FixedMeasurer::default());
    assert_eq!(v.page_setup_state().columns.count, 1);
    // Selected paragraphs get a section of their own, as in Word.
    v.set_selection(Selection { anchor: Pos::new(Path(vec![1]), 1), focus: Pos::new(Path(vec![2]), 2) });
    assert!(change(&mut v, json!({ "change": "columns", "to": "text", "count": 3 })));
    assert_eq!(sections(&v), ["One", "Two/Three (continuous) 3 columns", "Four (continuous)"]);
    assert_eq!(
        v.pages.iter().filter(|p| !p.joins).count(),
        1,
        "{:?}",
        v.pages.iter().map(|p| (p.section, p.number, p.joins, p.body_x)).collect::<Vec<_>>()
    );
    check(&mut v);
    v.undo();
    assert_eq!(sections(&v), ["One/Two/Three/Four"]);
    v.redo();
    // The same ones again change that section.
    assert!(change(&mut v, json!({ "change": "columns", "to": "text", "count": 2, "widths": [[2000, 500], [6860, 0]] })));
    assert_eq!(sections(&v)[1], "Two/Three (continuous) 2 columns");
    assert_eq!(v.page_setup_state().columns.widths_twips, [(2000, 500), (6860, 0)]);
    let xml = document(&mut v).to_xml_string();
    assert!(xml.contains(r#"<w:col w:w="2000" w:space="500"/><w:col w:w="6860"/>"#), "{xml}");
    // Wider pages have wider columns.
    assert!(change(&mut v, json!({ "change": "page", "to": "section", "page": { "landscape": true } })));
    let wide = v.page_setup_state().columns.widths_twips;
    assert!(wide[0].0 == 2769 && (wide.iter().map(|w| w.0 + w.1).sum::<i64>() - 12_960).abs() < 4, "{wide:?}");
    v.undo();
    v.layout(&mut FixedMeasurer::default());
    // A new number of columns makes them alike.
    assert!(change(&mut v, json!({ "change": "columns", "to": "all", "count": 1 })));
    assert_eq!(sections(&v), ["One", "Two/Three (continuous)", "Four (continuous)"]);
    check(&mut v);

    // One page on its side among the others.
    let mut v = open(&["One", "Two", "Three"]);
    caret(&mut v, 1, 1);
    assert!(change(&mut v, json!({ "change": "page", "to": "text", "page": { "landscape": true } })));
    assert_eq!(sections(&v), ["One", "Two landscape", "Three"]);
    assert_eq!(v.pages.iter().map(|p| p.width > p.height).collect::<Vec<_>>(), [false, true, false]);
    check(&mut v);

    // To the start of a paragraph is without it, but one that's empty has no more to select.
    for (text, last) in [("Three", "Three"), ("", "")] {
        let mut v = open(&["One", "Two", text]);
        v.set_selection(Selection { anchor: Pos::new(Path(vec![1]), 0), focus: Pos::new(Path(vec![2]), 0) });
        assert!(change(&mut v, json!({ "change": "columns", "to": "text", "count": 2 })));
        let want = if last.is_empty() {
            vec!["One", "Two/ (continuous) 2 columns"]
        } else {
            vec!["One", "Two (continuous) 2 columns", "Three (continuous)"]
        };
        assert_eq!(sections(&v), want);
    }

    // From the first paragraph to the last there's nothing to cut.
    let mut v = open(&["One", "Two"]);
    v.select_all();
    change(&mut v, json!({ "change": "columns", "to": "text", "count": 2 }));
    assert_eq!(sections(&v), ["One/Two 2 columns"]);
    caret(&mut v, 0, 1);
    v.column_break();
    v.layout(&mut FixedMeasurer::default());
    assert!(document(&mut v).to_xml_string().contains(r#"<w:br w:type="column"/>"#));
    assert_eq!((v.pages.len(), v.pages[0].more.len()), (1, 1));
}

#[test]
fn first_and_even_pages_have_headers_of_their_own() {
    let mut v = open(&["One", "Two", "Three"]);
    for at in [1, 2] {
        caret(&mut v, at, 0);
        v.page_break();
    }
    head(&mut v, 0, StoryKind::Header, "All");
    assert!(change(&mut v, json!({ "change": "firstPage", "to": "section", "on": true })));
    assert!(change(&mut v, json!({ "change": "evenPages", "on": true })));
    let shown = |v: &WordView| (0..3).map(|p| v.header_footer_text(p, StoryKind::Header)).collect::<Vec<_>>();
    assert_eq!(shown(&v), [None, None, Some("All".into())]);
    head(&mut v, 0, StoryKind::Header, "First");
    head(&mut v, 1, StoryKind::Header, "Even");
    head(&mut v, 1, StoryKind::Footer, "Even foot");
    assert_eq!(shown(&v), [Some("First".into()), Some("Even".into()), Some("All".into())]);
    check(&mut v);
    let settings = Package::read(&v.save().unwrap()).unwrap().xml("word/settings.xml").unwrap().root.clone();
    assert!(settings.child(ns::W, "evenAndOddHeaders").is_some());
    assert_eq!(shown(&reopen(&mut v)), shown(&v));
    // While a header's edited, turning one on goes to the one the page has now.
    assert!(change(&mut v, json!({ "change": "firstPage", "to": "section", "on": false })));
    assert!(v.edit_header_footer(0, StoryKind::Header));
    assert!(change(&mut v, json!({ "change": "firstPage", "to": "section", "on": true })));
    let state = v.page_setup_state();
    assert_eq!((state.header.unwrap().pages, state.first_page, state.even_pages), ("first", true, true));
    assert_eq!(v.blocks(v.story)[0], Block::Paragraph(Paragraph::text("First")));
    v.exit_header_footer();
    while v.undo() {}
    assert!(!v.page_setup_state().even_pages);
    check(&mut v);
}

#[test]
fn a_section_goes_on_with_the_header_before_it_until_it_has_its_own() {
    let mut v = open(&["One", "Two"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    caret(&mut v, 1, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    assert!(v.edit_header_footer(0, StoryKind::Header));
    assert_eq!(v.page_setup_state().header.unwrap().linked, None);
    assert!(!change(&mut v, json!({ "change": "linked", "on": false })));
    assert!(v.edit_header_footer(1, StoryKind::Header));
    assert_eq!(v.page_setup_state().header.unwrap().linked, Some(true));
    assert!(change(&mut v, json!({ "change": "linked", "on": false })));
    assert_eq!(v.page_setup_state().header.unwrap().linked, Some(false));
    v.insert_text("My ");
    v.exit_header_footer();
    assert_eq!(sections(&v), ["One ^Head", "Two ^My Head"]);
    check(&mut v);
    v.undo();
    v.undo();
    assert_eq!(sections(&v), ["One ^Head", "Two ^Head"]);
    v.redo();
    v.redo();
    v.layout(&mut FixedMeasurer::default());
    assert!(v.edit_header_footer(1, StoryKind::Header));
    assert!(change(&mut v, json!({ "change": "linked", "on": true })));
    assert_eq!(sections(&v), ["One ^Head", "Two ^Head"]);
    assert_eq!(v.page_setup_state().header.unwrap().linked, Some(true));
    check(&mut v);
}

#[test]
fn a_watermark_is_behind_every_page_as_word_has_it() {
    let mut v = open(&["One", "Two"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    caret(&mut v, 1, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    let draft = json!({ "text": "DRAFT", "font": "Calibri", "color": "C0C0C0", "diagonal": true, "faded": true });
    assert!(change(&mut v, json!({ "change": "watermark", "mark": draft })));
    let there = v.watermark().unwrap();
    assert_eq!((there.text.as_str(), there.font.as_str(), there.color.as_str()), ("DRAFT", "Calibri", "C0C0C0"));
    assert_eq!((there.diagonal, there.faded, there.size, there.washout), (true, true, None, false));
    assert_eq!(sections(&v), ["One ^Head", "Two ^Head"]);
    let pkg = Package::read(&v.save().unwrap()).unwrap();
    let headers: Vec<String> = (1..=3).map(|n| pkg.xml(&format!("word/header{n}.xml")).unwrap().root.to_xml_string()).collect();
    for xml in &headers {
        assert!(xml.contains(r#"id="PowerPlusWaterMarkObject"#) && xml.contains(r#"string="DRAFT""#), "{xml}");
        // Word's own size for it on a Letter page with inch margins.
        assert!(xml.contains("width:412.") && xml.contains("height:247."), "{}", &xml[xml.find("v:shape id").unwrap()..]);
    }
    check(&mut v);
    assert_eq!(reopen(&mut v).watermark(), Some(there));
    // Another one takes its place, and undo brings it back.
    let own = json!({ "text": "Do not copy", "font": "Arial", "color": "FF0000", "size": 60.0 });
    assert!(change(&mut v, json!({ "change": "watermark", "mark": own })));
    let now = reopen(&mut v).watermark().unwrap();
    assert_eq!((now.text.as_str(), now.size, now.diagonal, now.faded), ("Do not copy", Some(60.0), false, false));
    v.undo();
    assert_eq!(v.watermark().unwrap().text, "DRAFT");
    v.redo();
    assert!(change(&mut v, json!({ "change": "watermark", "mark": null })));
    assert_eq!(v.watermark(), None);
    let pkg = Package::read(&v.save().unwrap()).unwrap();
    assert!(!pkg.xml("word/header1.xml").unwrap().root.to_xml_string().contains("pict"));
    assert_eq!(sections(&v), ["One ^Head", "Two ^Head"]);
    check(&mut v);
}

#[test]
fn a_picture_watermark_is_related_from_every_header() {
    let mut v = open(&["One"]);
    let png = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/icon.png")).unwrap_or_else(|_| tiny_png());
    let part = v.add_watermark_picture(png, "image/png").unwrap();
    assert!(change(&mut v, json!({ "change": "watermark", "mark": { "picture": part, "washout": true } })));
    let there = v.watermark().unwrap();
    assert_eq!((there.picture.as_deref(), there.washout, there.scale), (Some(&*part), true, None));
    let bytes = v.save().unwrap();
    let pkg = Package::read(&bytes).unwrap();
    for n in 1..=3 {
        let name = format!("word/header{n}.xml");
        let xml = pkg.xml(&name).unwrap().root.clone();
        let data = xml.descendant(ns::VML, "imagedata").unwrap();
        let rel = pkg.rels(&name).unwrap().get(data.attr_ns(ns::R, "id").unwrap()).unwrap().clone();
        assert!(pkg.has(&office_core::opc::names::resolve(&name, &rel.target)));
        assert_eq!(data.attr("gain"), Some("19661f"));
    }
    assert!(change(&mut v, json!({ "change": "watermark", "mark": { "picture": part, "scale": 50 } })));
    let there = reopen(&mut v).watermark().unwrap();
    assert_eq!((there.washout, there.scale), (false, Some(50.0)));
}

fn tiny_png() -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend([0, 0, 0, 40, 0, 0, 0, 20, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

/// A header as Word writes one with a watermark from its gallery, in a content control.
const GALLERY: &str = r##"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><w:sdt><w:sdtPr><w:id w:val="-1318336367"/><w:docPartObj><w:docPartGallery w:val="Watermarks"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent><w:p><w:pPr><w:pStyle w:val="Header"/></w:pPr><w:r><w:rPr><w:noProof/></w:rPr><w:pict><v:shapetype id="_x0000_t136" coordsize="21600,21600"/><v:shape id="PowerPlusWaterMarkObject357476642" o:spid="_x0000_s2049" type="#_x0000_t136" style="position:absolute;margin-left:0;margin-top:0;width:527.85pt;height:131.95pt;rotation:315;z-index:-251658752;mso-position-horizontal:center;mso-position-horizontal-relative:margin;mso-position-vertical:center;mso-position-vertical-relative:margin" o:allowincell="f" fillcolor="silver" stroked="f"><v:fill opacity=".5"/><v:textpath style="font-family:&quot;Calibri&quot;;font-size:1pt" string="CONFIDENTIAL"/></v:shape></w:pict></w:r><w:r><w:t>Head</w:t></w:r></w:p></w:sdtContent></w:sdt></w:hdr>"##;

#[test]
fn words_own_watermark_is_read_changed_and_taken_out() {
    let mut v = open(&["One"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let ty = pkg.content_type("word/header1.xml").unwrap().to_string();
    pkg.put_xml("word/header1.xml", &office_core::xml::XmlDoc::new(parse_element(GALLERY).unwrap()), &ty);
    let bytes = pkg.to_bytes().unwrap();
    let open = || laid(WordView::open(&bytes).unwrap());
    let mut v = open();
    let there = v.watermark().unwrap();
    assert_eq!((there.text.as_str(), there.font.as_str(), there.color.as_str()), ("CONFIDENTIAL", "Calibri", "C0C0C0"));
    assert_eq!((there.diagonal, there.faded, there.size), (true, true, None), "{:?}", v.page_setup());
    assert!(change(&mut v, json!({ "change": "watermark", "mark": { "text": "DRAFT", "font": "Calibri", "color": "C0C0C0" } })));
    let xml = Package::read(&v.save().unwrap()).unwrap().xml("word/header1.xml").unwrap().root.to_xml_string();
    assert!(!xml.contains("CONFIDENTIAL") && xml.contains("DRAFT") && xml.contains("Head"), "{xml}");
    let mut v = open();
    assert!(change(&mut v, json!({ "change": "watermark", "mark": null })));
    assert_eq!(v.watermark(), None, "{:?}", v.blocks(StoryId::Story(0)));
    let xml = Package::read(&v.save().unwrap()).unwrap().xml("word/header1.xml").unwrap().root.to_xml_string();
    assert!(!xml.contains("pict") && xml.contains("Head"), "{xml}");
    // Tracked, it's marked, and rejecting brings it back.
    let mut v = open();
    track(&mut v);
    assert!(change(&mut v, json!({ "change": "watermark", "mark": { "text": "DRAFT", "font": "Calibri", "color": "C0C0C0" } })));
    assert_eq!(v.watermark().unwrap().text, "DRAFT");
    let mut back = reopen(&mut v);
    assert!(back.resolve_revisions(false) > 0);
    assert_eq!(back.watermark().unwrap().text, "CONFIDENTIAL");
    assert!(v.resolve_revisions(true) > 0);
    assert_eq!((v.watermark().unwrap().text.as_str(), v.revisions().len()), ("DRAFT", 0));
    let xml = Package::read(&v.save().unwrap()).unwrap().xml("word/header1.xml").unwrap().root.to_xml_string();
    assert!(!xml.contains("CONFIDENTIAL"), "{xml}");
}

#[test]
fn breaks_and_settings_are_tracked_as_word_does() {
    let mut v = open(&["One", "Two", "Three"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    let before = sections(&v);
    track(&mut v);
    caret(&mut v, 1, 0);
    assert!(change(&mut v, json!({ "change": "break", "start": "continuous" })));
    assert_eq!(sections(&v), ["One/ ^Head", "Two/Three (continuous) ^Head"]);
    assert_eq!(v.revisions().len(), 1);
    check(&mut v);
    let mut back = reopen(&mut v);
    back.resolve_revisions(false);
    assert_eq!(sections(&back), before);
    check(&mut back);
    v.resolve_revisions(true);
    assert_eq!(sections(&v), ["One/ ^Head", "Two/Three (continuous) ^Head"]);
    // Columns and margins are changes to the section's formatting.
    assert!(change(&mut v, json!({ "change": "columns", "to": "all", "count": 2 })));
    turn(&mut v);
    assert_eq!(v.revisions().len(), 2);
    let mut back = reopen(&mut v);
    assert_eq!(back.revisions().len(), 2);
    assert!(back.select_revision(1));
    assert_eq!(back.resolve_revision(1, false), 1);
    assert_eq!(sections(&back), ["One/ 2 columns landscape ^Head", "Two/Three (continuous) ^Head"]);
    assert_eq!(back.resolve_revision(0, false), 1);
    assert_eq!(sections(&back), ["One/ ^Head", "Two/Three (continuous) ^Head"]);
    back.undo();
    back.undo();
    assert_eq!(back.revisions().len(), 2);
    check(&mut v);
    assert_eq!(v.resolve_revisions(true), 2);
    assert_eq!(sections(&v), ["One/ 2 columns landscape ^Head", "Two/Three (continuous) 2 columns landscape ^Head"]);
    check(&mut v);
    // Taking a break out marks the end of its paragraph deleted.
    caret(&mut v, 2, 0);
    assert!(change(&mut v, json!({ "change": "removeBreak" })));
    assert_eq!((sections(&v).len(), v.revisions().len()), (2, 1));
    v.resolve_revisions(true);
    assert_eq!(sections(&v), ["One/Two/Three 2 columns landscape ^Head"]);
    check(&mut v);
}

/// One change to sections or the text around them, picked by `next`.
fn act(v: &mut WordView, next: &mut dyn FnMut(u32) -> u32) -> String {
    let blocks = v.blocks(StoryId::Body).len() as u32;
    let (a, b) = (next(blocks), next(blocks));
    let at = |v: &WordView, i: u32, n: u32| {
        let len = pos::para(v.blocks(StoryId::Body), &Path(vec![i])).map_or(0, text::len);
        Pos::new(Path(vec![i]), n % (len + 1))
    };
    let (n, m) = (next(4), next(4));
    if !v.in_body() {
        v.exit_header_footer();
    }
    v.set_selection(Selection::caret(at(v, a, n)));
    let start = ["nextPage", "continuous", "evenPage", "oddPage"][next(4) as usize];
    let to = ["section", "all", "text"][next(3) as usize];
    let draft = match next(14) {
        0..=2 => json!({ "change": "break", "start": start }),
        3 => json!({ "change": "removeBreak" }),
        4 => json!({ "change": "start", "start": start }),
        5 => {
            v.set_selection(Selection { anchor: at(v, a, n), focus: at(v, b, m) });
            json!({ "change": "columns", "to": to, "count": 1 + next(3) })
        }
        6 => json!({ "change": "page", "to": to, "page": { "landscape": next(2) == 0 } }),
        7 => json!({ "change": "firstPage", "to": "section", "on": next(2) == 0 }),
        8 => json!({ "change": "evenPages", "on": next(2) == 0 }),
        9 => {
            v.set_selection(Selection { anchor: at(v, a, n), focus: at(v, b, m) });
            v.insert_text("-");
            return format!("typed over {a}.{n}-{b}.{m}");
        }
        10 => {
            v.backspace(false);
            return format!("backspace at {a}.{n}");
        }
        11 => {
            v.enter();
            return format!("enter at {a}.{n}");
        }
        kind => {
            v.layout(&mut FixedMeasurer::default());
            let page = next(v.pages.len() as u32) as usize;
            if !v.edit_header_footer(page, if kind == 12 { StoryKind::Header } else { StoryKind::Footer }) {
                return "no header".into();
            }
            let mut said = format!("header on {page} {:?} {:?}", v.story, v.page_setup_state().header);
            if next(2) == 0 {
                let on = next(2) == 0;
                said += &format!(" linked {on} {} {:?}", change(v, json!({ "change": "linked", "on": on })), v.story);
            }
            if !v.in_body() {
                v.insert_text("h");
            }
            v.exit_header_footer();
            return said;
        }
    };
    let said = format!("{draft} at {a}.{n}");
    change(v, draft);
    said
}

#[test]
fn any_change_goes_back_and_is_kept() {
    each_case(0..300u32, |round| {
        let mut next = layout_tests::random(u64::from(round) + 11);
        let mut next = move |n: u32| next(n.max(1));
        let mut v = open(&["One", "Two", "", "Four"]);
        let mut did = Vec::new();
        for _ in 0..8 {
            v.layout(&mut FixedMeasurer::default());
            did.push(act(&mut v, &mut next));
            check(&mut v);
            did.push(format!("{:?}", sections(&v)));
        }
        let bare = |all: Vec<String>| {
            all.into_iter()
                .map(|s| s.split(['^', '_']).next().unwrap().replace(" first", "").replace(" even", "").trim_end().to_string())
                .collect::<Vec<_>>()
        };
        let last = sections(&v);
        while v.undo() {}
        assert_eq!(bare(sections(&v)), ["One/Two//Four"], "round {round}: {did:#?}");
        while v.redo() {
            did.push(format!("redo {:?}", sections(&v)));
        }
        assert_eq!(sections(&v), last, "round {round}: {did:#?}");
        check(&mut v);
    });
}

#[test]
fn any_tracked_change_can_be_rejected() {
    each_case(0..300u32, |round| {
        let mut next = layout_tests::random(u64::from(round) + 5);
        let mut next = move |n: u32| next(n.max(1));
        let mut v = open(&["One", "Two", "Three", "Four"]);
        head(&mut v, 0, StoryKind::Header, "Head");
        caret(&mut v, 2, 0);
        change(&mut v, json!({ "change": "break", "start": "oddPage" }));
        track(&mut v);
        let before = crate::sections(&v.doc);
        let mut did = Vec::new();
        for _ in 0..3 {
            did.push(act(&mut v, &mut next));
            check(&mut v);
        }
        v.resolve_revisions(false);
        assert_eq!(v.revisions().len(), 0, "round {round}: {did:#?}");
        let plain =
            |all: Vec<crate::Section>| all.into_iter().map(|s| (s.start.clone(), s.columns, s.landscape, s.title_page)).collect::<Vec<_>>();
        assert_eq!(plain(crate::sections(&v.doc)), plain(before), "round {round}: {did:#?} {:?}", sections(&v));
        check(&mut v);
    });
}

#[test]
fn people_changing_sections_at_once_end_up_with_the_same() {
    let b = open(&["One", "Two", "Three", "Four"]).save().unwrap();
    each_case(TestNet::rounds(150), |round| {
        let mut next = layout_tests::random(u64::from(round) + 2);
        let mut next = move |n: u32| next(n.max(1));
        let mut room: TestRoom<WordView> = TestRoom::from_views((0..3).map(|_| WordView::open(&b).unwrap()).collect());
        for (v, name) in room.views.iter_mut().zip(["Ada", "Bo", "Cy"]) {
            v.set_author(name);
            v.set_now("2026-12-01T10:00:00Z");
            if round % 3 == 0 && name == "Ada" {
                v.set_tracking(true);
            }
        }
        for _ in 0..25 {
            let v = &mut room.views[next(3) as usize];
            match next(9) {
                0..=4 => drop(act(v, &mut next)),
                5 => _ = v.undo(),
                6 => {
                    let text = ["A", "B"][next(2) as usize];
                    let mark = json!({ "text": text, "font": "Arial", "color": "C0C0C0" });
                    change(v, json!({ "change": "watermark", "mark": if next(3) == 0 { Value::Null } else { mark } }));
                }
                _ => room.sync(),
            }
        }
        room.sync();
        room.sync();
        let first = document(&mut room.views[0]);
        let said = sections(&room.views[0]);
        for v in &mut room.views[1..] {
            assert_eq!(sections(v), said, "round {round}");
            same(&document(v), &first, &format!("round {round}"));
        }
        check(&mut room.views[0]);
    });
}

/// Each of two people who split the paragraph a section ends with takes its break along to a new one.
#[test]
fn a_break_stays_one_when_two_people_split_its_paragraph() {
    let mut v = open(&["Alpha", "Omega", "After"]);
    let plain = v.save().unwrap();
    caret(&mut v, 2, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    let b = v.save().unwrap();
    type Edit<'a> = &'a dyn Fn(&mut WordView);
    fn split(at: u32) -> impl Fn(&mut WordView) {
        move |v| {
            caret(v, 1, at);
            v.enter();
        }
    }
    let join = |v: &mut WordView| {
        caret(v, 1, 0);
        v.backspace(false);
    };
    let cases: [(Edit, Edit, &str); 6] = [
        (&split(2), &split(4), "Alpha/Om/eg/a"),
        (&split(4), &split(2), "Alpha/Om/eg/a"),
        (&split(2), &split(2), "Alpha/Om//ega"),
        (&split(0), &split(5), "Alpha//Omega/"),
        (&split(2), &join, "AlphaOm/ega"),
        (&join, &split(2), "AlphaOm/ega"),
    ];
    for (one, other, first) in cases {
        // Without a break it's the same, but for that.
        let [plain, broken] = [&plain, &b].map(|b| {
            let mut room: TestRoom<WordView> = TestRoom::from_views((0..3).map(|_| laid(WordView::open(b).unwrap())).collect());
            one(&mut room.views[0]);
            other(&mut room.views[1]);
            room.sync();
            let mut said = Vec::new();
            for i in [2, 1, 0] {
                room.views[i].undo();
                room.sync();
                room.views[1..].iter().for_each(|v| assert_eq!(sections(v), sections(&room.views[0])));
                said.push(sections(&room.views[0]));
            }
            said
        });
        assert_eq!(broken[0], [first, "After"]);
        assert!(broken.iter().all(|said| said.len() == 2), "{broken:?}");
        assert_eq!(broken.iter().map(|said| said.join("/")).collect::<Vec<_>>(), plain.concat(), "{first}");
    }
}

#[test]
fn a_crash_loses_none_of_it() {
    each_case(0..100u32, |round| {
        let mut next = layout_tests::random(u64::from(round) + 9);
        let mut next = move |n: u32| next(n.max(1));
        let mut v = open(&["One", "Two", "Three", "Four"]);
        let mut kept = reopen(&mut v);
        let mut v = reopen(&mut v);
        v.recovery_start();
        if round % 2 == 0 {
            track(&mut v);
        }
        for _ in 0..8 {
            act(&mut v, &mut next);
            if next(4) == 0 {
                v.undo();
            }
            match v.recovery_take() {
                JournalTake::Delta(op) => assert!(kept.recovery_apply(&op), "round {round}"),
                JournalTake::Invalidated => panic!("round {round}: it fits what came before"),
                _ => {}
            }
        }
        assert_eq!(sections(&kept), sections(&v), "round {round}");
        same(&document(&mut kept), &document(&mut v), &format!("round {round}"));
    });
}

/// Files other apps make: no settings for the last section, or nothing but a table.
#[test]
fn files_without_what_word_writes_take_every_change() {
    let strip = |v: &mut WordView, body: &str| {
        let mut pkg = Package::read(&v.save().unwrap()).unwrap();
        let ty = pkg.content_type("word/document.xml").unwrap().to_string();
        let xml = format!(r#"<w:document xmlns:w="{}"><w:body>{body}</w:body></w:document>"#, ns::W);
        pkg.put_xml("word/document.xml", &office_core::xml::XmlDoc::new(parse_element(&xml).unwrap()), &ty);
        laid(WordView::open(&pkg.to_bytes().unwrap()).unwrap())
    };
    let table = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>In</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let para = |t: &str| format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>");
    let bodies = [
        para("One"),
        String::new(),
        table.to_string(),
        format!("{table}{}", para("After")),
        format!("{}{table}{table}{}", para("One"), para("End")),
    ];
    for body in &bodies {
        for tracked in [false, true] {
            for (n, draft) in [
                json!({ "change": "break", "start": "nextPage" }),
                json!({ "change": "columns", "to": "text", "count": 2 }),
                json!({ "change": "page", "to": "text", "page": { "landscape": true } }),
                json!({ "change": "page", "to": "all", "page": { "landscape": true } }),
                json!({ "change": "firstPage", "to": "section", "on": true }),
                json!({ "change": "removeBreak" }),
                json!({ "change": "watermark", "mark": { "text": "DRAFT", "font": "Arial", "color": "C0C0C0" } }),
            ]
            .into_iter()
            .enumerate()
            {
                let mut v = strip(&mut open(&["x"]), body);
                let blocks = v.blocks(StoryId::Body).len();
                if tracked {
                    track(&mut v);
                }
                if n == 1 && blocks > 2 {
                    // From the first table to the second.
                    v.set_selection(Selection { anchor: Pos::new(Path(vec![1, 0, 0, 0]), 0), focus: Pos::new(Path(vec![2, 0, 0, 0]), 1) });
                }
                change(&mut v, draft.clone());
                check(&mut v);
                v.edit_header_footer(0, StoryKind::Header);
                v.insert_text("h");
                v.exit_header_footer();
                check(&mut v);
                while v.undo() {}
                assert_eq!(v.blocks(StoryId::Body).len(), blocks, "{draft} on {body}");
                while v.redo() {}
                check(&mut v);
            }
        }
    }
}

#[test]
fn an_agents_page_layout_is_undone_in_any_section() {
    let mut v = open(&["One", "Two", "Three"]);
    caret(&mut v, 1, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    let b = v.save().unwrap();
    for (block, draft) in [
        (0, json!({ "change": "columns", "to": "section", "count": 2 })),
        (2, json!({ "change": "break", "start": "nextPage" })),
        (1, json!({ "change": "removeBreak" })),
        (1, json!({ "change": "page", "to": "text", "page": { "landscape": true } })),
    ] {
        let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| laid(WordView::open(&b).unwrap())).collect());
        room.views[0].collab_watch("c1");
        let before = sections(&room.views[0]);
        caret(&mut room.views[1], block, 0);
        assert!(change(&mut room.views[1], draft.clone()));
        room.sync();
        assert_ne!(sections(&room.views[0]), before, "{draft}");
        // The person makes a header meanwhile, which stays. (With the break gone, it's the one section's.)
        let mine = if draft["change"] == "removeBreak" { "" } else { " ^Mine" };
        if !mine.is_empty() {
            head(&mut room.views[0], 0, StoryKind::Header, "Mine");
            room.sync();
        }
        room.views[0].collab_undo("c1", 0, false);
        room.sync();
        let now: Vec<String> = before.iter().map(|s| format!("{s}{mine}")).collect();
        for v in &room.views {
            assert_eq!(sections(v), now, "{draft}");
        }
    }
}

#[test]
fn two_people_can_change_one_section_at_once() {
    let mut v = open(&["One", "Two"]);
    caret(&mut v, 1, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    let b = v.save().unwrap();
    for block in [0, 1] {
        let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| laid(WordView::open(&b).unwrap())).collect());
        room.views.iter_mut().for_each(|v| caret(v, block, 0));
        change(&mut room.views[0], json!({ "change": "columns", "to": "section", "count": 2 }));
        change(&mut room.views[1], json!({ "change": "page", "to": "section", "page": { "landscape": true } }));
        room.sync();
        let said = "2 columns landscape";
        assert!(room.views.iter().all(|v| sections(v)[block as usize].ends_with(said)), "{:?}", sections(&room.views[0]));
        // Each takes back only their own.
        room.views[0].undo();
        room.sync();
        for v in &room.views {
            let now = sections(v)[block as usize].clone();
            assert!(!now.contains("columns") && now.ends_with("landscape"), "{block}: {now}");
        }
    }
}

#[test]
fn undo_and_redo_go_to_the_header_a_change_went_to() {
    let mut v = open(&["One", "Two"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    caret(&mut v, 1, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    for draft in [
        json!({ "change": "linked", "on": false }),
        json!({ "change": "linked", "on": true }),
        json!({ "change": "firstPage", "to": "section", "on": true }),
    ] {
        assert!(v.edit_header_footer(1, StoryKind::Header));
        let before = v.story;
        assert!(change(&mut v, draft.clone()), "{draft}");
        let after = v.story;
        assert_ne!(before, after, "{draft}");
        v.undo();
        assert_eq!(v.story, before, "{draft}");
        v.redo();
        assert_eq!(v.story, after, "{draft}");
        v.layout(&mut FixedMeasurer::default());
    }
}

/// One, a table, After.
fn with_table() -> WordView {
    let mut doc = office_core::model::Document::new(office_core::Kind::Word);
    let table = office_core::model::Table::from_text(&[vec!["In".to_string()]], office_core::units::Emu::from_twips(3000));
    doc.body = Body::Flow {
        blocks: vec![Block::Paragraph(Paragraph::text("One")), Block::Table(table), Block::Paragraph(Paragraph::text("After"))],
    };
    laid(WordView::open(&Compiler::new().with_layer(Words).write(&doc, office_core::Kind::Word).unwrap()).unwrap())
}

#[test]
fn tracked_breaks_around_a_table_go_back() {
    let turn = json!({ "change": "page", "to": "text", "page": { "landscape": true } });
    let on_table = |v: &mut WordView, at: u32| v.set_selection(Selection::caret(Pos::new(Path(vec![at, 0, 0, 0]), 0)));
    let mut v = with_table();
    let before = sections(&v);
    track(&mut v);
    on_table(&mut v, 1);
    assert!(change(&mut v, turn.clone()));
    assert_eq!(sections(&v).len(), 3);
    check(&mut v);
    v.resolve_revisions(false);
    assert_eq!(sections(&v), before);
    check(&mut v);
    // Taking out one that was there is tracked too, though no paragraph follows to be joined.
    let mut v = with_table();
    on_table(&mut v, 1);
    assert!(change(&mut v, turn));
    let (before, inside) = (sections(&v), v.sel.clone());
    track(&mut v);
    assert!(change(&mut v, json!({ "change": "removeBreak" })));
    assert_eq!((sections(&v), v.revisions().len(), v.sel.clone()), (before.clone(), 1, inside));
    let mut back = reopen(&mut v);
    back.resolve_revisions(false);
    assert_eq!(sections(&back), before);
    v.resolve_revisions(true);
    assert_eq!(sections(&v), ["One/table/ landscape", "After"]);
    check(&mut v);
    // One's own that isn't accepted yet just goes, and the caret stays in its text.
    let mut v = open(&["One", "Two", "Three"]);
    track(&mut v);
    caret(&mut v, 1, 0);
    assert!(change(&mut v, json!({ "change": "break", "start": "nextPage" })));
    let at = |v: &WordView| pos::para(v.blocks(StoryId::Body), &v.sel.focus.path).unwrap().plain_text();
    assert_eq!(at(&v), "Two");
    assert!(change(&mut v, json!({ "change": "removeBreak" })));
    assert_eq!((at(&v), v.revisions().len()), ("Two".into(), 0));
}

#[test]
fn columns_and_watermarks_a_file_or_agent_gets_wrong() {
    let mut v = open(&["One"]);
    for widths in [json!([[-500, 0], [3000, 0]]), json!([[3000, 0]])] {
        assert!(change(&mut v, json!({ "change": "columns", "to": "all", "count": 2, "widths": widths })));
        let c = v.page_setup_state().columns;
        assert!(c.widths_twips.is_empty() || c.widths_twips.len() == 2 && c.widths_twips.iter().all(|w| w.0 > 0), "{c:?}");
    }
    assert!(change(&mut v, json!({ "change": "columns", "to": "all", "count": 1, "widths": [[3000, 0]] })));
    assert!(v.page_setup_state().columns.widths_twips.is_empty());
    let had = sections(&v);
    let undo = v.can_undo();
    assert!(!change(&mut v, json!({ "change": "watermark", "mark": { "picture": "word/media/none.png" } })));
    assert_eq!((sections(&v), v.can_undo()), (had, undo));
    for size in [json!(0), json!(-20)] {
        assert!(change(
            &mut v,
            json!({ "change": "watermark", "mark": { "text": "A", "font": "Arial", "color": "C0C0C0", "size": size } })
        ));
        assert!(v.watermark().unwrap().size.is_none_or(|s| s > 0.0));
    }

    // A header that's only a table, and one whose part isn't there.
    let mut v = open(&["One"]);
    head(&mut v, 0, StoryKind::Header, "Head");
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let ty = pkg.content_type("word/header1.xml").unwrap().to_string();
    let hdr = format!(
        r#"<w:hdr xmlns:w="{}"><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>In</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:hdr>"#,
        ns::W
    );
    pkg.put_xml("word/header1.xml", &office_core::xml::XmlDoc::new(parse_element(&hdr).unwrap()), &ty);
    let draft = |text: &str| json!({ "change": "watermark", "mark": { "text": text, "font": "Arial", "color": "C0C0C0" } });
    let mut v = laid(WordView::open(&pkg.to_bytes().unwrap()).unwrap());
    for text in ["ONE", "TWO"] {
        assert!(change(&mut v, draft(text)));
        let xml = Package::read(&v.save().unwrap()).unwrap().xml("word/header1.xml").unwrap().root.to_xml_string();
        assert_eq!(xml.matches("PowerPlusWaterMarkObject").count(), 1, "{xml}");
        assert!(xml.contains(&format!(r#"string="{text}""#)), "{xml}");
    }
    let mut doc = pkg.xml("word/document.xml").unwrap().root.clone();
    let r = doc.child_mut(ns::W, "body").unwrap().child_mut(ns::W, "sectPr").unwrap().child_mut(ns::W, "headerReference").unwrap();
    r.set_attr(ns::R, "id", "rIdGone");
    let ty = pkg.content_type("word/document.xml").unwrap().to_string();
    pkg.put_xml("word/document.xml", &office_core::xml::XmlDoc::new(doc), &ty);
    let mut v = laid(WordView::open(&pkg.to_bytes().unwrap()).unwrap());
    assert!(change(&mut v, draft("DRAFT")));
    assert!(v.header_of(0, StoryKind::Header, "default").is_some());
    check(&mut v);
}

/// A document of paragraphs and tables: `del:`, `ins:` and `end:` before a paragraph's text say its mark is deleted
/// or put in by Ada, and that it ends a section. `T` is a table with `cell` in it, and `C` a content
/// control.
fn made_of(blocks: &[&str], cell: &str) -> WordView {
    fn para(said: &str) -> String {
        let (mut text, mut mark, mut end) = (said, "", "");
        while let Some((what, rest)) = text.split_once(':') {
            match what {
                "del" => mark = r#"<w:rPr><w:del w:id="7" w:author="Bo" w:date="2026-12-01T10:00:00Z"/></w:rPr>"#,
                "ins" => mark = r#"<w:rPr><w:ins w:id="8" w:author="Ada" w:date="2026-12-01T10:00:00Z"/></w:rPr>"#,
                _ => end = r#"<w:sectPr><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/></w:sectPr>"#,
            }
            text = rest;
        }
        let run = if text.is_empty() { String::new() } else { format!("<w:r><w:t>{text}</w:t></w:r>") };
        format!("<w:p><w:pPr>{mark}{end}</w:pPr>{run}</w:p>")
    }
    let inside: String = cell.split('/').map(|b| if b == "T" { TABLE.replace("CELL", "<w:p/>") } else { para(b) }).collect();
    let control = format!("<w:sdt><w:sdtPr/><w:sdtContent>{}</w:sdtContent></w:sdt>", para("in"));
    let block = |b: &&str| match *b {
        "T" => TABLE.replace("CELL", &inside),
        "C" => control.clone(),
        b => para(b),
    };
    let body: String = blocks.iter().map(block).collect();
    let mut pkg = Package::read(&open(&["x"]).save().unwrap()).unwrap();
    let ty = pkg.content_type("word/document.xml").unwrap().to_string();
    let xml = format!(r#"<w:document xmlns:w="{}"><w:body>{body}</w:body></w:document>"#, ns::W);
    pkg.put_xml("word/document.xml", &office_core::xml::XmlDoc::new(parse_element(&xml).unwrap()), &ty);
    let mut v = laid(WordView::open(&pkg.to_bytes().unwrap()).unwrap());
    track(&mut v);
    v
}

const TABLE: &str = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr/>CELL</w:tc></w:tr></w:tbl>"#;

#[test]
fn accepting_and_rejecting_leaves_a_paragraph_where_word_needs_one() {
    let shape = |v: &WordView| {
        fn of(blocks: &[Block]) -> String {
            let one = |b: &Block| match b {
                Block::Paragraph(p) => format!("p{}", p.plain_text()),
                Block::Table(t) => format!("[{}]", of(&t.rows[0].cells[0].blocks)),
                Block::Raw { .. } => "raw".into(),
            };
            blocks.iter().map(one).collect::<Vec<_>>().join(" ")
        }
        of(v.blocks(StoryId::Body))
    };
    for (blocks, cell, accept, left) in [
        // A deleted end can't join a table, so the paragraph stays, as the only one there or between two tables.
        (&["del:", "T"][..], "x", true, "p [px]"),
        (&["T", "del:", "T", "End"], "x", true, "[px] p [px] pEnd"),
        (&["One", "T"], "del:/T", true, "pOne [p [p]]"),
        // Its section break goes. One that was put in goes whole.
        (&["del:end:One", "T", "End"], "x", true, "pOne [px] pEnd"),
        (&["One", "ins:end:", "T", "End"], "x", false, "pOne [px] pEnd"),
        (&["T", "ins:end:", "T", "End"], "x", false, "[px] [px] pEnd"),
        // The same before a content control, whose text can't be joined to either.
        (&["del:end:One", "C", "End"], "x", true, "pOne pin pEnd"),
        (&["ins:end:One", "C", "End"], "x", false, "pOne pin pEnd"),
        // Not when it's the only paragraph a cell has.
        (&["One", "T", "End"], "ins:/T", false, "pOne [p [p]] pEnd"),
    ] {
        let mut v = made_of(blocks, cell);
        assert!(v.resolve_revisions(accept) > 0, "{blocks:?}");
        assert_eq!((shape(&v).as_str(), sections(&v).len()), (left, 1), "{blocks:?}");
        v.undo();
        v.redo();
        assert_eq!(shape(&v), left);
        check(&mut v);
    }
}

#[test]
fn a_break_before_a_table_is_deleted_once() {
    // Twice at the same place is still one change, and another's stays theirs.
    let mut v = made_of(&["end:One", "T", "End"], "x");
    caret(&mut v, 0, 3);
    v.delete_forward(false);
    v.delete_forward(false);
    assert_eq!((v.revisions().len(), sections(&v).len()), (1, 2));
    let mut v = made_of(&["del:end:One", "T", "End"], "x");
    caret(&mut v, 1, 0);
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 0, 0]), 0)));
    change(&mut v, json!({ "change": "removeBreak" }));
    assert_eq!((v.revisions().len(), v.revisions()[0].author.clone()), (1, "Bo".to_string()));
    // One's own goes, and the caret in it goes to text that's there.
    for blocks in [&["One", "ins:end:", "T", "End"][..], &["ins:end:", "T"]] {
        let mut v = made_of(blocks, "x");
        caret(&mut v, blocks.len() as u32 - if blocks.len() > 2 { 3 } else { 2 }, 0);
        v.delete_forward(false);
        assert_eq!(sections(&v).len(), 1, "{blocks:?}");
        assert!(pos::para(v.blocks(StoryId::Body), &v.sel.focus.path).is_some(), "{blocks:?} {:?}", v.sel);
        if blocks.len() > 2 {
            assert_eq!(v.sel.focus.path.0, [1, 0, 0, 0], "in the table that follows");
        }
        assert!(v.blocks(StoryId::Body).iter().any(|b| matches!(b, Block::Paragraph(_))), "{blocks:?}");
        v.insert_text("typed");
        check(&mut v);
    }
}

#[test]
fn a_sections_settings_and_its_last_paragraphs_look_are_two_things() {
    let mut v = open(&["One", "Two"]);
    caret(&mut v, 1, 0);
    change(&mut v, json!({ "change": "break", "start": "nextPage" }));
    let b = v.save().unwrap();
    let room = || -> TestRoom<WordView> { TestRoom::from_views((0..2).map(|_| laid(WordView::open(&b).unwrap())).collect()) };
    let columns = json!({ "change": "columns", "to": "section", "count": 2 });
    let look = |v: &mut WordView| {
        caret(v, 0, 0);
        v.set_para_format(&serde_json::from_value(json!({ "keepNext": true })).unwrap());
    };
    let kept = |v: &WordView| match &v.blocks(StoryId::Body)[0] {
        Block::Paragraph(p) => p.origin.get().unwrap().path(ns::W, &["pPr", "keepNext"]).is_some(),
        _ => false,
    };
    // At once, both count.
    let mut r = room();
    caret(&mut r.views[1], 0, 0);
    change(&mut r.views[1], columns.clone());
    look(&mut r.views[0]);
    r.sync();
    for v in &r.views {
        assert!(kept(v) && sections(v)[0].contains("2 columns"), "{:?}", sections(v));
    }
    // An agent's goes back without the other.
    let mut r = room();
    r.views[0].collab_watch("c1");
    caret(&mut r.views[1], 0, 0);
    change(&mut r.views[1], columns);
    r.sync();
    look(&mut r.views[0]);
    r.sync();
    r.views[0].collab_undo("c1", 0, false);
    r.sync();
    for v in &r.views {
        assert!(kept(v) && sections(v)[0] == "One", "{:?}", sections(v));
    }
}
