// Object animations in the slideshow, after main's editors/pptx/animations.ts:
// which frames show after each click, and how an entrance or exit looks while
// it plays. Fly moves in from its side, Appear shows at once, and other
// effects fade. Emphasis effects and motion paths do not move. Effects on
// single paragraphs act on the whole frame.
use office_slides::{AnimationStep, Effect};
use std::collections::HashSet;
use std::time::Duration;

/// Steps that play by themselves when the slide comes up.
pub fn leading(steps: &[AnimationStep]) -> usize {
    steps.iter().take_while(|s| s.auto).count()
}
/// Where a forward click lands: the next click step and the automatic steps after it.
pub fn advance(steps: &[AnimationStep], done: usize) -> Option<usize> {
    if done >= steps.len() {
        return None;
    }
    let mut n = done + 1;
    while steps.get(n).is_some_and(|s| s.auto) {
        n += 1
    }
    Some(n)
}
/// Where going back lands: the click before, or `None` for the slide before.
pub fn back(steps: &[AnimationStep], done: usize) -> Option<usize> {
    let lead = leading(steps);
    (lead..done.min(steps.len()))
        .rev()
        .find(|&k| !steps[k].auto)
        .filter(|&k| k >= lead && done > lead)
}
fn shown_by(e: &Effect) -> Option<bool> {
    match e.class.as_str() {
        "entr" => Some(true),
        "exit" => Some(false),
        _ => None,
    }
}
/// Frames hidden once `done` steps have played.
pub fn hidden_after(steps: &[AnimationStep], done: usize) -> HashSet<u32> {
    let mut hidden = HashSet::new();
    let mut seen = HashSet::new();
    for e in steps.iter().flat_map(|s| &s.effects) {
        if seen.insert(e.frame) && e.class == "entr" {
            hidden.insert(e.frame);
        }
    }
    for e in steps.iter().take(done).flat_map(|s| &s.effects) {
        match shown_by(e) {
            Some(true) => hidden.remove(&e.frame),
            Some(false) => hidden.insert(e.frame),
            None => false,
        };
    }
    hidden
}

/// How a frame draws while steps `from..to` play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub opacity: f32,
    /// Offset as a share of the slide's width and height.
    pub dx: f32,
    pub dy: f32,
}

/// The frames that are mid-effect, with how each one looks `elapsed` after
/// steps `from..to` started. Automatic steps start when the one before ends.
pub fn playing(
    steps: &[AnimationStep],
    from: usize,
    to: usize,
    elapsed: Duration,
) -> Vec<(u32, Look)> {
    let ms = elapsed.as_secs_f32() * 1000.;
    let mut start = 0.;
    let mut out: Vec<(u32, Look)> = Vec::new();
    for step in steps.get(from..to.min(steps.len())).unwrap_or_default() {
        for e in &step.effects {
            let Some(entrance) = shown_by(e) else {
                continue;
            };
            let begin = start + e.delay_ms as f32;
            let p = if e.duration_ms == 0 || e.preset == 1 {
                if ms >= begin { 1. } else { 0. }
            } else {
                ((ms - begin) / e.duration_ms as f32).clamp(0., 1.)
            };
            if p >= 1. {
                continue;
            }
            let shown = if entrance { p } else { 1. - p };
            let look = if e.preset == 2 && entrance {
                // PowerPoint's Fly subtypes name the side it comes from.
                let (sx, sy) = match e.subtype {
                    1 => (0., -1.),
                    2 => (1., 0.),
                    8 => (-1., 0.),
                    _ => (0., 1.),
                };
                let rest = 1. - p * p * (3. - 2. * p);
                Look {
                    opacity: if p > 0. { 1. } else { 0. },
                    dx: sx * rest,
                    dy: sy * rest,
                }
            } else {
                Look {
                    opacity: shown,
                    dx: 0.,
                    dy: 0.,
                }
            };
            if let Some(at) = out.iter_mut().find(|(f, _)| *f == e.frame) {
                at.1 = look
            } else {
                out.push((e.frame, look))
            }
        }
        start += step.duration_ms() as f32;
    }
    out
}
/// How long steps `from..to` take to play.
pub fn length(steps: &[AnimationStep], from: usize, to: usize) -> Duration {
    let ms: u32 = steps
        .get(from..to.min(steps.len()))
        .unwrap_or_default()
        .iter()
        .map(AnimationStep::duration_ms)
        .sum();
    Duration::from_millis(ms.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(frame: u32, class: &str, preset: u32) -> Effect {
        Effect {
            frame,
            class: class.into(),
            preset,
            subtype: 8,
            delay_ms: 0,
            duration_ms: 500,
            paragraph: None,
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
    fn clicks_reveal_frames_in_order_and_back_steps_return() {
        let steps = vec![
            step(true, vec![effect(1, "entr", 10)]),
            step(false, vec![effect(2, "entr", 2)]),
            step(true, vec![effect(3, "entr", 1)]),
            step(false, vec![effect(1, "exit", 10)]),
        ];
        assert_eq!(leading(&steps), 1);
        assert_eq!(hidden_after(&steps, 0), HashSet::from([1, 2, 3]));
        assert_eq!(hidden_after(&steps, 1), HashSet::from([2, 3]));
        assert_eq!(advance(&steps, 1), Some(3));
        assert_eq!(hidden_after(&steps, 3), HashSet::new());
        assert_eq!(advance(&steps, 3), Some(4));
        assert_eq!(hidden_after(&steps, 4), HashSet::from([1]));
        assert_eq!(advance(&steps, 4), None);
        assert_eq!(back(&steps, 4), Some(3));
        assert_eq!(back(&steps, 3), Some(1));
        assert_eq!(back(&steps, 1), None);
    }

    #[::core::prelude::v1::test]
    fn effects_fade_fly_and_chain() {
        let steps = vec![
            step(false, vec![effect(2, "entr", 2)]),
            step(true, vec![effect(3, "entr", 10)]),
        ];
        let at = |ms| playing(&steps, 0, 2, Duration::from_millis(ms));
        let half = at(250);
        assert_eq!(half.len(), 2);
        let fly = half.iter().find(|(f, _)| *f == 2).unwrap().1;
        assert!(fly.dx < 0. && fly.dx > -1. && fly.opacity == 1.);
        // The fade waits for the fly to end.
        assert_eq!(half.iter().find(|(f, _)| *f == 3).unwrap().1.opacity, 0.);
        let later = at(750);
        assert_eq!(later.len(), 1);
        assert!((later[0].1.opacity - 0.5).abs() < 1e-3);
        assert!(at(1000).is_empty());
        assert_eq!(length(&steps, 0, 2), Duration::from_millis(1000));
    }
}
