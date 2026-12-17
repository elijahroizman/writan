// GPUI paints quads, paths, text and images without a transform. A display
// group that is turned or flipped is flattened here into items in its
// parent's coordinates: shapes, lines and outlines turn with the group, and
// text and pictures move to where the group puts them but stay upright.
use office_engine::display::Item;

type Map<'a> = &'a dyn Fn(f64, f64) -> (f64, f64);

/// The items of a turned or flipped group, in the coordinates the group sits in.
pub fn flatten_group(group: &Item) -> Vec<Item> {
    let mut out = Vec::new();
    flatten(std::slice::from_ref(group), &|x, y| (x, y), &mut out);
    out
}

/// Maps a point in a group's box `(x, y, w, h)`, turned by `rot` degrees and
/// flipped by `(fh, fv)` about its centre, through `outer`.
fn group_map<'a>(
    (x, y, w, h): (f64, f64, f64, f64),
    (rot, fh, fv): (f64, bool, bool),
    outer: Map<'a>,
) -> impl Fn(f64, f64) -> (f64, f64) + 'a {
    let (s, c) = rot.to_radians().sin_cos();
    move |a, b| {
        let (mut dx, mut dy) = (a - w / 2., b - h / 2.);
        if fh {
            dx = -dx
        }
        if fv {
            dy = -dy
        }
        outer(x + w / 2. + dx * c - dy * s, y + h / 2. + dx * s + dy * c)
    }
}

fn flatten(items: &[Item], map: Map, out: &mut Vec<Item>) {
    for item in items {
        match item {
            Item::Group {
                x,
                y,
                w,
                h,
                rot,
                fh,
                fv,
                items,
                ..
            } => {
                let inner = group_map((*x, *y, *w, *h), (*rot, *fh, *fv), map);
                flatten(items, &inner, out)
            }
            Item::Rect { x, y, w, h, fill } => {
                if fill.is_none() {
                    continue;
                }
                let p =
                    [(*x, *y), (x + w, *y), (x + w, y + h), (*x, y + h)].map(|(a, b)| map(a, b));
                out.push(Item::Path {
                    x: 0.,
                    y: 0.,
                    d: format!(
                        "M{} {}L{} {}L{} {}L{} {}Z",
                        p[0].0, p[0].1, p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1
                    ),
                    fill: fill.clone(),
                    stroke: None,
                    sw: 0.,
                    dash: "",
                    ink: false,
                })
            }
            Item::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                w,
                dash,
            } => {
                let (a, b) = (map(*x1, *y1), map(*x2, *y2));
                out.push(Item::Line {
                    x1: a.0,
                    y1: a.1,
                    x2: b.0,
                    y2: b.1,
                    color: color.clone(),
                    w: *w,
                    dash,
                })
            }
            Item::Path {
                x,
                y,
                d,
                fill,
                stroke,
                sw,
                dash,
                ink,
            } => out.push(Item::Path {
                x: 0.,
                y: 0.,
                d: path(d, &|a, b| map(x + a, y + b)),
                fill: fill.clone(),
                stroke: stroke.clone(),
                sw: *sw,
                dash,
                ink: *ink,
            }),
            Item::Text {
                x,
                y,
                w,
                s,
                text,
                ws,
                link,
                rtl,
            } => {
                let (cx, cy) = map(x + w / 2., *y);
                out.push(Item::Text {
                    x: cx - w / 2.,
                    y: cy,
                    w: *w,
                    s: *s,
                    text: text.clone(),
                    ws: *ws,
                    link: link.clone(),
                    rtl: *rtl,
                })
            }
            Item::Image {
                x,
                y,
                w,
                h,
                media,
                crop,
                id,
            } => {
                let (cx, cy) = map(x + w / 2., y + h / 2.);
                out.push(Item::Image {
                    x: cx - w / 2.,
                    y: cy - h / 2.,
                    w: *w,
                    h: *h,
                    media: media.clone(),
                    crop: *crop,
                    id: id.clone(),
                })
            }
        }
    }
}

/// An SVG path with every point mapped, as absolute moves, lines and curves.
fn path(d: &str, map: Map) -> String {
    use std::fmt::Write;
    use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
    let mut out = String::with_capacity(d.len());
    for segment in SimplifyingPathParser::from(d) {
        let _ = match segment {
            Ok(MoveTo { x, y }) => {
                let p = map(x, y);
                write!(out, "M{} {}", p.0, p.1)
            }
            Ok(LineTo { x, y }) => {
                let p = map(x, y);
                write!(out, "L{} {}", p.0, p.1)
            }
            Ok(Quadratic { x1, y1, x, y }) => {
                let (a, b) = (map(x1, y1), map(x, y));
                write!(out, "Q{} {} {} {}", a.0, a.1, b.0, b.1)
            }
            Ok(CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            }) => {
                let (a, b, c) = (map(x1, y1), map(x2, y2), map(x, y));
                write!(out, "C{} {} {} {} {} {}", a.0, a.1, b.0, b.1, c.0, c.1)
            }
            Ok(ClosePath) => write!(out, "Z"),
            Err(_) => break,
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[::core::prelude::v1::test]
    fn a_quarter_turn_turns_shapes_and_moves_text() {
        let group = Item::Group {
            x: 100.,
            y: 100.,
            w: 200.,
            h: 100.,
            rot: 90.,
            fh: false,
            fv: false,
            clip: false,
            id: None,
            items: vec![
                Item::Rect {
                    x: 0.,
                    y: 0.,
                    w: 200.,
                    h: 100.,
                    fill: Some("#ff0000".into()),
                },
                Item::Path {
                    x: 10.,
                    y: 0.,
                    d: "M0 0L190 0".into(),
                    fill: None,
                    stroke: Some("#000".into()),
                    sw: 1.,
                    dash: "",
                    ink: false,
                },
                Item::Text {
                    x: 50.,
                    y: 50.,
                    w: 100.,
                    s: 0,
                    text: "Hi".into(),
                    ws: 0.,
                    link: None,
                    rtl: false,
                },
            ],
        };
        let flat = flatten_group(&group);
        let Item::Path { d, .. } = &flat[0] else {
            panic!("{flat:?}")
        };
        // The 200 × 100 box turned about its centre (200, 150) spans 150..250 across.
        let numbers: Vec<f64> = d
            .split(|c: char| c.is_ascii_alphabetic() || c == ' ')
            .filter_map(|n| n.parse().ok())
            .collect();
        let xs: Vec<f64> = numbers.iter().step_by(2).copied().collect();
        let ys: Vec<f64> = numbers.iter().skip(1).step_by(2).copied().collect();
        assert!(close(xs.iter().copied().fold(f64::MAX, f64::min), 150.));
        assert!(close(xs.iter().copied().fold(f64::MIN, f64::max), 250.));
        assert!(close(ys.iter().copied().fold(f64::MAX, f64::min), 50.));
        assert!(close(ys.iter().copied().fold(f64::MIN, f64::max), 250.));
        // The text's centre stays at the group's centre.
        let Item::Text { x, y, w, .. } = &flat[2] else {
            panic!()
        };
        assert!(close(x + w / 2., 200.) && close(*y, 150.));
    }

    #[::core::prelude::v1::test]
    fn a_flip_mirrors_and_nested_groups_compose() {
        let inner = Item::Group {
            x: 0.,
            y: 0.,
            w: 10.,
            h: 10.,
            rot: 180.,
            fh: false,
            fv: false,
            clip: false,
            id: None,
            items: vec![Item::Line {
                x1: 0.,
                y1: 0.,
                x2: 10.,
                y2: 0.,
                color: "#000".into(),
                w: 1.,
                dash: "",
            }],
        };
        let outer = Item::Group {
            x: 0.,
            y: 0.,
            w: 10.,
            h: 10.,
            rot: 0.,
            fh: false,
            fv: true,
            clip: false,
            id: None,
            items: vec![inner],
        };
        // Turned half way, the top edge becomes the bottom; flipped, it is the top again.
        let Item::Line { y1, y2, .. } = flatten_group(&outer)[0] else {
            panic!()
        };
        assert!(close(y1, 0.) && close(y2, 0.));
    }
}
