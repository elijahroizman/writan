use office_core::drawing::look::{FillLook, GlowLook};
use office_core::opc::Package;
use office_engine::measure::FixedMeasurer;
use serde_json::json;

use super::tests::{deck, design, picture_look, slide_with, slide_xml, themed};
use super::*;

const PNG: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1];

/// A deck whose slide has a shape with `props` and `style` in it, selected.
fn with_shape(props: &str, style: &str) -> SlidesView {
    let sp = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name="Mine"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{props}</p:spPr>{style}</p:sp></p:spTree>"#
    );
    let mut pkg = Package::read(&slide_with(&deck(&[&["Title"]]), &[("</p:spTree>", &sp)])).unwrap();
    let theme = pkg.part_names().find(|p| p.contains("/theme/theme")).unwrap().to_string();
    let mut xml = String::from_utf8(pkg.part(&theme).unwrap().to_vec()).unwrap();
    // The last of its fills and effects are a gradient and a shadow, as in Office's own theme.
    for (list, last) in [
        (
            "fillStyleLst",
            r#"<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0"><a:schemeClr val="phClr"><a:tint val="94000"/></a:schemeClr></a:gs><a:gs pos="100000"><a:schemeClr val="phClr"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill>"#,
        ),
        (
            "effectStyleLst",
            r#"<a:effectStyle><a:effectLst><a:outerShdw blurRad="57150" dist="19050" dir="5400000" algn="ctr" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="63000"/></a:srgbClr></a:outerShdw></a:effectLst></a:effectStyle>"#,
        ),
    ] {
        let end = xml.find(&format!("</a:{list}>")).unwrap();
        let start = xml[..end].rfind(if list == "fillStyleLst" { "<a:solidFill" } else { "<a:effectStyle>" }).unwrap();
        xml.replace_range(start..end, last);
    }
    pkg.replace(&theme, xml.into_bytes()).unwrap();
    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.select_frames(vec![9]);
    v
}

fn set(v: &mut SlidesView, patch: serde_json::Value) -> bool {
    v.set_looks(&serde_json::from_value(patch).unwrap())
}

const SOLID: &str = r#"<a:scene3d><a:camera prst="isometricLeftDown"><a:rot lat="2100000" lon="3000000" rev="0"/></a:camera><a:lightRig rig="harsh" dir="t"><a:rot lat="0" lon="0" rev="2700000"/></a:lightRig></a:scene3d><a:sp3d extrusionH="254000" contourW="12700" prstMaterial="metal"><a:bevelT w="50800" h="38100" prst="angle"/><a:bevelB/><a:extrusionClr><a:schemeClr val="accent2"/></a:extrusionClr><a:contourClr><a:srgbClr val="FF0000"/></a:contourClr></a:sp3d>"#;

#[test]
fn what_has_no_control_stays_when_the_rest_changes() {
    let mut host = FixedMeasurer::default();
    let line = r#"<a:ln w="25400"><a:gradFill flip="none"><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="0" scaled="0"/></a:gradFill></a:ln>"#;
    let shadow = r#"<a:outerShdw blurRad="76200" dist="12700" dir="8100000" sx="90000" sy="-23000" kx="800400" algn="br" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="20000"/></a:srgbClr></a:outerShdw>"#;
    let props = format!(r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>{line}<a:effectLst>{shadow}</a:effectLst>{SOLID}"#);
    let mut v = with_shape(&props, "");
    let mut paint = |v: &mut SlidesView| format!("{:?}", v.paint(&mut host, 0).items);
    let solid = paint(&mut v);
    // Each of them is drawn.
    for part in [SOLID, shadow, line] {
        assert_ne!(paint(&mut with_shape(&props.replace(part, ""), "")), solid, "{part}");
    }
    let mut shaded = v.selected_looks().effects.unwrap().shadow.unwrap();
    shaded.blur = 10.0;
    let patch =
        json!({ "fill": { "kind": "color", "hex": "#0000FF" }, "line": { "width": 5 }, "effects": { "shadow": shaded, "soft": 2 } });
    assert!(set(&mut v, patch));
    let xml = saved(&mut v);
    let line = line.replace("25400", "63500");
    for part in [
        SOLID,
        &line,
        r#"dist="12700""#,
        r#"sx="90000""#,
        r#"sy="-23000""#,
        r#"kx="800400""#,
        r#"algn="br""#,
        r#"<a:srgbClr val="0000FF"/></a:solidFill>"#,
    ] {
        assert!(xml.contains(part), "{part} in {xml}");
    }
    // The same goes for how a picture's tiles are laid.
    let mut v = with_shape(r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>"#, "");
    let media = v.add_picture(PNG.to_vec(), "image/png");
    let tile = json!({ "x": 3, "y": 4, "width": 50, "height": 25, "align": "ctr", "flip": "xy" });
    assert!(set(&mut v, json!({ "fill": { "kind": "picture", "media": media, "alpha": 100, "tile": tile } })));
    let mut fill = serde_json::to_value(v.selected_looks().fill).unwrap();
    fill["alpha"] = 40.into();
    assert!(set(&mut v, json!({ "fill": fill })));
    assert!(saved(&mut v).contains(r#"<a:tile tx="38100" ty="50800" sx="50000" sy="25000" flip="xy" algn="ctr"/>"#));
}

#[test]
fn a_shape_in_3_d_is_flat_while_its_text_is_edited() {
    let mut host = FixedMeasurer::default();
    let mut v = with_shape(&format!(r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>{SOLID}"#), "");
    v.begin_edit(&mut host, 9, None);
    v.insert_text("Words");
    v.end_edit();
    v.sync_caret();
    let (turned, before) = (format!("{:?}", v.paint(&mut host, 0).items), v.revisions()[0]);
    assert!(v.is_bent(0, 9));
    v.begin_edit(&mut host, 9, None);
    v.sync_caret();
    assert!(v.revisions()[0] > before && !v.is_bent(0, 9), "it's drawn again");
    assert_ne!(format!("{:?}", v.paint(&mut host, 0).items), turned);
    v.end_edit();
    v.sync_caret();
    assert_eq!(format!("{:?}", v.paint(&mut host, 0).items), turned);
}

fn saved(v: &mut SlidesView) -> String {
    slide_xml(&v.save().unwrap(), 0)
}

#[test]
fn a_shape_in_the_themes_look_shows_it_and_changes_from_there() {
    let style = r#"<p:style><a:lnRef idx="2"><a:schemeClr val="accent2"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="3"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style>"#;
    let mut v = with_shape("", style);
    let looks = v.selected_looks();
    let Some(FillLook::Gradient(g)) = &looks.fill else { panic!("{looks:?}") };
    assert!(g.stops.len() > 1);
    let line = looks.line.unwrap();
    assert!(matches!(&line.fill, FillLook::Color { .. }), "{line:?}");
    assert!(looks.effects.unwrap().shadow.is_some());
    // Only the width is the shape's own now, and only the glow is new.
    assert!(set(&mut v, json!({ "line": { "width": 5 }, "effects": { "glow": { "color": "#FF0000", "size": 8 } } })));
    let xml = saved(&mut v);
    assert!(xml.contains(r#"<a:ln w="63500"/>"#), "{xml}");
    assert!(xml.contains(r#"<a:glow rad="101600"><a:srgbClr val="FF0000"/></a:glow><a:outerShdw"#), "{xml}");
    assert!(xml.contains(style), "{xml}");
    let now = v.selected_looks();
    assert_eq!((now.fill, now.line.as_ref().unwrap().width), (looks.fill, 5.0));
    assert_eq!(now.line.unwrap().fill, line.fill);
    // Taken away, none of the theme's comes back.
    assert!(set(&mut v, json!({ "effects": { "glow": null, "shadow": null } })));
    assert!(saved(&mut v).contains("<a:effectLst/>"));
    assert_eq!(v.selected_looks().effects, Some(Default::default()));
    assert!(v.undo() && v.undo() && !v.can_undo());
}

#[test]
fn a_color_picked_from_the_theme_follows_it() {
    let mut host = FixedMeasurer::default();
    let mut v = with_shape("", "");
    v.begin_edit(&mut host, 9, None);
    v.insert_text("Words");
    v.end_edit();
    // What comes with the name is only what it was when it was picked.
    let look = json!({ "fill": { "kind": "color", "hex": "#00000080@accent1+40" }, "line": { "fill": { "kind": "color", "hex": "#000000@accent2-25" } } });
    assert!(set(&mut v, look));
    v.text_style(&TextPatch { color: Some("#000000@tx2".into()), ..Default::default() });
    let xml = saved(&mut v);
    for part in [
        r#"<a:solidFill><a:schemeClr val="accent1"><a:lumMod val="60000"/><a:lumOff val="40000"/><a:alpha val="50000"/></a:schemeClr></a:solidFill>"#,
        r#"<a:solidFill><a:schemeClr val="accent2"><a:lumMod val="75000"/></a:schemeClr></a:solidFill>"#,
        r#"<a:solidFill><a:schemeClr val="tx2"/></a:solidFill>"#,
    ] {
        assert!(xml.contains(part), "{part} in {xml}");
    }
    let fill = |v: &SlidesView| match v.selected_looks().fill {
        Some(FillLook::Color { hex }) => hex,
        other => panic!("{other:?}"),
    };
    let was = fill(&v);
    assert!(was.ends_with("80@accent1+40"), "{was}");
    assert!(v.set_theme_color(0, "accent1", "#336699"));
    assert_eq!(fill(&v), "#75A3D180@accent1+40");
    // As clear as before, but no longer the theme's.
    assert!(set(&mut v, json!({ "fill": { "kind": "color", "hex": "#75A3D180" } })));
    assert!(saved(&mut v).contains(r#"<a:srgbClr val="75A3D1"><a:alpha val="50000"/></a:srgbClr>"#));
    assert!(!set(&mut v, json!({ "fill": { "kind": "color", "hex": "#75A3D1@accent9" } })));
}

#[test]
fn every_fill_and_effect_draws_saves_and_opens_again() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let id = v.insert_shape("star5", false, [false; 2]);
    let media = v.add_picture(PNG.to_vec(), "image/png");
    let fills = [
        json!({ "kind": "gradient", "stops": [[0, "#FF0000"], [100, "#0000FF00"]], "path": "circle", "from": "tl" }),
        json!({ "kind": "pattern", "preset": "wave", "fore": "#112233", "back": "#FFFFFF" }),
        json!({ "kind": "picture", "media": media, "alpha": 40, "tile": { "x": 3, "width": 50 } }),
        json!({ "kind": "color", "hex": "#11223380" }),
        json!({ "kind": "none" }),
    ];
    let shadow = json!({ "color": "#00000066", "blur": 4, "distance": 3, "angle": 45, "align": "tl" });
    let mut drawn = Vec::new();
    for fill in fills {
        assert!(set(
            &mut v,
            json!({ "fill": fill, "line": { "dash": "dash" }, "effects": { "shadow": shadow, "soft": 2.5, "reflection": { "alpha": 50, "size": 55, "blur": 0.5, "distance": 4 } } })
        ));
        let looks = serde_json::to_value(v.selected_looks()).unwrap();
        let mut back = SlidesView::open(&v.save().unwrap()).unwrap();
        back.select_frames(vec![id]);
        let mut again = serde_json::to_value(back.selected_looks()).unwrap();
        if fill["kind"] == "picture" {
            // It's named by where it's saved now.
            assert!(again["fill"]["media"].as_str().unwrap().starts_with("ppt/media/"));
            again["fill"]["media"] = looks["fill"]["media"].clone();
        }
        assert_eq!(again, looks);
        let items = format!("{:?}", back.paint(&mut host, 0).items);
        assert!(!drawn.contains(&items));
        drawn.push(items);
    }
    assert!(!set(&mut v, json!({ "fill": picture_look("nope") })));
    assert!(!set(&mut v, json!({ "fill": { "kind": "color", "hex": "red" } })));
    assert!(!set(&mut v, json!({ "line": { "dash": "a\"b" } })));
}

#[test]
fn a_groups_effects_are_its_own_and_its_fill_its_shapes() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let a = v.insert_shape("rect", false, [false; 2]);
    let b = v.insert_shape("ellipse", false, [false; 2]);
    v.set_fill(Some("00FF00"));
    v.select_frames(vec![a, b]);
    assert_eq!(v.selected_looks().fill, None, "they aren't alike");
    v.group(&mut host);
    assert!(set(
        &mut v,
        json!({ "fill": { "kind": "color", "hex": "#FF0000" }, "effects": { "glow": { "color": "#0000FF", "size": 5 } } })
    ));
    let looks = v.selected_looks();
    assert_eq!(looks.fill, Some(FillLook::Color { hex: "#FF0000".into() }));
    assert_eq!(looks.effects.unwrap().glow, Some(GlowLook { color: "#0000FF".into(), size: 5.0 }));
    let xml = saved(&mut v);
    assert!(
        xml.contains(r#"</a:xfrm><a:effectLst><a:glow rad="63500"><a:srgbClr val="0000FF"/></a:glow></a:effectLst></p:grpSpPr>"#),
        "{xml}"
    );
    assert_eq!(xml.matches("<a:glow").count(), 1);
    // PowerPoint doesn't open a group without this.
    assert!(xml.contains("<p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm>"), "{xml}");
}

#[test]
fn text_follows_a_new_fill_and_lines_have_none() {
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    v.insert_shape("rect", false, [false; 2]);
    let light = json!({ "kind": "gradient", "stops": [[0, "#FFFFFF"], [100, "#FFFF99"]] });
    assert!(set(&mut v, json!({ "fill": light })));
    assert!(saved(&mut v).contains(r#"<a:fontRef idx="minor"><a:schemeClr val="dk1"/>"#));
    v.insert_shape("line", false, [false; 2]);
    let looks = v.selected_looks();
    assert!(looks.fill.is_none() && looks.line.is_some());
    assert!(set(&mut v, json!({ "fill": light, "line": { "end": { "kind": "stealth", "width": "lg", "length": "sm" } } })));
    let xml = saved(&mut v);
    assert!(xml.contains(r#"<a:tailEnd type="stealth" w="lg" len="sm"/></a:ln></p:spPr>"#), "{xml}");
}

#[test]
fn a_shape_with_its_groups_fill_is_drawn_with_it() {
    let group = r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="8" name="G"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/><a:chOff x="0" y="0"/><a:chExt cx="952500" cy="952500"/></a:xfrm><a:solidFill><a:srgbClr val="AB12CD"/></a:solidFill></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="9" name="S"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:grpFill/></p:spPr></p:sp></p:grpSp></p:spTree>"#;
    let mut v = SlidesView::open(&slide_with(&deck(&[&["Title"]]), &[("</p:spTree>", group)])).unwrap();
    assert!(format!("{:?}", v.paint(&mut FixedMeasurer::default(), 0).items).contains("ab12cd"));
}

#[test]
fn a_placeholder_keeps_its_layouts_line_when_only_its_dashes_change() {
    let mut v = themed();
    let at = design(&v, "Two Content");
    v.set_active(at);
    let on_layout: Vec<u32> = v.shown().unwrap().frames.iter().map(|f| f.id).collect();
    v.select_frames(on_layout);
    v.set_line(Some("FF0000"), Some(4.0));
    let layout = v.slide(at).unwrap().part.clone().unwrap();
    v.set_active(1);
    v.add_slide(1, Some(&layout));
    let (slide, title) = (v.sel.active, v.shown().unwrap().frames[0].id);
    v.select_frames(vec![title]);
    let line = v.selected_looks().line.unwrap();
    assert_eq!((line.width, &line.fill), (4.0, &FillLook::Color { hex: "#FF0000".into() }));
    assert!(set(&mut v, json!({ "line": { "dash": "dash" } })));
    assert!(slide_xml(&v.save().unwrap(), slide)
        .contains(r#"<a:ln w="50800"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:prstDash val="dash"/></a:ln>"#));
}
