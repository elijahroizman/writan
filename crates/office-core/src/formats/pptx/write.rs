use std::collections::{HashMap, HashSet};

use super::comments::Saved;
use crate::drawing::{alt, AltText, Theme};
use crate::formats::common::{from_media_ref, main_type, origin_as, put_if_changed, rel_attr, Out, PartCtx};
use crate::formats::dml::{write_paragraph, write_text_body};
use crate::model::{Block, Body, Document, Frame, FrameContent, Image, Kind, MediaData, Placeholder, Slide, SlideSize, Table};
use crate::opc::content_types::types;
use crate::opc::{rels::kind, Package};
use crate::xml::{ns, Element, XmlDoc};
use crate::{Error, Result};

const TABLE_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";
const PRES_PROPS: &str = "application/vnd.openxmlformats-officedocument.presentationml.presProps+xml";
const VIEW_PROPS: &str = "application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml";
const TABLE_STYLES: &str = "application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml";
/// PowerPoint's default table style, "Medium Style 2 – Accent 1".
const DEFAULT_TABLE_STYLE: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";

/// The children of `p:presentation`, in schema order.
pub const PRESENTATION: &[&[&str]] = &[
    &["sldMasterIdLst"],
    &["notesMasterIdLst"],
    &["handoutMasterIdLst"],
    &["sldIdLst"],
    &["sldSz"],
    &["notesSz"],
    &["smartTags"],
    &["embeddedFontLst"],
    &["custShowLst"],
    &["photoAlbum"],
    &["custDataLst"],
    &["kinsoku"],
    &["defaultTextStyle"],
    &["modifyVerifier"],
    &["extLst"],
];

pub fn write(doc: &Document) -> Result<Package> {
    let Body::Slides { size, slides } = &doc.body else {
        return Err(Error::Invalid("only a presentation can be saved as .pptx".into()));
    };
    let same = doc.kind == Kind::Slides && doc.package.is_some();
    let pkg = if same { doc.package.clone().unwrap() } else { scaffold(doc.theme.as_ref().unwrap_or(&Theme::office()), *size) };
    let mut out = Out::new(doc, pkg, same, "ppt/media");
    let main = out.pkg.main_part()?;
    let mut pres = out.pkg.xml(&main)?;
    if let Some(origin) = origin_as(&doc.origin, ns::P, "presentation").filter(|_| same) {
        pres.root = origin;
    }
    let mut pres_ctx = PartCtx::load(&out.pkg, &main)?;

    // Slides that are gone, and their notes.
    let kept: HashSet<&str> = slides.iter().filter_map(|s| s.part.as_deref()).collect();
    let kept_lower: HashSet<String> = kept.iter().map(|p| p.to_ascii_lowercase()).collect();
    // A new slide doesn't take the part of one deleted in this save: version history knows a
    // slide by its part.
    let mut gone: HashSet<String> = HashSet::new();
    for rel in pres_ctx.rels.of_kind(kind::SLIDE).cloned().collect::<Vec<_>>() {
        let Some(part) = out.pkg.target(&main, &rel) else { continue };
        if same && kept.contains(part.as_str()) {
            continue;
        }
        for kind in [kind::NOTES_SLIDE, kind::COMMENTS] {
            for (_, own) in out.pkg.related(&part, kind)? {
                out.pkg.remove(&own);
            }
        }
        out.pkg.remove(&part);
        gone.insert(part);
        pres_ctx.rels.remove(&rel.id);
    }

    let mut old_ids_by_rid: HashMap<String, Element> = HashMap::new();
    let mut used_ids: HashSet<u32> = HashSet::new();
    if let Some(old_list) = pres.root.child(ns::P, "sldIdLst") {
        for s in old_list.children_named(ns::P, "sldId") {
            if let Some(id) = s.attr("id").and_then(|v| v.parse().ok()) {
                used_ids.insert(id);
            }
            if let Some(rid) = rel_attr(s, "id") {
                old_ids_by_rid.entry(rid.to_string()).or_insert_with(|| s.clone());
            }
        }
    }
    let mut next_id = 256u32;
    let mut list = Element::new(ns::P, "sldIdLst");
    let mut layout = first_layout(&out.pkg, &main)?;
    let mut written: HashSet<String> = HashSet::new();
    let mut saved = Vec::with_capacity(slides.len());
    // Names new slides ask for, which a new slide before them mustn't take.
    let requested: HashSet<&str> = slides.iter().filter_map(|s| s.part.as_deref()).filter(|p| !out.pkg.has(p)).collect();
    // If any in-package media was replaced in memory under the same id, slides must rewrite to emit it.
    let any_replaced_media = same && doc.media.iter().any(|m| matches!(m.data, MediaData::Bytes(_)) && out.pkg.has(&m.id));
    for slide in slides {
        // The slide's own layout, if it names one this package has.
        let wanted = slide.layout.clone().filter(|l| same && out.pkg.has(l));
        // A slide copied in the model has its original's part too; the first one keeps it.
        let copy_of = slide.part.as_deref().filter(|p| same && written.contains(*p));
        let mut removed_jumps = HashSet::new();
        let mut layout_unchanged = false;
        let mut reused_existing = false;
        let part = match slide.part.as_deref().filter(|p| same && out.pkg.has(p) && copy_of.is_none()) {
            Some(p) => {
                reused_existing = true;
                layout_unchanged = true;
                let current = out.pkg.related(p, kind::SLIDE_LAYOUT)?.into_iter().next();
                if let (Some(w), Some((rel, now))) = (&wanted, &current) {
                    // Moved to another layout: point the slide's relationship at it.
                    if w != now {
                        layout_unchanged = false;
                        let mut rels = out.pkg.rels(p)?;
                        if let Some(r) = rels.0.iter_mut().find(|r| r.id == rel.id) {
                            r.target = crate::opc::names::relative(p, w);
                        }
                        out.pkg.put_rels(p, &rels);
                    }
                }
                // Clicks to a slide that's deleted go with it.
                let jumps =
                    |r: &crate::opc::rels::Relationship| r.is(kind::SLIDE) && out.pkg.target(p, r).is_some_and(|t| gone.contains(&t));
                removed_jumps.extend(out.pkg.rels_shared(p)?.0.iter().filter(|r| jumps(r)).map(|r| r.id.clone()));
                if !removed_jumps.is_empty() {
                    let mut rels = out.pkg.rels(p)?;
                    rels.0.retain(|r| !removed_jumps.contains(&r.id));
                    out.pkg.put_rels(p, &rels);
                }
                // New slides go on the layout of the slide before them.
                layout = wanted.or(current.map(|(_, l)| l)).or(layout);
                p.to_string()
            }
            None => {
                // A new slide can say what its part is to be called (the PowerPoint layer does,
                // to keep speaker notes with it), if the name is free.
                let named = slide.part.clone().filter(|p| !out.pkg.has(p) && p.starts_with("ppt/slides/") && p.ends_with(".xml"));
                let p = named.unwrap_or_else(|| {
                    (1..)
                        .map(|n| format!("ppt/slides/slide{n}.xml"))
                        .find(|p| !out.pkg.has(p) && !requested.contains(p.as_str()) && !gone.contains(p))
                        .unwrap()
                });
                out.pkg.put_xml(&p, &XmlDoc::new(Element::new(ns::P, "sld")), types::PPTX_SLIDE);
                match slide
                    .relationship_source
                    .as_deref()
                    .or(copy_of)
                    .zip(doc.package.as_ref())
                    .filter(|(part, input)| same && input.has(part))
                {
                    // Copy from the original package even if the source slide was deleted.
                    Some((original, input)) => {
                        let mut rels = input.rels(original)?;
                        rels.0.retain(|r| {
                            if r.is(kind::SLIDE)
                                && !input
                                    .target(original, r)
                                    .is_some_and(|target| input.has(&target) && kept_lower.contains(&target.to_ascii_lowercase()))
                            {
                                removed_jumps.insert(r.id.clone());
                                return false;
                            }
                            !r.is(kind::NOTES_SLIDE) && !r.is("comments")
                        });
                        for r in rels.0.iter_mut() {
                            use crate::opc::names::{folder, relative};
                            if let Some(w) = wanted.as_deref().filter(|_| r.is(kind::SLIDE_LAYOUT)) {
                                r.target = relative(&p, w);
                            } else if folder(original) != folder(&p) {
                                if let Some(target) = input.target(original, r) {
                                    let suffix = &r.target[r.target.find(['#', '?']).unwrap_or(r.target.len())..];
                                    r.target = relative(&p, &target) + suffix;
                                }
                            }
                        }
                        out.pkg.put_rels(&p, &rels);
                    }
                    None => {
                        let layout = wanted.or_else(|| layout.clone()).ok_or_else(|| Error::MissingPart("a slide layout".into()))?;
                        out.pkg.relate(&p, kind::SLIDE_LAYOUT, &layout)?;
                    }
                }
                p
            }
        };
        let untouched = reused_existing
            && slide.part.as_deref() == Some(part.as_str())
            && copy_of.is_none()
            && layout_unchanged
            && removed_jumps.is_empty()
            && !any_replaced_media
            && in_order(slide)
            && slide.untouched();
        if !untouched {
            write_slide(slide, &part, &mut out, &removed_jumps)?;
        }
        let rid = pres_ctx.relate(kind::SLIDE, &part);
        written.insert(part.clone());
        let existing = old_ids_by_rid.get(rid.as_str()).cloned();
        let entry = if let Some(existing) = existing {
            existing
        } else {
            while used_ids.contains(&next_id) {
                next_id = next_id
                    .checked_add(1)
                    .filter(|&id| id <= i32::MAX as u32)
                    .ok_or_else(|| Error::Invalid("no slide ids remain".into()))?;
            }
            let id = next_id;
            used_ids.insert(id);
            Element::new(ns::P, "sldId").with_attr("", "id", id.to_string()).with_attr(ns::R, "id", rid.clone())
        };
        saved.push(Saved { part, id: entry.attr("id").unwrap_or_default().to_string(), slide });
        list.push(entry);
    }
    if !gone.is_empty() {
        drop_jumps_in_designs(&mut out.pkg, &gone)?;
    }
    if slides.is_empty() {
        pres.root.remove_children(ns::P, "sldIdLst");
    } else {
        pres.root.place(list, PRESENTATION);
    }
    let sz = pres.root.child_or_insert(ns::P, "sldSz");
    let before = (sz.attr("cx").and_then(|v| v.parse().ok()), sz.attr("cy").and_then(|v| v.parse().ok()));
    if before != (Some(size.width.0), Some(size.height.0)) {
        sz.set_attr("", "cx", size.width.0.to_string());
        sz.set_attr("", "cy", size.height.0.to_string());
        match size_type(size) {
            Some(name) => sz.set_attr("", "type", name),
            None => {
                sz.remove_attr("", "type");
            }
        }
    }
    // sldSz may have been made at the end; put it where it goes.
    if let Some(i) = pres.root.children.iter().position(|n| matches!(n, crate::xml::Node::Element(e) if e.is(ns::P, "sldSz"))) {
        if let crate::xml::Node::Element(e) = pres.root.children.remove(i) {
            pres.root.place(e, PRESENTATION);
        }
    }
    let main_type = main_type(&out.pkg, &main, types::PPTX_MAIN);
    put_if_changed(&mut out.pkg, &main, pres, &main_type)?;
    pres_ctx.finish(&mut out.pkg);
    super::comments::write(&mut out.pkg, &main, &saved)?;
    doc.properties.write(&mut out.pkg)?;
    Ok(out.pkg)
}

/// What `p:sldSz` calls a size. A slide size without a name is a custom one, as is widescreen.
fn size_type(size: &SlideSize) -> Option<&'static str> {
    Some(match (size.width.0, size.height.0) {
        (9_144_000, 6_858_000) => "screen4x3",
        (9_144_000, 5_143_500) => "screen16x9",
        (9_144_000, 5_715_000) => "screen16x10",
        (9_906_000, 6_858_000) => "A4",
        (12_801_600, 9_601_200) => "A3",
        _ => return None,
    })
}

fn first_layout(pkg: &Package, main: &str) -> Result<Option<String>> {
    for (_, master) in pkg.related(main, kind::SLIDE_MASTER)? {
        if let Some((_, layout)) = pkg.related(&master, kind::SLIDE_LAYOUT)?.into_iter().next() {
            return Ok(Some(layout));
        }
    }
    Ok(None)
}

/// The document's package with a layout or master, read by [`super::read_template`], as `slide` has it now.
pub fn write_template(doc: &Document, slide: &Slide, part: &str) -> Result<Package> {
    let pkg = doc.package.clone().ok_or_else(|| Error::MissingPart(part.into()))?;
    let mut out = Out::new(doc, pkg, true, "ppt/media");
    out.by_bytes = true;
    let had = out.pkg.rels(part)?;
    write_slide(slide, part, &mut out, &HashSet::new())?;
    let mut pkg = out.pkg;
    name_relationships(&mut pkg, part, &had)?;
    Ok(pkg)
}

/// Drops what [`write_template`] added for the layouts and masters `templates` that they don't show any more:
/// undo could still have needed it. `added` tells its parts by their names.
pub fn drop_unused(pkg: &mut Package, templates: &[String], added: fn(&str) -> bool) -> Result<()> {
    if !pkg.part_names().any(added) {
        return Ok(());
    }
    for part in templates {
        let mut rels = pkg.rels(part)?;
        let xml = pkg.xml_shared(part)?;
        let all = rels.0.len();
        rels.0.retain(|r| names(&xml.root, &r.id) || !pkg.target(part, r).is_some_and(|t| added(&t)));
        if rels.0.len() != all {
            pkg.put_rels(part, &rels);
        }
    }
    // A chart takes its workbook along.
    loop {
        let mut used = HashSet::new();
        for part in pkg.part_names() {
            used.extend(pkg.rels_shared(part)?.0.iter().filter_map(|rel| pkg.target(part, rel)));
        }
        let gone: Vec<String> = pkg.part_names().filter(|p| added(p) && !used.contains(*p)).map(str::to_string).collect();
        if gone.is_empty() {
            return Ok(());
        }
        gone.iter().for_each(|p| pkg.remove(p));
    }
}

/// The id a layout's new relationship gets, from what it's to.
pub fn relationship_id(kind: &str, target: &str) -> String {
    let mut hash = std::hash::DefaultHasher::new();
    std::hash::Hasher::write(&mut hash, format!("{kind} {target}").as_bytes());
    format!("rIdD{:x}", std::hash::Hasher::finish(&hash))
}

/// Names a part's new relationships after what they're to, so that people editing at once give each the
/// same name in whatever order their changes come.
fn name_relationships(pkg: &mut Package, part: &str, had: &crate::opc::rels::Relationships) -> Result<()> {
    let mut rels = pkg.rels(part)?;
    let mut renamed = Vec::new();
    for r in rels.0.iter_mut().filter(|r| had.get(&r.id).is_none()) {
        let id = relationship_id(&r.rel_type, &r.target);
        renamed.push((std::mem::replace(&mut r.id, id.clone()), id));
    }
    if renamed.is_empty() {
        return Ok(());
    }
    fn rename(el: &mut Element, renamed: &[(String, String)]) {
        for a in el.attrs.iter_mut().filter(|a| a.ns.as_deref().is_some_and(|n| ns::same(n, ns::R))) {
            if let Some((_, to)) = renamed.iter().find(|(from, _)| a.value == *from) {
                a.value = to.as_str().into();
            }
        }
        el.elements_mut().for_each(|e| rename(e, renamed));
    }
    let mut xml = pkg.xml(part)?;
    rename(&mut xml.root, &renamed);
    let kind = pkg.content_type(part).unwrap_or(types::PPTX_LAYOUT).to_string();
    pkg.put_xml(part, &xml, &kind);
    pkg.put_rels(part, &rels);
    Ok(())
}

/// Whether something under `el` names the relationship `id`, in an attribute of any name: older markup has some of its
/// own (`o:relid`).
fn names(el: &Element, id: &str) -> bool {
    el.attrs.iter().any(|a| a.value == id) || el.elements().any(|e| names(e, id))
}

/// The children of `p:sld`, in schema order. A transition with something newer in it is in an `mc:AlternateContent`.
pub const SLIDE_ORDER: &[&[&str]] = &[&["cSld"], &["clrMapOvr"], &["transition", "AlternateContent"], &["timing"], &["extLst"]];

/// Whether what's in a slide is in the order PowerPoint takes it in. Files Writan saved can have one that isn't.
fn in_order(slide: &Slide) -> bool {
    slide.origin.get().is_none_or(|root| !root.is(ns::P, "sld") || root.children_in_order(SLIDE_ORDER))
}

fn write_slide(slide: &Slide, part: &str, out: &mut Out, removed_jumps: &std::collections::HashSet<String>) -> Result<()> {
    let mut ctx = PartCtx::load(&out.pkg, part)?;
    let kinds = ["sld", "sldLayout", "sldMaster"];
    let mut root = kinds.iter().find_map(|kind| origin_as(&slide.origin, ns::P, kind)).unwrap_or_else(new_slide);
    super::comments::put_list(&mut root, Vec::new());
    if slide.hidden {
        root.set_attr("", "show", "0");
    } else {
        root.remove_attr("", "show");
    }
    let c_sld = root.child_or_insert(ns::P, "cSld");
    match &slide.name {
        Some(n) => c_sld.set_attr("", "name", n),
        None => {
            c_sld.remove_attr("", "name");
        }
    }
    let tree = c_sld.child_or_insert(ns::P, "spTree");
    if tree.child(ns::P, "nvGrpSpPr").is_none() {
        *tree = new_tree();
    }
    // The tree's own id is not a frame. A new tree uses 1; a file may use another.
    let root_id = tree
        .child(ns::P, "nvGrpSpPr")
        .and_then(|nv| nv.child(ns::P, "cNvPr"))
        .and_then(|c| c.attr("id"))
        .and_then(|id| id.parse().ok())
        .unwrap_or(1);
    let mut ids = FrameIds::new(&slide.frames, root_id);
    if let Some(bg) = c_sld.child_mut(ns::P, "bg") {
        ctx.pictures(out, bg)?;
    }
    let tree = c_sld.child_or_insert(ns::P, "spTree");
    let mut shapes = Vec::new();
    for frame in &slide.frames {
        if let Some(mut el) = write_frame(frame, &mut ctx, out, &mut ids)? {
            ctx.pictures(out, &mut el)?;
            let Body::Slides { slides, .. } = &out.doc.body else { continue };
            ctx.slides(&mut el, &|part| slides.iter().any(|s| s.part.as_deref() == Some(part)));
            shapes.push(el);
        }
    }
    // Shapes go after the tree's own properties and before its extensions.
    let at = tree
        .children
        .iter()
        .position(|n| matches!(n, crate::xml::Node::Element(e) if e.is(ns::P, "extLst")))
        .unwrap_or(tree.children.len());
    tree.children.splice(at..at, shapes.into_iter().map(crate::xml::Node::Element));
    if !removed_jumps.is_empty() {
        remove_jumps(&mut root, removed_jumps);
    }
    if let Some(timing) = root.child_mut(ns::P, "timing") {
        ctx.sounds(out, timing)?;
    }
    // A slide made here had its transition and animations before it had content, and PowerPoint repairs a
    // file with them in that order. So did files Writan saved.
    if root.is(ns::P, "sld") && !root.children_in_order(SLIDE_ORDER) {
        root.sort_children(SLIDE_ORDER);
    }
    if out.by_bytes {
        let said: Vec<_> = root.attrs.iter().filter(|a| a.is_ns_decl()).cloned().collect();
        root.elements_mut().for_each(|e| drop_repeated_namespaces(e, &said));
    }
    let doc = XmlDoc::new(root);
    ctx.finish(&mut out.pkg);
    let kind = out.pkg.content_type(part).unwrap_or(types::PPTX_SLIDE).to_string();
    put_if_changed(&mut out.pkg, part, doc, &kind)
}

/// Leaves out the namespaces `el` declares just as they are around it, `said`. Markup that came from
/// someone else says them again, and layouts are compared by their markup.
fn drop_repeated_namespaces(el: &mut Element, said: &[crate::xml::Attr]) {
    el.attrs.retain(|a| !a.is_ns_decl() || !said.contains(a));
    let own: Vec<_> = el.attrs.iter().filter(|a| a.is_ns_decl()).cloned().collect();
    if own.is_empty() {
        return el.elements_mut().for_each(|e| drop_repeated_namespaces(e, said));
    }
    let around = said.iter().filter(|a| !own.iter().any(|o| (&o.prefix, &o.local) == (&a.prefix, &a.local)));
    let said: Vec<_> = around.chain(&own).cloned().collect();
    el.elements_mut().for_each(|e| drop_repeated_namespaces(e, &said));
}

/// Takes the clicks to slides that are `gone` off layouts and masters.
fn drop_jumps_in_designs(pkg: &mut Package, gone: &HashSet<String>) -> Result<()> {
    let designs = |p: &&str| (p.contains("/slideLayouts/") || p.contains("/slideMasters/")) && p.ends_with(".xml");
    let designs: Vec<String> = pkg.part_names().filter(designs).map(str::to_string).collect();
    for part in designs {
        let mut rels = pkg.rels(&part)?;
        let jumps = |r: &&crate::opc::rels::Relationship| r.is(kind::SLIDE) && pkg.target(&part, r).is_some_and(|t| gone.contains(&t));
        let ids: HashSet<String> = rels.0.iter().filter(jumps).map(|r| r.id.clone()).collect();
        if ids.is_empty() {
            continue;
        }
        let mut xml = pkg.xml(&part)?;
        remove_jumps(&mut xml.root, &ids);
        rels.0.retain(|r| !ids.contains(&r.id));
        let kind = pkg.content_type(&part).unwrap_or(types::PPTX_LAYOUT).to_string();
        pkg.put_xml(&part, &xml, &kind);
        pkg.put_rels(&part, &rels);
    }
    Ok(())
}

fn remove_jumps(el: &mut Element, ids: &std::collections::HashSet<String>) {
    el.children.retain(|child| {
        !matches!(child, crate::xml::Node::Element(e)
        if ["hlinkClick", "hlinkMouseOver", "hlinkHover"].iter().any(|n| e.is(ns::A, n))
            && e.attr("action").is_some_and(|action| action.eq_ignore_ascii_case("ppaction://hlinksldjump"))
            && rel_attr(e, "id").is_some_and(|id| ids.contains(id)))
    });
    el.elements_mut().for_each(|e| remove_jumps(e, ids));
}

/// Frame ids, unique within a slide: a frame's own, or the next free one for frames without.
struct FrameIds {
    next: u32,
    used: std::collections::HashSet<u32>,
}

impl FrameIds {
    /// `root_id` is the spTree group. 0 means "no id", and 1 is reserved because a new tree uses it.
    fn new(frames: &[Frame], root_id: u32) -> FrameIds {
        fn collect(frames: &[Frame], used: &mut std::collections::HashSet<u32>) {
            for frame in frames {
                used.insert(frame.id);
                if let FrameContent::Group { frames } = &frame.content {
                    collect(frames, used);
                }
            }
        }
        let mut used = std::collections::HashSet::from([0, 1]);
        if root_id != 0 {
            used.insert(root_id);
        }
        collect(frames, &mut used);
        FrameIds { next: 2, used }
    }

    fn id(&mut self, frame: &Frame) -> Result<u32> {
        if frame.id != 0 {
            return Ok(frame.id);
        }
        while self.used.contains(&self.next) {
            self.next = self.next.checked_add(1).ok_or_else(|| Error::Invalid("no shape ids remain".into()))?;
        }
        let id = self.next;
        self.used.insert(id);
        Ok(id)
    }
}

/// A frame's markup by itself, for a shape that isn't in a presentation. It names its pictures itself
/// ([`crate::formats::common::media_ref`]).
pub fn frame_markup(doc: &Document, frame: &Frame) -> Result<Option<Element>> {
    let (mut ctx, mut out) = (PartCtx::new(""), Out::naming(doc));
    let mut el = write_frame(frame, &mut ctx, &mut out, &mut FrameIds::new(std::slice::from_ref(frame), 0))?;
    el.iter_mut().for_each(|el| ctx.name(el));
    Ok(el)
}

fn write_frame(frame: &Frame, ctx: &mut PartCtx, out: &mut Out, ids: &mut FrameIds) -> Result<Option<Element>> {
    let id = ids.id(frame)?;
    let mut el = match &frame.content {
        FrameContent::Shape { text, connector } => {
            let (local, nv) = if *connector { ("cxnSp", "nvCxnSpPr") } else { ("sp", "nvSpPr") };
            let mut el = origin_as(&frame.origin, ns::P, local).unwrap_or_else(|| {
                let c_nv = if *connector { "cNvCxnSpPr" } else { "cNvSpPr" };
                let mut c = Element::new(ns::P, c_nv);
                // A text box is a plain rectangle of text; a filled shape or another outline isn't one.
                let plain = frame.shape.preset.as_deref().is_none_or(|p| p == "rect") && frame.shape.fill.is_none();
                if !*connector && frame.placeholder.is_none() && text.is_some() && plain {
                    c.set_attr("", "txBox", "1");
                }
                Element::new(ns::P, local).with_child(nv_props(nv, c)).with_child(Element::new(ns::P, "spPr"))
            });
            patch_nv(&mut el, nv, frame, id);
            frame.shape.patch(el.child_or_insert(ns::P, "spPr"));
            el.remove_children(ns::P, "txBody");
            if let Some(body) = text.as_ref().filter(|_| !*connector) {
                // txBody goes after spPr and style, before extensions.
                el.place(write_text_body(body, ns::P, ctx), &[&["nvSpPr"], &["spPr"], &["style"], &["txBody"], &["extLst"]]);
            }
            el
        }
        FrameContent::Picture { image } => write_picture(frame, image, id, ctx, out)?,
        FrameContent::Table { table } => {
            let mut el = origin_as(&frame.origin, ns::P, "graphicFrame").unwrap_or_else(|| {
                let mut locks = Element::new(ns::A, "graphicFrameLocks");
                locks.set_attr("", "noGrp", "1");
                Element::new(ns::P, "graphicFrame")
                    .with_child(nv_props("nvGraphicFramePr", Element::new(ns::P, "cNvGraphicFramePr").with_child(locks)))
                    .with_child(Element::new(ns::P, "xfrm"))
                    .with_child(
                        Element::new(ns::A, "graphic").with_child(Element::new(ns::A, "graphicData").with_attr("", "uri", TABLE_URI)),
                    )
            });
            patch_nv(&mut el, "nvGraphicFramePr", frame, id);
            patch_graphic_xfrm(&mut el, frame);
            let data = el.child_or_insert(ns::A, "graphic").child_or_insert(ns::A, "graphicData");
            data.set_attr("", "uri", TABLE_URI);
            data.remove_children(ns::A, "tbl");
            data.push(write_table(table, ctx));
            el
        }
        FrameContent::Group { frames } => {
            let mut el = origin_as(&frame.origin, ns::P, "grpSp").unwrap_or_else(|| {
                Element::new(ns::P, "grpSp")
                    .with_child(nv_props("nvGrpSpPr", Element::new(ns::P, "cNvGrpSpPr")))
                    .with_child(Element::new(ns::P, "grpSpPr"))
            });
            patch_nv(&mut el, "nvGrpSpPr", frame, id);
            // A group's children are placed in its child space; a new group's is its own box.
            let mut shape = frame.shape.clone();
            if let Some(x) = shape.xfrm.as_mut().filter(|x| x.child.is_none()) {
                x.child = Some((x.x, x.y, x.width, x.height));
            }
            shape.patch(el.child_or_insert(ns::P, "grpSpPr"));
            let at = el
                .children
                .iter()
                .position(|n| matches!(n, crate::xml::Node::Element(e) if e.is(ns::P, "extLst")))
                .unwrap_or(el.children.len());
            let mut children = Vec::new();
            for f in frames {
                if let Some(c) = write_frame(f, ctx, out, ids)? {
                    children.push(crate::xml::Node::Element(c));
                }
            }
            el.children.splice(at..at, children);
            el
        }
        // Charts, diagrams and objects from this format come back as they were; other formats'
        // raw markup can't sit on a slide.
        FrameContent::Raw { xml, chart_part, edits } if xml.in_ns(ns::P) || xml.in_ns(ns::MC) => {
            let mut el = xml.clone();
            let edited = if edits.is_empty() {
                None
            } else {
                let source = super::chart_source(&out.pkg, Some(&ctx.part), xml, chart_part.as_deref())
                    .ok_or_else(|| Error::Invalid("missing chart relationship".into()))?;
                Some(super::chart::save(out, &source, edits)?)
            };
            if let Some(part) = edited.as_ref().or(chart_part.as_ref()) {
                if !out.pkg.has(part) {
                    return Err(Error::MissingPart(part.clone()));
                }
                let chart =
                    super::chart_element_mut(&mut el).ok_or_else(|| Error::Invalid("a copied chart has no chart reference".into()))?;
                let rid = if chart.in_ns(ns::CX) {
                    let rid = ctx.relate("chartEx", part);
                    if let Some(r) = ctx.rels.0.iter_mut().find(|r| r.id == rid) {
                        r.rel_type = "http://schemas.microsoft.com/office/2014/relationships/chartEx".into();
                    }
                    rid
                } else {
                    ctx.relate(kind::CHART, part)
                };
                chart.remove_attr("", super::UNSAVED);
                chart.set_attr(ns::R, "id", rid);
                patch_nv(super::graphic_frame_mut(&mut el).unwrap(), "nvGraphicFramePr", frame, id);
            }
            if super::chart_element(&el).is_some() {
                patch_graphic_xfrm(super::graphic_frame_mut(&mut el).unwrap(), frame);
                patch_fallback(&mut el, frame, id);
            } else if let Some((from, to)) = super::raw_box(xml).zip(frame.shape.xfrm.as_ref()).filter(|(from, to)| from != *to) {
                if el.in_ns(ns::MC) {
                    el.elements_mut().flat_map(|version| version.elements_mut()).for_each(|shape| move_box(shape, &from, to));
                } else {
                    move_box(&mut el, &from, to);
                }
            }
            el
        }
        FrameContent::Raw { .. } => return Ok(None),
    };
    if let FrameContent::Raw { .. } = &frame.content {
        patch_alt(&mut el, frame);
    }
    // Keep unknown action links and all attributes of unchanged hyperlinks intact.
    if let Some(nv) = el
        .children
        .iter_mut()
        .filter_map(|n| match n {
            crate::xml::Node::Element(e) => Some(e),
            _ => None,
        })
        .find(|e| e.in_ns(ns::P) && e.local.starts_with("nv"))
    {
        let c = nv.child_or_insert(ns::P, "cNvPr");
        crate::formats::dml::patch_link(frame.link.as_ref(), c, ctx);
    }
    if matches!(frame.content, FrameContent::Shape { .. } | FrameContent::Table { .. }) {
        el = wrap_equations(el, frame, id);
    }
    Ok(Some(el))
}

/// Puts alt text that changed on an object that's otherwise kept as it was, in each version of it
/// there is.
fn patch_alt(el: &mut Element, frame: &Frame) {
    let was = el.descendant(ns::P, "cNvPr").map(AltText::read).unwrap_or_default();
    if was == AltText::new(frame.description.as_deref(), frame.decorative) {
        return;
    }
    if el.in_ns(ns::MC) {
        return el.elements_mut().flat_map(Element::elements_mut).for_each(|version| patch_alt(version, frame));
    }
    let nv = el.elements_mut().find(|e| e.in_ns(ns::P) && e.local.starts_with("nv"));
    if let Some(c) = nv.and_then(|nv| nv.child_mut(ns::P, "cNvPr")) {
        alt::patch(c, frame.description.as_deref(), frame.decorative);
    }
}

/// PowerPoint only opens a shape or table with an equation (`a14:m`) in its text when it's wrapped:
/// in what it was read from, which is in its origin, or a new wrapper if the equation came later.
/// One whose equations are gone needs none, and the old picture of them goes too.
fn wrap_equations(mut el: Element, frame: &Frame, id: u32) -> Element {
    let wrapper = el.child(ns::MC, "AlternateContent").cloned();
    el.remove_children(ns::MC, "AlternateContent");
    if super::equations(&el).is_empty() {
        return el;
    }
    let mut wrapper = wrapper.unwrap_or_else(|| Element::new(ns::MC, "AlternateContent"));
    patch_fallback(&mut wrapper, frame, id);
    let choice = wrapper.child_or_insert(ns::MC, "Choice");
    choice.set_attr("", "Requires", "a14");
    // What `Requires` names has to be declared here or further out, whatever the shape declares.
    choice.declare(Some("a14"), ns::A14);
    choice.children = vec![crate::xml::Node::Element(el)];
    wrapper
}

/// Keeps the picture that older versions show in place of a frame (`mc:Fallback`) where the frame is.
/// A table's is another table.
fn patch_fallback(wrapper: &mut Element, frame: &Frame, id: u32) {
    let Some(old) = wrapper.child_mut(ns::MC, "Fallback").and_then(|f| f.elements_mut().find(|e| e.in_ns(ns::P))) else { return };
    let nv = match old.local.as_str() {
        "pic" => "nvPicPr",
        "sp" => "nvSpPr",
        "graphicFrame" => {
            patch_nv(old, "nvGraphicFramePr", frame, id);
            return patch_graphic_xfrm(old, frame);
        }
        _ => return,
    };
    patch_nv(old, nv, frame, id);
    if let Some(x) = &frame.shape.xfrm {
        let props = old.child_or_insert(ns::P, "spPr");
        if props.child(ns::A, "xfrm").map(crate::drawing::Xfrm::parse).as_ref() != Some(x) {
            props.remove_children(ns::A, "xfrm");
            props.children.insert(0, crate::xml::Node::Element(x.to_xml(ns::A)));
        }
    }
}

fn nv_props(local: &str, c_nv_x: Element) -> Element {
    Element::new(ns::P, local).with_child(Element::new(ns::P, "cNvPr")).with_child(c_nv_x).with_child(Element::new(ns::P, "nvPr"))
}

fn patch_graphic_xfrm(el: &mut Element, frame: &Frame) {
    if let Some(x) = &frame.shape.xfrm {
        if el.child(ns::P, "xfrm").map(crate::drawing::Xfrm::parse).as_ref() != Some(x) {
            el.place(x.to_xml(ns::P), &[&["nvGraphicFramePr"], &["xfrm"], &["graphic"], &["extLst"]]);
        }
    }
}

/// Moves a shape of any kind, kept as markup, as far as `to` is from `from`. Two versions of one needn't
/// have the same box: a picture of ink has room around it for the pen's width.
fn move_box(shape: &mut Element, from: &crate::drawing::Xfrm, to: &crate::drawing::Xfrm) {
    let Some(at) = super::xfrm_mut(shape) else { return };
    let mut x = crate::drawing::Xfrm::parse(at);
    x.x.0 += to.x.0 - from.x.0;
    x.y.0 += to.y.0 - from.y.0;
    x.width.0 = (x.width.0 + to.width.0 - from.width.0).max(0);
    x.height.0 = (x.height.0 + to.height.0 - from.height.0).max(0);
    let turn = |x: &crate::drawing::Xfrm| (x.rotation, x.flip_h, x.flip_v);
    if turn(from) != turn(to) {
        (x.rotation, x.flip_h, x.flip_v) = turn(to);
    }
    let new = x.to_xml(ns::A);
    (at.attrs, at.children) = (new.attrs, new.children);
}

/// Puts the frame's id, name, description, visibility and placeholder into its non-visual properties.
fn patch_nv(el: &mut Element, nv: &str, frame: &Frame, id: u32) {
    let nv = el.child_or_insert(ns::P, nv);
    // cNvPr comes first: PowerPoint refuses children out of schema order.
    match nv.children.iter().position(|n| matches!(n, crate::xml::Node::Element(e) if e.is(ns::P, "cNvPr"))) {
        Some(i) => nv.children[..=i].rotate_right(1),
        None => nv.children.insert(0, crate::xml::Node::Element(Element::new(ns::P, "cNvPr"))),
    }
    let c = nv.child_or_insert(ns::P, "cNvPr");
    let id = id.to_string();
    if c.attr("id") != Some(id.as_str()) {
        c.set_attr("", "id", id);
    }
    if c.attr("name") != Some(frame.name.as_str()) {
        c.set_attr("", "name", &frame.name);
    }
    alt::patch(c, frame.description.as_deref(), frame.decorative);
    let hidden = c.attr("hidden").and_then(crate::units::parse_bool).unwrap_or(false);
    if hidden != frame.hidden {
        if frame.hidden {
            c.set_attr("", "hidden", "1");
        } else {
            c.remove_attr("", "hidden");
        }
    }
    let nv_pr = nv.child_or_insert(ns::P, "nvPr");
    let current = nv_pr
        .child(ns::P, "ph")
        .map(|ph| Placeholder { kind: ph.attr("type").map(str::to_string), index: ph.attr("idx").and_then(|i| i.parse().ok()) });
    if current != frame.placeholder {
        match &frame.placeholder {
            Some(p) => {
                let ph = nv_pr.child_or_insert(ns::P, "ph");
                crate::formats::dml::set_opt(ph, "type", p.kind.clone());
                crate::formats::dml::set_opt(ph, "idx", p.index.map(|i| i.to_string()));
                // ph comes first in nvPr.
                if let Some(i) = nv_pr.children.iter().position(|n| matches!(n, crate::xml::Node::Element(e) if e.is(ns::P, "ph"))) {
                    let ph = nv_pr.children.remove(i);
                    nv_pr.children.insert(0, ph);
                }
            }
            None => {
                nv_pr.remove_children(ns::P, "ph");
            }
        }
    }
}

/// The children of `p:pic`, in schema order.
const PIC: &[&[&str]] = &[&["nvPicPr"], &["blipFill"], &["spPr"], &["style"], &["extLst"]];
/// The children of `p:nvPicPr`, in schema order.
const NV_PIC_PR: &[&[&str]] = &[&["cNvPr"], &["cNvPicPr"], &["nvPr"]];

fn write_picture(frame: &Frame, image: &Image, id: u32, ctx: &mut PartCtx, out: &mut Out) -> Result<Element> {
    let template = || {
        let mut locks = Element::new(ns::A, "picLocks");
        locks.set_attr("", "noChangeAspect", "1");
        let fill = Element::new(ns::P, "blipFill")
            .with_child(Element::new(ns::A, "blip"))
            .with_child(Element::new(ns::A, "stretch").with_child(Element::new(ns::A, "fillRect")));
        Element::new(ns::P, "pic")
            .with_child(nv_props("nvPicPr", Element::new(ns::P, "cNvPicPr").with_child(locks)))
            .with_child(fill)
            .with_child(Element::new(ns::P, "spPr"))
    };
    let mut el = match origin_as(&frame.origin, ns::P, "pic") {
        Some(o) if o.child(ns::P, "nvPicPr").is_some() && o.child(ns::P, "blipFill").is_some_and(|f| f.child(ns::A, "blip").is_some()) => o,
        // A picture put in this session has no XML of its own until it's saved: an edit such as a
        // crop waits in a bare `p:pic`, and goes into the full picture here, with anything else
        // the bare one has.
        Some(o) => {
            let mut el = template();
            for c in o.elements() {
                if c.is(ns::P, "blipFill") {
                    let fill = el.child_or_insert(ns::P, "blipFill");
                    for c in c.elements().filter(|c| !c.is(ns::A, "blip")) {
                        fill.place(c.clone(), crate::formats::dml::BLIP_FILL);
                    }
                } else {
                    el.place(c.clone(), PIC);
                }
            }
            el
        }
        None => template(),
    };
    patch_nv(&mut el, "nvPicPr", frame, id);
    if let Some(nv) = el.child_mut(ns::P, "nvPicPr") {
        if nv.child(ns::P, "cNvPicPr").is_none() {
            nv.place(Element::new(ns::P, "cNvPicPr"), NV_PIC_PR);
        }
        nv.sort_children(NV_PIC_PR);
    }
    let rid = ctx.image(out, &image.media)?;
    let blip = el.child_or_insert(ns::P, "blipFill").child_or_insert(ns::A, "blip");
    // One that's pasted names its media itself, and a file can have two relationships to the same picture.
    let another = rel_attr(blip, "embed").is_some_and(|was| match from_media_ref(was) {
        Some(media) => media != image.media,
        None => ctx.rels.get(was).is_some() && !ctx.same_part(was, &rid),
    });
    if another {
        crate::formats::dml::show_picture(blip, &rid);
    } else if rel_attr(blip, "embed") != Some(rid.as_str()) {
        blip.set_attr(ns::R, "embed", rid);
    }
    let mut shape = frame.shape.clone();
    if shape.preset.is_none() && frame.origin.get().is_none() {
        shape.preset = Some("rect".into());
    }
    if shape.xfrm.is_none() {
        shape.xfrm = Some(crate::drawing::Xfrm { width: image.width, height: image.height, ..Default::default() });
    }
    shape.patch(el.child_or_insert(ns::P, "spPr"));
    // PowerPoint refuses children out of schema order, whatever order the edits came in.
    el.sort_children(PIC);
    if let Some(fill) = el.child_mut(ns::P, "blipFill") {
        fill.sort_children(crate::formats::dml::BLIP_FILL);
    }
    Ok(el)
}

/// Whether `el` holds a `p:pic` whose children aren't in schema order.
pub(crate) fn pictures_out_of_order(el: &Element) -> bool {
    if el.is(ns::P, "pic") {
        let nv = el.child(ns::P, "nvPicPr");
        return !el.children_in_order(PIC)
            || nv.is_none_or(|nv| nv.child(ns::P, "cNvPicPr").is_none() || !nv.children_in_order(NV_PIC_PR))
            || el.child(ns::P, "blipFill").is_some_and(|f| !f.children_in_order(crate::formats::dml::BLIP_FILL));
    }
    el.elements().any(pictures_out_of_order)
}

/// The children of `a:tcPr`, in schema order.
pub const TC_PR: &[&[&str]] = &[
    &["lnL"],
    &["lnR"],
    &["lnT"],
    &["lnB"],
    &["lnTlToBr"],
    &["lnBlToTr"],
    &["cell3D"],
    &["noFill", "solidFill", "gradFill", "blipFill", "pattFill", "grpFill"],
    &["headers"],
    &["extLst"],
];

fn write_table(table: &Table, ctx: &mut PartCtx) -> Element {
    let mut tbl = origin_as(&table.origin, ns::A, "tbl").unwrap_or_else(|| {
        let mut pr = Element::new(ns::A, "tblPr");
        pr.set_attr("", "firstRow", "1");
        pr.set_attr("", "bandRow", "1");
        Element::new(ns::A, "tbl").with_child(pr)
    });
    let pr = tbl.child_or_insert(ns::A, "tblPr");
    let style = table.style.clone().or_else(|| (table.origin.get().is_none()).then(|| DEFAULT_TABLE_STYLE.to_string()));
    let current = pr.child(ns::A, "tableStyleId").map(Element::text);
    // Word's style ids aren't PowerPoint's GUIDs.
    let style = style.filter(|s| s.starts_with('{'));
    if current != style {
        pr.remove_children(ns::A, "tableStyleId");
        if let Some(s) = style {
            pr.push(Element::new(ns::A, "tableStyleId").with_text(s));
        }
    }
    let grid = crate::formats::common::grid(
        tbl.child(ns::A, "tblGrid"),
        &table.columns,
        || Element::new(ns::A, "tblGrid"),
        |col, w| {
            let mut col = col.unwrap_or_else(|| Element::new(ns::A, "gridCol"));
            if col.attr("w").and_then(|v| v.parse().ok()) != Some(w.0) {
                col.set_attr("", "w", w.0.to_string());
            }
            col
        },
    );
    tbl.place(grid, &[&["tblPr"], &["tblGrid"], &["tr"]]);
    for (r, row) in table.rows.iter().enumerate() {
        let mut tr = origin_as(&row.origin, ns::A, "tr").unwrap_or_else(|| Element::new(ns::A, "tr"));
        // PowerPoint requires a row height.
        let h = row.height.map(|h| h.0).unwrap_or(370_840);
        if tr.attr("h") != Some(h.to_string().as_str()) {
            tr.set_attr("", "h", h.to_string());
        }
        let ext = tr
            .children
            .iter()
            .position(|n| matches!(n, crate::xml::Node::Element(e) if e.is(ns::A, "extLst")))
            .unwrap_or(tr.children.len());
        let mut cells = Vec::new();
        for (c, cell) in row.cells.iter().enumerate() {
            let mut tc = origin_as(&cell.origin, ns::A, "tc").unwrap_or_else(|| Element::new(ns::A, "tc"));
            let (or, oc) = if cell.covered { table.owner(r, c).unwrap_or((r, c)) } else { (r, c) };
            let owner = &table.rows[or].cells[oc];
            let n = |v: u32| (v > 1).then(|| v.to_string());
            // Each row's left cell carries gridSpan, each column's top cell rowSpan.
            // Interior cells participate in both merges.
            crate::formats::dml::set_opt(&mut tc, "gridSpan", n(owner.col_span).filter(|_| c == oc));
            crate::formats::dml::set_opt(&mut tc, "rowSpan", n(owner.row_span).filter(|_| r == or));
            crate::formats::dml::set_opt(&mut tc, "hMerge", (c > oc).then(|| "1".to_string()));
            crate::formats::dml::set_opt(&mut tc, "vMerge", (r > or).then(|| "1".to_string()));
            let mut body = tc.child(ns::A, "txBody").cloned().unwrap_or_else(|| {
                Element::new(ns::A, "txBody").with_child(Element::new(ns::A, "bodyPr")).with_child(Element::new(ns::A, "lstStyle"))
            });
            let paragraphs: Vec<_> = cell.blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None }).collect();
            for p in &paragraphs {
                body.push(write_paragraph(p, ctx));
            }
            if paragraphs.is_empty() {
                body.push(Element::new(ns::A, "p"));
            }
            tc.place(body, &[&["txBody"], &["tcPr"], &["extLst"]]);
            let fill_now = tc.child(ns::A, "tcPr").and_then(|p| p.child(ns::A, "solidFill")).and_then(crate::drawing::Color::in_drawingml);
            if fill_now != cell.fill {
                let pr = tc.child_or_insert(ns::A, "tcPr");
                match &cell.fill {
                    Some(color) => pr.place(Element::new(ns::A, "solidFill").with_child(color.to_drawingml()), TC_PR),
                    None => pr.clear(ns::A, TC_PR[7]),
                }
            }
            cells.push(crate::xml::Node::Element(tc));
        }
        tr.children.splice(ext..ext, cells);
        tbl.push(tr);
    }
    tbl
}

fn new_tree() -> Element {
    let xfrm = Element::new(ns::A, "xfrm")
        .with_child(Element::new(ns::A, "off").with_attr("", "x", "0").with_attr("", "y", "0"))
        .with_child(Element::new(ns::A, "ext").with_attr("", "cx", "0").with_attr("", "cy", "0"))
        .with_child(Element::new(ns::A, "chOff").with_attr("", "x", "0").with_attr("", "y", "0"))
        .with_child(Element::new(ns::A, "chExt").with_attr("", "cx", "0").with_attr("", "cy", "0"));
    Element::new(ns::P, "spTree")
        .with_child(
            Element::new(ns::P, "nvGrpSpPr")
                .with_child(Element::new(ns::P, "cNvPr").with_attr("", "id", "1").with_attr("", "name", ""))
                .with_child(Element::new(ns::P, "cNvGrpSpPr"))
                .with_child(Element::new(ns::P, "nvPr")),
        )
        .with_child(Element::new(ns::P, "grpSpPr").with_child(xfrm))
}

fn root(local: &str) -> Element {
    let mut el = Element::new(ns::P, local);
    el.declare(Some("a"), ns::A);
    el.declare(Some("r"), ns::R);
    el.declare(Some("p"), ns::P);
    el
}

fn new_slide() -> Element {
    root("sld").with_child(Element::new(ns::P, "cSld").with_child(new_tree()))
}

/// Text defaults: `level` sizes for each of the nine outline levels.
fn levels(container: &str, ns_: &str, size: u32, font: &str) -> Element {
    let mut el = Element::new(ns_, container);
    for lvl in 1..=9 {
        let indent = (lvl - 1) * 457_200;
        let def = Element::new(ns::A, "defRPr")
            .with_attr("", "sz", size.to_string())
            .with_attr("", "kern", "1200")
            .with_child(Element::new(ns::A, "solidFill").with_child(Element::new(ns::A, "schemeClr").with_attr("", "val", "tx1")))
            .with_child(Element::new(ns::A, "latin").with_attr("", "typeface", font))
            .with_child(Element::new(ns::A, "ea").with_attr("", "typeface", font.replace("-lt", "-ea")))
            .with_child(Element::new(ns::A, "cs").with_attr("", "typeface", font.replace("-lt", "-cs")));
        el.push(
            Element::new(ns::A, &format!("lvl{lvl}pPr"))
                .with_attr("", "marL", indent.to_string())
                .with_attr("", "algn", "l")
                .with_child(def),
        );
    }
    el
}

/// A new package with what PowerPoint needs around slides: a master with one blank layout, a
/// theme, and the presentation's own properties parts.
fn scaffold(theme: &Theme, size: SlideSize) -> Package {
    let mut pkg = Package::new();
    let main = "ppt/presentation.xml";
    let master = "ppt/slideMasters/slideMaster1.xml";
    let layout = "ppt/slideLayouts/slideLayout1.xml";
    let theme_part = "ppt/theme/theme1.xml";

    let clr_map = [
        "bg1", "lt1", "tx1", "dk1", "bg2", "lt2", "tx2", "dk2", "accent1", "accent1", "accent2", "accent2", "accent3", "accent3",
        "accent4", "accent4", "accent5", "accent5", "accent6", "accent6", "hlink", "hlink", "folHlink", "folHlink",
    ]
    .chunks(2)
    .fold(Element::new(ns::P, "clrMap"), |el, kv| el.with_attr("", kv[0], kv[1]));
    let bg = Element::new(ns::P, "bg").with_child(
        Element::new(ns::P, "bgRef").with_attr("", "idx", "1001").with_child(Element::new(ns::A, "schemeClr").with_attr("", "val", "bg1")),
    );
    let styles = Element::new(ns::P, "txStyles")
        .with_child(levels("titleStyle", ns::P, 4400, "+mj-lt"))
        .with_child(levels("bodyStyle", ns::P, 2800, "+mn-lt"))
        .with_child(levels("otherStyle", ns::P, 1800, "+mn-lt"));
    let master_xml = root("sldMaster")
        .with_child(Element::new(ns::P, "cSld").with_child(bg).with_child(new_tree()))
        .with_child(clr_map)
        .with_child(
            Element::new(ns::P, "sldLayoutIdLst")
                .with_child(Element::new(ns::P, "sldLayoutId").with_attr("", "id", "2147483649").with_attr(ns::R, "id", "rId1")),
        )
        .with_child(styles);
    let layout_xml = root("sldLayout")
        .with_attr("", "type", "blank")
        .with_attr("", "preserve", "1")
        .with_child(Element::new(ns::P, "cSld").with_attr("", "name", "Blank").with_child(new_tree()))
        .with_child(Element::new(ns::P, "clrMapOvr").with_child(Element::new(ns::A, "masterClrMapping")));
    let pres = root("presentation")
        .with_attr("", "saveSubsetFonts", "1")
        .with_child(
            Element::new(ns::P, "sldMasterIdLst")
                .with_child(Element::new(ns::P, "sldMasterId").with_attr("", "id", "2147483648").with_attr(ns::R, "id", "rId1")),
        )
        .with_child(Element::new(ns::P, "sldSz").with_attr("", "cx", size.width.0.to_string()).with_attr(
            "",
            "cy",
            size.height.0.to_string(),
        ))
        .with_child(Element::new(ns::P, "notesSz").with_attr("", "cx", "6858000").with_attr("", "cy", "9144000"))
        .with_child(levels("defaultTextStyle", ns::P, 1800, "+mn-lt"));

    pkg.put_xml(main, &XmlDoc::new(pres), types::PPTX_MAIN);
    pkg.put_xml(master, &XmlDoc::new(master_xml), types::PPTX_MASTER);
    pkg.put_xml(layout, &XmlDoc::new(layout_xml), types::PPTX_LAYOUT);
    pkg.put_xml(theme_part, &theme.to_xml(), types::THEME);
    let mut props = Element::new(ns::P, "presentationPr");
    props.declare(Some("p"), ns::P);
    pkg.put_xml("ppt/presProps.xml", &XmlDoc::new(props), PRES_PROPS);
    let mut view = Element::new(ns::P, "viewPr");
    view.declare(Some("p"), ns::P);
    pkg.put_xml("ppt/viewProps.xml", &XmlDoc::new(view), VIEW_PROPS);
    let mut table_styles = Element::new(ns::A, "tblStyleLst").with_attr("", "def", DEFAULT_TABLE_STYLE);
    table_styles.declare(Some("a"), ns::A);
    pkg.put_xml("ppt/tableStyles.xml", &XmlDoc::new(table_styles), TABLE_STYLES);

    // rId1 in each part is what the XML above refers to.
    let relate = |pkg: &mut Package, from: &str, k: &str, to: &str| pkg.relate(from, k, to).expect("relating parts of a new package");
    relate(&mut pkg, "", kind::OFFICE_DOCUMENT, main);
    relate(&mut pkg, main, kind::SLIDE_MASTER, master);
    relate(&mut pkg, main, kind::THEME, theme_part);
    relate(&mut pkg, main, "presProps", "ppt/presProps.xml");
    relate(&mut pkg, main, "viewProps", "ppt/viewProps.xml");
    relate(&mut pkg, main, "tableStyles", "ppt/tableStyles.xml");
    relate(&mut pkg, master, kind::SLIDE_LAYOUT, layout);
    relate(&mut pkg, master, kind::THEME, theme_part);
    relate(&mut pkg, layout, kind::SLIDE_MASTER, master);
    pkg
}
