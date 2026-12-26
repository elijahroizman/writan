//! What a shape looks like: one of DrawingML's presets with its adjustments, or its own path.
//!
//! The old shapes are drawn in a square 21,600 units a side that's stretched over the shape, and
//! their adjustments are places in it. DrawingML's are shares of the shape's shorter side, so most
//! need the shape's size to convert.

use std::fmt::Write;

use crate::records::{i32_at, u16_at};
use crate::shape::{array, prop, Props};

const SIDE: f64 = 21600.0;

/// DrawingML's name for an old shape type ([MS-ODRAW] 2.4.24).
fn preset(kind: u16) -> &'static str {
    match kind {
        2 => "roundRect",
        3 => "ellipse",
        4 => "diamond",
        5 => "triangle",
        6 => "rtTriangle",
        7 => "parallelogram",
        9 => "hexagon",
        10 => "octagon",
        11 => "plus",
        12 => "star5",
        13 | 14 => "rightArrow",
        15 => "homePlate",
        16 => "cube",
        17 => "wedgeRoundRectCallout",
        18 => "star16",
        20 => "line",
        21 => "plaque",
        22 => "can",
        23 => "donut",
        32 => "straightConnector1",
        33 => "bentConnector2",
        34 => "bentConnector3",
        35 => "bentConnector4",
        36 => "bentConnector5",
        37 => "curvedConnector2",
        38 => "curvedConnector3",
        39 => "curvedConnector4",
        40 => "curvedConnector5",
        41 | 178 => "callout1",
        42 => "callout2",
        43 => "callout3",
        44 | 179 => "accentCallout1",
        45 => "accentCallout2",
        46 => "accentCallout3",
        47 | 180 => "borderCallout1",
        48 => "borderCallout2",
        49 => "borderCallout3",
        50 | 181 => "accentBorderCallout1",
        51 => "accentBorderCallout2",
        52 => "accentBorderCallout3",
        53 => "ribbon",
        54 => "ribbon2",
        55 => "chevron",
        56 => "pentagon",
        57 => "noSmoking",
        58 => "star8",
        59 => "star16",
        60 => "star32",
        61 => "wedgeRectCallout",
        62 => "wedgeRoundRectCallout",
        63 => "wedgeEllipseCallout",
        64 => "wave",
        65 => "foldedCorner",
        66 => "leftArrow",
        67 => "downArrow",
        68 => "upArrow",
        69 => "leftRightArrow",
        70 => "upDownArrow",
        71 => "irregularSeal1",
        72 => "irregularSeal2",
        73 => "lightningBolt",
        74 => "heart",
        76 => "quadArrow",
        77 => "leftArrowCallout",
        78 => "rightArrowCallout",
        79 => "upArrowCallout",
        80 => "downArrowCallout",
        81 => "leftRightArrowCallout",
        82 => "upDownArrowCallout",
        83 => "quadArrowCallout",
        84 => "bevel",
        85 => "leftBracket",
        86 => "rightBracket",
        87 => "leftBrace",
        88 => "rightBrace",
        89 => "leftUpArrow",
        90 => "bentUpArrow",
        91 => "bentArrow",
        92 => "star24",
        93 => "stripedRightArrow",
        94 => "notchedRightArrow",
        95 => "blockArc",
        96 => "smileyFace",
        97 => "verticalScroll",
        98 => "horizontalScroll",
        99 | 100 => "circularArrow",
        101 => "uturnArrow",
        102 => "curvedRightArrow",
        103 => "curvedLeftArrow",
        104 => "curvedUpArrow",
        105 => "curvedDownArrow",
        106 => "cloudCallout",
        107 => "ellipseRibbon",
        108 => "ellipseRibbon2",
        109 => "flowChartProcess",
        110 => "flowChartDecision",
        111 => "flowChartInputOutput",
        112 => "flowChartPredefinedProcess",
        113 => "flowChartInternalStorage",
        114 => "flowChartDocument",
        115 => "flowChartMultidocument",
        116 => "flowChartTerminator",
        117 => "flowChartPreparation",
        118 => "flowChartManualInput",
        119 => "flowChartManualOperation",
        120 => "flowChartConnector",
        121 => "flowChartPunchedCard",
        122 => "flowChartPunchedTape",
        123 => "flowChartSummingJunction",
        124 => "flowChartOr",
        125 => "flowChartCollate",
        126 => "flowChartSort",
        127 => "flowChartExtract",
        128 => "flowChartMerge",
        129 => "flowChartOfflineStorage",
        130 => "flowChartOnlineStorage",
        131 => "flowChartMagneticTape",
        132 => "flowChartMagneticDisk",
        133 => "flowChartMagneticDrum",
        134 => "flowChartDisplay",
        135 => "flowChartDelay",
        176 => "flowChartAlternateProcess",
        177 => "flowChartOffpageConnector",
        182 => "leftRightUpArrow",
        183 => "sun",
        184 => "moon",
        185 => "bracketPair",
        186 => "bracePair",
        187 => "star4",
        188 => "doubleWave",
        189 => "actionButtonBlank",
        190 => "actionButtonHome",
        191 => "actionButtonHelp",
        192 => "actionButtonInformation",
        193 => "actionButtonForwardNext",
        194 => "actionButtonBackPrevious",
        195 => "actionButtonEnd",
        196 => "actionButtonBeginning",
        197 => "actionButtonReturn",
        198 => "actionButtonDocument",
        199 => "actionButtonSound",
        200 => "actionButtonMovie",
        _ => "rect",
    }
}

/// A preset's adjustments, for a shape `w` by `h`. Empty for those that have none, or whose old
/// adjustments have no match: they get the preset's own.
fn adjustments(kind: u16, props: &Props, w: f64, h: f64) -> Vec<f64> {
    let short = w.min(h).max(1.0);
    // The adjustment at `i` as a share of the square, or `default`, the old shape's own.
    let a = |i: u16, default: f64| props.int(prop::ADJUST + i).map_or(default, |v| v as f64) / SIDE;
    let (sw, sh) = (w / short, h / short);
    let shares: Vec<f64> = match kind {
        2 => vec![a(0, 3600.0)],
        5 => vec![a(0, 10800.0)],
        7 | 9 => vec![a(0, 5400.0) * sw],
        10 => vec![a(0, 6326.0)],
        11 | 16 | 23 | 183 => vec![a(0, 5400.0)],
        13 | 14 | 93 | 94 => vec![1.0 - 2.0 * a(1, 5400.0), (1.0 - a(0, 16200.0)) * sw],
        15 | 55 => vec![(1.0 - a(0, 16200.0)) * sw],
        17 | 61..=63 | 106 => {
            let mut tip = vec![a(0, 1350.0) - 0.5, a(1, 25920.0) - 0.5];
            if matches!(kind, 17 | 62) {
                tip.push(0.16667);
            }
            tip
        }
        21 | 185 => vec![a(0, 3600.0)],
        22 => vec![a(0, 5400.0) * sh],
        34..=36 | 38..=40 => (0..(kind - 1) % 4).map(|i| a(i, 10800.0)).collect(),
        // Lines from a box list their points from the far end, and DrawingML from the box.
        41..=52 | 178..=181 => {
            let points: &[f64] = match if kind >= 178 { 0 } else { (kind - 41) % 3 } {
                0 => &[-8280.0, 24300.0, -1800.0, 4050.0],
                1 => &[-10080.0, 24300.0, -3600.0, 4050.0, -1800.0, 4050.0],
                _ => &[23400.0, 24400.0, 25200.0, 21600.0, 25200.0, 4050.0, 23400.0, 4050.0],
            };
            points.iter().enumerate().rev().map(|(i, &p)| a(i as u16, p)).collect()
        }
        53 => vec![1.0 - a(1, 18900.0), 1.0 - 2.0 * a(0, 5400.0)],
        54 => vec![a(1, 2700.0), 1.0 - 2.0 * a(0, 5400.0)],
        57 | 84 | 97 | 98 => vec![a(0, 2700.0)],
        58 => vec![0.5 - a(0, 2538.0)],
        59 | 60 | 92 => vec![0.5 - a(0, 2700.0)],
        187 => vec![0.5 - a(0, 8100.0)],
        64 => vec![a(0, 2809.0), a(1, 10800.0) - 0.5],
        188 => vec![a(0, 1404.0), a(1, 10800.0) - 0.5],
        65 => vec![1.0 - a(0, 18900.0)],
        66 | 69 => vec![1.0 - 2.0 * a(1, 5400.0), a(0, if kind == 66 { 5400.0 } else { 4320.0 }) * sw],
        67 => vec![1.0 - 2.0 * a(1, 5400.0), (1.0 - a(0, 16200.0)) * sh],
        68 => vec![1.0 - 2.0 * a(1, 5400.0), a(0, 5400.0) * sh],
        70 => vec![1.0 - 2.0 * a(0, 5400.0), a(1, 4320.0) * sh],
        76 => vec![1.0 - 2.0 * a(1, 8640.0), 0.5 - a(0, 6480.0), a(2, 4320.0)],
        77 => vec![(1.0 - 2.0 * a(3, 8100.0)) * sh, (0.5 - a(1, 5400.0)) * sh, a(2, 3600.0) * sw, 1.0 - a(0, 7200.0)],
        78 => vec![(1.0 - 2.0 * a(3, 8100.0)) * sh, (0.5 - a(1, 5400.0)) * sh, (1.0 - a(2, 18000.0)) * sw, a(0, 14400.0)],
        79 => vec![(1.0 - 2.0 * a(3, 8100.0)) * sw, (0.5 - a(1, 5400.0)) * sw, a(2, 3600.0) * sh, 1.0 - a(0, 7200.0)],
        80 => vec![(1.0 - 2.0 * a(3, 8100.0)) * sw, (0.5 - a(1, 5400.0)) * sw, (1.0 - a(2, 18000.0)) * sh, a(0, 14400.0)],
        81 => vec![(1.0 - 2.0 * a(3, 8100.0)) * sh, (0.5 - a(1, 5400.0)) * sh, a(2, 2700.0) * sw, 1.0 - 2.0 * a(0, 5400.0)],
        82 => vec![(1.0 - 2.0 * a(3, 8100.0)) * sw, (0.5 - a(1, 5400.0)) * sw, a(2, 2700.0) * sh, 1.0 - 2.0 * a(0, 5400.0)],
        85 | 86 => vec![a(0, 1800.0) * sh],
        87 | 88 => vec![a(0, 1800.0) * sh, a(1, 10800.0)],
        89 | 90 => {
            let (head, shaft) = (a(0, 9257.0), a(1, 18514.0));
            let half = (1.0 - head) / 2.0;
            vec![2.0 * (shaft - (1.0 - half)) * sw, half * sw, a(2, if kind == 89 { 6171.0 } else { 7200.0 }) * sh]
        }
        91 => {
            let middle = 6079.0 / SIDE;
            vec![2.0 * (middle - a(1, 2912.0)) * sh, middle * sh, (1.0 - a(0, 15126.0)) * sw, 0.4375]
        }
        96 => vec![a(0, 17520.0) - 16515.0 / SIDE],
        184 => vec![a(0, 10800.0)],
        186 => vec![a(0, 1800.0)],
        95 => {
            let start = props.fixed(prop::ADJUST).unwrap_or(180.0);
            return vec![angle(start), angle(180.0 - start), (0.5 - a(1, 5400.0)) * 100_000.0];
        }
        _ => Vec::new(),
    };
    shares.into_iter().map(|v| v * 100_000.0).collect()
}

/// Degrees as DrawingML's angles: 60,000 to a degree, from 0 up to a full turn.
pub fn angle(degrees: f64) -> f64 {
    let turn = degrees.rem_euclid(360.0) * 60_000.0;
    if turn >= 21_600_000.0 {
        0.0
    } else {
        turn
    }
}

/// `a:prstGeom` or `a:custGeom` for a shape `w` by `h`.
pub fn geometry(kind: u16, props: &Props, w: f64, h: f64) -> String {
    // One of the presets can have points as well, joined the way its own are. Without saying how, they
    // add nothing to it.
    if kind == 0 || props.data(prop::SEGMENTS).is_some() {
        if let Some(path) = own_path(props) {
            return path;
        }
    }
    if kind == 19 {
        return arc(props);
    }
    if kind == 8 {
        // The old trapezoid stands on its short side.
        let inset = props.int(prop::ADJUST).unwrap_or(5400).clamp(0, 10800);
        let points = [(0, 0), (21600, 0), (21600 - inset, 21600), (inset, 21600)];
        let mut path = String::new();
        for (i, (x, y)) in points.into_iter().enumerate() {
            let tag = if i == 0 { "moveTo" } else { "lnTo" };
            let _ = write!(path, "<a:{tag}><a:pt x=\"{x}\" y=\"{y}\"/></a:{tag}>");
        }
        return custom(&format!("<a:path w=\"21600\" h=\"21600\">{path}<a:close/></a:path>"), None);
    }
    let name = preset(kind);
    let mut out = format!("<a:prstGeom prst=\"{name}\"><a:avLst>");
    let values = adjustments(kind, props, w, h);
    for (i, v) in values.iter().enumerate() {
        let n = if values.len() == 1 && !name.contains("Connector") { String::new() } else { (i + 1).to_string() };
        let _ = write!(out, "<a:gd name=\"adj{n}\" fmla=\"val {}\"/>", v.round().clamp(-1e9, 1e9) as i64);
    }
    // A hexagon is as tall as its shape only with this as well.
    if kind == 9 {
        out.push_str("<a:gd name=\"vf\" fmla=\"val 115470\"/>");
    }
    out.push_str("</a:avLst></a:prstGeom>");
    out
}

/// DrawingML's name for how a WordArt shape bends its text.
pub fn warp(kind: u16) -> &'static str {
    const NAMES: [&str; 40] = [
        "textPlain",
        "textStop",
        "textTriangle",
        "textTriangleInverted",
        "textChevron",
        "textChevronInverted",
        "textRingInside",
        "textRingOutside",
        "textArchUp",
        "textArchDown",
        "textCircle",
        "textButton",
        "textArchUpPour",
        "textArchDownPour",
        "textCirclePour",
        "textButtonPour",
        "textCurveUp",
        "textCurveDown",
        "textCascadeUp",
        "textCascadeDown",
        "textWave1",
        "textWave2",
        "textDoubleWave1",
        "textWave4",
        "textInflate",
        "textDeflate",
        "textInflateBottom",
        "textDeflateBottom",
        "textInflateTop",
        "textDeflateTop",
        "textDeflateInflate",
        "textDeflateInflateDeflate",
        "textFadeRight",
        "textFadeLeft",
        "textFadeUp",
        "textFadeDown",
        "textSlantUp",
        "textSlantDown",
        "textCanUp",
        "textCanDown",
    ];
    NAMES.get((kind as usize).wrapping_sub(136)).unwrap_or(&"textPlain")
}

/// Whether a shape type is a line, which has no inside.
pub fn is_line(kind: u16) -> bool {
    matches!(kind, 20 | 32..=40)
}

/// `a:custGeom`. `text` is where text goes, as shares of the shape: left, top, right, bottom.
pub fn custom(paths: &str, text: Option<[f64; 4]>) -> String {
    let rect = match text {
        Some([l, t, r, b]) => {
            let names = [("l", l, "w"), ("t", t, "h"), ("r", r, "w"), ("b", b, "h")];
            let guides: String = names
                .iter()
                .map(|(n, share, side)| {
                    format!("<a:gd name=\"t{n}\" fmla=\"*/ {side} {} 100000\"/>", (share.clamp(0.0, 1.0) * 100_000.0).round() as i64)
                })
                .collect();
            return format!(
                "<a:custGeom><a:avLst/><a:gdLst>{guides}</a:gdLst><a:ahLst/><a:cxnLst/><a:rect l=\"tl\" t=\"tt\" r=\"tr\" b=\"tb\"/><a:pathLst>{paths}</a:pathLst></a:custGeom>"
            );
        }
        None => "<a:rect l=\"0\" t=\"0\" r=\"r\" b=\"b\"/>",
    };
    format!("<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/>{rect}<a:pathLst>{paths}</a:pathLst></a:custGeom>")
}

/// The box a shape's own coordinates are in.
fn space(props: &Props) -> (f64, f64, f64, f64) {
    let side = |id, default| props.int(id).unwrap_or(default) as f64;
    let (l, t) = (side(prop::GEO_LEFT, 0), side(prop::GEO_TOP, 0));
    let (r, b) = (side(prop::GEO_RIGHT, 21600), side(prop::GEO_BOTTOM, 21600));
    (l, t, (r - l).max(1.0), (b - t).max(1.0))
}

/// An arc of an ellipse that's larger than its shape: the shape holds just the part that shows.
fn arc(props: &Props) -> String {
    let (left, top, w, h) = space(props);
    let guides = Guides::read(props);
    let points: Vec<(f64, f64)> = props
        .data(prop::VERTICES)
        .and_then(array)
        .filter(|a| a.0 >= 4)
        .into_iter()
        .flat_map(|(_, v)| v)
        .take(4)
        .map(|v| guides.pair(v))
        .collect();
    let (center, radius, start, end) = match points[..] {
        // The box around the ellipse, then a point toward each end.
        [a, b, from, to] => {
            let center = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let radius = (((b.0 - a.0) / 2.0).abs().max(1.0), ((b.1 - a.1) / 2.0).abs().max(1.0));
            let at = |p: (f64, f64)| (p.1 - center.1).atan2(p.0 - center.0).to_degrees();
            (center, radius, at(from), at(to))
        }
        // A quarter of a circle about the lower left corner, unless its adjustments say.
        _ => ((0.0, SIDE), (SIDE, SIDE), props.fixed(prop::ADJUST).unwrap_or(-90.0), props.fixed(prop::ADJUST + 1).unwrap_or(0.0)),
    };
    let sweep = angle(end - start);
    let (x, y) = on_ellipse(radius, start);
    let turn = format!(
        "<a:moveTo><a:pt x=\"{:.0}\" y=\"{:.0}\"/></a:moveTo><a:arcTo wR=\"{:.0}\" hR=\"{:.0}\" stAng=\"{:.0}\" swAng=\"{sweep:.0}\"/>",
        center.0 + x - left,
        center.1 + y - top,
        radius.0,
        radius.1,
        angle(start)
    );
    // The fill is a slice to the middle, and the line only the curve.
    custom(
        &format!(
            "<a:path w=\"{w:.0}\" h=\"{h:.0}\" stroke=\"0\">{turn}<a:lnTo><a:pt x=\"{:.0}\" y=\"{:.0}\"/></a:lnTo><a:close/></a:path>\
             <a:path w=\"{w:.0}\" h=\"{h:.0}\" fill=\"none\">{turn}</a:path>",
            center.0 - left,
            center.1 - top
        ),
        None,
    )
}

/// Where a line from an ellipse's middle at this angle meets it, from the middle.
fn on_ellipse(radius: (f64, f64), degrees: f64) -> (f64, f64) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let scale = 1.0 / ((cos / radius.0).powi(2) + (sin / radius.1).powi(2)).sqrt();
    (cos * scale, sin * scale)
}

/// The values a shape's points can name instead of being plain numbers (`pGuides`).
struct Guides {
    values: Vec<f64>,
    /// Whether the shape's space goes past what a signed 16-bit number holds, so that a point kept in
    /// two of those has no sign.
    wide: bool,
}

impl Guides {
    fn read(props: &Props) -> Guides {
        let (left, top, w, h) = space(props);
        let mut out = Guides { values: Vec::new(), wide: (left + w).max(top + h) > 32767.0 };
        let entries = props.data(prop::GUIDES).and_then(array).filter(|(size, _)| *size >= 8);
        for entry in entries.into_iter().flat_map(|(_, e)| e).take(128) {
            let head = u16_at(entry, 0).unwrap_or(0);
            let value = |i: usize| {
                let v = u16_at(entry, 2 + i * 2).unwrap_or(0);
                if head & 0x2000 << i == 0 {
                    return v as i16 as f64;
                }
                match v {
                    0x140 => left + w / 2.0,
                    0x141 => top + h / 2.0,
                    0x142 => w,
                    0x143 => h,
                    0x147..=0x14E => props.int(v).unwrap_or(0) as f64,
                    0x153 | 0x154 => props.int(v).unwrap_or(0) as f64,
                    0x400..=0x47F => out.values.get(v as usize - 0x400).copied().unwrap_or(0.0),
                    _ => 0.0,
                }
            };
            let (a, b, c) = (value(0), value(1), value(2));
            // Angles are 16.16 fixed-point degrees.
            let radians = |v: f64| (v / 65536.0).to_radians();
            let result = match head & 0x1FFF {
                0 => a + b - c,
                1 => a * b / if c == 0.0 { 1.0 } else { c },
                2 => (a + b) / 2.0,
                3 => a.abs(),
                4 => a.min(b),
                5 => a.max(b),
                6 => {
                    if a > 0.0 {
                        b
                    } else {
                        c
                    }
                }
                7 => (a * a + b * b + c * c).sqrt(),
                8 => b.atan2(a).to_degrees() * 65536.0,
                9 => a * radians(b).sin(),
                10 => a * radians(b).cos(),
                11 => a * c.atan2(b).cos(),
                12 => a * c.atan2(b).sin(),
                13 => a.max(0.0).sqrt(),
                14 => a + (b + c) * 65536.0,
                15 => c * (1.0 - (a / if b == 0.0 { 1.0 } else { b }).powi(2)).max(0.0).sqrt(),
                16 => a * radians(b).tan(),
                _ => 0.0,
            };
            out.values.push(if result.is_finite() { result } else { 0.0 });
        }
        out
    }

    /// A coordinate: a number, or a guide's.
    fn at(&self, v: i32) -> f64 {
        match v as u32 {
            n @ 0x8000_0000..=0x8000_007F => self.values.get(n as usize & 0x7F).copied().unwrap_or(0.0),
            _ => v as f64,
        }
    }

    /// A pair of coordinates, of two or four bytes each.
    fn pair(&self, data: &[u8]) -> (f64, f64) {
        if data.len() >= 8 {
            (self.at(i32_at(data, 0).unwrap_or(0)), self.at(i32_at(data, 4).unwrap_or(0)))
        } else {
            let half = |at| u16_at(data, at).map_or(0.0, |v| if self.wide { v as f64 } else { v as i16 as f64 });
            (half(0), half(2))
        }
    }
}

/// Writes a path in DrawingML's terms.
pub struct Path {
    pub out: String,
    /// Moves the shape's space so its corner is at zero.
    shift: (f64, f64),
    size: String,
    /// Whether the path being written has a start, and what's in it.
    open: bool,
    body: String,
    pub last: (f64, f64),
    pub unfilled: bool,
    pub unlined: bool,
}

impl Path {
    /// In a space `w` by `h`, whose corner is at `shift`.
    pub fn new(w: f64, h: f64, shift: (f64, f64)) -> Path {
        Path {
            out: String::new(),
            shift,
            size: format!("w=\"{w:.0}\" h=\"{h:.0}\""),
            open: false,
            body: String::new(),
            last: shift,
            unfilled: false,
            unlined: false,
        }
    }

    fn point(&mut self, (x, y): (f64, f64)) {
        let _ = write!(self.body, "<a:pt x=\"{:.0}\" y=\"{:.0}\"/>", x - self.shift.0, y - self.shift.1);
    }

    pub fn step(&mut self, tag: &str, points: &[(f64, f64)]) {
        // Some files leave out the move to the first point.
        if !self.open && tag != "moveTo" {
            self.step("moveTo", &[self.last]);
        }
        let _ = write!(self.body, "<a:{tag}>");
        for p in points {
            self.point(*p);
        }
        let _ = write!(self.body, "</a:{tag}>");
        self.open = true;
        self.last = points.last().copied().unwrap_or(self.last);
    }

    /// An arc about `center` from an angle, `sweep` degrees on, as if its ellipse was a circle.
    pub fn arc(&mut self, center: (f64, f64), radius: (f64, f64), start: f64, sweep: f64, join: bool) {
        let (rx, ry) = (radius.0.abs(), radius.1.abs());
        let on = |a: f64| (center.0 + rx * a.to_radians().cos(), center.1 + ry * a.to_radians().sin());
        self.step(if join && self.open { "lnTo" } else { "moveTo" }, &[on(start)]);
        // DrawingML's angles are the ones seen on the ellipse itself. They agree at each quarter.
        let seen = |a: f64| {
            let r = a.to_radians();
            a + ((ry * r.sin()).atan2(rx * r.cos()) - r.sin().atan2(r.cos())).to_degrees()
        };
        let sweep = sweep.clamp(-360.0, 360.0);
        let turn = seen(start + sweep) - seen(start);
        let _ = write!(
            self.body,
            "<a:arcTo wR=\"{rx:.0}\" hR=\"{ry:.0}\" stAng=\"{:.0}\" swAng=\"{:.0}\"/>",
            angle(seen(start)),
            turn * 60_000.0
        );
        self.last = on(start + sweep);
    }

    /// An arc of the ellipse in the box from `a` to `b`, from the angle of one point to another's.
    pub fn arc_in(&mut self, [a, b, from, to]: [(f64, f64); 4], right: bool, join: bool) {
        let center = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let radius = (((b.0 - a.0) / 2.0).abs().max(1.0), ((b.1 - a.1) / 2.0).abs().max(1.0));
        let at = |p: (f64, f64)| ((p.1 - center.1) / radius.1).atan2((p.0 - center.0) / radius.0).to_degrees();
        let (start, end) = (at(from), at(to));
        let sweep = if right { (end - start).rem_euclid(360.0) } else { -(start - end).rem_euclid(360.0) };
        self.arc(center, radius, start, sweep, join);
    }

    /// A quarter of an ellipse to `p`, which starts out sideways, or up or down.
    pub fn quarter(&mut self, p: (f64, f64), sideways: bool) {
        let from = self.last;
        // How far a curve's handles go to look like a quarter circle.
        let k = 0.552_285;
        let (dx, dy) = ((p.0 - from.0) * k, (p.1 - from.1) * k);
        let (a, b) = if sideways { ((from.0 + dx, from.1), (p.0, p.1 - dy)) } else { ((from.0, from.1 + dy), (p.0 - dx, p.1)) };
        self.step("cubicBezTo", &[a, b, p]);
    }

    pub fn close(&mut self) {
        if self.open {
            self.body.push_str("<a:close/>");
        }
    }

    pub fn end(&mut self) {
        if self.open {
            let _ = write!(self.out, "<a:path {}", self.size);
            if self.unfilled {
                self.out.push_str(" fill=\"none\"");
            }
            if self.unlined {
                self.out.push_str(" stroke=\"0\"");
            }
            let _ = write!(self.out, ">{}</a:path>", self.body);
        }
        self.body.clear();
        (self.open, self.unfilled, self.unlined) = (false, false, false);
    }
}

/// The path a freeform holds: its points, and how they're joined.
fn own_path(props: &Props) -> Option<String> {
    let guides = Guides::read(props);
    let (left, top, w, h) = space(props);
    let (size, vertices) = array(props.data(prop::VERTICES)?)?;
    if size < 4 {
        return None;
    }
    let mut points = vertices.map(|v| guides.pair(v)).peekable();
    let first = *points.peek()?;
    let mut path = Path::new(w, h, (left, top));
    path.last = first;

    let segments = props.data(prop::SEGMENTS).and_then(array).filter(|(size, _)| *size == 2);
    match segments {
        Some((_, segments)) => {
            for segment in segments.filter_map(|s| u16_at(s, 0)) {
                draw(&mut path, segment, &mut points);
            }
        }
        None => {
            // Lines or curves through all the points: 0 and 2 are open, 1 and 3 closed.
            let how = props.get(prop::SHAPE_PATH).unwrap_or(1);
            path.step("moveTo", &[points.next()?]);
            if how & 2 == 0 {
                points.for_each(|p| path.step("lnTo", &[p]));
            } else {
                while let (Some(a), Some(b), Some(c)) = (points.next(), points.next(), points.next()) {
                    path.step("cubicBezTo", &[a, b, c]);
                }
            }
            if how & 1 == 1 {
                path.close();
            }
        }
    }
    path.end();
    if path.out.is_empty() {
        return None;
    }

    // Where its text goes, when that isn't all of it.
    let text = props.data(prop::TEXT_RECTS).and_then(array).filter(|(size, _)| *size >= 8).and_then(|(size, mut rects)| {
        let r = rects.next()?;
        let (l, t) = guides.pair(&r[..size / 2]);
        let (r, b) = guides.pair(&r[size / 2..]);
        let share = [(l - left) / w, (t - top) / h, (r - left) / w, (b - top) / h];
        (share[2] > share[0] && share[3] > share[1]).then_some(share)
    });
    Some(custom(&path.out, text))
}

/// Draws one segment (`MSOPATHINFO`), taking the points it uses.
fn draw(path: &mut Path, segment: u16, points: &mut dyn Iterator<Item = (f64, f64)>) {
    let count = segment & 0x1FFF;
    match segment >> 13 {
        0 => {
            for p in points.take(count.max(1) as usize) {
                path.step("lnTo", &[p]);
            }
        }
        1 => {
            for _ in 0..count.max(1) {
                let (Some(a), Some(b), Some(c)) = (points.next(), points.next(), points.next()) else { return };
                path.step("cubicBezTo", &[a, b, c]);
            }
        }
        2 => {
            if let Some(p) = points.next() {
                path.step("moveTo", &[p]);
            }
        }
        3 => path.close(),
        4 => path.end(),
        5 => {
            // An escape: what to do in five bits, then how many points it takes.
            let (what, count) = (segment >> 8 & 0x1F, segment as usize & 0xFF);
            let mut quad = || Some([points.next()?, points.next()?, points.next()?, points.next()?]);
            match what {
                // Ellipses by middle, radius and angles: the second angle is how far to go.
                1 | 2 => {
                    for _ in 0..count / 3 {
                        let (Some(center), Some(radius), Some((start, sweep))) = (points.next(), points.next(), points.next()) else {
                            return;
                        };
                        path.arc(center, radius, start / 65536.0, sweep / 65536.0, what == 1);
                    }
                }
                // Ellipses by the box around them, from the angle of one point to another's.
                3..=6 => {
                    for _ in 0..count / 4 {
                        let Some(points) = quad() else { return };
                        // 3 and 4 turn left, 5 and 6 right.
                        path.arc_in(points, what > 4, what % 2 == 1);
                    }
                }
                // Quarters of an ellipse, turning by turns: 7 starts sideways, 8 up or down.
                7 | 8 => {
                    let mut sideways = what == 7;
                    for p in points.take(count) {
                        path.quarter(p, sideways);
                        sideways = !sideways;
                    }
                }
                9 => {
                    for _ in 0..count / 2 {
                        let (Some(a), Some(b)) = (points.next(), points.next()) else { return };
                        path.step("quadBezTo", &[a, b]);
                    }
                }
                10 => path.unfilled = true,
                11 => path.unlined = true,
                // The rest say how to edit the path. Colors take a point that isn't one.
                0x15 | 0x16 => _ = points.next(),
                _ => {}
            }
        }
        _ => {}
    }
}
