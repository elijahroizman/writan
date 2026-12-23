//! How drawings look: gradients, picture fills, shadows, WordArt and text that runs down the page.

use office_engine::display::Layer;
use office_engine::measure::FixedMeasurer;

use super::drawing_tests::{anchored, at, boxed, doc, drawn_text, para, shape, OVER, PICTURE};
use super::*;

/// What a shape draws, 200 by 100 pixels big.
fn drawn(graphic: &str) -> (WordView, Vec<Item>) {
    let source = anchored(OVER, &at(("page", 100), ("page", 200)), (200, 100), graphic) + "<w:p/>";
    drawn_from(&source)
}

fn drawn_from(source: &str) -> (WordView, Vec<Item>) {
    let mut v = WordView::open(&doc(source, "<w:p/>")).unwrap();
    let items = v.paint(&mut FixedMeasurer::default(), 0).items;
    (v, items)
}

/// Every layer drawn, at any depth, from the back.
fn layers(items: &[Item]) -> Vec<&Layer> {
    items
        .iter()
        .flat_map(|i| match i {
            Item::Layer(l) => [vec![&**l], layers(&l.items)].concat(),
            Item::Group { items, .. } => layers(items),
            _ => Vec::new(),
        })
        .collect()
}

/// How far what's in a layer is moved: by its own place in it, the layer's, and that one's matrix.
fn moved(l: &Layer) -> (f64, f64) {
    let (x, y) = if let Some(Item::Path { x, y, .. }) = l.items.first() { (*x, *y) } else { (0.0, 0.0) };
    l.m.map_or((l.x + x, l.y + y), |m| (l.x + x + m[4], l.y + y + m[5]))
}

fn fills(items: &[Item]) -> Vec<String> {
    let of = |i: &Item| match i {
        Item::Rect { fill, .. } => fill.iter().cloned().collect(),
        Item::Group { items, .. } => fills(items),
        Item::Layer(l) => fills(&l.items),
        _ => Vec::new(),
    };
    items.iter().flat_map(of).collect()
}

/// Checks gradients' stops against the ones they were made with: between two there are more, as colors don't
/// go in a straight line.
fn assert_stops(got: &[String], want: &[&str]) {
    let parts = |css: &str| css.trim_end_matches(')').split(',').map(str::to_string).collect::<Vec<_>>();
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (got, want) in got.iter().zip(want) {
        let (g, w) = (parts(got), parts(want));
        assert!(w.iter().all(|s| g.contains(s)) && g[..2] == w[..2] && g.last() == w.last(), "{got} isn't {want}");
    }
}

fn gradient(rest: &str) -> String {
    let stop = |at: u32, c: &str| format!(r#"<a:gs pos="{at}"><a:srgbClr val="{c}"/></a:gs>"#);
    format!(
        r#"<a:prstGeom prst="rect"/><a:gradFill rotWithShape="1"><a:gsLst>{}{}</a:gsLst>{rest}</a:gradFill>"#,
        stop(0, "FF0000"),
        stop(100_000, "0000FF")
    )
}

#[test]
fn gradients_are_drawn_through_their_shapes() {
    let (_, items) = drawn(&shape(&gradient(r#"<a:lin ang="5400000"/>"#), "", ""));
    assert_stops(&fills(&items), &["linear-gradient(180deg,#ff0000 0%,#0000ff 100%)"]);
    // (A rectangle's covers just its box, and another shape cuts it.)
    assert!(layers(&items).is_empty(), "{items:?}");
    let (_, items) = drawn(&shape(&gradient(r#"<a:lin ang="5400000"/>"#).replace("rect", "ellipse"), "", ""));
    assert!(layers(&items)[0].path.as_deref().is_some_and(|d| d.contains("200")), "{items:?}");
    let (_, items) =
        drawn(&shape(&gradient(r#"<a:path path="circle"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path>"#), "", ""));
    assert_stops(&fills(&items), &["radial-gradient(circle 111.8px at 100px 50px,#ff0000 0%,#0000ff 100%)"]);
    // Toward the middle from all four sides.
    let (_, items) =
        drawn(&shape(&gradient(r#"<a:path path="rect"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path>"#), "", ""));
    let sides = "0%,#ff0000 50%,#ff0000 50%,#0000ff 100%)";
    assert_stops(&fills(&items), &[&format!("linear-gradient(90deg,#0000ff {sides}"), &format!("linear-gradient(180deg,#0000ff {sides}")]);
    // One that stays level on the page in a shape that's turned.
    let level = gradient(r#"<a:lin ang="0"/>"#).replace(r#"rotWithShape="1""#, r#"rotWithShape="0""#);
    let (_, items) = drawn(&shape(&format!(r#"<a:xfrm rot="5400000"/>{level}"#), "", ""));
    assert!(fills(&items)[0].starts_with("linear-gradient(0deg,#ff0000 0%"), "{:?}", fills(&items));

    // Word's older markup: the first color is at the top with the focus at the end, and the second at the
    // middle with it there.
    let old = |fill: &str| {
        let source = format!(
            r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:rect style="position:absolute;width:150pt;height:75pt" fillcolor="#ff0000">{fill}</v:rect></w:pict></w:r></w:p><w:p/>"##
        );
        fills(&drawn_from(&source).1)
    };
    assert_stops(
        &old(r##"<v:fill type="gradient" color2="#0000ff" focus="100%"/>"##),
        &["linear-gradient(180deg,#ff0000 0%,#0000ff 100%)"],
    );
    assert_stops(&old(r##"<v:fill type="gradient" color2="#0000ff"/>"##), &["linear-gradient(180deg,#0000ff 0%,#ff0000 100%)"]);
    assert_stops(
        &old(r##"<v:fill type="gradient" color2="fill darken(128)" angle="90" focus="50%"/>"##),
        &["linear-gradient(90deg,#ff0000 0%,#800000 50%,#ff0000 100%)"],
    );
}

#[test]
fn shapes_are_filled_with_pictures() {
    let filled = |rest: &str| format!(r#"<a:prstGeom prst="ellipse"/><a:blipFill><a:blip r:embed="rIdPic"/>{rest}</a:blipFill>"#);
    let pictures = |items: &[Item]| super::drawing_tests::pictures(items);
    let (_, items) = drawn(&shape(&filled("<a:stretch><a:fillRect/></a:stretch>"), "", ""));
    let [cut] = layers(&items)[..] else { panic!("{items:?}") };
    assert!(
        cut.path.is_some()
            && matches!(&cut.items[..], [Item::Image { w, h, media, .. }] if (*w, *h) == (200.0, 100.0) && media.ends_with("p.png"))
    );
    // Its size can't be told, so one that's to repeat is stretched.
    let (_, items) = drawn(&shape(&filled(r#"<a:tile sx="100000" sy="100000" algn="tl"/>"#), "", ""));
    assert!(matches!(&layers(&items)[0].items[..], [Item::Image { .. }]), "{items:?}");

    // A picture can be cut to a shape, too, and have a shadow.
    let look = r#"<pic:spPr><a:prstGeom prst="ellipse"/><a:effectLst><a:outerShdw blurRad="57150" dist="95250" dir="0"><a:srgbClr val="000000"><a:alpha val="50000"/></a:srgbClr></a:outerShdw></a:effectLst></pic:spPr></pic:pic>"#;
    let (_, items) = drawn(&PICTURE.replace("</pic:pic>", look));
    let [shadow, _, cut] = layers(&items)[..] else { panic!("{items:?}") };
    assert_eq!((shadow.blur, shadow.alpha, moved(shadow)), (2.0, Some(0.5), (10.0, 0.0)));
    assert!(matches!(&cut.items[..], [Item::Image { .. }]) && cut.path.is_some());
    assert_eq!(pictures(&drawn(PICTURE).1).len(), 1);
}

const SHADOW: &str =
    r#"<a:effectLst><a:outerShdw dist="95250" dir="0" algn="ctr" rotWithShape="0"><a:srgbClr val="808080"/></a:outerShdw></a:effectLst>"#;

#[test]
fn shadows_fall_the_same_way_however_a_shape_is_turned() {
    let filled = r#"<a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>"#;
    for (xfrm, x, y) in [("", 10.0, 0.0), (r#"<a:xfrm rot="5400000"/>"#, 0.0, -10.0), (r#"<a:xfrm flipH="1"/>"#, -10.0, 0.0)] {
        let (_, items) = drawn(&shape(&format!("{xfrm}{filled}{SHADOW}"), "", ""));
        let [shadow] = layers(&items)[..] else { panic!("{items:?}") };
        assert_eq!(moved(shadow), (x, y), "{xfrm}");
        assert!(shadow.tint.as_deref() == Some("#808080") && shadow.round == Some([0.0; 3]), "{shadow:?}");
    }
    // One with no fill has its outline's shadow only.
    let (_, items) = drawn(&shape(
        &format!(
            r#"<a:prstGeom prst="rect"/><a:noFill/><a:ln w="19050"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln>{SHADOW}"#
        ),
        "",
        "",
    ));
    let shadow = layers(&items)[0];
    assert!(
        shadow.tint.as_deref() == Some("#808080")
            && matches!(&shadow.items[..], [Item::Path { fill: None, stroke: Some(_), sw, .. }] if *sw == 2.0)
    );
    // A click on it isn't one on the shape, and older markup says the same.
    let old = r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:rect style="position:absolute;width:150pt;height:75pt"><v:shadow on="t" color="#808080" offset="7.5pt,0"/></v:rect></w:pict></w:r></w:p><w:p/>"##;
    let (_, items) = drawn_from(old);
    assert_eq!(moved(layers(&items)[0]), (10.0, 0.0));
}

fn word_art(size: (f64, f64), attrs: &str, inner: &str, text: &str) -> String {
    format!(
        r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape type="#_x0000_t136" style="position:absolute;width:{}pt;height:{}pt" {attrs}>{inner}<v:textpath style="font-family:Arial" string="{text}"/></v:shape></w:pict></w:r></w:p><w:p/>"##,
        size.0 * 0.75,
        size.1 * 0.75
    )
}

#[test]
fn word_art_fills_its_box_with_its_own_outline() {
    let texts = |items: &[Item]| -> Vec<(f64, f64, f64, u32)> {
        fn walk(items: &[Item], out: &mut Vec<(f64, f64, f64, u32)>) {
            for i in items {
                match i {
                    Item::Text { x, y, w, s, .. } => out.push((*x, *y, *w, *s)),
                    Item::Group { items, .. } => walk(items, out),
                    Item::Layer(l) => walk(&l.items, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(items, &mut out);
        out
    };
    // A watermark is as wide as its shape, and as tall as it with room for letters that go lower.
    for size in [(400.0, 100.0), (100.0, 200.0)] {
        let (mut v, items) = drawn_from(&word_art(size, r##"fillcolor="silver" stroked="f""##, "", "DRAFT"));
        let [(x, y, w, s)] = texts(&items)[..] else { panic!("{items:?}") };
        assert_eq!((x, w), (0.0, size.0));
        let style = &v.new_styles()[s as usize];
        assert!(style.scale != 1.0 && style.outline == 0.0 && style.color == "#c0c0c0", "{style:?}");
        // (Letters go 0.8 up and 0.2 down here.)
        assert!((y - size.1 * 0.8).abs() < 1.0, "{y} in {size:?}");
    }
    // White letters with a black line: both are drawn, the line over the letters.
    let (mut v, items) = drawn_from(&word_art((300.0, 60.0), r##"fillcolor="white" strokecolor="black" strokeweight="1.5pt""##, "", "Hi"));
    let styles = v.new_styles();
    let looks: Vec<(String, f64)> =
        texts(&items).iter().map(|t| (styles[t.3 as usize].color.clone(), styles[t.3 as usize].outline)).collect();
    assert_eq!(looks, [("#ffffff".to_string(), 0.0), ("#000000".to_string(), 2.0)]);
    // With a shadow behind them, and hollow without a fill. Two lines share the height.
    let shadow = r##"<v:shadow on="t" color="#868686" opacity=".5" offset="3pt,3pt"/>"##;
    let (mut v, items) = drawn_from(&word_art((300.0, 60.0), r##"filled="f" strokecolor="red""##, shadow, "Up&#xA;Down"));
    let (all, styles) = (texts(&items), v.new_styles());
    assert_eq!((all.len(), layers(&items)[0].alpha), (4, Some(0.5)));
    assert!(all.iter().all(|t| styles[t.3 as usize].outline > 0.0) && (all[1].1 - all[0].1 - 30.0).abs() < 0.1, "{all:?}");

    // In Word 2010's markup, stretched and with its letters' own line.
    let run = |fill: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w14:textOutline xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" w14:w="19050"><w14:solidFill><w14:srgbClr w14:val="C00000"/></w14:solidFill></w14:textOutline><w14:textFill xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">{fill}</w14:textFill></w:rPr><w:t>Art</w:t></w:r></w:p>"#
        )
    };
    let warp = r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"><a:prstTxWarp prst="textPlain"/></wps:bodyPr>"#;
    let none = r#"<a:prstGeom prst="rect"/><a:noFill/>"#;
    let graphic = shape(none, &boxed(&run("<w14:noFill/>")), "").replace("<wps:bodyPr />", warp);
    let (mut v, items) = drawn(&graphic);
    let [(x, _, w, s)] = texts(&items)[..] else { panic!("{items:?}") };
    let style = &v.new_styles()[s as usize];
    assert_eq!((x, w, style.outline, style.color.as_str()), (0.0, 200.0, 2.0, "#c00000"));
    let (mut v, items) = drawn(&shape(none, &boxed(&run(r#"<w14:solidFill><w14:srgbClr w14:val="FFE699"/></w14:solidFill>"#)), ""));
    let styles = v.new_styles();
    let looks: Vec<&str> = texts(&items).iter().map(|t| styles[t.3 as usize].color.as_str()).collect();
    assert_eq!(looks, ["#ffe699", "#c00000"]);
}

#[test]
fn japanese_text_that_runs_down_the_page_stands_up() {
    let look = r#"<a:prstGeom prst="rect"/>"#;
    /// Each piece of text, and whether it stands or lies on its side.
    fn pieces(items: &[Item], turn: f64, out: &mut Vec<(String, f64)>) {
        for i in items {
            match i {
                Item::Text { text, .. } => out.push((text.clone(), turn.rem_euclid(360.0))),
                Item::Group { items, rot, .. } => pieces(items, turn + rot, out),
                _ => {}
            }
        }
    }
    let text = "縦「書」AB、";
    let old = format!(
        r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:rect style="position:absolute;width:150pt;height:150pt"><v:textbox style="layout-flow:vertical-ideographic"><w:txbxContent>{}</w:txbxContent></v:textbox></v:rect></w:pict></w:r></w:p><w:p/>"##,
        para(text)
    );
    let cell = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="1500"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="3000"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="1500" w:type="dxa"/><w:textDirection w:val="tbRlV"/></w:tcPr>{}</w:tc></w:tr></w:tbl><w:p/>"#,
        para(text)
    );
    let shown = |items: &[Item]| {
        let mut out = Vec::new();
        pieces(items, 0.0, &mut out);
        out
    };
    let want = [("縦", 0.0), ("「", 90.0), ("書", 0.0), ("」AB", 90.0), ("、", 0.0)].map(|(t, r)| (t.to_string(), r));
    for items in [drawn(&shape(look, &boxed(&para(text)), r#"vert="eaVert""#)).1, drawn_from(&old).1, drawn_from(&cell).1] {
        assert_eq!(shown(&items), want);
    }
    // Turned text that isn't for it lies on its side.
    let (_, items) = drawn(&shape(look, &boxed(&para(text)), r#"vert="vert""#));
    assert_eq!(shown(&items), [(text.to_string(), 90.0)]);
    let _ = drawn_text(&items, (0.0, 0.0));
}

#[test]
fn shapes_have_patterns_soft_edges_inner_shadows_and_reflections() {
    let filled = r#"<a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="4F81BD"/></a:solidFill>"#;
    let line = r#"<a:ln w="19050"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln>"#;
    let effect = |e: &str| format!("<a:effectLst>{e}</a:effectLst>");

    // A pattern: one color all over, and dots of the other, repeated.
    let pattern = |xfrm: &str| {
        shape(
            &format!(
                r#"{xfrm}<a:prstGeom prst="ellipse"/><a:pattFill prst="horz"><a:fgClr><a:srgbClr val="FF0000"/></a:fgClr><a:bgClr><a:srgbClr val="FFFF00"/></a:bgClr></a:pattFill>"#
            ),
            "",
            "",
        )
    };
    let (_, items) = drawn(&pattern(""));
    let [cut, ..] = layers(&items)[..] else { panic!("{items:?}") };
    let [Item::Rect { fill: Some(back), .. }, Item::Layer(dots)] = &cut.items[..] else { panic!("{:?}", cut.items) };
    assert!(cut.path.is_some() && back == "#ffff00" && dots.tile == 32.0 && dots.path.as_deref().unwrap().starts_with("M0 0H32V1.33H0Z"));
    assert!(matches!(&dots.items[..], [Item::Rect { fill: Some(f), .. }] if f == "#ff0000"));
    // It stays level in a shape that's turned.
    let (_, items) = drawn(&pattern(r#"<a:xfrm rot="2700000"/>"#));
    assert!(
        matches!(&layers(&items)[0].items[..], [Item::Group { rot, items, .. }] if rot.rem_euclid(360.0) == 315.0 && items.len() == 2),
        "{items:?}"
    );

    let (_, items) = drawn(&shape(&format!("{filled}{line}{}", effect(r#"<a:softEdge rad="95250"/>"#)), "", ""));
    assert!(matches!(layers(&items)[..], [soft] if soft.soft == 10.0 && soft.path.is_some() && soft.items.len() == 1));

    // Over the fill and under the line.
    let inner = effect(r#"<a:innerShdw blurRad="57150" dist="95250" dir="0"><a:srgbClr val="000000"/></a:innerShdw>"#);
    let backward = r#"<a:custGeom><a:pathLst><a:path w="10" h="10"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="0" y="10"/></a:lnTo><a:lnTo><a:pt x="10" y="10"/></a:lnTo><a:lnTo><a:pt x="10" y="0"/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>"#;
    for geometry in ["rect", "ellipse", "star5", "donut", backward] {
        let outline = if geometry == backward { backward.to_string() } else { format!(r#"<a:prstGeom prst="{geometry}"/>"#) };
        let (_, items) = drawn(&shape(&format!("{}{line}{inner}", filled.replace(r#"<a:prstGeom prst="rect"/>"#, &outline)), "", ""));
        let own: Vec<&Item> =
            items.iter().flat_map(|i| if let Item::Group { items, .. } = i { items.iter().collect() } else { vec![i] }).collect();
        let [Item::Path { fill: Some(_), stroke: None, .. }, Item::Layer(inside), Item::Path { fill: None, stroke: Some(_), .. }] = own[..]
        else {
            panic!("{geometry}: {own:?}")
        };
        let [Item::Layer(shadow)] = &inside.items[..] else { panic!("{:?}", inside.items) };
        // (The shape is a hole in what casts it.)
        let [Item::Path { d, .. }] = &shadow.items[..] else { panic!("{geometry}: {shadow:?}") };
        assert!(shadow.blur == 2.0 && inside.path.is_some() && d.matches('Z').count() > 1, "{geometry}: {shadow:?}");
    }

    // Upside down under it, with its text and without its shadow.
    let mirror = r#"<a:reflection stA="50000" endPos="40000" dir="5400000" sy="-100000" algn="bl" rotWithShape="0"/>"#;
    let shadowed = effect(&format!(r#"{}{mirror}"#, SHADOW.replace("<a:effectLst>", "").replace("</a:effectLst>", "")));
    let (_, items) = drawn(&shape(&format!("{filled}{shadowed}"), &super::drawing_tests::boxed(&para("Text")), ""));
    let all = layers(&items);
    let mirrored = all.iter().find(|l| l.fade.is_some()).unwrap();
    let [a, b, c, d, ..] = mirrored.m.unwrap();
    assert_eq!((mirrored.fade, [a, b, c, d]), (Some([0.0, 0.0, 0.5, 0.4, 0.0]), [1.0, 0.0, 0.0, -1.0]));
    let texts = |items: &[Item]| format!("{items:?}").matches("Text {").count();
    assert!(texts(&mirrored.items) == 1 && layers(&mirrored.items).is_empty(), "{:?}", mirrored.items);

    // A link in it can be opened, and isn't one there, on its side too.
    let linked = r#"<w:p><w:hyperlink w:anchor="there"><w:r><w:t>Link</w:t></w:r></w:hyperlink></w:p>"#;
    for settings in ["", r#"vert="vert""#] {
        let (_, items) = drawn(&shape(&format!("{filled}{shadowed}"), &super::drawing_tests::boxed(linked), settings));
        let mirrored = layers(&items).into_iter().find(|l| l.fade.is_some()).unwrap();
        let links = |items: &[Item]| format!("{items:?}").matches(r##"link: Some("#there")"##).count();
        assert_eq!((links(&items), links(&mirrored.items)), (1, 0), "{settings}");
    }

    // Pictures too, which need the code that loads on demand then.
    for (e, count) in [
        (r#"<a:softEdge rad="95250"/>"#, 1),
        (mirror, 1),
        (r#"<a:innerShdw blurRad="57150" dist="95250" dir="0"><a:srgbClr val="000000"/></a:innerShdw>"#, 0),
    ] {
        let look = format!(r#"<pic:spPr><a:prstGeom prst="rect"/>{}</pic:spPr></pic:pic>"#, effect(e));
        let graphic = PICTURE.replace("</pic:pic>", &look);
        let (v, items) = drawn(&graphic);
        assert!(on_demand::needed(&v.doc), "{e}");
        assert!(!layers(&items).is_empty(), "{e}");
        assert_eq!(layers(&items).iter().filter(|l| l.soft > 0.0 || l.fade.is_some()).count(), count, "{e}: {items:?}");
    }
}
