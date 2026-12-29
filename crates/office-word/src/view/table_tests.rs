//! Table styles: making, changing and deleting them, and how tables in them look.

use office_core::opc::Package;
use office_core::xml::Element;
use office_engine::collab::{self, TestNet, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::testing::each_case;

use super::*;

/// A document with a table of 4 rows and 3 columns, the caret in its first cell.
fn open() -> WordView {
    let mut doc = office_core::model::Document::new(office_core::Kind::Word);
    doc.body = Body::Flow { blocks: vec![Block::Paragraph(Paragraph::text("Before"))] };
    let mut v = WordView::open(&Compiler::new().with_layer(Words).write(&doc, office_core::Kind::Word).unwrap()).unwrap();
    v.set_selection(Selection::caret(Pos::new(Path::top(0), 6)));
    v.insert_table(4, 3);
    WordView::open(&v.save().unwrap()).unwrap()
}

fn at(v: &mut WordView) {
    let table = v.blocks(StoryId::Body).iter().position(|b| matches!(b, Block::Table(_))).unwrap() as u32;
    v.set_selection(Selection::caret(Pos::new(Path(vec![table, 0, 0, 0]), 0)));
}

/// The document with a table style of its own called Menu, which its table is in.
fn with_menu(style: &str) -> WordView {
    let style = format!(
        r#"<w:style w:type="table" w:customStyle="1" w:styleId="Menu"><w:name w:val="Menu"/><w:basedOn w:val="TableGrid"/><w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr>{style}</w:style></w:styles>"#
    );
    let mut v = with(&mut open(), "word/styles.xml", "</w:styles>", &style);
    assert!(v.set_table_style("Menu"));
    v
}

fn shade(fill: &str) -> String {
    format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#)
}

fn part(v: &mut WordView, name: &str) -> String {
    let root = Package::read(&v.save().unwrap()).unwrap().xml(name).unwrap().root.clone();
    root.to_xml_string()
}

/// A cell's fill, and the lines above and to the left of it.
type Look = (Option<String>, Option<String>, Option<String>);

/// Each cell's, by row.
fn looks(v: &mut WordView) -> Vec<Vec<Look>> {
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    let t = v.sections.iter().flat_map(|s| &s.flow.blocks).find_map(|b| if let BlockBox::Table(t) = b { Some(t) } else { None });
    let line = |l: &Option<flow::BorderLine>| l.as_ref().map(|l| format!("{} {}", l.style, l.color));
    let mut out = vec![Vec::new(); 4];
    for c in &t.expect("a table").cells {
        out[c.row as usize].push((c.look.fill.clone(), line(&c.look.borders[0]), line(&c.look.borders[3])));
    }
    out
}

#[test]
fn words_own_styles_go_in_the_document_when_theyre_used() {
    let mut v = open();
    at(&mut v);
    assert_eq!(v.state().table.unwrap().style.as_deref(), Some("TableGrid"));
    let all = v.table_styles();
    assert_eq!((all.len(), all[0].id.as_str(), all[0].used), (105, "TableGrid", true));
    assert!(all.iter().any(|s| s.id == "GridTable4-Accent1" && s.name == "Grid Table 4 Accent 1" && !s.used));
    assert!(v.set_table_style("GridTable4-Accent1"));
    let xml = part(&mut v, "word/styles.xml");
    let el = office_core::xml::parse_element(&xml).unwrap();
    let style = el.children_named(ns::W, "style").find(|s| s.attr_ns(ns::W, "styleId") == Some("GridTable4-Accent1")).unwrap();
    assert!(style.children_in_order(crate::styles::STYLE));
    let first = style.children_named(ns::W, "tblStylePr").find(|p| p.attr_ns(ns::W, "type") == Some("firstRow")).unwrap();
    let shd = first.path(ns::W, &["tcPr", "shd"]).unwrap();
    // As Word writes it, in the document's colors.
    assert_eq!((shd.attr_ns(ns::W, "fill"), shd.attr_ns(ns::W, "themeFill")), (Some("4472C4"), Some("accent1")));
    let band = style.children_named(ns::W, "tblStylePr").find(|p| p.attr_ns(ns::W, "type") == Some("band1Horz")).unwrap();
    assert_eq!(band.path(ns::W, &["tcPr", "shd"]).unwrap().attr_ns(ns::W, "fill"), Some("DAE3F3"));
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    let seen = looks(&mut v);
    let fills: Vec<_> = seen.iter().map(|r| r[1].0.as_deref()).collect();
    assert_eq!(fills, [Some("#4472c4"), Some("#dae3f3"), None, Some("#dae3f3")]);
    // Between the header's cells there's no line, and the table's own is between the others.
    assert_eq!((seen[0][1].2.clone(), seen[1][1].2.is_some()), (None, true));

    at(&mut v);
    assert!(v.set_table_flag("firstRow", false) && v.set_table_flag("bandedRows", false));
    let seen = looks(&mut v);
    assert!(seen.iter().flatten().all(|c| c.0.is_none()));
    assert!(part(&mut v, "word/document.xml").contains(
        r#"<w:tblLook w:val="0680" w:firstRow="0" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="1" w:noVBand="1"/>"#
    ));
    v.undo();
    v.undo();
    assert_eq!(looks(&mut v)[0][1].0.as_deref(), Some("#4472c4"));
    // A total isn't banded, and lines go over the shading of the row below them.
    assert!(v.set_table_flag("lastRow", true) && v.set_table_style("ListTable1Light"));
    assert_eq!(looks(&mut v).iter().map(|r| r[1].0.is_some()).collect::<Vec<_>>(), [false, true, false, false]);
    let mut host = FixedMeasurer::default();
    let items = v.paint(&mut host, 0).items;
    let last_fill = items.iter().rposition(|i| matches!(i, Item::Rect { .. })).unwrap();
    assert!(items.iter().position(|i| matches!(i, Item::Line { .. })).unwrap() > last_fill);
}

#[test]
fn a_files_own_style_shows_and_can_be_picked() {
    let head = format!(
        r#"<w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:sz w:val="24"/></w:rPr><w:tblStylePr w:type="firstRow"><w:pPr><w:jc w:val="center"/></w:pPr><w:rPr><w:b/></w:rPr><w:tcPr>{}</w:tcPr></w:tblStylePr>"#,
        shade("1F3864")
    );
    let mut v = with_menu(&head);
    assert_eq!(looks(&mut v)[0][1].0.as_deref(), Some("#1f3864"));
    let all = v.table_styles();
    let info = all.iter().find(|s| s.id == "Menu").unwrap();
    let head = &info.parts["firstRow"];
    assert_eq!((head.fill.as_deref(), head.bold, head.align.as_deref()), (Some("1F3864"), Some(true), Some("center")));
    assert_eq!((info.parts["wholeTable"].font.as_deref(), info.parts["wholeTable"].size), (Some("Georgia"), Some(24)));
    assert!(v.set_table_style("GridTable4") && v.set_table_style("Menu"));
    assert_eq!(looks(&mut v)[0][1].0.as_deref(), Some("#1f3864"));
}

#[test]
fn a_tables_new_style_is_tracked_shared_and_recovered() {
    let b = open().save().unwrap();
    let mut v = WordView::open(&b).unwrap();
    v.set_author("Ada");
    v.set_tracking(true);
    at(&mut v);
    v.table_op(TableOp::Fill(Some("FFF2CC".into())));
    assert!(v.set_table_style("ListTable3-Accent2"));
    let xml = part(&mut v, "word/document.xml");
    assert!(xml.contains("<w:tblPrChange ") && xml.contains("<w:tcPrChange "), "{xml}");
    v.resolve_revisions(false);
    at(&mut v);
    assert_eq!(v.state().table.unwrap().style.as_deref(), Some("TableGrid"));
    assert_eq!(looks(&mut v)[0][0].0.as_deref(), Some("#fff2cc"));

    let mut v = WordView::open(&b).unwrap();
    v.recovery_start();
    at(&mut v);
    assert!(v.set_table_style("PlainTable1"));
    let collab::JournalTake::Delta(op) = v.recovery_take() else { panic!() };
    let mut again = WordView::open(&b).unwrap();
    assert!(again.recovery_apply(&op));
    assert_eq!(looks(&mut again), looks(&mut v));

    // One person's style reaches the others, valid, and goes again when it's undone.
    let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| WordView::open(&b).unwrap()).collect());
    room.views.iter_mut().for_each(at);
    let before = looks(&mut room.views[1]);
    assert!(room.views[0].set_table_style("GridTable4-Accent1"));
    room.sync();
    let shown = looks(&mut room.views[0]);
    assert!(shown != before && looks(&mut room.views[1]) == shown);
    let root = office_core::xml::parse_element(&part(&mut room.views[1], "word/styles.xml")).unwrap();
    for p in root.children_named(ns::W, "style").flat_map(|s| s.children_named(ns::W, "tblStylePr")) {
        assert!(p.children_in_order(crate::styles::PART), "{}", Element::to_xml_string(p));
    }
    room.views[0].undo();
    room.sync();
    assert_eq!(looks(&mut room.views[1]), before);
}

#[test]
fn random_changes_to_table_styles_converge() {
    let b = open().save().unwrap();
    each_case(TestNet::rounds(60), |round| {
        let mut next = layout_tests::random(u64::from(round) + 1);
        let mut room: TestRoom<WordView> = TestRoom::from_views((0..3).map(|_| WordView::open(&b).unwrap()).collect());
        for _ in 0..30 {
            let v = &mut room.views[next(3) as usize];
            if v.blocks(StoryId::Body).iter().any(|b| matches!(b, Block::Table(_))) {
                at(v);
            }
            match next(10) {
                0..=2 => _ = v.set_table_style(["GridTable4-Accent1", "PlainTable2", "TableGrid"][next(3) as usize]),
                3 | 4 => _ = v.set_table_flag(["firstRow", "bandedRows", "lastColumn"][next(3) as usize], next(2) == 0),
                7 => _ = v.undo(),
                8 => _ = v.redo(),
                9 => v.insert_text("x"),
                _ => room.sync(),
            }
        }
        room.sync();
        room.sync();
        let of = |v: &mut WordView| {
            let styles = office_core::xml::parse_element(&part(v, "word/styles.xml")).unwrap();
            let mut all: Vec<String> = styles.elements().map(Element::to_xml_string).collect();
            all.sort();
            (part(v, "word/document.xml"), all)
        };
        let first = of(&mut room.views[0]);
        for v in &mut room.views[1..] {
            let other = of(v);
            assert!(other.0 == first.0, "round {round}: the text differs");
            let differ: Vec<_> = other.1.iter().filter(|s| !first.1.contains(s)).map(|s| &s[..s.len().min(260)]).collect();
            assert!(differ.is_empty() && other.1.len() == first.1.len(), "round {round}: {differ:?}");
        }
        // No table is left in a style that's gone.
        let v = &room.views[0];
        let used = v.blocks(StoryId::Body).iter().find_map(|b| if let Block::Table(t) = b { t.style.clone() } else { None });
        assert!(used.is_none_or(|id| word(&v.doc).unwrap().styles.has(&id)), "round {round}");
    });
}

/// The document `v` saves, with `from` in one of its parts made `to`.
fn with(v: &mut WordView, name: &str, from: &str, to: &str) -> WordView {
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    assert!(xml.contains(from), "{xml}");
    pkg.replace(name, xml.replacen(from, to, 1).into_bytes()).unwrap();
    let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
    at(&mut v);
    v
}

#[test]
fn a_new_table_keeps_its_style_when_a_change_to_its_look_is_rejected() {
    let mut doc = office_core::model::Document::new(office_core::Kind::Word);
    doc.body = Body::Flow { blocks: vec![Block::Paragraph(Paragraph::text("Before"))] };
    let mut v = WordView::open(&Compiler::new().with_layer(Words).write(&doc, office_core::Kind::Word).unwrap()).unwrap();
    v.insert_table(2, 2);
    v.set_author("Ada");
    v.set_tracking(true);
    at(&mut v);
    assert!(v.set_table_flag("lastRow", true));
    v.resolve_revisions(false);
    at(&mut v);
    let table = v.state().table.unwrap();
    assert_eq!((table.style.as_deref(), table.look["lastRow"]), (Some("TableGrid"), false));
}

#[test]
fn text_in_a_table_goes_by_its_style_first() {
    let mut v = open();
    at(&mut v);
    v.insert_text("Dish");
    assert!(v.set_table_style("GridTable4"));
    v.set_selection(Selection { anchor: Pos::new(v.sel.focus.path.clone(), 0), focus: Pos::new(v.sel.focus.path.clone(), 4) });
    // The header is bold without being made so, and can be made not to be.
    assert!(v.state().bold);
    v.toggle(Toggle::Bold);
    assert!(!v.state().bold);
    v.toggle(Toggle::Bold);
    assert!(v.state().bold);
}

#[test]
fn a_part_says_what_it_has_over_the_whole_table() {
    let line = |side: &str, size: u32, color: &str| format!(r#"<w:{side} w:val="single" w:sz="{size}" w:space="0" w:color="{color}"/>"#);
    let whole = format!(
        r#"<w:tblPr><w:tblBorders>{}{}</w:tblBorders></w:tblPr><w:tcPr>{}</w:tcPr>"#,
        line("insideH", 24, "000000"),
        line("insideV", 4, "000000"),
        shade("FFF2CC")
    );
    let first = format!(
        r#"<w:tblStylePr w:type="firstRow"><w:tcPr><w:tcBorders>{}</w:tcBorders>{}</w:tcPr></w:tblStylePr>"#,
        line("bottom", 4, "C00000"),
        shade("auto")
    );
    let menu = |whole: &str, more: &str| {
        let mut v = with_menu("");
        let from = r#"<w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr></w:style>"#;
        with(&mut v, "word/styles.xml", from, &format!("{whole}{more}{first}</w:style>"))
    };
    let seen = looks(&mut menu(&whole, ""));
    // No shading is a header's own, and so is its line, though the table's is wider.
    assert_eq!((seen[0][1].0.as_deref(), seen[1][1].0.as_deref()), (None, Some("#fff2cc")));
    assert_eq!((seen[1][1].1.as_deref(), seen[2][1].1.as_deref()), (Some("solid #c00000"), Some("solid #000000")));
    // Some files say the whole table's look as a part too.
    let part = format!(r#"<w:tblStylePr w:type="wholeTable"><w:tcPr>{}</w:tcPr></w:tblStylePr>"#, shade("DDEBF7"));
    assert_eq!(looks(&mut menu(&whole, &part))[1][1].0.as_deref(), Some("#ddebf7"));
}

#[test]
fn a_merged_cell_has_the_line_of_each_cell_it_meets() {
    let mut v = open();
    // The header is one cell, and the cells under it have lines of their own.
    let cell = |span: u32, tc: &str| {
        format!(
            r#"<w:tc><w:tcPr>{}{tc}</w:tcPr><w:p/></w:tc>"#,
            if span > 1 { format!(r#"<w:gridSpan w:val="{span}"/>"#) } else { String::new() }
        )
    };
    let top =
        |line: &str, color: &str| format!(r#"<w:tcBorders><w:top w:val="{line}" w:sz="8" w:space="0" w:color="{color}"/></w:tcBorders>"#);
    let doc = part(&mut v, "word/document.xml");
    let rows = format!(
        "<w:tr>{}</w:tr><w:tr>{}{}{}</w:tr></w:tbl>",
        cell(3, ""),
        cell(1, &top("dashed", "C00000")),
        cell(1, &top("nil", "auto")),
        cell(1, &top("single", "2F5496"))
    );
    let old = &doc[doc.find("<w:tr").unwrap()..doc.find("</w:tbl>").unwrap() + 8];
    for rtl in ["", "<w:bidiVisual/>"] {
        let mut v = with(&mut v, "word/document.xml", old, &rows);
        let mut v = with(&mut v, "word/document.xml", "<w:tblW ", &format!("{rtl}<w:tblW "));
        let mut host = FixedMeasurer::default();
        let mut lines: Vec<(f64, f64, String, String)> = v
            .paint(&mut host, 0)
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Line { x1, y1, x2, y2, color, dash, .. } if y1 == y2 => Some((*y1, x1.min(*x2), dash.to_string(), color.clone())),
                _ => None,
            })
            .collect();
        lines.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        // Between the two rows each stretch has one line: the cell's own, or where it has none the table's.
        let between: Vec<_> = lines[3..6].iter().map(|l| (l.2.as_str(), l.3.as_str())).collect();
        let mut want = [("dashed", "#c00000"), ("solid", "#000000"), ("solid", "#2f5496")];
        if !rtl.is_empty() {
            want.reverse();
        }
        assert_eq!((between.as_slice(), lines.len()), (want.as_slice(), 9), "{lines:?}");
    }
}
