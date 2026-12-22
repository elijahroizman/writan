//! The curves WordArt bends text along (`a:prstTxWarp`). The 40 presets are in `warps.dat`, in
//! `presets.dat`'s format. A preset has the curves text goes between, in pairs (the top line and
//! the baseline), or curves it runs along: one, or one for each line.

use super::*;

/// A curve as points, with how far along it each one is.
#[derive(Clone, Debug)]
pub struct Curve {
    points: Vec<[f64; 2]>,
    along: Vec<f64>,
}

impl Curve {
    fn new(points: Vec<[f64; 2]>) -> Option<Curve> {
        if points.is_empty() || !points.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let mut along = vec![0.0];
        for p in points.windows(2) {
            along.push(along[along.len() - 1] + (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]));
        }
        Some(Curve { points, along })
    }

    pub fn length(&self) -> f64 {
        self.along[self.along.len() - 1]
    }

    /// The point `at` pixels along the curve and the way it goes there. Past an end, the curve goes
    /// straight on.
    pub fn at(&self, at: f64) -> ([f64; 2], [f64; 2]) {
        let last = self.points.len() - 1;
        if last == 0 {
            return (self.points[0], [1.0, 0.0]);
        }
        let i = self.along.partition_point(|&a| a <= at).clamp(1, last);
        let (a, b) = (self.points[i - 1], self.points[i]);
        let step = (self.along[i] - self.along[i - 1]).max(1e-9);
        let way = [(b[0] - a[0]) / step, (b[1] - a[1]) / step];
        let on = at - self.along[i - 1];
        ([a[0] + way[0] * on, a[1] + way[1] * on], way)
    }
}

/// The curves of the text warp `name` (`textWave1`) in a box `w` by `h` pixels, or `None` for one
/// that isn't a preset. `adjust` is as [`preset`] takes it.
pub fn warp(name: &str, w: f64, h: f64, adjust: &[(String, String)]) -> Option<Vec<Curve>> {
    static WARPS: OnceLock<Vec<(&'static str, Definition)>> = OnceLock::new();
    let warps = WARPS.get_or_init(|| parse_definitions(include_str!("warps.dat")));
    let index = warps.binary_search_by_key(&name, |(name, _)| *name).ok()?;
    let warp = &warps[index].1;
    warp.with_values(w, h, adjust, |values, w, h| warp.paths.iter().map(|p| p.curve(values, w, h)).collect())
}

impl Path {
    fn curve(&self, values: &[f64], w: f64, h: f64) -> Option<Curve> {
        let mut out: Vec<[f64; 2]> = Vec::new();
        for cmd in &self.commands {
            let from = out.last().copied().unwrap_or_default();
            match cmd {
                Command::Move(args) | Command::Line(args) => out.push(args.map(|a| a.value(values, w, h))),
                Command::Quad(args) => {
                    let [x1, y1, x2, y2] = args.map(|a| a.value(values, w, h));
                    out.extend((1..=48).map(|i| {
                        let t = i as f64 / 48.0;
                        let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
                        [a * from[0] + b * x1 + c * x2, a * from[1] + b * y1 + c * y2]
                    }));
                }
                Command::Cubic(args) => {
                    let [x1, y1, x2, y2, x3, y3] = args.map(|a| a.value(values, w, h));
                    out.extend((1..=48).map(|i| {
                        let t = i as f64 / 48.0;
                        let u = 1.0 - t;
                        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        [a * from[0] + b * x1 + c * x2 + d * x3, a * from[1] + b * y1 + c * y2 + d * y3]
                    }));
                }
                Command::Arc(args) => {
                    let [rx, ry, angle, sweep] = args.map(|a| a.value(values, w, h));
                    let (rx, ry, sweep) = (rx.abs(), ry.abs(), sweep.clamp(-FULL_TURN, FULL_TURN));
                    let start = ellipse_point(rx, ry, angle);
                    out.extend((1..=180).map(|i| {
                        let p = ellipse_point(rx, ry, angle + sweep * i as f64 / 180.0);
                        [from[0] - start[0] + p[0], from[1] - start[1] + p[1]]
                    }));
                }
                Command::Close => {}
            }
        }
        Curve::new(out.into_iter().map(|p| p.map(|v| v / EMU_PER_PX)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_warp_has_curves_across_its_box() {
        let warps = parse_definitions(include_str!("warps.dat"));
        assert_eq!(warps.len(), 40);
        for (name, _) in warps {
            let curves = warp(name, 400.0, 200.0, &[]).unwrap_or_else(|| panic!("{name}"));
            assert!(matches!(curves.len(), 1 | 2 | 3 | 4 | 6), "{name}");
            for c in &curves {
                assert!(c.length() > 50.0, "{name}: {}", c.length());
            }
        }
        // Half the ellipse, from the left over the top to the right.
        let arch = &warp("textArchUp", 200.0, 200.0, &[]).unwrap()[0];
        assert!((arch.length() - 100.0 * std::f64::consts::PI).abs() < 0.1);
        let ((mid, way), (end, _)) = (arch.at(arch.length() / 2.0), arch.at(arch.length() + 10.0));
        assert!((mid[0] - 100.0).abs() < 0.1 && mid[1].abs() < 0.1 && way[0] > 0.99);
        assert!((end[0] - 200.0).abs() < 0.2 && (end[1] - 110.0).abs() < 0.2, "{end:?}");
        assert!(warp("textNoShape", 10.0, 10.0, &[]).is_none());
    }
}
