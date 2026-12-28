//! Shapes as points to draw and change: a freeform someone draws, or any shape whose points are edited.

use serde::{Deserialize, Serialize};

use super::*;
use crate::outline::{self, Pt, Run, Seg};

/// A line, or a curve pulled towards two handles, to a point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    pub to: Pt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<[Pt; 2]>,
}

/// One line without a gap, in pixels in the shape's box. The last leg of a closed one goes back to where it starts.
/// (`Path` in `src/engine/freeform/path.ts`.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub from: Pt,
    pub legs: Vec<Leg>,
    #[serde(default)]
    pub closed: bool,
}

/// Lines that are filled together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Freeform {
    pub lines: Vec<Line>,
    /// How it's filled, as DrawingML says it (`norm`, `none`, `darken`…), and whether it's drawn along.
    #[serde(default = "norm")]
    pub fill: String,
    #[serde(default = "yes")]
    pub stroke: bool,
}

fn norm() -> String {
    "norm".into()
}
fn yes() -> bool {
    true
}

impl Line {
    fn of(run: &Run) -> Line {
        let leg = |seg: &Seg| match *seg {
            Seg::Line(to) => Leg { to, curve: None },
            Seg::Cubic(a, b, to) => Leg { to, curve: Some([a, b]) },
        };
        let mut legs: Vec<Leg> = run.segs.iter().map(leg).collect();
        if run.closed {
            match legs.last_mut() {
                Some(last) if outline::dist(last.to, run.start) < 0.02 => last.to = run.start,
                _ => legs.push(Leg { to: run.start, curve: None }),
            }
        }
        Line { from: run.start, legs, closed: run.closed }
    }

    fn run(&self) -> Run {
        let mut segs: Vec<Seg> = self.legs.iter().map(|l| l.curve.map_or(Seg::Line(l.to), |[a, b]| Seg::Cubic(a, b, l.to))).collect();
        // Closing draws a line back to the start.
        if self.closed && segs.len() > 1 && matches!(segs.last(), Some(Seg::Line(p)) if *p == self.from) {
            segs.pop();
        }
        Run { start: self.from, segs, closed: self.closed }
    }

    /// Its points, each once.
    fn points(&self) -> impl Iterator<Item = Pt> + '_ {
        let back = self.closed && self.legs.last().is_some_and(|l| l.to == self.from);
        std::iter::once(self.from).chain(self.legs.iter().take(self.legs.len() - back as usize).map(|l| l.to))
    }
}

/// A geometry's points, in a box `w` by `h` pixels.
pub fn points(geometry: &Element, w: f64, h: f64) -> Option<Vec<Freeform>> {
    let paths = of(geometry, w, h)?.paths;
    let name = |fill| match fill {
        PathFill::Norm => "norm",
        PathFill::None => "none",
        PathFill::Lighten => "lighten",
        PathFill::LightenLess => "lightenLess",
        PathFill::Darken => "darken",
        PathFill::DarkenLess => "darkenLess",
    };
    let freeform = |p: ShapePath| Freeform {
        // Some presets move twice without drawing in between.
        lines: outline::parse(&p.d).iter().filter(|run| !run.segs.is_empty()).map(Line::of).collect(),
        fill: name(p.fill).into(),
        stroke: p.stroke,
    };
    Some(paths.into_iter().map(freeform).collect())
}

/// The box around some points' outlines (left, top, right, bottom).
pub fn bounds(shape: &[Freeform]) -> Option<[f64; 4]> {
    let runs: Vec<Run> = shape.iter().flat_map(|p| &p.lines).map(Line::run).collect();
    outline::bounds(&runs).filter(|b| b.iter().all(|v| v.is_finite() && v.abs() < 1e6))
}

/// The `a:custGeom` of some points, for a shape whose box is `bounds` around them. `None` for points that aren't a shape.
pub fn geometry(shape: &[Freeform], bounds: [f64; 4]) -> Option<Element> {
    let a = |name: &str| Element::new(ns::A, name);
    let emu = |v: f64| ((v * EMU_PER_PX).round() as i64).to_string();
    let [left, top, right, bottom] = bounds;
    let (w, h) = (emu(right - left), emu(bottom - top));
    let at = |p: Pt| [emu(p[0] - left), emu(p[1] - top)];
    let pt = |p: Pt| {
        let [x, y] = at(p);
        a("pt").with_attr("", "x", x).with_attr("", "y", y)
    };
    let (mut guides, mut sites, mut paths) = (a("gdLst"), a("cxnLst"), a("pathLst"));
    let mut n = 0;
    for part in shape {
        let mut path = a("path").with_attr("", "w", w.as_str()).with_attr("", "h", h.as_str());
        fill(&part.fill)?;
        if part.fill != "norm" {
            path.set_attr("", "fill", part.fill.as_str());
        }
        if !part.stroke {
            path.set_attr("", "stroke", "0");
        }
        for line in &part.lines {
            let run = Some(line.run()).filter(|r| !r.segs.is_empty())?;
            path.push(a("moveTo").with_child(pt(run.start)));
            for seg in &run.segs {
                path.push(match *seg {
                    Seg::Line(p) => a("lnTo").with_child(pt(p)),
                    Seg::Cubic(p, q, r) => a("cubicBezTo").with_child(pt(p)).with_child(pt(q)).with_child(pt(r)),
                });
            }
            if run.closed {
                path.push(a("close"));
            }
            // Where connectors can be attached: PowerPoint has one at each point.
            for p in line.points() {
                let [x, y] = at(p);
                for (axis, side, v, of) in [("X", "w", x, &w), ("Y", "h", y, &h)] {
                    let formula = if of == "0" { "val 0".into() } else { format!("*/ {v} {side} {of}") };
                    guides.push(a("gd").with_attr("", "name", format!("connsite{axis}{n}")).with_attr("", "fmla", formula));
                }
                let pos = a("pos").with_attr("", "x", format!("connsiteX{n}")).with_attr("", "y", format!("connsiteY{n}"));
                sites.push(a("cxn").with_attr("", "ang", "0").with_child(pos));
                n += 1;
            }
        }
        paths.push(path);
    }
    let rect = ["l", "t", "r", "b"].into_iter().fold(a("rect"), |e, side| e.with_attr("", side, side));
    let parts = [a("avLst"), guides, a("ahLst"), sites, rect, paths];
    (n > 1).then(|| parts.into_iter().fold(a("custGeom"), Element::with_child))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_presets_points_draw_the_same_shape() {
        for name in preset_names() {
            let preset = Element::new(ns::A, "prstGeom").with_attr("", "prst", name);
            let shape = points(&preset, 200.0, 100.0).unwrap();
            let around = bounds(&shape).unwrap();
            let own = geometry(&shape, around).unwrap();
            let again = points(&own, around[2] - around[0], around[3] - around[1]).unwrap();
            assert_eq!(again.len(), shape.len(), "{name}");
            for (p, q) in shape.iter().zip(&again) {
                assert_eq!((&p.fill, p.stroke, p.lines.len()), (&q.fill, q.stroke, q.lines.len()), "{name}");
                for (l, m) in p.lines.iter().zip(&q.lines) {
                    assert_eq!((l.closed, l.legs.len()), (m.closed, m.legs.len()), "{name}");
                    let near = |p: Pt, q: Pt| (p[0] - around[0] - q[0]).hypot(p[1] - around[1] - q[1]) < 0.05;
                    for (a, b) in l.legs.iter().zip(&m.legs) {
                        let curves = a.curve.iter().flatten().zip(b.curve.iter().flatten()).all(|(p, q)| near(*p, *q));
                        assert!(near(a.to, b.to) && curves && a.curve.is_some() == b.curve.is_some(), "{name}: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn points_that_arent_a_shape_make_none() {
        let line = |nodes: &[Pt]| {
            let legs = nodes[1..].iter().map(|&to| Leg { to, curve: None }).collect();
            vec![Freeform { lines: vec![Line { from: nodes[0], legs, closed: false }], fill: norm(), stroke: true }]
        };
        assert!(geometry(&[], [0.0; 4]).is_none() && geometry(&line(&[[1.0, 1.0]]), [0.0; 4]).is_none());
        assert!(geometry(&line(&[[0.0, 0.0], [5.0, 0.0]]), [0.0, 0.0, 5.0, 0.0]).is_some());
        let mut odd = line(&[[0.0, 0.0], [5.0, 0.0]]);
        odd[0].fill = "tartan".into();
        assert!(geometry(&odd, [0.0, 0.0, 5.0, 0.0]).is_none());
        assert!(bounds(&line(&[[0.0, 0.0], [f64::MAX, 0.0]])).is_none());
    }
}
