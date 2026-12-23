//! Fills, lines and shadows.

use std::fmt::Write;

use super::color::{Color, Scheme};
use super::geometry::angle;
use super::records::{i32_at, u32_at};
use super::shape::{array, prop, Props, Rect};
use super::xml::Units;

/// What a fill needs from the slide it's on.
pub trait Pictures {
    /// The relationship to the picture a property names by its number.
    fn picture(&mut self, props: &Props, id: u16) -> Option<String>;
    /// The preset a two-color pattern is, or a picture of it in these colors.
    fn pattern(&mut self, props: &Props, id: u16, front: [u8; 3], back: [u8; 3]) -> Option<Pattern>;
}

pub enum Pattern {
    Preset(&'static str),
    Picture(String),
}

/// A color in a shape's properties (`OfficeArtCOLORREF`): a place in the scheme, plain red, green
/// and blue, or one worked out from the shape's other colors.
pub fn color(props: &Props, scheme: &Scheme, value: u32, depth: u8) -> Option<Color> {
    let [r, g, b, flags] = value.to_le_bytes();
    if flags == 0xFF {
        return None;
    }
    if flags & 0x08 != 0 {
        return Some(Color::Scheme(r.min(7)));
    }
    if flags & 0x10 == 0 {
        return Some(Color::Rgb([r, g, b]));
    }
    let index = r as u16 | (g as u16) << 8;
    let other = |id: u16, default: u32| {
        if depth > 3 {
            return None;
        }
        color(props, scheme, props.get(id).unwrap_or(default), depth + 1)
    };
    let base = match index & 0xFF {
        0xF0 | 0xF7 => other(prop::FILL_COLOR, 0xFF_FFFF),
        0xF1 | 0xF2 => other(prop::LINE_COLOR, 0),
        0xF3 => other(prop::SHADOW_COLOR, 0x80_8080),
        0xF5 => other(prop::FILL_BACK, 0xFF_FFFF),
        0xF6 => other(prop::LINE_BACK, 0xFF_FFFF),
        0xF4 => None,
        // Windows' own colors: the ones that aren't white or black are grays by default.
        5 | 14 | 20 | 24 => Some(Color::Rgb([255; 3])),
        6 | 7 | 8 | 9 | 18 | 21 | 23 => Some(Color::Rgb([0; 3])),
        12 | 16 | 17 => Some(Color::Rgb([128; 3])),
        13 => Some(Color::Rgb([0, 0, 128])),
        _ => Some(Color::Rgb([192; 3])),
    }?;
    if index & 0xFF00 == 0 {
        return Some(base);
    }
    let amount = b as i32;
    let mut rgb = base.rgb(scheme).map(|c| c as i32);
    if index & 0x8000 != 0 {
        rgb = [(rgb[0] * 77 + rgb[1] * 151 + rgb[2] * 28) / 256; 3];
    }
    let change = |c: i32| match index >> 8 & 0xF {
        1 => c * amount / 255,
        2 => 255 - (255 - c) * amount / 255,
        3 => c + amount,
        4 => c - amount,
        5 => amount - c,
        6 => {
            if c < amount {
                0
            } else {
                255
            }
        }
        _ => c,
    };
    rgb = rgb.map(|c| change(c).clamp(0, 255));
    if index & 0x2000 != 0 {
        rgb = rgb.map(|c| 255 - c);
    }
    if index & 0x4000 != 0 {
        rgb = rgb.map(|c| c ^ 0x80);
    }
    Some(Color::Rgb(rgb.map(|c| c as u8)))
}

fn color_of(props: &Props, scheme: &Scheme, id: u16, default: u32) -> Color {
    color(props, scheme, props.get(id).unwrap_or(default), 0).unwrap_or(Color::Rgb([255; 3]))
}

/// Whether the shape is filled. Lines and open brackets say they can't be.
pub fn is_filled(props: &Props) -> bool {
    props.flag(prop::FILL_FLAGS, 0x10).unwrap_or(true) && props.flag(prop::GEO_FLAGS, 1).unwrap_or(true)
}

/// The fill is the slide's own background, seen through the shape.
pub fn shows_background(props: &Props) -> bool {
    is_filled(props) && props.get(prop::FILL_TYPE) == Some(9)
}

pub fn write_fill(out: &mut String, props: &Props, scheme: &Scheme, pictures: &mut dyn Pictures) {
    if !is_filled(props) {
        out.push_str("<a:noFill/>");
        return;
    }
    let front = color_of(props, scheme, prop::FILL_COLOR, 0xFF_FFFF);
    let back = color_of(props, scheme, prop::FILL_BACK, 0xFF_FFFF);
    let opacity = props.get(prop::FILL_OPACITY).unwrap_or(0x1_0000);
    let solid = |out: &mut String| {
        out.push_str("<a:solidFill>");
        front.write(out, Some(opacity));
        out.push_str("</a:solidFill>");
    };
    match props.get(prop::FILL_TYPE).unwrap_or(0) {
        1 => match pictures.pattern(props, prop::FILL_PICTURE, front.rgb(scheme), back.rgb(scheme)) {
            Some(Pattern::Preset(name)) => {
                let _ = write!(out, "<a:pattFill prst=\"{name}\"><a:fgClr>");
                front.write(out, Some(opacity));
                out.push_str("</a:fgClr><a:bgClr>");
                back.write(out, Some(props.get(prop::FILL_BACK_OPACITY).unwrap_or(0x1_0000)));
                out.push_str("</a:bgClr></a:pattFill>");
            }
            Some(Pattern::Picture(id)) => write_picture(out, props, &id, opacity, true),
            None => solid(out),
        },
        kind @ (2 | 3) => match pictures.picture(props, prop::FILL_PICTURE) {
            Some(id) => write_picture(out, props, &id, opacity, kind == 2),
            None => solid(out),
        },
        kind @ 4..=8 => {
            write_gradient(out, props, scheme, kind, (front, opacity), (back, props.get(prop::FILL_BACK_OPACITY).unwrap_or(0x1_0000)))
        }
        _ => solid(out),
    }
}

/// Whether a fill turns with its shape: `1` if it does.
fn turns(props: &Props) -> u8 {
    props.flag(prop::FILL_FLAGS, 0x20).unwrap_or(false) as u8
}

fn write_picture(out: &mut String, props: &Props, id: &str, opacity: u32, tiled: bool) {
    let _ = write!(out, "<a:blipFill dpi=\"0\" rotWithShape=\"{}\"><a:blip r:embed=\"{id}\"", turns(props));
    match opacity {
        0x1_0000.. => out.push_str("/>"),
        _ => _ = write!(out, "><a:alphaModFix amt=\"{}\"/></a:blip>", opacity as u64 * 100_000 / 0x1_0000),
    }
    out.push_str(if tiled {
        "<a:srcRect/><a:tile tx=\"0\" ty=\"0\" sx=\"100000\" sy=\"100000\" flip=\"none\" algn=\"tl\"/></a:blipFill>"
    } else {
        "<a:srcRect/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"
    });
}

fn write_gradient(out: &mut String, props: &Props, scheme: &Scheme, kind: u32, first: (Color, u32), last: (Color, u32)) {
    // The colors on the way from the first to the last, at a share of it.
    let mut stops: Vec<(f64, Color, u32)> = props
        .data(prop::FILL_STOPS)
        .and_then(array)
        .filter(|(size, _)| *size == 8)
        .into_iter()
        .flat_map(|(_, s)| s)
        .take(64)
        .filter_map(|s| {
            let at = (i32_at(s, 4)? as f64 / 65536.0).clamp(0.0, 1.0);
            let opacity = first.1 as f64 + (last.1 as f64 - first.1 as f64) * at;
            Some((at, color(props, scheme, u32_at(s, 0)?, 0)?, opacity as u32))
        })
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    if stops.len() < 2 {
        stops = vec![(0.0, first.0, first.1), (1.0, last.0, last.1)];
    }

    // The focus is where the last color is: at 0 the gradient runs once, and at 50% it goes to the
    // middle and back. Below 0 the colors change places.
    //
    // PowerPoint 97 turned gradients the other way, by negative angles. Files show it had the colors
    // the other way round then too: with a focus of -50% and an angle of -90, the last is in the middle.
    let focus = (props.int(prop::FILL_FOCUS).unwrap_or(0) as f64 / 100.0).clamp(-1.0, 1.0);
    let linear = matches!(kind, 4 | 7);
    let backwards = linear && props.int(prop::FILL_ANGLE).is_some_and(|a| a < 0);
    if (focus < 0.0) != backwards {
        stops.reverse();
        stops.iter_mut().for_each(|s| s.0 = 1.0 - s.0);
    }
    let peak = 1.0 - focus.abs();
    // Backwards all the way is the same as turned around.
    let around = linear && peak == 0.0;
    let peak = if around { 1.0 } else { peak };
    let mut placed = Vec::with_capacity(stops.len() * 2);
    if peak > 0.0 {
        placed.extend(stops.iter().map(|s| (s.0 * peak, s.1, s.2)));
    }
    if peak < 1.0 {
        placed.extend(stops.iter().rev().map(|s| (1.0 - s.0 * (1.0 - peak), s.1, s.2)));
    }
    if !linear {
        // Ours start at the edge, and DrawingML's in the middle.
        placed.reverse();
        placed.iter_mut().for_each(|s| s.0 = 1.0 - s.0);
    }

    let _ = write!(out, "<a:gradFill rotWithShape=\"{}\"><a:gsLst>", turns(props));
    let mut before = None;
    for (at, color, opacity) in placed {
        // Going up and back down has the last color twice in one place.
        if before.replace((at, color)) == Some((at, color)) {
            continue;
        }
        let _ = write!(out, "<a:gs pos=\"{:.0}\">", at * 100_000.0);
        color.write(out, Some(opacity));
        out.push_str("</a:gs>");
    }
    out.push_str("</a:gsLst>");
    if linear {
        // From straight up, turning left. DrawingML's go from the right, turning right.
        let turn = angle(if around { 90.0 } else { 270.0 } - props.fixed(prop::FILL_ANGLE).unwrap_or(0.0));
        let _ = write!(out, "<a:lin ang=\"{turn:.0}\" scaled=\"1\"/>");
    } else {
        let share = |id| (props.fixed(id).unwrap_or(0.0).clamp(0.0, 1.0) * 100_000.0) as i64;
        let (l, t, r, b) = (share(prop::FILL_TO_LEFT), share(prop::FILL_TO_TOP), share(prop::FILL_TO_RIGHT), share(prop::FILL_TO_BOTTOM));
        let path = if kind == 6 { "shape" } else { "rect" };
        let (r, b) = if kind == 6 && (l, t, r, b) == (0, 0, 0, 0) { (50_000, 50_000) } else { (100_000 - r, 100_000 - b) };
        let (l, t) = if kind == 6 && (l, t) == (0, 0) && r == 50_000 { (50_000, 50_000) } else { (l, t) };
        let _ = write!(out, "<a:path path=\"{path}\"><a:fillToRect l=\"{l}\" t=\"{t}\" r=\"{r}\" b=\"{b}\"/></a:path>");
    }
    out.push_str("</a:gradFill>");
}

/// Whether the shape has a line around it.
pub fn is_lined(props: &Props) -> bool {
    props.flag(prop::LINE_FLAGS, 0x8).unwrap_or(true) && props.flag(prop::GEO_FLAGS, 0x8).unwrap_or(true)
}

/// `a:ln`, or the like for a table cell's edge.
pub fn write_line(out: &mut String, tag: &str, props: &Props, scheme: &Scheme, pictures: &mut dyn Pictures) {
    if !is_lined(props) {
        let _ = write!(out, "<a:{tag}><a:noFill/></a:{tag}>");
        return;
    }
    let get = |id| props.get(id).unwrap_or(0);
    let _ = write!(out, "<a:{tag} w=\"{}\"", props.get(prop::LINE_WIDTH).unwrap_or(9525).min(20_116_800));
    match get(prop::LINE_CAP) {
        0 if props.get(prop::LINE_CAP).is_some() => out.push_str(" cap=\"rnd\""),
        1 => out.push_str(" cap=\"sq\""),
        _ => {}
    }
    if let Some(style) =
        [None, Some("dbl"), Some("thickThin"), Some("thinThick"), Some("tri")].get(get(prop::LINE_STYLE) as usize).copied().flatten()
    {
        let _ = write!(out, " cmpd=\"{style}\"");
    }
    out.push('>');
    let front = color_of(props, scheme, prop::LINE_COLOR, 0);
    let opacity = props.get(prop::LINE_OPACITY);
    let pattern = (get(prop::LINE_TYPE) == 1)
        .then(|| {
            pictures.pattern(props, prop::LINE_PICTURE, front.rgb(scheme), color_of(props, scheme, prop::LINE_BACK, 0xFF_FFFF).rgb(scheme))
        })
        .flatten();
    if let Some(Pattern::Preset(name)) = pattern {
        let _ = write!(out, "<a:pattFill prst=\"{name}\"><a:fgClr>");
        front.write(out, opacity);
        out.push_str("</a:fgClr><a:bgClr>");
        color_of(props, scheme, prop::LINE_BACK, 0xFF_FFFF).write(out, opacity);
        out.push_str("</a:bgClr></a:pattFill>");
    } else {
        out.push_str("<a:solidFill>");
        front.write(out, opacity);
        out.push_str("</a:solidFill>");
    }
    const DASHES: [&str; 11] =
        ["solid", "sysDash", "sysDot", "sysDashDot", "sysDashDotDot", "dot", "dash", "lgDash", "dashDot", "lgDashDot", "lgDashDotDot"];
    let custom = props.data(prop::LINE_CUSTOM_DASH).and_then(array).filter(|(size, _)| *size == 4);
    match (get(prop::LINE_DASH), custom) {
        (0, Some((_, lengths))) => {
            // Dashes and gaps in turn, each so many times the line's width.
            let lengths: Vec<u32> = lengths.filter_map(|l| u32_at(l, 0)).take(32).map(|l| l.min(1000) * 100_000).collect();
            if lengths.len() >= 2 {
                out.push_str("<a:custDash>");
                for pair in lengths.as_chunks::<2>().0 {
                    let _ = write!(out, "<a:ds d=\"{}\" sp=\"{}\"/>", pair[0], pair[1]);
                }
                out.push_str("</a:custDash>");
            }
        }
        (dash @ 1.., _) => _ = write!(out, "<a:prstDash val=\"{}\"/>", DASHES.get(dash as usize).unwrap_or(&"solid")),
        _ => {}
    }
    match props.get(prop::LINE_JOIN) {
        Some(0) => out.push_str("<a:bevel/>"),
        Some(1) => out.push_str("<a:miter lim=\"800000\"/>"),
        Some(2) => out.push_str("<a:round/>"),
        _ => {}
    }
    const HEADS: [&str; 6] = ["none", "triangle", "stealth", "diamond", "oval", "arrow"];
    const SIZES: [&str; 3] = ["sm", "med", "lg"];
    let ends = [
        ("headEnd", prop::LINE_START, prop::LINE_START_WIDTH, prop::LINE_START_LENGTH),
        ("tailEnd", prop::LINE_END, prop::LINE_END_WIDTH, prop::LINE_END_LENGTH),
    ];
    if tag == "ln" {
        for (end, head, width, length) in ends {
            if let Some(name) = HEADS.get(get(head) as usize).filter(|n| **n != "none") {
                let size = |id| SIZES.get(props.get(id).unwrap_or(1) as usize).unwrap_or(&"med");
                let _ = write!(out, "<a:{end} type=\"{name}\" w=\"{}\" len=\"{}\"/>", size(width), size(length));
            }
        }
    }
    let _ = write!(out, "</a:{tag}>");
}

pub fn write_shadow(out: &mut String, props: &Props, scheme: &Scheme) {
    if props.flag(prop::SHADOW_FLAGS, 0x2) != Some(true) || props.flag(prop::GEO_FLAGS, 0x20) == Some(false) {
        return;
    }
    let offset = |id| props.int(id).unwrap_or(25400).clamp(-10_000_000, 10_000_000) as f64;
    let (x, y) = (offset(prop::SHADOW_X), offset(prop::SHADOW_Y));
    let blur = props.int(prop::SHADOW_SOFTNESS).unwrap_or(0).clamp(0, 10_000_000);
    let _ = write!(
        out,
        "<a:effectLst><a:outerShdw blurRad=\"{blur}\" dist=\"{:.0}\" dir=\"{:.0}\" algn=\"ctr\" rotWithShape=\"0\">",
        x.hypot(y),
        angle(y.atan2(x).to_degrees())
    );
    color_of(props, scheme, prop::SHADOW_COLOR, 0x80_8080).write(out, props.get(prop::SHADOW_OPACITY));
    out.push_str("</a:outerShdw></a:effectLst>");
}

/// `a:bodyPr`'s attributes for a text box's margins, its text's place and direction, and whether it
/// wraps: what `props` says, or all of it where they aren't inherited.
pub fn body_attrs(out: &mut String, props: &Props, all: bool) {
    let margins = [
        ("lIns", prop::TEXT_LEFT, 91440),
        ("tIns", prop::TEXT_TOP, 45720),
        ("rIns", prop::TEXT_RIGHT, 91440),
        ("bIns", prop::TEXT_BOTTOM, 45720),
    ];
    // Text turned on its side: by how its lines run, or by how its letters stand.
    let flow = props.get(prop::TEXT_FLOW).unwrap_or(0);
    let vertical = match (flow, props.get(prop::TEXT_DIRECTION).unwrap_or(0)) {
        (1, 0) => "eaVert",
        (2, _) | (0 | 4, 3) => "vert270",
        (1 | 3 | 5, _) | (0 | 4, 1) => "vert",
        _ => "",
    };
    if props.get(prop::TEXT_DIRECTION) == Some(2) && matches!(flow, 0 | 4) {
        out.push_str(" rot=\"10800000\"");
    }
    if !vertical.is_empty() {
        let _ = write!(out, " vert=\"{vertical}\"");
    }
    match props.get(prop::WRAP) {
        Some(2) => out.push_str(" wrap=\"none\""),
        Some(_) => out.push_str(" wrap=\"square\""),
        None if all => out.push_str(" wrap=\"square\""),
        None => {}
    }
    for (name, id, default) in margins {
        if let Some(v) = props.int(id).filter(|&v| !all || v != default) {
            let _ = write!(out, " {name}=\"{v}\"");
        }
    }
    if let Some(n) = props.get(prop::COLUMNS).filter(|n| (2..=16).contains(n)) {
        let _ = write!(out, " numCol=\"{n}\" spcCol=\"{}\"", props.int(prop::COLUMN_GAP).unwrap_or(0).max(0));
    }
    if let Some(v) = props.get(prop::TEXT_ANCHOR).or(all.then_some(0)) {
        let (anchor, centered) = match v {
            1 => ("ctr", false),
            2 | 7 => ("b", false),
            3 | 8 => ("t", true),
            4 => ("ctr", true),
            5 | 9 => ("b", true),
            _ => ("t", false),
        };
        let _ = write!(out, " anchor=\"{anchor}\"");
        if centered || !all {
            let _ = write!(out, " anchorCtr=\"{}\"", centered as u8);
        }
    }
}

/// `a:xfrm` (as `tag`): a box on the slide, and how it's turned.
pub fn placed(tag: &str, r: Rect, turned: Option<(f64, (bool, bool))>) -> String {
    placed_in(tag, Units::Master, r, turned, None)
}

/// [`placed`], for boxes in other units, and for a group.
pub fn placed_in(tag: &str, units: Units, r: Rect, turned: Option<(f64, (bool, bool))>, children: Option<(Units, Rect)>) -> String {
    let mut out = format!("<{tag}");
    if let Some((degrees, (flip_h, flip_v))) = turned {
        let turn = angle(degrees);
        if turn >= 1.0 {
            let _ = write!(out, " rot=\"{turn:.0}\"");
        }
        if flip_h {
            out.push_str(" flipH=\"1\"");
        }
        if flip_v {
            out.push_str(" flipV=\"1\"");
        }
    }
    let place = |out: &mut String, (off, ext): (&str, &str), units: Units, r: Rect| {
        let [x, y, w, h] = [r.left, r.top, r.width(), r.height()].map(|v| units.emu(v));
        let _ = write!(out, "<a:{off} x=\"{x}\" y=\"{y}\"/><a:{ext} cx=\"{w}\" cy=\"{h}\"/>");
    };
    out.push('>');
    place(&mut out, ("off", "ext"), units, r);
    if let Some((units, r)) = children {
        place(&mut out, ("chOff", "chExt"), units, r);
    }
    let _ = write!(out, "</{tag}>");
    out
}
