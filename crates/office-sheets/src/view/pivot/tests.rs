use office_core::model::{CellRef, Kind, Range};
use office_core::opc::Package;
use office_engine::collab::TestRoom;
use office_engine::measure::FixedMeasurer;
use serde_json::{json, Value};

use crate::view::SheetsView;

const SALES: &[&str] = &[
    "Region,Product,Quarter,Sold,Units",
    "North,Pens,2026-01-15,100,5",
    "North,Ink,2026-02-20,50,1",
    "South,Pens,2026-02-03,200,8",
    "South,Paper,2026-05-09,70,2",
    "North,Pens,2025-11-30,30,3",
    "South,Ink,2025-12-24,10,1",
];

/// A workbook with a list on its first sheet.
fn book(rows: &[&str]) -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.split(',').enumerate() {
            v.set_input(0, CellRef::new(r as u32, c as u32), text);
        }
    }
    v
}

fn ask(v: &mut SheetsView, ask: Value) -> Value {
    serde_json::from_str(&v.pivot(&mut FixedMeasurer::default(), &ask.to_string())).unwrap()
}

/// The sales, and an empty table of them on a sheet before.
fn sales() -> SheetsView {
    let mut v = book(SALES);
    assert_eq!(ask(&mut v, json!({ "ask": "create", "sheet": 0, "source": "A1" })), json!({ "sheet": 0, "name": "PivotTable1" }));
    v
}

fn change(v: &mut SheetsView, op: Value) {
    let done = ask(v, json!({ "ask": "change", "sheet": 0, "name": "PivotTable1", "op": op }));
    assert_eq!(done, Value::Null, "{op}");
}

fn refused(v: &mut SheetsView, op: Value) -> String {
    ask(v, json!({ "ask": "change", "sheet": 0, "name": "PivotTable1", "op": op }))["error"].as_str().unwrap_or_default().to_string()
}

fn put(v: &mut SheetsView, area: &str, field: i64) {
    change(v, json!({ "do": "place", "field": field, "area": area }));
}

/// What a sheet shows, a row at a time from the first with something in it.
fn shown(v: &SheetsView, sheet: usize) -> Vec<String> {
    let Some(used) = v.sheets()[sheet].used_range() else { return Vec::new() };
    let row = |r| {
        let cells: Vec<String> = (0..=used.end.col).map(|c| crate::display(&v.doc, sheet, CellRef::new(r, c))).collect();
        cells.join("|").trim_end_matches('|').to_string()
    };
    (0..=used.end.row).map(row).skip_while(String::is_empty).collect()
}

fn reopened(v: &mut SheetsView) -> SheetsView {
    SheetsView::open(&v.save().unwrap(), "book.xlsx").unwrap()
}

fn part(v: &mut SheetsView, name: &str) -> String {
    String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part(name).unwrap().to_vec()).unwrap()
}

#[test]
fn a_table_is_made_laid_out_and_saved_for_excel() {
    let mut v = sales();
    // Empty, it holds its place as Excel's do.
    assert_eq!(ask(&mut v, json!({ "ask": "list", "sheet": 0 })), json!([["PivotTable1", "A3:C20"]]));
    put(&mut v, "rows", 0);
    put(&mut v, "values", 3);
    assert_eq!(shown(&v, 0), ["Row Labels|Sum of Sold", "North|180", "South|280", "Grand Total|460"]);
    put(&mut v, "rows", 1);
    put(&mut v, "columns", 2);
    change(&mut v, json!({ "do": "group", "field": 2, "by": { "of": "dates", "units": ["years"] } }));
    let laid = [
        "Sum of Sold|Column Labels",
        "Row Labels|2025|2026|Grand Total",
        "North|30|150|180",
        "Ink||50|50",
        "Pens|30|100|130",
        "South|10|270|280",
        "Ink|10||10",
        "Paper||70|70",
        "Pens||200|200",
        "Grand Total|40|420|460",
    ];
    assert_eq!(shown(&v, 0), laid);
    let mut back = reopened(&mut v);
    assert_eq!(shown(&back, 0), laid);
    // And it can go on being changed.
    change(&mut back, json!({ "do": "setOptions", "patch": { "form": "tabular", "grandColumns": false } }));
    assert_eq!(
        shown(&back, 0),
        [
            "Sum of Sold||Quarter",
            "Region|Product|2025|2026",
            "North|Ink||50",
            "|Pens|30|100",
            "North Total||30|150",
            "South|Ink|10",
            "|Paper||70",
            "|Pens||200",
            "South Total||10|270",
            "Grand Total||40|420",
        ]
    );
    let saved = part(&mut v, "xl/pivotTables/pivotTable1.xml");
    assert!(saved.contains(r#"<location ref="A3:D12" firstHeaderRow="1" firstDataRow="2" firstDataCol="1"/>"#), "{saved}");
    assert!(saved.contains(r#"<rowItems count="8"><i><x/></i><i r="1"><x/></i><i r="1"><x v="2"/></i><i><x v="1"/></i>"#), "{saved}");
    let book = part(&mut v, "xl/workbook.xml");
    assert!(book.contains(r#"<pivotCaches><pivotCache cacheId="1" r:id="#), "{book}");
}

#[test]
fn every_change_is_one_step_to_undo() {
    let mut v = sales();
    let empty = v.save().unwrap();
    for (area, field) in [("rows", 0), ("values", 3), ("values", 4), ("filters", 1)] {
        put(&mut v, area, field);
    }
    let was = shown(&v, 0);
    assert_eq!(was, ["Product|(All)", "", "Row Labels|Sum of Sold|Sum of Units", "North|180|9", "South|280|11", "Grand Total|460|20"]);
    change(&mut v, json!({ "do": "delete" }));
    assert!(shown(&v, 0).is_empty());
    assert!(!Package::read(&v.save().unwrap()).unwrap().part_names().any(|p| p.contains("pivot")));
    assert!(!part(&mut v, "xl/workbook.xml").contains("pivotCaches"));
    v.undo();
    assert_eq!(shown(&v, 0), was);
    for _ in 0..4 {
        v.undo();
    }
    let parts = |b: &[u8]| {
        let p = Package::read(b).unwrap();
        let text = |n: &str| (n.to_string(), String::from_utf8(p.part(n).unwrap().to_vec()).unwrap());
        let own: std::collections::BTreeMap<String, String> = p.part_names().filter(|n| n.contains("pivot")).map(text).collect();
        own
    };
    for ((a, x), (b, y)) in parts(&v.save().unwrap()).iter().zip(&parts(&empty)) {
        assert_eq!((a, x), (b, y));
    }
    v.undo();
    assert_eq!(v.sheets().len(), 1);
    for _ in 0..5 {
        v.redo();
    }
    assert_eq!(shown(&v, 0), was);
    assert_eq!(shown(&reopened(&mut v), 0), was);
}

#[test]
fn a_refresh_takes_in_what_the_list_says_now() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "columns", 1);
    put(&mut v, "values", 3);
    change(&mut v, json!({ "do": "pick", "field": 1, "hidden": [1] }));
    // Bold on one value goes along when its row moves.
    let bold = crate::view::FormatPatch { bold: Some(true), ..Default::default() };
    let at = |v: &SheetsView, text: &str| {
        let s = &v.sheets()[0];
        let used = s.used_range().unwrap();
        (used.start.row..=used.end.row).map(|r| CellRef::new(r, 0)).find(|c| s.value(*c).display() == text).unwrap().row
    };
    let south = CellRef::new(at(&v, "South"), 1);
    v.format(0, Range { start: south, end: south }, &bold);
    for (cell, text) in [((1, 0), "East"), ((2, 3), "55"), ((7, 0), "West"), ((7, 1), "Glue"), ((7, 3), "9"), ((7, 2), "2026-01-01")] {
        v.set_input(1, CellRef::new(cell.0, cell.1), text);
    }
    change(&mut v, json!({ "do": "refresh" }));
    assert_eq!(shown(&v, 0)[4], "East||100|100");
    assert!(!shown(&v, 0).concat().contains("West"), "a row past the range isn't in it");
    change(&mut v, json!({ "do": "setSource", "source": "Sheet1!A1:E8" }));
    // The filter leaves out what's new, as in Excel, and new items go last.
    assert_eq!(
        shown(&v, 0),
        [
            "Sum of Sold|Column Labels",
            "Row Labels|Ink|Pens|Grand Total",
            "North|55|30|85",
            "South|10|200|210",
            "East||100|100",
            "Grand Total|65|330|395",
        ]
    );
    assert!(crate::format_of(&v.doc, 0, CellRef::new(at(&v, "South"), 1)).font.bold);
    assert!(!crate::format_of(&v.doc, 0, CellRef::new(at(&v, "North"), 1)).font.bold);
    change(&mut v, json!({ "do": "clearFilters", "field": 1 }));
    assert_eq!(shown(&v, 0)[1], "Row Labels|Ink|Paper|Pens|Glue|Grand Total");
    change(&mut v, json!({ "do": "sort", "field": 0, "down": true }));
    change(&mut v, json!({ "do": "sort", "field": 1, "down": false, "by": 0 }));
    assert_eq!(
        shown(&v, 0),
        [
            "Sum of Sold|Column Labels",
            "Row Labels|Glue|Ink|Paper|Pens|Grand Total",
            "West|9||||9",
            "South||10|70|200|280",
            "North||55||30|85",
            "East||||100|100",
            "Grand Total|9|65|70|330|474",
        ]
    );
    assert!(crate::format_of(&v.doc, 0, CellRef::new(at(&v, "South"), 2)).font.bold);
}

#[test]
fn values_are_summarized_and_shown_in_every_way() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "columns", 1);
    put(&mut v, "values", 3);
    let mut row = |patch: Value, row: usize| {
        change(&mut v, json!({ "do": "setValue", "value": 0, "patch": patch }));
        shown(&v, 0)[row].clone()
    };
    // North: ink 50, no paper, pens 100 and 30.
    for (function, north) in [
        ("count", "North|1||2|3"),
        ("average", "North|50||65|60"),
        ("max", "North|50||100|100"),
        ("min", "North|50||30|30"),
        ("product", "North|50||3000|150000"),
        ("countNums", "North|1||2|3"),
        ("varP", "North|0||1225|866.6666667"),
        ("stdDev", "North|#DIV/0!||49.49747468|36.05551275"),
        ("sum", "North|50||130|180"),
    ] {
        assert_eq!(row(json!({ "function": function }), 2), north, "{function}");
    }
    for (show, north, south) in [
        (json!({ "show": "percentOfTotal" }), "North|10.87%|0.00%|28.26%|39.13%", "South|2.17%|15.22%|43.48%|60.87%"),
        (json!({ "show": "percentOfRow" }), "North|27.78%|0.00%|72.22%|100.00%", "South|3.57%|25.00%|71.43%|100.00%"),
        (json!({ "show": "percentOfCol" }), "North|83.33%|0.00%|39.39%|39.13%", "South|16.67%|100.00%|60.61%|60.87%"),
        (json!({ "show": "percentOfParentRow" }), "North|83.33%||39.39%|39.13%", "South|16.67%|100.00%|60.61%|60.87%"),
        (json!({ "show": "difference", "baseField": 0, "baseItem": 0 }), "North", "South|-40|70|70|100"),
        (json!({ "show": "difference", "baseField": 0, "baseItem": "previous" }), "North", "South|-40|70|70|100"),
        (json!({ "show": "percent", "baseField": 0, "baseItem": 0 }), "North|100.00%||100.00%|100.00%", "South|20.00%||153.85%|155.56%"),
        (json!({ "show": "runTotal", "baseField": 0 }), "North|50|0|130|180", "South|60|70|330|460"),
        (
            json!({ "show": "percentOfRunningTotal", "baseField": 0 }),
            "North|83.33%|0.00%|39.39%|39.13%",
            "South|100.00%|100.00%|100.00%|100.00%",
        ),
        (json!({ "show": "rankDescending", "baseField": 0 }), "North|1||2|2", "South|2|1|1|1"),
        (json!({ "show": "index" }), "North|2.12962963||1.006734007|1", "South|0.273809524|1.642857143|0.995670996|1"),
        (json!({ "show": "normal" }), "North|50||130|180", "South|10|70|200|280"),
    ] {
        assert_eq!((row(show.clone(), 2).as_str(), row(show.clone(), 3).as_str()), (north, south), "{show}");
    }
    change(&mut v, json!({ "do": "setValue", "value": 0, "patch": { "name": "Money", "format": "#,##0.00" } }));
    assert_eq!(shown(&v, 0)[0], "Money|Column Labels");
    assert_eq!(shown(&reopened(&mut v), 0)[3], "South|10.00|70.00|200.00|280.00");
    assert!(refused(&mut v, json!({ "do": "setValue", "value": 0, "patch": { "name": "Sold" } })).contains("is called that"));
}

#[test]
fn filters_by_name_total_and_date() {
    let mut v = sales();
    put(&mut v, "rows", 1);
    put(&mut v, "values", 3);
    let mut rows = |filter: Value| {
        change(&mut v, json!({ "do": "filter", "field": 1, "filter": filter }));
        let back = reopened(&mut v);
        assert_eq!(shown(&back, 0), shown(&v, 0));
        let list = shown(&v, 0);
        list[1..list.len() - 1].iter().map(|r| r.split('|').next().unwrap().to_string()).collect::<Vec<_>>().join(" ")
    };
    // Ink 60, paper 70, pens 330.
    for (kind, first, second, left) in [
        ("captionBeginsWith", "p", "", "Paper Pens"),
        ("captionNotContains", "en", "", "Ink Paper"),
        ("captionEqual", "ink", "", "Ink"),
        ("captionBetween", "j", "paz", "Paper"),
        ("captionGreaterThan", "ink", "", "Paper Pens"),
        ("valueGreaterThan", "60", "", "Paper Pens"),
        ("valueBetween", "60", "70", "Ink Paper"),
        ("count", "1", "", "Pens"),
        ("percent", "80", "", "Paper Pens"),
        ("sum", "330", "", "Pens"),
    ] {
        let value = !kind.starts_with("caption");
        let spec = json!({ "kind": kind, "first": first, "second": second, "value": if value { json!(0) } else { Value::Null } });
        assert_eq!(rows(spec), left, "{kind}");
    }
    assert_eq!(rows(json!({ "kind": "count", "first": "1", "value": 0, "bottom": true })), "Ink");
    assert_eq!(rows(Value::Null), "Ink Paper Pens");
    change(&mut v, json!({ "do": "remove", "field": 1 }));
    put(&mut v, "rows", 2);
    for (kind, first, second, count) in
        [("dateBetween", "2026-01-01", "2026-02-28", 3), ("dateOlderThan", "2026-01-01", "", 2), ("M2", "", "", 2), ("Q4", "", "", 2)]
    {
        change(&mut v, json!({ "do": "filter", "field": 2, "filter": { "kind": kind, "first": first, "second": second } }));
        assert_eq!(shown(&v, 0).len(), count + 2, "{kind}");
    }
    assert!(
        refused(&mut v, json!({ "do": "filter", "field": 2, "filter": { "kind": "dateEqual", "first": "soon" } })).contains("isn’t a date")
    );
}

#[test]
fn fields_are_grouped_and_ungrouped() {
    let mut v = sales();
    put(&mut v, "rows", 2);
    put(&mut v, "values", 3);
    let plain = shown(&v, 0);
    change(&mut v, json!({ "do": "group", "field": 2, "by": { "of": "dates", "units": ["months", "years"] } }));
    let grouped = ["Row Labels|Sum of Sold", "2025|40", "Nov|30", "Dec|10", "2026|420", "Jan|100", "Feb|250", "May|70", "Grand Total|460"];
    assert_eq!(shown(&v, 0), grouped);
    let view = ask(&mut v, json!({ "ask": "view", "sheet": 0, "name": "PivotTable1" }));
    assert_eq!((view["rows"].clone(), view["fields"][5]["name"].clone()), (json!([5, 2]), json!("Years (Quarter)")));
    let mut back = reopened(&mut v);
    assert_eq!(shown(&back, 0), grouped);
    // Folding hides the months, and a refresh keeps it all.
    change(&mut back, json!({ "do": "fold", "field": 5, "item": 1, "folded": true }));
    change(&mut back, json!({ "do": "refresh" }));
    assert_eq!(shown(&back, 0), ["Row Labels|Sum of Sold", "2025|40", "2026|420", "Jan|100", "Feb|250", "May|70", "Grand Total|460"]);
    change(&mut back, json!({ "do": "ungroup", "field": 5 }));
    assert_eq!(shown(&back, 0), plain);
    assert_eq!(ask(&mut back, json!({ "ask": "view", "sheet": 0, "name": "PivotTable1" }))["fields"].as_array().unwrap().len(), 5);

    change(&mut v, json!({ "do": "clear" }));
    put(&mut v, "rows", 4);
    put(&mut v, "values", 3);
    change(&mut v, json!({ "do": "group", "field": 4, "by": { "of": "numbers", "start": 1, "end": 8, "step": 4 } }));
    assert_eq!(shown(&v, 0), ["Row Labels|Sum of Sold", "1-4|160", "5-8|300", "Grand Total|460"]);

    change(&mut v, json!({ "do": "clear" }));
    put(&mut v, "rows", 1);
    put(&mut v, "values", 3);
    change(&mut v, json!({ "do": "group", "field": 1, "by": { "of": "items", "items": [0, 2] } }));
    assert_eq!(shown(&v, 0), ["Row Labels|Sum of Sold", "Group1", "Ink|60", "Pens|330", "Paper", "Paper|70", "Grand Total|460"]);
    assert_eq!(shown(&reopened(&mut v), 0), shown(&v, 0));
    let over = ask(&mut v, json!({ "ask": "view", "sheet": 0, "name": "PivotTable1" }))["rows"][0].clone();
    change(&mut v, json!({ "do": "setField", "field": over, "patch": { "subtotals": true } }));
    assert_eq!(shown(&v, 0)[1], "Group1|390");
    change(&mut v, json!({ "do": "ungroup", "field": over }));
    assert_eq!(shown(&v, 0), ["Row Labels|Sum of Sold", "Ink|60", "Paper|70", "Pens|330", "Grand Total|460"]);
}

#[test]
fn calculated_fields_and_the_records_behind_a_value() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "values", 3);
    change(&mut v, json!({ "do": "calculate", "name": "Each", "formula": "=Sold/Units" }));
    assert_eq!(shown(&v, 0), ["Row Labels|Sum of Sold|Sum of Each", "North|180|20", "South|280|25.45454545", "Grand Total|460|23"]);
    assert!(refused(&mut v, json!({ "do": "calculate", "name": "Bad", "formula": "Sold*Cost" })).contains("no field called Cost"));
    assert!(refused(&mut v, json!({ "do": "calculate", "name": "Bad", "formula": "Sold*A1" })).contains("no field called A1"));
    let mut back = reopened(&mut v);
    change(&mut back, json!({ "do": "calculate", "field": 5, "name": "Each", "formula": "ROUND(Sold/Units,0)" }));
    assert_eq!(shown(&back, 0)[2], "South|280|25");
    change(&mut back, json!({ "do": "calculate", "field": 5, "name": "", "formula": "" }));
    assert_eq!(shown(&back, 0)[2], "South|280");
    // Row 5 is South's.
    assert_eq!(ask(&mut v, json!({ "ask": "details", "sheet": 0, "row": 4, "col": 1 })), json!({ "sheet": 0 }));
    assert_eq!(shown(&v, 0).len(), 4);
    assert!(shown(&v, 0)[1].starts_with("South|Pens|"));
    assert_eq!(v.tables(0)[0].range, "A1:E4");
    v.undo();
    assert_eq!(v.sheets().len(), 2);
}

#[test]
fn it_never_writes_over_someones_cells_unasked() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "values", 3);
    v.set_input(0, CellRef::new(8, 0), "mine");
    v.set_input(0, CellRef::new(2, 3), "too");
    let op = json!({ "do": "place", "field": 1, "area": "rows" });
    let ours = shown(&v, 0);
    let no = ask(&mut v, json!({ "ask": "change", "sheet": 0, "name": "PivotTable1", "op": op }));
    assert_eq!(no["over"], json!(true));
    assert_eq!(shown(&v, 0), ours);
    assert_eq!(ask(&mut v, json!({ "ask": "change", "sheet": 0, "name": "PivotTable1", "op": op, "over": true })), Value::Null);
    assert_eq!(shown(&v, 0).len(), 9);
    // Beside it, a second table that would overlap isn't made even then.
    let two = ask(&mut v, json!({ "ask": "create", "sheet": 0, "source": "Sheet1!A1:E7", "to": [0, 4, 1], "over": true }));
    assert!(two["error"].as_str().unwrap().contains("overlap another PivotTable"));
    let two = ask(&mut v, json!({ "ask": "create", "sheet": 0, "source": "Sheet1!A1:E7", "to": [0, 2, 6] }));
    assert_eq!(two, json!({ "sheet": 0, "name": "PivotTable2" }));
    // They share one cache.
    assert_eq!(
        Package::read(&v.save().unwrap())
            .unwrap()
            .part_names()
            .filter(|p| p.contains("pivotCacheDefinition") && !p.contains("rels"))
            .count(),
        1
    );
}

#[test]
fn an_item_worked_out_from_others_counts_in_the_totals() {
    let mut v = sales();
    put(&mut v, "rows", 1);
    put(&mut v, "columns", 0);
    put(&mut v, "values", 3);
    let was = shown(&v, 0);
    change(&mut v, json!({ "do": "calculateItem", "field": 1, "name": "Writing", "formula": "=Pens+Product[Ink]*2" }));
    let laid = [
        "Sum of Sold|Column Labels",
        "Row Labels|North|South|Grand Total",
        "Ink|50|10|60",
        "Paper||70|70",
        "Pens|130|200|330",
        "Writing|230|220|450",
        "Grand Total|410|500|910",
    ];
    assert_eq!(shown(&v, 0), laid);
    let mut back = reopened(&mut v);
    change(&mut back, json!({ "do": "refresh" }));
    assert_eq!(shown(&back, 0), laid);
    let items = ask(&mut back, json!({ "ask": "items", "sheet": 0, "name": "PivotTable1", "field": 1 }));
    assert_eq!((items[3]["label"].clone(), items[3]["formula"].clone()), (json!("Writing"), json!("Pens+Product[Ink]*2")));
    assert!(refused(&mut back, json!({ "do": "calculateItem", "field": 1, "name": "Bad", "formula": "Pens+Glue" }))
        .contains("no item called Glue"));
    change(&mut back, json!({ "do": "calculateItem", "field": 1, "item": 3, "name": "", "formula": "" }));
    assert_eq!(shown(&back, 0), was);
}

/// Two copies of a workbook with a pivot table, shared. They're called `c0` and `c1`.
fn shared() -> TestRoom<SheetsView> {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "values", 3);
    let bytes = v.save().unwrap();
    TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "book.xlsx").unwrap()).collect())
}

/// Sends what each made, the first's first, and checks that both have the same.
fn sync(room: &mut TestRoom<SheetsView>) -> Vec<String> {
    room.sync();
    let [a, b] = room.views.as_mut_slice() else { panic!("two copies") };
    assert_eq!((shown(a, 0), pivot_parts(a)), (shown(b, 0), pivot_parts(b)));
    shown(a, 0)
}

fn pivot_parts(v: &mut SheetsView) -> Vec<(String, String)> {
    let p = Package::read(&v.save().unwrap()).unwrap();
    let mut own: Vec<_> = p
        .part_names()
        .filter(|n| n.contains("ivot"))
        .map(|n| (n.to_string(), String::from_utf8_lossy(p.part(n).unwrap()).into_owned()))
        .collect();
    own.sort();
    own
}

#[test]
fn everyone_editing_together_sees_the_same_table() {
    let mut room = shared();
    change(&mut room.views[0], json!({ "do": "place", "field": 1, "area": "columns" }));
    change(&mut room.views[0], json!({ "do": "setValue", "value": 0, "patch": { "format": "#,##0.0 \"kr\"" } }));
    // Someone else adds a format of their own meanwhile, and types in another sheet.
    let own = crate::view::FormatPatch { number_format: Some("0.000 \"x\"".into()), ..Default::default() };
    let e9 = CellRef::new(8, 4);
    room.views[1].format(1, Range { start: e9, end: e9 }, &own);
    room.views[1].set_input(1, CellRef::new(1, 3), "1000");
    assert_eq!(sync(&mut room)[2], "North|50.0 kr||130.0 kr|180.0 kr");
    change(&mut room.views[1], json!({ "do": "refresh" }));
    assert_eq!(sync(&mut room)[2], "North|50.0 kr||1,030.0 kr|1,080.0 kr");
    assert_eq!(shown(&reopened(&mut room.views[0]), 0), shown(&room.views[1], 0));

    // Rows someone puts in above move it, also while it changes.
    room.views[0].shift_rows(0, 0, 2);
    change(&mut room.views[1], json!({ "do": "setOptions", "patch": { "grandRows": false } }));
    sync(&mut room);
    assert_eq!(ask(&mut room.views[0], json!({ "ask": "list", "sheet": 0 })), json!([["PivotTable1", "A5:E8"]]));
    // Of two changes to it at once, the first counts, and the other's author is told.
    change(&mut room.views[0], json!({ "do": "sort", "field": 0, "down": true }));
    change(&mut room.views[1], json!({ "do": "remove", "field": 1 }));
    assert_eq!(sync(&mut room)[2].split('|').next(), Some("South"));
    assert_eq!(room.views[1].collab_lost().as_array().map(Vec::len), Some(1));
    room.views[0].undo();
    assert_eq!(sync(&mut room)[2].split('|').next(), Some("North"));
}

#[test]
fn rows_around_a_table_and_its_list_move_with_it() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "values", 3);
    put(&mut v, "filters", 1);
    let was = shown(&v, 0);
    let list = |v: &mut SheetsView| ask(v, json!({ "ask": "list", "sheet": 0 }))[0][1].as_str().unwrap().to_string();
    v.shift_rows(0, 0, 3);
    v.shift_cols(0, 0, 1);
    assert_eq!(list(&mut v), "B6:C9");
    change(&mut v, json!({ "do": "refresh" }));
    assert_eq!(shown(&v, 0), was.iter().map(|r| if r.is_empty() { String::new() } else { format!("|{r}") }).collect::<Vec<_>>());
    // Not through the middle of it.
    for (at, n) in [(6, 1), (6, -1), (4, 1)] {
        v.shift_rows(0, at, n);
        assert_eq!(list(&mut v), "B6:C9");
    }
    // The list's own rows.
    v.shift_rows(1, 0, 1);
    v.shift_rows(1, 3, 1);
    v.set_input(1, CellRef::new(3, 0), "West");
    v.rename_sheet(1, "The data");
    change(&mut v, json!({ "do": "refresh" }));
    let view = ask(&mut v, json!({ "ask": "view", "sheet": 0, "name": "PivotTable1" }));
    assert_eq!((view["source"].clone(), view["live"].clone()), (json!("'The data'!A2:E9"), json!(true)));
    assert_eq!(shown(&v, 0)[5], "|West");
    v.undo();
    v.undo();
    v.undo();
    v.undo();
    v.undo();
    assert_eq!(ask(&mut v, json!({ "ask": "view", "sheet": 0, "name": "PivotTable1" }))["source"], json!("Sheet1!A1:E7"));
    // All of it can be deleted.
    v.shift_rows(0, 0, -20);
    assert_eq!(ask(&mut v, json!({ "ask": "list", "sheet": 0 })), json!([]));
    v.undo();
    assert_eq!(list(&mut v), "B6:C9");
}

#[test]
fn a_crash_log_and_an_agents_undo_hold_its_changes() {
    let mut v = sales();
    let bytes = v.save().unwrap();
    let mut v = SheetsView::open(&bytes, "book.xlsx").unwrap();
    v.recovery_start();
    let mut log = Vec::new();
    for op in [
        json!({ "do": "place", "field": 2, "area": "rows" }),
        json!({ "do": "place", "field": 3, "area": "values" }),
        json!({ "do": "group", "field": 2, "by": { "of": "dates", "units": ["quarters", "years"] } }),
    ] {
        change(&mut v, op);
        match v.recovery_take() {
            office_engine::collab::JournalTake::Delta(op) => log.push(op),
            _ => panic!("not in the log"),
        }
    }
    ask(&mut v, json!({ "ask": "create", "sheet": 0, "source": "Sheet1!A1:C7", "to": [1, 1, 8] }));
    if let office_engine::collab::JournalTake::Delta(op) = v.recovery_take() {
        log.push(op);
    }
    let mut back = SheetsView::open(&bytes, "book.xlsx").unwrap();
    for op in &log {
        assert!(back.recovery_apply(op));
    }
    assert_eq!((shown(&back, 0), pivot_parts(&mut back)), (shown(&v, 0), pivot_parts(&mut v)));

    let mut room = shared();
    room.views[0].collab_watch("c1");
    let was = sync(&mut room);
    let parts = pivot_parts(&mut room.views[0]);
    change(&mut room.views[1], json!({ "do": "place", "field": 1, "area": "rows" }));
    change(&mut room.views[1], json!({ "do": "sort", "field": 0, "down": true }));
    sync(&mut room);
    room.views[0].set_input(1, CellRef::new(9, 0), "mine");
    assert_ne!(sync(&mut room), was);
    assert_eq!(room.views[0].collab_undo("c1", 0, false).kept, 0);
    assert_eq!(sync(&mut room), was);
    assert_eq!(pivot_parts(&mut room.views[1]), parts);
    assert_eq!(shown(&room.views[0], 1)[9], "mine");
}

#[test]
fn its_style_draws_its_parts() {
    let mut v = sales();
    for (area, field) in [("rows", 0), ("rows", 1), ("columns", 2), ("values", 3), ("filters", 4)] {
        put(&mut v, area, field);
    }
    change(&mut v, json!({ "do": "group", "field": 2, "by": { "of": "dates", "units": ["years"] } }));
    let row = |v: &SheetsView, text: &str| (0..30).find(|r| crate::display(&v.doc, 0, CellRef::new(*r, 0)) == text).unwrap();
    let look = |v: &mut SheetsView, row: u32, col: u32| {
        let at = CellRef::new(row, col);
        let grid = v.grid(0).clone();
        let look = grid.pivots.iter().find_map(|p| p.at(at)).cloned().unwrap_or_default();
        let color = |c: &Option<office_core::drawing::Color>| {
            c.as_ref().map(|c| c.resolve(&|n| v.doc.theme.as_ref()?.scheme_color(n)).rgb.hex()).unwrap_or_default()
        };
        (color(&look.fill.fg), look.font.bold, look.border.top.style.is_some(), look.border.bottom.style.is_some())
    };
    let (north, pens, total) = (row(&v, "North"), row(&v, "Pens"), row(&v, "Grand Total"));
    // Light 16, Excel's usual one: a pale header and total with a line, and bold headings.
    let pale = look(&mut v, 2, 0).0;
    assert!(!pale.is_empty());
    assert_eq!(look(&mut v, 3, 2), (pale.clone(), true, false, true));
    assert_eq!(look(&mut v, north, 1), (String::new(), true, false, true));
    assert_eq!(look(&mut v, pens, 1), (String::new(), false, false, false));
    assert_eq!(look(&mut v, total, 3), (pale.clone(), true, true, false));
    // And the filter over it.
    assert_eq!(look(&mut v, 0, 0), (pale.clone(), false, false, true));
    // Its cells say none of that themselves, and one's own fill goes over it.
    assert!(crate::format_of(&v.doc, 0, CellRef::new(total, 1)).fill.is_none());
    let mut host = FixedMeasurer::default();
    let fills = |v: &mut SheetsView, host: &mut FixedMeasurer| {
        let p = v.paint(host, 0, 0, 20, 0, 5);
        p.items
            .iter()
            .filter(
                |i| matches!(i, office_engine::display::Item::Rect { fill: Some(f), .. } if f.eq_ignore_ascii_case(&format!("#{pale}"))),
            )
            .count()
    };
    assert!(fills(&mut v, &mut host) >= 3);
    change(&mut v, json!({ "do": "setOptions", "patch": { "style": "PivotStyleMedium9", "rowStripes": true } }));
    assert_ne!(look(&mut v, 2, 0).0, pale);
    assert!(look(&mut v, north + 1, 1).2);
    change(&mut v, json!({ "do": "setOptions", "patch": { "style": "" } }));
    assert_eq!(look(&mut v, total, 3), (String::new(), false, false, false));
    let styles = ask(&mut v, json!({ "ask": "styles" }));
    assert_eq!((styles.as_array().unwrap().len(), styles[15]["header"][0].clone()), (84, json!(format!("#{pale}"))));
}

#[test]
fn a_change_that_fits_columns_again_goes_through_beside_new_rows() {
    for op in [json!({ "do": "sort", "field": 0, "down": true }), json!({ "do": "setOptions", "patch": { "grandColumns": false } })] {
        let mut room = shared();
        change(&mut room.views[0], json!({ "do": "place", "field": 1, "area": "columns" }));
        sync(&mut room);
        room.views[0].shift_rows(0, 0, 2);
        change(&mut room.views[1], op);
        let made = shown(&room.views[1], 0);
        assert_eq!(sync(&mut room), made);
    }
}

#[test]
fn its_chart_goes_on_plotting_all_its_rows() {
    let mut v = sales();
    put(&mut v, "rows", 1);
    put(&mut v, "values", 3);
    // Rows 4 to 6 are the products', and row 7 is the grand total.
    v.add_chart(0, Range::parse("A3:B6").unwrap(), office_core::model::ChartKind::Column).unwrap();
    let mut p = Package::read(&v.save().unwrap()).unwrap();
    let part = p.part_names().find(|n| n.starts_with("xl/charts/chart")).unwrap().to_string();
    let xml = String::from_utf8(p.part(&part).unwrap().to_vec()).unwrap();
    let source = "<c:pivotSource><c:name>[Book1.xlsx]Sheet2!PivotTable1</c:name><c:fmtId val=\"0\"/></c:pivotSource><c:chart>";
    p.replace(&part, xml.replacen("<c:chart>", source, 1).into_bytes()).unwrap();
    let mut v = SheetsView::open(&p.to_bytes().unwrap(), "book.xlsx").unwrap();
    let refs = |v: &SheetsView| v.sheets()[0].charts[0].refs().take(3).map(str::to_string).collect::<Vec<_>>();
    let was = refs(&v);
    assert_eq!(was, ["Sheet2!$B$3", "Sheet2!$A$4:$A$6", "Sheet2!$B$4:$B$6"]);
    change(&mut v, json!({ "do": "pick", "field": 1, "hidden": [1] }));
    assert_eq!(refs(&v), ["Sheet2!$B$3", "Sheet2!$A$4:$A$5", "Sheet2!$B$4:$B$5"]);
    put(&mut v, "rows", 0);
    put(&mut v, "filters", 4);
    assert_eq!(refs(&v)[2], "Sheet2!$B$4:$B$9");
    change(&mut v, json!({ "do": "move", "sheet": 1, "row": 10, "col": 7 }));
    assert_eq!(refs(&v)[1..], ["Sheet1!$H$12:$H$17", "Sheet1!$I$12:$I$17"]);
    assert!(String::from_utf8_lossy(Package::read(&v.save().unwrap()).unwrap().part(&part).unwrap()).contains("pivotSource"));
    for _ in 0..4 {
        v.undo();
    }
    assert_eq!(refs(&v), was);
}

#[test]
fn opening_a_workbook_refreshes_only_what_asks_for_it() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "values", 3);
    let opened = |v: &mut SheetsView| {
        assert_eq!(ask(v, json!({ "ask": "refreshAll", "opening": true })), json!({ "left": [] }));
        v.can_undo()
    };
    v.set_input(1, CellRef::new(1, 3), "1000");
    // Its columns are wider than it needs, and stay so.
    v.set_column_width(0, 0, Some(300.0));
    assert!(!opened(&mut reopened(&mut v)));
    change(&mut v, json!({ "do": "setOptions", "patch": { "refreshOnOpen": true } }));
    let mut back = reopened(&mut v);
    assert!(opened(&mut back));
    assert_eq!(shown(&back, 0)[1], "North|1080");
    // Once it's what the data says, opening it changes nothing.
    assert!(!opened(&mut reopened(&mut back)));
}

#[test]
fn formulas_that_read_it_follow() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "values", 3);
    v.set_input(1, CellRef::new(0, 7), "=Sheet2!B6*2");
    v.set_input(1, CellRef::new(1, 7), "=GETPIVOTDATA(\"Sold\",Sheet2!A3,\"Region\",\"North\")");
    let read = |v: &SheetsView| [0, 1].map(|r| crate::display(&v.doc, 1, CellRef::new(r, 7)));
    assert_eq!(read(&v), ["920", "180"]);
    v.set_input(1, CellRef::new(1, 3), "1000");
    change(&mut v, json!({ "do": "refresh" }));
    assert_eq!(read(&v), ["2720", "1080"]);
    v.undo();
    assert_eq!(read(&v), ["920", "180"]);
    change(&mut v, json!({ "do": "sort", "field": 0, "down": true }));
    assert_eq!(read(&v), ["920", "180"]);
}

#[test]
fn it_stays_out_of_what_is_over_it_and_nothing_fills_into_it() {
    let mut v = sales();
    // Another one, right over the first, whose own filter would go into it.
    change(&mut v, json!({ "do": "move", "sheet": 0, "row": 30, "col": 0 }));
    ask(&mut v, json!({ "ask": "create", "sheet": 1, "source": "A1", "to": [0, 11, 0] }));
    let filter = json!({ "do": "place", "field": 4, "area": "filters" });
    let why = ask(&mut v, json!({ "ask": "change", "sheet": 0, "name": "PivotTable1", "op": filter, "over": true }));
    assert!(why["error"].as_str().unwrap().contains("overlap another PivotTable"), "{why}");
    // A fill from the cell over it, down beside a longer list, and subtotals of a list beside it.
    let mut v = sales();
    put(&mut v, "rows", 0);
    v.set_input(0, CellRef::new(1, 0), "1");
    for r in 0..9 {
        v.set_input(0, CellRef::new(r, 5), if r == 0 { "Kind" } else { ["a", "b"][r as usize % 2] });
        v.set_input(0, CellRef::new(r, 6), if r == 0 { "Sold" } else { "1" });
    }
    let was = shown(&v, 0);
    let over = CellRef::new(1, 0);
    assert!(!v.autofill(0, Range { start: over, end: over }, Range { start: over, end: CellRef::new(8, 0) }));
    let how = crate::view::subtotal::Subtotals { by: 5, columns: vec![6], function: 9, ..Default::default() };
    let list = CellRef::new(2, 5);
    assert!(v.subtotal(0, Range { start: list, end: list }, &how).unwrap_err().contains("PivotTable"));
    assert_eq!(shown(&v, 0), was);
}

#[test]
fn a_calculated_item_and_typed_ends_of_groups_count_right() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "columns", 1);
    put(&mut v, "values", 3);
    change(&mut v, json!({ "do": "setValue", "value": 0, "patch": { "function": "max" } }));
    change(&mut v, json!({ "do": "calculateItem", "field": 0, "name": "Both", "formula": "=North+South" }));
    // Ink, Paper and Pens: 60, 70 and 300, whose largest is 300.
    assert!(shown(&v, 0).contains(&"Both|60|70|300|300".to_string()), "{:?}", shown(&v, 0));
    let mut v = sales();
    put(&mut v, "rows", 2);
    put(&mut v, "values", 3);
    let by = json!({ "of": "dates", "units": ["days"], "start": "2026-01-15", "end": "2026-02-19", "step": 7 });
    change(&mut v, json!({ "do": "group", "field": 2, "by": by }));
    // The last of its groups starts on the day it ends.
    v.set_input(1, CellRef::new(2, 2), "2026-02-19");
    change(&mut v, json!({ "do": "refresh" }));
    let rows = shown(&v, 0);
    assert!(rows.contains(&"2/19/2026 - 2/19/2026|50".to_string()), "{rows:?}");
    assert!(rows.contains(&">2/19/2026|70".to_string()), "{rows:?}");
    // What's out of the groups can be left out too.
    let items = ask(&mut v, json!({ "ask": "items", "sheet": 0, "name": "PivotTable1", "field": 2 })).to_string();
    assert!(items.contains("<1/15/2026") && items.contains(">2/19/2026"), "{items}");
}

#[test]
fn a_pivot_chart_has_a_series_for_each_of_its_tables_columns() {
    let mut v = sales();
    put(&mut v, "rows", 0);
    put(&mut v, "columns", 1);
    put(&mut v, "values", 3);
    let made = ask(&mut v, json!({ "ask": "chart", "sheet": 0, "name": "PivotTable1", "kind": "line" }));
    assert_eq!(made, json!({ "chart": 0 }));
    let values = |v: &SheetsView| v.sheets()[0].charts[0].series.iter().map(|s| s.values.clone()).collect::<Vec<_>>();
    let three = ["Sheet2!$B$5:$B$6", "Sheet2!$C$5:$C$6", "Sheet2!$D$5:$D$6"];
    assert_eq!(values(&v), three);
    let xml = |v: &mut SheetsView| part(v, "xl/charts/chart1.xml");
    assert!(xml(&mut v).contains("<c:name>[Workbook.xlsx]Sheet2!PivotTable1</c:name>"), "{}", xml(&mut v));
    // One that's read back, with a look of its own.
    let look = r#"<c:spPr><a:ln w="50000"/></c:spPr><c:marker><c:symbol val="star"/></c:marker><c:cat>"#;
    let mut p = Package::read(&v.save().unwrap()).unwrap();
    let styled = xml(&mut v).replacen("<c:cat>", look, 1).replacen("<c:marker><c:symbol val=\"star\"/></c:marker><c:cat>", "<c:cat>", 0);
    p.replace("xl/charts/chart1.xml", styled.into_bytes()).unwrap();
    let mut back = SheetsView::open(&p.to_bytes().unwrap(), "book.xlsx").unwrap();
    change(&mut back, json!({ "do": "pick", "field": 1, "hidden": [1] }));
    assert_eq!(values(&back), three[..2]);
    change(&mut back, json!({ "do": "setOptions", "patch": { "name": "Money" } }));
    let now = xml(&mut back);
    assert!(now.contains("!Money</c:name>") && now.contains("star") && now.matches("<c:ser>").count() == 2, "{now}");
    // A trendline of its last series isn't its next one's.
    let trends = Some(vec![office_core::model::Trendline::default()]);
    let last = crate::view::SeriesPatch { index: 1, trends, ..Default::default() };
    assert!(back.set_chart(0, 0, &crate::view::ChartPatch { series: Some(last), ..Default::default() }));
    let mut again = reopened(&mut back);
    let named = |v: &mut SheetsView, op: Value| {
        assert!(ask(v, json!({ "ask": "change", "sheet": 0, "name": "Money", "op": op })).is_null());
    };
    named(&mut again, json!({ "do": "clearFilters" }));
    assert_eq!(values(&again), three);
    let now = xml(&mut again);
    let order: Vec<&str> = now.split("<c:order val=\"").skip(1).map(|s| &s[..1]).collect();
    assert_eq!((order.as_slice(), now.matches("<c:trendline>").count()), (["0", "1", "2"].as_slice(), 1), "{now}");
    // A sheet's new name goes along, and undo goes back through it all.
    again.rename_sheet(0, "Report");
    assert!(xml(&mut again).contains("Report!Money"));
    again.undo();
    again.undo();
    assert_eq!(values(&again), three[..2]);
    named(&mut again, json!({ "do": "delete" }));
    assert!(!xml(&mut again).contains("pivotSource"));
}

#[test]
fn counting_groups_someone_picked_counts_those_they_are_in() {
    let mut v = sales();
    v.set_input(1, CellRef::new(1, 1), "");
    change(&mut v, json!({ "do": "refresh" }));
    put(&mut v, "rows", 1);
    let items = ask(&mut v, json!({ "ask": "items", "sheet": 0, "name": "PivotTable1", "field": 1 }));
    let two: Vec<u64> = items
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| ["Ink", "Paper"].contains(&i["label"].as_str().unwrap()))
        .map(|i| i["item"].as_u64().unwrap())
        .collect();
    change(&mut v, json!({ "do": "group", "field": 1, "by": { "of": "items", "items": two } }));
    change(&mut v, json!({ "do": "place", "field": 5, "area": "values", "function": "count" }));
    assert_eq!(shown(&v, 0).last().unwrap(), "Grand Total|5");
}
