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
    let red = line(json!({ "color": "#FF0000", "width": 3, "dash": "sysDash" }));
    let plain = format!("{:?}", v.paint(&mut host, 0).items);
    select(&mut v, (1, 1), (1, 1));
    assert!(v.set_borders(&["bottom".into()], &red));
    let look = v.cells_look().unwrap();
    let bottom = look.borders["bottom"].clone().unwrap();
    assert_eq!((bottom.fill, bottom.width, bottom.dash.as_str()), (FillLook::Color { hex: "#FF0000".into() }, 3.0, "sysDash"));
    let (xml, _) = saved(&mut v);
    let ln = |side: &str| {
        format!(
            r#"<a:{side} w="38100" cmpd="sng"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:prstDash val="sysDash"/></a:{side}>"#
        )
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
    assert!(v.set_borders(&["insideV".into()], &line(json!({ "color": null }))));
    let (xml, _) = saved(&mut v);
    assert_eq!(
        (xml.matches("<a:lnR ").count(), xml.matches("<a:lnL ").count(), xml.matches(r#"cmpd="sng"><a:noFill/>"#).count()),
        (2, 2, 4),
        "{xml}"
    );
    assert!(!v.set_borders(&["top".into()], &line(json!({ "color": "red\"" }))));
    // All of a table that's selected, not edited.
    v.end_edit();
    assert!(v.set_borders(&["top".into()], &red));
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
