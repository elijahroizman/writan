//! Adding, copying and deleting masters, and changing a theme's colors, fonts and name.
//!
//! A master goes in or out bare ([`SStep::Master`]), with its layouts as changes of their own in the same
//! undo step ([`SStep::Layout`]). A theme changes one thing at a time ([`SStep::Theme`]), so two people
//! changing different colors at once both keep theirs.

use std::sync::Arc;

use office_core::drawing::{theme::SLOTS, Rgb, Theme};
use office_core::formats::pptx::{relationship_id, PRESENTATION};
use office_core::model::{Origin, Slide};
use office_core::opc::rels::{kind, Relationship};
use office_core::opc::{content_types::types, names, Package};
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::collab::Back;
use serde_json::{json, Value};

use super::designs::{put_rels, rels_of, LayoutPart, Rels, LAYOUT_LIST};
use super::{SStep, Sel, SlidesView, DESIGNS};
use crate::Template;

/// What a master is made of, besides its layouts.
#[derive(Clone, Debug, PartialEq)]
pub struct MasterPart {
    pub part: String,
    /// Its place among the masters.
    pub at: usize,
    /// Its markup, without the list of layouts.
    pub xml: Arc<XmlDoc>,
    pub rels: Rels,
    pub theme: (String, Arc<XmlDoc>, Rels),
    /// Its id in the presentation's list and the presentation's name for it, for putting it back.
    pub ids: Option<(String, String)>,
    /// As it was here as a slide, for taking a change back.
    pub slide: Option<Arc<Slide>>,
}

const MASTER_LIST: &str = "sldMasterIdLst";
/// The key of a theme's name, beside [`SLOTS`] and the two fonts.
const NAME: &str = "name";
const FONTS: [(&str, &str); 2] = [("heading", "majorFont"), ("body", "minorFont")];

/// What the theme `root` has for `key`: a color's markup, or a name.
fn theme_value(root: &Element, key: &str) -> Option<String> {
    if key == NAME {
        return root.attr("name").map(str::to_string);
    }
    let elements = root.child(ns::A, "themeElements")?;
    if let Some((_, font)) = FONTS.iter().find(|(k, _)| *k == key) {
        return elements.path(ns::A, &["fontScheme", font, "latin"])?.attr("typeface").map(str::to_string);
    }
    let color = elements.path(ns::A, &["clrScheme", key])?.elements().next()?.to_xml_string();
    SLOTS.contains(&key).then_some(color)
}

fn put_theme_value(root: &mut Element, key: &str, value: &str) -> Option<()> {
    if key == NAME {
        root.set_attr("", "name", value);
        return Some(());
    }
    let elements = root.child_mut(ns::A, "themeElements")?;
    if let Some((_, font)) = FONTS.iter().find(|(k, _)| *k == key) {
        let latin = elements.child_mut(ns::A, "fontScheme")?.child_mut(ns::A, font)?.child_mut(ns::A, "latin")?;
        // How the old font looks says nothing about the new one.
        latin.remove_attr("", "panose");
        latin.set_attr("", "typeface", value);
        return Some(());
    }
    let mut color = office_core::xml::parse_element(value).ok()?;
    super::commands::drop_ns_decls(&mut color);
    elements.child_mut(ns::A, "clrScheme")?.child_mut(ns::A, key).filter(|_| SLOTS.contains(&key))?.children = vec![Node::Element(color)];
    Some(())
}

/// The theme part of the master `part`.
fn theme_part(pkg: &Package, master: &str) -> Option<String> {
    pkg.related(master, kind::THEME).ok()?.into_iter().next().map(|(_, t)| t).filter(|t| pkg.has(t))
}

impl SlidesView {
    fn master_of(&self, index: usize) -> Option<&str> {
        let slide = self.slide(index)?;
        let layout = crate::template(&self.doc, slide.layout.as_deref())?;
        Some(layout.master.as_deref().unwrap_or(&layout.part))
    }

    /// The theme the slide, layout or master at `index` is on.
    pub fn theme_at(&self, index: usize) -> Option<&Theme> {
        let own = self.master_of(index).and_then(|m| crate::template(&self.doc, Some(m))?.theme.as_ref());
        own.or(self.doc.theme.as_ref())
    }

    /// The theme's colors to pick from as the slide, layout or master at `index` shows them, in the order Office has them.
    pub fn theme_colors(&self, index: usize) -> Vec<(&'static str, String)> {
        let Some(slide) = self.slide(index) else { return Vec::new() };
        let map = crate::SlideColorMap::new(&self.doc, slide);
        const NAMES: [&str; 10] = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
        NAMES.map(|name| (name, map.resolve(&office_core::drawing::Color::scheme(name)).css())).into()
    }

    fn change_theme(&mut self, index: usize, key: &str, value: &str) -> bool {
        let part = self.master_of(index).map(str::to_string).and_then(|m| theme_part(self.doc.package.as_ref()?, &m));
        let Some(part) = part else { return false };
        let before = self.doc.package.as_ref().and_then(|p| theme_value(&p.xml_shared(&part).ok()?.root, key));
        let Some(before) = before.filter(|b| b != value) else { return false };
        self.end_edit();
        let sel = self.sel.clone();
        if !self.put_theme(&part, key, value) {
            return false;
        }
        self.record(vec![SStep::Theme { part, key: key.to_string(), before, after: value.to_string() }], sel, None);
        true
    }

    /// Makes the theme's color `slot` (`accent1`) another, for the master of what's at `index`.
    pub fn set_theme_color(&mut self, index: usize, slot: &str, hex: &str) -> bool {
        let Some(rgb) = Rgb::parse(hex.trim_start_matches('#')).filter(|_| SLOTS.contains(&slot)) else { return false };
        let same = self.theme_at(index).and_then(|t| t.scheme_color(slot)).is_some_and(|c| c == rgb);
        !same && self.change_theme(index, slot, &office_core::drawing::Color::rgb(rgb).to_drawingml().to_xml_string())
    }

    /// Makes the theme's font for headings or body text another.
    pub fn set_theme_font(&mut self, index: usize, which: &str, name: &str) -> bool {
        let known = FONTS.iter().any(|(k, _)| *k == which);
        known && !name.trim().is_empty() && self.change_theme(index, which, name.trim())
    }

    /// Names a master, which is named after its theme.
    pub fn rename_master(&mut self, index: usize, name: &str) -> bool {
        !name.trim().is_empty() && self.change_theme(index, NAME, name.trim())
    }

    pub(super) fn put_theme(&mut self, part: &str, key: &str, value: &str) -> bool {
        let Some(pkg) = self.doc.package.as_mut().filter(|p| p.has(part)) else { return false };
        let Ok(mut xml) = pkg.xml(part) else { return false };
        if put_theme_value(&mut xml.root, key, value).is_none() {
            return false;
        }
        pkg.put_xml(part, &xml, types::THEME);
        self.themes_changed();
        true
    }

    /// Reads the masters' themes again.
    fn themes_changed(&mut self) {
        let Some(pkg) = self.doc.package.clone() else { return };
        let theme = |master: &str| Theme::parse(&*pkg.xml_shared(&theme_part(&pkg, master)?).ok()?);
        let ppt = crate::ppt_mut(&mut self.doc);
        for t in ppt.templates.iter_mut().filter(|t| t.layout_type.is_none()) {
            t.theme = theme(&t.part);
        }
        let first = ppt.templates.iter().find(|t| t.layout_type.is_none()).and_then(|t| t.theme.clone());
        self.doc.theme = first.or(self.doc.theme.take());
        self.cache.clear();
        self.theme_ver += 1;
        self.touch_designs();
        self.touch_all();
    }

    pub(super) fn take_theme(&mut self, step: &Value) -> Option<SStep> {
        let (part, key, after) = (step["part"].as_str()?, step["key"].as_str()?, step["after"].as_str()?);
        let before = theme_value(&self.doc.package.as_ref()?.xml_shared(part).ok()?.root, key)?;
        let step = SStep::Theme { part: part.to_string(), key: key.to_string(), before, after: after.to_string() };
        self.put_theme(part, key, after).then_some(step)
    }

    /// Undoes or redoes a change to a theme, unless someone has changed the same thing since.
    pub(super) fn theme_back(&mut self, part: &str, key: &str, before: &str, after: &str) -> Back<SStep> {
        let now = self.doc.package.as_ref().and_then(|p| theme_value(&p.xml_shared(part).ok()?.root, key));
        if now.as_deref() != Some(before) || !self.put_theme(part, key, after) {
            return Back::Stays;
        }
        Back::Done(SStep::Theme { part: part.to_string(), key: key.to_string(), before: before.to_string(), after: after.to_string() })
    }

    /// The part of the master `part`'s theme.
    pub(super) fn theme_of(&self, master: &str) -> Option<String> {
        theme_part(self.doc.package.as_ref()?, master)
    }

    /// The steps that make the theme of the master `part` what it is in `view`.
    pub(super) fn theme_steps(&self, view: &SlidesView, master: &str) -> Vec<SStep> {
        let read = |v: &SlidesView| {
            let pkg = v.doc.package.as_ref()?;
            let part = theme_part(pkg, master)?;
            Some((pkg.xml_shared(&part).ok()?, part))
        };
        let Some(((now, part), (was, _))) = read(self).zip(read(view)).filter(|((a, _), (b, _))| !Arc::ptr_eq(a, b)) else {
            return Vec::new();
        };
        let keys = SLOTS.iter().copied().chain(FONTS.iter().map(|(k, _)| *k)).chain([NAME]);
        let step = |key: &str| {
            let (before, after) = theme_value(&now.root, key).zip(theme_value(&was.root, key)).filter(|(a, b)| a != b)?;
            Some(SStep::Theme { part: part.clone(), key: key.to_string(), before, after })
        };
        keys.filter_map(step).collect()
    }

    // ---- masters ----

    fn masters(&self) -> Vec<&Template> {
        crate::ppt(&self.doc).into_iter().flat_map(|p| &p.templates).filter(|t| t.layout_type.is_none()).collect()
    }

    /// The master at `index`, as it is in the package.
    pub(super) fn master_part(&self, index: usize) -> Option<MasterPart> {
        let part = self.slide(index).filter(|s| index >= DESIGNS && s.part == s.layout)?.part.clone()?;
        let at = self.masters().iter().position(|t| t.part == part)?;
        let pkg = self.doc.package.as_ref()?;
        let mut xml = pkg.xml(&part).ok()?;
        xml.root.remove_children(ns::P, LAYOUT_LIST);
        let theme = theme_part(pkg, &part)?;
        let main = pkg.main_part().ok()?;
        let rid = pkg.related(&main, kind::SLIDE_MASTER).ok()?.into_iter().find(|(_, p)| *p == part)?.0.id;
        let list = self.doc.origin.get().and_then(|o| o.child(ns::P, MASTER_LIST));
        let entry = list.into_iter().flat_map(|l| l.elements()).find(|e| e.attr_ns(ns::R, "id") == Some(rid.as_str()));
        Some(MasterPart {
            at,
            xml: Arc::new(xml),
            rels: rels_of(pkg, &part, &[kind::SLIDE_LAYOUT, kind::THEME])?,
            theme: (theme.clone(), pkg.xml_shared(&theme).ok()?, rels_of(pkg, &theme, &[])?),
            ids: entry.and_then(|e| e.attr("id")).map(|id| (id.to_string(), rid)),
            slide: self.slide(index).cloned().map(Arc::new),
            part,
        })
    }

    pub(super) fn layouts_of(&self, master: &str) -> Vec<LayoutPart> {
        let templates = crate::ppt(&self.doc).into_iter().flat_map(|p| &p.templates).enumerate();
        templates.filter(|(_, t)| t.master.as_deref() == Some(master)).filter_map(|(i, _)| self.layout_part(DESIGNS + i)).collect()
    }

    /// A free name for a part, `stem` with a number in it.
    fn free_part(&self, stem: &str) -> String {
        let seed = self.new_part_seed();
        let name = |n: u32| match &seed {
            Some(s) => format!("{stem}-{s}-{n}.xml"),
            None => format!("{stem}{n}.xml"),
        };
        let has = |p: &str| self.doc.package.as_ref().is_some_and(|pkg| pkg.has(p));
        (1..).map(name).find(|p| !has(p)).unwrap()
    }

    /// Adds a copy of the master at `index` and its layouts after the others. Shows it.
    pub fn copy_master(&mut self, index: usize) -> bool {
        self.load_designs();
        let Some(master) = self.master_part(index) else { return false };
        let layouts = self.layouts_of(&master.part);
        self.add_master(master, layouts)
    }

    /// Adds the master of the built-in theme `bytes` and its layouts after the others. Shows it.
    pub fn new_master(&mut self, bytes: &[u8]) -> office_core::Result<bool> {
        self.load_designs();
        let mut theme = SlidesView::open(bytes)?;
        let size = self.slide_size();
        theme.set_size(size.width.0, size.height.0, false);
        theme.load_designs();
        let Some(master) = theme.master_part(DESIGNS) else { return Ok(false) };
        let layouts = theme.layouts_of(&master.part);
        Ok(self.add_master(master, layouts))
    }

    fn add_master(&mut self, from: MasterPart, layouts: Vec<LayoutPart>) -> bool {
        self.end_edit();
        let sel = self.sel.clone();
        let mut theme = (*from.theme.1).clone();
        let names: Vec<String> = self.masters().iter().filter_map(|t| Some(t.theme.as_ref()?.name.clone())).collect();
        let name = theme.root.attr("name").unwrap_or("Office Theme").to_string();
        let name = std::iter::once(name.clone()).chain((1..).map(|n| format!("{n}_{name}"))).find(|n| !names.contains(n)).unwrap();
        theme.root.set_attr("", "name", name);
        let master = MasterPart {
            part: self.free_part("ppt/slideMasters/slideMaster"),
            at: self.masters().len(),
            theme: (self.free_part("ppt/theme/theme"), Arc::new(theme), from.theme.2),
            ids: None,
            slide: None,
            ..from
        };
        let part = master.part.clone();
        let mut steps = vec![SStep::Master { before: None, after: Some(Box::new(master)) }];
        self.apply(&steps[0], false);
        for l in layouts {
            let layout = LayoutPart { part: self.layout_name(), master: part.clone(), ids: None, slide: None, ..l };
            steps.push(SStep::Layout { before: None, after: Some(Box::new(layout)) });
            self.apply(steps.last().unwrap(), false);
        }
        let Some(at) = self.design_index(&part) else { return false };
        self.sel = Sel { active: DESIGNS + at, ..Default::default() };
        self.record(steps, sel, None);
        true
    }

    /// Deletes the master at `index` and its layouts, unless a slide is on one of them or it's the only one.
    pub fn delete_master(&mut self, index: usize) -> bool {
        self.load_designs();
        let Some(master) = self.master_part(index).filter(|_| self.masters().len() > 1) else { return false };
        let layouts = self.layouts_of(&master.part);
        if self.slides().iter().any(|s| layouts.iter().any(|l| s.layout.as_deref() == Some(&l.part))) {
            return false;
        }
        self.end_edit();
        let sel = self.sel.clone();
        let mut steps: Vec<SStep> = layouts.into_iter().rev().map(|l| SStep::Layout { before: Some(Box::new(l)), after: None }).collect();
        steps.iter().for_each(|s| self.apply(s, false));
        // As it is without them.
        let Some(master) = self.design_index(&master.part).and_then(|at| self.master_part(DESIGNS + at)) else { return false };
        steps.push(SStep::Master { before: Some(Box::new(master)), after: None });
        self.apply(steps.last().unwrap(), false);
        self.record(steps, sel, None);
        true
    }

    /// Moves the master at `index` and its layouts to be the `to`th.
    pub fn move_master(&mut self, index: usize, to: usize) -> bool {
        self.load_designs();
        let to = to.min(self.masters().len().saturating_sub(1));
        let Some(before) = self.master_part(index).filter(|m| m.at != to) else { return false };
        self.end_edit();
        let sel = self.sel.clone();
        let after = MasterPart { at: to, ..before.clone() };
        let step = SStep::Master { before: Some(Box::new(before)), after: Some(Box::new(after)) };
        self.apply(&step, false);
        self.record(vec![step], sel, None);
        true
    }

    /// Puts a master in, moves it, or takes one with no layouts left out.
    pub(super) fn put_master(&mut self, from: Option<&MasterPart>, to: Option<&MasterPart>) -> bool {
        self.load_designs();
        let Some(mut pkg) = self.doc.package.clone() else { return false };
        let mut pres = self.doc.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "presentation"));
        let active = self.sel.active.checked_sub(DESIGNS).and_then(|i| crate::ppt(&self.doc)?.templates.get(i)).map(|t| t.part.clone());
        let done = match (from, to) {
            (None, Some(m)) => put_in(&mut pkg, &mut pres, m),
            (Some(m), None) => take_out(&mut pkg, &mut pres, m),
            (Some(_), Some(m)) => move_to(&mut pkg, &mut pres, m),
            (None, None) => None,
        };
        if done.is_none() {
            return false;
        }
        let old = from.and_then(|m| self.design_index(&m.part));
        self.doc.package = Some(pkg);
        self.doc.origin = Origin::new(pres);
        if let (Some(m), Some(from)) = (to, old) {
            self.move_designs(from, m.at);
        } else if let Some(m) = to {
            let read = self.doc.package.as_ref().and_then(|pkg| Template::read(pkg, &m.part).ok());
            let slide = m.slide.as_deref().cloned().or_else(|| self.read_design(&m.part, None));
            let Some((t, s)) = read.zip(slide) else { return false };
            let ppt = crate::ppt_mut(&mut self.doc);
            let masters = ppt.templates.iter().enumerate().filter(|(_, t)| t.layout_type.is_none());
            let at = masters.map(|(i, _)| i).nth(m.at).unwrap_or(ppt.templates.len());
            self.insert_design(at, t, s);
            self.art.read_part(&self.doc, &m.part);
        } else if let Some(i) = old {
            self.remove_design(i);
        }
        if let Some(active) = active {
            self.show_design(&active, old);
        }
        self.themes_changed();
        true
    }

    pub(super) fn send_master(before: &Option<Box<MasterPart>>, after: &Option<Box<MasterPart>>) -> Value {
        let xml = |x: &XmlDoc| x.root.to_xml_string();
        let send = |m: &MasterPart| {
            json!([m.part, m.at, xml(&m.xml), m.rels, [json!(m.theme.0), json!(xml(&m.theme.1)), json!(m.theme.2)], m.ids])
        };
        json!({ "k": "master", "before": before.as_deref().map(|m| &m.part), "after": after.as_deref().map(send) })
    }

    pub(super) fn take_master(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        self.load_designs();
        let a = &step["after"];
        if let Some(part) = step["before"].as_str() {
            let now = self.master_part(DESIGNS + self.design_index(part)?)?;
            // One that someone changed meanwhile isn't deleted, or their work would go with it.
            let changed = |s: &SStep| match s {
                SStep::Template { after, .. } => after.part.as_deref() == Some(part),
                SStep::Theme { part, .. } => *part == now.theme.0,
                _ => false,
            };
            if a.is_null() && since.into_iter().flatten().any(|(own, s)| !own && changed(s)) {
                return None;
            }
            // Among those there are now.
            let at = a[1].as_u64().map(|at| (at as usize).min(self.masters().len() - 1));
            let after = at.map(|at| MasterPart { at, ..now.clone() });
            return self.master_step(Some(now), after);
        }
        let part = a[0].as_str()?;
        let read = |v: &Value| Some(XmlDoc::new(office_core::xml::parse_element(v.as_str()?).ok()?));
        let resized = super::resize::resized(since);
        let master = MasterPart {
            part: part.to_string(),
            at: a[1].as_u64()? as usize,
            xml: Arc::new(resized.iter().fold(read(&a[2])?, |xml, change| change.older_template(part, &xml, None))),
            rels: serde_json::from_value(a[3].clone()).ok()?,
            theme: (a[4][0].as_str()?.to_string(), Arc::new(read(&a[4][1])?), serde_json::from_value(a[4][2].clone()).ok()?),
            ids: serde_json::from_value(a[5].clone()).ok()?,
            slide: None,
        };
        self.master_step(None, Some(master))
    }

    fn master_step(&mut self, before: Option<MasterPart>, after: Option<MasterPart>) -> Option<SStep> {
        let has = |part: &str| self.doc.package.as_ref().is_some_and(|p| p.has(part));
        match (&before, &after) {
            // Someone gave it a layout, or deleted the others.
            (Some(m), None) if !self.layouts_of(&m.part).is_empty() || self.masters().len() < 2 => return None,
            (None, Some(m)) if has(&m.part) => return None,
            _ => {}
        }
        self.put_master(before.as_ref(), after.as_ref()).then(|| SStep::Master { before: before.map(Box::new), after: after.map(Box::new) })
    }

    /// Undoes or redoes adding or deleting a master. One someone changed since stays.
    pub(super) fn master_back(&mut self, before: &Option<Box<MasterPart>>, after: &Option<Box<MasterPart>>) -> Back<SStep> {
        self.load_designs();
        let now = before.as_ref().and_then(|m| self.design_index(&m.part)).and_then(|at| self.master_part(DESIGNS + at));
        let same = match (before, &now) {
            (Some(was), Some(now)) => {
                (was.at == now.at || after.is_none())
                    && was.xml.root.same_content(&now.xml.root)
                    && was.theme.1.root.same_content(&now.theme.1.root)
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            return Back::Stays;
        }
        self.master_step(now, after.as_deref().cloned().map(|m| MasterPart { slide: None, ..m })).map_or(Back::Stays, Back::Done)
    }
}

/// Every id in the presentation's list of masters and the masters' of layouts, which are one series.
pub(super) fn taken_ids(pkg: &Package) -> Option<Vec<u32>> {
    let mut taken = vec![2_147_483_647u32];
    let mut add = |root: &Element, list: &str| {
        let entries = root.child(ns::P, list).into_iter().flat_map(|l| l.elements());
        taken.extend(entries.filter_map(|e| e.attr("id")?.parse::<u32>().ok()));
    };
    let main = pkg.main_part().ok()?;
    for (_, part) in pkg.related(&main, kind::SLIDE_MASTER).ok()? {
        add(&pkg.xml_shared(&part).ok()?.root, LAYOUT_LIST);
    }
    add(&pkg.xml_shared(&main).ok()?.root, MASTER_LIST);
    Some(taken)
}

fn put_in(pkg: &mut Package, pres: &mut Element, m: &MasterPart) -> Option<()> {
    let main = pkg.main_part().ok()?;
    let (theme, xml, rels) = &m.theme;
    // Another master can have the same one.
    if !pkg.has(theme) {
        pkg.put_xml(theme, xml, types::THEME);
        put_rels(pkg, theme, rels);
    }
    pkg.put_xml(&m.part, &m.xml, types::PPTX_MASTER);
    put_rels(pkg, &m.part, &m.rels);
    pkg.relate(&m.part, kind::THEME, theme).ok()?;
    let taken = taken_ids(pkg)?;
    let had = m.ids.as_ref().and_then(|(id, _)| id.parse().ok()).filter(|id| !taken.contains(id));
    let id = had.or_else(|| taken.iter().max()?.checked_add(1))?;
    let mut all = pkg.rels(&main).ok()?;
    let (rel_type, target) = (kind::uri(kind::SLIDE_MASTER), names::relative(&main, &m.part));
    let free = |id: &String| all.get(id).is_none();
    let rid = m.ids.as_ref().map(|(_, rid)| rid.clone()).filter(free).unwrap_or_else(|| relationship_id(&rel_type, &target));
    all.add_as(Relationship { id: rid.clone(), rel_type, target, external: false });
    pkg.put_rels(&main, &all);
    let entry = Element::new(ns::P, "sldMasterId").with_attr("", "id", id.to_string()).with_attr(ns::R, "id", rid);
    list_masters(pkg, pres, &main, &mut |list| {
        list.children.retain(|n| matches!(n, Node::Element(_)));
        list.children.insert(m.at.min(list.children.len()), Node::Element(entry.clone()));
    })
}

fn take_out(pkg: &mut Package, pres: &mut Element, m: &MasterPart) -> Option<()> {
    let main = pkg.main_part().ok()?;
    let rid = pkg.related(&main, kind::SLIDE_MASTER).ok()?.into_iter().find(|(_, p)| *p == m.part)?.0.id;
    let mut all = pkg.rels(&main).ok()?;
    all.0.retain(|r| r.id != rid);
    pkg.put_rels(&main, &all);
    pkg.remove(&m.part);
    list_masters(pkg, pres, &main, &mut |list| {
        list.children.retain(|n| !matches!(n, Node::Element(e) if e.attr_ns(ns::R, "id") == Some(rid.as_str())));
    })?;
    let used =
        |p: &str| pkg.rels_shared(p).is_ok_and(|rels| rels.0.iter().any(|r| pkg.target(p, r).as_deref() == Some(m.theme.0.as_str())));
    if !pkg.part_names().any(used) {
        pkg.remove(&m.theme.0);
    }
    Some(())
}

fn move_to(pkg: &mut Package, pres: &mut Element, m: &MasterPart) -> Option<()> {
    let main = pkg.main_part().ok()?;
    let rid = pkg.related(&main, kind::SLIDE_MASTER).ok()?.into_iter().find(|(_, p)| *p == m.part)?.0.id;
    list_masters(pkg, pres, &main, &mut |list| {
        list.children.retain(|n| matches!(n, Node::Element(_)));
        let own = |n: &Node| matches!(n, Node::Element(e) if e.attr_ns(ns::R, "id") == Some(rid.as_str()));
        if let Some(i) = list.children.iter().position(own) {
            let entry = list.children.remove(i);
            list.children.insert(m.at.min(list.children.len()), entry);
        }
    })
}

/// Changes the presentation's list of masters, here and in the package, and has its theme be the first one's.
fn list_masters(pkg: &mut Package, pres: &mut Element, main: &str, change: &mut dyn FnMut(&mut Element)) -> Option<()> {
    let mut xml = pkg.xml(main).ok()?;
    for root in [pres, &mut xml.root] {
        let mut list = root.child(ns::P, MASTER_LIST).cloned().unwrap_or_else(|| Element::new(ns::P, MASTER_LIST));
        change(&mut list);
        root.place(list, PRESENTATION);
    }
    let first = xml.root.path(ns::P, &[MASTER_LIST, "sldMasterId"]).and_then(|e| e.attr_ns(ns::R, "id")).map(str::to_string)?;
    let kind = pkg.content_type(main)?.to_string();
    pkg.put_xml(main, &xml, &kind);
    let mut rels = pkg.rels(main).ok()?;
    let theme = theme_part(pkg, &pkg.target(main, rels.get(&first)?)?)?;
    let target = names::relative(main, &theme);
    if let Some(rel) = rels.0.iter_mut().find(|r| r.is(kind::THEME) && r.target != target) {
        rel.target = target;
        pkg.put_rels(main, &rels);
    }
    Some(())
}
