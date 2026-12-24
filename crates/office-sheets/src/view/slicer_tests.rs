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

#[test]
fn a_slicer_too_small_for_its_items_scrolls() {
    // Room for two rows, one column and then two.
    assert_eq!(says(&shown(&mut table_slicer(r#"startItem="1""#, 5))[0]), ["Where", "North", "West"]);
    assert_eq!(says(&shown(&mut table_slicer(r#"startItem="9""#, 5))[0]), ["Where", "West", "(blank)"]);
    assert_eq!(says(&shown(&mut table_slicer(r#"columnCount="2" showCaption="0""#, 4))[0]), ["East", "North", "West", "(blank)"]);
}

#[test]
fn a_slicer_grouped_with_a_shape_shows_in_its_place() {
    let mut v = table_slicer("", 12);
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part("xl/drawings/drawing1.xml").unwrap().to_vec()).unwrap();
    let (start, end) = (xml.find("<mc:Alt").unwrap(), xml.find("</mc:AlternateContent>").unwrap() + "</mc:AlternateContent>".len());
    let frame = xml[start..end]
        .replace(r#"<a:off x="0" y="0"/><a:ext cx="0" cy="0"/>"#, r#"<a:off x="952500" y="0"/><a:ext cx="952500" cy="1905000"/>"#);
    let group = format!(
        r#"<xdr:grpSp><xdr:nvGrpSpPr><xdr:cNvPr id="3" name="Group"/><xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="1905000"/><a:chOff x="0" y="0"/><a:chExt cx="1905000" cy="1905000"/></a:xfrm></xdr:grpSpPr>{frame}</xdr:grpSp>"#
    );
    pkg.replace("xl/drawings/drawing1.xml", format!("{}{group}{}", &xml[..start], &xml[end..]).into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "slicers.xlsx").unwrap();
    assert_eq!(says(&shown(&mut v)[0]), ["Where", "East", "North", "West", "(blank)"]);
    // In the right half of the group, wherever that is now.
    let wide = v.pictures(0)[0].w;
    let shapes = v.paint_shapes(&mut FixedMeasurer::default(), 0);
    fn left(items: &[Item]) -> f64 {
        items.iter().map(|i| if let Item::Group { x, items, .. } = i { x + left(items) } else { 0.0 }).fold(0.0, f64::max)
    }
    assert!((left(&shapes[0].1) - wide / 2.0).abs() < wide / 10.0, "{} of {wide}", left(&shapes[0].1));
}

#[test]
fn a_pivot_tables_slicer_lists_the_caches_items_in_the_workbooks_style() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, CellRef::new(0, 0), "1");
    let cache = format!(
        r#"<slicerCacheDefinition xmlns="{X14}" name="Slicer_When" sourceName="When"><data><tabular pivotCacheId="77"><items count="4"><i x="2" s="1"/><i x="0"/><i x="3" s="1" nd="1"/><i x="1"/></items></tabular></data></slicerCacheDefinition>"#
    );
    let pivot = |id: u32, items: &str| {
        format!(
            r#"<pivotCacheDefinition xmlns="{MAIN}"><cacheFields count="1"><cacheField name="When" numFmtId="0"><sharedItems>{items}</sharedItems></cacheField></cacheFields><extLst><ext uri="{{725AE2AE-9491-48be-B2B4-4EB974FC3084}}"><x14:pivotCacheDefinition xmlns:x14="{X14}" pivotCacheId="{id}"/></ext></extLst></pivotCacheDefinition>"#
        )
    };
    let view = format!(
        r#"<slicers xmlns="{X14}"><slicer name="When" cache="slicer_when" caption="When" style="Mine" rowHeight="190500"/></slicers>"#
    );
    let mut v = with_parts(
        &mut v,
        &[
            ("xl/drawings/drawing1.xml", "drawing", "xl/worksheets/sheet1.xml", drawing(&[("slicer", "When", 12)])),
            ("xl/slicers/slicer1.xml", "slicer", "xl/worksheets/sheet1.xml", view),
            ("xl/slicerCaches/slicerCache1.xml", "slicerCache", "xl/workbook.xml", cache),
            ("xl/pivotCache/pivotCacheDefinition1.xml", "pivotCacheDefinition", "xl/workbook.xml", pivot(76, r#"<s v="Not this"/>"#)),
            (
                "xl/pivotCache/pivotCacheDefinition2.xml",
                "pivotCacheDefinition",
                "xl/workbook.xml",
                pivot(77, r#"<d v="2026-08-01T00:00:00"/><n v="1.5"/><s v="Later"/><m/>"#),
            ),
        ],
    );
    assert_eq!(says(&shown(&mut v)[0]), ["When", "Later", "8/1/2026", "1.5", "(blank)"]);

    // A style of the workbook's own: its whole with the tables', and its buttons in the slicers' own list.
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let styles = String::from_utf8(pkg.part("xl/styles.xml").unwrap().to_vec()).unwrap();
    let (head, _) = styles.split_once("<dxfs").unwrap_or_else(|| styles.split_once("</styleSheet>").unwrap());
    let fill = |color: &str| format!(r#"<fill><patternFill><bgColor rgb="FF{color}"/></patternFill></fill>"#);
    let styles = format!(
        r#"{head}<dxfs count="1"><dxf><font><color rgb="FFEEEEEE"/></font>{}</dxf></dxfs><tableStyles count="1"><tableStyle name="Mine" pivot="0" table="0" count="2"><tableStyleElement type="wholeTable" dxfId="0"/></tableStyle></tableStyles><extLst><ext uri="{{46F421CA-312F-682f-3DD2-61675219B42D}}" xmlns:x14="{X14}"><x14:dxfs count="2"><dxf>{}</dxf><dxf>{}</dxf></x14:dxfs></ext><ext uri="{{EB79DEF2-80B8-43e5-95BD-54CBDDF9020C}}" xmlns:x14="{X14}"><x14:slicerStyles defaultSlicerStyle="SlicerStyleLight1"><x14:slicerStyle name="Mine"><x14:slicerStyleElements><x14:slicerStyleElement type="unselectedItemWithData" dxfId="0"/><x14:slicerStyleElement type="selectedItemWithData" dxfId="1"/></x14:slicerStyleElements></x14:slicerStyle></x14:slicerStyles></ext></extLst></styleSheet>"#,
        fill("101010"),
        fill("202020"),
        fill("303030"),
    );
    pkg.replace("xl/styles.xml", styles.into_bytes()).unwrap();
    let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "slicers.xlsx").unwrap();
    let shown = shown(&mut v).remove(0);
    let fills: Vec<&str> = shown.iter().map(|(_, fill)| fill.as_str()).collect();
    assert_eq!(fills[..4], ["#101010", "#303030", "#202020", "#202020"], "{shown:?}");
}

#[test]
fn a_data_models_slicer_shows_what_is_picked() {
    let show = |picked: &str| {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "1");
        let cache = format!(
            r#"<slicerCacheDefinition xmlns="{X14}" name="C" sourceName="[P].[P]"><data><olap pivotCacheId="1"><levels><level uniqueName="[P].[P].[(All)]"/><level uniqueName="[P].[P].[P]"><ranges><range startItem="0"><i n="[P].[P].&amp;[1]" c="Tea"/><i n="[P].[P].&amp;[2]" c="Coffee"/></range></ranges></level></levels><selections><selection n="{picked}"/></selections></olap></data></slicerCacheDefinition>"#
        );
        let view = format!(r#"<slicers xmlns="{X14}"><slicer name="P" cache="C" caption="P" level="1" rowHeight="190500"/></slicers>"#);
        let parts = [
            ("xl/drawings/drawing1.xml", "drawing", "xl/worksheets/sheet1.xml", drawing(&[("slicer", "P", 12)])),
            ("xl/slicers/slicer1.xml", "slicer", "xl/worksheets/sheet1.xml", view),
            ("xl/slicerCaches/slicerCache1.xml", "slicerCache", "xl/workbook.xml", cache),
        ];
        let shown = shown(&mut with_parts(&mut v, &parts)).remove(0);
        assert_eq!(says(&shown), ["P", "Tea", "Coffee"]);
        shown[1..].iter().map(|(_, fill)| fill != "#ffffff").collect::<Vec<_>>()
    };
    assert_eq!(show("[P].[P].&amp;[2]"), [false, true]);
    // Nothing is filtered: the one that holds them all is picked, whatever it's called.
    assert_eq!(show("[P].[P].[All Products]"), [true, true]);
}

#[test]
fn a_timeline_shows_its_caption_range_and_periods() {
    let show = |view: &str, state: &str| {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "1");
        let view = format!(r#"<timelines xmlns="{X15}"><timeline name="Date" cache="Time" caption="Sold" {view}/></timelines>"#);
        let cache = format!(
            r#"<timelineCacheDefinition xmlns="{X15}" name="Time" sourceName="Date"><state>{state}<bounds startDate="2025-01-01T00:00:00" endDate="2027-01-01T00:00:00"/></state></timelineCacheDefinition>"#
        );
        let parts = [
            ("xl/drawings/drawing1.xml", "drawing", "xl/worksheets/sheet1.xml", drawing(&[("timeslicer", "Date", 8)])),
            ("xl/timelines/timeline1.xml", "timeline", "xl/worksheets/sheet1.xml", view),
            ("xl/timelineCaches/timelineCache1.xml", "timelineCache", "xl/workbook.xml", cache),
        ];
        shown(&mut with_parts(&mut v, &parts)).remove(0).into_iter().map(|(text, _)| text).filter(|t| !t.is_empty()).collect::<Vec<_>>()
    };
    let picked = r#"<selection startDate="2025-12-01T00:00:00" endDate="2026-02-28T00:00:00"/>"#;
    let months = show(r#"level="2" selectionLevel="2" scrollPosition="2025-11-05T00:00:00""#, picked);
    assert_eq!(months, ["Sold", "Dec 2025 - Feb 2026", "MONTHS", "2025", "NOV", "DEC", "2026", "JAN", "FEB", "MAR", "APR"]);
    // It scrolls no further than its end, and the bounds end before their last day.
    let quarters = show(r#"level="1" selectionLevel="1" scrollPosition="2026-10-01T00:00:00""#, "");
    assert_eq!(quarters, ["Sold", "All Periods", "QUARTERS", "2025", "Q3", "Q4", "2026", "Q1", "Q2", "Q3", "Q4"]);
    let years = show(r#"level="0" selectionLevel="3" showHeader="0" showTimeLevel="0""#, picked);
    assert_eq!(years, ["Dec 1 2025 - Feb 28 2026", "2025", "2026"]);
}
