//! Connectors: where on a shape one can be attached (`a:cxnLst`), and the way one goes between two places, as the
//! preset, adjustments and box DrawingML has for it.
//!
//! An elbow or curved connector's presets differ in how often they turn. `bentConnector2` turns once, and 3, 4 and 5
//! turn up to twice, three and four times, each starting to the right in the box. One that starts another way is
//! turned, and one that ends up or to the left of where it would is flipped.

use super::*;

/// How far a connector goes on past a shape before it turns, in pixels: a quarter of an inch.
const PAST: f64 = 24.0;
/// The least a box is wide or high when an adjustment, a share of that, has to reach past it: 12,700 EMU.
const LEAST: f64 = 4.0 / 3.0;

/// A place on a shape connectors attach to, in pixels in its box, and the way out of the shape there, in degrees
/// clockwise from the right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    pub at: [f64; 2],
    pub way: f64,
}

/// Where connectors attach to a shape `w` by `h` pixels, in the order files number them.
pub fn sites(geometry: &Element, w: f64, h: f64) -> Vec<Site> {
    let read = |def: &Definition, adjust: &[(String, String)], sites: &[[&str; 3]]| {
        let compile =
            |s: &[&str; 3]| Some([0, 1, 2].map(|i| Operand::compile(s[i], &def.guides))).filter(|s| s.iter().all(Option::is_some));
        let sites: Vec<_> = sites.iter().map(|s| compile(s).map(|s| s.map(Option::unwrap))).collect::<Option<_>>()?;
        def.with_values(w, h, adjust, |values, w, h| {
            let site = |[way, x, y]: [Operand; 3]| {
                let [way, x, y] = [way, x, y].map(|a| a.value(values, w, h));
                Site { at: [x / EMU_PER_PX, y / EMU_PER_PX], way: way / 60_000.0 }
            };
            Some(sites.into_iter().map(site).collect())
        })
    };
    if geometry.local.as_str() == "custGeom" {
        let list = geometry.child(ns::A, "cxnLst").into_iter().flat_map(|l| l.children_named(ns::A, "cxn"));
        let site = |c: &'_ Element| -> Option<[String; 3]> {
            let pos = c.child(ns::A, "pos")?;
            Some([c.attr("ang")?.into(), pos.attr("x")?.into(), pos.attr("y")?.into()])
        };
        let list: Vec<[String; 3]> = list.filter_map(site).collect();
        let list: Vec<[&str; 3]> = list.iter().map(|s| [&*s[0], &*s[1], &*s[2]]).collect();
        return Definition::from_xml(geometry).and_then(|def| read(&def, &[], &list)).unwrap_or_default();
    }
    let Some(name) = geometry.attr("prst") else { return Vec::new() };
    let lines = include_str!("sites.dat").lines().filter(|l| !l.starts_with('#'));
    let own = lines.filter_map(|l| l.split_once(" : ")).find(|(names, _)| names.split(' ').any(|n| n == name)).map_or("", |l| l.1);
    let words: Vec<&str> = own.split_ascii_whitespace().collect();
    let presets = presets();
    let Ok(at) = presets.binary_search_by_key(&name, |p| p.name) else { return Vec::new() };
    read(presets[at].definition(), &handles::adjustments(geometry), words.as_chunks::<3>().0).unwrap_or_default()
}

/// One end of a connector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct End {
    pub at: [f64; 2],
    /// The way out of the shape it's attached to, in quarter turns clockwise from the right, and the box around that
    /// (left, top, right, bottom).
    pub shape: Option<(u8, [f64; 4])>,
}

/// How a connector goes: its preset and adjustments, and its box before it's flipped and turned.
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub preset: String,
    pub adjust: Vec<(String, f64)>,
    /// Left, top, width and height.
    pub place: [f64; 4],
    pub rotation: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

/// Turns a direction or a distance a number of quarters clockwise.
fn turned([x, y]: [f64; 2], quarters: u8) -> [f64; 2] {
    match quarters % 4 {
        0 => [x, y],
        1 => [-y, x],
        2 => [-x, -y],
        _ => [y, -x],
    }
}

/// The way between two ends for a connector that's `preset` now, or for one of its kind that turns more or less often.
/// `None` for a preset that isn't a connector. `adjust` is what it has now: the place of a turn halfway between two
/// shapes stays where someone put it. One that isn't attached stays as it is, and `rotation` says how that's turned.
pub fn route(preset: &str, adjust: &[(String, f64)], rotation: f64, from: End, to: End) -> Option<Route> {
    let apart = [to.at[0] - from.at[0], to.at[1] - from.at[1]];
    let kind = ["bentConnector", "curvedConnector"].into_iter().find(|k| preset.starts_with(k));
    let Some(kind) = kind else {
        let place = [from.at[0].min(to.at[0]), from.at[1].min(to.at[1]), apart[0].abs(), apart[1].abs()];
        let (flip_h, flip_v) = (apart[0] < 0.0, apart[1] < 0.0);
        let line = matches!(preset, "line" | "straightConnector1");
        return line.then(|| Route { preset: preset.into(), adjust: Vec::new(), place, rotation: 0.0, flip_h, flip_v });
    };
    // An end that isn't attached is reached from the side, with one turn, if it's ahead of the other one.
    let facing = |way: u8, ahead: [f64; 2]| {
        let [x, y] = turned(ahead, 4 - way);
        let more = match () {
            _ if x < 0.0 => 0,
            _ if y > 0.0 => 3,
            _ if y < 0.0 => 1,
            _ => 2,
        };
        (way + more) % 4
    };
    let (out, into) = match (from.shape.map(|s| s.0 % 4), to.shape.map(|s| s.0 % 4)) {
        (Some(out), Some(into)) => (out, into),
        (Some(out), None) => (out, facing(out, apart)),
        (None, Some(into)) => (facing(into, [-apart[0], -apart[1]]), into),
        (None, None) => {
            let quarters = (rotation / 90.0).round().rem_euclid(4.0) as u8;
            let [x, y] = turned(apart, 4 - quarters);
            let (w, h) = (x.abs(), y.abs());
            let place = [(from.at[0] + to.at[0] - w) / 2.0, (from.at[1] + to.at[1] - h) / 2.0, w, h];
            let (preset, adjust, rotation) = (preset.into(), adjust.to_vec(), quarters as f64 * 90.0);
            return Some(Route { preset, adjust, place, rotation, flip_h: x < 0.0, flip_v: y < 0.0 });
        }
    };
    // From here on it starts to the right from 0, 0 and ends no higher than that.
    let [x, y] = turned(apart, 4 - out);
    let over = y < 0.0;
    let y = y.abs();
    let around = |end: End, at: [f64; 2]| {
        let b = end.shape.map_or([end.at[0], end.at[1], end.at[0], end.at[1]], |s| s.1);
        let corner = |x: f64, y: f64| {
            let [x, y] = turned([x - from.at[0], y - from.at[1]], 4 - out);
            [x, if over { -y } else { y }]
        };
        let (p, q) = (corner(b[0], b[1]), corner(b[2], b[3]));
        [p[0].min(q[0]).min(at[0]), p[1].min(q[1]).min(at[1]), p[0].max(q[0]).max(at[0]), p[1].max(q[1]).max(at[1])]
    };
    let ([_, top_a, right_a, bottom_a], [left_b, top_b, right_b, bottom_b]) = (around(from, [0.0; 2]), around(to, [x, y]));
    // Between the two one above the other, or else past both.
    let between = |past: f64| if bottom_a < top_b { (bottom_a + top_b) / 2.0 } else { past };
    let into = (into + 4 - out) % 4;
    let into = if over && into % 2 == 1 { 4 - into } else { into };
    // Where it turns: how far across, how far down, and how far across again. `None` is halfway.
    let (turns, places): (u8, Vec<Option<f64>>) = match into {
        2 if x >= 0.0 => (3, vec![None]),
        2 => (5, vec![Some(right_a + PAST), Some(between(bottom_a.max(bottom_b) + PAST)), Some(left_b - PAST)]),
        0 => (3, vec![Some(right_a.max(right_b) + PAST)]),
        3 if x > 0.0 && y > 0.0 => (2, vec![]),
        3 => (4, vec![Some(right_a + PAST), Some(between(top_a.min(top_b) - PAST))]),
        _ if left_b > right_a => (4, vec![Some((right_a + left_b) / 2.0), Some(bottom_b + PAST)]),
        _ => (4, vec![Some(right_a + PAST), Some(bottom_a.max(bottom_b) + PAST)]),
    };
    let reaches = |i: usize| places.iter().skip(i).step_by(2).any(Option::is_some);
    let least = |v: f64, needed: bool| if needed { v.max(LEAST) } else { v };
    let (w, h) = (least(x.abs(), reaches(0)), least(y, reaches(1)));
    let preset_now = format!("{kind}{turns}");
    let share = |(i, place): (usize, &Option<f64>)| {
        let name = format!("adj{}", i + 1);
        let value = match place {
            Some(at) if i % 2 == 0 => at * if x < 0.0 { -1.0 } else { 1.0 } / w * 100_000.0,
            Some(at) => at / h * 100_000.0,
            None => {
                let own = adjust.iter().find(|(n, v)| *n == name && preset == preset_now && (0.0..=100_000.0).contains(v));
                own.map_or(50_000.0, |a| a.1)
            }
        };
        (name, value.round())
    };
    let adjust = places.iter().enumerate().map(share).collect();
    let [cx, cy] = turned([x / 2.0, if over { -y } else { y } / 2.0], out);
    let place = [from.at[0] + cx - w / 2.0, from.at[1] + cy - h / 2.0, w, h];
    Some(Route { preset: preset_now, adjust, place, rotation: out as f64 * 90.0, flip_h: x < 0.0, flip_v: over })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The points a route goes through on the page.
    fn points(r: &Route) -> Vec<[f64; 2]> {
        let adjust: Vec<_> = r.adjust.iter().map(|(n, v)| (n.clone(), format!("val {v}"))).collect();
        let [x, y, w, h] = r.place;
        let d = preset(&r.preset, w, h, &adjust).unwrap().paths.remove(0).d;
        let numbers = |p: &str| p.split([',', ' ']).filter_map(|v| v.parse::<f64>().ok()).collect::<Vec<_>>();
        let corners: Vec<[f64; 2]> = d.split(['M', 'L']).map(numbers).filter_map(|n| n.try_into().ok()).collect();
        let (sin, cos) = r.rotation.to_radians().sin_cos();
        let on = |p: [f64; 2]| {
            let (px, py) = ((p[0] - w / 2.0) * if r.flip_h { -1.0 } else { 1.0 }, (p[1] - h / 2.0) * if r.flip_v { -1.0 } else { 1.0 });
            [x + w / 2.0 + px * cos - py * sin, y + h / 2.0 + px * sin + py * cos]
        };
        corners.into_iter().map(on).collect()
    }

    /// The way of a distance, in quarters: the longer of across and down.
    fn main_way([x, y]: [f64; 2]) -> u8 {
        match (x.abs() >= y.abs(), x >= 0.0, y >= 0.0) {
            (true, true, _) => 0,
            (true, false, _) => 2,
            (false, _, true) => 1,
            (false, _, false) => 3,
        }
    }

    #[test]
    fn an_elbow_leaves_and_reaches_shapes_the_way_they_face() {
        // Two boxes 100 by 60, the second all around the first, attached at the middle of each side.
        let end = |x: f64, y: f64, way: u8| {
            let at = [[x + 100.0, y + 30.0], [x + 50.0, y + 60.0], [x, y + 30.0], [x + 50.0, y]][way as usize];
            End { at, shape: Some((way, [x, y, x + 100.0, y + 60.0])) }
        };
        let step = |a: [f64; 2], b: [f64; 2]| [(b[0] - a[0]).round(), (b[1] - a[1]).round()];
        for (x, y) in [
            (300.0, 0.0),
            (300.0, 200.0),
            (0.0, 200.0),
            (-300.0, 200.0),
            (-300.0, 0.0),
            (-300.0, -200.0),
            (0.0, -200.0),
            (300.0, -200.0),
            (150.0, 40.0),
        ] {
            for (a, b) in (0..4).flat_map(|a| (0..4).map(move |b| (a, b))) {
                let (from, to) = (end(0.0, 0.0, a), end(x, y, b));
                let r = route("bentConnector3", &[], 0.0, from, to).unwrap();
                let p = points(&r);
                let what = format!("{x},{y} {a} to {b}: {r:?} {p:?}");
                let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1.0;
                assert!(near(p[0], from.at) && near(p[p.len() - 1], to.at), "{what}");
                let moves: Vec<_> = p.windows(2).map(|w| step(w[0], w[1])).filter(|m| m[0].hypot(m[1]) > 2.0).collect();
                assert!(moves.iter().all(|m| m[0].abs() < 2.0 || m[1].abs() < 2.0), "{what}");
                let (first, last) = (moves[0], moves[moves.len() - 1]);
                assert_eq!(main_way(first), a, "{what}");
                assert_eq!(main_way([-last[0], -last[1]]), b, "{what}");
            }
        }
    }

    #[test]
    fn a_route_is_written_as_powerpoint_writes_it() {
        let end = |x: f64, y: f64, way: u8| End { at: [x, y], shape: Some((way, [x, y, x, y])) };
        // Side by side it's as wide as they're apart, turning halfway or where it was put.
        let r = route("bentConnector2", &[], 0.0, end(0.0, 0.0, 0), end(100.0, 50.0, 2)).unwrap();
        assert_eq!(
            (r.preset.as_str(), &r.adjust[..], r.place),
            ("bentConnector3", &[("adj1".to_string(), 50_000.0)][..], [0.0, 0.0, 100.0, 50.0])
        );
        let kept = [("adj1".to_string(), 30_000.0)];
        assert_eq!(route("curvedConnector3", &kept, 0.0, end(0.0, 0.0, 0), end(80.0, 50.0, 2)).unwrap().adjust, kept);
        // Two the same way in line: 12,700 EMU wide, and 18 times as far out.
        let r = route("bentConnector3", &[], 0.0, end(0.0, 0.0, 0), end(0.0, 50.0, 0)).unwrap();
        assert_eq!((r.place[2] * EMU_PER_PX, r.adjust[0].1), (12_700.0, 1_800_000.0));
        // Straight up, a line is flipped and an elbow turned.
        let r = route("line", &[], 0.0, end(0.0, 100.0, 3), end(0.0, 0.0, 1)).unwrap();
        assert_eq!((r.place, r.rotation, r.flip_h, r.flip_v), ([0.0, 0.0, 0.0, 100.0], 0.0, false, true));
        let r = route("bentConnector3", &[], 0.0, end(0.0, 100.0, 3), end(40.0, 0.0, 1)).unwrap();
        assert_eq!((r.place, r.rotation, r.flip_h, r.flip_v), ([-30.0, 30.0, 100.0, 40.0], 270.0, false, false));
        // Like one PowerPoint made (`tdf89449.pptx` in LibreOffice's tests), which has -9770 and 104921 before rounding.
        let shape = |x: f64, y: f64, way: u8, around: [f64; 4]| End { at: [x, y], shape: Some((way, around)) };
        let r = route(
            "bentConnector4",
            &[],
            0.0,
            shape(0.0, 0.0, 2, [0.0, -50.0, 150.0, 50.0]),
            shape(246.0, 488.0, 1, [146.0, 388.0, 346.0, 488.0]),
        );
        let r = r.unwrap();
        assert_eq!((r.preset.as_str(), r.rotation, r.flip_h, r.flip_v), ("bentConnector4", 180.0, true, true));
        assert_eq!([r.adjust[0].1, r.adjust[1].1], [-9756.0, 104_918.0]);
        // One end that's free is reached with one turn, and with two it's as it was.
        let free = |x: f64, y: f64| End { at: [x, y], shape: None };
        assert_eq!(route("bentConnector3", &[], 0.0, end(0.0, 0.0, 3), free(50.0, -80.0)).unwrap().preset, "bentConnector2");
        let r = route("bentConnector5", &kept, 90.0, free(0.0, 0.0), free(-40.0, 100.0)).unwrap();
        assert_eq!((r.preset.as_str(), r.place, &r.adjust[..]), ("bentConnector5", [-70.0, 30.0, 100.0, 40.0], &kept[..]));
        assert!(route("rect", &[], 0.0, end(0.0, 0.0, 0), end(1.0, 1.0, 0)).is_none());
    }

    #[test]
    fn shapes_have_their_sites() {
        let of = |name: &str| sites(&Element::new(ns::A, "prstGeom").with_attr("", "prst", name), 100.0, 50.0);
        let site = |x: f64, y: f64, way: f64| Site { at: [x, y], way };
        assert_eq!(of("rect"), [site(50.0, 0.0, 270.0), site(0.0, 25.0, 180.0), site(50.0, 50.0, 90.0), site(100.0, 25.0, 0.0)]);
        assert_eq!((of("ellipse").len(), of("star5").len(), of("bentConnector3").len()), (8, 5, 0));
        assert_eq!(preset_names().filter(|n| !of(n).is_empty()).count(), 174);
    }
}
