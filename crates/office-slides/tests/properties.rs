//! Property-based tests for `office-slides` covering historical bug fixes and slide invariants.
//!
//! Run more cases with `PROPTEST_CASES=2000 cargo test -p office-slides --test properties`.

use std::collections::HashSet;

use office_core::model::{Body, Document, Frame, FrameContent, Kind, Origin, Slide};
use office_core::opc::content_types::types;
use office_core::opc::{rels, Package};
use office_core::xml::{ns, Element};
use office_core::Compiler;
use office_engine::measure::FixedMeasurer;
use office_slides::view::{Boxed, LinkedCell, SlidesView, TextPatch};
use proptest::prelude::*;

fn collect_frame_ids(frames: &[Frame], out: &mut Vec<u32>) {
    for f in frames {
        out.push(f.id);
        if let FrameContent::Group { frames: children } = &f.content {
            collect_frame_ids(children, out);
        }
    }
}

fn assert_slides_invariants(view: &SlidesView) {
    let slides = view.slides();
    assert!(!slides.is_empty(), "deck must always have >= 1 slide");
    assert!(view.selection().active < slides.len(), "active slide {} out of bounds (len {})", view.selection().active, slides.len());
    assert_eq!(view.revisions().len(), slides.len(), "revisions length mismatch");
    if let Some(ed) = &view.selection().editing {
        let mut ids = Vec::new();
        collect_frame_ids(&slides[view.selection().active].frames, &mut ids);
        assert!(ids.contains(&ed.frame), "editing frame {} missing on active slide", ed.frame);
    }
    for (si, slide) in slides.iter().enumerate() {
        let mut ids = Vec::new();
        collect_frame_ids(&slide.frames, &mut ids);
        let unique: HashSet<u32> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "duplicate frame ids on slide {si}: {ids:?}");
        assert!(ids.iter().all(|&id| id > 0), "zero frame id on slide {si}");
    }
}

fn assert_item_finite(item: &office_engine::display::Item) {
    use office_engine::display::Item;
    match item {
        Item::Text { x, y, w, ws, .. } => {
            assert!(x.is_finite() && y.is_finite() && w.is_finite() && ws.is_finite(), "non-finite text: {item:?}")
        }
        Item::Rect { x, y, w, h, .. } => {
            assert!(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite(), "non-finite rect: {item:?}")
        }
        Item::Line { x1, y1, x2, y2, w, .. } => {
            assert!(x1.is_finite() && y1.is_finite() && x2.is_finite() && y2.is_finite() && w.is_finite(), "non-finite line: {item:?}")
        }
        Item::Image { x, y, w, h, crop, .. } => {
            assert!(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite(), "non-finite image: {item:?}");
            if let Some(c) = crop {
                assert!(c.iter().all(|v| v.is_finite()), "non-finite crop: {item:?}");
            }
        }
        Item::Path { x, y, d, sw, .. } => {
            assert!(
                x.is_finite() && y.is_finite() && sw.is_finite() && !d.contains("NaN") && !d.contains("inf"),
                "non-finite path: {item:?}"
            );
        }
        Item::Group { x, y, w, h, rot, items, .. } => {
            assert!(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && rot.is_finite(), "non-finite group: {item:?}");
            for child in items {
                assert_item_finite(child);
            }
        }
        Item::Tile { x, y, w, h, tx, ty, tw, th, .. } => {
            assert!([x, y, w, h, tx, ty].iter().all(|v| v.is_finite()) && *tw > 0.0 && *th > 0.0, "bad tile: {item:?}");
        }
        Item::Layer(l) => {
            assert!(
                [l.x, l.y, l.w, l.h, l.sw, l.blur, l.soft]
                    .iter()
                    .chain(l.m.iter().flatten())
                    .chain(l.fade.iter().flatten())
                    .all(|v| v.is_finite()),
                "non-finite layer: {item:?}"
            );
            assert!(l.path.as_ref().is_none_or(|d| !d.contains("NaN") && !d.contains("inf")), "non-finite path: {item:?}");
            assert!(l.ink.as_ref().is_none_or(|(css, _)| !css.contains("NaN") && !css.contains("inf")), "non-finite gradient: {item:?}");
            for child in &l.items {
                assert_item_finite(child);
            }
        }
    }
}

fn assert_all_items_finite(view: &mut SlidesView, index: usize) {
    let mut host = FixedMeasurer::default();
    let paint = view.paint(&mut host, index);
    for item in &paint.items {
        assert_item_finite(item);
    }
}

fn find_frame(slide: &Slide, id: u32) -> Option<&Frame> {
    slide.frames.iter().find(|f| f.id == id)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    // ---- Stateful SlidesView invariant & undo/redo/save round-trip property ----

    #[test]
    fn slides_view_stateful_invariants_and_save_roundtrip(
        ops in prop::collection::vec(
            prop_oneof![
                // Add slide (including usize::MAX boundary)
                prop_oneof![Just(0usize), Just(1usize), Just(usize::MAX)].prop_map(|a| (0u8, a, String::new())),
                // Duplicate slides (including empty & OOB)
                prop_oneof![Just(0usize), Just(1usize), Just(99usize)].prop_map(|a| (1u8, a, String::new())),
                // Delete slides (including empty & OOB)
                prop_oneof![Just(0usize), Just(1usize), Just(99usize)].prop_map(|a| (2u8, a, String::new())),
                // Insert shape / text box / table
                Just((3u8, 0, "rightArrow".to_string())),
                Just((4u8, 0, String::new())),
                Just((5u8, 0, String::new())),
                // Table header/banded toggle
                prop_oneof![Just("header".to_string()), Just("banded".to_string())].prop_map(|s| (6u8, 0, s)),
                // Bullet toggle (bullet <-> numbered <-> none)
                prop_oneof![Just("bullet".to_string()), Just("numbered".to_string()), Just("none".to_string())]
                    .prop_map(|s| (7u8, 0, s)),
                // Duplicate & copy/paste frames
                Just((8u8, 0, String::new())),
                Just((9u8, 0, String::new())),
                // Set speaker notes
                "[a-zA-Z0-9 .,!?]{0,30}".prop_map(|s| (10u8, 0, s)),
                // Undo / Redo
                Just((11u8, 0, String::new())),
                Just((12u8, 0, String::new())),
            ],
            1..20,
        ),
    ) {
        let mut view = SlidesView::blank();
        assert_slides_invariants(&view);
        for (op, arg, text) in ops {
            match op {
                0 => {
                    if view.slides().len() < 8 {
                        view.add_slide(arg, None);
                    }
                }
                1 => {
                    if view.slides().len() < 8 {
                        if arg == 99 {
                            view.duplicate_slides(&[]);
                            view.duplicate_slides(&[99]);
                        } else {
                            let idx = arg % view.slides().len();
                            view.duplicate_slides(&[idx]);
                        }
                    }
                }
                2 => {
                    if arg == 99 {
                        view.delete_slides(&[]);
                        view.delete_slides(&[99]);
                    } else {
                        let idx = arg % view.slides().len();
                        view.delete_slides(&[idx]);
                    }
                }
                3 => {
                    let id = view.insert_shape(&text);
                    view.select_frames(vec![id]);
                }
                4 => {
                    let id = view.insert_text_box();
                    view.select_frames(vec![id]);
                }
                5 => {
                    let id = view.insert_table(2, 2);
                    view.select_frames(vec![id]);
                }
                6 => view.table_op(&text, None),
                7 => view.toggle_bullets(&text),
                8 => view.duplicate_frames(),
                9 => {
                    let clip = view.copy_frames();
                    if !clip.is_empty() {
                        view.paste_frames(&clip);
                    }
                }
                10 => {
                    let idx = view.selection().active;
                    view.set_notes(idx, &text);
                }
                11 => { view.undo(); }
                _ => { view.redo(); }
            }
            assert_slides_invariants(&view);
        }
        let active = view.selection().active;
        assert_all_items_finite(&mut view, active);
        let bytes = view.save().unwrap();
        let reopened = SlidesView::open(&bytes).unwrap();
        prop_assert_eq!(reopened.slides().len(), view.slides().len());
    }

    // ---- Commit c8e91de6: Linked Excel tables stay inside slide ----

    #[test]
    fn linked_excel_table_placement_stays_positive_and_within_slide(
        rows in 1usize..=8,
        cols in 1usize..=5,
    ) {
        let mut view = SlidesView::blank();
        let (sw, sh) = view.size();
        let grid: Vec<Vec<LinkedCell>> = (0..rows)
            .map(|r| {
                (0..cols)
                    .map(|c| LinkedCell {
                        text: format!("R{r}C{c}"),
                        bold: false,
                        italic: false,
                        align: None,
                        color: None,
                        fill: None,
                    })
                    .collect()
            })
            .collect();
        let id = view.insert_linked_table("sheet:A1:E8", &grid, "Linked Table");
        let mut host = FixedMeasurer::default();
        view.select_frames(vec![id]);
        let boxes = view.selected_boxes(&mut host);
        prop_assert_eq!(boxes.len(), 1);
        let b = boxes[0].1;
        prop_assert!(b.x.is_finite() && b.y.is_finite() && b.w > 0.0 && b.h > 0.0);
        prop_assert!(b.x >= 0.0 && b.y >= 0.0 && b.x + b.w <= sw + 1.0 && b.y + b.h <= sh + 1.0);
    }
}

#[test]
fn speaker_notes_never_leak_across_duplicated_deleted_and_added_slides() {
    let mut view = SlidesView::blank();
    let initial_len = view.slides().len();
    view.set_notes(0, "Alpha note");
    view.duplicate_slides(&[0]);
    view.set_notes(1, "Beta note");
    view.delete_slides(&[1]);
    view.add_slide(0, None);
    let saved = view.save().unwrap();
    let reopened = SlidesView::open(&saved).unwrap();
    assert_eq!(reopened.slides().len(), initial_len + 1);
    assert_eq!(office_slides::notes_text(&reopened.doc, 0), "Alpha note");
    assert!(office_slides::notes_text(&reopened.doc, 1).is_empty());
}

#[test]
fn auto_number_start_at_near_u32_max_never_panics() {
    for start_at in [0u32, 1, 3999, 4000, u32::MAX - 2, u32::MAX] {
        for kind in ["arabicPeriod", "alphaLcPeriod", "alphaUcPeriod", "romanLcPeriod", "romanUcPeriod"] {
            let mut view = SlidesView::blank();
            let id = view.insert_text_box();
            let mut ppr = Element::new(ns::A, "pPr");
            ppr.push(Element::new(ns::A, "buAutoNum").with_attr("", "type", kind).with_attr("", "startAt", start_at.to_string()));
            let mut p_el = Element::new(ns::A, "p");
            p_el.push(ppr);
            if let Body::Slides { slides, .. } = &mut view.doc.body {
                if let Some(frame) = slides[0].frames.iter_mut().find(|f| f.id == id) {
                    if let FrameContent::Shape { text: Some(body), .. } = &mut frame.content {
                        body.paragraphs[0].origin = Origin::new(p_el);
                    }
                }
            }
            assert_all_items_finite(&mut view, 0);
        }
    }
}

#[test]
fn counterexamples_table_header_and_bullet_switch_are_recorded_and_undoable() {
    // Counterexample #6A: table_op("header") and table_op("banded") must persist & be undoable!
    let mut view = SlidesView::blank();
    let tid = view.insert_table(3, 2);
    view.select_frames(vec![tid]);
    let before_origin = match &find_frame(&view.slides()[0], tid).unwrap().content {
        FrameContent::Table { table } => table.origin.id(),
        _ => panic!("expected table"),
    };
    view.table_op("header", None);
    let after_origin = match &find_frame(&view.slides()[0], tid).unwrap().content {
        FrameContent::Table { table } => table.origin.id(),
        _ => panic!("expected table"),
    };
    assert_ne!(before_origin, after_origin, "table_op('header') must not be silently dropped");
    assert!(view.undo());
    let undone_origin = match &find_frame(&view.slides()[0], tid).unwrap().content {
        FrameContent::Table { table } => table.origin.id(),
        _ => panic!("expected table"),
    };
    assert_eq!(undone_origin, before_origin);

    // Counterexample #6B: switching toggle_bullets("bullet") -> toggle_bullets("numbered") must persist!
    let mut view2 = SlidesView::blank();
    let bid = view2.insert_text_box();
    view2.select_frames(vec![bid]);
    view2.toggle_bullets("bullet");
    let bullet_xml = match &find_frame(&view2.slides()[0], bid).unwrap().content {
        FrameContent::Shape { text: Some(b), .. } => b.paragraphs[0].origin.get().unwrap().to_xml_string(),
        _ => panic!("expected text"),
    };
    assert!(bullet_xml.contains("buChar"), "expected buChar, got {bullet_xml}");
    view2.toggle_bullets("numbered");
    let num_xml = match &find_frame(&view2.slides()[0], bid).unwrap().content {
        FrameContent::Shape { text: Some(b), .. } => b.paragraphs[0].origin.get().unwrap().to_xml_string(),
        _ => panic!("expected text"),
    };
    assert!(num_xml.contains("buAutoNum"), "expected buAutoNum after switch, got {num_xml}");
}

#[test]
fn counterexample_duplicate_slides_empty_and_add_slide_max_keep_invariants() {
    let mut view = SlidesView::blank();
    let initial_len = view.slides().len();
    view.duplicate_slides(&[]);
    assert_slides_invariants(&view);
    assert!(!view.can_undo(), "empty duplicate_slides must not record a no-op undo step");
    view.delete_slides(&[]);
    assert_slides_invariants(&view);
    assert!(!view.can_undo(), "empty delete_slides must not record a no-op undo step");
    view.add_slide(usize::MAX, None);
    assert_slides_invariants(&view);
    assert_eq!(view.slides().len(), initial_len + 1);
}

#[test]
fn counterexample_ungroup_preserves_group_rotation_and_flips() {
    let mut host = FixedMeasurer::default();
    let mut view = SlidesView::blank();
    let a = view.insert_shape("rect");
    let b = view.insert_shape("ellipse");
    view.select_frames(vec![a, b]);
    view.group(&mut host);
    let gid = view.selection().frames[0];
    let gbox = view.selected_boxes(&mut host)[0].1;
    view.set_box(&mut host, gid, Boxed { rot: 90.0, ..gbox });
    view.flip(&mut host, true);
    view.ungroup();
    assert_slides_invariants(&view);
    let boxes = view.selected_boxes(&mut host);
    assert_eq!(boxes.len(), 2);
    for (_, bx) in boxes {
        assert!((bx.rot - 90.0).abs() < 1e-3 || (bx.rot - 270.0).abs() < 1e-3, "group rotation was dropped: {bx:?}");
    }
}

#[test]
fn slides_view_refuses_non_presentation_documents() {
    // Commit 2ddbd4eb: opening a Word or Excel document in SlidesView must fail cleanly.
    let compiler = Compiler::new();
    let docx = compiler.write(&Document::new(Kind::Word), Kind::Word).unwrap();
    let xlsx = compiler.write(&Document::new(Kind::Sheets), Kind::Sheets).unwrap();
    assert!(SlidesView::open(&docx).is_err());
    assert!(SlidesView::open(&xlsx).is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    // ---- Commit d57dc73f: Enter continues bullet/numbered lists in slide frames ----

    #[test]
    fn enter_continues_slide_bullets_across_text(
        first in "[a-zA-Z0-9 ]{1,20}",
        second in "[a-zA-Z0-9 ]{1,20}",
        kind in prop_oneof![Just("bullet"), Just("numbered")],
    ) {
        let mut host = FixedMeasurer::default();
        let mut view = SlidesView::blank();
        let id = view.insert_text_box();
        view.select_frames(vec![id]);
        view.toggle_bullets(kind);
        prop_assert!(view.begin_edit(&mut host, id, None));
        view.insert_text(&first);
        view.enter();
        view.insert_text(&second);
        view.end_edit();
        let frame = find_frame(&view.slides()[0], id).unwrap();
        let FrameContent::Shape { text: Some(body), .. } = &frame.content else {
            panic!("expected shape text");
        };
        prop_assert_eq!(body.paragraphs.len(), 2);
        let expected_tag = if kind == "bullet" { "buChar" } else { "buAutoNum" };
        for (i, p) in body.paragraphs.iter().enumerate() {
            let xml = p.origin.get().map(|e| e.to_xml_string()).unwrap_or_default();
            prop_assert!(xml.contains(expected_tag), "paragraph {} lost {} after Enter: {}", i, expected_tag, xml);
        }
    }

    // ---- Commit e5dad55d: Clearing slide text preserves run formatting ----

    #[test]
    fn clearing_slide_text_preserves_formatting(
        initial in "[a-zA-Z]{2,16}",
        replacement in "[a-zA-Z]{2,16}",
        bold in any::<bool>(),
        italic in any::<bool>(),
        size_pt in 10u32..48,
    ) {
        let mut host = FixedMeasurer::default();
        let mut view = SlidesView::blank();
        let id = view.insert_text_box();
        prop_assert!(view.begin_edit(&mut host, id, None));
        view.insert_text(&initial);
        view.select_all_text();
        view.text_style(&TextPatch {
            bold: Some(bold),
            italic: Some(italic),
            font_size: Some(size_pt as f64),
            ..Default::default()
        });
        view.select_all_text();
        view.backspace(false);
        view.insert_text(&replacement);
        view.end_edit();
        let frame = find_frame(&view.slides()[0], id).unwrap();
        let FrameContent::Shape { text: Some(body), .. } = &frame.content else {
            panic!("expected shape text");
        };
        let run = body.paragraphs[0].content.iter().find_map(|i| match i {
            office_core::model::Inline::Text(r) if !r.text.is_empty() => Some(r),
            _ => None,
        }).expect("replacement text run missing");
        prop_assert_eq!(run.props.bold, Some(bold));
        prop_assert_eq!(run.props.italic, Some(italic));
        prop_assert_eq!(run.props.size.map(|s| s.points().round() as u32), Some(size_pt));
    }

    // ---- Commits 204152e0 & 127ba40b: Chart previews with explicit/reversed/extreme axes ----

    #[test]
    fn chart_preview_with_explicit_or_reversed_axes_stays_finite(
        chart_tag in prop_oneof![Just("barChart"), Just("lineChart"), Just("areaChart"), Just("scatterChart")],
        values in prop::collection::vec(
            prop_oneof![
                -1e6f64..1e6,
                Just(0.0),
                Just(1e12),
                Just(-1e12),
                Just(1e308),
            ],
            1..=8,
        ),
        min_val in prop::option::of(-1e6f64..1e6),
        max_val in prop::option::of(-1e6f64..1e6),
        reverse in any::<bool>(),
    ) {
        let mut view = SlidesView::blank();
        let saved = view.save().unwrap();
        let mut pkg = Package::read(&saved).unwrap();
        let orient = if reverse { "maxMin" } else { "minMax" };
        let min_xml = min_val.map(|v| format!(r#"<c:min val="{v}"/>"#)).unwrap_or_default();
        let max_xml = max_val.map(|v| format!(r#"<c:max val="{v}"/>"#)).unwrap_or_default();
        let pts: String = values
            .iter()
            .enumerate()
            .map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#))
            .collect();
        let ser_body = if chart_tag == "scatterChart" {
            format!(r#"<c:yVal><c:numRef><c:numCache><c:ptCount val="{}"/>{pts}</c:numCache></c:numRef></c:yVal>"#, values.len())
        } else {
            format!(r#"<c:val><c:numRef><c:numCache><c:ptCount val="{}"/>{pts}</c:numCache></c:numRef></c:val>"#, values.len())
        };
        let extra = if chart_tag == "barChart" { r#"<c:barDir val="col"/><c:grouping val="clustered"/>"# } else { "" };
        let ax1 = if chart_tag == "scatterChart" {
            format!(r#"<c:valAx><c:axId val="1"/><c:scaling><c:orientation val="{orient}"/>{min_xml}{max_xml}</c:scaling><c:axPos val="b"/><c:crossAx val="2"/></c:valAx>"#)
        } else {
            r#"<c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="b"/><c:crossAx val="2"/></c:catAx>"#.to_string()
        };
        let chart_xml = format!(
            r#"<c:chartSpace xmlns:c="{c}" xmlns:a="{a}"><c:chart><c:plotArea><c:{chart_tag}>{extra}<c:ser><c:idx val="0"/><c:order val="0"/>{ser_body}</c:ser><c:axId val="1"/><c:axId val="2"/></c:{chart_tag}>{ax1}<c:valAx><c:axId val="2"/><c:scaling><c:orientation val="{orient}"/>{min_xml}{max_xml}</c:scaling><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#,
            c = ns::C,
            a = ns::A,
        );
        pkg.put("ppt/charts/chart1.xml", chart_xml.into_bytes(), "application/vnd.openxmlformats-officedocument.drawingml.chart+xml");
        let rid = pkg.relate("ppt/slides/slide1.xml", rels::kind::CHART, "ppt/charts/chart1.xml").unwrap();
        let mut slide_doc = pkg.xml("ppt/slides/slide1.xml").unwrap();
        let gf = office_core::xml::parse(format!(
            r#"<p:graphicFrame xmlns:p="{p}" xmlns:a="{a}" xmlns:r="{r}" xmlns:c="{c}"><p:nvGraphicFramePr><p:cNvPr id="77" name="Chart 1"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="914400" y="914400"/><a:ext cx="4572000" cy="2743200"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="{rid}"/></a:graphicData></a:graphic></p:graphicFrame>"#,
            p = ns::P, a = ns::A, r = ns::R, c = ns::C,
        ).as_bytes()).unwrap().root;
        slide_doc.root.child_mut(ns::P, "cSld").unwrap().child_mut(ns::P, "spTree").unwrap().push(gf);
        pkg.put_xml("ppt/slides/slide1.xml", &slide_doc, types::PPTX_SLIDE);
        let bytes = pkg.to_bytes().unwrap();
        let mut reopened = SlidesView::open(&bytes).unwrap();
        assert_all_items_finite(&mut reopened, 0);
    }
}
