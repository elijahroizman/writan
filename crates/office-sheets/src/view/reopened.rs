//! Taking the undo history along when the workbook is opened again from its own bytes, as it is when sharing starts
//! (see [`office_engine::reopened`]).
//!
//! Cells say the same after saving. What doesn't is what's around them: a sheet's markup, its part, and its charts
//! and pictures, which say where the file has them. So only those are followed, and a step that holds a whole sheet
//! has them as they are now.

use office_core::formats::xlsx::shapes;
use office_core::model::{Chart, Document, Origin, Sheet, SheetPicture};
use office_engine::history::{Entry, History};
use office_engine::reopened::Before;

use super::agents::{same_charts, same_origin};
use super::collab::keep_saved;
use super::{CStep, SheetSel, SheetsView};

/// The history of a workbook that's about to be opened again.
pub struct Past {
    history: History<CStep, SheetSel>,
    before: Before,
    sheets: Vec<Around>,
}

/// A sheet without its cells.
#[derive(Clone)]
struct Around {
    origin: Origin,
    charts: Vec<Chart>,
    pictures: Vec<SheetPicture>,
    part: Option<String>,
}

impl Around {
    fn of(s: &Sheet) -> Around {
        Around { origin: s.origin.clone(), charts: s.charts.clone(), pictures: s.pictures.clone(), part: s.part.clone() }
    }
}

/// A sheet as it was at some point of the history, and as that is now.
type Pair = (Around, Around);

/// The sheets like that. One that can't come back has its place, as the steps before count it.
type At = Vec<Option<Pair>>;

fn same_picture(a: &SheetPicture, b: &SheetPicture) -> bool {
    a == b && same_origin(&a.xml, &b.xml)
}

struct Reopened<'a> {
    doc: &'a mut Document,
    before: Before,
    tag: String,
}

impl Reopened<'_> {
    /// `to`, which a step made of `was`, when that's `now`. A chart the file had is gone for good once it's saved
    /// without it.
    fn charts(&self, was: &[Chart], now: &[Chart], to: &[Chart]) -> Option<Vec<Chart>> {
        let chart = |c: &Chart| {
            let is = |w: &Chart| same_charts(std::slice::from_ref(w), std::slice::from_ref(c)) && w.source == c.source;
            if let Some(i) = was.iter().position(is) {
                return now.get(i).cloned();
            }
            let like = |w: &Chart| w.source.is_some() && w.source == c.source || w.id.is_some() && w.id == c.id;
            let now = was.iter().position(like).and_then(|i| now.get(i));
            match now {
                Some(now) => Some(Chart { source: now.source.clone(), id: now.id.clone(), ..c.clone() }),
                None => c.source.is_none().then(|| c.clone()),
            }
        };
        to.iter().map(chart).collect()
    }

    fn picture(&mut self, was: Option<(&SheetPicture, &SheetPicture)>, to: &SheetPicture) -> Option<SheetPicture> {
        if let Some((was, now)) = was {
            if same_picture(was, to) {
                return Some(now.clone());
            }
            // Only moved, or the like.
            if same_origin(&was.xml, &to.xml) && was.source == to.source && was.media == to.media {
                return Some(SheetPicture { xml: now.xml.clone(), source: now.source.clone(), media: now.media.clone(), ..to.clone() });
            }
        }
        // All it says, as the file may not have it any more.
        let xml = shapes::markup(self.before.package(), to)?;
        for needs in shapes::needs(&xml) {
            let there = match office_core::formats::common::from_media_ref(&needs) {
                Some(media) => self.before.media(self.doc, &self.tag, media)? == media,
                None => shapes::needed_part(&needs).is_some_and(|part| self.before.has_same(self.doc, part)),
            };
            there.then_some(())?;
        }
        if !to.media.is_empty() {
            (self.before.media(self.doc, &self.tag, &to.media)? == to.media).then_some(())?;
        }
        Some(SheetPicture { xml: Origin::new(xml), source: None, ..to.clone() })
    }

    fn pictures(&mut self, was: &[SheetPicture], now: &[SheetPicture], to: &[SheetPicture]) -> Option<Vec<SheetPicture>> {
        let pair = |p: &SheetPicture| was.iter().position(|w| w.id == p.id && w.id != 0 || same_picture(w, p));
        to.iter().map(|p| self.picture(pair(p).and_then(|i| Some((&was[i], now.get(i)?))), p)).collect()
    }

    /// What's around a sheet's cells once `to` is made of it.
    fn around(&mut self, (was, now): &Pair, to: &Around) -> Option<Around> {
        Some(Around {
            origin: if same_origin(&was.origin, &to.origin) { now.origin.clone() } else { keep_saved(&now.origin, to.origin.clone()) },
            charts: self.charts(&was.charts, &now.charts, &to.charts)?,
            pictures: self.pictures(&was.pictures, &now.pictures, &to.pictures)?,
            part: now.part.clone(),
        })
    }

    /// Both sides of a step that holds a sheet, which is `at` now: `from` is what's there, but for what someone else changed
    /// since, and `to` what it puts back.
    fn sheet(&mut self, at: &mut Pair, from: &mut Sheet, to: &mut Sheet) -> Option<()> {
        let (made, was) = (Around::of(from), Around::of(to));
        let there = self.around(at, &made).unwrap_or_else(|| made.clone());
        let pair = (made, there);
        let now = self.around(&pair, &was)?;
        put(from, &pair.1);
        put(to, &now);
        *at = (was, now);
        Some(())
    }

    /// A sheet that comes back.
    fn back(&mut self, s: &Sheet) -> Option<(Sheet, Pair)> {
        let was = Around::of(s);
        // Its tables and the rest it names are in parts of their own, which went with it.
        let origin = s.origin.get().map(|root| {
            let mut root = root.clone();
            root.children.retain(|n| !matches!(n, office_core::xml::Node::Element(e) if super::collab::by_saving(e)));
            root
        });
        origin.as_ref().is_none_or(|root| shapes::needs(root).is_empty()).then_some(())?;
        let none = (
            Around { charts: Vec::new(), pictures: Vec::new(), ..was.clone() },
            Around { charts: Vec::new(), pictures: Vec::new(), ..was.clone() },
        );
        let mut now = self.around(&none, &was)?;
        now.origin = origin.map(Origin::new).unwrap_or_default();
        now.part = None;
        let mut out = s.clone();
        put(&mut out, &now);
        Some((out, (was, now)))
    }

    /// Changes `step` to what it is now, where the sheets are `at` the point after it, or before it for one to redo
    /// (`!done`), and moves those past it. `None` when it can't be made here.
    fn step(&mut self, at: &mut At, step: &mut CStep, done: bool) -> Option<()> {
        match step {
            CStep::SheetMeta { sheet, before_origin, after_origin, .. } => {
                let (from, to) = if done { (after_origin, before_origin) } else { (before_origin, after_origin) };
                let (was, now) = at.get_mut(*sheet)?.as_mut()?;
                let there = if same_origin(from, &was.origin) { now.origin.clone() } else { keep_saved(&now.origin, from.clone()) };
                let back = keep_saved(&now.origin, to.clone());
                (was.origin, now.origin) = (to.clone(), back.clone());
                (*from, *to) = (there, back);
            }
            CStep::Charts { sheet, before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let (was, now) = at.get_mut(*sheet)?.as_mut()?;
                let there = self.charts(&was.charts, &now.charts, from).unwrap_or_else(|| from.clone());
                let back = self.charts(from, &there, to)?;
                (was.charts, now.charts) = (to.clone(), back.clone());
                (*from, *to) = (there, back);
            }
            CStep::ChartRefs { sheet, moves } => {
                let (was, now) = at.get_mut(*sheet)?.as_mut()?;
                for m in moves {
                    m.apply(&mut was.charts, done);
                    m.apply(&mut now.charts, done);
                }
            }
            CStep::Shapes { sheet, shapes } => {
                let (was, now) = at.get_mut(*sheet)?.as_mut()?;
                for c in shapes {
                    let i = was.pictures.iter().position(|p| p.id == c.id()).filter(|i| *i < now.pictures.len());
                    let pair = i.map(|i| (was.pictures[i].clone(), now.pictures[i].clone()));
                    let old = c.end(done).cloned();
                    c.each_side(&mut |p| self.picture(pair.as_ref().map(|(was, now)| (was, now)), p))?;
                    match (i, old.zip(c.end(done).cloned())) {
                        (Some(i), Some((old, new))) => (was.pictures[i], now.pictures[i]) = (old, new),
                        (Some(i), None) => _ = (was.pictures.remove(i), now.pictures.remove(i)),
                        (None, Some((old, new))) => {
                            was.pictures.push(old);
                            now.pictures.push(new);
                        }
                        (None, None) => {}
                    }
                }
            }
            CStep::Sheet { sheet, before, after, .. } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                self.sheet(at.get_mut(*sheet)?.as_mut()?, from, to)?;
            }
            CStep::Book { before, after, .. } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                (from.len() == at.len() && to.len() == at.len()).then_some(())?;
                for ((from, to), at) in from.iter_mut().zip(to).zip(at) {
                    self.sheet(at.as_mut()?, from, to)?;
                }
            }
            CStep::InsertSheet { index, sheet } => self.came_or_went(at, *index, sheet, !done)?,
            CStep::RemoveSheet { index, sheet } => self.came_or_went(at, *index, sheet, done)?,
            CStep::MoveSheet { from, to } => {
                let (from, to) = if done { (*to, *from) } else { (*from, *to) };
                at.get(from.max(to))?;
                let s = at.remove(from);
                at.insert(to, s);
            }
            CStep::Cells { .. }
            | CStep::Rows { .. }
            | CStep::Merges { .. }
            | CStep::HideSheet { .. }
            | CStep::RenameSheet { .. }
            | CStep::Follow { .. }
            | CStep::Names { .. }
            | CStep::Results(_)
            | CStep::Part { .. }
            | CStep::Grow(_) => {}
        }
        Some(())
    }

    fn came_or_went(&mut self, at: &mut At, index: usize, sheet: &mut std::sync::Arc<Sheet>, comes: bool) -> Option<()> {
        if comes {
            at.get(..index)?;
            let (s, pair) = self.back(sheet).unzip();
            at.insert(index, pair);
            *sheet = std::sync::Arc::new(s?);
        } else {
            at.get(index)?;
            let (_, now) = at.remove(index)?;
            put(std::sync::Arc::make_mut(sheet), &now);
        }
        Some(())
    }

    fn entry(&mut self, at: &mut At, e: &mut Entry<CStep, SheetSel>, done: bool) -> bool {
        let (mut steps, mut fits) = (e.steps.clone(), true);
        for i in 0..steps.len() {
            let i = if done { steps.len() - 1 - i } else { i };
            // All of them, as those before it count on where each left the sheets.
            fits &= self.step(at, &mut steps[i], done).is_some();
        }
        if fits {
            e.steps = steps;
        }
        fits
    }
}

fn put(s: &mut Sheet, a: &Around) {
    s.origin.clone_from(&a.origin);
    s.charts.clone_from(&a.charts);
    s.pictures.clone_from(&a.pictures);
    s.part.clone_from(&a.part);
    // It isn't what the file says, so it's written.
    (s.read_as, s.read_origin) = Default::default();
}

impl SheetsView {
    /// Takes the undo history out, for this workbook opened again from the bytes it was just saved as.
    pub fn history_out(&mut self) -> Past {
        let sheets = self.sheets().iter().map(Around::of).collect();
        Past { history: self.history.take(), before: Before::of(&self.doc), sheets }
    }

    /// Goes on with the history of this workbook from before it was opened again.
    pub fn history_in(&mut self, past: Past) {
        let Past { mut history, before, sheets } = past;
        if !history.can_undo() && !history.can_redo() || sheets.len() != self.sheets().len() {
            return;
        }
        let end: At = sheets.into_iter().zip(self.sheets().iter().map(Around::of)).map(Some).collect();
        let tag = self.replica.as_ref().map_or_else(|| "new".to_string(), |r| r.tag());
        let mut here = Reopened { doc: &mut self.doc, before, tag };
        let (mut at, mut undoing) = (end.clone(), true);
        history.from_here(|e, done| {
            if undoing && !done {
                (at, undoing) = (end.clone(), false);
            }
            here.entry(&mut at, e, done)
        });
        let added = here.before.added();
        if let Some(r) = &mut self.replica {
            r.hold(added);
        }
        history.others_changed();
        self.history = history;
        self.saved = self.history.version();
    }
}
