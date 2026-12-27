//! Undoing an agent's changes in a presentation (see `office_engine::trail`).
//!
//! The deck is followed twice from before the agent's first change: as it was, and without the
//! agent's changes. Everyone else's changes merge onto the second as two people's changes at
//! once do ([`merge_slide`]): slides by part, shapes by id. A shape a person changed after the
//! agent did stays as the person left it when the two can't be told apart.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use office_core::model::{Paragraph, Slide};
use office_engine::collab::{self, Shared};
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
    designs: Designs,
}

/// What happened to layouts, masters and themes, in the size the deck has at that point.
#[derive(Default)]
struct Designs {
    /// Those that changed, by part: now, and without the agent's changes.
    slides: BTreeMap<String, (Slide, Slide)>,
    /// A theme's colors and fonts that changed, by its part and which: now, and without the agent's changes.
    themes: BTreeMap<(String, String), (String, String)>,
    /// The layouts and masters the agent added, moved or deleted.
    lists: BTreeMap<String, Listed>,
    deletions: usize,
    /// The ones someone else changed.
    theirs: HashSet<String>,
    kept: usize,
}

/// A layout or master as a change to the list of them has it.
#[derive(Clone)]
enum Part {
    Layout(Box<LayoutPart>),
    Master(Box<MasterPart>),
}

/// What became of a layout or master in the list.
struct Listed {
    /// As it was before the agent's first change to it, if it was there.
    start: Option<Part>,
    /// As it was when the agent deleted it, and how many deletions came before.
    deleted: Option<(usize, Part)>,
}

impl Part {
    fn name(&self) -> &str {
        match self {
            Part::Layout(l) => &l.part,
            Part::Master(m) => &m.part,
        }
    }

    /// The step from `before` to `after`.
    fn step(before: Option<Part>, after: Option<Part>) -> Option<SStep> {
        Some(match (before, after) {
            (Some(Part::Layout(b)), Some(Part::Layout(a))) => SStep::Layout { before: Some(b), after: Some(a) },
            (Some(Part::Layout(b)), None) => SStep::Layout { before: Some(b), after: None },
            (None, Some(Part::Layout(a))) => SStep::Layout { before: None, after: Some(a) },
            (Some(Part::Master(b)), Some(Part::Master(a))) => SStep::Master { before: Some(b), after: Some(a) },
            (Some(Part::Master(b)), None) => SStep::Master { before: Some(b), after: None },
            (None, Some(Part::Master(a))) => SStep::Master { before: None, after: Some(a) },
            _ => return None,
        })
    }

    fn resize(&mut self, change: Change, exact: Option<(&Deck, &Deck)>) {
        let (part, xml, slide) = match self {
            Part::Layout(l) => (&l.part, &mut l.xml, &mut l.slide),
            Part::Master(m) => (&m.part, &mut m.xml, &mut m.slide),
        };
        *xml = Arc::new(change.older_template(part, xml, exact));
        *slide = None;
    }
}

impl Designs {
    fn step(&mut self, step: &SStep, agent: bool) {
        match step {
            SStep::Template { before, after } => {
                let Some(part) = after.part.clone() else { return };
                let (now, without) = self.slides.entry(part.clone()).or_insert_with(|| ((**before).clone(), (**before).clone()));
                if !agent {
                    self.theirs.insert(part);
                    *without = merge_slide(before, without, after, false).unwrap_or_else(|| {
                        self.kept += 1;
                        (**after).clone()
                    });
                }
                *now = (**after).clone();
            }
            SStep::Theme { part, key, before, after } => {
                let key = (part.clone(), key.clone());
                let (now, without) = self.themes.entry(key).or_insert_with(|| (before.clone(), before.clone()));
                now.clone_from(after);
                if !agent {
                    without.clone_from(after);
                }
            }
            SStep::Layout { before, after } => self.list(before.clone().map(Part::Layout), after.clone().map(Part::Layout), agent),
            SStep::Master { before, after } => self.list(before.clone().map(Part::Master), after.clone().map(Part::Master), agent),
            _ => {}
        }
    }

    fn list(&mut self, before: Option<Part>, after: Option<Part>, agent: bool) {
        if !agent {
            // One they added keeps its master.
            for p in before.iter().chain(&after) {
                self.theirs.insert(p.name().to_string());
                if let Part::Layout(l) = p {
                    self.theirs.insert(l.master.clone());
                }
            }
            return;
        }
        let Some(name) = before.as_ref().or(after.as_ref()).map(|p| p.name().to_string()) else { return };
        self.deletions += usize::from(after.is_none());
        let deletions = self.deletions;
        let listed = self.lists.entry(name).or_insert_with(|| Listed { start: before.clone(), deleted: None });
        listed.deleted = before.filter(|_| after.is_none()).map(|p| (deletions, p));
    }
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
                    // Worked out from how it was; this is what the others have.
                    if let SStep::Template { before, .. } = step {
                        let at = before.part.as_deref().and_then(|p| v.design_index(p));
                        if let Some(now) = at.and_then(|at| v.slide(super::DESIGNS + at)) {
                            **before = now.clone();
                        }
                    }
                    v.apply(step, false);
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
    fn without(&mut self, trail: &[(bool, Arc<Vec<SStep>>)]) -> Option<(Vec<SStep>, usize)> {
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
            designs: Designs::default(),
        };
        for mut s in start {
            if s.part.is_none() {
                s.part = decks.name();
            }
            decks.now.push(s);
        }
        decks.without = decks.now.clone();
        let package = self.doc.package.clone();
        self.put_gone_designs(steps.iter().map(|(_, s)| *s));
        for (agent, s) in &steps {
            if let SStep::Resize { change, before, after, exact } = s {
                self.resize_designs(&mut decks.designs, *change, exact.then_some((&**before, &**after)));
            }
            decks.designs.step(s, *agent);
            if decks.step(s, *agent).is_none() {
                self.doc.package = package;
                return None;
            }
        }
        let Decks { mut now, mut without, notes, mut kept, size, settings, sections, added, mut designs, .. } = decks;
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
        let mut out = Vec::new();
        // The size first, and then what's still different.
        let mut live = self.slides().to_vec();
        if let Some((change, was, made)) = size.filter(|(change, ..)| change.from != change.to) {
            let step = self.size_without(change, &was, &made, &without);
            if let SStep::Resize { after, .. } = &step {
                live = after.slides.clone();
                now.iter_mut().zip(&live).for_each(|(n, s)| *n = Slide { part: n.part.take(), ..s.clone() });
            }
            if let SStep::Resize { change, before, after, .. } = &step {
                self.resize_designs(&mut designs, *change, Some((&**before, &**after)));
            }
            out.push(step);
        }
        self.doc.package = package;
        // Layouts come back before the slides that go on them again, and go once none is.
        kept += designs.kept;
        let rest = self.designs_without(designs, &without, &mut out, &mut kept);
        if now.iter().map(part).eq(without.iter().map(part)) {
            for (index, (n, w)) in now.iter().zip(&without).enumerate() {
                let w = Slide { section: n.section.clone(), ..w.clone() };
                if !same(n, &w) {
                    let before = Box::new(live.get(index)?.clone());
                    out.push(SStep::Slide { index, before, after: Box::new(bare(w)) });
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
        out.extend(rest);
        Some((out, kept))
    }

    fn resize_designs(&mut self, designs: &mut Designs, change: Change, exact: Option<(&Deck, &Deck)>) {
        for s in designs.slides.values_mut().flat_map(|(now, was)| [now, was]) {
            if let Some(new) = self.resized_design(s, change, exact) {
                *s = new;
            }
        }
        for l in designs.lists.values_mut() {
            l.start.iter_mut().chain(l.deleted.as_mut().map(|(_, p)| p)).for_each(|p| p.resize(change, exact));
        }
    }

    /// Takes back what an agent did to layouts, masters and themes, for the slides to be as `without`. The ones
    /// it deleted come back first (`out`), and the rest is for after the slides are changed. What someone else
    /// changed or uses since stays.
    fn designs_without(&self, designs: Designs, without: &[Slide], out: &mut Vec<SStep>, kept: &mut usize) -> Vec<SStep> {
        let used = |p: &str| designs.theirs.contains(p) || without.iter().any(|s| s.layout.as_deref() == Some(p));
        let (mut back, mut moved, mut gone) = (Vec::new(), Vec::new(), Vec::new());
        // Layouts first: one that stays keeps its master.
        let mut stays: HashSet<String> = HashSet::new();
        let (layouts, masters): (Vec<_>, Vec<_>) = designs
            .lists
            .into_iter()
            .partition(|(part, _)| self.design_index(part).is_some_and(|at| self.layout_part(super::DESIGNS + at).is_some()));
        for (name, Listed { start, deleted }) in layouts.into_iter().chain(masters) {
            let at = self.design_index(&name).map(|at| super::DESIGNS + at);
            let now = at.and_then(|at| {
                let master = || self.master_part(at).map(|m| Part::Master(Box::new(m)));
                self.layout_part(at).map(|l| Part::Layout(Box::new(l))).or_else(master)
            });
            match (start, now, deleted) {
                // Added.
                (None, Some(now), _) => {
                    if used(&name) || stays.contains(&name) {
                        *kept += 1;
                        if let Part::Layout(l) = &now {
                            stays.insert(l.master.clone());
                        }
                    } else {
                        gone.push((matches!(now, Part::Master(_)), name, now));
                    }
                }
                // Deleted, last to first, and a master before its layouts.
                (Some(_), None, Some((order, was))) => back.push((matches!(was, Part::Layout(_)), std::cmp::Reverse(order), name, was)),
                (Some(start), Some(now), _) => {
                    let to = match (&start, now.clone()) {
                        (Part::Layout(s), Part::Layout(l)) if s.at != l.at => Some(Part::Layout(Box::new(LayoutPart { at: s.at, ..*l }))),
                        (Part::Master(s), Part::Master(m)) if s.at != m.at => Some(Part::Master(Box::new(MasterPart { at: s.at, ..*m }))),
                        _ => None,
                    };
                    moved.extend(to.and_then(|to| Part::step(Some(now), Some(to))));
                }
                _ => {}
            }
        }
        back.sort_by_key(|(layout, order, ..)| (*layout, *order));
        gone.sort_by_key(|(master, ..)| *master);
        let there = |p: &str| (self.design_index(p).is_some() || back.iter().any(|b| b.2 == p)) && !gone.iter().any(|g| g.1 == p);
        let mut rest = Vec::new();
        for (_, (now, was)) in designs.slides.into_iter().filter(|(part, (now, was))| there(part) && !same(now, was)) {
            rest.push(SStep::Template { before: Box::new(now), after: Box::new(was) });
        }
        let pkg = self.doc.package.as_ref();
        let restored = |t: &str| back.iter().any(|(.., p)| matches!(p, Part::Master(m) if m.theme.0 == t));
        for ((part, key), (now, was)) in designs.themes {
            if now != was && (pkg.is_some_and(|p| p.has(&part)) || restored(&part)) {
                rest.push(SStep::Theme { part, key, before: now, after: was });
            }
        }
        rest.extend(moved);
        rest.extend(gone.into_iter().filter_map(|(.., now)| Part::step(Some(now), None)));
        out.extend(back.into_iter().filter_map(|(.., was)| Part::step(None, Some(was))));
        rest
    }
}
