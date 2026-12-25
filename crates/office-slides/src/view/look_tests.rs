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

/// Puts `list` in the deck's theme in place of its own.
pub(super) fn set_theme(pkg: &mut Package, name: &str, list: &str) {
    let part = pkg.part_names().find(|n| n.starts_with("ppt/theme/theme")).unwrap().to_string();
    let xml = String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap();
    let (open, close) = (format!("<a:{name}>"), format!("</a:{name}>"));
    let (from, to) = (xml.find(&open).unwrap() + open.len(), xml.find(&close).unwrap());
    let xml = format!("{}{list}{}", &xml[..from], &xml[to..]);
    pkg.replace(&part, xml.into_bytes()).unwrap();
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

const SHADOW: &str = r#"<a:effectLst><a:outerShdw blurRad="114300" dist="95250" dir="5400000"><a:srgbClr val="FF0000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst>"#;
const GREEN: &str = r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>"#;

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

/// A table of one row with these cells' properties (`a:tcPr`), each 100 by 50 pixels.
fn table(cells: &[&str]) -> String {
    let columns = r#"<a:gridCol w="952500"/>"#.repeat(cells.len());
    let cells: String =
        cells.iter().map(|c| format!("<a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>x</a:t></a:r></a:p></a:txBody>{c}</a:tc>")).collect();
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="20" name="t"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="952500" y="952500"/><a:ext cx="1905000" cy="476250"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid>{columns}</a:tblGrid><a:tr h="476250">{cells}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#
    )
}

/// A shape with this text in it, its runs' properties the same.
fn words(body: &str, props: &str) -> String {
    let text = format!(
        "<p:txBody>{body}<a:p><a:r><a:rPr sz=\"1800\">{props}</a:rPr><a:t>One </a:t></a:r><a:r><a:t>two</a:t></a:r><a:r><a:rPr sz=\"1800\">{props}</a:rPr><a:t> three </a:t></a:r></a:p></p:txBody>"
    );
    shape("rect", "<a:noFill/>", &text)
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
