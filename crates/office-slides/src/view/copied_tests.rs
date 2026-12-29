use office_core::opc::Package;
use office_engine::collab::TestRoom;
use office_engine::measure::FixedMeasurer;
use serde_json::json;

use super::super::tests::{deck, themed};
use super::*;
use crate::timing::{Op, Start};

const PNG: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1];
const TABLE_STYLE: &str = r#"<a:tblStyle xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" styleId="{11111111-2222-4333-8444-555555555555}" styleName="Ours"><a:wholeTbl><a:tcStyle><a:tcBdr/><a:fill><a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill></a:fill></a:tcStyle></a:wholeTbl></a:tblStyle>"#;

/// A slide with a chart, a picture, a video, a table in a style of its own, a link to the next slide, notes, an animation and a
/// transition, then two more.
fn full() -> SlidesView {
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    v.insert_chart(office_core::model::ChartKind::Column, Default::default());
    v.add_slide(0, None);
    v.add_slide(1, None);
    let bytes = v.save().unwrap();
    let mut pkg = Package::read(&bytes).unwrap();
    assert!(add_styles(&mut pkg, &[office_core::xml::parse_element(TABLE_STYLE).unwrap()]));
    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.set_active(0);
    v.insert_image(PNG.to_vec(), "image/png", 40.0, 30.0, "Photo");
    let media = v.add_media("video/mp4", vec![7; 50]);
    let poster = v.add_media("image/png", [PNG, &[2]].concat());
    let clip = json!({ "video": true, "media": media, "poster": poster, "width": 640, "height": 360, "length": 3166, "name": "clip" });
    v.insert_clip(&serde_json::from_value(clip).unwrap()).unwrap();
    v.insert_table(2, 2);
    v.change_slide(0, None, |s| {
        let FrameContent::Table { table } = &mut s.frames.last_mut().unwrap().content else { panic!() };
        table.style = Some("{11111111-2222-4333-8444-555555555555}".into());
    });
    let button = v.insert_shape("rect", false, [false; 2]);
    assert!(v.set_jump(button, None, Some(1)));
    let fade = r#"<p:cTn xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" presetID="10" presetClass="entr" presetSubtype="0" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn dur="500"/><p:tgtEl><p:spTgt spid="0"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn>"#;
    v.animate(0, &Op::Add { frame: button, paragraphs: false, markup: fade.into(), start: Start::Click, trigger: None, at: None }).unwrap();
    let push = crate::Transition { kind: "push".into(), direction: None, duration_ms: Some(900), on_click: true, after_ms: None };
    v.set_transition(&[0], Some(push));
    v.set_notes(0, "Say this");
    v
}

/// What a slide shows of all that `full` has, for comparing copies of it.
fn shown(v: &mut SlidesView, at: usize) -> Vec<String> {
    let mut out = Vec::new();
    for e in v.elements(&mut FixedMeasurer::default(), at) {
        let clip = e.clip.as_ref().map(|c| (v.media(c.media.as_deref().unwrap()).unwrap().to_vec(), c.playing));
        let picture = e.media.as_deref().map(|m| v.media(m).unwrap().to_vec());
        out.push(format!("{} {} {clip:?} {picture:?} jumps: {}", e.name, e.kind, e.jump.is_some()));
    }
    // Its colors are the theme's.
    let mut chart = serde_json::to_value(chart_of(v, at).map(|id| v.chart_info(at, id))).unwrap();
    for s in chart["series"].as_array_mut().into_iter().flatten() {
        s["color"].take();
    }
    out.push(chart.to_string());
    out.push(serde_json::to_string(&v.animations(at)).unwrap());
    out.push(format!("{:?} {}", crate::transition(&v.slides()[at]), crate::notes_text(&v.doc, at)));
    out
}

fn chart_of(v: &SlidesView, at: usize) -> Option<u32> {
    let is = |f: &&Frame| matches!(&f.content, FrameContent::Raw { xml, .. } if pptx::chart_element(xml).is_some());
    v.slides()[at].frames.iter().find(is).map(|f| f.id)
}

fn paste(from: &SlidesView, indexes: &[usize], to: &mut SlidesView, after: usize) -> usize {
    to.paste_slides(from.copy_slides(indexes).unwrap().into(), after).unwrap()
}

fn jumps_to(v: &mut SlidesView, at: usize) -> Vec<String> {
    v.elements(&mut FixedMeasurer::default(), at).into_iter().filter_map(|e| e.jump).collect()
}

fn slide_name(v: &SlidesView, at: usize) -> String {
    slide_ref(v.slides()[at].part.as_deref().unwrap())
}

#[test]
fn everything_on_a_slide_comes_along() {
    let mut from = full();
    let own = shown(&mut from, 0);
    for mut to in [themed(), SlidesView::blank(), full()] {
        let n = to.slides().len();
        assert_eq!(paste(&from, &[0, 1], &mut to, 0), 2);
        assert_eq!((to.slides().len(), to.selection().active), (n + 2, 1));
        assert_eq!(shown(&mut to, 1), own);
        // To the copy, and not to a slide with the same name here.
        assert_eq!(jumps_to(&mut to, 1), [slide_name(&to, 2)]);
        let before = to.save().unwrap();
        let mut back = SlidesView::open(&before).unwrap();
        assert_eq!(shown(&mut back, 1), own);
        assert_eq!(jumps_to(&mut back, 1), [slide_name(&back, 2)]);
        let pkg = Package::read(&before).unwrap();
        // Its workbook came with the chart, and the video is there once.
        assert!(pkg.part_names().any(|p| p.ends_with(".xlsx")));
        assert_eq!(pkg.part_names().filter(|p| p.ends_with(".mp4") && named_by_bytes(p)).count(), 1);
        assert_eq!(all_styles(&to), 1);

        // One step takes it back, and none of it is left in the file.
        assert!(to.undo());
        assert_eq!(to.slides().len(), n);
        let undone = Package::read(&to.save().unwrap()).unwrap();
        assert!(!undone.part_names().any(named_by_bytes), "{:?}", undone.part_names().collect::<Vec<_>>());
        assert!(to.redo());
        assert_eq!(shown(&mut to, 1), own);
        assert_eq!(shown(&mut SlidesView::open(&to.save().unwrap()).unwrap(), 1), own);
    }
}

#[test]
fn undo_and_redo_go_past_a_theme() {
    let (from, mut to) = (full(), SlidesView::blank());
    to.apply_theme("Grove").unwrap();
    paste(&from, &[0], &mut to, 0);
    let own = shown(&mut to, 1);
    (0..2).for_each(|_| assert!(to.undo()));
    (0..2).for_each(|_| assert!(to.redo()));
    assert_eq!(shown(&mut to, 1), own);
    assert_eq!(shown(&mut SlidesView::open(&to.save().unwrap()).unwrap(), 1), own);
    assert_eq!(all_styles(&to), 1);
}

fn all_styles(v: &SlidesView) -> usize {
    all_markup(v.doc.package.as_ref().unwrap()).iter().filter(|s| s.attr("styleName") == Some("Ours")).count()
}

#[test]
fn a_slide_goes_on_the_layout_with_its_name_and_looks_like_its_there() {
    let mut host = FixedMeasurer::default();
    let mut from = themed();
    let layouts: Vec<String> = from.layout_infos().into_iter().map(|l| l.path).collect();
    for l in &layouts {
        from.add_slide(from.slides().len() - 1, Some(l));
    }
    let picked: Vec<usize> = (from.slides().len() - layouts.len()..from.slides().len()).collect();
    let mut to = SlidesView::blank();
    to.apply_theme("Graphite").unwrap();
    paste(&from, &picked, &mut to, 1);
    for (n, &i) in picked.iter().enumerate() {
        let name = |v: &SlidesView, at: usize| crate::template(&v.doc, v.slides()[at].layout.as_deref()).unwrap().name.clone();
        assert_eq!(name(&to, 2 + n), name(&from, i));
        // As a slide made here on that layout has it.
        let layout = to.slides()[2 + n].layout.clone().unwrap();
        let last = to.slides().len() - 1;
        to.add_slide(last, Some(&layout));
        let boxes = |v: &mut SlidesView, host: &mut FixedMeasurer, at: usize| {
            let all = v.elements(host, at).into_iter().filter(|e| e.placeholder.is_some());
            let mut all: Vec<_> =
                all.map(|e| format!("{:?} {:.0} {:.0} {:.0} {:.0}", e.placeholder, e.x, e.y, e.width, e.height)).collect();
            all.sort();
            all
        };
        assert_eq!(boxes(&mut to, &mut host, 2 + n), boxes(&mut to, &mut host, last + 1), "{}", name(&to, 2 + n));
        to.undo();
    }
}

#[test]
fn a_new_decks_own_slides_take_on_the_theme() {
    let from = SlidesView::blank();
    let mut to = SlidesView::blank();
    to.apply_theme("Graphite").unwrap();
    paste(&from, &[0, 1], &mut to, 1);
    for (at, name) in [(2, "Title Slide"), (3, "Title and Content")] {
        assert_eq!(crate::template(&to.doc, to.slides()[at].layout.as_deref()).unwrap().name, name);
        for f in &to.slides()[at].frames {
            assert!(f.placeholder.is_some() && f.shape.xfrm.is_none(), "{f:?}");
            assert!(f.paragraphs()[0].runs().all(|r| r.props.color.is_none() && r.props.font.is_none()));
        }
    }
    // In another new deck they stay what they were.
    let mut plain = SlidesView::blank();
    paste(&from, &[0], &mut plain, 1);
    assert!(starter_kind(&plain.slides()[2]).is_some());
    plain.apply_theme("Graphite").unwrap();
    assert!(plain.slides()[2].frames[0].placeholder.is_some());
}

#[test]
fn text_without_a_place_on_the_layout_keeps_its_look() {
    let mut from = themed();
    let two = crate::layout(&from.doc, "Two Content").unwrap().part.clone();
    from.add_slide(0, Some(&two));
    for f in from.slides()[1].frames.iter().map(|f| f.id).collect::<Vec<_>>() {
        from.begin_edit(&mut FixedMeasurer::default(), f, None);
        from.insert_text("Words");
        from.end_edit();
    }
    // Its only layout is an empty one.
    let mut to = SlidesView::blank();
    paste(&from, &[1], &mut to, 0);
    let look = |v: &mut SlidesView, at: usize| {
        let all = v.elements(&mut FixedMeasurer::default(), at).into_iter();
        all.map(|e| format!("{:.0} {:.0} {:.0} {:.0} {:?}", e.x, e.y, e.width, e.height, e.text)).collect::<Vec<_>>()
    };
    assert!(to.slides()[1].frames.iter().all(|f| f.placeholder.is_none()));
    assert_eq!(look(&mut to, 1), look(&mut from, 1));
}

#[test]
fn links_go_to_copies_or_to_slides_that_are_there() {
    let mut v = full();
    // Only the slide with the link: the one it goes to is still here.
    let to = slide_name(&v, 1);
    let copy = v.copy_slides(&[0]).unwrap();
    v.paste_slides(copy.clone().into(), 2).unwrap();
    assert_eq!(jumps_to(&mut v, 3), std::slice::from_ref(&to));
    let saved = v.save().unwrap();
    assert_eq!(jumps_to(&mut SlidesView::open(&saved).unwrap(), 3), [to]);
    // In another presentation it goes nowhere, whatever its slides are called.
    let mut other = full();
    other.paste_slides(copy.into(), 0).unwrap();
    assert!(jumps_to(&mut other, 1).is_empty());
    assert!(!super::super::tests::slide_xml(&other.save().unwrap(), 1).contains("hlinksldjump"));

    // The words on a slide can link to another too.
    let mut from = SlidesView::open(&deck(&[&["One"], &["Two"]])).unwrap();
    from.change_slide(0, None, |s| {
        let FrameContent::Shape { text: Some(body), .. } = &mut s.frames[0].content else { panic!() };
        let run = body.paragraphs[0].runs_mut().next().unwrap();
        let click = Element::new(ns::A, "hlinkClick").with_attr(ns::R, "id", slide_ref("ppt/slides/slide2.xml"));
        let click = click.with_attr("", "action", office_core::formats::common::SLIDE_JUMP);
        run.origin = Origin::new(Element::new(ns::A, "r").with_child(Element::new(ns::A, "rPr").with_child(click)));
    });
    let from = SlidesView::open(&from.save().unwrap()).unwrap();
    let mut other = full();
    paste(&from, &[0, 1], &mut other, 2);
    let saved = other.save().unwrap();
    assert!(super::super::tests::slide_xml(&saved, 3).contains("hlinksldjump"));
    let pkg = Package::read(&saved).unwrap();
    let back = SlidesView::open(&saved).unwrap();
    let part = |at: usize| back.slides()[at].part.clone().unwrap();
    assert_eq!(pkg.related(&part(3), kind::SLIDE).unwrap().into_iter().map(|(_, to)| to).collect::<Vec<_>>(), [part(4)]);
}

#[test]
fn a_copy_holds_only_what_its_slides_need() {
    let v = full();
    let pkg = Package::read(&v.copy_slides(&[1]).unwrap()).unwrap();
    let names: Vec<&str> = pkg.part_names().collect();
    assert!(!names.iter().any(|p| p.contains("chart") || p.ends_with(".mp4") || p.ends_with(".png") || p.ends_with(".xlsx")), "{names:?}");
    let v = themed();
    let pkg = Package::read(&v.copy_slides(&[0]).unwrap()).unwrap();
    assert_eq!(pkg.part_names().filter(|p| pkg.content_type(p) == Some(types::PPTX_LAYOUT)).count(), 1);
}

#[test]
fn slides_of_another_size_fit() {
    let mut from = full();
    from.set_size(9_144_000, 6_858_000, false);
    let mut to = themed();
    paste(&from, &[0], &mut to, 0);
    let (w, h) = to.size();
    for e in to.elements(&mut FixedMeasurer::default(), 1) {
        assert!(e.x > -1.0 && e.y > -1.0 && e.x + e.width < w + 1.0 && e.y + e.height < h + 1.0, "{} {} {}", e.name, e.x, e.width);
    }
    SlidesView::open(&to.save().unwrap()).unwrap();
}

#[test]
fn an_edited_chart_and_the_one_it_was_are_two() {
    let from = full();
    let mut to = themed();
    paste(&from, &[0], &mut to, 0);
    let id = chart_of(&to, 1).unwrap();
    let edit = office_core::model::ChartEdit { field: office_core::model::ChartField::Value, series: 0, point: 0, value: "42".into() };
    to.set_active(1);
    assert!(to.edit_chart(id, edit));
    let mut to = SlidesView::open(&to.save().unwrap()).unwrap();
    paste(&from, &[0], &mut to, 1);
    let mut to = SlidesView::open(&to.save().unwrap()).unwrap();
    let mut chart = |at: usize| shown(&mut to, at).into_iter().find(|s| s.contains("series")).unwrap();
    assert!(chart(1).contains("42"));
    assert_eq!(chart(2), shown(&mut full(), 0).into_iter().find(|s| s.contains("series")).unwrap());
}

fn room(n: usize) -> TestRoom<SlidesView> {
    let bytes = themed().save().unwrap();
    TestRoom::from_views((0..n).map(|_| SlidesView::open(&bytes).unwrap()).collect())
}

#[test]
fn pasted_slides_reach_everyone_whole() {
    let mut from = full();
    let own = shown(&mut from, 0);
    let mut r = room(3);
    paste(&from, &[0, 1], &mut r.views[0], 0);
    paste(&from, &[0], &mut r.views[1], 1);
    // Someone types while they paste.
    r.views[2].set_active(1);
    r.views[2].insert_text_box();
    r.views[2].insert_text("Meanwhile");
    (0..3).for_each(|i| r.send(i));
    r.sync();
    let parts = |v: &SlidesView| v.slides().iter().map(|s| s.part.clone().unwrap()).collect::<Vec<_>>();
    let all = parts(&r.views[0]);
    assert_eq!(all.len(), 5);
    for v in &mut r.views {
        assert_eq!(parts(v), all);
        assert!(v.slides().iter().any(|s| s.frames.iter().any(|f| f.paragraphs().iter().any(|p| p.plain_text() == "Meanwhile"))));
        let bytes = v.save().unwrap();
        for v in [&mut *v, &mut SlidesView::open(&bytes).unwrap()] {
            assert_eq!(shown(v, 1), own);
            assert_eq!(jumps_to(v, 1), [slide_name(v, 2)]);
            assert_eq!(all_styles(v), 1);
        }
        let at = (0..5).rfind(|&at| chart_of(v, at).is_some()).unwrap();
        assert_eq!(shown(v, at).len(), own.len());
    }
    // Undo takes back only one's own.
    assert!(r.views[0].undo());
    r.send(0);
    r.sync();
    assert!(r.views.iter().all(|v| v.slides().len() == 3));
    assert!(r.views[0].redo());
    r.send(0);
    r.sync();
    for v in &mut r.views {
        assert_eq!(shown(&mut SlidesView::open(&v.save().unwrap()).unwrap(), 1), own);
    }
}

#[test]
fn two_table_styles_with_one_id_stay_apart() {
    let mut other = Package::read(&full().save().unwrap()).unwrap();
    let mut xml = String::from_utf8(other.part("ppt/tableStyles.xml").unwrap().to_vec()).unwrap();
    xml = xml.replace("ABCDEF", "123456");
    other.replace("ppt/tableStyles.xml", xml.into_bytes()).unwrap();
    let other = SlidesView::open(&other.to_bytes().unwrap()).unwrap();
    let mut r = room(2);
    paste(&full(), &[0], &mut r.views[0], 0);
    paste(&other, &[0], &mut r.views[1], 1);
    (0..2).for_each(|i| r.send(i));
    r.sync();
    // Each table's style, by what it says.
    let fills = |v: &SlidesView| {
        let mut found = Vec::new();
        for mut f in v.slides().iter().flat_map(|s| s.frames.clone()) {
            each_table(&mut f, &mut |t| found.extend(t.style.clone()));
        }
        let of = |id: &String| style_markup(v.doc.package.as_ref().unwrap(), &HashSet::from([id.clone()]))[0].to_xml_string();
        found.iter().map(|id| if of(id).contains("ABCDEF") { "first" } else { "second" }).collect::<Vec<_>>()
    };
    for v in &mut r.views {
        assert_eq!(fills(v), ["first", "second"]);
        assert_eq!(fills(&SlidesView::open(&v.save().unwrap()).unwrap()), ["first", "second"]);
    }
}

#[test]
fn a_new_slide_never_takes_the_name_a_link_still_has() {
    let (from, mut to) = (full(), themed());
    paste(&from, &[0, 1], &mut to, 0);
    let gone = slide_name(&to, 2);
    to.delete_slides(&[2]);
    paste(&from, &[2], &mut to, 1);
    assert_ne!(slide_name(&to, 2), gone);
    to.add_slide(2, None);
    assert_ne!(slide_name(&to, 3), gone);
}

#[test]
fn a_recovered_deck_has_the_pasted_slides() {
    use office_engine::collab::JournalTake;
    let mut from = full();
    let mut to = themed();
    to.recovery_start();
    paste(&from, &[0], &mut to, 0);
    // Too much for the log: it's stored whole.
    assert!(matches!(to.recovery_take(), JournalTake::Invalidated));
    let snapshot = to.save().unwrap();
    to.recovery_start();
    to.set_active(1);
    to.insert_text_box();
    to.insert_text("After");
    let JournalTake::Delta(op) = to.recovery_take() else { panic!("no edits kept") };
    let mut back = SlidesView::open(&snapshot).unwrap();
    assert!(back.recovery_apply(&op));
    let shown = shown(&mut SlidesView::open(&back.save().unwrap()).unwrap(), 1);
    assert!(super::super::tests::slide_xml(&back.save().unwrap(), 1).contains("After"));
    assert!(self::shown(&mut from, 0).iter().filter(|s| s.contains("clip") || s.contains("series")).all(|s| shown.contains(s)));
}

#[test]
fn a_background_and_its_picture_come_along() {
    use office_core::drawing::look::FillLook;
    let mut from = themed();
    let media = from.add_picture(PNG.to_vec(), "image/png");
    let picture: FillLook = serde_json::from_value(json!({ "kind": "picture", "media": media })).unwrap();
    from.set_background(&[0], Some(&picture));
    let mut to = SlidesView::blank();
    paste(&from, &[0], &mut to, 0);
    let saved = to.save().unwrap();
    for v in [&to, &SlidesView::open(&saved).unwrap()] {
        let FillLook::Picture(p) = serde_json::from_value(serde_json::to_value(v.background(1)).unwrap()["fill"].clone()).unwrap() else {
            panic!("no picture")
        };
        assert_eq!(&*v.media(&p.media).unwrap(), PNG);
    }
}

/// Run with `cargo test -- --ignored fit_offices_formats`.
#[test]
#[ignore]
fn pasted_slides_fit_offices_formats() {
    let from = full();
    let mut to = themed();
    paste(&from, &[0, 1], &mut to, 0);
    office_engine::testing::fits_office("pasted.pptx", &to.save().unwrap());
}
