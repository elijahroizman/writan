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
