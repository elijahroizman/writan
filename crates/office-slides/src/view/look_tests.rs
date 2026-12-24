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

const PNG: &str = "ppt/media/tile.png";

/// Puts a 40 by 20 pixel picture in the deck, and gives its id in `part`.
fn picture(pkg: &mut Package, part: &str) -> String {
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x28\0\0\0\x14\x08\x06\0\0\0crc4".to_vec();
    pkg.put(PNG, png, "image/png");
    pkg.relate(part, "image", PNG).unwrap()
}

/// A deck with a picture in it, whose id takes the place of `ID` in the markup.
fn with_picture(background: &str, shapes: &str) -> Package {
    let mut pkg = deck(background, shapes);
    let id = picture(&mut pkg, SLIDE);
    let xml = String::from_utf8(pkg.part(SLIDE).unwrap().to_vec()).unwrap().replace("ID", &id);
    pkg.replace(SLIDE, xml.into_bytes()).unwrap();
    pkg
}

#[test]
fn a_picture_shows_through_its_shape() {
    let pic = |look: &str| {
        format!(
            r#"<p:pic><p:nvPicPr><p:cNvPr id="20" name="p"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="ID"/><a:srcRect l="10000"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="952500"/></a:xfrm>{look}</p:spPr></p:pic>"#
        )
    };
    let preset = |name: &str, more: &str| pic(&format!(r#"<a:prstGeom prst="{name}"><a:avLst/></a:prstGeom>{more}"#));
    let image = Item::Image { x: 0.0, y: 0.0, w: 200.0, h: 100.0, media: PNG.into(), crop: Some([0.1, 0.0, 0.0, 0.0]), id: None };
    assert_eq!(frame(&with_picture("", &preset("rect", ""))), vec![image.clone()]);
    let line =
        r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln>"#;
    let items = frame(&with_picture("", &preset("ellipse", line)));
    // What's behind it, the picture, and its line, all in the shape.
    let [Item::Path { fill: Some(behind), d, .. }, Item::Layer(shown), Item::Path { stroke: Some(_), d: around, .. }] = &items[..] else {
        panic!("{items:?}")
    };
    assert_eq!((behind.as_str(), shown.path.as_ref(), around), ("#00ff00", Some(d), d));
    assert_eq!(shown.items, vec![image]);
    let free = r#"<a:custGeom><a:pathLst><a:path w="10" h="10"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="10" y="0"/></a:lnTo><a:lnTo><a:pt x="5" y="10"/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>"#;
    assert_eq!(layer(&frame(&with_picture("", &pic(free)))[0]).path.as_deref(), Some("M0,0L200,0L100,100Z"));
}

#[test]
fn a_picture_fills_a_shape() {
    let fill = |how: &str| format!(r#"<a:blipFill><a:blip r:embed="ID"><a:alphaModFix amt="40000"/></a:blip>{how}</a:blipFill>"#);
    let items = frame(&with_picture("", &shape("rect", &fill("<a:stretch/>"), "")));
    let clear = layer(&items[0]);
    assert_eq!((clear.alpha, clear.path.as_ref()), (Some(0.4), None));
    assert!(matches!(&clear.items[..], [Item::Image { w: 200.0, h: 100.0, media, .. }] if media == PNG));
    let items = frame(&with_picture("", &shape("ellipse", &fill(r#"<a:tile sx="50000" sy="50000" algn="tl"/>"#), "")));
    let l = layer(&layer(&items[0]).items[0]);
    assert!(matches!(&l.items[..], [Item::Tile { tw: 20.0, th: 10.0, w: 200.0, .. }]), "{items:?}");
}

#[test]
fn a_background_picture_tiles() {
    let items = drawn(&with_picture(
        r#"<p:bg><p:bgPr><a:blipFill><a:blip r:embed="ID"/><a:tile sx="100000" sy="100000" algn="tl"/></a:blipFill></p:bgPr></p:bg>"#,
        "",
    ));
    assert_eq!(css(&items[0]), "#ffffff");
    assert!(
        matches!(&items[1], Item::Tile { x: 0.0, y: 0.0, w: 1280.0, h: 720.0, tw: 40.0, th: 20.0, media, .. } if media == PNG),
        "{items:?}"
    );
}

#[test]
fn a_background_can_be_the_themes_picture() {
    let mut pkg = deck(r#"<p:bg><p:bgRef idx="1002"><a:srgbClr val="808080"/></p:bgRef></p:bg>"#, "");
    let theme = pkg.part_names().find(|n| n.starts_with("ppt/theme/theme")).unwrap().to_string();
    let id = picture(&mut pkg, &theme);
    let fill = |more: &str| {
        format!(
            r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:blipFill xmlns:r="{}"><a:blip r:embed="{id}">{more}</a:blip><a:stretch/></a:blipFill>"#,
            ns::R
        )
    };
    set_theme(&mut pkg, "bgFillStyleLst", &fill(""));
    assert!(matches!(&drawn(&pkg)[1], Item::Image { w: 1280.0, h: 720.0, media, .. } if media == PNG));
    // One in two colors is colored with the one it's used with.
    let two = r#"<a:duotone><a:schemeClr val="phClr"/><a:schemeClr val="phClr"><a:lumMod val="50000"/></a:schemeClr></a:duotone>"#;
    set_theme(&mut pkg, "bgFillStyleLst", &fill(two));
    let items = drawn(&pkg);
    assert_eq!(css(&items[0]), "#808080");
    assert!(matches!(&items[1], Item::Image { media, .. } if *media == format!("recolor:duo,808080,404040|{PNG}")), "{items:?}");
}

const SHADOW: &str = r#"<a:effectLst><a:outerShdw blurRad="114300" dist="95250" dir="5400000"><a:srgbClr val="FF0000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst>"#;
const GREEN: &str = r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>"#;

#[test]
fn a_shape_casts_its_shadow_behind_it() {
    let items = frame(&deck("", &shape("ellipse", &format!("{GREEN}{SHADOW}"), "")));
    let [Item::Layer(shadow), Item::Path { d, .. }] = &items[..] else { panic!("{items:?}") };
    assert_eq!((shadow.tint.as_deref(), shadow.alpha, shadow.blur), (Some("#ff0000"), Some(0.4), 4.0));
    assert_eq!((shadow.x, shadow.y, shadow.m), (0.0, 10.0, None));
    assert!(matches!(&shadow.items[..], [Item::Path { d: cast, .. }] if cast == d));
    // An empty list takes the theme's away; without one, the style names it.
    let style = r#"<p:style><a:lnRef idx="0"/><a:fillRef idx="0"/><a:effectRef idx="2"><a:srgbClr val="0000FF"/></a:effectRef></p:style>"#;
    for (own, tint) in [("", Some("#0000ff")), ("<a:effectLst/>", None), ("<a:effectDag/>", None)] {
        let mut pkg = deck("", &shape("rect", &format!("{GREEN}{own}"), style));
        let glow = r#"<a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst><a:glow rad="95250"><a:schemeClr val="phClr"/></a:glow></a:effectLst></a:effectStyle>"#;
        set_theme(&mut pkg, "effectStyleLst", glow);
        let items = frame(&pkg);
        let found = items.iter().find_map(|i| if let Item::Layer(l) = i { l.tint.as_deref() } else { None });
        assert_eq!(found, tint, "{items:?}");
    }
}

#[test]
fn a_box_casts_the_shadow_browsers_draw_fastest() {
    let round = |preset: &str, line: &str| {
        let items = frame(&deck("", &shape(preset, &format!("{GREEN}{line}{SHADOW}"), "")));
        let shadow = layer(&items[0]);
        shadow.round.map(|[inset, rx, ry]| [shadow.w - 2.0 * inset, shadow.h - 2.0 * inset, rx, ry])
    };
    let line = r#"<a:ln w="38100"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln>"#;
    // The line reaches 2 pixels past the shape's 200 by 100.
    assert_eq!(round("rect", ""), Some([200.0, 100.0, 0.0, 0.0]));
    assert_eq!(round("rect", line), Some([204.0, 104.0, 2.0, 2.0]));
    assert_eq!(round("roundRect", ""), Some([200.0, 100.0, 16.67, 16.67]));
    assert_eq!(round("ellipse", line), Some([204.0, 104.0, 102.0, 52.0]));
    // Not a box, though they take up the same space, and a line that has gaps.
    let dashed = line.replace("</a:ln>", r#"<a:prstDash val="dash"/></a:ln>"#);
    for (preset, line) in [("star5", ""), ("plaque", ""), ("snip1Rect", ""), ("round2SameRect", ""), ("frame", ""), ("rect", &dashed)] {
        assert_eq!(round(preset, line), None, "{preset}");
    }
}

#[test]
fn text_has_its_shapes_shadow_only_where_nothing_is_behind_it() {
    let text = |fill: &str, run: &str| {
        shape("rect", &format!("{fill}{SHADOW}"), "").replace(
            "</p:sp>",
            &format!(r#"<p:txBody><a:bodyPr/><a:p><a:r><a:rPr>{run}</a:rPr><a:t>Words</a:t></a:r></a:p></p:txBody></p:sp>"#),
        )
    };
    let cast = |xml: &str| {
        let items = frame(&deck("", xml));
        layer(&items[0]).items.iter().any(|i| matches!(i, Item::Text { .. }))
    };
    assert!(cast(&text("<a:noFill/>", "")));
    assert!(!cast(&text(GREEN, "")));
    // A run's own is behind the words and in front of the shape.
    let items = frame(&deck("", &text(GREEN, SHADOW)));
    let [Item::Layer(_), Item::Path { .. }, Item::Layer(words), Item::Text { x, y, .. }] = &items[..] else { panic!("{items:?}") };
    let [Item::Text { x: sx, y: sy, .. }] = &words.items[..] else { panic!("{words:?}") };
    assert!((words.x + sx - x).abs() < 0.02 && (words.y + sy - y - 10.0).abs() < 0.02, "{words:?}");
}

/// A highlight is a box behind the letters, which would hide their shadow in one of its own.
#[test]
fn a_highlight_casts_no_shadow() {
    let text = |flip: &str| {
        let body = r#"<p:txBody><a:bodyPr/><a:p><a:r><a:rPr sz="1800"><a:highlight><a:srgbClr val="FFFF00"/></a:highlight></a:rPr><a:t>Lit</a:t></a:r></a:p></p:txBody>"#;
        shape("rect", &format!("<a:noFill/>{SHADOW}"), body).replace("<a:xfrm>", &format!("<a:xfrm{flip}>"))
    };
    fn boxes(items: &[Item]) -> usize {
        let count = |i: &Item| match i {
            Item::Rect { .. } | Item::Path { .. } => 1,
            Item::Group { items, .. } => boxes(items),
            Item::Layer(l) => boxes(&l.items),
            _ => 0,
        };
        items.iter().map(count).sum()
    }
    for flip in ["", r#" flipV="1""#] {
        let items = frame(&deck("", &text(flip)));
        let Item::Layer(shadow) = &items[0] else { panic!("{items:?}") };
        assert_eq!((shadow.tint.as_deref(), boxes(&shadow.items)), (Some("#ff0000"), 0), "{items:?}");
        assert_eq!(boxes(&items[1..]), 1, "the highlight itself: {items:?}");
    }
}

#[test]
fn a_reflection_and_soft_edges() {
    let reflection =
        r#"<a:effectLst><a:reflection stA="50000" endA="300" endPos="40000" dir="5400000" sy="-100000" algn="bl"/></a:effectLst>"#;
    let items = frame(&deck("", &shape("rect", &format!("{GREEN}{reflection}"), "")));
    let [Item::Layer(below), Item::Path { .. }] = &items[..] else { panic!("{items:?}") };
    assert_eq!(below.fade, Some([0.0, 0.0, 0.5, 0.4, 0.0]));
    // Its top edge is where the shape's bottom one is.
    assert_eq!(below.m, Some([1.0, 0.0, 0.0, -1.0, 0.0, 200.0]));
    let soft = r#"<a:effectLst><a:softEdge rad="95250"/></a:effectLst>"#;
    let items = frame(&deck("", &shape("ellipse", &format!("{GREEN}{soft}"), "")));
    assert_eq!((items.len(), layer(&items[0]).soft), (1, 10.0));
    assert!(layer(&items[0]).path.is_some());
}

#[test]
fn a_group_casts_one_shadow() {
    let group = format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="20" name="g"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="952500" y="952500"/><a:ext cx="1905000" cy="952500"/><a:chOff x="952500" y="952500"/><a:chExt cx="1905000" cy="952500"/></a:xfrm>{SHADOW}</p:grpSpPr>{}</p:grpSp>"#,
        shape("rect", GREEN, "").replace(r#"id="20""#, r#"id="21""#)
    );
    let items = frame(&deck("", &group));
    let [Item::Layer(shadow), Item::Group { .. }] = &items[..] else { panic!("{items:?}") };
    assert!(matches!(&shadow.items[..], [Item::Group { items, .. }] if matches!(&items[..], [Item::Path { .. }])), "{shadow:?}");
}

/// A deck with a SmartArt diagram of one box, and the part it's drawn in.
fn smartart() -> (Package, String) {
    let bytes = office_core::formats::diagram::test_diagram(&super::tests::deck(&[&[]]), SLIDE, true, |xml, data| {
        let frame = format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="20" name="d"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="3048000" cy="1524000"/></p:xfrm><a:graphic>{data}</a:graphic></p:graphicFrame>"#
        );
        xml.replace("</p:spTree>", &format!("{frame}</p:spTree>"))
    });
    let pkg = Package::read(&bytes).unwrap();
    let drawing = pkg.part_names().find(|n| n.contains("diagrams/drawing")).unwrap().to_string();
    (pkg, drawing)
}

#[test]
fn a_smartart_shapes_picture_is_one_of_the_diagrams() {
    let (mut pkg, drawing) = smartart();
    // Both parts have an rId1, and the slide's isn't a picture.
    let id = picture(&mut pkg, &drawing);
    let xml = String::from_utf8(pkg.part(&drawing).unwrap().to_vec()).unwrap();
    let fill = format!(r#"<a:blipFill><a:blip xmlns:r="{}" r:embed="{id}"/><a:stretch/></a:blipFill>"#, ns::R);
    let xml = xml.replace(r#"<a:solidFill><a:srgbClr val="4472C4"/></a:solidFill>"#, &fill);
    pkg.replace(&drawing, xml.into_bytes()).unwrap();
    let json = serde_json::to_string(&frame(&pkg)).unwrap();
    assert!(json.contains(PNG), "{json}");
    // It can repeat, as on a slide.
    let xml = String::from_utf8(pkg.part(&drawing).unwrap().to_vec()).unwrap();
    pkg.replace(&drawing, xml.replacen("<a:stretch/>", "<a:tile/>", 1).into_bytes()).unwrap();
    let json = serde_json::to_string(&frame(&pkg)).unwrap();
    assert!(json.contains(r#""t":"tile""#) && json.contains(r#""tw":40.0"#), "{json}");
}

#[test]
fn some_of_the_words_in_smartart_can_have_a_shadow() {
    let (mut pkg, drawing) = smartart();
    let xml = String::from_utf8(pkg.part(&drawing).unwrap().to_vec()).unwrap();
    let words = xml.replacen(r#"sz="2000"/>"#, &format!(r#"sz="2000">{SHADOW}</a:rPr>"#), 1);
    assert_ne!(words, xml, "{xml}");
    pkg.replace(&drawing, words.into_bytes()).unwrap();
    let json = serde_json::to_string(&frame(&pkg)).unwrap();
    assert!(json.contains(r##""tint":"#ff0000""##), "{json}");
}

#[test]
fn smartart_text_leaves_the_shadow_to_its_shape() {
    let (mut pkg, drawing) = smartart();
    let xml =
        String::from_utf8(pkg.part(&drawing).unwrap().to_vec()).unwrap().replace(r#"<a:effectRef idx="0">"#, r#"<a:effectRef idx="1">"#);
    pkg.replace(&drawing, xml.into_bytes()).unwrap();
    set_theme(
        &mut pkg,
        "effectStyleLst",
        r#"<a:effectStyle><a:effectLst><a:outerShdw dist="38100"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst></a:effectStyle>"#,
    );
    let items = frame(&pkg);
    let [Item::Group { items: shape, .. }, Item::Group { items: text, .. }] = &items[..] else { panic!("{items:?}") };
    assert!(matches!(&shape[..], [Item::Layer(_), Item::Path { .. }]), "{shape:?}");
    assert!(text.iter().all(|i| matches!(i, Item::Text { .. })) && !text.is_empty(), "{text:?}");
}

#[test]
fn a_pattern_is_its_dots_over_its_other_color() {
    let pattern =
        r#"<a:pattFill prst="pct50"><a:fgClr><a:srgbClr val="FF0000"/></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill>"#;
    let bg = format!("<p:bg><p:bgPr>{pattern}</p:bgPr></p:bg>");
    let pkg = deck(&bg, &shape("rect", pattern, ""));
    let items = frame(&pkg);
    assert_eq!((items.len(), css(&items[0])), (2, "#ffffff"));
    let dots = layer(&items[1]);
    assert_eq!((dots.tile, css(&dots.items[0])), (32.0, "#ff0000"));
    // A background says how light it is altogether first.
    assert_eq!(css(&drawn(&pkg)[0]), "#ff8080");
    // It stays level when its shape turns.
    let turned = shape("rect", pattern, "").replace("<a:xfrm>", r#"<a:xfrm rot="2700000">"#);
    let items = frame(&deck("", &turned));
    let l = layer(&items[0]);
    assert!(l.path.is_some() && matches!(&l.items[..], [Item::Group { rot: -45.0, .. }]), "{items:?}");
    // One this doesn't know is still its color.
    let items = frame(&deck("", &shape("rect", &pattern.replace("pct50", "newer"), "")));
    assert!(matches!(&items[..], [Item::Path { fill: Some(f), .. }] if f == "#ff0000"), "{items:?}");
}

#[test]
fn sizes_no_slide_has_stay_drawable() {
    // PDFs refuse coordinates past 1e12, which would fail the whole export.
    fn check(items: &[Item]) {
        let json = serde_json::to_string(items).unwrap();
        assert!(!json.contains("null"), "{json}");
        for number in json.split(|c: char| !(c.is_ascii_digit() || matches!(c, '#' | '.' | '-' | 'e' | '+'))) {
            if let Ok(n) = number.parse::<f64>() {
                assert!(n.abs() < 1e10, "{number} in {json}");
            }
        }
    }
    const HUGE: &str = "99999999999999999999999999";
    let effects = format!(
        r#"<a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:effectLst><a:glow rad="{HUGE}"><a:srgbClr val="FF0000"/></a:glow><a:outerShdw blurRad="{HUGE}" dist="{HUGE}" sx="{HUGE}" sy="-{HUGE}"><a:srgbClr val="000000"/></a:outerShdw><a:reflection dist="{HUGE}" sy="{HUGE}"/><a:softEdge rad="{HUGE}"/></a:effectLst>"#
    );
    check(&frame(&deck("", &shape("rect", &effects, ""))));
    for how in [
        format!(r#"<a:stretch><a:fillRect l="-{HUGE}" b="-{HUGE}"/></a:stretch>"#),
        format!(r#"<a:srcRect l="-{HUGE}"/><a:tile tx="{HUGE}" sx="{HUGE}" sy="1" algn="ctr"/>"#),
    ] {
        check(&frame(&with_picture("", &shape("ellipse", &format!(r#"<a:blipFill><a:blip r:embed="ID"/>{how}</a:blipFill>"#), ""))));
    }
    let path = format!(
        r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:path path="circle"><a:fillToRect l="{HUGE}" r="1"/></a:path><a:tileRect l="-{HUGE}"/></a:gradFill>"#
    );
    check(&frame(&deck("", &shape("ellipse", &path, ""))));
    // In a table, in text, and in bent letters.
    check(&frame(&deck("", &table(&[&format!("<a:tcPr>{path}</a:tcPr>")]))));
    let props = format!("{path}{}", effects.split_once("</a:solidFill>").unwrap().1);
    check(&frame(&deck("", &words("<a:bodyPr/>", &props))));
    check(&bent(&format!(r#"<a:ln w="{HUGE}">{path}</a:ln>{props}"#)));
}

#[test]
fn the_shadow_of_upright_text_stands_with_it() {
    let shadow = r#"<a:effectLst><a:outerShdw dist="38100"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst>"#;
    let text = format!(
        "<p:txBody><a:bodyPr vert=\"eaVert\"/><a:p><a:r><a:rPr sz=\"1800\">{shadow}</a:rPr><a:t>\u{7E26}</a:t></a:r></a:p></p:txBody>"
    );
    let items = frame(&deck("", &shape("rect", "<a:noFill/>", &text)));
    let [Item::Group { items, .. }] = &items[..] else { panic!("{items:?}") };
    let [Item::Layer(shadow), Item::Group { rot: turned, .. }] = &items[..] else { panic!("{items:?}") };
    assert!(matches!(&shadow.items[..], [Item::Group { rot, .. }] if rot == turned), "{shadow:?}");
}

/// A table of one row with these cells' properties (`a:tcPr`), each 100 by 50 pixels.
fn table(cells: &[&str]) -> String {
    let columns = r#"<a:gridCol w="952500"/>"#.repeat(cells.len());
    let cells: String =
        cells.iter().map(|c| format!("<a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>x</a:t></a:r></a:p></a:txBody>{c}</a:tc>")).collect();
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="20" name="t"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="952500" y="952500"/><a:ext cx="1905000" cy="476250"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid>{columns}</a:tblGrid><a:tr h="476250">{cells}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#
    )
}

#[test]
fn a_cell_is_filled_with_a_picture_or_a_pattern() {
    let cells = table(&[
        r#"<a:tcPr><a:blipFill><a:blip r:embed="ID"><a:grayscl/></a:blip><a:stretch><a:fillRect l="-10000"/></a:stretch></a:blipFill></a:tcPr>"#,
        r#"<a:tcPr><a:pattFill prst="horz"><a:fgClr><a:srgbClr val="FF0000"/></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill></a:tcPr>"#,
        &format!("<a:tcPr>{RED_TO_BLUE}</a:tcPr>"),
    ]);
    let items = frame(&with_picture("", &cells));
    let [Item::Layer(cut), Item::Text { .. }, Item::Rect { fill: Some(back), .. }, Item::Layer(dots), Item::Text { .. }, down, Item::Text { .. }] =
        &items[..]
    else {
        panic!("{items:?}")
    };
    assert_eq!(cut.path.as_deref(), Some("M0 0H100V50H0Z"));
    assert!(matches!(&cut.items[..], [Item::Image { x: -10.0, w: 110.0, h: 50.0, media, .. }] if *media == format!("recolor:gray|{PNG}")));
    assert_eq!((back.as_str(), dots.x, dots.w, css(&dots.items[0])), ("#ffffff", 100.0, 100.0, "#ff0000"));
    assert_eq!(css(down), DOWN);
}

/// A shape with this text in it, its runs' properties the same.
fn words(body: &str, props: &str) -> String {
    let text = format!(
        "<p:txBody>{body}<a:p><a:r><a:rPr sz=\"1800\">{props}</a:rPr><a:t>One </a:t></a:r><a:r><a:t>two</a:t></a:r><a:r><a:rPr sz=\"1800\">{props}</a:rPr><a:t> three </a:t></a:r></a:p></p:txBody>"
    );
    shape("rect", "<a:noFill/>", &text)
}

#[test]
fn a_gradient_in_text_goes_over_its_line() {
    let across = RED_TO_BLUE.replace("5400000", "0");
    let items = frame(&deck("", &words("<a:bodyPr/>", &across)));
    let [Item::Layer(one), Item::Text { text: two, .. }, Item::Layer(three)] = &items[..] else { panic!("{items:?}") };
    assert_eq!(two, "two");
    // Both runs show their part of one gradient, over the line without the space at its end.
    assert_eq!((one.x, one.w, &one.ink), (three.x, three.w, &three.ink));
    let (css, past) = one.ink.as_ref().unwrap();
    assert!(css.starts_with("linear-gradient(90deg,#ff0000 ") && *past > 0.0, "{css}");
    let Item::Text { x, w, text, .. } = &three.items[0] else { panic!("{three:?}") };
    assert_eq!(text, " three ");
    assert!(x + w > three.w - past, "the space is past it: {three:?}");
    // It's plain text again in a color picked here, and where every stop is one color.
    let same = RED_TO_BLUE.replace("0000FF", "FF0000");
    let items = frame(&deck("", &words("<a:bodyPr/>", &same)));
    assert!(items.iter().all(|i| matches!(i, Item::Text { .. })), "{items:?}");
    // Its shadow is the letters', not the gradient's box.
    let items = frame(&deck("", &words("<a:bodyPr/>", RED_TO_BLUE).replace("<a:noFill/>", &format!("<a:noFill/>{SHADOW}"))));
    let Item::Layer(shadow) = &items[0] else { panic!("{items:?}") };
    assert!(shadow.tint.is_some() && matches!(&shadow.items[0], Item::Layer(l) if l.ink.is_none() && !l.items.is_empty()), "{shadow:?}");
}

#[test]
fn a_pattern_in_text_goes_over_its_line() {
    let red =
        r#"<a:pattFill prst="pct50"><a:fgClr><a:srgbClr val="FF0000"/></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill>"#;
    let pkg = deck("", &words("<a:bodyPr/>", red));
    let items = frame(&pkg);
    let [Item::Layer(one), Item::Text { text: two, .. }, Item::Layer(three)] = &items[..] else { panic!("{items:?}") };
    assert_eq!(two, "two");
    // Both runs show their part of one pattern, the same one that fills a shape.
    assert_eq!((one.x, one.w, &one.ink, &one.path, &one.behind), (three.x, three.w, &three.ink, &three.path, &three.behind));
    let (color, past) = one.ink.as_ref().unwrap();
    assert_eq!((color.as_str(), one.behind.as_deref(), *past > 0.0), ("#ff0000", Some("#ffffff"), true));
    let in_shape = frame(&deck("", &shape("rect", red, "")));
    let dots = in_shape.iter().find_map(|i| if let Item::Layer(l) = i { Some(l) } else { None }).unwrap();
    assert_eq!((&one.path, one.tile), (&dots.path, dots.tile));
    // What can only be one color, such as an underline, is the pattern's average.
    let mut v = open(&pkg);
    v.paint(&mut FixedMeasurer::default(), 0);
    let Item::Text { s, .. } = &one.items[0] else { panic!("{one:?}") };
    assert_eq!(v.new_styles()[*s as usize].color, "#ff8080");
}

/// What WordArt between two straight lines draws, its letters squares with these properties.
fn bent(props: &str) -> Vec<Item> {
    let body = r#"<a:bodyPr wrap="none"><a:prstTxWarp prst="textPlain"><a:avLst/></a:prstTxWarp></a:bodyPr>"#;
    let mut v = open(&with_picture("", &words(body, props).replace("<a:r><a:t>two</a:t></a:r>", "")));
    v.want_outlines(&mut FixedMeasurer::default());
    super::tests::give_square_letters(&mut v);
    let items = v.paint(&mut FixedMeasurer::default(), 0).items;
    items.into_iter().find_map(|i| if let Item::Group { items, .. } = i { Some(items) } else { None }).unwrap()
}

#[test]
fn bent_letters_have_their_own_fill_outline_and_shadow() {
    let line = r#"<a:ln w="19050"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></a:ln>"#;
    let items = bent(&format!("{line}{RED_TO_BLUE}{SHADOW}"));
    let [Item::Layer(shadow), Item::Layer(fill), Item::Path { stroke, sw, .. }] = &items[..] else { panic!("{items:?}") };
    assert_eq!((shadow.tint.as_deref(), stroke.as_deref(), *sw), (Some("#ff0000"), Some("#00ff00"), 2.0));
    // Over the whole box, as the letters are.
    assert!(matches!(&fill.items[..], [Item::Rect { w: 200.0, h: 100.0, .. }]) && fill.line, "{fill:?}");
    // Only an outline, and a picture.
    let items = bent(&format!("{line}<a:noFill/>"));
    assert!(matches!(&items[..], [Item::Path { fill: None, stroke: Some(_), .. }]), "{items:?}");
    let items = bent(r#"<a:blipFill><a:blip r:embed="ID"/><a:stretch/></a:blipFill>"#);
    assert!(matches!(&layer(&items[0]).items[..], [Item::Image { media, .. }] if media == PNG), "{items:?}");
    let items = bent("");
    assert!(matches!(&items[..], [Item::Path { fill: Some(_), stroke: None, ink: true, .. }]), "{items:?}");
}

#[test]
fn a_pasted_shape_keeps_the_picture_it_is_filled_with() {
    let fill = r#"<a:blipFill><a:blip r:embed="ID"><a:lum bright="20000"/></a:blip><a:srcRect t="10000"/><a:stretch/></a:blipFill>"#;
    let style = r#"<p:style><a:lnRef idx="1"><a:srgbClr val="FF0000"/></a:lnRef><a:fillRef idx="0"/><a:effectRef idx="0"/></p:style>"#;
    let cell = table(&[&format!("<a:tcPr>{fill}</a:tcPr>")]).replace(r#"id="20""#, r#"id="21""#);
    // A picture's own look comes too, but not the one an artistic effect was made from.
    let layers = r#"<a:lum bright="20000"/><a:extLst><a:ext uri="x"><a14:imgLayer xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" r:embed="ID"/></a:ext></a:extLst>"#;
    let pic = format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="22" name="p"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>{}<p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
        fill.replace(r#"<a:lum bright="20000"/>"#, layers).replace("a:blipFill", "p:blipFill")
    );
    let pkg = with_picture("", &(shape("ellipse", fill, style) + &cell + &pic));
    let mut from = open(&pkg);
    from.select_frames(vec![20, 21, 22]);
    let clipboard = from.copy_frames();
    // How many of a slide's frames show the picture, by its bytes.
    let shows = |v: &mut SlidesView| {
        let json = serde_json::to_string(&v.paint(&mut FixedMeasurer::default(), 0).items).unwrap();
        let ids = json.split("recolor:lum,20,0|").skip(1).map(|rest| rest.split('"').next().unwrap().to_string());
        ids.filter(|id| v.media(id).as_deref() == Some(pkg.part(PNG).unwrap())).count()
    };
    assert_eq!(shows(&mut from), 3);
    // In another deck, whose rId of the same name is something else, and in this one again.
    for (mut to, count) in [(open(&deck("", &shape("rect", "", ""))), 3), (from, 6)] {
        assert!(to.paste_frames(&clipboard));
        assert_eq!(shows(&mut to), count);
        let id = to.slide_id(0).unwrap();
        let bytes = to.save().unwrap();
        let mut back = SlidesView::open(&bytes).unwrap();
        assert_eq!(shows(&mut back), count, "saved");
        assert_eq!(to.slide_hash(&id), back.slide_hash(&id), "it's no change to the slide's history");
        let saved = Package::read(&bytes).unwrap();
        let xml = String::from_utf8(saved.part(SLIDE).unwrap().to_vec()).unwrap();
        assert!(!xml.contains("media:"), "{xml}");
        assert_eq!(xml.matches("lnRef").count() / 2, count / 3, "its style came too");
        to.undo();
        assert_eq!(shows(&mut to), count - 3);
    }
    // A relationship from an older clipboard isn't one of this slide's.
    let mut from = open(&pkg);
    from.select_frames(vec![20, 21]);
    let mut old: serde_json::Value = serde_json::from_str(&from.copy_frames()).unwrap();
    old["media"] = serde_json::json!({});
    let old = old.to_string().replace("media:", "");
    let mut to = open(&pkg);
    assert!(to.paste_frames(&old));
    assert_eq!(shows(&mut to), 3);
}
