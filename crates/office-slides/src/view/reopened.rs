//! Taking the undo history along when the presentation is opened again from its own bytes, as it is when sharing
//! starts (see [`office_engine::reopened`]).
//!
//! While sharing, slides are found by their part, and adding, deleting or moving them is a step with the whole list
//! ([`SStep::Deck`]). The steps made before that say where slides were, so this goes through the list from the last
//! change back, and says for each what it did in those terms.

use std::collections::HashMap;
use std::sync::Arc;

use office_core::model::{Document, Frame, FrameContent, Paragraph, Slide};
use office_engine::history::{Entry, History};
use office_engine::merge::same;
use office_engine::reopened::{onto, Before, Here};

use super::commands::same_origins;
use super::designs::Rels;
use super::{SStep, Sel, SlidesView};

type Notes = Vec<Paragraph>;

/// The history of a presentation that's about to be opened again.
pub struct Past {
    history: History<SStep, Sel>,
    before: Before,
    slides: Vec<Slide>,
    designs: Vec<Slide>,
    /// By slide part, those of deleted slides too.
    notes: HashMap<String, Notes>,
}

/// A thing as it was at some point of the history, and as that is now.
type Pair<T> = (Arc<T>, Arc<T>);

/// A slide like that. One that can't come back has its place, as the steps before count it.
type Spot = (Arc<Slide>, Option<Arc<Slide>>);

/// The presentation at some point of the history.
#[derive(Clone)]
struct At {
    slides: Vec<Spot>,
    /// By the part the slide has now.
    notes: HashMap<String, Pair<Notes>>,
    designs: HashMap<String, Pair<Slide>>,
}

/// Whether two frames are the same, without reading their markup.
fn as_is(a: &Frame, b: &Frame) -> bool {
    a == b && a.origin.id() == b.origin.id() && same_origins(std::slice::from_ref(a), std::slice::from_ref(b))
}

fn same_slide(a: &Slide, b: &Slide) -> bool {
    if std::ptr::eq(a, b) {
        return true;
    }
    // Which section it's in is a change of its own.
    let alone = |s: &Slide| Slide { section: None, ..bare(s) };
    let (x, y) = (alone(a), alone(b));
    a.part == b.part
        && a.frames.len() == b.frames.len()
        && (x == y && a.origin.id() == b.origin.id() || same(&x, &y))
        && a.frames.iter().zip(&b.frames).all(|(a, b)| as_is(a, b) || same(a, b))
}

/// A slide without its frames, which aren't copied for it.
fn bare(s: &Slide) -> Slide {
    Slide {
        frames: Vec::new(),
        name: s.name.clone(),
        hidden: s.hidden,
        part: s.part.clone(),
        relationship_source: s.relationship_source.clone(),
        layout: s.layout.clone(),
        section: s.section.clone(),
        origin: s.origin.clone(),
        read_as: s.read_as,
    }
}

/// Whether the charts copied slides show by their part are in `doc`.
fn has_charts(doc: &Document, frames: &[Frame]) -> bool {
    frames.iter().all(|f| match &f.content {
        FrameContent::Raw { chart_part: Some(part), .. } => doc.package.as_ref().is_some_and(|p| p.has(part)),
        FrameContent::Group { frames } => has_charts(doc, frames),
        _ => true,
    })
}

/// A slide of a list: what one that's there becomes, or one that comes back.
type Listed<'a> = Result<(Spot, Slide), &'a Slide>;

impl At {
    fn keep<'a>(&self) -> Vec<Listed<'a>> {
        self.slides.iter().map(|pair| Ok((pair.clone(), (*pair.0).clone()))).collect()
    }

    fn now(&self) -> Vec<Slide> {
        self.slides.iter().filter_map(|(_, now)| Some((**now.as_ref()?).clone())).collect()
    }

    /// Where the slide is that a step made at `index` changed.
    fn find(&self, part: Option<&str>, index: usize) -> Option<usize> {
        match part {
            Some(part) => self.slides.iter().position(|(was, _)| was.part.as_deref() == Some(part)),
            None => Some(index).filter(|i| self.slides.get(*i).is_some_and(|(was, _)| was.part.is_none())),
        }
    }

    /// Where that slide is in the list now.
    fn place(&self, i: usize) -> usize {
        self.slides[..i].iter().filter(|(_, now)| now.is_some()).count()
    }

    fn pair(&self, i: usize) -> Option<Pair<Slide>> {
        let (was, now) = self.slides.get(i)?;
        Some((was.clone(), now.clone()?))
    }
}

struct Reopened<'a> {
    doc: &'a mut Document,
    before: Before,
    tag: String,
    /// What the names of new slides' parts are made from, while shared, and those given so far.
    seed: Option<String>,
    given: Vec<String>,
    notes: HashMap<String, Notes>,
    /// Notes of slides that came back in the step gone through, which the file hasn't got either.
    came: Vec<(usize, String, Notes)>,
}

impl Reopened<'_> {
    /// `to`, which a step made of `was`, when that's `now`. Without those it's a slide that comes back.
    fn slide(&mut self, was: Option<(&Slide, &Slide)>, to: &Slide) -> Option<Slide> {
        let old = to.relationship_part().unwrap_or_default();
        let new = was.and_then(|(_, now)| now.relationship_part()).unwrap_or(old).to_string();
        // A frame at a time: most steps leave all but one alone, and reading what's in the others takes long.
        let mut frames = Vec::with_capacity(to.frames.len());
        for f in &to.frames {
            let of = |s: &Slide| s.frames.iter().position(|x| x.id == f.id);
            let pair = was.and_then(|(was, now)| Some((&was.frames[of(was)?], &now.frames[of(now)?])));
            frames.push(match pair {
                Some((was, now)) if as_is(was, f) => now.clone(),
                _ => {
                    let made = self.onto(pair, f, (old, &new))?;
                    has_charts(self.doc, std::slice::from_ref(&made)).then_some(made)?
                }
            });
        }
        let to = bare(to);
        let rest = was.map(|(was, now)| (bare(was), bare(now)));
        let mut out = match &rest {
            Some((was, now)) if *was == to && was.origin.id() == to.origin.id() => now.clone(),
            rest => self.onto(rest.as_ref().map(|(was, now)| (was, now)), &to, (old, &new))?,
        };
        if let Some((_, now)) = was {
            (out.part, out.relationship_source) = (now.part.clone(), now.relationship_source.clone());
        }
        out.frames = frames;
        Some(out)
    }

    fn onto<T: serde::Serialize + serde::de::DeserializeOwned>(&mut self, was: Option<(&T, &T)>, to: &T, part: (&str, &str)) -> Option<T> {
        onto(was, to, Here { before: &mut self.before, doc: self.doc, tag: &self.tag, part, there: &|_, _| true })
    }

    /// Whether the parts a layout or master points at are in the file.
    fn has(&self, rels: &Rels) -> bool {
        let pkg = self.doc.package.as_ref();
        rels.iter().all(|(.., target, external)| *external || pkg.is_some_and(|p| p.has(target)))
    }

    fn back(&mut self, at: &At, s: &Slide) -> Option<Slide> {
        let mut out = self.slide(None, s)?;
        let pkg = self.doc.package.as_ref();
        let taken = |part: &String| {
            at.slides.iter().flat_map(|(_, now)| now).any(|now| now.part.as_ref() == Some(part)) || pkg.is_some_and(|p| p.has(part))
        };
        if out.part.as_ref().is_none_or(taken) {
            let part = crate::free_part_in(self.doc, &self.given, self.seed.as_deref());
            self.given.push(part.clone());
            out.part = Some(part);
        }
        out.relationship_source.take_if(|part| !pkg.is_some_and(|p| p.has(part)));
        // It isn't in the file as it says.
        out.read_as = Default::default();
        Some(out)
    }

    /// `from`, which a step made or started from, as it is now: what someone changed since, in `at`, is theirs.
    fn there(&mut self, at: Option<&Pair<Slide>>, from: &Slide) -> Slide {
        if let Some((_, now)) = at.filter(|(was, _)| std::ptr::eq(&**was, from)) {
            return (**now).clone();
        }
        let now = at.and_then(|(was, now)| self.slide(Some((&**was, &**now)), from));
        now.unwrap_or_else(|| Slide { part: at.map_or(&from.part, |(_, now)| &now.part).clone(), ..from.clone() })
    }

    /// The step from `before`, as it is now, to the slides `to`, each of which one that's there (at its place) becomes or
    /// that come back.
    fn list(&mut self, at: &mut At, before: Vec<Slide>, to: Vec<Listed>) -> Option<SStep> {
        let mut slides: Vec<Spot> = Vec::with_capacity(to.len());
        let mut fits = true;
        for s in to {
            slides.push(match s {
                Ok(((was, None), s)) => (if s.part == was.part { Arc::new(s) } else { was }, None),
                Ok(((was, Some(now)), s)) => {
                    let new = if same_slide(&s, &was) { Some(now) } else { self.slide(Some((&*was, &*now)), &s).map(Arc::new) };
                    fits &= new.is_some();
                    (Arc::new(s), new)
                }
                Err(s) => {
                    let now = self.back(at, s);
                    fits &= now.is_some();
                    let notes = s.part.as_ref().and_then(|p| self.notes.get(p)).filter(|n| !n.is_empty());
                    if let Some((notes, part)) = notes.cloned().zip(now.as_ref().and_then(|now| now.part.clone())) {
                        at.notes.insert(part.clone(), (Arc::new(notes.clone()), Arc::new(notes.clone())));
                        let index = slides.iter().filter(|(_, now)| now.is_some()).count();
                        self.came.push((index, part, notes));
                    }
                    (Arc::new(s.clone()), now.map(Arc::new))
                }
            });
        }
        at.slides = slides;
        fits.then(|| SStep::Deck { before, after: at.now() })
    }

    /// For a step between two lists of slides: `from` as it is now, and `to` for [`Self::list`].
    fn lists<'a>(&mut self, at: &At, from: &[Slide], to: &'a [Slide]) -> (Vec<Slide>, Vec<Listed<'a>>) {
        let same = from.len() == at.slides.len();
        let place = |i: usize, s: &Slide| at.find(s.part.as_deref(), if same { i } else { usize::MAX }).map(|i| at.slides[i].clone());
        // One that can't come back isn't there, in what was before it either.
        let here: Vec<Option<Slide>> = from
            .iter()
            .enumerate()
            .map(|(i, s)| match place(i, s) {
                Some((_, None)) => None,
                Some((was, Some(now))) => Some(self.there(Some(&(was, now)), s)),
                None => Some(self.there(None, s)),
            })
            .collect();
        let list = to.iter().enumerate().map(|(i, s)| {
            let of = match s.part {
                Some(_) => from.iter().position(|f| f.part == s.part),
                // Nobody else was there yet, so it's where it was.
                None => Some(i).filter(|i| from.len() == to.len() && from[*i].part.is_none()),
            };
            match of {
                Some(k) => Ok(((Arc::new(from[k].clone()), here[k].clone().map(Arc::new)), s.clone())),
                None => Err(s),
            }
        });
        let list = list.collect();
        (here.into_iter().flatten().collect(), list)
    }

    /// `step` as it is now, for the presentation `at` the point after it, or before it for one to redo (`!done`), and moves
    /// that past it. `None` when it can't be made here. The steps are in the order they were made.
    fn step(&mut self, at: &mut At, step: &SStep, done: bool) -> Option<Vec<SStep>> {
        // `from` what's there, `to` what undoing or redoing makes of it.
        let turn = |s: SStep| if done { s.inverse() } else { s };
        let slide = |index: usize, from: Arc<Slide>, to: Arc<Slide>| {
            let (before, after) = if done { (to, from) } else { (from, to) };
            SStep::Slide { index, before, after }
        };
        self.came.clear();
        let now = match step {
            SStep::Slide { index, before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let i = at.find(from.part.as_deref(), *index)?;
                let pair = at.pair(i);
                at.slides[i].0 = to.clone();
                let there = self.there(Some(&pair?), from);
                let new = Arc::new(self.slide(Some((&**from, &there)), to)?);
                at.slides[i].1 = Some(new.clone());
                slide(at.place(i), Arc::new(there), new)
            }
            SStep::InsertSlides { at: index, slides } => {
                let (here, mut list) = (at.now(), at.keep());
                if done {
                    let there = at.slides.get(*index..index + slides.len())?;
                    there.iter().zip(slides).all(|((was, _), s)| was.part == s.part).then_some(())?;
                    list.drain(*index..index + slides.len());
                } else {
                    list.get(..*index)?;
                    list.splice(*index..*index, slides.iter().map(Err));
                }
                turn(self.list(at, here, list)?)
            }
            SStep::RemoveSlides { removed, fallback } => {
                let (here, mut list) = (at.now(), at.keep());
                if done {
                    if fallback.is_some() {
                        list.pop();
                    }
                    for (i, s) in removed {
                        list.insert((*i).min(list.len()), Err(s));
                    }
                } else {
                    for (i, _) in removed.iter().rev() {
                        list.get(*i)?;
                        _ = list.remove(*i);
                    }
                    list.extend(fallback.as_deref().map(Err));
                }
                turn(self.list(at, here, list)?)
            }
            SStep::MoveSlide { from, to } => {
                let (from, to) = if done { (*to, *from) } else { (*from, *to) };
                let (here, mut list) = (at.now(), at.keep());
                list.get(from.max(to))?;
                let s = list.remove(from);
                list.insert(to, s);
                turn(self.list(at, here, list)?)
            }
            SStep::SetHidden { changes } => {
                let mut steps = Vec::new();
                for (i, before, after) in changes {
                    let (was, now) = at.slides.get_mut(*i)?;
                    let hidden = if done { *before } else { *after };
                    Arc::make_mut(was).hidden = hidden;
                    let Some(now) = now else { continue };
                    let from = now.clone();
                    Arc::make_mut(now).hidden = hidden;
                    let now = now.clone();
                    steps.push(slide(at.place(*i), from, now));
                }
                return Some(steps);
            }
            SStep::Deck { before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let (here, list) = self.lists(at, from, to);
                turn(self.list(at, here, list)?)
            }
            SStep::Resize { change, before, after, exact } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let (here, list) = self.lists(at, &from.slides, &to.slides);
                let SStep::Deck { before: here, after: there } = self.list(at, here, list)? else { return None };
                let (from, to) = (from.with_slides(here), to.with_slides(there));
                let (before, after) = if done { (to, from) } else { (from, to) };
                SStep::Resize { change: *change, before: Arc::new(before), after: Arc::new(after), exact: *exact }
            }
            SStep::Notes { index, before, after, part, named } => {
                let i = part.as_deref().and_then(|p| at.find(Some(p), 0)).or_else(|| at.find(None, *index))?;
                let index = at.place(i);
                let (was, now) = &mut at.slides[i];
                if *named {
                    Arc::make_mut(was).part = if done { None } else { part.clone() };
                }
                let part = now.as_ref()?.part.clone()?;
                let (from, to) = if done { (after, before) } else { (before, after) };
                let pair = at.notes.get(&part).cloned();
                let mut of = |was: Option<(&Notes, &Notes)>, to: &Notes| {
                    onto(
                        was,
                        to,
                        Here { before: &mut self.before, doc: self.doc, tag: &self.tag, part: (&part, &part), there: &|_, _| true },
                    )
                };
                let there = pair.and_then(|(was, now)| of(Some((&*was, &*now)), from)).unwrap_or_else(|| from.clone());
                let new = of(Some((from, &there)), to)?;
                at.notes.insert(part.clone(), (Arc::new(to.clone()), Arc::new(new.clone())));
                turn(SStep::Notes { index, before: there, after: new, part: Some(part), named: false })
            }
            SStep::Sections { before, after, slides } => {
                let mut moved = Vec::with_capacity(slides.len());
                for (index, part, was, now) in slides {
                    let i = at.find(part.as_deref(), *index)?;
                    let section = if done { was } else { now };
                    let place = at.place(i);
                    let slot = &mut at.slides[i];
                    Arc::make_mut(&mut slot.0).section.clone_from(section);
                    let Some(slide) = &mut slot.1 else { continue };
                    Arc::make_mut(slide).section.clone_from(section);
                    moved.push((place, slide.part.clone(), was.clone(), now.clone()));
                }
                SStep::Sections { before: before.clone(), after: after.clone(), slides: moved }
            }
            SStep::Template { before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let part = from.part.clone()?;
                let there = self.there(at.designs.get(&part), from);
                let new = Arc::new(self.slide(Some((&**from, &there)), to)?);
                at.designs.insert(part, (to.clone(), new.clone()));
                turn(SStep::Template { before: Arc::new(there), after: new })
            }
            // What it brings back points at parts the file may not have any more.
            SStep::Layout { before, after } => {
                let to = if done { before } else { after };
                to.as_ref().is_none_or(|l| self.has(&l.rels)).then_some(())?;
                step.clone()
            }
            SStep::Master { before, after } => {
                let to = if done { before } else { after };
                to.as_ref().is_none_or(|m| self.has(&m.rels) && self.has(&m.theme.2)).then_some(())?;
                step.clone()
            }
            // The parts of another theme can't go to the others.
            SStep::Design { .. } => return None,
            SStep::Place { .. } | SStep::Theme { .. } | SStep::Setting { .. } => step.clone(),
        };
        let mut steps = vec![now];
        for (index, part, notes) in std::mem::take(&mut self.came) {
            steps.push(turn(SStep::Notes { index, before: Vec::new(), after: notes, part: Some(part), named: false }));
        }
        if done {
            steps.reverse();
        }
        Some(steps)
    }

    fn entry(&mut self, at: &mut At, e: &mut Entry<SStep, Sel>, done: bool) -> bool {
        let (mut steps, mut fits) = (Vec::with_capacity(e.steps.len()), true);
        for i in 0..e.steps.len() {
            let i = if done { e.steps.len() - 1 - i } else { i };
            // All of them, as those before it count on where each left the slides.
            match self.step(at, &e.steps[i], done) {
                Some(mut made) => {
                    if done {
                        made.reverse();
                    }
                    steps.extend(made);
                }
                None => fits = false,
            }
        }
        if fits {
            if done {
                steps.reverse();
            }
            e.steps = steps;
        }
        fits
    }
}

impl SlidesView {
    /// Takes the undo history out, for this presentation opened again from the bytes it was just saved as.
    pub fn history_out(&mut self) -> Past {
        let history = self.history.take();
        let any = history.can_undo() || history.can_redo();
        let ppt = crate::ppt(&self.doc).filter(|_| any);
        Past {
            before: Before::of(&self.doc),
            slides: if any { self.slides().to_vec() } else { Vec::new() },
            designs: ppt.map(|p| p.designs.clone()).unwrap_or_default(),
            notes: ppt.map(|p| p.notes.iter().cloned().collect()).unwrap_or_default(),
            history,
        }
    }

    /// Goes on with the history of this presentation from before it was opened again.
    pub fn history_in(&mut self, past: Past) {
        let Past { mut history, before, slides, designs, notes } = past;
        if !history.can_undo() && !history.can_redo() || slides.len() != self.slides().len() {
            return;
        }
        if !designs.is_empty() {
            self.load_designs();
        }
        let pair = |was: &Slide, now: &Slide| (Arc::new(was.clone()), Arc::new(now.clone()));
        let here = crate::ppt(&self.doc).map(|p| p.designs.as_slice()).unwrap_or_default();
        let design = |was: &Slide| Some((was.part.clone()?, pair(was, here.iter().find(|s| s.part == was.part)?)));
        let noted = |(i, was): (usize, &Slide)| {
            let was = was.part.as_ref().and_then(|p| notes.get(p)).cloned().unwrap_or_default();
            Some((self.slides()[i].part.clone()?, (Arc::new(was), Arc::new(crate::notes(&self.doc, i)))))
        };
        let end = At {
            slides: slides.iter().zip(self.slides()).map(|(was, now)| (Arc::new(was.clone()), Some(Arc::new(now.clone())))).collect(),
            notes: slides.iter().enumerate().filter_map(noted).collect(),
            designs: designs.iter().filter_map(design).collect(),
        };
        let tag = self.replica.as_ref().map_or_else(|| "new".to_string(), |r| r.tag());
        let seed = self.new_part_seed();
        let mut here = Reopened { doc: &mut self.doc, before, tag, seed, given: Vec::new(), notes, came: Vec::new() };
        let (mut at, mut undoing) = (end.clone(), true);
        history.from_here(|e, done| {
            if undoing && !done {
                (at, undoing) = (end.clone(), false);
            }
            here.entry(&mut at, e, done)
        });
        let Reopened { before, .. } = here;
        if let Some(r) = &mut self.replica {
            r.hold(before.added());
        }
        history.others_changed();
        self.history = history;
        self.saved = self.history.version();
    }
}
