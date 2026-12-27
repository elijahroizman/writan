//! Drawing the lines Word has for borders. A plain, dashed or dotted one is a line. The others are made of
//! several, each as far from the outside as Word puts it, or are waves.

use std::fmt::Write;

use crate::display::{r, Item};
use crate::flow::BorderLine;

/// The way out of the box a side is on: up or left, or down or right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    Back,
    On,
}

/// How wide a border is in all when the file says `w` pixels, which for most is one of its lines.
pub fn width(style: &str, w: f64) -> f64 {
    match style {
        "double" => w * 3.0,
        "triple" => w * 5.0,
        "wave" => w * 4.0,
        "doubleWave" => w * 7.0,
        // The thin lines and the gaps by them, or in a wide one the lines, are always as wide: ¾ pt.
        "thinThickSmallGap" | "thickThinSmallGap" => w + 2.0,
        "thinThickThinSmallGap" => w + 4.0,
        "thinThickMediumGap" | "thickThinMediumGap" => w * 2.0,
        "thinThickThinMediumGap" => w * 3.0,
        "thinThickLargeGap" | "thickThinLargeGap" => w + 3.0,
        "thinThickThinLargeGap" => w * 2.0 + 4.0,
        _ => w,
    }
}

/// A border's lines from the outside in: how wide each is and the gap after it, and whether it's a light one.
/// `w` is how wide it is in all.
fn strips(style: &str, w: f64, out: Out) -> Option<Vec<(f64, f64, bool)>> {
    // A box that stands out is light above and on the left.
    let lit = out == Out::Back;
    let mut all = match style {
        "double" => vec![(w / 3.0, w / 3.0), (w / 3.0, 0.0)],
        "triple" => vec![(w / 5.0, w / 5.0), (w / 5.0, w / 5.0), (w / 5.0, 0.0)],
        "thinThickSmallGap" | "thickThinSmallGap" => vec![(w - 2.0, 1.0), (1.0, 0.0)],
        "thinThickMediumGap" | "thickThinMediumGap" => vec![(w / 2.0, w / 4.0), (w / 4.0, 0.0)],
        "thinThickLargeGap" | "thickThinLargeGap" => vec![(2.0, w - 3.0), (1.0, 0.0)],
        "thinThickThinSmallGap" => vec![(1.0, 1.0), (w - 4.0, 1.0), (1.0, 0.0)],
        "thinThickThinMediumGap" => vec![(w / 6.0, w / 6.0), (w / 3.0, w / 6.0), (w / 6.0, 0.0)],
        "thinThickThinLargeGap" => vec![(1.0, w / 2.0 - 2.0), (2.0, w / 2.0 - 2.0), (1.0, 0.0)],
        "outset" => return Some(vec![(w, 0.0, lit)]),
        "inset" => return Some(vec![(w, 0.0, !lit)]),
        "threeDEmboss" => return Some(vec![(w / 2.0, 0.0, lit), (w / 2.0, 0.0, !lit)]),
        "threeDEngrave" => return Some(vec![(w / 2.0, 0.0, !lit), (w / 2.0, 0.0, lit)]),
        _ => return None,
    };
    // Word names them from the inside: a thin line in a thick one, and the other way round.
    if style.starts_with("thickThin") {
        let (outer, inner) = (all[0], all[1]);
        all = vec![(inner.0, outer.1), (outer.0, 0.0)];
    }
    // Thinner than a pixel, they'd run together.
    let least = all.iter().flat_map(|s| [s.0, s.1]).filter(|v| *v > 0.0).fold(1.0, f64::min);
    Some(all.into_iter().map(|(line, gap)| (line / least, gap / least, false)).collect())
}

/// Two parts white to one of `#rrggbb`.
fn light(color: &str) -> String {
    let part = |i: usize| color.get(i..i + 2).and_then(|h| u32::from_str_radix(h, 16).ok());
    match (part(1), part(3), part(5)) {
        (Some(a), Some(b), Some(c)) if color.starts_with('#') => {
            let [a, b, c] = [a, b, c].map(|v| (v + 510) / 3);
            format!("#{a:02x}{b:02x}{c:02x}")
        }
        _ => color.to_string(),
    }
}

/// A line's start and end: x, y, x, y.
pub type Ends = (f64, f64, f64, f64);

/// Draws one side of a box, from one corner to the next through the middle of the border. `corners` says whether
/// the sides it meets at its start and end have borders too, whose lines then meet this one's.
pub fn draw(b: &BorderLine, (x1, y1, x2, y2): Ends, side: Out, corners: [bool; 2], out: &mut Vec<Item>) {
    let level = (y1 - y2).abs() < 0.01;
    if matches!(b.style, "wave" | "doubleWave") {
        let (stroke, apart) = if b.style == "wave" { (b.width / 4.0, 0.0) } else { (b.width / 7.0, b.width * 3.0 / 7.0) };
        let high = stroke * 1.5;
        for at in if apart > 0.0 { vec![-apart / 2.0, apart / 2.0] } else { vec![0.0] } {
            let half = (stroke * 4.0).max(3.0);
            let (x, y, len) = if level { (x1, y1 + at, x2 - x1) } else { (x1 + at, y1, y2 - y1) };
            let mut d = String::from("M0 0");
            // The last is only as long as what's left, and as much lower.
            let mut at = 0.0;
            for turn in [-2.0, 2.0].into_iter().cycle() {
                let long = half.min(len - at);
                if long < 0.05 {
                    break;
                }
                let up = turn * high * long / half;
                let _ = match level {
                    true => write!(d, "q{} {} {} 0", r(long / 2.0), r(up), r(long)),
                    false => write!(d, "q{} {} 0 {}", r(up), r(long / 2.0), r(long)),
                };
                at += long;
            }
            out.push(Item::Path {
                x: r(x),
                y: r(y),
                d,
                fill: None,
                stroke: Some(b.color.clone()),
                sw: r(stroke),
                dash: "solid",
                ink: false,
            });
        }
        return;
    }
    if b.style == "dashDotStroked" {
        // A dash and a dot in turn, cut into slanted stripes.
        let (w, start, end) = if level { (b.width, x1, x2) } else { (b.width, y1, y2) };
        let (wide, step, lean) = (w * 0.35, w * 0.6, w * 0.5);
        let mut d = String::new();
        let mut from = 0.0;
        for long in [3.2, 1.0].into_iter().cycle() {
            if from >= end - start {
                break;
            }
            let to = (from + long * w).min(end - start);
            let mut at = from;
            while at + wide + lean <= to + 0.01 {
                let corners = [(at, w / 2.0), (at + wide, w / 2.0), (at + wide + lean, -w / 2.0), (at + lean, -w / 2.0)];
                for (i, (along, across)) in corners.into_iter().enumerate() {
                    let (x, y) = if level { (along, across) } else { (across, along) };
                    let _ = write!(d, "{}{} {}", if i == 0 { 'M' } else { 'L' }, r(x), r(y));
                }
                d.push('Z');
                at += step;
            }
            from = to + w;
        }
        let fill = Some(b.color.clone());
        out.push(Item::Path { x: r(x1), y: r(y1), d, fill, stroke: None, sw: 0.0, dash: "solid", ink: false });
        return;
    }
    let line = |(x1, y1, x2, y2): (f64, f64, f64, f64), w: f64, color: String, dash: &'static str| Item::Line {
        x1: r(x1),
        y1: r(y1),
        x2: r(x2),
        y2: r(y2),
        color,
        w: r(w),
        dash,
    };
    let Some(strips) = strips(b.style, b.width, side) else {
        out.push(line((x1, y1, x2, y2), b.width, b.color.clone(), b.style));
        return;
    };
    let all: f64 = strips.iter().map(|s| s.0 + s.1).sum();
    let inward = if side == Out::Back { 1.0 } else { -1.0 };
    let mut from = 0.0;
    for (w, gap, lit) in strips {
        let at = inward * (from + w / 2.0 - all / 2.0);
        // Each meets the one as far in on the next side.
        let [a, z] = corners.map(|c| if c { from } else { 0.0 });
        let place = if level { (x1 + a, y1 + at, x2 - z, y2 + at) } else { (x1 + at, y1 + a, x2 + at, y2 - z) };
        out.push(line(place, w, if lit { light(&b.color) } else { b.color.clone() }, "solid"));
        from += w + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_several_are_as_wide_as_word_has_them_and_meet_in_corners() {
        let side = |style: &'static str, w: f64, side| {
            let mut out = Vec::new();
            let b = BorderLine { width: width(style, w), color: "#000000".into(), style };
            draw(&b, (0.0, 10.0, 100.0, 10.0), side, [true, false], &mut out);
            let line = |i| if let Item::Line { x1, y1, x2, w, color, .. } = i { (x1, y1, x2, w, color) } else { panic!() };
            out.into_iter().map(line).collect::<Vec<_>>()
        };
        let black = || "#000000".to_string();
        // A thick line outside a thin one, above and below.
        assert_eq!(side("thinThickSmallGap", 4.0, Out::Back), [(0.0, 9.0, 100.0, 4.0, black()), (5.0, 12.5, 100.0, 1.0, black())]);
        assert_eq!(side("thinThickSmallGap", 4.0, Out::On), [(0.0, 11.0, 100.0, 4.0, black()), (5.0, 7.5, 100.0, 1.0, black())]);
        assert_eq!(side("thickThinSmallGap", 4.0, Out::Back).iter().map(|l| l.3).collect::<Vec<_>>(), [1.0, 4.0]);
        // Half a point's double is wide enough to see as two.
        assert_eq!(side("double", 2.0 / 3.0, Out::Back).iter().map(|l| (l.1, l.3)).collect::<Vec<_>>(), [(9.0, 1.0), (11.0, 1.0)]);
        assert_eq!(side("outset", 4.0, Out::Back)[0].4, "#aaaaaa");
        assert_eq!(side("outset", 4.0, Out::On)[0].4, "#000000");
        // A wave longer than the side still reaches its end.
        let mut wave = Vec::new();
        let b = BorderLine { width: width("wave", 16.0), color: "#000000".into(), style: "wave" };
        draw(&b, (0.0, 0.0, 0.0, 20.0), Out::Back, [true; 2], &mut wave);
        assert!(matches!(wave.as_slice(), [Item::Path { d, .. }] if d.ends_with(" 20")), "{wave:?}");
        // Stripes stay within the line.
        let mut striped = Vec::new();
        let b = BorderLine { width: 4.0, color: "#000000".into(), style: "dashDotStroked" };
        draw(&b, (0.0, 10.0, 0.0, 60.0), Out::Back, [true; 2], &mut striped);
        let [Item::Path { d, .. }] = striped.as_slice() else { panic!() };
        let ends: Vec<f64> = d.split(['M', 'L', 'Z']).filter_map(|p| p.split_once(' ')?.1.parse().ok()).collect();
        assert!(ends.len() >= 40 && ends.iter().all(|v| (0.0..=50.01).contains(v)), "{d}");
        for style in ["triple", "thinThickThinLargeGap", "thinThickThinMediumGap", "thinThickThinSmallGap"] {
            assert_eq!(side(style, 4.0, Out::Back).len(), 3);
        }
    }
}
