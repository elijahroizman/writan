//! Taking the undo history along when the workbook is opened again from its own bytes, as it is when sharing starts
//! (see [`office_engine::reopened`]).
//!
//! Cells say the same after saving. What doesn't is what's around them: a sheet's markup, its part, and its charts
//! and pictures, which say where the file has them. So only those are followed, and a step that holds a whole sheet
//! has them as they are now. Nor do the workbook's markup, with its names, and what relates a sheet to its parts.

use std::collections::HashMap;

use office_core::formats::xlsx::shapes;
use office_core::model::{Chart, ChartSource, Document, Origin, Sheet, SheetPicture};
use office_core::opc::rels::Relationships;
use office_core::opc::Package;
use office_core::xml::ns;
use office_engine::history::{Entry, History};
use office_engine::reopened::Before;

use crate::DefinedName;

use super::agents::{same_charts, same_origin};
use super::charts::RefMove;
use super::collab::keep_saved;
use super::{CStep, SheetSel, SheetsView};

/// The history of a workbook that's about to be opened again.
pub struct Past {
    history: History<CStep, SheetSel>,
    before: Before,
    sheets: Vec<Around>,
    /// The workbook's markup and names.
    origin: Origin,
    names: Vec<DefinedName>,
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

/// The workbook like that.
#[derive(Clone)]
struct At {
    /// One that can't come back has its place, as the steps before count it.
    sheets: Vec<Option<Pair>>,
    /// Its markup.
    origin: (Origin, Origin),
    /// The parts of the file that steps changed.
    parts: HashMap<String, (Vec<u8>, Vec<u8>)>,
}

fn same_picture(a: &SheetPicture, b: &SheetPicture) -> bool {
    a == b && same_origin(&a.xml, &b.xml)
}

struct Reopened<'a> {
    doc: &'a mut Document,
    before: Before,
    tag: String,
    /// The names made for one sheet, with which that was and is.
    scopes: Vec<(String, usize, usize)>,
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
        from.part.clone_from(&now.part);
        // A table gives a new sheet its part, if the file hasn't got another sheet there by now.
        let free = |part: &String| !self.doc.package.as_ref().is_some_and(|p| p.has(part));
        if now.part.is_none() && to.part.is_some() {
            now.part = to.part.take_if(|part| free(part));
            fits &= now.part.is_some();
        }
        to.part.clone_from(&now.part);
        for s in [from, to] {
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
                let (was, now) = at.sheets.get_mut(*sheet)?.as_mut()?;
                origins_past((&mut was.origin, &mut now.origin), from, to);
            }
            CStep::Charts { sheet, before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let (was, now) = at.sheets.get_mut(*sheet)?.as_mut()?;
                charts_past((&mut was.charts, &mut now.charts), from, to).then_some(())?;
            }
            CStep::ChartRefs { sheet, moves } => {
                let (was, now) = at.sheets.get_mut(*sheet)?.as_mut()?;
                let mut own = Vec::new();
                for m in moves.iter() {
                    // The file has more of a chart it got since, which says the same.
                    let (says, to) = if done { (&m.to, &m.from) } else { (&m.from, &m.to) };
                    let new = was.charts.get(m.chart).is_some_and(|c| c.source.is_none());
                    m.apply(&mut was.charts, done);
                    m.apply(&mut now.charts, done);
                    let Some(chart) = now.charts.get_mut(m.chart).filter(|c| new && c.source.is_some()) else { continue };
                    for (place, r) in chart.refs_mut().enumerate().filter(|(place, r)| *place != m.place && *r == says) {
                        r.clone_from(to);
                        own.push(RefMove { place, ..m.clone() });
                    }
                }
                moves.extend(own);
            }
            CStep::Shapes { sheet, shapes } => {
                let (was, now) = at.sheets.get_mut(*sheet)?.as_mut()?;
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
                self.sheet(at.sheets.get_mut(*sheet)?.as_mut()?, from, to).then_some(())?;
            }
            CStep::Book { before, after, .. } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                (from.len() == at.sheets.len() && to.len() == at.sheets.len()).then_some(())?;
                let mut fits = true;
                for ((from, to), at) in from.iter_mut().zip(to).zip(&mut at.sheets) {
                    fits &= at.as_mut().is_some_and(|at| self.sheet(at, from, to));
                }
                fits.then_some(())?;
            }
            CStep::InsertSheet { index, sheet } => self.came_or_went(at, *index, sheet, !done)?,
            CStep::RemoveSheet { index, sheet } => self.came_or_went(at, *index, sheet, done)?,
            CStep::MoveSheet { from, to } => {
                let (from, to) = if done { (*to, *from) } else { (*from, *to) };
                at.sheets.get(from.max(to))?;
                let s = at.sheets.remove(from);
                at.sheets.insert(to, s);
            }
            CStep::Names { before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                for n in from.0.iter_mut().chain(&mut to.0) {
                    // One made for a single sheet has its place in the file now.
                    let own = |s: &&(String, usize, usize)| s.0.eq_ignore_ascii_case(&n.name) && n.sheet == Some(s.1);
                    n.sheet = self.scopes.iter().find(own).map(|s| s.2).or(n.sheet);
                }
                let (was, now) = &mut at.origin;
                let there = if same_origin(&from.1, was) { now.clone() } else { with_names(now, &from.1) };
                let mut back = if same_origin(&from.1, &to.1) { there.clone() } else { with_names(now, &to.1) };
                // Names made since the file was opened got into the markup only as it was saved.
                for n in from.0.iter().filter(|n| !to.0.contains(n)) {
                    let is = |to: &&DefinedName| to.sheet == n.sheet && to.name.eq_ignore_ascii_case(&n.name);
                    super::names::change_markup(&mut back, n, to.0.iter().find(is));
                }
                *was = std::mem::replace(&mut to.1, back.clone());
                *now = back;
                from.1 = there;
            }
            CStep::Part { name, before, after } => {
                let (from, to) = if done { (after, before) } else { (before, after) };
                let (was, now) = at.parts.entry(name.clone()).or_insert_with(|| {
                    let of =
                        |pkg: Option<&Package>| pkg.filter(|p| p.has(name)).and_then(|p| p.part(name).ok()).unwrap_or_default().to_vec();
                    (of(self.before.package()), of(self.doc.package.as_ref()))
                });
                // A new sheet's own part, made for its table to go with, is the sheet's since it was saved.
                if name.starts_with("xl/worksheets/") && !name.ends_with(".rels") && was != now {
                    from.clone_from(now);
                    to.clone_from(now);
                    return Some(());
                }
                let (there, back) = (part_now(was, now, from), part_now(was, now, to));
                was.clone_from(to);
                let (there, back) = there.zip(back)?;
                now.clone_from(&back);
                (*from, *to) = (there, back);
            }
            CStep::Cells { .. }
            | CStep::Rows { .. }
            | CStep::Merges { .. }
            | CStep::HideSheet { .. }
            | CStep::RenameSheet { .. }
            | CStep::Follow { .. }
            | CStep::Results(_)
            | CStep::Grow(_) => {}
        }
        Some(())
    }

    fn came_or_went(&mut self, at: &mut At, index: usize, sheet: &mut std::sync::Arc<Sheet>, comes: bool) -> Option<()> {
        if comes {
            at.sheets.get(..index)?;
            let (s, pair) = self.back(sheet).unzip();
            at.sheets.insert(index, pair);
            *sheet = std::sync::Arc::new(s?);
        } else {
            at.sheets.get(index)?;
            let (_, now) = at.sheets.remove(index)?;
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

/// The workbook's markup as it is `now`, with the names `names` has.
fn with_names(now: &Origin, names: &Origin) -> Origin {
    let Some(mut root) = now.get().cloned() else { return names.clone() };
    root.remove_children(ns::X, "definedNames");
    if let Some(list) = names.get().and_then(|root| root.child(ns::X, "definedNames")) {
        root.place(list.clone(), crate::WORKBOOK_ORDER);
    }
    Origin::new(root)
}

/// `part`, which a step made of `was`, when that's `now`. Saving adds to what relates a sheet to its parts, and that stays.
fn part_now(was: &[u8], now: &[u8], part: &[u8]) -> Option<Vec<u8>> {
    if was == now || part == was {
        return Some(if part == was { now } else { part }.to_vec());
    }
    let read = |b: &[u8]| -> Option<Relationships> {
        if b.is_empty() {
            return Some(Relationships::default());
        }
        Some(Relationships::parse(&office_core::xml::parse(b).ok()?))
    };
    let (was, mut out, part) = (read(was)?, read(now)?, read(part)?);
    // (Nothing else that saving writes anew is read so.)
    if was.0.is_empty() && part.0.is_empty() {
        return None;
    }
    out.0.retain(|r| was.get(&r.id).is_none() || part.get(&r.id).is_some());
    for r in part.0.iter().filter(|r| was.get(&r.id).is_none()) {
        out.get(&r.id).is_none().then_some(())?;
        out.0.push(r.clone());
    }
    Some(if out.0.is_empty() { Vec::new() } else { out.to_xml().to_bytes() })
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
        Past { history, before: Before::of(&self.doc), sheets, origin: self.doc.origin.clone(), names: crate::names(&self.doc).to_vec() }
    }

    /// Goes on with the history of this workbook from before it was opened again.
    pub fn history_in(&mut self, past: Past) {
        let Past { mut history, before, sheets, origin, names } = past;
        if !history.can_undo() && !history.can_redo() || sheets.len() != self.sheets().len() {
            return;
        }
        let end = At {
            sheets: sheets.into_iter().zip(self.sheets().iter().map(Around::of)).map(Some).collect(),
            origin: (origin, self.doc.origin.clone()),
            parts: HashMap::new(),
        };
        let tag = self.replica.as_ref().map_or_else(|| "new".to_string(), |r| r.tag());
        let scope = |was: &DefinedName| {
            let now = crate::names(&self.doc).iter().find(|n| n.sheet.is_some() && n.name == was.name && n.formula == was.formula)?;
            Some((was.name.clone(), was.sheet?, now.sheet?))
        };
        let scopes = names.iter().filter_map(scope).collect();
        let mut here = Reopened { doc: &mut self.doc, before, tag, scopes };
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
        // With all of it there, they're what was done here with nobody else's changes after them.
        if !all {
            history.others_changed();
        }
        self.from_before = history.so_far();
        self.history = history;
        self.saved = self.history.version();
    }
}
