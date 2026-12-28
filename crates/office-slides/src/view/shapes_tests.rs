use office_engine::measure::FixedMeasurer;

use super::tests::{deck, slide_with, slide_xml};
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
