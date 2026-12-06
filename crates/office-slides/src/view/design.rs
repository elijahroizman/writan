use std::collections::HashMap;

use office_core::drawing::{Color, Fill, Theme};
use office_core::model::{Body, Frame, FrameContent, Origin, Placeholder, RunProps, Slide, SlideSize};
use office_core::opc::{content_types::types, names, rels::kind, Package};
use office_core::xml::{ns, Element};
use office_core::{Error, Result};

use super::{art::ArtSet, templates, SStep, SlidesView};
use crate::Template;

const THEME_NAMES: &[&str] = &["Harbor", "Summit", "Grove", "Copper", "Graphite", "Meridian", "Standard", "Gallery", "Dune"];

#[derive(Clone, Debug)]
pub struct Design {
    package: Option<Package>,
    origin: Origin,
    theme: Option<Theme>,
    templates: Vec<Template>,
    slides: Vec<Slide>,
}

impl Design {
    pub(super) fn approx_bytes(&self) -> usize {
        let slides: usize = self.slides.iter().map(super::approx_slide_bytes).sum();
        let templates = self.templates.len() * 2048;
        let origin = self.origin.0.as_deref().map_or(0, Element::approx_bytes);
        let package = self.package.as_ref().map_or(0, Package::approx_bytes);
        std::mem::size_of::<Self>() + slides + templates + origin + package
    }
}

impl SlidesView {
    pub fn theme_names() -> Vec<&'static str> {
        std::iter::once("Default").chain(THEME_NAMES.iter().copied()).collect()
    }

    pub fn can_apply_theme(&self) -> bool {
        self.replica.is_none() && self.doc.package.is_some()
    }

    fn design(&self) -> Design {
        Design {
            package: self.doc.package.clone(),
            origin: self.doc.origin.clone(),
            theme: self.doc.theme.clone(),
            templates: crate::ppt(&self.doc).map(|p| p.templates.clone()).unwrap_or_default(),
            slides: self.slides().to_vec(),
        }
    }

    pub(super) fn put_design(&mut self, design: &Design) {
        self.doc.package = design.package.clone();
        self.doc.origin = design.origin.clone();
        self.doc.theme = design.theme.clone();
        let ppt = crate::ppt_mut(&mut self.doc);
        ppt.templates = design.templates.clone();
        ppt.rebuild_indices();
        *self.slides_mut() = design.slides.clone();
        self.art = ArtSet::read(&self.doc);
        self.cache.clear();
        self.theme_ver += 1;
        self.layouts_ver += 1;
        self.touch_all();
    }

    pub fn apply_theme(&mut self, name: &str) -> Result<bool> {
        if !self.can_apply_theme() {
            return Ok(false);
        }
        if name == "Default" {
            return self.apply_theme_bytes(name, &[]);
        }
        if !THEME_NAMES.contains(&name) {
            return Err(Error::Invalid(format!("unknown theme: {name}")));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/themes").join(format!("{name}.pptx"));
            let bytes = std::fs::read(&path).map_err(|e| Error::Invalid(format!("couldn't read theme {name}: {e}")))?;
            self.apply_theme_bytes(name, &bytes)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(Error::Invalid(format!("theme {name} must be loaded via applyThemeBytes")))
        }
    }

    pub fn apply_theme_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<bool> {
        self.apply_theme_arc(name, std::sync::Arc::from(bytes))
    }

    pub fn apply_theme_arc(&mut self, name: &str, bytes: std::sync::Arc<[u8]>) -> Result<bool> {
        if !self.can_apply_theme() {
            return Ok(false);
        }
        let default = name == "Default";
        let plain_view = default.then(SlidesView::blank);
        let donor = if let Some(view) = &plain_view {
            view.doc.package.clone().unwrap()
        } else {
            if !THEME_NAMES.contains(&name) {
                return Err(Error::Invalid(format!("unknown theme: {name}")));
            }
            Package::read_arc(bytes)?
        };
        let before = self.design();
        let mut after = before.clone();
        let package = after.package.as_mut().unwrap();
        let main = package.main_part()?;
        let source_main = donor.main_part()?;
        let source_master =
            donor.related(&source_main, kind::SLIDE_MASTER)?.into_iter().next().ok_or_else(|| Error::MissingPart("theme master".into()))?.1;
        let Body::Slides { size, .. } = &self.doc.body else { return Ok(false) };
        let reference = SlideSize::default();
        let scale = (size.width.0 as f64 / reference.width.0 as f64, size.height.0 as f64 / reference.height.0 as f64);
        let slug = name.to_ascii_lowercase();
        let folder = format!("ppt/writan-design/{slug}");
        let mut copied = HashMap::new();
        let master = copy_part(&donor, &source_master, package, &folder, scale, &mut copied)?;
        if package.related(&main, kind::SLIDE_MASTER)?.first().is_some_and(|(_, current)| current == &master) {
            return Ok(false);
        }
        let mut rels = package.rels(&main)?;
        rels.0.retain(|r| !r.is(kind::SLIDE_MASTER) && !r.is(kind::THEME));
        package.put_rels(&main, &rels);
        let rid = package.relate(&main, kind::SLIDE_MASTER, &master)?;
        if let Some((_, theme)) = package.related(&master, kind::THEME)?.into_iter().next() {
            package.relate(&main, kind::THEME, &theme)?;
        }
        let mut pres = self.doc.origin.get().cloned().unwrap_or(package.xml(&main)?.root);
        *pres.child_or_insert(ns::P, "sldMasterIdLst") = Element::new(ns::P, "sldMasterIdLst")
            .with_child(Element::new(ns::P, "sldMasterId").with_attr("", "id", "2147483648").with_attr(ns::R, "id", rid));
        after.origin = Origin::new(pres);
        let master = Template::read(package, &master)?;
        after.theme = master.theme.clone();
        let mut layouts: Vec<Template> = package
            .related(&master.part, kind::SLIDE_LAYOUT)?
            .into_iter()
            .map(|(_, part)| Template::read(package, &part))
            .collect::<Result<_>>()?;
        let blank = layouts
            .iter()
            .find(|l| l.layout_type.as_deref() == Some("blank"))
            .or_else(|| layouts.first())
            .ok_or_else(|| Error::MissingPart("theme layout".into()))?
            .part
            .clone();
        let donor_layout_count = layouts.len();
        let legacy_frames = (!default).then(|| {
            templates::plain_title(scale.0, scale.1).into_iter().chain(templates::plain_content(scale.0, scale.1)).collect::<Vec<_>>()
        });
        let mut fallbacks = HashMap::new();
        for slide in &before.slides {
            let Some(old) = before.templates.iter().find(|t| Some(t.part.as_str()) == slide.layout.as_deref()) else { continue };
            if old.name.is_empty()
                || layouts[..donor_layout_count].iter().any(|l| l.name.eq_ignore_ascii_case(&old.name))
                || default && plain_layout(slide).is_some()
                || fallbacks.contains_key(&old.part)
            {
                continue;
            }
            let old_master = before.templates.iter().find(|t| Some(t.part.as_str()) == old.master.as_deref());
            let fallback_count = fallbacks.len() + 1;
            let part = format!("{folder}/fallbackLayout{fallback_count}.xml");
            fallbacks.insert(old.part.clone(), layouts.len());
            layouts.push(add_fallback_layout(package, &master.part, &blank, &part, old, old_master)?);
        }
        for (index, (slide, original)) in after.slides.iter_mut().zip(&before.slides).enumerate() {
            let old = before.templates.iter().find(|t| Some(t.part.as_str()) == original.layout.as_deref());
            let plain = plain_frames(plain_view.as_ref().unwrap_or(self), original, index, scale);
            let blank_layout = || layouts.iter().find(|l| l.part == blank).unwrap();
            let layout = if default && plain.is_some() {
                blank_layout()
            } else {
                plain
                    .as_ref()
                    .and_then(|plain| layouts.iter().find(|l| l.name == plain.name))
                    .or_else(|| old.and_then(|old| fallbacks.get(&old.part).map(|&index| &layouts[index])))
                    .or_else(|| old.and_then(|old| layouts.iter().find(|l| l.name.eq_ignore_ascii_case(&old.name))))
                    .or_else(|| old.and_then(|old| layouts.iter().find(|l| l.layout_type == old.layout_type)))
                    .unwrap_or_else(blank_layout)
            };
            slide.layout = Some(layout.part.clone());
            if let Some(origin) = slide.origin.get() {
                let mut origin = origin.clone();
                origin.remove_attr("", "showMasterSp");
                origin.remove_children(ns::P, "clrMapOvr");
                if let Some(c) = origin.child_mut(ns::P, "cSld") {
                    if c.child(ns::P, "bg")
                        .and_then(|b| b.path(ns::P, &["bgPr"]))
                        .and_then(|b| b.path(ns::A, &["solidFill", "schemeClr"]))
                        .and_then(|color| color.attr("val"))
                        == Some("bg1")
                    {
                        c.remove_children(ns::P, "bg");
                    }
                }
                slide.origin = Origin::new(origin);
            }
            for (frame, previous) in slide.frames.iter_mut().zip(&original.frames) {
                if plain.is_none() && previous.placeholder.is_none() {
                    if let Some(references) = &legacy_frames {
                        inherit_legacy_ink(frame, references);
                    }
                }
                let plain_frame = plain.as_ref().and_then(|plain| {
                    plain
                        .frames
                        .iter()
                        .position(|f| f.id == frame.id && f.name == frame.name)
                        .map(|index| (index as u32, &plain.frames[index]))
                });
                let ph = previous.placeholder.as_ref();
                let target = if let Some(ph) = ph {
                    layout.matching(ph.kind.as_deref().unwrap_or("obj"), ph.index)
                } else if let Some((index, _)) = plain_frame {
                    layout.matching(if index == 0 { "title" } else { "obj" }, Some(index))
                } else {
                    continue;
                };
                if let Some(p) = target {
                    frame.placeholder = Some(Placeholder { kind: (p.kind != "obj").then(|| p.kind.clone()), index: p.index });
                    if let Some((_, reference)) = plain_frame.filter(|_| ph.is_none()) {
                        inherit_plain_frame(frame, reference);
                    }
                } else if ph.is_some() {
                    frame.shape.xfrm = crate::resolve(&self.doc, original, previous).xfrm;
                    frame.placeholder = None;
                    if let Some((_, reference)) = plain_frame.filter(|_| default) {
                        restore_plain_frame(frame, reference, previous.shape.xfrm.is_some());
                    }
                }
            }
        }
        after.templates = std::iter::once(master).chain(layouts).collect();
        let sel = self.sel.clone();
        self.put_design(&after);
        self.record(vec![SStep::Design { before: Box::new(before), after: Box::new(after) }], sel, None);
        Ok(true)
    }
}

fn add_fallback_layout(
    pkg: &mut Package,
    master: &str,
    blank: &str,
    part: &str,
    old: &Template,
    old_master: Option<&Template>,
) -> Result<Template> {
    let mut layout = pkg.xml(blank)?;
    layout.root.set_attr("", "type", old.layout_type.as_deref().unwrap_or("cust"));
    let c = layout.root.child_or_insert(ns::P, "cSld");
    c.set_attr("", "name", &old.name);
    c.remove_children(ns::P, "bg");
    let tree = c.child_or_insert(ns::P, "spTree");
    tree.children.retain(|node| !matches!(node, office_core::xml::Node::Element(el) if el.in_ns(ns::P) && !matches!(el.local.as_str(), "nvGrpSpPr" | "grpSpPr")));
    for (i, p) in old.placeholders.iter().enumerate() {
        let mut ph = Element::new(ns::P, "ph").with_attr("", "type", &p.kind);
        if let Some(index) = p.index {
            ph.set_attr("", "idx", index.to_string());
        }
        let mut shape = Element::new(ns::P, "spPr");
        if let Some(xfrm) = p.xfrm.as_ref().or_else(|| old_master?.matching(&p.kind, None)?.xfrm.as_ref()) {
            shape.push(xfrm.to_xml(ns::A));
        }
        tree.push(
            Element::new(ns::P, "sp")
                .with_child(
                    Element::new(ns::P, "nvSpPr")
                        .with_child(Element::new(ns::P, "cNvPr").with_attr("", "id", (i + 2).to_string()).with_attr("", "name", &p.name))
                        .with_child(Element::new(ns::P, "cNvSpPr"))
                        .with_child(Element::new(ns::P, "nvPr").with_child(ph)),
                )
                .with_child(shape)
                .with_child(
                    Element::new(ns::P, "txBody")
                        .with_child(Element::new(ns::A, "bodyPr"))
                        .with_child(Element::new(ns::A, "lstStyle"))
                        .with_child(Element::new(ns::A, "p")),
                ),
        );
    }
    layout.root.remove_children(ns::P, "clrMapOvr");
    pkg.put_xml(part, &layout, types::PPTX_LAYOUT);
    pkg.relate(part, kind::SLIDE_MASTER, master)?;
    let rid = pkg.relate(master, kind::SLIDE_LAYOUT, part)?;
    let mut master_xml = pkg.xml(master)?;
    let ids = master_xml.root.child_or_insert(ns::P, "sldLayoutIdLst");
    let used: std::collections::HashSet<u32> =
        ids.children_named(ns::P, "sldLayoutId").filter_map(|e| e.attr("id")?.parse::<u32>().ok()).collect();
    let max = used.iter().copied().max().unwrap_or(2_147_483_648);
    let id = max.checked_add(1).unwrap_or_else(|| (2_147_483_649..=u32::MAX).find(|i| !used.contains(i)).unwrap_or(u32::MAX));
    ids.push(Element::new(ns::P, "sldLayoutId").with_attr("", "id", id.to_string()).with_attr(ns::R, "id", rid));
    pkg.put_xml(master, &master_xml, types::PPTX_MASTER);
    Template::read(pkg, part)
}

struct PlainStarter {
    name: &'static str,
    frames: Vec<Frame>,
}

fn plain_layout(slide: &Slide) -> Option<&'static str> {
    Some(match templates::starter_kind(slide)? {
        "title" => "Title Slide",
        "titleAndContent" => "Title and Content",
        "titleOnly" => "Title Only",
        "twoContent" => "Two Content",
        "comparison" => "Comparison",
        _ => return None,
    })
}

fn plain_frames(view: &SlidesView, slide: &Slide, at: usize, (sx, sy): (f64, f64)) -> Option<PlainStarter> {
    let name = plain_layout(slide)?;
    let frames = match name {
        "Title Slide" => templates::plain_title(sx, sy),
        "Two Content" | "Comparison" => view.column_starter((sx, sy), at, name == "Comparison"),
        "Title Only" => vec![templates::plain_content(sx, sy).remove(0)],
        _ => templates::plain_content(sx, sy),
    };
    Some(PlainStarter { name, frames })
}

fn inherit_legacy_ink(frame: &mut Frame, references: &[Frame]) {
    if frame.shape.fill.as_ref().is_some_and(|fill| !matches!(fill, Fill::None)) {
        return;
    }
    let legacy: Vec<_> = references
        .iter()
        .filter(|reference| frame.id == reference.id && frame.name == reference.name)
        .filter_map(|reference| reference.paragraphs()[0].runs().next().map(|r| &r.props))
        .collect();
    if legacy.is_empty() {
        return;
    }
    let FrameContent::Shape { text: Some(body), .. } = &mut frame.content else { return };
    let role = if frame.name == "Title" { "tx1" } else { "tx2" };
    let inherit = |props: &mut RunProps| {
        if legacy.iter().any(|stock| props.font == stock.font && props.size == stock.size && props.color == stock.color) {
            props.color = Some(Color::scheme(role));
        }
    };
    for paragraph in &mut body.paragraphs {
        for run in paragraph.runs_mut() {
            inherit(&mut run.props);
        }
        if let Some(mark) = &mut paragraph.mark {
            inherit(mark);
        }
    }
}

fn inherit_plain_frame(frame: &mut Frame, plain: &Frame) {
    fn clear_default<T: PartialEq>(value: &mut Option<T>, default: &Option<T>) {
        if *value == *default {
            *value = None;
        }
    }
    clear_default(&mut frame.shape.xfrm, &plain.shape.xfrm);
    clear_default(&mut frame.shape.preset, &plain.shape.preset);
    clear_default(&mut frame.shape.fill, &plain.shape.fill);
    clear_default(&mut frame.shape.line, &plain.shape.line);
    let FrameContent::Shape { text: Some(body), .. } = &mut frame.content else { return };
    let FrameContent::Shape { text: Some(reference), .. } = &plain.content else { return };
    let Some(paragraph) = reference.paragraphs.first() else { return };
    let Some(props) = paragraph.runs().next().map(|r| &r.props) else { return };
    let inherit = |target: &mut RunProps| {
        clear_default(&mut target.font, &props.font);
        clear_default(&mut target.size, &props.size);
        clear_default(&mut target.color, &props.color);
        clear_default(&mut target.bold, &props.bold);
    };
    for p in &mut body.paragraphs {
        clear_default(&mut p.props.align, &paragraph.props.align);
        for r in p.runs_mut() {
            inherit(&mut r.props);
        }
        if let Some(mark) = &mut p.mark {
            inherit(mark);
        }
    }
    if let (Some(mut origin), Some(reference)) = (body.origin.get().cloned(), reference.origin.get().and_then(|o| o.child(ns::A, "bodyPr")))
    {
        if let Some(pr) = origin.child_mut(ns::A, "bodyPr") {
            for attr in reference.attrs.iter().filter(|attr| attr.ns.is_none()) {
                if pr.attr(&attr.local) == Some(&attr.value) {
                    pr.remove_attr("", &attr.local);
                }
            }
        }
        body.origin = Origin::new(origin);
    }
    if let Some(origin) = frame.origin.get() {
        let mut origin = origin.clone();
        if let Some(nv) = origin.child_mut(ns::P, "nvSpPr").and_then(|n| n.child_mut(ns::P, "cNvSpPr")) {
            nv.remove_attr("", "txBox");
        }
        frame.origin = Origin::new(origin);
    }
}

fn restore_plain_frame(frame: &mut Frame, plain: &Frame, moved: bool) {
    frame.shape.preset = frame.shape.preset.take().or_else(|| plain.shape.preset.clone());
    frame.shape.fill = frame.shape.fill.take().or_else(|| plain.shape.fill.clone());
    frame.shape.line = frame.shape.line.take().or_else(|| plain.shape.line.clone());
    let FrameContent::Shape { text: Some(body), .. } = &mut frame.content else { return };
    let FrameContent::Shape { text: Some(reference), .. } = &plain.content else { return };
    if let Some(paragraph) = reference.paragraphs.first() {
        let props = paragraph.runs().next().map(|r| r.props.clone()).unwrap_or_default();
        for p in &mut body.paragraphs {
            p.props.align = p.props.align.or(paragraph.props.align);
            for r in p.runs_mut() {
                let mut restored = props.clone();
                restored.overlay(&r.props);
                r.props = restored;
            }
            if let Some(mark) = &mut p.mark {
                let mut restored = props.clone();
                restored.overlay(mark);
                **mark = restored;
            }
        }
    }
    if let Some(reference) = reference.origin.get().and_then(|o| o.child(ns::A, "bodyPr")) {
        let mut origin = body.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "txBody"));
        let pr = origin.child_or_insert(ns::A, "bodyPr");
        for attr in reference.attrs.iter().filter(|attr| attr.ns.is_none()) {
            if pr.attr(&attr.local).is_none() {
                pr.set_attr("", &attr.local, &attr.value);
            }
        }
        body.origin = Origin::new(origin);
    }
    frame.name = plain.name.clone();
    if !moved {
        frame.shape.xfrm = plain.shape.xfrm.clone();
    }
}

fn copy_part(
    source: &Package,
    part: &str,
    target: &mut Package,
    folder: &str,
    scale: (f64, f64),
    copied: &mut HashMap<String, String>,
) -> Result<String> {
    if let Some(found) = copied.get(part) {
        return Ok(found.clone());
    }
    let dest = format!("{folder}/{part}");
    copied.insert(part.to_string(), dest.clone());
    let content_type = source.content_type(part).ok_or_else(|| Error::MissingPart(part.into()))?;
    if scale != (1.0, 1.0) && (content_type.ends_with(".slideMaster+xml") || content_type.ends_with(".slideLayout+xml")) {
        let mut xml = source.xml(part)?;
        scale_art(&mut xml.root, scale);
        target.put_xml(&dest, &xml, content_type);
    } else {
        target.put(&dest, source.part(part)?.to_vec(), content_type);
    }
    let mut rels = source.rels(part)?;
    for rel in rels.0.iter_mut() {
        if let Some(next) = source.target(part, rel) {
            let new = copy_part(source, &next, target, folder, scale, copied)?;
            rel.target = names::relative(&dest, &new);
        }
    }
    target.put_rels(&dest, &rels);
    Ok(dest)
}

fn scale_art(el: &mut Element, (sx, sy): (f64, f64)) {
    if el.is(ns::A, "xfrm") || el.is(ns::P, "xfrm") {
        for (tag, attrs) in [("off", ["x", "y"]), ("ext", ["cx", "cy"]), ("chOff", ["x", "y"]), ("chExt", ["cx", "cy"])] {
            if let Some(child) = el.child_mut(ns::A, tag) {
                for (attr, factor) in attrs.into_iter().zip([sx, sy]) {
                    if let Some(n) = child.attr(attr).and_then(|v| v.parse::<f64>().ok()) {
                        child.set_attr("", attr, ((n * factor).round() as i64).to_string());
                    }
                }
            }
        }
    }
    el.elements_mut().for_each(|child| scale_art(child, (sx, sy)));
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUTS: [&str; 9] =
        ["Title and Content", "Title Slide", "Section Header", "Two Content", "Comparison", "Title Only", "Quote", "Closing", "Blank"];

    fn content(view: &SlidesView) -> Vec<Vec<String>> {
        view.slides().iter().map(|slide| slide.frames.iter().flat_map(Frame::paragraphs).map(|p| p.plain_text()).collect()).collect()
    }

    #[test]
    fn new_text_boxes_use_light_theme_ink_on_dark_layouts() {
        use office_core::drawing::{Color, Rgb};

        for (theme, dark_layout, light_layout) in
            [("Graphite", "Blank", None), ("Gallery", "Title Slide", Some("Blank")), ("Summit", "Title Slide", Some("Blank"))]
        {
            let mut view = SlidesView::blank();
            view.apply_theme(theme).unwrap();
            for (layout, light_ink) in std::iter::once((dark_layout, true)).chain(light_layout.map(|name| (name, false))) {
                let layout = crate::layout(&view.doc, layout).unwrap().part.clone();
                view.add_slide(1, Some(&layout));
                view.insert_text_box();
                view.insert_text("Sample");
                let active = view.sel.active;
                let reopened = SlidesView::open(&view.save().unwrap()).unwrap();
                for (state, view) in [("before save", &view), ("after reopen", &reopened)] {
                    let slide = &view.slides()[active];
                    let frame = slide.frames.last().unwrap();
                    let inherited = &crate::resolve(&view.doc, slide, frame).paragraphs[0].1[0].color;
                    let ink = crate::color(&view.doc, slide, inherited.as_ref().unwrap_or(&Color::scheme("tx1"))).rgb;
                    assert_eq!(ink == Rgb(255, 255, 255), light_ink, "{theme}: {layout} {state}");
                }
            }
        }
    }

    #[test]
    fn a_starter_title_without_a_subtitle_inherits_the_dark_theme_ink() {
        let mut view = SlidesView::blank();
        view.slides_mut()[0].frames.truncate(1);
        view.apply_theme("Graphite").unwrap();
        let slide = &view.slides()[0];
        let title = &slide.frames[0];
        assert_eq!(crate::template(&view.doc, slide.layout.as_deref()).unwrap().name, "Title Slide");
        assert!(title.placeholder.is_some());
        let run = &crate::resolve(&view.doc, slide, title).paragraphs[0].1[0];
        assert_eq!(crate::color(&view.doc, slide, run.color.as_ref().unwrap()).rgb, office_core::drawing::Rgb(255, 255, 255));
    }

    #[test]
    fn plain_starters_with_the_same_title_geometry_map_to_their_own_layouts() {
        let mut view = SlidesView::blank();
        let cases = [("titleOnly", "Title Only"), ("twoContent", "Two Content"), ("comparison", "Comparison")];
        for (i, (starter, _)) in cases.iter().enumerate() {
            view.add_template(i + 1, starter);
        }
        let mut view = SlidesView::open(&view.save().unwrap()).unwrap();
        let original = content(&view);
        view.apply_theme("Graphite").unwrap();
        assert_eq!(content(&view), original);
        for (slide, (_, expected)) in view.slides()[2..].iter().zip(cases) {
            assert_eq!(crate::template(&view.doc, slide.layout.as_deref()).unwrap().name, expected);
            assert!(slide.frames[0].placeholder.is_some());
        }
    }

    #[test]
    fn themed_column_starters_inherit_layout_positions_without_moving_added_shapes() {
        let mut view = SlidesView::blank();
        view.add_template(1, "twoContent");
        view.add_template(2, "comparison");
        let id = view.insert_shape("ellipse");
        let shape = view.slides()[3].frames.iter().find(|f| f.id == id).unwrap().clone();
        let original = content(&view);
        for theme in ["Grove", "Graphite"] {
            view.apply_theme(theme).unwrap();
            for slide in &view.slides()[2..] {
                let layout = crate::template(&view.doc, slide.layout.as_deref()).unwrap();
                for (index, frame) in slide.frames.iter().filter(|f| f.name != shape.name).enumerate() {
                    let ph = frame.placeholder.as_ref().unwrap();
                    assert_eq!(ph.index.unwrap_or(0), index as u32);
                    let template = layout.matching(ph.kind.as_deref().unwrap_or("obj"), ph.index).unwrap();
                    let geometry = crate::resolve(&view.doc, slide, frame).xfrm;
                    assert!(geometry.is_some());
                    assert_eq!(geometry, template.xfrm);
                    assert!(frame.shape.fill.is_none());
                }
            }
            assert_eq!(view.slides()[3].frames.iter().find(|f| f.id == id).unwrap(), &shape);
            assert_eq!(content(&view), original);
        }
    }

    #[test]
    fn default_restores_the_plain_heading_on_starter_layouts() {
        let mut view = SlidesView::blank();
        for (i, starter) in ["titleOnly", "twoContent", "comparison"].iter().enumerate() {
            view.add_template(i + 1, starter);
        }
        let headings = |view: &SlidesView| {
            view.slides()[2..].iter().map(|slide| crate::resolve(&view.doc, slide, &slide.frames[0]).xfrm).collect::<Vec<_>>()
        };
        let original = headings(&view);
        view.apply_theme("Graphite").unwrap();
        assert_ne!(headings(&view)[0], original[0]);
        let mut view = SlidesView::open(&view.save().unwrap()).unwrap();
        view.apply_theme("Default").unwrap();
        let mut view = SlidesView::open(&view.save().unwrap()).unwrap();
        assert_eq!(headings(&view), original);
        view.apply_theme("Grove").unwrap();
        for (slide, expected) in view.slides()[2..].iter().zip(["Title Only", "Two Content", "Comparison"]) {
            assert_eq!(crate::template(&view.doc, slide.layout.as_deref()).unwrap().name, expected);
        }
    }

    fn test_theme_bytes(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/themes").join(format!("{name}.pptx"));
        std::fs::read(&path).unwrap()
    }

    #[test]
    fn imported_title_only_keeps_its_heading_geometry_on_default() {
        let mut view = SlidesView::open(&test_theme_bytes("Graphite")).unwrap();
        let index =
            view.slides().iter().position(|s| crate::template(&view.doc, s.layout.as_deref()).unwrap().name == "Title Only").unwrap();
        let heading = |view: &SlidesView| {
            let slide = &view.slides()[index];
            crate::resolve(&view.doc, slide, &slide.frames[0]).xfrm
        };
        let original = heading(&view);
        assert_ne!(original, templates::plain_content(1.0, 1.0)[0].shape.xfrm);
        view.apply_theme("Default").unwrap();
        assert_eq!(heading(&SlidesView::open(&view.save().unwrap()).unwrap()), original);
    }

    #[test]
    fn legacy_starter_ink_follows_the_dark_theme_without_remapping_the_slide() {
        use office_core::drawing::Rgb;

        let mut view = SlidesView::blank();
        for slide in view.slides_mut() {
            templates::clear_starter(slide);
        }
        let FrameContent::Shape { text: Some(body), .. } = &mut view.slides_mut()[1].frames[1].content else { panic!("starter bullets") };
        body.paragraphs[1].runs_mut().next().unwrap().props.color = Some(Color::rgb(Rgb(255, 90, 40)));
        let mut view = SlidesView::open(&view.save().unwrap()).unwrap();
        let original = content(&view);
        view.apply_theme("Graphite").unwrap();
        assert_eq!(content(&view), original);
        let expected = [[Rgb(255, 255, 255), Rgb(209, 215, 222)], [Rgb(255, 255, 255), Rgb(209, 215, 222)]];
        for (slide, inks) in view.slides().iter().zip(expected) {
            for (frame, ink) in slide.frames.iter().zip(inks) {
                assert!(frame.placeholder.is_none());
                let resolved = crate::resolve(&view.doc, slide, frame);
                let color = resolved.paragraphs[0].1[0].color.as_ref().unwrap();
                assert_eq!(crate::color(&view.doc, slide, color).rgb, ink);
            }
        }
        let slide = &view.slides()[1];
        let resolved = crate::resolve(&view.doc, slide, &slide.frames[1]);
        assert_eq!(crate::color(&view.doc, slide, resolved.paragraphs[1].1[0].color.as_ref().unwrap()).rgb, Rgb(255, 90, 40));
    }

    #[test]
    fn filled_legacy_starter_title_keeps_its_original_ink() {
        use office_core::drawing::Rgb;

        let mut view = SlidesView::blank();
        let slide = &mut view.slides_mut()[0];
        templates::clear_starter(slide);
        let fill = Fill::Solid { color: Color::rgb(Rgb(255, 255, 255)) };
        slide.frames[0].shape.fill = Some(fill.clone());
        let mut view = SlidesView::open(&view.save().unwrap()).unwrap();
        view.apply_theme("Graphite").unwrap();
        let view = SlidesView::open(&view.save().unwrap()).unwrap();
        let slide = &view.slides()[0];
        let title = &slide.frames[0];
        assert_eq!(title.shape.fill, Some(fill));
        let resolved = crate::resolve(&view.doc, slide, title);
        let ink = resolved.paragraphs[0].1[0].color.as_ref().unwrap();
        assert_eq!(crate::color(&view.doc, slide, ink).rgb, Rgb(17, 17, 17));
    }

    #[test]
    fn themes_switch_the_master_and_round_trip_without_importing_sample_slides() {
        let mut view = SlidesView::blank();
        let original = content(&view);
        let plain = view.slides()[0].frames[0].shape.xfrm.clone();
        view.set_notes(1, "Keep these notes");
        view.toggle_hidden(&[1]);
        for name in THEME_NAMES {
            assert!(view.apply_theme(name).unwrap());
            assert_eq!(view.doc.theme.as_ref().unwrap().name, *name);
            assert_eq!(crate::layouts(&view.doc).iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), LAYOUTS);
            assert_eq!(crate::template(&view.doc, view.slides()[0].layout.as_deref()).unwrap().name, "Title Slide");
            assert_eq!(crate::template(&view.doc, view.slides()[1].layout.as_deref()).unwrap().name, "Title and Content");
            assert!(view.slides()[0].frames[0].shape.xfrm.is_none());
            assert_ne!(crate::resolve(&view.doc, &view.slides()[0], &view.slides()[0].frames[0]).xfrm, plain);
            assert_eq!(content(&view), original);
            view = SlidesView::open(&view.save().unwrap()).unwrap();
            assert_eq!(view.doc.theme.as_ref().unwrap().name, *name);
            assert_eq!(content(&view), original);
            assert!(view.slides()[1].hidden);
            assert_eq!(crate::notes(&view.doc, 1)[0].plain_text(), "Keep these notes");
        }
        assert!(view.apply_theme("Default").unwrap());
        assert_eq!(crate::layouts(&view.doc).len(), 1);
        assert_eq!(view.slides()[0].frames[0].shape.xfrm, plain);
        assert_eq!(content(&view), original);
        assert!(view.undo());
        assert_eq!(view.doc.theme.as_ref().unwrap().name, "Dune");
        assert!(view.redo());
        assert_eq!(crate::layouts(&view.doc).len(), 1);
    }

    #[test]
    fn named_custom_layouts_with_the_same_powerpoint_type_map_by_name() {
        let mut view = SlidesView::open(&test_theme_bytes(THEME_NAMES[0])).unwrap();
        let original = content(&view);
        let names = |v: &SlidesView| {
            v.slides().iter().map(|s| crate::template(&v.doc, s.layout.as_deref()).unwrap().name.clone()).collect::<Vec<_>>()
        };
        let before = names(&view);
        assert!(before.contains(&"Quote".into()) && before.contains(&"Closing".into()));
        assert!(view.apply_theme("Graphite").unwrap());
        assert_eq!(names(&view), before);
        assert_eq!(content(&view), original);
    }

    #[test]
    fn distinct_layouts_with_the_same_missing_name_keep_their_geometry() {
        let mut pkg = Package::read(&test_theme_bytes(THEME_NAMES[0])).unwrap();
        let main = pkg.main_part().unwrap();
        let master = &pkg.related(&main, kind::SLIDE_MASTER).unwrap()[0].1;
        for (_, part) in pkg.related(master, kind::SLIDE_LAYOUT).unwrap() {
            let mut xml = pkg.xml(&part).unwrap();
            let c = xml.root.child_mut(ns::P, "cSld").unwrap();
            if matches!(c.attr("name"), Some("Quote" | "Closing")) {
                if c.attr("name") == Some("Closing") {
                    let title = c.child_mut(ns::P, "spTree").unwrap().child_mut(ns::P, "sp").unwrap();
                    title
                        .child_or_insert(ns::P, "spPr")
                        .child_or_insert(ns::A, "xfrm")
                        .child_or_insert(ns::A, "off")
                        .set_attr("", "x", "1000000");
                }
                c.set_attr("", "name", "Shared custom name");
                pkg.put_xml(&part, &xml, types::PPTX_LAYOUT);
            }
        }
        let mut view = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
        let positions: Vec<_> = view
            .slides()
            .iter()
            .enumerate()
            .filter_map(|(index, slide)| {
                let layout = crate::template(&view.doc, slide.layout.as_deref())?;
                (layout.name == "Shared custom name").then_some(index)
            })
            .collect();
        assert_eq!(positions.len(), 2);
        let geometry = |view: &SlidesView, index: usize| {
            let slide = &view.slides()[index];
            slide.frames.iter().map(|frame| crate::resolve(&view.doc, slide, frame).xfrm).collect::<Vec<_>>()
        };
        let original: Vec<_> = positions.iter().map(|&i| geometry(&view, i)).collect();
        assert_ne!(original[0], original[1]);
        view.apply_theme("Default").unwrap();
        let view = SlidesView::open(&view.save().unwrap()).unwrap();
        let [a, b] = [view.slides()[positions[0]].layout.as_deref(), view.slides()[positions[1]].layout.as_deref()];
        assert_ne!(a, b);
        assert_eq!(positions.iter().map(|&i| geometry(&view, i)).collect::<Vec<_>>(), original);
    }
}
