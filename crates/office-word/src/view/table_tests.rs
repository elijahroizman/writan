//! Table styles: making, changing and deleting them, and how tables in them look.

use office_core::opc::Package;
use office_core::xml::Element;
use office_engine::collab::{self, TestNet, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::testing::each_case;
use serde_json::{json, Value};

use super::*;
use crate::StyleKind;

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

fn made(v: &mut WordView, draft: Value) -> Result<String, &'static str> {
    v.save_table_style(&serde_json::from_value(draft).unwrap())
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
fn a_style_someone_makes_is_changed_and_deleted() {
    let mut v = open();
    at(&mut v);
    let edge = |side: &str| json!({ "side": side, "line": "single", "size": 12, "color": "C00000" });
    let id = made(
        &mut v,
        json!({ "name": "Menu", "parts": {
            "wholeTable": { "borders": [edge("insideH")], "font": "Georgia", "size": 24 },
            "firstRow": { "fill": "1F3864", "color": "FFFFFF", "bold": true, "align": "center", "borders": [{ "side": "insideV", "line": "none" }] }
        } }),
    )
    .unwrap();
    assert_eq!(v.state().table.unwrap().style.as_ref(), Some(&id));
    assert_eq!(made(&mut v, json!({ "name": "menu" })), Err("name"));
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    at(&mut v);
    let info = v.table_style_info(&serde_json::from_value(json!({ "id": id })).unwrap()).unwrap();
    let head = &info.parts["firstRow"];
    assert_eq!((head.fill.as_deref(), head.bold, head.align.as_deref()), (Some("1F3864"), Some(true), Some("center")));
    assert_eq!((info.parts["wholeTable"].font.as_deref(), info.parts["wholeTable"].size), (Some("Georgia"), Some(24)));
    let seen = looks(&mut v);
    assert_eq!((seen[0][1].0.as_deref(), seen[0][1].2.as_deref()), (Some("#1f3864"), None));
    assert_eq!(seen[2][0].1.as_deref(), Some("solid #c00000"));

    // Changed, every table in it follows, and what isn't said stays.
    made(&mut v, json!({ "id": id, "name": "Prices", "parts": { "firstRow": { "fill": "" }, "band1Horz": { "fill": "F2F2F2" } } }))
        .unwrap();
    let seen = looks(&mut v);
    assert_eq!((seen[0][1].0.as_deref(), seen[1][1].0.as_deref()), (None, Some("#f2f2f2")));
    let xml = part(&mut v, "word/styles.xml");
    assert!(xml.contains(r#"<w:name w:val="Prices"/>"#) && xml.contains(r#"w:ascii="Georgia""#), "{xml}");

    made(&mut v, json!({ "id": id, "delete": true })).unwrap();
    assert_eq!(v.state().table.unwrap().style.as_deref(), Some("TableGrid"));
    assert!(!word(&v.doc).unwrap().styles.has(&id));
    v.undo();
    assert_eq!(v.state().table.unwrap().style, Some(id));
    assert!(word(&v.doc).unwrap().styles.styles.iter().any(|s| s.kind == StyleKind::Table && s.name == "Prices"));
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

    // Two parts of one style changed at once both count, and so does a style deleted while a table goes in it.
    let mut room: TestRoom<WordView> = TestRoom::from_views((0..2).map(|_| WordView::open(&b).unwrap()).collect());
    room.views.iter_mut().for_each(at);
    let id = made(&mut room.views[0], json!({ "name": "Menu" })).unwrap();
    room.sync();
    made(&mut room.views[0], json!({ "id": id, "parts": { "firstRow": { "fill": "1F3864" } } })).unwrap();
    made(&mut room.views[1], json!({ "id": id, "parts": { "band1Horz": { "fill": "F2F2F2" }, "firstRow": { "bold": true } } })).unwrap();
    room.sync();
    for v in &mut room.views {
        let info = v.table_style_info(&serde_json::from_value(json!({ "id": id })).unwrap()).unwrap();
        assert_eq!((info.parts["firstRow"].fill.as_deref(), info.parts["firstRow"].bold), (Some("1F3864"), Some(true)));
        assert_eq!(info.parts["band1Horz"].fill.as_deref(), Some("F2F2F2"));
        let xml = part(v, "word/styles.xml");
        let root = office_core::xml::parse_element(&xml).unwrap();
        for p in root.children_named(ns::W, "style").flat_map(|s| s.children_named(ns::W, "tblStylePr")) {
            assert!(p.children_in_order(crate::styles::PART), "{}", Element::to_xml_string(p));
        }
    }
    room.views[0].undo();
    room.sync();
    assert_eq!(looks(&mut room.views[1])[0][0].0, None);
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
            let custom: Vec<String> = v.table_styles().into_iter().filter(|s| s.custom).map(|s| s.id).collect();
            let id = custom.get(next(3) as usize).cloned();
            let part = ["wholeTable", "firstRow", "band1Horz", "firstCol"][next(4) as usize];
            let look = [
                json!({ "fill": "F2F2F2" }),
                json!({ "fill": "" }),
                json!({ "bold": true }),
                json!({ "borders": [{ "side": "top", "line": "double", "size": 8, "color": "C00000" }] }),
            ];
            let (look, name) = (&look[next(4) as usize], ["Menu", "Prices", "Plan"][next(3) as usize]);
            match (next(10), id) {
                (0, _) => _ = v.set_table_style(["GridTable4-Accent1", "PlainTable2", "TableGrid"][next(3) as usize]),
                (1, _) => _ = v.set_table_flag(["firstRow", "bandedRows", "lastColumn"][next(3) as usize], next(2) == 0),
                (2, _) => _ = made(v, json!({ "name": name, "parts": { part: look } })),
                (3 | 4, Some(id)) => _ = made(v, json!({ "id": id, "parts": { part: look } })),
                (5, Some(id)) => _ = made(v, json!({ "id": id, "delete": true })),
                (6, Some(id)) => _ = v.set_table_style(&id),
                (7, _) => _ = v.undo(),
                (8, _) => _ = v.redo(),
                (9, _) => v.insert_text("x"),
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
    let mut v = open();
    at(&mut v);
    let line = |side: &str, size: u32, color: &str| json!({ "side": side, "line": "single", "size": size, "color": color });
    let parts = json!({
        "wholeTable": { "fill": "FFF2CC", "borders": [line("insideH", 24, "000000"), line("insideV", 4, "000000")] },
        "firstRow": { "fill": "", "borders": [line("bottom", 4, "C00000")] },
    });
    let id = made(&mut v, json!({ "name": "Menu", "parts": parts })).unwrap();
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    let seen = looks(&mut v);
    // No shading is a header's own, and so is its line, though the table's is wider.
    assert_eq!((seen[0][1].0.as_deref(), seen[1][1].0.as_deref()), (None, Some("#fff2cc")));
    assert_eq!((seen[1][1].1.as_deref(), seen[2][1].1.as_deref()), (Some("solid #c00000"), Some("solid #000000")));
    // Some files say the whole table's look as a part too, and a change is to that as well.
    let mut v = with(
        &mut v,
        "word/styles.xml",
        r#"<w:tblStylePr w:type="firstRow">"#,
        r#"<w:tblStylePr w:type="wholeTable"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="DDEBF7"/></w:tcPr></w:tblStylePr><w:tblStylePr w:type="firstRow">"#,
    );
    assert_eq!(looks(&mut v)[1][1].0.as_deref(), Some("#ddebf7"));
    made(&mut v, json!({ "id": id, "parts": { "wholeTable": { "fill": "E2EFDA" } } })).unwrap();
    assert_eq!(looks(&mut v)[1][1].0.as_deref(), Some("#e2efda"));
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
