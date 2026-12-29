//! Charts: made from cells, saved as Excel chart parts, read back, moved, changed and deleted.

use office_core::model::{CellRef, ChartKind, ChartVariant, ErrorAmount, ErrorBars, LegendPosition, Range, TrendKind, Trendline, Value};
use office_core::opc::Package;
use office_core::xml::ns;
use office_core::Kind;
use office_sheets::view::{ChartPatch, SeriesPatch, SheetsView};

fn range(s: &str) -> Range {
    Range::parse(s).unwrap()
}

fn book() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    let rows = [["Month", "Sales", "Costs"], ["Jan", "10", "4"], ["Feb", "12", "5"], ["Mar", "9", "7"]];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            v.set_input(0, CellRef::new(r as u32, c as u32), text);
        }
    }
    v
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let pkg = Package::read(bytes).unwrap();
    pkg.has(name).then(|| String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap())
}

#[test]
fn poi_monthly_budget_recalculates_totals_and_chart() {
    // Apache POI: test-data/spreadsheet/simple-monthly-budget.xlsx
    let mut v = SheetsView::open(include_bytes!("poi-simple-monthly-budget.xlsx"), "budget.xlsx").unwrap();
    let at = |s: &str| CellRef::parse(s).unwrap();
    assert_eq!(v.sheets()[0].value(at("E9")), &Value::Number(3750.0));
    let original_chart = v.charts(0);
    assert!(!original_chart.is_empty());
    v.set_input(0, at("C5"), "2600");
    let check = |v: &mut SheetsView| {
        let sheet = &v.sheets()[0];
        for (cell, expected) in [("E4", 2336.0), ("H4", 2336.0 / 3850.0), ("E9", 3850.0), ("F9", 2336.0), ("G9", 1514.0)] {
            assert_eq!(sheet.value(at(cell)), &Value::Number(expected), "{cell}");
        }
        assert_eq!(sheet.cell(at("E9")).unwrap().formula.as_deref().map(String::as_str), Some("TotalMonthlyIncome"));
        let chart = v.charts(0);
        assert_eq!(chart[0].series[0].values, [Some(3850.0), Some(2336.0)]);
    };
    check(&mut v);
    let bytes = v.save().unwrap();
    let workbook = part(&bytes, "xl/workbook.xml").unwrap();
    assert!(workbook.contains("SUM(tblIncome[Amount])"));
    let original = include_bytes!("poi-simple-monthly-budget.xlsx");
    for name in ["xl/tables/table1.xml", "xl/tables/table2.xml"] {
        assert_eq!(part(&bytes, name), part(original, name));
    }
    check(&mut SheetsView::open(&bytes, "budget.xlsx").unwrap());
}

#[test]
fn poi_monthly_budget_tables_follow_inserted_and_deleted_rows() {
    let mut v = SheetsView::open(include_bytes!("poi-simple-monthly-budget.xlsx"), "budget.xlsx").unwrap();
    let at = |s: &str| CellRef::parse(s).unwrap();
    v.set_input(0, at("C5"), "2600");
    v.add_sheet();
    v.set_input(1, at("A1"), "=SUM(tblIncome[Amount])");
    v.shift_rows(0, at("C6").row, 1);
    v.set_input(0, at("C6"), "100");
    let check = |v: &SheetsView, summary: &str, amount| {
        assert_eq!(v.sheets()[0].value(at(summary)), &Value::Number(amount));
        assert_eq!(v.sheets()[1].value(at("A1")), &Value::Number(amount));
        assert_eq!(v.sheets()[1].cell(at("A1")).unwrap().formula.as_deref().map(String::as_str), Some("SUM(tblIncome[Amount])"));
    };
    check(&v, "E10", 3950.0);
    let inserted = v.save().unwrap();
    assert!(part(&inserted, "xl/tables/table1.xml").unwrap().contains("ref=\"B4:C8\""));
    assert!(part(&inserted, "xl/tables/table2.xml").unwrap().contains("ref=\"B11:C24\""));
    v.shift_rows(0, at("C5").row, -1);
    check(&v, "E9", 1350.0);
    assert!(v.undo());
    check(&v, "E10", 3950.0);
    assert!(v.redo());
    check(&v, "E9", 1350.0);
    let deleted = v.save().unwrap();
    let pkg = Package::read(&deleted).unwrap();
    for (name, coords) in [("table1", "B4:C7"), ("table2", "B10:C23")] {
        let table = pkg.xml(&format!("xl/tables/{name}.xml")).unwrap().root;
        assert_eq!(table.attr("ref"), Some(coords));
        assert_eq!(table.child(ns::X, "autoFilter").unwrap().attr("ref"), Some(coords));
    }
    assert!(part(&deleted, "xl/workbook.xml").unwrap().contains("SUM(tblIncome[Amount])"));
    let mut reopened = SheetsView::open(&deleted, "budget.xlsx").unwrap();
    check(&reopened, "E9", 1350.0);
    reopened.set_input(0, at("C5"), "200");
    check(&reopened, "E9", 1450.0);
}

#[test]
fn a_chart_from_a_block_of_cells() {
    let mut v = book();
    // From one cell, the whole block around it.
    assert_eq!(v.add_chart(0, range("B2"), ChartKind::Column), Some(0));
    let c = &v.sheets()[0].charts[0];
    assert_eq!(c.series.len(), 2);
    assert_eq!(c.series[0].name_ref.as_deref(), Some("Sheet1!$B$1"));
    assert_eq!(c.series[0].categories.as_deref(), Some("Sheet1!$A$2:$A$4"));
    assert_eq!(c.series[1].values, "Sheet1!$C$2:$C$4");
    assert_eq!(c.legend, Some(LegendPosition::Bottom));
    let shown = v.charts(0);
    assert_eq!(shown[0].categories, ["Jan", "Feb", "Mar"]);
    assert_eq!(shown[0].series[0].name, "Sales");
    assert_eq!(shown[0].series[1].values, [Some(4.0), Some(5.0), Some(7.0)]);
    assert_eq!(shown[0].range.as_deref(), Some("A1:C4"));
    assert!(shown[0].x > 200.0 && shown[0].w > 400.0, "{:?}", (shown[0].x, shown[0].w));

    let bytes = v.save().unwrap();
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sheet.contains("<drawing r:id="), "{sheet}");
    let chart = part(&bytes, "xl/charts/chart1.xml").unwrap();
    assert!(chart.contains("<c:barDir val=\"col\"/>") && chart.contains("<c:f>Sheet1!$B$2:$B$4</c:f>"), "{chart}");
    assert!(part(&bytes, "xl/drawings/drawing1.xml").unwrap().contains("r:id=\"rId1\""));
    let pkg = Package::read(&bytes).unwrap();
    assert_eq!(pkg.content_type("xl/charts/chart1.xml"), Some("application/vnd.openxmlformats-officedocument.drawingml.chart+xml"));
    assert_eq!(pkg.content_type("xl/drawings/drawing1.xml"), Some("application/vnd.openxmlformats-officedocument.drawing+xml"));

    // Read back: the same chart, which saves again without changes.
    let mut back = SheetsView::open(&bytes, "book.xlsx").unwrap();
    let c2 = back.sheets()[0].charts[0].clone();
    let refs = |c: &office_core::model::Chart| {
        c.series.iter().map(|s| (s.name_ref.clone(), s.categories.clone(), s.values.clone())).collect::<Vec<_>>()
    };
    assert_eq!(refs(&c2), refs(&v.sheets()[0].charts[0]));
    assert_eq!(c2.series[1].cache.values, [Some(4.0), Some(5.0), Some(7.0)]);
    assert_eq!(c2.anchor, v.sheets()[0].charts[0].anchor);
    assert!(c2.untouched());
    let again = back.save().unwrap();
    assert_eq!(part(&again, "xl/charts/chart1.xml"), Some(chart.clone()));

    // Moved: the chart part stays, the anchor moves.
    back.move_chart(0, 0, 10.0, 200.0, 300.0, 200.0);
    let moved = back.save().unwrap();
    assert_eq!(part(&moved, "xl/charts/chart1.xml"), Some(chart));
    let reread = SheetsView::open(&moved, "book.xlsx").unwrap();
    assert_eq!(reread.sheets()[0].charts[0].anchor.from.col, 0);

    // Changed: written fresh.
    back.set_chart(0, 0, &ChartPatch { kind: Some(ChartKind::Line), title: Some("Money".into()), ..Default::default() });
    let changed = back.save().unwrap();
    let xml = part(&changed, "xl/charts/chart1.xml").unwrap();
    assert!(xml.contains("<c:lineChart>") && xml.contains("Money"), "{xml}");
    let reread = SheetsView::open(&changed, "book.xlsx").unwrap();
    assert_eq!(reread.sheets()[0].charts[0].kind, ChartKind::Line);
    assert_eq!(reread.sheets()[0].charts[0].title.as_deref(), Some("Money"));

    // Deleted: the drawing goes, and the sheet stops pointing at it.
    back.delete_chart(0, 0);
    let gone = back.save().unwrap();
    assert!(part(&gone, "xl/charts/chart1.xml").is_none());
    assert!(part(&gone, "xl/drawings/drawing1.xml").is_none());
    assert!(!part(&gone, "xl/worksheets/sheet1.xml").unwrap().contains("<drawing"));
}

#[test]
fn charts_follow_rows_names_and_undo() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Pie).unwrap();
    v.shift_rows(0, 0, 2);
    assert_eq!(v.sheets()[0].charts[0].series[0].values, "Sheet1!$B$4:$B$6");
    assert_eq!(v.sheets()[0].charts[0].anchor.from.row, 2);
    v.rename_sheet(0, "Q 1");
    assert_eq!(v.sheets()[0].charts[0].series[0].values, "'Q 1'!$B$4:$B$6");
    assert_eq!(v.charts(0)[0].series[0].values, [Some(10.0), Some(12.0), Some(9.0)]);
    v.undo();
    v.undo();
    v.undo();
    assert!(v.sheets()[0].charts.is_empty());
    v.redo();
    assert_eq!(v.sheets()[0].charts.len(), 1);
}

#[test]
fn scatter_plots_x_against_y() {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (r, (x, y)) in [(1, 2), (2, 4), (3, 9)].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 0), &x.to_string());
        v.set_input(0, CellRef::new(r as u32, 1), &y.to_string());
    }
    v.add_chart(0, range("A1:B3"), ChartKind::Scatter).unwrap();
    let c = &v.charts(0)[0];
    assert_eq!(c.series.len(), 1);
    assert_eq!(c.series[0].x, Some(vec![Some(1.0), Some(2.0), Some(3.0)]));
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "xl/charts/chart1.xml").unwrap();
    assert!(xml.contains("<c:xVal><c:numRef><c:f>Sheet1!$A$1:$A$3</c:f>"), "{xml}");
}

/// Adding the first chart to a saved workbook rewrites that sheet's XML; the other sheets' text
/// must still point at the right shared strings.
#[test]
fn a_new_chart_keeps_other_sheets_text() {
    let mut v = book();
    v.add_sheet();
    v.set_input(1, CellRef::new(0, 0), "Only on the second sheet");
    let mut v = SheetsView::open(&v.save().unwrap(), "a.xlsx").unwrap();
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let back = SheetsView::open(&v.save().unwrap(), "a.xlsx").unwrap();
    assert_eq!(back.cell_info(1, CellRef::new(0, 0)).display, "Only on the second sheet");
    assert_eq!(back.cell_info(0, CellRef::new(1, 0)).display, "Jan");
    assert_eq!(back.sheets()[0].charts.len(), 1);
}

#[test]
fn a_combination_chart_from_a_file_keeps_each_kind_and_its_look() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    // Costs as a dashed line on an axis from 2 to 8, and Sales as outlined columns.
    let xml = part(&bytes, name).unwrap();
    let costs = xml.rfind("<c:ser>").unwrap();
    let end = xml.rfind("</c:ser>").unwrap() + "</c:ser>".len();
    let line = "<c:spPr><a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"accent1\"><a:lumMod val=\"50000\"/></a:schemeClr></a:solidFill><a:prstDash val=\"dash\"/></a:ln></c:spPr><c:cat>";
    let axes = "<c:axId val=\"500000001\"/><c:axId val=\"500000002\"/>";
    let outline = "<c:spPr><a:noFill/><a:ln><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></a:ln></c:spPr><c:cat>";
    let columns = xml[..costs].replacen("<c:cat>", outline, 1) + &xml[end..];
    let line = xml[costs..end].replacen("<c:cat>", line, 1);
    let combined = columns
        .replacen("</c:barChart>", &format!("</c:barChart><c:lineChart><c:grouping val=\"standard\"/>{line}{axes}</c:lineChart>"), 1)
        .replace("<c:axId val=\"500000002\"/><c:scaling>", "<c:axId val=\"500000002\"/><c:scaling><c:max val=\"8\"/><c:min val=\"2\"/>");
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace(name, combined.clone().into_bytes()).unwrap();

    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    let c = &v.charts(0)[0];
    let groups = c.groups.as_ref().unwrap();
    assert_eq!(groups.iter().map(|g| g.kind).collect::<Vec<_>>(), [ChartKind::Column, ChartKind::Line]);
    assert_eq!((groups[1].y.min, groups[1].y.max), (Some(2.0), Some(8.0)));
    let look = |i: usize| c.series[i].look.as_ref().unwrap();
    assert_eq!((look(0).group, look(0).fill.as_deref(), look(0).line.as_deref()), (0, Some("none"), Some("#ff0000")));
    assert_eq!((look(1).group, look(1).dash.as_deref(), look(1).width), (1, Some("dash"), Some(2.0)));
    assert!(look(1).line.as_ref().is_some_and(|l| *l != c.palette[0]), "its shade of the accent");

    // References follow their cells, and the rest of the part stays: here, after a row above and a new sheet name.
    let bytes = pkg.to_bytes().unwrap();
    let mut moved = SheetsView::open(&bytes, "book.xlsx").unwrap();
    moved.shift_rows(0, 0, 1);
    moved.rename_sheet(0, "Data");
    assert_eq!(moved.charts(0)[0].groups.as_ref().map(Vec::len), Some(2), "still drawn as a combination");
    let mut expected = combined.clone();
    for (was, now) in [("$1", "$2"), ("$2:$A$4", "$3:$A$5"), ("$2:$B$4", "$3:$B$5"), ("$2:$C$4", "$3:$C$5")] {
        for col in ["A", "B", "C"] {
            expected = expected.replace(&format!("<c:f>Sheet1!${col}{was}</c:f>"), &format!("<c:f>Data!${col}{now}</c:f>"));
        }
    }
    assert_ne!(expected, combined);
    assert_eq!(part(&moved.save().unwrap(), name), Some(expected));

    // Drawing it changes nothing in the file.
    let saved = v.save().unwrap();
    assert_eq!(part(&saved, name), Some(combined.clone()));

    // Another title is all that changes with one, here in the font of the one before it.
    let titled = |title: &str| format!("<c:chart>{title}<c:autoTitleDeleted val=\"0\"/><c:plotArea>");
    let title = |words: &str, layout: &str| {
        format!("<c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:rPr sz=\"2000\" i=\"1\"/><a:t>{words}</a:t></a:r></a:p></c:rich></c:tx>{layout}</c:title>")
    };
    let was = title("Sales</a:t></a:r><a:r><a:t> and costs", "<c:overlay val=\"1\"/>");
    let with_title = combined.replacen("<c:chart><c:autoTitleDeleted val=\"1\"/><c:plotArea>", &titled(&was), 1);
    assert_ne!(with_title, combined);
    pkg.replace(name, with_title.clone().into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    assert_eq!(v.charts(0)[0].title.as_deref(), Some("Sales and costs"));
    v.shift_rows(0, 5, 1);
    v.set_chart(0, 0, &ChartPatch { title: Some("Money".into()), ..Default::default() });
    let expected = with_title.replacen(&was, &title("Money", "<c:overlay val=\"1\"/>"), 1);
    let saved = v.save().unwrap();
    assert_eq!(part(&saved, name), Some(expected));
    for v in [&mut v, &mut SheetsView::open(&saved, "book.xlsx").unwrap()] {
        let c = &v.charts(0)[0];
        assert_eq!(c.title.as_deref(), Some("Money"));
        assert_eq!(c.groups.as_ref().map(Vec::len), Some(2), "still drawn as a combination");
        assert_eq!(c.series[1].look.as_ref().unwrap().dash.as_deref(), Some("dash"));
    }

    // So it is with axis titles and the legend, each put in, changed and taken out.
    let patch = |cat: &str, val: &str, legend: &str| ChartPatch {
        title: Some(String::new()),
        cat_title: Some(cat.into()),
        val_title: Some(val.into()),
        legend: Some(legend.into()),
        ..Default::default()
    };
    v.set_chart(0, 0, &patch("Month", "Dollars", "right"));
    let saved = v.save().unwrap();
    let xml = part(&saved, name).unwrap();
    let place = |s: &str| xml.find(s).unwrap_or_else(|| panic!("{s} in {xml}"));
    assert!(place("</c:majorGridlines>") < place(">Dollars<") && place(">Dollars<") < place("</c:valAx>"));
    assert!(xml.contains("<c:legendPos val=\"r\"/>") && xml.contains("<c:autoTitleDeleted val=\"1\"/>") && !xml.contains(">Money<"));
    let mut back = SheetsView::open(&saved, "book.xlsx").unwrap();
    let c = &back.charts(0)[0];
    assert_eq!((c.title.as_deref(), c.cat_title.as_deref(), c.val_title.as_deref()), (None, Some("Month"), Some("Dollars")));
    assert_eq!((c.legend, c.groups.as_ref().unwrap()[1].y.max), (Some(LegendPosition::Right), Some(8.0)));
    back.set_chart(0, 0, &patch("", "Euros", ""));
    let xml = part(&back.save().unwrap(), name).unwrap();
    assert!(xml.contains(">Euros<") && xml.contains("<c:lineChart>") && xml.contains("prstDash"), "{xml}");
    assert!(!xml.contains("Dollars") && !xml.contains("Month<") && !xml.contains("<c:legend>"), "{xml}");

    // One of a single kind keeps what each series had that still fits, and its axes.
    v.set_chart(0, 0, &ChartPatch { kind: Some(ChartKind::Line), ..Default::default() });
    let c = &v.charts(0)[0];
    let groups = c.groups.as_ref().unwrap();
    assert_eq!((groups.len(), groups[0].kind, groups[0].y.max), (1, ChartKind::Line, Some(8.0)));
    assert_eq!(c.series[1].look.as_ref().unwrap().dash.as_deref(), Some("dash"));
}

/// What a chart is drawn from, without its number and colors, which its file only says once it's saved.
fn drawn(v: &mut SheetsView) -> serde_json::Value {
    let mut c = serde_json::to_value(&v.charts(0)[0]).unwrap();
    c.as_object_mut().unwrap().remove("number");
    for s in c["series"].as_array_mut().unwrap() {
        s.as_object_mut().unwrap().remove("color");
        for part in ["trends", "errors"] {
            for one in s.get_mut(part).and_then(|p| p.as_array_mut()).into_iter().flatten() {
                one.as_object_mut().unwrap().remove("color");
            }
        }
    }
    c
}

fn filled(rows: &[&str]) -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.split(' ').enumerate() {
            v.set_input(0, CellRef::new(r as u32, c as u32), text);
        }
    }
    v
}

fn one_series(index: usize, patch: SeriesPatch) -> ChartPatch {
    ChartPatch { series: Some(SeriesPatch { index, ..patch }), ..Default::default() }
}

/// Every kind and look, and what can be added to a series, is drawn the same once it's saved and opened again.
#[test]
fn every_kind_of_chart_is_the_same_after_saving() {
    let rows =
        ["Day Volume Open High Low Close", "Mon 900 20 25 18 24", "Tue 1500 24 26 21 22", "Wed 700 22 29 22 28", "Thu 800 28 30 25 26"];
    let look = |variant| ChartPatch { variant: Some(variant), ..Default::default() };
    let plot = |index, kind, second| one_series(index, SeriesPatch { kind, second, ..Default::default() });
    let line = |kind, order| Trendline { kind, order, equation: true, r_squared: true, ..Default::default() };
    let bars = |x, amount| ErrorBars { x, amount, value: 2.0, caps: true, ..Default::default() };
    let fit = |trends: Vec<Trendline>, errors: Vec<ErrorBars>| {
        one_series(0, SeriesPatch { trends: Some(trends), errors: Some(errors), ..Default::default() })
    };
    let forward = Trendline { forward: Some(2.0), backward: Some(0.5), name: Some("Ahead".into()), ..line(TrendKind::Linear, None) };
    let cells = ErrorBars { plus: Some("C2:C5".into()), minus: Some("Sheet1!$C$2".into()), ..bars(false, ErrorAmount::Custom) };
    use ChartKind::*;
    let cases: Vec<(&str, ChartKind, Vec<ChartPatch>, &str)> = vec![
        ("A1:C5", Radar, vec![], "<c:radarStyle val=\"marker\"/>"),
        ("A1:C5", Radar, vec![look(ChartVariant::Markers)], "<c:symbol val=\"circle\"/>"),
        ("A1:C5", Radar, vec![look(ChartVariant::Filled)], "<c:radarStyle val=\"filled\"/>"),
        ("A1:E5", Surface, vec![], "<c:serAx>"),
        ("A1:E5", Surface, vec![look(ChartVariant::Wireframe)], "<c:wireframe val=\"1\"/>"),
        ("A1:E5", Surface, vec![look(ChartVariant::Contour)], "<c:surfaceChart>"),
        ("A1:E5", Surface, vec![look(ChartVariant::WireContour)], "<c:rotX val=\"90\"/>"),
        ("B1:D5", Bubble, vec![], "<c:bubbleSize>"),
        ("B1:D5", Bubble, vec![look(ChartVariant::Shaded)], "<c:bubble3D val=\"1\"/>"),
        ("A1:B5", Pie, vec![look(ChartVariant::PieOfPie)], "<c:ofPieType val=\"pie\"/>"),
        ("A1:B5", Pie, vec![look(ChartVariant::BarOfPie)], "<c:serLines>"),
        ("A1:F5", Stock, vec![], "</c:barChart><c:stockChart>"),
        ("A1:E5", Stock, vec![], "<c:upDownBars>"),
        ("A1:E5", Stock, vec![ChartPatch { volume: Some(true), ..Default::default() }], "</c:barChart><c:stockChart>"),
        ("A1:D5", Stock, vec![], "<c:hiLowLines>"),
        ("A1:D5", Column, vec![plot(2, Some(Line), Some(true)), plot(0, Some(Area), None)], "<c:crosses val=\"max\"/>"),
        ("A1:D5", Column, vec![plot(1, Some(Scatter), Some(true))], "<c:scatterChart>"),
        ("A1:D5", Bar, vec![plot(2, None, Some(true))], "<c:axPos val=\"t\"/>"),
        (
            "A1:C5",
            Column,
            vec![fit(vec![forward, line(TrendKind::MovingAverage, Some(3))], vec![bars(false, ErrorAmount::Percent)])],
            "<c:period val=\"3\"/>",
        ),
        ("A1:B5", Line, vec![fit(vec![line(TrendKind::Polynomial, Some(3))], vec![cells.clone()])], "<c:f>Sheet1!$C$2:$C$5</c:f>"),
        (
            "B1:C5",
            Scatter,
            vec![fit(
                vec![line(TrendKind::Power, None)],
                vec![bars(true, ErrorAmount::Deviation), bars(false, ErrorAmount::StandardError)],
            )],
            "<c:errDir val=\"x\"/>",
        ),
    ];
    for (cells, kind, patches, written) in cases {
        let mut v = filled(&rows);
        v.add_chart(0, range(cells), kind).unwrap();
        for p in &patches {
            assert!(v.set_chart(0, 0, p), "{kind:?} {p:?}");
        }
        let shown = drawn(&mut v);
        let bytes = v.save().unwrap();
        let xml = part(&bytes, "xl/charts/chart1.xml").unwrap();
        assert!(xml.contains(written), "{written} in {xml}");
        let mut back = SheetsView::open(&bytes, "book.xlsx").unwrap();
        assert_eq!(drawn(&mut back), shown, "{kind:?} {cells}\n{xml}");
        for _ in &patches {
            v.undo();
        }
        assert_eq!(v.charts(0)[0].series.iter().map(|s| s.trends.len() + s.errors.len()).sum::<usize>(), 0);
    }
    // Saved with an opening price, and then with volume in its place: the bars go, and a tick shows the close.
    let mut v = filled(&rows);
    v.add_chart(0, range("A1:E5"), Stock).unwrap();
    let mut v = SheetsView::open(&v.save().unwrap(), "book.xlsx").unwrap();
    assert!(v.set_chart(0, 0, &ChartPatch { volume: Some(true), ..Default::default() }));
    let xml = part(&v.save().unwrap(), "xl/charts/chart1.xml").unwrap();
    assert!(!xml.contains("upDownBars") && xml.contains("<c:symbol val=\"dot\"/>"), "{xml}");
    // What a kind needs isn't there, so the chart stays as it was.
    let mut v = filled(&rows);
    assert_eq!(v.add_chart(0, range("A1:C5"), Stock), None);
    v.add_chart(0, range("A1:B5"), Column).unwrap();
    for kind in [Stock, Bubble, Surface] {
        assert!(!v.set_chart(0, 0, &ChartPatch { kind: Some(kind), ..Default::default() }), "{kind:?}");
    }
    assert!(!v.set_chart(0, 0, &ChartPatch { combine: true, ..Default::default() }));
    assert_eq!(v.sheets()[0].charts[0].kind, Column);
}

/// A chart from Excel keeps the look of what isn't changed: here with another kind, axis, trendlines or error bars.
#[test]
fn changing_a_series_keeps_the_rest_of_the_file() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let name = "xl/charts/chart1.xml";
    let bytes = v.save().unwrap();
    let axis = "<c:catAx><c:axId val=\"3\"/><c:scaling/><c:delete val=\"1\"/><c:axPos val=\"b\"/><c:crossAx val=\"4\"/></c:catAx>";
    let dashes = |dash: &str| {
        format!(
            "<c:spPr><a:ln w=\"12700\"><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill><a:prstDash val=\"{dash}\"/></a:ln></c:spPr>"
        )
    };
    let trend = |dash: &str, kind: &str| {
        format!("<c:trendline>{}<c:trendlineType val=\"{kind}\"/><c:dispRSqr val=\"0\"/><c:dispEq val=\"0\"/></c:trendline>", dashes(dash))
    };
    let errors = "<c:errBars><c:errBarType val=\"both\"/><c:errValType val=\"cust\"/><c:noEndCap val=\"1\"/><c:plus><c:numRef><c:f>Sheet1!$C$2:$C$4</c:f></c:numRef></c:plus></c:errBars>";
    let columns = format!(
        "<c:spPr><a:solidFill><a:srgbClr val=\"00AA00\"/></a:solidFill></c:spPr>{}{}{errors}<c:cat>",
        trend("lgDash", "linear"),
        trend("sysDash", "log")
    );
    let xml = with_a_line(&part(&bytes, name).unwrap(), axis).replacen("<c:cat>", &columns, 1).replacen(
        "<c:gapWidth val=\"150\"/>",
        "<c:gapWidth val=\"40\"/>",
        1,
    );
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace(name, xml.clone().into_bytes()).unwrap();
    let file = pkg.to_bytes().unwrap();
    let open = || SheetsView::open(&file, "book.xlsx").unwrap();

    let mut v = open();
    let c = &v.charts(0)[0];
    assert_eq!((c.series[0].plot.second, c.series[1].plot.kind, c.series[1].plot.second), (false, ChartKind::Line, true));
    assert_eq!(c.series[0].trends.iter().map(|t| t.look.dash.as_deref().unwrap()).collect::<Vec<_>>(), ["lgDash", "sysDash"]);
    assert_eq!(c.series[0].errors[0].ends[2], Some((0.0, 7.0)), "from the cells, up alone");
    assert_eq!(part(&v.save().unwrap(), name).as_ref(), Some(&xml), "opening it changes nothing");

    // Without its first trendline, the second keeps its own look, and nothing else is written anew.
    let kept: Vec<Trendline> = v.sheets()[0].charts[0].series[0].trends[1..].to_vec();
    assert!(v.set_chart(0, 0, &one_series(0, SeriesPatch { trends: Some(kept), ..Default::default() })));
    let saved = part(&v.save().unwrap(), name).unwrap();
    assert!(!saved.contains("lgDash") && saved.contains("sysDash"), "{saved}");
    let bare = |xml: &str| {
        let (from, to) = (xml.find("<c:trendline>").unwrap(), xml.rfind("</c:errBars>").unwrap());
        format!("{}{}", &xml[..from], &xml[to..])
    };
    assert_eq!(bare(&saved), bare(&xml));

    // On the first axes and as an area, a line leaves the columns' part as it was. Its old axes go.
    let mut v = open();
    let to_area = SeriesPatch { kind: Some(ChartKind::Area), second: Some(false), ..Default::default() };
    assert!(v.set_chart(0, 0, &one_series(1, to_area)));
    let shown = drawn(&mut v);
    let bytes = v.save().unwrap();
    let saved = part(&bytes, name).unwrap();
    let group = |xml: &str| {
        xml[xml.find("<c:barChart>").unwrap()..xml.find("</c:barChart>").unwrap()].split("<c:errBars>").next().unwrap().to_string()
    };
    assert_eq!(group(&saved), group(&xml));
    assert!(
        saved.contains("<c:gapWidth val=\"40\"/>") && saved.contains("<c:areaChart>") && saved.matches("<c:valAx>").count() == 1,
        "{saved}"
    );
    assert_eq!(drawn(&mut SheetsView::open(&bytes, "book.xlsx").unwrap()), shown);
    v.undo();
    assert_eq!(part(&v.save().unwrap(), name).as_ref(), Some(&xml));

    // The amounts of error bars follow their cells.
    v.shift_rows(0, 0, 2);
    assert_eq!(v.sheets()[0].charts[0].series[0].errors[0].plus.as_deref(), Some("Sheet1!$C$4:$C$6"));
    assert!(part(&v.save().unwrap(), name).unwrap().contains("<c:plus><c:numRef><c:f>Sheet1!$C$4:$C$6</c:f>"));
}

/// A chart leaves out what's in hidden rows and columns, unless its file says to plot it.
#[test]
fn hidden_rows_and_columns_leave_a_chart() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    v.toggle_filter(0, range("A1:C4")).unwrap();
    let filter = |v: &mut SheetsView, off: &[&str]| {
        let off: Vec<String> = off.iter().map(|s| s.to_string()).collect();
        v.set_filter(0, CellRef::new(0, 0), &off, None).unwrap();
    };
    let shown = |v: &mut SheetsView| {
        let c = v.charts(0).remove(0);
        (c.categories, c.series.into_iter().map(|s| s.values.into_iter().flatten().collect()).collect::<Vec<Vec<f64>>>())
    };
    let all = (["Jan", "Feb", "Mar"].map(String::from).to_vec(), vec![vec![10.0, 12.0, 9.0], vec![4.0, 5.0, 7.0]]);
    let two = (["Jan", "Mar"].map(String::from).to_vec(), vec![vec![10.0, 9.0], vec![4.0, 7.0]]);
    filter(&mut v, &["Feb"]);
    assert_eq!(shown(&mut v), two);
    let bytes = v.save().unwrap();
    filter(&mut v, &[]);
    assert_eq!(shown(&mut v), all);

    // The labels and colors of the points left stay theirs, and percents are of what's left.
    let (name, sheet) = ("xl/charts/chart1.xml", "xl/worksheets/sheet1.xml");
    let mut pkg = Package::read(&bytes).unwrap();
    let look = "<c:dPt><c:idx val=\"2\"/><c:spPr><a:solidFill><a:srgbClr val=\"00FF00\"/></a:solidFill></c:spPr></c:dPt><c:dLbls><c:showCatName val=\"1\"/><c:showPercent val=\"1\"/></c:dLbls><c:cat>";
    let xml = part(&bytes, name).unwrap().replacen("<c:cat>", look, 1);
    pkg.replace(name, xml.clone().into_bytes()).unwrap();
    let mut open = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    assert_eq!(shown(&mut open), two);
    let look = open.charts(0)[0].series[0].look.clone().unwrap();
    assert_eq!(look.points, [(1, "#00ff00".to_string())]);
    assert_eq!(look.labels.iter().map(|l| (l.0, l.1.as_str())).collect::<Vec<_>>(), [(0, "Jan, 53%"), (1, "Mar, 47%")]);

    pkg.replace(name, xml.replace("<c:plotVisOnly val=\"1\"/>", "<c:plotVisOnly val=\"0\"/>").into_bytes()).unwrap();
    assert_eq!(shown(&mut SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap()), all);

    // A hidden column takes its series with it.
    pkg.replace(name, xml.into_bytes()).unwrap();
    let cols = "<cols><col min=\"2\" max=\"2\" width=\"9\" hidden=\"1\"/></cols><sheetData>";
    pkg.replace(sheet, part(&bytes, sheet).unwrap().replacen("<sheetData>", cols, 1).into_bytes()).unwrap();
    let mut open = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    assert_eq!(open.charts(0)[0].series.iter().map(|s| s.hidden).collect::<Vec<_>>(), [true, false]);

    // The names of the points stay when the first series goes, also those on two levels.
    let levels = part(&pkg.to_bytes().unwrap(), name).unwrap().replace("$A$2:$A$4", "$A$2:$B$4").replace("$B$2:$B$4<", "$C$2:$C$4<");
    let shown = "<cols><col min=\"3\" max=\"3\" width=\"9\" hidden=\"1\"/></cols><sheetData>";
    pkg.replace(name, levels.into_bytes()).unwrap();
    pkg.replace(sheet, part(&bytes, sheet).unwrap().replacen("<sheetData>", shown, 1).into_bytes()).unwrap();
    let c = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap().charts(0).remove(0);
    assert_eq!((c.categories, c.above.len(), c.series[0].hidden), (vec!["10".to_string(), "9".to_string()], 2, true));
}

#[test]
fn a_date_axis_from_a_file_spaces_points_by_date() {
    let mut v = SheetsView::blank(Kind::Sheets);
    // Newest first, and a row for a date still to come.
    for (at, text) in ["Day", "3/1/2024", "1/8/2024", "1/1/2024"].iter().enumerate() {
        v.set_input(0, CellRef::new(at as u32, 0), text);
        v.set_input(0, CellRef::new(at as u32, 1), ["Sales", "3", "2", "1"][at]);
    }
    v.add_chart(0, range("A1:B4"), ChartKind::Line).unwrap();
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    let xml = part(&bytes, name).unwrap().replace("c:catAx>", "c:dateAx>").replace("$4</c:f>", "$5</c:f>");
    assert!(xml.contains("<c:dateAx>") && xml.contains("$A$5"), "{xml}");
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace(name, xml.clone().into_bytes()).unwrap();

    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    let dates = v.charts(0)[0].dates.clone().unwrap();
    assert_eq!((dates.at, dates.places), (vec![Some(60.0), Some(7.0), Some(0.0), None], 61.0));
    assert_eq!(dates.labels[0], (0.0, v.charts(0)[0].categories[2].clone()));

    // An axis in months that ends in January, set by its first day, still shows all of January.
    let months = "<c:baseTimeUnit val=\"months\"/></c:dateAx>";
    let xml = xml.replace("</c:dateAx>", months).replacen("<c:scaling>", "<c:scaling><c:max val=\"45292\"/>", 1);
    pkg.replace(name, xml.into_bytes()).unwrap();
    let mut limited = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    let c = &limited.charts(0)[0];
    assert_eq!(c.series[0].values, [Some(2.0), Some(1.0), None]);
    assert_eq!(c.dates.as_ref().map(|d| (d.at.clone(), d.places)), Some((vec![Some(0.0), Some(0.0), None], 1.0)));

    // A value without a date has no place on it, so the points go back to being evenly apart.
    v.set_input(0, CellRef::new(4, 1), "4");
    assert!(v.charts(0)[0].dates.is_none());
}

/// A column chart's part with its last series as a line, on a second pair of axes.
fn with_a_line(xml: &str, category_axis: &str) -> String {
    let xml = xml.replace("<c:invertIfNegative val=\"0\"/>", "");
    let (at, end) = (xml.rfind("<c:ser>").unwrap(), xml.rfind("</c:ser>").unwrap() + "</c:ser>".len());
    let line = &xml[at..end];
    let line = format!(
        "</c:barChart><c:lineChart><c:grouping val=\"standard\"/>{line}<c:marker val=\"1\"/><c:axId val=\"3\"/><c:axId val=\"4\"/></c:lineChart>"
    );
    let axes = format!(
        "<c:valAx><c:axId val=\"4\"/><c:scaling><c:max val=\"8\"/><c:min val=\"2\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"r\"/><c:crossAx val=\"3\"/></c:valAx>{category_axis}</c:plotArea>"
    );
    let xml = format!("{}{}", &xml[..at], &xml[end..]).replacen("</c:barChart>", &line, 1).replacen("</c:plotArea>", &axes, 1);
    assert!(xml.contains("<c:lineChart>") && xml.contains("<c:max val=\"8\"/>"));
    xml
}

#[test]
fn a_series_takes_another_color_and_the_rest_of_its_chart_stays() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    let axis = "<c:catAx><c:axId val=\"3\"/><c:scaling/><c:delete val=\"1\"/><c:axPos val=\"b\"/><c:crossAx val=\"4\"/></c:catAx>";
    let plain = with_a_line(&part(&bytes, name).unwrap(), axis);
    let solid = |c: &str| format!("<a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill>");
    let (red, white, green) = (solid("FF0000"), solid("FFFFFF"), solid("00AA00"));
    let accent = "<a:solidFill><a:schemeClr val=\"accent2\"><a:lumMod val=\"50000\"/></a:schemeClr></a:solidFill>";
    let look = |columns: &str, line: &str| {
        let mut parts = plain.split("<c:cat>");
        let [head, middle, tail] = [(); 3].map(|_| parts.next().unwrap());
        format!("{head}{columns}<c:cat>{middle}{line}<c:cat>{tail}")
    };
    let shape = |inner: &str| format!("<c:spPr>{inner}</c:spPr>");
    let mark = |inner: &str| format!("<c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/>{inner}</c:marker>");
    let label = "<c:dLbls><c:showVal val=\"1\"/></c:dLbls>";
    let point = |inner: &str| format!("<c:dPt><c:idx val=\"1\"/>{}</c:dPt>", shape(inner));
    let dashed = |fill: &str| shape(&format!("<a:ln w=\"19050\">{fill}<a:prstDash val=\"dash\"/></a:ln>"));

    // Another color takes the place of the one a series has, wherever that is, and what's in others stays.
    let had = look(
        &format!("{}{label}", shape(&format!("{accent}<a:ln>{white}</a:ln>"))),
        &format!("{}{}", dashed(&red), mark(&shape(&format!("{red}<a:ln>{white}</a:ln>")))),
    );
    let will = look(
        &format!("{}{label}", shape(&format!("{green}<a:ln>{white}</a:ln>"))),
        &format!("{}{}", dashed(&green), mark(&shape(&format!("{green}<a:ln>{white}</a:ln>")))),
    );
    // Without a fill, a column is its outline. Without a line, its markers are the series.
    let outlined = look(&shape(&format!("<a:noFill/><a:ln>{red}</a:ln>")), &format!("{}{}", dashed("<a:noFill/>"), mark(&shape(&red))));
    let will_outlined =
        look(&shape(&format!("<a:noFill/><a:ln>{green}</a:ln>")), &format!("{}{}", dashed("<a:noFill/>"), mark(&shape(&green))));
    // A point in a color of its own takes the series', and one that's hidden stays so.
    let points = look(&format!("{}{}", shape(&red), point(accent)), &dashed(&red));
    let will_points = look(&format!("{}{}", shape(&green), point(&green)), &dashed(&green));
    let hidden = look(&point("<a:noFill/>"), &mark(""));
    let all_green = format!("<a:ln>{green}</a:ln>");
    let will_hidden = look(
        &format!("{}{}", shape(&green), point("<a:noFill/>")),
        &format!("{}{}", shape(&all_green), mark(&shape(&format!("{green}{all_green}")))),
    );

    let mut pkg = Package::read(&bytes).unwrap();
    let show = |v: &mut SheetsView| serde_json::to_value(&v.charts(0)[0]).unwrap();
    for (had, will) in [
        (&had, Some(&will)),
        (&outlined, Some(&will_outlined)),
        (&points, Some(&will_points)),
        (&hidden, Some(&will_hidden)),
        (&plain, None),
    ] {
        pkg.replace(name, had.clone().into_bytes()).unwrap();
        let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
        let before = show(&mut v);
        for color in ["00AA00", ""] {
            let colors = Some(vec![Some(color.to_string()); 2]);
            v.set_chart(0, 0, &ChartPatch { colors, ..Default::default() });
            let shown = show(&mut v);
            assert_eq!((&shown["groups"], shown["legend"].as_str()), (&before["groups"], before["legend"].as_str()));
            assert_eq!(shown["series"][1]["look"]["dash"], before["series"][1]["look"]["dash"]);
            assert_eq!(shown["series"][0]["look"]["labels"], before["series"][0]["look"]["labels"]);
            let want = if color.is_empty() { serde_json::Value::Null } else { "#00AA00".into() };
            assert_eq!([&shown["series"][0]["color"], &shown["series"][1]["color"]], [&want; 2]);
            let saved = v.save().unwrap();
            let xml = part(&saved, name).unwrap();
            assert_eq!(show(&mut SheetsView::open(&saved, "book.xlsx").unwrap()), shown, "opened again\n{xml}");
            if let Some(will) = will.filter(|_| !color.is_empty()) {
                assert_eq!(&xml, will);
            }
            assert_eq!(xml.contains("00AA00"), !color.is_empty(), "{xml}");
        }
        v.undo();
        v.undo();
        assert_eq!(part(&v.save().unwrap(), name).as_ref(), Some(had));
    }
}

/// A pie of the file's that's split its own way stays so while its title, data and colors change, until it's made another.
#[test]
fn a_split_pie_keeps_how_its_file_splits_it() {
    let rows = ["Kind Sold", "a 40", "b 5", "c 30", "d 15", "e 10"];
    let mut v = filled(&rows);
    v.add_chart(0, range("A1:B6"), ChartKind::Pie).unwrap();
    assert!(v.charts(0)[0].groups.is_none());
    v.set_chart(0, 0, &ChartPatch { variant: Some(ChartVariant::PieOfPie), ..Default::default() });
    let name = "xl/charts/chart1.xml";
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    let own = r#"<c:gapWidth val="40"/><c:splitType val="cust"/><c:custSplit><c:secondPiePt val="1"/><c:secondPiePt val="3"/></c:custSplit><c:secondPieSize val="50"/>"#;
    let labels = r#"<c:dLbls><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="1"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls>"#;
    let to = format!("{labels}{own}");
    let from = r#"<c:gapWidth val="100"/><c:secondPieSize val="75"/>"#;
    assert!(xml.contains(from), "{xml}");
    pkg.replace(name, xml.replace(from, &to).into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    let split = |v: &mut SheetsView| {
        let c = &v.charts(0)[0];
        let pie = c.groups.as_ref()?[0].split.clone()?;
        Some((c.variant, pie.second, pie.half.0, c.series[0].look.as_ref()?.other.clone()?.0))
    };
    assert_eq!(split(&mut v), Some((ChartVariant::PieOfPie, vec![1, 3], 0.5, "Other, 20".into())));
    v.set_input(0, CellRef::new(2, 1), "25");
    assert_eq!(split(&mut v).unwrap().3, "Other, 40");
    v.set_chart(0, 0, &ChartPatch { title: Some("Sold".into()), range: Some("A1:B5".into()), ..Default::default() });
    let xml = part(&v.save().unwrap(), name).unwrap();
    assert!(xml.contains(own) && xml.contains(">Sold<") && xml.contains("Sheet1!$B$2:$B$5"), "{xml}");
    v.set_chart(0, 0, &ChartPatch { variant: Some(ChartVariant::Plain), ..Default::default() });
    let xml = part(&v.save().unwrap(), name).unwrap();
    assert!(xml.contains("<c:pieChart>") && !xml.contains("splitType"), "{xml}");
    assert!(v.undo());
    assert!(part(&v.save().unwrap(), name).unwrap().contains(own));
}

/// One of a file's becomes the other kind, and a pie in 3-D one of them. What its label says goes by the rows that show.
#[test]
fn a_files_pie_changes_to_and_between_split_ones() {
    let name = "xl/charts/chart1.xml";
    let look = |variant| ChartPatch { variant: Some(variant), ..Default::default() };
    let mut v = filled(&["Kind Sold More", "a 40 7", "b 5 7", "c 30 7", "d 15 7", "e 10 7"]);
    v.add_chart(0, range("A1:B6"), ChartKind::Pie).unwrap();
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    let solid = xml.replace("c:pieChart>", "c:pie3DChart>").replace(r#"<c:firstSliceAng val="0"/>"#, "");
    pkg.replace(name, solid.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    for (variant, kind) in [(ChartVariant::PieOfPie, "pie"), (ChartVariant::BarOfPie, "bar"), (ChartVariant::PieOfPie, "pie")] {
        assert!(v.set_chart(0, 0, &look(variant)));
        let bytes = v.save().unwrap();
        let xml = part(&bytes, name).unwrap();
        let own = format!(r#"<c:ofPieChart><c:ofPieType val="{kind}"/><c:varyColors"#);
        assert!(xml.contains(&own) && !xml.contains("pie3DChart") && xml.matches("ofPieType").count() == 1, "{xml}");
        v = SheetsView::open(&bytes, "book.xlsx").unwrap();
        assert_eq!(v.charts(0)[0].variant, variant);
    }
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    let labels = r#"<c:dLbls><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="1"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls>"#;
    pkg.replace(name, xml.replacen("<c:gapWidth", &format!("{labels}<c:gapWidth"), 1).into_bytes()).unwrap();
    let shows = |v: &mut SheetsView, series: usize| {
        let c = &v.charts(0)[0];
        let other = c.series[series].look.as_ref().unwrap().other.as_ref().unwrap().0.clone();
        (c.groups.as_ref().unwrap()[0].split.as_ref().unwrap().second.clone(), other)
    };
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    v.hide_lines(0, true, 4..=4, true).unwrap();
    assert_eq!(shows(&mut v, 0), (vec![2, 3], "Other, 40".into()));
    // The points a file picks stay the ones it picked, and with the first series hidden it's the next one's pie.
    let xml = String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<c:ser>").unwrap(), xml.find("</c:ser>").unwrap() + "</c:ser>".len());
    let next =
        xml[from..to].replace("$B$", "$C$").replace(r#"<c:idx val="0"/><c:order val="0"/>"#, r#"<c:idx val="1"/><c:order val="1"/>"#);
    let own = r#"<c:splitType val="cust"/><c:custSplit><c:secondPiePt val="2"/></c:custSplit>"#;
    let xml = format!("{}{next}{}", &xml[..to], &xml[to..]);
    let split = xml.find("<c:splitType").map(|at| at..at + xml[at..].find("/>").unwrap() + 2);
    let gap = xml.find("<c:gapWidth").map(|at| at + xml[at..].find("/>").unwrap() + 2).unwrap();
    let xml = match split {
        Some(at) => format!("{}{own}{}", &xml[..at.start], &xml[at.end..]),
        None => format!("{}{own}{}", &xml[..gap], &xml[gap..]),
    };
    pkg.replace(name, xml.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    v.hide_lines(0, true, 2..=2, true).unwrap();
    assert_eq!(shows(&mut v, 0), (vec![1], "Other, 30".into()));
    v.hide_lines(0, false, 1..=1, true).unwrap();
    assert_eq!(shows(&mut v, 1), (vec![1], "Other, 7".into()));
}
