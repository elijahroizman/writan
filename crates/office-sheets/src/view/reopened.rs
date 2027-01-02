//! Taking the undo history along when the workbook is opened again from its own bytes, as it is when sharing starts
//! (see [`office_engine::reopened`]).
//!
//! Cells say the same after saving. What doesn't is what's around them: a sheet's markup, its part, and its charts
//! and pictures, which say where the file has them. So only those are followed, and a step that holds a whole sheet
//! has them as they are now.

use office_core::formats::xlsx::shapes;
use office_core::model::{Chart, ChartSource, Document, Origin, Sheet, SheetPicture};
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

    /// Both sides of a step that holds a sheet, which is `at` now: `from` is what's there, but for what someone else changed
    /// since, and `to` what it puts back. Whether it can.
    fn sheet(&mut self, (was, now): &mut Pair, from: &mut Sheet, to: &mut Sheet) -> bool {
        let mut fits = charts_past((&mut was.charts, &mut now.charts), &mut from.charts, &mut to.charts);
        let there = self.pictures(&was.pictures, &now.pictures, &from.pictures).unwrap_or_else(|| from.pictures.clone());
        match self.pictures(&from.pictures, &there, &to.pictures) {
            Some(back) => {
                was.pictures = std::mem::replace(&mut to.pictures, back.clone());
                now.pictures = back;
            }
            None => fits = false,
        }
        from.pictures = there;
        origins_past((&mut was.origin, &mut now.origin), &mut from.origin, &mut to.origin);
        for s in [from, to] {
            s.part.clone_from(&now.part);
            as_new(s);
        }
        fits
    }

    /// A sheet that comes back.
    fn back(&mut self, s: &Sheet) -> Option<(Sheet, Pair)> {
        // Its tables and the rest it names are in parts of their own, which went with it, as the file's charts did.
        let origin = s.origin.get().map(|root| {
            let mut root = root.clone();
            root.children.retain(|n| !matches!(n, office_core::xml::Node::Element(e) if super::collab::by_saving(e)));
            root
        });
        let whole = origin.as_ref().is_none_or(|root| shapes::needs(root).is_empty()) && s.charts.iter().all(|c| c.source.is_none());
        whole.then_some(())?;
        let mut out = s.clone();
        out.pictures = self.pictures(&[], &[], &s.pictures)?;
        out.origin = origin.map(Origin::new).unwrap_or_default();
        out.part = None;
        as_new(&mut out);
        let now = Around::of(&out);
        Some((out, (Around::of(s), now)))
    }

    /// Changes `step` to what it is now, where the sheets are `at` the point after it, or before it for one to redo
    /// (`!done`), and moves those past it. `None` when it can't be made here.
    fn step(&mut self, at: &mut At, step: &mut CStep, done: bool) -> Option<()> {
        match step {
            CStep::SheetMeta { sheet, before_origin, after_origin, .. } => {
                let (from, to) = if done { (after_origin, before_origin) } else { (before_origin, after_origin) };
                let (was, now) = at.get_mut(*sheet)?.as_mut()?;
                origins_past((&mut was.origin, &mut now.origin), from, to);
            }
            CStep::Charts { sheet, before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let (was, now) = at.get_mut(*sheet)?.as_mut()?;
                charts_past((&mut was.charts, &mut now.charts), from, to).then_some(())?;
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
                self.sheet(at.get_mut(*sheet)?.as_mut()?, from, to).then_some(())?;
            }
            CStep::Book { before, after, .. } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                (from.len() == at.len() && to.len() == at.len()).then_some(())?;
                let mut fits = true;
                for ((from, to), at) in from.iter_mut().zip(to).zip(at) {
                    fits &= at.as_mut().is_some_and(|at| self.sheet(at, from, to));
                }
                fits.then_some(())?;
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
            let s = std::sync::Arc::make_mut(sheet);
            Around { origin: s.origin, charts: s.charts, pictures: s.pictures, part: s.part } = now;
            as_new(s);
        }
        Some(())
    }

    fn entry(&mut self, at: &mut At, e: &mut Entry<CStep, SheetSel>, done: bool) -> bool {
        let mut fits = true;
        for i in 0..e.steps.len() {
            let i = if done { e.steps.len() - 1 - i } else { i };
            // All of them, as those before it count on where each left the sheets.
            fits &= self.step(at, &mut e.steps[i], done).is_some();
        }
        fits
    }
}

/// What's in it isn't what the file says, so it's written.
fn as_new(s: &mut Sheet) {
    (s.read_as, s.read_origin) = Default::default();
}

/// Both sides of a step between two sheets' markup, where it was `at.0` and is `at.1`. That's what `to` was and is, then.
fn origins_past(at: (&mut Origin, &mut Origin), from: &mut Origin, to: &mut Origin) {
    let (was, now) = at;
    let there = if same_origin(from, was) { now.clone() } else { keep_saved(now, from.clone()) };
    let back = if same_origin(from, to) { there.clone() } else { keep_saved(now, to.clone()) };
    *was = std::mem::replace(to, back.clone());
    *now = back;
    *from = there;
}

/// Which of `list` each of `charts` is: by what it says, by the part it's in or by its id. One made since the file was
/// opened can have neither, and is then the one in its place.
fn pairs(list: &[Chart], charts: &[Chart]) -> Vec<Option<usize>> {
    let part = |c: &Chart| c.source.as_ref().map(|s| s.part.clone());
    let exact = |a: &Chart, b: &Chart| same_charts(std::slice::from_ref(a), std::slice::from_ref(b)) && a.source == b.source;
    let named = |a: &Chart, b: &Chart| part(a).is_some() && part(a) == part(b) || a.id.is_some() && a.id == b.id;
    let mut out = vec![None; charts.len()];
    for is in [&named as &dyn Fn(&Chart, &Chart) -> bool, &exact] {
        for (i, c) in charts.iter().enumerate() {
            if out[i].is_none() {
                out[i] = (0..list.len()).find(|k| !out.contains(&Some(*k)) && is(&list[*k], c));
            }
        }
    }
    if list.len() == charts.len() {
        for i in 0..charts.len() {
            if out[i].is_none() && !out.contains(&Some(i)) && list[i].source.is_none() && charts[i].source.is_none() {
                out[i] = Some(i);
            }
        }
    }
    out
}

/// `charts`, which a step made of `was`, when those are `now`. `None` for one the file had and hasn't got any more: saving
/// without it took all of it that Writan doesn't read.
fn charts_now(was: &[Chart], now: &[Chart], charts: &[Chart]) -> Vec<Option<Chart>> {
    let one = |(c, k): (&Chart, Option<usize>)| match k.and_then(|k| Some((&was[k], now.get(k)?))) {
        Some((w, now)) if same_charts(std::slice::from_ref(w), std::slice::from_ref(c)) && w.source == c.source => Some(now.clone()),
        Some((_, now)) => Some(Chart { source: source_now(now, c), id: now.id.clone(), ..c.clone() }),
        None => c.source.is_none().then(|| c.clone()),
    };
    charts.iter().zip(pairs(was, charts)).map(one).collect()
}

/// What the file has of a chart that's `now`, once it's `c`: its references follow.
fn source_now(now: &Chart, c: &Chart) -> Option<ChartSource> {
    let mut source = now.source.clone()?;
    match &c.source {
        Some(s) if s.refs.len() == source.refs.len() => source.refs.iter_mut().zip(&s.refs).for_each(|(r, s)| r.1.clone_from(&s.1)),
        _ => {
            let own = |c: &Chart| Chart { source: None, ..c.clone() }.refs().map(str::to_string).collect::<Vec<_>>();
            let (from, to) = (own(now), own(c));
            for (_, r) in &mut source.refs {
                if let Some(to) = from.iter().position(|f| f == r).and_then(|i| to.get(i)) {
                    r.clone_from(to);
                }
            }
        }
    }
    Some(source)
}

/// Both sides of a step between two lists of charts, where they were `at.0` and are `at.1`. That's what `to` was and is,
/// then. One that can't come back isn't on either side. Whether the step itself brings none of those back.
fn charts_past(at: (&mut Vec<Chart>, &mut Vec<Chart>), from: &mut Vec<Chart>, to: &mut Vec<Chart>) -> bool {
    let (was, now) = at;
    let there = charts_now(was, now, from);
    let stays = pairs(from, to);
    let (made, there): (Vec<Chart>, Vec<Chart>) = from.iter().cloned().zip(there).filter_map(|(c, now)| Some((c, now?))).unzip();
    let back = charts_now(&made, &there, to);
    let fits = back.iter().zip(stays).all(|(now, k)| now.is_some() || k.is_some());
    (*was, *now) = to.iter().cloned().zip(back).filter_map(|(c, now)| Some((c, now?))).unzip();
    *from = there;
    to.clone_from(now);
    fits
}

impl SheetsView {
    /// Takes the undo history out, for this workbook opened again from the bytes it was just saved as.
    pub fn history_out(&mut self) -> Past {
        let history = self.history.take();
        let any = history.can_undo() || history.can_redo();
        let sheets = self.sheets().iter().filter(|_| any).map(Around::of).collect();
        Past { history, before: Before::of(&self.doc), sheets }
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
        let (mut at, mut undoing, mut all) = (end.clone(), true, true);
        history.from_here(|e, done| {
            if undoing && !done {
                (at, undoing) = (end.clone(), false);
            }
            let fits = here.entry(&mut at, e, done);
            all &= fits;
            fits
        });
        let added = here.before.added();
        if let Some(r) = &mut self.replica {
            r.hold(added);
        }
        // With all of it there the steps are just what was done here, and go back as such.
        if !all {
            history.others_changed();
        }
        self.history = history;
        self.saved = self.history.version();
    }
}
