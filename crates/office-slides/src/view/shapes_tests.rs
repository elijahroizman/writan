use office_engine::measure::FixedMeasurer;

use super::tests::{deck, slide_with, slide_xml};
use office_engine::geometry::freeform::Freeform;

use super::*;

fn opened() -> SlidesView {
    SlidesView::open(&deck(&[&["Title"]])).unwrap()
}

/// The slide's markup once saved, and the deck read back from that.
fn reopened(v: &mut SlidesView) -> (String, SlidesView) {
    let bytes = v.save().unwrap();
    (slide_xml(&bytes, 0), SlidesView::open(&bytes).unwrap())
}

#[test]
fn every_preset_can_be_inserted_and_survives_saving() {
    let mut host = FixedMeasurer::default();
    let mut v = opened();
    let names: Vec<_> = office_engine::geometry::preset_names().collect();
    for name in &names {
        v.insert_shape(name, true, [false; 2]);
    }
    let (_, back) = reopened(&mut v);
    let mut back = back;
    let presets: Vec<_> = back.slides()[0].frames[1..].iter().map(|f| f.shape.preset.clone().unwrap()).collect();
    assert_eq!(presets, names);
    let kinds: Vec<_> =
        back.elements(&mut host, 0)[1..].iter().filter(|e| e.kind == "connector").map(|e| e.preset.clone().unwrap()).collect();
    assert_eq!(kinds.len(), 10, "{kinds:?}");
}

#[test]
fn a_new_arrow_is_written_as_powerpoint_writes_one() {
    let mut v = opened();
    v.insert_shape("straightConnector1", false, [false, true]);
    let (xml, _) = reopened(&mut v);
    assert!(xml.contains("<p:cxnSp>"), "{xml}");
    assert!(xml.contains(r#"<a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom>"#), "{xml}");
    assert!(xml.contains(r#"<a:tailEnd type="triangle"/></a:ln>"#), "{xml}");
    assert!(!xml.contains("headEnd"), "{xml}");
}

#[test]
fn a_handle_changes_the_shape_its_text_room_and_the_file() {
    let mut host = FixedMeasurer::default();
    let mut v = opened();
    let id = v.insert_shape("rightArrow", false, [false; 2]);
    let b = v.selected_boxes(&mut host)[0].1;
    let handles = v.adjust_handles(&mut host);
    assert_eq!(handles.len(), 2);
    // The head's handle, on the top edge, dragged left to half of the arrow.
    let to = v.adjusting(&mut host, 1, b.x + b.w / 2.0, b.y).unwrap();
    assert!((to.handles[1].0 - b.w / 2.0).abs() < 0.05, "{to:?}");
    assert!(v.adjust(id, &to.values));
    assert_eq!(v.adjust_handles(&mut host), to.handles);
    assert!(!v.adjust(id, &[("nothing".into(), 1.0)]));
    let (xml, mut back) = reopened(&mut v);
    assert!(xml.contains(r#"<a:prstGeom prst="rightArrow"><a:avLst><a:gd name="adj1" fmla="val 50000"/><a:gd name="adj2""#), "{xml}");
    back.select_frames(vec![id]);
    assert_eq!(back.adjust_handles(&mut host), to.handles);
    assert!(v.undo());
    v.select_frames(vec![id]);
    assert_eq!(v.adjust_handles(&mut host), handles);
    // Flipped, the pointer's place is still the handle's.
    v.flip(&mut host, true);
    let to = v.adjusting(&mut host, 1, b.x + b.w * 0.25, b.y).unwrap();
    assert!((to.handles[1].0 - b.w * 0.75).abs() < 0.05, "{to:?}");
}

#[test]
fn changing_the_shape_keeps_everything_else() {
    let shape = r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name="Mine"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="9525" y="9525"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:custGeom><a:avLst/><a:pathLst><a:path w="1" h="1"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="1" y="1"/></a:lnTo></a:path></a:pathLst></a:custGeom><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:effectLst><a:softEdge rad="12700"/></a:effectLst></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:t>Hi</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>"#;
    let mut v = SlidesView::open(&slide_with(&deck(&[&["Title"]]), &[("</p:spTree>", shape)])).unwrap();
    v.select_frames(vec![9]);
    v.change_shape("hexagon");
    v.change_shape("no such shape");
    v.change_shape("line");
    let (xml, _) = reopened(&mut v);
    assert!(xml.contains(r#"<a:prstGeom prst="hexagon"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:effectLst><a:softEdge rad="12700"/></a:effectLst>"#), "{xml}");
    assert!(!xml.contains("custGeom"), "{xml}");
    assert!(v.undo());
    assert!(reopened(&mut v).0.contains("custGeom"));
}

#[test]
fn a_new_action_button_goes_where_powerpoints_does() {
    let mut v = opened();
    v.insert_shape("actionButtonForwardNext", true, [false; 2]);
    let (xml, mut back) = reopened(&mut v);
    assert!(xml.contains(r#"<a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=nextslide"/></p:cNvPr>"#), "{xml}");
    let button = |v: &mut SlidesView| v.elements(&mut FixedMeasurer::default(), 0).remove(1);
    assert_eq!(button(&mut back).jump.as_deref(), Some("nextslide"));
    // Given a link, it opens that.
    let id = button(&mut back).id.parse().unwrap();
    back.set_link(id, Some("https://example.com"));
    assert_eq!(button(&mut back).jump, None);
}

#[test]
fn a_new_bracket_has_no_fill() {
    let mut host = FixedMeasurer::default();
    let mut v = opened();
    v.insert_shape("leftBracket", true, [false; 2]);
    assert_eq!(v.elements(&mut host, 0)[1].shape_style.as_ref().unwrap().fill_mode, "none");
    let (xml, _) = reopened(&mut v);
    assert!(xml.contains(r#"<a:fillRef idx="0">"#), "{xml}");
}

fn line(points: &[[f64; 2]], closed: bool) -> Vec<Freeform> {
    serde_json::from_value(serde_json::json!([{ "lines": [{ "closed": closed, "from": points[0], "legs": points[1..].iter().map(|p| serde_json::json!({ "to": p })).collect::<Vec<_>>() }] }])).unwrap()
}

#[test]
fn a_freeform_is_drawn_where_its_points_are() {
    let mut host = FixedMeasurer::default();
    let mut v = opened();
    assert_eq!(v.insert_freeform(&line(&[[5.0, 5.0]], false)), 0);
    let open = v.insert_freeform(&line(&[[100.0, 50.0], [200.0, 150.0], [300.0, 50.0]], false));
    let closed = v.insert_freeform(&line(&[[100.0, 250.0], [200.0, 350.0], [300.0, 250.0]], true));
    let (xml, mut back) = reopened(&mut v);
    assert!(xml.contains(r#"<a:path w="1905000" h="952500"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="952500" y="952500"/></a:lnTo><a:lnTo><a:pt x="1905000" y="0"/></a:lnTo></a:path>"#), "{xml}");
    let of = |v: &mut SlidesView, id: u32| {
        let e = v.elements(&mut FixedMeasurer::default(), 0).into_iter().find(|e| e.id == id.to_string()).unwrap();
        ([e.x, e.y, e.width, e.height], e.kind, e.shape_style.unwrap().fill_mode)
    };
    assert_eq!(of(&mut back, open), ([100.0, 50.0, 200.0, 100.0], "shape", "none"));
    assert_eq!(of(&mut back, closed), ([100.0, 250.0, 200.0, 100.0], "shape", "solid"));
    assert!(v.undo() && v.undo() && !v.can_undo());
    // One that's straight across has no height.
    let flat = back.insert_freeform(&line(&[[10.0, 10.0], [90.0, 10.0]], false));
    assert_eq!(of(&mut back, flat).0, [10.0, 10.0, 80.0, 0.0]);
    assert!(back.points(&mut host, 0, flat).is_some());
    reopened(&mut back);
}

#[test]
fn a_changed_point_moves_no_other_on_the_slide() {
    let mut host = FixedMeasurer::default();
    let mut v = opened();
    let id = v.insert_shape("triangle", true, [false; 2]);
    let b = v.selected_boxes(&mut host)[0].1;
    v.set_box(&mut host, id, Boxed { rot: 30.0, ..b });
    v.flip(&mut host, true);
    let places = |v: &mut SlidesView| -> Vec<(f64, f64)> {
        let (shape, b) = v.points(&mut FixedMeasurer::default(), 0, id).unwrap();
        // The last leg goes back to the first point.
        shape[0].lines[0].legs.iter().rev().map(|l| b.point(l.to[0] / b.w, l.to[1] / b.h)).collect()
    };
    let before = places(&mut v);
    let mut shape = v.points(&mut host, 0, id).unwrap().0;
    let first = &mut shape[0].lines[0].legs[0];
    first.to = [first.to[0] + 60.0, first.to[1] + 25.0];
    assert!(v.set_points(&mut host, id, &shape));
    let after = places(&mut v);
    assert_eq!(before.len(), after.len());
    let far = |i: usize| (before[i].0 - after[i].0).hypot(before[i].1 - after[i].1);
    assert!((0..before.len() - 1).all(|i| far(i) < 0.05) && far(before.len() - 1) > 60.0, "{before:?} {after:?}");
    // It's a shape of its own now, in the colors it had.
    let e = v.elements(&mut host, 0).remove(1);
    assert_eq!((e.preset, e.shape_style.unwrap().fill_mode), (None, "solid"));
    assert!(v.undo());
    assert_eq!(v.elements(&mut host, 0)[1].preset.as_deref(), Some("triangle"));
}

#[test]
fn a_line_whose_points_change_is_a_shape() {
    let mut host = FixedMeasurer::default();
    let mut v = opened();
    let id = v.insert_shape("straightConnector1", false, [false, true]);
    let (mut shape, at) = v.points(&mut host, 0, id).unwrap();
    let to = shape[0].lines[0].legs[0].to;
    shape[0].lines[0].legs[0].curve = Some([[to[0] / 3.0, -80.0], [to[0] / 1.5, -80.0]]);
    assert!(v.set_points(&mut host, id, &shape));
    let (xml, mut back) = reopened(&mut v);
    assert!(!xml.contains("cxnSp") && xml.contains("<p:cNvSpPr/>") && xml.contains("<a:cubicBezTo>") && xml.contains("tailEnd"), "{xml}");
    let e = back.elements(&mut host, 0).remove(1);
    assert_eq!((e.kind, e.height.round(), e.shape_style.unwrap().fill_mode), ("shape", 60.0, "none"));
    // It bends up from where it was.
    assert!((e.y + e.height - at.y).abs() < 0.05 && (e.x - at.x).abs() < 0.05, "{} {}", e.y, at.y);
}
