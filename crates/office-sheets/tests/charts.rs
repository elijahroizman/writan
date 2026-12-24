//! Charts: made from cells, saved as Excel chart parts, read back, moved, changed and deleted.

use office_core::model::{CellRef, ChartKind, LegendPosition, Range, Value};
use office_core::opc::Package;
use office_core::xml::{ns, Element, Node};
use office_core::Kind;
use office_sheets::view::{ChartPatch, SheetsView};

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
fn poi_monthly_budget_structured_reference_selectors() {
    let mut pkg = Package::read(include_bytes!("poi-simple-monthly-budget.xlsx")).unwrap();
    let table = "xl/tables/table1.xml";
    let mut xml = pkg.xml(table).unwrap();
    xml.root.set_attr("", "totalsRowCount", "1");
    xml.root.child_mut(ns::X, "tableColumns").unwrap().elements_mut().next().unwrap().set_attr("", "name", "A5]#");
    pkg.replace(table, xml.to_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "budget.xlsx").unwrap();
    let at = |s: &str| CellRef::parse(s).unwrap();
    let check = |v: &mut SheetsView, cell, formula, expected| {
        v.set_input(0, at(cell), formula);
        assert_eq!(v.sheets()[0].value(at(cell)), &expected, "{formula}");
    };
    for (cell, formula, expected) in [
        ("K4", "=SUM(TBLincome)", 3500.0),
        ("K5", "=SUM(tblIncome[[#All],[Amount]])", 3750.0),
        ("K6", "=SUM(tblIncome[[#Data],[A5']'#]:[Amount]])", 3500.0),
        ("K7", "=SUM(tblIncome[[#Totals],[Amount]])", 250.0),
        ("K8", "=SUM(tblIncome[[#Data],[#Totals],[Amount]])", 3750.0),
        ("K9", "=SUM(tblIncome[Amount] C6:C7)", 1000.0),
    ] {
        check(&mut v, cell, formula, Value::Number(expected));
    }
    check(&mut v, "K10", "=tblIncome[@[Amount]]", Value::Error("#VALUE!".into()));
    check(&mut v, "K11", "=tblIncome[[#Headers],[Amount]]", Value::Text("Amount".into()));
    check(&mut v, "B5", "=[@Amount]", Value::Number(2500.0));
    check(&mut v, "B6", "=tblIncome[[#This Row],[Amount]]", Value::Number(1000.0));
    v.shift_rows(0, at("C5").row, 1);
    assert_eq!(
        v.sheets()[0].cell(at("K7")).unwrap().formula.as_deref().map(String::as_str),
        Some("SUM(tblIncome[[#Data],[A5']'#]:[Amount]])")
    );
    assert_eq!(v.sheets()[0].value(at("B6")), &Value::Number(2500.0));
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
fn axis_titles_read_and_write() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    v.set_chart(0, 0, &ChartPatch { cat_title: Some("Month".into()), val_title: Some("Sales ($)".into()), ..Default::default() });
    let shown = v.charts(0);
    assert_eq!(shown[0].cat_title.as_deref(), Some("Month"));
    assert_eq!(shown[0].val_title.as_deref(), Some("Sales ($)"));

    // Written: each axis carries its title, the vertical one turned.
    let bytes = v.save().unwrap();
    let xml = part(&bytes, "xl/charts/chart1.xml").unwrap();
    assert!(xml.contains("<c:catAx>") && xml.contains(">Month<") && xml.contains(">Sales ($)<"), "{xml}");
    let at = |s: &str| xml.find(s).unwrap_or(usize::MAX);
    assert!(at("<c:catAx>") < at(">Month<") && at(">Month<") < at("<c:valAx>") && at("<c:valAx>") < at(">Sales ($)<"), "{xml}");
    assert_eq!(xml.matches("rot=\"-5400000\"").count(), 1, "{xml}");
    assert!(at("<c:valAx>") < at("rot=\"-5400000\"") && at("rot=\"-5400000\"") < at(">Sales ($)<"), "{xml}");

    // Read back: the same titles, and an untouched save keeps the part byte for byte.
    let mut back = SheetsView::open(&bytes, "book.xlsx").unwrap();
    let c = &back.sheets()[0].charts[0];
    assert_eq!(c.cat_title.as_deref(), Some("Month"));
    assert_eq!(c.val_title.as_deref(), Some("Sales ($)"));
    assert!(c.untouched());
    let again = back.save().unwrap();
    assert_eq!(part(&again, "xl/charts/chart1.xml"), Some(xml.clone()));

    // A group that lists its value axis first still reads each title by its axis' kind.
    let mut pkg = Package::read(&bytes).unwrap();
    let chart = "xl/charts/chart1.xml";
    let xml = String::from_utf8(pkg.part(chart).unwrap().to_vec()).unwrap();
    let swapped =
        xml.replacen("<c:axId val=\"500000001\"/><c:axId val=\"500000002\"/>", "<c:axId val=\"500000002\"/><c:axId val=\"500000001\"/>", 1);
    assert_ne!(swapped, xml);
    pkg.replace(chart, swapped.into_bytes()).unwrap();
    let mut back = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    let c = &back.sheets()[0].charts[0];
    assert_eq!(c.cat_title.as_deref(), Some("Month"));
    assert_eq!(c.val_title.as_deref(), Some("Sales ($)"));

    // A bar chart's axes swap sides: the value title lies along the bottom.
    back.set_chart(0, 0, &ChartPatch { kind: Some(ChartKind::Bar), ..Default::default() });
    let xml = part(&back.save().unwrap(), "xl/charts/chart1.xml").unwrap();
    assert!(xml.contains(">Month<") && xml.contains(">Sales ($)<"), "{xml}");
    let at = |s: &str| xml.find(s).unwrap_or(usize::MAX);
    assert!(at("<c:catAx>") < at("rot=\"-5400000\"") && at("rot=\"-5400000\"") < at(">Month<"), "{xml}");
    assert!(at("<c:valAx>") < at(">Sales ($)<"), "{xml}");

    // A scatter chart's x axis is a valAx too; its title still reads back as the category one.
    back.set_chart(0, 0, &ChartPatch { kind: Some(ChartKind::Scatter), ..Default::default() });
    let bytes = back.save().unwrap();
    let xml = part(&bytes, "xl/charts/chart1.xml").unwrap();
    assert!(!xml.contains("<c:catAx>"), "{xml}");
    let back = SheetsView::open(&bytes, "book.xlsx").unwrap();
    let c = &back.sheets()[0].charts[0];
    assert_eq!(c.cat_title.as_deref(), Some("Month"), "{xml}");
    assert_eq!(c.val_title.as_deref(), Some("Sales ($)"), "{xml}");

    // Empty clears a title.
    let mut back = SheetsView::open(&bytes, "book.xlsx").unwrap();
    back.set_chart(0, 0, &ChartPatch { cat_title: Some(String::new()), ..Default::default() });
    assert_eq!(back.charts(0)[0].cat_title, None);
    let xml = part(&back.save().unwrap(), "xl/charts/chart1.xml").unwrap();
    assert!(!xml.contains(">Month<"), "{xml}");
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

/// A workbook from another app with charts (set CHART_SAMPLES to a folder of .xlsx files).
#[test]
fn other_apps_charts_survive() {
    let Ok(dir) = std::env::var("CHART_SAMPLES") else { return };
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "xlsx") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let mut v = SheetsView::open(&bytes, "x.xlsx").unwrap();
        let count: usize = v.sheets().iter().map(|s| s.charts.len()).sum();
        eprintln!("{}: {count} charts", path.display());
        for (i, s) in v.sheets().to_vec().iter().enumerate() {
            for c in v.charts(i) {
                eprintln!(
                    "  {} {:?} {:?} {} series, {} categories, {:?}",
                    s.name,
                    c.kind,
                    c.title,
                    c.series.len(),
                    c.categories.len(),
                    c.range
                );
            }
        }
        let pkg = Package::read(&bytes).unwrap();
        let charts: Vec<String> = pkg.part_names().filter(|n| n.starts_with("xl/charts/chart")).map(str::to_string).collect();
        let saved = v.save().unwrap();
        for c in &charts {
            assert_eq!(part(&saved, c), part(&bytes, c), "{c} changed on an unchanged save");
        }
        // Move every chart: parts stay, the file reads back with as many charts.
        for i in 0..v.sheets().len() {
            for (k, c) in v.charts(i).iter().enumerate() {
                v.move_chart(i, k, c.x + 20.0, c.y + 20.0, c.w, c.h);
            }
        }
        let saved = v.save().unwrap();
        let back = SheetsView::open(&saved, "x.xlsx").unwrap();
        assert_eq!(back.sheets().iter().map(|s| s.charts.len()).sum::<usize>(), count);
        // Change every chart's title: written fresh, still read back.
        for i in 0..v.sheets().len() {
            for k in 0..v.sheets()[i].charts.len() {
                v.set_chart(i, k, &ChartPatch { title: Some(format!("T{k}")), ..Default::default() });
            }
        }
        let saved = v.save().unwrap();
        let back = SheetsView::open(&saved, "x.xlsx").unwrap();
        assert_eq!(back.sheets().iter().map(|s| s.charts.len()).sum::<usize>(), count);
        std::fs::write(format!("/tmp/chart-samples/out-{}", path.file_name().unwrap().to_string_lossy()), &saved).ok();
    }
}

/// Writes a workbook with one chart of every kind into CHART_OUT, for checking in other apps.
#[test]
fn every_kind_for_other_apps() {
    let Ok(dir) = std::env::var("CHART_OUT") else { return };
    let mut v = book();
    let kinds =
        [ChartKind::Column, ChartKind::Bar, ChartKind::Line, ChartKind::Area, ChartKind::Pie, ChartKind::Doughnut, ChartKind::Scatter];
    for (i, k) in kinds.iter().enumerate() {
        let index = v.add_chart(0, range("A1:C4"), *k).unwrap();
        v.move_chart(0, index, 300.0 + (i % 2) as f64 * 500.0, (i / 2) as f64 * 320.0, 480.0, 300.0);
    }
    v.set_chart(
        0,
        0,
        &ChartPatch {
            grouping: Some(office_core::model::ChartGrouping::Stacked),
            title: Some("Stacked & <titled>".into()),
            cat_title: Some("Month".into()),
            val_title: Some("Amount".into()),
            color: Some((1, "AA3355".into())),
            ..Default::default()
        },
    );
    std::fs::write(format!("{dir}/every-kind.xlsx"), v.save().unwrap()).unwrap();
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

/// A chart on one sheet drawing another sheet's cells follows rows inserted there, and undo puts
/// it back.
#[test]
fn charts_on_other_sheets_follow_inserted_rows() {
    let mut v = book();
    v.add_sheet();
    v.set_input(1, CellRef::new(0, 0), "1");
    v.add_chart(1, range("A1:A2"), ChartKind::Column).unwrap();
    v.set_chart(1, 0, &ChartPatch { range: Some("Sheet1!A1:C4".into()), ..Default::default() });
    let before = v.sheets()[1].charts[0].series[0].values.clone();
    assert_eq!(before, "Sheet1!$B$2:$B$4");
    v.shift_rows(0, 0, 1);
    assert_eq!(v.sheets()[1].charts[0].series[0].values, "Sheet1!$B$3:$B$5");
    assert_eq!(v.charts(1)[0].series[0].values, [Some(10.0), Some(12.0), Some(9.0)]);
    v.undo();
    assert_eq!(v.sheets()[1].charts[0].series[0].values, before);
}

/// Other apps anchor charts to one cell with a size; rows inserted above move it, in the file too.
#[test]
fn one_cell_anchors_move_with_rows() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let mut doc = pkg.xml("xl/drawings/drawing1.xml").unwrap();
    let a = doc.root.children.iter_mut().find_map(|n| if let Node::Element(e) = n { Some(e) } else { None }).unwrap();
    a.local = "oneCellAnchor".into();
    a.remove_attr("", "editAs");
    a.remove_children(ns::XDR, "to");
    a.children.insert(1, Node::Element(Element::new(ns::XDR, "ext").with_attr("", "cx", "4572000").with_attr("", "cy", "2743200")));
    pkg.put_xml("xl/drawings/drawing1.xml", &doc, "application/vnd.openxmlformats-officedocument.drawing+xml");
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "a.xlsx").unwrap();
    let row = v.sheets()[0].charts[0].anchor.from.row;
    v.shift_rows(0, 0, 3);
    let back = SheetsView::open(&v.save().unwrap(), "a.xlsx").unwrap();
    assert_eq!(back.sheets()[0].charts[0].anchor.from.row, row + 3);
    assert_eq!(back.sheets()[0].charts[0].anchor.size, Some((4572000, 2743200)));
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

    // One of another kind is saved plain, so it's drawn plain.
    v.set_chart(0, 0, &ChartPatch { kind: Some(ChartKind::Line), ..Default::default() });
    assert!(v.charts(0)[0].groups.is_none());
}

/// Beside the chart, a legend lists a stack from the top down. The entries deleted from it stay deleted.
#[test]
fn a_moved_legend_lists_the_same_series() {
    let mut v = book();
    for (r, text) in ["Tax", "1", "2", "3"].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 3), text);
    }
    v.add_chart(0, range("A1:D4"), ChartKind::Column).unwrap();
    v.set_chart(0, 0, &ChartPatch { grouping: Some(office_core::model::ChartGrouping::Stacked), ..Default::default() });
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    let entry = "<c:legendPos val=\"b\"/><c:legendEntry><c:idx val=\"0\"/><c:delete val=\"1\"/></c:legendEntry>";
    let xml = part(&bytes, name).unwrap().replacen("<c:legendPos val=\"b\"/>", entry, 1);
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace(name, xml.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    assert_eq!(v.charts(0)[0].listed, Some(vec![1, 2]));
    v.set_chart(0, 0, &ChartPatch { legend: Some("right".into()), ..Default::default() });
    assert_eq!(v.charts(0)[0].listed, Some(vec![2, 1]));
    let mut back = SheetsView::open(&v.save().unwrap(), "book.xlsx").unwrap();
    assert_eq!(back.charts(0)[0].listed, Some(vec![2, 1]));
}

/// A title, error bars and labels can come from cells no series plots. They follow those too.
#[test]
fn a_charts_other_references_follow_moved_rows() {
    let mut v = book();
    v.set_input(0, CellRef::new(8, 0), "Linked");
    v.set_input(0, CellRef::new(9, 0), "2");
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    let title = "<c:chart><c:title><c:tx><c:strRef><c:f>Sheet1!$A$9</c:f><c:strCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>Linked</c:v></c:pt></c:strCache></c:strRef></c:tx></c:title><c:autoTitleDeleted val=\"0\"/>";
    let bars = "<c:errBars><c:errBarType val=\"plus\"/><c:errValType val=\"cust\"/><c:plus><c:numRef><c:f>Sheet1!$A$10</c:f></c:numRef></c:plus></c:errBars><c:cat>";
    let xml = part(&bytes, name).unwrap().replacen("<c:chart><c:autoTitleDeleted val=\"1\"/>", title, 1).replacen("<c:cat>", bars, 1);
    assert!(xml.contains("$A$9<") && xml.contains("$A$10<"));
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace(name, xml.clone().into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    v.shift_rows(0, 6, 1);
    let expected =
        xml.replace("$A$9<", "$A$10<").replacen("Sheet1!$A$10</c:f></c:numRef></c:plus>", "Sheet1!$A$11</c:f></c:numRef></c:plus>", 1);
    assert_eq!(part(&v.save().unwrap(), name), Some(expected));
    v.undo();
    assert_eq!(part(&v.save().unwrap(), name), Some(xml.clone()));

    // Cut and pasted, one by one and to another sheet, whose name reads as a cell.
    v.add_sheet();
    v.rename_sheet(1, "Q1");
    let mut cut = |from: &str, sheet: usize, to: &str| {
        let (text, clipboard) = v.copy(0, range(from), Some("cut"));
        v.cut(0, range(from), "cut".into());
        v.paste(sheet, range(to), &text, clipboard);
        part(&v.save().unwrap(), name).unwrap()
    };
    let moved = xml.replace("Sheet1!$A$9<", "'Q1'!$C$3<");
    assert_eq!(cut("A9", 1, "C3"), moved);
    let moved = moved.replace("Sheet1!$C$2:$C$4<", "Sheet1!$F$2:$F$4<").replace("Sheet1!$C$1<", "Sheet1!$F$1<");
    assert_eq!(cut("C1:C4", 0, "F1"), moved);
    let c = &v.charts(0)[0];
    assert_eq!((c.series[1].name.as_str(), &c.series[1].values), ("Costs", &vec![Some(4.0), Some(5.0), Some(7.0)]));
    assert!(v.undo());
    assert!(v.undo());
    assert_eq!(v.charts(0)[0].series[1].values, [Some(4.0), Some(5.0), Some(7.0)]);
    assert_eq!(v.sheets()[0].charts[0].series[1].values, "Sheet1!$C$2:$C$4");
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
fn charts_in_a_group_each_show_and_move_together() {
    let mut v = book();
    v.add_chart(0, range("A1:B4"), ChartKind::Column).unwrap();
    v.add_chart(0, range("A1:C4"), ChartKind::Line).unwrap();
    let bytes = v.save().unwrap();
    // The two frames side by side in one group, with a box between them.
    let drawing = "xl/drawings/drawing1.xml";
    let xml = part(&bytes, drawing).unwrap();
    let frame = |i: usize, x: u32| {
        let start = xml.match_indices("<xdr:graphicFrame").nth(i).unwrap().0;
        let end = start + xml[start..].find("</xdr:graphicFrame>").unwrap() + "</xdr:graphicFrame>".len();
        let place = format!("<a:off x=\"{x}\" y=\"100\"/><a:ext cx=\"400\" cy=\"200\"/>");
        xml[start..end].replacen("<a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/>", &place, 1)
    };
    let start = xml.find("<xdr:graphicFrame").unwrap();
    let end = xml.find("</xdr:graphicFrame>").unwrap() + "</xdr:graphicFrame>".len();
    let anchor_end = xml.find("</xdr:twoCellAnchor>").unwrap() + "</xdr:twoCellAnchor>".len();
    let group = format!(
        "<xdr:grpSp><xdr:nvGrpSpPr><xdr:cNvPr id=\"90\" name=\"Group\"/><xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"2000\" cy=\"400\"/><a:chOff x=\"100\" y=\"100\"/><a:chExt cx=\"1000\" cy=\"200\"/></a:xfrm></xdr:grpSpPr>{}<xdr:sp macro=\"\" textlink=\"\"/>{}</xdr:grpSp>",
        frame(0, 100),
        frame(1, 700)
    );
    let grouped = format!("{}{group}{}</xdr:wsDr>", &xml[..start], &xml[end..anchor_end]);
    let mut pkg = Package::read(&bytes).unwrap();
    pkg.replace(drawing, grouped.clone().into_bytes()).unwrap();

    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap();
    let c = v.charts(0);
    assert_eq!(c.len(), 2);
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.01, "{a} {b}");
    near(c[0].w, 480.0 * 0.4);
    near(c[1].x - c[0].x, 480.0 * 0.6);
    near(c[1].h, 288.0);
    assert_eq!(part(&v.save().unwrap(), drawing), Some(grouped), "untouched, it's saved as it was");

    // Moving one takes the other along, and keeps the group and what's in it.
    v.move_chart(0, 1, c[1].x + 50.0, c[1].y, c[1].w, c[1].h);
    let moved = v.charts(0);
    near(moved[0].x, c[0].x + 50.0);
    near(moved[1].x, c[1].x + 50.0);
    near(moved[1].w, c[1].w);
    let saved = v.save().unwrap();
    let xml = part(&saved, drawing).unwrap();
    assert_eq!((xml.matches("<xdr:grpSp>").count(), xml.matches("<xdr:graphicFrame").count()), (1, 2));
    let mut v = SheetsView::open(&saved, "book.xlsx").unwrap();
    near(v.charts(0)[1].x, moved[1].x);

    // Deleting one leaves the other and the box.
    v.delete_chart(0, 0);
    let saved = v.save().unwrap();
    let xml = part(&saved, drawing).unwrap();
    assert_eq!((xml.matches("<xdr:sp ").count(), xml.matches("<xdr:graphicFrame").count()), (1, 1));
    assert!(part(&saved, "xl/charts/chart1.xml").is_none() && part(&saved, "xl/charts/chart2.xml").is_some());
    let mut v = SheetsView::open(&saved, "book.xlsx").unwrap();
    assert_eq!(v.charts(0)[0].kind, ChartKind::Line);
    near(v.charts(0)[0].x, moved[1].x);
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

#[test]
fn a_second_group_is_at_its_own_dates() {
    let mut v = SheetsView::blank(Kind::Sheets);
    // Three months, and five weekly readings from 8 January to 5 February.
    let months = ["Month", "1/1/2024", "2/1/2024", "3/1/2024"];
    let weeks = ["Week", "1/8/2024", "1/15/2024", "1/22/2024", "1/29/2024", "2/5/2024"];
    for (c, column) in [&months[..], &["Sales", "30", "20", "10"], &["Reading", "1", "2", "3", "4", "5"], &weeks].iter().enumerate() {
        for (r, text) in column.iter().enumerate() {
            v.set_input(0, CellRef::new(r as u32, c as u32), text);
        }
    }
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    let axis = |inner: &str| {
        format!("<c:dateAx><c:axId val=\"3\"/><c:scaling/>{inner}<c:axPos val=\"t\"/><c:crossAx val=\"4\"/><c:baseTimeUnit val=\"days\"/></c:dateAx>")
    };
    let (own, gone) = (axis("<c:delete val=\"0\"/>"), axis("<c:delete val=\"1\"/>"));
    let dated = part(&bytes, name).unwrap().replace("c:catAx>", "c:dateAx>").replacen(
        "</c:dateAx>",
        "<c:baseTimeUnit val=\"days\"/></c:dateAx>",
        1,
    );
    let open = |xml: String| {
        let mut pkg = Package::read(&bytes).unwrap();
        pkg.replace(name, xml.into_bytes()).unwrap();
        SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap()
    };
    let weekly = |axis: &str| {
        let xml = with_a_line(&dated, axis);
        let (columns, line) = xml.split_once("<c:lineChart>").unwrap();
        format!("{columns}<c:lineChart>{}", line.replacen("$A$2:$A$4", "$D$2:$D$6", 1).replacen("$C$2:$C$4", "$C$2:$C$6", 1))
    };
    let at = |d: &office_sheets::view::DatePlaces| (d.at.iter().map(|p| p.unwrap()).collect::<Vec<_>>(), d.places);

    // On an axis of its own, the line goes from end to end of that.
    let mut v = open(weekly(&own));
    let c = v.charts(0).remove(0);
    assert_eq!(at(c.dates.as_ref().unwrap()), (vec![0.0, 31.0, 60.0], 61.0));
    assert_eq!((c.own_categories.len(), c.own_categories[0].axis.as_str(), c.own_categories[0].categories.len()), (1, "3", 5));
    assert_eq!(at(c.own_categories[0].dates.as_ref().unwrap()), (vec![0.0, 7.0, 14.0, 21.0, 28.0], 29.0));
    assert_eq!(c.series[1].values.len(), 5);

    // Where the author deleted that axis, it's at its dates on the columns'.
    let c = open(weekly(&gone)).charts(0).remove(0);
    assert_eq!(at(c.dates.as_ref().unwrap()), (vec![0.0, 31.0, 60.0], 61.0));
    assert_eq!(at(c.own_categories[0].dates.as_ref().unwrap()), (vec![7.0, 14.0, 21.0, 28.0, 35.0], 61.0));

    // Limits leave out points of the group they're set for.
    let early = weekly(&own).replace("<c:axId val=\"3\"/><c:scaling/>", "<c:axId val=\"3\"/><c:scaling><c:max val=\"45313\"/></c:scaling>");
    let c = open(early).charts(0).remove(0);
    assert_eq!((c.series[0].values.len(), c.series[1].values.len(), c.own_categories[0].dates.as_ref().unwrap().places), (3, 3, 15.0));

    // Where one has no date, a group's points are evenly apart on its own axis, and go by rows on the columns'.
    let mut deleted = open(weekly(&gone));
    for v in [&mut v, &mut deleted] {
        v.set_input(0, CellRef::new(3, 3), "");
    }
    let c = v.charts(0).remove(0);
    assert!(c.dates.is_some() && c.own_categories[0].dates.is_none() && c.own_categories[0].categories.len() == 5);
    let c = deleted.charts(0).remove(0);
    assert!(c.dates.is_none() && c.own_categories.is_empty());

    // An axis goes by its first series, and over names in place of dates a deleted one goes by rows.
    let two = weekly(&own);
    let (at, end) = (two.rfind("<c:ser>").unwrap(), two.rfind("</c:ser>").unwrap() + "</c:ser>".len());
    let first = two[at..end].replace("$D$2:$D$6", "$A$2:$A$4").replace("$C$2:$C$6", "$C$2:$C$4");
    let c = open(format!("{}{first}{}", &two[..at], &two[at..])).charts(0).remove(0);
    assert_eq!((c.series.len(), c.own_categories.len()), (3, 0));
    let c = open(weekly(&gone).replacen("<c:dateAx>", "<c:catAx>", 1).replacen("</c:dateAx>", "</c:catAx>", 1)).charts(0).remove(0);
    assert!(c.dates.is_none() && c.own_categories.is_empty());

    // The same dates, on either axis, are drawn as one set.
    for axis in [&own, &gone] {
        let c = open(with_a_line(&dated, axis)).charts(0).remove(0);
        assert!(c.dates.is_some() && c.own_categories.is_empty());
    }
}

#[test]
fn a_second_group_is_at_its_own_names() {
    let mut v = book();
    for (r, text) in ["Half", "H1", "H2"].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 3), text);
        v.set_input(0, CellRef::new(r as u32, 4), ["Half", "Jan", "Feb"][r]);
    }
    v.set_input(0, CellRef::new(3, 4), "Mar");
    v.add_chart(0, range("A1:C4"), ChartKind::Column).unwrap();
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    let own = |names: &str, deleted: u8| {
        let axis = format!(
            "<c:catAx><c:axId val=\"3\"/><c:scaling/><c:delete val=\"{deleted}\"/><c:axPos val=\"t\"/><c:crossAx val=\"4\"/></c:catAx>"
        );
        let xml = with_a_line(&part(&bytes, name).unwrap(), &axis);
        let (columns, line) = xml.split_once("<c:lineChart>").unwrap();
        let mut pkg = Package::read(&bytes).unwrap();
        pkg.replace(name, format!("{columns}<c:lineChart>{}", line.replacen("$A$2:$A$4", names, 1)).into_bytes()).unwrap();
        let c = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap().charts(0).remove(0);
        assert_eq!(c.categories, ["Jan", "Feb", "Mar"]);
        c.own_categories.into_iter().map(|o| (o.axis, o.categories, o.dates.is_some())).collect::<Vec<_>>()
    };
    assert_eq!(own("$D$2:$D$3", 0), [("3".to_string(), vec!["H1".to_string(), "H2".to_string()], false)]);
    // A deleted axis has none, and the same names from other cells are the same.
    assert_eq!(own("$D$2:$D$3", 1), []);
    assert_eq!(own("$E$2:$E$4", 0), []);
}

/// A bar chart listed from the top down has its numbers there, unless they're put at the other end.
#[test]
fn numbers_are_at_the_end_the_file_says() {
    let mut v = book();
    v.add_chart(0, range("A1:C4"), ChartKind::Bar).unwrap();
    let bytes = v.save().unwrap();
    let name = "xl/charts/chart1.xml";
    let xml = part(&bytes, name).unwrap().replacen("minMax", "maxMin", 1).replacen("<c:axPos val=\"b\"/>", "<c:axPos val=\"t\"/>", 1);
    for (labels, far) in [("nextTo", true), ("high", false), ("low", true)] {
        let (names, numbers) = xml.split_once("<c:valAx>").unwrap();
        let numbers = numbers.replacen("tickLblPos val=\"nextTo\"", &format!("tickLblPos val=\"{labels}\""), 1);
        let mut pkg = Package::read(&bytes).unwrap();
        pkg.replace(name, format!("{names}<c:valAx>{numbers}").into_bytes()).unwrap();
        let c = SheetsView::open(&pkg.to_bytes().unwrap(), "book.xlsx").unwrap().charts(0).remove(0);
        let g = &c.groups.unwrap()[0];
        assert_eq!((g.x.reversed, g.y.far), (true, far), "{labels}");
    }
}
