use office_core::formats::xlsx::chart::DRAWING_TYPE;
use office_core::opc::Package;
use office_engine::display::Item;
use office_engine::measure::FixedMeasurer;

use super::*;

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// A drawing with a frame for each slicer or timeline: its kind, its name and the last row it's over.
fn drawing(frames: &[(&str, &str, u32)]) -> String {
    let frames: String = frames
        .iter()
        .map(|(kind, name, to)| {
            let (year, requires) = if *kind == "slicer" { ("2010/slicer", "sle15") } else { ("2012/timeslicer", "tsle") };
            let at = |tag: &str, col: u32, row: u32| {
                format!("<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>")
            };
            format!(
                r#"<xdr:twoCellAnchor>{}{}<mc:AlternateContent><mc:Choice xmlns:{requires}="urn:x" Requires="{requires}"><xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="2" name="{name}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/{year}"><s:{kind} xmlns:s="http://schemas.microsoft.com/office/drawing/{year}" name="{name}"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback><xdr:sp><xdr:nvSpPr><xdr:cNvPr id="0" name=""/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr/><xdr:txBody><a:bodyPr/><a:p><a:r><a:t>This shape represents a slicer.</a:t></a:r></a:p></xdr:txBody></xdr:sp></mc:Fallback></mc:AlternateContent><xdr:clientData/></xdr:twoCellAnchor>"#,
                at("from", 4, 0),
                at("to", 9, *to)
            )
        })
        .collect();
    format!(
        r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">{frames}</xdr:wsDr>"#
    )
}

/// `v`'s workbook with these parts: each one's name, what kind it is, the part it's related to and its markup.
fn with_parts(v: &mut SheetsView, parts: &[(&str, &str, &str, String)]) -> SheetsView {
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let root = pkg.part("xl/worksheets/sheet1.xml").map(|b| String::from_utf8(b.to_vec()).unwrap()).unwrap();
    for (name, kind, source, xml) in parts {
        let content_type = if *kind == "drawing" { DRAWING_TYPE.to_string() } else { format!("application/vnd.ms-excel.{kind}+xml") };
        pkg.put(name, xml.clone().into_bytes(), &content_type);
        let id = pkg.relate(source, kind, name).unwrap();
        if *kind == "drawing" {
            let link = format!(r#"<drawing xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="{id}"/>"#);
            let end = if root.contains("<tableParts") { "<tableParts" } else { "</worksheet>" };
            let sheet = root.replacen(end, &format!("{link}{end}"), 1);
            pkg.put("xl/worksheets/sheet1.xml", sheet.into_bytes(), office_core::opc::content_types::types::XLSX_SHEET);
        }
    }
    SheetsView::open(&pkg.to_bytes().unwrap(), "slicers.xlsx").unwrap()
}

/// What each slicer says, in order, and the color last filled before it: its button's.
fn shown(v: &mut SheetsView) -> Vec<Vec<(String, String)>> {
    fn walk(items: &[Item], fill: &mut String, out: &mut Vec<(String, String)>) {
        for item in items {
            match item {
                Item::Text { text, .. } => out.push((text.trim().to_string(), fill.clone())),
                Item::Rect { fill: Some(c), .. } | Item::Path { fill: Some(c), .. } => fill.clone_from(c),
                Item::Group { items, .. } => walk(items, fill, out),
                _ => {}
            }
        }
    }
    let shapes = v.paint_shapes(&mut FixedMeasurer::default(), 0);
    let one = |items: &[Item]| {
        let mut out = Vec::new();
        walk(items, &mut String::new(), &mut out);
        out
    };
    shapes.iter().map(|(_, items)| one(items)).collect()
}

fn says(shown: &[(String, String)]) -> Vec<&str> {
    shown.iter().map(|(text, _)| text.as_str()).collect()
}

/// A table of a region and an amount for each row, and a slicer for its regions.
fn table_slicer(attrs: &str, to: u32) -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (row, (region, amount)) in
        [("Region", "Amount"), ("West", "1"), ("East", "2"), ("North", "3"), ("East", "4"), ("", "5")].iter().enumerate()
    {
        v.set_input(0, CellRef::new(row as u32, 0), region);
        v.set_input(0, CellRef::new(row as u32, 1), amount);
    }
    v.create_table(0, Range::parse("A1:B6").unwrap()).unwrap();
    let cache = format!(
        r#"<slicerCacheDefinition xmlns="{X14}" xmlns:x="{MAIN}" name="Slicer_Region" sourceName="Region"><extLst><x:ext uri="{{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}}"><x15:tableSlicerCache xmlns:x15="{X15}" tableId="1" column="1"/></x:ext></extLst></slicerCacheDefinition>"#
    );
    let view = format!(
        r#"<slicers xmlns="{X14}"><slicer name="Region 1" cache="Slicer_Region" caption="Where" {attrs} rowHeight="190500"/></slicers>"#
    );
    with_parts(
        &mut v,
        &[
            ("xl/drawings/drawing1.xml", "drawing", "xl/worksheets/sheet1.xml", drawing(&[("slicer", "Region 1", to)])),
            ("xl/slicers/slicer1.xml", "slicer", "xl/worksheets/sheet1.xml", view),
            ("xl/slicerCaches/slicerCache1.xml", "slicerCache", "xl/workbook.xml", cache),
        ],
    )
}

#[test]
fn a_tables_slicer_shows_its_columns_values_and_follows_its_filter() {
    let mut v = table_slicer("", 12);
    let (on, off) = ("#b4c7e7", "#ffffff");
    let all = |v: &mut SheetsView| shown(v).remove(0);
    let before = all(&mut v);
    assert_eq!(says(&before), ["Where", "East", "North", "West", "(blank)"]);
    assert!(before[1..].iter().all(|(_, fill)| fill == on), "nothing is filtered: {before:?}");
    assert!(v.pictures(0)[0].live);

    v.set_filter(0, CellRef::new(0, 0), &["West".into(), "".into()], None).unwrap();
    let fills = |v: &mut SheetsView| all(v)[1..].iter().map(|(_, fill)| fill.clone()).collect::<Vec<_>>();
    assert_eq!(fills(&mut v), [on, on, off, off]);
    // What another column's filter leaves nothing of goes last.
    v.clear_filter(0, CellRef::new(0, 0)).unwrap();
    v.set_filter(0, CellRef::new(0, 1), &["2".into(), "4".into()], None).unwrap();
    let after = all(&mut v);
    assert_eq!(says(&after), ["Where", "North", "West", "(blank)", "East"]);
    assert_eq!(after[4].1, "#dae3f3", "picked, with nothing to show");

    // It's saved as it was, and moves with its cells.
    let saved = Package::read(&v.save().unwrap()).unwrap();
    assert!(saved.has("xl/slicers/slicer1.xml") && saved.has("xl/slicerCaches/slicerCache1.xml"));
    v.shift_rows(0, 0, 2);
    let drawing = String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part("xl/drawings/drawing1.xml").unwrap().to_vec()).unwrap();
    assert!(
        drawing.contains("<xdr:row>2</xdr:row>") && drawing.contains("name=\"Region 1\"") && drawing.contains("mc:Fallback"),
        "{drawing}"
    );
}

fn ask(v: &mut SheetsView, ask: serde_json::Value) -> serde_json::Value {
    serde_json::from_str(&v.pivot(&mut FixedMeasurer::default(), &ask.to_string())).unwrap()
}

fn slicers(v: &mut SheetsView, sheet: usize) -> serde_json::Value {
    ask(v, serde_json::json!({ "ask": "slicers", "slicer": "list", "sheet": sheet }))
}

fn change(v: &mut SheetsView, name: &str, op: serde_json::Value) {
    let done = ask(v, serde_json::json!({ "ask": "slicers", "slicer": "change", "sheet": 0, "name": name, "op": op }));
    assert_eq!(done, serde_json::Value::Null, "{op}");
}

fn parts(v: &mut SheetsView) -> Vec<String> {
    let mut names: Vec<String> = Package::read(&v.save().unwrap()).unwrap().part_names().map(str::to_string).collect();
    names.sort();
    names
}

fn part(v: &mut SheetsView, name: &str) -> String {
    String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part(name).unwrap().to_vec()).unwrap()
}

fn reopened(v: &mut SheetsView) -> SheetsView {
    SheetsView::open(&v.save().unwrap(), "slicers.xlsx").unwrap()
}

/// The items a slicer picks, by what they show.
fn picked(view: &serde_json::Value) -> Vec<&str> {
    let items = view["slicer"]["items"].as_array().unwrap();
    items.iter().filter(|i| i["on"] == true).map(|i| i["label"].as_str().unwrap()).collect()
}

fn orders() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    let rows = ["Region,Day,Sold", "West,2025-11-02,1", "East,2026-01-05,2", "North,2026-02-10,3", "East,2026-02-20,4"];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.split(',').enumerate() {
            v.set_input(0, CellRef::new(r as u32, c as u32), text);
        }
    }
    v
}

#[test]
fn a_new_slicer_filters_its_table_and_goes_again() {
    use serde_json::json;
    let mut v = orders();
    v.create_table(0, Range::parse("A1:C5").unwrap()).unwrap();
    let before = parts(&mut v);
    let add = json!({ "ask": "slicers", "slicer": "add", "sheet": 0, "of": { "table": "Table1" }, "fields": ["Region", "Sold"] });
    assert_eq!(ask(&mut v, add), json!({ "names": ["Region", "Sold"] }));
    let mut back = reopened(&mut v);
    for v in [&mut v, &mut back] {
        let list = slicers(v, 0);
        assert_eq!((list[0]["table"].clone(), picked(&list[0])), (json!("Table1"), vec!["East", "North", "West"]));
        assert_eq!(v.pictures(0).iter().filter(|p| p.slicer.is_some()).count(), 2);
    }
    let drawing = part(&mut v, "xl/drawings/drawing1.xml");
    assert!(drawing.contains(r#"editAs="absolute""#) && drawing.contains(r#"Requires="sle15""#), "{drawing}");
    let book = part(&mut v, "xl/workbook.xml");
    assert!(book.contains(r#"<definedName name="Slicer_Region">#N/A</definedName>"#), "{book}");
    // Excel knows them by Microsoft's own relationships.
    for (from, kind) in [("xl/_rels/workbook.xml.rels", "slicerCache"), ("xl/worksheets/_rels/sheet1.xml.rels", "slicer")] {
        let rels = part(&mut v, from);
        assert!(rels.contains(&format!(r#"Type="http://schemas.microsoft.com/office/2007/relationships/{kind}""#)), "{rels}");
    }
    // Picking is filtering, and undo takes it back.
    change(&mut back, "Region", json!({ "do": "pick", "keys": ["East"] }));
    let hidden = |v: &SheetsView| (1..5).filter(|r| v.grids.get(&0).is_some_and(|g| g.height(*r) == 0.0)).collect::<Vec<u32>>();
    let list = slicers(&mut back, 0);
    assert_eq!((picked(&list[0]), list[0]["filtered"].clone(), hidden(&back)), (vec!["East"], json!(true), vec![1, 3]));
    back.undo();
    assert!(slicers(&mut back, 0)[0]["filtered"] == false && hidden(&back).is_empty());
    // It's moved, looks another way, and is there after saving.
    change(&mut back, "Region", json!({ "do": "place", "x": 300.0, "y": 40.0, "w": 200.0, "h": 120.0 }));
    change(
        &mut back,
        "Region",
        json!({ "do": "set", "patch": { "caption": "Where", "columns": 2, "style": "SlicerStyleDark2", "descending": true, "hideEmpty": true } }),
    );
    let was = slicers(&mut back, 0);
    assert_eq!((was[0]["caption"].clone(), was[0]["slicer"]["columns"].clone()), (json!("Where"), json!(2)));
    assert_eq!(was[0]["slicer"]["items"][0]["label"], "West");
    let mut again = reopened(&mut back);
    assert_eq!(slicers(&mut again, 0), was);
    let shape = again.pictures(0).iter().find(|p| p.slicer.as_deref() == Some("Region")).map(|p| (p.x, p.y, p.w, p.h)).unwrap();
    assert_eq!(shape, (300.0, 40.0, 200.0, 120.0));
    // Without them the workbook has just what it had.
    change(&mut again, "Region", json!({ "do": "remove" }));
    change(&mut again, "Sold", json!({ "do": "remove" }));
    assert_eq!(parts(&mut again), before);
    let book = part(&mut again, "xl/workbook.xml");
    assert!(!book.contains("licer") && !part(&mut again, "xl/worksheets/sheet1.xml").contains("licer"), "{book}");
    again.undo();
    again.undo();
    assert_eq!(slicers(&mut again, 0), was);
}

#[test]
fn slicers_and_timelines_filter_pivot_tables() {
    use serde_json::json;
    let mut v = orders();
    ask(&mut v, json!({ "ask": "create", "sheet": 0, "source": "A1" }));
    let place = |v: &mut SheetsView, name: &str, field: usize, area: &str| {
        let op = json!({ "do": "place", "field": field, "area": area });
        assert!(ask(v, json!({ "ask": "change", "sheet": 0, "name": name, "op": op })).is_null());
    };
    place(&mut v, "PivotTable1", 0, "rows");
    place(&mut v, "PivotTable1", 2, "values");
    ask(&mut v, json!({ "ask": "create", "sheet": 0, "source": "Sheet1!A1:C5", "to": [0, 2, 6] }));
    place(&mut v, "PivotTable2", 2, "values");
    let of = json!({ "on": 0, "pivot": "PivotTable1" });
    assert_eq!(
        ask(&mut v, json!({ "ask": "slicers", "slicer": "fields", "of": of })),
        json!([["Region", false], ["Day", true], ["Sold", false]])
    );
    let mut add = |fields: serde_json::Value, timeline: bool| {
        ask(&mut v, json!({ "ask": "slicers", "slicer": "add", "sheet": 0, "of": of, "fields": fields, "timeline": timeline }))
    };
    assert_eq!(add(json!(["Region", "Sold"]), false), json!({ "names": ["Region", "Sold"] }));
    assert_eq!(add(json!(["Day"]), true), json!({ "names": ["Day"] }));
    let total = |v: &SheetsView, at: &str| crate::display(&v.doc, 0, CellRef::parse(at).unwrap());
    let mut back = reopened(&mut v);
    // Excel calls a file damaged when it lists a part as plain XML.
    let saved = Package::read(&v.save().unwrap()).unwrap();
    let plain: Vec<String> = saved.part_names().filter(|p| saved.content_type(p) == Some("application/xml")).map(str::to_string).collect();
    assert!(plain.is_empty(), "{plain:?}");
    // Making one bigger isn't taken for its cells getting bigger, which would be put right.
    let width = |v: &mut SheetsView| v.pictures(0).iter().find(|p| p.slicer.as_deref() == Some("Day")).unwrap().w.round();
    change(&mut back, "Day", json!({ "do": "place", "x": 500, "y": 40, "w": 480, "h": 150 }));
    assert_eq!(width(&mut back), 480.0);
    let east = slicers(&mut back, 0)[0]["slicer"]["items"][0].clone();
    assert_eq!(east["label"], "East");
    change(&mut back, "Region", json!({ "do": "pick", "keys": [east["key"]] }));
    assert_eq!((total(&back, "A4"), total(&back, "B5"), total(&back, "G4")), ("East".into(), "6".into(), "10".into()));
    // The dates aren't in the table, and count all the same.
    change(&mut back, "Day", json!({ "do": "range", "from": "2026-02-01", "to": "2026-02-28" }));
    assert_eq!(total(&back, "B5"), "4");
    let line = slicers(&mut back, 0)[2]["line"].clone();
    assert_eq!((line["from"].clone(), line["to"].clone()), (json!("2026-02-01"), json!("2026-02-28")));
    let cache = part(&mut back, "xl/timelineCaches/timelineCache1.xml");
    assert!(
        cache.contains(r#"filterType="dateBetween""#)
            && cache.contains(r#"<bounds startDate="2025-01-01T00:00:00" endDate="2027-01-01T00:00:00"/>"#),
        "{cache}"
    );
    // Another table of the same data can go by it too.
    change(&mut back, "Day", json!({ "do": "connect", "sheet": 0, "pivot": "PivotTable2", "on": true }));
    assert_eq!(total(&back, "G4"), "7");
    let mut again = reopened(&mut back);
    assert_eq!(slicers(&mut again, 0), slicers(&mut back, 0));
    // A new name goes along, and so does a table that leaves.
    let named = json!({ "do": "setOptions", "patch": { "name": "Sales" } });
    assert!(ask(&mut again, json!({ "ask": "change", "sheet": 0, "name": "PivotTable1", "op": named })).is_null());
    assert_eq!(slicers(&mut again, 0)[0]["pivots"][0], json!({ "sheet": 0, "name": "Sales", "on": true }));
    assert!(ask(&mut again, json!({ "ask": "change", "sheet": 0, "name": "Sales", "op": { "do": "delete" } })).is_null());
    let left = slicers(&mut again, 0);
    assert_eq!((left.as_array().unwrap().len(), left[0]["name"].clone()), (1, json!("Day")));
    change(&mut again, "Day", json!({ "do": "range", "from": null, "to": null }));
    assert_eq!(total(&again, "G4"), "10");
    assert!(part(&mut again, "xl/timelineCaches/timelineCache1.xml").contains(r#"filterType="unknown""#));
}

#[test]
fn everyone_editing_together_has_the_same_slicers() {
    use office_engine::collab::TestRoom;
    use serde_json::json;
    let mut v = orders();
    v.create_table(0, Range::parse("A1:C5").unwrap()).unwrap();
    ask(&mut v, json!({ "ask": "slicers", "slicer": "add", "sheet": 0, "of": { "table": "Table1" }, "fields": ["Region"] }));
    let bytes = v.save().unwrap();
    let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "book.xlsx").unwrap()).collect());
    fn same(room: &mut TestRoom<SheetsView>) -> serde_json::Value {
        room.sync();
        let [a, b] = room.views.as_mut_slice() else { panic!("two copies") };
        let (one, two) = (slicers(a, 0), slicers(b, 0));
        assert_eq!((one.clone(), parts(a)), (two, parts(b)));
        one
    }
    // One picks while the other moves it, adds another and puts rows in.
    change(&mut room.views[0], "Region", json!({ "do": "pick", "keys": ["East"] }));
    change(&mut room.views[1], "Region", json!({ "do": "place", "x": 400.0, "y": 10.0, "w": 150.0, "h": 150.0 }));
    let list = same(&mut room);
    assert_eq!(picked(&list[0]), ["East"]);
    let add = json!({ "ask": "slicers", "slicer": "add", "sheet": 0, "of": { "table": "Table1" }, "fields": ["Day"] });
    ask(&mut room.views[1], add);
    room.views[0].shift_rows(0, 0, 2);
    let list = same(&mut room);
    assert_eq!((list[0]["name"].clone(), list[1]["name"].clone()), (json!("Region"), json!("Day")));
    change(&mut room.views[0], "Day", json!({ "do": "remove" }));
    change(&mut room.views[1], "Region", json!({ "do": "set", "patch": { "caption": "Where" } }));
    // They're in one part, so the first change counts, and the other's author is told.
    let list = same(&mut room);
    assert_eq!((list.as_array().unwrap().len(), list[0]["caption"].clone()), (1, json!("Region")));
    change(&mut room.views[1], "Region", json!({ "do": "set", "patch": { "caption": "Where" } }));
    assert_eq!(same(&mut room)[0]["caption"], "Where");
}

#[test]
fn slicers_go_with_what_they_pick_from() {
    use serde_json::json;
    let mut v = orders();
    v.create_table(0, Range::parse("A1:C5").unwrap()).unwrap();
    let before = parts(&mut v);
    let add = json!({ "ask": "slicers", "slicer": "add", "sheet": 0, "of": { "table": "Table1" }, "fields": ["Region", "Sold"] });
    ask(&mut v, add);
    v.shift_cols(0, 0, -1);
    ask(&mut v, json!({ "ask": "slicers", "slicer": "tidy" }));
    let list = slicers(&mut v, 0);
    assert_eq!((list.as_array().unwrap().len(), list[0]["name"].clone()), (1, json!("Sold")));
    v.shift_rows(0, 0, -9);
    ask(&mut v, json!({ "ask": "slicers", "slicer": "tidy" }));
    assert_eq!(slicers(&mut v, 0), json!([]));
    assert!(parts(&mut v).iter().all(|p| before.contains(p)), "{:?}", parts(&mut v));
}

/// What's changed after a copy was written comes back over that copy, or is kept whole: writing relates the
/// workbook's parts otherwise than they are here.
#[test]
fn a_crash_after_saving_loses_nothing() {
    use office_engine::collab::JournalTake;
    use serde_json::json;
    type Change = fn(&mut SheetsView);
    let all: [(&str, Change); 22] = [
        ("slicer", |v| {
            let of = json!({ "table": "Table1" });
            ask(v, json!({ "ask": "slicers", "slicer": "add", "sheet": 0, "of": of, "fields": ["Region"] }));
        }),
        ("table", |v| _ = v.create_table(0, Range::parse("H1:I3").unwrap()).unwrap()),
        ("pivot", |v| _ = ask(v, json!({ "ask": "create", "sheet": 0, "source": "Sheet1!A1:B5" }))),
        ("chart", |v| _ = v.add_chart(0, Range::parse("A1:B5").unwrap(), office_core::model::ChartKind::Bar).unwrap()),
        ("note", |v| {
            v.comment(0, &serde_json::from_value(json!({ "do": "add", "row": 1, "col": 0, "note": true, "id": "{6F1C1B53-0F5B-4C3B-9B0C-0D6B1B0C3A11}", "author": "Ann", "date": "2026-01-01T00:00:00", "text": "Seen" })).unwrap()).unwrap()
        }),
        ("link", |v| v.set_link(0, Range::parse("A3").unwrap(), Some("https://example.com")).unwrap()),
        ("typing", |v| v.set_input(0, CellRef::new(1, 1), "text")),
        ("filter", |v| v.set_filter(0, CellRef::new(0, 0), &["North".into()], None).unwrap()),
        ("row", |v| v.shift_rows(0, 1, 1)),
        ("new sheet", |v| v.add_sheet()),
        ("sheet renamed", |v| v.rename_sheet(1, "Other")),
        ("sheet deleted", |v| v.delete_sheet(1)),
        ("sheet moved", |v| v.move_sheet(0, 1)),
        ("chart retitled", |v| assert!(v.set_chart(0, 0, &serde_json::from_value(json!({ "title": "Sold" })).unwrap()))),
        ("chart deleted", |v| v.delete_chart(0, 0)),
        ("link changed", |v| v.set_link(0, Range::parse("A4").unwrap(), Some("https://example.com/two")).unwrap()),
        ("wider", |v| v.set_column_width(0, 0, Some(200.0))),
        ("merged", |v| v.toggle_merge(0, Range::parse("K1:L2").unwrap())),
        ("frozen", |v| v.freeze(0, 1, 0).unwrap()),
        ("sparklines", |v| {
            _ = ask(v, json!({ "ask": "sparks", "spark": "add", "sheet": 0, "data": "B2:B5", "to": "E2", "kind": "line", "patch": {} }))
        }),
        ("sparklines restyled", |v| {
            ask(
                v,
                json!({ "ask": "sparks", "spark": "set", "sheet": 0, "range": { "r0": 0, "c0": 6, "r1": 0, "c1": 6 }, "patch": { "colors": { "series": "#FF0000" } } }),
            );
        }),
        ("undone", |v| assert!(v.undo())),
    ];
    // Whether `change` is in the log, which then has to bring it back. Otherwise the workbook is kept whole.
    fn crash(v: &mut SheetsView, name: &str, change: impl FnOnce(&mut SheetsView)) -> bool {
        v.recovery_start();
        let mut crashed = SheetsView::open(&v.save().unwrap(), "book.xlsx").unwrap();
        change(v);
        match v.recovery_take() {
            JournalTake::Delta(log) => {
                assert!(crashed.recovery_apply(&log), "{name}");
                assert_eq!(seen(&mut crashed), seen(v), "{name}");
                true
            }
            JournalTake::Invalidated => false,
            JournalTake::Empty => panic!("{name} changed nothing"),
        }
    }
    for (base, (name, change)) in (0..4).flat_map(|base| all.map(|c| (base, c))) {
        // A sheet with nothing but cells and a chart, and what can be done with it.
        let bare = base == 3;
        if bare && !["chart", "typing", "link", "row", "wider", "chart retitled", "undone"].contains(&name) {
            continue;
        }
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for (row, (region, n)) in
            [("Region", "Sales"), ("North", "1"), ("South", "2"), ("East", "3"), ("West", "4")].into_iter().enumerate()
        {
            v.set_input(0, CellRef::new(row as u32, 0), region);
            v.set_input(0, CellRef::new(row as u32, 1), n);
        }
        if !bare {
            v.create_table(0, Range::parse("A1:B5").unwrap()).unwrap();
            // One that's there already.
            ask(&mut v, json!({ "ask": "sparks", "spark": "add", "sheet": 0, "data": "B2:B5", "to": "G1", "kind": "line", "patch": {} }));
        }
        v.add_sheet();
        if name == "undone" {
            v.add_sheet();
        }
        let made = |name: &str| all.iter().find(|c| c.0 == name).unwrap().1;
        if base == 1 || base == 2 {
            let media = v.add_header_picture("image/png", b"a picture");
            v.set_page_setup(
                0,
                &serde_json::from_value(json!({ "pictures": { "LH": { "media": media, "width": 72.0, "height": 36.0 } } })).unwrap(),
            )
            .unwrap();
            ["chart", "slicer", "link changed"].iter().for_each(|n| made(n)(&mut v));
            v.comment(0, &serde_json::from_value(json!({ "do": "add", "row": 2, "col": 0, "note": true, "id": "{6F1C1B53-0F5B-4C3B-9B0C-0D6B1B0C3A12}", "author": "Ann", "date": "2026-01-01T00:00:00", "text": "Old" })).unwrap()).unwrap();
        } else if bare || name.starts_with("chart ") {
            made("chart")(&mut v);
        }
        if base == 2 {
            v = reopened(&mut v);
            v.set_input(0, CellRef::new(8, 0), "after");
        }
        let name = &format!("{base} {name}");
        let undone = name.ends_with("undone");
        let logged = [
            crash(&mut v, name, change),
            crash(&mut v, &format!("{name}, then undone"), |v| assert!(if undone { v.redo() } else { v.undo() })),
            crash(&mut v, &format!("{name}, again"), |v| assert!(if undone { v.undo() } else { v.redo() })),
        ];
        // What's done often doesn't need a whole copy each time.
        let rare = ["slicer", "table", "pivot", "row", "deleted", "undone"].iter().any(|n| name.ends_with(n));
        let imported = base == 2 && name.contains("chart");
        assert!(rare || imported || logged == [true; 3], "{name}: {logged:?}");
    }
}

/// What a workbook says once it's saved and opened: its sheets' cells, links, notes and tables, and what's over them.
fn seen(v: &mut SheetsView) -> serde_json::Value {
    let pkg = Package::read(&v.save().unwrap()).unwrap();
    fn texts(el: &office_core::xml::Element, out: &mut Vec<String>) {
        if matches!(el.local.as_str(), "t" | "f") {
            out.push(el.text());
        }
        el.elements().for_each(|e| texts(e, out));
    }
    // What each sheet's drawing has, and what the charts are called and show.
    let mut drawn: Vec<(usize, Vec<String>)> = Vec::new();
    for name in pkg.part_names().filter(|n| n.ends_with(".xml") && (n.starts_with("xl/drawings/") || n.starts_with("xl/charts/"))) {
        let xml = pkg.xml_shared(name).unwrap();
        let mut said = Vec::new();
        texts(&xml.root, &mut said);
        drawn.push((if name.contains("drawing") { xml.root.elements().count() } else { 0 }, said));
    }
    drawn.sort();
    let sheets: Vec<Vec<String>> = (1..=v.sheets().len())
        .filter_map(|n| {
            Some(pkg.xml_shared(&format!("xl/worksheets/sheet{n}.xml")).ok()?.root.elements().map(|e| e.local.to_string()).collect())
        })
        .collect();
    serde_json::json!([drawn, sheets, said(v)])
}

fn said(v: &mut SheetsView) -> serde_json::Value {
    let mut v = reopened(v);
    let sheets = 0..v.sheets().len();
    let cells = |v: &SheetsView, i: usize| {
        let all = (0..12).flat_map(|r| (0..12).map(move |c| CellRef::new(r, c)));
        all.map(|at| crate::display(&v.doc, i, at)).collect::<Vec<_>>()
    };
    let all = sheets.map(|i| {
        let hidden: Vec<bool> = (0..12).map(|r| v.grid(i).height(r) == 0.0).collect();
        let over = (
            slicers(&mut v, i),
            ask(&mut v, serde_json::json!({ "ask": "sparks", "spark": "list", "sheet": i })),
            v.sheets()[i].charts.len(),
            v.comments(i).len(),
        );
        serde_json::json!([v.sheets()[i].name, cells(&v, i), hidden, over, v.tables(i).len(), v.sheets()[i].pictures.len()])
    });
    all.collect()
}

/// A list of days, regions and bags in a table, with a slicer of it, and then a PivotTable with a timeline and a slicer.
fn sliced_both_ways() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (r, row) in [["Day", "Region", "Bags"], ["1/2/2026", "North", "4"], ["2/3/2026", "South", "6"]].iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            v.set_input(0, CellRef::new(r as u32, c as u32), text);
        }
    }
    v.create_table(0, Range::parse("A1:C3").unwrap()).unwrap();
    let add = |v: &mut SheetsView, of: &serde_json::Value, field: &str, timeline: bool| {
        let add = serde_json::json!({ "ask": "slicers", "slicer": "add", "sheet": 0, "of": of, "fields": [field], "timeline": timeline });
        let made = ask(v, add);
        assert!(made.get("error").is_none(), "{made}");
    };
    add(&mut v, &serde_json::json!({ "table": "Table1" }), "Region", false);
    let made = ask(&mut v, serde_json::json!({ "ask": "create", "sheet": 0, "source": "Table1", "to": [0, 0, 8] }));
    let of = serde_json::json!({ "on": 0, "pivot": made["name"] });
    add(&mut v, &of, "Day", true);
    add(&mut v, &of, "Region", false);
    v
}

/// What's listed in the extensions of a part, in order.
fn listed(bytes: &[u8], part: &str) -> Vec<String> {
    let root = Package::read(bytes).unwrap().xml(part).unwrap().root;
    let exts = root.child(MAIN, "extLst").unwrap().elements();
    exts.map(|e| format!("{} {}", e.elements().next().unwrap().local, &e.attr("uri").unwrap()[1..5])).collect()
}

#[test]
fn a_pivot_tables_slicers_are_listed_before_a_tables() {
    let mut v = sliced_both_ways();
    let bytes = v.save().unwrap();
    let order = ["slicerCaches BBE1", "timelineCacheRefs D0CA", "slicerCaches 46BE"];
    assert_eq!(listed(&bytes, "xl/workbook.xml"), order);
    assert_eq!(listed(&bytes, "xl/worksheets/sheet1.xml"), ["slicerList A876", "slicerList 3A4C", "timelineRefs 7E03"]);

    // A file Writan saved in the order they were made gets Excel's.
    let mut pkg = Package::read(&bytes).unwrap();
    let mut workbook = pkg.xml("xl/workbook.xml").unwrap();
    workbook.root.child_mut(MAIN, "extLst").unwrap().children.reverse();
    let kind = pkg.content_type("xl/workbook.xml").unwrap().to_string();
    pkg.put_xml("xl/workbook.xml", &workbook, &kind);
    let old = pkg.to_bytes().unwrap();
    assert_ne!(listed(&old, "xl/workbook.xml"), order);
    let mut old = SheetsView::open(&old, "Book.xlsx").unwrap();
    assert_eq!(listed(&old.save().unwrap(), "xl/workbook.xml"), order);
}

#[test]
#[ignore = "needs dotnet"]
fn workbooks_fit_offices_formats() {
    let mut v = sliced_both_ways();
    v.set_input(0, CellRef::parse("E2").unwrap(), "=SUM(Table1[Bags])");
    v.set_input(0, CellRef::parse("E3").unwrap(), "=SORT(Table1[Region])");
    let name = names::Name { name: "TWICE".into(), sheet: None, refers: "=LAMBDA(x,x*2)".into() };
    v.set_name(None, Some(name), 0).unwrap();
    let id = Some("{1E5C0A6B-0A0B-4C0D-8E0F-101112131415}".to_string());
    v.add_chart_as(0, Range::parse("A1:B5").unwrap(), office_core::model::ChartKind::Column, false, id).unwrap();
    office_engine::testing::fits_office("workbook.xlsx", &v.save().unwrap());
    office_engine::testing::fits_office("grown.xlsx", &grow::tests::grown().save().unwrap());
}
