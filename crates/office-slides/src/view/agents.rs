//! Undoing an agent's changes in a presentation (see `office_engine::trail`).
//!
//! The deck is followed twice from before the agent's first change: as it was, and without the
//! agent's changes. Everyone else's changes merge onto the second as two people's changes at
//! once do ([`merge_slide`]): slides by part, shapes by id. A shape a person changed after the
//! agent did stays as the person left it when the two can't be told apart.

use std::collections::BTreeMap;
use std::sync::Arc;

use office_core::model::{Paragraph, Slide};
use office_engine::collab::{self, Shared};
use office_engine::merge::{self, same};
use office_engine::trail::Undoes;
use serde_json::{json, Value};

use super::collab::merge_slide;
use super::{SStep, SlidesView};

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
        SStep::Design { .. } => {}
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
        let was = self.now.clone();
        let mut next: Vec<Slide> = was.iter().cloned().map(bare).collect();
        apply(&mut next, step, false)?;
        // Slides without a part keep the name they go by here: they stay where the step says,
        // or are found by what's on them.
        let mut free: Vec<usize> = (0..was.len()).filter(|&i| part(&was[i]).starts_with(NO_PART)).collect();
        for (i, s) in next.iter_mut().enumerate().filter(|(_, s)| s.part.is_none()) {
            let at = match step {
                SStep::Slide { .. } | SStep::SetHidden { .. } => free.iter().position(|&k| k == i),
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
        if !agent {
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

    /// Takes back the changes agents' copies `clients` made, from the relay's number `from` on,
    /// as one change of this copy's; everyone else's stay. With `dry`, only says what it would
    /// do: `{ changed, kept }`, where `kept` counts the changes of others' that kept something of
    /// the agent's.
    pub fn collab_undo(&mut self, clients: &[String], from: u64, dry: bool) -> Value {
        let trail = collab::trail_since(self, clients, from);
        let (steps, kept) = self.without(&trail).unwrap_or_default();
        let changed = steps.len();
        if changed > 0 && !dry {
            let undoes = Undoes { clients: clients.to_vec(), from };
            collab::undoing(self, Some(undoes.clone()), |v| {
                let sel = v.sel.clone();
                v.release_caret_bullet();
                for step in &steps {
                    v.apply(step, false);
                }
                v.slides_meta_ver += 1;
                v.restore(sel.clone(), &steps);
                v.record(steps, sel, None);
                v.sync_caret();
            });
            self.history.mark_undoes(undoes);
        }
        json!({ "changed": changed, "kept": kept })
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
        let mut decks = Decks { now: Vec::new(), without: Vec::new(), notes: BTreeMap::new(), named: 0, kept: 0 };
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
        let Decks { now, mut without, notes, kept, .. } = decks;
        // A deck keeps at least one slide.
        if without.is_empty() {
            without.push(Slide { frames: Vec::new(), ..now.first()?.clone() });
        }
        let mut out = Vec::new();
        if now.iter().map(part).eq(without.iter().map(part)) {
            for (index, (n, w)) in now.iter().zip(&without).enumerate() {
                if !same(n, w) {
                    let before = Box::new(self.slides().get(index)?.clone());
                    out.push(SStep::Slide { index, before, after: Box::new(bare(w.clone())) });
                }
            }
        } else {
            out.push(SStep::Deck { before: self.slides().to_vec(), after: without.iter().cloned().map(bare).collect() });
        }
        for (key, (now, was)) in notes {
            let Some(index) = without.iter().position(|s| part(s) == key) else { continue };
            if !same(&now, &was) {
                out.push(SStep::Notes { index, before: now, after: was, part: without[index].part.clone(), named: false });
            }
        }
        Some((out, kept))
    }
}
