//! Adding, naming, moving and removing sections (see [`crate::sections`]).

use std::collections::{HashMap, HashSet};

use office_core::model::Slide;
use office_engine::collab::Back;
use office_engine::merge;
use serde::Serialize;
use serde_json::{json, Value};

use super::{SStep, SlidesView};
use crate::sections::{places, Section};

/// A slide's move to another section: where it is, its part, and the section before and after.
pub(super) type Moved = (usize, Option<String>, Option<String>, Option<String>);

/// A section as the slide strip shows it: its slides are the next `count`.
#[derive(Debug, Serialize)]
pub struct SectionInfo {
    pub id: String,
    pub name: String,
    pub count: usize,
}

/// Two people's changes to the list of sections. The second wins where both changed one.
pub(super) fn merged(base: &[Section], ours: &[Section], theirs: &[Section]) -> Vec<Section> {
    let one = |b: &Section, o: &Section, t: &Section| merge::pick(b, o, t, true);
    merge::keyed(base, ours, theirs, |s| s.id.clone(), one, true).unwrap_or_else(|| theirs.to_vec())
}

/// The sections, with those that have slides in the slides' order and each empty one after the section it
/// followed: two people can each have put one in the same place.
fn in_order(list: Vec<Section>, slides: &[Slide]) -> Vec<Section> {
    let mut first = HashMap::new();
    for (i, s) in slides.iter().enumerate() {
        if let Some(id) = &s.section {
            first.entry(id.as_str()).or_insert(i);
        }
    }
    // Each section with slides, and the empty ones after it. Those before all go first.
    let mut runs: Vec<(usize, Vec<Section>)> = vec![(0, Vec::new())];
    for s in list {
        match first.get(s.id.as_str()) {
            Some(at) => runs.push((at + 1, vec![s])),
            None => runs.last_mut().unwrap().1.push(s),
        }
    }
    runs.sort_by_key(|(at, _)| *at);
    runs.into_iter().flat_map(|(_, run)| run).collect()
}

fn by_part(slides: &[Slide]) -> HashMap<&str, &Option<String>> {
    slides.iter().filter_map(|s| Some((s.part.as_deref()?, &s.section))).collect()
}

fn any(slides: &[Slide]) -> bool {
    slides.iter().any(|s| s.section.is_some())
}

/// The slides that `after` has in another section than `before`, by part.
pub(super) fn moved_between(before: &[Slide], after: &[Slide]) -> Value {
    if !any(before) && !any(after) {
        return Value::Null;
    }
    let was = by_part(before);
    let moved = |s: &&Slide| s.part.as_deref().and_then(|p| was.get(p)).is_some_and(|was| **was != s.section);
    after.iter().filter(moved).map(|s| json!([s.part, s.section])).collect()
}

/// A change to the list of slides as it goes on `live`: slides stay in the sections they're in now, but
/// for those the change moved.
pub(super) fn keep_sections(live: &[Slide], after: &mut [Slide], moved: &Value) {
    if !any(live) && !any(after) {
        return;
    }
    let to: HashMap<&str, &Value> = moved.as_array().into_iter().flatten().filter_map(|m| Some((m[0].as_str()?, &m[1]))).collect();
    let live = by_part(live);
    for s in after {
        let Some(part) = s.part.as_deref() else { continue };
        if let Some(to) = to.get(part) {
            s.section = to.as_str().map(str::to_string);
        } else if let Some(now) = live.get(part) {
            s.section.clone_from(now);
        }
    }
}

/// Leaves slides in the sections they were put in since `before`, whatever `after` says.
pub(super) fn keep_moved(live: &[Slide], before: &[Slide], after: &mut [Slide]) {
    if !any(live) && !any(after) {
        return;
    }
    let (live, before) = (by_part(live), by_part(before));
    for s in after {
        let Some((now, was)) = s.part.as_deref().and_then(|p| Some((*live.get(p)?, *before.get(p)?))) else { continue };
        if now != was {
            s.section.clone_from(now);
        }
    }
}

/// A GUID made from `seed`, marked as a random one (version 4).
fn guid(seed: &str) -> String {
    let half = |salt: &str| {
        let mut h = office_engine::Fnv::default();
        h.write_bytes(salt.as_bytes());
        h.write_bytes(seed.as_bytes());
        h.0
    };
    let (a, b) = (half("a"), half("b"));
    format!(
        "{{{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}}}",
        a >> 32,
        a >> 16 & 0xffff,
        a & 0xfff,
        b >> 48 & 0x3fff | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

impl SlidesView {
    pub(super) fn section_list(&self) -> &[Section] {
        crate::ppt(&self.doc).map_or(&[], |p| &p.sections)
    }

    /// Whether a slide that's new since `before`, or was put in its section since, can't be in it where
    /// it is now.
    pub(super) fn misplaces(&self, before: &[Slide]) -> bool {
        let list = self.section_list();
        if list.is_empty() {
            return false;
        }
        let was = by_part(before);
        let out = |s: &Slide, at: usize| list.iter().position(|x| Some(&x.id) == s.section.as_ref()).is_some_and(|own| own != at);
        places(self.slides(), list)
            .into_iter()
            .zip(self.slides())
            .any(|(at, s)| out(s, at) && s.part.as_deref().and_then(|p| was.get(p)).is_none_or(|was| **was != s.section))
    }

    pub fn sections(&self) -> Vec<SectionInfo> {
        let list = self.section_list();
        let mut out: Vec<SectionInfo> = list.iter().map(|s| SectionInfo { id: s.id.clone(), name: s.name.clone(), count: 0 }).collect();
        if !out.is_empty() {
            places(self.slides(), list).into_iter().for_each(|at| out[at].count += 1);
        }
        out
    }

    /// The section the slide at `index` is in.
    pub(super) fn section_at(&self, index: usize) -> Option<String> {
        let list = self.section_list();
        let at = *places(self.slides(), list).get(index)?;
        list.get(at).map(|s| s.id.clone())
    }

    pub(super) fn put_sections(&mut self, list: &[Section], slides: impl Iterator<Item = (usize, Option<String>)>) {
        crate::ppt_mut(&mut self.doc).sections = list.to_vec();
        for (i, section) in slides {
            if let Some(s) = self.slides_mut().get_mut(i) {
                s.section = section;
            }
        }
        self.slides_meta_ver += 1;
    }

    /// The step that makes the sections `after` and puts slides in others.
    fn section_step(&self, after: Vec<Section>, slides: impl IntoIterator<Item = (usize, Option<String>)>) -> SStep {
        let moved = slides.into_iter().filter_map(|(i, to)| {
            let s = self.slides().get(i)?;
            (s.section != to).then(|| (i, s.part.clone(), s.section.clone(), to))
        });
        SStep::Sections { slides: moved.collect(), before: self.section_list().to_vec(), after }
    }

    fn change_sections(&mut self, after: Vec<Section>, slides: Vec<(usize, Option<String>)>) {
        let step = self.section_step(after, slides);
        let sel = self.sel.clone();
        self.apply(&step, false);
        self.record(vec![step], sel, None);
    }

    /// The id of the section for the slides before the first one added: the same on every copy, for two
    /// people adding the first sections at once.
    fn default_id(&self) -> String {
        guid(&format!("default {}", self.slides().first().and_then(|s| s.part.as_deref()).unwrap_or_default()))
    }

    /// An id no section has.
    fn new_section_id(&self) -> String {
        let by = self.replica.as_ref().map(|r| r.tag()).unwrap_or_default();
        let ids = (0u32..).map(|n| guid(&format!("{by} {} {n}", self.next_revision)));
        ids.into_iter().find(|id| !self.section_list().iter().any(|s| s.id == *id)).unwrap()
    }

    /// Starts a section at a slide, which goes on to the end of the section it's in. The first section
    /// added leaves the slides before it in one of their own, as PowerPoint does. Returns its id.
    pub fn add_section(&mut self, index: usize, name: Option<&str>) -> Option<String> {
        let n = self.slides().len();
        if index >= n {
            return None;
        }
        let mut list = self.section_list().to_vec();
        let mut slides = Vec::new();
        if list.is_empty() && index > 0 {
            let id = self.default_id();
            slides.extend((0..index).map(|i| (i, Some(id.clone()))));
            list.push(Section { id, name: "Default Section".into() });
        }
        let id = self.new_section_id();
        let now = places(self.slides(), self.section_list());
        slides.extend((index..n).filter(|&i| now[i] == now[index]).map(|i| (i, Some(id.clone()))));
        let at = if list.is_empty() { 0 } else { now[index] + 1 };
        list.insert(at, Section { id: id.clone(), name: name.unwrap_or("Untitled Section").into() });
        self.next_revision += 1;
        self.change_sections(list, slides);
        Some(id)
    }

    pub fn rename_section(&mut self, id: &str, name: &str) {
        let mut list = self.section_list().to_vec();
        if let Some(s) = list.iter_mut().find(|s| s.id == id && s.name != name) {
            s.name = name.into();
            self.change_sections(list, Vec::new());
        }
    }

    /// Takes a section away. Its slides go to the one before it, or after it for the first, unless
    /// they're deleted `with` it.
    pub fn remove_section(&mut self, id: &str, with: bool) {
        let Some(at) = self.section_list().iter().position(|s| s.id == id) else { return };
        self.begin_group();
        if with {
            let now = places(self.slides(), self.section_list());
            self.delete_slides(&(0..now.len()).filter(|&i| now[i] == at).collect::<Vec<_>>());
        }
        let mut list = self.section_list().to_vec();
        let now = places(self.slides(), &list);
        list.remove(at);
        let to = list.get(at.saturating_sub(1)).map(|s| s.id.clone());
        let slides = (0..now.len()).filter(|&i| now[i] == at).map(|i| (i, to.clone())).collect();
        self.change_sections(list, slides);
        self.end_group();
    }

    pub fn remove_all_sections(&mut self) {
        if !self.section_list().is_empty() {
            self.change_sections(Vec::new(), (0..self.slides().len()).map(|i| (i, None)).collect());
        }
    }

    /// Moves a section, with its slides, to be the one at `to`.
    pub fn move_section(&mut self, id: &str, to: usize) {
        let mut list = self.section_list().to_vec();
        let Some(from) = list.iter().position(|s| s.id == id).filter(|&from| from != to && to < list.len()) else { return };
        let now = places(self.slides(), &list);
        let s = list.remove(from);
        list.insert(to, s);
        self.release_caret_bullet();
        let sel = self.sel.clone();
        let before = self.slides().to_vec();
        // In the sections' new order, each still in its own.
        let mut order: Vec<usize> = (0..before.len()).collect();
        let place = |at: usize| match at {
            at if at == from => to,
            at if from < at && at <= to => at - 1,
            at if to <= at && at < from => at + 1,
            at => at,
        };
        order.sort_by_key(|&i| place(now[i]));
        let after = order.iter().map(|&i| Slide { section: Some(list[place(now[i])].id.clone()), ..before[i].clone() }).collect();
        let slides = SStep::Deck { before, after };
        self.apply(&slides, false);
        let sections = self.section_step(list, []);
        self.apply(&sections, false);
        self.sel.active = order.iter().position(|&i| i == sel.active).unwrap_or(0);
        self.record(vec![slides, sections], sel, None);
    }

    /// Someone's change to the sections.
    pub(super) fn take_sections(&mut self, step: &Value) -> Option<SStep> {
        let read = |v: &Value| serde_json::from_value::<Vec<Section>>(v.clone()).ok();
        let (base, theirs) = (read(&step["before"])?, read(&step["after"])?);
        let id = |v: &Value| v.as_str().map(str::to_string);
        let mut slides = Vec::new();
        for m in step["slides"].as_array()? {
            let at = match m[1].as_str() {
                Some(part) => self.slides().iter().position(|s| s.part.as_deref() == Some(part)),
                None => m[0].as_u64().map(|i| i as usize).filter(|i| *i < self.slides().len()),
            };
            slides.extend(at.map(|at| (at, id(&m[2]), id(&m[3]))));
        }
        let live = self.section_list();
        if live == base {
            let step = self.section_step(theirs, slides.into_iter().map(|(at, to, _)| (at, to)));
            self.apply(&step, false);
            return Some(step);
        }
        // Two sections started at once in the same one: each goes on to where the next starts.
        let new = |s: &Option<String>| s.is_some() && !base.iter().any(|b| Some(&b.id) == s.as_ref());
        let mut starts: HashMap<Option<String>, usize> = HashMap::new();
        for (at, to, _) in &slides {
            starts.entry(to.clone()).and_modify(|i| *i = (*i).min(*at)).or_insert(*at);
        }
        // One someone named goes before the one that's only for the slides left over.
        let default = base.is_empty().then(|| self.default_id());
        slides.retain(|(at, to, from)| {
            let now = &self.slides()[*at].section;
            let both = now != from && new(now) && new(to);
            let start = |start: usize| start < starts[to] || start == starts[to] && *to != default;
            !both || self.slides().iter().position(|s| s.section == *now).is_none_or(start)
        });
        let mut list = merged(&base, live, &theirs);
        let mut after = self.slides().to_vec();
        slides.iter().for_each(|(at, to, _)| after[*at].section.clone_from(to));
        list.retain(|s| default.as_ref() != Some(&s.id) || after.iter().any(|x| x.section == default));
        // Sections that only changed places or names go before the slides do.
        let list = if slides.is_empty() { list } else { in_order(list, &after) };
        let step = self.section_step(list, slides.into_iter().map(|(at, to, _)| (at, to)));
        self.apply(&step, false);
        Some(step)
    }

    /// Undoes or redoes a change to the sections. What someone else changed since stays, and so does a
    /// section they changed, with its slides. With `whole`, nobody may have changed any of it.
    pub(super) fn sections_back(&mut self, before: &[Section], after: &[Section], slides: &[Moved], whole: bool) -> Back<SStep> {
        let live = self.section_list().to_vec();
        let list = merged(before, after, &live);
        // Every slide has to be in one, so while someone's section stays, the first ones added do too.
        if after.is_empty() && !list.is_empty() {
            return Back::Stays;
        }
        // Kept only since someone changed it.
        let kept: HashSet<&str> = list.iter().map(|s| s.id.as_str()).filter(|id| !after.iter().any(|a| a.id == *id)).collect();
        let mut moved = Vec::new();
        for (index, part, was, to) in slides {
            let at = match part {
                Some(_) => self.slides().iter().position(|s| s.part == *part),
                None => Some(*index).filter(|i| *i < self.slides().len()),
            };
            let stays = |at: &usize| self.slides()[*at].section != *was || was.as_deref().is_some_and(|w| kept.contains(w));
            moved.extend(at.filter(|at| !stays(at)).map(|at| (at, to.clone())));
        }
        let others = live != before || moved.len() < slides.len();
        if whole && others {
            return Back::Stays;
        }
        let mut now = self.slides().to_vec();
        moved.iter().for_each(|(at, to)| now[*at].section.clone_from(to));
        let step = self.section_step(
            match others {
                true if slides.is_empty() => list,
                true => in_order(list, &now),
                false => after.to_vec(),
            },
            moved,
        );
        match &step {
            SStep::Sections { before, after, slides } if before == after && slides.is_empty() => {
                return if others { Back::Stays } else { Back::Gone };
            }
            _ => self.apply(&step, false),
        }
        Back::Done(step)
    }

    pub(super) fn send_sections(before: &[Section], after: &[Section], slides: &[Moved]) -> Value {
        let slides: Vec<Value> = slides.iter().map(|(i, part, from, to)| json!([i, part, to, from])).collect();
        json!({ "k": "sections", "before": before, "after": after, "slides": slides })
    }
}
