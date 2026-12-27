//! Placeholders away from their place on the slide. A title or a content box takes its position,
//! font, size, color, bullets, margins and fill from its layout and master. PowerPoint only looks
//! them up for a frame of the slide's own, so a copy, or one saved inside a group, has them written
//! out: a plain text box that looks the same, still in the theme's fonts and colors.

use office_core::drawing::shape::SP_PR;
use office_core::drawing::ShapeProps;
use office_core::formats::common::{media_ref, name_pictures};
use office_core::formats::dml::{PPR, RPR};
use office_core::model::{Document, Frame, FrameContent, Origin, Slide, TextBody};
use office_core::xml::{ns, Element};

use super::art::ArtSet;
use super::text::{self, LVL_NAMES};

/// What fills `el`'s slot of `order` in a shape's properties comes from the placeholder's own, then
/// its layout's, then its master's. Position is worked out apart from the rest.
const INHERITED: std::ops::Range<usize> = 1..7;

/// Writes out everything `frame` inherits as a placeholder on `slide`, and makes it an ordinary frame.
pub(super) fn write_out(doc: &Document, art: &ArtSet, slide: &Slide, frame: &mut Frame) {
    if frame.placeholder.is_none() {
        return;
    }
    frame.shape.xfrm = crate::resolve_xfrm(doc, slide, frame);
    let shrinks = match &frame.content {
        FrameContent::Shape { text: Some(b), .. } => b.origin.get().is_some_and(|o| o.path(ns::A, &["bodyPr", "normAutofit"]).is_some()),
        _ => false,
    };
    let cascade = text::cascade(doc, art, slide, frame);
    let (bodies, lists) = (merged_body(&cascade.bodies, shrinks), merged_lists(&cascade.lists));
    let mut inherited: Vec<Element> = cascade.sp_prs.iter().rev().map(|e| (*e).clone()).collect();
    // Their pictures are named by the layout's or master's relationships.
    if let Some(pkg) = &doc.package {
        for (el, part) in inherited.iter_mut().zip(cascade.sp_parts.iter().rev()) {
            name_pictures(el, &mut |id| super::draw::related(pkg, part, id).map(|media| media_ref(&media)));
        }
    }
    let style = cascade.styles.last().map(|e| (*e).clone());
    frame.placeholder = None;

    let (sp, nv, c_nv) = match &frame.content {
        FrameContent::Shape { connector: false, .. } => ("sp", "nvSpPr", "cNvSpPr"),
        FrameContent::Picture { .. } => ("pic", "nvPicPr", "cNvPicPr"),
        // Tables, charts and the like only take their place from the layout.
        _ => return,
    };
    let mut el = frame.origin.get().filter(|o| o.is(ns::P, sp)).cloned().unwrap_or_else(|| {
        let nv = Element::new(ns::P, nv)
            .with_child(Element::new(ns::P, "cNvPr"))
            .with_child(Element::new(ns::P, c_nv))
            .with_child(Element::new(ns::P, "nvPr"));
        Element::new(ns::P, sp).with_child(nv).with_child(Element::new(ns::P, "spPr"))
    });

    let props = el.child_or_insert(ns::P, "spPr");
    // The frame's own changes first, so what it inherits doesn't cover them.
    frame.shape.patch(props);
    for from in &inherited {
        for slot in &SP_PR[INHERITED] {
            let has = |e: &Element| e.elements().any(|c| c.in_ns(ns::A) && slot.contains(&c.local.as_str()));
            if !has(props) {
                if let Some(c) = from.elements().find(|c| c.in_ns(ns::A) && slot.contains(&c.local.as_str())) {
                    props.place(c.clone(), SP_PR);
                }
            }
        }
    }
    frame.shape = ShapeProps::parse(props);
    if let (Some(style), None) = (style, el.child(ns::P, "style")) {
        el.place(style, &[&["nvSpPr", "nvPicPr"], &["blipFill"], &["spPr"], &["style"], &["txBody"], &["extLst"]]);
    }
    if let Some(c) = el.child_mut(ns::P, nv).and_then(|n| n.child_mut(ns::P, c_nv)) {
        // A placeholder is locked against grouping.
        for lock in ["spLocks", "picLocks"] {
            if let Some(l) = c.child_mut(ns::A, lock) {
                l.remove_attr("", "noGrp");
            }
        }
        if sp == "sp" && frame.shape.fill.is_none() {
            c.set_attr("", "txBox", "1");
        }
    }
    frame.origin = Origin::new(el);

    if let FrameContent::Shape { text: Some(TextBody { origin, .. }), .. } = &mut frame.content {
        let mut body = origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "txBody"));
        const TX_BODY: &[&[&str]] = &[&["bodyPr"], &["lstStyle"], &["p"]];
        body.place(bodies, TX_BODY);
        body.place(lists, TX_BODY);
        *origin = Origin::new(body);
    }
}

/// Writes out the placeholders inside `frame`, when it's a group. False when it has none.
pub(super) fn write_out_members(doc: &Document, art: &ArtSet, slide: &Slide, frame: &mut Frame) -> bool {
    let FrameContent::Group { frames } = &mut frame.content else { return false };
    let mut any = false;
    for f in frames {
        any |= f.placeholder.is_some();
        write_out(doc, art, slide, f);
        any |= write_out_members(doc, art, slide, f);
    }
    any
}

/// Whether a group anywhere on the slide has a placeholder in it.
pub(super) fn grouped(slide: &Slide) -> bool {
    fn any(frame: &Frame) -> bool {
        matches!(&frame.content, FrameContent::Group { frames } if frames.iter().any(|f| f.placeholder.is_some() || any(f)))
    }
    slide.frames.iter().any(any)
}

/// One element with everything `from` says, least specific first: a later one's attributes win, and
/// its children replace those in the same slot of `order`.
pub(super) fn merged<'a>(name: &str, from: impl IntoIterator<Item = &'a Element>, order: &[&[&str]]) -> Element {
    let mut out = Element::new(ns::A, name);
    for el in from {
        for a in el.attrs.iter().filter(|a| a.ns.is_none()) {
            out.set_attr("", &a.local, &a.value);
        }
        for c in el.elements().filter(|c| c.in_ns(ns::A) && !c.is(ns::A, "extLst")) {
            let c = if c.is(ns::A, "defRPr") {
                merged("defRPr", out.child(ns::A, "defRPr").cloned().iter().chain([c]), RPR)
            } else {
                c.clone()
            };
            out.place(c, order);
        }
    }
    out
}

/// `shrinks`: the frame itself says to shrink text that doesn't fit.
fn merged_body(bodies: &[&Element], shrinks: bool) -> Element {
    const BODY_PR: &[&[&str]] =
        &[&["prstTxWarp"], &["noAutofit", "normAutofit", "spAutoFit"], &["scene3d"], &["sp3d", "flatTx"], &["extLst"]];
    let mut out = merged("bodyPr", bodies.iter().copied(), BODY_PR);
    // Shrinking text that doesn't fit, when only inherited and with no size worked out, hasn't
    // changed how the text looks. Written out, it makes LibreOffice shrink it.
    if !shrinks && out.child(ns::A, "normAutofit").is_some_and(|f| f.attrs.iter().all(|a| a.is_ns_decl())) {
        out.remove_children(ns::A, "normAutofit");
    }
    out
}

fn merged_lists(lists: &[&Element]) -> Element {
    let mut out = Element::new(ns::A, "lstStyle");
    for name in LVL_NAMES {
        let mut level = merged(name, lists.iter().filter_map(|l| l.child(ns::A, name)), PPR);
        // Text outside placeholders starts from the presentation's default, which indents each
        // level: nothing said here is no indent.
        for (attr, none) in [("marL", "0"), ("indent", "0"), ("algn", "l")] {
            if level.attr(attr).is_none() {
                level.set_attr("", attr, none);
            }
        }
        // A layout's prompt text says its own level.
        level.remove_attr("", "lvl");
        out.push(level);
    }
    out
}

#[cfg(test)]
mod tests {
    use office_engine::display::Item;
    use office_engine::measure::FixedMeasurer;

    use crate::view::SlidesView;

    /// Everything a slide draws, at its place on the slide, whatever groups it's in: each item and
    /// the text style it's in. Sorted, as a group changes the order frames are drawn in.
    fn drawn(v: &mut SlidesView, slide: usize) -> Vec<String> {
        fn walk(items: &[Item], x: f64, y: f64, styles: &office_engine::para::Styles, out: &mut Vec<String>) {
            for it in items {
                match it {
                    Item::Group { x: gx, y: gy, items, .. } => walk(items, x + gx, y + gy, styles, out),
                    Item::Text { x: tx, y: ty, w, s, text, .. } => out.push(format!(
                        "{:.1} {:.1} {w:.1} {text:?} {:?}",
                        x + tx,
                        y + ty,
                        styles.get(office_engine::para::StyleId(*s)).paint()
                    )),
                    Item::Path { x: px, y: py, d, fill, stroke, sw, .. } if fill.is_some() || stroke.is_some() => {
                        out.push(format!("{:.1} {:.1} {d} {fill:?} {stroke:?} {sw}", x + px, y + py))
                    }
                    Item::Path { .. } => {}
                    other => out.push(format!("{x:.1} {y:.1} {other:?}")),
                }
            }
        }
        let paint = v.paint_standalone(&mut FixedMeasurer::default(), slide);
        let mut out = Vec::new();
        walk(&paint.items, 0.0, 0.0, &v.styles, &mut out);
        out.sort();
        out
    }

    /// A deck in `theme` with a slide on each layout, every placeholder on it filled with text on
    /// two levels.
    fn deck(theme: &str) -> SlidesView {
        let mut host = FixedMeasurer::default();
        let mut v = SlidesView::blank();
        v.apply_theme(theme).unwrap();
        v.delete_slides(&(1..v.slides().len()).collect::<Vec<_>>());
        for l in v.layout_infos() {
            v.add_slide(v.slides().len() - 1, Some(&l.path));
            let at = v.slides().len() - 1;
            for id in v.slides()[at].frames.iter().map(|f| f.id).collect::<Vec<_>>() {
                v.begin_edit(&mut host, id, None);
                v.insert_text("Some words");
                v.enter();
                v.tab(false);
                v.insert_text("and more");
                v.end_edit();
            }
        }
        v.mark_saved();
        v
    }

    const THEMES: [&str; 9] = ["Grove", "Harbor", "Summit", "Meridian", "Graphite", "Dune", "Copper", "Gallery", "Standard"];

    #[test]
    fn a_grouped_placeholder_looks_the_same_and_comes_back() {
        let mut host = FixedMeasurer::default();
        for theme in THEMES {
            let mut v = deck(theme);
            for i in 0..v.slides().len() {
                let ids: Vec<u32> = v.slides()[i].frames.iter().map(|f| f.id).collect();
                if ids.len() < 2 {
                    continue;
                }
                let name = format!("{theme}, {}", v.slide_infos()[i].layout_name.clone().unwrap_or_default());
                v.set_active(i);
                let (frames, before) = (v.slides()[i].frames.clone(), drawn(&mut v, i));
                v.select_frames(ids.clone());
                v.group(&mut host);
                assert_eq!(v.slides()[i].frames.len(), 1, "{name}");
                assert_eq!(drawn(&mut v, i), before, "{name}, grouped");

                let bytes = v.save().unwrap();
                let part = v.slides()[i].part.clone().unwrap();
                let xml = String::from_utf8(office_core::opc::Package::read(&bytes).unwrap().part(&part).unwrap().to_vec()).unwrap();
                assert!(!xml.contains("<p:ph") && !xml.contains("noGrp") && !xml.contains("<a:normAutofit/>"), "{name}: {xml}");
                let mut back = SlidesView::open(&bytes).unwrap();
                assert_eq!(drawn(&mut back, i), before, "{name}, saved and opened");
                back.set_active(i);
                back.select_frames(vec![back.slides()[i].frames[0].id]);
                back.ungroup();
                assert_eq!(drawn(&mut back, i), before, "{name}, saved, opened and ungrouped");

                v.ungroup();
                assert_eq!(v.slides()[i].frames, frames, "{name}, ungrouped");
                v.undo();
                v.undo();
                assert_eq!(v.slides()[i].frames, frames, "{name}, undone");
            }
        }
    }

    #[test]
    fn a_copied_placeholder_looks_the_same() {
        for theme in THEMES {
            let mut v = deck(theme);
            for i in 0..v.slides().len() {
                for f in v.slides()[i].frames.clone() {
                    v.set_active(i);
                    let look = |v: &mut SlidesView, id: u32| {
                        let mut e = v.elements(&mut FixedMeasurer::default(), i).into_iter().find(|e| e.id == id.to_string()).unwrap();
                        (e.id, e.placeholder, e.from_layout, e.x, e.y) = Default::default();
                        serde_json::to_string(&e).unwrap()
                    };
                    let own = look(&mut v, f.id);
                    v.select_frames(vec![f.id]);
                    v.duplicate_frames();
                    let copy = v.selection().frames[0];
                    assert_eq!(look(&mut v, copy), own, "{theme}, slide {i}: a duplicate");
                    v.select_frames(vec![f.id]);
                    let clipboard = v.copy_frames();
                    assert!(v.paste_frames(&clipboard));
                    let pasted = v.selection().frames[0];
                    assert_eq!(look(&mut v, pasted), own, "{theme}, slide {i}: a paste");
                }
            }
        }
    }
}
