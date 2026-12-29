//! Text boxes that resize to fit their text (`a:spAutoFit`): the size PowerPoint gives one when its
//! text or width changes, and which edge stays where it is. A file's own sizes stay until then.
//!
//! A box in a group makes the group's box follow, as PowerPoint does: it goes around what's in the
//! group, and nothing else in the group moves on the slide.

use office_core::drawing::Xfrm;
use office_core::model::{Document, Frame, FrameContent, Slide};
use office_core::units::Emu;
use office_core::xml::ns;
use office_engine::flow::BlockBox;
use office_engine::measure::Measurer;
use office_engine::para::{Align, Ctx};

use super::commands::{frame_math_tag, in_groups, px_emu};
use super::draw::{Boxed, Drawer, Map};
use super::text::{self, Body, TextFlow};
use super::{SStep, SlidesView};

/// How much taller than the text it draws PowerPoint makes the box, as the sizes it saves show: a
/// line of text of size `s` counts as 1.21167 `s`, spacing and widths as much more, and all of it as
/// 0.071 pt more.
const SHARE: f64 = 1.21167 / text::LINE_EM;
const EXTRA: f64 = 0.071 * 96.0 / 72.0;

impl Drawer<'_, '_, '_> {
    /// The box a frame that fits its text needs, now that it's in `b`, in these `groups` (outermost
    /// first), which turn and flip it on the slide.
    fn fitted(&mut self, slide: &Slide, f: &Frame, b: Boxed, groups: &[Boxed]) -> Option<Boxed> {
        let FrameContent::Shape { text: Some(body), connector: false } = &f.content else { return None };
        // WordArt's text takes the box's size instead.
        let c = text::cascade(self.doc, self.art, slide, f);
        let settings = c.body();
        if !settings.fits || super::wordart::of(&c.bodies).is_some() || frame_math_tag(f).is_some() {
            return None;
        }
        let look = self.look(slide, f);
        let (_, _, _, flow) = self.text_flow(slide, f, body, &b, &look);
        let (length, height) = extent(&flow, &settings);
        // Turned text runs down the box and stacks across it.
        let turned = settings.vertical != 0;
        let mut to = b;
        for _ in 0..12 {
            // A shape's text has only part of it, which changes with its size.
            let (l, t, r, bottom) = self.text_rect(f, &to);
            let (w, h) = (r - l, bottom - t);
            let (along, across) = if turned { (&mut to.h, &mut to.w) } else { (&mut to.w, &mut to.h) };
            *across = (*across + height - if turned { w } else { h }).max(1.0);
            if !settings.wrap {
                *along = (*along + length - if turned { h } else { w }).max(1.0);
            }
        }
        // Where along the lines and across them the box stays put.
        let align = flow.flow.blocks.iter().find_map(|b| if let BlockBox::Para(p) = b { Some((p.spec.align, p.spec.rtl)) } else { None });
        let start = match align {
            Some((Align::Center, _)) => 0.5,
            Some((Align::Right, false) | (Align::Left | Align::Justify, true)) => 1.0,
            _ => 0.0,
        };
        let stays = |b: Boxed| in_groups(b, groups).for_text(settings.vertical).point(start, settings.anchor as f64 / 2.0);
        let (was, now) = (stays(b), stays(to));
        // How far off it is on the slide, as the groups see it.
        let (mut dx, mut dy) = (was.0 - now.0, was.1 - now.1);
        for g in groups {
            let (sin, cos) = g.rot.to_radians().sin_cos();
            (dx, dy) = (dx * cos + dy * sin, dy * cos - dx * sin);
            (dx, dy) = (if g.flip_h { -dx } else { dx }, if g.flip_v { -dy } else { dy });
        }
        (to.x, to.y) = (to.x + dx, to.y + dy);
        Some(to)
    }
}

impl Map {
    /// [`Map::apply`] the other way.
    fn undo(&self, b: Boxed) -> Boxed {
        Boxed { x: (b.x - self.dx) / self.sx, y: (b.y - self.dy) / self.sy, w: b.w / self.sx, h: b.h / self.sy, ..b }
    }
}

/// The box around what's in a group, in its children's coordinates, as PowerPoint has it: one turned
/// nearer to a quarter than not counts as lying on its side, and otherwise as if it weren't turned.
fn around(doc: &Document, slide: &Slide, frames: &[Frame]) -> Option<[i64; 4]> {
    let boxes = frames.iter().filter_map(|f| crate::resolve_xfrm(doc, slide, f)).map(|x| {
        let (mut l, mut t, mut w, mut h) = (x.x.0, x.y.0, x.width.0, x.height.0);
        if (45.0..135.0).contains(&x.rotation.degrees().rem_euclid(180.0)) {
            (l, t) = (l + (w - h) / 2, t + (h - w) / 2);
            (w, h) = (h, w);
        }
        [l, t, l + w, t + h]
    });
    boxes.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// The place of a group once it goes `around` what's in it, with all of that staying where it is on
/// the slide. `outer` places the group.
fn regrouped(group: &Xfrm, outer: &Map, around: [i64; 4]) -> Xfrm {
    let inner = outer.child(group);
    let [l, t, r, b] = around;
    let px = |v: i64| text::emu_px(Emu(v));
    let was = outer.apply(Boxed::of(group));
    let mut now =
        Boxed { x: inner.dx + px(l) * inner.sx, y: inner.dy + px(t) * inner.sy, w: px(r - l) * inner.sx, h: px(b - t) * inner.sy, ..was };
    // It turns and flips about its middle, which has moved.
    let (dx, dy) = (was.x + was.w / 2.0 - now.x - now.w / 2.0, was.y + was.h / 2.0 - now.y - now.h / 2.0);
    let (fx, fy) = (if was.flip_h { -dx } else { dx }, if was.flip_v { -dy } else { dy });
    let (sin, cos) = was.rot.to_radians().sin_cos();
    (now.x, now.y) = (now.x + dx - (fx * cos - fy * sin), now.y + dy - (fx * sin + fy * cos));
    let now = outer.undo(now);
    Xfrm {
        x: px_emu(now.x),
        y: px_emu(now.y),
        width: px_emu(now.w),
        height: px_emu(now.h),
        child: Some((Emu(l), Emu(t), Emu(r - l), Emu(b - t))),
        ..group.clone()
    }
}

/// How long the longest line is and how tall all of them are, with the space around the text.
fn extent(flow: &TextFlow, body: &Body) -> (f64, f64) {
    let (mut length, mut after) = (0.0f64, 0.0);
    for b in &flow.flow.blocks {
        let BlockBox::Para(p) = b else { continue };
        for l in &p.layout.lines {
            let (from, to) = l.frags.iter().fold((f64::MAX, f64::MIN), |a, f| (a.0.min(f.x), a.1.max(f.x + f.width)));
            let start = if p.spec.align == Align::Left && !p.spec.rtl { 0.0 } else { from - p.spec.indent_start };
            length = length.max(to - start);
        }
        after = p.layout.space_after;
    }
    let [l, t, r, b] = body.text_insets();
    // The space after the last paragraph doesn't count. Columns are as short as hold all of it.
    let height = text::least_room(&flow.flow, if body.wrap { body.columns } else { 1 }, flow.flow.height - after);
    (length * SHARE + EXTRA + l + r, height * SHARE + EXTRA + t + b)
}

/// Whether a frame can fit its text: it says so itself, or it's a placeholder, which can inherit it.
pub(super) fn can_fit(f: &Frame) -> bool {
    let FrameContent::Shape { text: Some(body), .. } = &f.content else { return false };
    let own = body.origin.get().and_then(|o| o.child(ns::A, "bodyPr"));
    f.placeholder.is_some() || own.is_some_and(|b| b.child(ns::A, "spAutoFit").is_some())
}

/// The frames in both `before` and `after`, or in groups in both, that can fit their text, when it
/// changed but not their size: each by its id, after those of the groups it's in.
fn retyped(before: &[Frame], after: &[Frame], groups: &[u32], out: &mut Vec<Vec<u32>>) {
    for f in after.iter().filter(|f| can_fit(f) || matches!(f.content, FrameContent::Group { .. })) {
        let Some(was) = before.iter().find(|b| b.id == f.id) else { continue };
        let path = || [groups, &[f.id]].concat();
        match (&was.content, &f.content) {
            (FrameContent::Group { frames: before }, FrameContent::Group { frames: after }) => {
                retyped(before, after, &path(), out);
            }
            _ if was.shape.xfrm == f.shape.xfrm && super::commands::content_changed(was, f) => out.push(path()),
            _ => {}
        }
    }
}

/// The frame `path` names among `frames`, with the groups it's in, outermost first.
fn follow<'a>(mut frames: &'a [Frame], path: &[u32]) -> Option<(Vec<&'a Frame>, &'a Frame)> {
    let (id, groups) = path.split_last()?;
    let mut inside = Vec::new();
    for g in groups {
        let group = frames.iter().find(|f| f.id == *g)?;
        let FrameContent::Group { frames: kids } = &group.content else { return None };
        inside.push(group);
        frames = kids;
    }
    Some((inside, frames.iter().find(|f| f.id == *id)?))
}

fn follow_mut<'a>(frames: &'a mut [Frame], path: &[u32]) -> Option<&'a mut Frame> {
    let (id, rest) = path.split_first()?;
    let f = frames.iter_mut().find(|f| f.id == *id)?;
    if rest.is_empty() {
        return Some(f);
    }
    let FrameContent::Group { frames } = &mut f.content else { return None };
    follow_mut(frames, rest)
}

impl SlidesView {
    /// Notes the frames whose text a change here changed, for [`Self::fit_text`].
    pub(super) fn note_retyped(&mut self, steps: &[SStep]) {
        for s in steps {
            let (index, before, after) = match s {
                SStep::Slide { index, before, after } => (*index, before, after),
                SStep::Template { before, after } => {
                    let Some(at) = after.part.as_deref().and_then(|p| self.design_index(p)) else { continue };
                    (super::DESIGNS + at, before, after)
                }
                _ => continue,
            };
            let mut paths = Vec::new();
            retyped(&before.frames, &after.frames, &[], &mut paths);
            self.to_fit.extend(paths.into_iter().map(|p| (index, p)));
        }
    }

    /// Notes a frame on the slide shown that was made another size, or what's in it when it's a group.
    pub(super) fn note_resized(&mut self, id: u32) {
        fn collect(f: &Frame, groups: &[u32], out: &mut Vec<Vec<u32>>) {
            let path = [groups, &[f.id]].concat();
            match &f.content {
                FrameContent::Group { frames } => frames.iter().for_each(|k| collect(k, &path, out)),
                _ if can_fit(f) => out.push(path),
                _ => {}
            }
        }
        let index = self.sel.active;
        let mut paths = Vec::new();
        if let Some(f) = self.slide(index).and_then(|s| s.frames.iter().find(|f| f.id == id)) {
            collect(f, &[], &mut paths);
        }
        self.to_fit.extend(paths.into_iter().map(|p| (index, p)));
    }

    /// After a command: gives the text boxes it changed that fit their text the size they need, as
    /// part of the same change.
    pub fn fit_text(&mut self, host: &mut dyn Measurer) {
        for (index, path) in std::mem::take(&mut self.to_fit) {
            let Some(places) = self.fitted_places(host, index, &path) else { continue };
            if index < super::DESIGNS {
                let rev = self.revisions.get(index).copied().unwrap_or(0);
                let before = match self.last_slide_arc.as_ref() {
                    Some((i, r, arc)) if *i == index && *r == rev => std::sync::Arc::clone(arc),
                    _ => {
                        let Some(s) = self.slides().get(index) else { continue };
                        std::sync::Arc::new(s.clone())
                    }
                };
                if let Some(s) = self.slides_mut_keeping_cache().get_mut(index) {
                    for (depth, x) in places {
                        if let Some(f) = follow_mut(&mut s.frames, &path[..depth]) {
                            f.shape.xfrm = Some(x);
                        }
                    }
                }
                let has_attached = super::connect::any_attached(&self.slides()[index].frames);
                if has_attached {
                    let mut after = self.slides()[index].clone();
                    self.follow_lines(&before, &mut after);
                    self.slides_mut_keeping_cache()[index] = after;
                }
                let after = std::sync::Arc::new(self.slides()[index].clone());
                if path.len() == 1 && !has_attached {
                    self.touch_frame(index, path[0]);
                } else {
                    self.touch(index);
                }
                let new_rev = self.revisions.get(index).copied().unwrap_or(0);
                self.last_slide_arc = Some((index, new_rev, std::sync::Arc::clone(&after)));
                let step = SStep::Slide { index, before, after };
                self.shared_made(std::slice::from_ref(&step));
                self.history.join(vec![step]);
            } else {
                let Some(before) = self.slide(index).cloned() else { continue };
                let mut after = before.clone();
                for (depth, x) in places {
                    if let Some(f) = follow_mut(&mut after.frames, &path[..depth]) {
                        f.shape.xfrm = Some(x);
                    }
                }
                self.follow_lines(&before, &mut after);
                let step = SStep::Template { before: std::sync::Arc::new(before), after: std::sync::Arc::new(after) };
                self.apply(&step, false);
                self.shared_made(std::slice::from_ref(&step));
                self.history.join(vec![step]);
            }
        }
    }

    /// Where the frame `path` names goes to fit its text, and the groups it's in to go around it, each
    /// with how much of `path` names it. `None` when it fits already.
    fn fitted_places(&mut self, host: &mut dyn Measurer, index: usize, path: &[u32]) -> Option<Vec<(usize, Xfrm)>> {
        let SlidesView { doc, art, tables, measure, styles, cache, graphics, .. } = self;
        let slide = super::designs::slide_in(doc, index)?;
        let (groups, f) = follow(&slide.frames, path)?;
        let mut ctx = Ctx { host, measure, styles };
        let mut d = Drawer { doc, art, tables, ctx: &mut ctx, cache, graphics, caret: None };
        // What places each group, then the frame, and the groups' own places.
        let (mut maps, mut boxes, mut own) = (vec![Map::IDENTITY], Vec::new(), Vec::new());
        for g in &groups {
            let (x, map) = (g.shape.xfrm.clone().unwrap_or_default(), maps[maps.len() - 1]);
            boxes.push(map.apply(Boxed::of(&x)));
            maps.push(map.child(&x));
            own.push(x);
        }
        let map = maps[groups.len()];
        if !(map.sx > 0.0 && map.sy > 0.0 && map.sx.is_finite() && map.sy.is_finite()) {
            return None;
        }
        let x = crate::resolve_xfrm(doc, slide, f).unwrap_or_default();
        let was = map.apply(Boxed::of(&x));
        if !super::on_demand::is_here()
            && (super::on_demand::basic_geometry(&super::shapes::geometry_of(f), was.w, was.h).is_none()
                || super::on_demand::frame_has_math(f))
        {
            return None;
        }
        let to = d.fitted(slide, f, was, &boxes)?;
        // A size a fraction of a pixel off is how another font measures, not a change.
        if (to.w - was.w).abs() < 0.5 && (to.h - was.h).abs() < 0.5 {
            return None;
        }
        let b = map.undo(to);
        let mut last = Xfrm { x: px_emu(b.x), y: px_emu(b.y), width: px_emu(b.w), height: px_emu(b.h), ..x };
        let mut out = vec![(path.len(), last.clone())];
        for (depth, group) in groups.iter().enumerate().rev() {
            let FrameContent::Group { frames } = &group.content else { break };
            let mut kids = frames.clone();
            follow_mut(&mut kids, &path[depth + 1..depth + 2])?.shape.xfrm = Some(last);
            last = regrouped(&own[depth], &maps[depth], around(doc, slide, &kids)?);
            out.push((depth + 1, last.clone()));
        }
        Some(out)
    }
}
