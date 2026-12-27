//! Sections: named runs of slides, which PowerPoint keeps as an extension of the presentation
//! (`p14:sectionLst`), with the ids of the slides in each. Here every slide says which section it's in
//! ([`Slide::section`]), so one that's added, copied, moved or deleted takes that along, and
//! [`Ppt::sections`](crate::Ppt::sections) has the sections in order.

use std::collections::HashMap;

use office_core::formats::common::{main_type, rel_attr};
use office_core::formats::pptx::PRESENTATION;
use office_core::model::{Body, Document, Slide};
use office_core::opc::{content_types::types, Package};
use office_core::xml::{ns, Element, Node};
use office_core::Result;
use serde::{Deserialize, Serialize};

use crate::P14;

const EXT: &str = "{521415D9-36F7-43E2-AB2F-B90AF26B5E84}";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// A GUID in braces.
    pub id: String,
    pub name: String,
}

/// Which section each slide is in, by its place in `sections`. A slide that says none, or one that
/// comes before the last slide's, goes on in that one: people sharing a deck can move a slide and
/// a section at once.
pub fn places(slides: &[Slide], sections: &[Section]) -> Vec<usize> {
    let index: HashMap<&str, usize> = sections.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    let mut now = 0;
    let of = |s: &Slide| s.section.as_deref().and_then(|id| index.get(id).copied()).unwrap_or(0);
    slides
        .iter()
        .map(|s| {
            now = now.max(of(s));
            now
        })
        .collect()
}

fn list(pres: &Element) -> Option<&Element> {
    let exts = pres.child(ns::P, "extLst")?;
    exts.children_named(ns::P, "ext").find(|e| e.attr("uri").is_some_and(|u| u.eq_ignore_ascii_case(EXT)))?.child(P14, "sectionLst")
}

fn slide_ids(section: &Element) -> impl Iterator<Item = &str> {
    section.child(P14, "sldIdLst").into_iter().flat_map(|l| l.children_named(P14, "sldId")).filter_map(|s| s.attr("id"))
}

/// The presentation's sections, and puts each slide in its own.
pub(crate) fn read(doc: &mut Document) -> Result<Vec<Section>> {
    let (Some(pkg), Some(pres)) = (doc.package.clone(), doc.origin.get().cloned()) else { return Ok(Vec::new()) };
    let Some(list) = list(&pres) else { return Ok(Vec::new()) };
    let main = pkg.main_part()?;
    let rels = pkg.rels_shared(&main)?;
    // Slides by their id in the list.
    let ids = pres.child(ns::P, "sldIdLst").into_iter().flat_map(|l| l.children_named(ns::P, "sldId"));
    let part = |s: &Element| Some((s.attr("id")?.to_string(), pkg.target(&main, rels.get(rel_attr(s, "id")?)?)?));
    let parts: HashMap<String, String> = ids.filter_map(part).collect();
    let (mut sections, mut of) = (Vec::<Section>::new(), HashMap::new());
    for el in list.children_named(P14, "section") {
        let Some(id) = el.attr("id").filter(|id| !sections.iter().any(|s| s.id == *id)) else { continue };
        for part in slide_ids(el).filter_map(|id| parts.get(id)) {
            of.entry(part.clone()).or_insert_with(|| id.to_string());
        }
        sections.push(Section { id: id.to_string(), name: el.attr("name").unwrap_or_default().to_string() });
    }
    let Body::Slides { slides, .. } = &mut doc.body else { return Ok(sections) };
    for s in slides.iter_mut() {
        s.section = s.part.as_ref().and_then(|p| of.get(p)).cloned();
    }
    let places = places(slides, &sections);
    for (s, at) in slides.iter_mut().zip(places) {
        s.section = sections.get(at).map(|x| x.id.clone());
    }
    Ok(sections)
}

/// Writes the sections into a saved package, whose slides are `slides`.
pub(crate) fn write(pkg: &mut Package, slides: &[Slide], sections: &[Section]) -> Result<()> {
    let main = pkg.main_part()?;
    let mut pres = pkg.xml(&main)?;
    let old = list(&pres.root).cloned();
    if old.is_none() && sections.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = pres
        .root
        .child(ns::P, "sldIdLst")
        .into_iter()
        .flat_map(|l| l.children_named(ns::P, "sldId"))
        .filter_map(|s| s.attr("id").map(str::to_string))
        .collect();
    let places = places(slides, sections);
    let mut new = old.clone().unwrap_or_else(|| {
        let mut el = Element::new(P14, "sectionLst");
        el.declare(Some("p14"), P14);
        el
    });
    new.children.clear();
    for (i, s) in sections.iter().enumerate() {
        // What else a section says stays.
        let mut el = old
            .iter()
            .flat_map(|o| o.children_named(P14, "section"))
            .find(|o| o.attr("id") == Some(&s.id))
            .cloned()
            .unwrap_or_else(|| Element::new(P14, "section"));
        el.set_attr("", "name", &s.name);
        el.set_attr("", "id", &s.id);
        let here = ids.iter().zip(&places).filter(|(_, at)| **at == i);
        let slides =
            here.fold(Element::new(P14, "sldIdLst"), |l, (id, _)| l.with_child(Element::new(P14, "sldId").with_attr("", "id", id)));
        el.place(slides, &[&["sldIdLst"], &["extLst"]]);
        new.push(el);
    }
    if !sections.is_empty() && old.as_ref().is_some_and(|o| o.same_content(&new)) {
        return Ok(());
    }
    let mut exts = pres.root.child(ns::P, "extLst").cloned().unwrap_or_else(|| Element::new(ns::P, "extLst"));
    let ours = |n: &Node| matches!(n, Node::Element(e) if e.is(ns::P, "ext") && e.attr("uri").is_some_and(|u| u.eq_ignore_ascii_case(EXT)));
    let at = exts.children.iter().position(ours);
    exts.children.retain(|n| !ours(n));
    if !sections.is_empty() {
        let ext = Element::new(ns::P, "ext").with_attr("", "uri", EXT).with_child(new);
        exts.children.insert(at.unwrap_or(0), Node::Element(ext));
    }
    pres.root.remove_children(ns::P, "extLst");
    if exts.elements().next().is_some() {
        pres.root.place(exts, PRESENTATION);
    }
    let kind = main_type(pkg, &main, types::PPTX_MAIN);
    pkg.put_xml(&main, &pres, &kind);
    Ok(())
}
