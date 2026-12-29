//! Slides copied to this presentation or another one. A copy is a small presentation of its own ([`SlidesView::copy_slides`]):
//! the slides, the layouts they're on, and every part they point at. Pasted, a slide goes on the layout here that fits it best,
//! and the parts come along named by their bytes. So everyone sharing the presentation gives them the same names, undo only has to
//! take out the slides, and saving leaves out the parts nothing shows any more.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use office_core::formats::common::{from_media_ref, media_ref, name_by_bytes, name_pictures, named_by_bytes, slide_ref};
use office_core::formats::pptx::{self, comments::without};
use office_core::model::{Body, Frame, FrameContent, Kind, Media, MediaData, Origin, Placeholder as Ph, Slide};
use office_core::opc::{content_types::types, names, rels::kind, rels::Relationship, Package};
use office_core::xml::{ns, Element};
use office_core::Layer;
use office_engine::collab::{base64, unbase64};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::clicks::name_jumps_in;
use super::commands::{for_each_origin, for_each_picture, for_each_raw, name_fill_pictures};
use super::design::{inherit_plain_frame, plain_frames};
use super::designs::{put_rels, rels_of, Rels};
use super::footers::kind_of;
use super::table_style::{add_styles, all_markup, is_built_in, style_markup};
use super::templates::starter_kind;
use super::{clicks, placeholder, SStep, Sel, SlidesView};
use crate::templates::{family, Placeholder};
use crate::{Decks, Template};

/// The part of a copy that says what's copied.
const COPIED: &str = "copied.json";

#[derive(Serialize, Deserialize)]
struct Copied {
    /// The presentation it's from, by [`SlidesView::clipboard_scope`].
    deck: Option<[u8; 16]>,
    /// The parts of the slides. The copy also has an empty slide for each other one they link to.
    slides: Vec<String>,
}

impl SlidesView {
    /// The slides at `indexes`, for [`Self::paste_slides`] here or in another presentation.
    pub fn copy_slides(&self, indexes: &[usize]) -> Option<Vec<u8>> {
        let mut doc = self.to_write().into_owned();
        let deck = self.clipboard_scope();
        let (mut linked, mut named) = (HashSet::new(), Vec::new());
        for &i in indexes {
            linked.extend(self.linked_slides(self.slides().get(i)?));
        }
        for i in 0..self.slides().len() {
            // A new one is named when it's saved, which here is now.
            let new = self.slides()[i].part.is_none().then(|| crate::free_part_in(&self.doc, &named, None));
            named.extend(new.clone());
            let Body::Slides { slides, .. } = &mut doc.body else { return None };
            slides[i].part = slides[i].part.take().or(new);
        }
        let Body::Slides { slides, .. } = &mut doc.body else { return None };
        let (mut at, mut copied) = (0, Vec::new());
        slides.retain_mut(|s| {
            let picked = indexes.contains(&at);
            at += 1;
            if picked {
                copied.extend(s.part.clone());
                // Its comments stay where they were made, as in PowerPoint.
                s.origin = s.origin.get().map(|o| Origin::new(without(o))).unwrap_or_default();
            } else if s.part.as_ref().is_some_and(|p| linked.contains(p)) {
                *s = Slide { part: s.part.take(), layout: s.layout.take(), ..Default::default() };
            } else {
                return false;
            }
            true
        });
        if copied.is_empty() {
            return None;
        }
        let mut pkg = pptx::write(&doc).ok()?;
        Decks.write_parts(&doc, &mut pkg, Kind::Slides).ok()?;
        keep_only(&mut pkg, &copied)?;
        pkg.put(COPIED, serde_json::to_vec(&Copied { deck, slides: copied }).ok()?, "application/json");
        pkg.to_bytes().ok()
    }

    /// The slides something on `slide` links to.
    fn linked_slides(&self, slide: &Slide) -> Vec<String> {
        let (pkg, part) = (self.doc.package.as_ref(), slide.relationship_part());
        let found = RefCell::new(Vec::new());
        let note = |id: &str| {
            let to = clicks::named(pkg, part, id)?;
            found.borrow_mut().extend(office_core::formats::common::from_slide_ref(&to).map(str::to_string));
            Some(to)
        };
        slide.frames.iter().for_each(|f| each_jump(&mut f.clone(), &note));
        found.into_inner()
    }

    /// Puts slides from [`Self::copy_slides`] after the slide at `after`, as one change, and shows the first. Returns how
    /// many there are.
    pub fn paste_slides(&mut self, copy: Arc<[u8]>, after: usize) -> Option<usize> {
        let mut from = SlidesView::open_arc(copy).ok()?;
        let Copied { deck, slides } = serde_json::from_slice(from.doc.package.as_ref()?.part(COPIED).ok()?).ok()?;
        let ours = deck.is_some() && self.chart_clipboard_scope.get() == Some(&deck);
        let after = after.min(self.slides().len().saturating_sub(1));
        let picked: Vec<usize> =
            slides.iter().map(|p| from.slides().iter().position(|s| s.part.as_ref() == Some(p))).collect::<Option<_>>()?;

        // Each one's name here, and its layout.
        let seed = self.new_part_seed();
        let mut parts: Vec<String> = Vec::new();
        for _ in &picked {
            parts.push(crate::free_part_in(&self.doc, &parts, seed.as_deref()));
        }
        let mut layouts = Vec::new();
        for &i in &picked {
            let same = from.slides()[i].layout.clone().filter(|l| ours && crate::template(&self.doc, Some(l)).is_some());
            let started = if same.is_none() { from.off_starter(i, &self.near_layouts(after)) } else { None };
            let on = same.clone().or(started).or_else(|| self.closest_layout(&from, i, after));
            layouts.push((on, same.is_some()));
        }
        let size = self.slide_size();
        from.set_size(size.width.0, size.height.0, false);

        let source = from.doc.package.as_ref()?;
        let mut brought = Brought { from: source, to: self.doc.package.clone()?, names: HashMap::new(), parts: Vec::new() };
        let mut pasted = Vec::new();
        for (n, &i) in picked.iter().enumerate() {
            let own = &from.slides()[i];
            let (layout, same) = &layouts[n];
            let mut slide = own.clone();
            if !same {
                let to = crate::template(&self.doc, layout.as_deref());
                let places = to.map(|to| places(&from, own, to)).unwrap_or_default();
                for (k, f) in slide.frames.iter_mut().enumerate() {
                    match places.get(&k) {
                        Some(ph) => f.placeholder = Some(ph.clone()),
                        // Its footers are put in their places below.
                        None if kind_of(f).is_some() => {}
                        None => placeholder::write_out(&from.doc, &from.art, own, f),
                    }
                }
            }
            for f in &mut slide.frames {
                if !ours {
                    zooms_to_pictures(f);
                }
                let goes = |id: &str| {
                    let to = clicks::named(Some(source), own.part.as_deref(), id)?;
                    let part = office_core::formats::common::from_slide_ref(&to)?;
                    let copied = slides.iter().position(|s| s == part).map(|at| parts[at].clone());
                    let there = || self.slides().iter().find_map(|s| s.part.clone().filter(|p| ours && p == part));
                    copied.or_else(there).map(|part| slide_ref(&part))
                };
                each_jump(f, &goes);
                brought.media(f)?;
            }
            slide.relationship_source = Some(brought.rels(own.part.as_deref()?, layout.as_deref())?);
            slide.part = Some(parts[n].clone());
            slide.layout.clone_from(layout);
            slide.read_as = Default::default();
            pasted.push(slide);
        }
        let mut used = HashSet::new();
        pasted.iter_mut().flat_map(|s| &mut s.frames).for_each(|f| {
            each_table(f, &mut |t| used.extend(t.style.clone()));
        });
        let (styles, renamed) = brought_styles(&brought.to, style_markup(source, &used));
        pasted.iter_mut().flat_map(|s| &mut s.frames).for_each(|f| {
            each_table(f, &mut |t| t.style = t.style.take().map(|id| renamed.get(&id).cloned().unwrap_or(id)));
        });
        let notes: Vec<_> = picked
            .iter()
            .map(|&i| {
                let mut paragraphs = crate::notes(&from.doc, i);
                paragraphs.iter_mut().for_each(crate::drop_part_refs);
                paragraphs
            })
            .collect();

        // It all came along, so from here on this presentation changes.
        let Brought { to, parts: names, .. } = brought;
        self.doc.package = Some(to);
        for part in names.iter().filter(|p| !p.ends_with(".xml")) {
            self.list_media(part);
        }
        self.add_table_styles(&styles);
        self.share_parts(&names, &styles);
        for (part, notes) in parts.iter().zip(notes).filter(|(_, n)| !n.is_empty()) {
            crate::put_notes(&mut self.doc, part.clone(), notes);
        }
        crate::ppt_mut(&mut self.doc).given.extend(parts.iter().cloned());
        self.share_copied_notes(&parts.iter().cloned().map(Some).collect::<Vec<_>>());

        self.end_edit();
        self.release_caret_bullet();
        let (before, sel) = (self.replica.is_some().then(|| self.slides().to_vec()), self.sel.clone());
        let (at, section) = (after + 1, self.section_at(after));
        for (n, slide) in pasted.iter_mut().enumerate() {
            slide.section.clone_from(&section);
            let (Some(layout), false) = &layouts[n] else { continue };
            // A new deck's own slide stays one, for a theme to be put on it.
            let started = starter_kind(slide).is_some().then(|| slide.origin.clone());
            slide.layout = None;
            self.put_on_layout(slide, at + n, layout);
            slide.origin = started.unwrap_or_else(|| slide.origin.clone());
        }
        let count = pasted.len();
        for (n, slide) in pasted.iter().enumerate() {
            self.slides_mut().insert(at + n, slide.clone());
            self.revisions.insert(at + n, self.next_revision);
            self.next_revision += 1;
        }
        self.bump_slidenums(at);
        self.sel = Sel { active: at, frames: Vec::new(), editing: None };
        self.record_deck_step(before, SStep::InsertSlides { at, slides: pasted }, sel);
        // Their boxes are the sizes they were.
        self.to_fit.clear();
        Some(count)
    }

    /// The layouts of the master the slide at `index` is on, or all of them.
    fn near_layouts(&self, index: usize) -> Vec<&Template> {
        let all = crate::layouts(&self.doc);
        let master = self.slides().get(index).and_then(|s| crate::template(&self.doc, s.layout.as_deref())?.master.clone());
        let near: Vec<&Template> = all.iter().copied().filter(|l| master.is_some() && l.master == master).collect();
        if near.is_empty() {
            all
        } else {
            near
        }
    }

    /// The layout for the slide at `index` of another presentation, going after the one at `after` here: one with the same
    /// name, of the same kind, or with the places that fit it best.
    fn closest_layout(&self, from: &SlidesView, index: usize, after: usize) -> Option<String> {
        let slide = &from.slides()[index];
        let was = crate::template(&from.doc, slide.layout.as_deref());
        let named = |l: &Template| was.is_some_and(|w| !w.name.is_empty() && w.name.eq_ignore_ascii_case(&l.name));
        let kind = was.and_then(|w| w.layout_type.as_deref()).filter(|k| !matches!(*k, "cust" | "userDrawn"));
        let alike = |l: &Template| kind.is_some() && l.layout_type.as_deref() == kind;
        // The text left without a place counts most, then the places left empty.
        let misfit = |l: &Template| {
            let taken = places(from, slide, l).len();
            let filled = slide.frames.iter().filter(|f| f.placeholder.is_some() && kind_of(f).is_none()).count();
            let there = l.placeholders.iter().filter(|p| family(&p.kind) != "other").count();
            (filled - taken, there - taken)
        };
        let (near, all) = (self.near_layouts(after), crate::layouts(&self.doc));
        let first = |of: &[&Template], is: &dyn Fn(&Template) -> bool| of.iter().find(|l| is(l)).map(|l| l.part.clone());
        let layout = first(&near, &named).or_else(|| first(&all, &named)).or_else(|| first(&near, &alike));
        layout.or_else(|| near.iter().min_by_key(|l| misfit(l)).map(|l| l.part.clone()))
    }

    /// Has a slide of a new deck, whose text is in plain boxes, fill the places of the layout among `layouts` it's like, as a
    /// theme does. Returns that layout.
    fn off_starter(&mut self, index: usize, layouts: &[&Template]) -> Option<String> {
        let (size, reference) = (self.slide_size(), office_core::model::SlideSize::default());
        let scale = (size.width.0 as f64 / reference.width.0 as f64, size.height.0 as f64 / reference.height.0 as f64);
        let plain = plain_frames(self, &self.slides()[index], index, scale)?;
        let layout = layouts.iter().find(|l| l.name.eq_ignore_ascii_case(plain.name))?;
        let slide = &mut self.slides_mut()[index];
        for (k, reference) in plain.frames.iter().enumerate() {
            let is = |f: &&mut Frame| f.placeholder.is_none() && f.id == reference.id && f.name == reference.name;
            let Some(f) = slide.frames.iter_mut().find(is) else { continue };
            let Some(p) = layout.matching(if k == 0 { "title" } else { "obj" }, Some(k as u32)) else { continue };
            f.placeholder = Some(filling(p));
            inherit_plain_frame(f, reference);
        }
        super::templates::clear_starter(slide);
        Some(layout.part.clone())
    }

    /// Lists a picture, video or sound of the package among the document's.
    fn list_media(&mut self, part: &str) {
        let Some(content_type) = self.doc.package.as_ref().and_then(|p| p.content_type(part)).map(str::to_string) else { return };
        if self.doc.media(part).is_none() && ["image/", "video/", "audio/"].iter().any(|k| content_type.starts_with(k)) {
            self.doc.push_media(Media { id: part.to_string(), content_type, data: MediaData::InPackage });
        }
    }

    fn add_table_styles(&mut self, styles: &[Element]) {
        if self.doc.package.as_mut().is_some_and(|pkg| add_styles(pkg, styles)) {
            self.tables = super::table_style::TableStyles::read(&self.doc);
        }
    }

    /// Sends parts that came along to the others, when shared. A copy made for recovery hasn't got them.
    fn share_parts(&mut self, names: &[String], styles: &[Element]) {
        if let Some(j) = &mut self.journal {
            j.invalidate();
        }
        let Some(pkg) = self.doc.package.as_ref().filter(|_| self.replica.is_some()) else { return };
        let part = |name: &String| Some(json!([name, pkg.content_type(name)?, base64(pkg.part(name).ok()?), rels_of(pkg, name, &[])?]));
        let parts: Vec<Value> = names.iter().filter_map(part).collect();
        let styles: Vec<String> = styles.iter().map(Element::to_xml_string).collect();
        self.collab_extra.push(json!({ "parts": parts, "tableStyles": styles }));
    }

    /// Adds the parts someone's pasted slides brought ([`Self::share_parts`]).
    pub(super) fn take_parts(&mut self, sent: &Value) {
        for p in sent["parts"].as_array().into_iter().flatten() {
            let (Some(name), Some(content_type)) = (p[0].as_str(), p[1].as_str()) else { continue };
            let Some(pkg) = self.doc.package.as_mut().filter(|pkg| named_by_bytes(name) && !pkg.has(name)) else { continue };
            let (Some(bytes), Ok(rels)) = (p[2].as_str().and_then(unbase64), serde_json::from_value::<Rels>(p[3].clone())) else {
                continue;
            };
            pkg.put(name, bytes, content_type);
            put_rels(pkg, name, &rels);
            self.list_media(name);
        }
        let styles = sent["tableStyles"].as_array().into_iter().flatten();
        let styles: Vec<Element> = styles.filter_map(|s| office_core::xml::parse_element(s.as_str()?).ok()).collect();
        self.add_table_styles(&styles);
    }
}

/// Drops from a package what the slides `copied` don't need: other slides' parts, and layouts and masters none of them is on.
fn keep_only(pkg: &mut Package, copied: &[String]) -> Option<()> {
    let main = pkg.main_part().ok()?;
    let one = |pkg: &Package, part: &str, kind: &str| pkg.related(part, kind).ok()?.into_iter().next().map(|(_, to)| to);
    let layouts: HashSet<String> = copied.iter().filter_map(|s| one(pkg, s, kind::SLIDE_LAYOUT)).collect();
    let masters: HashSet<String> = layouts.iter().filter_map(|l| one(pkg, l, kind::SLIDE_MASTER)).collect();
    let mut kept = HashSet::from([main.clone()]);
    let mut left = vec![main.clone()];
    while let Some(part) = left.pop() {
        let slide = pkg.content_type(&part) == Some(types::PPTX_SLIDE);
        for r in &pkg.rels_shared(&part).ok()?.0 {
            let Some(to) = pkg.target(&part, r).filter(|to| pkg.has(to)) else { continue };
            let needed = match () {
                _ if r.is(kind::SLIDE_LAYOUT) => layouts.contains(&to),
                _ if r.is(kind::SLIDE_MASTER) => masters.contains(&to),
                _ if part == main => [kind::SLIDE, kind::THEME, "tableStyles"].iter().any(|k| r.is(k)),
                // The slides they link to are only there to be named.
                _ if slide => copied.contains(&part),
                _ => true,
            };
            if needed && kept.insert(to.clone()) {
                left.push(to);
            }
        }
    }
    let gone: Vec<String> = pkg.part_names().filter(|p| !p.ends_with(".rels") && !kept.contains(*p)).map(str::to_string).collect();
    gone.iter().for_each(|p| pkg.remove(p));
    Some(())
}

/// Parts on their way from one package to another, each named by its bytes there.
struct Brought<'a> {
    from: &'a Package,
    to: Package,
    names: HashMap<String, Option<String>>,
    /// What they're called in `to`, each after the ones it points at.
    parts: Vec<String>,
}

impl Brought<'_> {
    /// Brings a part along with all it points at. `None` for one that isn't there.
    fn part(&mut self, part: &str) -> Option<String> {
        if let Some(done) = self.names.get(part) {
            return done.clone();
        }
        // Until it's here, for parts that point at each other.
        self.names.insert(part.to_string(), None);
        if !self.from.has(part) {
            return None;
        }
        // Some apps don't say what a video is.
        let content_type = self.from.content_type(part).unwrap_or("application/octet-stream").to_string();
        let mut rels = self.from.rels(part).ok()?.0;
        rels.iter_mut().for_each(|r| self.related(part, r));
        let mut bytes = Vec::new();
        let mut read = |_, piece: &[u8]| {
            bytes.extend_from_slice(piece);
            true
        };
        self.from.read_part(part, &mut read).ok()?;
        let name = self.put(names::folder(part), &names::extension(part), &content_type, bytes, office_core::opc::Relationships(rels))?;
        self.names.insert(part.to_string(), Some(name.clone()));
        Some(name)
    }

    /// Points a relationship of `part` at what it's to in the other package. Where that isn't there, it stays as it is.
    fn related(&mut self, part: &str, r: &mut Relationship) {
        if let Some(to) = self.from.target(part, r).and_then(|to| self.part(&to)) {
            r.target = names::relative(part, &to);
        }
    }

    fn put(
        &mut self,
        folder: &str,
        ext: &str,
        content_type: &str,
        bytes: Vec<u8>,
        rels: office_core::opc::Relationships,
    ) -> Option<String> {
        let said = if rels.0.is_empty() { Vec::new() } else { rels.to_xml().to_bytes() };
        // An edited chart keeps its name when it's saved, so one with the name can say something else.
        for salt in 0u32.. {
            let salt = if salt == 0 { Vec::new() } else { salt.to_le_bytes().to_vec() };
            let name = name_by_bytes(folder, &[&bytes, &said, &salt], ext);
            if self.to.has(&name) {
                if self.to.part(&name).ok()? != bytes || *self.to.rels_shared(&name).ok()? != rels {
                    continue;
                }
            } else {
                self.to.put(&name, bytes, content_type);
                self.to.put_rels(&name, &rels);
            }
            if !self.parts.contains(&name) {
                self.parts.push(name.clone());
            }
            return Some(name);
        }
        None
    }

    /// A part with all that slide `part` points at, by the ids its markup uses, for a slide on `layout`: what
    /// [`Slide::relationship_source`] names.
    fn rels(&mut self, part: &str, layout: Option<&str>) -> Option<String> {
        let mut rels = self.from.rels(part).ok()?;
        rels.0.retain(|r| ![kind::SLIDE, kind::NOTES_SLIDE, kind::COMMENTS].iter().any(|k| r.is(k)));
        for r in rels.0.iter_mut() {
            match layout.filter(|_| r.is(kind::SLIDE_LAYOUT)) {
                Some(layout) => r.target = names::relative(part, layout),
                None => self.related(part, r),
            }
        }
        let blank = office_core::xml::XmlDoc::new(Element::new(ns::P, "sld")).to_bytes();
        self.put(names::folder(part), "xml", types::PPTX_SLIDE, blank, rels)
    }

    /// Brings along the pictures a frame names itself, and names them as they're called there.
    fn media(&mut self, f: &mut Frame) -> Option<()> {
        let mut all = true;
        for_each_picture(f, &mut |image| match self.part(&image.media) {
            Some(new) => image.media = new,
            None => all = false,
        });
        let mut name = |id: &str| match from_media_ref(id) {
            Some(media) => self.part(media).map(|m| media_ref(&m)),
            None => Some(id.to_string()),
        };
        name_fill_pictures(f, &mut name);
        for_each_origin(f, &mut |o| {
            if let Some(el) = o.get().filter(|el| names_media(el)) {
                let mut el = el.clone();
                name_pictures(&mut el, &mut name);
                *o = Origin::new(el);
            }
        });
        all.then_some(())
    }
}

fn names_media(el: &Element) -> bool {
    el.attrs.iter().any(|a| from_media_ref(&a.value).is_some()) || el.elements().any(names_media)
}

/// Goes through every jump to a slide in a frame ([`clicks::name_jumps`]), also in what's kept as markup.
fn each_jump(f: &mut Frame, name: &dyn Fn(&str) -> Option<String>) {
    clicks::name_jumps(f, name);
    for_each_raw(f, &mut |el| name_jumps_in(el, name));
}

/// A zoom shows a slide of its own presentation, which it names by a number. In another one it's the picture that older versions
/// show, with the same link.
fn zooms_to_pictures(f: &mut Frame) {
    match &mut f.content {
        FrameContent::Group { frames } => frames.iter_mut().for_each(zooms_to_pictures),
        FrameContent::Raw { xml, .. } if xml.is(ns::MC, "AlternateContent") && is_zoom(xml) => {
            if let Some(picture) = xml.child(ns::MC, "Fallback").and_then(|f| f.elements().next()).cloned() {
                *xml = picture;
            }
        }
        _ => {}
    }
}

fn is_zoom(el: &Element) -> bool {
    matches!(el.local.as_str(), "sldZm" | "sectionZm" | "summaryZm") || el.elements().any(is_zoom)
}

fn each_table(f: &mut Frame, cb: &mut dyn FnMut(&mut office_core::model::Table)) {
    match &mut f.content {
        FrameContent::Table { table } => cb(table),
        FrameContent::Group { frames } => frames.iter_mut().for_each(|f| each_table(f, cb)),
        _ => {}
    }
}

/// The table styles to add to a package, and the new ids of the ones that get one. A style that isn't there just so is named by
/// what it says: two people can paste different ones with the same id at once. PowerPoint's own need no adding.
fn brought_styles(to: &Package, styles: Vec<Element>) -> (Vec<Element>, HashMap<String, String>) {
    let there = all_markup(to);
    let (mut out, mut renamed) = (Vec::new(), HashMap::new());
    for mut s in styles {
        let id = s.attr("styleId").unwrap_or_default().to_string();
        if is_built_in(&id) {
            continue;
        }
        // Someone sharing the presentation may not have one that's here.
        if there.iter().any(|t| t.same_content(&s)) {
            out.push(s);
            continue;
        }
        let new = super::sections::guid(&s.to_xml_string());
        s.set_attr("", "styleId", &new);
        renamed.insert(id, new);
        out.push(s);
    }
    (out, renamed)
}

/// What a frame says to fill a layout's placeholder.
fn filling(p: &Placeholder) -> Ph {
    Ph { kind: (p.kind != "obj").then(|| p.kind.clone()), index: p.index }
}

/// Which placeholder of the layout `to` each of a slide's frames fills, by the frame's place on the slide. Each fills one of its
/// own: the one with the same number and use first, then one like it. Footers aren't among them.
fn places(from: &SlidesView, slide: &Slide, to: &Template) -> HashMap<usize, Ph> {
    let was = crate::template(&from.doc, slide.layout.as_deref());
    let kinds: Vec<Option<(String, Option<u32>)>> = slide
        .frames
        .iter()
        .map(|f| {
            let ph = f.placeholder.as_ref().filter(|_| kind_of(f).is_none())?;
            let said = ph.kind.as_deref().unwrap_or("obj");
            // Only the layout says what one that's known by its number is for.
            let on = was.and_then(|w| w.placeholders.iter().find(|p| ph.index.is_some() && p.index == ph.index));
            Some((on.map_or(said, |p| &p.kind).to_string(), ph.index))
        })
        .collect();
    let class = |kind: &str| match kind {
        "ctrTitle" => "title".to_string(),
        "body" | "subTitle" | "obj" => "text".to_string(),
        other => other.to_string(),
    };
    let rank = |(kind, index): &(String, Option<u32>), p: &Placeholder| {
        let (same, alike) = (*kind == p.kind, class(kind) == class(&p.kind));
        let numbered = index.unwrap_or(0) == p.index.unwrap_or(0);
        match () {
            _ if same && numbered => Some(0),
            _ if alike && numbered => Some(1),
            _ if same => Some(2),
            _ if alike => Some(3),
            // A place for anything takes a picture or a chart too.
            _ if p.kind == "obj" && class(kind) != "title" => Some(4),
            _ => None,
        }
    };
    let (mut out, mut taken) = (HashMap::new(), HashSet::new());
    for good in 0..=4 {
        for (k, kind) in kinds.iter().enumerate() {
            let Some(kind) = kind.as_ref().filter(|_| !out.contains_key(&k)) else { continue };
            let place = to.placeholders.iter().enumerate().find(|(at, p)| !taken.contains(at) && rank(kind, p) == Some(good));
            if let Some((at, p)) = place {
                taken.insert(at);
                out.insert(k, filling(p));
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "copied_tests.rs"]
mod tests;
