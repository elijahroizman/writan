use office_core::drawing::look::{FillLook, GradientLook};
use office_core::drawing::Xfrm;
use office_core::model::{Body, Document, Frame, Inline, Paragraph, Run, Slide};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_core::{Compiler, Kind};
use office_engine::display::{texts, Item};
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

const CHART_PART: &str = "ppt/charts/chart1.xml";
const CHART_BOOK: &str = "ppt/embeddings/data.xlsx";

pub(super) fn chart_deck(groups: &str, external: bool) -> Vec<u8> {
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

pub(super) const CHART_SERIES: &str = r#"<c:ser>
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
    view.select_frames(vec![20]);
    let clipboard = view.copy_frames();
    let mut independent = SlidesView::open(&input.to_bytes().unwrap()).unwrap();
    independent.select_frames(vec![20]);
    assert_ne!(independent.copy_frames(), "[]");
    assert!(independent.paste_frames(&clipboard));
    let pasted = independent.selection().frames[0];
    let first = |v: &mut SlidesView| format!("{:?}", v.paint(&mut FixedMeasurer::default(), 0).items);
    let shown = first(&mut independent);
    let saved = Package::read(&independent.save().unwrap()).unwrap();
    let charts: Vec<&str> = saved.part_names().filter(|p| p.ends_with("charts/chart1.xml")).collect();
    let books: Vec<&str> = saved.part_names().filter(|p| p.ends_with(CHART_BOOK.rsplit('/').next().unwrap())).collect();
    assert_eq!((charts.len(), books.len()), (2, 2), "the chart brings its workbook");
    assert!(charts.iter().all(|p| saved.part(p).unwrap() == input.part(CHART_PART).unwrap()));
    assert!(books.iter().all(|p| saved.part(p).unwrap() == input.part(CHART_BOOK).unwrap()));
    let mut reopened = SlidesView::open(&independent.save().unwrap()).unwrap();
    assert_eq!(first(&mut reopened), shown);
    assert!(independent.undo());
    assert!(!independent.slides()[0].frames.iter().any(|f| f.id == pasted));
    assert!(!independent.save().unwrap().is_empty() && independent.redo());
    assert_eq!(first(&mut independent), shown);

    view.set_active(1);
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
            let shape = source.insert_shape("rect", false, [false; 2]);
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
    let shape = v.insert_shape("star5", false, [false; 2]);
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

pub(super) fn picture_look(media: &str) -> FillLook {
    serde_json::from_value(serde_json::json!({ "kind": "picture", "media": media })).unwrap()
}

fn background_picture(v: &mut SlidesView, index: usize, bytes: Vec<u8>) {
    let media = v.add_picture(bytes, "image/png");
    v.set_background(&[index], Some(&picture_look(&media)));
}

/// `bytes` with `from` in slide 1 replaced by `to`.
pub(super) fn slide_with(bytes: &[u8], swaps: &[(&str, &str)]) -> Vec<u8> {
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

/// A pie with a second pie or bar: the slices that aren't in it and one for the others, which faces it, and then those.
#[test]
fn a_split_pie_has_a_second_plot_with_the_slices_its_file_says() {
    let points: String = [40, 5, 30, 15, 10].iter().enumerate().map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)).collect();
    let ser = format!(
        r#"<c:ser><c:idx val="0"/><c:order val="0"/><c:dLbls><c:showVal val="1"/><c:showCatName val="1"/></c:dLbls><c:val><c:numRef><c:f>Data!$B$2:$B$6</c:f><c:numCache><c:ptCount val="5"/>{points}</c:numCache></c:numRef></c:val></c:ser>"#
    );
    let paint = |kind: &str, joins: &str| {
        let rest = format!(r#"<c:splitType val="val"/><c:splitPos val="15"/><c:secondPieSize val="50"/>{joins}"#);
        let group = format!(r#"<c:ofPieChart><c:ofPieType val="{kind}"/><c:varyColors val="1"/>{ser}{rest}</c:ofPieChart>"#);
        let bytes = chart_deck(&group, false);
        chart_items(&SlidesView::open(&bytes).unwrap().paint(&mut FixedMeasurer::default(), 0))
    };
    for (kind, turned) in [("pie", 2), ("bar", 0)] {
        let items = paint(kind, "<c:serLines/>");
        let arcs: Vec<f64> =
            items.iter().filter_map(|i| if let Item::Path { x, d, .. } = i { d.contains('A').then_some(*x) } else { None }).collect();
        // 40, 30, 15 and the others, and in the second pie 5 and 10.
        assert_eq!(arcs.len(), 4 + turned, "{kind}: {items:?}");
        assert!(arcs[..4].iter().all(|x| *x == arcs[0]) && arcs[4..].iter().all(|x| *x > arcs[0]), "{kind}: {arcs:?}");
        let lines = items.iter().filter(|i| matches!(i, Item::Line { .. })).count();
        let said: Vec<&str> = items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.trim()) } else { None }).collect();
        assert!(lines == 2 && said.iter().any(|t| t.starts_with("Other")), "{kind}: {lines} {said:?}");
    }
    // The lines between the two are as the file has them.
    let joined = |line: &str| {
        let items = paint("pie", &format!("<c:serLines><c:spPr>{line}</c:spPr></c:serLines>"));
        items.iter().filter_map(|i| if let Item::Line { w, dash, .. } = i { Some((*w, *dash)) } else { None }).collect::<Vec<_>>()
    };
    let red = r#"<a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:prstDash val="dash"/>"#;
    assert_eq!(joined(&format!(r#"<a:ln w="28575">{red}</a:ln>"#)), [(3., "dash"); 2]);
    assert_eq!(joined("<a:ln><a:noFill/></a:ln>"), []);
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
fn pasted_text_goes_in_the_selected_shape_or_a_box_of_its_own() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let count = v.slides()[0].frames.len();
    let text = |v: &SlidesView, id| v.frame(id).unwrap().paragraphs().iter().map(|p| p.plain_text()).collect::<Vec<_>>();
    v.paste_text(&mut host, "One\nTwo");
    let id = v.sel.frames[0];
    assert_eq!((v.slides()[0].frames.len(), text(&v, id)), (count + 1, vec!["One".to_string(), "Two".into()]));
    assert!(v.sel.editing.is_none(), "it's selected, not being typed in");
    assert!(slide_xml(&v.save().unwrap(), 0).contains(r#"<a:bodyPr wrap="square"><a:spAutoFit/></a:bodyPr><a:lstStyle/><a:p>"#));
    // At the end of the shape that's selected.
    v.paste_text(&mut host, "!");
    assert_eq!(text(&v, id), ["One", "Two!"]);
    assert!(v.undo());
    assert_eq!(text(&v, id), ["One", "Two"]);
    assert!(v.undo());
    assert_eq!(v.slides()[0].frames.len(), count);
    // A table can't take it as a whole.
    let table = v.insert_table(2, 2);
    v.paste_text(&mut host, "Beside");
    assert!(v.sel.frames[0] != table && text(&v, v.sel.frames[0]) == ["Beside"]);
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
            // Down the page or up it, as the text runs on the slide: a flip turns it over.
            let rot = v.text_overlay(&mut host).unwrap().rot;
            let arrow = match (rot / 90.0).round() as i32 % 4 {
                _ if vert == "horz" => "right",
                1 => "down",
                2 => "left",
                3 => "up",
                _ => "right",
            };
            for _ in 0..7 {
                v.move_caret(&mut host, arrow, false);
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

pub(super) fn slide_xml(bytes: &[u8], index: usize) -> String {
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

fn deck_with_diagram(cached: bool) -> Vec<u8> {
    office_core::formats::diagram::test_diagram(&deck(&[&["Title"]]), "ppt/slides/slide1.xml", cached, |xml, data| {
        let frame = format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="Diagram 1"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="914400" y="2286000"/><a:ext cx="6096000" cy="3048000"/></p:xfrm><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{data}</a:graphic></p:graphicFrame></p:spTree>"#
        );
        xml.replacen("</p:spTree>", &frame, 1)
    })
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
    let has_crop = |v: &SlidesView| {
        v.slides()[0]
            .frames
            .iter()
            .any(|f| f.origin.get().and_then(office_core::formats::dml::read_src_rect).is_some_and(|c| c.iter().any(|x| *x != 0.0)))
    };
    let (media, _) = frame(&v);
    v.crop_picture(id, [0.0, 0.0, 0.5, 0.0], Boxed { x: 10.0, y: 10.0, w: 100.0, h: 100.0, ..Default::default() });

    let edited = v.replace_media(&media, CLIPBOARD_PNG.to_vec(), "image/png", None).expect("the picture was found");
    let (now, xfrm) = frame(&v);
    assert_eq!(now, edited);
    assert!(has_crop(&v), "the crop stays");

    v.replace_media(&edited, CLIPBOARD_PNG.to_vec(), "image/png", Some(2.0)).expect("found again by its new id");
    let (_, reshaped) = frame(&v);
    assert_eq!((reshaped.width, reshaped.height.0), (xfrm.width, xfrm.width.0 * 2));
    assert!(!has_crop(&v), "the crop goes");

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
    let mut matches: Vec<_> = (2..52).flat_map(|id| [(1, Some(id)), (0, Some(id))]).collect();
    matches.extend([(0, Some(2)), (0, Some(999)), (8, Some(2)), (0, None)]);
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
fn replace_reaches_text_of_several_looks_in_groups_tables_and_notes() {
    let mixed = |parts: &[(&str, bool)]| {
        let run = |(text, bold): &(&str, bool)| {
            Inline::Text(Run { text: text.to_string(), props: RunProps { bold: Some(*bold), ..Default::default() }, ..Default::default() })
        };
        Paragraph { content: parts.iter().map(run).collect(), ..Default::default() }
    };
    let looks = |p: &Paragraph| p.runs().map(|r| (r.text.clone(), r.props.bold.unwrap())).collect::<Vec<_>>();
    let texts = |parts: &[(&str, bool)]| parts.iter().map(|(t, b)| (t.to_string(), *b)).collect::<Vec<_>>();
    let half_bold = [("A Bud", true), ("g", false), ("et, a bu", true), ("DGET", false)];

    let mut v = SlidesView::open(&deck(&[&["x", "x"], &["budget"]])).unwrap();
    v.insert_table(2, 2);
    v.change_slide(0, None, |s| {
        for f in &mut s.frames {
            match &mut f.content {
                FrameContent::Shape { text: Some(body), .. } => body.paragraphs = vec![mixed(&half_bold)],
                FrameContent::Table { table } => table.rows[1].cells[1].blocks = vec![Block::Paragraph(mixed(&half_bold))],
                _ => {}
            }
        }
    });
    let ids: Vec<u32> = v.slides()[0].frames.iter().map(|f| f.id).collect();
    v.select_frames(ids[1..].to_vec());
    v.group(&mut FixedMeasurer::default());
    v.set_notes(0, "Say the budget\nand go on");
    let notes = vec![mixed(&half_bold), Paragraph::text("and go on")];
    crate::set_notes(&mut v.doc, 0, notes.clone());

    let found = v.find("budget");
    let group = v.slides()[0].frames[1].id;
    assert_eq!(found, [(0, Some(ids[0])), (0, Some(group)), (0, None), (1, Some(2))]);
    assert_eq!(v.replace(&found[..3], "budget", "Plan"), 3);
    let after = texts(&[("A Plan", true), (", a Plan", true)]);
    let all = v.slides()[0].frames.iter().flat_map(|f| f.paragraphs()).filter(|p| !p.content.is_empty()).map(looks).collect::<Vec<_>>();
    assert_eq!(all, [after.clone(), after.clone(), after.clone()]);
    assert_eq!(looks(&crate::notes(&v.doc, 0)[0]), after);
    assert_eq!(v.find("budget"), [(1, Some(2))]);

    let back = SlidesView::open(&v.save().unwrap()).unwrap();
    assert_eq!(crate::notes_text(&back.doc, 0), "A Plan, a Plan\nand go on");
    assert_eq!(back.find("plan").len(), 3);
    assert!(v.undo());
    assert_eq!(v.find("budget"), found);
    assert_eq!(crate::notes(&v.doc, 0), notes);
}

#[test]
fn a_new_decks_shapes_are_written_in_schema_order() {
    let mut v = SlidesView::blank();
    v.insert_text_box();
    v.insert_shape("rect", false, [false; 2]);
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
pub(super) fn deck_with_equation(math: &str) -> Vec<u8> {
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
pub(super) fn x_squared() -> String {
    let run = |fill: &str, t: &str| format!(r#"<m:r><a:rPr sz="4000">{fill}</a:rPr><m:t>{t}</m:t></m:r>"#);
    let accent = r#"<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>"#;
    format!(r#"<m:oMath xmlns:m="{}"><m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup></m:oMath>"#, ns::M, run(accent, "x"), run("", "2"))
}

/// The one wrapped shape on a saved slide, checked to be as PowerPoint wants it: what it's in, the
/// shape and the old picture of it.
pub(super) fn wrapped(bytes: &[u8], part: &str) -> [office_core::xml::Element; 3] {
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

/// A slide's frames, each with its box in EMUs and its first text's size in points.
fn laid_out(v: &SlidesView, slide: usize) -> Vec<([i64; 4], Option<f64>)> {
    let s = &v.slides()[slide];
    s.frames
        .iter()
        .map(|f| {
            let r = crate::resolve(&v.doc, s, f);
            let x = r.xfrm.unwrap_or_default();
            let size = r.paragraphs.first().and_then(|p| p.1.first()).and_then(|r| r.size).map(|s| s.points());
            ([x.x.0, x.y.0, x.width.0, x.height.0], size)
        })
        .collect()
}

#[test]
fn slides_made_smaller_look_as_powerpoint_makes_them() {
    let mut v = SlidesView::open(&deck(&[&["One"]])).unwrap();
    v.set_active(0);
    v.insert_table(2, 2);
    let before = laid_out(&v, 0);
    let original = v.save().unwrap();
    // 13.33 inches wide to 10, still 16:9: all of it three quarters as big.
    assert!(v.set_size(9_144_000, 5_143_500, false));
    let small = laid_out(&v, 0);
    assert_eq!(small[0], ([685_800, 685_800, 4_114_800, 685_800], Some(13.5)));
    let saved = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&saved).unwrap();
    let text = |part: &str| String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    let pres = text("ppt/presentation.xml");
    assert!(pres.contains(r#"<p:sldSz cx="9144000" cy="5143500" type="screen16x9"/>"#), "{pres}");
    assert!(pres.contains(r#"sz="1350""#));
    let slide = text("ppt/slides/slide1.xml");
    for says in [r#"lIns="68580" tIns="34290" rIns="68580" bIns="34290""#, r#"marL="68580""#] {
        assert!(slide.contains(says), "{says} in {slide}");
    }
    assert!(text("ppt/slideMasters/slideMaster1.xml").contains(r#"sz="3300""#));
    assert_eq!(laid_out(&SlidesView::open(&saved).unwrap(), 0), small);
    assert!(v.undo());
    assert_eq!(laid_out(&v, 0), before);
    let same = |a: &[u8], b: &[u8], part: &str| {
        let xml = |b: &[u8]| office_core::opc::Package::read(b).unwrap().xml(part).unwrap().root;
        xml(a).same_content(&xml(b))
    };
    let undone = v.save().unwrap();
    for part in ["ppt/presentation.xml", "ppt/slides/slide1.xml", "ppt/slideMasters/slideMaster1.xml", "ppt/slideLayouts/slideLayout1.xml"]
    {
        assert!(same(&original, &undone, part), "{part}");
    }
    assert!(v.redo());
    assert_eq!(laid_out(&v, 0), small);
}

#[test]
fn slides_fit_or_fill_another_shape() {
    let resized = |fill| {
        let mut v = SlidesView::open(&deck(&[&["One"]])).unwrap();
        assert!(v.set_size(9_144_000, 6_858_000, fill));
        laid_out(&v, 0)[0]
    };
    // Fitting: as wide as before in proportion, and centered from top to bottom.
    assert_eq!(resized(false), ([685_800, 685_800 + 857_250, 4_114_800, 685_800], Some(13.5)));
    // Filling: the same size, and centered from side to side.
    assert_eq!(resized(true), ([914_400 - 1_524_000, 914_400, 5_486_400, 914_400], Some(18.0)));
}

#[test]
fn placeholders_stretch_with_the_slide_and_their_layout() {
    let mut v = SlidesView::blank();
    assert!(v.apply_theme("Harbor").unwrap());
    let layout = crate::layout(&v.doc, "Title and Content").unwrap().part.clone();
    v.add_slide(1, Some(&layout));
    let i = v.sel.active;
    let before = laid_out(&v, i);
    // A title with a place of its own, the one its layout gives it.
    let place = crate::resolve_xfrm(&v.doc, &v.slides()[i], &v.slides()[i].frames[0]);
    v.change_slide(i, None, |s| s.frames[0].shape.xfrm = place);
    v.set_size(9_144_000, 6_858_000, false);
    let after = laid_out(&v, i);
    let near = |a: i64, b: f64| (a as f64 - b).abs() <= 1.0;
    for ((a, size), (b, now)) in before.iter().zip(&after) {
        assert!(near(b[0], a[0] as f64 * 0.75) && near(b[2], a[2] as f64 * 0.75), "{a:?} {b:?}");
        assert_eq!((a[1], a[3]), (b[1], b[3]));
        assert_eq!(size.map(|s| s * 0.75), *now);
    }
}

fn show(json: serde_json::Value) -> Footers {
    serde_json::from_value(json).unwrap()
}

#[test]
fn footers_are_placeholders_with_a_place_on_the_layout() {
    use serde_json::json;
    let mut v = SlidesView::blank();
    let all = json!({ "number": true, "date": { "format": "datetime1", "text": "1/2/2026", "lang": "en-US" }, "footer": "Draft" });
    v.set_footers(&[1], &show(all));
    let info = |v: &SlidesView, i: usize| v.slide_infos()[i].footers.clone();
    assert!(info(&v, 1).number && !info(&v, 0).number);
    let saved = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&saved).unwrap();
    let part = v.slides()[1].part.clone().unwrap();
    let slide = String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap();
    for says in [
        r#"<p:ph type="sldNum" sz="quarter" idx="12"/>"#,
        r#"type="slidenum"><a:rPr/><a:t>2</a:t>"#,
        r#"<p:ph type="dt" sz="half" idx="10"/>"#,
        r#"type="datetime1"><a:rPr lang="en-US"/><a:t>1/2/2026</a:t>"#,
        r#"<p:ph type="ftr" sz="quarter" idx="11"/>"#,
    ] {
        assert!(slide.contains(says), "{says} in {slide}");
    }
    let mut again = SlidesView::open(&saved).unwrap();
    assert_eq!(info(&again, 1), info(&v, 1));
    let n = again.slides()[1].frames.len();
    for (at, size) in &laid_out(&again, 1)[n - 3..] {
        assert!(at[1] > 6_000_000 && at[2] > 2_000_000, "{at:?}");
        assert_eq!(*size, Some(12.0));
    }
    // It counts from the number the first slide has, and shows it.
    again.set_first_number(5);
    let drawn = texts(&again.paint(&mut FixedMeasurer::default(), 1).items);
    assert!(drawn.iter().any(|t| t == "6"), "{drawn:?}");
    // A change keeps how it looks, and takes only what's asked for away.
    again.set_footers(&[1], &show(json!({ "footer": "Final", "date": null })));
    assert_eq!((info(&again, 1).footer.as_deref(), info(&again, 1).date, info(&again, 1).number), (Some("Final"), None, true));
    assert!(again.undo());
    assert_eq!(info(&again, 1), info(&v, 1));
}

#[test]
fn new_slides_get_the_footers_all_others_have_and_title_slides_can_go_without() {
    use serde_json::json;
    let mut v = SlidesView::blank();
    v.set_title_footers(false);
    v.set_footers(&[1], &show(json!({ "number": true, "footer": "Draft" })));
    let info = |v: &SlidesView| v.slide_infos().iter().map(|s| (s.footers.number, s.footers.footer.is_some())).collect::<Vec<_>>();
    v.add_slide(1, None);
    v.add_template(2, "title");
    assert_eq!(info(&v), [(false, false), (true, true), (true, true), (false, false)]);
    v.set_title_footers(true);
    assert_eq!(info(&v), [(true, true); 4]);
    assert!(v.undo());
    assert_eq!(info(&v), [(false, false), (true, true), (true, true), (false, false)]);
    v.set_footers(&[2], &show(json!({ "footer": null })));
    v.add_slide(2, None);
    assert_eq!(info(&v)[3], (true, false), "only what every slide shows");
    let saved = SlidesView::open(&v.save().unwrap()).unwrap();
    assert!(!saved.on_titles());
}

#[test]
fn footers_stay_footers_with_another_theme_or_layout() {
    use serde_json::json;
    let mut v = SlidesView::blank();
    v.apply_theme("Harbor").unwrap();
    v.set_footers(&[0, 1], &show(json!({ "number": true, "footer": "Draft" })));
    v.set_title_footers(false);
    let before = v.slide_infos()[1].footers.clone();
    for theme in ["Default", "Grove"] {
        v.apply_theme(theme).unwrap();
        assert_eq!(v.slide_infos()[1].footers, before, "{theme}");
        for f in &v.slides()[1].frames {
            assert!(crate::resolve_xfrm(&v.doc, &v.slides()[1], f).is_some(), "{theme}: {}", f.name);
        }
    }
    let layout = |v: &SlidesView, name| crate::layout(&v.doc, name).unwrap().part.clone();
    v.set_active(1);
    let title = layout(&v, "Title Slide");
    v.apply_layout(&title);
    assert!(!v.slide_infos()[1].footers.number);
    // The only slide besides title slides says what the others have.
    assert!(v.undo());
    v.duplicate_slides(&[1]);
    v.apply_layout(&title);
    let content = layout(&v, "Title and Content");
    v.apply_layout(&content);
    assert_eq!(v.slide_infos()[2].footers, before);
}

#[test]
fn text_never_gets_smaller_than_a_file_can_say() {
    let mut v = SlidesView::blank();
    v.set_footers(&[1], &show(serde_json::json!({ "number": true })));
    v.set_size(914_400, 914_400, false);
    let saved = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&saved).unwrap();
    for part in pkg.part_names().filter(|p| p.ends_with(".xml")) {
        let xml = String::from_utf8_lossy(pkg.part(part).unwrap()).into_owned();
        for size in xml.split(" sz=\"").skip(1).filter_map(|s| s.split('"').next()?.parse::<i64>().ok()) {
            assert!(size >= 100, "{part}: {size}");
        }
    }
}

const SECTIONS: &str = r#"<p:extLst xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:ext uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}"><p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p14:section name="Intro" id="{A6E1BB0C-3B1A-4C52-9C5F-0A3C6F3B1D01}"><p14:sldIdLst><p14:sldId id="256"/><p14:sldId id="257"/></p14:sldIdLst></p14:section><p14:section name="Empty" id="{A6E1BB0C-3B1A-4C52-9C5F-0A3C6F3B1D02}"><p14:sldIdLst/></p14:section><p14:section name="Rest" id="{A6E1BB0C-3B1A-4C52-9C5F-0A3C6F3B1D03}"><p14:sldIdLst><p14:sldId id="258"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext><p:ext uri="{EFAFB233-063F-42B5-8137-9DF3F51BA10A}"><p15:sldGuideLst xmlns:p15="http://schemas.microsoft.com/office/powerpoint/2012/main"/></p:ext></p:extLst>"#;

/// Three slides in PowerPoint's sections: two in the first, none in the second, one in the third.
fn sectioned() -> Vec<u8> {
    let mut pkg = office_core::opc::Package::read(&deck(&[&["One"], &["Two"], &["Three"]])).unwrap();
    let main = pkg.main_part().unwrap();
    let mut pres = pkg.xml(&main).unwrap();
    pres.root.push(office_core::xml::parse_element(SECTIONS).unwrap());
    let kind = pkg.content_type(&main).unwrap().to_string();
    pkg.put_xml(&main, &pres, &kind);
    pkg.to_bytes().unwrap()
}

#[test]
fn sections_go_with_their_slides_and_save_as_powerpoint_has_them() {
    let list = |v: &SlidesView| v.sections().into_iter().map(|s| (s.name, s.count)).collect::<Vec<_>>();
    let is = |list: &[(&str, usize)]| list.iter().map(|(n, c)| (n.to_string(), *c)).collect::<Vec<_>>();
    let pres =
        |b: &[u8]| String::from_utf8(office_core::opc::Package::read(b).unwrap().part("ppt/presentation.xml").unwrap().to_vec()).unwrap();
    let original = sectioned();
    let mut v = SlidesView::open(&original).unwrap();
    assert_eq!(list(&v), is(&[("Intro", 2), ("Empty", 0), ("Rest", 1)]));
    assert_eq!(pres(&v.save().unwrap()), pres(&original));

    let texts = |v: &SlidesView| {
        v.slides().iter().map(|s| s.frames.first().map_or(String::new(), |f| f.paragraphs()[0].plain_text())).collect::<Vec<_>>()
    };
    v.duplicate_slides(&[1]);
    v.add_slide(3, None);
    assert_eq!(list(&v), is(&[("Intro", 3), ("Empty", 0), ("Rest", 2)]));
    let id = |v: &SlidesView, name: &str| v.sections().into_iter().find(|s| s.name == name).unwrap().id;
    // Into the empty one, without changing places.
    let empty = id(&v, "Empty");
    v.move_slide_to(2, 2, Some(&empty));
    assert_eq!(list(&v), is(&[("Intro", 2), ("Empty", 1), ("Rest", 2)]));
    let intro = id(&v, "Intro");
    v.move_section(&intro, 2);
    assert_eq!(list(&v), is(&[("Empty", 1), ("Rest", 2), ("Intro", 2)]));
    assert_eq!(texts(&v), ["Two", "Three", "", "One", "Two"]);
    let added = v.add_section(1, Some("More")).unwrap();
    assert_eq!(list(&v), is(&[("Empty", 1), ("Rest", 0), ("More", 2), ("Intro", 2)]));
    v.rename_section(&added, "A & B");
    let bytes = v.save().unwrap();
    let again = SlidesView::open(&bytes).unwrap();
    assert_eq!(list(&again), list(&v));
    let xml = pres(&bytes);
    assert!(xml.contains(r#"<p14:section name="A &amp; B" id="{"#), "{xml}");
    assert!(xml.contains("sldGuideLst") && xml.find("sectionLst") < xml.find("sldGuideLst"));
    // Every slide is in one section, in order.
    let ids = |s: &str| s.split("sldId ").skip(1).map(|s| s.split('"').nth(1).unwrap().to_string()).collect::<Vec<_>>();
    let (slides, sections) = xml.split_at(xml.find("<p14:sectionLst").unwrap());
    assert_eq!(ids(slides), ids(sections));

    v.remove_section(&added, true);
    assert_eq!(list(&v), is(&[("Empty", 1), ("Rest", 0), ("Intro", 2)]));
    let first = id(&v, "Empty");
    v.remove_section(&first, false);
    assert_eq!(list(&v), is(&[("Rest", 1), ("Intro", 2)]));
    v.remove_all_sections();
    assert!(!pres(&v.save().unwrap()).contains("sectionLst"));
    while v.undo() {}
    assert_eq!(list(&v), is(&[("Intro", 2), ("Empty", 0), ("Rest", 1)]));
    assert_eq!(pres(&v.save().unwrap()), pres(&original));
    while v.redo() {}
    assert!(v.sections().is_empty());
}

#[test]
fn the_first_section_leaves_the_slides_before_it_in_one() {
    let mut v = SlidesView::open(&deck(&[&["One"], &["Two"], &["Three"]])).unwrap();
    v.add_section(1, None);
    let list = |v: &SlidesView| v.sections().into_iter().map(|s| (s.name, s.count)).collect::<Vec<_>>();
    assert_eq!(list(&v), [("Default Section".to_string(), 1), ("Untitled Section".to_string(), 2)]);
    assert!(v.undo());
    assert!(v.sections().is_empty());
}

/// A saved copy and the changes made since, as crash recovery keeps them: they make the same deck, or
/// there's a new copy to make.
#[test]
fn recovery_has_sections_and_slides_as_they_were() {
    use office_engine::collab::JournalTake;
    let texts = |v: &SlidesView| {
        v.slides()
            .iter()
            .map(|s| s.frames.iter().flat_map(|f| f.paragraphs()).map(|p| p.plain_text()).collect::<String>())
            .collect::<Vec<_>>()
    };
    let list = |v: &SlidesView| v.sections().into_iter().map(|s| (s.name, s.count)).collect::<Vec<_>>();
    type Edit = fn(&mut SlidesView);
    let edits: [(Edit, Edit); 3] = [
        (
            |v| v.duplicate_slides(&[0]),
            |v| {
                let id = v.sections()[0].id.clone();
                v.move_section(&id, 2);
            },
        ),
        (
            |v| {
                let id = v.sections()[0].id.clone();
                v.remove_section(&id, true);
            },
            |v| assert!(v.undo()),
        ),
        (|v| v.duplicate_slides(&[1]), |v| _ = v.add_section(2, Some("New"))),
    ];
    for (i, (before, after)) in edits.into_iter().enumerate() {
        let mut v = SlidesView::open(&sectioned()).unwrap();
        before(&mut v);
        let saved = v.save().unwrap();
        v.recovery_start();
        after(&mut v);
        let recovered = match v.recovery_take() {
            JournalTake::Delta(delta) => {
                let mut copy = SlidesView::open(&saved).unwrap();
                assert!(copy.recovery_apply(&serde_json::from_str(&delta.to_string()).unwrap()), "{i}");
                copy
            }
            JournalTake::Invalidated => SlidesView::open(&v.save().unwrap()).unwrap(),
            JournalTake::Empty => panic!("{i}: nothing to recover"),
        };
        assert_eq!((texts(&recovered), list(&recovered)), (texts(&v), list(&v)), "{i}");
    }
}

#[test]
fn copies_of_slides_go_in_the_section_theyre_put_in() {
    let mut v = SlidesView::open(&sectioned()).unwrap();
    v.duplicate_slides(&[1, 2]);
    v.delete_slides(&[2]);
    let counts = |v: &SlidesView| v.sections().iter().map(|s| s.count).collect::<Vec<_>>();
    assert_eq!(counts(&v), [2, 0, 2]);
    assert_eq!(counts(&SlidesView::open(&v.save().unwrap()).unwrap()), [2, 0, 2]);
}

/// The theme new masters are made from.
pub(super) fn standard() -> Vec<u8> {
    std::fs::read(format!("{}/assets/themes/Standard.pptx", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// A themed deck, with its layouts read as slides.
pub(super) fn themed() -> SlidesView {
    let mut v = SlidesView::blank();
    v.apply_theme("Harbor").unwrap();
    let mut v = SlidesView::open(&v.save().unwrap()).unwrap();
    v.load_designs();
    v
}

pub(super) fn design(v: &SlidesView, name: &str) -> usize {
    v.design_infos().into_iter().find(|d| d.name == name && !d.master || name == "master" && d.master).unwrap().index
}

/// Every layout's and master's markup, in order, and the masters' lists.
fn design_parts(b: &[u8]) -> Vec<(String, String)> {
    let pkg = office_core::opc::Package::read(b).unwrap();
    let mut parts: Vec<String> =
        pkg.part_names().filter(|p| p.contains("slideLayout") || p.contains("slideMaster")).map(str::to_string).collect();
    parts.sort();
    parts.into_iter().map(|p| (p.clone(), String::from_utf8_lossy(pkg.part(&p).unwrap()).into_owned())).collect()
}

#[test]
fn formatting_on_a_master_reaches_the_slides_that_inherit_it() {
    let mut v = themed();
    let original = v.save().unwrap();
    let size = |v: &SlidesView, slide: usize| laid_out(v, slide)[0].1;
    let (first, second) = (size(&v, 0), size(&v, 1));
    let master = design(&v, "master");
    v.set_active(master);
    let title =
        v.slide(master).unwrap().frames.iter().find(|f| f.placeholder.as_ref().unwrap().kind.as_deref() == Some("title")).unwrap().id;
    v.select_frames(vec![title]);
    v.text_style(&serde_json::from_value(serde_json::json!({ "fontSize": 61, "underline": true })).unwrap());
    // Harbor's layouts each say their own size, but not underlines.
    let lined = |v: &SlidesView| crate::resolve(&v.doc, &v.slides()[1], &v.slides()[1].frames[0]).paragraphs[0].1[0].underline.is_some();
    assert_eq!((size(&v, 0), size(&v, 1), lined(&v)), (first, second, true));
    let bytes = v.save().unwrap();
    let xml = design_parts(&bytes).into_iter().find(|(p, _)| p.contains("slideMaster") && !p.contains("rels")).unwrap().1;
    let style = &xml[xml.find("<p:titleStyle").unwrap()..xml.find("</p:titleStyle>").unwrap()];
    assert!(style.contains(r#"sz="6100""#) && style.contains(r#"u="sng""#), "{style}");
    assert!(xml.contains("<p:sldLayoutIdLst>"));
    assert!(lined(&SlidesView::open(&bytes).unwrap()));
    // Typing in it changes only what it says there.
    assert!(v.select_text(title, office_engine::pos::Selection::caret(Pos::new(Path::top(0), 0))));
    v.insert_text("X");
    assert!(lined(&v));
    while v.undo() {}
    assert!(!lined(&v));
    for ((part, was), (_, now)) in design_parts(&original).iter().zip(design_parts(&v.save().unwrap())) {
        let xml = |s: &str| office_core::xml::parse_element(&s[s.find("?>").map_or(0, |i| i + 2)..]).unwrap();
        assert!(xml(was).same_content(&xml(&now)), "{part}\n{was}\n{now}");
    }
}

#[test]
fn a_layout_can_be_made_filled_and_used() {
    let mut v = themed();
    let names = |v: &SlidesView| crate::layouts(&v.doc).iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    let before = names(&v);
    let quote = design(&v, "Quote");
    assert!(v.add_layout(quote, false));
    assert_eq!(v.sel.active, quote + 1);
    assert_eq!(names(&v)[quote - DESIGNS], "Custom Layout");
    v.rename_design(quote + 1, "Two & more");
    v.insert_placeholder("body").unwrap();
    v.insert_placeholder("pic").unwrap();
    v.set_background(&[quote + 1], Some(&FillLook::Color { hex: "#112233".into() }));
    let layout = v.slide(quote + 1).unwrap().part.clone().unwrap();
    v.set_active(1);
    v.add_slide(1, Some(&layout));
    let slide = v.sel.active;
    assert_eq!(v.slides()[slide].frames.len(), 3);
    assert!(laid_out(&v, slide).iter().all(|(b, _)| b[2] > 0));
    let shown = serde_json::to_value(v.background(slide).unwrap()).unwrap();
    assert_eq!((&shown["own"], &shown["color"]), (&serde_json::json!(false), &serde_json::json!("#112233")));
    // Used, so it stays.
    assert!(!v.delete_layout(quote + 1));
    assert!(v.add_layout(quote + 1, true));
    v.move_layout(quote + 2, 0);
    let saved = v.save().unwrap();
    let again = SlidesView::open(&saved).unwrap();
    assert_eq!(names(&again), names(&v));
    assert_eq!(names(&v)[0], "1_Two & more");
    assert_eq!(laid_out(&again, slide), laid_out(&v, slide));
    // PowerPoint wants every id in the lists to be another.
    let pkg = office_core::opc::Package::read(&saved).unwrap();
    let all = pkg.part_names().filter(|p| p.ends_with("presentation.xml") || p.contains("slideMaster") && !p.contains("rels"));
    let ids: Vec<String> = all
        .flat_map(|p| {
            let root = pkg.xml(p).unwrap().root;
            let lists = ["sldMasterIdLst", "sldLayoutIdLst"].map(|l| root.child(ns::P, l).cloned());
            lists.into_iter().flatten().flat_map(|l| l.elements().map(|e| e.attr("id").unwrap().to_string()).collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "{ids:?}");
    assert!(v.delete_layout(DESIGNS + 1));
    assert!(!names(&v).contains(&"1_Two & more".to_string()));
    let done = names(&v);
    while v.undo() {}
    assert_eq!(names(&v), before);
    while v.redo() {}
    assert_eq!(names(&v), done);
    assert_eq!(names(&SlidesView::open(&v.save().unwrap()).unwrap()), done);
}

#[test]
fn a_picture_on_a_layout_is_in_the_file_once() {
    let mut v = themed();
    let at = design(&v, "Quote");
    v.set_active(at);
    let id = v.insert_image(vec![0x89, 0x50, 0x4E, 0x47, 1, 2, 3], "image/png", 10.0, 10.0, "Dot");
    let mut host = FixedMeasurer::default();
    for _ in 0..3 {
        v.move_frames(&mut host, &[id], 3.0, 0.0);
    }
    let pictures = |v: &mut SlidesView| {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let part = v.slide(at).unwrap().part.clone().unwrap();
        let rels = pkg.rels(&part).unwrap().0.iter().filter(|r| r.rel_type.ends_with("/image")).count();
        (pkg.part_names().filter(|p| p.contains("/media/")).count(), rels)
    };
    assert_eq!(pictures(&mut v), (1, 1));
    v.select_frames(vec![id]);
    v.delete_frames();
    assert_eq!(pictures(&mut v), (0, 0));
    assert!(v.undo());
    assert_eq!(pictures(&mut v), (1, 1));
}

#[test]
fn what_a_deleted_placeholder_placed_stays_where_it_was() {
    let mut v = themed();
    let places = |v: &SlidesView| {
        (0..v.slides().len()).map(|i| laid_out(v, i).into_iter().map(|(at, _)| at).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let two = crate::layout(&v.doc, "Two Content").unwrap().part.clone();
    v.add_slide(1, Some(&two));
    let before = places(&v);
    for name in ["Two Content", "master"] {
        let at = design(&v, name);
        v.set_active(at);
        let ids = v.slide(at).unwrap().frames.iter().filter(|f| f.placeholder.is_some()).map(|f| f.id).collect();
        v.select_frames(ids);
        v.delete_frames();
        assert_eq!(places(&v), before, "{name}");
        assert_eq!(places(&SlidesView::open(&v.save().unwrap()).unwrap()), before, "{name}, saved");
    }
    assert!(v.undo() && v.undo());
    assert!(v.slides()[2].frames.iter().all(|f| f.shape.xfrm.is_none()));
    assert_eq!(places(&v), before);
}

#[test]
fn layouts_are_there_after_a_crash() {
    use office_engine::collab::JournalTake;
    let mut v = themed();
    let saved = v.save().unwrap();
    v.recovery_start();
    let quote = design(&v, "Quote");
    v.add_layout(quote, true);
    v.insert_image(vec![0x89, 0x50, 0x4E, 0x47, 1, 2, 3], "image/png", 10.0, 10.0, "Dot");
    v.insert_placeholder("body");
    let copied = design(&v, "1_Quote");
    v.add_layout(copied, true);
    v.move_layout(copied, 0);
    let JournalTake::Delta(delta) = v.recovery_take() else { panic!("no delta") };
    let mut copy = SlidesView::open(&saved).unwrap();
    assert!(copy.recovery_apply(&serde_json::from_str(&delta.to_string()).unwrap()));
    // Wherever each says its namespaces.
    let markup = |v: &mut SlidesView| {
        let parts = design_parts(&v.save().unwrap()).into_iter();
        let bare = |(part, xml): (String, String)| {
            let mut root = office_core::xml::parse_element(&xml[xml.find("?>").map_or(0, |i| i + 2)..]).unwrap();
            commands::drop_ns_decls(&mut root);
            (part, root.to_xml_string())
        };
        parts.map(bare).collect::<Vec<_>>()
    };
    for (a, b) in markup(&mut copy).into_iter().zip(markup(&mut v)) {
        assert_eq!(a, b);
    }
}

#[test]
fn pictures_on_layouts_stay_themselves_after_reopening() {
    use office_engine::collab::JournalTake;
    let pictures = |b: &[u8]| {
        let pkg = office_core::opc::Package::read(b).unwrap();
        let mut all: Vec<Vec<u8>> = pkg.part_names().filter(|p| p.contains("/media/")).map(|p| pkg.part(p).unwrap().to_vec()).collect();
        all.sort();
        all
    };
    let (one, two) = (vec![0x89, 0x50, 0x4E, 0x47, 1], vec![0x89, 0x50, 0x4E, 0x47, 2]);
    let mut v = themed();
    v.set_active(design(&v, "Quote"));
    v.insert_image(one.clone(), "image/png", 10.0, 10.0, "One");
    let saved = v.save().unwrap();

    let mut v = SlidesView::open(&saved).unwrap();
    v.recovery_start();
    v.load_designs();
    v.set_active(design(&v, "Closing"));
    v.insert_image(two.clone(), "image/png", 10.0, 10.0, "Two");
    assert_eq!(pictures(&v.save().unwrap()), [one.clone(), two.clone()]);
    // The one in the file already isn't kept again.
    let JournalTake::Delta(delta) = v.recovery_take() else { panic!("no delta") };
    let delta: serde_json::Value = serde_json::from_str(&delta.to_string()).unwrap();
    assert_eq!(delta["media"].as_array().unwrap().iter().filter(|m| m["bytes"].is_string()).count(), 1);
    let mut copy = SlidesView::open(&saved).unwrap();
    assert!(copy.recovery_apply(&delta));
    assert_eq!(pictures(&copy.save().unwrap()), [one, two]);
}

#[test]
fn a_masters_own_list_style_and_markup_take_what_is_set() {
    let mut pkg = office_core::opc::Package::read(&themed().save().unwrap()).unwrap();
    let part = pkg.part_names().find(|p| p.contains("slideMasters/") && p.ends_with(".xml")).unwrap().to_string();
    let mut xml = pkg.xml(&part).unwrap();
    let tree = xml.root.child_mut(ns::P, "cSld").unwrap().child_mut(ns::P, "spTree").unwrap();
    let is_title = |e: &Element| e.path(ns::P, &["nvSpPr", "nvPr", "ph"]).is_some_and(|p| p.attr("type") == Some("title"));
    let title = tree.children.iter_mut().find_map(|n| match n {
        office_core::xml::Node::Element(e) if is_title(e) => Some(e),
        _ => None,
    });
    let body = title.unwrap().child_mut(ns::P, "txBody").unwrap();
    let said = |name: &str| {
        Element::new(ns::A, name).with_child(Element::new(ns::A, "defRPr").with_attr("", "sz", "3000").with_attr("", "spc", "50"))
    };
    body.remove_children(ns::A, "lstStyle");
    body.children.insert(1, office_core::xml::Node::Element(Element::new(ns::A, "lstStyle").with_child(said("lvl1pPr"))));
    let p = body.child_mut(ns::A, "p").unwrap();
    p.remove_children(ns::A, "pPr");
    p.children.insert(0, office_core::xml::Node::Element(said("pPr").with_attr("", "fontAlgn", "base")));
    pkg.put_xml(&part, &xml, office_core::opc::content_types::types::PPTX_MASTER);

    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.load_designs();
    let at = design(&v, "master");
    v.set_active(at);
    let id =
        v.slide(at).unwrap().frames.iter().find(|f| f.placeholder.as_ref().is_some_and(|p| p.kind.as_deref() == Some("title"))).unwrap().id;
    v.select_frames(vec![id]);
    v.text_style(&serde_json::from_value(serde_json::json!({ "fontSize": 28 })).unwrap());
    let shown = |v: &SlidesView| {
        let s = v.slide(at).unwrap();
        let r = crate::resolve(&v.doc, s, s.frames.iter().find(|f| f.id == id).unwrap());
        r.paragraphs[0].1[0].size.map(|s| s.points())
    };
    assert_eq!(shown(&v), Some(28.0));
    let saved = v.save().unwrap();
    let xml = String::from_utf8(office_core::opc::Package::read(&saved).unwrap().part(&part).unwrap().to_vec()).unwrap();
    // What it doesn't know stays.
    assert_eq!(xml.matches("spc=\"50\"").count(), 2, "{xml}");
    assert!(xml.contains("fontAlgn=\"base\""), "{xml}");
}

/// Alt text goes on every kind of object, a chart's in each version of it there is, and a slide with
/// none changed stays as it was.
#[test]
fn alt_text_goes_on_every_kind_of_object() {
    use office_core::drawing::AltText;
    let alt = |text: &str, decorative| AltText { text: text.into(), decorative };
    let part = "ppt/slides/slide1.xml";
    let mut v = SlidesView::open(&chart_deck("<c:barChart/>", false)).unwrap();
    v.insert_shape("rect", false, [false; 2]);
    v.insert_table(2, 2);
    v.insert_image(vec![0u8; 4], "image/png", 10.0, 10.0, "p");
    let mut host = FixedMeasurer::default();
    let ids: Vec<u32> = v.slides()[0].frames.iter().map(|f| f.id).collect();
    assert!(ids.len() >= 5);
    for (i, id) in ids.iter().enumerate() {
        v.set_alt_text(*id, &alt(&format!("Object {i}"), i == 1));
    }
    let bytes = v.save().unwrap();
    let mut again = SlidesView::open(&bytes).unwrap();
    let read = |v: &mut SlidesView, host: &mut FixedMeasurer| v.elements(host, 0).into_iter().map(|e| e.alt.unwrap()).collect::<Vec<_>>();
    let want: Vec<AltText> = (0..ids.len()).map(|i| if i == 1 { alt("", true) } else { alt(&format!("Object {i}"), false) }).collect();
    assert_eq!(read(&mut again, &mut host), want);
    assert_eq!(read(&mut v, &mut host), want);
    v.undo();
    assert_eq!(read(&mut v, &mut host).last(), Some(&alt("", false)));
    // Clearing takes the attribute out.
    for id in &ids {
        again.set_alt_text(*id, &alt("", false));
    }
    let pkg = office_core::opc::Package::read(&again.save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    assert!(!xml.contains("descr=") && !xml.contains("decorative"), "{xml}");

    // What Writan made an object from stays.
    again.insert_math(
        "writan:latex:{}",
        "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"/>",
        "x",
        10.0,
        10.0,
    );
    let math = again.slides()[0].frames.last().unwrap().id;
    again.set_alt_text(math, &alt("gone", false));
    assert_eq!(again.frame(math).unwrap().description.as_deref(), Some("writan:latex:{}"));
}

#[test]
fn layouts_changed_before_the_snapshot_are_there_after_a_crash() {
    use office_engine::collab::JournalTake;
    let mut v = themed();
    let at = design(&v, "Quote");
    v.set_active(at);
    v.insert_shape("rect", false, [false; 2]);
    v.insert_placeholder("body");
    v.insert_image(vec![0x89, 0x50, 0x4E, 0x47, 1], "image/png", 10.0, 10.0, "One");
    let saved = v.save().unwrap();
    v.recovery_start();
    let mut copy = SlidesView::open(&saved).unwrap();
    let id = v.slide(at).unwrap().frames.last().unwrap().id;
    for step in 0..3 {
        match step {
            0 => v.move_frames(&mut FixedMeasurer::default(), &[id], 5.0, 5.0),
            1 => v.rename_design(at, "Renamed"),
            _ => assert!(v.undo() && v.undo() && v.undo()),
        }
        let JournalTake::Delta(delta) = v.recovery_take() else { panic!("no delta") };
        assert!(copy.recovery_apply(&serde_json::from_str(&delta.to_string()).unwrap()), "{step}");
        let shown = |v: &mut SlidesView| {
            let v = SlidesView::open(&v.save().unwrap()).map(|mut v| {
                v.load_designs();
                v
            });
            v.unwrap().slide(at).unwrap().clone()
        };
        let (a, b) = (shown(&mut v), shown(&mut copy));
        assert!(office_engine::merge::same(&a, &b), "{step}");
    }
}

#[test]
fn bullets_on_a_layout_turn_on_and_off() {
    let mut v = themed();
    for name in ["Two Content", "master"] {
        let at = design(&v, name);
        v.set_active(at);
        let body = |f: &&Frame| crate::templates::family(f.placeholder.as_ref().and_then(|p| p.kind.as_deref()).unwrap_or("obj")) == "body";
        let id = v.slide(at).unwrap().frames.iter().find(|f| f.placeholder.is_some() && body(f)).unwrap().id;
        v.select_frames(vec![id]);
        let numbers = |v: &SlidesView| {
            let part = v.slide(at).unwrap().part.clone().unwrap();
            v.doc.package.as_ref().unwrap().xml(&part).unwrap().root.to_xml_string().matches("<a:buAutoNum").count()
        };
        let before = numbers(&v);
        v.toggle_bullets("numbered");
        assert!(numbers(&v) > before, "{name}");
        v.toggle_bullets("numbered");
        assert_eq!(numbers(&v), before, "{name}");
    }
}

#[test]
fn a_charts_text_goes_with_the_slide_size() {
    let title = r#"<c:legend><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1400"/></a:pPr></a:p></c:txPr></c:legend>"#;
    let deck = chart_deck_with_properties(&format!("<c:barChart>{CHART_SERIES}</c:barChart>"), false, title);
    let mut v = SlidesView::open(&deck).unwrap();
    let sizes = |v: &mut SlidesView| {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let root = pkg.xml(CHART_PART).unwrap().root;
        let order: Vec<String> = root.elements().map(|e| e.local.to_string()).collect();
        let whole = root.child(ns::C, "txPr").and_then(|t| t.descendant(ns::A, "defRPr")).and_then(|d| d.attr("sz")).map(str::to_string);
        let legend =
            root.descendant(ns::C, "legend").and_then(|t| t.descendant(ns::A, "defRPr")).and_then(|d| d.attr("sz")).unwrap().to_string();
        (whole, legend, order)
    };
    let widest = |v: &mut SlidesView| {
        fn walk(items: &[Item], out: &mut f64) {
            for i in items {
                match i {
                    Item::Text { text, w, .. } if text == "April" => *out = w.max(*out),
                    Item::Group { items, .. } => walk(items, out),
                    _ => {}
                }
            }
        }
        let mut out = 0.0;
        walk(&v.paint(&mut FixedMeasurer::default(), 0).items, &mut out);
        out
    };
    let (was, drawn) = (sizes(&mut v), widest(&mut v));
    assert_eq!((was.0.as_deref(), was.1.as_str()), (None, "1400"));
    let size = v.slide_size();
    assert!(v.set_size(size.width.0 / 2, size.height.0 / 2, false));
    let now = sizes(&mut v);
    assert_eq!((now.0.as_deref(), now.1.as_str()), (Some("500"), "700"));
    // Where the schema wants it.
    assert_eq!(now.2, ["clrMapOvr", "chart", "txPr", "externalData"]);
    assert!((widest(&mut v) - drawn / 2.0).abs() < 0.6, "{} {drawn}", widest(&mut v));
    // Twice as big again is as it was.
    assert!(v.set_size(size.width.0, size.height.0, false));
    assert_eq!(sizes(&mut v).1, "1400");
    assert!(v.undo() && v.undo());
    assert_eq!(sizes(&mut v), was);
}

#[test]
fn a_chart_on_a_layout_is_edited_pasted_and_undone() {
    let deck = chart_deck(&format!("<c:barChart>{CHART_SERIES}</c:barChart>"), false);
    let mut from = SlidesView::open(&deck).unwrap();
    from.select_frames(vec![20]);
    let copied = from.copy_frames();
    // From another presentation.
    let mut v = themed();
    let before = v.save().unwrap();
    let at = design(&v, "Quote");
    v.set_active(at);
    assert!(v.paste_frames(&copied));
    let id = v.slide(at).unwrap().frames.last().unwrap().id;
    let edit = |series, point, value: &str| office_core::model::ChartEdit {
        field: office_core::model::ChartField::Value,
        series,
        point,
        value: value.into(),
    };
    let first = |v: &SlidesView| serde_json::to_value(v.chart_info(at, id).unwrap()).unwrap()["series"][0]["values"][0].as_f64().unwrap();
    assert_eq!(first(&v), 95.0);
    assert!(v.edit_chart(id, edit(0, 0, "42")) && v.edit_chart(id, edit(0, 0, "43")));
    let charts = |b: &[u8]| {
        let pkg = office_core::opc::Package::read(b).unwrap();
        pkg.part_names().filter(|p| !p.contains("_rels") && (p.contains("/charts/") || p.contains("/embeddings/"))).count()
    };
    let saved = v.save().unwrap();
    // The chart as it is now and its workbook, and none it was on the way.
    assert_eq!(charts(&saved), 2);
    let mut again = SlidesView::open(&saved).unwrap();
    again.load_designs();
    assert_eq!(first(&again), 43.0);
    again.set_active(at);
    assert!(again.edit_chart(id, edit(0, 0, "44")));
    again.move_frames(&mut FixedMeasurer::default(), &[id], 5.0, 5.0);
    assert_eq!(
        first(
            &SlidesView::open(&again.save().unwrap())
                .map(|mut v| {
                    v.load_designs();
                    v
                })
                .unwrap()
        ),
        44.0
    );
    assert!(again.undo() && again.undo());
    assert_eq!(first(&again), 43.0);
    assert_eq!(charts(&again.save().unwrap()), 2);
    // Its text goes with the slide size, and back.
    let text = |v: &mut SlidesView| {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let part = pkg.part_names().find(|p| p.contains("/charts/design-") && p.ends_with(".xml")).unwrap().to_string();
        assert_eq!(charts(&pkg.to_bytes().unwrap()), 2);
        let root = pkg.xml(&part).unwrap().root;
        root.child(ns::C, "txPr").and_then(|t| t.descendant(ns::A, "defRPr")).and_then(|d| d.attr("sz")).map(str::to_string)
    };
    let size = v.slide_size();
    assert_eq!(text(&mut v), None);
    assert!(v.set_size(size.width.0 / 2, size.height.0 / 2, false));
    assert_eq!((text(&mut v).as_deref(), first(&v)), (Some("500"), 43.0));
    assert!(v.undo());
    assert_eq!((text(&mut v), first(&v)), (None, 43.0));
    assert!(v.undo() && v.undo());
    assert_eq!(first(&v), 95.0);
    assert!(v.undo());
    assert_eq!(charts(&v.save().unwrap()), 0);
    assert_eq!(design_parts(&v.save().unwrap()).len(), design_parts(&before).len());
}

#[test]
fn pictures_and_links_on_layouts_are_replaced_like_a_slides() {
    let mut v = themed();
    let at = design(&v, "Quote");
    v.set_active(at);
    v.insert_image(vec![1], "image/png", 10.0, 10.0, "One");
    let media = |v: &SlidesView| match &v.slide(at).unwrap().frames.last().unwrap().content {
        FrameContent::Picture { image } => image.media.clone(),
        _ => panic!(),
    };
    let new = v.replace_media(&media(&v), vec![2], "image/png", None).unwrap();
    assert_eq!(media(&v), new);
    let id = v.insert_linked_image("writan:excel-link:x", vec![3], "image/png", 100.0, 50.0, "Chart");
    assert_eq!(v.linked_tags().iter().filter(|t| t.0 == at && t.1 == id).count(), 1);
    assert!(v.update_linked_image("writan:excel-link:x", vec![4], "image/png"));
    // Found again though nobody has opened the layouts yet.
    assert_eq!(SlidesView::open(&v.save().unwrap()).unwrap().linked_tags().iter().map(|t| t.0).collect::<Vec<_>>(), [at]);
    assert!(v.clear_link_tag("writan:excel-link:x"));
    assert!(v.linked_tags().is_empty());
}

/// The ids in the lists of masters and layouts, and every relationship's target.
pub(super) fn lists(b: &[u8]) -> (Vec<String>, Vec<String>) {
    let pkg = office_core::opc::Package::read(b).unwrap();
    let all = pkg.part_names().filter(|p| p.ends_with("presentation.xml") || p.contains("slideMasters/") && !p.contains("rels"));
    let mut ids = Vec::new();
    for p in all {
        let root = pkg.xml(p).unwrap().root;
        for list in ["sldMasterIdLst", "sldLayoutIdLst"] {
            ids.extend(root.child(ns::P, list).into_iter().flat_map(|l| l.elements()).map(|e| e.attr("id").unwrap().to_string()));
        }
    }
    let mut missing = Vec::new();
    for p in pkg.part_names().filter(|p| !p.ends_with(".rels")) {
        missing.extend(pkg.rels(p).unwrap().0.iter().filter(|r| !r.external).filter_map(|r| {
            let to = office_core::opc::names::resolve(p, &r.target);
            (!pkg.has(&to)).then(|| format!("{p}: {to}"))
        }));
    }
    (ids, missing)
}

#[test]
fn masters_are_added_copied_named_and_deleted() {
    let mut v = themed();
    let before = v.save().unwrap();
    let masters = |v: &SlidesView| v.design_infos().into_iter().filter(|d| d.master).map(|d| d.name).collect::<Vec<_>>();
    let first = design(&v, "master");
    assert!(!v.delete_master(first), "the only one stays");
    assert!(v.new_master(&standard()).unwrap());
    let new = v.sel.active;
    assert!(v.design_infos()[new - DESIGNS].master);
    let layout = v.slide(new + 1).unwrap().part.clone().unwrap();
    assert!(v.copy_master(first));
    let copy = v.sel.active;
    assert_eq!(masters(&v), ["Harbor", "Standard", "1_Harbor"]);
    assert!(v.move_master(copy, 0));
    assert_eq!((masters(&v), v.sel.active), (vec!["1_Harbor".to_string(), "Harbor".into(), "Standard".into()], DESIGNS));
    let mut moved = SlidesView::open(&v.save().unwrap()).unwrap();
    assert_eq!(moved.doc.theme.as_ref().unwrap().name, "1_Harbor");
    moved.load_designs();
    assert_eq!(masters(&moved), ["1_Harbor", "Harbor", "Standard"]);
    assert!(v.undo());
    assert_eq!((masters(&v), v.sel.active), (vec!["Harbor".to_string(), "Standard".into(), "1_Harbor".into()], copy));
    v.rename_design(copy, "Mine");
    // A slide on one of them is on its theme, and keeps it from being deleted.
    v.set_active(1);
    v.add_slide(1, Some(&layout));
    assert!(v.set_theme_color(2, "accent1", "#123456") && v.set_theme_font(2, "heading", "Georgia"));
    assert!(!v.delete_master(new));
    let saved = v.save().unwrap();
    let (ids, missing) = lists(&saved);
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!((unique.len(), missing), (ids.len(), Vec::<String>::new()));
    let mut again = SlidesView::open(&saved).unwrap();
    again.load_designs();
    assert_eq!(masters(&again), ["Harbor", "Standard", "Mine"]);
    let look = |v: &SlidesView, at| {
        (v.theme_at(at).unwrap().scheme_color("accent1").unwrap().hex(), v.theme_at(at).unwrap().fonts.major.latin.clone())
    };
    assert_eq!(look(&again, 2), ("123456".into(), "Georgia".into()));
    assert_ne!(look(&again, 1), look(&again, 2));
    // The first one can go too, once nothing is on it: the deck's theme is then the next one's.
    for slide in [0, 1] {
        again.set_active(slide);
        again.apply_layout(&layout);
    }
    assert!(again.delete_master(DESIGNS));
    assert_eq!(again.doc.theme.as_ref().unwrap().name, "Standard");
    let opened = SlidesView::open(&again.save().unwrap()).unwrap();
    assert_eq!(opened.doc.theme.as_ref().unwrap().name, "Standard");
    assert_eq!(lists(&again.save().unwrap()).1, Vec::<String>::new());
    while again.undo() {}
    assert_eq!(design_parts(&again.save().unwrap()).len(), design_parts(&saved).len());
    assert_eq!(masters(&again), ["Harbor", "Standard", "Mine"]);
    while v.undo() {}
    let names = |b: &[u8]| {
        let mut all: Vec<String> = office_core::opc::Package::read(b).unwrap().part_names().map(str::to_string).collect();
        all.sort();
        all
    };
    assert_eq!(names(&v.save().unwrap()), names(&before));
    assert_eq!(v.doc.theme.as_ref().unwrap().name, "Harbor");
}

#[test]
fn masters_and_themes_are_there_after_a_crash() {
    use office_engine::collab::JournalTake;
    let mut v = themed();
    let saved = v.save().unwrap();
    v.recovery_start();
    v.new_master(&standard()).unwrap();
    let new = v.sel.active;
    v.set_theme_color(new, "accent2", "#00FF00");
    v.insert_shape("rect", false, [false; 2]);
    let JournalTake::Delta(delta) = v.recovery_take() else { panic!("no delta") };
    let mut copy = SlidesView::open(&saved).unwrap();
    assert!(copy.recovery_apply(&serde_json::from_str(&delta.to_string()).unwrap()));
    assert_eq!(copy.theme_at(new).unwrap(), v.theme_at(new).unwrap());
    assert_eq!(copy.slide(new).unwrap().frames.len(), v.slide(new).unwrap().frames.len());
}

#[test]
fn backgrounds_of_every_kind_are_set_saved_and_undone() {
    let mut v = themed();
    let at = design(&v, "Two Content");
    v.set_active(1);
    let pictures = |b: &[u8]| office_core::opc::Package::read(b).unwrap().part_names().filter(|p| p.contains("/media/")).count();
    let kinds = [
        FillLook::Color { hex: "#112233".into() },
        FillLook::Gradient(GradientLook {
            stops: vec![(0.0, "#FF0000".into()), (30.0, "#FFFFFF80".into()), (100.0, "#0000FF".into())],
            path: None,
            angle: 90.0,
            from: "center".into(),
            turns: true,
        }),
        FillLook::Pattern { preset: "wave".into(), fore: "#000000".into(), back: "#FFFF00".into() },
    ];
    let fill = |v: &SlidesView, at| {
        serde_json::from_value::<Option<FillLook>>(serde_json::to_value(v.background(at).unwrap()).unwrap()["fill"].clone()).unwrap()
    };
    for index in [1, at] {
        let was = fill(&v, index);
        for kind in &kinds {
            v.set_background(&[index], Some(kind));
            let mut again = SlidesView::open(&v.save().unwrap()).unwrap();
            again.load_designs();
            assert_eq!((fill(&v, index), fill(&again, index)), (Some(kind.clone()), Some(kind.clone())));
        }
        background_picture(&mut v, index, vec![0x89, 0x50, 0x4E, 0x47, 9]);
        let saved = v.save().unwrap();
        assert_eq!(pictures(&saved), 1);
        let mut again = SlidesView::open(&saved).unwrap();
        again.load_designs();
        assert!(matches!(fill(&again, index), Some(FillLook::Picture { .. })));
        assert_eq!(lists(&saved).1, Vec::<String>::new());
        v.show_master_shapes(&[index], false);
        assert_eq!(serde_json::to_value(v.background(index).unwrap()).unwrap()["master"], serde_json::json!(false));
        for _ in 0..5 {
            assert!(v.undo());
        }
        assert_eq!(fill(&v, index), was);
    }
    // Not one that doesn't exist.
    v.set_background(&[1], Some(&FillLook::Pattern { preset: "nope".into(), fore: "#000000".into(), back: "#ffffff".into() }));
    v.set_background(&[1], Some(&picture_look("nope")));
    assert!(!v.can_undo());
}

#[test]
fn slides_with_a_new_picture_are_there_after_a_crash() {
    use office_engine::collab::JournalTake;
    let mut v = themed();
    v.set_active(1);
    let id = v.insert_image(vec![0x89, 0x50, 0x4E, 0x47, 1], "image/png", 10.0, 10.0, "One");
    background_picture(&mut v, 0, vec![0x89, 0x50, 0x4E, 0x47, 2]);
    let saved = v.save().unwrap();
    v.recovery_start();
    let mut copy = SlidesView::open(&saved).unwrap();
    for step in 0..4 {
        match step {
            0 => v.move_frames(&mut FixedMeasurer::default(), &[id], 5.0, 5.0),
            1 => _ = v.insert_shape("rect", false, [false; 2]),
            2 => v.show_master_shapes(&[0], false),
            _ => assert!(v.undo() && v.undo() && v.undo()),
        }
        let JournalTake::Delta(delta) = v.recovery_take() else { panic!("no delta") };
        // Each picture goes along once.
        let bytes = delta["media"].as_array().unwrap().iter().filter(|m| m["bytes"].is_string()).count();
        assert_eq!(bytes, usize::from(step == 0 || step == 2), "{step}");
        assert!(copy.recovery_apply(&serde_json::from_str(&delta.to_string()).unwrap()), "{step}");
        assert_eq!(copy.slides()[1].frames.len(), v.slides()[1].frames.len(), "{step}");
        assert_eq!(serde_json::to_value(copy.background(0)).unwrap()["master"], serde_json::to_value(v.background(0)).unwrap()["master"]);
    }
    let pictures = |v: &mut SlidesView| {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let mut all: Vec<_> = pkg.part_names().filter(|p| p.contains("/media/")).map(|p| pkg.part(p).unwrap().to_vec()).collect();
        all.sort();
        all
    };
    let mine = pictures(&mut v);
    assert!(mine.iter().all(|p| pictures(&mut copy).contains(p)));
}

#[test]
fn a_chart_on_a_slide_and_a_layout_is_two() {
    use office_core::model::{ChartEdit, ChartField};
    use office_engine::collab::JournalTake;
    let mut v = SlidesView::open(&chart_deck(&format!("<c:barChart>{CHART_SERIES}</c:barChart>"), false)).unwrap();
    v.select_frames(vec![20]);
    let copied = v.copy_frames();
    v.load_designs();
    let at = v.design_infos().into_iter().find(|d| !d.master).unwrap().index;
    v.set_active(at);
    assert!(v.paste_frames(&copied));
    let id = v.slide(at).unwrap().frames.last().unwrap().id;
    let first =
        |v: &SlidesView, at, id| serde_json::to_value(v.chart_info(at, id).unwrap()).unwrap()["series"][0]["values"][0].as_f64().unwrap();
    let edit = |value: &str| ChartEdit { field: ChartField::Value, series: 0, point: 0, value: value.into() };
    v.set_active(0);
    assert!(v.edit_chart(20, edit("7")));
    let open = |b: &[u8]| {
        let mut v = SlidesView::open(b).unwrap();
        v.load_designs();
        v
    };
    let again = open(&v.save().unwrap());
    assert_eq!((first(&again, 0, 20), first(&again, at, id)), (7.0, 95.0));
    // Edited there too, and moved after a snapshot: a delta couldn't bring the chart it was.
    v.set_active(at);
    assert!(v.edit_chart(id, edit("8")));
    let _ = v.save().unwrap();
    v.recovery_start();
    v.move_frames(&mut FixedMeasurer::default(), &[id], 5.0, 5.0);
    assert!(matches!(v.recovery_take(), JournalTake::Invalidated));
    let again = open(&v.save().unwrap());
    assert_eq!((first(&again, 0, 20), first(&again, at, id)), (7.0, 8.0));
}

#[test]
fn a_theme_two_masters_share_stays_when_one_goes() {
    let mut v = themed();
    let at = design(&v, "master");
    assert!(v.copy_master(at));
    let saved = v.save().unwrap();
    // As an imported file can have it: both on the first one's.
    let mut pkg = office_core::opc::Package::read(&saved).unwrap();
    let masters: Vec<String> =
        pkg.part_names().filter(|p| p.contains("slideMasters/") && p.ends_with(".xml")).map(str::to_string).collect();
    let theme = pkg.related(&masters[0], "theme").unwrap()[0].1.clone();
    let mut rels = pkg.rels(&masters[1]).unwrap();
    rels.0.iter_mut().filter(|r| r.is("theme")).for_each(|r| r.target = office_core::opc::names::relative(&masters[1], &theme));
    pkg.put_rels(&masters[1], &rels);
    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    v.load_designs();
    let unused = v.design_infos().into_iter().rfind(|d| d.master && d.slides == 0).unwrap().index;
    assert!(v.delete_master(unused));
    assert_eq!(lists(&v.save().unwrap()).1, Vec::<String>::new());
    assert!(v.set_theme_color(0, "accent1", "#123456"));
    assert!(v.undo() && v.undo());
    assert_eq!(v.design_infos().iter().filter(|d| d.master).count(), 2);
    assert_eq!(lists(&v.save().unwrap()).1, Vec::<String>::new());
}

#[test]
fn an_edited_picture_loses_its_drawing_in_svg() {
    let mut v = SlidesView::open(&deck(&[&[]])).unwrap();
    v.insert_image(CLIPBOARD_PNG.to_vec(), "image/png", 100.0, 50.0, "Photo");
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let slide = pkg.part_names().find(|p| p.starts_with("ppt/slides/slide")).unwrap().to_string();
    let xml = String::from_utf8(pkg.part(&slide).unwrap().to_vec()).unwrap();
    let blip = xml.split("<a:blip ").nth(1).unwrap().split("/>").next().unwrap().to_string();
    let twin = r#"<a:extLst><a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rIdSvg"/></a:ext></a:extLst>"#;
    pkg.replace(&slide, xml.replace(&format!("<a:blip {blip}/>"), &format!("<a:blip {blip}>{twin}</a:blip>")).into_bytes()).unwrap();
    pkg.put("ppt/media/twin.svg", b"<svg/>".to_vec(), "image/svg+xml");
    // Another relationship to the picture comes first, as in some files.
    let mut rels = pkg.rels(&slide).unwrap();
    let own = rels.0.iter().find(|r| r.target.ends_with(".png")).unwrap().clone();
    let named = |id: &str, target: &str| office_core::opc::rels::Relationship { id: id.into(), target: target.into(), ..own.clone() };
    rels.0.insert(0, named("rIdFirst", &own.target));
    rels.0.push(named("rIdSvg", "../media/twin.svg"));
    pkg.put_rels(&slide, &rels);

    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    let svgs = |v: &mut SlidesView| {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        String::from_utf8(pkg.part(&slide).unwrap().to_vec()).unwrap().matches("svgBlip").count()
    };
    let media = |v: &SlidesView| match &v.slides()[0].frames[0].content {
        FrameContent::Picture { image } => image.media.clone(),
        _ => panic!("a picture"),
    };
    // Untouched it keeps it, and so does a copy, which names its media itself until it's saved.
    let id = v.slides()[0].frames[0].id;
    v.set_box(&mut FixedMeasurer::default(), id, Boxed { x: 20.0, y: 20.0, w: 100.0, h: 50.0, ..Default::default() });
    assert_eq!(svgs(&mut v), 1);
    v.select_frames(vec![id]);
    v.duplicate_frames();
    assert_eq!(svgs(&mut v), 2);
    // The edited one is what PowerPoint shows, in both.
    let was = media(&v);
    v.replace_media(&was, [CLIPBOARD_PNG, &[0]].concat(), "image/png", None).unwrap();
    assert_eq!(svgs(&mut v), 0);
    v.undo();
    assert_eq!(svgs(&mut v), 2, "undo brings them back");
}

struct OnDemandReset;
impl Drop for OnDemandReset {
    fn drop(&mut self) {
        on_demand::set_here(true);
    }
}

fn simple_fade_markup() -> String {
    let ns = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
    let tgt = "<p:tgtEl><p:spTgt/></p:tgtEl>";
    format!(
        r#"<p:cTn {ns} presetID="10" presetClass="entr" presetSubtype="0" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn dur="500"/>{tgt}</p:cBhvr></p:animEffect></p:childTnLst></p:cTn>"#
    )
}

#[test]
fn notes_on_duplicated_slide_survive_subsequent_edits() {
    let mut v = SlidesView::open(&deck(&[&["Original"]])).unwrap();
    v.duplicate_slides(&[0]);
    v.set_active(1);
    v.insert_shape("rect", true, [false; 2]);
    v.set_notes(1, "Keep these speaker notes");
    v.insert_shape("rect", true, [false; 2]);
    let saved = v.save().unwrap();
    let reopened = SlidesView::open(&saved).unwrap();
    assert_eq!(reopened.slide_infos()[1].notes, "Keep these speaker notes");
}

#[test]
fn collab_animation_and_move_merge_without_on_demand() {
    let bytes = deck(&[&["One"], &["Two"]]);
    let base_view = SlidesView::open(&bytes).unwrap();
    let mut anim_view = SlidesView::open(&bytes).unwrap();
    let mut move_view = SlidesView::open(&bytes).unwrap();
    let mut host = FixedMeasurer::default();
    let op = crate::timing::Op::Add {
        frame: 2,
        paragraphs: false,
        markup: simple_fade_markup(),
        start: crate::timing::Start::Click,
        trigger: None,
        at: None,
    };
    anim_view.animate(0, &op).unwrap();
    move_view.move_frames(&mut host, &[2], 60.0, 40.0);

    let _reset = OnDemandReset;
    on_demand::set_here(false);
    let merged = collab::merge_slide(&base_view.slides()[0], &move_view.slides()[0], &anim_view.slides()[0], true)
        .expect("merge must succeed without on-demand loaded");
    assert_eq!(merged.frames[0].shape.xfrm, move_view.slides()[0].frames[0].shape.xfrm);
    assert!(crate::timing::has(&merged));
}

#[test]
fn connectors_and_animations_preserved_when_editing_without_on_demand() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let a = v.insert_shape("rect", true, [false; 2]);
    v.set_box(&mut host, a, Boxed { x: 100.0, y: 100.0, w: 100.0, h: 100.0, ..Default::default() });
    let b = v.insert_shape("rect", true, [false; 2]);
    v.set_box(&mut host, b, Boxed { x: 400.0, y: 300.0, w: 100.0, h: 100.0, ..Default::default() });
    let line = v.insert_shape("bentConnector3", false, [false, true]);
    assert!(v.set_end(line, 0, [0.0; 2], Some((a, 3))) && v.set_end(line, 1, [0.0; 2], Some((b, 1))));
    let op = crate::timing::Op::Add {
        frame: a,
        paragraphs: false,
        markup: simple_fade_markup(),
        start: crate::timing::Start::Click,
        trigger: None,
        at: None,
    };
    v.animate(0, &op).unwrap();
    let line_before = v.frame(line).unwrap().shape.xfrm.clone();

    {
        let _reset = OnDemandReset;
        on_demand::set_here(false);
        v.move_frames(&mut host, &[b], 80.0, 50.0);
        assert_ne!(v.frame(line).unwrap().shape.xfrm, line_before, "connector must follow moved shape");
        v.select_frames(vec![a]);
        v.duplicate_frames();
    }

    let reopened = SlidesView::open(&v.save().unwrap()).unwrap();
    assert_ne!(reopened.frame(line).unwrap().shape.xfrm, line_before);
    assert_eq!(reopened.animations(0)[0].effects.len(), 2, "duplicated shape must keep its animation");
}

#[test]
fn chart_placeholder_not_cached_and_replaced_on_demand_arrived() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&chart_deck(&format!("<c:barChart>{CHART_SERIES}</c:barChart>"), false)).unwrap();
    {
        let _reset = OnDemandReset;
        on_demand::set_here(false);
        let placeholder_paint = v.paint(&mut host, 0);
        assert!(on_demand::wanted());
        assert!(!texts(&placeholder_paint.items).iter().any(|t| t.contains("April")));
        on_demand::arrived();
        v.on_demand_arrived();
        let real_paint = v.paint(&mut host, 0);
        assert!(texts(&real_paint.items).iter().any(|t| t.contains("April")), "real chart must render after arrival");
    }
}

#[test]
fn autofit_updates_attached_connector_in_elements_cache() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let box_id = v.insert_text_box();
    v.set_box(&mut host, box_id, Boxed { x: 100.0, y: 100.0, w: 120.0, h: 30.0, ..Default::default() });
    if let FrameContent::Shape { text: Some(body), .. } = &mut find_frame_mut(&mut v.slides_mut()[0].frames, box_id).unwrap().content {
        let pr = r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:bodyPr><a:spAutoFit/></a:bodyPr></p:txBody>"#;
        body.origin = office_core::model::Origin::new(office_core::xml::parse_element(pr).unwrap());
    }
    let target = v.insert_shape("rect", true, [false; 2]);
    v.set_box(&mut host, target, Boxed { x: 400.0, y: 100.0, w: 100.0, h: 100.0, ..Default::default() });
    let line = v.insert_shape("straightConnector1", false, [false, true]);
    assert!(v.set_end(line, 0, [0.0; 2], Some((box_id, 2))) && v.set_end(line, 1, [0.0; 2], Some((target, 1))));
    let before_els = v.elements(&mut host, 0);
    let line_id = line.to_string();
    let before_h = before_els.iter().find(|e| e.id == line_id).unwrap().height;

    v.begin_edit(&mut host, box_id, None);
    for _ in 0..8 {
        v.insert_text("Line of text");
        v.enter();
    }
    v.fit_text(&mut host);

    let after_els = v.elements(&mut host, 0);
    let cached_line = after_els.iter().find(|e| e.id == line_id).unwrap();
    let actual_box = Boxed::of(v.frame(line).unwrap().shape.xfrm.as_ref().unwrap());
    assert!(actual_box.h > before_h + 10.0, "expected connector height to grow after autofit ({} -> {})", before_h, actual_box.h);
    assert!((cached_line.height - actual_box.h).abs() < 0.5, "cached height {} != actual {}", cached_line.height, actual_box.h);
    assert!((cached_line.y - actual_box.y).abs() < 0.5, "cached y {} != actual {}", cached_line.y, actual_box.y);
}

#[test]
fn editing_footer_text_bumps_slides_meta_version() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let footers: Footers = serde_json::from_value(serde_json::json!({ "footer": "Old footer" })).unwrap();
    v.set_footers(&[0], &footers);
    let footer_id = v.slides()[0].frames.iter().find(|f| footers::kind_of(f) == Some("ftr")).unwrap().id;
    let meta_before = v.versions()[2];
    v.begin_edit(&mut host, footer_id, None);
    v.insert_text(" v2");
    assert!(v.versions()[2] > meta_before, "editing footer text must bump slides_meta_ver");
    assert!(v.slide_infos()[0].footers.footer.as_deref().is_some_and(|t| t.contains("v2")));
}

#[test]
fn layout_excel_links_survive_without_on_demand() {
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    v.load_designs();
    let layout = v.design_infos().into_iter().find(|d| !d.master).unwrap().index;
    v.set_active(layout);
    let tag = format!("{EXCEL_LINK_PREFIX}test-link-1");
    let png = [
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63,
        0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60,
        0x82,
    ];
    let _id = v.insert_linked_image(&tag, png.to_vec(), "image/png", 100.0, 100.0, "Chart");
    let saved = v.save().unwrap();

    let _reset = OnDemandReset;
    on_demand::set_here(false);
    let mut reopened = SlidesView::open(&saved).unwrap();
    let tags = reopened.linked_tags();
    assert!(tags.iter().any(|(_, _, t)| t == &tag), "layout Excel link must be found without on-demand: {tags:?}");
}

#[test]
fn powerpoint_edited_equation_tag_not_exposed_before_on_demand() {
    let tag =
        format!(r#"{LATEX_MATH_PREFIX}{{"v":1,"latex":"x^2","display":true,"fontSizePt":18,"color":"\#000000"}}"#).replace("\\#", "#");
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let omml = format!(
        r#"<m:oMathPara xmlns:m="{}" xmlns:a="{}"><m:oMath><m:sSub><m:e><m:r><a:rPr sz="1800"/><m:t>x</m:t></m:r></m:e><m:sub><m:r><a:rPr sz="1800"/><m:t>2</m:t></m:r></m:sub></m:sSub><m:ctrlPr/></m:oMath></m:oMathPara>"#,
        ns::M,
        ns::A
    );
    let id = v.insert_math(&tag, &omml, "x2", 120.0, 40.0);
    assert_ne!(id, 0);
    assert!(v.has_math());

    let _reset = OnDemandReset;
    on_demand::set_here(false);
    assert!(
        commands::frame_math_tag(v.frame(id).unwrap()).is_none(),
        "PowerPoint-edited equation must not expose stale LaTeX tag before on-demand loads"
    );
    assert!(v.needs_on_demand());
    assert!(v.has_math());
}

#[test]
fn non_basic_shape_autofit_skips_instead_of_writing_rect_height_without_on_demand() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let id = v.insert_shape("diamond", true, [false; 2]);
    v.set_box(&mut host, id, Boxed { x: 100.0, y: 100.0, w: 120.0, h: 80.0, ..Default::default() });
    if let FrameContent::Shape { text: Some(body), .. } = &mut find_frame_mut(&mut v.slides_mut()[0].frames, id).unwrap().content {
        let pr = r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:bodyPr><a:spAutoFit/></a:bodyPr></p:txBody>"#;
        body.origin = office_core::model::Origin::new(office_core::xml::parse_element(pr).unwrap());
    }
    let before_xfrm = v.frame(id).unwrap().shape.xfrm.clone();

    let _reset = OnDemandReset;
    on_demand::set_here(false);
    v.begin_edit(&mut host, id, None);
    v.insert_text("Short text inside a diamond");
    v.fit_text(&mut host);
    assert_eq!(v.frame(id).unwrap().shape.xfrm, before_xfrm, "autofit must not write rect fallback dimensions on a diamond");
}

#[test]
fn cached_math_fallback_is_isolated_per_document() {
    let mut host = FixedMeasurer::default();
    let mut eq_view = SlidesView::open(&deck_with_equation(&x_squared())).unwrap();
    assert!(eq_view.has_math(), "native Office Math must be detected by has_math");
    let mut plain_view = SlidesView::open(&deck(&[&["Plain slide"]])).unwrap();
    assert!(!plain_view.has_math());

    let _reset = OnDemandReset;
    on_demand::set_here(false);
    on_demand::reset_draw_fallback();
    let _ = eq_view.paint(&mut host, 0);
    assert!(eq_view.had_draw_fallback());

    on_demand::reset_draw_fallback();
    let _ = plain_view.paint(&mut host, 0);
    assert!(!plain_view.had_draw_fallback(), "unrelated deck must not inherit cached math fallback from another deck");
}

#[test]
fn equation_frame_autofit_skips_without_on_demand() {
    let mut host = FixedMeasurer::default();
    let mut v = SlidesView::open(&deck_with_equation(&x_squared())).unwrap();
    let id = v.slides()[0].frames.iter().find(|f| on_demand::frame_has_math(f)).unwrap().id;
    if let FrameContent::Shape { text: Some(body), .. } = &mut find_frame_mut(&mut v.slides_mut()[0].frames, id).unwrap().content {
        let pr = r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:bodyPr><a:spAutoFit/></a:bodyPr></p:txBody>"#;
        body.origin = office_core::model::Origin::new(office_core::xml::parse_element(pr).unwrap());
    }
    let before_xfrm = v.frame(id).unwrap().shape.xfrm.clone();

    let _reset = OnDemandReset;
    on_demand::set_here(false);
    v.begin_edit(&mut host, id, None);
    v.move_caret(&mut host, "right", false);
    v.insert_text("a");
    assert!(on_demand::frame_has_math(v.frame(id).unwrap()));
    v.fit_text(&mut host);
    assert_eq!(v.frame(id).unwrap().shape.xfrm, before_xfrm, "autofit must skip equation frames while on-demand is unloaded");
}
