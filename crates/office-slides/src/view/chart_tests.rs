//! Making charts and changing their data.

use office_core::formats::pptx::chart_table::{ChartTable, TableSeries};
use office_core::formats::xlsx;
use office_core::model::{Body, CellRef, ChartEdit, ChartField, ChartGrouping, ChartKind, FrameContent, Value};
use office_core::opc::Package;
use office_core::xml::ns;
use office_engine::collab::{JournalTake, TestRoom};
use serde_json::{json, Value as Json};

use super::*;

fn info(v: &SlidesView, id: u32) -> Json {
    serde_json::to_value(v.chart_info(v.selection().active, id).expect("a chart")).unwrap()
}

fn edit(v: &mut SlidesView, id: u32, field: ChartField, series: usize, point: usize, value: &str) {
    assert!(v.edit_chart(id, ChartEdit { field, series, point, value: value.into() }), "{field:?} {value}");
}

/// Its categories, and each series' name and values.
fn data(v: &SlidesView, id: u32) -> Json {
    let info = info(v, id);
    let series: Vec<Json> = info["series"].as_array().unwrap().iter().map(|s| json!([s["name"], s["values"]])).collect();
    json!([info["series"][0]["categories"], series])
}

fn table(kind: Option<ChartKind>, categories: &[&str], series: &[(&str, &[Option<f64>])]) -> String {
    let series = series.iter().map(|(name, values)| TableSeries { name: name.to_string(), values: values.to_vec() }).collect();
    let categories = categories.iter().map(|c| c.to_string()).collect();
    serde_json::to_string(&ChartTable { kind, grouping: ChartGrouping::Standard, categories, series }).unwrap()
}

fn set(v: &mut SlidesView, id: u32, table: String) {
    edit(v, id, ChartField::Table, 0, 0, &table);
}

/// The saved chart's markup, and its workbook's first cells by row.
fn saved(bytes: &[u8]) -> (String, Vec<Vec<String>>, Package) {
    let pkg = Package::read(bytes).unwrap();
    let part = pkg.part_names().find(|p| p.starts_with("ppt/charts/chart")).unwrap().to_string();
    let (_, book) = pkg.related(&part, "package").unwrap().remove(0);
    let book = Package::read_arc(pkg.part_arc(&book).unwrap()).unwrap();
    let doc = xlsx::read(book.clone()).unwrap();
    let Body::Workbook { sheets } = &doc.body else { panic!() };
    let cell = |r, c| match sheets[0].value(CellRef::new(r, c)) {
        Value::Number(n) => format!("#{n}"),
        v => v.display(),
    };
    let rows = (0..6).map(|r| (0..5).map(|c| cell(r, c)).collect()).collect();
    (String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap(), rows, book)
}

fn reopen(v: &mut SlidesView) -> SlidesView {
    SlidesView::open(&v.save().unwrap()).unwrap()
}

#[test]
fn a_new_chart_is_drawn_changed_and_saved_with_its_workbook() {
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    assert_eq!(info(&v, id)["kind"], "column");
    assert_eq!(info(&v, id)["grows"], true);
    let mut host = office_engine::measure::FixedMeasurer::default();
    assert_eq!(v.elements(&mut host, 0).last().unwrap().kind, "chart");
    let drawn = serde_json::to_string(&v.paint(&mut host, 0).items).unwrap();
    assert!(drawn.contains("Category 4") && drawn.contains("Series 3"));
    edit(&mut v, id, ChartField::Value, 1, 2, "9.5");
    edit(&mut v, id, ChartField::Value, 2, 0, "");
    edit(&mut v, id, ChartField::Name, 0, 0, "North & South");
    edit(&mut v, id, ChartField::Title, 0, 0, "Sales");
    edit(&mut v, id, ChartField::Legend, 0, 0, "right");
    edit(&mut v, id, ChartField::CategoryTitle, 0, 0, "Quarter");
    edit(&mut v, id, ChartField::ValueTitle, 0, 0, "Tons");
    let bytes = v.save().unwrap();
    let (xml, cells, _) = saved(&bytes);
    assert!(xml.contains("<c:f>Sheet1!$C$2:$C$5</c:f>") && xml.contains("<c:f>Sheet1!$A$2:$A$5</c:f>"), "{xml}");
    assert!(xml.contains(r#"<c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#), "{xml}");
    assert_eq!(cells[0], ["", "North & South", "Series 2", "Series 3", ""]);
    assert_eq!(cells[1], ["Category 1", "#4.3", "#2.4", "", ""], "a value taken out before it's saved");
    assert_eq!(cells[3], ["Category 3", "#3.5", "#9.5", "#3", ""]);
    let again = SlidesView::open(&bytes).unwrap();
    assert_eq!(data(&again, id), data(&v, id));
    let now = info(&again, id);
    assert_eq!((&now["title"], &now["legend"], &now["axes"]), (&json!("Sales"), &json!("right"), &json!(["Quarter", "Tons"])));
    let slide = Package::read(&bytes).unwrap();
    let slide = String::from_utf8(slide.part("ppt/slides/slide1.xml").unwrap().to_vec()).unwrap();
    assert!(
        !slide.contains("unsaved") && slide.contains(r#"uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id=""#),
        "{slide}"
    );
    assert!(v.undo() && v.undo());
    assert_eq!(info(&v, id)["axes"], json!(["", ""]));
}

#[test]
fn every_kind_of_new_chart_opens_again_the_same() {
    use ChartGrouping::*;
    for (kind, grouping) in [
        (ChartKind::Column, Stacked),
        (ChartKind::Bar, PercentStacked),
        (ChartKind::Line, Standard),
        (ChartKind::Area, Stacked),
        (ChartKind::Pie, Standard),
        (ChartKind::Doughnut, Standard),
        (ChartKind::Scatter, Standard),
    ] {
        let mut v = SlidesView::blank();
        let id = v.insert_chart(kind, grouping);
        assert_ne!(id, 0, "{kind:?}");
        let again = reopen(&mut v);
        assert_eq!(info(&again, id), info(&v, id), "{kind:?}");
        assert_eq!(info(&v, id)["grows"], true, "{kind:?}");
        // Without a word on it, some apps smooth a line.
        let smooth = saved(&v.save().unwrap()).0.matches(r#"</c:val><c:smooth val="0"/></c:ser>"#).count();
        assert_eq!(smooth, if kind == ChartKind::Line { 3 } else { 0 }, "{kind:?}");
    }
}

#[test]
fn rows_and_series_come_and_go() {
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut v = reopen(&mut v);
    edit(&mut v, id, ChartField::Color, 1, 0, "#123456");
    let some = |v: &[f64]| v.iter().map(|v| Some(*v)).collect::<Vec<_>>();
    // One more row and series, with an empty value.
    let more =
        [some(&[1., 2., 3., 4., 5.]), some(&[5., 4., 3., 2., 1.]), some(&[1.; 5]), vec![Some(7.), None, Some(7.), Some(7.), Some(7.)]];
    let named: Vec<(&str, &[Option<f64>])> = ["A", "B", "C", "D"].into_iter().zip(more.iter().map(Vec::as_slice)).collect();
    set(&mut v, id, table(Some(ChartKind::Column), &["a", "b", "c", "d", "e"], &named));
    let colors = |v: &SlidesView| info(v, id)["series"].as_array().unwrap().iter().map(|s| s["color"].clone()).collect::<Vec<_>>();
    assert_eq!(colors(&v)[1], "#123456");
    assert_eq!(colors(&v).len(), 4);
    assert_ne!(colors(&v)[3], colors(&v)[2]);
    let again = reopen(&mut v);
    assert_eq!(data(&again, id), data(&v, id));
    assert_eq!(data(&again, id)[1][3], json!(["D", [7.0, null, 7.0, 7.0, 7.0]]));
    // Fewer than it was saved with: what's left over goes from the workbook too.
    let mut v = again;
    set(&mut v, id, table(None, &["a", "b"], &[("A", &[Some(1.), Some(2.)])]));
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert_eq!(cells[..4], [["", "A", "", "", ""], ["a", "#1", "", "", ""], ["b", "#2", "", "", ""], [""; 5]]);
    assert!(xml.contains("$B$2:$B$3") && !xml.contains("$C$"), "{xml}");
    assert!(v.undo());
    assert_eq!(data(&v, id)[1].as_array().unwrap().len(), 4);
    for bad in [r#"{"categories":[],"series":[]}"#, r#"{"categories":["a"],"series":[{"name":"x","values":[1,2]}]}"#, "?"] {
        assert!(!v.edit_chart(id, ChartEdit { field: ChartField::Table, series: 0, point: 0, value: bad.into() }));
    }
}

#[test]
fn another_kind_keeps_the_data_title_and_colors() {
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut v = reopen(&mut v);
    edit(&mut v, id, ChartField::Title, 0, 0, "Sales");
    edit(&mut v, id, ChartField::Color, 1, 0, "#123456");
    let was = data(&v, id);
    let mut to = ChartTable::sample(ChartKind::Column, ChartGrouping::Standard);
    for kind in [ChartKind::Line, ChartKind::Pie, ChartKind::Bar] {
        to.kind = Some(kind);
        set(&mut v, id, serde_json::to_string(&to).unwrap());
        assert_eq!(info(&v, id)["kind"], serde_json::to_value(kind).unwrap());
        assert_eq!((data(&v, id), &info(&v, id)["title"]), (was.clone(), &json!("Sales")));
        if kind == ChartKind::Line {
            assert_eq!(info(&v, id)["series"][1]["color"], "#123456");
        }
    }
    let (xml, ..) = saved(&v.save().unwrap());
    assert!(xml.contains(r#"<c:barDir val="bar"/>"#) && xml.contains("externalData"), "{xml}");
    // The parts of a chart are in the schema's order.
    let root = office_core::xml::parse_element(&xml).unwrap();
    let order: Vec<&str> = root.elements().map(|e| e.local.as_str()).filter(|e| *e != "roundedCorners").collect();
    assert_eq!(order, ["chart", "txPr", "externalData"]);
}

/// PowerPoint's workbooks have a table over the data, whose columns are named after the cells over them.
#[test]
fn the_workbooks_table_follows_the_data() {
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let name = pkg.part_names().find(|p| p.starts_with("ppt/embeddings/")).unwrap().to_string();
    let mut book = Package::read_arc(pkg.part_arc(&name).unwrap()).unwrap();
    let columns = [" ", "Series 1", "Series 2", "Series 3"].iter().enumerate();
    let columns: String = columns.map(|(i, n)| format!(r#"<tableColumn id="{}" name="{n}"/>"#, i + 1)).collect();
    let x = ns::X;
    let markup = format!(
        r#"<table xmlns="{x}" id="1" name="Table1" displayName="Table1" ref="A1:D5" totalsRowShown="0"><tableColumns count="4">{columns}</tableColumns></table>"#
    );
    book.put("xl/tables/table1.xml", markup.into_bytes(), "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml");
    let sheet = book.part_names().find(|p| p.starts_with("xl/worksheets/")).unwrap().to_string();
    book.relate(&sheet, "table", "xl/tables/table1.xml").unwrap();
    pkg.replace(&name, book.to_bytes().unwrap()).unwrap();
    let from = pkg.to_bytes().unwrap();
    let table_of = |v: &mut SlidesView| {
        let (.., book) = saved(&v.save().unwrap());
        String::from_utf8(book.part("xl/tables/table1.xml").unwrap().to_vec()).unwrap()
    };
    let mut v = SlidesView::open(&from).unwrap();
    edit(&mut v, id, ChartField::Name, 1, 0, "Renamed");
    let markup = table_of(&mut v);
    assert!(markup.contains(r#"ref="A1:D5""#) && markup.contains(r#"<tableColumn id="3" name="Renamed"/>"#), "{markup}");
    let one: &[Option<f64>] = &[Some(1.0)];
    set(&mut v, id, table(None, &["a"], &[("X", one), ("x", one), ("Y", one), ("Z", one)]));
    let markup = table_of(&mut v);
    assert!(markup.contains(r#"ref="A1:E2""#) && markup.contains(r#"count="5""#), "{markup}");
    assert!(
        markup.contains(r#"id="1" name=" ""#) && markup.contains(r#"id="3" name="x2""#) && markup.contains(r#"id="5" name="Z""#),
        "{markup}"
    );
}

#[test]
fn a_new_chart_is_copied_duplicated_and_put_on_layouts() {
    let mut v = SlidesView::blank();
    v.insert_chart(ChartKind::Pie, ChartGrouping::Standard);
    let copied = v.copy_frames();
    assert!(v.paste_frames(&copied));
    let copy = v.selection().frames[0];
    edit(&mut v, copy, ChartField::Value, 0, 0, "99");
    v.duplicate_slides(&[0]);
    let mut other = SlidesView::blank();
    assert!(other.paste_frames(&copied), "into another deck");
    assert_eq!(info(&other, other.selection().frames[0])["kind"], "pie");
    assert!(other.edit_designs());
    let on_layout = other.insert_chart(ChartKind::Line, ChartGrouping::Standard);
    assert_eq!(info(&other, on_layout)["kind"], "line");
    for v in [&mut v, &mut other] {
        let again = reopen(v);
        for (was, now) in v.slides().iter().zip(again.slides()) {
            let charts = |s: &Slide| s.frames.iter().filter(|f| matches!(f.content, FrameContent::Raw { .. })).count();
            assert_eq!(charts(was), charts(now));
        }
    }
}

#[test]
fn a_new_chart_is_shared_and_recovered() {
    let bytes = SlidesView::blank().save().unwrap();
    let open = || SlidesView::open(&bytes).unwrap();
    let mut room = TestRoom::from_views(vec![open(), open()]);
    let id = room.views[0].insert_chart(ChartKind::Column, ChartGrouping::Standard);
    room.sync();
    edit(&mut room.views[1], id, ChartField::Value, 0, 0, "42");
    room.sync();
    assert_eq!(data(&room.views[0], id), data(&room.views[1], id));
    assert_eq!(data(&room.views[0], id)[1][0][1][0], 42.0);
    let mut both = room.views.iter_mut().map(|v| saved(&v.save().unwrap()).1);
    assert_eq!(both.next(), both.next());

    let (mut v, mut crashed) = (open(), open());
    v.recovery_start();
    let id = v.insert_chart(ChartKind::Line, ChartGrouping::Standard);
    edit(&mut v, id, ChartField::Value, 0, 0, "7");
    let JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
    assert!(crashed.recovery_apply(&log));
    assert_eq!(data(&reopen(&mut crashed), id), data(&v, id));
}
