//! Arrowheads: what `a:headEnd` puts at a line's start and `a:tailEnd` at its end. Their sizes are
//! Office's ([MS-OI29500] 2.1.1297, which lists them for gradients), measured in line widths and never
//! less than those of a 2 pt line, as PowerPoint draws them.

use office_core::xml::{ns, Element};

use super::outline::{self, dist, Pt, Run, Seg};

#[derive(Copy, Clone, Debug, PartialEq)]
enum Kind {
    Triangle,
    Stealth,
    Diamond,
    Oval,
    /// Two strokes with nothing between them.
    Open,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Head {
    kind: Kind,
    /// Small, medium or large: 0, 1 or 2.
    width: usize,
    length: usize,
}

/// What's at a line's start and end.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Heads {
    pub start: Option<Head>,
    pub end: Option<Head>,
}

/// 2 pt, in pixels.
const THINNEST: f64 = 8.0 / 3.0;
/// How far into a stealth head its back goes, of its length.
const NOTCH: f64 = 0.6;

impl Heads {
    /// The heads of the first of these lines (`a:ln`) that says, for each end.
    pub fn of<'a>(lines: impl Iterator<Item = &'a Element> + Clone) -> Heads {
        let find = |name: &str| lines.clone().find_map(|ln| ln.child(ns::A, name)).and_then(Head::parse);
        Heads { start: find("headEnd"), end: find("tailEnd") }
    }

    pub fn any(&self) -> bool {
        self.start.is_some() || self.end.is_some()
    }

    /// Shortens a line `w` wide to end in its heads, and adds their outlines to `out`, with how far around
    /// the line's ends a gradient on it goes. A closed line has no ends.
    pub fn put(&self, run: &mut Run, w: f64, out: &mut Vec<(String, Pt, f64)>) {
        if run.closed || run.segs.is_empty() || run.segs.iter().all(|s| dist(run.start, s.end()) < 0.01) {
            return;
        }
        // A line too short for a head points it from its other end.
        let ends = [run.end(), run.start];
        for (i, head) in [self.start, self.end].into_iter().enumerate() {
            let Some(head) = head else { continue };
            if i == 1 {
                *run = run.reversed();
            }
            let tip = if run.segs.is_empty() { ends[1 - i] } else { run.start };
            run.trim_start(head.covers(w));
            let from = if dist(run.start, tip) > 0.01 && !run.segs.is_empty() { run.start } else { ends[i] };
            out.push((head.outline(tip, from, w), tip, head.reach(w)));
            if i == 1 {
                *run = run.reversed();
            }
        }
    }
}

impl Head {
    fn parse(el: &Element) -> Option<Head> {
        let kind = match el.attr("type")? {
            "triangle" => Kind::Triangle,
            "stealth" => Kind::Stealth,
            "diamond" => Kind::Diamond,
            "oval" => Kind::Oval,
            "arrow" => Kind::Open,
            _ => return None,
        };
        let size = |k: &str| match el.attr(k) {
            Some("sm") => 0,
            Some("lg") => 2,
            _ => 1,
        };
        Some(Head { kind, width: size("w"), length: size("len") })
    }

    /// Its length and width for a line `w` wide.
    fn size(&self, w: f64) -> (f64, f64) {
        let (long, wide) = match self.kind {
            Kind::Open => ([2.0, 3.0, 4.5], [2.5, 3.5, 5.0]),
            _ => ([2.0, 3.0, 5.0], [2.0, 3.0, 5.0]),
        };
        (long[self.length] * w.max(THINNEST), wide[self.width] * w.max(THINNEST))
    }

    /// How far an open head's strokes meet behind the line's end, for their sharp corner to be on it.
    fn inset(&self, w: f64) -> f64 {
        [[0.94, 0.76, 0.64], [1.30, 0.99, 0.78], [1.87, 1.38, 1.03]][self.length][self.width] * w
    }

    /// How much of the line's end is under the head, and isn't drawn.
    fn covers(&self, w: f64) -> f64 {
        let (long, _) = self.size(w);
        match self.kind {
            Kind::Triangle => long - w / 2.0,
            Kind::Stealth => long * NOTCH - w / 4.0,
            // On the line's end, so half of it is past it.
            Kind::Diamond => long / 4.0,
            Kind::Oval => long / 2.0 - w / 4.0,
            Kind::Open => self.inset(w),
        }
    }

    fn reach(&self, w: f64) -> f64 {
        let (long, wide) = self.size(w);
        match self.kind {
            Kind::Triangle | Kind::Stealth => (wide / 2.0).hypot(long) * 0.9,
            Kind::Diamond => long.max(wide) / 2.0,
            Kind::Oval => long.max(wide) / 2.0,
            Kind::Open => (wide / 2.0).hypot(long + self.inset(w)) / 2.0 + 2.3 * self.inset(w),
        }
    }

    /// Its outline, pointing at `tip` as if from `from`.
    fn outline(&self, tip: Pt, from: Pt, w: f64) -> String {
        let (long, wide) = self.size(w);
        let away = dist(tip, from).max(1e-9);
        let back = [(from[0] - tip[0]) / away, (from[1] - tip[1]) / away];
        // Points `x` back from the tip and `y` to its side, in the order `path` has them.
        let draw = |path: &str, points: &[Pt]| {
            let at = |p: &Pt| [tip[0] + back[0] * p[0] - back[1] * p[1], tip[1] + back[1] * p[0] + back[0] * p[1]];
            outline::text(path, &points.iter().flat_map(at).collect::<Vec<_>>(), &[])
        };
        let half = wide / 2.0;
        match self.kind {
            Kind::Triangle => draw("M~ ~L~ ~L~ ~Z", &[[0.0, 0.0], [long, half], [long, -half]]),
            Kind::Stealth => draw("M~ ~L~ ~L~ ~L~ ~Z", &[[0.0, 0.0], [long, half], [long * NOTCH, 0.0], [long, -half]]),
            Kind::Diamond => draw("M~ ~L~ ~L~ ~L~ ~Z", &[[-long / 2.0, 0.0], [0.0, half], [long / 2.0, 0.0], [0.0, -half]]),
            Kind::Oval => {
                let arc = outline::text("A~ ~ ~ 0 1 ", &[long / 2.0, half, back[1].atan2(back[0]).to_degrees()], &[]);
                draw(&format!("M~ ~{arc}~ ~{arc}~ ~Z"), &[[-long / 2.0, 0.0], [long / 2.0, 0.0], [-long / 2.0, 0.0]])
            }
            Kind::Open => {
                // Two strokes from the back corners to where they meet, with round ends.
                let tip = self.inset(w);
                let arm = long.hypot(half);
                let (nx, ny) = (half / arm * w / 2.0, long / arm * w / 2.0);
                let sharp = w / 2.0 * arm / half;
                let end = outline::text("A~ ~ 0 0 0 ", &[w / 2.0; 2], &[]);
                let (x, y) = (tip + long, half);
                draw(
                    &format!("M~ ~L~ ~{end}~ ~L~ ~L~ ~{end}~ ~Z"),
                    &[[tip - sharp, 0.0], [x - nx, y + ny], [x + nx, y - ny], [tip + sharp, 0.0], [x + nx, -y + ny], [x - nx, -y - ny]],
                )
            }
        }
    }
}

/// Whether anything of a line is left to draw.
pub fn left(run: &Run) -> bool {
    !run.segs.is_empty() && run.segs.iter().any(|s| matches!(s, Seg::Cubic(..)) || dist(run.start, s.end()) > 0.01)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::outline::{bounds, parse};

    fn heads(heads: Heads, run: &mut Run, w: f64) -> Vec<(String, Pt, f64)> {
        let mut out = Vec::new();
        heads.put(run, w, &mut out);
        out
    }

    fn head(kind: Kind) -> Head {
        Head { kind, width: 1, length: 1 }
    }

    /// The corners of a head on the end of a line across to (200, 100), `w` points wide, in points
    /// from that end, as PowerPoint's PDFs have them.
    fn put(kind: Kind, points: f64) -> (Run, [f64; 4]) {
        let w = points * 4.0 / 3.0;
        let mut run = parse("M0 100L200 100").remove(0);
        let shapes = heads(Heads { start: None, end: Some(head(kind)) }, &mut run, w);
        let b = bounds(&parse(&shapes[0].0)).unwrap();
        (run, [200.0 - b[0], 100.0 - b[1], b[2] - 200.0, b[3] - 100.0].map(|v| v * 0.75))
    }

    fn near(got: impl IntoIterator<Item = f64>, want: impl IntoIterator<Item = f64>) {
        for (g, w) in got.into_iter().zip(want) {
            assert!((g - w).abs() < 0.06, "{g} for {w}");
        }
    }

}
