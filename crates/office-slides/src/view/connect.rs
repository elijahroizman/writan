//! Lines that stay attached to shapes (`a:stCxn`, `a:endCxn`): each change to a slide moves the ends of the lines
//! attached to what it moved, as part of the same change. A line that's moved itself lets go. A file's own lines stay as
//! they are until then, wherever their ends are.

use office_core::drawing::Xfrm;
use office_core::model::{Frame, FrameContent, Origin, Slide};
use office_core::xml::{ns, Element};
use office_engine::geometry::{self, connect};
use office_engine::merge;
use serde::Serialize;

use super::commands::{content_changed, in_groups, px_emu};
use super::draw::{Boxed, Map};
use super::painter::shape_markup;
use super::shapes::{change_props, geometry_of, set_adjustments};
use super::{find_frame, find_frame_mut, SStep, SlidesView};

const ENDS: [&str; 2] = ["stCxn", "endCxn"];

/// How far from its site an end can be and still be there, in pixels: an elbow whose ends are in line is drawn in a box
/// a little wider than that ([`connect::route`]). Moved by a pixel, a line lets go.
const NEAR: f64 = 0.95;

/// A frame's id and which of its sites.
type Attached = (u32, usize);

/// Where a frame is, which a placeholder may take from its layout.
type Place<'a> = &'a dyn Fn(&Frame) -> Option<Xfrm>;

/// A slide's index, and where the frames on it are that don't say so themselves.
pub(super) type GivenPlaces = (usize, Vec<(u32, Option<Xfrm>)>);

fn is_line(f: &Frame) -> bool {
    matches!(f.content, FrameContent::Shape { connector: true, .. })
}

/// What a line's ends are attached to.
pub(super) fn attached(f: &Frame) -> [Option<Attached>; 2] {
    let own = f.origin.get().filter(|_| is_line(f)).and_then(|o| o.child(ns::P, "nvCxnSpPr")?.child(ns::P, "cNvCxnSpPr"));
    ENDS.map(|name| {
        let end = own?.child(ns::A, name)?;
        Some((end.attr("id")?.parse().ok()?, end.attr("idx")?.parse().ok()?))
    })
}

fn attach(f: &mut Frame, side: usize, to: Option<Attached>) {
    let Some(mut el) = shape_markup(f).filter(|_| is_line(f)) else { return };
    let own = el.child_or_insert(ns::P, "nvCxnSpPr").child_or_insert(ns::P, "cNvCxnSpPr");
    own.remove_children(ns::A, ENDS[side]);
    if let Some((id, site)) = to {
        let end = Element::new(ns::A, ENDS[side]).with_attr("", "id", id.to_string()).with_attr("", "idx", site.to_string());
        own.place(end, &[&["cxnSpLocks"], &["stCxn"], &["endCxn"], &["extLst"]]);
    }
    f.origin = Origin::new(el);
}

/// Attaches the lines among copied frames to the copies, given each one's old id and its new one. An end at something
/// that wasn't copied is free.
pub(super) fn renamed(f: &mut Frame, ids: &[(u32, u32)]) {
    for (side, to) in attached(f).into_iter().enumerate() {
        let Some((id, site)) = to else { continue };
        attach(f, side, ids.iter().find(|(old, _)| *old == id).map(|(_, new)| (*new, site)));
    }
    if let FrameContent::Group { frames } = &mut f.content {
        frames.iter_mut().for_each(|f| renamed(f, ids));
    }
}

/// Has a line's ends name what they're attached to by its new id, where `ids` has one.
pub(super) fn moved_ids(f: &mut Frame, ids: &[(u32, u32)]) {
    for (side, to) in attached(f).into_iter().enumerate() {
        if let Some((new, site)) = to.and_then(|(id, site)| Some((ids.iter().find(|(old, _)| *old == id)?.1, site))) {
            attach(f, side, Some((new, site)));
        }
    }
}

/// Calls `see` with every frame that isn't a group and its box on the slide, until it gives something. `all`: those that
/// are hidden too.
fn on_slide<T>(
    all: bool,
    frames: &[Frame],
    place: Place,
    map: Map,
    groups: &mut Vec<Boxed>,
    see: &mut dyn FnMut(&Frame, Boxed) -> Option<T>,
) -> Option<T> {
    for f in frames.iter().filter(|f| all || !f.hidden) {
        let Some(x) = place(f) else { continue };
        let b = map.apply(Boxed::of(&x));
        let found = match &f.content {
            FrameContent::Group { frames } => {
                groups.push(b);
                let found = on_slide(all, frames, place, map.child(&x), groups, see);
                groups.pop();
                found
            }
            _ => see(f, in_groups(b, groups)),
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// A shape's sites on the slide, as ends of lines attached there.
fn ends_at(f: &Frame, b: Boxed) -> Vec<connect::End> {
    let corners = [(0.0, 0.0), (b.w, 0.0), (0.0, b.h), (b.w, b.h)].map(|(x, y)| b.place(x, y));
    let around =
        corners.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, c| [a[0].min(c.0), a[1].min(c.1), a[2].max(c.0), a[3].max(c.1)]);
    let end = |s: connect::Site| {
        let way = if b.flip_h { 180.0 - s.way } else { s.way };
        let way = if b.flip_v { -way } else { way } + b.rot;
        let (x, y) = b.place(s.at[0], s.at[1]);
        connect::End { at: [x, y], shape: Some(((way / 90.0).round().rem_euclid(4.0) as u8, around)) }
    };
    connect::sites(&geometry_of(f), b.w, b.h).into_iter().map(end).collect()
}

fn find_end(frames: &[Frame], place: Place, (id, site): Attached) -> Option<connect::End> {
    let mut see = |f: &Frame, b: Boxed| (f.id == id && !is_line(f)).then(|| ends_at(f, b));
    on_slide(true, frames, place, Map::IDENTITY, &mut Vec::new(), &mut see)?.get(site).copied()
}

/// Where a line's ends are.
fn own_ends(f: &Frame) -> Option<[[f64; 2]; 2]> {
    let b = Boxed::of(f.shape.xfrm.as_ref()?);
    Some([b.place(0.0, 0.0), b.place(b.w, b.h)].map(|(x, y)| [x, y]))
}

fn preset(f: &Frame) -> String {
    geometry_of(f).attr("prst").unwrap_or("line").to_string()
}

/// Lays a line between two ends.
fn lay(f: &mut Frame, ends: [connect::End; 2]) {
    let now = preset(f);
    let Some(r) = connect::route(&now, &set_adjustments(f), f.shape.xfrm.as_ref().map_or(0.0, |x| x.rotation.degrees()), ends[0], ends[1])
    else {
        return;
    };
    if r.preset != now || r.adjust != set_adjustments(f) && !r.adjust.is_empty() {
        let mut to = Element::new(ns::A, "prstGeom").with_attr("", "prst", r.preset.as_str());
        geometry::adjust(&mut to, &r.adjust);
        change_props(f, &mut |props| props.place(to.clone(), office_core::drawing::shape::SP_PR));
    }
    let [x, y, w, h] = r.place;
    f.shape.xfrm =
        Some(super::commands::xfrm_of(&Boxed { x, y, w, h, rot: r.rotation, flip_h: r.flip_h, flip_v: r.flip_v, ..Default::default() }));
}

fn apart(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn far(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) > 0.5
}

/// Whether there are attached lines, in groups too.
pub(super) fn any_attached(frames: &[Frame]) -> bool {
    frames.iter().any(|f| attached(f) != [None; 2] || matches!(&f.content, FrameContent::Group { frames } if any_attached(frames)))
}

/// One side of two changes to a slide, `side`, with its lines where they were in `base` if all that happened to them came
/// from what they're attached to. Merged with the other side's, they go where they belong then ([`follow`]).
pub(super) fn before_following(base: &[Frame], side: Vec<Frame>) -> Vec<Frame> {
    if !any_attached(base) {
        return side;
    }
    super::on_demand::run_before_following(base, side)
}

pub(super) fn before_following_inner(base: &[Frame], side: Vec<Frame>) -> Vec<Frame> {
    let places: [Place; 2] = [&|f| f.shape.xfrm.clone(), &|f| f.shape.xfrm.clone()];
    // Has the lines that come out the same again from `was` be that.
    let undone = |side: Vec<Frame>, was: &dyn Fn(&Frame, &Frame) -> Frame| {
        let from = |f: &Frame| base.iter().find(|b| b.id == f.id).filter(|b| is_line(f) && attached(b) != [None; 2] && !merge::same(*b, f));
        let were: Vec<Frame> = side.iter().map(|f| from(f).map_or_else(|| f.clone(), |b| was(b, f))).collect();
        let mut again = were.clone();
        follow(base, &mut again, places);
        side.into_iter().zip(were).zip(again).map(|((f, was), again)| if merge::same(&again, &f) { was } else { f }).collect()
    };
    // Those nobody changed, and then those with changes of their own as well.
    undone(undone(side, &|b, _| b.clone()), &with_place_of)
}

/// The line `f` with the ends, place and geometry the line `b` has, in its markup too, which can have an older place in it.
fn with_place_of(b: &Frame, f: &Frame) -> Frame {
    let mut out = f.clone();
    for (side, to) in attached(b).into_iter().enumerate().filter(|&(side, to)| to != attached(f)[side]) {
        attach(&mut out, side, to);
    }
    (out.shape.xfrm, out.shape.preset) = (b.shape.xfrm.clone(), b.shape.preset.clone());
    let Some(mut el) = out.origin.get().cloned() else { return out };
    let was = b.origin.get().and_then(|o| o.child(ns::P, "spPr"));
    if let Some(props) = el.child_mut(ns::P, "spPr") {
        for names in [&["xfrm"][..], &["custGeom", "prstGeom"]] {
            props.clear(ns::A, names);
            if let Some(part) = was.and_then(|w| w.elements().find(|e| names.contains(&e.local.as_str()))) {
                props.place(part.clone(), office_core::drawing::shape::SP_PR);
            }
        }
    }
    out.origin = Origin::new(el);
    out
}

/// After a change from `before` to `after`: moves the ends of lines with what they're attached to, and lets go of what a
/// line was moved away from or is gone. `places` says where frames were and are.
pub(super) fn follow(before: &[Frame], after: &mut [Frame], places: [Place; 2]) {
    if !any_attached(after) {
        return;
    }
    // Lines in a group, among what's in it, which has its own coordinates.
    for f in after.iter_mut() {
        let Some(was) = before.iter().find(|b| b.id == f.id).filter(|b| content_changed(b, f)) else { continue };
        if let (FrameContent::Group { frames: was }, FrameContent::Group { frames }) = (&was.content, &mut f.content) {
            follow(was, frames, places);
        }
    }
    let was = |f: &Frame| before.iter().find(|b| b.id == f.id);
    let same = |a: &Frame, b: &Frame| {
        let groups = matches!(a.content, FrameContent::Group { .. }) || matches!(b.content, FrameContent::Group { .. });
        places[0](a) == places[1](b) && a.origin.id() == b.origin.id() && (!groups || !content_changed(a, b))
    };
    let mut changed: Vec<&Frame> = after.iter().filter(|f| !was(f).is_some_and(|b| same(b, f))).collect();
    changed.extend(before.iter().filter(|b| !after.iter().any(|f| f.id == b.id)));
    let touched = |f: &Frame| {
        let near = |id: u32| {
            changed.iter().any(|c| c.id == id || matches!(&c.content, FrameContent::Group { frames } if find_frame(frames, id).is_some()))
        };
        near(f.id) || attached(f).into_iter().flatten().any(|(id, _)| near(id))
    };
    let lines: Vec<Frame> = after.iter().filter(|f| touched(f)).filter_map(|f| followed(before, after, f, places)).collect();
    for to in lines {
        if let Some(f) = after.iter_mut().find(|f| f.id == to.id) {
            *f = to;
        }
    }
}

/// A line as it is after a change, when that's not as it was left.
fn followed(before: &[Frame], after: &[Frame], line: &Frame, places: [Place; 2]) -> Option<Frame> {
    let to = attached(line);
    if to == [None; 2] {
        return None;
    }
    let was = before.iter().find(|f| f.id == line.id);
    let mut out = line.clone();
    let own = own_ends(line)?;
    let mut ends = own.map(|at| connect::End { at, shape: None });
    let mut moved = was.is_some_and(|w| preset(w) != preset(line));
    let mut changed = moved;
    for side in 0..2 {
        let Some(site) = to[side] else { continue };
        let Some(now) = find_end(after, places[1], site) else {
            // It's gone, or has other sites now. One that wasn't there before either is as the file has it.
            if find_end(before, places[0], site).is_some() {
                attach(&mut out, side, None);
                changed = true;
            }
            continue;
        };
        ends[side] = now;
        let Some(was) = was else { continue };
        let then = find_end(before, places[0], site).filter(|_| attached(was)[side] == to[side]);
        let (Some(then), Some(from)) = (then, own_ends(was)) else {
            moved |= then.is_none();
            continue;
        };
        // A line as far off as before went along with it.
        let along = !far(apart(own[side], now.at), apart(from[side], then.at));
        if now.at != then.at && far(now.at, then.at) || now.shape.map(|s| s.0) != then.shape.map(|s| s.0) {
            moved |= !along || now.shape.map(|s| s.0) != then.shape.map(|s| s.0);
        } else if !along && (own[side][0] - now.at[0]).hypot(own[side][1] - now.at[1]) > NEAR {
            attach(&mut out, side, None);
            ends[side] = connect::End { at: own[side], shape: None };
            changed = true;
        }
    }
    if moved {
        lay(&mut out, ends);
    }
    (moved || changed).then_some(out)
}

/// A line as it would be, for showing it while something's dragged: its box and its outline in that.
#[derive(Clone, Debug, Serialize)]
pub struct LinePreview {
    pub id: String,
    #[serde(flatten)]
    pub at: Boxed,
    pub path: String,
}

fn shown(f: &Frame) -> Option<LinePreview> {
    let at = Boxed::of(f.shape.xfrm.as_ref()?);
    let path = geometry::of(&geometry_of(f), at.w, at.h)?.paths.into_iter().map(|p| p.d).collect();
    Some(LinePreview { id: f.id.to_string(), at, path })
}

impl SlidesView {
    /// Moves the lines on a slide that's being changed with what they're attached to.
    pub(super) fn follow_lines(&self, before: &Slide, after: &mut Slide) {
        if !any_attached(&after.frames) {
            return;
        }
        super::on_demand::run_follow_lines(self, before, after);
    }

    pub(super) fn follow_lines_inner(&self, before: &Slide, after: &mut Slide) {
        // The rest of the slide says which layout it's on.
        let mut frames = std::mem::take(&mut after.frames);
        follow(
            &before.frames,
            &mut frames,
            [&|f| crate::resolve_xfrm(&self.doc, before, f), &|f| crate::resolve_xfrm(&self.doc, after, f)],
        );
        after.frames = frames;
    }

    /// For each slide and layout with attached lines, where what takes its place from a layout or master is.
    pub(super) fn given_places(&self) -> Vec<GivenPlaces> {
        let given =
            |s: &Slide| s.frames.iter().filter(|f| f.shape.xfrm.is_none()).map(|f| (f.id, crate::resolve_xfrm(&self.doc, s, f))).collect();
        self.all_slides().filter(|(_, s)| any_attached(&s.frames)).map(|(i, s)| (i, given(s))).collect()
    }

    /// Moves lines with what a changed layout or master has moved, which was where [`Self::given_places`] had it. Gives the
    /// steps it took.
    pub(super) fn follow_given(&mut self, given: Vec<GivenPlaces>) -> Vec<SStep> {
        if given.is_empty() {
            return Vec::new();
        }
        super::on_demand::run_follow_given(self, given)
    }

    pub(super) fn follow_given_inner(&mut self, given: Vec<GivenPlaces>) -> Vec<SStep> {
        let mut steps = Vec::new();
        for (index, places) in given {
            let Some(before) = self.slide(index).cloned() else { continue };
            let mut after = before.clone();
            let was = |f: &Frame| f.shape.xfrm.clone().or_else(|| places.iter().find(|p| p.0 == f.id)?.1.clone());
            follow(&before.frames, &mut after.frames, [&was, &|f| crate::resolve_xfrm(&self.doc, &before, f)]);
            if merge::same(&before, &after) {
                continue;
            }
            let (before, after) = (std::sync::Arc::new(before), std::sync::Arc::new(after));
            let step = match index < super::DESIGNS {
                true => SStep::Slide { index, before, after },
                false => SStep::Template { before, after },
            };
            self.apply(&step, false);
            steps.push(step);
        }
        steps
    }

    /// What lines can be attached to on the slide shown: the id of each shape, its box, and where its sites are.
    pub fn sites(&self) -> Vec<(String, Boxed, Vec<[f64; 2]>)> {
        let Some(slide) = self.slide(self.sel.active) else { return Vec::new() };
        let mut out = Vec::new();
        let mut see = |f: &Frame, b: Boxed| -> Option<()> {
            let sites: Vec<_> = if is_line(f) { Vec::new() } else { ends_at(f, b).into_iter().map(|e| e.at).collect() };
            if !sites.is_empty() {
                out.push((f.id.to_string(), b, sites));
            }
            None
        };
        on_slide(false, &slide.frames, &|f| crate::resolve_xfrm(&self.doc, slide, f), Map::IDENTITY, &mut Vec::new(), &mut see);
        out
    }

    /// A line with one of its ends at a point on the slide, or attached.
    fn with_end(&self, id: u32, side: usize, at: [f64; 2], to: Option<Attached>) -> Option<Frame> {
        let slide = self.slide(self.sel.active)?;
        let place = |f: &Frame| crate::resolve_xfrm(&self.doc, slide, f);
        let mut f = slide.frames.iter().find(|f| f.id == id && is_line(f))?.clone();
        // What it's dropped on may be gone by then.
        attach(&mut f, side, to.filter(|to| find_end(&slide.frames, &place, *to).is_some()));
        let mut ends = own_ends(&f)?.map(|at| connect::End { at, shape: None });
        ends[side].at = at;
        for (end, to) in ends.iter_mut().zip(attached(&f)) {
            *end = to.and_then(|to| find_end(&slide.frames, &place, to)).unwrap_or(*end);
        }
        lay(&mut f, ends);
        Some(f)
    }

    /// The line `id` with an end dragged to a point, before it's let go.
    pub fn end_dragged(&self, id: u32, side: usize, at: [f64; 2], to: Option<Attached>) -> Option<LinePreview> {
        shown(&self.with_end(id, side.min(1), at, to)?)
    }

    /// Puts an end of the line `id` at a point, or attaches it.
    pub fn set_end(&mut self, id: u32, side: usize, at: [f64; 2], to: Option<Attached>) -> bool {
        let Some(line) = self.with_end(id, side.min(1), at, to) else { return false };
        self.change_slide(self.sel.active, None, |s| {
            if let Some(f) = find_frame_mut(&mut s.frames, id) {
                *f = line;
            }
        });
        true
    }

    /// The lines that go along when the frames `ids` move by (`dx`, `dy`) pixels, as they'd be then.
    pub fn following(&self, ids: &[u32], dx: f64, dy: f64) -> Vec<LinePreview> {
        let Some(slide) = self.slide(self.sel.active) else { return Vec::new() };
        let goes = |id: u32| {
            slide.frames.iter().any(|f| {
                ids.contains(&f.id)
                    && (f.id == id || matches!(&f.content, FrameContent::Group { frames } if find_frame(frames, id).is_some()))
            })
        };
        if !slide.frames.iter().any(|f| attached(f).into_iter().flatten().any(|(id, _)| goes(id))) {
            return Vec::new();
        }
        let place = |f: &Frame| crate::resolve_xfrm(&self.doc, slide, f);
        let mut frames = slide.frames.clone();
        for f in frames.iter_mut().filter(|f| ids.contains(&f.id)) {
            let Some(mut x) = place(f) else { continue };
            let b = Boxed::of(&x);
            (x.x, x.y) = (px_emu(b.x + dx), px_emu(b.y + dy));
            f.shape.xfrm = Some(x);
        }
        let moved: Vec<_> = frames.iter().map(|f| f.shape.xfrm.clone()).collect();
        follow(&slide.frames, &mut frames, [&place, &place]);
        frames.iter().zip(&moved).filter(|(f, was)| f.shape.xfrm != **was).filter_map(|(f, _)| shown(f)).collect()
    }
}

#[cfg(test)]
#[path = "connect_tests.rs"]
mod tests;
