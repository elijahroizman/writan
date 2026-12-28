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
    let series =
        series.iter().map(|(name, values)| TableSeries { name: name.to_string(), values: values.to_vec(), ..Default::default() }).collect();
    let categories = categories.iter().map(|c| c.to_string()).collect();
    serde_json::to_string(&ChartTable { kind, categories, series, ..Default::default() }).unwrap()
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

/// A deck with a chart as another app saved it: what its `c:plotArea` holds, and its workbook's cells.
fn made(plot: &str, cells: &[&[&str]]) -> (SlidesView, u32) {
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let part = pkg.part_names().find(|p| p.starts_with("ppt/charts/chart")).unwrap().to_string();
    let (_, book) = pkg.related(&part, "package").unwrap().remove(0);
    let mut doc = xlsx::read(Package::read_arc(pkg.part_arc(&book).unwrap()).unwrap()).unwrap();
    let Body::Workbook { sheets } = &mut doc.body else { panic!() };
    for (r, c) in (0..5).flat_map(|r| (0..4).map(move |c| (r, c))) {
        sheets[0].cell_mut(CellRef::new(r, c)).value = Value::Empty;
    }
    for (r, line) in cells.iter().enumerate() {
        for (c, text) in line.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            let value = text.parse().map_or_else(|_| Value::Text((*text).into()), Value::Number);
            sheets[0].cell_mut(CellRef::new(r as u32, c as u32)).value = value;
        }
    }
    pkg.replace(&book, xlsx::write(&doc).unwrap().to_bytes().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<c:plotArea>").unwrap() + 12, xml.find("</c:plotArea>").unwrap());
    pkg.replace(&part, format!("{}{plot}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    (SlidesView::open(&pkg.to_bytes().unwrap()).unwrap(), id)
}

/// A `c:cat`, `c:val` or the like, with what it refers to and says.
fn part(name: &str, f: &str, points: &[&str]) -> String {
    let kind = if points.iter().all(|p| p.parse::<f64>().is_ok()) { "num" } else { "str" };
    let points: String = points.iter().enumerate().map(|(i, p)| format!(r#"<c:pt idx="{i}"><c:v>{p}</c:v></c:pt>"#)).collect();
    let count = points.matches("<c:pt ").count();
    format!(
        r#"<c:{name}><c:{kind}Ref><c:f>{f}</c:f><c:{kind}Cache><c:ptCount val="{count}"/>{points}</c:{kind}Cache></c:{kind}Ref></c:{name}>"#
    )
}

fn ser(i: usize, inner: &[String]) -> String {
    format!(r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>{}</c:ser>"#, inner.concat())
}

const AXES: &str = r#"<c:axId val="1"/><c:axId val="2"/>"#;

/// The chart's data as the page has it, for changing some of it.
fn table_of(v: &SlidesView, id: u32) -> ChartTable {
    let info = info(v, id);
    let texts = |v: &Json| v.as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect::<Vec<_>>();
    let series = info["series"].as_array().unwrap();
    let own = series.iter().any(|s| s["categories"] != series[0]["categories"]);
    let one = |(i, s): (usize, &Json)| TableSeries {
        name: s["name"].as_str().unwrap().into(),
        values: s["values"].as_array().unwrap().iter().map(Json::as_f64).collect(),
        x: own.then(|| texts(&s["categories"])),
        sizes: Some(texts(&s["sizes"])).filter(|s| !s.is_empty()).map(|s| s.iter().map(|t| t.parse().ok()).collect()),
        from: Some(i),
    };
    let groups = info["groups"].as_array().map(|g| g.iter().map(texts).collect()).unwrap_or_default();
    ChartTable {
        categories: texts(&series[0]["categories"]),
        groups,
        series: series.iter().enumerate().map(one).collect(),
        tracked: true,
        ..Default::default()
    }
}

fn put(v: &mut SlidesView, id: u32, table: &ChartTable) {
    set(v, id, serde_json::to_string(table).unwrap());
}

/// Adds a row at the end, with `category` and a value for each series.
fn add_row(table: &mut ChartTable, category: &str, values: &[f64]) {
    table.categories.push(category.into());
    for g in &mut table.groups {
        g.push(String::new());
    }
    for (s, v) in table.series.iter_mut().zip(values) {
        s.values.push(Some(*v));
        s.x.iter_mut().for_each(|x| x.push(category.into()));
        s.sizes.iter_mut().for_each(|x| x.push(Some(2.0)));
    }
}

#[test]
fn bubbles_grow_with_their_sizes() {
    let bubble = |i, c: [&str; 3], y: &[&str], size: &[&str]| {
        let at = |c: &str| format!("Sheet1!${c}$2:${c}$3");
        let name = part("tx", &format!("Sheet1!${}$1", c[1]), &[if i == 0 { "North" } else { "South" }]);
        ser(
            i,
            &[
                name,
                part("xVal", &at(c[0]), &["1", "2"]),
                part("yVal", &at(c[1]), y),
                part("bubbleSize", &at(c[2]), size),
                r#"<c:bubble3D val="0"/>"#.into(),
            ],
        )
    };
    let both = bubble(0, ["A", "B", "C"], &["5", "6"], &["10", "20"]) + &bubble(1, ["A", "D", "E"], &["7", "8"], &["30", "40"]);
    let plot = format!(r#"<c:layout/><c:bubbleChart><c:varyColors val="0"/>{both}<c:bubbleScale val="100"/>{AXES}</c:bubbleChart>"#);
    let (mut v, id) = made(&plot, &[&["X", "North", "Size", "South", "Size"], &["1", "5", "10", "7", "30"], &["2", "6", "20", "8", "40"]]);
    assert_eq!((&info(&v, id)["grows"], &info(&v, id)["growsSeries"]), (&json!(true), &json!(true)));
    let mut t = table_of(&v, id);
    add_row(&mut t, "3", &[9., 9.]);
    t.series.push(TableSeries { name: "East".into(), values: vec![Some(1.); 3], sizes: Some(vec![Some(5.); 3]), ..Default::default() });
    put(&mut v, id, &t);
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(xml.contains("<c:f>Sheet1!$G$2:$G$4</c:f>") && xml.contains("<c:f>Sheet1!$F$1</c:f>"), "{xml}");
    assert_eq!(xml.matches(r#"</c:bubbleSize><c:bubble3D val="0"/></c:ser>"#).count(), 3, "{xml}");
    assert_eq!(cells[3], ["#3", "#9", "#2", "#9", "#2"]);
    let mut v = reopen(&mut v);
    assert_eq!(info(&v, id)["series"][2]["sizes"], json!(["5", "5", "5"]));
    // As columns, it has no sizes, which stay in the workbook.
    let columns = ChartTable { kind: Some(ChartKind::Column), ..table_of(&v, id) };
    put(&mut v, id, &columns);
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(!xml.contains("bubble") && xml.contains("<c:f>Sheet1!$B$2:$B$4</c:f>"), "{xml}");
    assert_eq!(cells[1][2], "#10");
    assert!(v.undo());
    // The first series and row taken out: what's left moves up, and keeps its look.
    edit(&mut v, id, ChartField::Color, 1, 0, "#123456");
    let mut t = table_of(&v, id);
    t.series.remove(0);
    t.categories.remove(0);
    t.rows = Some(vec![Some(1), Some(2)]);
    for s in &mut t.series {
        s.values.remove(0);
        s.sizes.as_mut().unwrap().remove(0);
    }
    put(&mut v, id, &t);
    assert_eq!(info(&v, id)["series"][0]["color"], "#123456");
    let (_, cells, _) = saved(&v.save().unwrap());
    assert_eq!(
        cells[..4],
        [["X", "South", "Size", "East", "Size"], ["#2", "#8", "#40", "#1", "#5"], ["#3", "#9", "#2", "#1", "#5"], [""; 5]]
    );
}

#[test]
fn a_stock_chart_takes_rows_but_no_series() {
    let one = |i: usize, c: char, name: &str| {
        ser(
            i,
            &[
                part("tx", &format!("Sheet1!${c}$1"), &[name]),
                part("cat", "Sheet1!$A$2:$A$3", &["Mon", "Tue"]),
                part("val", &format!("Sheet1!${c}$2:${c}$3"), &["5", "6"]),
            ],
        )
    };
    let all = one(0, 'B', "High") + &one(1, 'C', "Low") + &one(2, 'D', "Close");
    let plot = format!("<c:layout/><c:stockChart>{all}<c:hiLowLines/>{AXES}</c:stockChart>");
    let (mut v, id) = made(&plot, &[&["", "High", "Low", "Close"], &["Mon", "5", "5", "5"], &["Tue", "6", "6", "6"]]);
    assert_eq!((&info(&v, id)["grows"], &info(&v, id)["growsSeries"]), (&json!(true), &json!(false)));
    let mut t = table_of(&v, id);
    add_row(&mut t, "Wed", &[9., 7., 8.]);
    put(&mut v, id, &t);
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(xml.contains("<c:hiLowLines/>") && xml.contains("<c:f>Sheet1!$D$2:$D$4</c:f>"), "{xml}");
    assert_eq!(cells[3], ["Wed", "#9", "#7", "#8", ""]);
    t.series.pop();
    let edit = ChartEdit { field: ChartField::Table, series: 0, point: 0, value: serde_json::to_string(&t).unwrap() };
    assert!(!v.edit_chart(id, edit));
}

#[test]
fn grouped_categories_keep_their_groups() {
    let level = |points: &[(usize, &str)]| {
        let points: String = points.iter().map(|(i, t)| format!(r#"<c:pt idx="{i}"><c:v>{t}</c:v></c:pt>"#)).collect();
        format!("<c:lvl>{points}</c:lvl>")
    };
    let levels = level(&[(0, "Jan"), (1, "Feb"), (2, "Apr")]) + &level(&[(0, "Q1"), (2, "Q2")]);
    let cat = format!(
        r#"<c:cat><c:multiLvlStrRef><c:f>Sheet1!$A$2:$B$4</c:f><c:multiLvlStrCache><c:ptCount val="3"/>{levels}</c:multiLvlStrCache></c:multiLvlStrRef></c:cat>"#
    );
    let all = ser(0, &[part("tx", "Sheet1!$C$1", &["Sales"]), cat, part("val", "Sheet1!$C$2:$C$4", &["1", "2", "3"])]);
    let plot = format!(r#"<c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{all}{AXES}</c:barChart>"#);
    let (mut v, id) = made(&plot, &[&["", "", "Sales"], &["Q1", "Jan", "1"], &["", "Feb", "2"], &["Q2", "Apr", "3"]]);
    assert_eq!(info(&v, id)["groups"], json!([["Q1", "", "Q2"]]));
    let mut t = table_of(&v, id);
    add_row(&mut t, "Jul", &[4.]);
    t.groups[0][3] = "Q3".into();
    t.series.push(TableSeries { name: "Costs".into(), values: vec![Some(1.); 4], ..Default::default() });
    put(&mut v, id, &t);
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(xml.contains("<c:f>Sheet1!$A$2:$B$5</c:f>") && xml.contains(r#"<c:pt idx="3"><c:v>Q3</c:v></c:pt></c:lvl>"#), "{xml}");
    assert_eq!(cells[0], ["", "", "Sales", "Costs", ""]);
    assert_eq!(cells[4], ["Q3", "Jul", "#4", "#1", ""]);
    let again = reopen(&mut v);
    assert_eq!((info(&again, id), &info(&again, id)["groups"]), (info(&v, id), &json!([["Q1", "", "Q2", "Q3"]])));
    // As points, only the narrowest is left beside them.
    t.kind = Some(ChartKind::Scatter);
    put(&mut v, id, &t);
    assert!(saved(&v.save().unwrap()).0.contains("<c:xVal><c:numRef><c:f>Sheet1!$B$2:$B$5</c:f>"));
}

#[test]
fn series_in_rows_and_in_two_kinds_grow_in_place() {
    let one = |i: usize, name: &str, values: &[&str]| {
        let r = i + 2;
        ser(
            i,
            &[
                part("tx", &format!("Sheet1!$A${r}"), &[name]),
                part("cat", "Sheet1!$B$1:$C$1", &["Jan", "Feb"]),
                part("val", &format!("Sheet1!$B${r}:$C${r}"), values),
            ],
        )
    };
    let bars =
        format!(r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{}{AXES}</c:barChart>"#, one(0, "Sales", &["1", "2"]));
    let line = one(1, "Goal", &["3", "4"]);
    let line = format!(r#"<c:lineChart><c:grouping val="standard"/>{line}<c:axId val="3"/><c:axId val="4"/></c:lineChart>"#);
    let axis = |kind: &str, id: u32| format!(r#"<c:{kind}><c:axId val="{id}"/></c:{kind}>"#);
    let axes = axis("catAx", 1) + &axis("valAx", 2) + &axis("catAx", 3) + &axis("valAx", 4);
    let (mut v, id) = made(&format!("<c:layout/>{bars}{line}{axes}"), &[&["", "Jan", "Feb"], &["Sales", "1", "2"], &["Goal", "3", "4"]]);
    assert_eq!(info(&v, id)["grows"], true);
    let mut t = table_of(&v, id);
    add_row(&mut t, "Mar", &[5., 6.]);
    t.series.push(TableSeries { name: "Hope".into(), values: vec![Some(7.); 3], ..Default::default() });
    put(&mut v, id, &t);
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(xml.contains("<c:f>Sheet1!$B$4:$D$4</c:f>") && xml.contains("<c:barChart>") && xml.contains("<c:lineChart>"), "{xml}");
    assert_eq!(
        cells[..4],
        [["", "Jan", "Feb", "Mar", ""], ["Sales", "#1", "#2", "#5", ""], ["Goal", "#3", "#4", "#6", ""], ["Hope", "#7", "#7", "#7", ""]]
    );
    // Without its bars, only a line is left.
    let mut v = reopen(&mut v);
    let mut t = table_of(&v, id);
    t.series.remove(0);
    put(&mut v, id, &t);
    let xml = saved(&v.save().unwrap()).0;
    assert!(!xml.contains("<c:barChart>") && xml.matches("<c:ser>").count() == 2, "{xml}");
    // And the axes that go with it.
    assert!(xml.contains(r#"<c:catAx><c:axId val="3"/>"#) && !xml.contains(r#"<c:axId val="1"/>"#), "{xml}");
    // One of two kinds can be made one of another.
    assert!(v.undo());
    let all = ChartTable { kind: Some(ChartKind::Area), ..table_of(&v, id) };
    put(&mut v, id, &all);
    let xml = saved(&v.save().unwrap()).0;
    assert!(!xml.contains("<c:barChart>") && xml.contains("<c:areaChart>") && xml.matches("<c:ser>").count() == 3, "{xml}");
    assert!(v.undo());
    put(&mut v, id, &t);
    assert_eq!(info(&v, id)["series"][0]["name"], "Goal");
}

#[test]
fn data_all_over_the_place_goes_on_a_sheet_of_its_own() {
    let a =
        [part("tx", "Sheet1!$A$1", &["One"]), part("xVal", "Sheet1!$A$2:$A$3", &["1", "2"]), part("yVal", "Sheet1!$B$2:$B$3", &["5", "6"])];
    let b = [
        part("tx", "Sheet1!$A$7", &["Two"]),
        part("xVal", "Sheet1!$A$8:$A$10", &["7", "8", "9"]),
        part("yVal", "Sheet1!$C$8:$C$10", &["1", "2", "3"]),
    ];
    let plot =
        format!(r#"<c:layout/><c:scatterChart><c:scatterStyle val="lineMarker"/>{}{}{AXES}</c:scatterChart>"#, ser(0, &a), ser(1, &b));
    let (mut v, id) = made(&plot, &[&["One"], &["1", "5"], &["2", "6"]]);
    assert_eq!(info(&v, id)["grows"], true);
    let t = |v: &SlidesView| {
        let mut t = table_of(v, id);
        let rows = t.series.iter().map(|s| s.values.len()).max().unwrap();
        for s in &mut t.series {
            s.values.resize(rows, None);
            s.x.as_mut().unwrap().resize(rows, String::new());
        }
        t.categories.resize(rows, String::new());
        t
    };
    let mut first = t(&v);
    add_row(&mut first, "4", &[7., 8.]);
    put(&mut v, id, &first);
    let (xml, cells, book) = saved(&v.save().unwrap());
    assert!(xml.contains("<c:f>'Chart data'!$C$2:$C$5</c:f>"), "{xml}");
    assert_eq!(cells[1][..2], ["#1", "#5"], "what was there stays");
    let doc = xlsx::read(book).unwrap();
    let Body::Workbook { sheets } = &doc.body else { panic!() };
    assert_eq!((sheets[1].name.as_str(), sheets[1].value(CellRef::new(4, 3))), ("Chart data", &Value::Number(8.0)));
    // And from then on it grows there.
    let mut v = reopen(&mut v);
    let mut again = t(&v);
    add_row(&mut again, "5", &[9., 9.]);
    put(&mut v, id, &again);
    assert!(saved(&v.save().unwrap()).0.contains("<c:f>'Chart data'!$D$2:$D$6</c:f>"));
    // As lines, they share the first one's x.
    let lines = ChartTable { kind: Some(ChartKind::Line), ..t(&v) };
    put(&mut v, id, &lines);
    let xml = saved(&v.save().unwrap()).0;
    assert_eq!(
        xml.matches("<c:cat><c:numRef><c:f>'Chart data'!$A$2:$A$6</c:f>").count()
            + xml.matches("<c:cat><c:strRef><c:f>'Chart data'!$A$2:$A$6</c:f>").count(),
        2,
        "{xml}"
    );
    assert_eq!(info(&v, id)["grows"], true);
}

#[test]
fn a_series_keeps_its_look_through_one_change_after_another() {
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut v = reopen(&mut v);
    edit(&mut v, id, ChartField::Color, 2, 0, "#123456");
    edit(&mut v, id, ChartField::PointColor, 2, 3, "#654321");
    // Two series and two rows go, one at a time, with nothing saved between.
    for _ in 0..2 {
        let mut t = table_of(&v, id);
        t.series.remove(0);
        t.categories.remove(0);
        t.series.iter_mut().for_each(|s| _ = s.values.remove(0));
        t.rows = Some((1..=t.categories.len()).map(Some).collect());
        put(&mut v, id, &t);
    }
    let now = info(&v, id);
    assert_eq!((&now["series"][0]["name"], &now["series"][0]["color"]), (&json!("Series 3"), &json!("#123456")));
    assert_eq!(now["series"][0]["colors"][1], "#654321");
    assert_eq!(info(&reopen(&mut v), id), now);
}

/// A new chart's deck with one of the kinds Office 2016 brought in its place, on the same workbook: `data` and
/// `series` as they're in its part.
fn newer(data: &str, series: &str) -> (SlidesView, u32) {
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let part = pkg.part_names().find(|p| p.starts_with("ppt/charts/chart")).unwrap().to_string();
    let rid = pkg.related(&part, "package").unwrap().remove(0).0.id;
    let xml = format!(
        r#"<cx:chartSpace xmlns:cx="{}" xmlns:a="{}" xmlns:r="{}"><cx:chartData><cx:externalData r:id="{rid}" cx:autoUpdate="0"/>{data}</cx:chartData><cx:chart><cx:plotArea><cx:plotAreaRegion>{series}</cx:plotAreaRegion></cx:plotArea></cx:chart></cx:chartSpace>"#,
        ns::CX,
        ns::A,
        ns::R
    );
    pkg.put(&part, xml.into_bytes(), "application/vnd.ms-office.chartex+xml");
    let slide = "ppt/slides/slide1.xml";
    let mut rels = pkg.rels(slide).unwrap();
    rels.0.iter_mut().find(|r| r.is("chart")).unwrap().rel_type = "http://schemas.microsoft.com/office/2014/relationships/chartEx".into();
    pkg.put_rels(slide, &rels);
    let markup = String::from_utf8(pkg.part(slide).unwrap().to_vec()).unwrap();
    let markup = markup.replace("<c:chart ", &format!(r#"<cx:chart xmlns:cx="{}" "#, ns::CX));
    pkg.replace(slide, markup.into_bytes()).unwrap();
    (SlidesView::open(&pkg.to_bytes().unwrap()).unwrap(), id)
}

fn points(texts: &[&str]) -> String {
    let points = texts.iter().enumerate().filter(|(_, t)| !t.is_empty());
    let points: String = points.map(|(i, t)| format!(r#"<cx:pt idx="{i}">{t}</cx:pt>"#)).collect();
    format!(r#"<cx:lvl ptCount="{}">{points}</cx:lvl>"#, texts.len())
}

fn dimension(tag: &str, kind: &str, f: &str, levels: &[&[&str]]) -> String {
    let levels: String = levels.iter().map(|l| points(l)).collect();
    format!(r#"<cx:{tag} type="{kind}"><cx:f>Sheet1!{f}</cx:f>{levels}</cx:{tag}>"#)
}

const QUARTERS: [&str; 4] = ["Category 1", "Category 2", "Category 3", "Category 4"];

#[test]
fn a_waterfall_takes_rows_and_keeps_its_totals() {
    let source =
        dimension("strDim", "cat", "$A$2:$A$5", &[&QUARTERS]) + &dimension("numDim", "val", "$B$2:$B$5", &[&["4.3", "2.5", "3.5", "4.5"]]);
    let series = r#"<cx:series layoutId="waterfall" uniqueId="{00000000-1111-4222-8333-444444444444}"><cx:tx><cx:txData><cx:f>Sheet1!$B$1</cx:f><cx:v>Series 1</cx:v></cx:txData></cx:tx><cx:dataPt idx="1"/><cx:dataPt idx="3"/><cx:dataId val="0"/><cx:layoutPr><cx:subtotals><cx:idx val="0"/><cx:idx val="3"/></cx:subtotals></cx:layoutPr></cx:series>"#;
    let (mut v, id) = newer(&format!(r#"<cx:data id="0">{source}</cx:data>"#), series);
    let was = info(&v, id);
    assert_eq!((&was["grows"], &was["growsSeries"], &was["newer"], &was["kind"]), (&json!(true), &json!(false), &json!(true), &Json::Null));
    let colors = was["series"][0]["colors"].as_array().unwrap();
    assert!(colors[0] == colors[3] && colors[1] == colors[2] && colors[0] != colors[1], "totals have a color of their own: {colors:?}");
    // The second goes, and one comes before the last.
    let mut t = ChartTable {
        categories: ["Category 1", "Category 3", "New", "Category 4"].map(String::from).into(),
        series: vec![TableSeries {
            name: "Cash".into(),
            values: vec![Some(4.3), Some(3.5), Some(-2.0), Some(4.5)],
            from: Some(0),
            ..Default::default()
        }],
        rows: Some(vec![Some(0), Some(2), None, Some(3)]),
        tracked: true,
        ..Default::default()
    };
    set(&mut v, id, serde_json::to_string(&t).unwrap());
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(xml.contains(r#"<cx:subtotals><cx:idx val="0"/><cx:idx val="3"/></cx:subtotals>"#), "{xml}");
    assert!(xml.contains(r#"</cx:tx><cx:dataPt idx="3"/><cx:dataId val="0"/>"#), "{xml}");
    assert_eq!((cells[0][1].as_str(), cells[3][0].as_str(), cells[3][1].as_str(), cells[3][2].as_str()), ("Cash", "New", "#-2", "#1.8"));
    // One more than there were, and it's the same opened again.
    t.categories.push("After".into());
    t.series[0].values.push(Some(1.0));
    t.rows = Some(vec![Some(0), Some(1), Some(2), Some(3), None]);
    set(&mut v, id, serde_json::to_string(&t).unwrap());
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(
        xml.contains("<cx:f>Sheet1!$A$2:$A$6</cx:f>") && xml.contains("<cx:f>Sheet1!$B$2:$B$6</cx:f>") && xml.contains(r#"ptCount="5""#),
        "{xml}"
    );
    assert_eq!((cells[5][0].as_str(), cells[5][1].as_str()), ("After", "#1"));
    let again = reopen(&mut v);
    assert_eq!(data(&again, id), data(&v, id));
    // It stays what it is, with its one series.
    for (kind, count) in [(Some(ChartKind::Column), 1), (None, 2)] {
        let two = ChartTable { kind, series: vec![t.series[0].clone(); count], tracked: false, ..t.clone() };
        let value = serde_json::to_string(&two).unwrap();
        assert!(!v.edit_chart(id, ChartEdit { field: ChartField::Table, series: 0, point: 0, value }));
    }
    assert!(v.undo() && v.undo());
    assert_eq!(info(&v, id), was);
}

#[test]
fn boxes_and_whiskers_take_series_and_treemaps_keep_their_levels() {
    let cats = dimension("strDim", "cat", "$A$2:$A$5", &[&QUARTERS]);
    let one = |i: usize, f: &str| {
        let values = dimension("numDim", "val", &format!("${f}$2:${f}$5"), &[&["1", "2", "3", "4"]]);
        let values = values.replace("</cx:f>", &format!("</cx:f><cx:nf>Sheet1!${f}$1</cx:nf>"));
        let data = format!(r#"<cx:data id="{i}">{cats}{values}</cx:data>"#);
        let series = format!(
            r#"<cx:series layoutId="boxWhisker" uniqueId="{{0000000{i}-1111-4222-8333-444444444444}}" formatIdx="{i}"><cx:tx><cx:txData><cx:f>Sheet1!${f}$1</cx:f><cx:v>Series {}</cx:v></cx:txData></cx:tx><cx:dataId val="{i}"/></cx:series>"#,
            i + 1
        );
        (data, series)
    };
    let (a, b) = (one(0, "B"), one(1, "C"));
    let (mut v, id) = newer(&(a.0 + &b.0), &(a.1 + &b.1));
    assert_eq!(info(&v, id)["growsSeries"], true);
    let series = |name: &str, n: f64, from| TableSeries { name: name.into(), values: vec![Some(n); 5], from, ..Default::default() };
    let t = ChartTable {
        categories: ["a", "a", "b", "b", "b"].map(String::from).into(),
        series: vec![series("Kept", 2.0, Some(1)), series("Added", 3.0, None), series("Third", 4.0, None)],
        tracked: true,
        ..Default::default()
    };
    set(&mut v, id, serde_json::to_string(&t).unwrap());
    let (xml, cells, _) = saved(&v.save().unwrap());
    for one in [
        r#"<cx:data id="1">"#,
        "<cx:f>Sheet1!$B$2:$B$6</cx:f><cx:nf>Sheet1!$B$1</cx:nf>",
        "<cx:f>Sheet1!$D$2:$D$6</cx:f><cx:nf>Sheet1!$D$1</cx:nf>",
        r#"<cx:data id="3">"#,
        r#"uniqueId="{00000003-1111-4222-8333-444444444444}" formatIdx="3""#,
        "<cx:f>Sheet1!$D$2:$D$6</cx:f>",
        "<cx:f>Sheet1!$D$1</cx:f><cx:v>Third</cx:v>",
    ] {
        assert!(xml.contains(one), "{one} {xml}");
    }
    assert!(!xml.contains(r#"<cx:data id="0">"#), "{xml}");
    assert_eq!(
        (&cells[0][..4], &cells[5][..4]),
        (&["", "Kept", "Added", "Third"].map(String::from)[..], &["b", "#2", "#3", "#4"].map(String::from)[..])
    );
    assert_eq!(data(&reopen(&mut v), id), data(&v, id));

    // A treemap's leaves are beside the branches they're on.
    let levels: [&[&str]; 2] = [&["Leaf 1", "Leaf 2", "Leaf 3", "Leaf 4"], &["Stem 1", "", "Stem 2", ""]];
    let tree = dimension("strDim", "cat", "$A$2:$B$5", &levels) + &dimension("numDim", "size", "$C$2:$C$5", &[&["1", "2", "3", "4"]]);
    let series = r#"<cx:series layoutId="treemap"><cx:tx><cx:txData><cx:f>Sheet1!$C$1</cx:f><cx:v>Series 2</cx:v></cx:txData></cx:tx><cx:dataId val="0"/></cx:series>"#;
    let (mut v, id) = newer(&format!(r#"<cx:data id="0">{tree}</cx:data>"#), series);
    assert_eq!(info(&v, id)["groups"], json!([["Stem 1", "", "Stem 2", ""]]));
    let t = ChartTable {
        categories: ["Leaf 1", "Leaf 2", "Leaf 3", "Leaf 4", "Leaf 5"].map(String::from).into(),
        groups: vec![["Stem 1", "", "Stem 2", "", "Stem 3"].map(String::from).into()],
        series: vec![series_of("Series 2", &[1., 2., 3., 4., 5.])],
        ..Default::default()
    };
    set(&mut v, id, serde_json::to_string(&t).unwrap());
    let (xml, cells, _) = saved(&v.save().unwrap());
    assert!(xml.contains("<cx:f>Sheet1!$A$2:$B$6</cx:f>") && xml.contains(r#"<cx:pt idx="4">Stem 3</cx:pt>"#), "{xml}");
    assert_eq!(cells[5][..3], ["Stem 3", "Leaf 5", "#5"]);
    assert_eq!(info(&reopen(&mut v), id)["groups"], json!([["Stem 1", "", "Stem 2", "", "Stem 3"]]));
}

fn series_of(name: &str, values: &[f64]) -> TableSeries {
    TableSeries { name: name.into(), values: values.iter().map(|v| Some(*v)).collect(), ..Default::default() }
}

#[test]
fn other_newer_charts_take_rows() {
    // A Pareto chart's line follows its columns, a histogram has no categories, and a map says which place each is.
    let values = dimension("numDim", "val", "$B$2:$B$5", &[&["4", "2", "3", "5"]]);
    let named = |layout: &str, rest: &str| {
        format!(
            r#"<cx:series layoutId="{layout}"><cx:tx><cx:txData><cx:f>Sheet1!$B$1</cx:f><cx:v>Series 1</cx:v></cx:txData></cx:tx><cx:dataId val="0"/></cx:series>{rest}"#
        )
    };
    let line = r#"<cx:series layoutId="paretoLine" ownerIdx="0"><cx:axisId val="2"/></cx:series>"#;
    let cats = dimension("strDim", "cat", "$A$2:$A$5", &[&QUARTERS]);
    let places = dimension("strDim", "entityId", "$C$2:$C$5", &[&["p1", "p2", "p3", "p4"]]);
    let map = format!("{cats}{places}{}", values.replace(r#"type="val""#, r#"type="colorVal""#));
    for (layout, source, rest) in [
        ("clusteredColumn", format!("{cats}{values}"), line),
        ("clusteredColumn", values.clone(), ""),
        ("funnel", format!("{cats}{values}"), ""),
        ("regionMap", map.clone(), ""),
        ("regionMap", map.replace("<cx:f>Sheet1!$C$2:$C$5</cx:f>", ""), ""),
    ] {
        let has = source.contains("strDim");
        let (mut v, id) = newer(&format!(r#"<cx:data id="0">{source}</cx:data>"#), &named(layout, rest));
        assert_eq!(info(&v, id)["series"].as_array().unwrap().len(), 1, "{layout}");
        assert_eq!((&info(&v, id)["grows"], &info(&v, id)["growsSeries"]), (&json!(true), &json!(false)), "{layout}");
        let t = ChartTable {
            categories: if has { ["x", "Category 1", "Category 3"].map(String::from).into() } else { vec![String::new(); 3] },
            series: vec![series_of("Series 1", &[9., 4., 3.])],
            rows: Some(vec![None, Some(0), Some(2)]),
            ..Default::default()
        };
        set(&mut v, id, serde_json::to_string(&t).unwrap());
        let (xml, cells, _) = saved(&v.save().unwrap());
        assert_eq!(xml.contains("strDim"), has, "{xml}");
        assert_eq!(xml.contains("paretoLine"), !rest.is_empty());
        assert_eq!([cells[1][1].as_str(), cells[3][1].as_str(), cells[4][1].as_str()], ["#9", "#3", ""], "{layout}");
        if layout == "regionMap" {
            assert!(xml.contains(r#"<cx:lvl ptCount="3"><cx:pt idx="1">p1</cx:pt><cx:pt idx="2">p3</cx:pt></cx:lvl>"#), "{xml}");
        }
        if source.contains("$C$2") {
            assert_eq!([cells[1][2].as_str(), cells[2][2].as_str(), cells[3][2].as_str(), cells[4][2].as_str()], ["", "p1", "p3", ""]);
        }
        assert_eq!(data(&reopen(&mut v), id), data(&v, id));
    }
    // Data all over the place goes on a sheet of its own.
    let apart = cats.replace("$A$2:$A$5", "$E$9:$E$12").replace("<cx:f>", r#"<cx:f dir="row">"#) + &values;
    let (mut v, id) = newer(&format!(r#"<cx:data id="0">{apart}</cx:data>"#), &named("funnel", ""));
    let t = ChartTable { categories: vec!["a".into(), "b".into()], series: vec![series_of("S", &[1., 2.])], ..Default::default() };
    set(&mut v, id, serde_json::to_string(&t).unwrap());
    let (xml, ..) = saved(&v.save().unwrap());
    assert!(xml.contains("<cx:f>'Chart data'!$A$2:$A$3</cx:f>") && xml.contains("<cx:f>'Chart data'!$B$2:$B$3</cx:f>"), "{xml}");
    assert_eq!(data(&reopen(&mut v), id), data(&v, id));
}
