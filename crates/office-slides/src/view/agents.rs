//! Undoing an agent's changes in a presentation (see `office_engine::trail`).
//!
//! The deck is followed twice from before the agent's first change: as it was, and without the
//! agent's changes. Everyone else's changes merge onto the second as two people's changes at
//! once do ([`merge_slide`]): slides by part, shapes by id. A shape a person changed after the
//! agent did stays as the person left it when the two can't be told apart.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use office_core::model::{Paragraph, Slide};
use office_engine::collab::{self, Back, Shared};
use office_engine::merge::{self, same};
use office_engine::trail::{Undoes, Undone};

use super::collab::merge_slide;
use super::designs::LayoutPart;
use super::masters::MasterPart;
use super::resize::{Change, Deck};
use super::{SStep, SlidesView};
use crate::sections::Section;

/// Starts the stand-in part names of slides without one, which only this module sees.
const NO_PART: char = '\0';

/// The deck at one point, now and without the agent's changes. Every slide has a part here.
struct Decks {
    now: Vec<Slide>,
    without: Vec<Slide>,
    /// Speaker notes that changed, by the slide's part: now, and without the agent's changes.
    notes: BTreeMap<String, (Vec<Paragraph>, Vec<Paragraph>)>,
    named: usize,
    kept: usize,
    /// The change of slide size agents made, which `without` is without, and the deck before and after it.
    size: Option<(Change, Arc<Deck>, Arc<Deck>)>,
    /// The presentation's settings that changed, by name: now, and without the agent's changes.
    settings: BTreeMap<String, (Option<String>, Option<String>)>,
    /// The sections, when they changed: now, and without the agent's changes.
    sections: Option<(Vec<Section>, Vec<Section>)>,
    /// The sections agents added.
    added: HashSet<String>,
}

/// The moves that put `now` in the order `want` has, `(what, to)`. What `want` doesn't know keeps its place.
fn moves(mut now: Vec<String>, want: &[String]) -> Vec<(String, usize)> {
    let mut to: Vec<String> = want.iter().filter(|w| now.contains(w)).cloned().collect();
    for (i, extra) in now.iter().enumerate().filter(|(_, n)| !want.contains(n)) {
        to.insert(i.min(to.len()), extra.clone());
    }
    let mut out = Vec::new();
    for (i, part) in to.into_iter().enumerate() {
        if now[i] != part {
            now.retain(|n| *n != part);
            now.insert(i, part.clone());
            out.push((part, i));
        }
    }
    out
}

/// Whether a step is about layouts, masters, themes or their size.
fn of_designs(s: &SStep) -> bool {
    matches!(
        s,
        SStep::Template { .. }
            | SStep::Layout { .. }
            | SStep::Master { .. }
            | SStep::Theme { .. }
            | SStep::Place { .. }
            | SStep::Resize { .. }
    )
}

fn part(s: &Slide) -> &str {
    s.part.as_deref().unwrap_or_default()
}

fn bare(mut s: Slide) -> Slide {
    s.part = s.part.filter(|p| !p.starts_with(NO_PART));
    s
}

/// Applies a step to a list of slides, or takes it back.
fn apply(slides: &mut Vec<Slide>, step: &SStep, undo: bool) -> Option<()> {
    match step {
        SStep::Slide { index, before, after } => {
            let (from, to) = if undo { (after, before) } else { (before, after) };
            let s = slides.get_mut(*index)?;
            if *s != **from {
                return None;
            }
            *s = (**to).clone();
        }
        SStep::InsertSlides { at, slides: new } if undo => {
            slides.get(*at..at + new.len())?;
            slides.drain(*at..at + new.len());
        }
        SStep::InsertSlides { at, slides: new } => {
            slides.get(..*at)?;
            slides.splice(*at..*at, new.iter().cloned());
        }
        SStep::RemoveSlides { removed, fallback } if undo => {
            if fallback.is_some() {
                slides.pop();
            }
            for (i, s) in removed {
                slides.insert((*i).min(slides.len()), s.clone());
            }
        }
        SStep::RemoveSlides { removed, fallback } => {
            for (i, _) in removed.iter().rev() {
                slides.get(*i)?;
                slides.remove(*i);
            }
            slides.extend(fallback.as_deref().cloned());
        }
        SStep::MoveSlide { from, to } => {
            let (from, to) = if undo { (*to, *from) } else { (*from, *to) };
            slides.get(from.max(to))?;
            let s = slides.remove(from);
            slides.insert(to, s);
        }
        SStep::SetHidden { changes } => {
            for &(i, before, after) in changes {
                slides.get_mut(i)?.hidden = if undo { before } else { after };
            }
        }
        SStep::Deck { before, after } => {
            let (from, to) = if undo { (after, before) } else { (before, after) };
            if slides != from {
                return None;
            }
            *slides = to.clone();
        }
        // Naming a slide's part goes with its notes; the slide's own content stays.
        SStep::Notes { index, part, named, .. } => {
            let s = slides.get_mut(*index)?;
            if *named {
                s.part = if undo { None } else { part.clone() };
            }
        }
        SStep::Resize { before, after, .. } => {
            let (from, to) = if undo { (after, before) } else { (before, after) };
            if *slides != from.slides {
                return None;
            }
            *slides = to.slides.clone();
        }
        SStep::Sections { slides: moved, .. } => {
            for (i, _, was, now) in moved {
                slides.get_mut(*i)?.section.clone_from(if undo { was } else { now });
            }
        }
        SStep::Design { .. }
        | SStep::Place { .. }
        | SStep::Template { .. }
        | SStep::Layout { .. }
        | SStep::Master { .. }
        | SStep::Theme { .. }
        | SStep::Setting { .. } => {}
    }
    Some(())
}

impl Decks {
    fn name(&mut self) -> Option<String> {
        self.named += 1;
        Some(format!("{NO_PART}{}", self.named))
    }

    /// Goes through one step, the agent's or someone else's.
    fn step(&mut self, step: &SStep, agent: bool) -> Option<()> {
        if let SStep::Notes { index, before, after, part: to, .. } = step {
            let key = part(self.now.get(*index)?).to_string();
            let key = match to {
                // The change named the slide's part.
                Some(to) if *to != key => {
                    for s in self.now.iter_mut().chain(&mut self.without).filter(|s| part(s) == key) {
                        s.part = Some(to.clone());
                    }
                    to.clone()
                }
                _ => key,
            };
            // Someone's notes on a slide the agent added: the slide stays for them.
            if !agent && !self.without.iter().any(|s| part(s) == key) {
                self.kept += 1;
                let there = |s: &Slide| self.without.iter().position(|w| w.part == s.part);
                let at = self.now[..*index].iter().rev().find_map(there).map_or(0, |i| i + 1);
                self.without.insert(at, self.now[*index].clone());
            }
            let (now, without) = self.notes.entry(key).or_insert_with(|| (before.clone(), before.clone()));
            if !agent {
                *without = merge::pick(before, without, after, false).unwrap_or_else(|| {
                    self.kept += 1;
                    after.clone()
                });
            }
            *now = after.clone();
            return Some(());
        }
        if let SStep::Setting { name, before, after } = step {
            let (now, without) = self.settings.entry(name.clone()).or_insert_with(|| (before.clone(), before.clone()));
            now.clone_from(after);
            if !agent {
                without.clone_from(after);
            }
        }
        if let SStep::Sections { before, after, .. } = step {
            let (now, without) = self.sections.get_or_insert_with(|| (before.clone(), before.clone()));
            if agent {
                self.added.extend(after.iter().map(|s| s.id.clone()).filter(|id| !now.iter().any(|s| s.id == *id)));
            } else {
                *without = super::sections::merged(now, without, after);
            }
            now.clone_from(after);
        }
        if let SStep::Resize { change, before, after, .. } = step {
            if agent {
                let (first, deck) = match self.size.take() {
                    // Layouts someone changed since the last one aren't put back as they were.
                    Some((first, deck, made)) => (first, Arc::new(deck.unchanged(&made, before))),
                    None => (*change, before.clone()),
                };
                self.size = Some((Change { from: first.from, ..*change }, deck, after.clone()));
            } else {
                // The size someone picked after an agent did is the one it has.
                let from = self.size.take().map_or(change.from, |(first, ..)| first.from);
                let change = Change { from, ..*change };
                self.without.iter_mut().for_each(|s| *s = change.slide(s));
            }
        }
        let was = self.now.clone();
        let mut next: Vec<Slide> = was.iter().cloned().map(bare).collect();
        apply(&mut next, step, false)?;
        // Slides without a part keep the name they go by here: they stay where the step says,
        // or are found by what's on them.
        let mut free: Vec<usize> = (0..was.len()).filter(|&i| part(&was[i]).starts_with(NO_PART)).collect();
        for (i, s) in next.iter_mut().enumerate().filter(|(_, s)| s.part.is_none()) {
            let at = match step {
                SStep::Slide { .. } | SStep::SetHidden { .. } | SStep::Resize { .. } | SStep::Sections { .. } => {
                    free.iter().position(|&k| k == i)
                }
                _ => free.iter().position(|&k| bare(was[k].clone()) == *s),
            };
            if let Some(at) = at {
                s.part = was[free.remove(at)].part.clone();
            }
        }
        // Moved and changed at once: as many left as there were, so they're the same ones.
        let new = next.iter().filter(|s| s.part.is_none()).count();
        let mut free = free.into_iter().filter(|_| matches!(step, SStep::Deck { .. })).collect::<Vec<_>>().into_iter();
        let same = free.len() == new;
        for s in next.iter_mut().filter(|s| s.part.is_none()) {
            s.part = match free.next().filter(|_| same) {
                Some(k) => was[k].part.clone(),
                None => self.name(),
            };
        }
        if !agent && !matches!(step, SStep::Resize { .. }) {
            // In the size `without` has.
            let back = self.size.as_ref().map(|(change, ..)| change.back());
            let sized = |slides: &[Slide]| match &back {
                Some(change) => slides.iter().map(|s| change.slide(s)).collect(),
                None => slides.to_vec(),
            };
            let (was, next) = (sized(&was), sized(&next));
            let merged =
                |prefer: bool| merge::keyed(&was, &self.without, &next, |s| s.part.clone(), |b, o, t| merge_slide(b, o, t, prefer), prefer);
            self.without = match merged(false) {
                Some(slides) => slides,
                None => {
                    self.kept += 1;
                    merged(true).unwrap_or_else(|| next.clone())
                }
            };
        }
        self.now = next;
        Some(())
    }
}

impl SStep {
    /// The steps that take the change back, each one that [`apply`] can go through.
    pub(crate) fn taken_back(&self) -> Vec<SStep> {
        let SStep::RemoveSlides { removed, fallback } = self else { return vec![self.inverse()] };
        let blank = fallback.iter().map(|s| SStep::RemoveSlides { removed: vec![(0, (**s).clone())], fallback: None });
        blank.chain(removed.iter().map(|(i, s)| SStep::InsertSlides { at: *i, slides: vec![s.clone()] })).collect()
    }
}

impl SlidesView {
    /// Changes by copy `client`, an agent's, can be undone here from now on.
    pub fn collab_watch(&mut self, client: &str) {
        self.trail.get_or_insert_default().watch(client);
    }

    /// Takes back the changes agents' copies `clients` (one a line) made, from the relay's number `from` on,
    /// as one change of this copy's; everyone else's stay. With `dry`, only says what it would
    /// do, where `kept` counts the changes of others' that kept something of
    /// the agent's.
    pub fn collab_undo(&mut self, clients: &str, from: u64, dry: bool) -> Undone {
        let trail = collab::trail_since(self, clients, from);
        let (mut steps, kept) = self.without(&trail).unwrap_or_default();
        let changed = steps.len();
        if changed > 0 && !dry {
            let undoes = Undoes { clients: clients.to_string(), from };
            collab::undoing(self, Some(undoes.clone()), |v| {
                let (sel, mark) = (v.sel.clone(), v.mark());
                v.release_caret_bullet();
                for step in &mut steps {
                    v.freshen(step);
                    v.apply(step, false);
                    v.settle(step);
                }
                v.slides_meta_ver += 1;
                v.restore(mark, &steps);
                v.record(steps, sel, None);
                v.sync_caret();
            });
            self.history.mark_undoes(undoes);
        }
        Undone { changed, kept }
    }

    /// The steps from the deck as it is to what it would be without the agent's changes in
    /// `trail`. `None` if the deck isn't where the changes left it.
    fn without(&self, trail: &[(bool, Arc<Vec<SStep>>)]) -> Option<(Vec<SStep>, usize)> {
        if trail.is_empty() {
            return None;
        }
        let steps: Vec<(bool, &SStep)> = trail.iter().flat_map(|(agent, steps)| steps.iter().map(|s| (*agent, s))).collect();
        let mut start = self.slides().to_vec();
        for (_, s) in steps.iter().rev() {
            apply(&mut start, s, true)?;
        }
        let mut decks = Decks {
            now: Vec::new(),
            without: Vec::new(),
            notes: BTreeMap::new(),
            named: 0,
            kept: 0,
            size: None,
            settings: BTreeMap::new(),
            sections: None,
            added: HashSet::new(),
        };
        for mut s in start {
            if s.part.is_none() {
                s.part = decks.name();
            }
            decks.now.push(s);
        }
        decks.without = decks.now.clone();
        for (agent, s) in &steps {
            decks.step(s, *agent)?;
        }
        let Decks { mut now, mut without, notes, mut kept, size, settings, sections, added, .. } = decks;
        // A slide whose layout someone deleted since stays on the one it's on.
        let mut deleted = HashSet::new();
        for (_, s) in steps.iter().filter(|(agent, _)| !agent) {
            match s {
                SStep::Layout { before: Some(l), after: None } => _ = deleted.insert(l.part.as_str()),
                SStep::Layout { before: None, after: Some(l) } => _ = deleted.remove(l.part.as_str()),
                SStep::Master { before: Some(m), after: None } => _ = deleted.insert(m.part.as_str()),
                SStep::Master { before: None, after: Some(m) } => _ = deleted.remove(m.part.as_str()),
                _ => {}
            }
        }
        // A master takes along the layouts the agent deleted from it.
        for (_, s) in &steps {
            if let SStep::Layout { before: Some(l), after: None } = s {
                if deleted.contains(l.master.as_str()) {
                    deleted.insert(&l.part);
                }
            }
        }
        for s in without.iter_mut().filter(|s| s.layout.as_deref().is_some_and(|l| deleted.contains(l) && self.design_index(l).is_none())) {
            let was = now.iter().find(|n| n.part == s.part).and_then(|n| n.layout.clone());
            self.on_layout(s, was.as_deref());
        }
        // What layouts, masters and themes would be, when the agent changed any.
        let agents = |(agent, s): &(bool, &SStep)| *agent && of_designs(s) && !matches!(s, SStep::Place { .. });
        let designs = steps.iter().any(agents).then(|| self.view_without(&steps, &without, &mut kept));
        // A deck keeps at least one slide.
        if without.is_empty() {
            without.push(Slide { frames: Vec::new(), ..now.first()?.clone() });
        }
        // An agent's section that stays, since someone changed it, keeps its slides. Every slide has to be in
        // one, so if there were none before the agent's, they all stay.
        let mut sections = sections;
        if let Some((mine, list)) = &mut sections {
            if !list.is_empty() && without.iter().any(|s| s.section.is_none()) {
                list.clone_from(mine);
            }
            let stays: HashSet<&str> = list.iter().map(|s| s.id.as_str()).filter(|id| added.contains(*id)).collect();
            kept += usize::from(!stays.is_empty());
            let mine: HashMap<&str, &Option<String>> = now.iter().map(|s| (part(s), &s.section)).collect();
            for s in &mut without {
                if let Some(now) = mine.get(part(s)).filter(|now| now.as_deref().is_some_and(|id| stays.contains(id))) {
                    s.section = (*now).clone();
                }
            }
        }
        // What people and agents said to each other isn't undone.
        for s in &mut without {
            if let Some(now) = now.iter().find(|n| n.part == s.part) {
                super::comments::keep(now, s);
            }
        }
        let mut out = Vec::new();
        // The size first, and then what's still different.
        let mut live = self.slides().to_vec();
        if let Some((change, was, made)) = size {
            let mut step = self.size_without(change, &was, &made, &without);
            if let Some(view) = &designs {
                step.put_designs(view);
            }
            // Changed and changed back, the size is as it was, but layouts' text needn't be.
            if let SStep::Resize { change, before, after, .. } = &step {
                if change.from != change.to || !before.same_designs(after) {
                    live = after.slides.clone();
                    now.iter_mut().zip(&live).for_each(|(n, s)| *n = Slide { part: n.part.take(), ..s.clone() });
                    out.push(step);
                }
            }
        }
        let resized = !out.is_empty();
        // Layouts come back before the slides that go on them again, and go once none is.
        let (back, after) = designs.map(|view| self.designs_without(&view, resized)).unwrap_or_default();
        out.extend(back);
        if now.iter().map(part).eq(without.iter().map(part)) {
            for (index, (n, w)) in now.iter().zip(&without).enumerate() {
                let w = Slide { section: n.section.clone(), ..w.clone() };
                if !same(n, &w) {
                    let before = std::sync::Arc::new(live.get(index)?.clone());
                    out.push(SStep::Slide { index, before, after: std::sync::Arc::new(bare(w)) });
                }
            }
        } else {
            out.push(SStep::Deck { before: live, after: without.iter().cloned().map(bare).collect() });
        }
        for (key, (now, was)) in notes {
            let Some(index) = without.iter().position(|s| part(s) == key) else { continue };
            if !same(&now, &was) {
                out.push(SStep::Notes { index, before: now, after: was, part: without[index].part.clone(), named: false });
            }
        }
        // A change to the list of slides has their sections in it.
        let placed = now.iter().map(part).eq(without.iter().map(part));
        let moved = now.iter().zip(&without).enumerate().filter(|(_, (n, w))| placed && n.section != w.section);
        let moved: Vec<_> = moved.map(|(i, (n, w))| (i, bare(n.clone()).part, n.section.clone(), w.section.clone())).collect();
        let (list, was) = sections.unwrap_or_else(|| (self.section_list().to_vec(), self.section_list().to_vec()));
        if list != was || !moved.is_empty() {
            out.push(SStep::Sections { before: list, after: was, slides: moved });
        }
        for (name, (now, was)) in settings {
            if now != was {
                out.push(SStep::Setting { name, before: now, after: was });
            }
        }
        out.extend(after);
        Some((out, kept))
    }

    /// The layouts and masters the agent added that have to stay: someone changed one, or a slide is on it. It
    /// can have deleted them since.
    fn staying(&self, steps: &[(bool, &SStep)], without: &[Slide]) -> HashSet<String> {
        let (mut layouts, mut masters) = (Vec::new(), HashMap::new());
        let (mut theirs, mut themes) = (HashSet::new(), HashSet::new());
        for (agent, s) in steps {
            match s {
                SStep::Layout { before: None, after: Some(l) } if *agent => layouts.push((&l.part, &l.master)),
                SStep::Master { before: None, after: Some(m) } if *agent => _ = masters.insert(&m.part, &m.theme.0),
                _ if *agent => {}
                SStep::Theme { part, .. } => _ = themes.insert(part),
                SStep::Template { after, .. } => theirs.extend(&after.part),
                SStep::Master { before, after } => theirs.extend(before.iter().chain(after).map(|m| &m.part)),
                // One they added keeps its master.
                SStep::Layout { before, after } => theirs.extend(before.iter().chain(after).flat_map(|l| [&l.part, &l.master])),
                _ => {}
            }
        }
        theirs.extend(without.iter().filter_map(|s| s.layout.as_ref()));
        // A master they made their own keeps its layouts, for slides to go on.
        let own = |master: &String| masters.get(master).is_some_and(|theme| theirs.contains(master) || themes.contains(theme));
        let mut stay: HashSet<String> = masters.keys().filter(|m| own(m)).map(|m| m.to_string()).collect();
        for (layout, master) in layouts.into_iter().filter(|(l, m)| theirs.contains(l) || own(m)) {
            stay.insert(layout.clone());
            stay.extend(masters.contains_key(master).then(|| master.clone()));
        }
        stay
    }

    /// A copy of the deck taken back to before the agent's changes, and then with everyone else's to layouts,
    /// masters, themes and the size, for what those would be without the agent. What it added that has to stay is
    /// there as it was added.
    fn view_without(&self, steps: &[(bool, &SStep)], without: &[Slide], kept: &mut usize) -> SlidesView {
        let stay = self.staying(steps, without);
        *kept += stay.len();
        let stays = |s: &SStep| match s {
            SStep::Layout { before: None, after: Some(l) } => stay.contains(&l.part),
            SStep::Master { before: None, after: Some(m) } => stay.contains(&m.part),
            _ => false,
        };
        let mut view = SlidesView::from_document(self.doc.clone());
        view.design_revisions = vec![0; self.design_revisions.len()];
        steps.iter().rev().for_each(|(_, s)| view.apply(s, true));
        // The size it has here and the one it had then, when an agent changed that.
        let mut apart: Option<Change> = None;
        for (agent, s) in steps.iter().filter(|(_, s)| of_designs(s)) {
            if let SStep::Resize { change, .. } = s {
                apart = agent.then(|| Change { from: view.slide_size(), ..*change });
            }
            // What was made in the agent's size is resized to this one.
            let theirs = !agent || stays(s);
            let mut step = (*s).clone();
            if let Some(change) = apart.filter(|_| theirs) {
                view.resize_design_step(&mut step, change.back(), None);
            }
            let s = &step;
            match s {
                // A place for footers stays, as when a person's is undone: someone may use it by now.
                SStep::Place { layout, kind, .. } => view.place_footer(layout, kind),
                _ if !theirs => {}
                SStep::Resize { change, .. } => {
                    if let Some(step) = view.resize_to(change.to, change.fill) {
                        view.apply(&step, false);
                    }
                }
                // Of a layout both changed, theirs counts where the two can't be told apart.
                SStep::Template { after, .. } => {
                    if matches!(view.take_back(s, false), Back::Stays) && view.put_design_slide(after) {
                        *kept += 1;
                    }
                }
                SStep::Theme { part, key, after, .. } => _ = view.put_theme(part, key, after),
                SStep::Layout { before, after } => {
                    let there = |view: &SlidesView, l: &LayoutPart| view.layout_part(super::DESIGNS + view.design_index(&l.part)?);
                    let now = before.as_ref().and_then(|l| there(&view, l));
                    let master = after.as_ref().is_none_or(|l| view.design_index(&l.master).is_some());
                    if now.is_some() == before.is_some() && master {
                        let to = after.as_deref().map(|to| match &now {
                            Some(now) => LayoutPart { at: to.at, ..now.clone() },
                            None => LayoutPart { slide: None, ..to.clone() },
                        });
                        view.put_layout(now.as_ref(), to.as_ref());
                    }
                }
                SStep::Master { before, after } => {
                    let there = |view: &SlidesView, m: &MasterPart| view.master_part(super::DESIGNS + view.design_index(&m.part)?);
                    let now = before.as_ref().and_then(|m| there(&view, m));
                    if now.is_some() == before.is_some() {
                        // Those the agent deleted go with it.
                        if let Some(m) = before.as_ref().filter(|_| after.is_none()) {
                            for l in view.layouts_of(&m.part).iter().rev() {
                                view.put_layout(Some(l), None);
                            }
                        }
                        let to = after.as_deref().map(|to| match &now {
                            Some(now) => MasterPart { at: to.at, ..now.clone() },
                            None => MasterPart { slide: None, ..to.clone() },
                        });
                        view.put_master(now.as_ref(), to.as_ref());
                    }
                }
                _ => {}
            }
        }
        view.load_designs();
        view
    }

    fn templates(&self) -> impl Iterator<Item = &crate::Template> {
        crate::ppt(&self.doc).into_iter().flat_map(|p| &p.templates)
    }

    fn design_order(&self) -> Order {
        let mut order = Order::new();
        for t in self.templates() {
            match (&t.layout_type, order.last_mut()) {
                (Some(_), Some((_, list))) => list.push(t.part.clone()),
                _ => order.push((t.part.clone(), Vec::new())),
            }
        }
        order
    }

    /// Makes what a step to a layout, master or list of them starts from what there is now, as the steps before
    /// it left it: undoing this goes back to that.
    fn freshen(&self, step: &mut SStep) {
        let at = |part: &str| self.design_index(part).map(|at| super::DESIGNS + at);
        match step {
            SStep::Template { before, .. } => {
                if let Some(now) = before.part.as_deref().and_then(at).and_then(|at| self.slide(at)) {
                    *before = std::sync::Arc::new(now.clone());
                }
            }
            SStep::Layout { before: Some(before), after } => {
                let Some(now) = at(&before.part).and_then(|at| self.layout_part(at)) else { return };
                if let Some(after) = after {
                    **after = LayoutPart { at: after.at, ..now.clone() };
                }
                **before = now;
            }
            SStep::Master { before: Some(before), after } => {
                let Some(now) = at(&before.part).and_then(|at| self.master_part(at)) else { return };
                if let Some(after) = after {
                    **after = MasterPart { at: after.at, ..now.clone() };
                }
                **before = now;
            }
            _ => {}
        }
    }

    /// Notes where a layout or master that was put back is, which can be before the place it had.
    fn settle(&self, step: &mut SStep) {
        let at = |part: &str| self.design_index(part).map(|at| super::DESIGNS + at);
        match step {
            SStep::Layout { before: None, after: Some(l) } => {
                if let Some(now) = at(&l.part).and_then(|at| self.layout_part(at)) {
                    l.at = now.at;
                }
            }
            SStep::Master { before: None, after: Some(m) } => {
                if let Some(now) = at(&m.part).and_then(|at| self.master_part(at)) {
                    m.at = now.at;
                }
            }
            _ => {}
        }
    }

    /// Takes layouts, masters and themes back to what they are in `view`. The ones the agent deleted come back
    /// first, and the rest is for after the slides are changed. After a change of size, those it has are as in
    /// `view` already.
    fn designs_without(&self, view: &SlidesView, resized: bool) -> (Vec<SStep>, Vec<SStep>) {
        let (now, was) = (self.design_order(), view.design_order());
        let has = |order: &Order, p: &str| order.iter().any(|(m, list)| m == p || list.iter().any(|l| l == p));
        let (mut back, mut change, mut gone) = (Vec::new(), Vec::new(), Vec::new());
        let mut order = now.clone();
        for (at, (master, layouts)) in was.iter().enumerate() {
            if !has(&now, master) {
                let m = view.design_index(master).and_then(|i| view.master_part(super::DESIGNS + i));
                back.extend(m.map(|m| SStep::Master { before: None, after: Some(Box::new(MasterPart { slide: None, ..m })) }));
                order.insert(at.min(order.len()), (master.clone(), Vec::new()));
            }
            for l in layouts.iter().filter(|l| !has(&now, l)) {
                let l = view.design_index(l).and_then(|i| view.layout_part(super::DESIGNS + i));
                if let Some((l, (_, list))) = l.zip(order.iter_mut().find(|(m, _)| m == master)) {
                    let at = l.at.min(list.len());
                    list.insert(at, l.part.clone());
                    back.push(SStep::Layout { before: None, after: Some(Box::new(LayoutPart { at, slide: None, ..l })) });
                }
            }
        }
        let part = |v: &SlidesView, p: &str| v.design_index(p).map(|i| super::DESIGNS + i);
        for (master, layouts) in &now {
            let layouts = layouts.iter().filter(|l| !has(&was, l)).filter_map(|l| self.layout_part(part(self, l)?));
            gone.extend(layouts.map(|l| SStep::Layout { before: Some(Box::new(l)), after: None }));
            let master = part(self, master).filter(|_| !has(&was, master)).and_then(|at| self.master_part(at));
            gone.extend(master.map(|m| SStep::Master { before: Some(Box::new(m)), after: None }));
        }
        // What's on those that are in both, and their themes.
        for t in view.templates().filter(|t| has(&now, &t.part)) {
            let of = |v: &SlidesView| v.design_index(&t.part).and_then(|i| v.slide(super::DESIGNS + i)).cloned();
            if let Some((a, b)) = of(self).zip(of(view)).filter(|(a, b)| !resized && !same(a, b)) {
                change.push(SStep::Template { before: std::sync::Arc::new(a), after: std::sync::Arc::new(b) });
            }
        }
        // Two masters can have one theme.
        let mut seen = HashSet::new();
        for (master, _) in now.iter().filter(|(m, _)| has(&was, m)) {
            if self.theme_of(master).is_some_and(|theme| seen.insert(theme)) {
                change.extend(self.theme_steps(view, master));
            }
        }
        for s in back.iter().chain(&gone) {
            let SStep::Layout { before: Some(l), .. } = s else { continue };
            order.iter_mut().for_each(|(_, list)| list.retain(|p| *p != l.part));
        }
        order.retain(|(m, _)| !gone.iter().any(|s| matches!(s, SStep::Master { before: Some(g), .. } if g.part == *m)));
        // And in the order they were.
        let names = |order: &Order| order.iter().map(|(m, _)| m.clone()).collect::<Vec<_>>();
        for (master, at) in moves(names(&order), &names(&was)) {
            let find = |v: &SlidesView| v.master_part(part(v, &master)?);
            if let Some(m) = find(self).or_else(|| find(view)) {
                let to = MasterPart { at, ..m.clone() };
                gone.push(SStep::Master { before: Some(Box::new(m)), after: Some(Box::new(to)) });
            }
        }
        for (master, layouts) in order {
            let Some((_, want)) = was.iter().find(|(m, _)| *m == master) else { continue };
            for (layout, at) in moves(layouts, want) {
                let find = |v: &SlidesView| v.layout_part(part(v, &layout)?);
                if let Some(l) = find(self).or_else(|| find(view)) {
                    let to = LayoutPart { at, ..l.clone() };
                    gone.push(SStep::Layout { before: Some(Box::new(l)), after: Some(Box::new(to)) });
                }
            }
        }
        change.extend(gone);
        (back, change)
    }
}

/// The masters in order, each with its layouts.
type Order = Vec<(String, Vec<String>)>;
