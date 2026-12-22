//! Text boxes that resize to fit their text (`a:spAutoFit`): the size PowerPoint gives one when its
//! text or width changes, and which edge stays where it is. A file's own sizes stay until then.

use office_core::model::{Frame, FrameContent, Slide};
use office_core::xml::ns;
use office_engine::flow::BlockBox;
use office_engine::measure::Measurer;
use office_engine::para::{Align, Ctx};

use super::commands::{frame_math_tag, px_emu, xfrm_of};
use super::draw::{Boxed, Drawer};
use super::text::{self, Body, TextFlow};
use super::{SStep, SlidesView};

/// How much taller than the text it draws PowerPoint makes the box, as the sizes it saves show: a
/// line of text of size `s` counts as 1.21167 `s`, spacing and widths as much more, and all of it as
/// 0.071 pt more.
const SHARE: f64 = 1.21167 / text::LINE_EM;
const EXTRA: f64 = 0.071 * 96.0 / 72.0;

impl Drawer<'_, '_, '_> {
    /// The box a frame that fits its text needs, now that it's in `b`.
    fn fitted(&mut self, slide: &Slide, f: &Frame, b: Boxed) -> Option<Boxed> {
        let FrameContent::Shape { text: Some(body), connector: false } = &f.content else { return None };
        // How PowerPoint sizes a box with columns isn't known here: it keeps its size.
        let settings = text::cascade(self.doc, self.art, slide, f).body();
        if !settings.fits || settings.columns > 1 || frame_math_tag(f).is_some() {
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
        let side = |s: u8| s as f64 / 2.0;
        let align = flow.flow.blocks.iter().find_map(|b| if let BlockBox::Para(p) = b { Some((p.spec.align, p.spec.rtl)) } else { None });
        let start = match align {
            Some((Align::Center, _)) => 0.5,
            Some((Align::Right, false) | (Align::Left | Align::Justify, true)) => 1.0,
            _ => 0.0,
        };
        let top = side(settings.anchor);
        let (fx, fy) = match settings.vertical {
            90 => (1.0 - top, start),
            270 => (top, 1.0 - start),
            _ => (start, top),
        };
        let (was, now) = (b.point(fx, fy), to.point(fx, fy));
        (to.x, to.y) = (to.x + was.0 - now.0, to.y + was.1 - now.1);
        Some(to)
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
    let [l, t, r, b] = body.insets;
    // The space after the last paragraph doesn't count.
    (length * SHARE + EXTRA + l + r, (flow.flow.height - after) * SHARE + EXTRA + t + b)
}

/// Whether a frame can fit its text: it says so itself, or it's a placeholder, which can inherit it.
fn can_fit(f: &Frame) -> bool {
    let FrameContent::Shape { text: Some(body), .. } = &f.content else { return false };
    let own = body.origin.get().and_then(|o| o.child(ns::A, "bodyPr"));
    f.placeholder.is_some() || own.is_some_and(|b| b.child(ns::A, "spAutoFit").is_some())
}

/// The frames in both `before` and `after` that can fit their text, when it changed but not their
/// size, by id.
fn retyped(before: &Slide, after: &Slide) -> Vec<u32> {
    let mut out = Vec::new();
    for f in after.frames.iter().filter(|f| can_fit(f)) {
        let Some(was) = before.frames.iter().find(|b| b.id == f.id) else { continue };
        if was.shape.xfrm == f.shape.xfrm && super::commands::content_changed(was, f) {
            out.push(f.id);
        }
    }
    out
}

impl SlidesView {
    /// Notes the frames whose text a change here changed, for [`Self::fit_text`].
    pub(super) fn note_retyped(&mut self, steps: &[SStep]) {
        for s in steps {
            if let SStep::Slide { index, before, after } = s {
                self.to_fit.extend(retyped(before, after).into_iter().map(|id| (*index, id)));
            }
        }
    }

    /// After a command: gives the text boxes it changed that fit their text the size they need, as
    /// part of the same change.
    pub fn fit_text(&mut self, host: &mut dyn Measurer) {
        for (index, id) in std::mem::take(&mut self.to_fit) {
            let SlidesView { doc, art, tables, measure, styles, cache, graphics, .. } = self;
            let Some(slide) = super::slides_of(doc).get(index) else { continue };
            let Some(at) = slide.frames.iter().position(|f| f.id == id) else { continue };
            let mut ctx = Ctx { host, measure, styles };
            let mut d = Drawer { doc, art, tables, ctx: &mut ctx, cache, graphics, caret: None };
            let f = &slide.frames[at];
            let was = d.boxed(slide, f, super::draw::Map::IDENTITY);
            let Some(to) = d.fitted(slide, f, was) else { continue };
            // A size a fraction of a pixel off is how another font measures, not a change.
            if (to.w - was.w).abs() < 0.5 && (to.h - was.h).abs() < 0.5 {
                continue;
            }
            let before = slide.clone();
            let mut x = f.shape.xfrm.clone().unwrap_or_else(|| xfrm_of(&was));
            (x.x, x.y, x.width, x.height) = (px_emu(to.x), px_emu(to.y), px_emu(to.w), px_emu(to.h));
            self.slides_mut()[index].frames[at].shape.xfrm = Some(x);
            self.touch(index);
            let step = SStep::Slide { index, before: Box::new(before), after: Box::new(self.slides()[index].clone()) };
            self.shared_made(std::slice::from_ref(&step));
            self.history.join(vec![step]);
        }
    }
}
