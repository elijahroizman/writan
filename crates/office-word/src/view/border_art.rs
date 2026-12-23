//! Page borders made of little pictures, which Word calls art. The pictures are Writan's own, one
//! for each name a file can give, in `border_art.dat`: a line each, on a 32 by 32 grid.
//!
//! `*name` is a picture that stands upright all around the page, with even gaps. `~name` is a pattern
//! that turns with the side it's on and leaves none. After it, its layers from the bottom up, between
//! `|`: a color and a path to fill, or a color, `/` and a width to draw it with. `k` is the border's
//! own color and `w` white. In a path, `O` is an ellipse: its center and how far it goes across and
//! down. `=` before a color is a band all around instead, from and to so far in from the outside. What
//! follows `^` goes in the top left corner, and turned in the others.
//!
//! A document can have pictures of its own for a side and its corners instead (`r:id`, `r:topLeft`…).

use office_engine::display::{r, Item};

const TABLE: &str = include_str!("border_art.dat");

/// A side's art: its name, how wide it is, and its color. Pictures of the document's own (`own`) go before
/// the one by that name: the side's, and those of the corners it starts and ends with, each with how many
/// times as wide as high it is. A corner without one has the side's.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Art {
    pub(super) name: String,
    pub(super) size: f64,
    pub(super) color: String,
    pub(super) own: [Option<(String, f64)>; 3],
}

/// A tile on the page: its middle, its size there, and how many quarters it's turned.
struct Tile {
    middle: (f64, f64),
    size: (f64, f64),
    turn: u8,
}

/// The art along the sides (top, right, bottom, left) of a box, inside its edges (left, top, right,
/// bottom). `None` when a name isn't one of Word's.
pub(super) fn paint(sides: &[Option<Art>; 4], (x0, y0, x1, y1): (f64, f64, f64, f64)) -> Option<Vec<Item>> {
    let mut out = Vec::new();
    let size = |i: usize| sides[i].as_ref().map_or(0.0, |s| s.size);
    let [top, right, bottom, left] = [0, 1, 2, 3].map(size);
    for (i, art) in sides.iter().enumerate() {
        // (Sides alike are drawn as one.)
        let Some(art) = art.as_ref().filter(|a| !sides[..i].iter().flatten().any(|b| b == *a)) else { continue };
        let of = |i: usize| sides[i].as_ref() == Some(art);
        let line = match TABLE.lines().find(|l| l[1..].split('|').next() == Some(&art.name)) {
            Some(line) => line,
            // (Word shows nothing for one of the document's own that isn't there.)
            None if art.name == "custom" || art.own.iter().any(Option::is_some) => "*",
            None => return None,
        };
        let [own, ends @ ..] = &art.own;
        let (line, corner) = line.split_once('^').map_or((line, None), |(l, c)| (l, Some(c)));
        let pattern = line.starts_with('~');
        let (mut tiles, mut corners) = (Vec::new(), Vec::new());
        for i in (0..4).filter(|&i| of(i)) {
            let across = i % 2 == 0;
            // (A corner can have a picture where no side goes down from it.)
            let end = |wide: f64, k: usize| if wide == 0.0 && ends[k].is_some() { art.size } else { wide };
            let (left, right) = (end(left, 0), end(right, 1));
            let (from, to) = if across { (x0 + left, x1 - right) } else { (y0 + top, y1 - bottom) };
            let room = (to - from).max(0.0);
            let whole = match own {
                Some((_, ratio)) if across => art.size * ratio,
                Some((_, ratio)) => art.size / ratio,
                None => art.size,
            };
            // As many as fit, each a little longer in a pattern and with a little room around it otherwise.
            let count = if pattern && own.is_none() { (room / whole).round().max(1.0) } else { (room / whole).floor() };
            let step = room / count.max(1.0);
            let half = art.size / 2.0;
            let line = [y0 + half, x1 - half, y1 - half, x0 + half][i];
            for n in 0..count as usize {
                let at = from + (n as f64 + 0.5) * step;
                let long = if pattern && own.is_none() { step } else { whole };
                tiles.push(Tile {
                    middle: if across { (at, line) } else { (line, at) },
                    size: if across { (long, art.size) } else { (art.size, long) },
                    turn: if pattern { i as u8 } else { 0 },
                });
            }
            // A corner goes with the side across the page.
            let turns = if i == 0 { [0, 1] } else { [3, 2] };
            for (k, x, wide) in [(0, x0, left), (1, x1, right)] {
                if across && wide > 0.0 {
                    let (turn, middle) = (turns[k], (if k == 0 { x + wide / 2.0 } else { x - wide / 2.0 }, line));
                    if let Some((media, _)) = ends[k].as_ref().or(own.as_ref()) {
                        out.push(picture(media, middle, (wide, art.size)));
                        continue;
                    }
                    corners.push(Tile { middle, size: (wide, art.size), turn: if pattern { turn } else { 0 } });
                }
            }
        }
        if let Some((media, _)) = own {
            out.extend(tiles.iter().map(|t| picture(media, t.middle, t.size)));
            continue;
        }
        if corner.is_none() {
            tiles.append(&mut corners);
        }
        for layer in line.split('|').skip(1) {
            let Some(band) = layer.strip_prefix('=') else {
                out.extend(draw(layer, &tiles, art));
                continue;
            };
            let mut parts = band.split(' ');
            let color = parts.next()?;
            let (a, b) = (parts.next()?.parse::<f64>().ok()? / 32.0, parts.next()?.parse::<f64>().ok()? / 32.0);
            let mut d = String::new();
            let (l, t, rt, bt) = (x0 + a * left, y0 + a * top, x1 - a * right, y1 - a * bottom);
            let strips = [(l, t, rt, y0 + b * top), (x1 - b * right, t, rt, bt), (l, y1 - b * bottom, rt, bt), (l, t, x0 + b * left, bt)];
            for (_, (x, y, x2, y2)) in strips.into_iter().enumerate().filter(|(i, _)| of(*i)) {
                d += &format!("M{0} {1} {2} {1} {2} {3} {0} {3}Z", r(x), r(y), r(x2), r(y2));
            }
            out.push(path(d, Some(color), None, art));
        }
        for layer in corner.iter().flat_map(|c| c.split('|')) {
            out.extend(draw(layer, &corners, art));
        }
    }
    Some(out)
}

fn picture(media: &str, middle: (f64, f64), size: (f64, f64)) -> Item {
    let (x, y) = (r(middle.0 - size.0 / 2.0), r(middle.1 - size.1 / 2.0));
    Item::Image { x, y, w: r(size.0), h: r(size.1), media: media.to_string(), crop: None, id: None }
}

/// One layer of a tile, everywhere it goes, as one path.
fn draw(layer: &str, tiles: &[Tile], art: &Art) -> Option<Item> {
    let (color, shape) = layer.split_once(' ')?;
    let mut d = String::new();
    for tile in tiles {
        trace(shape, tile, &mut d);
    }
    match color.split_once('/') {
        Some((color, width)) => Some(path(d, None, Some((color, width.parse::<f64>().ok()? * art.size / 32.0)), art)),
        None => Some(path(d, Some(color), None, art)),
    }
}

fn path(d: String, fill: Option<&str>, stroke: Option<(&str, f64)>, art: &Art) -> Item {
    let color = |c: &str| match c {
        "k" => art.color.clone(),
        "w" => "#ffffff".into(),
        // (Three digits stand for six.)
        c if c.len() == 3 => c.chars().fold("#".into(), |s: String, c| s + &format!("{c}{c}")),
        c => format!("#{c}"),
    };
    let own = |c: &str| c == "k" && art.color == "#000000";
    Item::Path {
        x: 0.0,
        y: 0.0,
        d,
        fill: fill.map(color),
        stroke: stroke.map(|s| color(s.0)),
        sw: stroke.map_or(0.0, |s| r(s.1)),
        dash: "solid",
        ink: fill.is_some_and(own),
    }
}

/// Adds a path of the grid to `d`, where a tile is.
fn trace(shape: &str, tile: &Tile, d: &mut String) {
    let point = |x: f64, y: f64| {
        let (mut u, mut v) = (x / 32.0 - 0.5, y / 32.0 - 0.5);
        for _ in 0..tile.turn {
            (u, v) = (-v, u);
        }
        format!("{} {} ", r(tile.middle.0 + u * tile.size.0), r(tile.middle.1 + v * tile.size.1))
    };
    let mut at = (0.0, 0.0);
    let mut rest = shape;
    while let Some(command) = rest.chars().next() {
        let end = rest[1..].find(|c: char| c.is_ascii_uppercase()).map_or(rest.len(), |i| i + 1);
        let v: Vec<f64> = rest[1..end].split(' ').filter_map(|n| n.parse().ok()).collect();
        rest = &rest[end..];
        match command {
            'H' => at.0 = v[0],
            'V' => at.1 = v[0],
            'O' => {
                // Four curves, the way everyone draws one.
                let [x, y, a, b] = v[..] else { return };
                let (i, j) = (a * 0.5523, b * 0.5523);
                *d += &format!("M{}", point(x - a, y));
                let quarters = [
                    [(x - a, y - j), (x - i, y - b), (x, y - b)],
                    [(x + i, y - b), (x + a, y - j), (x + a, y)],
                    [(x + a, y + j), (x + i, y + b), (x, y + b)],
                    [(x - i, y + b), (x - a, y + j), (x - a, y)],
                ];
                for q in quarters {
                    *d += "C";
                    q.iter().for_each(|p| *d += &point(p.0, p.1));
                }
                *d += "Z";
                continue;
            }
            'Z' => {
                *d += "Z";
                continue;
            }
            _ => {
                d.push(command);
                for p in v.as_chunks::<2>().0 {
                    *d += &point(p[0], p[1]);
                    at = (p[0], p[1]);
                }
                continue;
            }
        }
        *d += &format!("L{}", point(at.0, at.1));
    }
}

/// The names of the pictures.
#[cfg(test)]
pub(super) fn names() -> impl Iterator<Item = &'static str> {
    TABLE.lines().filter_map(|l| l[1..].split('|').next())
}
