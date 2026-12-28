use office_engine::measure::FixedMeasurer;
use serde_json::json;

use super::super::tests::{deck, slide_xml};
use super::*;

/// A slide with a table of three rows and columns that says which cell each is, being edited.
fn table() -> SlidesView {
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let id = v.insert_table(3, 3);
    let FrameContent::Table { table } = &mut v.slides_mut()[0].frames.iter_mut().find(|f| f.id == id).unwrap().content else { panic!() };
    for (r, row) in table.rows.iter_mut().enumerate() {
        for (c, cell) in row.cells.iter_mut().enumerate() {
            cell.blocks = Cell::text(format!("{r}{c}")).blocks;
        }
    }
    v.begin_edit(&mut FixedMeasurer::default(), id, None);
    v
}

fn select(v: &mut SlidesView, from: (u32, u32), to: (u32, u32)) {
    let at = |(r, c)| Pos::new(Path(vec![0, r, c, 0]), 0);
    v.sel.editing.as_mut().unwrap().sel = Selection { anchor: at(from), focus: at(to) };
}

/// Each cell's text and spans, a dash for one that's covered.
fn grid(v: &SlidesView) -> Vec<String> {
    let FrameContent::Table { table } = &v.frame(v.sel.frames[0]).unwrap().content else { panic!() };
    assert!(table.rows.iter().all(|r| r.cells.len() == table.columns.len()));
    let say = |c: &Cell| match (c.covered, c.row_span, c.col_span) {
        (true, ..) => "-".to_string(),
        (_, 1, 1) => c.plain_text().replace('\n', "+"),
        (_, r, w) => format!("{}({r}x{w})", c.plain_text().replace('\n', "+")),
    };
    table.rows.iter().map(|r| r.cells.iter().map(say).collect::<Vec<_>>().join(" ")).collect()
}

fn saved(v: &mut SlidesView) -> (String, SlidesView) {
    let bytes = v.save().unwrap();
    let mut back = SlidesView::open(&bytes).unwrap();
    back.sel.frames = v.sel.frames.clone();
    (slide_xml(&bytes, 0), back)
}

#[test]
fn cells_become_one_with_all_their_text_and_come_apart_again() {
    let mut v = table();
    assert!(!v.merge_cells(), "one cell has nothing to merge with");
    select(&mut v, (1, 1), (0, 0));
    assert!(v.merge_cells());
    assert_eq!(grid(&v), ["00+01+10+11(2x2) - 02", "- - 12", "20 21 22"]);
    let (xml, back) = saved(&mut v);
    assert_eq!(grid(&back), grid(&v));
    assert!(xml.contains(r#"<a:tc rowSpan="2" gridSpan="2">"#) || xml.contains(r#"<a:tc gridSpan="2" rowSpan="2">"#), "{xml}");
    // A selection that only touches it has all of it.
    select(&mut v, (1, 2), (0, 0));
    assert!(v.merge_cells());
    assert_eq!(grid(&v)[..2], ["00+01+10+11+02+12(2x3) - -", "- - -"]);
    assert!(v.undo());
    // Split along its own lines, it's as it was, with the text in the first.
    select(&mut v, (0, 0), (0, 0));
    assert!(v.split_cell(2, 2));
    assert_eq!(grid(&v), ["00+01+10+11  02", "  12", "20 21 22"]);
    assert!(v.undo() && v.undo());
    assert_eq!(grid(&v), ["00 01 02", "10 11 12", "20 21 22"]);
}

#[test]
fn a_cell_is_split_and_the_others_go_around_it() {
    let mut v = table();
    let width = |v: &SlidesView| match &v.frame(v.sel.frames[0]).unwrap().content {
        FrameContent::Table { table } => {
            (table.columns.iter().map(|c| c.0).sum::<i64>(), table.rows.iter().filter_map(|r| r.height).map(|h| h.0).sum::<i64>())
        }
        _ => panic!(),
    };
    let before = width(&v);
    select(&mut v, (1, 1), (1, 1));
    assert!(v.split_cell(2, 3));
    let split = ["00 01(1x3) - - 02", "10(2x1) 11   12(2x1)", "-    -", "20 21(1x3) - - 22"];
    assert_eq!(grid(&v), split);
    assert_eq!(width(&v), before);
    assert_eq!(grid(&saved(&mut v).1), split);
    // Fewer columns cut off what goes past the last.
    v.table_op("cols", Some("2"));
    assert_eq!(grid(&v)[0], "00 01");
}

#[test]
fn single_borders_change_and_the_cells_beside_agree() {
    let mut host = FixedMeasurer::default();
    let mut v = table();
    let line = |v: serde_json::Value| serde_json::from_value::<Border>(v).unwrap();
    let red = line(json!({ "drawn": true, "color": "#FF0000", "width": 3, "dash": "sysDash" }));
    let plain = format!("{:?}", v.paint(&mut host, 0).items);
    select(&mut v, (1, 1), (1, 1));
    assert!(v.set_borders(&["bottom".into()], Some(&red)));
    let look = v.cells_look().unwrap();
    let bottom = look.borders["bottom"].clone().unwrap();
    assert_eq!((bottom.fill, bottom.width, bottom.dash.as_str()), (FillLook::Color { hex: "#FF0000".into() }, 3.0, "sysDash"));
    let (xml, _) = saved(&mut v);
    let ln = |side: &str| {
        format!(r#"<a:{side} w="38100"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:prstDash val="sysDash"/></a:{side}>"#)
    };
    assert_eq!((xml.matches(&ln("lnB")).count(), xml.matches(&ln("lnT")).count(), xml.matches("FF0000").count()), (1, 1, 2), "{xml}");
    let drawn = format!("{:?}", v.paint(&mut host, 0).items);
    assert!(drawn != plain && drawn.contains("sysDash"));
    // Between some cells only, and none.
    select(&mut v, (0, 0), (1, 1));
    assert_eq!(
        v.cells_look().unwrap().borders.keys().copied().collect::<Vec<_>>(),
        ["bottom", "insideH", "insideV", "left", "right", "top"]
    );
    assert_eq!(v.cells_look().unwrap().borders["bottom"], None, "they aren't alike");
    assert!(v.set_borders(&["insideV".into()], None));
    let (xml, _) = saved(&mut v);
    assert_eq!(
        (xml.matches("<a:lnR ").count(), xml.matches("<a:lnL ").count(), xml.matches("<a:noFill/></a:ln").count()),
        (2, 2, 4),
        "{xml}"
    );
    assert!(!v.set_borders(&["top".into()], Some(&line(json!({ "drawn": true, "color": "red\"" })))));
    // All of a table that's selected, not edited.
    v.end_edit();
    assert!(v.set_borders(&["top".into()], Some(&red)));
    assert_eq!(saved(&mut v).0.matches(&ln("lnT")).count(), 1 + 3);
}

#[test]
fn typing_and_deleting_keep_to_the_selected_cells() {
    let mut v = table();
    let at = |r, c, i| Pos::new(Path(vec![0, r, c, 0]), i);
    v.set_text_sel(Selection { anchor: at(0, 0, 1), focus: at(1, 1, 1) });
    assert_eq!(v.sel.editing.as_ref().unwrap().sel, Selection { anchor: at(0, 0, 0), focus: at(1, 1, 2) });
    let rects = v.text_overlay(&mut FixedMeasurer::default()).unwrap().rects;
    assert!(rects.len() == 4 && rects[1].0 == rects[0].0 + rects[0].2, "{rects:?}");
    v.backspace(false);
    assert_eq!(grid(&v), ["  02", "  12", "20 21 22"]);
    v.undo();
    v.insert_text("new");
    assert_eq!(grid(&v), ["new  02", "  12", "20 21 22"]);
}

fn color(v: &mut SlidesView, at: (u32, u32), side: &str, hex: Option<&str>) {
    select(v, at, at);
    let line = hex.map(|c| Border { drawn: true, color: Some(c.into()), width: Some(2.0), dash: None });
    assert!(v.set_borders(&[side.into()], line.as_ref()), "{at:?} {side}");
}

/// The color a cell's side has, or how the lines along it differ.
fn has(v: &mut SlidesView, at: (u32, u32), side: &str) -> String {
    select(v, at, at);
    match &v.cells_look().unwrap().borders[side] {
        Some(LineLook { fill: FillLook::Color { hex }, .. }) => hex.clone(),
        Some(_) => "none".into(),
        None => "mixed".into(),
    }
}

#[test]
fn each_stretch_beside_a_merged_cell_has_its_own_line() {
    let mut host = FixedMeasurer::default();
    let mut v = table();
    color(&mut v, (0, 1), "right", Some("#112233"));
    color(&mut v, (1, 1), "right", Some("#445566"));
    color(&mut v, (0, 0), "right", Some("#ABCDEF"));
    select(&mut v, (0, 0), (1, 1));
    assert!(v.merge_cells());
    // What was between them is gone, and what was around them isn't.
    assert_eq!(
        (has(&mut v, (0, 0), "right"), has(&mut v, (0, 2), "left"), has(&mut v, (1, 2), "left")),
        ("mixed".into(), "#112233".into(), "#445566".into())
    );
    let drawn = |v: &mut SlidesView| format!("{:?}", v.paint(&mut FixedMeasurer::default(), 0).items).to_lowercase();
    let now = drawn(&mut v);
    assert!(now.contains("#112233") && now.contains("#445566") && !now.contains("#abcdef"));
    // Beside its lower half, one goes alone.
    color(&mut v, (1, 2), "left", None);
    assert_eq!(has(&mut v, (0, 2), "left"), "#112233");
    let now = drawn(&mut v);
    assert!(now.contains("#112233") && !now.contains("#445566"));
    // Split again, it has them where they were, and none of them inside.
    select(&mut v, (0, 0), (0, 0));
    assert!(v.split_cell(2, 2));
    assert_eq!((has(&mut v, (0, 1), "right"), has(&mut v, (1, 1), "right")), ("#112233".into(), "none".into()));
    assert!(!["#112233", "#445566", "#ABCDEF"].contains(&has(&mut v, (0, 0), "right").as_str()));
    let (_, back) = saved(&mut v);
    assert_eq!(format!("{:?}", { back }.paint(&mut host, 0).items), format!("{:?}", v.paint(&mut host, 0).items));
}

#[test]
fn changing_a_borders_width_leaves_its_color() {
    let mut v = table();
    color(&mut v, (1, 1), "top", Some("#FF0000"));
    color(&mut v, (1, 1), "bottom", Some("#0000FF"));
    color(&mut v, (1, 1), "left", None);
    let all: Vec<String> = ["top", "bottom", "left"].map(String::from).into();
    select(&mut v, (1, 1), (1, 1));
    assert!(v.set_borders(&all, Some(&Border { drawn: false, color: None, width: Some(6.0), dash: None })));
    assert_eq!(["top", "bottom", "left"].map(|s| has(&mut v, (1, 1), s)), ["#FF0000", "#0000FF", "none"]);
    assert_eq!(v.cells_look().unwrap().borders["top"].as_ref().unwrap().width, 6.0);
    // Neither does a color bring back the one that was taken away.
    assert!(v.set_borders(&all, Some(&Border { drawn: false, color: Some("#00FF00".into()), width: None, dash: None })));
    assert_eq!(["top", "bottom", "left"].map(|s| has(&mut v, (1, 1), s)), ["#00FF00", "#00FF00", "none"]);
}

#[test]
fn merging_keeps_the_styles_lines_where_they_were() {
    let mut v = table();
    // The header's own rule is thicker than the ones between rows.
    let line = |v: &mut SlidesView, at, side: &str| {
        select(v, at, at);
        v.cells_look().unwrap().borders[side].clone()
    };
    let (rule, bottom, top) = (line(&mut v, (0, 0), "bottom"), line(&mut v, (1, 0), "bottom"), line(&mut v, (0, 0), "top"));
    assert_ne!(rule, bottom);
    select(&mut v, (0, 0), (1, 0));
    assert!(v.merge_cells());
    assert_eq!((line(&mut v, (0, 0), "bottom"), line(&mut v, (0, 0), "top")), (bottom, top));
    // Beside each other, nothing about them changes, and nothing is said.
    let mut v = table();
    select(&mut v, (1, 0), (1, 1));
    assert!(v.merge_cells());
    assert!(!saved(&mut v).0.contains("<a:ln"));
}

#[test]
fn a_caret_that_someones_merge_covers_goes_to_the_merged_cell() {
    let mut v = table();
    select(&mut v, (1, 1), (1, 1));
    let id = v.sel.frames[0];
    let FrameContent::Table { table } = &mut v.slides_mut()[0].frames.iter_mut().find(|f| f.id == id).unwrap().content else { panic!() };
    merge(table, &Cells { rows: (0, 1), cols: (0, 1) }, &|_, _| Element::new(ns::A, "tcPr"));
    v.clamp_sel();
    v.insert_text("x");
    assert_eq!(grid(&v)[0], "x00+01+10+11(2x2) - 02");
}

#[test]
fn the_selection_stays_right_after_redo_dragging_back_and_fewer_rows() {
    let mut host = FixedMeasurer::default();
    let mut v = table();
    let at = |r, c, i| Pos::new(Path(vec![0, r, c, 0]), i);
    select(&mut v, (0, 0), (1, 1));
    assert!(v.merge_cells() && v.undo());
    assert_eq!(v.sel.editing.as_ref().unwrap().sel, Selection { anchor: at(0, 0, 0), focus: at(1, 1, 0) });
    assert!(v.redo());
    assert_eq!(v.sel.editing.as_ref().unwrap().sel, Selection::caret(at(0, 0, 0)));
    v.insert_text("x");
    assert_eq!(grid(&v)[0], "x00+01+10+11(2x2) - 02");
    v.undo();
    v.undo();
    // Only what's selected is copied.
    select(&mut v, (1, 1), (2, 2));
    let text = v.copy_text();
    assert!(["11", "12", "21", "22"].iter().all(|t| text.contains(t)) && !text.contains('0'), "{text}");
    v.table_op("rows", Some("1"));
    assert_eq!(v.sel.editing.as_ref().unwrap().sel, Selection::caret(at(0, 1, 0)));
    assert!(v.cells_look().is_some());
    // From inside a cell to another and back, only text is selected again.
    let id = v.sel.frames[0];
    let b = v.selected_boxes(&mut host)[0].1;
    let place = |col: f64| (b.x + b.w * (col + 0.5) / 3.0, b.y + 12.0);
    v.begin_edit(&mut host, id, Some(place(0.0)));
    let (x, y) = place(0.0);
    v.text_click(&mut host, x, y, false, 1);
    let start = v.sel.editing.as_ref().unwrap().sel.clone();
    for col in [1.0, 1.1, 0.0] {
        let (x, y) = place(col);
        v.text_drag(&mut host, x, y);
    }
    assert_eq!(v.sel.editing.as_ref().unwrap().sel, start);
}

#[test]
fn a_damaged_or_full_table_isnt_split_wrongly() {
    let mut v = table();
    let id = v.sel.frames[0];
    let edit = |v: &mut SlidesView, f: &dyn Fn(&mut Table)| {
        let FrameContent::Table { table } = &mut v.slides_mut()[0].frames.iter_mut().find(|f| f.id == id).unwrap().content else {
            panic!()
        };
        f(table);
    };
    edit(&mut v, &|t| (t.rows[2].cells[2].row_span, t.rows[2].cells[2].col_span) = (9, 9));
    select(&mut v, (2, 2), (2, 2));
    assert!(v.cells_look().unwrap().one && v.split_cell(1, 2));
    assert_eq!(grid(&v)[2], "20 21 22 ");
    // Two of 19 columns into three would need two more.
    v.table_op("cols", Some("19"));
    select(&mut v, (0, 0), (0, 1));
    assert!(v.merge_cells());
    let before = grid(&v);
    assert!(!v.split_cell(1, 3));
    assert_eq!(grid(&v), before);
}

#[test]
fn empty_cells_that_become_one_keep_how_text_there_looks() {
    let mut v = table();
    let id = v.sel.frames[0];
    let FrameContent::Table { table } = &mut v.slides_mut()[0].frames.iter_mut().find(|f| f.id == id).unwrap().content else { panic!() };
    for cell in &mut table.rows[1].cells {
        let mut p = Paragraph::default();
        p.props.align = Some(office_core::model::Align::Center);
        cell.blocks = vec![Block::Paragraph(p)];
    }
    select(&mut v, (1, 0), (1, 1));
    assert!(v.merge_cells());
    let FrameContent::Table { table } = &v.frame(id).unwrap().content else { panic!() };
    let Block::Paragraph(p) = &table.rows[1].cells[0].blocks[0] else { panic!() };
    assert_eq!(p.props.align, Some(office_core::model::Align::Center));
}
