//! What a shape's outline is, as DrawingML: one of Office's presets, or a path. OpenDocument has paths
//! as SVG has them, and "enhanced" ones whose points can be worked out from the shape's adjustments.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use office_legacy::geometry::{custom, geometry, Path};
use office_legacy::shape::{prop, Props};

use super::Element;

type Point = (f64, f64);

/// The most points one path may have.
const MOST: usize = 200_000;

pub fn preset(name: &str) -> String {
    format!("<a:prstGeom prst=\"{name}\"><a:avLst/></a:prstGeom>")
}

/// A rectangle, with corners this round.
pub fn rectangle(radius: f64, w: f64, h: f64) -> String {
    if radius <= 0.0 {
        return preset("rect");
    }
    let share = (radius / w.min(h).max(1.0)).min(0.5) * 100_000.0;
    format!("<a:prstGeom prst=\"roundRect\"><a:avLst><a:gd name=\"adj\" fmla=\"val {share:.0}\"/></a:avLst></a:prstGeom>")
}

/// Part of an ellipse: `kind` is `section`, `cut` or `arc`, from one angle to the other, turning left.
pub fn slice(kind: &str, start: f64, end: f64) -> String {
    let name = match kind {
        "section" => "pie",
        "cut" => "chord",
        "arc" => "arc",
        _ => return preset("ellipse"),
    };
    let turn = |a: f64| office_legacy::geometry::angle(-a);
    format!(
        "<a:prstGeom prst=\"{name}\"><a:avLst><a:gd name=\"adj1\" fmla=\"val {:.0}\"/><a:gd name=\"adj2\" fmla=\"val {:.0}\"/></a:avLst></a:prstGeom>",
        turn(end),
        turn(start)
    )
}

// ---- custom shapes ----

/// OpenDocument's names for the old Office shapes, by Office's number. LibreOffice has the same
/// adjustments for them as Office had.
fn old_number(name: &str) -> Option<u16> {
    if let Some(n) = name.strip_prefix("mso-spt") {
        return n.parse().ok().filter(|n| matches!(n, 21 | 32..=40 | 53 | 54 | 59 | 60 | 64 | 71 | 102..=105 | 182 | 188..=200));
    }
    Some(match name {
        "rectangle" => 1,
        "round-rectangle" => 2,
        "ellipse" => 3,
        "diamond" => 4,
        "isosceles-triangle" => 5,
        "right-triangle" => 6,
        "parallelogram" => 7,
        "trapezoid" => 8,
        "hexagon" => 9,
        "octagon" => 10,
        "cross" => 11,
        "right-arrow" => 13,
        "pentagon-right" => 15,
        "cube" => 16,
        "can" => 22,
        "ring" => 23,
        "chevron" => 55,
        "pentagon" => 56,
        "forbidden" => 57,
        "star5" => 12,
        "star4" => 187,
        "star8" => 58,
        "star24" => 92,
        "rectangular-callout" => 61,
        "round-rectangular-callout" => 62,
        "round-callout" => 63,
        "cloud-callout" => 106,
        "paper" => 65,
        "left-arrow" => 66,
        "down-arrow" => 67,
        "up-arrow" => 68,
        "left-right-arrow" => 69,
        "up-down-arrow" => 70,
        "bang" => 72,
        "lightning" => 73,
        "heart" => 74,
        "quad-arrow" => 76,
        "left-arrow-callout" => 77,
        "right-arrow-callout" => 78,
        "up-arrow-callout" => 79,
        "down-arrow-callout" => 80,
        "left-right-arrow-callout" => 81,
        "up-down-arrow-callout" => 82,
        "quad-bevel" => 84,
        "left-bracket" => 85,
        "right-bracket" => 86,
        "left-brace" => 87,
        "right-brace" => 88,
        "striped-right-arrow" => 93,
        "notched-right-arrow" => 94,
        "block-arc" => 95,
        "smiley" => 96,
        "vertical-scroll" => 97,
        "horizontal-scroll" => 98,
        "flowchart-process" => 109,
        "flowchart-decision" => 110,
        "flowchart-data" => 111,
        "flowchart-predefined-process" => 112,
        "flowchart-internal-storage" => 113,
        "flowchart-document" => 114,
        "flowchart-multidocument" => 115,
        "flowchart-terminator" => 116,
        "flowchart-preparation" => 117,
        "flowchart-manual-input" => 118,
        "flowchart-manual-operation" => 119,
        "flowchart-connector" => 120,
        "flowchart-card" => 121,
        "flowchart-punched-tape" => 122,
        "flowchart-summing-junction" => 123,
        "flowchart-or" => 124,
        "flowchart-collate" => 125,
        "flowchart-sort" => 126,
        "flowchart-extract" => 127,
        "flowchart-merge" => 128,
        "flowchart-stored-data" => 130,
        "flowchart-sequential-access" => 131,
        "flowchart-magnetic-disk" => 132,
        "flowchart-direct-access-storage" => 133,
        "flowchart-display" => 134,
        "flowchart-delay" => 135,
        "flowchart-alternate-process" => 176,
        "flowchart-off-page-connector" => 177,
        "sun" => 183,
        "moon" => 184,
        "bracket-pair" => 185,
        "brace-pair" => 186,
        _ => return None,
    })
}

/// DrawingML's presets, which LibreOffice names `ooxml-…`.
const PRESETS: &str =
    " line lineInv triangle rtTriangle rect diamond parallelogram trapezoid nonIsoscelesTrapezoid pentagon hexagon heptagon \
    octagon decagon dodecagon star4 star5 star6 star7 star8 star10 star12 star16 star24 star32 roundRect round1Rect round2SameRect \
    round2DiagRect snipRoundRect snip1Rect snip2SameRect snip2DiagRect plaque ellipse teardrop homePlate chevron pieWedge pie blockArc \
    donut noSmoking rightArrow leftArrow upArrow downArrow stripedRightArrow notchedRightArrow bentUpArrow leftRightArrow upDownArrow \
    leftUpArrow leftRightUpArrow quadArrow leftArrowCallout rightArrowCallout upArrowCallout downArrowCallout leftRightArrowCallout \
    upDownArrowCallout quadArrowCallout bentArrow uturnArrow circularArrow leftCircularArrow leftRightCircularArrow curvedRightArrow \
    curvedLeftArrow curvedUpArrow curvedDownArrow swooshArrow cube can lightningBolt heart sun moon smileyFace irregularSeal1 \
    irregularSeal2 foldedCorner bevel frame halfFrame corner diagStripe chord arc leftBracket rightBracket leftBrace rightBrace \
    bracketPair bracePair straightConnector1 bentConnector2 bentConnector3 bentConnector4 bentConnector5 curvedConnector2 \
    curvedConnector3 curvedConnector4 curvedConnector5 callout1 callout2 callout3 accentCallout1 accentCallout2 accentCallout3 \
    borderCallout1 borderCallout2 borderCallout3 accentBorderCallout1 accentBorderCallout2 accentBorderCallout3 wedgeRectCallout \
    wedgeRoundRectCallout wedgeEllipseCallout cloudCallout cloud ribbon ribbon2 ellipseRibbon ellipseRibbon2 leftRightRibbon \
    verticalScroll horizontalScroll wave doubleWave plus flowChartProcess flowChartDecision flowChartInputOutput \
    flowChartPredefinedProcess flowChartInternalStorage flowChartDocument flowChartMultidocument flowChartTerminator \
    flowChartPreparation flowChartManualInput flowChartManualOperation flowChartConnector flowChartPunchedCard flowChartPunchedTape \
    flowChartSummingJunction flowChartOr flowChartCollate flowChartSort flowChartExtract flowChartMerge flowChartOfflineStorage \
    flowChartOnlineStorage flowChartMagneticTape flowChartMagneticDisk flowChartMagneticDrum flowChartDisplay flowChartDelay \
    flowChartAlternateProcess flowChartOffpageConnector actionButtonBlank actionButtonHome actionButtonHelp actionButtonInformation \
    actionButtonForwardNext actionButtonBackPrevious actionButtonEnd actionButtonBeginning actionButtonReturn actionButtonDocument \
    actionButtonSound actionButtonMovie gear6 gear9 funnel mathPlus mathMinus mathMultiply mathDivide mathEqual mathNotEqual \
    cornerTabs squareTabs plaqueTabs chartX chartStar chartPlus ";

/// A `draw:enhanced-geometry`, on a shape `w` by `h` (EMU).
pub fn enhanced(e: &Element, w: f64, h: f64) -> String {
    let kind = e.attr("draw:type").unwrap_or("");
    let numbers: Vec<f64> = e
        .attr("draw:modifiers")
        .unwrap_or("")
        .split_whitespace()
        .take(64)
        .filter_map(|n| n.parse().ok())
        .filter(|n: &f64| n.is_finite())
        .collect();
    if let Some(name) = kind.strip_prefix("ooxml-").filter(|n| PRESETS.contains(&format!(" {n} "))) {
        let own: &[&str] = match name {
            "hexagon" => &["adj", "vf"],
            "star5" | "star7" => &["adj", "hf", "vf"],
            "star6" | "star10" => &["adj", "hf"],
            "pentagon" => &["hf", "vf"],
            _ => &[],
        };
        let mut out = format!("<a:prstGeom prst=\"{name}\"><a:avLst>");
        for (i, n) in numbers.iter().enumerate().take(8) {
            let adjustment = match own.get(i) {
                Some(n) => n.to_string(),
                None if numbers.len() == 1 && !name.contains("Connector") => "adj".into(),
                None => format!("adj{}", i + 1),
            };
            out.push_str(&format!("<a:gd name=\"{adjustment}\" fmla=\"val {:.0}\"/>", n.clamp(-1e9, 1e9)));
        }
        return out + "</a:avLst></a:prstGeom>";
    }
    if let Some(number) = old_number(kind) {
        let adjusted = numbers.iter().enumerate().take(8).map(|(i, n)| {
            // This one's first adjustment is an angle.
            let scale = if number == 95 && i == 0 { 65536.0 } else { 1.0 };
            (prop::ADJUST + i as u16, (n * scale).round() as i32)
        });
        return geometry(number, &Props::of(adjusted), w, h);
    }
    Formulas::read(e, numbers, w, h).draw(e.attr("draw:enhanced-path").unwrap_or("")).unwrap_or_else(|| preset("rect"))
}

/// The values a custom shape's points are worked out from.
struct Formulas<'a> {
    /// The box its points are in.
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    /// The shape's own size, in hundredths of a millimeter.
    size: Point,
    stretch: Point,
    modifiers: Vec<f64>,
    names: HashMap<&'a str, usize>,
    formulas: Vec<&'a str>,
    values: RefCell<Vec<Option<f64>>>,
    depth: Cell<u32>,
    text: &'a str,
    scale: Point,
}

impl<'a> Formulas<'a> {
    fn read(e: &'a Element, modifiers: Vec<f64>, w: f64, h: f64) -> Formulas<'a> {
        let view = numbers(e.attr("svg:viewBox").unwrap_or("0 0 21600 21600"));
        let at = |i: usize| view.get(i).copied().unwrap_or(0.0);
        let size = (w / 360.0, h / 360.0);
        let side = |n: f64, other: f64| if n > 0.0 { n } else { other.max(1.0) };
        let (width, height) = (side(at(2), size.0), side(at(3), size.1));
        let mut out = Formulas {
            left: at(0),
            top: at(1),
            width,
            height,
            size,
            stretch: (0.0, 0.0),
            modifiers,
            names: HashMap::new(),
            formulas: Vec::new(),
            values: RefCell::default(),
            depth: Cell::new(0),
            text: e.attr("draw:text-areas").unwrap_or(""),
            scale: (w / width, h / height),
        };
        let stretch = |name: &str| e.attr(name).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        out.stretch = (stretch("draw:path-stretchpoint-x"), stretch("draw:path-stretchpoint-y"));
        for equation in e.all("draw:equation").take(4096) {
            out.names.insert(equation.attr("draw:name").unwrap_or(""), out.formulas.len());
            out.formulas.push(equation.attr("draw:formula").unwrap_or(""));
        }
        out.values = RefCell::new(vec![None; out.formulas.len()]);
        out
    }

    /// A formula's value, worked out once.
    fn named(&self, name: &str) -> f64 {
        let Some(&at) = self.names.get(name) else { return 0.0 };
        if let Some(done) = self.values.borrow()[at] {
            return done;
        }
        // One that leads back to itself is nothing.
        self.values.borrow_mut()[at] = Some(0.0);
        let value = Reader::new(self.formulas[at], self).sum();
        let value = if value.is_finite() { value } else { 0.0 };
        self.values.borrow_mut()[at] = Some(value);
        value
    }

    fn word(&self, word: &str) -> f64 {
        match word {
            "left" => self.left,
            "top" => self.top,
            "right" => self.left + self.width,
            "bottom" => self.top + self.height,
            "width" => self.width,
            "height" => self.height,
            "logwidth" => self.size.0,
            "logheight" => self.size.1,
            "xstretch" => self.stretch.0,
            "ystretch" => self.stretch.1,
            "hasstroke" | "hasfill" => 1.0,
            "pi" => std::f64::consts::PI,
            _ => 0.0,
        }
    }

    fn draw(&self, path: &str) -> Option<String> {
        let mut read = Reader::new(path, self);
        let mut out = Path::new(self.width * self.scale.0, self.height * self.scale.1, (0.0, 0.0));
        let place = |(x, y): Point| ((x - self.left) * self.scale.0, (y - self.top) * self.scale.1);
        let mut command = 'N';
        let mut first = true;
        let mut sideways = true;
        for _ in 0..MOST {
            if out.out.len() > 4 << 20 {
                return None;
            }
            match read.peek()? {
                0 => break,
                c if c.is_ascii_alphabetic() && !read.is_word() => {
                    read.at += 1;
                    command = c as char;
                    first = true;
                    match command {
                        'Z' => out.close(),
                        'N' => out.end(),
                        'F' => out.unfilled = true,
                        'S' => out.unlined = true,
                        _ => {}
                    }
                    continue;
                }
                _ => {}
            }
            let count = match command {
                'M' | 'L' | 'X' | 'Y' => 1,
                'Q' | 'G' => 2,
                'C' | 'T' | 'U' => 3,
                'A' | 'B' | 'W' | 'V' => 4,
                _ => {
                    // A number where none belongs.
                    read.value()?;
                    continue;
                }
            };
            let mut raw = [(0.0, 0.0); 4];
            for p in &mut raw[..count] {
                *p = (read.value()?, read.value()?);
            }
            let p = raw.map(place);
            match command {
                'M' => out.step(if first { "moveTo" } else { "lnTo" }, &p[..1]),
                'L' => out.step("lnTo", &p[..1]),
                'C' => out.step("cubicBezTo", &p[..3]),
                'Q' => out.step("quadBezTo", &p[..2]),
                'X' | 'Y' => {
                    if first {
                        sideways = command == 'X';
                    }
                    out.quarter(p[0], sideways);
                    sideways = !sideways;
                }
                'T' | 'U' => {
                    let radius = (raw[1].0 * self.scale.0, raw[1].1 * self.scale.1);
                    let (start, end) = raw[2];
                    let sweep = if (end - start).abs() >= 360.0 { 360.0 } else { (end - start).rem_euclid(360.0) };
                    out.arc(p[0], radius, start, sweep, command == 'T');
                }
                'G' => {
                    // As DrawingML has them: from here, about a center that follows from the angle.
                    let (rx, ry) = (raw[0].0 * self.scale.0, raw[0].1 * self.scale.1);
                    let (start, sweep) = (raw[1].0, raw[1].1.clamp(-360.0, 360.0));
                    let on = |a: f64| {
                        let r = a.to_radians();
                        a + ((raw[0].0 * r.sin()).atan2(raw[0].1 * r.cos()) - r.sin().atan2(r.cos())).to_degrees()
                    };
                    let from = on(start);
                    let center = (out.last.0 - rx * from.to_radians().cos(), out.last.1 - ry * from.to_radians().sin());
                    out.arc(center, (rx, ry), from, on(start + sweep) - from, true);
                }
                _ => out.arc_in(p, matches!(command, 'W' | 'V'), matches!(command, 'A' | 'W')),
            }
            first = false;
        }
        out.end();
        if out.out.is_empty() {
            return None;
        }
        let mut text = Reader::new(self.text, self);
        let area = [text.value(), text.value(), text.value(), text.value()];
        let area = match area {
            [Some(l), Some(t), Some(r), Some(b)] if r > l && b > t => Some([
                (l - self.left) / self.width,
                (t - self.top) / self.height,
                (r - self.left) / self.width,
                (b - self.top) / self.height,
            ]),
            _ => None,
        };
        Some(custom(&out.out, area))
    }
}

/// Reads a path's commands and values, or a formula.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    formulas: &'a Formulas<'a>,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str, formulas: &'a Formulas<'a>) -> Reader<'a> {
        Reader { text: text.as_bytes(), at: 0, formulas }
    }

    /// The next character that isn't space, or 0 at the end.
    fn peek(&mut self) -> Option<u8> {
        while self.text.get(self.at).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.at += 1;
        }
        Some(self.text.get(self.at).copied().unwrap_or(0))
    }

    /// Whether a name such as `left` is next, and not a command.
    fn is_word(&self) -> bool {
        self.text.get(self.at).is_some_and(|c| c.is_ascii_lowercase())
    }

    fn name(&mut self) -> &'a str {
        let start = self.at;
        while self.text.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
            self.at += 1;
        }
        std::str::from_utf8(&self.text[start..self.at]).unwrap_or("")
    }

    fn number(&mut self) -> Option<f64> {
        let (n, len) = number(&self.text[self.at..])?;
        self.at += len;
        Some(n)
    }

    /// One value: a number, an adjustment (`$0`), a formula's (`?f1`) or a name's.
    fn value(&mut self) -> Option<f64> {
        match self.peek()? {
            b'$' => {
                self.at += 1;
                let n: usize = self.name().parse().ok()?;
                Some(self.formulas.modifiers.get(n).copied().unwrap_or(0.0))
            }
            b'?' => {
                self.at += 1;
                let name = self.name();
                Some(self.formulas.named(name))
            }
            c if c.is_ascii_lowercase() => {
                let name = self.name();
                Some(self.formulas.word(name))
            }
            _ => self.number(),
        }
    }

    fn take(&mut self, c: u8) -> bool {
        let next = self.peek() == Some(c);
        self.at += next as usize;
        next
    }

    fn sum(&mut self) -> f64 {
        // Formulas in formulas, and brackets in them, only go so deep.
        let depth = &self.formulas.depth;
        if depth.get() > 200 {
            return 0.0;
        }
        depth.set(depth.get() + 1);
        let mut out = self.product();
        loop {
            if self.take(b'+') {
                out += self.product();
            } else if self.take(b'-') {
                out -= self.product();
            } else {
                break;
            }
        }
        depth.set(depth.get() - 1);
        out
    }

    fn product(&mut self) -> f64 {
        let mut out = self.factor();
        loop {
            if self.take(b'*') {
                out *= self.factor();
            } else if self.take(b'/') {
                let by = self.factor();
                out = if by == 0.0 { 0.0 } else { out / by };
            } else {
                return out;
            }
        }
    }

    fn factor(&mut self) -> f64 {
        let mut sign = 1.0;
        loop {
            if self.take(b'-') {
                sign = -sign;
            } else if !self.take(b'+') {
                break;
            }
        }
        if self.take(b'(') {
            let out = self.sum();
            self.take(b')');
            return sign * out;
        }
        if !self.is_word() {
            return sign * self.value().unwrap_or(0.0);
        }
        let name = self.name();
        if !self.take(b'(') {
            return sign * self.formulas.word(name);
        }
        let mut values = [0.0; 3];
        for v in &mut values {
            *v = self.sum();
            if self.peek() == Some(b')') {
                break;
            }
        }
        self.take(b')');
        let [a, b, c] = values;
        sign * match name {
            "abs" => a.abs(),
            "sqrt" => a.max(0.0).sqrt(),
            "sin" => a.sin(),
            "cos" => a.cos(),
            "tan" => a.tan(),
            "atan" => a.atan(),
            "atan2" => a.atan2(b),
            "min" => a.min(b),
            "max" => a.max(b),
            "if" => {
                if a > 0.0 {
                    b
                } else {
                    c
                }
            }
            _ => 0.0,
        }
    }
}

// ---- SVG ----

/// A number at the start of the text, and how long it is.
fn number(text: &[u8]) -> Option<(f64, usize)> {
    let digits = |from: usize| text[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut at = matches!(text.first(), Some(b'-' | b'+')) as usize;
    let mut any = digits(at);
    at += any;
    if text.get(at) == Some(&b'.') {
        let more = digits(at + 1);
        at += 1 + more;
        any += more;
    }
    if any == 0 {
        return None;
    }
    if matches!(text.get(at), Some(b'e' | b'E')) {
        let sign = matches!(text.get(at + 1), Some(b'-' | b'+')) as usize;
        let more = digits(at + 1 + sign);
        at += if more > 0 { 1 + sign + more } else { 0 };
    }
    let n: f64 = std::str::from_utf8(&text[..at]).ok()?.parse().ok()?;
    n.is_finite().then_some((n.clamp(-1e12, 1e12), at))
}

fn numbers(text: &str) -> Vec<f64> {
    text.split([' ', ',', '\n', '\t']).filter_map(|n| n.parse().ok()).filter(|n: &f64| n.is_finite()).take(MOST * 2).collect()
}

/// Puts points from a `svg:viewBox` on a shape `w` by `h`.
struct View {
    left: f64,
    top: f64,
    across: f64,
    down: f64,
}

impl View {
    fn of(e: &Element, w: f64, h: f64) -> View {
        let view = numbers(e.attr("svg:viewBox").unwrap_or(""));
        let [left, top, width, height] = view[..] else { return View { left: 0.0, top: 0.0, across: 1.0, down: 1.0 } };
        // Something flat has no height to scale by.
        let scale = |size: f64, view: f64| if view > 0.0 { size / view } else { 1.0 };
        View { left, top, across: scale(w, width), down: scale(h, height) }
    }

    fn at(&self, (x, y): Point) -> Point {
        ((x - self.left) * self.across, (y - self.top) * self.down)
    }
}

/// A shape's `draw:points`, joined by lines.
pub fn polygon(e: &Element, closed: bool, w: f64, h: f64) -> String {
    let view = View::of(e, w, h);
    let numbers = numbers(e.attr("draw:points").unwrap_or(""));
    let mut path = Path::new(w.max(1.0), h.max(1.0), (0.0, 0.0));
    path.unfilled = !closed;
    for (i, p) in numbers.as_chunks::<2>().0.iter().enumerate() {
        path.step(if i == 0 { "moveTo" } else { "lnTo" }, &[view.at((p[0], p[1]))]);
    }
    if closed {
        path.close();
    }
    path.end();
    if path.out.is_empty() {
        preset("rect")
    } else {
        custom(&path.out, None)
    }
}

/// One of `draw:regular-polygon`'s, or a star.
pub fn regular(e: &Element, w: f64, h: f64) -> String {
    let corners = e.attr("draw:corners").and_then(|v| v.parse::<u32>().ok()).unwrap_or(5).clamp(3, 1000);
    let star = e.attr("draw:concave") == Some("true");
    let inner = 1.0 - e.attr("draw:sharpness").and_then(super::percent).unwrap_or(50.0) / 100.0;
    let mut path = Path::new(w.max(1.0), h.max(1.0), (0.0, 0.0));
    let count = if star { corners * 2 } else { corners };
    for i in 0..count {
        let far = if star && i % 2 == 1 { inner } else { 1.0 };
        let (sin, cos) = (i as f64 / count as f64 * std::f64::consts::TAU).sin_cos();
        path.step(if i == 0 { "moveTo" } else { "lnTo" }, &[(w / 2.0 * (1.0 + sin * far), h / 2.0 * (1.0 - cos * far))]);
    }
    path.close();
    path.end();
    custom(&path.out, None)
}

/// A shape's `svg:d`.
pub fn svg(e: &Element, w: f64, h: f64) -> Option<String> {
    let view = View::of(e, w, h);
    let steps = steps(e.attr("svg:d")?);
    let mut path = Path::new(w.max(1.0), h.max(1.0), (0.0, 0.0));
    // An open line has no inside.
    path.unfilled = !steps.iter().any(|s| matches!(s, Step::Close));
    for s in steps {
        match s {
            Step::Move(p) => path.step("moveTo", &[view.at(p)]),
            Step::Line(p) => path.step("lnTo", &[view.at(p)]),
            Step::Curve(p) => path.step("cubicBezTo", &p.map(|p| view.at(p))),
            Step::Close => path.close(),
        }
    }
    path.end();
    (!path.out.is_empty()).then(|| custom(&path.out, None))
}

pub enum Step {
    Move(Point),
    Line(Point),
    Curve([Point; 3]),
    Close,
}

/// An SVG path in plain steps, with places from its own corner.
pub fn steps(d: &str) -> Vec<Step> {
    let text = d.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    let (mut last, mut start) = ((0.0, 0.0), (0.0, 0.0));
    // The last curve's second handle, for one that goes on smoothly.
    let mut handle: Option<(char, Point)> = None;
    let mut command = 'M';
    while out.len() < MOST {
        while text.get(at).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            at += 1;
        }
        let Some(&c) = text.get(at) else { break };
        if c.is_ascii_alphabetic() {
            at += 1;
            command = c as char;
            if matches!(command, 'z' | 'Z') {
                out.push(Step::Close);
                last = start;
            }
            continue;
        }
        let kind = command.to_ascii_uppercase();
        let count = match kind {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            _ => break,
        };
        let mut n = [0.0; 7];
        for (i, v) in n[..count].iter_mut().enumerate() {
            while text.get(at).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
                at += 1;
            }
            // An arc's flags can stand without a space between.
            if kind == 'A' && (i == 3 || i == 4) && matches!(text.get(at), Some(b'0' | b'1')) {
                *v = (text[at] - b'0') as f64;
                at += 1;
                continue;
            }
            let Some((value, len)) = number(&text[at..]) else { return out };
            *v = value;
            at += len;
        }
        let from = if command.is_ascii_lowercase() { last } else { (0.0, 0.0) };
        let p = |i: usize| (n[i] + from.0, n[i + 1] + from.1);
        let mirrored = |kinds: &str| match handle {
            Some((k, h)) if kinds.contains(k) => (2.0 * last.0 - h.0, 2.0 * last.1 - h.1),
            _ => last,
        };
        let mut now = None;
        let to = match kind {
            'H' => (n[0] + from.0, last.1),
            'V' => (last.0, n[0] + from.1),
            'A' => p(5),
            _ => p(count - 2),
        };
        match kind {
            'M' => {
                out.push(Step::Move(to));
                start = to;
                // More points after the first are lines.
                command = if command == 'm' { 'l' } else { 'L' };
            }
            'C' | 'S' => {
                let (a, b) = if kind == 'C' { (p(0), p(2)) } else { (mirrored("CS"), p(0)) };
                out.push(Step::Curve([a, b, to]));
                now = Some((kind, b));
            }
            'Q' | 'T' => {
                let q = if kind == 'Q' { p(0) } else { mirrored("QT") };
                let third = |a: Point| (a.0 + (q.0 - a.0) * 2.0 / 3.0, a.1 + (q.1 - a.1) * 2.0 / 3.0);
                out.push(Step::Curve([third(last), third(to), to]));
                now = Some((kind, q));
            }
            'A' => arc(&mut out, last, to, (n[0].abs(), n[1].abs()), n[2], n[3] != 0.0, n[4] != 0.0),
            _ => out.push(Step::Line(to)),
        }
        handle = now;
        last = to;
    }
    out
}

/// SVG's arc between two points, as curves of at most a quarter turn.
fn arc(out: &mut Vec<Step>, from: Point, to: Point, (mut rx, mut ry): Point, tilt: f64, large: bool, right: bool) {
    if rx == 0.0 || ry == 0.0 || from == to {
        out.push(Step::Line(to));
        return;
    }
    let (sin, cos) = tilt.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x, y) = (cos * dx + sin * dy, cos * dy - sin * dx);
    let short = (x / rx).powi(2) + (y / ry).powi(2);
    if short > 1.0 {
        rx *= short.sqrt();
        ry *= short.sqrt();
    }
    let below = (rx * y).powi(2) + (ry * x).powi(2);
    let mut far = (((rx * ry).powi(2) - below).max(0.0) / below).sqrt();
    if large == right {
        far = -far;
    }
    let (cx, cy) = (far * rx * y / ry, -far * ry * x / rx);
    let start = ((y - cy) / ry).atan2((x - cx) / rx);
    let mut sweep = ((-y - cy) / ry).atan2((-x - cx) / rx) - start;
    if right && sweep < 0.0 {
        sweep += std::f64::consts::TAU;
    } else if !right && sweep > 0.0 {
        sweep -= std::f64::consts::TAU;
    }
    let middle = (cos * cx - sin * cy + (from.0 + to.0) / 2.0, sin * cx + cos * cy + (from.1 + to.1) / 2.0);
    let on = |(u, v): Point| (middle.0 + cos * rx * u - sin * ry * v, middle.1 + sin * rx * u + cos * ry * v);
    let parts = (sweep.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
    let step = sweep / parts;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    for i in 0..parts as usize {
        let (a, b) = (start + step * i as f64, start + step * (i + 1) as f64);
        let ((sa, ca), (sb, cb)) = (a.sin_cos(), b.sin_cos());
        out.push(Step::Curve([on((ca - k * sa, sa + k * ca)), on((cb + k * sb, sb - k * cb)), on((cb, sb))]));
    }
}
