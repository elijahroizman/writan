use office_core::drawing::Xfrm;
use office_core::model::{Body, Document, Frame, Paragraph, Slide};
use office_core::units::Emu;
use office_core::xml::ns;
use office_core::{Compiler, Kind};
use office_engine::display::Item;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos};

use super::*;
use crate::Decks;

pub(super) fn deck(texts: &[&[&str]]) -> Vec<u8> {
    let mut doc = Document::new(Kind::Slides);
    let slides = texts
        .iter()
        .map(|frames| Slide {
            frames: frames
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    Frame::text_box(
                        i as u32 + 2,
                        Xfrm {
                            x: Emu::from_inches(1.0),
                            y: Emu::from_inches(1.0 + i as f64 * 1.5),
                            width: Emu::from_inches(6.0),
                            height: Emu::from_inches(1.0),
                            ..Default::default()
                        },
                        vec![Paragraph::text(*t)],
                    )
                })
                .collect(),
            ..Default::default()
        })
        .collect();
    doc.body = Body::Slides { size: Default::default(), slides };
    Compiler::new().with_layer(Decks).write(&doc, Kind::Slides).unwrap()
}

fn texts(items: &[Item]) -> Vec<String> {
    let mut out = Vec::new();
    for i in items {
        match i {
            Item::Text { text, .. } => out.push(text.clone()),
            Item::Group { items, .. } => out.extend(texts(items)),
            _ => {}
        }
    }
    out
}

#[test]
fn draws_slides() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Hello", "World"], &["Second"]])).unwrap();
    assert_eq!(v.slides().len(), 2);
    let (w, h) = v.size();
    assert!((w - 1280.0).abs() < 1.0 && (h - 720.0).abs() < 1.0);
    let p = v.paint(&mut host, 0);
    assert_eq!(texts(&p.items), vec!["Hello", "World"]);
    assert!(!v.new_styles().is_empty());
    let els = v.elements(&mut host, 0);
    assert_eq!(els.len(), 2);
    assert_eq!(els[0].x, 96.0);
    assert_eq!(els[0].kind, "text");
    assert_eq!(v.slide_infos().len(), 2);
}

const CHART_PART: &str = "ppt/charts/chart1.xml";
const CHART_BOOK: &str = "ppt/embeddings/data.xlsx";

fn chart_deck(groups: &str, external: bool) -> Vec<u8> {
    chart_deck_with_properties(groups, external, "")
}

fn chart_deck_with_properties(groups: &str, external: bool, properties: &str) -> Vec<u8> {
    use office_core::opc::Package;
    use office_core::xml::ns;

    let part = "ppt/slides/slide1.xml";
    let mut pkg = Package::read(&deck(&[&["Editable title"]])).unwrap();
    let rid = if external {
        pkg.relate_external(part, "chart", "https://example.com/chart.xml").unwrap()
    } else {
        let xlsx = office_core::write(&Document::new(Kind::Sheets), Kind::Sheets).unwrap();
        pkg.put(CHART_BOOK, xlsx, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
        let data = pkg.relate(CHART_PART, "package", CHART_BOOK).unwrap();
        let xml = format!(
            r#"<c:chartSpace xmlns:c="{c}" xmlns:a="{a}" xmlns:r="{r}">
              <c:clrMapOvr bg1="lt1"/><c:chart><c:autoTitleDeleted val="1"/><c:plotArea>{groups}</c:plotArea>{properties}</c:chart>
              <c:externalData r:id="{data}"/>
            </c:chartSpace>"#,
            c = ns::C,
            a = ns::A,
            r = ns::R,
        );
        pkg.put(CHART_PART, xml.into_bytes(), office_core::formats::xlsx::chart::CHART_TYPE);
        pkg.relate(part, "chart", CHART_PART).unwrap()
    };
    let frame = format!(
        r#"<p:graphicFrame xmlns:c="{c}" xmlns:r="{r}">
          <p:nvGraphicFramePr><p:cNvPr id="20" name="Imported chart"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
          <p:xfrm><a:off x="952500" y="1905000"/><a:ext cx="3810000" cy="2857500"/></p:xfrm>
          <a:graphic><a:graphicData uri="{c}"><c:chart r:id="{rid}"/></a:graphicData></a:graphic>
        </p:graphicFrame>"#,
        c = ns::C,
        r = ns::R,
    );
    let slide = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    let slide = slide
        .replace("</p:spTree>", &format!("{frame}</p:spTree>"))
        .replace("</p:sld>", r#"<p:clrMapOvr><a:overrideClrMapping bg1="dk1"/></p:clrMapOvr></p:sld>"#);
    pkg.replace(part, slide.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

const CHART_SERIES: &str = r#"<c:ser>
    <c:idx val="0"/><c:order val="0"/>
    <c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr>
    <c:dPt><c:idx val="2"/><c:spPr><a:solidFill><a:schemeClr val="bg1"><a:lumMod val="85000"/></a:schemeClr></a:solidFill></c:spPr></c:dPt>
    <c:cat><c:strRef><c:f>Data!$A$2:$A$4</c:f><c:strCache><c:ptCount val="3"/>
      <c:pt idx="0"><c:v>April</c:v></c:pt><c:pt idx="1"><c:v>May</c:v></c:pt><c:pt idx="2"><c:v>June</c:v></c:pt>
    </c:strCache></c:strRef></c:cat>
    <c:val><c:numRef><c:f>Data!$B$2:$B$4</c:f><c:numCache><c:ptCount val="3"/>
      <c:pt idx="2"><c:v>5</c:v></c:pt><c:pt idx="0"><c:v>95</c:v></c:pt>
    </c:numCache></c:numRef></c:val>
  </c:ser>"#;

fn chart_items(paint: &SlidePaint) -> Vec<Item> {
    let frame = paint
        .items
        .iter()
        .find_map(|item| match item {
            Item::Group { id: Some(id), x, y, w, h, items, .. } if id == "20" => {
                assert_eq!((*x, *y, *w, *h), (100.0, 200.0, 400.0, 300.0));
                Some(items)
            }
            _ => None,
        })
        .unwrap();
    fn flattened(items: &[Item], out: &mut Vec<Item>) {
        for item in items {
            match item {
                Item::Group { clip: true, items, .. } => flattened(items, out),
                _ => out.push(item.clone()),
            }
        }
    }
    let mut out = Vec::new();
    flattened(frame, &mut out);
    out
}

#[test]
fn imported_doughnut_paints_cached_slices_and_preserves_chart_parts() {
    use office_core::opc::Package;

    let groups = format!(r#"<c:doughnutChart><c:varyColors val="1"/>{CHART_SERIES}<c:holeSize val="60"/></c:doughnutChart>"#);
    let bytes = chart_deck(&groups, false);
    let original = Package::read(&bytes).unwrap();
    let mut view = SlidesView::open(&bytes).unwrap();
    let mut host = FixedMeasurer::default();
    let p = view.paint(&mut host, 0);
    let items = chart_items(&p);
    assert_eq!(items.len(), 2, "missing values aren't plotted");
    for (item, color) in items.iter().zip(["#4472c4", "#d9d9d9"]) {
        let Item::Path { d, fill: Some(fill), dash: "solid", .. } = item else { panic!("{item:?}") };
        assert_eq!(fill.to_ascii_lowercase(), color);
        assert_eq!(d.matches('A').count(), 2, "both arcs of the doughnut slice: {d}");
    }
    view.set_link(2, Some("https://example.com/"));
    let saved = view.save().unwrap();
    let after = Package::read(&saved).unwrap();
    for part in [CHART_PART, "ppt/charts/_rels/chart1.xml.rels", CHART_BOOK] {
        assert_eq!(after.part(part).unwrap(), original.part(part).unwrap());
    }
    let mut reopened = SlidesView::open(&saved).unwrap();
    assert_eq!(chart_items(&reopened.paint(&mut host, 0)), items);
}

#[test]
fn duplicated_chart_slides_keep_their_relationships() {
    let groups = format!("<c:doughnutChart>{CHART_SERIES}</c:doughnutChart>");
    for with_notes in [false, true] {
        let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
        if with_notes {
            crate::set_notes(&mut view.doc, 0, vec![Paragraph::text("Chart notes")]);
        }
        let mut host = FixedMeasurer::default();
        let original = view.paint(&mut host, 0);
        view.duplicate_slides(&[0]);
        assert_eq!(chart_items(&view.paint(&mut host, 1)), chart_items(&original));
        let mut reopened = SlidesView::open(&view.save().unwrap()).unwrap();
        assert_eq!(chart_items(&reopened.paint(&mut host, 1)), chart_items(&original));
        view.delete_slides(&[0]);
        let mut reopened = SlidesView::open(&view.save().unwrap()).unwrap();
        assert_eq!(chart_items(&reopened.paint(&mut host, 0)), chart_items(&original));
        assert_eq!(reopened.slide_infos()[0].notes, if with_notes { "Chart notes" } else { "" });
    }
}

#[test]
fn pasted_chart_remaps_slide_relationship_and_frame_ids() {
    use office_core::formats::pptx::{chart_element, chart_target};
    use office_core::opc::{rels::kind, Package};
    use office_core::xml::ns;

    let groups = format!("<c:doughnutChart>{CHART_SERIES}</c:doughnutChart>");
    let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
    view.add_slide(0, None);
    let mut input = Package::read(&view.save().unwrap()).unwrap();
    let source = "ppt/slides/slide1.xml";
    let target = "ppt/slides/slide2.xml";
    let source_id = input.rels(source).unwrap().first(kind::CHART).unwrap().id.clone();
    let collision = input.relate_external(target, kind::HYPERLINK, "https://example.com/").unwrap();
    assert_eq!(source_id, collision, "the original rId means something else on the destination");
    let mut view = SlidesView::open(&input.to_bytes().unwrap()).unwrap();
    let mut existing = view.slides()[0].frames[0].clone();
    existing.id = 20;
    view.slides_mut()[1].frames.push(existing);
    let legacy = serde_json::to_string(&[view.slides()[0].frames.last().unwrap()]).unwrap();
    view.select_frames(vec![20]);
    let clipboard = view.copy_frames();
    let mut independent = SlidesView::open(&input.to_bytes().unwrap()).unwrap();
    independent.select_frames(vec![20]);
    assert_ne!(independent.copy_frames(), "[]");
    assert!(!independent.paste_frames(&clipboard));
    assert!(!independent.is_dirty());

    view.set_active(1);
    assert!(!view.paste_frames(&legacy), "a bare chart rId is not a portable clipboard reference");
    assert!(view.paste_frames(&clipboard));
    let id = view.selection().frames[0];
    assert_ne!(id, 20);
    let mut host = FixedMeasurer::default();
    let painted =
        |p: SlidePaint| p.items.into_iter().find(|item| matches!(item, Item::Group { id: Some(i), .. } if i == &id.to_string())).unwrap();
    let before = painted(view.paint(&mut host, 1));
    assert!(matches!(&before, Item::Group { items, .. } if matches!(
        items.as_slice(),
        [Item::Group { clip: true, items, .. }] if items.len() == 2
            && items.iter().all(|item| matches!(item, Item::Path { fill: Some(_), .. }))
    )));
    assert!(view.undo());
    assert!(view.redo());
    assert_eq!(painted(view.paint(&mut host, 1)), before);

    // Recopy a pasted chart, which no longer uses the original slide's rId.
    view.select_frames(vec![id]);
    let clipboard = view.copy_frames();
    view.add_slide(1, None);
    assert!(view.paste_frames(&clipboard));

    let saved = view.save().unwrap();
    let output = Package::read(&saved).unwrap();
    let slide_xml = output.xml(target).unwrap();
    let frame = slide_xml.root.descendant(ns::P, "graphicFrame").unwrap();
    assert_eq!(chart_target(&output, target, frame).as_deref(), Some(CHART_PART));
    assert_ne!(chart_element(frame).unwrap().attr_ns(ns::R, "id"), Some(source_id.as_str()));
    assert_eq!(output.rels(target).unwrap().get(&collision).unwrap().target, "https://example.com/");
    for part in [CHART_PART, "ppt/charts/_rels/chart1.xml.rels", CHART_BOOK] {
        assert_eq!(output.part(part).unwrap(), input.part(part).unwrap(), "{part}");
    }
    let mut reopened = SlidesView::open(&saved).unwrap();
    assert_eq!(painted(reopened.paint(&mut host, 1)), before);
    let part = reopened.slides()[2].part.as_deref().unwrap();
    let slide_xml = output.xml(part).unwrap();
    assert_eq!(chart_target(&output, part, slide_xml.root.descendant(ns::P, "graphicFrame").unwrap()).as_deref(), Some(CHART_PART));
}

#[test]
fn chart_move_and_resize_survive_reopening() {
    use office_core::opc::Package;

    let groups = format!("<c:doughnutChart>{CHART_SERIES}</c:doughnutChart>");
    let bytes = chart_deck(&groups, false);
    let mut view = SlidesView::open(&bytes).unwrap();
    let mut host = FixedMeasurer::default();
    let original = Package::read(&bytes).unwrap();
    let part = "ppt/slides/slide1.xml";
    let untouched = Package::read(&view.save().unwrap()).unwrap();
    assert_eq!(untouched.part(part).unwrap(), original.part(part).unwrap());

    view.set_box(&mut host, 20, Boxed { x: 100.0, y: 200.0, w: 320.0, h: 185.0, ..Default::default() });
    view.move_frames(&mut host, &[20], 58.0, -73.0);
    let mut reopened = SlidesView::open(&view.save().unwrap()).unwrap();
    let paint = reopened.paint(&mut host, 0);
    let chart = paint.items.iter().find(|item| matches!(item, Item::Group { id: Some(id), .. } if id == "20")).unwrap();
    let Item::Group { x, y, w, h, items, .. } = chart else { unreachable!() };
    assert_eq!((*x, *y, *w, *h), (158.0, 127.0, 320.0, 185.0));
    assert!(matches!(items.as_slice(), [Item::Group { clip: true, .. }]));
    let output = reopened.doc.package.as_ref().unwrap();
    for part in [CHART_PART, "ppt/charts/_rels/chart1.xml.rels", CHART_BOOK] {
        assert_eq!(output.part(part).unwrap(), original.part(part).unwrap(), "{part}");
    }
}

#[test]
fn duplicating_a_slide_does_not_reuse_its_link_to_a_deleted_slide() {
    use office_core::opc::Package;
    use office_core::xml::{ns, Element};

    let source = "ppt/slides/slide1.xml";
    let deleted = "ppt/slides/slide2.xml";
    let kept = "ppt/slides/slide3.xml";
    let mut pkg = Package::read(&deck(&[&["Source"], &["Deleted"], &["Kept"]])).unwrap();
    let removed_id = pkg.relate(source, "slide", deleted).unwrap();
    let jump = kept.to_ascii_uppercase();
    let kept_id = pkg.relate(source, "slide", &jump).unwrap();
    let missing_id = pkg.relate(source, "slide", "PPT/SLIDES/SLIDE4.XML").unwrap();
    let mut xml = pkg.xml(source).unwrap();
    let nv = xml
        .root
        .child_mut(ns::P, "cSld")
        .unwrap()
        .child_mut(ns::P, "spTree")
        .unwrap()
        .child_mut(ns::P, "sp")
        .unwrap()
        .child_mut(ns::P, "nvSpPr")
        .unwrap()
        .child_mut(ns::P, "cNvPr")
        .unwrap();
    for (name, rid) in [("hlinkClick", &removed_id), ("hlinkMouseOver", &kept_id)] {
        nv.push(Element::new(ns::A, name).with_attr(ns::R, "id", rid).with_attr("", "action", "ppaction://hlinksldjump"));
    }
    pkg.replace(source, xml.to_bytes()).unwrap();
    let mut view = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    view.duplicate_slides(&[0]);
    view.delete_slides(&[2]);
    view.add_slide(2, None);
    crate::set_notes(&mut view.doc, 3, vec![Paragraph::text("New slide notes")]);
    let bytes = view.save().unwrap();
    let saved = Package::read(&bytes).unwrap();
    let reopened = SlidesView::open(&bytes).unwrap();
    let duplicate = reopened.slides()[1].part.as_deref().unwrap();
    let links = saved.rels(duplicate).unwrap();
    assert!(links.get(&removed_id).is_none());
    assert_eq!(reopened.slides()[3].part.as_deref(), Some("ppt/slides/slide4.xml"));
    assert!(links.get(&missing_id).is_none());
    let target = saved.target(duplicate, links.get(&kept_id).unwrap()).unwrap();
    assert_eq!(target, jump);
    assert_eq!(saved.part(&target).unwrap(), saved.part(kept).unwrap());
    let xml = saved.xml(duplicate).unwrap();
    assert!(xml.root.descendant(ns::A, "hlinkClick").is_none());
    assert_eq!(xml.root.descendant(ns::A, "hlinkMouseOver").unwrap().attr_ns(ns::R, "id"), Some(kept_id.as_str()));
}

#[test]
fn duplicated_slides_do_not_share_the_original_comments_part() {
    use office_core::opc::Package;

    let source = "ppt/slides/slide1.xml";
    let comments = "ppt/comments/comment1.xml";
    let mut pkg = Package::read(&deck(&[&["Source"]])).unwrap();
    pkg.put(
        comments,
        br#"<p:cmLst xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#.to_vec(),
        "application/vnd.openxmlformats-officedocument.presentationml.comments+xml",
    );
    pkg.relate(source, "comments", comments).unwrap();
    let mut view = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    view.duplicate_slides(&[0]);
    let bytes = view.save().unwrap();
    let saved = Package::read(&bytes).unwrap();
    let reopened = SlidesView::open(&bytes).unwrap();
    let duplicate = reopened.slides()[1].part.as_deref().unwrap();
    assert_eq!(saved.related(source, "comments").unwrap()[0].1, comments);
    assert_eq!(saved.part(comments).unwrap(), pkg.part(comments).unwrap());
    assert!(saved.related(duplicate, "comments").unwrap().is_empty());
}

#[test]
fn imported_columns_show_cached_values_and_categories() {
    let groups = format!(r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{CHART_SERIES}</c:barChart>"#);
    let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
    let mut host = FixedMeasurer::default();
    let p = view.paint(&mut host, 0);
    let items = chart_items(&p);
    let bars: Vec<_> = items
        .iter()
        .filter_map(|i| match i {
            Item::Rect { h, .. } => Some(*h),
            _ => None,
        })
        .collect();
    assert_eq!(bars.len(), 2);
    assert!((bars[0] / bars[1] - 19.0).abs() < 0.05);
    let labels = texts(&items);
    assert!(labels.contains(&"April".to_string()));
    assert!(labels.contains(&"June".to_string()));
}

/// A chart pasted with its source's look carries that theme in a part of its own.
#[test]
fn chart_theme_override_colors_the_series() {
    use office_core::opc::Package;
    use office_core::xml::ns;
    let series = CHART_SERIES.replacen(r#"<a:srgbClr val="4472C4"/>"#, r#"<a:schemeClr val="accent1"/>"#, 1);
    let groups = format!(r#"<c:barChart><c:barDir val="col"/>{series}</c:barChart>"#);
    let mut pkg = Package::read(&chart_deck(&groups, false)).unwrap();
    let part = "ppt/theme/themeOverride1.xml";
    let xml = format!(
        r#"<a:themeOverride xmlns:a="{}"><a:clrScheme name="Other"><a:accent1><a:srgbClr val="123456"/></a:accent1></a:clrScheme></a:themeOverride>"#,
        ns::A
    );
    pkg.put(part, xml.into_bytes(), "application/vnd.openxmlformats-officedocument.themeOverride+xml");
    pkg.relate(CHART_PART, "themeOverride", part).unwrap();
    let mut view = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    let items = chart_items(&view.paint(&mut FixedMeasurer::default(), 0));
    assert!(items.iter().any(|i| matches!(i, Item::Rect { fill: Some(f), .. } if f == "#123456")), "{items:?}");
    let info = serde_json::to_string(&view.chart_info(0, 20)).unwrap();
    assert!(info.contains("#123456"), "the inspector shows the same color: {info}");
}

/// Each part of a chart has its own text color, size and weight, over the whole chart's.
#[test]
fn chart_parts_keep_their_own_text_look() {
    let text = |size: u32, color: &str| {
        format!(
            r#"<c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="{size}"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:defRPr></a:pPr></a:p></c:txPr>"#
        )
    };
    let series = CHART_SERIES.replace("<c:cat>", &format!(r#"<c:dLbls>{}<c:showVal val="1"/></c:dLbls><c:cat>"#, text(900, "000003")));
    let groups = format!(
        r#"<c:barChart><c:barDir val="col"/>{series}<c:axId val="1"/><c:axId val="2"/></c:barChart>
           <c:catAx><c:axId val="1"/>{}</c:catAx><c:valAx><c:axId val="2"/>{}</c:valAx>"#,
        text(600, "000001"),
        text(750, "000002"),
    );
    let run =
        |color: &str, t: &str| format!(r#"<a:r><a:rPr><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:rPr><a:t>{t}</a:t></a:r>"#);
    let props = format!(
        r#"<c:title><c:tx><c:rich><a:p>{}{}</a:p><a:p>{}</a:p></c:rich></c:tx></c:title>"#,
        run("000005", "Rain "),
        run("000006", "fell"),
        run("000007", "twice"),
    );
    let mut view = SlidesView::open(&chart_deck_with_properties(&groups, false, &props)).unwrap();
    let items = chart_items(&view.paint(&mut FixedMeasurer::default(), 0));
    let styles = view.new_styles();
    let look = |t: &str| {
        let (y, s) = items.iter().find_map(|i| match i {
            Item::Text { text, s, y, .. } if text.trim() == t => Some((*y, *s)),
            _ => None,
        })?;
        let style = &styles[s as usize];
        Some((style.color.clone(), style.font.clone(), y))
    };
    for (t, color, px) in [("April", "#000001", "8px"), ("20", "#000002", "10px"), ("95", "#000003", "12px"), ("Rain", "#000005", "24px")] {
        let (c, font, _) = look(t).unwrap_or_else(|| panic!("no {t}: {:?}", texts(&items)));
        assert!(c.eq_ignore_ascii_case(color) && font.contains(px), "{t}: {c} {font}");
    }
    let (rain, fell, twice) = (look("Rain").unwrap(), look("fell").unwrap(), look("twice").unwrap());
    assert_eq!(fell.0, "#000006");
    assert!(rain.1.contains("bold") || rain.1.contains("700"), "{}", rain.1);
    assert!(rain.2 == fell.2 && twice.2 > rain.2, "a title keeps its lines");
}

/// Data labels are in their number format, beside or inside the bar as the file says, and one point's
/// label can be deleted or say something of its own.
#[test]
fn chart_data_labels_keep_format_and_place() {
    let draw = |place: &str, dir: &str| {
        let labels = format!(
            r#"<c:dLbls><c:dLbl><c:idx val="1"/><c:delete val="1"/></c:dLbl>
               <c:dLbl><c:idx val="2"/><c:tx><c:rich><a:p><a:r><a:t>Only </a:t></a:r><a:fld type="VALUE"><a:t>[VALUE]</a:t></a:fld></a:p></c:rich></c:tx><c:showVal val="1"/></c:dLbl>
               <c:numFmt formatCode="0.0%" sourceLinked="0"/>{place}<c:showVal val="1"/></c:dLbls>"#
        );
        let points =
            [0.716, 0.5, 0.25].iter().enumerate().map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)).collect::<String>();
        let series = format!(r#"<c:ser>{labels}<c:val><c:numLit><c:ptCount val="3"/>{points}</c:numLit></c:val></c:ser>"#);
        let groups = format!(r#"<c:barChart><c:barDir val="{dir}"/><c:grouping val="clustered"/>{series}</c:barChart>"#);
        let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
        let items = chart_items(&view.paint(&mut FixedMeasurer::default(), 0));
        assert!(texts(&items).join("").contains("Only 25.0%"), "{:?}", texts(&items));
        assert!(!texts(&items).contains(&"50.0%".to_string()));
        let label = items
            .iter()
            .find_map(|i| match i {
                Item::Text { text, x, y, w, .. } if text == "71.6%" => Some((*x, *y, *w)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no 71.6% in {:?}", texts(&items)));
        (label, items)
    };
    let long = |items: &[Item]| {
        let widths = items.iter().filter_map(|i| if let Item::Rect { w, .. } = i { Some(*w) } else { None });
        widths.fold(0., f64::max)
    };
    let ((outside, _, w), items) = draw(r#"<c:dLblPos val="outEnd"/>"#, "bar");
    let ((inside, ..), _) = draw(r#"<c:dLblPos val="inEnd"/>"#, "bar");
    let ((middle, ..), _) = draw(r#"<c:dLblPos val="ctr"/>"#, "bar");
    assert!((outside - inside - w - 8.).abs() < 0.1, "{outside} {inside} {w}");
    assert!((outside - middle - long(&items) / 2. - w / 2. - 4.).abs() < 0.1, "{outside} {middle}");
    let ((_, above, _), _) = draw("", "col");
    let ((_, below, _), _) = draw(r#"<c:dLblPos val="inEnd"/>"#, "col");
    assert!(above < below, "a column's label is over it by default");
}

/// The plot and title go where the file puts them, and automatic axes end where PowerPoint's do.
#[test]
fn chart_plot_title_and_axis_ends_match_powerpoint() {
    let layout = |x: f64, y: f64, size: &str| {
        format!(
            r#"<c:layout><c:manualLayout><c:layoutTarget val="inner"/><c:xMode val="edge"/><c:yMode val="edge"/><c:x val="{x}"/><c:y val="{y}"/>{size}</c:manualLayout></c:layout>"#
        )
    };
    let draw = |values: &[f64], x: f64| {
        let points: String = values.iter().enumerate().map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)).collect();
        let groups = format!(
            r#"{}<c:barChart><c:barDir val="bar"/><c:grouping val="clustered"/><c:ser><c:val><c:numLit><c:ptCount val="{}"/>{points}</c:numLit></c:val></c:ser></c:barChart>"#,
            layout(x, 0.25, r#"<c:w val="0.6"/><c:h val="0.5"/>"#),
            values.len()
        );
        let title =
            format!(r#"<c:title><c:tx><c:rich><a:p><a:r><a:t>Moved</a:t></a:r></a:p></c:rich></c:tx>{}</c:title>"#, layout(0.1, 0.6, ""));
        let mut view = SlidesView::open(&chart_deck_with_properties(&groups, false, &title)).unwrap();
        chart_items(&view.paint(&mut FixedMeasurer::default(), 0))
    };
    let find = |items: &[Item], t: &str| {
        let at = |i: &Item| if let Item::Text { text, x, w, y, .. } = i { (text == t).then_some((*x, x + w / 2., *y)) } else { None };
        items.iter().find_map(at).unwrap_or_else(|| panic!("no {t}: {:?}", texts(items)))
    };
    // The chart is 400 by 300, and values up to 0.683 take the axis to 0.8.
    let items = draw(&[0.683, 0.014], 0.3);
    assert!((find(&items, "0").1 - 120.).abs() < 0.1 && (find(&items, "0.8").1 - 360.).abs() < 0.1, "{:?}", texts(&items));
    let title = find(&items, "Moved");
    assert!((title.0 - 40.).abs() < 0.1 && title.2 > 180., "{title:?}");
    // A plot that would run off the chart is moved back whole.
    let items = draw(&[0.683, 0.014], 0.9);
    let (zero, last) = (find(&items, "0").1, find(&items, "0.8"));
    assert!((last.1 - zero - 240.).abs() < 0.1 && last.1 < 400., "{zero} {last:?}");
    let close = texts(&draw(&[95., 93.], 0.5));
    assert!(!close.contains(&"0".to_string()) && close.contains(&"92".to_string()), "{close:?}");
}

/// A legend shows every entry, wrapped if it's long, in the order the plot stacks them, and an
/// automatic color goes by the series' index rather than its place.
#[test]
fn chart_legend_keeps_every_entry() {
    let names = ["Colleagues whose work changed because somebody was away", "Understanding of family leave", "Neither of them"];
    let sers: String = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            format!(
                r#"<c:ser><c:idx val="{}"/><c:order val="{i}"/><c:tx><c:v>{name}</c:v></c:tx><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>4</c:v></c:pt></c:numLit></c:val></c:ser>"#,
                2 - i
            )
        })
        .collect();
    let legend = r#"<c:legend><c:legendPos val="r"/></c:legend>"#;
    let draw = |grouping: &str| {
        let groups = format!(r#"<c:barChart><c:barDir val="col"/><c:grouping val="{grouping}"/>{sers}</c:barChart>"#);
        let mut view = SlidesView::open(&chart_deck_with_properties(&groups, false, legend)).unwrap();
        let items = chart_items(&view.paint(&mut FixedMeasurer::default(), 0));
        let legend = items.iter().find_map(|i| match i {
            Item::Group { items, .. } => Some(items.clone()),
            _ => None,
        });
        legend.expect("a legend")
    };
    let clustered = draw("clustered");
    let words = texts(&clustered).join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(words, names.join(" "));
    let stacked = texts(&draw("stacked")).join(" ");
    assert!(stacked.find("Neither") < stacked.find("Colleagues"), "{stacked}");
    let fills: Vec<_> = clustered
        .iter()
        .filter_map(|i| match i {
            Item::Rect { fill: Some(f), .. } => Some(f.as_str()),
            _ => None,
        })
        .collect();
    let mut theme = office_core::drawing::Theme::office();
    theme.colors.retain(|(n, _)| n.starts_with("accent"));
    let accent = |n: usize| theme.scheme_color(&format!("accent{n}")).map(|c| format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)).unwrap();
    assert!(fills.iter().zip([3, 2, 1]).all(|(f, n)| f.eq_ignore_ascii_case(&accent(n))), "{fills:?}");
}

/// Long category names wrap or tilt. None is left out while the axis has room for it.
#[test]
fn long_category_names_are_kept() {
    let deck = |dir: &str| {
        let series = CHART_SERIES
            .replace("April", "Colleagues whose work changed because somebody was away")
            .replace("May", "Understanding of family leave across the whole company")
            .replace("June", &"unbreakable".repeat(40));
        chart_deck(&format!(r#"<c:barChart><c:barDir val="{dir}"/>{series}</c:barChart>"#), false)
    };
    for (dir, wraps) in [("bar", true), ("col", false)] {
        let mut view = SlidesView::open(&deck(dir)).unwrap();
        let paint = view.paint(&mut FixedMeasurer::default(), 0);
        let mut all = texts(&chart_items(&paint));
        all.retain(|t| t.chars().any(char::is_alphabetic));
        let text = all.join(" ");
        assert!(text.contains("Colleagues") && text.contains("Understanding") && text.contains("unbreakable"), "{dir}: {all:?}");
        assert!(text.contains('…'), "{dir}: the longest is shortened: {all:?}");
        assert_eq!(all.len() > 3, wraps, "{dir}: {all:?}");
    }
}

#[test]
fn imported_scatter_without_x_values_uses_point_numbers() {
    let groups = r#"<c:scatterChart><c:scatterStyle val="marker"/><c:ser><c:yVal><c:numLit><c:ptCount val="3"/>
       <c:pt idx="0"><c:v>4</c:v></c:pt><c:pt idx="2"><c:v>4</c:v></c:pt>
       </c:numLit></c:yVal></c:ser></c:scatterChart>"#;
    let mut view = SlidesView::open(&chart_deck(groups, false)).unwrap();
    let p = view.paint(&mut FixedMeasurer::default(), 0);
    let items = chart_items(&p);
    let xs: Vec<_> = items
        .iter()
        .filter_map(|i| match i {
            Item::Path { x, fill: Some(_), .. } => Some(*x),
            _ => None,
        })
        .collect();
    assert_eq!(xs.len(), 2);
    // From 0 to 3.5 across the plot, with every step labeled.
    assert!(xs[1] - xs[0] > 180.0, "{xs:?}");
    let labels = texts(&items);
    assert!(["0", "0.5", "1", "3", "3.5"].iter().all(|t| labels.iter().any(|l| l == t)), "{labels:?}");
}

#[test]
fn imported_scatter_plots_blank_y_as_zero_when_requested() {
    let group = r#"<c:scatterChart><c:ser>
        <c:xVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>100</c:v></c:pt></c:numLit></c:xVal>
        <c:yVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>4</c:v></c:pt></c:numLit></c:yVal>
        </c:ser></c:scatterChart>"#;
    for (mode, count) in [("gap", 1), ("zero", 2)] {
        let props = format!(r#"<c:dispBlanksAs val="{mode}"/>"#);
        let mut view = SlidesView::open(&chart_deck_with_properties(group, false, &props)).unwrap();
        let p = view.paint(&mut FixedMeasurer::default(), 0);
        let items = chart_items(&p);
        let markers: Vec<_> = items
            .iter()
            .filter_map(|i| match i {
                Item::Path { x, y, fill: Some(_), .. } => Some((*x, *y)),
                _ => None,
            })
            .collect();
        assert_eq!(markers.len(), count);
        assert_eq!(texts(&items).iter().any(|t| t == "100"), mode == "zero");
        if mode == "zero" {
            assert!(markers[1].0 > markers[0].0 && markers[1].1 > markers[0].1);
        }
    }
}

#[test]
fn imported_line_uses_the_saved_blank_cell_mode() {
    let group = format!("<c:lineChart>{CHART_SERIES}</c:lineChart>");
    for (mode, segments) in [("gap", 0), ("span", 1), ("zero", 2)] {
        let props = format!(r#"<c:dispBlanksAs val="{mode}"/>"#);
        let mut view = SlidesView::open(&chart_deck_with_properties(&group, false, &props)).unwrap();
        let p = view.paint(&mut FixedMeasurer::default(), 0);
        let lines: String = chart_items(&p)
            .iter()
            .filter_map(|i| match i {
                Item::Path { d, stroke: Some(_), .. } => Some(d.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(lines.matches('L').count(), segments, "{mode}: {lines}");
    }
}

#[test]
fn imported_axis_bounds_scale_the_preview() {
    let series = r#"<c:ser><c:val><c:numRef><c:numCache><c:ptCount val="2"/>
      <c:pt idx="0"><c:v>95</c:v></c:pt><c:pt idx="1"><c:v>93</c:v></c:pt>
    </c:numCache></c:numRef></c:val></c:ser>"#;
    let groups =
        format!(r#"<c:lineChart>{series}</c:lineChart><c:valAx><c:scaling><c:max val="100"/><c:min val="90"/></c:scaling></c:valAx>"#);
    let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
    let p = view.paint(&mut FixedMeasurer::default(), 0);
    let items = chart_items(&p);
    let labels = texts(&items);
    assert!(labels.contains(&"90".to_string()));
    assert!(labels.contains(&"100".to_string()));
    let line = items
        .iter()
        .find_map(|i| match i {
            Item::Path { d, stroke: Some(_), .. } => Some(d.as_str()),
            _ => None,
        })
        .expect("chart line");
    assert!(line.matches('L').count() >= 1, "{line}");
    assert!(
        items.iter().any(|item| matches!(
            item,
            Item::Line { x1, x2, y1, y2, .. } if (y1 - y2).abs() < 0.01 && (x2 - x1).abs() > 100.0 && *y1 < 300.0
        )),
        "horizontal axis stays inside the chart: {:?}",
        items
    );
}

#[test]
fn imported_axis_orientation_reverses_the_preview() {
    let series = r#"<c:ser><c:val><c:numRef><c:numCache><c:ptCount val="2"/>
      <c:pt idx="0"><c:v>95</c:v></c:pt><c:pt idx="1"><c:v>93</c:v></c:pt>
    </c:numCache></c:numRef></c:val></c:ser>"#;
    let y_positions = |orientation: &str| {
        let groups = format!(
            r#"<c:lineChart>{series}</c:lineChart><c:valAx><c:scaling><c:orientation val="{orientation}"/><c:max val="100"/><c:min val="90"/></c:scaling></c:valAx>"#
        );
        let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
        let p = view.paint(&mut FixedMeasurer::default(), 0);
        let line = chart_items(&p)
            .iter()
            .find_map(|i| match i {
                Item::Path { d, stroke: Some(_), .. } => Some(d.clone()),
                _ => None,
            })
            .expect("chart line");
        let nums: Vec<f64> = line.split(['M', 'L', ' ']).filter_map(|s| s.parse().ok()).collect();
        (nums[1], nums[3])
    };
    let (normal_first, normal_second) = y_positions("minMax");
    let (reversed_first, reversed_second) = y_positions("maxMin");
    assert!(normal_first < normal_second);
    assert!(reversed_first > reversed_second);
}

#[test]
fn reversed_scatter_x_axis_reverses_its_endpoint_labels() {
    let groups = r#"<c:scatterChart><c:ser>
      <c:xVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>100</c:v></c:pt></c:numLit></c:xVal>
      <c:yVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>4</c:v></c:pt><c:pt idx="1"><c:v>5</c:v></c:pt></c:numLit></c:yVal>
      </c:ser><c:axId val="10"/><c:axId val="20"/></c:scatterChart>
      <c:valAx><c:axId val="10"/><c:scaling><c:orientation val="maxMin"/></c:scaling></c:valAx>
      <c:valAx><c:axId val="20"/><c:scaling><c:orientation val="minMax"/></c:scaling></c:valAx>"#;
    let mut view = SlidesView::open(&chart_deck(groups, false)).unwrap();
    let p = view.paint(&mut FixedMeasurer::default(), 0);
    let items = chart_items(&p);
    let x = |t: &str| {
        let at = |i: &Item| if let Item::Text { text, x, .. } = i { (text == t).then_some(*x) } else { None };
        items.iter().find_map(at).unwrap_or_else(|| panic!("no {t}: {:?}", texts(&items)))
    };
    assert!(x("100") < x("20"));
}

#[test]
fn fixed_axis_bounds_clip_out_of_range_columns_to_the_plot() {
    let series = r#"<c:ser><c:val><c:numRef><c:numCache><c:ptCount val="2"/>
      <c:pt idx="0"><c:v>95</c:v></c:pt><c:pt idx="1"><c:v>93</c:v></c:pt>
    </c:numCache></c:numRef></c:val></c:ser>"#;
    let groups = format!(
        r#"<c:barChart><c:barDir val="col"/>{series}</c:barChart><c:valAx><c:scaling><c:max val="100"/><c:min val="90"/></c:scaling></c:valAx>"#
    );
    let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
    let p = view.paint(&mut FixedMeasurer::default(), 0);
    let frame = p
        .items
        .iter()
        .find_map(|item| match item {
            Item::Group { id: Some(id), items, .. } if id == "20" => Some(items),
            _ => None,
        })
        .unwrap();
    let chart = match frame.as_slice() {
        [Item::Group { clip: true, items, .. }] => items,
        _ => frame,
    };
    let plot = chart
        .iter()
        .find_map(|item| match item {
            Item::Group { clip: true, w, h, items, .. } => Some((w, h, items)),
            _ => None,
        })
        .expect("clipped plot group");
    assert!(plot.0 < &400.0 && plot.1 < &300.0);
    assert!(
        plot.2.iter().any(|item| matches!(item, Item::Rect { h, .. } if h > plot.1)),
        "zero baseline continues past the clip: {:?}",
        plot.2
    );
}

#[test]
fn chart_edits_patch_caches_and_the_embedded_sheet_and_undo() {
    use office_core::{
        formats::{pptx, xlsx},
        model::{CellRef, ChartEdit, ChartField::*, Sheet},
        opc::Package,
        xml::ns,
    };
    let name = r#"<c:tx><c:strRef><c:f>Data!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>North</c:v></c:pt></c:strCache></c:strRef></c:tx>"#;
    let first = CHART_SERIES.replacen("<c:spPr>", &format!("{name}<c:spPr>"), 1);
    let second = CHART_SERIES.replace("Data!$B", "Data!$C").replace(r#"<c:order val="0"/>"#, r#"<c:order val="1"/>"#);
    let groups = format!(r#"<c:barChart><c:grouping val="stacked"/>{first}{second}<c:gapWidth val="65"/></c:barChart>"#);
    let mut pkg = Package::read(&chart_deck(&groups, false)).unwrap();
    let mut book = Document::new(Kind::Sheets);
    let mut sheet = Sheet::new("Data");
    sheet.set(CellRef::new(0, 1), office_core::model::Value::Text("North".into()));
    book.body = Body::Workbook { sheets: vec![sheet] };
    pkg.replace(CHART_BOOK, xlsx::write(&book).unwrap().to_bytes().unwrap()).unwrap();
    let mut view = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    view.duplicate_slides(&[0]);
    view.set_active(1);
    let mut host = FixedMeasurer::default();
    let original = chart_items(&view.paint(&mut host, 0));
    let edit = |field, point, value: &str| ChartEdit { field, point, series: 0, value: value.into() };
    assert!(!view.edit_chart(20, edit(Value, 0, "NaN")));
    assert!(!view.edit_chart(20, edit(Color, 0, "invalid")));
    assert!(!view.edit_chart(20, edit(Value, 3, "1")));
    for e in [
        edit(Title, 0, "Revenue & costs"),
        edit(Name, 0, "West"),
        edit(Category, 1, "August"),
        edit(Value, 1, "42.5"),
        edit(Color, 0, "00847D"),
        edit(PointColor, 2, "CC2211"),
    ] {
        assert!(view.edit_chart(20, e));
    }
    let changed = chart_items(&view.paint(&mut host, 1));
    assert!(texts(&changed).contains(&"Revenue & costs".into()));
    assert!(changed.iter().any(|i| matches!(i,Item::Rect{fill:Some(c),..} if c=="#cc2211")));
    assert!(view.undo());
    assert_ne!(chart_items(&view.paint(&mut host, 1)), changed);
    assert!(view.redo());
    let bytes = view.save().unwrap();
    let mut reopened = SlidesView::open(&bytes).unwrap();
    assert_eq!(chart_items(&reopened.paint(&mut host, 1)), changed);
    assert_eq!(chart_items(&reopened.paint(&mut host, 0)), original);
    let saved = Package::read(&bytes).unwrap();
    assert_eq!(saved.part(CHART_BOOK).unwrap(), pkg.part(CHART_BOOK).unwrap());
    assert_eq!(saved.part(CHART_PART).unwrap(), pkg.part(CHART_PART).unwrap());
    let slide = reopened.slides()[1].relationship_part().unwrap();
    let part = pptx::chart_target(&saved, slide, saved.xml(slide).unwrap().root.descendant(ns::P, "graphicFrame").unwrap()).unwrap();
    let xml = saved.xml(&part).unwrap();
    assert_eq!(xml.root.descendant(ns::C, "gapWidth").unwrap().attr("val"), Some("65"));
    let chart = xlsx::chart::read_chart(&xml.root).unwrap();
    assert_eq!(chart.series[0].cache.name.as_deref(), Some("West"));
    assert_eq!(chart.series[0].cache.values[1], Some(42.5));
    assert_eq!(chart.series[1].cache.values[1], None);
    assert!(chart.series.iter().all(|s| s.cache.categories[1] == "August"));
    let embedded = &saved.related(&part, "package").unwrap()[0].1;
    let doc = xlsx::read(Package::read(saved.part(embedded).unwrap()).unwrap()).unwrap();
    let Body::Workbook { sheets } = doc.body else { unreachable!() };
    for (at, value) in [("B1", "West"), ("A3", "August"), ("B3", "42.5")] {
        assert_eq!(sheets[0].value(CellRef::parse(at).unwrap()).display(), value);
    }
}

#[test]
fn editing_leaf_categories_preserves_group_names() {
    use office_core::{
        formats::xlsx,
        model::{CellRef, ChartEdit, ChartField, Sheet, Value},
        opc::Package,
    };
    for (categories, values, group, leaf) in [("A2:B4", "C2:C4", "A3", "B3"), ("B1:D2", "B3:D3", "C1", "C2")] {
        let groups = format!(
            r#"<c:barChart><c:ser><c:cat><c:multiLvlStrRef><c:f>Data!{categories}</c:f>
        <c:multiLvlStrCache><c:ptCount val="3"/><c:lvl><c:pt idx="1"><c:v>May</c:v></c:pt></c:lvl>
        <c:lvl><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:lvl></c:multiLvlStrCache></c:multiLvlStrRef></c:cat>
        <c:val><c:numRef><c:f>Data!{values}</c:f></c:numRef></c:val></c:ser></c:barChart>"#
        );
        let mut pkg = Package::read(&chart_deck(&groups, false)).unwrap();
        let mut book = Document::new(Kind::Sheets);
        let mut sheet = Sheet::new("Data");
        sheet.set(CellRef::parse(group).unwrap(), Value::Text("Q2".into()));
        book.body = Body::Workbook { sheets: vec![sheet] };
        pkg.replace(CHART_BOOK, xlsx::write(&book).unwrap().to_bytes().unwrap()).unwrap();
        let mut view = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
        assert!(view.edit_chart(20, ChartEdit { field: ChartField::Category, series: 0, point: 1, value: "June".into() }));
        let saved = Package::read(&view.save().unwrap()).unwrap();
        let book = xlsx::read(Package::read(saved.part(CHART_BOOK).unwrap()).unwrap()).unwrap();
        let Body::Workbook { sheets } = book.body else { unreachable!() };
        assert_eq!(sheets[0].value(CellRef::parse(group).unwrap()).display(), "Q2");
        assert_eq!(sheets[0].value(CellRef::parse(leaf).unwrap()).display(), "June");
    }
}

#[test]
fn recoloring_markers_keeps_the_series_line_hidden() {
    use office_core::{
        model::{ChartEdit, ChartField},
        opc::Package,
        xml::ns,
    };
    let series = CHART_SERIES.replacen(
        r#"<a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr>"#,
        r#"<a:ln><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:extLst/></c:marker>"#,
        1,
    );
    let mut view = SlidesView::open(&chart_deck(&format!("<c:lineChart>{series}</c:lineChart>"), false)).unwrap();
    assert!(view.edit_chart(20, ChartEdit { field: ChartField::Color, series: 0, point: 0, value: "00847D".into() }));
    assert!(view.edit_chart(20, ChartEdit { field: ChartField::PointColor, series: 0, point: 2, value: "A16035".into() }));
    let bytes = view.save().unwrap();
    let xml = Package::read(&bytes).unwrap().xml(CHART_PART).unwrap();
    let s = xml.root.descendant(ns::C, "ser").unwrap();
    assert!(s.child(ns::C, "spPr").unwrap().path(ns::A, &["ln", "noFill"]).is_some());
    assert_eq!(s.child(ns::C, "marker").unwrap().elements().map(|e| e.local.as_str()).collect::<Vec<_>>(), ["symbol", "spPr", "extLst"]);
    let point = s.child(ns::C, "dPt").unwrap();
    assert!(point.child(ns::C, "spPr").unwrap().child(ns::A, "ln").is_none());
    assert_eq!(point.child(ns::C, "marker").unwrap().descendant(ns::A, "srgbClr").unwrap().attr("val"), Some("A16035"));
    let mut reopened = SlidesView::open(&bytes).unwrap();
    let items = chart_items(&reopened.paint(&mut FixedMeasurer::default(), 0));
    assert!(items.iter().any(|i| matches!(i,Item::Path{fill:Some(c),..} if c=="#00847d")));
}

#[test]
fn log_axes_reversed_categories_and_combination_plots() {
    let series = CHART_SERIES.replace(">95<", ">100<").replace(">5<", ">10<");
    let groups = format!(
        r#"<c:barChart><c:grouping val="stacked"/>{series}{series}</c:barChart>
        <c:lineChart>{series}</c:lineChart>
        <c:catAx><c:scaling><c:orientation val="maxMin"/></c:scaling></c:catAx>
        <c:valAx><c:scaling><c:logBase val="10"/><c:min val="1"/><c:max val="1000"/></c:scaling></c:valAx>"#
    );
    let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
    let items = chart_items(&view.paint(&mut FixedMeasurer::default(), 0));
    let labels = texts(&items);
    for t in ["1", "10", "100", "1000"] {
        assert!(labels.iter().any(|s| s == t), "{labels:?}");
    }
    let bars: Vec<_> = items
        .iter()
        .filter_map(|i| match i {
            Item::Rect { x, y, .. } => Some((*x, *y)),
            _ => None,
        })
        .collect();
    assert_eq!(bars.len(), 4);
    assert!(bars[0].0 > bars[1].0);
    assert_eq!(bars[0].0, bars[2].0);
    assert!(bars[2].1 < bars[0].1);
    assert!(items.iter().any(|i| matches!(i, Item::Path { fill: Some(_), .. })));
}

#[test]
fn pie_labels_and_point_edits_use_the_cache_index() {
    use office_core::model::{ChartEdit, ChartField};
    let group = format!(r#"<c:pieChart>{CHART_SERIES}<c:dLbls><c:showPercent val="1"/></c:dLbls></c:pieChart>"#);
    let mut view = SlidesView::open(&chart_deck(&group, false)).unwrap();
    let mut host = FixedMeasurer::default();
    assert!(view.edit_chart(20, ChartEdit { field: ChartField::Value, series: 0, point: 0, value: "15".into() }));
    assert!(view.edit_chart(20, ChartEdit { field: ChartField::PointColor, series: 0, point: 0, value: "00847D".into() }));
    let mut reopened = SlidesView::open(&view.save().unwrap()).unwrap();
    let items = chart_items(&reopened.paint(&mut host, 0));
    assert!(texts(&items).contains(&"75%".into()));
    assert!(items.iter().any(|i| matches!(i,Item::Path{fill:Some(f),..} if f=="#00847d")));
}

#[test]
fn drawingml_chart_families_paint_data() {
    for tag in [
        "bar3DChart",
        "line3DChart",
        "pie3DChart",
        "area3DChart",
        "ofPieChart",
        "radarChart",
        "surfaceChart",
        "surface3DChart",
        "stockChart",
        "bubbleChart",
    ] {
        let series = if tag == "bubbleChart" {
            CHART_SERIES.replace("c:val", "c:yVal").replace("c:cat", "c:xVal").replace("April", "1").replace("June", "3")
        } else {
            CHART_SERIES.into()
        };
        let groups = format!("<c:{tag}>{}</c:{tag}>", series.repeat(if tag == "stockChart" { 4 } else { 1 }));
        let mut view = SlidesView::open(&chart_deck(&groups, false)).unwrap();
        let items = chart_items(&view.paint(&mut FixedMeasurer::default(), 0));
        assert!(items.iter().any(|i| matches!(i, Item::Rect { .. } | Item::Path { dash: "solid", .. })), "{tag}: {items:?}");
    }
}

#[test]
fn chart_ex_choices_draw_and_keep_the_original_layout_on_save() {
    use office_core::{
        model::{ChartEdit, ChartField},
        opc::Package,
        xml::ns,
    };
    let slide = "ppt/slides/slide1.xml";
    for layout in ["waterfall", "treemap", "sunburst", "boxWhisker", "funnel", "clusteredColumn", "regionMap"] {
        let mut pkg = Package::read(&chart_deck("", false)).unwrap();
        let dimension = match layout {
            "treemap" | "sunburst" => "size",
            "regionMap" => "colorVal",
            _ => "val",
        };
        let extra = match layout {
            "regionMap" => {
                r#"<cx:layoutPr><cx:geography><cx:geoCache><cx:clear><cx:geoDataEntityQueryResults>
                <cx:geoDataEntityQueryResult><cx:geoData entityName="North"><cx:geoPolygons>
                <cx:geoPolygon polygonId="1" numPoints="3" pcaRings="vx1vilihnM6hR7mEl2Q"/>
                </cx:geoPolygons></cx:geoData></cx:geoDataEntityQueryResult>
            </cx:geoDataEntityQueryResults></cx:clear></cx:geoCache></cx:geography></cx:layoutPr>"#
            }
            "clusteredColumn" => r#"<cx:layoutPr><cx:aggregation/></cx:layoutPr></cx:series><cx:series layoutId="paretoLine">"#,
            _ => "",
        };
        let xml = format!(
            r#"<cx:chartSpace xmlns:cx="{cx}" xmlns:a="{a}"><cx:chartData><cx:data id="7">
        <cx:strDim type="cat"><cx:lvl ptCount="2"><cx:pt idx="0">North</cx:pt><cx:pt idx="1">South</cx:pt></cx:lvl></cx:strDim>
        <cx:numDim type="{dimension}"><cx:lvl ptCount="2"><cx:pt idx="0">20</cx:pt><cx:pt idx="1">15</cx:pt></cx:lvl></cx:numDim>
        </cx:data></cx:chartData><cx:chart><cx:plotArea><cx:plotAreaRegion>
        <cx:series layoutId="{layout}"><cx:dataId val="7"/>{extra}</cx:series>
        </cx:plotAreaRegion></cx:plotArea></cx:chart></cx:chartSpace>"#,
            cx = ns::CX,
            a = ns::A
        );
        pkg.put(CHART_PART, xml.into_bytes(), "application/vnd.ms-office.chartex+xml");
        let mut rels = pkg.rels(slide).unwrap();
        let rel = rels.0.iter_mut().find(|r| r.is("chart")).unwrap();
        rel.rel_type = "http://schemas.microsoft.com/office/2014/relationships/chartEx".into();
        pkg.put_rels(slide, &rels);
        let xml = String::from_utf8(pkg.part(slide).unwrap().to_vec())
            .unwrap()
            .replace(
                "<p:graphicFrame ",
                &format!(r#"<mc:AlternateContent xmlns:mc="{}" xmlns:cx="{}"><mc:Choice Requires="cx"><p:graphicFrame "#, ns::MC, ns::CX),
            )
            .replace("<c:chart ", "<cx:chart ")
            .replace("</p:graphicFrame>", r#"</p:graphicFrame></mc:Choice><mc:Fallback><p:pic><p:nvPicPr><p:cNvPr id="412" name="Old"/></p:nvPicPr><p:blipFill><a:blip r:embed="rId99"/></p:blipFill><p:spPr/></p:pic></mc:Fallback></mc:AlternateContent>"#);
        pkg.replace(slide, xml.into_bytes()).unwrap();
        let mut view = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
        let mut host = FixedMeasurer::default();
        let items = chart_items(&view.paint(&mut host, 0));
        assert!(items.iter().any(|i| matches!(i, Item::Rect { .. } | Item::Path { dash: "solid", .. })), "{layout}: {items:?}");
        if matches!(layout, "regionMap" | "clusteredColumn") {
            assert!(items.iter().any(|i| matches!(i, Item::Path { dash: "solid", .. })), "{layout}: {items:?}");
        }
        for (field, value) in [(ChartField::Title, "By region"), (ChartField::Value, "60"), (ChartField::Color, "AA00BB")] {
            assert!(view.edit_chart(20, ChartEdit { field, series: 0, point: 0, value: value.into() }));
        }
        let bytes = view.save().unwrap();
        let saved = Package::read(&bytes).unwrap();
        let source = saved.xml(slide).unwrap();
        let picture = source.root.descendant(ns::P, "pic").unwrap();
        assert_eq!(picture.descendant(ns::P, "cNvPr").unwrap().attr("id"), Some("20"));
        assert_eq!(
            picture.descendant(ns::A, "off").unwrap().attr("x"),
            source.root.descendant(ns::P, "graphicFrame").unwrap().descendant(ns::A, "off").unwrap().attr("x")
        );
        let xml = saved.xml(CHART_PART).unwrap();
        assert_eq!(xml.root.descendant(ns::CX, "series").unwrap().attr("layoutId"), Some(layout));
        assert_eq!(xml.root.descendant(ns::CX, "numDim").unwrap().descendant(ns::CX, "pt").unwrap().text(), "60");
        let mut reopened = SlidesView::open(&bytes).unwrap();
        let items = chart_items(&reopened.paint(&mut host, 0));
        assert_eq!(items, chart_items(&view.paint(&mut host, 0)));
        assert!(texts(&items).contains(&"By region".into()));
        reopened.select_frames(vec![20]);
        let data = reopened.copy_frames();
        assert!(reopened.paste_frames(&data));
        assert_eq!(
            SlidesView::open(&reopened.save().unwrap()).unwrap().elements(&mut host, 0).iter().filter(|e| e.kind == "chart").count(),
            2
        );
    }
}

#[test]
fn chart_data_is_only_in_the_inspector_response() {
    let mut view = SlidesView::open(&chart_deck(&format!("<c:barChart>{CHART_SERIES}</c:barChart>"), false)).unwrap();
    let elements = view.elements(&mut FixedMeasurer::default(), 0);
    assert_eq!(elements[1].kind, "chart");
    let frame = serde_json::to_value(&elements[1]).unwrap();
    assert!(frame.get("chart").is_none());
    assert!(!frame.to_string().contains("April"));
    assert!(view.chart_info(1, 20).is_none());
    assert!(view.chart_info(0, 2).is_none());
    let info = serde_json::to_value(view.chart_info(0, 20).unwrap()).unwrap();
    assert_eq!(
        info,
        serde_json::json!({
            "title": "", "series": [{
                "name": "", "color": "#4472c4", "categories": ["April", "May", "June"],
                "numeric": false, "values": [95.0, null, 5.0], "sizes": [], "colors": ["#4472c4", "#4472c4", "#d9d9d9"]
            }]
        })
    );
}

#[test]
fn chart_repaints_only_when_its_inputs_change() {
    use office_core::model::{ChartEdit, ChartField::*};
    let mut view = SlidesView::open(&chart_deck(&format!("<c:barChart>{CHART_SERIES}</c:barChart>"), false)).unwrap();
    let mut host = FixedMeasurer::default();
    let mut previous = chart_items(&view.paint(&mut host, 0));
    assert!(view.begin_edit(&mut host, 2, None));
    view.insert_text("Updated");
    view.end_edit();
    let edited = view.paint(&mut host, 0);
    assert_eq!(chart_items(&edited), previous);
    assert_eq!(view.graphics.chart_hits, 1);
    view.graphics = Default::default();
    assert_eq!(serde_json::to_vec(&view.paint(&mut host, 0)).unwrap(), serde_json::to_vec(&edited).unwrap());
    for (field, value) in [(Title, "Sales"), (Value, "17"), (Color, "00847D")] {
        assert!(view.edit_chart(20, ChartEdit { field, point: 0, series: 0, value: value.into() }));
        let next = chart_items(&view.paint(&mut host, 0));
        assert_ne!(next, previous);
        previous = next;
    }
    assert_eq!(view.graphics.chart_hits, 0);
    let info = serde_json::to_value(view.chart_info(0, 20).unwrap()).unwrap();
    assert_eq!(info["title"], "Sales");
    assert_eq!(info["series"][0]["values"][0], 17.0);
    assert_eq!(info["series"][0]["color"], "#00847d");

    host.advance = 0.75;
    view.fonts_changed();
    assert_ne!(chart_items(&view.paint(&mut host, 0)), previous);
    assert_eq!(view.graphics.chart_hits, 0);
    view.move_frames(&mut host, &[20], 10., 15.);
    view.paint(&mut host, 0);
    assert_eq!(view.graphics.chart_hits, 1);
    view.set_box(&mut host, 20, Boxed { x: 110., y: 215., w: 340., h: 240., ..Default::default() });
    let resized = view.paint(&mut host, 0);
    assert_eq!(view.graphics.chart_hits, 1);
    assert_eq!(view.paint(&mut host, 0).items, resized.items);
    assert_eq!(view.graphics.chart_hits, 2);
    assert!(view.apply_theme("Graphite").unwrap());
    let themed = view.paint(&mut host, 0);
    assert_eq!(view.graphics.chart_hits, 0);
    assert!(texts(&themed.items).contains(&"Sales".into()));
    assert_eq!(view.paint(&mut host, 0).items, themed.items);
    assert_eq!(view.graphics.chart_hits, 1);
    view.graphics = Default::default();
    assert_eq!(serde_json::to_vec(&view.paint(&mut host, 0)).unwrap(), serde_json::to_vec(&themed).unwrap());
}

#[test]
fn chart_cache_respects_slide_colors_and_evicts_old_sizes() {
    let mut view = SlidesView::open(&chart_deck(&format!("<c:barChart>{CHART_SERIES}</c:barChart>"), false)).unwrap();
    let mut host = FixedMeasurer::default();
    let original = view.paint(&mut host, 0);
    for width in 300..332 {
        view.set_box(&mut host, 20, Boxed { x: 100., y: 200., w: width as f64, h: 300., ..Default::default() });
        view.paint(&mut host, 0);
    }
    view.set_box(&mut host, 20, Boxed { x: 100., y: 200., w: 400., h: 300., ..Default::default() });
    assert_eq!(view.paint(&mut host, 0).items, original.items);
    assert_eq!(view.graphics.chart_hits, 0);
    view.duplicate_slides(&[0]);
    view.slides_mut()[1].origin = Default::default();
    view.paint(&mut host, 1);
    assert_eq!(view.graphics.chart_hits, 0, "the copy has a different slide color map");
}

#[test]
fn diagram_frames_are_reused_and_evicted() {
    use office_core::xml::ns;
    let mut host = FixedMeasurer::default();
    for cached in [false, true] {
        let mut view = SlidesView::open(&deck_with_diagram(cached)).unwrap();
        let first = view.paint(&mut host, 0);
        assert_eq!(view.paint(&mut host, 0).items, first.items);
        assert_eq!(view.graphics.diagram_hits, 1);
        let FrameContent::Raw { xml, .. } = &view.slides()[0].frames[1].content else { panic!() };
        let data = xml.path(ns::A, &["graphic", "graphicData"]).unwrap().clone();
        for width in 1..=32 {
            view.graphics.diagram(view.doc.package.as_ref().unwrap(), "ppt/slides/slide1.xml", &data, (Emu(width * 100000), Emu(1000000)));
        }
        assert_eq!(view.paint(&mut host, 0).items, first.items);
        assert_eq!(view.graphics.diagram_hits, 1, "the first entry was evicted");
    }
}

#[test]
fn unavailable_charts_keep_the_placeholder() {
    let malformed = CHART_SERIES.replace(r#"idx="2""#, r#"idx="18446744073709551615""#);
    for (groups, external) in
        [("<c:radarChart/>".to_string(), false), (format!("<c:doughnutChart>{malformed}</c:doughnutChart>"), false), (String::new(), true)]
    {
        let mut view = SlidesView::open(&chart_deck(&groups, external)).unwrap();
        let mut host = FixedMeasurer::default();
        let p = view.paint(&mut host, 0);
        assert!(matches!(chart_items(&p).as_slice(), [Item::Path { dash: "dash", .. }]));
        assert_eq!(view.elements(&mut host, 0)[1].kind, "other");
        assert!(view.chart_info(0, 20).is_none());
    }
}

#[test]
fn blank_deck() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::blank();
    assert_eq!(v.slides().len(), 2);
    assert!(texts(&v.paint(&mut host, 0).items).contains(&"Presentation title".to_string()));
}

// A red 1x1 PNG. Clipboard tests compare the actual bytes after a save and reopen.
const CLIPBOARD_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
    0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

// A different, green 1x1 PNG for destination media with a conflicting id.
const EXISTING_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
    0x60, 0xF8, 0xCF, 0xF0, 0x1F, 0x00, 0x04, 0x01, 0x01, 0xFF, 0x71, 0xEB, 0x47, 0xE5, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

fn picture_ids(frames: &[Frame]) -> Vec<&str> {
    frames
        .iter()
        .flat_map(|f| match &f.content {
            FrameContent::Picture { image } => vec![image.media.as_str()],
            FrameContent::Group { frames } => picture_ids(frames),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn clipboard_pictures_transfer_to_an_independent_deck() {
    let mut source = SlidesView::open(&deck(&[&[]])).unwrap();
    source.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 1.0, 1.0, "Copied PNG");
    let clipboard = source.copy_frames();
    drop(source);
    let mut target = SlidesView::open(&deck(&[&[]])).unwrap();
    assert!(target.paste_frames(&clipboard));
    let reopened = SlidesView::open(&target.save().unwrap()).unwrap();
    let ids = picture_ids(&reopened.slides()[0].frames);
    assert_eq!(ids.len(), 1);
    assert_eq!(&*reopened.media(ids[0]).unwrap(), CLIPBOARD_PNG);
    assert_eq!(reopened.media_type(ids[0]).as_deref(), Some("image/png"));
}

#[test]
fn clipboard_pictures_remap_conflicts_and_nested_groups() {
    let source_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><path fill="#f00" d="M0 0h1v1H0z"/></svg>"##;
    let target_svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><path fill="#0f0" d="M0 0h1v1H0z"/></svg>"##;
    let mut host = FixedMeasurer::default();
    for packaged_source in [false, true] {
        for packaged_target in [false, true] {
            let mut source = SlidesView::open(&deck(&[&[]])).unwrap();
            let png = source.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 1.0, 1.0, "Copied PNG");
            let svg = source.insert_image(source_svg.to_vec(), "image/svg+xml", 1.0, 1.0, "Copied SVG");
            source.select_frames(vec![png]);
            source.duplicate_frames();
            let duplicate = source.selection().frames[0];
            source.select_frames(vec![duplicate, svg]);
            source.group(&mut host);
            let inner = source.selection().frames[0];
            let shape = source.insert_shape("rect");
            source.select_frames(vec![inner, shape]);
            source.group(&mut host);
            let outer = source.selection().frames[0];
            if packaged_source {
                source = SlidesView::open(&source.save().unwrap()).unwrap();
            }
            source.select_frames(vec![png, outer]);
            let clipboard = source.copy_frames();
            drop(source);

            let mut target = SlidesView::open(&deck(&[&[]])).unwrap();
            target.insert_image(EXISTING_PNG.to_vec(), "image/png", 1.0, 1.0, "Existing PNG");
            target.insert_image(target_svg.to_vec(), "image/svg+xml", 1.0, 1.0, "Existing SVG");
            if packaged_target {
                target = SlidesView::open(&target.save().unwrap()).unwrap();
            }
            let existing = target.slides()[0].frames.clone();
            let old_ids = picture_ids(&existing);
            assert!(target.paste_frames(&clipboard));
            let pasted_ids = picture_ids(&target.slides()[0].frames[existing.len()..]);
            assert_eq!(pasted_ids.len(), 3);
            assert!(pasted_ids.iter().all(|id| !old_ids.contains(id)));
            assert_eq!(pasted_ids[0], pasted_ids[2], "pictures sharing source media share imported media");
            assert_eq!(target.doc.media.len(), 4, "each source image imports once");
            assert!(target.undo());
            assert_eq!(target.slides()[0].frames, existing);
            assert!(target.redo());
            let reopened = SlidesView::open(&target.save().unwrap()).unwrap();
            let ids = picture_ids(&reopened.slides()[0].frames);
            assert_eq!(ids.len(), 5);
            for (id, bytes, content_type) in [
                (ids[0], EXISTING_PNG, "image/png"),
                (ids[1], target_svg.as_slice(), "image/svg+xml"),
                (ids[2], CLIPBOARD_PNG, "image/png"),
                (ids[3], source_svg.as_slice(), "image/svg+xml"),
                (ids[4], CLIPBOARD_PNG, "image/png"),
            ] {
                assert_eq!(&*reopened.media(id).unwrap(), bytes);
                assert_eq!(reopened.media_type(id).as_deref(), Some(content_type));
            }
        }
    }
}

#[test]
fn clipboard_with_missing_picture_media_is_rejected_without_changes() {
    let mut source = SlidesView::open(&deck(&[&[]])).unwrap();
    let first = source.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 1.0, 1.0, "First");
    let second = source.insert_image(EXISTING_PNG.to_vec(), "image/png", 1.0, 1.0, "Second");
    source.select_frames(vec![first, second]);
    let mut clipboard: serde_json::Value = serde_json::from_str(&source.copy_frames()).unwrap();
    clipboard["media"].as_object_mut().unwrap().remove("new:2");

    let mut target = SlidesView::open(&deck(&[&["Existing text"]])).unwrap();
    target.insert_image(EXISTING_PNG.to_vec(), "image/png", 1.0, 1.0, "Existing picture");
    target.mark_saved();
    let frames = target.slides()[0].frames.clone();
    let media = target.doc.media.clone();
    let selection = target.selection().clone();
    assert!(!target.paste_frames(&clipboard.to_string()));
    assert_eq!(target.slides()[0].frames, frames);
    assert_eq!(target.doc.media, media);
    assert_eq!(*target.selection(), selection);
    assert!(!target.is_dirty());
    assert!(target.save().is_ok());
}

#[test]
fn legacy_frame_clipboards_accept_text_but_require_media_for_pictures() {
    let mut source = SlidesView::open(&deck(&[&["Copied text"]])).unwrap();
    let text = serde_json::to_string(&source.slides()[0].frames).unwrap();
    let mut target = SlidesView::open(&deck(&[&[]])).unwrap();
    assert!(target.paste_frames(&text));
    let reopened = SlidesView::open(&target.save().unwrap()).unwrap();
    assert_eq!(reopened.slides()[0].frames[0].paragraphs()[0].plain_text(), "Copied text");

    source.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 1.0, 1.0, "Copied picture");
    let picture = serde_json::to_string(&source.slides()[0].frames[1..]).unwrap();
    target.insert_image(EXISTING_PNG.to_vec(), "image/png", 1.0, 1.0, "Unrelated picture with same media id");
    assert!(!target.paste_frames(&picture));
    assert_eq!(target.slides()[0].frames.len(), 2);
}

#[test]
fn select_move_and_undo() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Hello", "World"]])).unwrap();
    assert_eq!(v.press(&mut host, 100.0, 100.0, false), Some(2));
    v.move_frames(&mut host, &[2], 50.0, 20.0);
    assert_eq!(v.elements(&mut host, 0)[0].x, 146.0);
    assert!(v.is_dirty());
    v.undo();
    assert_eq!(v.elements(&mut host, 0)[0].x, 96.0);
    v.redo();
    v.set_box(&mut host, 2, Boxed { x: 10.0, y: 10.0, w: 300.0, h: 50.0, rot: 45.0, ..Default::default() });
    let e = &v.elements(&mut host, 0)[0];
    assert_eq!((e.x, e.width, e.rotation), (10.0, 300.0, 45.0));
    v.delete_frames();
    assert_eq!(v.elements(&mut host, 0).len(), 1);
}

#[test]
fn typing_in_a_frame() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Hello"]])).unwrap();
    assert!(v.begin_edit(&mut host, 2, None));
    v.move_caret(&mut host, "end", false);
    for c in [",", " ", "y", "o", "u"] {
        v.insert_text(c);
    }
    v.enter();
    v.insert_text("Next");
    assert_eq!(v.elements(&mut host, 0)[0].text, "Hello, you\nNext");
    assert!(v.text_overlay(&mut host).unwrap().caret.is_some());
    v.undo();
    v.undo();
    assert_eq!(v.elements(&mut host, 0)[0].text, "Hello, you");
    v.end_edit();
    let bytes = v.save().unwrap();
    let mut back = SlidesView::open(&bytes).unwrap();
    assert_eq!(back.elements(&mut host, 0)[0].text, "Hello, you");
}

#[test]
fn clearing_a_title_keeps_its_text_style() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::blank();
    let title = v.elements(&mut host, 0).remove(0);
    let style = serde_json::to_value(title.text_style).unwrap();

    assert!(v.begin_edit(&mut host, 2, None));
    v.select_all_text();
    v.backspace(false);
    let empty = v.elements(&mut host, 0).remove(0);
    assert_eq!(empty.text, "");
    assert_eq!(serde_json::to_value(empty.text_style).unwrap(), style);

    v.undo();
    assert_eq!(v.elements(&mut host, 0)[0].text, title.text);
    v.redo();
    assert_eq!(v.elements(&mut host, 0)[0].text, "");

    // The style must survive both typing immediately and reopening a saved, empty title.
    let mut reopened = SlidesView::open(&v.save().unwrap()).unwrap();
    assert!(reopened.begin_edit(&mut host, 2, None));
    for view in [&mut v, &mut reopened] {
        view.insert_text("Epic Games vs Apple");
        let new_title = view.elements(&mut host, 0).remove(0);
        assert_eq!(new_title.text, "Epic Games vs Apple");
        assert_eq!(serde_json::to_value(new_title.text_style).unwrap(), style);
    }
}

#[test]
fn replacing_all_slide_text_keeps_its_text_style() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::blank();
    assert!(v.begin_edit(&mut host, 2, None));
    v.select_all_text();
    v.insert_text("New title");
    let title = v.elements(&mut host, 0).remove(0);
    assert_eq!(title.text, "New title");
    let style = title.text_style.unwrap();
    assert_eq!(style.font_family.as_deref(), Some("Helvetica Neue"));
    assert_eq!(style.font_size, Some(48.0));
    assert!(style.bold);
}

#[test]
fn slide_operations() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["One"], &["Two"], &["Three"]])).unwrap();
    v.move_slide(0, 2);
    assert_eq!(texts(&v.paint(&mut host, 2).items), vec!["One"]);
    v.duplicate_slides(&[0]);
    assert_eq!(v.slides().len(), 4);
    v.delete_slides(&[0, 1]);
    assert_eq!(v.slides().len(), 2);
    v.toggle_hidden(&[0]);
    assert!(v.slides()[0].hidden);
    v.set_notes(0, "Speaker notes");
    assert_eq!(v.slide_infos()[0].notes, "Speaker notes");
    v.set_transition(
        &[0],
        Some(crate::Transition { kind: "fade".into(), direction: None, duration_ms: Some(700), on_click: true, after_ms: None }),
    );
    assert_eq!(v.slide_infos()[0].transition.as_ref().map(|t| t.kind.as_str()), Some("fade"));
    let bytes = v.save().unwrap();
    let back = SlidesView::open(&bytes).unwrap();
    assert_eq!(back.slides().len(), 2);
    assert_eq!(back.slide_infos()[0].notes, "Speaker notes");
    assert!(back.slides()[0].hidden);
}

#[test]
fn shapes_tables_and_styles() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let shape = v.insert_shape("star5");
    let p = v.paint(&mut host, 0);
    assert!(format!("{:?}", p.items).contains("Path"), "the star is drawn");
    v.set_fill(Some("FF0000"));
    let el = v.elements(&mut host, 0).into_iter().find(|e| e.id == shape.to_string()).unwrap();
    assert_eq!(el.shape_style.unwrap().fill_color.as_deref(), Some("#ff0000"));
    let t = v.insert_table(3, 2);
    let el = v.elements(&mut host, 0).into_iter().find(|e| e.id == t.to_string()).unwrap();
    assert_eq!(el.table.as_ref().map(|t| (t.rows, t.columns, t.header)), Some((3, 2, true)));
    v.table_op("rows", Some("4"));
    assert_eq!(v.elements(&mut host, 0).into_iter().find(|e| e.id == t.to_string()).unwrap().table.unwrap().rows, 4);
    assert!(v.begin_edit(&mut host, t, None));
    v.insert_text("cell");
    v.end_edit();
    v.select_frames(vec![2]);
    v.text_style(&TextPatch { bold: Some(true), font_size: Some(40.0), ..Default::default() });
    let ts = v.elements(&mut host, 0)[0].text_style.clone().unwrap();
    assert!(ts.bold);
    assert_eq!(ts.font_size, Some(40.0));
    v.select_frames(vec![2, shape]);
    v.group(&mut host);
    assert_eq!(v.elements(&mut host, 0).iter().filter(|e| e.kind == "group").count(), 1);
    v.ungroup();
    assert_eq!(v.elements(&mut host, 0).iter().filter(|e| e.kind == "group").count(), 0);
    let before: Vec<String> = v.elements(&mut host, 0).iter().map(|e| format!("{}:{}", e.kind, e.text)).collect();
    let bytes = v.save().unwrap();
    let mut back = SlidesView::open(&bytes).unwrap();
    let after: Vec<String> = back.elements(&mut host, 0).iter().map(|e| format!("{}:{}", e.kind, e.text)).collect();
    assert_eq!(before, after);
    let p = back.paint(&mut host, 0);
    assert!(texts(&p.items).contains(&"cell".to_string()), "{:?}", texts(&p.items));
}

#[test]
fn template_slides_are_scaled_and_undo_as_one_change() {
    let mut host = FixedMeasurer::default();
    for (id, count) in [
        ("titleAndContent", 2),
        ("title", 2),
        ("sectionHeader", 4),
        ("twoContent", 3),
        ("comparison", 5),
        ("titleOnly", 1),
        ("quote", 3),
        ("closing", 3),
        ("blank", 0),
    ] {
        let mut v = SlidesView::open(&deck(&[&["Original"]])).unwrap();
        v.add_template(0, id);
        assert_eq!(v.selection().active, 1);
        let els = v.elements(&mut host, 1);
        assert_eq!(els.len(), count, "{id}");
        assert!(els.iter().all(|e| e.x >= 0.0 && e.x + e.width <= v.size().0 + 1.0));
        let bytes = v.save().unwrap();
        let reopened = SlidesView::open(&bytes).unwrap();
        assert_eq!(reopened.slides().len(), 2);
        assert!(v.undo());
        assert_eq!(v.slides().len(), 1);
        assert!(!v.can_undo());
        assert!(v.redo());
        assert_eq!(v.elements(&mut host, 1).len(), count);
    }
}

#[test]
fn new_slides_are_the_plain_ones_a_new_deck_has() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::blank();
    let shown = |v: &mut SlidesView, host: &mut FixedMeasurer, i: usize| -> Vec<String> {
        v.elements(host, i).iter().map(|e| format!("{}:{}:{:.0},{:.0},{:.0},{:.0}", e.kind, e.text, e.x, e.y, e.width, e.height)).collect()
    };
    let (title, content) = (shown(&mut v, &mut host, 0), shown(&mut v, &mut host, 1));
    v.add_template(1, "title");
    v.add_template(2, "titleAndContent");
    assert_eq!(shown(&mut v, &mut host, 2), title);
    assert_eq!(shown(&mut v, &mut host, 3), content);
    // The same words in the same font, size, weight and color.
    let runs = |v: &SlidesView, i: usize| {
        let mut out = Vec::new();
        for f in &v.slides()[i].frames {
            if let FrameContent::Shape { text: Some(body), .. } = &f.content {
                for p in &body.paragraphs {
                    for r in p.runs() {
                        let pr = &r.props;
                        out.push(format!("{}|{:?}|{:?}|{:?}|{:?}", r.text, pr.font, pr.size, pr.bold, pr.color));
                    }
                }
            }
        }
        out
    };
    assert_eq!(runs(&v, 2), runs(&v, 0));
    assert_eq!(runs(&v, 3), runs(&v, 1));
}

#[test]
fn frame_links_round_trip_and_leave_unchanged_parts_alone() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Linked object"]])).unwrap();
    v.set_link(2, Some("https://example.com/watch?v=123"));
    assert_eq!(v.elements(&mut host, 0)[0].link.as_ref().unwrap().url.as_deref(), Some("https://example.com/watch?v=123"));
    let bytes = v.save().unwrap();
    let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
    let part = "ppt/slides/slide1.xml";
    let mut xml = pkg.xml(part).unwrap();
    let click = xml
        .root
        .child_mut(office_core::xml::ns::P, "cSld")
        .unwrap()
        .child_mut(office_core::xml::ns::P, "spTree")
        .unwrap()
        .child_mut(office_core::xml::ns::P, "sp")
        .unwrap()
        .child_mut(office_core::xml::ns::P, "nvSpPr")
        .unwrap()
        .child_mut(office_core::xml::ns::P, "cNvPr")
        .unwrap()
        .child_mut(office_core::xml::ns::A, "hlinkClick")
        .unwrap();
    click.set_attr("", "tooltip", "Watch this presentation");
    click.set_attr("", "history", "0");
    click.set_attr("", "highlightClick", "1");
    pkg.replace(part, xml.to_bytes()).unwrap();
    let bytes = pkg.to_bytes().unwrap();
    let mut reopened = SlidesView::open(&bytes).unwrap();
    let stable = reopened.save().unwrap();
    let a = office_core::opc::Package::read(&bytes).unwrap();
    let b = office_core::opc::Package::read(&stable).unwrap();
    for name in a.part_names() {
        assert_eq!(a.part(name).unwrap(), b.part(name).unwrap(), "{name}");
    }
    assert_eq!(reopened.elements(&mut host, 0)[0].link.as_ref().unwrap().url.as_deref(), Some("https://example.com/watch?v=123"));
    reopened.set_link(2, None);
    let mut removed = SlidesView::open(&reopened.save().unwrap()).unwrap();
    assert!(removed.elements(&mut host, 0)[0].link.is_none());
    reopened.undo();
    assert!(reopened.elements(&mut host, 0)[0].link.is_some());
}

#[test]
fn table_text_style_applies_to_all_cells_while_editing() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Original"]])).unwrap();
    let id = v.insert_table(2, 3);
    v.begin_edit(&mut host, id, None);
    v.table_text_style(&TextPatch {
        font_family: Some("Georgia".into()),
        font_size: Some(24.0),
        align: Some("center".into()),
        ..Default::default()
    });
    let frame = v.slides()[0].frames.iter().find(|f| f.id == id).unwrap();
    for p in frame.paragraphs() {
        assert_eq!(p.mark.as_ref().unwrap().font.as_deref(), Some("Georgia"));
        assert_eq!(p.props.align, Some(office_core::model::Align::Center));
    }
    let table = v.elements(&mut host, 0).into_iter().find(|f| f.id == id.to_string()).unwrap().table.unwrap();
    assert_eq!(table.text_style.unwrap().font_size, Some(24.0));
    v.undo();
    let frame = v.slides()[0].frames.iter().find(|f| f.id == id).unwrap();
    assert!(frame.paragraphs().iter().all(|p| p.mark.as_ref().and_then(|m| m.font.as_ref()).is_none()));
}

#[test]
fn transition_changes_in_an_outer_group_undo_together_and_keep_timing_without_an_effect() {
    let mut v = SlidesView::open(&deck(&[&["First"], &["Second"]])).unwrap();
    let timed = crate::Transition { kind: String::new(), direction: None, duration_ms: None, on_click: false, after_ms: Some(1500) };
    v.begin_group();
    v.set_transition(&[0], Some(timed.clone()));
    v.set_transition(&[1], Some(timed.clone()));
    v.end_group();
    assert!(v.slide_infos().iter().all(|s| s.transition.as_ref() == Some(&timed)));
    v.undo();
    assert!(v.slide_infos().iter().all(|s| s.transition.is_none()));
    assert!(!v.can_undo());
}

#[test]
fn a_document_named_pptx_is_an_error_not_a_crash() {
    let doc = Compiler::new().write(&Document::new(Kind::Word), Kind::Word).unwrap();
    let e = SlidesView::open(&doc).err().expect("a Word file isn't a deck");
    assert_eq!(e.to_string(), "this is a Word document, not a PowerPoint presentation");
}

#[test]
fn spelling_reads_text_and_places_ranges() {
    use office_engine::pos::{Path, Pos};
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Teh title", "A secnod line"]])).unwrap();
    let text = v.slide_text();
    let words: Vec<_> = text.iter().map(|(f, p, t)| (*f, p.0.clone(), t.as_str())).collect();
    assert_eq!(words, vec![(2, vec![0], "Teh title"), (3, vec![0], "A secnod line")]);
    // "Teh" in the first box and "secnod" in the second.
    let ranges = [(2, Pos::new(Path(vec![0]), 0), Pos::new(Path(vec![0]), 3)), (3, Pos::new(Path(vec![0]), 2), Pos::new(Path(vec![0]), 8))];
    let boxes = v.text_ranges(&mut host, &ranges);
    assert_eq!(boxes.len(), 2);
    assert_eq!(boxes[0].frame, "2");
    assert_eq!(boxes[0].rects.len(), 1);
    assert_eq!(boxes[0].rects[0].0, 0);
    assert_eq!(boxes[1].rects[0].0, 1);
    // The second range starts two characters in, so further right than the first.
    let (_, x0, _, w0, _) = boxes[0].rects[0];
    let (_, x1, _, w1, _) = boxes[1].rects[0];
    assert!(x1 > x0 && w0 > 0.0 && w1 > w0);
    // Picking a correction selects the word in its box, ready to type over.
    assert!(v.select_text(3, Selection { anchor: Pos::new(Path(vec![0]), 2), focus: Pos::new(Path(vec![0]), 8) }));
    v.insert_text("second");
    assert_eq!(v.slide_text()[1].2, "A second line");
    assert!(!v.select_text(99, Selection::caret(Pos::new(Path(vec![0]), 0))));
}

#[test]
fn spelling_reaches_text_in_groups() {
    use office_core::units::Angle;
    use office_engine::pos::{Path, Pos};
    let inch = Emu::from_inches;
    let mut doc = Document::new(Kind::Slides);
    // A group turned a quarter turn that draws its children at half size: the text box fills
    // the top half of the group's own area.
    let child = Frame::text_box(
        5,
        Xfrm { x: Emu(0), y: Emu(0), width: inch(8.0), height: inch(2.0), ..Default::default() },
        vec![Paragraph::text("A grouped wrod")],
    );
    let mut group = Frame::text_box(4, Xfrm::default(), Vec::new());
    group.shape.preset = None;
    group.shape.xfrm = Some(Xfrm {
        x: inch(4.0),
        y: inch(3.0),
        width: inch(4.0),
        height: inch(2.0),
        rotation: Angle::from_degrees(90.0),
        child: Some((Emu(0), Emu(0), inch(8.0), inch(4.0))),
        ..Default::default()
    });
    group.content = FrameContent::Group { frames: vec![child] };
    let top = Frame::text_box(
        2,
        Xfrm { x: inch(1.0), y: inch(1.0), width: inch(6.0), height: inch(1.0), ..Default::default() },
        vec![Paragraph::text("Title")],
    );
    doc.body = Body::Slides { size: Default::default(), slides: vec![Slide { frames: vec![top, group], ..Default::default() }] };
    let bytes = Compiler::new().with_layer(Decks).write(&doc, Kind::Slides).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&bytes).unwrap();

    let text = v.slide_text();
    let words: Vec<_> = text.iter().map(|(f, p, t)| (*f, p.0.clone(), t.as_str())).collect();
    assert_eq!(words, vec![(2, vec![0], "Title"), (5, vec![0], "A grouped wrod")]);

    // "wrod" is underlined in the child's box as the slide shows it: 4 by 1 inches, its centre
    // turned a quarter turn about the group's centre (6, 4) inches, from 0.5 inches above it to
    // 0.5 inches right of it.
    let (from, to) = (Pos::new(Path(vec![0]), 10), Pos::new(Path(vec![0]), 14));
    let boxes = v.text_ranges(&mut host, &[(5, from.clone(), to.clone())]);
    assert_eq!(boxes.len(), 1);
    let b = &boxes[0];
    assert_eq!(b.frame, "5");
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(near(b.w, 384.0) && near(b.h, 96.0), "{b:?}");
    assert!(near(b.x + b.w / 2.0, 624.0) && near(b.y + b.h / 2.0, 384.0), "{b:?}");
    assert!(near(b.rot, 90.0), "{b:?}");
    assert_eq!(b.rects.len(), 1);
    let (i, x, y, w, h) = b.rects[0];
    assert_eq!(i, 0);
    assert!(x > 0.0 && w > 0.0 && x + w <= b.w && y >= 0.0 && y + h <= b.h, "{b:?}");

    // A grouped child can't be edited by selecting it, so the correction replaces the word in
    // place, as one undo step.
    assert!(!v.select_text(5, Selection { anchor: from.clone(), focus: to.clone() }));
    assert!(v.replace_text(5, from.clone(), to.clone(), "word"));
    assert_eq!(v.slide_text()[1].2, "A grouped word");
    assert!(v.undo());
    assert_eq!(v.slide_text()[1].2, "A grouped wrod");
    assert!(v.redo());
    assert_eq!(v.slide_text()[1].2, "A grouped word");
    // A range past the paragraph's end, or in a frame that isn't there, changes nothing.
    assert!(!v.replace_text(5, from.clone(), Pos::new(Path(vec![0]), 40), "x"));
    assert!(!v.replace_text(99, from, to, "x"));
    assert_eq!(v.slide_text()[1].2, "A grouped word");
}

// A rounded rectangle as PowerPoint writes one: its outline comes from the theme through
// `p:style`, and its text is centered by `a:bodyPr`, neither of which the model holds.
const ROUNDED_RECT: &str = r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name="Rounded Rectangle 8"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="914400" y="2743200"/><a:ext cx="3657600" cy="1828800"/></a:xfrm><a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom></p:spPr><p:style><a:lnRef idx="2"><a:schemeClr val="accent1"><a:shade val="50000"/></a:schemeClr></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style><p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" dirty="0"/><a:t>Rounded</a:t></a:r></a:p></p:txBody></p:sp>"#;

/// A deck as if made in PowerPoint: slide 1 has a text box, the rounded rectangle and notes.
fn imported_deck() -> Vec<u8> {
    let mut v = SlidesView::open(&deck(&[&["Intro"], &["Other"]])).unwrap();
    v.set_notes(0, "Remember the demo");
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let part = "ppt/slides/slide1.xml";
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    assert!(xml.contains("</p:spTree>"));
    pkg.replace(part, xml.replace("</p:spTree>", &format!("{ROUNDED_RECT}</p:spTree>")).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

#[test]
fn a_placeholders_own_style_beats_the_layouts_no_fill() {
    use office_core::opc::Package;
    let mut pkg = Package::read(&SlidesView::blank().save().unwrap()).unwrap();
    let edit = |pkg: &mut Package, part: &str, from: &str, to: &str| {
        let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        assert!(xml.contains(from), "{part}: {xml}");
        pkg.replace(part, xml.replacen(from, to, 1).into_bytes()).unwrap();
    };
    let slide = "ppt/slides/slide1.xml";
    let layout = pkg.related(slide, "slideLayout").unwrap()[0].1.clone();
    let empty = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr><a:noFill/><a:ln><a:noFill/></a:ln></p:spPr></p:sp></p:spTree>"#;
    edit(&mut pkg, &layout, "</p:spTree>", empty);
    let style = &ROUNDED_RECT[ROUNDED_RECT.find("<p:style>").unwrap()..ROUNDED_RECT.find("<p:txBody>").unwrap()];
    let style = style.replace("<p:style>", &format!("<p:style xmlns:a=\"{}\">", ns::A));
    edit(&mut pkg, slide, "<p:txBody>", &format!("{style}<p:txBody>"));
    edit(&mut pkg, slide, "<p:nvPr/></p:nvSpPr>", r#"<p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>"#);
    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    let items = v.paint(&mut FixedMeasurer::default(), 0).items;
    let title = items.iter().find_map(|i| match i {
        Item::Group { id: Some(_), items, .. } => Some(items),
        _ => None,
    });
    assert!(matches!(&title.unwrap()[0], Item::Path { fill: Some(_), stroke: Some(_), .. }), "{title:?}");
}

#[test]
fn text_runs_in_columns_and_is_edited_there() {
    use office_core::opc::Package;
    let mut pkg = Package::read(&deck(&[&["one\ntwo\nthree\nfour\nfive"]])).unwrap();
    let part = "ppt/slides/slide1.xml";
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    assert!(xml.contains("<a:bodyPr"));
    for rtl in [false, true] {
        // The box is 576 by 96 px, so each column is (576 - 2 * 9.6 - 24) / 2 wide, and two lines of 28.8 fit.
        let columns = format!(r#"<a:bodyPr numCol="2" spcCol="228600" rtlCol="{}""#, rtl as u8);
        pkg.replace(part, xml.replace("<a:bodyPr", &columns).into_bytes()).unwrap();
        let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
        let mut host = FixedMeasurer::default();
        let items = v.paint(&mut host, 0).items;
        let Some(Item::Group { items, x: gx, y: gy, .. }) = items.iter().find(|i| matches!(i, Item::Group { .. })) else { panic!() };
        let at: Vec<(&str, f64, f64)> =
            items.iter().filter_map(|i| if let Item::Text { text, x, y, .. } = i { Some((text.as_str(), *x, *y)) } else { None }).collect();
        let (first, second) = if rtl { (300.0, 9.6) } else { (9.6, 300.0) };
        let lefts: Vec<f64> = at.iter().map(|t| t.1).collect();
        let rows = at.iter().take_while(|t| t.1 == first).count();
        assert!(rows > 1 && rows < 5, "{at:?}");
        assert_eq!(lefts[rows..], vec![second; 5 - rows], "{at:?}");
        assert_eq!(at[0].2, at[rows].2, "both columns start at the top");
        // Below the first column's text nothing is picked, though the text goes on in the next.
        assert_eq!(v.frame_at(&mut host, gx + first + 2.0, gy + 140.0), None);
        // A click on the second column's first line puts the caret there.
        v.begin_edit(&mut host, 2, Some((gx + second + 1.0, gy + at[rows].2 - 4.0)));
        let caret = v.text_overlay(&mut host).unwrap().caret.unwrap();
        assert_eq!(caret.0, second);
        assert!(caret.1 < at[rows].2 && caret.1 + caret.2 > at[rows].2 - 1.0, "{caret:?} {at:?}");
        // Everything picked is a rectangle for each line, in its column.
        v.select_all_text();
        let rects = v.text_overlay(&mut host).unwrap().rects;
        assert_eq!(rects.iter().filter(|r| r.0 == first).count(), rows, "{rects:?}");
        assert_eq!(rects.len(), 5);
    }
}

/// `bytes` with `from` in slide 1 replaced by `to`.
fn slide_with(bytes: &[u8], swaps: &[(&str, &str)]) -> Vec<u8> {
    use office_core::opc::Package;
    let mut pkg = Package::read(bytes).unwrap();
    let part = "ppt/slides/slide1.xml";
    let mut xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    for (from, to) in swaps {
        assert!(xml.contains(from), "{from}");
        xml = xml.replace(from, to);
    }
    pkg.replace(part, xml.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

#[test]
fn charts_of_any_size_draw() {
    let labels = r#"<c:dLbls><c:dLblPos val="outEnd"/><c:showVal val="1"/><c:showCatName val="1"/></c:dLbls>"#;
    let series = CHART_SERIES.replace("<c:cat>", &format!("{labels}<c:cat>"));
    for kind in
        ["pieChart", "pie3DChart", "doughnutChart", "ofPieChart", "barChart", "lineChart", "areaChart", "scatterChart", "radarChart"]
    {
        for side in ["r", "b"] {
            let legend = format!(r#"<c:legend><c:legendPos val="{side}"/></c:legend>"#);
            let bytes = chart_deck_with_properties(&format!("<c:{kind}>{series}</c:{kind}>"), false, &legend);
            for (w, h) in [(17, 17), (17, 300), (40, 25), (60, 60), (300, 17)] {
                let size = format!(r#"cx="{}" cy="{}""#, w * 9525, h * 9525);
                let bytes = slide_with(&bytes, &[(r#"cx="3810000" cy="2857500""#, &size)]);
                SlidesView::open(&bytes).unwrap().paint(&mut FixedMeasurer::default(), 0);
            }
        }
    }
}

#[test]
fn a_percent_axis_ends_at_the_whole_below_zero_too() {
    let up = CHART_SERIES.replace(r#"idx="2"><c:v>5<"#, r#"idx="2"><c:v>-5<"#);
    let down = up.replace(r#"<c:order val="0"/>"#, r#"<c:order val="1"/>"#).replace(">95<", ">-95<");
    let axes = r#"<c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/></c:valAx>"#;
    let groups = format!(r#"<c:barChart><c:barDir val="col"/><c:grouping val="percentStacked"/>{up}{down}{axes}"#);
    let mut v = SlidesView::open(&chart_deck(&groups, false)).unwrap();
    let texts = texts(&chart_items(&v.paint(&mut FixedMeasurer::default(), 0)));
    assert!(texts.contains(&"-100%".to_string()) && texts.contains(&"100%".to_string()), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("-1") && t != "-100%"), "{texts:?}");
}

#[test]
fn an_animated_paragraphs_group_holds_its_lines_in_a_later_column() {
    let bytes = deck(&[&["one\ntwo\nthree\nfour\nfive"]]);
    let timing = r#"</p:cSld><p:timing><p:tnLst><p:spTgt spid="2"><p:txEl/></p:spTgt></p:tnLst></p:timing>"#;
    let bytes = slide_with(&bytes, &[("<a:bodyPr", r#"<a:bodyPr numCol="2""#), ("</p:cSld>", timing)]);
    let items = SlidesView::open(&bytes).unwrap().paint(&mut FixedMeasurer::default(), 0).items;
    fn groups<'a>(items: &'a [Item], out: &mut Vec<(&'a [Item], f64)>) {
        for i in items {
            if let Item::Group { id, items, h, .. } = i {
                if id.as_deref().is_some_and(|i| i.starts_with('p')) {
                    out.push((items, *h));
                }
                groups(items, out);
            }
        }
    }
    let mut found = Vec::new();
    groups(&items, &mut found);
    assert!(!found.is_empty());
    for (lines, h) in found {
        assert!(lines.iter().all(|i| matches!(i, Item::Text { y, .. } if *y > 0.0 && *y <= h)), "{h} {lines:?}");
    }
}

#[test]
fn a_new_tables_frame_holds_its_rows() {
    let mut v = SlidesView::blank();
    let id = v.insert_table(3, 2);
    let items = v.paint(&mut FixedMeasurer::default(), 0).items;
    let (h, items) = items
        .iter()
        .find_map(|i| match i {
            Item::Group { id: Some(i), h, items, .. } if *i == id.to_string() => Some((*h, items)),
            _ => None,
        })
        .unwrap();
    let bottom = items.iter().filter_map(|i| if let Item::Line { y2, .. } = i { Some(*y2) } else { None }).fold(0.0, f64::max);
    assert!((bottom - h).abs() < 0.1, "drawn to {bottom} in a frame {h} high");
}

/// The first slide's text box with `body` in it, saved as a deck.
fn text_box(body: &str) -> Vec<u8> {
    use office_core::opc::Package;
    let mut pkg = Package::read(&deck(&[&["here"], &["there"]])).unwrap();
    let part = "ppt/slides/slide1.xml";
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("<p:txBody>").unwrap(), xml.find("</p:txBody>").unwrap());
    let body = format!(r#"<p:txBody xmlns:a="{}" xmlns:r="{}"><a:bodyPr/><a:lstStyle/>{body}"#, ns::A, ns::R);
    pkg.replace(part, format!("{}{body}{}", &xml[..from], &xml[to..]).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

/// Each text item in the first slide's text box: its text, x, width and style.
fn text_items(v: &mut SlidesView) -> Vec<(String, f64, f64, office_engine::style::TextStyle)> {
    let items = v.paint(&mut FixedMeasurer::default(), 0).items;
    let Some(Item::Group { items, .. }) = items.into_iter().find(|i| matches!(i, Item::Group { .. })) else { panic!() };
    let text = |i| {
        if let Item::Text { text, x, w, s, .. } = i {
            Some((text, x, w, v.styles.get(office_engine::para::StyleId(s)).clone()))
        } else {
            None
        }
    };
    items.into_iter().filter_map(text).collect()
}

#[test]
fn fields_have_their_own_look_and_the_slides_number() {
    let field = r#"<a:p><a:fld id="{X}" type="slidenum"><a:rPr sz="900"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:rPr><a:t>7</a:t></a:fld><a:endParaRPr sz="4000"/></a:p>"#;
    let mut v = SlidesView::open(&text_box(field)).unwrap();
    let drawn = text_items(&mut v);
    assert_eq!((drawn[0].0.as_str(), drawn[0].3.full_px, drawn[0].3.color.css().as_str()), ("1", 12.0, "#ff0000"));
    let before = v.revisions()[0];
    v.move_slide(0, 1);
    assert_eq!(v.revisions().len(), 2);
    assert!(v.revisions()[1] != before, "the number is drawn again after a move");
}

#[test]
fn links_symbols_and_letter_spacing() {
    use office_core::drawing::Color;
    use office_engine::measure::Measurer;
    use office_engine::pos::{Path, Pos, Selection};
    let own = r#"<a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>"#;
    let jump = r#"<a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=nextslide"/>"#;
    let body = format!(
        r#"<a:p><a:r><a:rPr>{own}{jump}</a:rPr><a:t>jump</a:t></a:r><a:r><a:rPr spc="750"/><a:t>wide</a:t></a:r><a:r><a:rPr><a:sym typeface="Wingdings"/></a:rPr><a:t>{} go</a:t></a:r></a:p>"#,
        '\u{F0E0}'
    );
    let bytes = text_box(&body);
    let mut v = SlidesView::open(&bytes).unwrap();
    let hlink = {
        let slide = &v.slides()[0];
        super::text::Paint::new(&v.doc, slide).color(&Color::scheme("hlink"))
    };
    let drawn = text_items(&mut v);
    let words: Vec<&str> = drawn.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(words, ["jump", "wide", "→", " go"]);
    assert_eq!((drawn[0].3.color, drawn[0].3.underline.as_deref()), (hlink, Some("single")));
    // 7.5 pt is 10 px after each of the four letters, and the caret goes with them.
    assert_eq!(drawn[1].2, 40.0 + FixedMeasurer::default().width(&drawn[1].3.font, "wide"));
    // A color picked for the link shows, even the one the file had, and is saved as the link's own.
    v.begin_edit(&mut FixedMeasurer::default(), 2, None);
    v.select_text(2, Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 4) });
    v.text_style(&serde_json::from_str(r##"{"color":"#ff0000"}"##).unwrap());
    let saved = v.save().unwrap();
    assert!(slide_xml(&saved, 0).contains("hlinkClr"));
    for mut v in [SlidesView::open(&saved).unwrap(), v] {
        assert_eq!(text_items(&mut v)[0].3.color.css(), "#ff0000");
    }
    // A link added since, colored, then taken off again.
    let mut v = SlidesView::open(&deck(&[&["site"]])).unwrap();
    v.select_text(2, Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 4) });
    let link = |url: Option<&str>| url.map(|u| Box::new(office_core::model::Link { url: Some(u.into()), ..Default::default() }));
    let set = |v: &mut SlidesView, url: Option<&str>| {
        let Some(FrameContent::Shape { text: Some(t), .. }) = v.slides_mut()[0].frames.first_mut().map(|f| &mut f.content) else {
            panic!()
        };
        t.paragraphs[0].runs_mut().for_each(|r| r.link = link(url));
    };
    set(&mut v, Some("https://example.com/"));
    v.text_style(&serde_json::from_str(r##"{"color":"#ff0000"}"##).unwrap());
    let xml = slide_xml(&v.save().unwrap(), 0);
    assert!(xml.contains("hlinkClr") && xml.matches("hlinkClick ").count() == 1, "{xml}");
    set(&mut v, None);
    let xml = slide_xml(&v.save().unwrap(), 0);
    assert!(!xml.contains("hlinkClick"), "{xml}");
}

#[test]
fn text_follows_a_wide_bullet() {
    let bullet = r#"<a:pPr marL="95250" indent="-95250"><a:buFont typeface="Wingdings"/><a:buChar char="Ø"/></a:pPr>"#;
    let drawn = text_items(&mut SlidesView::open(&text_box(&format!("<a:p>{bullet}<a:r><a:t>item</a:t></a:r></a:p>"))).unwrap());
    // The bullet is wider than its 10 px indent.
    assert_eq!((drawn[0].0.as_str(), (drawn[0].1 + drawn[0].2 - drawn[1].1).abs() < 0.02), ("➢", true), "{drawn:?}");
}

#[test]
fn tabs_go_to_the_paragraphs_stops() {
    let stops = r#"<a:pPr defTabSz="476250"><a:tabLst><a:tab pos="1905000" algn="r"/></a:tabLst></a:pPr>"#;
    let body = format!("<a:p>{stops}<a:r><a:t>a\tb\tc</a:t></a:r></a:p>");
    let drawn = text_items(&mut SlidesView::open(&text_box(&body)).unwrap());
    // The stop is at 200 px from the text's left edge (9.6), and there's one every 50 px after it.
    assert!((drawn[1].1 + drawn[1].2 - 209.6).abs() < 0.02 && (drawn[2].1 - 259.6).abs() < 0.02, "{drawn:?}");
    // Numbers line up on the decimal mark of their language.
    let price = |lang: &str| {
        let stops = r#"<a:pPr><a:tabLst><a:tab pos="1905000" algn="dec"/></a:tabLst></a:pPr>"#;
        let body = format!(r#"<a:p>{stops}<a:r><a:rPr lang="{lang}"/><a:t>&#9;1.234,56</a:t></a:r></a:p>"#);
        text_items(&mut SlidesView::open(&text_box(&body)).unwrap())[0].1
    };
    let letter = drawn[1].2;
    assert!((price("en-US") - (209.6 - letter)).abs() < 0.02 && (price("de-DE") - (209.6 - 5.0 * letter)).abs() < 0.02, "{letter}");
}

/// The first slide's text box, 480 by 240 px at (96, 96), with `body` as its `a:bodyPr`, and its box
/// after typing `typed` at the end.
fn typed_in(body: &str, xfrm: &str, para: &str, typed: &str) -> (SlidesView, Boxed) {
    let xfrm = format!(r#"<a:xfrm{xfrm}><a:off x="914400" y="914400"/><a:ext cx="4572000" cy="2286000"/></a:xfrm>"#);
    let bytes = text_box(&format!("<a:p>{para}<a:r><a:t>ab</a:t></a:r></a:p>"));
    let xml = slide_xml(&bytes, 0);
    // The first one is the slide's own.
    let (from, to) = (xml.rfind("<a:xfrm").unwrap(), xml.rfind("</a:xfrm>").unwrap() + "</a:xfrm>".len());
    let bytes = slide_with(&bytes, &[(&xml[from..to], &xfrm), ("<a:bodyPr/>", body)]);
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&bytes).unwrap();
    v.begin_edit(&mut host, 2, None);
    v.move_caret(&mut host, "end", false);
    for c in typed.chars() {
        v.insert_text(&c.to_string());
        v.fit_text(&mut host);
    }
    let b = Boxed::of(v.frame(2).unwrap().shape.xfrm.as_ref().unwrap());
    (v, b)
}

#[test]
fn a_box_that_fits_its_text_grows_as_its_typed_in() {
    let fits = |attrs: &str| format!("<a:bodyPr {attrs}><a:spAutoFit/></a:bodyPr>");
    // One line of 18 pt text, as high as PowerPoint makes the box: 369332 EMU.
    let (mut v, b) = typed_in(&fits(""), "", "", "c");
    assert!((b.y, b.w) == (96.0, 480.0) && (b.h * 9525.0 - 369_332.0).abs() < 60.0, "{b:?}");
    // The typing and the size are undone together, and nothing is left to undo.
    assert!(v.undo() && !v.can_undo() && !v.is_dirty());
    assert_eq!(v.frame(2).unwrap().shape.xfrm.as_ref().unwrap().height.0, 2_286_000);

    // The edge its text is anchored to stays put; without wrapping, so does the one it's aligned to.
    let edges = |b: Boxed| (b.y.round(), (b.y + b.h / 2.0).round(), (b.y + b.h).round());
    let two_lines = "word ".repeat(10);
    let (_, top) = typed_in(&fits(r#"anchor="t""#), "", "", &two_lines);
    let (_, middle) = typed_in(&fits(r#"anchor="ctr""#), "", "", &two_lines);
    let (_, bottom) = typed_in(&fits(r#"anchor="b""#), "", "", &two_lines);
    assert!((top.h * 9525.0 - 646_331.0).abs() < 60.0, "{top:?}");
    assert_eq!((edges(top).0, edges(middle).1, edges(bottom).2), (96.0, 216.0, 336.0));
    let (_, centered) = typed_in(&fits(r#"wrap="none""#), "", r#"<a:pPr algn="ctr"/>"#, &two_lines);
    assert!((centered.x + centered.w / 2.0 - 336.0).abs() < 0.01 && centered.h == b.h && centered.w > 480.0, "{centered:?}");

    // Turned a quarter, the top edge is the right one on the slide.
    let (_, turned) = typed_in(&fits(""), r#" rot="5400000""#, "", "c");
    let right = |b: Boxed| b.x + b.w / 2.0 + b.h / 2.0;
    assert!((right(turned) - (336.0 + 120.0)).abs() < 0.01 && (turned.h - b.h).abs() < 0.01, "{turned:?}");
    // Text running down stacks to the left, so the box gets narrower from its right edge.
    let (_, down) = typed_in(&fits(r#"vert="vert""#), "", "", "c");
    // Its insets there are the left and right ones, twice the others.
    assert!((down.x + down.w - 576.0).abs() < 0.01 && (down.w - b.h - 9.6).abs() < 0.01 && down.h == 240.0, "{down:?}");
}

#[test]
fn a_box_keeps_its_size_until_its_text_changes() {
    let mut host = FixedMeasurer::default();
    let (mut v, _) = typed_in("<a:bodyPr><a:spAutoFit/></a:bodyPr>", "", "", "");
    v.end_edit();
    v.move_frames(&mut host, &[2], 5.0, 0.0);
    v.set_fill(Some("ff0000"));
    v.fit_text(&mut host);
    assert_eq!(v.frame(2).unwrap().shape.xfrm.as_ref().unwrap().height.0, 2_286_000);
    // Making it narrower wraps its text again, and its height follows.
    let b = Boxed::of(v.frame(2).unwrap().shape.xfrm.as_ref().unwrap());
    v.set_box(&mut host, 2, Boxed { w: 200.0, ..b });
    v.fit_text(&mut host);
    assert!(v.frame(2).unwrap().shape.xfrm.as_ref().unwrap().height.0 < 400_000);
    let saved = SlidesView::open(&v.save().unwrap()).unwrap();
    assert_eq!(saved.frame(2).unwrap().shape.xfrm, v.frame(2).unwrap().shape.xfrm);
}

/// Answers for the outlines a view asks for: each letter a square an em wide and 0.7 em tall.
pub(super) fn give_square_letters(v: &mut SlidesView) -> usize {
    let wanted = v.take_wanted_outlines();
    let answers = wanted.iter().map(|r| {
        let text = serde_json::to_value(r).unwrap()["text"].as_str().unwrap().to_string();
        let square = |i: usize| {
            let x = i * 1000;
            format!("G {} M {x} 0L {x} -700L {1} -700L {1} 0Z", x + 500, x + 1000)
        };
        let d: String = (0..text.chars().count()).map(square).collect();
        serde_json::from_value(serde_json::json!({ "width": text.chars().count() * 1000, "d": d })).unwrap()
    });
    let (n, answers) = (wanted.len(), answers.map(Some).collect());
    v.give_outlines(wanted, answers);
    n
}

/// The points of the first slide's first path drawn as text.
fn ink_points(v: &mut SlidesView) -> Vec<(f64, f64)> {
    fn find(items: &[Item]) -> Option<String> {
        items.iter().find_map(|i| match i {
            Item::Path { d, ink: true, .. } => Some(d.clone()),
            Item::Group { items, .. } => find(items),
            _ => None,
        })
    }
    let d = find(&v.paint(&mut FixedMeasurer::default(), 0).items).unwrap_or_default();
    let numbers: Vec<f64> = d.split(|c: char| c.is_ascii_alphabetic() || c == ' ').filter_map(|n| n.parse().ok()).collect();
    numbers.chunks(2).map(|p| (p[0], p[1])).collect()
}

#[test]
fn word_art_is_bent_into_its_shape() {
    let mut host = FixedMeasurer::default();
    let art = |name: &str, more: &str| {
        let body = format!(r#"<a:bodyPr wrap="none"{more}><a:prstTxWarp prst="{name}"><a:avLst/></a:prstTxWarp><a:spAutoFit/></a:bodyPr>"#);
        let (mut v, _) = typed_in(&body, "", r#"<a:pPr algn="ctr"/>"#, "");
        v.end_edit();
        v.want_outlines(&mut FixedMeasurer::default());
        assert_eq!((give_square_letters(&mut v), v.take_wanted_outlines().len()), (1, 0));
        v
    };
    // The box is 480 by 240. Text between curves fills it, up to them.
    let near = |p: &[(f64, f64)], x: f64, y: f64| p.iter().any(|q| (q.0 - x).abs() < 0.1 && (q.1 - y).abs() < 0.1);
    let mut v = art("textPlain", "");
    let plain = ink_points(&mut v);
    assert!([(0.0, 0.0), (480.0, 0.0), (0.0, 240.0), (480.0, 240.0)].iter().all(|c| near(&plain, c.0, c.1)), "{plain:?}");
    let slant = ink_points(&mut art("textSlantUp", ""));
    assert!(near(&slant, 480.0, 0.0) && near(&slant, 0.0, 240.0) && !near(&slant, 0.0, 0.0), "{slant:?}");
    // Along an arch, letters keep their size, from its middle at the top. Older WordArt's fill it.
    let across = |p: &[(f64, f64)]| (p.iter().map(|p| p.0).fold(f64::MAX, f64::min), p.iter().map(|p| p.0).fold(f64::MIN, f64::max));
    let (l, r) = across(&ink_points(&mut art("textArchUp", "")));
    assert!((l + r - 480.0).abs() < 0.1 && (20.0..60.0).contains(&(r - l)), "{l} {r}");
    let (l, r) = across(&ink_points(&mut art("textArchUp", r#" fromWordArt="1""#)));
    assert!(r - l > 470.0, "{l} {r}");

    // It's flat while it's edited, bent again after, and its box stays as it is.
    v.begin_edit(&mut host, 2, None);
    v.move_caret(&mut host, "end", false);
    v.insert_text("c");
    v.fit_text(&mut host);
    v.sync_caret();
    assert!(ink_points(&mut v).is_empty() && v.text_overlay(&mut host).unwrap().caret.is_some());
    let edited = v.revisions()[0];
    v.end_edit();
    v.sync_caret();
    assert!(v.revisions()[0] != edited);
    assert_eq!(give_square_letters(&mut v), 1, "the new text's letters were asked for");
    assert!(near(&ink_points(&mut v), 480.0, 240.0));
    assert_eq!(v.frame(2).unwrap().shape.xfrm.as_ref().unwrap().height.0, 2_286_000);
}

/// Where on the slide the first text item in `items` starts, through the groups it's in.
fn drawn_at(items: &[Item]) -> Option<(f64, f64)> {
    items.iter().find_map(|i| match i {
        Item::Text { x, y, .. } => Some((*x, *y)),
        Item::Group { x, y, w, h, rot, fh, fv, items, .. } => {
            let (px, py) = drawn_at(items)?;
            Some(Boxed { x: *x, y: *y, w: *w, h: *h, rot: *rot, flip_h: *fh, flip_v: *fv, ..Default::default() }.point(px / w, py / h))
        }
        _ => None,
    })
}

#[test]
fn clicks_and_the_caret_follow_turned_text() {
    let mut host = FixedMeasurer::default();
    for xfrm in ["", r#" rot="2700000""#, r#" flipH="1""#, r#" flipV="1""#, r#" rot="1200000" flipH="1" flipV="1""#] {
        for vert in ["horz", "vert", "vert270", "eaVert"] {
            let body = format!(r#"<a:bodyPr vert="{vert}" anchor="ctr" lIns="254000"/>"#);
            let (mut v, _) = typed_in(&body, xfrm, "", " second third");
            let sel = |v: &SlidesView| v.sel.editing.as_ref().unwrap().sel.focus.offset;
            v.move_caret(&mut host, "start", false);
            // The caret stands where the text is drawn, on its baseline.
            let drawn = drawn_at(&v.paint(&mut host, 0).items).unwrap();
            let caret = |v: &mut SlidesView, host: &mut FixedMeasurer| {
                let o = v.text_overlay(host).unwrap();
                let (x, y, h) = o.caret.unwrap();
                let b = Boxed { x: o.x, y: o.y, w: o.w, h: o.h, rot: o.rot, ..Default::default() };
                (b, b.point(x / o.w, (y + h * 0.8) / o.h))
            };
            let (_, at) = caret(&mut v, &mut host);
            assert!((at.0 - drawn.0).hypot(at.1 - drawn.1) < 3.0, "{xfrm} {vert}: {at:?} {drawn:?}");
            // A click there, and further along, puts it back there.
            for _ in 0..7 {
                v.move_caret(
                    &mut host,
                    if vert == "vert270" {
                        "up"
                    } else if vert == "horz" {
                        "right"
                    } else {
                        "down"
                    },
                    false,
                );
            }
            assert_eq!(sel(&v), 7, "{xfrm} {vert}: the arrows go along the text");
            let (_, at) = caret(&mut v, &mut host);
            v.move_caret(&mut host, "end", false);
            assert_eq!(v.frame_at(&mut host, at.0, at.1), Some(2), "{xfrm} {vert}");
            v.text_click(&mut host, at.0, at.1, false, 1);
            assert_eq!(sel(&v), 7, "{xfrm} {vert}");
        }
    }
}

#[test]
fn text_is_never_mirrored_and_east_asian_text_stands_upright() {
    let mut host = FixedMeasurer::default();
    let mirrored = |items: &[Item]| {
        fn any(items: &[Item], flipped: bool) -> bool {
            items.iter().any(|i| match i {
                Item::Text { .. } => flipped,
                Item::Group { fh, fv, items, .. } => any(items, flipped != (fh != fv)),
                _ => false,
            })
        }
        any(items, false)
    };
    for xfrm in [r#" flipH="1""#, r#" flipV="1""#] {
        let (mut v, _) = typed_in(r#"<a:bodyPr vert="vert"/>"#, xfrm, "", "");
        assert!(!mirrored(&v.paint(&mut host, 0).items), "{xfrm}");
        // In a flipped group too.
        v.end_edit();
        v.insert_text_box();
        v.insert_text("c");
        v.select_frames(vec![2, 3]);
        v.group(&mut host);
        v.flip(&mut host, true);
        assert!(!mirrored(&v.paint(&mut host, 0).items), "{xfrm} in a flipped group");
    }
    let (mut v, _) = typed_in(r#"<a:bodyPr vert="eaVert"/>"#, "", "", "\u{7E26}\u{30FC}");
    let json = serde_json::to_string(&v.paint(&mut host, 0).items).unwrap();
    assert!(json.contains(r#""rot":270.0,"items":[{"t":"text""#) && json.contains("\"text\":\"\u{30FC}\""), "{json}");
}

/// A box's middle and its corners on the slide, for a frame in groups: `path` names them, outermost
/// first, and then the frame.
fn corners(v: &SlidesView, path: &[u32]) -> Vec<(f64, f64)> {
    let (mut frames, mut map, mut groups) = (&v.slides()[0].frames, draw::Map::IDENTITY, Vec::new());
    for (i, id) in path.iter().enumerate() {
        let f = frames.iter().find(|f| f.id == *id).unwrap();
        let x = f.shape.xfrm.as_ref().unwrap();
        if i + 1 == path.len() {
            let b = super::commands::in_groups(map.apply(Boxed::of(x)), &groups);
            return [(0.5, 0.5), (0.0, 0.0), (1.0, 0.0), (0.0, 1.0)].map(|(x, y)| b.point(x, y)).to_vec();
        }
        groups.push(map.apply(Boxed::of(x)));
        map = map.child(x);
        let FrameContent::Group { frames: kids } = &f.content else { panic!() };
        frames = kids;
    }
    unreachable!()
}

fn near(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a.0 - b.0).abs() < 0.001 && (a.1 - b.1).abs() < 0.001)
}

/// A slide with a text box that fits its text (id 11) beside a shape (12), in a group (20) placed as
/// `inner` says, which is in another (30) with a shape (13), placed as `outer` says.
fn grouped(outer: &str, inner: &str, box_: &str, body: &str) -> SlidesView {
    let sp = |id: u32, xfrm: &str, text: &str| {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="s{id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{xfrm}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>{text}</p:sp>"#
        )
    };
    let group = |id: u32, xfrm: &str, inside: &str| {
        format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="g{id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>{xfrm}</p:grpSpPr>{inside}</p:grpSp>"#
        )
    };
    let text = format!("<p:txBody><a:bodyPr {body}><a:spAutoFit/></a:bodyPr><a:p><a:r><a:t>ab</a:t></a:r></a:p></p:txBody>");
    let shape = |id: u32, x: i64, y: i64| {
        sp(id, &format!(r#"<a:xfrm rot="4200000"><a:off x="{x}" y="{y}"/><a:ext cx="600000" cy="900000"/></a:xfrm>"#), "")
    };
    let inside = sp(11, &format!(r#"<a:xfrm{box_}><a:off x="1000000" y="1000000"/><a:ext cx="2000000" cy="400000"/></a:xfrm>"#), &text)
        + &shape(12, 3_400_000, 900_000);
    let bytes = text_box("<a:p/>");
    let xml = slide_xml(&bytes, 0);
    let tree = group(30, outer, &(group(20, inner, &inside) + &shape(13, 5_000_000, 200_000)));
    SlidesView::open(&slide_with(&bytes, &[("</p:spTree>", &format!("{tree}</p:spTree>"))])).unwrap_or_else(|e| panic!("{e} {xml}"))
}

#[test]
fn a_box_that_fits_its_text_grows_in_a_group_and_nothing_else_moves() {
    let place = |attrs: &str, [x, y, w, h]: [i64; 4], [cx, cy, cw, ch]: [i64; 4]| {
        format!(
            r#"<a:xfrm{attrs}><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{cx}" y="{cy}"/><a:chExt cx="{cw}" cy="{ch}"/></a:xfrm>"#
        )
    };
    // The same size inside and out, and scaled unevenly.
    let around_inner = [1_000_000, 1_000_000, 3_000_000, 1_200_000];
    let plain = [1_000_000, 1_000_000, 3_000_000, 1_200_000];
    let scaled = [1_500_000, 700_000, 4_500_000, 900_000];
    let mut host = FixedMeasurer::default();
    let text = "word ".repeat(30);
    for outer in ["", r#" rot="1800000""#, r#" flipH="1""#, r#" rot="19800000" flipV="1""#] {
        for (size, inner) in [
            (plain, ""),
            (scaled, ""),
            (scaled, r#" rot="5400000""#),
            (plain, r#" rot="2700000" flipH="1""#),
            (scaled, r#" flipH="1" flipV="1""#),
        ] {
            for (own, body, stays) in
                [("", "", 0.0), ("", r#"anchor="b""#, 1.0), (r#" rot="900000""#, r#"anchor="ctr""#, 0.5), (r#" rot="5400000""#, "", 0.0)]
            {
                let what = format!("{outer} | {inner} {size:?} | {own} {body}");
                let mut v = grouped(
                    &place(outer, [600_000, 500_000, 6_000_000, 3_000_000], [900_000, 100_000, 5_000_000, 2_500_000]),
                    &place(inner, size, around_inner),
                    own,
                    body,
                );
                let before = v.slides()[0].clone();
                let (box_was, beside, above) = (corners(&v, &[30, 20, 11]), corners(&v, &[30, 20, 12]), corners(&v, &[30, 13]));
                assert!(v.replace_text(11, Pos::new(Path::top(0), 0), Pos::new(Path::top(0), 2), &text));
                v.fit_text(&mut host);
                let (box_is, xfrm) = (corners(&v, &[30, 20, 11]), v.frame(11).unwrap().shape.xfrm.clone().unwrap());
                assert!(xfrm.height.0 > 500_000, "{what}: {xfrm:?}");
                assert!(near(&corners(&v, &[30, 20, 12]), &beside) && near(&corners(&v, &[30, 13]), &above), "{what}: another shape moved");
                // Where its text is anchored to, halfway along that edge, is where it was. A group
                // that turns its text upside down turns the edge with it.
                let edge = |c: &[(f64, f64)], y: f64| (c[2].0 - c[1].0) / 2.0 + c[1].0 + (c[3].0 - c[1].0) * y;
                let edge_y = |c: &[(f64, f64)], y: f64| (c[2].1 - c[1].1) / 2.0 + c[1].1 + (c[3].1 - c[1].1) * y;
                let (x, y) = (edge(&box_is, stays) - edge(&box_was, stays), edge_y(&box_is, stays) - edge_y(&box_was, stays));
                assert!(x.abs() < 0.001 && y.abs() < 0.001, "{what}: its edge moved by {x} {y}");
                // Each group is around what's in it, one lying on its side as it lies.
                for (group, kids) in [(20, [11, 12]), (30, [20, 13])] {
                    let boxes = kids.map(|k| {
                        let x = v.frame(k).unwrap().shape.xfrm.clone().unwrap();
                        let on_side = (45.0..135.0).contains(&(x.rotation.degrees() % 180.0));
                        let (w, h) = if on_side { (x.height.0, x.width.0) } else { (x.width.0, x.height.0) };
                        let (cx, cy) = (2 * x.x.0 + x.width.0, 2 * x.y.0 + x.height.0);
                        [cx - w, cy - h, cx + w, cy + h].map(|v| v as f64 / 2.0)
                    });
                    let [a, b] = boxes;
                    let (x, y, w, h) = v.frame(group).unwrap().shape.xfrm.as_ref().unwrap().child.unwrap();
                    let is = [x.0, y.0, x.0 + w.0, y.0 + h.0].map(|v| v as f64);
                    let should = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
                    assert!(is.iter().zip(should).all(|(i, s)| (i - s).abs() <= 1.0), "{what}: {group} {is:?} {should:?}");
                }
                // It opens again as it is, and one undo takes everything back.
                let saved = SlidesView::open(&v.save().unwrap()).unwrap();
                for id in [11, 12, 13, 20, 30] {
                    assert_eq!(saved.frame(id).unwrap().shape.xfrm, v.frame(id).unwrap().shape.xfrm, "{what}: {id}");
                }
                assert!(v.undo() && !v.can_undo(), "{what}");
                assert_eq!(v.slides()[0], before, "{what}");
                assert!(v.redo());
                assert!(near(&corners(&v, &[30, 20, 11]), &box_is), "{what}");
            }
        }
    }
}

#[test]
fn a_box_in_a_group_is_as_high_as_one_on_its_own() {
    let mut host = FixedMeasurer::default();
    let same = |[x, y, w, h]: [i64; 4]| {
        format!(
            r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/></a:xfrm>"#
        )
    };
    let all = [1_000_000, 200_000, 4_600_000, 1_600_000];
    let mut v = grouped(&same(all), &same(all), "", "");
    // Opened, and with something else changed, everything keeps its size.
    let was = v.frame(11).unwrap().shape.xfrm.clone();
    v.fit_text(&mut host);
    v.move_frames(&mut host, &[30], 8.0, 0.0);
    v.fit_text(&mut host);
    assert_eq!(v.frame(11).unwrap().shape.xfrm, was);
    // One line of 18 pt text, two lines, and back.
    let height = |v: &SlidesView| v.frame(11).unwrap().shape.xfrm.as_ref().unwrap().height.0;
    let put = |v: &mut SlidesView, host: &mut FixedMeasurer, from: u32, to: u32, s: &str| {
        assert!(v.replace_text(11, Pos::new(Path::top(0), from), Pos::new(Path::top(0), to), s));
        v.fit_text(host);
        height(v)
    };
    assert!((put(&mut v, &mut host, 2, 2, "c") - 369_332).abs() < 60);
    assert!((put(&mut v, &mut host, 3, 3, " and more words than fit") - 646_331).abs() < 60);
    assert!((put(&mut v, &mut host, 3, 27, "") - 369_332).abs() < 60);
    // Made half as wide, the group has its boxes' text wrap again.
    put(&mut v, &mut host, 3, 3, " and more words than fit");
    let g = Boxed::of(v.frame(30).unwrap().shape.xfrm.as_ref().unwrap());
    v.set_box(&mut host, 30, Boxed { w: g.w / 2.0, ..g });
    v.fit_text(&mut host);
    assert!(height(&v) > 900_000, "{}", height(&v));
}

#[test]
fn a_box_with_columns_is_as_high_as_its_text_needs() {
    let line = 369_332.0 / 9525.0 - 9.6;
    let paras = |n: usize| "x\n".repeat(n);
    let high = |body: &str, n: usize| {
        let mut host = FixedMeasurer::default();
        let (mut v, _) = typed_in(&format!("<a:bodyPr {body}><a:spAutoFit/></a:bodyPr>"), "", "", "c");
        for _ in paras(n - 1).lines() {
            v.enter();
            v.insert_text("x");
            v.fit_text(&mut host);
        }
        let b = Boxed::of(v.frame(2).unwrap().shape.xfrm.as_ref().unwrap());
        // As it's drawn, no text is past the box.
        let (flow, _, y, _) = v.edit_flow(&mut host, 2).unwrap();
        assert!(y + flow.height() <= b.h + 0.01, "{body} {n}: {} in {}", flow.height(), b.h);
        ((b.h - 9.6) / line).round()
    };
    // Six lines are three in each of two columns, seven are four and three.
    assert_eq!([1, 2, 3, 6, 7].map(|n| high(r#"numCol="2""#, n)), [1.0, 1.0, 2.0, 3.0, 4.0], "two");
    assert_eq!([1, 3, 4, 9, 10].map(|n| high(r#"numCol="3" spcCol="180000""#, n)), [1.0, 1.0, 2.0, 3.0, 4.0], "three");
    // Text that doesn't wrap has no columns.
    assert_eq!(high(r#"numCol="2" wrap="none""#, 4), 4.0);
}

fn slide_xml(bytes: &[u8], index: usize) -> String {
    let v = SlidesView::open(bytes).unwrap();
    let part = v.slides()[index].part.clone().unwrap();
    let pkg = office_core::opc::Package::read(bytes).unwrap();
    String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap()
}

#[test]
fn duplicating_an_imported_slide_keeps_its_notes() {
    let mut v = SlidesView::open(&imported_deck()).unwrap();
    assert_eq!(v.slide_infos()[0].notes, "Remember the demo");
    v.duplicate_slides(&[0]);
    assert_eq!(v.slides().len(), 3);
    assert_eq!(v.slide_infos()[1].notes, "Remember the demo");
    // The copy's notes are its own.
    v.set_notes(1, "Copy notes");
    assert_eq!(v.slide_infos()[0].notes, "Remember the demo");
    let back = SlidesView::open(&v.save().unwrap()).unwrap();
    let notes: Vec<String> = back.slide_infos().into_iter().map(|s| s.notes).collect();
    assert_eq!(notes, vec!["Remember the demo", "Copy notes", ""]);
    v.undo();
    v.undo();
    assert_eq!(v.slides().len(), 2);
    v.redo();
    assert_eq!(v.slide_infos()[1].notes, "Remember the demo");
}

#[test]
fn duplicated_notes_stay_with_their_copies() {
    // A copy without notes comes before one with them, and must not take its name.
    let mut v = SlidesView::open(&imported_deck()).unwrap();
    v.move_slide(1, 0);
    v.duplicate_slides(&[0, 1]);
    let notes = |v: &SlidesView| v.slide_infos().into_iter().map(|s| s.notes).collect::<Vec<_>>();
    assert_eq!(notes(&v), vec!["", "Remember the demo", "", "Remember the demo"]);
    let back = SlidesView::open(&v.save().unwrap()).unwrap();
    assert_eq!(notes(&back), notes(&v));
}

#[test]
fn a_new_slide_does_not_take_a_deleted_copys_notes() {
    let mut v = SlidesView::open(&imported_deck()).unwrap();
    v.duplicate_slides(&[0]);
    v.delete_slides(&[1]);
    v.add_slide(1, None);
    assert_eq!(v.slide_infos()[2].notes, "");
    let back = SlidesView::open(&v.save().unwrap()).unwrap();
    assert_eq!(back.slide_infos()[2].notes, "");
    v.undo();
    v.undo();
    assert_eq!(v.slide_infos()[1].notes, "Remember the demo");
}

#[test]
fn a_new_slide_saved_under_a_deleted_copys_name_has_no_notes() {
    let mut v = SlidesView::open(&imported_deck()).unwrap();
    v.duplicate_slides(&[0]);
    v.delete_slides(&[1]);
    v.add_slide(1, None);
    // The blank slide's copy is unnamed, so saving gives it the first free part name.
    v.duplicate_slides(&[2]);
    assert_eq!(v.slide_infos()[3].notes, "");
    let back = SlidesView::open(&v.save().unwrap()).unwrap();
    let notes: Vec<String> = back.slide_infos().into_iter().map(|s| s.notes).collect();
    assert_eq!(notes, vec!["Remember the demo", "", "", ""]);
}

#[test]
fn a_duplicated_link_in_notes_points_at_its_url() {
    let mut pkg = office_core::opc::Package::read(&imported_deck()).unwrap();
    let notes_of = |pkg: &office_core::opc::Package, slide: &str| pkg.related(slide, "notesSlide").unwrap()[0].1.clone();
    let notes = notes_of(&pkg, "ppt/slides/slide1.xml");
    let rid = pkg.relate_external(&notes, "hyperlink", "https://example.com/demo").unwrap();
    let xml = String::from_utf8(pkg.part(&notes).unwrap().to_vec()).unwrap();
    let link = format!(
        r#"<a:r><a:rPr lang="en-US"><a:hlinkClick r:id="{rid}"/><a:hlinkMouseOver r:id="{rid}"/></a:rPr><a:t> link</a:t></a:r><a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum"><a:rPr lang="en-US"><a:hlinkClick r:id="{rid}"/></a:rPr><a:t>7</a:t></a:fld></a:p><a:p><a:pPr><a:buBlip><a:blip r:embed="{rid}"/></a:buBlip></a:pPr><a:r><a:t>Pic</a:t></a:r>"#
    );
    assert!(xml.contains("Remember the demo</a:t></a:r>"), "{xml}");
    pkg.replace(&notes, xml.replace("Remember the demo</a:t></a:r>", &format!("Remember the demo</a:t></a:r>{link}")).into_bytes())
        .unwrap();

    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.duplicate_slides(&[0]);
    let saved = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let copy = SlidesView::open(&saved.to_bytes().unwrap()).unwrap().slides()[1].part.clone().unwrap();
    let notes = notes_of(&saved, &copy);
    let xml = String::from_utf8(saved.part(&notes).unwrap().to_vec()).unwrap();
    let rid = xml.split("hlinkClick r:id=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or_else(|| panic!("{xml}"));
    let rels = saved.rels(&notes).unwrap();
    assert_eq!(rels.get(rid).map(|r| r.target.as_str()), Some("https://example.com/demo"));
    // Every relationship id the copy's notes use is its own, and the field's text stays.
    for id in xml.split("r:id=\"").skip(1).map(|r| r.split('"').next().unwrap()) {
        assert!(rels.get(id).is_some(), "{id} in {xml}");
    }
    assert!(xml.contains(">7</a:t></a:fld>"), "{xml}");
    assert!(xml.contains(">Pic<") && !xml.contains("buBlip"), "{xml}");
}

#[test]
fn pasting_an_imported_shape_keeps_its_outline_and_text_anchor() {
    let bytes = imported_deck();
    let mut source = SlidesView::open(&bytes).unwrap();
    let rounded = source.slides()[0].frames.iter().find(|f| f.name == "Rounded Rectangle 8").unwrap().id;
    source.sel.frames = vec![rounded];
    let clipboard = source.copy_frames();
    for same_deck in [true, false] {
        let mut target = if same_deck { SlidesView::open(&bytes).unwrap() } else { SlidesView::open(&deck(&[&[]])).unwrap() };
        let at = if same_deck { 1 } else { 0 };
        target.sel.active = at;
        assert!(target.paste_frames(&clipboard));
        let saved = target.save().unwrap();
        let xml = slide_xml(&saved, at);
        assert!(xml.contains("prst=\"roundRect\""), "{xml}");
        assert!(xml.contains("<a:lnRef idx=\"2\""), "outline: {xml}");
        assert!(xml.contains("anchor=\"ctr\""), "anchor: {xml}");
        assert!(xml.contains(">Rounded<"), "{xml}");
        assert!(!xml.contains("<a:lnRef idx=\"2\" xmlns"), "redeclared namespaces: {xml}");
    }
}

#[test]
fn an_embedded_object_shows_its_picture_from_the_vml_drawing() {
    use office_core::opc::Package;

    let slide = "ppt/slides/slide1.xml";
    let mut pkg = Package::read(&deck(&[&["Title"]])).unwrap();
    let vml = r##"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><v:shape id="_x0000_s1027" type="#_x0000_t75"><v:imagedata o:relid="rId9" o:title=""/></v:shape><v:shape id="Named" o:spid="_x0000_s1026" type="#_x0000_t75"><v:imagedata o:relid="rId1" o:title=""/></v:shape></xml>"##;
    let drawing = "ppt/drawings/vmlDrawing1.vml";
    pkg.put(drawing, vml.as_bytes().to_vec(), "application/vnd.openxmlformats-officedocument.vmlDrawing");
    pkg.put("ppt/media/preview.png", b"png".to_vec(), "image/png");
    assert_eq!(pkg.relate(drawing, "image", "ppt/media/preview.png").unwrap(), "rId1");
    pkg.relate(slide, "vmlDrawing", drawing).unwrap();
    let frame = |id: u32, spid: &str| {
        format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="Object"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="914400" y="2286000"/><a:ext cx="952500" cy="952500"/></p:xfrm><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/presentationml/2006/ole"><p:oleObj spid="{spid}" name="Worksheet" progId="Excel.Sheet.8"><p:embed/></p:oleObj></a:graphicData></a:graphic></p:graphicFrame>"#
        )
    };
    let xml = String::from_utf8(pkg.part(slide).unwrap().to_vec()).unwrap();
    let frames = frame(8, "_x0000_s1026") + &frame(9, "_x0000_s9999") + "</p:spTree>";
    pkg.replace(slide, xml.replacen("</p:spTree>", &frames, 1).into_bytes()).unwrap();

    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    let painted = v.paint(&mut FixedMeasurer::default(), 0);
    let inside = |frame: &str| match painted.items.iter().find(|i| matches!(i, Item::Group { id: Some(id), .. } if id == frame)) {
        Some(Item::Group { items, .. }) => &items[0],
        _ => panic!("{:?}", painted.items),
    };
    assert!(matches!(inside("8"), Item::Image { media, .. } if media == "ppt/media/preview.png"));
    // One whose shape isn't there still shows where it is.
    assert!(matches!(inside("9"), Item::Path { .. }));
}

fn deck_with_diagram(cached: bool) -> Vec<u8> {
    office_core::formats::diagram::test_diagram(&deck(&[&["Title"]]), "ppt/slides/slide1.xml", cached, |xml, data| {
        let frame = format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="Diagram 1"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="914400" y="2286000"/><a:ext cx="6096000" cy="3048000"/></p:xfrm><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{data}</a:graphic></p:graphicFrame></p:spTree>"#
        );
        xml.replacen("</p:spTree>", &frame, 1)
    })
}

#[test]
fn smartart_draws_its_cached_drawing() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck_with_diagram(true)).unwrap();
    let p = v.paint(&mut host, 0);
    assert_eq!(texts(&p.items), vec!["Title", "Cached"]);
    // The diagram's frame holds the cached shape, filled, scaled into the 640 x 320 px frame.
    let Some(Item::Group { items, x, w, .. }) = p.items.iter().find(|i| matches!(i, Item::Group { id: Some(id), .. } if id == "9")) else {
        panic!("{:?}", p.items)
    };
    assert_eq!((*x, *w), (96.0, 640.0));
    assert!(
        matches!(&items[0], Item::Group { w, items, .. } if (*w - 320.0).abs() < 0.01 && items.iter().any(|i| matches!(i, Item::Path { fill: Some(f), .. } if f == "#4472c4"))),
        "{items:?}"
    );
    // Its original parts are saved as they were.
    let saved = v.save().unwrap();
    assert!(office_core::opc::Package::read(&saved).unwrap().has("ppt/diagrams/drawing1.xml"));
}

#[test]
fn smartart_without_a_cached_drawing_shows_its_text() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck_with_diagram(false)).unwrap();
    let p = v.paint(&mut host, 0);
    assert_eq!(texts(&p.items), vec!["Title", "Plan", "Scope", "Build"]);
}

#[test]
fn duplicated_smartart_keeps_its_diagram() {
    use office_core::opc::Package;

    for with_notes in [false, true] {
        let mut view = SlidesView::open(&deck_with_diagram(true)).unwrap();
        if with_notes {
            crate::set_notes(&mut view.doc, 0, vec![Paragraph::text("Diagram notes")]);
        }
        let mut host = FixedMeasurer::default();
        view.duplicate_slides(&[0]);
        assert_eq!(texts(&view.paint(&mut host, 1).items), vec!["Title", "Cached"], "notes: {with_notes}");
        let bytes = view.save().unwrap();
        let mut reopened = SlidesView::open(&bytes).unwrap();
        assert_eq!(texts(&reopened.paint(&mut host, 1).items), vec!["Title", "Cached"], "notes: {with_notes}");
        let saved = Package::read(&bytes).unwrap();
        let duplicate = reopened.slides()[1].part.clone().unwrap();
        let data = saved.related(&duplicate, "diagramData").unwrap();
        assert_eq!(data.len(), 1, "notes: {with_notes}");
        // Deleting the original leaves the copy's diagram whole.
        view.delete_slides(&[0]);
        let mut reopened = SlidesView::open(&view.save().unwrap()).unwrap();
        assert_eq!(texts(&reopened.paint(&mut host, 0).items), vec!["Title", "Cached"], "notes: {with_notes}");
    }
}

fn filled_paths(items: &[Item], out: &mut Vec<String>) {
    for i in items {
        match i {
            Item::Path { fill: Some(fill), .. } => out.push(fill.clone()),
            Item::Group { items, .. } => filled_paths(items, out),
            _ => {}
        }
    }
}

#[test]
fn office_smartart_draws_its_cached_shapes() {
    // Apache POI's SmartArt.pptx: five theme-coloured boxes, and a copy recoloured with srgbClr.
    for bytes in [
        &include_bytes!("../../../office-core/src/formats/test_data/poi-SmartArt.pptx")[..],
        &include_bytes!("../../../office-core/src/formats/test_data/poi-SmartArt-srgb-valid.pptx")[..],
    ] {
        let mut host = FixedMeasurer::default();
        let mut v = SlidesView::open(bytes).unwrap();
        let mut fills = Vec::new();
        filled_paths(&v.paint(&mut host, 0).items, &mut fills);
        assert_eq!(fills, vec!["#4472c4"; 5]);
    }
}

#[test]
fn insert_shape_menu_presets_are_real_ooxml_presets() {
    // Inspector.tsx's Insert › Shape menu sends these names to `insert_shape`; an
    // unknown one is drawn as a rectangle by the draw.rs fallback and saved as-is.
    let inspector = include_str!("../../../../src/editors/pptx/Inspector.tsx");
    let kinds: Vec<&str> =
        inspector.lines().filter_map(|line| line.trim().strip_prefix("{ kind: '").and_then(|rest| rest.split('\'').next())).collect();
    assert!(kinds.len() >= 8, "expected the menu's preset list, found {kinds:?}");
    for kind in &kinds {
        assert!(office_engine::geometry::preset(kind, 200.0, 100.0, &[]).is_some(), "Insert › Shape kind '{kind}' is not a preset");
    }

    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    v.insert_shape("rightArrow");
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let slide = String::from_utf8(pkg.part("ppt/slides/slide1.xml").unwrap().to_vec()).unwrap();
    assert!(slide.contains("prst=\"rightArrow\""), "{slide}");
}

/// Each paragraph's text in a frame, and whether it has its own character bullet.
fn bulleted(v: &SlidesView, slide: usize, id: u32) -> Vec<(String, bool)> {
    use office_core::xml::ns;
    let f = v.slides()[slide].frames.iter().find(|f| f.id == id).expect("the frame is there");
    let FrameContent::Shape { text: Some(body), .. } = &f.content else { panic!("a text frame") };
    body.paragraphs
        .iter()
        .map(|p| {
            let bullet = p.origin.get().and_then(|o| o.child(ns::A, "pPr")).is_some_and(|pr| pr.child(ns::A, "buChar").is_some());
            (office_engine::text::flat(p).text, bullet)
        })
        .collect()
}

#[test]
fn enter_carries_a_bullet_on() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Hello"]])).unwrap();
    assert!(v.begin_edit(&mut host, 2, None));
    v.toggle_bullets("bullet");
    v.move_caret(&mut host, "end", false);
    v.enter();
    // The empty new paragraph shows its bullet while the caret is in it, as in PowerPoint.
    v.sync_caret();
    let bullets = |v: &mut SlidesView, host: &mut FixedMeasurer| texts(&v.paint(host, 0).items).iter().filter(|t| *t == "•").count();
    assert_eq!(bullets(&mut v, &mut host), 2);
    let revision = v.revisions()[0];
    let exported = v.paint_standalone(&mut host, 0);
    assert_eq!(texts(&exported.items).iter().filter(|t| *t == "•").count(), 1);
    assert_eq!(bullets(&mut v, &mut host), 2);
    assert_eq!(v.revisions()[0], revision);
    v.move_caret(&mut host, "up", false);
    v.sync_caret();
    assert_eq!(bullets(&mut v, &mut host), 1);
    assert!(v.revisions()[0] > revision, "the slide is redrawn when the caret leaves the empty paragraph");
    v.move_caret(&mut host, "down", false);
    v.insert_text("Next");
    assert_eq!(bulleted(&v, 0, 2), [("Hello".to_string(), true), ("Next".to_string(), true)]);
    let back = SlidesView::open(&v.save().unwrap()).unwrap();
    assert_eq!(bulleted(&back, 0, 2), [("Hello".to_string(), true), ("Next".to_string(), true)]);
}

#[test]
fn starter_bullets_are_real_bullets() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::blank();
    let starter = bulleted(&v, 1, 3);
    assert_eq!(starter.len(), 3);
    assert!(starter.iter().all(|(t, b)| *b && !t.starts_with('•')), "{starter:?}");
    v.set_active(1);
    assert!(v.begin_edit(&mut host, 3, None));
    v.move_caret(&mut host, "end", false);
    v.enter();
    v.insert_text("Fourth point");
    assert_eq!(bulleted(&v, 1, 3)[3], ("Fourth point".to_string(), true));

    v.add_template(1, "titleAndContent");
    let content = v.slides()[2].frames.iter().find(|f| f.name == "Content").unwrap().id;
    let points = bulleted(&v, 2, content);
    assert_eq!(points.len(), 3);
    assert!(points.iter().all(|(t, b)| *b && !t.starts_with('•')), "{points:?}");
}

#[test]
fn enter_turns_typed_bullets_into_real_ones() {
    let mut host = FixedMeasurer::default();
    let mut doc = Document::new(Kind::Slides);
    let paras = ["• Apple will appeal", "• The market is too small", "Not a point"].map(Paragraph::text).to_vec();
    let xf = Xfrm {
        x: Emu::from_inches(1.0),
        y: Emu::from_inches(1.0),
        width: Emu::from_inches(6.0),
        height: Emu::from_inches(3.0),
        ..Default::default()
    };
    doc.body = Body::Slides {
        size: Default::default(),
        slides: vec![Slide { frames: vec![Frame::text_box(2, xf, paras)], ..Default::default() }],
    };
    let mut v = SlidesView::open(&Compiler::new().with_layer(Decks).write(&doc, Kind::Slides).unwrap()).unwrap();

    assert!(v.begin_edit(&mut host, 2, None));
    v.move_caret(&mut host, "start", false);
    v.move_caret(&mut host, "down", false);
    v.move_caret(&mut host, "lineEnd", false);
    v.enter();
    v.insert_text("Bad for privacy");
    let s = |t: &str, b: bool| (t.to_string(), b);
    assert_eq!(
        bulleted(&v, 0, 2),
        [s("Apple will appeal", true), s("The market is too small", true), s("Bad for privacy", true), s("Not a point", false)]
    );
    // One undo step puts the typed bullets back.
    v.undo();
    v.undo();
    assert_eq!(bulleted(&v, 0, 2)[0], s("• Apple will appeal", false));
}

#[test]
fn cropping_a_picture_without_moving_its_frame_is_a_change() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    let id = v.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 200.0, 100.0, "Wide");
    let el = v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).unwrap();
    // The frame stays where it is: only the part of the picture it shows changes.
    let to = Boxed { x: el.x, y: el.y, w: el.width, h: el.height, ..Default::default() };
    v.crop_picture(id, [0.25, 0.0, 0.25, 0.0], to);
    let el = v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).unwrap();
    assert_eq!(el.crop, Some([0.25, 0.0, 0.25, 0.0]));
    let back = SlidesView::open(&v.save().unwrap()).unwrap().elements(&mut host, 0);
    assert_eq!(back.iter().find(|e| e.kind == "image").and_then(|e| e.crop), Some([0.25, 0.0, 0.25, 0.0]));
    assert!(v.undo());
    let el = v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).unwrap();
    assert!(el.crop.is_none_or(|c| c == [0.0; 4]), "undo takes the crop back: {:?}", el.crop);
}

#[test]
fn linked_excel_table_and_image_round_trip_update_and_unlink() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    let tbl_tag = format!("{EXCEL_LINK_PREFIX}s-tbl-1");
    let rows1 = vec![vec![
        LinkedCell { text: "Rev".into(), bold: true, ..Default::default() },
        LinkedCell { text: "42".into(), ..Default::default() },
    ]];
    let tid = v.insert_linked_table(&tbl_tag, &rows1, "Sheet1!A1:B1");
    let els = v.elements(&mut host, 0);
    assert_eq!(els.iter().find(|e| e.id == tid.to_string()).and_then(|e| e.link_tag.as_deref()), Some(tbl_tag.as_str()));

    let rows2 = vec![vec![
        LinkedCell { text: "Rev".into(), bold: true, ..Default::default() },
        LinkedCell { text: "99".into(), ..Default::default() },
    ]];
    assert!(v.update_linked_table(&tbl_tag, &rows2));

    let img_tag = format!("{EXCEL_LINK_PREFIX}s-chart-1");
    let iid = v.insert_linked_image(&img_tag, CLIPBOARD_PNG.to_vec(), "image/png", 300.0, 200.0, "Chart 1");
    assert!(v.update_linked_image(&img_tag, CLIPBOARD_PNG.to_vec(), "image/png"));
    assert_eq!(
        v.elements(&mut host, 0).iter().find(|e| e.id == iid.to_string()).and_then(|e| e.link_tag.as_deref()),
        Some(img_tag.as_str())
    );

    let saved = v.save().unwrap();
    let mut reopened = SlidesView::open(&saved).unwrap();
    let tags: Vec<String> = reopened.linked_tags().into_iter().map(|(_, _, t)| t).collect();
    assert!(tags.contains(&tbl_tag), "slide table tag survives save/reload: {tags:?}");
    assert!(tags.contains(&img_tag), "slide chart tag survives save/reload: {tags:?}");

    assert!(reopened.clear_link_tag(&tbl_tag));
    assert!(!reopened.linked_tags().iter().any(|(_, _, t)| t == &tbl_tag));
}

#[test]
fn an_edited_picture_replaces_the_old_one_in_one_undoable_step() {
    let mut v = SlidesView::open(&deck(&[&[], &[]])).unwrap();
    let id = v.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 200.0, 100.0, "Photo");
    let frame = |v: &SlidesView| {
        let f = super::find_frame(&v.slides()[0].frames, id).expect("the frame is there").clone();
        let FrameContent::Picture { image } = &f.content else { panic!("a picture") };
        (image.media.clone(), f.shape.xfrm.clone().expect("placed"))
    };
    let (media, _) = frame(&v);
    v.crop_picture(id, [0.0, 0.0, 0.5, 0.0], Boxed { x: 10.0, y: 10.0, w: 100.0, h: 100.0, ..Default::default() });

    let edited = v.replace_media(&media, CLIPBOARD_PNG.to_vec(), "image/png", None).expect("the picture was found");
    let (now, xfrm) = frame(&v);
    assert_eq!(now, edited);
    assert!(
        v.slides()[0].frames.iter().any(|f| f
            .origin
            .get()
            .and_then(office_core::formats::dml::read_src_rect)
            .is_some_and(|c| c.iter().any(|x| *x != 0.0))),
        "the crop stays"
    );

    v.replace_media(&edited, CLIPBOARD_PNG.to_vec(), "image/png", Some(2.0)).expect("found again by its new id");
    let (_, reshaped) = frame(&v);
    assert_eq!((reshaped.width, reshaped.height.0), (xfrm.width, xfrm.width.0 * 2));
    assert!(
        !v.slides()[0].frames.iter().any(|f| f
            .origin
            .get()
            .and_then(office_core::formats::dml::read_src_rect)
            .is_some_and(|c| c.iter().any(|x| *x != 0.0))),
        "the crop goes"
    );

    assert!(v.undo());
    assert_eq!(frame(&v).0, edited);
    assert!(v.undo());
    assert_eq!(frame(&v).0, media);
    assert!(v.replace_media("ppt/media/missing.png", vec![1], "image/png", None).is_none());
}

#[test]
fn inline_latex_math_insert_update_undo_and_round_trip() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    let tag1 = format!("{LATEX_MATH_PREFIX}{{\"v\":1,\"latex\":\"a^2+b^2=c^2\",\"display\":true,\"fontSizePt\":28,\"color\":\"#000000\",\"w\":160,\"h\":48}}");
    let omml1 = r#"<m:oMathPara xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:oMath><m:r><m:t>a^2+b^2=c^2</m:t></m:r></m:oMath></m:oMathPara>"#;
    let id = v.insert_math(&tag1, omml1, "a²+b²=c²", 160.0, 48.0);
    assert_ne!(id, 0);
    let el1 = v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).unwrap();
    assert_eq!(el1.math_tag.as_deref(), Some(tag1.as_str()));
    assert_eq!(el1.name, "Equation");
    // Raw text editing must not overwrite a native Office Math frame.
    assert!(!v.begin_edit(&mut host, id, None));

    let tag2 = format!(
        "{LATEX_MATH_PREFIX}{{\"v\":1,\"latex\":\"\\\\int_0^1 x^2 dx\",\"display\":true,\"fontSizePt\":32,\"color\":\"#FFFFFF\",\"w\":200,\"h\":64}}"
    );
    let omml2 = r#"<m:oMathPara xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:oMath><m:nary><m:naryPr><m:chr m:val="∫"/></m:naryPr><m:sub><m:r><m:t>0</m:t></m:r></m:sub><m:sup><m:r><m:t>1</m:t></m:r></m:sup><m:e><m:r><m:t>x^2 dx</m:t></m:r></m:e></m:nary></m:oMath></m:oMathPara>"#;
    assert!(v.update_math(id, &tag2, omml2, "∫₀¹ x² dx", 200.0, 64.0));
    let el2 = v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).unwrap();
    assert_eq!(el2.math_tag.as_deref(), Some(tag2.as_str()));
    assert!((el2.width - 200.0).abs() < 1.0);

    // Undo / redo round trip.
    assert!(v.undo());
    assert_eq!(v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).and_then(|e| e.math_tag), Some(tag1));
    assert!(v.redo());
    assert_eq!(v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).and_then(|e| e.math_tag), Some(tag2.clone()));

    // Save writes real PowerPoint Office Math (<a14:m><m:oMathPara><m:oMath>) with zero PNG pictures,
    // and reopen preserves the math tag in p:cNvPr/@descr.
    let saved = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&saved).unwrap();
    let slide_xml = String::from_utf8(pkg.part("ppt/slides/slide1.xml").unwrap().to_vec()).unwrap();
    assert!(slide_xml.contains("<mc:AlternateContent"), "saved pptx should wrap equation in mc:AlternateContent: {slide_xml}");
    assert!(
        slide_xml.contains(r#"<mc:Choice Requires="a14" xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main""#),
        "mc:Choice must declare xmlns:a14 in scope for Requires=\"a14\": {slide_xml}"
    );
    assert!(slide_xml.contains("<a14:m"), "saved pptx should contain native PowerPoint a14:m: {slide_xml}");
    assert!(slide_xml.contains("<m:oMathPara"), "saved pptx should contain m:oMathPara: {slide_xml}");
    assert!(slide_xml.contains("<m:nary>"), "saved pptx should contain m:nary: {slide_xml}");
    assert!(pkg.part("ppt/media/image1.png").is_err(), "equations must not be saved as PNG pictures");

    let mut reopened = SlidesView::open(&saved).unwrap();
    let el3 = reopened.elements(&mut host, 0).into_iter().find(|e| e.math_tag.is_some()).unwrap();
    assert_eq!(el3.math_tag.as_deref(), Some(tag2.as_str()));
}

#[test]
fn linked_excel_placement_avoids_title_and_subtitle_overlap() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::blank();
    let (_, slide_h) = v.size();
    let rows = vec![
        vec![LinkedCell { text: "Item".into(), bold: true, ..Default::default() }, LinkedCell { text: "Val".into(), ..Default::default() }],
        vec![LinkedCell { text: "A".into(), ..Default::default() }, LinkedCell { text: "100".into(), ..Default::default() }],
        vec![LinkedCell { text: "Total".into(), ..Default::default() }, LinkedCell { text: "200".into(), ..Default::default() }],
    ];

    for slide_idx in [0usize, 1usize] {
        v.sel.active = slide_idx;
        let tbl_tag = format!("{EXCEL_LINK_PREFIX}tbl-{slide_idx}");
        let img_tag = format!("{EXCEL_LINK_PREFIX}img-{slide_idx}");
        let tid = v.insert_linked_table(&tbl_tag, &rows, "Sheet1!A1:B3");
        let iid = v.insert_linked_image(&img_tag, CLIPBOARD_PNG.to_vec(), "image/png", 600.0, 360.0, "Chart 1");

        let els = v.elements(&mut host, slide_idx);
        let tbl = els.iter().find(|e| e.id == tid.to_string()).unwrap();
        let img = els.iter().find(|e| e.id == iid.to_string()).unwrap();
        let headers: Vec<_> = els.iter().filter(|e| matches!(e.name.trim().to_ascii_lowercase().as_str(), "title" | "subtitle")).collect();
        assert!(!headers.is_empty(), "slide {slide_idx} should have header frames");

        for h in &headers {
            let h_top = h.y;
            let h_bot = h.y + h.height;
            assert!(
                tbl.y + tbl.height <= h_top || tbl.y >= h_bot,
                "slide {slide_idx}: linked table ({}..{}) overlaps {} ({}..{})",
                tbl.y,
                tbl.y + tbl.height,
                h.name,
                h_top,
                h_bot
            );
            assert!(
                img.y + img.height <= h_top || img.y >= h_bot,
                "slide {slide_idx}: linked chart ({}..{}) overlaps {} ({}..{})",
                img.y,
                img.y + img.height,
                h.name,
                h_top,
                h_bot
            );
        }
        assert!(
            tbl.y + tbl.height <= img.y || img.y + img.height <= tbl.y,
            "slide {slide_idx}: linked table ({}..{}) overlaps linked chart ({}..{})",
            tbl.y,
            tbl.y + tbl.height,
            img.y,
            img.y + img.height
        );
        assert!(tbl.y >= 0.0 && tbl.y + tbl.height <= slide_h + 0.5, "slide {slide_idx}: table within bounds");
        assert!(img.y >= 0.0 && img.y + img.height <= slide_h + 0.5, "slide {slide_idx}: chart within bounds");
    }

    // Tall table (30 rows) on a title slide must stay within slide bounds on insert and refresh.
    let mut v_tall = SlidesView::blank();
    let tall_tag = format!("{EXCEL_LINK_PREFIX}tall");
    let tall_rows: Vec<Vec<LinkedCell>> = (0..30)
        .map(|i| {
            vec![LinkedCell { text: format!("R{i}"), ..Default::default() }, LinkedCell { text: format!("{i}"), ..Default::default() }]
        })
        .collect();
    let tid = v_tall.insert_linked_table(&tall_tag, &tall_rows, "Sheet1!A1:B30");
    let els = v_tall.elements(&mut host, 0);
    let tbl = els.iter().find(|e| e.id == tid.to_string()).unwrap();
    assert!(
        tbl.y >= 0.0 && tbl.y + tbl.height <= slide_h + 0.5,
        "tall table overflows slide: {}..{} > {slide_h}",
        tbl.y,
        tbl.y + tbl.height
    );
    assert!(v_tall.update_linked_table(&tall_tag, &tall_rows));
    let els_after = v_tall.elements(&mut host, 0);
    let tbl_after = els_after.iter().find(|e| e.id == tid.to_string()).unwrap();
    assert!(
        tbl_after.y >= 0.0 && tbl_after.y + tbl_after.height <= slide_h + 0.5,
        "tall table overflows slide after refresh: {}..{} > {slide_h}",
        tbl_after.y,
        tbl_after.y + tbl_after.height
    );
}

#[test]
fn content_edits_bump_rev_ver_without_bumping_slides_meta_ver() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["One"], &["Two"], &["Three"]])).unwrap();
    let [_, _, meta0, _, rev0] = v.versions();
    let revs0 = v.revisions().to_vec();

    // Typing on slide 0 bumps only slides_rev_ver and slide 0's revision, not slides_meta_ver.
    assert!(v.begin_edit(&mut host, 2, None));
    v.insert_text(" edited");
    let [_, _, meta1, _, rev1] = v.versions();
    assert_eq!(meta1, meta0, "plain text edit must not invalidate full slide metadata");
    assert!(rev1 > rev0, "plain text edit must bump slides_rev_ver");
    assert_ne!(v.revisions()[0], revs0[0]);
    assert_eq!(v.revisions()[1..], revs0[1..]);

    // Moving a frame on slide 0 also leaves slides_meta_ver untouched.
    v.end_edit();
    v.move_frames(&mut host, &[2], 20.0, 10.0);
    let [_, _, meta2, _, rev2] = v.versions();
    assert_eq!(meta2, meta0, "moving a frame must not invalidate full slide metadata");
    assert!(rev2 > rev1);

    // Notes, transitions, hidden, and structural changes DO bump slides_meta_ver.
    v.set_notes(0, "Speaker note");
    let [_, _, meta3, _, _] = v.versions();
    assert!(meta3 > meta2);

    v.toggle_hidden(&[1]);
    let [_, _, meta4, _, _] = v.versions();
    assert!(meta4 > meta3);

    v.set_transition(
        &[0],
        Some(crate::Transition { kind: "fade".into(), direction: None, duration_ms: Some(500), on_click: true, after_ms: None }),
    );
    let [_, _, meta5, _, _] = v.versions();
    assert!(meta5 > meta4);
}

#[test]
fn granular_structural_undo_redo_preserves_untouched_revisions() {
    let mut v = SlidesView::open(&deck(&[&["A"], &["B"], &["C"], &["D"]])).unwrap();
    let texts = |v: &SlidesView| -> Vec<String> {
        v.slides().iter().map(|s| s.frames.iter().flat_map(|f| f.paragraphs()).map(|p| p.plain_text()).collect::<String>()).collect()
    };

    // Move slide 0 -> 2: revisions move with slides and untouched slides keep their revisions.
    let revs_before = v.revisions().to_vec();
    v.move_slide(0, 2);
    assert_eq!(texts(&v), ["B", "C", "A", "D"]);
    assert_eq!(v.revisions(), [revs_before[1], revs_before[2], revs_before[0], revs_before[3]]);
    assert!(v.undo());
    assert_eq!(texts(&v), ["A", "B", "C", "D"]);
    assert_eq!(v.revisions(), revs_before.as_slice(), "undo of move_slide must not touch_all");
    assert!(v.redo());
    assert_eq!(texts(&v), ["B", "C", "A", "D"]);
    assert!(v.undo());

    // Add slide, undo, redo.
    let rev_d = v.revisions()[3];
    v.add_slide(1, None);
    assert_eq!(v.slides().len(), 5);
    assert_eq!(v.revisions()[4], rev_d);
    assert!(v.undo());
    assert_eq!(texts(&v), ["A", "B", "C", "D"]);
    assert_eq!(v.revisions()[3], rev_d, "undo of add_slide must keep untouched slide revisions");
    assert!(v.redo());
    assert_eq!(v.slides().len(), 5);
    assert!(v.undo());

    // Multi-delete non-contiguous slides [1, 3], undo, redo.
    let rev_a = v.revisions()[0];
    let rev_c = v.revisions()[2];
    v.delete_slides(&[1, 3]);
    assert_eq!(texts(&v), ["A", "C"]);
    assert_eq!(v.revisions()[0], rev_a);
    assert_eq!(v.revisions()[1], rev_c);
    assert!(v.undo());
    assert_eq!(texts(&v), ["A", "B", "C", "D"]);
    assert_eq!(v.revisions()[0], rev_a);
    assert_eq!(v.revisions()[2], rev_c);
    assert!(v.redo());
    assert_eq!(texts(&v), ["A", "C"]);
    assert!(v.undo());

    // Toggle hidden, undo, redo.
    let rev_b = v.revisions()[1];
    v.toggle_hidden(&[0, 2]);
    assert!(v.slides()[0].hidden && !v.slides()[1].hidden && v.slides()[2].hidden);
    assert_eq!(v.revisions()[1], rev_b);
    assert!(v.undo());
    assert!(!v.slides()[0].hidden && !v.slides()[2].hidden);
    assert_eq!(v.revisions()[1], rev_b);

    // Deleting ALL slides leaves a blank fallback; undo restores all 4 slides; redo leaves fallback.
    v.delete_slides(&[0, 1, 2, 3]);
    assert_eq!(v.slides().len(), 1);
    assert!(v.undo());
    assert_eq!(texts(&v), ["A", "B", "C", "D"]);
    assert!(v.redo());
    assert_eq!(v.slides().len(), 1);
}

/// Fails unless every `p:pic` in the deck's slides has its children in schema order (CT_Picture,
/// CT_PictureNonVisual and CT_BlipFillProperties in ECMA-376 part 1), which PowerPoint enforces.
fn assert_pictures_in_schema_order(bytes: &[u8]) {
    use office_core::opc::Package;
    use office_core::xml::{ns, Element};

    fn in_order(el: &Element, order: &[&str], required: &[&str]) -> Result<(), String> {
        let names: Vec<&str> = el.elements().map(|e| e.local.as_str()).collect();
        let mut last = 0;
        for n in &names {
            let Some(at) = order.iter().position(|o| o == n) else { continue };
            if at < last {
                return Err(format!("{} has {names:?}, want the order {order:?}", el.local));
            }
            last = at;
        }
        match required.iter().find(|r| !names.contains(r)) {
            Some(r) => Err(format!("{} has {names:?}, missing {r}", el.local)),
            None => Ok(()),
        }
    }
    fn check(el: &Element, found: &mut usize) -> Result<(), String> {
        if el.is(ns::P, "pic") {
            *found += 1;
            in_order(el, &["nvPicPr", "blipFill", "spPr", "style", "extLst"], &["nvPicPr", "blipFill", "spPr"])?;
            in_order(el.child(ns::P, "nvPicPr").unwrap(), &["cNvPr", "cNvPicPr", "nvPr"], &["cNvPr", "cNvPicPr", "nvPr"])?;
            in_order(el.child(ns::P, "blipFill").unwrap(), &["blip", "srcRect", "tile", "stretch"], &["blip"])?;
        }
        el.elements().try_for_each(|c| check(c, found))
    }
    let pkg = Package::read(bytes).unwrap();
    let mut found = 0;
    for part in pkg.part_names().filter(|p| p.starts_with("ppt/slides/slide") && p.ends_with(".xml")) {
        if let Err(e) = check(&pkg.xml(part).unwrap().root, &mut found) {
            panic!("{part}: {e}");
        }
    }
    assert!(found > 0, "the deck has pictures");
}

#[test]
fn a_picture_cropped_before_its_first_save_is_written_in_schema_order() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    let id = v.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 200.0, 100.0, "Dashboard");
    let to = Boxed { x: 10.0, y: 10.0, w: 140.0, h: 100.0, ..Default::default() };
    v.crop_picture(id, [0.0, 0.0, 0.3, 0.0], to);
    let saved = v.save().unwrap();
    assert_pictures_in_schema_order(&saved);
    let back = SlidesView::open(&saved).unwrap().elements(&mut host, 0);
    let pic = back.iter().find(|e| e.kind == "image").unwrap();
    assert_eq!(pic.crop, Some([0.0, 0.0, 0.3, 0.0]));
}

#[test]
fn every_picture_edit_keeps_schema_order_in_any_sequence() {
    let mut host = FixedMeasurer::default();
    // One picture from the file the deck was opened from, one put in this session.
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    v.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 200.0, 100.0, "Reopened");
    let mut v = SlidesView::open(&v.save().unwrap()).unwrap();
    v.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 200.0, 100.0, "Fresh");
    let ids: Vec<u32> = v.slides()[0].frames.iter().map(|f| f.id).collect();
    let media: Vec<String> = v.slides()[0]
        .frames
        .iter()
        .filter_map(|f| if let FrameContent::Picture { image } = &f.content { Some(image.media.clone()) } else { None })
        .collect();
    assert_eq!(ids.len(), 2);
    for &id in &ids {
        // Resize and turn first, then crop, crop again, flip, and take the crop off.
        v.set_box(&mut host, id, Boxed { x: 20.0, y: 20.0, w: 180.0, h: 90.0, rot: 30.0, ..Default::default() });
        v.crop_picture(id, [0.1, 0.0, 0.2, 0.0], Boxed { x: 20.0, y: 20.0, w: 140.0, h: 90.0, ..Default::default() });
        assert_pictures_in_schema_order(&v.save().unwrap());
        v.crop_picture(id, [0.0, 0.25, 0.0, 0.25], Boxed { x: 20.0, y: 20.0, w: 140.0, h: 45.0, ..Default::default() });
        v.select_frames(vec![id]);
        v.flip(&mut host, true);
        assert_pictures_in_schema_order(&v.save().unwrap());
    }
    // Replacing a picture keeps its crop; giving it a new shape takes the crop off.
    let edited = v.replace_media(&media[0], CLIPBOARD_PNG.to_vec(), "image/png", None).unwrap();
    assert_pictures_in_schema_order(&v.save().unwrap());
    v.replace_media(&edited, CLIPBOARD_PNG.to_vec(), "image/png", Some(0.5)).unwrap();
    v.crop_picture(ids[1], [0.0; 4], Boxed { x: 20.0, y: 20.0, w: 140.0, h: 90.0, ..Default::default() });
    let saved = v.save().unwrap();
    assert_pictures_in_schema_order(&saved);
    // And the saved file reads back the same way, saved again.
    assert_pictures_in_schema_order(&SlidesView::open(&saved).unwrap().save().unwrap());
}

#[test]
fn a_deck_saved_with_pictures_out_of_order_is_put_right_on_the_next_save() {
    use office_core::opc::Package;

    // The windows-pitch-deck journey's deck, with its photos made 1×1. A nightly saved slide 4's
    // cropped picture with blipFill first, srcRect before blip, and no cNvPicPr.
    let bytes = include_bytes!("../../../office-core/src/formats/test_data/tidewell-crop-order.pptx");
    let original = Package::read(bytes).unwrap();
    let broken = "ppt/slides/slide4.xml";
    let xml = std::str::from_utf8(original.part(broken).unwrap()).unwrap();
    assert!(xml.contains("<p:pic><p:blipFill><a:srcRect"), "the fixture has the broken picture");
    let slides = |b: &[u8]| {
        let pkg = Package::read(b).unwrap();
        let mut parts: Vec<(String, Vec<u8>)> = pkg
            .part_names()
            .filter(|p| p.starts_with("ppt/slides/slide") && p.ends_with(".xml"))
            .map(|p| (p.to_string(), pkg.part(p).unwrap().to_vec()))
            .collect();
        parts.sort();
        parts
    };
    let before = slides(bytes);

    let mut host = FixedMeasurer::default();
    let crop = |saved: &[u8], host: &mut FixedMeasurer| {
        let mut v = SlidesView::open(saved).unwrap();
        let at = v.slides().iter().position(|s| s.part.as_deref() == Some(broken)).unwrap();
        v.elements(host, at).into_iter().find_map(|e| e.crop.filter(|c| c[2] != 0.0))
    };
    // Saved with no change at all, and with a change on another slide only.
    let untouched = SlidesView::open(bytes).unwrap().save().unwrap();
    let mut v = SlidesView::open(bytes).unwrap();
    assert_ne!(v.slides()[0].part.as_deref(), Some(broken));
    v.set_active(0);
    v.insert_text_box();
    v.insert_text("Seed round");
    let edited = v.save().unwrap();
    for saved in [&untouched, &edited] {
        assert_pictures_in_schema_order(saved);
        assert_eq!(crop(saved, &mut host), Some([0.0, 0.0, 0.30705, 0.0]), "the crop stays");
        // Every slide whose pictures were in order is kept byte for byte.
        let after = slides(saved);
        assert_eq!(before.iter().map(|(p, _)| p).collect::<Vec<_>>(), after.iter().map(|(p, _)| p).collect::<Vec<_>>());
        for ((part, was), (_, now)) in before.iter().zip(after) {
            if part != broken && (saved == &untouched || part != v.slides()[0].part.as_deref().unwrap()) {
                assert!(was == &now, "{part} changed");
            }
        }
    }
}

#[test]
fn replace_all_keeps_one_step_per_slide_even_for_interleaved_matches() {
    let labels = ["Item item"; 50];
    let mut v = SlidesView::open(&deck(&[&labels, &labels])).unwrap();
    let before = v.slides().to_vec();
    let mut matches: Vec<_> = (2..52).flat_map(|id| [(1, id), (0, id)]).collect();
    matches.extend([(0, 2), (0, 999), (8, 2)]);
    assert_eq!(v.replace(&matches, " item ", "item!"), 101);
    for (i, slide) in v.slides().iter().enumerate() {
        for f in &slide.frames {
            let expected = if i == 0 && f.id == 2 { "item!! item!!" } else { "item! item!" };
            assert_eq!(f.paragraphs()[0].plain_text(), expected);
        }
    }
    let after = v.slides().to_vec();
    let bytes = v.history.undo_bytes();
    assert!(bytes < 3 * before.iter().map(approx_slide_bytes).sum::<usize>());
    assert!(v.undo());
    assert_eq!(v.slides(), before);
    assert!(!v.undo());
    assert!(v.redo());
    assert_eq!(v.slides(), after);
    assert_eq!(v.history.undo().unwrap().steps.len(), 2);
}

#[test]
fn replace_counts_matches_even_when_text_stays_the_same() {
    let mut v = SlidesView::open(&deck(&[&["tea", "other"]])).unwrap();
    let matches = [(0, 2), (0, 3), (0, 2)];
    assert_eq!(v.replace(&matches, "tea", "tea"), 2);
    assert!(!v.can_undo());
    assert_eq!(v.replace(&matches, "tea", "coffee"), 1);
    assert_eq!(v.find("coffee"), [(0, 2)]);
    assert!(v.undo());
    assert_eq!(v.find("tea"), [(0, 2)]);
}

#[test]
fn text_past_its_box_can_be_clicked() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Under"]])).unwrap();
    let under = v.slides()[0].frames[0].id;
    v.set_box(&mut host, under, Boxed { x: 100.0, y: 100.0, w: 800.0, h: 500.0, ..Default::default() });
    let over = v.insert_text_box();
    v.insert_text("one\ntwo\nthree\nfour\nfive\nsix\nseven\neight");
    v.set_box(&mut host, over, Boxed { x: 200.0, y: 200.0, w: 400.0, h: 40.0, ..Default::default() });
    v.select_frames(vec![]);
    assert!(v.begin_edit(&mut host, over, None));
    v.move_caret(&mut host, "end", false);
    let t = v.text_overlay(&mut host).unwrap();
    let caret = t.caret.unwrap();
    let bottom = t.y + caret.1 + caret.2;
    v.select_frames(vec![]);
    assert!(bottom > 300.0, "the text runs past its box: {bottom}");

    // On the last line, far below the box and over the other one.
    assert_eq!(v.press(&mut host, 215.0, bottom - 5.0, false), Some(over));
    // Beside a short line, the box underneath takes the click.
    v.select_frames(vec![]);
    assert_eq!(v.press(&mut host, 550.0, bottom - 5.0, false), Some(under));
    // While its text is being edited, that spot moves the caret instead of picking what's under it.
    assert!(v.begin_edit(&mut host, over, Some((215.0, 210.0))));
    assert_eq!(v.press(&mut host, 550.0, bottom - 5.0, false), Some(over));
    assert!(v.selection().editing.is_some());
    v.text_click(&mut host, 550.0, bottom - 5.0, false, 1);
    v.insert_text("!");
    assert!(v.slide_text().iter().any(|(id, _, text)| *id == over && text == "eight!"));
}

#[test]
fn dragging_on_from_a_double_click_keeps_its_word() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    let id = v.insert_shape("rect");
    assert!(v.begin_edit(&mut host, id, None));
    v.insert_text("one two three");
    for _ in 0..7 {
        v.move_caret(&mut host, "left", false);
    }
    // Just before the last letter of "two".
    let t = v.text_overlay(&mut host).unwrap();
    let caret = t.caret.unwrap();
    let (x, y) = (t.x + caret.0 + 0.5, t.y + caret.1 + caret.2 / 2.0);
    let selected = |v: &SlidesView| {
        let (a, b) = v.selection().editing.as_ref().unwrap().sel.ordered();
        (a.offset, b.offset)
    };
    v.text_click(&mut host, x, y, false, 2);
    v.text_drag(&mut host, x + 1.0, y);
    assert_eq!(selected(&v), (4, 7));
    v.text_drag(&mut host, x + 60.0, y);
    assert_eq!(selected(&v), (4, 13));
    // From a single click, by letters.
    v.text_click(&mut host, x, y, false, 1);
    v.text_drag(&mut host, x - 200.0, y);
    assert_eq!(selected(&v), (0, 6));
}

#[test]
fn new_shapes_have_readable_centered_text() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    let id = v.insert_shape("roundRect");
    assert!(v.begin_edit(&mut host, id, None));
    v.insert_text("Label");
    v.end_edit();
    let look = |v: &mut SlidesView| v.elements(&mut FixedMeasurer::default(), 0)[0].text_style.clone().unwrap();
    assert_eq!((look(&mut v).color.as_deref(), look(&mut v).align), (Some("#ffffff"), "center"));

    // The text follows the fill: dark on a pale one, the slide's own color without one.
    v.set_fill(Some("fff2cc"));
    assert_eq!(look(&mut v).color.as_deref(), Some("#000000"));
    v.set_fill(Some("1f3864"));
    assert_eq!(look(&mut v).color.as_deref(), Some("#ffffff"));
    v.set_fill(None);
    assert_eq!(look(&mut v).color.as_deref(), Some("#000000"));
    // On a slide with a dark background of its own, that's white.
    let dark = r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="101820"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree/></p:cSld></p:sld>"#;
    let mut on_dark = SlidesView::open(&deck(&[&[]])).unwrap();
    if let Body::Slides { slides, .. } = &mut on_dark.doc.body {
        slides[0].origin = office_core::model::Origin::new(office_core::xml::parse_element(dark).unwrap());
    }
    on_dark.insert_shape("rect");
    on_dark.set_fill(None);
    assert_eq!(look(&mut on_dark).color.as_deref(), Some("#ffffff"));
    // A color picked for the text stays.
    v.text_style(&serde_json::from_str(r##"{"color":"#ff0000"}"##).unwrap());
    v.set_fill(Some("1f3864"));
    assert_eq!(look(&mut v).color.as_deref(), Some("#ff0000"));

    let saved = v.save().unwrap();
    let xml = slide_xml(&saved, 0);
    let order = [
        "<p:nvSpPr>",
        "<p:cNvPr ",
        "<p:cNvSpPr",
        "<p:nvPr",
        "<p:spPr>",
        "<p:style>",
        "<a:fontRef ",
        "<p:txBody>",
        "anchor=\"ctr\"",
        "algn=\"ctr\"",
    ];
    let at: Vec<usize> = order
        .iter()
        .map(|t| xml.find(&format!("name=\"Shape {id}\"")).and_then(|_| xml.rfind(t)).unwrap_or_else(|| panic!("no {t} in {xml}")))
        .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?} in {xml}");
    let mut back = SlidesView::open(&saved).unwrap();
    assert_eq!(look(&mut back).align, "center");
}

#[test]
fn objects_line_up_with_the_slide() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    let (w, h) = v.size();
    let id = v.insert_shape("rect");
    v.set_box(&mut host, id, Boxed { x: 10.0, y: 20.0, w: 200.0, h: 100.0, ..Default::default() });
    let at = |v: &mut SlidesView| {
        let e = &v.elements(&mut FixedMeasurer::default(), 0)[0];
        (e.x.round(), e.y.round())
    };
    // One object has nothing to line up with but the slide.
    v.align_frames(&mut host, "center", false);
    assert_eq!(at(&mut v), (10.0, 20.0));
    v.align_frames(&mut host, "center", true);
    v.align_frames(&mut host, "middle", true);
    assert_eq!(at(&mut v), (((w - 200.0) / 2.0).round(), ((h - 100.0) / 2.0).round()));
    v.align_frames(&mut host, "right", true);
    v.align_frames(&mut host, "bottom", true);
    assert_eq!(at(&mut v), ((w - 200.0).round(), (h - 100.0).round()));
    // A turned one lines up by the edges it shows: on its side, it's 100 wide.
    v.set_box(&mut host, id, Boxed { x: 300.0, y: 300.0, w: 200.0, h: 100.0, rot: 90.0, ..Default::default() });
    v.align_frames(&mut host, "left", true);
    assert_eq!(at(&mut v), (-50.0, 300.0));
}

#[test]
fn a_shapes_style_colors_its_text() {
    // PowerPoint's own shape: white by its style, in a presentation whose default text is dark.
    let bytes = imported_deck();
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    let presentation = String::from_utf8(pkg.part("ppt/presentation.xml").unwrap().to_vec()).unwrap();
    assert!(presentation.contains("<p:defaultTextStyle>") && presentation.contains("tx1"));
    let mut v = SlidesView::open(&bytes).unwrap();
    let mut host = FixedMeasurer::default();
    let shape = v.elements(&mut host, 0).into_iter().find(|e| e.name == "Rounded Rectangle 8").unwrap();
    assert_eq!(shape.text_style.unwrap().color.as_deref(), Some("#ffffff"));
}

#[test]
fn a_new_decks_shapes_are_written_in_schema_order() {
    let mut v = SlidesView::blank();
    v.insert_text_box();
    v.insert_shape("rect");
    let bytes = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    for slide in SlidesView::open(&bytes).unwrap().slides() {
        let xml = pkg.xml(slide.part.as_deref().unwrap()).unwrap();
        let tree = xml.root.path(ns::P, &["cSld", "spTree"]).unwrap();
        let shapes: Vec<_> = tree.children_named(ns::P, "sp").collect();
        assert!(!shapes.is_empty());
        for sp in shapes {
            let nv: Vec<_> = sp.child(ns::P, "nvSpPr").unwrap().elements().map(|e| e.local.to_string()).collect();
            assert_eq!(nv, ["cNvPr", "cNvSpPr", "nvPr"]);
        }
    }
}
/// A deck whose slide has a text box as PowerPoint writes one with an equation: wrapped, beside a
/// picture of it for older versions.
fn deck_with_equation(math: &str) -> Vec<u8> {
    let part = "ppt/slides/slide1.xml";
    let mut pkg = office_core::opc::Package::read(&deck(&[&["Title"], &["Other"]])).unwrap();
    pkg.put("ppt/media/image9.png", CLIPBOARD_PNG.to_vec(), "image/png");
    let rid = pkg.relate(part, "image", "ppt/media/image9.png").unwrap();
    let sp = |fill: &str, text: &str| {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="7" name="Formula"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="952500" y="1905000"/><a:ext cx="3810000" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{fill}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p>{text}</a:p></p:txBody></p:sp>"#
        )
    };
    let shape = format!(
        r#"<mc:AlternateContent xmlns:mc="{}" xmlns:a14="{}"><mc:Choice Requires="a14">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        ns::MC,
        ns::A14,
        sp("", &format!(r#"<a:r><a:rPr lang="en-US"/><a:t>So </a:t></a:r><a14:m>{math}</a14:m>"#)),
        sp(
            &format!(r#"<a:blipFill><a:blip xmlns:r="{}" r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"#, ns::R),
            r#"<a:r><a:rPr lang="en-US"><a:noFill/></a:rPr><a:t> </a:t></a:r>"#
        ),
    );
    let slide = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    pkg.replace(part, slide.replace("</p:spTree>", &format!("{shape}</p:spTree>")).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

/// `x` squared, 40 points big, the `x` in the theme's first accent color.
fn x_squared() -> String {
    let run = |fill: &str, t: &str| format!(r#"<m:r><a:rPr sz="4000">{fill}</a:rPr><m:t>{t}</m:t></m:r>"#);
    let accent = r#"<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>"#;
    format!(r#"<m:oMath xmlns:m="{}"><m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup></m:oMath>"#, ns::M, run(accent, "x"), run("", "2"))
}

/// The one wrapped shape on a saved slide, checked to be as PowerPoint wants it: what it's in, the
/// shape and the old picture of it.
fn wrapped(bytes: &[u8], part: &str) -> [office_core::xml::Element; 3] {
    let root = office_core::opc::Package::read(bytes).unwrap().xml(part).unwrap().root;
    let tree = root.path(ns::P, &["cSld", "spTree"]).unwrap();
    let all: Vec<_> = tree.children_named(ns::MC, "AlternateContent").collect();
    assert_eq!(all.len(), 1, "{}", tree.to_xml_string());
    assert!(!tree.children_named(ns::P, "sp").any(|s| s.descendant(ns::A14, "m").is_some()), "an equation outside a wrapper");
    let choice = all[0].child(ns::MC, "Choice").unwrap();
    assert_eq!(choice.attr("Requires"), Some("a14"));
    assert!(choice.attrs.iter().any(|a| a.is_ns_decl() && a.local.as_str() == "a14"), "`Requires` names a prefix");
    let shape = choice.child(ns::P, "sp").unwrap().clone();
    assert!(shape.child(ns::MC, "AlternateContent").is_none());
    let old = all[0].path(ns::MC, &["Fallback"]).and_then(|f| f.child(ns::P, "sp")).cloned();
    [all[0].clone(), shape, old.unwrap_or_else(|| office_core::xml::Element::new(ns::P, "none"))]
}

fn saved_xml(v: &mut SlidesView, part: &str) -> String {
    String::from_utf8(office_core::opc::Package::read(&v.save().unwrap()).unwrap().part(part).unwrap().to_vec()).unwrap()
}

fn has_picture(items: &[Item]) -> bool {
    format!("{items:?}").contains("ppt/media/image9.png")
}

#[test]
fn a_shape_with_an_equation_is_drawn_and_saved_as_powerpoint_has_it() {
    office_math::set_font(include_bytes!("../../../../src/engine/fonts/math/latinmodern-math.otf").to_vec());
    let part = "ppt/slides/slide1.xml";
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck_with_equation(&x_squared())).unwrap();
    let painted = v.paint(&mut host, 0).items;
    assert!(texts(&painted).contains(&"So ".into()), "{painted:?}");
    assert!(!has_picture(&painted));
    let Some(Item::Group { items: shape, .. }) = painted.last() else { panic!("{painted:?}") };
    let Some(Item::Group { h, items: math, .. }) = shape.iter().find(|i| matches!(i, Item::Group { .. })) else { panic!("{shape:?}") };
    let fills: Vec<_> =
        math.iter().map(|i| if let Item::Path { fill, .. } = i { fill.clone().unwrap().to_lowercase() } else { panic!() }).collect();
    let paint = super::text::Paint::new(&v.doc, &v.slides()[0]);
    let ink = |name: &str| paint.color(&office_core::drawing::Color::scheme(name)).css();
    assert_eq!(fills.len(), 2, "{math:?}");
    assert!(fills.contains(&ink("accent1")) && fills.contains(&ink("tx1")), "{fills:?}");
    assert!((25.0..90.0).contains(h), "40 points, not the 18 of the text beside it: {h}");

    // Moved, and typed in: both versions of it move, and the wrapper stays.
    let before = wrapped(&v.save().unwrap(), part);
    v.move_frames(&mut host, &[7], 10.0, 0.0);
    assert!(v.begin_edit(&mut host, 7, Some((110.0, 210.0))));
    v.insert_text("!");
    let bytes = v.save().unwrap();
    let after = wrapped(&bytes, part);
    let x = |e: &office_core::xml::Element| e.descendant(ns::A, "off").unwrap().attr("x").unwrap().to_string();
    assert_eq!([x(&before[1]), x(&after[1]), x(&after[2])], ["952500", "1047750", "1047750"]);
    assert!(after[1].to_xml_string().contains('!'));
    assert_eq!(before[1].descendant(ns::A14, "m"), after[1].descendant(ns::A14, "m"));
    assert_eq!(before[2].descendant(ns::A, "blip"), after[2].descendant(ns::A, "blip"));

    // Typed over, it's a shape like any other.
    v.select_all_text();
    v.insert_text("Gone");
    assert!(!saved_xml(&mut v, part).contains("AlternateContent"));

    // Put back from a saved version, it keeps its own markup.
    assert_eq!(v.restore_slide(&bytes, part), Ok(true));
    assert!(wrapped(&v.save().unwrap(), part)[1].to_xml_string().contains(r#"txBox="1""#));

    // Pasted on another slide, it takes its old picture along.
    let mut v = SlidesView::open(&bytes).unwrap();
    v.select_frames(vec![7]);
    let copied = v.copy_frames();
    v.sel.active = 1;
    assert!(v.paste_frames(&copied));
    let saved = v.save().unwrap();
    let pasted = wrapped(&saved, "ppt/slides/slide2.xml");
    let rid = pasted[2].descendant(ns::A, "blip").unwrap().attr_ns(ns::R, "embed").unwrap().to_string();
    let pkg = office_core::opc::Package::read(&saved).unwrap();
    assert!(pkg.rels("ppt/slides/slide2.xml").unwrap().get(&rid).is_some_and(|r| r.is("image")), "{rid}");

    // An equation in a shape that had none, as when text is pasted, gets a wrapper too.
    let Body::Slides { slides, .. } = &mut v.doc.body else { panic!() };
    slides[1].frames.last_mut().unwrap().origin = Default::default();
    assert_eq!(wrapped(&v.save().unwrap(), "ppt/slides/slide2.xml")[2].local.as_str(), "none");
}

#[test]
fn a_shape_with_an_equation_that_cant_be_read_shows_its_picture() {
    let part = "ppt/slides/slide1.xml";
    let mut pkg = office_core::opc::Package::read(&deck_with_equation("<x/>")).unwrap();
    // The shape and its picture needn't be the same size: ink and its picture aren't.
    let slide = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    pkg.replace(part, slide.replacen(r#"cx="3810000""#, r#"cx="3800000""#, 1).into_bytes()).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    assert!(has_picture(&v.paint(&mut host, 0).items));
    let mut boxes = |v: &mut SlidesView, id, x| {
        v.move_frames(&mut host, &[id], x, 0.0);
        let [_, shape, old] = wrapped(&v.save().unwrap(), part);
        [shape, old].map(|e| Xfrm::parse(e.descendant(ns::A, "xfrm").unwrap())).map(|x| (x.x.0, x.width.0))
    };
    assert_eq!(boxes(&mut v, 2, 10.0), [(952500, 3800000), (952500, 3810000)], "only another shape moved");
    assert_eq!(boxes(&mut v, 7, 10.0), [(1047750, 3800000), (1047750, 3810000)]);
}

#[test]
fn a_table_with_an_equation_is_drawn_and_its_old_picture_moves_along() {
    office_math::set_font(include_bytes!("../../../../src/engine/fonts/math/latinmodern-math.otf").to_vec());
    let part = "ppt/slides/slide1.xml";
    let mut pkg = office_core::opc::Package::read(&deck(&[&["Title"]])).unwrap();
    let table = |text: &str| {
        format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="7" name="Table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="952500" y="1905000"/><a:ext cx="3810000" cy="952500"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblGrid><a:gridCol w="3810000"/></a:tblGrid><a:tr h="952500"><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p>{text}</a:p></a:txBody></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#
        )
    };
    let frame = format!(
        r#"<mc:AlternateContent xmlns:mc="{}" xmlns:a14="{}"><mc:Choice Requires="a14">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent></p:spTree>"#,
        ns::MC,
        ns::A14,
        table(&format!("<a14:m>{}</a14:m>", x_squared())),
        table("")
    );
    let slide = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    pkg.replace(part, slide.replace("</p:spTree>", &frame).into_bytes()).unwrap();
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    assert!(format!("{:?}", v.paint(&mut host, 0).items).matches("ink: true").count() >= 2, "the x and the 2");
    v.move_frames(&mut host, &[7], 10.0, 0.0);
    let root = office_core::opc::Package::read(&v.save().unwrap()).unwrap().xml(part).unwrap().root;
    let wrapper = root.descendant(ns::MC, "AlternateContent").unwrap();
    let x = |version: &str| wrapper.child(ns::MC, version).unwrap().descendant(ns::A, "off").unwrap().attr("x").unwrap().to_string();
    assert_eq!([x("Choice"), x("Fallback")], ["1047750", "1047750"]);
}

#[test]
fn moved_smartart_stays_moved_when_saved() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck_with_diagram(true)).unwrap();
    let mut left = |v: &mut SlidesView| {
        v.elements(&mut host, 0).into_iter().find(|e| e.kind == "other").map(|e| (e.id.parse().unwrap(), e.x)).unwrap()
    };
    let (id, x) = left(&mut v);
    v.move_frames(&mut FixedMeasurer::default(), &[id], 50.0, 0.0);
    assert_eq!(left(&mut SlidesView::open(&v.save().unwrap()).unwrap()), (id, x + 50.0));
}
