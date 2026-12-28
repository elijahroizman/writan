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

#[test]
fn a_shape_is_raised_turned_and_flat_again() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let id = v.insert_shape("star5", false, [false; 2]);
    let before = saved(&mut v);
    let mut drawn = vec![format!("{:?}", v.paint(&mut host, 0).items)];
    for solid in [
        json!({ "bevel": { "kind": "circle", "width": 10, "height": 6 } }),
        json!({ "camera": "perspectiveRelaxed", "rotation": [309.6, 0, 0] }),
        json!({ "depth": 30, "contour": 2, "contourColor": "#FF0000" }),
        json!({ "camera": "obliqueTopRight", "rotation": [0, 0, 0], "bevel": null }),
        json!({ "material": "clear", "light": "harsh" }),
        json!({ "camera": "orthographicFront", "rotation": [200, 0, 0] }),
    ] {
        assert!(set(&mut v, json!({ "solid": solid })));
        let looks = v.selected_looks().solid;
        let mut back = SlidesView::open(&v.save().unwrap()).unwrap();
        back.select_frames(vec![id]);
        assert_eq!(back.selected_looks().solid, looks);
        let items = format!("{:?}", back.paint(&mut host, 0).items);
        assert!(!drawn.contains(&items) && !items.contains("NaN"), "{solid}");
        drawn.push(items);
    }
    assert!(!set(&mut v, json!({ "solid": { "material": "\"" } })));
    assert!(set(&mut v, json!({ "solid": { "depth": 0, "contour": 0, "rotation": [0, 0, 0], "material": "warmMatte" } })));
    assert_eq!(saved(&mut v), before, "nothing of it is left");
}

#[test]
fn a_plain_picture_can_be_solid_and_a_solid_shape_is_flat_while_its_edited() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    v.insert_image(PNG.to_vec(), "image/png", 100.0, 100.0, "Picture");
    let flat = format!("{:?}", v.paint(&mut host, 0).items);
    assert!(set(&mut v, json!({ "solid": { "bevel": { "kind": "circle", "width": 6, "height": 6 } } })));
    assert_ne!(format!("{:?}", v.paint(&mut host, 0).items), flat);
    v.delete_frames();

    let id = v.insert_shape("rect", false, [false; 2]);
    v.begin_edit(&mut host, id, None);
    v.insert_text("Words");
    v.end_edit();
    assert!(set(&mut v, json!({ "solid": { "camera": "isometricLeftDown", "rotation": [35, 45, 0] } })));
    v.sync_caret();
    let (turned, before) = (format!("{:?}", v.paint(&mut host, 0).items), v.revisions()[0]);
    v.begin_edit(&mut host, id, None);
    v.sync_caret();
    assert!(v.revisions()[0] > before, "it's drawn again");
    assert_ne!(format!("{:?}", v.paint(&mut host, 0).items), turned);
    v.end_edit();
    v.sync_caret();
    assert_eq!(format!("{:?}", v.paint(&mut host, 0).items), turned);
    // See-through is a look too, and none is really none.
    assert!(set(&mut v, json!({ "solid": { "camera": "orthographicFront", "rotation": [0, 0, 0], "material": "clear" } })));
    assert!(saved(&mut v).contains(r#"prstMaterial="clear""#));
    assert!(set(&mut v, json!({ "solid": { "material": "warmMatte" } })));
    assert!(!saved(&mut v).contains("sp3d"));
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
