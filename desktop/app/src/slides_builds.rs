// Object animations in the slideshow, after main's editors/pptx/animations.ts:
// which frames and paragraphs show after each step, and how an effect looks
// while it plays. Fly moves in from its side, Wipe and Split uncover, Zoom
// grows, Appear shows at once and other entrances fade; exits play their
// entrance backwards; Spin turns and other emphasis effects pulse. Motion
// paths do not move, as on main.
use office_slides::{AnimationStep, Effect};
use std::collections::HashSet;
use std::time::Duration;

/// What an effect animates: a frame, or one paragraph of its text.
pub type Target = (u32, Option<u32>);

pub fn target(e: &Effect) -> Target {
    (e.frame, e.paragraph)
}

/// How long a step takes, from its start to its last effect's end.
pub fn step_ms(step: Option<&AnimationStep>) -> u32 {
    step.map_or(0, |s| {
        s.effects
            .iter()
            .map(|e| e.delay_ms + e.duration_ms)
            .max()
            .unwrap_or(0)
    })
}

/// The steps that play by themselves when the slide comes up.
pub fn leading(steps: &[AnimationStep]) -> usize {
    steps.iter().take_while(|s| s.auto).count()
}

/// Where going back from `done` steps lands: the click before, or `None` for the slide before.
pub fn back(steps: &[AnimationStep], done: usize) -> Option<usize> {
    let lead = leading(steps);
    (lead..done.min(steps.len()))
        .rev()
        .find(|&k| !steps[k].auto)
}

/// The targets hidden once `done` steps have played: one whose first effect
/// is an entrance is hidden until it plays, and an exit hides it.
pub fn hidden_after(steps: &[AnimationStep], done: usize) -> HashSet<Target> {
    let mut hidden = HashSet::new();
    let mut seen = HashSet::new();
    for e in steps.iter().flat_map(|s| &s.effects) {
        if seen.insert(target(e)) && e.class == "entr" {
            hidden.insert(target(e));
        }
    }
    for e in steps.iter().take(done).flat_map(|s| &s.effects) {
        match e.class.as_str() {
            "entr" => {
                hidden.remove(&target(e));
            }
            "exit" => {
                hidden.insert(target(e));
            }
            _ => {}
        }
    }
    hidden
}

/// Main's playback order: the build's steps with the triggered steps already
/// played placed where their click happened, then the triggered steps still
/// to come, which hide their entrances without taking clicks of their own.
pub fn playback(
    steps: &[AnimationStep],
    triggers: &[AnimationStep],
    played: &[(usize, usize)],
) -> Vec<AnimationStep> {
    let mut out = Vec::new();
    let mut cursor = 0;
    for &(at, after) in played {
        let after = after.min(steps.len());
        if after >= cursor {
            out.extend_from_slice(&steps[cursor..after]);
            cursor = after;
        }
        if let Some(s) = triggers.get(at) {
            out.push(s.clone())
        }
    }
    out.extend_from_slice(&steps[cursor.min(steps.len())..]);
    for (at, s) in triggers.iter().enumerate() {
        if !played.iter().any(|p| p.0 == at) {
            out.push(s.clone())
        }
    }
    out
}

/// A rectangle in slide pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// How a target draws while its effect plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub opacity: f32,
    /// Moved, in slide pixels.
    pub dx: f64,
    pub dy: f64,
    /// Grown about its centre.
    pub scale: f64,
    /// Turned about its centre, in degrees.
    pub turn: f64,
    /// The part that shows, as shares of each side cut off: left, top, right, bottom.
    pub inset: [f64; 4],
}

impl Look {
    pub const REST: Look = Look {
        opacity: 1.,
        dx: 0.,
        dy: 0.,
        scale: 1.,
        turn: 0.,
        inset: [0.; 4],
    };
}

/// CSS's cubic-bezier timing: the progress at time share `t`.
pub fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    let curve = |a: f64, b: f64, s: f64| {
        3. * a * s * (1. - s).powi(2) + 3. * b * s * s * (1. - s) + s.powi(3)
    };
    // Find s with curve_x(s) = t by bisection; it rises monotonically.
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.;
        if curve(x1, x2, mid) < t {
            lo = mid
        } else {
            hi = mid
        }
    }
    curve(y1, y2, (lo + hi) / 2.)
}
pub fn ease_out(t: f64) -> f64 {
    bezier(0., 0., 0.58, 1., t)
}
pub fn ease_in(t: f64) -> f64 {
    bezier(0.42, 0., 1., 1., t)
}
pub fn ease_in_out(t: f64) -> f64 {
    bezier(0.42, 0., 0.58, 1., t)
}

const TOP: u32 = 1;
const RIGHT: u32 = 2;
const BOTTOM: u32 = 4;
const LEFT: u32 = 8;

/// An entrance or emphasis at progress `p` (0 to 1, already eased), as main's
/// keyframes; `None` for a motion path, which doesn't move.
pub fn keyframe(e: &Effect, p: f64, frame: Rect, slide: (f64, f64)) -> Option<Look> {
    let mut look = Look::REST;
    match e.class.as_str() {
        "path" => return None,
        "emph" => {
            if e.preset == 8 {
                look.turn = 360. * p
            } else {
                // Up to 1.1 and back.
                look.scale = 1. + 0.1 * (1. - (2. * p - 1.).abs())
            }
            return Some(look);
        }
        _ => {}
    }
    let side = if e.subtype == 0 { BOTTOM } else { e.subtype };
    match e.preset {
        1 => look.opacity = if p >= 0.99 { 1. } else { 0. },
        2 => {
            let dx = if side & LEFT != 0 {
                -(frame.x + frame.w)
            } else if side & RIGHT != 0 {
                slide.0 - frame.x
            } else {
                0.
            };
            let dy = if side & TOP != 0 {
                -(frame.y + frame.h)
            } else if side & BOTTOM != 0 {
                slide.1 - frame.y
            } else {
                0.
            };
            look.dx = dx * (1. - p);
            look.dy = dy * (1. - p);
        }
        22 => {
            // A wipe from the bottom shows the bottom first: the top edge is cut all the way down.
            let rest = 1. - p;
            look.inset = if side & BOTTOM != 0 {
                [0., rest, 0., 0.]
            } else if side & TOP != 0 {
                [0., 0., 0., rest]
            } else if side & RIGHT != 0 {
                [rest, 0., 0., 0.]
            } else {
                [0., 0., rest, 0.]
            };
        }
        16 => {
            let rest = (1. - p) / 2.;
            look.inset = [rest, 0., rest, 0.]
        }
        23 | 53 => {
            look.scale = 0.3 + 0.7 * p;
            look.opacity = p as f32;
        }
        _ => look.opacity = p as f32,
    }
    Some(look)
}

/// What an effect of the playing step does `ms` after the step started:
/// `Some(look)` while it moves, `None` once it rests, and for an entrance not
/// started yet, a hidden look (main fills it backwards).
pub fn effect_look(e: &Effect, ms: f64, frame: Rect, slide: (f64, f64)) -> Option<Look> {
    let start = e.delay_ms as f64;
    let length = (e.duration_ms as f64).max(1.);
    let t = (ms - start) / length;
    let exit = e.class == "exit";
    if t >= 1. {
        return None;
    }
    if t < 0. {
        return (e.class == "entr").then_some(Look {
            opacity: 0.,
            ..Look::REST
        });
    }
    if exit {
        // An exit plays its entrance backwards.
        keyframe(e, 1. - ease_in(t), frame, slide)
    } else {
        keyframe(e, ease_out(t), frame, slide)
    }
}

/// The time until what plays now has finished.
pub fn length(step: Option<&AnimationStep>) -> Duration {
    Duration::from_millis(step_ms(step).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(frame: u32, class: &str, preset: u32, paragraph: Option<u32>) -> Effect {
        Effect {
            frame,
            class: class.into(),
            preset,
            subtype: 8,
            delay_ms: 0,
            duration_ms: 500,
            paragraph,
        }
    }
    fn step(auto: bool, effects: Vec<Effect>) -> AnimationStep {
        AnimationStep {
            auto,
            effects,
            trigger: None,
        }
    }

    #[::core::prelude::v1::test]
    fn clicks_reveal_targets_in_order_and_back_steps_return() {
        let steps = vec![
            step(true, vec![effect(1, "entr", 10, None)]),
            step(false, vec![effect(2, "entr", 2, Some(0))]),
            step(false, vec![effect(2, "entr", 2, Some(1))]),
            step(false, vec![effect(1, "exit", 10, None)]),
        ];
        assert_eq!(leading(&steps), 1);
        assert_eq!(
            hidden_after(&steps, 0),
            HashSet::from([(1, None), (2, Some(0)), (2, Some(1))])
        );
        assert_eq!(hidden_after(&steps, 2), HashSet::from([(2, Some(1))]));
        assert_eq!(hidden_after(&steps, 4), HashSet::from([(1, None)]));
        assert_eq!(back(&steps, 4), Some(3));
        assert_eq!(back(&steps, 2), Some(1));
        assert_eq!(back(&steps, 1), None);
    }

    #[::core::prelude::v1::test]
    fn triggered_steps_sit_where_their_click_happened() {
        let steps = vec![
            step(false, vec![effect(1, "entr", 10, None)]),
            step(false, vec![effect(2, "entr", 10, None)]),
        ];
        let triggers = vec![
            step(false, vec![effect(3, "entr", 10, None)]),
            step(false, vec![effect(4, "entr", 10, None)]),
        ];
        let order = |p: &[(usize, usize)]| -> Vec<u32> {
            playback(&steps, &triggers, p)
                .iter()
                .map(|s| s.effects[0].frame)
                .collect()
        };
        assert_eq!(order(&[]), [1, 2, 3, 4]);
        assert_eq!(order(&[(1, 1)]), [1, 4, 2, 3]);
        // Pending triggered entrances stay hidden.
        assert!(hidden_after(&playback(&steps, &triggers, &[]), 2).contains(&(3, None)));
    }

    #[::core::prelude::v1::test]
    fn effects_follow_mains_keyframes() {
        let slide = (1000., 500.);
        let frame = Rect {
            x: 100.,
            y: 100.,
            w: 200.,
            h: 100.,
        };
        // Fly from the left starts off the slide and lands.
        let fly = effect(2, "entr", 2, None);
        let start = keyframe(&fly, 0., frame, slide).unwrap();
        assert_eq!(start.dx, -300.);
        assert_eq!(keyframe(&fly, 1., frame, slide).unwrap().dx, 0.);
        // A wipe from the bottom shows the bottom first.
        let mut wipe = effect(2, "entr", 22, None);
        wipe.subtype = 4;
        assert_eq!(
            keyframe(&wipe, 0.25, frame, slide).unwrap().inset,
            [0., 0.75, 0., 0.]
        );
        // Spin turns; other emphasis pulses.
        let spin = effect(2, "emph", 8, None);
        assert_eq!(keyframe(&spin, 0.5, frame, slide).unwrap().turn, 180.);
        let pulse = effect(2, "emph", 6, None);
        assert!((keyframe(&pulse, 0.5, frame, slide).unwrap().scale - 1.1).abs() < 1e-9);
        // An entrance waits hidden; an exit plays backwards and then rests hidden.
        let mut late = effect(2, "entr", 10, None);
        late.delay_ms = 200;
        assert_eq!(
            effect_look(&late, 100., frame, slide).map(|l| l.opacity),
            Some(0.)
        );
        let exit = effect(2, "exit", 10, None);
        let mid = effect_look(&exit, 250., frame, slide).unwrap();
        assert!(mid.opacity > 0. && mid.opacity < 1.);
        assert!(effect_look(&exit, 600., frame, slide).is_none());
        assert!(keyframe(&effect(2, "path", 0, None), 0.5, frame, slide).is_none());
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(step_ms(Some(&step(false, vec![late]))), 700);
    }
}
