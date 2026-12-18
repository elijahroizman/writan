// The slideshow, after main's PresentMode.tsx: full screen, hidden slides
// skipped, a click or the arrow keys play the slide's builds a step at a time
// and then move on with the next slide's transition, trigger shapes play
// their own sequence, linked objects open, and a slide set to advance after a
// time does so once its builds have played.
use super::*;

use crate::paint_transform::Affine;
use crate::slides_builds::{self as builds, Look, Rect, Target};
use office_engine::display::Item;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub struct Presentation {
    pub slide: usize,
    /// The slide being left while the next one's transition plays over it.
    from: Option<usize>,
    started: Instant,
    entered_fullscreen: bool,
    advance: Option<Task<()>>,
    /// The slide's build, its triggered sequences, and the triggered ones
    /// played, with how many build steps had played when each was clicked.
    steps: Vec<office_slides::AnimationStep>,
    triggers: Vec<office_slides::AnimationStep>,
    played: Vec<(usize, usize)>,
    /// Build steps played, and whether the last step plays now.
    done: usize,
    play: bool,
    step_started: Instant,
    /// Triggered sequences played on each slide, by slide id, for coming back.
    remembered: HashMap<String, Vec<(usize, usize)>>,
    /// Where each animated frame and paragraph is, in slide pixels.
    rects: HashMap<Target, Rect>,
}

impl Presentation {
    fn playback(&self) -> Vec<office_slides::AnimationStep> {
        builds::playback(&self.steps, &self.triggers, &self.played)
    }
    fn playback_done(&self) -> usize {
        self.done + self.played.len()
    }
    fn enter(
        &mut self,
        deck: &mut office_slides::view::SlidesView,
        host: &mut Host,
        slide: usize,
        built: bool,
    ) {
        if let Some(id) = deck.slide_id(self.slide) {
            self.remembered.insert(id, std::mem::take(&mut self.played));
        }
        self.slide = slide;
        let s = deck.slides().get(slide);
        self.steps = s.map(office_slides::animation_steps).unwrap_or_default();
        self.triggers = s
            .map(office_slides::interactive_animation_steps)
            .unwrap_or_default();
        self.played = deck
            .slide_id(slide)
            .and_then(|id| self.remembered.get(&id).cloned())
            .unwrap_or_default();
        if !built {
            self.played.retain(|p| p.1 == 0);
        }
        self.done = if built { self.steps.len() } else { 0 };
        self.play = false;
        self.step_started = Instant::now();
        self.rects = target_rects(deck, host, slide);
    }
}

/// Where each frame and each paragraph of animated text is on slide `index`.
fn target_rects(
    deck: &mut office_slides::view::SlidesView,
    host: &mut Host,
    index: usize,
) -> HashMap<Target, Rect> {
    let mut out = HashMap::new();
    let (scene, ranges) = deck.paint_by_frame(host, index);
    fn paragraphs(
        items: &[Item],
        (ox, oy): (f64, f64),
        frame: u32,
        out: &mut HashMap<Target, Rect>,
    ) {
        for it in items {
            if let Item::Group {
                x,
                y,
                w,
                h,
                id,
                items,
                ..
            } = it
            {
                let at = (ox + x, oy + y);
                if let Some(n) = id
                    .as_deref()
                    .and_then(|s| s.strip_prefix('p'))
                    .and_then(|n| n.parse().ok())
                {
                    out.insert(
                        (frame, Some(n)),
                        Rect {
                            x: at.0,
                            y: at.1,
                            w: *w,
                            h: *h,
                        },
                    );
                } else {
                    paragraphs(items, at, frame, out);
                }
            }
        }
    }
    for (id, r) in &ranges {
        let items = &scene.items[r.clone()];
        for it in items {
            if let Item::Group { x, y, w, h, .. } = it {
                out.entry((*id, None)).or_insert(Rect {
                    x: *x,
                    y: *y,
                    w: *w,
                    h: *h,
                });
            }
        }
        paragraphs(items, (0., 0.), *id, &mut out);
    }
    out
}

fn visible_slide(
    current: usize,
    len: usize,
    key: &str,
    visible: impl Fn(usize) -> bool,
) -> Option<usize> {
    match key {
        "escape" => None,
        "n" => (current + 1..len).find(|&i| visible(i)),
        "p" => (0..current).rev().find(|&i| visible(i)).or(Some(current)),
        "end" => (0..len).rev().find(|&i| visible(i)),
        "home" => (0..len).find(|&i| visible(i)),
        "left" | "up" | "pageup" | "backspace" => {
            (0..current).rev().find(|&i| visible(i)).or(Some(current))
        }
        "right" | "down" | "pagedown" | "space" | "enter" => {
            (current + 1..len).find(|&i| visible(i))
        }
        _ => Some(current),
    }
}

/// How long a slide's transition takes; none, cut and no transition take none.
pub fn transition_duration(t: &office_slides::Transition) -> u32 {
    if matches!(t.kind.as_str(), "" | "none" | "cut") {
        0
    } else {
        t.duration_ms.unwrap_or(700)
    }
}

/// A frame's part of a layer, or everything.
#[derive(Clone)]
pub enum Part {
    All,
    /// All but the hidden targets and those drawn on their own layers.
    Without(Rc<HashSet<Target>>),
    /// One target, moved, grown and turned as it looks now.
    Only(Target, Look, Rect),
}

/// A layer of the stage: a slide (or part of it), placed by `map` in slide
/// pixels, faded, and cut to `clip` rectangles of the stage.
#[derive(Clone)]
pub struct Layer {
    pub index: usize,
    pub part: Part,
    pub map: Affine,
    pub opacity: f32,
    pub clip: Option<Rc<Vec<Rect>>>,
}

/// Leaves out paragraph groups `pN` that `hide` names.
fn without_paragraphs(items: &[Item], hide: &dyn Fn(u32) -> bool) -> Vec<Item> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::Group {
                id, items: inner, ..
            } => {
                if let Some(n) = id
                    .as_deref()
                    .and_then(|s| s.strip_prefix('p'))
                    .and_then(|n| n.parse::<u32>().ok())
                    && hide(n)
                {
                    return None;
                }
                let mut g = it.clone();
                if let Item::Group { items, .. } = &mut g {
                    *items = without_paragraphs(inner, hide);
                }
                Some(g)
            }
            _ => Some(it.clone()),
        })
        .collect()
}

/// Keeps only paragraph group `pN`, with the groups around it.
fn only_paragraph(items: &[Item], n: u32) -> Vec<Item> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::Group {
                id, items: inner, ..
            } => {
                if id.as_deref() == Some(&format!("p{n}")) {
                    return Some(it.clone());
                }
                let kept = only_paragraph(inner, n);
                (!kept.is_empty()).then(|| {
                    let mut g = it.clone();
                    if let Item::Group { items, .. } = &mut g {
                        *items = kept;
                    }
                    g
                })
            }
            _ => None,
        })
        .collect()
}

impl Native {
    /// Draws a layer of the slideshow or the transition preview into `b`.
    pub fn show_layer(
        &mut self,
        b: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
        layer: &Layer,
    ) {
        let Model::Slides(deck) = &mut self.model else {
            return;
        };
        if layer.index >= deck.slides().len() {
            return;
        }
        let mut host = Host(window.text_system().clone());
        let (scene, ranges) = deck.paint_by_frame(&mut host, layer.index);
        self.styles.extend(deck.new_styles());
        let (w, h) = (scene.width, scene.height);
        let s = (f32::from(b.size.width) as f64 / w).min(f32::from(b.size.height) as f64 / h);
        let ox = f32::from(b.origin.x) as f64 + (f32::from(b.size.width) as f64 - w * s) / 2.;
        let oy = f32::from(b.origin.y) as f64 + (f32::from(b.size.height) as f64 - h * s) / 2.;
        let stage = Affine::scale(s, s).then(Affine::translate(ox, oy));
        let m = layer.map.then(stage);
        let mut items: Vec<Item> = Vec::new();
        let mut local = Affine::IDENTITY;
        let mut cut: Option<Rect> = None;
        match &layer.part {
            Part::All => items = scene.items,
            Part::Without(skip) => {
                let mut at = 0;
                for (id, r) in &ranges {
                    if at < r.start {
                        items.extend_from_slice(&scene.items[at..r.start]);
                    }
                    at = r.end.max(at);
                    if skip.contains(&(*id, None)) {
                        continue;
                    }
                    let hide = |n: u32| skip.contains(&(*id, Some(n)));
                    items.extend(without_paragraphs(&scene.items[r.clone()], &hide));
                }
                items.extend_from_slice(&scene.items[at.min(scene.items.len())..]);
            }
            Part::Only((frame, para), look, rect) => {
                let Some((_, r)) = ranges.iter().find(|(id, _)| id == frame) else {
                    return;
                };
                let frame_items = &scene.items[r.clone()];
                items = match para {
                    Some(n) => only_paragraph(frame_items, *n),
                    None => frame_items.to_vec(),
                };
                let (cx_, cy_) = (rect.x + rect.w / 2., rect.y + rect.h / 2.);
                local = Affine::translate(-cx_, -cy_)
                    .then(Affine::scale(look.scale, look.scale))
                    .then(Affine::rotate(look.turn))
                    .then(Affine::translate(cx_ + look.dx, cy_ + look.dy));
                if look.inset != [0.; 4] {
                    let [l, t, r2, b2] = look.inset;
                    cut = Some(Rect {
                        x: rect.x + rect.w * l,
                        y: rect.y + rect.h * t,
                        w: rect.w * (1. - l - r2).max(0.),
                        h: rect.h * (1. - t - b2).max(0.),
                    });
                }
            }
        }
        let styles = &self.styles;
        let doc = &deck.doc;
        let to_window = |r: &Rect, map: &Affine| {
            let (a, b2) = map.apply(r.x, r.y);
            let (c, d) = map.apply(r.x + r.w, r.y + r.h);
            ContentMask {
                bounds: Bounds::from_corners(
                    point(px(a.min(c) as f32), px(b2.min(d) as f32)),
                    point(px(a.max(c) as f32), px(b2.max(d) as f32)),
                ),
            }
        };
        let paint_all = |window: &mut Window, cx: &mut App| {
            let inner = cut.map(|c| to_window(&c, &m));
            window.with_content_mask(inner, |window| {
                // The slide's own white, under a whole slide.
                if matches!(layer.part, Part::All | Part::Without(_)) {
                    crate::paint_transform::paint(
                        window,
                        cx,
                        m,
                        &[Item::Rect {
                            x: 0.,
                            y: 0.,
                            w,
                            h,
                            fill: Some("#ffffff".into()),
                        }],
                        styles,
                        doc,
                    );
                }
                crate::paint_transform::paint(window, cx, local.then(m), &items, styles, doc)
            })
        };
        match &layer.clip {
            None => paint_all(window, cx),
            Some(rects) => {
                for r in rects.iter() {
                    window.with_content_mask(Some(to_window(r, &stage)), |window| {
                        paint_all(window, cx)
                    })
                }
            }
        }
    }
}

/// The incoming and outgoing slides of a transition at progress `p` (eased),
/// bottom first, as main's transitions.ts plays them.
pub fn transition_layers(
    t: &office_slides::Transition,
    p: f64,
    outgoing: Option<(usize, Part)>,
    incoming: (usize, Part),
    (w, h): (f64, f64),
) -> Vec<Layer> {
    let d = t.direction.as_deref().unwrap_or("l");
    let horizontal = matches!(d, "l" | "r");
    let sign = if matches!(d, "l" | "u") { 1. } else { -1. };
    let along = |share: f64| {
        if horizontal {
            Affine::translate(share * w, 0.)
        } else {
            Affine::translate(0., share * h)
        }
    };
    let squash = |k: f64| {
        let (sx, sy) = if horizontal {
            (k.max(0.001), 1.)
        } else {
            (1., k.max(0.001))
        };
        Affine::translate(-w / 2., -h / 2.)
            .then(Affine::scale(sx, sy))
            .then(Affine::translate(w / 2., h / 2.))
    };
    let layer =
        |(index, part): (usize, Part), map: Affine, opacity: f32, clip: Option<Vec<Rect>>| Layer {
            index,
            part,
            map,
            opacity,
            clip: clip.map(Rc::new),
        };
    let mut out = Vec::new();
    let still = |o: Option<(usize, Part)>, out: &mut Vec<Layer>| {
        if let Some(o) = o {
            out.push(layer(o, Affine::IDENTITY, 1., None))
        }
    };
    let rest = 1. - p;
    let turn = |q: f64| (q * std::f64::consts::FRAC_PI_2).cos();
    match t.kind.as_str() {
        "push" => {
            if let Some(o) = outgoing {
                out.push(layer(o, along(-sign * p), 1., None))
            }
            out.push(layer(incoming, along(sign * rest), 1., None));
        }
        "cover" => {
            still(outgoing, &mut out);
            out.push(layer(incoming, along(sign * rest), 1., None));
        }
        "uncover" => {
            out.push(layer(incoming, Affine::IDENTITY, 1., None));
            if let Some(o) = outgoing {
                out.push(layer(o, along(-sign * p), 1., None))
            }
        }
        "wipe" => {
            still(outgoing, &mut out);
            let r = match d {
                "r" => Rect {
                    x: 0.,
                    y: 0.,
                    w: w * p,
                    h,
                },
                "u" => Rect {
                    x: 0.,
                    y: h * rest,
                    w,
                    h: h * p,
                },
                "d" => Rect {
                    x: 0.,
                    y: 0.,
                    w,
                    h: h * p,
                },
                _ => Rect {
                    x: w * rest,
                    y: 0.,
                    w: w * p,
                    h,
                },
            };
            out.push(layer(incoming, Affine::IDENTITY, 1., Some(vec![r])));
        }
        "split" => {
            still(outgoing, &mut out);
            let r = Rect {
                x: w * rest / 2.,
                y: 0.,
                w: w * p,
                h,
            };
            out.push(layer(incoming, Affine::IDENTITY, 1., Some(vec![r])));
        }
        "zoom" => {
            still(outgoing, &mut out);
            let k = 0.2 + 0.8 * p;
            let grow = Affine::translate(-w / 2., -h / 2.)
                .then(Affine::scale(k, k))
                .then(Affine::translate(w / 2., h / 2.));
            out.push(layer(incoming, grow, p as f32, None));
        }
        "circle" => {
            still(outgoing, &mut out);
            out.push(layer(incoming, Affine::IDENTITY, 1., Some(circle(p, w, h))));
        }
        "dissolve" => {
            still(outgoing, &mut out);
            out.push(layer(
                incoming,
                Affine::IDENTITY,
                1.,
                Some(dissolve(p, w, h)),
            ));
        }
        "flip" => {
            if let Some(o) = outgoing {
                out.push(layer(o, squash(turn(p)), rest as f32, None))
            }
            out.push(layer(incoming, squash(turn(rest)), p as f32, None));
        }
        "cube" => {
            if let Some(o) = outgoing {
                out.push(layer(
                    o,
                    squash(turn(p)).then(along(-sign * p)),
                    (1. - 0.5 * p) as f32,
                    None,
                ))
            }
            out.push(layer(
                incoming,
                squash(turn(rest)).then(along(sign * rest)),
                (0.5 + 0.5 * p) as f32,
                None,
            ));
        }
        _ => {
            still(outgoing, &mut out);
            out.push(layer(incoming, Affine::IDENTITY, p as f32, None));
        }
    }
    out
}

/// A circle growing from the middle to past the corners, as horizontal strips.
fn circle(p: f64, w: f64, h: f64) -> Vec<Rect> {
    let r = p * 0.75 * ((w * w + h * h) / 2.).sqrt();
    let (cx, cy) = (w / 2., h / 2.);
    const STRIPS: usize = 48;
    let step = h / STRIPS as f64;
    (0..STRIPS)
        .filter_map(|i| {
            let (y0, y1) = (i as f64 * step, (i + 1) as f64 * step);
            // The strip's row nearest the middle is its widest.
            let dy = if y0 > cy {
                y0 - cy
            } else if y1 < cy {
                cy - y1
            } else {
                0.
            };
            (dy < r).then(|| {
                let half = (r * r - dy * dy).sqrt();
                Rect {
                    x: cx - half,
                    y: y0,
                    w: 2. * half,
                    h: step,
                }
            })
        })
        .collect()
}

/// Squares of the incoming slide showing in a scattered order, each row's
/// neighbours joined into one rectangle.
fn dissolve(p: f64, w: f64, h: f64) -> Vec<Rect> {
    const COLS: usize = 16;
    const ROWS: usize = 9;
    let (cw, ch) = (w / COLS as f64, h / ROWS as f64);
    let mut out = Vec::new();
    for r in 0..ROWS {
        let mut run: Option<usize> = None;
        for c in 0..=COLS {
            // A fixed scatter: each square's turn comes at its own share of the time.
            let shown = c < COLS && {
                let n = (r * COLS + c) as u64;
                let hash = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
                (hash % 1000) as f64 / 1000. < p
            };
            match (shown, run) {
                (true, None) => run = Some(c),
                (false, Some(start)) => {
                    out.push(Rect {
                        x: start as f64 * cw,
                        y: r as f64 * ch,
                        w: (c - start) as f64 * cw,
                        h: ch,
                    });
                    run = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// A stage of layers, `width` × `height`.
fn stage_of(cx: &Context<Workspace>, layers: Vec<Layer>, width: Pixels, height: Pixels) -> Div {
    let mut stage = div().relative().w(width).h(height).overflow_hidden();
    for layer in layers {
        let view = cx.entity();
        let opacity = layer.opacity;
        stage = stage.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .opacity(opacity)
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| {
                            view.update(cx, |a, cx| {
                                if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) {
                                    n.show_layer(b, w, cx, &layer)
                                }
                            })
                        },
                    )
                    .size_full(),
                ),
        );
    }
    stage
}

/// A whole slide, still.
pub fn still_slide(cx: &Context<Workspace>, index: usize, width: Pixels, height: Pixels) -> Div {
    stage_of(
        cx,
        vec![Layer {
            index,
            part: Part::All,
            map: Affine::IDENTITY,
            opacity: 1.,
            clip: None,
        }],
        width,
        height,
    )
}

/// The inspector's preview of slide `to`'s transition from `from`, or `None`
/// once it has played. Without a slide before, it plays from black.
#[allow(clippy::too_many_arguments)]
pub fn transition_stage(
    cx: &Context<Workspace>,
    t: &office_slides::Transition,
    elapsed: Duration,
    from: Option<usize>,
    to: usize,
    slide: (f64, f64),
    width: Pixels,
    height: Pixels,
) -> Option<Div> {
    let ms = transition_duration(t);
    if ms == 0 || elapsed >= Duration::from_millis(ms.into()) {
        return None;
    }
    let p = builds::ease_in_out(elapsed.as_secs_f64() * 1000. / ms as f64);
    let size = slide;
    let layers = transition_layers(t, p, from.map(|i| (i, Part::All)), (to, Part::All), size);
    Some(stage_of(cx, layers, width, height))
}

impl Workspace {
    pub fn play(&mut self, from_start: bool, w: &mut Window, cx: &mut Context<Self>) {
        let mut host = Host(w.text_system().clone());
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Slides(deck) = &mut n.model else {
            return;
        };
        if deck.selection().editing.is_some() {
            deck.end_edit();
        }
        let start = if from_start {
            0
        } else {
            deck.selection().active
        };
        let Some(slide) = (start..deck.slides().len()).find(|&i| !deck.slides()[i].hidden) else {
            self.status = "No visible slides to present".into();
            cx.notify();
            return;
        };
        let entered_fullscreen = !w.is_fullscreen();
        let mut show = Presentation {
            slide,
            from: None,
            started: Instant::now(),
            entered_fullscreen,
            advance: None,
            steps: Vec::new(),
            triggers: Vec::new(),
            played: Vec::new(),
            done: 0,
            play: false,
            step_started: Instant::now(),
            remembered: HashMap::new(),
            rects: HashMap::new(),
        };
        show.enter(deck, &mut host, slide, false);
        self.presentation = Some(show);
        self.schedule_show(w, cx);
        self.focus.focus(w, cx);
        if entered_fullscreen {
            w.toggle_fullscreen()
        }
        self.redraw(w, cx)
    }

    /// Ends the show on the slide shown, as main's onExit does.
    fn end_show(&mut self, show: Presentation, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let Model::Slides(deck) = &mut n.model
            && show.slide < deck.slides().len()
        {
            deck.set_active(show.slide)
        }
        if show.entered_fullscreen && w.is_fullscreen() {
            w.toggle_fullscreen()
        }
        self.redraw(w, cx)
    }

    pub fn navigate_show(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut show) = self.presentation.take() else {
            return;
        };
        let forward = matches!(key, "right" | "down" | "pagedown" | "space" | "enter" | "n");
        let backward = matches!(key, "left" | "up" | "pageup" | "backspace" | "p");
        // A step of the build plays before the show moves on.
        if forward && show.done < show.steps.len() {
            show.done += 1;
            show.play = true;
            show.step_started = Instant::now();
            self.presentation = Some(show);
            self.schedule_show(w, cx);
            return self.redraw(w, cx);
        }
        if backward && let Some(k) = builds::back(&show.steps, show.done) {
            show.played.retain(|p| p.1 <= k);
            show.done = k;
            show.play = false;
            self.presentation = Some(show);
            self.schedule_show(w, cx);
            return self.redraw(w, cx);
        }
        let mut host = Host(w.text_system().clone());
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Slides(deck) = &mut n.model else {
            return;
        };
        let len = deck.slides().len();
        let next = visible_slide(show.slide, len, key, |i| !deck.slides()[i].hidden);
        match next {
            None if key == "escape" => return self.end_show(show, w, cx),
            None => {}
            Some(slide) if slide != show.slide => {
                // Only moving forward plays the next slide's transition.
                show.from = forward.then_some(show.slide);
                show.started = Instant::now();
                let jump = matches!(key, "home" | "end");
                show.enter(deck, &mut host, slide, backward);
                if jump {
                    show.from = None;
                }
            }
            Some(_) => {}
        }
        self.presentation = Some(show);
        self.schedule_show(w, cx);
        self.redraw(w, cx)
    }

    /// The time until what plays now has finished: the step that just
    /// played, or the slide's transition.
    fn settling(&self) -> Duration {
        let Some(show) = &self.presentation else {
            return Duration::ZERO;
        };
        if show.play {
            let steps = show.playback();
            return builds::length(
                show.playback_done()
                    .checked_sub(1)
                    .and_then(|i| steps.get(i)),
            );
        }
        if show.done == 0
            && show.from.is_some()
            && let Some(File::Other(n)) = self.tabs.get(self.active)
            && let Model::Slides(deck) = &n.model
            && let Some(t) = deck
                .slides()
                .get(show.slide)
                .and_then(office_slides::transition)
        {
            return Duration::from_millis(transition_duration(&t).into())
                .saturating_sub(show.started.elapsed());
        }
        Duration::ZERO
    }

    /// Plays the build's automatic steps, then advances after the slide's
    /// time, as main does. Dropping the task cancels it on any move.
    fn schedule_show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let settling = self.settling();
        let Some(show) = &mut self.presentation else {
            return;
        };
        show.advance = None;
        let (slide, done, played) = (show.slide, show.done, show.played.len());
        let auto = show.steps.get(show.done).is_some_and(|s| s.auto);
        let wait = if auto {
            settling
        } else {
            if show.done < show.steps.len() {
                return;
            }
            let Some(File::Other(n)) = self.tabs.get(self.active) else {
                return;
            };
            let Model::Slides(deck) = &n.model else {
                return;
            };
            let slides = deck.slides();
            if !slides.iter().skip(slide + 1).any(|s| !s.hidden) {
                return;
            }
            let Some(after) = slides
                .get(slide)
                .and_then(office_slides::transition)
                .and_then(|t| t.after_ms)
            else {
                return;
            };
            Duration::from_millis(after.into()) + settling
        };
        let Some(show) = &mut self.presentation else {
            return;
        };
        show.advance = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ =
                this.update_in(cx, |app, w, cx| {
                    if app.presentation.as_ref().is_some_and(|p| {
                        p.slide == slide && p.done == done && p.played.len() == played
                    }) {
                        app.navigate_show("right", w, cx)
                    }
                });
        }));
    }

    fn click_stage(&mut self, event: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let size = w.viewport_size();
        let mut host = Host(w.text_system().clone());
        let Some(show) = &self.presentation else {
            return;
        };
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Model::Slides(deck) = &mut n.model else {
            return;
        };
        if show.slide >= deck.slides().len() {
            return;
        }
        let (width, height) = deck.size();
        let scale = (f64::from(f32::from(size.width)) / width)
            .min(f64::from(f32::from(size.height)) / height);
        let x = f64::from(f32::from(event.position.x - size.width / 2.)) / scale + width / 2.;
        let y = f64::from(f32::from(event.position.y - size.height / 2.)) / scale + height / 2.;
        let elements = deck.elements(&mut host, show.slide);
        let hidden = builds::hidden_after(&show.playback(), show.playback_done());
        // Linked objects open, topmost first; video links play in the browser.
        if let Some(link) = hit(&elements, x, y, &hidden, &|e| {
            e.link
                .as_ref()
                .and_then(|l| l.url.as_deref())
                .is_some_and(crate::slides::allowed_link)
        })
        .and_then(|e| e.link.as_ref()?.url.clone())
        {
            cx.open_url(&link);
            return;
        }
        // A trigger shape plays its own sequence, once.
        let triggers: Vec<(String, usize)> = show
            .triggers
            .iter()
            .enumerate()
            .filter_map(|(at, s)| Some((s.trigger?.to_string(), at)))
            .collect();
        if let Some(e) = hit(&elements, x, y, &hidden, &|e| {
            triggers.iter().any(|t| t.0 == e.id)
        }) {
            let at = triggers.iter().find(|t| t.0 == e.id).map(|t| t.1);
            let Some(show) = &mut self.presentation else {
                return;
            };
            if let Some(at) = at
                && !show.played.iter().any(|p| p.0 == at)
            {
                show.played.push((at, show.done));
                show.play = true;
                show.step_started = Instant::now();
                self.schedule_show(w, cx);
                self.redraw(w, cx);
            }
            return;
        }
        let built = show.done >= show.steps.len();
        if built
            && office_slides::transition(&deck.slides()[show.slide]).is_some_and(|t| !t.on_click)
        {
            return;
        }
        let last = !(show.slide + 1..deck.slides().len()).any(|i| !deck.slides()[i].hidden);
        if built && last {
            return self.navigate_show("escape", w, cx);
        }
        self.navigate_show("right", w, cx)
    }

    pub fn stage(&self, show: &Presentation, w: &mut Window, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let Model::Slides(v) = &n.model else {
            return div();
        };
        let slide = show.slide;
        let size = w.viewport_size();
        let (sw, sh) = v.size();
        let scale = (f32::from(size.width) / sw as f32).min(f32::from(size.height) / sh as f32);
        let (width, height) = (px(sw as f32 * scale), px(sh as f32 * scale));
        // The build: what's hidden, and what moves in the step playing now.
        let steps = show.playback();
        let done = show.playback_done();
        let playing = show
            .play
            .then(|| done.checked_sub(1).and_then(|i| steps.get(i)))
            .flatten();
        let ms = show.step_started.elapsed().as_secs_f64() * 1000.;
        let mut moving: Vec<(Target, Look, Rect)> = Vec::new();
        if let Some(step) = playing {
            for e in &step.effects {
                let t = builds::target(e);
                let Some(&rect) = show.rects.get(&t) else {
                    continue;
                };
                if let Some(look) = builds::effect_look(e, ms, rect, (sw, sh)) {
                    moving.retain(|m| m.0 != t);
                    moving.push((t, look, rect));
                }
            }
        }
        let finished =
            playing.is_some() && moving.is_empty() && ms > builds::step_ms(playing) as f64;
        let mut hidden = builds::hidden_after(
            &steps,
            if playing.is_some() && !finished {
                done - 1
            } else {
                done
            },
        );
        if let Some(step) = playing.filter(|_| !finished) {
            w.request_animation_frame();
            // Exits rest hidden and entrances shown once their own effect ends.
            for e in &step.effects {
                let t = builds::target(e);
                if ms >= (e.delay_ms + e.duration_ms) as f64 {
                    match e.class.as_str() {
                        "entr" => {
                            hidden.remove(&t);
                        }
                        "exit" => {
                            hidden.insert(t);
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut skip: HashSet<Target> = hidden.clone();
        skip.extend(moving.iter().map(|m| m.0));
        let skip = Rc::new(skip);
        let mut current = vec![Layer {
            index: slide,
            part: Part::Without(skip),
            map: Affine::IDENTITY,
            opacity: 1.,
            clip: None,
        }];
        for (t, look, rect) in moving {
            current.push(Layer {
                index: slide,
                part: Part::Only(t, look, rect),
                map: Affine::IDENTITY,
                opacity: look.opacity,
                clip: None,
            });
        }
        let transition = v
            .slides()
            .get(slide)
            .and_then(office_slides::transition)
            .filter(|_| show.from.is_some());
        let stage = match transition {
            Some(t)
                if show.started.elapsed()
                    < Duration::from_millis(transition_duration(&t).into()) =>
            {
                w.request_animation_frame();
                let p = builds::ease_in_out(
                    show.started.elapsed().as_secs_f64() * 1000. / transition_duration(&t) as f64,
                );
                let out = show.from.filter(|i| *i < v.slides().len()).map(|i| {
                    // The slide left shows as it was left: built to its end.
                    let steps = office_slides::animation_steps(&v.slides()[i]);
                    let hidden = builds::hidden_after(&steps, steps.len());
                    (i, Part::Without(Rc::new(hidden)))
                });
                let mut layers =
                    transition_layers(&t, p, out, (slide, current[0].part.clone()), (sw, sh));
                // Objects mid-effect ride on top of the incoming slide.
                layers.extend(current.into_iter().skip(1));
                stage_of(cx, layers, width, height)
            }
            _ => stage_of(cx, current, width, height),
        };
        let shown = (0..v.slides().len())
            .filter(|&i| !v.slides()[i].hidden)
            .count();
        let position = (0..=slide).filter(|&i| !v.slides()[i].hidden).count();
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(black())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click_stage))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|a, _, w, cx| a.navigate_show("left", w, cx)),
            )
            .child(stage)
            .child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .right(px(20.))
                    .text_size(px(12.))
                    .text_color(rgba(0xffffff70))
                    .child(format!("{position} / {shown} · Esc to exit")),
            )
    }
}

/// Whether `(x, y)` is inside an object's box, turned with it.
fn inside(e: &office_slides::view::Element, x: f64, y: f64) -> bool {
    let (s, c) = (-e.rotation).to_radians().sin_cos();
    let (dx, dy) = (x - e.x - e.width / 2., y - e.y - e.height / 2.);
    let (lx, ly) = (dx * c - dy * s, dx * s + dy * c);
    lx.abs() <= e.width / 2. && ly.abs() <= e.height / 2.
}

/// The topmost object `pick` accepts at a point, inside groups too; objects a
/// build hides aren't hit.
fn hit<'a>(
    elements: &'a [office_slides::view::Element],
    x: f64,
    y: f64,
    hidden: &HashSet<Target>,
    pick: &dyn Fn(&office_slides::view::Element) -> bool,
) -> Option<&'a office_slides::view::Element> {
    for e in elements.iter().rev() {
        if e.id
            .parse::<u32>()
            .is_ok_and(|id| hidden.contains(&(id, None)))
        {
            continue;
        }
        if let Some(child) = hit(&e.children, x, y, hidden, pick) {
            return Some(child);
        }
        if pick(e) && inside(e, x, y) {
            return Some(e);
        }
    }
    None
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn hidden_slides_are_skipped_in_both_directions() {
    let next = |i, k| visible_slide(i, 5, k, |i| matches!(i, 1 | 3));
    assert_eq!(next(1, "right"), Some(3));
    assert_eq!(next(3, "pageup"), Some(1));
    assert_eq!(next(1, "left"), Some(1));
    assert_eq!(next(3, "space"), None);
    assert_eq!(next(1, "escape"), None);
    assert_eq!(next(3, "home"), Some(1));
    assert_eq!(next(1, "end"), Some(3));
}

#[cfg(test)]
mod transition_tests {
    use super::*;

    fn t(kind: &str, direction: &str) -> office_slides::Transition {
        office_slides::Transition {
            kind: kind.into(),
            direction: Some(direction.into()),
            duration_ms: None,
            on_click: true,
            after_ms: None,
        }
    }

    #[::core::prelude::v1::test]
    fn every_transition_of_main_moves_the_slides() {
        assert_eq!(transition_duration(&t("push", "u")), 700);
        assert_eq!(transition_duration(&t("cut", "l")), 0);
        let size = (1000., 500.);
        let layers = |kind: &str, p: f64| {
            transition_layers(&t(kind, "l"), p, Some((0, Part::All)), (1, Part::All), size)
        };
        // Push: the new slide comes in from the right and the old one leaves left.
        let push = layers("push", 0.25);
        assert_eq!(push[0].map.apply(0., 0.).0, -250.);
        assert_eq!(push[1].map.apply(0., 0.).0, 750.);
        // Uncover: the old slide is on top.
        assert_eq!(layers("uncover", 0.5)[1].index, 0);
        // Wipe from the right reveals the right part first.
        let wipe = layers("wipe", 0.3);
        let r = wipe[1].clip.as_ref().unwrap()[0];
        assert!((r.x - 700.).abs() < 1e-9 && (r.w - 300.).abs() < 1e-9);
        // Flip squeezes the new slide open and fades it in.
        let flip = layers("flip", 0.5);
        assert!((flip[1].map.a - (0.25f64 * std::f64::consts::PI).cos()).abs() < 1e-9);
        assert_eq!(flip[1].opacity, 0.5);
        // Circle and dissolve uncover more as they go, and all of it at the end.
        let area = |rs: &[Rect]| rs.iter().map(|r| r.w * r.h).sum::<f64>();
        assert!(area(&circle(0.3, 1000., 500.)) < area(&circle(0.6, 1000., 500.)));
        assert!((area(&dissolve(1., 1000., 500.)) - 500_000.).abs() < 1.);
        assert!(dissolve(0., 1000., 500.).is_empty());
        // Unknown kinds fade, as on main.
        assert_eq!(layers("wheel", 0.4)[1].opacity, 0.4);
    }

    #[::core::prelude::v1::test]
    fn paragraphs_hide_and_show_one_at_a_time() {
        let group = |id: &str, items: Vec<Item>| Item::Group {
            x: 0.,
            y: 0.,
            w: 10.,
            h: 10.,
            rot: 0.,
            fh: false,
            fv: false,
            clip: false,
            id: Some(id.into()),
            items,
        };
        let rect = Item::Rect {
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
            fill: Some("#000".into()),
        };
        let frame = vec![group(
            "7",
            vec![rect.clone(), group("p0", vec![]), group("p1", vec![])],
        )];
        let kept = without_paragraphs(&frame, &|n| n == 0);
        let Item::Group { items, .. } = &kept[0] else {
            panic!()
        };
        assert_eq!(items.len(), 2);
        let only = only_paragraph(&frame, 1);
        let Item::Group { items, .. } = &only[0] else {
            panic!()
        };
        assert_eq!(items.len(), 1);
    }
}
