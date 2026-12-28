//! Shapes as points to draw and change: a freeform someone draws, or any shape whose points are edited.

use serde::{Deserialize, Serialize};

use super::*;
use crate::outline::{self, Pt, Run, Seg};

/// A point an outline goes through, and where its curves on the way there and on from there are pulled to. Without
/// that they're straight.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub at: Pt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Pt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Pt>,
}

/// One line without a gap, in pixels in the shape's box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub nodes: Vec<Node>,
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
        let mut nodes = vec![Node { at: run.start, before: None, after: None }];
        for seg in &run.segs {
            let (after, before) = match *seg {
                Seg::Line(_) => (None, None),
                Seg::Cubic(a, b, _) => (Some(a), Some(b)),
            };
            nodes.last_mut().into_iter().for_each(|n| n.after = after);
            nodes.push(Node { at: seg.end(), before, after: None });
        }
        // The point a closed line ends on is the one it started from.
        if run.closed && nodes.len() > 2 && outline::dist(nodes[0].at, nodes[nodes.len() - 1].at) < 0.02 {
            nodes[0].before = nodes.pop().and_then(|n| n.before);
        }
        Line { nodes, closed: run.closed }
    }

    fn run(&self) -> Option<Run> {
        let first = self.nodes.first()?;
        let ends = self.nodes.iter().skip(1).chain(self.closed.then_some(first));
        let seg = |(a, b): (&Node, &Node)| match (a.after, b.before) {
            (None, None) => Seg::Line(b.at),
            (p, q) => Seg::Cubic(p.unwrap_or(a.at), q.unwrap_or(b.at), b.at),
        };
        let mut segs: Vec<Seg> = self.nodes.iter().zip(ends).map(seg).collect();
        // Closing draws the last line, unless that's a curve.
        if self.closed && matches!(segs.last(), Some(Seg::Line(_))) {
            segs.pop();
        }
        Some(Run { start: first.at, segs, closed: self.closed })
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
    let runs: Vec<Run> = shape.iter().flat_map(|p| &p.lines).filter_map(Line::run).collect();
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
            let run = line.run().filter(|r| !r.segs.is_empty())?;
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
            for node in &line.nodes {
                let [x, y] = at(node.at);
                for (axis, side, v, of) in [("X", "w", x, &w), ("Y", "h", y, &h)] {
                    let formula = format!("*/ {v} {side} {of}");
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
                    assert_eq!((l.closed, l.nodes.len()), (m.closed, m.nodes.len()), "{name}");
                    for (a, b) in l.nodes.iter().zip(&m.nodes) {
                        let near = |p: Pt, q: Pt| (p[0] - around[0] - q[0]).hypot(p[1] - around[1] - q[1]) < 0.05;
                        assert!(near(a.at, b.at), "{name}: {a:?} {b:?}");
                        assert_eq!((a.before.is_some(), a.after.is_some()), (b.before.is_some(), b.after.is_some()), "{name}");
                    }
                }
            }
        }
    }

    #[test]
    fn points_that_arent_a_shape_make_none() {
        let line = |nodes: &[Pt]| {
            let nodes = nodes.iter().map(|&at| Node { at, before: None, after: None }).collect();
            vec![Freeform { lines: vec![Line { nodes, closed: false }], fill: norm(), stroke: true }]
        };
        assert!(geometry(&line(&[]), [0.0; 4]).is_none() && geometry(&line(&[[1.0, 1.0]]), [0.0; 4]).is_none());
        assert!(geometry(&line(&[[0.0, 0.0], [5.0, 0.0]]), [0.0, 0.0, 5.0, 0.0]).is_some());
        let mut odd = line(&[[0.0, 0.0], [5.0, 0.0]]);
        odd[0].fill = "tartan".into();
        assert!(geometry(&odd, [0.0, 0.0, 5.0, 0.0]).is_none());
        assert!(bounds(&line(&[[0.0, 0.0], [f64::MAX, 0.0]])).is_none());
    }
}
