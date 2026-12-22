//! Fills, lines and effects as slides draw them, from decks made here.

use office_core::opc::Package;
use office_core::xml::ns;
use office_engine::display::{Item, Layer};
use office_engine::measure::FixedMeasurer;

use super::SlidesView;

const SLIDE: &str = "ppt/slides/slide1.xml";

/// A deck of one slide with this markup in its shape tree, and its background before it.
fn deck(background: &str, shapes: &str) -> Package {
    let mut pkg = Package::read(&super::tests::deck(&[&[]])).unwrap();
    let xml = format!(
        r#"<p:sld xmlns:p="{p}" xmlns:a="{a}" xmlns:r="{r}"><p:cSld>{background}<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld></p:sld>"#,
        p = ns::P,
        a = ns::A,
        r = ns::R,
    );
    pkg.replace(SLIDE, xml.into_bytes()).unwrap();
    pkg
}

/// A shape 200 by 100 pixels at (100, 100), with id 20.
fn shape(preset: &str, look: &str, style: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="20" name="s"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="952500" y="952500"/><a:ext cx="1905000" cy="952500"/></a:xfrm><a:prstGeom prst="{preset}"><a:avLst/></a:prstGeom>{look}</p:spPr>{style}</p:sp>"#
    )
}

fn open(pkg: &Package) -> SlidesView {
    SlidesView::open(&pkg.to_bytes().unwrap()).unwrap()
}

/// Everything on the slide.
fn drawn(pkg: &Package) -> Vec<Item> {
    open(pkg).paint(&mut FixedMeasurer::default(), 0).items
}

/// What the shape with id 20 draws.
fn frame(pkg: &Package) -> Vec<Item> {
    drawn(pkg)
        .into_iter()
        .find_map(|i| match i {
            Item::Group { id: Some(id), items, .. } if id == "20" => Some(items),
            _ => None,
        })
        .expect("the shape")
}

fn layer(item: &Item) -> &Layer {
    match item {
        Item::Layer(l) => l,
        other => panic!("not a layer: {other:?}"),
    }
}

fn css(item: &Item) -> &str {
    match item {
        Item::Rect { fill: Some(fill), .. } => fill,
        other => panic!("not a filled rectangle: {other:?}"),
    }
}

const RED_TO_BLUE: &str = r#"<a:gradFill><a:gsLst><a:gs pos="20000"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill>"#;
const DOWN: &str = "linear-gradient(180deg,#ff0000 20%,#0000ff 100%)";

#[test]
fn a_gradient_fills_a_shape() {
    let items = frame(&deck("", &shape("rect", RED_TO_BLUE, "")));
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(css(&items[0]), DOWN);
    // Any other shape shows it through its outline.
    let items = frame(&deck("", &shape("ellipse", RED_TO_BLUE, "")));
    let l = layer(&items[0]);
    assert!(l.path.as_deref().unwrap().contains('A') && l.sw == 0.0, "{l:?}");
    assert_eq!(css(&l.items[0]), DOWN);
}

#[test]
fn a_shape_with_a_gradient_still_has_one_color_to_edit() {
    let pkg = deck("", &shape("rect", RED_TO_BLUE, ""));
    let mut v = open(&pkg);
    let element = v.elements(&mut FixedMeasurer::default(), 0).remove(0);
    let look = element.shape_style.unwrap();
    assert_eq!((look.fill_mode, look.fill_color.as_deref()), ("solid", Some("#0000ff")));
    // Saving leaves the shape as it was.
    let saved = Package::read(&v.save().unwrap()).unwrap();
    assert_eq!(saved.part(SLIDE).unwrap(), pkg.part(SLIDE).unwrap());
}

#[test]
fn a_themes_gradient_is_in_the_color_its_used_with() {
    let mut pkg = deck(
        r#"<p:bg><p:bgRef idx="1003"><a:srgbClr val="808080"/></p:bgRef></p:bg>"#,
        &shape(
            "rect",
            "",
            r#"<p:style><a:lnRef idx="0"/><a:fillRef idx="3"><a:srgbClr val="008000"/></a:fillRef><a:effectRef idx="0"/></p:style>"#,
        ),
    );
    let fills = |path: &str| {
        format!(
            r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:gradFill><a:gsLst><a:gs pos="0"><a:schemeClr val="phClr"/></a:gs><a:gs pos="50000"><a:srgbClr val="FFFFFF"/></a:gs><a:gs pos="100000"><a:srgbClr val="000000"/></a:gs></a:gsLst>{path}</a:gradFill>"#
        )
    };
    set_theme(&mut pkg, "fillStyleLst", &fills(r#"<a:lin ang="0"/>"#));
    set_theme(
        &mut pkg,
        "bgFillStyleLst",
        &fills(r#"<a:path path="circle"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path>"#),
    );
    assert_eq!(css(&frame(&pkg)[0]), "linear-gradient(90deg,#008000 0%,#ffffff 50%,#000000 100%)");
    let items = drawn(&pkg);
    // First one color, for how light the slide is, then the gradient.
    assert!(css(&items[0]).starts_with('#'), "{items:?}");
    let round = css(&items[1]);
    assert!(round.starts_with("radial-gradient(circle 734.3px at 640px 360px,#808080 0%,"), "{round}");
}

/// Puts `list` in the deck's theme in place of its own.
pub(super) fn set_theme(pkg: &mut Package, name: &str, list: &str) {
    let part = pkg.part_names().find(|n| n.starts_with("ppt/theme/theme")).unwrap().to_string();
    let xml = String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap();
    let (open, close) = (format!("<a:{name}>"), format!("</a:{name}>"));
    let (from, to) = (xml.find(&open).unwrap() + open.len(), xml.find(&close).unwrap());
    let xml = format!("{}{list}{}", &xml[..from], &xml[to..]);
    pkg.replace(&part, xml.into_bytes()).unwrap();
}

#[test]
fn a_line_can_be_a_gradient() {
    let line = format!(r#"<a:noFill/><a:ln w="38100">{RED_TO_BLUE}</a:ln>"#);
    // Around a shape, it shows along the outline.
    let items = frame(&deck("", &shape("ellipse", &line, "")));
    let l = layer(&items[0]);
    assert_eq!((items.len(), l.sw), (1, 4.0));
    assert_eq!(css(&l.items[0]), DOWN);
    // A straight one is an outline itself, as thick as the line.
    let items = frame(&deck("", &shape("line", &line, "")));
    let l = layer(&items[0]);
    let b = super::outline::bounds(&super::outline::parse(l.path.as_deref().unwrap())).unwrap();
    assert_eq!(l.sw, 0.0);
    assert!((b[2] - b[0] - 200.0).abs() < 4.0, "{b:?}");
}

#[test]
fn a_table_cell_can_be_a_gradient() {
    let table = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="20" name="t"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="952500"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="1905000"/></a:tblGrid><a:tr h="952500"><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr>{RED_TO_BLUE}</a:tcPr></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#
    );
    assert_eq!(css(&frame(&deck("", &table))[0]), DOWN);
}

#[test]
fn a_line_ends_in_its_arrowheads() {
    let line = |look: &str| format!(r#"<a:ln w="28575"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill>{look}</a:ln>"#);
    let items = frame(&deck("", &shape("line", &line(r#"<a:headEnd type="none"/><a:tailEnd type="triangle" w="lg" len="sm"/>"#), "")));
    let [Item::Path { d: along, stroke: Some(ink), fill: None, sw, .. }, Item::Path { d: head, fill: Some(fill), stroke: None, ink: true, .. }] =
        &items[..]
    else {
        panic!("{items:?}")
    };
    assert_eq!((ink.as_str(), fill.as_str(), *sw), ("#c00000", "#c00000", 3.0));
    assert!(head.starts_with("M200 100L"), "it points at the line's end: {head}");
    let end = super::outline::parse(along)[0].end();
    assert!((super::outline::dist(end, [200.0, 100.0]) - 4.5).abs() < 0.02, "the line stops inside it: {along}");
    // A closed outline has no ends, and neither does a line that says it hasn't.
    for (preset, ends) in [("rect", r#"<a:tailEnd type="triangle"/>"#), ("line", r#"<a:tailEnd type="none"/>"#)] {
        let items = frame(&deck("", &shape(preset, &line(ends), "")));
        assert!(items.iter().all(|i| !matches!(i, Item::Path { ink: true, .. })), "{items:?}");
    }
    // Filled with a gradient, the head is too.
    let rich = format!(r#"<a:ln w="28575">{RED_TO_BLUE}<a:headEnd type="oval"/></a:ln>"#);
    let items = frame(&deck("", &shape("line", &rich, "")));
    assert_eq!(items.len(), 2, "{items:?}");
    assert!(items.iter().all(|i| layer(i).line && layer(i).items == layer(&items[0]).items), "{items:?}");
}

#[test]
fn a_connector_takes_its_line_from_its_style() {
    let connector = r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="20" name="c"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="0"/></a:xfrm><a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom><a:ln><a:tailEnd type="arrow"/></a:ln></p:spPr><p:style><a:lnRef idx="2"><a:srgbClr val="00FF00"/></a:lnRef><a:fillRef idx="0"/><a:effectRef idx="0"/></p:style></p:cxnSp>"#;
    let mut pkg = deck("", connector);
    set_theme(&mut pkg, "lnStyleLst", r#"<a:ln w="9525"/><a:ln w="38100"/><a:ln w="9525"/>"#);
    let items = frame(&pkg);
    let Item::Path { stroke: Some(color), sw, .. } = &items[0] else { panic!("{items:?}") };
    assert_eq!((color.as_str(), *sw), ("#00ff00", 4.0), "the width is the theme's");
    assert!(matches!(&items[1], Item::Path { ink: true, .. }));
}
