use office_core::formats::xlsx::chart::DRAWING_TYPE;
use office_core::opc::Package;
use office_core::xml::{Element, Node};
use office_engine::display::Item;
use office_engine::measure::FixedMeasurer;

use super::*;

const NS: &str = r#"xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main""#;

fn anchor(row: u32, inside: &str) -> String {
    let at = |tag: &str, col: u32, row: u32| {
        format!(
            "<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>"
        )
    };
    format!("<xdr:twoCellAnchor>{}{}{inside}<xdr:clientData/></xdr:twoCellAnchor>", at("from", 1, row), at("to", 3, row + 2))
}

fn sp(name: &str, props: &str, text: &str) -> String {
    let body = format!("<xdr:txBody><a:bodyPr/><a:p><a:r><a:rPr sz=\"1100\"/><a:t>{text}</a:t></a:r></a:p></xdr:txBody>");
    format!(
        r#"<xdr:sp><xdr:nvSpPr>{name}<xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:xfrm {props}><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></xdr:spPr>{body}</xdr:sp>"#
    )
}

/// A sheet with a control, a text box, a chart grouped with a label, and a turned shape, in that order.
fn book() -> Vec<u8> {
    let mut v = SheetsView::blank(Kind::Sheets);
    for row in 0..4 {
        v.set_input(0, CellRef::new(row, 0), &format!("{}", row + 1));
    }
    v.add_chart(0, Range { start: CellRef::new(0, 0), end: CellRef::new(3, 0) }, office_core::model::ChartKind::Column).unwrap();
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let chart = String::from_utf8(pkg.part("xl/drawings/drawing1.xml").unwrap().to_vec()).unwrap();
    let frame = &chart[chart.find("<xdr:graphicFrame").unwrap()..chart.find("</xdr:graphicFrame>").unwrap() + "</xdr:graphicFrame>".len()];
    let control = r#"<xdr:cNvPr id="1025" name="Check Box 1" hidden="1"><a:extLst><a:ext uri="{63B3BB69-23CF-44E3-9099-C40C66FF867C}"><a14:compatExt spid="_x0000_s1025"/></a:ext></a:extLst></xdr:cNvPr>"#;
    let named = |id: u32, name: &str| format!(r#"<xdr:cNvPr id="{id}" name="{name}"/>"#);
    let label = sp(&named(4, "Label"), "", "On the chart");
    let group = format!(
        r#"<xdr:grpSp><xdr:nvGrpSpPr>{}<xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/><a:chOff x="0" y="0"/><a:chExt cx="100" cy="100"/></a:xfrm></xdr:grpSpPr>{}{}</xdr:grpSp>"#,
        named(3, "Group"),
        frame.replace(r#"<a:ext cx="0" cy="0"/>"#, r#"<a:ext cx="100" cy="100"/>"#),
        label.replace(r#"<a:ext cx="0" cy="0"/>"#, r#"<a:ext cx="50" cy="50"/>"#),
    );
    let xml = format!(
        r#"<xdr:wsDr {NS}><mc:AlternateContent><mc:Choice Requires="a14">{}</mc:Choice><mc:Fallback/></mc:AlternateContent>{}{}{}</xdr:wsDr>"#,
        anchor(4, &sp(control, "", "Agree")),
        anchor(6, &sp(&named(2, "TextBox 1"), "", "Hello there")),
        anchor(8, &group),
        anchor(12, &sp(&named(5, "Turned"), r#"rot="5400000""#, "Turned")),
    );
    pkg.put("xl/drawings/drawing1.xml", xml.into_bytes(), DRAWING_TYPE);
    let vml = r##"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><v:shape id="c" o:spid="_x0000_s1025" type="#_x0000_t201" style="position:absolute;visibility:visible" filled="f"><v:textbox><div style="text-align:left"><font face="Tahoma" size="160" color="auto">Agr<br>ee</font></div></v:textbox><x:ClientData ObjectType="Checkbox"><x:Anchor>
    1, 0, 4, 0, 3, 0, 6, 0</x:Anchor><x:Checked>1</x:Checked></x:ClientData></v:shape></xml>"##;
    let place = |tag: &str, row: u32| {
        format!("<{tag}><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></{tag}>")
    };
    let controls = format!(
        r#"<controls xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"><control shapeId="1025" name="Check Box 1"><controlPr><anchor>{}{}</anchor></controlPr></control></controls></worksheet>"#,
        place("from", 4),
        place("to", 6)
    );
    let sheet = String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap().replace("</worksheet>", &controls);
    pkg.put("xl/worksheets/sheet1.xml", sheet.into_bytes(), office_core::opc::content_types::types::XLSX_SHEET);
    pkg.put("xl/drawings/vmlDrawing1.vml", vml.as_bytes().to_vec(), "application/vnd.openxmlformats-officedocument.vmlDrawing");
    pkg.relate("xl/worksheets/sheet1.xml", "vmlDrawing", "xl/drawings/vmlDrawing1.vml").unwrap();
    pkg.to_bytes().unwrap()
}

fn texts(items: &[Item], out: &mut Vec<String>) {
    for item in items {
        match item {
            Item::Text { text, .. } => out.push(text.clone()),
            Item::Group { items, .. } => texts(items, out),
            _ => {}
        }
    }
}

/// Each shape's first row and what it says, without spaces, as some of it wraps.
fn shown(v: &mut SheetsView) -> Vec<(u32, String)> {
    let places = v.pictures(0);
    let shapes = v.paint_shapes(&mut FixedMeasurer::default(), 0);
    assert_eq!(shapes.len(), places.len());
    let grid = v.grid(0);
    let say = |items: &[Item]| {
        let mut out = Vec::new();
        texts(items, &mut out);
        out.concat().replace(' ', "")
    };
    shapes.iter().map(|(i, items)| (grid.row_at(places[*i].y + 0.5), say(items))).collect()
}

#[test]
fn shapes_and_controls_show_and_move_with_their_cells() {
    let bytes = book();
    let mut v = SheetsView::open(&bytes, "shapes.xlsx").unwrap();
    let at = |rows: [u32; 4]| {
        let says = ["Hellothere", "Onthechart", "Turned", "Agree"];
        rows.into_iter().zip(says).map(|(r, s)| (r, s.to_string())).collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut v), at([6, 8, 12, 4]));
    let front: Vec<bool> = v.pictures(0).iter().map(|p| p.front).collect();
    assert_eq!(front, [false, true, true, true], "what's drawn after a chart is over it, in a group too");

    // Nothing in the drawing is written again, or lost, when only a cell changes.
    v.set_input(0, CellRef::new(0, 0), "9");
    let drawing = |bytes: &[u8]| Package::read(bytes).unwrap().part("xl/drawings/drawing1.xml").unwrap().to_vec();
    assert_eq!(drawing(&v.save().unwrap()), drawing(&bytes));

    // A row between the last cell and the control changes nothing in the sheet but where that is.
    let mut below = SheetsView::open(&bytes, "shapes.xlsx").unwrap();
    below.shift_rows(0, 4, 1);
    let pkg = Package::read(&below.save().unwrap()).unwrap();
    let part = |name: &str| String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
    assert!(part("xl/worksheets/sheet1.xml").contains("<from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row>"));
    assert!(part("xl/drawings/vmlDrawing1.vml").contains("1, 0, 5, 0, 3, 0, 7, 0"));

    v.shift_rows(0, 5, 3);
    assert_eq!(shown(&mut v), at([9, 11, 15, 4]));
    v.shift_rows(0, 0, 1);
    let moved = at([10, 12, 16, 5]);
    assert_eq!(shown(&mut v), moved);
    let saved = v.save().unwrap();
    let mut back = SheetsView::open(&saved, "shapes.xlsx").unwrap();
    assert_eq!(shown(&mut back), moved);
    assert_eq!(back.sheets()[0].charts.len(), 1, "the control before the chart doesn't make it a second one");
    let xml = String::from_utf8(drawing(&saved)).unwrap();
    let hidden = &xml[..xml.find("compatExt").unwrap()];
    assert!(hidden.contains("<xdr:row>5</xdr:row>"), "the control's place in the drawing moves too: {hidden}");

    // The label goes along when its chart is moved.
    let (x, y) = (back.charts(0)[0].x, back.charts(0)[0].y);
    let was = back.pictures(0)[1].clone();
    let c = back.charts(0)[0].clone();
    back.move_chart(0, 0, x + 40.0, y + 60.0, c.w, c.h);
    let now = &back.pictures(0)[1];
    assert_eq!((now.x, now.y), (was.x + 40.0, was.y + 60.0));
}

/// Each cell's text in the first row, with where it starts and ends, and the part of it that shows.
fn row_texts(v: &mut SheetsView, cols: u32) -> Vec<(String, [f64; 2], [f64; 2])> {
    let mut out = Vec::new();
    for item in v.paint(&mut FixedMeasurer::default(), 0, 0, 1, 0, cols).items {
        let Item::Group { x, w, items, clip: true, .. } = item else { continue };
        let ends = items.iter().filter_map(|i| if let Item::Text { x, w, .. } = i { Some((*x, x + w)) } else { None });
        let (from, to) = ends.fold((f64::INFINITY, 0.0f64), |a, b| (a.0.min(b.0), a.1.max(b.1)));
        let mut said = Vec::new();
        texts(&items, &mut said);
        out.push((said.concat(), [x + from, x + to], [x, x + w]));
    }
    out
}

fn styled(v: &mut SheetsView, col: u32, text: &str, change: impl Fn(&mut CellFormat)) {
    let at = CellRef::new(0, col);
    v.set_input(0, at, text);
    let mut f = format_of(&v.doc, 0, at);
    change(&mut f);
    crate::set_format(&mut v.doc, 0, at, &f);
    v.changed(Some(0));
}

#[test]
fn an_indent_is_from_the_side_the_text_is_at() {
    let ends = |text: &str, format: &str, wrap: bool, indent: u32| {
        let mut v = SheetsView::blank(Kind::Sheets);
        styled(&mut v, 0, text, |f| {
            f.number_format = format.into();
            f.alignment = crate::Alignment { horizontal: Some("right".into()), wrap, indent, ..Default::default() };
        });
        row_texts(&mut v, 1).last().unwrap().1[1]
    };
    for (text, format, wrap) in [("5", "General", false), ("ab", "General", true), ("é", "General", false), ("5", "$* 0.00", false)] {
        let (none, two) = (ends(text, format, wrap, 0), ends(text, format, wrap, 2));
        assert!((none - two - 18.0).abs() < 0.1, "{text} {format}: {none} {two}");
    }
    // At the left it's as it was, and a number that's at the right by itself has none.
    let mut v = SheetsView::blank(Kind::Sheets);
    styled(&mut v, 0, "ab", |f| f.alignment.indent = 2);
    styled(&mut v, 1, "5", |f| f.alignment.indent = 2);
    let shown = row_texts(&mut v, 2);
    assert!((shown[0].1[0] - 21.0).abs() < 0.1);
    assert!((shown[1].1[1] - 125.0).abs() < 0.1);
}

/// Makes the first sheet right to left.
pub(super) fn mirror(v: &mut SheetsView) {
    let mut root = v.sheets()[0].origin.get().unwrap().clone();
    root.remove_children(ns::X, "sheetViews");
    let view = Element::new(ns::X, "sheetView").with_attr("", "rightToLeft", "1").with_attr("", "workbookViewId", "0");
    let at =
        root.children.iter().position(|n| matches!(n, Node::Element(e) if e.local != "dimension" && e.local != "sheetPr")).unwrap_or(0);
    root.children.insert(at, Node::Element(Element::new(ns::X, "sheetViews").with_child(view)));
    v.sheets_mut()[0].origin = office_core::model::Origin::new(root);
    v.changed(None);
}

#[test]
fn a_right_to_left_sheet_is_mirrored() {
    let mut v = SheetsView::blank(Kind::Sheets);
    mirror(&mut v);
    let hebrew = "שלום לכולם וברוכים הבאים.";
    styled(&mut v, 0, hebrew, |f| f.border.left.style = Some("thick".into()));
    styled(&mut v, 3, "left text that is too long", |_| {});
    let wide = v.grid(0).total_width();
    let shown = row_texts(&mut v, 6);
    // Hebrew starts at the right, in column A, and runs on over B and C to D, which is taken.
    let (_, at, clip) = &shown[0];
    assert!((at[1] - (wide - 3.0)).abs() < 0.2, "{at:?} {wide}");
    assert!(at[0] < wide - 64.0 && clip[0] >= wide - 3.0 * 64.0 && clip[1] == wide, "{clip:?}");
    // Its full stop is at the left end.
    let first = |items: &[Item]| {
        items
            .iter()
            .filter_map(|i| if let Item::Text { x, text, .. } = i { Some((*x, text.clone())) } else { None })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let paint = v.paint(&mut FixedMeasurer::default(), 0, 0, 1, 0, 1);
    let cell = paint.items.iter().find_map(|i| if let Item::Group { items, clip: true, .. } = i { first(items) } else { None }).unwrap();
    assert!(cell.1.contains('.'), "{cell:?}");
    // English starts at the left of its own column and is cut at C, which has the Hebrew's end or nothing.
    assert_eq!(shown[1].1[0], wide - 4.0 * 64.0 + 3.0);
    // A left border is towards column A.
    let thick = paint.items.iter().find_map(|i| if let Item::Line { x1, w: 3.0, .. } = i { Some(*x1) } else { None });
    assert_eq!(thick, Some(wide));
    // And saving keeps which way the sheet goes.
    let mut back = SheetsView::open(&v.save().unwrap(), "rtl.xlsx").unwrap();
    assert!(back.grid(0).rtl);
}
