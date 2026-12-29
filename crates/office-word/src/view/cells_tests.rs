//! Merging and splitting cells, columns' widths and header rows, and tracked changes to a table's cells.

use office_core::formats::docx::CELL_MARKS;
use office_core::model::{Cell, Table};
use office_core::opc::Package;
use office_core::xml::Element;
use office_engine::collab::{TestNet, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::testing::each_case;
use serde_json::{json, Value};

use super::*;
use crate::{Revision, RevisionKind};

/// A document with a table of `rows` by `cols`, whose cells say where they are.
fn open(rows: usize, cols: usize) -> WordView {
    let texts: Vec<Vec<String>> = (0..rows).map(|r| (0..cols).map(|c| format!("{r}{c}")).collect()).collect();
    let mut doc = office_core::model::Document::new(office_core::Kind::Word);
    let table = Table::from_text(&texts, office_core::units::Emu::from_twips(1500 * cols as i64));
    doc.body = Body::Flow {
        blocks: vec![Block::Paragraph(Paragraph::text("Before")), Block::Table(table), Block::Paragraph(Paragraph::text("After"))],
    };
    WordView::open(&Compiler::new().with_layer(Words).write(&doc, office_core::Kind::Word).unwrap()).unwrap()
}

fn reopen(v: &mut WordView) -> WordView {
    WordView::open(&v.save().unwrap()).unwrap()
}

fn table(v: &WordView) -> &Table {
    v.blocks(StoryId::Body).iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).expect("a table")
}

fn select(v: &mut WordView, from: (u32, u32), to: (u32, u32)) {
    let at = |(r, c): (u32, u32)| Pos::new(Path(vec![1, r, c, 0]), 0);
    let sel = pos::whole_cells(v.blocks(StoryId::Body), Selection { anchor: at(from), focus: at(to) });
    v.set_selection(sel);
}

fn change(v: &mut WordView, draft: Value) -> bool {
    v.change_cells(&mut FixedMeasurer::default(), &serde_json::from_value(draft).unwrap())
}

fn merge(v: &mut WordView, from: (u32, u32), to: (u32, u32)) -> bool {
    select(v, from, to);
    change(v, json!({ "merge": true }))
}

/// A table as it reads: `text RxC` for each cell that shows, `·` for what others cover.
fn grid(v: &WordView) -> Vec<String> {
    let t = table(v);
    let cell = |c: &Cell| match (c.covered, c.row_span, c.col_span) {
        (true, ..) => "·".to_string(),
        (_, 1, 1) => c.plain_text().replace('\n', "/"),
        (_, r, w) => format!("{} {r}x{w}", c.plain_text().replace('\n', "/")),
    };
    t.rows.iter().map(|r| r.cells.iter().map(cell).collect::<Vec<_>>().join("|")).collect()
}

fn widths(v: &WordView) -> Vec<i64> {
    table(v).columns.iter().map(|c| c.twips()).collect()
}

fn document(v: &mut WordView) -> Element {
    Package::read(&v.save().unwrap()).unwrap().xml("word/document.xml").unwrap().root.clone()
}

fn listed(v: &WordView) -> Vec<(RevisionKind, String)> {
    v.revisions().into_iter().map(|Revision { kind, text, .. }| (kind, text)).collect()
}

fn track(v: &mut WordView) {
    v.set_tracking(true);
    v.set_author("Ada");
    v.set_now("2026-12-01T10:00:00Z");
}

/// That two documents say the same. (Paragraphs that are never shown get their ids when they're read.)
pub(super) fn same(a: &Element, b: &Element, what: &str) {
    let bare = |root: &Element| {
        let xml = root.to_xml_string();
        [" w14:paraId=", " xmlns:"].iter().fold(xml, |xml, name| {
            let mut parts = xml.split(name);
            let first = parts.next().unwrap().to_string();
            parts.fold(first, |out, s| out + s.trim_start_matches(|c| c != '"').trim_start_matches('"').split_once('"').map_or("", |s| s.1))
        })
    };
    let (a, b) = (bare(a), bare(b));
    let at = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count().saturating_sub(200);
    assert!(a == b, "{what}:\n{:.500}\n{:.500}", &a[at..], &b[at..]);
}

/// What Word needs of a table: rows whose cells fill the grid, properties in order, and a paragraph in every cell.
fn check(v: &mut WordView) {
    let root = document(v);
    let tbl = root.descendant(ns::W, "tbl").unwrap();
    let columns = tbl.child(ns::W, "tblGrid").unwrap().children_named(ns::W, "gridCol").count();
    for tr in tbl.children_named(ns::W, "tr") {
        let mut across = 0;
        for tc in tr.children_named(ns::W, "tc") {
            let pr = tc.child(ns::W, "tcPr").unwrap();
            assert!(pr.children_in_order(crate::styles::CELL), "{}", pr.to_xml_string());
            across += pr.child(ns::W, "gridSpan").and_then(office_core::formats::docx::val).map_or(1, |v| v.parse::<usize>().unwrap());
            assert!(tc.elements().last().unwrap().is(ns::W, "p"));
            assert!(pr.child(ns::W, "tcW").is_some(), "{}", tbl.to_xml_string());
        }
        assert_eq!(across, columns, "{}", tbl.to_xml_string());
    }
    let (now, then) = (grid(v), widths(v));
    let mut again = reopen(v);
    assert_eq!((grid(&again), widths(&again)), (now, then), "{}", tbl.to_xml_string());
    same(&root, &document(&mut again), "saving twice");
}

#[test]
fn merged_cells_are_one_with_all_the_text() {
    let mut v = open(3, 3);
    assert!(merge(&mut v, (0, 0), (0, 1)));
    assert_eq!(grid(&v), ["00/01 1x2|·|02", "10|11|12", "20|21|22"]);
    check(&mut v);
    // One that's partly selected is merged whole, and the rows go down as Word has them.
    assert!(merge(&mut v, (1, 0), (0, 0)));
    assert_eq!(grid(&v), ["00/01/10/11 2x2|·|02", "·|·|12", "20|21|22"]);
    check(&mut v);
    let xml = document(&mut v).to_xml_string();
    assert!(xml.contains(r#"<w:tcW w:w="3000" w:type="dxa"/><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:gridSpan w:val="2"/><w:vMerge/>"#), "{xml}");
    v.undo();
    assert_eq!(grid(&v), ["00/01 1x2|·|02", "10|11|12", "20|21|22"]);
    v.redo();
    assert_eq!(grid(&v)[0], "00/01/10/11 2x2|·|02");
    // A caret is in one cell, which is no selection to merge.
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 0, 0]), 0)));
    assert!(!change(&mut v, json!({ "merge": true })));
}

#[test]
fn merging_every_cell_leaves_one_row_and_column() {
    let mut v = open(2, 3);
    assert!(merge(&mut v, (0, 0), (1, 2)));
    assert_eq!((grid(&v), widths(&v)), (vec!["00/01/02/10/11/12".to_string()], vec![4500]));
    check(&mut v);
    // Empty cells add no empty lines.
    let mut v = open(2, 2);
    select(&mut v, (0, 0), (0, 1));
    v.delete_forward(false);
    assert_eq!(grid(&v), ["|", "10|11"]);
    merge(&mut v, (0, 0), (1, 0));
    assert_eq!(grid(&v), ["10 2x1|", "·|11"]);
}

#[test]
fn a_cell_is_split_along_the_lines_there_are() {
    let mut v = open(3, 3);
    merge(&mut v, (0, 0), (1, 1));
    assert!(change(&mut v, json!({ "split": [2, 2] })));
    assert!(!v.state().unsigned, "nothing is tracked");
    assert_eq!(grid(&v), ["00/01/10/11||02", "||12", "20|21|22"]);
    assert_eq!(widths(&v), [1500, 1500, 1500]);
    check(&mut v);
    // One with no lines through it gets new ones, which the other cells are across.
    select(&mut v, (1, 2), (1, 2));
    assert!(change(&mut v, json!({ "split": [2, 3] })));
    assert_eq!(widths(&v), [1500, 1500, 500, 500, 500]);
    assert_eq!(grid(&v), ["00/01/10/11||02 1x3|·|·", " 2x1| 2x1|12||", "·|·|||", "20|21|22 1x3|·|·"]);
    check(&mut v);
    v.undo();
    assert_eq!(grid(&v), ["00/01/10/11||02", "||12", "20|21|22"]);
    assert!(!change(&mut v, json!({ "split": [1, 1] })));
}

#[test]
fn columns_take_widths() {
    let mut v = open(2, 3);
    merge(&mut v, (0, 0), (0, 1));
    assert!(change(&mut v, json!({ "widths": [1000, 2000, 1500] })));
    assert_eq!(widths(&v), [1000, 2000, 1500]);
    let xml = document(&mut v).to_xml_string();
    let written: Vec<&str> = xml.split("<w:tcW w:w=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(written, ["3000", "1500", "1000", "2000", "1500"]);
    check(&mut v);
    select(&mut v, (1, 0), (1, 1));
    assert_eq!((v.state().table.unwrap().column_width, v.state().table.unwrap().cells), (None, true));
    change(&mut v, json!({ "width": 1800 }));
    assert_eq!((widths(&v), v.state().table.unwrap().column_width), (vec![1800, 1800, 1500], Some(1800)));
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 1, 2, 0]), 0)));
    assert_eq!(v.state().table.unwrap().column_width, Some(1500));
    change(&mut v, json!({ "even": true }));
    assert_eq!(widths(&v), [1700, 1700, 1700]);
    v.layout(&mut FixedMeasurer::default());
    change(&mut v, json!({ "fit": true }));
    assert_eq!(widths(&v).iter().sum::<i64>(), v.page_setup().text_width().twips());
    v.undo();
    assert_eq!(widths(&v), [1700, 1700, 1700]);
    // As wide as their text, and no wider than the page.
    select(&mut v, (0, 0), (1, 2));
    change(&mut v, json!({ "contents": true }));
    assert!(widths(&v).iter().all(|w| (400..900).contains(w)), "{:?}", widths(&v));
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 1, 2, 0]), 0)));
    v.insert_text(&"long words that go on ".repeat(30));
    change(&mut v, json!({ "contents": true }));
    assert_eq!(widths(&v).iter().sum::<i64>(), v.page_setup().text_width().twips());
    v.undo();
    // The line between two columns is found by the point it's at, and dragging it makes one wider.
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    let rect = v.sections[0].flow.cell_rect(&Path(vec![1]), 1, 1).unwrap();
    let (page, x, y) = to_page(&v.pages, &v.sections, &Path(vec![1]), 0, rect.0, rect.1 + 5.0);
    let edge = v.table_edge_at(page, x + 2.0, y, 4.0).unwrap();
    assert_eq!((edge.edge, edge.table.as_slice(), edge.widths.len()), (1, &[1][..], 3));
    assert!((edge.x - x).abs() < 0.1 && v.table_edge_at(page, x + 20.0, y, 4.0).is_none());
    // There's none in a cell that's across both.
    assert!(v.table_edge_at(page, x, y - rect.3, 4.0).is_none());
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 1, 2, 0]), 0)));
    // Nothing gets too narrow to put the caret in.
    let before = widths(&v);
    change(&mut v, json!({ "width": 5 }));
    assert_eq!(widths(&v), [before[0], before[1], 360], "only the caret's column");
    // A file can leave the columns' widths out.
    let Body::Flow { blocks } = &mut v.doc.body else { panic!() };
    let Block::Table(t) = &mut blocks[1] else { panic!() };
    t.columns.clear();
    change(&mut v, json!({ "width": 2000 }));
    assert_eq!(widths(&v)[2], 2000);
}

#[test]
fn a_tracked_split_is_one_change_and_a_narrow_cell_splits_too() {
    let mut v = open(2, 2);
    track(&mut v);
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 0, 0]), 0)));
    assert!(change(&mut v, json!({ "split": [2, 2] })));
    let mut v = reopen(&mut v);
    assert_eq!(listed(&v), [(RevisionKind::Cells, "Split".to_string())]);
    assert!(v.resolve_revision(0, false) > 0);
    assert_eq!((grid(&v), widths(&v), listed(&v).len()), (grid(&open(2, 2)), vec![1500, 1500], 0));
    let mut v = open(1, 2);
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 0, 0]), 0)));
    change(&mut v, json!({ "widths": [360, 3000] }));
    assert!(change(&mut v, json!({ "split": [1, 6] })));
    assert_eq!(widths(&v), [60, 60, 60, 60, 60, 60, 3000]);
    check(&mut v);
}

#[test]
fn deleting_a_merged_cells_column_keeps_the_text_of_the_others() {
    let mut v = open(2, 3);
    track(&mut v);
    merge(&mut v, (0, 0), (0, 1));
    v.set_now("2026-12-01T10:05:00Z");
    v.table_op(TableOp::DeleteColumn);
    let mut v = reopen(&mut v);
    v.resolve_revisions(true);
    assert_eq!(grid(&v), ["01|02", "11|12"]);
}

#[test]
fn a_column_deleted_beside_a_wider_one_isnt_merged_into_it() {
    let mut v = open(2, 3);
    track(&mut v);
    select(&mut v, (0, 0), (0, 0));
    assert!(change(&mut v, json!({ "widths": [2250, 750, 1500] })));
    v.set_now("2026-12-01T10:05:00Z");
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 1, 0]), 0)));
    v.table_op(TableOp::DeleteColumn);
    let v = reopen(&mut v);
    assert_eq!(grid(&v), grid(&open(2, 3)));
    assert!(listed(&v).contains(&(RevisionKind::Column, "Deleted".to_string())));
    // A merge into the wider one is still a merge.
    let mut v = open(2, 3);
    track(&mut v);
    select(&mut v, (0, 0), (0, 0));
    assert!(change(&mut v, json!({ "widths": [2250, 750, 1500] })));
    v.set_now("2026-12-01T10:05:00Z");
    merge(&mut v, (0, 0), (0, 1));
    v.set_now("2026-12-01T10:10:00Z");
    merge(&mut v, (0, 0), (0, 2));
    let mut v = reopen(&mut v);
    assert_eq!(grid(&v)[0], "00/01/02 1x3|·|·");
    let merged = listed(&v).iter().position(|r| r.1 == "Merged").unwrap();
    v.resolve_revision(merged, false);
    assert_eq!(grid(&v), grid(&open(2, 3)));
}

#[test]
fn header_rows_repeat() {
    let mut v = open(4, 2);
    select(&mut v, (0, 0), (1, 1));
    change(&mut v, json!({ "headerRows": true }));
    let headers = |v: &WordView| table(v).rows.iter().map(|r| r.header).collect::<Vec<_>>();
    assert_eq!(headers(&v), [true, true, false, false]);
    assert!(v.state().table.unwrap().header_rows);
    let mut v = reopen(&mut v);
    assert_eq!(headers(&v), [true, true, false, false]);
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 3, 0, 0]), 0)));
    change(&mut v, json!({ "headerRows": false }));
    assert_eq!(headers(&v), [false; 4]);
    // From another row it's the first that repeats: Word has only rows at the top as headers.
    track(&mut v);
    change(&mut v, json!({ "headerRows": true }));
    assert_eq!((headers(&v), listed(&v).len()), (vec![true, false, false, false], 1));
    let mut again = reopen(&mut v);
    again.resolve_revisions(false);
    assert_eq!(headers(&again), [false; 4]);
}

#[test]
fn cells_are_selected_and_emptied_as_a_block() {
    let mut v = open(3, 3);
    select(&mut v, (0, 1), (1, 0));
    let mut host = FixedMeasurer::default();
    let rects = v.overlay_core(&mut host).rects;
    assert_eq!(rects.len(), 4, "{rects:?}");
    // Side by side with nothing between.
    assert!((rects[0].1 + rects[0].3 - rects[1].1).abs() < 0.01 && (rects[0].2 + rects[0].4 - rects[2].2).abs() < 0.01);
    let (text, json) = v.copy();
    assert_eq!(text, "00\t01\n10\t11");
    v.toggle(Toggle::Bold);
    let bold = |v: &WordView, r: usize, c: usize| {
        let Block::Paragraph(p) = &table(v).rows[r].cells[c].blocks[0] else { panic!() };
        p.runs().all(|r| r.props.bold == Some(true))
    };
    assert_eq!([bold(&v, 0, 0), bold(&v, 0, 2), bold(&v, 1, 1), bold(&v, 2, 0)], [true, false, true, false]);
    v.insert_text("x");
    assert_eq!(grid(&v), ["x||02", "||12", "20|21|22"]);
    v.undo();
    assert_eq!(grid(&v)[0], "00|01|02");
    // Shift and an arrow go a cell at a time, and back.
    let place = |v: &WordView| v.cells_selected().map(|s| s.1);
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 0, 0]), 2)));
    v.move_caret(&mut host, Move::Right, true);
    assert_eq!(place(&v), Some([(0, 0), (0, 1)]));
    v.move_caret(&mut host, Move::Down, true);
    v.move_caret(&mut host, Move::Right, true);
    assert_eq!(place(&v), Some([(0, 1), (0, 2)]));
    for m in [Move::Left, Move::Left, Move::Up] {
        v.move_caret(&mut host, m, true);
    }
    assert_eq!((place(&v), v.selection().is_collapsed()), (None, false));
    v.set_selection(Selection::caret(Pos::new(Path(vec![2]), 5)));
    v.paste(&text, Some(&json));
    assert_eq!(v.blocks(StoryId::Body).iter().filter(|b| matches!(b, Block::Table(_))).count(), 2);
    // Backspace takes a table that's selected whole, and Delete only what's in it.
    select(&mut v, (0, 0), (2, 2));
    v.delete_forward(false);
    assert_eq!(grid(&v), ["||", "||", "||"]);
    select(&mut v, (0, 0), (2, 2));
    v.backspace(false);
    assert_eq!(v.blocks(StoryId::Body).iter().filter(|b| matches!(b, Block::Table(_))).count(), 1);
}

#[test]
fn a_tracked_merge_is_one_change() {
    let mut v = open(3, 3);
    track(&mut v);
    assert!(merge(&mut v, (0, 0), (1, 1)));
    assert_eq!(grid(&v), ["00/01/10/11 2x2|·|02", "·|·|12", "20|21|22"]);
    assert_eq!(listed(&v), [(RevisionKind::Cells, "Merged".to_string())]);
    check(&mut v);
    let xml = document(&mut v).to_xml_string();
    for part in [r#"<w:cellMerge w:id=""#, r#"w:vMerge="rest"/>"#, r#"w:vMerge="cont"/>"#, "<w:cellDel ", "<w:tcPrChange "] {
        assert!(xml.contains(part), "no {part} in {xml}");
    }
    for v in [&mut reopen(&mut v), &mut v] {
        assert_eq!(listed(v), [(RevisionKind::Cells, "Merged".to_string())]);
        assert!(v.select_revision(0));
        assert!(v.resolve_revision(0, false) > 0);
        assert_eq!((grid(v), listed(v).len()), (grid(&open(3, 3)), 0));
        assert_eq!(widths(v), [1500, 1500, 1500]);
        check(v);
        v.undo();
        assert!(v.resolve_revision(0, true) > 0);
        assert_eq!((grid(v)[0].as_str(), listed(v).len()), ("00/01/10/11 2x2|·|02", 0));
        check(v);
        let xml = document(v).to_xml_string();
        assert!(!CELL_MARKS.iter().any(|m| xml.contains(m)) && !xml.contains("Change"), "{xml}");
        v.undo();
    }
    // Splitting it again takes the merge back.
    select(&mut v, (0, 0), (0, 0));
    assert!(change(&mut v, json!({ "split": [2, 2] })));
    assert_eq!((grid(&v), listed(&v).len()), (grid(&open(3, 3)), 0));
}

#[test]
fn tracked_columns_stay_until_settled() {
    let mut v = open(2, 3);
    track(&mut v);
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 1, 0]), 0)));
    v.table_op(TableOp::DeleteColumn);
    assert_eq!((grid(&v), listed(&v)), (grid(&open(2, 3)), vec![(RevisionKind::Column, "Deleted".to_string())]));
    v.set_now("2026-12-01T10:05:00Z");
    v.table_op(TableOp::InsertColumn { right: true });
    assert_eq!(grid(&v), ["00|01||02", "10|11||12"]);
    assert_eq!(listed(&v).len(), 2);
    check(&mut v);
    let mut again = reopen(&mut v);
    // The first alone, then the other.
    let deleted = listed(&again).iter().position(|r| r.1 == "Deleted").unwrap();
    again.resolve_revision(deleted, true);
    assert_eq!(
        (grid(&again), listed(&again)),
        (vec!["00||02".to_string(), "10||12".to_string()], vec![(RevisionKind::Column, "Inserted".to_string())])
    );
    again.resolve_revision(0, false);
    assert_eq!((grid(&again), listed(&again).len()), (vec!["00|02".to_string(), "10|12".to_string()], 0));
    check(&mut again);
    // Hidden, a deleted column takes no room, and this author's own new one just goes.
    let mut host = FixedMeasurer::default();
    v.show_markup(false);
    v.layout(&mut host);
    let wide = |v: &WordView| v.sections[0].flow.blocks.iter().find_map(|b| if let BlockBox::Table(t) = b { Some(t.width) } else { None });
    let (hidden, _) = (wide(&v).unwrap(), v.show_markup(true));
    v.layout(&mut host);
    assert!(wide(&v).unwrap() > hidden + 90.0);
    v.set_selection(Selection::caret(Pos::new(Path(vec![1, 0, 2, 0]), 0)));
    v.table_op(TableOp::DeleteColumn);
    assert_eq!((grid(&v), listed(&v).len()), (grid(&open(2, 3)), 1));
}

#[test]
fn pictures_and_breaks_are_tracked() {
    let png = b"not really".as_slice();
    let mut v = open(1, 1);
    track(&mut v);
    v.set_selection(Selection::caret(Pos::new(Path(vec![0]), 6)));
    v.insert_image(png, "image/png", 40.0, 30.0);
    v.set_selection(Selection::caret(Pos::new(Path(vec![2]), 0)));
    v.page_break();
    let kinds = listed(&v);
    assert_eq!(kinds.iter().map(|k| k.1.as_str()).collect::<Vec<_>>(), ["Picture", "", "Page break"], "{kinds:?}");
    let texts = |v: &WordView| v.blocks(StoryId::Body).len();
    let mut again = reopen(&mut v);
    assert_eq!((listed(&again), texts(&again)), (kinds, 4));
    let has = |v: &WordView| matches!(&v.blocks(StoryId::Body)[0], Block::Paragraph(p) if p.content.iter().any(|i| matches!(i, Inline::Image(_))));
    assert!(has(&again));
    // Sized and cropped, it's still an insertion.
    again.set_selection(Selection { anchor: Pos::new(Path(vec![0]), 6), focus: Pos::new(Path(vec![0]), 9) });
    assert!(again.selected_image().is_some());
    again.crop_image([10.0, 0.0, 0.0, 0.0], 300_000, 200_000);
    let mut again = reopen(&mut again);
    assert_eq!(listed(&again)[0].1, "Picture");
    let mut accepted = reopen(&mut again);
    accepted.resolve_revisions(true);
    assert_eq!((has(&accepted), texts(&accepted), listed(&accepted).len()), (true, 4, 0));
    let xml = document(&mut accepted).to_xml_string();
    assert!(!xml.contains("<w:ins "), "{}", &xml[xml.find("<w:ins ").unwrap_or(0)..]);
    again.resolve_revisions(false);
    assert_eq!((has(&again), texts(&again), listed(&again).len()), (false, 3, 0));
    // The author's own goes when it's deleted, and someone else's stays marked.
    v.set_selection(Selection { anchor: Pos::new(Path(vec![0]), 6), focus: Pos::new(Path(vec![0]), 9) });
    v.set_author("Bo");
    v.delete_forward(false);
    assert!(has(&v));
    assert_eq!(listed(&v).iter().filter(|k| k.1 == "Picture").count(), 2);
    assert_eq!(listed(&reopen(&mut v)), listed(&v));
    v.resolve_revision(1, true);
    assert!(!has(&v));
    v.undo();
    v.undo();
    v.set_author("Ada");
    v.set_selection(Selection { anchor: Pos::new(Path(vec![0]), 6), focus: Pos::new(Path(vec![0]), 9) });
    v.delete_forward(false);
    assert!(!has(&v));
}

/// One change to the table, the same for the same numbers.
fn act(v: &mut WordView, next: &mut dyn FnMut(u32) -> u32) -> String {
    let t = table(v);
    let mut cell = || {
        let r = next(t.rows.len() as u32);
        (r, next(t.rows[r as usize].cells.len() as u32))
    };
    let owner = |(r, c): (u32, u32)| t.owner(r as usize, c as usize).map_or((r, c), |(r, c)| (r as u32, c as u32));
    let (a, b) = (owner(cell()), owner(cell()));
    let what = next(7);
    let one = Selection::caret(Pos::new(Path(vec![1, a.0, a.1, 0]), 0));
    match what {
        0 | 1 => drop(merge(v, a, b)),
        2 => {
            v.set_selection(one);
            change(v, json!({ "split": [1 + next(3), 1 + next(3)] }));
        }
        n => {
            v.set_selection(one);
            v.table_op(
                [
                    TableOp::InsertRow { below: true },
                    TableOp::DeleteColumn,
                    TableOp::InsertColumn { right: true },
                    TableOp::InsertRow { below: false },
                ][n as usize - 3]
                    .clone(),
            );
        }
    }
    format!("{what} {a:?} {b:?}")
}

#[test]
fn tracked_changes_to_cells_come_to_the_same_when_accepted_and_nothing_when_rejected() {
    each_case(0..600u64, |seed| {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut rng = |n: u32| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 20) as u32 % n
        };
        let (rows, cols) = (1 + rng(4) as usize, 1 + rng(4) as usize);
        let numbers: Vec<u32> = (0..64).map(|_| rng(1 << 20)).collect();
        let mut v = open(rows, cols);
        // Some cells are merged already.
        for k in 0..rng(3) as usize {
            let at = |i: usize, n: usize| numbers[40 + 4 * k + i] % n as u32;
            let last = (table(&v).rows.len() as u32 - 1, widths(&v).len() as u32 - 1);
            merge(&mut v, (at(0, rows).min(last.0), at(1, cols).min(last.1)), (0, 0));
        }
        let before = (grid(&v), widths(&v));
        let mut plain = reopen(&mut v);
        track(&mut v);
        let pick = |numbers: &[u32]| {
            let (mut i, numbers) = (0, numbers.to_vec());
            move |n: u32| {
                i += 1;
                numbers[i - 1] % n.max(1)
            }
        };
        let did = act(&mut v, &mut pick(&numbers));
        assert_eq!(act(&mut plain, &mut pick(&numbers)), did);
        if !plain.blocks(StoryId::Body).iter().any(|b| matches!(b, Block::Table(_))) {
            return;
        }
        check(&mut v);
        check(&mut plain);
        let mut taken = reopen(&mut v);
        taken.resolve_revisions(true);
        assert_eq!(grid(&taken), grid(&plain), "seed {seed}: {did} on {before:?} accepted");
        check(&mut taken);
        let mut back = reopen(&mut v);
        back.resolve_revisions(false);
        assert_eq!((grid(&back), widths(&back)), before, "seed {seed}: {did} rejected");
        check(&mut back);
        if (grid(&v), widths(&v), listed(&v).len()) != (before.0.clone(), before.1.clone(), 0) {
            v.undo();
        }
        assert_eq!((grid(&v), widths(&v)), before, "seed {seed}: {did} undone");
    });
}

#[test]
fn tracked_changes_one_after_another_all_go_back() {
    // A split whose cells were merged with others before either was accepted can leave an empty column.
    let off = std::sync::atomic::AtomicUsize::new(0);
    each_case(0..600u32, |round| {
        let mut next = layout_tests::random(u64::from(round) + 3);
        let mut v = open(1 + next(3) as usize, 1 + next(3) as usize);
        let before = (grid(&v), widths(&v));
        let first = reopen(&mut v);
        track(&mut v);
        let mut did = Vec::new();
        for step in 0..4 {
            v.set_now(&format!("2026-12-01T10:0{step}:00Z"));
            did.push(act(&mut v, &mut |n| next(n.max(1))));
            did.push(format!("{:?}", grid(&v)));
            check(&mut v);
            if next(2) == 0 {
                v = reopen(&mut v);
                v.set_author("Ada");
            }
        }
        if next(2) == 0 {
            v.resolve_revisions(false);
        } else {
            while !v.revisions().is_empty() {
                let last = v.revisions().len() as u32;
                assert!(v.resolve_revision(next(last) as usize, false) > 0, "round {round}: {did:#?}");
            }
        }
        let text = |v: &WordView| {
            let cells = table(v).rows.iter().flat_map(|r| &r.cells).filter(|c| !c.covered).map(Cell::plain_text);
            cells.filter(|t| !t.is_empty()).collect::<Vec<_>>()
        };
        assert_eq!(text(&v), text(&first), "round {round}: {did:#?}");
        if (grid(&v), widths(&v)) != before {
            off.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    assert!(off.into_inner() <= 3);
}

#[test]
fn people_changing_one_table_at_once_end_up_with_the_same() {
    let b = open(3, 3).save().unwrap();
    each_case(TestNet::rounds(120), |round| {
        let mut next = layout_tests::random(u64::from(round) + 1);
        let mut room: TestRoom<WordView> = TestRoom::from_views((0..3).map(|_| WordView::open(&b).unwrap()).collect());
        for (v, name) in room.views.iter_mut().zip(["Ada", "Bo", "Cy"]) {
            track(v);
            v.set_author(name);
            if round % 3 == 0 {
                v.set_tracking(false);
            }
        }
        for _ in 0..25 {
            let v = &mut room.views[next(3) as usize];
            let there = matches!(v.blocks(StoryId::Body).get(1), Some(Block::Table(t)) if t.rows.iter().all(|r| !r.cells.is_empty()));
            match next(8) {
                0..=2 if there => drop(act(v, &mut |n| next(n.max(1)))),
                3 => v.insert_text("x"),
                4 => _ = v.undo(),
                5 if !v.revisions().is_empty() => {
                    let i = next(v.revisions().len() as u32) as usize;
                    v.resolve_revision(i, next(2) == 0);
                }
                6 if there => _ = change(v, json!({ "widths": vec![1000 + 10 * i64::from(next(90)); widths(v).len()] })),
                _ => room.sync(),
            }
        }
        room.sync();
        room.sync();
        let first = document(&mut room.views[0]).to_xml_string();
        for v in &mut room.views[1..] {
            assert!(document(v).to_xml_string() == first, "round {round}");
        }
        WordView::open(&room.views[0].save().unwrap()).unwrap();
    });
}

#[test]
fn a_crash_loses_none_of_it() {
    each_case(0..80u32, |round| {
        let mut next = layout_tests::random(u64::from(round) + 7);
        let mut v = open(3, 3);
        let mut kept = reopen(&mut v);
        let mut v = reopen(&mut v);
        v.recovery_start();
        if round % 2 == 0 {
            track(&mut v);
        }
        for _ in 0..6 {
            if !matches!(v.blocks(StoryId::Body).get(1), Some(Block::Table(_))) {
                break;
            }
            act(&mut v, &mut |n| next(n.max(1)));
            if next(4) == 0 {
                v.undo();
            }
            match v.recovery_take() {
                office_engine::collab::JournalTake::Delta(op) => assert!(kept.recovery_apply(&op), "round {round}"),
                office_engine::collab::JournalTake::Invalidated => panic!("round {round}: it fits what came before"),
                _ => {}
            }
        }
        same(&document(&mut kept), &document(&mut v), &format!("round {round}"));
    });
}
