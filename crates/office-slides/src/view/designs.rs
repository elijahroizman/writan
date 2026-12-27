//! Editing layouts and masters. Each is a slide here ([`crate::Ppt::designs`]), so everything that
//! edits a slide's shapes and text edits theirs, at the indexes from [`DESIGNS`] on. After each change
//! it's written back to its own part, and read again for the slides that use it.
//!
//! Text in their placeholders is an example of what slides get, so its formatting goes to the list
//! styles slides inherit ([`to_styles`]): the placeholder's own on a layout, and on a master the title's
//! and body's in `p:txStyles`.
//!
//! Adding, copying, moving and deleting a layout changes the package and the master's list of layouts
//! ([`SStep::Layout`]).

use std::sync::Arc;

use office_core::drawing::Fill;
use office_core::formats::dml::{patch_para_props, patch_run_props, read_para_props, read_run_props, PPR};
use office_core::formats::pptx::{read_template, write_template};
use office_core::model::{
    Document, Frame, FrameContent, Inline, Origin, ParaProps, Paragraph, Placeholder as Ph, RunProps, Slide, TextBody,
};
use office_core::opc::{content_types::types, rels::kind, Package};
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::collab::{fingerprint, send_content, take_content, Back};
use office_engine::merge;
use serde::Serialize;
use serde_json::{json, Value};

use super::footers::Changed;
use super::resize::{Change, Deck};
use super::text::LVL_NAMES;
use super::{SStep, Sel, SlidesView};
use crate::Template;

/// Where layouts' and masters' indexes start, past any slide's.
pub const DESIGNS: usize = 1 << 20;

/// The slide, layout or master at `index`.
pub(crate) fn slide_in(doc: &Document, index: usize) -> Option<&Slide> {
    match index.checked_sub(DESIGNS) {
        Some(i) => crate::ppt(doc)?.designs.get(i),
        None => super::slides_of(doc).get(index),
    }
}

/// A layout or master as the strip lists it.
#[derive(Clone, Debug, Serialize)]
pub struct DesignInfo {
    /// Its part.
    pub id: String,
    pub index: usize,
    pub name: String,
    pub master: bool,
    /// How many slides are on it, or for a master, on its layouts.
    pub slides: usize,
    /// The kinds of placeholder it has.
    pub placeholders: Vec<String>,
    pub revision: u64,
}

/// What a part points at: `(id, kind, target, external)`.
pub type Rels = Vec<(String, String, String, bool)>;

/// What `part` points at, but for the kinds in `except`.
pub(super) fn rels_of(pkg: &Package, part: &str, except: &[&str]) -> Option<Rels> {
    let target = |r: &office_core::opc::rels::Relationship| if r.external { Some(r.target.clone()) } else { pkg.target(part, r) };
    let rels = pkg.rels(part).ok()?;
    let kept = rels.0.iter().filter(|r| !except.iter().any(|kind| r.is(kind)));
    Some(kept.filter_map(|r| Some((r.id.clone(), r.rel_type.clone(), target(r)?, r.external))).collect())
}

pub(super) fn put_rels(pkg: &mut Package, part: &str, of: &Rels) {
    let mut rels = office_core::opc::rels::Relationships::default();
    for (id, kind, target, external) in of {
        let target = if *external { target.clone() } else { office_core::opc::names::relative(part, target) };
        rels.0.push(office_core::opc::rels::Relationship { id: id.clone(), rel_type: kind.clone(), target, external: *external });
    }
    pkg.put_rels(part, &rels);
}

/// A layout's place among its master's, and what it's made of.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutPart {
    pub part: String,
    pub master: String,
    /// Its place in the master's list.
    pub at: usize,
    pub xml: Arc<XmlDoc>,
    /// The parts it points at besides the master.
    pub rels: Rels,
    /// Its id in the master's list and the master's name for it, for putting it back.
    pub ids: Option<(String, String)>,
    /// As it was here as a slide, for taking a change back. Undo reads it from the markup, as others do.
    pub slide: Option<Arc<Slide>>,
}

/// What a layout can be given a placeholder for, with PowerPoint's name for it and what it says.
const KINDS: [(&str, &str, &str); 6] = [
    ("title", "Title", "Click to edit Master title style"),
    ("body", "Text Placeholder", "Click to edit Master text styles"),
    ("obj", "Content Placeholder", "Click to edit Master text styles"),
    ("pic", "Picture Placeholder", "Click icon to add picture"),
    ("tbl", "Table Placeholder", "Click icon to add table"),
    ("chart", "Chart Placeholder", "Click icon to add chart"),
];

/// The master's list of layouts, which is changed on its own and not with what's on the master.
pub(super) const LAYOUT_LIST: &str = "sldLayoutIdLst";
const MASTER: &[&[&str]] = &[&["cSld"], &["clrMap"], &[LAYOUT_LIST], &["transition"], &["timing"], &["hf"], &["txStyles"], &["extLst"]];
const BACKGROUND: &[&[&str]] = &[&["bg"], &["spTree"], &["custDataLst"], &["controls"], &["extLst"]];

fn origin_mut(slide: &mut Slide, f: impl FnOnce(&mut Element)) {
    let mut root = slide.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "sld"));
    f(&mut root);
    slide.origin = Origin::new(root);
}

impl SlidesView {
    /// The slide, layout or master at `index`.
    pub fn slide(&self, index: usize) -> Option<&Slide> {
        slide_in(&self.doc, index)
    }

    /// Every slide, and the layouts and masters if they're read, with their indexes.
    pub(super) fn all_slides(&self) -> impl Iterator<Item = (usize, &Slide)> {
        let designs = crate::ppt(&self.doc).into_iter().flat_map(|p| &p.designs);
        self.slides().iter().enumerate().chain(designs.enumerate().map(|(i, s)| (DESIGNS + i, s)))
    }

    /// The indexes of those `is` holds for.
    pub(super) fn showing(&self, is: impl Fn(&Slide) -> bool) -> Vec<usize> {
        self.all_slides().filter_map(|(i, s)| is(s).then_some(i)).collect()
    }

    /// The one being shown.
    pub(super) fn shown(&self) -> Option<&Slide> {
        self.slide(self.sel.active)
    }

    /// Reads the layouts and masters as slides, if they aren't yet.
    pub fn load_designs(&mut self) {
        let Some(ppt) = crate::ppt(&self.doc) else { return };
        if ppt.designs.len() == ppt.templates.len() {
            return;
        }
        let parts: Vec<(String, Option<String>)> = ppt.templates.iter().map(|t| (t.part.clone(), t.master.clone())).collect();
        let designs: Option<Vec<Slide>> = parts.iter().map(|(part, master)| self.read_design(part, master.as_deref())).collect();
        let Some(designs) = designs else { return };
        self.design_revisions = designs.iter().map(|_| self.next()).collect();
        crate::ppt_mut(&mut self.doc).designs = designs;
        self.layouts_ver += 1;
    }

    fn next(&mut self) -> u64 {
        self.next_revision += 1;
        self.next_revision
    }

    pub(super) fn read_design(&mut self, part: &str, master: Option<&str>) -> Option<Slide> {
        let pkg = self.doc.package.clone()?;
        self.read_design_in(&pkg, part, master)
    }

    fn read_design_in(&mut self, pkg: &Package, part: &str, master: Option<&str>) -> Option<Slide> {
        let mut slide = read_template(pkg, part, &mut self.doc).ok()?;
        slide.layout = Some(master.unwrap_or(part).to_string());
        origin_mut(&mut slide, |root| {
            root.remove_children(ns::P, LAYOUT_LIST);
        });
        Some(slide)
    }

    pub(super) fn design_index(&self, part: &str) -> Option<usize> {
        crate::ppt(&self.doc)?.templates.iter().position(|t| t.part == part)
    }

    /// The layout or master `part`, read if none is yet.
    fn template_slide(&mut self, part: &str) -> Option<&Slide> {
        self.load_designs();
        let at = self.design_index(part)?;
        self.slide(DESIGNS + at)
    }

    pub fn design_infos(&self) -> Vec<DesignInfo> {
        let Some(ppt) = crate::ppt(&self.doc) else { return Vec::new() };
        if ppt.designs.len() != ppt.templates.len() {
            return Vec::new();
        }
        let on = |t: &Template| {
            let of = |s: &&Slide| match &t.layout_type {
                Some(_) => s.layout.as_deref() == Some(&t.part),
                None => crate::template(&self.doc, s.layout.as_deref()).is_some_and(|l| l.master.as_deref() == Some(&t.part)),
            };
            self.slides().iter().filter(of).count()
        };
        let info = |(i, t): (usize, &Template)| DesignInfo {
            id: t.part.clone(),
            index: DESIGNS + i,
            name: match (&t.layout_type, t.theme.as_ref()) {
                (None, Some(theme)) if !theme.name.is_empty() => theme.name.clone(),
                _ => t.name.clone(),
            },
            master: t.layout_type.is_none(),
            slides: on(t),
            placeholders: t.placeholders.iter().map(|p| p.kind.clone()).collect(),
            revision: self.design_revisions.get(i).copied().unwrap_or(0),
        };
        ppt.templates.iter().enumerate().map(info).collect()
    }

    /// Changes the layout or master at `index` through `f`, as one undo step.
    pub(super) fn change_design(&mut self, index: usize, kind: Option<&'static str>, f: impl FnOnce(&mut Slide)) {
        let Some(before) = self.slide(index).cloned() else { return };
        let mut after = before.clone();
        f(&mut after);
        let master = after.part == after.layout;
        to_styles(&before, &mut after, master);
        if merge::same(&before, &after) {
            return;
        }
        let sel = self.sel.clone();
        // What only had its place from a placeholder that's going keeps it.
        let mut steps = self.keep_places(&before, &after, master);
        for step in &steps {
            self.apply(step, false);
        }
        if self.put_design_slide(&after) {
            steps.push(SStep::Template { before: Box::new(before), after: Box::new(after) });
        }
        self.record(steps, sel, kind);
    }

    /// The steps that write out the place of everything on slides and layouts that `after` hasn't got a
    /// placeholder for any more.
    fn keep_places(&self, before: &Slide, after: &Slide, master: bool) -> Vec<SStep> {
        let gone = |b: &&Frame| b.placeholder.is_some() && !after.frames.iter().any(|a| a.id == b.id && a.placeholder.is_some());
        let gone: Vec<Ph> = before.frames.iter().filter(gone).filter_map(|f| f.placeholder.clone()).collect();
        let (Some(part), false) = (before.part.as_deref(), gone.is_empty()) else { return Vec::new() };
        let Some(template) = crate::template(&self.doc, Some(part)) else { return Vec::new() };
        // Whether a frame's place comes from one of those.
        let loses = |s: &Slide, f: &Frame| {
            let Some(ph) = f.placeholder.as_ref().filter(|_| f.shape.xfrm.is_none()) else { return false };
            let kind = ph.kind.as_deref().unwrap_or("obj");
            let (layout, _) = crate::slide_templates(&self.doc, s);
            let from_layout = layout.and_then(|l| l.matching(kind, ph.index));
            let found = match master {
                true if from_layout.is_some_and(|p| p.xfrm.is_some()) => None,
                true => template.matching(from_layout.map_or(kind, |p| p.kind.as_str()), None),
                false => from_layout,
            };
            let is = |g: &Ph| found.is_some_and(|p| g.kind.as_deref().unwrap_or("obj") == p.kind && (master || g.index == p.index));
            gone.iter().any(is)
        };
        let kept = |s: &Slide| {
            let mut out = s.clone();
            for f in out.frames.iter_mut().filter(|f| loses(s, f)) {
                f.shape.xfrm = crate::resolve_xfrm(&self.doc, s, f);
            }
            (out != *s).then(|| (Box::new(s.clone()), Box::new(out)))
        };
        let on = |s: &Slide| match master {
            true => crate::template(&self.doc, s.layout.as_deref()).is_some_and(|l| l.master.as_deref() == Some(part)),
            false => s.layout.as_deref() == Some(part),
        };
        let slides = self.slides().iter().enumerate().filter(|(_, s)| on(s));
        let mut steps: Vec<SStep> =
            slides.filter_map(|(index, s)| kept(s).map(|(before, after)| SStep::Slide { index, before, after })).collect();
        if master {
            let layouts = crate::ppt(&self.doc)
                .into_iter()
                .flat_map(|p| &p.designs)
                .filter(|s| s.part != s.layout && s.layout.as_deref() == Some(part));
            steps.extend(layouts.filter_map(|s| kept(s).map(|(before, after)| SStep::Template { before, after })));
        }
        steps
    }

    /// Makes a layout or master what `slide` says, in the package and for the slides on it.
    pub(super) fn put_design_slide(&mut self, slide: &Slide) -> bool {
        let Some(part) = slide.part.clone() else { return false };
        self.load_designs();
        let Some(at) = self.design_index(&part) else { return false };
        // Never as something else than it is.
        let now = self.doc.package.as_ref().and_then(|p| p.xml_shared(&part).ok()).map(|x| x.root.local.clone());
        if slide.origin.get().map(|o| &o.local) != now.as_ref() {
            return false;
        }
        let Some(pkg) = self.written_design(slide, &part) else { return false };
        self.doc.package = Some(pkg);
        self.design_read_again(at);
        crate::ppt_mut(&mut self.doc).designs[at] = slide.clone();
        self.touch_design(at);
        true
    }

    /// The package with the layout or master `part` as `slide` has it, and the list of layouts it has now.
    fn written_design(&self, slide: &Slide, part: &str) -> Option<Package> {
        let mut whole = slide.clone();
        let list = self.doc.package.as_ref()?.xml_shared(part).ok()?.root.child(ns::P, LAYOUT_LIST).cloned();
        if let Some(list) = list {
            origin_mut(&mut whole, |root| root.place(list, MASTER));
        }
        write_template(&self.doc, &whole, part).ok()
    }

    /// A layout or master as it was in an older change, after someone's change of size: read from its
    /// markup, as the one in the deck is.
    fn resized_design(&mut self, slide: &Slide, change: Change, exact: Option<(&Deck, &Deck)>) -> Option<Slide> {
        let part = slide.part.clone()?;
        let mut pkg = self.written_design(slide, &part)?;
        let old = pkg.xml_shared(&part).ok()?;
        let new = change.older_template(&part, &old, exact);
        let kind = pkg.content_type(&part)?.to_string();
        pkg.put_xml(&part, &new, &kind);
        let mut out = self.read_design_in(&pkg, &part, slide.layout.as_deref())?;
        keep_same(slide, &old, &mut out, &new);
        Some(out)
    }

    /// A layout as it was added, as a slide.
    fn added_design(&mut self, l: &LayoutPart) -> Option<Slide> {
        if let Some(slide) = &l.slide {
            return Some((**slide).clone());
        }
        let mut pkg = self.doc.package.clone()?;
        put_part(&mut pkg, l)?;
        self.read_design_in(&pkg, &l.part, Some(&l.master))
    }

    /// Resizes this copy's older changes to layouts past someone else's change of size. Those deleted since
    /// are put back meanwhile, for the changes made to them before.
    pub(super) fn resize_design_history(&mut self, change: Change, exact: Option<(&Deck, &Deck)>) {
        let package = self.doc.package.clone();
        let mut history = std::mem::take(&mut self.history);
        history.each_step(&mut |s| {
            let (SStep::Layout { before: Some(l), after: None } | SStep::Layout { before: None, after: Some(l) }) = s else { return };
            if let Some(pkg) = self.doc.package.as_mut().filter(|pkg| !pkg.has(&l.part)) {
                put_part(pkg, l);
            }
        });
        history.each_step(&mut |s| {
            let (SStep::Master { before: Some(m), .. } | SStep::Master { after: Some(m), .. }) = s else { return };
            if let Some(pkg) = self.doc.package.as_mut().filter(|pkg| !pkg.has(&m.part)) {
                pkg.put_xml(&m.part, &m.xml, types::PPTX_MASTER);
                put_rels(pkg, &m.part, &m.rels);
            }
        });
        history.each_step(&mut |s| self.resize_design_step(s, change, exact));
        self.history = history;
        self.doc.package = package;
    }

    /// Resizes what a change to layouts was before and after, past someone else's change of size.
    fn resize_design_step(&mut self, step: &mut SStep, change: Change, exact: Option<(&Deck, &Deck)>) {
        match step {
            SStep::Template { before, after } => {
                for s in [before, after] {
                    if let Some(new) = self.resized_design(s, change, exact) {
                        **s = new;
                    }
                }
            }
            SStep::Layout { before, after } => {
                for l in [before, after].into_iter().flatten() {
                    l.xml = Arc::new(change.older_template(&l.part, &l.xml, exact));
                    l.slide = None;
                }
            }
            SStep::Master { before, after } => {
                for m in [before, after].into_iter().flatten() {
                    m.xml = Arc::new(change.older_template(&m.part, &m.xml, exact));
                    m.slide = None;
                }
            }
            _ => {}
        }
    }

    /// Reads what slides inherit from the layout or master at `at` again.
    fn design_read_again(&mut self, at: usize) {
        let Some(pkg) = self.doc.package.clone() else { return };
        let ppt = crate::ppt_mut(&mut self.doc);
        let part = ppt.templates[at].part.clone();
        if let Ok(t) = Template::read(&pkg, &part) {
            ppt.templates[at] = t;
        }
        self.art.read_part(&self.doc, &part);
        self.cache.clear();
    }

    /// The layout or master at `at` is drawn otherwise, as while its text is edited.
    pub(super) fn redraw_design(&mut self, at: usize) {
        let next = self.next();
        if let Some(r) = self.design_revisions.get_mut(at) {
            *r = next;
        }
        self.layouts_ver += 1;
        self.elements_ver += 1;
    }

    /// The layout or master at `at` changed, and what's on it.
    fn touch_design(&mut self, at: usize) {
        let master = crate::ppt(&self.doc).is_some_and(|p| p.templates[at].layout_type.is_none());
        for i in 0..self.design_revisions.len() {
            if master || i == at {
                self.design_revisions[i] = self.next();
            }
        }
        self.touch_all();
        self.layouts_ver += 1;
    }

    /// Layouts and masters whose markup changed some other way are read as slides again. What's the same
    /// in it stays what it was here, for undo to know it by.
    pub(super) fn designs_changed(&mut self, parts: &[Changed]) {
        if crate::ppt(&self.doc).is_none_or(|p| p.designs.is_empty()) {
            return;
        }
        for (part, was, now) in parts {
            let Some(at) = self.design_index(part) else { continue };
            let master = crate::ppt(&self.doc).and_then(|p| p.templates[at].master.clone());
            if let Some(mut slide) = self.read_design(part, master.as_deref()) {
                let designs = &mut crate::ppt_mut(&mut self.doc).designs;
                keep_same(&designs[at], was, &mut slide, now);
                designs[at] = slide;
                self.touch_design(at);
            }
        }
    }

    // ---- commands ----

    /// Shows the layout of the slide shown, for editing.
    pub fn edit_designs(&mut self) -> bool {
        self.end_edit();
        self.load_designs();
        let layout = self.shown().and_then(|s| s.layout.clone());
        let Some(at) = layout.and_then(|l| self.design_index(&l)).filter(|_| self.sel.active < DESIGNS) else { return false };
        self.set_active(DESIGNS + at);
        true
    }

    pub fn rename_design(&mut self, index: usize, name: &str) {
        if self.slide(index).is_some_and(|s| s.part == s.layout) {
            self.rename_master(index, name);
            return;
        }
        self.change_design(index, None, |s| s.name = Some(name.to_string()).filter(|n| !n.is_empty()));
    }

    /// Fills the background of a slide, a layout or a master, or for `None`, lets it have the one it's on.
    pub fn set_background(&mut self, indexes: &[usize], hex: Option<&str>) {
        let color = match hex {
            Some(h) => match office_core::drawing::Rgb::parse(h.trim_start_matches('#')) {
                Some(rgb) => Some(office_core::drawing::Color::rgb(rgb)),
                None => return,
            },
            None => None,
        };
        let change = |s: &mut Slide| {
            let fill = color.clone().map(|color| {
                let fill = Fill::Solid { color }.to_xml();
                Element::new(ns::P, "bg")
                    .with_child(Element::new(ns::P, "bgPr").with_child(fill).with_child(Element::new(ns::A, "effectLst")))
            });
            origin_mut(s, |root| {
                let c = root.child_or_insert(ns::P, "cSld");
                c.remove_children(ns::P, "bg");
                if let Some(fill) = fill {
                    c.place(fill, BACKGROUND);
                }
            });
        };
        self.begin_group();
        for &i in indexes {
            // A master has to have one.
            if hex.is_none() && self.slide(i).is_some_and(|s| i >= DESIGNS && s.part == s.layout) {
                continue;
            }
            self.change_slide(i, None, change);
        }
        self.end_group();
    }

    /// Whether the slide at `index` has a background of its own, and the color it shows.
    pub fn background(&self, index: usize) -> (bool, Option<String>) {
        let Some(slide) = self.slide(index) else { return (false, None) };
        let own = slide.origin.get().and_then(|o| o.path(ns::P, &["cSld", "bg"])).is_some();
        let (layout, master) = self.art.chain(slide.layout.as_deref());
        let (bg, _) = super::draw::background_of(slide, layout, master);
        (own, super::draw::background(&super::text::Paint::new(&self.doc, slide), bg))
    }

    /// Gives the layout shown a placeholder, and returns its id. A title goes where the master has it.
    pub fn insert_placeholder(&mut self, what: &str) -> Option<u32> {
        let index = self.sel.active;
        let slide = self.slide(index).filter(|s| index >= DESIGNS && s.part != s.layout)?;
        let &(kind, name, says) = KINDS.iter().find(|k| k.0 == what)?;
        let has = |kind: &str| slide.frames.iter().any(|f| f.placeholder.as_ref().is_some_and(|p| p.kind.as_deref() == Some(kind)));
        if kind == "title" && (has("title") || has("ctrTitle")) {
            return None;
        }
        let id = super::new_frame_id(&slide.frames, self.frame_seed());
        // Past the ones for the date, footer and slide number. While shared, its own: someone else can be
        // adding one too.
        let first = if self.replica.is_some() { id } else { 13 };
        let taken: Vec<u32> = slide.frames.iter().filter_map(|f| f.placeholder.as_ref()?.index).collect();
        let index_in = (kind != "title").then(|| (first..).find(|i| !taken.contains(i)).unwrap());
        let (w, h) = self.size();
        let mut ph = Element::new(ns::P, "ph");
        if kind != "obj" {
            ph.set_attr("", "type", kind);
        }
        if let Some(i) = index_in {
            ph.set_attr("", "sz", "quarter");
            ph.set_attr("", "idx", i.to_string());
        }
        let levels = ["Second level", "Third level", "Fourth level", "Fifth level"];
        let more = levels.iter().enumerate().filter(|_| matches!(kind, "body" | "obj"));
        let mut paragraphs = vec![Paragraph::text(says)];
        paragraphs.extend(more.map(|(i, text)| {
            let mut p = Paragraph::text(*text);
            p.props.level = Some(i as u8 + 1);
            p
        }));
        let place = super::commands::xfrm_of(&super::Boxed { x: w * 0.25, y: h * 0.3, w: w * 0.5, h: h * 0.4, ..Default::default() });
        // What a picture goes in has no bullet.
        let plain = Element::new(ns::A, "lvl1pPr").with_attr("", "marL", "0").with_attr("", "indent", "0");
        let list = Element::new(ns::A, "lstStyle").with_child(plain.with_child(Element::new(ns::A, "buNone")));
        let bulleted = matches!(kind, "title" | "body" | "obj");
        let body = Element::new(ns::P, "txBody").with_child(Element::new(ns::A, "bodyPr")).with_child(list);
        let origin = if bulleted { Origin::default() } else { Origin::new(body) };
        let title = kind == "title";
        let master = crate::template(&self.doc, self.shown().and_then(|s| s.layout.as_deref()));
        let placed = title && master.and_then(|m| m.matching("title", None)).is_some_and(|p| p.xfrm.is_some());
        let name = if title { "Title 1".to_string() } else { format!("{name} {}", id.saturating_sub(1)) };
        let frame = Frame {
            id,
            origin: Origin::new(crate::placeholder_sp(id, &name, ph)),
            name,
            description: None,
            decorative: false,
            hidden: false,
            shape: office_core::drawing::ShapeProps { xfrm: (!placed).then_some(place), ..Default::default() },
            placeholder: Some(Ph { kind: (kind != "obj").then(|| kind.to_string()), index: index_in }),
            link: None,
            content: FrameContent::Shape { text: Some(TextBody { paragraphs, origin }), connector: false },
        };
        self.end_edit();
        self.sel.frames.clear();
        self.change_design(index, None, |s| s.frames.push(frame));
        self.sel.frames = vec![id];
        Some(id)
    }

    /// A new layout after the one at `index`, or first on a master: a copy of it, or one with only a title
    /// and footers. Shows it.
    pub fn add_layout(&mut self, index: usize, copy: bool) -> bool {
        self.load_designs();
        let Some(from) = self.layout_part(index) else {
            // On a master, after none of its layouts.
            return !copy && self.add_layout_on(index);
        };
        let mut xml = (*from.xml).clone();
        let name = self.free_name(&from.master, &if copy { from_name(&xml) } else { "Custom Layout".into() });
        let rels = if copy { from.rels.clone() } else { Vec::new() };
        if !copy {
            xml = self.blank_layout(&from.master);
        }
        self.put_new_layout(LayoutPart {
            part: self.layout_name(),
            at: from.at + 1,
            xml: Arc::new(named(xml, &name)),
            rels,
            ids: None,
            slide: None,
            ..from
        })
    }

    fn add_layout_on(&mut self, index: usize) -> bool {
        let Some(master) = self.slide(index).and_then(|s| s.part.clone()) else { return false };
        let name = self.free_name(&master, "Custom Layout");
        let xml = Arc::new(named(self.blank_layout(&master), &name));
        self.put_new_layout(LayoutPart { part: self.layout_name(), master, at: 0, xml, rels: Vec::new(), ids: None, slide: None })
    }

    fn put_new_layout(&mut self, layout: LayoutPart) -> bool {
        self.end_edit();
        let sel = self.sel.clone();
        let step = SStep::Layout { before: None, after: Some(Box::new(layout)) };
        self.apply(&step, false);
        if let SStep::Layout { after: Some(l), .. } = &step {
            if let Some(at) = self.design_index(&l.part) {
                self.sel = Sel { active: DESIGNS + at, ..Default::default() };
            }
        }
        self.record(vec![step], sel, None);
        true
    }

    /// Deletes the layout at `index`, unless a slide is on it or it's its master's only one.
    pub fn delete_layout(&mut self, index: usize) -> bool {
        self.load_designs();
        let Some(layout) = self.layout_part(index) else { return false };
        let of_master = |t: &&Template| t.master.as_deref() == Some(&layout.master);
        if !self.can_delete(&layout) || crate::layouts(&self.doc).into_iter().filter(of_master).count() < 2 {
            return false;
        }
        self.end_edit();
        let sel = self.sel.clone();
        let step = SStep::Layout { before: Some(Box::new(layout)), after: None };
        self.apply(&step, false);
        self.record(vec![step], sel, None);
        true
    }

    /// No slide is on it, and there's another. (Its master can lose all of them, when it goes too.)
    fn can_delete(&self, layout: &LayoutPart) -> bool {
        !self.slides().iter().any(|s| s.layout.as_deref() == Some(&layout.part)) && crate::layouts(&self.doc).len() > 1
    }

    /// Moves the layout at `index` to be its master's `to`th.
    pub fn move_layout(&mut self, index: usize, to: usize) {
        self.load_designs();
        let Some(before) = self.layout_part(index).filter(|l| l.at != to) else { return };
        let after = LayoutPart { at: to, ..before.clone() };
        let sel = self.sel.clone();
        let step = SStep::Layout { before: Some(Box::new(before)), after: Some(Box::new(after)) };
        self.apply(&step, false);
        self.record(vec![step], sel, None);
    }

    pub(super) fn layout_name(&self) -> String {
        let has = |p: &str| self.doc.package.as_ref().is_some_and(|pkg| pkg.has(p));
        let seed = self.new_part_seed();
        let name = |n: u32| match &seed {
            Some(s) => format!("ppt/slideLayouts/slideLayout-{s}-{n}.xml"),
            None => format!("ppt/slideLayouts/slideLayout{n}.xml"),
        };
        (1..).map(name).find(|p| !has(p)).unwrap()
    }

    /// A name no layout of `master` has, from `name`: `2_Title Slide`, as PowerPoint names copies.
    fn free_name(&self, master: &str, name: &str) -> String {
        let name = name.split_once('_').filter(|(n, _)| n.parse::<u32>().is_ok()).map_or(name, |(_, rest)| rest);
        let taken = |n: &str| crate::layouts(&self.doc).iter().any(|t| t.master.as_deref() == Some(master) && t.name == n);
        std::iter::once(name.to_string()).chain((1..).map(|n| format!("{n}_{name}"))).find(|n| !taken(n)).unwrap()
    }

    /// A layout with a title and the footers its master has, in their places.
    fn blank_layout(&self, master: &str) -> XmlDoc {
        let mut tree = crate::tree();
        let placeholders = crate::template(&self.doc, Some(master)).map(|t| t.placeholders.clone()).unwrap_or_default();
        let kept = placeholders.iter().filter(|p| matches!(p.kind.as_str(), "title" | "dt" | "ftr" | "sldNum"));
        for (i, p) in kept.enumerate() {
            let mut ph = Element::new(ns::P, "ph").with_attr("", "type", &p.kind);
            if let Some((size, index)) = super::footers::place_of(&p.kind) {
                ph.set_attr("", "sz", size);
                ph.set_attr("", "idx", index.to_string());
            }
            let mut sp = crate::placeholder_sp(i as u32 + 2, &p.name, ph);
            let mut para = Element::new(ns::A, "p");
            match super::footers::example(&p.kind) {
                Some(field) => para.push(field),
                None if p.kind == "title" => para.push(Element::new(ns::A, "r").with_child(Element::new(ns::A, "t").with_text(KINDS[0].2))),
                None => &mut para,
            };
            sp.push(
                Element::new(ns::P, "txBody")
                    .with_child(Element::new(ns::A, "bodyPr"))
                    .with_child(Element::new(ns::A, "lstStyle"))
                    .with_child(para),
            );
            tree.push(sp);
        }
        let mut root = Element::new(ns::P, "sldLayout");
        for (prefix, uri) in [("a", ns::A), ("r", ns::R), ("p", ns::P)] {
            root.declare(Some(prefix), uri);
        }
        XmlDoc::new(
            root.with_attr("", "preserve", "1")
                .with_attr("", "userDrawn", "1")
                .with_child(Element::new(ns::P, "cSld").with_child(tree))
                .with_child(Element::new(ns::P, "clrMapOvr").with_child(Element::new(ns::A, "masterClrMapping"))),
        )
    }

    /// The layout at `index`, as it is in the package.
    pub(super) fn layout_part(&self, index: usize) -> Option<LayoutPart> {
        let ppt = crate::ppt(&self.doc)?;
        let t = ppt.templates.get(index.checked_sub(DESIGNS)?).filter(|t| t.layout_type.is_some())?;
        let master = t.master.clone()?;
        let pkg = self.doc.package.as_ref()?;
        let at = ppt.templates.iter().filter(|x| x.master.as_ref() == Some(&master)).position(|x| x.part == t.part)?;
        let rels = rels_of(pkg, &t.part, &[kind::SLIDE_MASTER])?;
        let rid = pkg.related(&master, kind::SLIDE_LAYOUT).ok()?.into_iter().find(|(_, p)| *p == t.part)?.0.id;
        let list = pkg.xml_shared(&master).ok()?;
        let entry = list
            .root
            .child(ns::P, LAYOUT_LIST)
            .into_iter()
            .flat_map(|l| l.elements())
            .find(|e| e.attr_ns(ns::R, "id") == Some(rid.as_str()));
        let ids = entry.and_then(|e| e.attr("id")).map(|id| (id.to_string(), rid.clone()));
        let slide = self.slide(index).cloned().map(Arc::new);
        Some(LayoutPart { part: t.part.clone(), master, at, xml: pkg.xml_shared(&t.part).ok()?, rels, ids, slide })
    }

    /// Adds, moves or takes away a layout.
    pub(super) fn put_layout(&mut self, from: Option<&LayoutPart>, to: Option<&LayoutPart>) -> bool {
        self.load_designs();
        let Some(mut pkg) = self.doc.package.clone() else { return false };
        let active = self.sel.active.checked_sub(DESIGNS).and_then(|i| crate::ppt(&self.doc)?.templates.get(i)).map(|t| t.part.clone());
        let done = match (from, to) {
            (None, Some(l)) => add_to(&mut pkg, l),
            (Some(l), None) => take_from(&mut pkg, l),
            (Some(_), Some(l)) => list_at(&mut pkg, l, None),
            (None, None) => None,
        };
        let Some(layout) = to.or(from).filter(|_| done.is_some()) else { return false };
        let ppt = crate::ppt_mut(&mut self.doc);
        let old = ppt.templates.iter().position(|t| t.part == layout.part);
        let mut kept = old.map(|i| (ppt.templates.remove(i), ppt.designs.remove(i), self.design_revisions.remove(i)));
        self.doc.package = Some(pkg);
        if let Some(l) = to {
            if kept.is_none() {
                let read = self.doc.package.as_ref().and_then(|pkg| Template::read(pkg, &l.part).ok());
                let revision = self.next();
                let slide = l.slide.as_deref().cloned().or_else(|| self.read_design(&l.part, Some(&l.master)));
                kept = read.zip(slide).map(|(t, s)| (t, s, revision));
            }
            let ppt = crate::ppt_mut(&mut self.doc);
            let master = ppt.templates.iter().position(|t| t.part == l.master).unwrap_or(0);
            let end =
                ppt.templates[master + 1..].iter().position(|t| t.layout_type.is_none()).map_or(ppt.templates.len(), |n| master + 1 + n);
            let at = (master + 1 + l.at).min(end);
            let Some((t, s, revision)) = kept else { return false };
            ppt.templates.insert(at, t);
            ppt.designs.insert(at, s);
            self.design_revisions.insert(at, revision);
        }
        crate::ppt_mut(&mut self.doc).rebuild_indices();
        match to {
            Some(l) => self.art.read_part(&self.doc, &l.part),
            None => _ = self.art.parts.remove(&layout.part),
        }
        if let Some(active) = active {
            self.show_design(&active, old);
        }
        self.layouts_ver += 1;
        self.elements_ver += 1;
        true
    }

    /// The same one stays shown, or the one that takes the place it had, `old`.
    pub(super) fn show_design(&mut self, active: &str, old: Option<usize>) {
        let n = crate::ppt(&self.doc).map_or(0, |p| p.templates.len());
        let at = self.design_index(active).unwrap_or_else(|| old.unwrap_or(0).min(n.saturating_sub(1)));
        if self.design_index(active).is_none() {
            self.sel = Sel::default();
        }
        self.sel.active = DESIGNS + at;
    }

    pub(super) fn insert_design(&mut self, at: usize, template: Template, slide: Slide) {
        let revision = self.next();
        let ppt = crate::ppt_mut(&mut self.doc);
        ppt.templates.insert(at, template);
        ppt.designs.insert(at, slide);
        ppt.rebuild_indices();
        self.design_revisions.insert(at, revision);
        self.layouts_ver += 1;
    }

    pub(super) fn remove_design(&mut self, at: usize) {
        let ppt = crate::ppt_mut(&mut self.doc);
        let gone = ppt.templates.remove(at);
        ppt.designs.remove(at);
        ppt.rebuild_indices();
        self.design_revisions.remove(at);
        self.art.parts.remove(&gone.part);
        self.layouts_ver += 1;
    }

    /// Every layout and master is drawn otherwise, as after a change of theme.
    pub(super) fn touch_designs(&mut self) {
        for i in 0..self.design_revisions.len() {
            self.design_revisions[i] = self.next();
        }
        self.layouts_ver += 1;
    }

    // ---- sharing ----

    /// Someone can delete a layout as another person puts a slide on it: that slide stays on `was`, or
    /// goes on the first one.
    pub(super) fn on_layout(&self, slide: &mut Slide, was: Option<&str>) {
        let there = |part: &str| crate::template(&self.doc, Some(part)).is_some();
        if slide.layout.as_deref().is_some_and(|l| !there(l)) {
            let first = || crate::layouts(&self.doc).first().map(|t| t.part.clone());
            slide.layout = was.filter(|l| there(l)).map(str::to_string).or_else(first);
        }
    }

    pub(super) fn send_template(&self, before: &Slide, after: &Slide) -> Value {
        // For recovery, whole: what a saved copy reads can differ from what's here.
        if self.taking_recovery {
            return json!({ "k": "template", "part": after.part, "whole": send_content(&(), after) });
        }
        json!({ "k": "template", "part": after.part, "before": fingerprint(before), "after": send_content(before, after) })
    }

    pub(super) fn take_template(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        let part = step["part"].as_str()?;
        let live = self.template_slide(part)?.clone();
        if let Some(after) = step.get("whole") {
            let after = take_content(&(), after)?;
            return self.put_design_slide(&after).then(|| SStep::Template { before: Box::new(live), after: Box::new(after) });
        }
        let was = step["before"].as_str()?;
        let is = |s: &Slide| s.part.as_deref() == Some(part) && fingerprint(s) == was;
        // What it was is what this copy's own last change came to, or else what the first of someone
        // else's since started from.
        let since_all = since;
        let since = since.unwrap_or_default();
        let own = since.iter().rev().find_map(|(own, s)| match s {
            SStep::Template { after, .. } if *own => Some(&**after).filter(|s| is(s)).cloned(),
            SStep::Layout { after: Some(l), .. } if *own && l.part == part => self.added_design(l).filter(|s| is(s)),
            _ => None,
        });
        let base = own.or_else(|| {
            since.iter().find_map(|(own, s)| match s {
                SStep::Template { before, .. } if !own => Some(&**before).filter(|s| is(s)).cloned(),
                SStep::Resize { before, .. } if !own => before.design(part).filter(|s| is(s)).cloned(),
                _ => None,
            })
        });
        // The deck was another size when this was made, so it's resized as the deck has been.
        let resized = super::resize::resized(since_all);
        let mut resize = |slide: Slide| resized.iter().try_fold(slide, |s, change| self.resized_design(&s, *change, None));
        let after = match base.filter(|base| !merge::same(base, &live)) {
            Some(base) => {
                let theirs = resize(take_content(&base, &step["after"])?)?;
                super::collab::merge_slide(&resize(base)?, &live, &theirs, false)?
            }
            None if is(&live) => resize(take_content(&live, &step["after"])?)?,
            None => return None,
        };
        self.put_design_slide(&after).then(|| SStep::Template { before: Box::new(live), after: Box::new(after) })
    }

    pub(super) fn template_back(&mut self, before: &Slide, after: &Slide, whole: bool) -> Back<SStep> {
        let Some(live) = after.part.clone().and_then(|p| self.template_slide(&p).cloned()) else { return Back::Stays };
        let to = match merge::same(&live, before) {
            true => Some(after.clone()),
            false if whole => None,
            false => super::collab::merge_slide(before, &live, after, false),
        };
        match to {
            Some(to) if merge::same(&to, &live) => Back::Gone,
            Some(to) if self.put_design_slide(&to) => Back::Done(SStep::Template { before: Box::new(live), after: Box::new(to) }),
            _ => Back::Stays,
        }
    }

    pub(super) fn send_layout(before: &Option<Box<LayoutPart>>, after: &Option<Box<LayoutPart>>) -> Value {
        let send = |l: &LayoutPart| json!([l.part, l.master, l.at, l.xml.root.to_xml_string(), l.rels, l.ids]);
        json!({ "k": "layout", "before": before.as_deref().map(|l| json!([l.part])), "after": after.as_deref().map(send) })
    }

    pub(super) fn take_layout(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        self.load_designs();
        // One that someone changed meanwhile isn't deleted, or their work would go with it.
        let changed = |(own, s): &(bool, &SStep)| matches!(s, SStep::Template { after, .. } if !own && after.part.as_deref() == step["before"][0].as_str());
        if step["after"].is_null() && since.into_iter().flatten().any(changed) {
            return None;
        }
        let there = |v: &SlidesView, part: &str| v.design_index(part).and_then(|at| v.layout_part(DESIGNS + at));
        let before = match step["before"][0].as_str() {
            Some(part) => Some(there(self, part)?),
            None => None,
        };
        let a = &step["after"];
        let after = match (a[0].as_str(), &before) {
            (None, _) => None,
            (Some(_), Some(now)) => Some(LayoutPart { at: a[2].as_u64()? as usize, ..now.clone() }),
            (Some(part), None) => Some(LayoutPart {
                part: part.to_string(),
                master: a[1].as_str().filter(|m| self.design_index(m).is_some())?.to_string(),
                at: a[2].as_u64()? as usize,
                xml: {
                    let xml = XmlDoc::new(office_core::xml::parse_element(a[3].as_str()?).ok()?);
                    Arc::new(super::resize::resized(since).iter().fold(xml, |xml, change| change.older_template(part, &xml, None)))
                },
                rels: serde_json::from_value(a[4].clone()).ok()?,
                ids: serde_json::from_value(a[5].clone()).ok()?,
                slide: None,
            }),
        };
        self.layout_step(before, after)
    }

    fn layout_step(&mut self, before: Option<LayoutPart>, after: Option<LayoutPart>) -> Option<SStep> {
        match (&before, &after) {
            (Some(l), None) if !self.can_delete(l) => return None,
            (None, Some(l)) if self.design_index(&l.part).is_some() => return None,
            _ => {}
        }
        self.put_layout(before.as_ref(), after.as_ref()).then(|| SStep::Layout { before: before.map(Box::new), after: after.map(Box::new) })
    }

    /// Undoes or redoes a change to the list of layouts. One someone changed or uses since stays.
    pub(super) fn layout_back(&mut self, before: &Option<Box<LayoutPart>>, after: &Option<Box<LayoutPart>>, whole: bool) -> Back<SStep> {
        self.load_designs();
        let now = before.as_ref().and_then(|l| self.design_index(&l.part)).and_then(|at| self.layout_part(DESIGNS + at));
        let same = match (before, &now) {
            (Some(was), Some(now)) => (was.at == now.at || !whole && after.is_none()) && was.xml.root.same_content(&now.xml.root),
            (None, None) => true,
            _ => false,
        };
        if !same {
            return Back::Stays;
        }
        self.layout_step(now, after.as_deref().cloned().map(|l| LayoutPart { slide: None, ..l })).map_or(Back::Stays, Back::Done)
    }
}

/// Puts back what `was`, whose markup was `old`, in what's read from `new`, where the markup is the same.
fn keep_same(was: &Slide, old: &XmlDoc, slide: &mut Slide, new: &XmlDoc) {
    let shapes = |xml: &XmlDoc| -> Vec<Element> {
        let tree = xml.root.path(ns::P, &["cSld", "spTree"]).into_iter().flat_map(|t| t.elements());
        tree.filter(|e| !(e.is(ns::P, "nvGrpSpPr") || e.is(ns::P, "grpSpPr") || e.is(ns::P, "extLst"))).cloned().collect()
    };
    let (old_shapes, new_shapes) = (shapes(old), shapes(new));
    if old_shapes.len() != was.frames.len() || new_shapes.len() != slide.frames.len() {
        return;
    }
    for (f, el) in slide.frames.iter_mut().zip(&new_shapes) {
        if let Some(i) = old_shapes.iter().position(|o| o.same_content(el)) {
            *f = was.frames[i].clone();
        }
    }
    let rest = |xml: &XmlDoc| {
        let mut root = xml.root.clone();
        root.remove_children(ns::P, LAYOUT_LIST);
        if let Some(tree) = root.child_mut(ns::P, "cSld").and_then(|c| c.child_mut(ns::P, "spTree")) {
            tree.children.clear();
        }
        root
    };
    if rest(old).same_content(&rest(new)) {
        slide.origin = was.origin.clone();
    }
}

fn from_name(xml: &XmlDoc) -> String {
    xml.root.child(ns::P, "cSld").and_then(|c| c.attr("name")).unwrap_or("Custom Layout").to_string()
}

fn named(mut xml: XmlDoc, name: &str) -> XmlDoc {
    xml.root.child_or_insert(ns::P, "cSld").set_attr("", "name", name);
    xml
}

/// Puts a layout in the master's list, or moves it there. `rid` is the master's name for it, if it's new.
/// One that was there before gets the id it had, unless another has it by now.
fn list_at(pkg: &mut Package, l: &LayoutPart, rid: Option<String>) -> Option<()> {
    let mut xml = pkg.xml(&l.master).ok()?;
    let new = rid.is_some();
    let rid = rid.or_else(|| Some(pkg.related(&l.master, kind::SLIDE_LAYOUT).ok()?.into_iter().find(|(_, p)| *p == l.part)?.0.id))?;
    let taken = super::masters::taken_ids(pkg)?;
    let had = l.ids.as_ref().and_then(|(id, _)| id.parse().ok()).filter(|id| !taken.contains(id));
    let id = had.or_else(|| taken.iter().max()?.checked_add(1))?;
    let mut list = xml.root.child(ns::P, LAYOUT_LIST).cloned().unwrap_or_else(|| Element::new(ns::P, LAYOUT_LIST));
    let own = |n: &Node| matches!(n, Node::Element(e) if e.attr_ns(ns::R, "id") == Some(rid.as_str()));
    let entry = match list.children.iter().position(own) {
        Some(i) => list.children.remove(i),
        None if new => Node::Element(Element::new(ns::P, "sldLayoutId").with_attr("", "id", id.to_string()).with_attr(ns::R, "id", rid)),
        None => return None,
    };
    list.children.retain(|n| matches!(n, Node::Element(_)));
    list.children.insert(l.at.min(list.children.len()), entry);
    xml.root.remove_children(ns::P, LAYOUT_LIST);
    xml.root.place(list, MASTER);
    pkg.put_xml(&l.master, &xml, types::PPTX_MASTER);
    Some(())
}

/// Puts a layout's own part in, which the master's list doesn't have yet.
fn put_part(pkg: &mut Package, l: &LayoutPart) -> Option<()> {
    pkg.put_xml(&l.part, &l.xml, types::PPTX_LAYOUT);
    put_rels(pkg, &l.part, &l.rels);
    pkg.relate(&l.part, kind::SLIDE_MASTER, &l.master).ok()?;
    Some(())
}

fn add_to(pkg: &mut Package, l: &LayoutPart) -> Option<()> {
    put_part(pkg, l)?;
    let mut rid = pkg.relate(&l.master, kind::SLIDE_LAYOUT, &l.part).ok()?;
    let mut rels = pkg.rels(&l.master).ok()?;
    if let Some((_, had)) = l.ids.as_ref().filter(|(_, had)| rels.get(had).is_none()) {
        rels.0.iter_mut().filter(|r| r.id == rid).for_each(|r| r.id.clone_from(had));
        pkg.put_rels(&l.master, &rels);
        rid.clone_from(had);
    }
    list_at(pkg, l, Some(rid))
}

fn take_from(pkg: &mut Package, l: &LayoutPart) -> Option<()> {
    let mut rels = pkg.rels(&l.master).ok()?;
    let rid = pkg.related(&l.master, kind::SLIDE_LAYOUT).ok()?.into_iter().find(|(_, p)| *p == l.part)?.0.id;
    rels.0.retain(|r| r.id != rid);
    let mut xml = pkg.xml(&l.master).ok()?;
    if let Some(list) = xml.root.child_mut(ns::P, LAYOUT_LIST) {
        list.children.retain(|n| !matches!(n, Node::Element(e) if e.attr_ns(ns::R, "id") == Some(rid.as_str())));
    }
    pkg.put_xml(&l.master, &xml, types::PPTX_MASTER);
    pkg.put_rels(&l.master, &rels);
    pkg.remove(&l.part);
    Some(())
}

/// Moves formatting that all of a paragraph's text has, in the placeholders that changed, to the list
/// styles slides inherit.
fn to_styles(before: &Slide, after: &mut Slide, master: bool) {
    let mut frames = std::mem::take(&mut after.frames);
    for f in &mut frames {
        let Some(ph) = &f.placeholder else { continue };
        if before.frames.iter().any(|b| b.id == f.id && !super::commands::content_changed(b, f)) {
            continue;
        }
        let shared = match crate::templates::family(ph.kind.as_deref().unwrap_or("obj")) {
            "title" => Some("titleStyle"),
            "body" => Some("bodyStyle"),
            _ => None,
        };
        let FrameContent::Shape { text: Some(body), .. } = &mut f.content else { continue };
        let mut found = Vec::new();
        for p in &mut body.paragraphs {
            let level = p.props.level.unwrap_or(0).min(8) as usize;
            if let Some(style) = take_style(p) {
                found.push((LVL_NAMES[level], style));
            }
        }
        if found.is_empty() {
            continue;
        }
        let apply = |list: &mut Element| {
            for (name, style) in &found {
                put_style(list, name, style);
            }
        };
        match shared.filter(|_| master) {
            Some(style) => {
                // Its own list style wins over the master's text styles.
                let own = body.origin.get().and_then(|o| o.child(ns::A, "lstStyle"));
                if let Some(mut list) = own.filter(|l| found.iter().any(|(name, _)| l.child(ns::A, name).is_some())).cloned() {
                    for (name, style) in &found {
                        if list.child(ns::A, name).is_some() {
                            put_style(&mut list, name, style);
                        }
                    }
                    let mut origin = body.origin.get().cloned().unwrap();
                    origin.place(list, &[&["bodyPr"], &["lstStyle"]]);
                    body.origin = Origin::new(origin);
                }
                origin_mut(after, |root| {
                    let mut styles = root.child(ns::P, "txStyles").cloned().unwrap_or_else(|| Element::new(ns::P, "txStyles"));
                    let mut list = styles.child(ns::P, style).cloned().unwrap_or_else(|| Element::new(ns::P, style));
                    apply(&mut list);
                    styles.place(list, &[&["titleStyle"], &["bodyStyle"], &["otherStyle"], &["extLst"]]);
                    root.place(styles, MASTER);
                })
            }
            None => {
                let mut origin = body.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "txBody"));
                if origin.child(ns::A, "bodyPr").is_none() {
                    origin.place(Element::new(ns::A, "bodyPr"), &[&["bodyPr"], &["lstStyle"]]);
                }
                let mut list = origin.child(ns::A, "lstStyle").cloned().unwrap_or_else(|| Element::new(ns::A, "lstStyle"));
                apply(&mut list);
                origin.place(list, &[&["bodyPr"], &["lstStyle"]]);
                body.origin = Origin::new(origin);
            }
        }
    }
    after.frames = frames;
}

struct Style {
    para: ParaProps,
    /// The paragraph's own markup, for the bullets and the like that the model doesn't read.
    markup: Element,
    run: RunProps,
}

/// The list styles [`to_styles`] put a placeholder's formatting in, whose levels have its bullets.
pub(super) fn own_styles(slide: &Slide, f: &Frame) -> Vec<Element> {
    let Some(ph) = &f.placeholder else { return Vec::new() };
    let FrameContent::Shape { text: Some(body), .. } = &f.content else { return Vec::new() };
    let own = body.origin.get().and_then(|o| o.child(ns::A, "lstStyle"));
    let style = match crate::templates::family(ph.kind.as_deref().unwrap_or("obj")) {
        "title" => "titleStyle",
        _ => "bodyStyle",
    };
    let shared = slide.origin.get().and_then(|o| o.path(ns::P, &["txStyles", style]));
    own.into_iter().chain(shared).cloned().collect()
}

/// Takes a paragraph's own formatting off it, if it has any that all its text shares.
fn take_style(p: &mut Paragraph) -> Option<Style> {
    let level = p.props.level.take();
    let para = std::mem::replace(&mut p.props, ParaProps { level, ..Default::default() });
    let mut markup = Element::new(ns::A, "pPr");
    let mut def = None;
    if let Some(mut origin) = p.origin.get().filter(|o| o.child(ns::A, "pPr").is_some()).cloned() {
        let ppr = origin.child_mut(ns::A, "pPr").unwrap();
        markup = ppr.clone();
        markup.remove_children(ns::A, "defRPr");
        markup.remove_attr("", "lvl");
        def = ppr.child(ns::A, "defRPr").cloned();
        ppr.children.clear();
        ppr.attrs.retain(|a| a.local.as_str() == "lvl");
        p.origin = Origin::new(origin);
    }
    let mut run = RunProps::default();
    // Text formatting said here wins over the list style's, so what's set now goes from it.
    let mut said = def.as_ref().map(read_run_props).unwrap_or_default();
    macro_rules! shared {
        ($($field:ident),*) => {$(
            let all: Vec<_> = p.content.iter().filter_map(|i| if let Inline::Text(r) = i { Some(&r.props.$field) } else { None }).collect();
            let value = all.first().map(|v| (*v).clone()).or_else(|| p.mark.as_ref().map(|m| m.$field.clone())).flatten();
            if value.is_some() && all.iter().all(|v| **v == value) {
                run.$field = value;
                said.$field = None;
                p.content.iter_mut().for_each(|i| if let Inline::Text(r) = i { r.props.$field = None });
                if let Some(m) = &mut p.mark {
                    m.$field = None;
                }
            }
        )*};
    }
    shared!(font, font_east_asian, font_complex, size, bold, italic, underline, strike, caps, small_caps, color, baseline);
    if let Some((mut def, mut origin)) = def.zip(p.origin.get().cloned()) {
        patch_run_props(&said, &mut def);
        origin.child_or_insert(ns::A, "pPr").place(def, PPR);
        p.origin = Origin::new(origin);
    }
    let none = para.is_empty() && markup.children.is_empty() && markup.attrs.is_empty() && run == RunProps::default();
    (!none).then_some(Style { para, markup, run })
}

fn put_style(list: &mut Element, level: &str, style: &Style) {
    const LEVELS: &[&[&str]] = &[
        &["defPPr"],
        &["lvl1pPr"],
        &["lvl2pPr"],
        &["lvl3pPr"],
        &["lvl4pPr"],
        &["lvl5pPr"],
        &["lvl6pPr"],
        &["lvl7pPr"],
        &["lvl8pPr"],
        &["lvl9pPr"],
        &["extLst"],
    ];
    let mut el = list.child(ns::A, level).cloned().unwrap_or_else(|| Element::new(ns::A, level));
    let mut para = read_para_props(&el);
    para.overlay(&style.para);
    para.level = None;
    for a in &style.markup.attrs {
        el.set_attr(a.ns.as_deref().unwrap_or(""), &a.local, &*a.value);
    }
    for m in style.markup.elements() {
        el.place(m.clone(), PPR);
    }
    patch_para_props(&para, &mut el);
    let mut def = el.child(ns::A, "defRPr").cloned().unwrap_or_else(|| Element::new(ns::A, "defRPr"));
    let mut run = read_run_props(&def);
    run.overlay(&style.run);
    patch_run_props(&run, &mut def);
    el.place(def, PPR);
    list.place(el, LEVELS);
}
