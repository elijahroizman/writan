//! VML, the drawing markup of Word 2007 and earlier (`w:pict`), read into the DrawingML that newer
//! Word writes for the same drawing, so both are drawn the same way. Word itself still writes VML
//! for watermarks. Only for drawing: the document keeps its own markup.

use office_core::drawing::Color;
use office_core::xml::{ns, Element, Node};
use office_engine::painter::ShapeLook;

use super::drawing_edit::emu;
use super::on_demand;

/// The namespace of Word's shapes (`wps`), and of the pieces here that have no DrawingML.
pub const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";

/// DrawingML's names for VML's numbered shape types (`#_x0000_t202`).
const PRESETS: &[(u32, &str)] = &[
    (1, "rect"),
    (2, "roundRect"),
    (3, "ellipse"),
    (4, "diamond"),
    (5, "triangle"),
    (6, "rtTriangle"),
    (7, "parallelogram"),
    (8, "trapezoid"),
    (9, "hexagon"),
    (10, "octagon"),
    (11, "plus"),
    (12, "star5"),
    (13, "rightArrow"),
    (15, "homePlate"),
    (16, "cube"),
    (20, "line"),
    (32, "straightConnector1"),
    (34, "bentConnector3"),
    (38, "curvedConnector3"),
    (61, "wedgeRectCallout"),
    (62, "wedgeRoundRectCallout"),
    (63, "wedgeEllipseCallout"),
    (66, "leftArrow"),
    (67, "downArrow"),
    (68, "upArrow"),
    (75, "rect"),
    (85, "leftBracket"),
    (86, "rightBracket"),
    (87, "leftBrace"),
    (88, "rightBrace"),
    (109, "flowChartProcess"),
    (110, "flowChartDecision"),
    (202, "rect"),
];

/// Pixels in a VML length (`12pt`, `.5in`); a bare number is `unit` pixels each.
fn length(v: &str, unit: f64) -> Option<f64> {
    let v = v.trim();
    let digits = v.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(v.len());
    let n: f64 = v[..digits].parse().ok().filter(|n: &f64| n.is_finite())?;
    Some(
        n * match v[digits..].trim() {
            "pt" => 96.0 / 72.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            "pc" => 16.0,
            "px" => 1.0,
            _ => unit,
        },
    )
}

/// A share written as a fraction, a percentage or in 65536ths (`.5`, `50%`, `32768f`).
pub(super) fn share(v: &str) -> Option<f64> {
    let v = v.trim();
    if let Some(n) = v.strip_suffix('f') {
        return n.parse::<f64>().ok().map(|n| n / 65536.0);
    }
    if let Some(n) = v.strip_suffix('%') {
        return n.parse::<f64>().ok().map(|n| n / 100.0);
    }
    v.parse().ok()
}

fn off(v: Option<&str>) -> bool {
    matches!(v, Some("f" | "false" | "0"))
}

/// A color as `RRGGBB`: Word adds the theme color it came from after it (`#4f81bd [3204]`).
pub(super) fn color(v: &str) -> Option<String> {
    let v = v.split_whitespace().next()?.to_ascii_lowercase();
    if let Some(hex) = v.strip_prefix('#') {
        return match hex.len() {
            6 => Some(hex.to_string()),
            3 => Some(hex.chars().flat_map(|c| [c, c]).collect()),
            _ => None,
        };
    }
    const NAMES: &[(&str, &str)] = &[
        ("black", "000000"),
        ("white", "ffffff"),
        ("window", "ffffff"),
        ("windowtext", "000000"),
        ("red", "ff0000"),
        ("green", "008000"),
        ("lime", "00ff00"),
        ("blue", "0000ff"),
        ("yellow", "ffff00"),
        ("aqua", "00ffff"),
        ("fuchsia", "ff00ff"),
        ("silver", "c0c0c0"),
        ("gray", "808080"),
        ("maroon", "800000"),
        ("olive", "808000"),
        ("navy", "000080"),
        ("purple", "800080"),
        ("teal", "008080"),
    ];
    NAMES.iter().find(|(n, _)| *n == v).map(|(_, hex)| hex.to_string())
}

/// A shape's `style`: CSS-like declarations.
pub(super) struct Style<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Style<'a> {
    pub(super) fn of(el: &'a Element) -> Style<'a> {
        let style = el.attr("style").unwrap_or("");
        Style(style.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim(), v.trim())).collect())
    }

    pub(super) fn get(&self, key: &str) -> Option<&'a str> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    pub(super) fn px(&self, key: &str) -> Option<f64> {
        length(self.get(key)?, 1.0)
    }
}

fn a(local: &str) -> Element {
    Element::new(ns::A, local)
}

fn solid(hex: &str, opacity: f64) -> Element {
    let mut c = a("srgbClr").with_attr("", "val", hex.to_ascii_uppercase());
    if opacity < 1.0 {
        c = c.with_child(a("alpha").with_attr("", "val", ((opacity * 100_000.0) as i64).to_string()));
    }
    a("solidFill").with_child(c)
}

/// The drawings in a `w:pict` or `w:object`, as `wp:anchor` and `wp:inline`.
pub fn drawings(pict: &Element) -> Vec<Element> {
    pict.elements().filter(|e| e.local != "shapetype").filter_map(|e| drawing(e, pict)).collect()
}

/// Whether [`drawings`] finds a drawing in a child of a `w:pict`.
pub fn is_drawing(shape: &Element) -> bool {
    shape.local != "shapetype" && frame(shape).is_some() && is_shown(shape)
}

/// Gives a shape another place, from what it's placed from, and size, in pixels, and turns it. (A line can't
/// be turned: it has two ends.)
pub fn change(shape: &mut Element, x: Option<f64>, y: Option<f64>, size: Option<(f64, f64)>, turn: Option<f64>) {
    let points = |px: f64| format!("{}pt", (px * 75.0).round() / 100.0);
    if let (Some((from, to)), Some((x0, y0, w0, h0))) = (ends(shape), frame(shape)) {
        // A line says where it ends instead.
        let (x, y, (w, h)) = (x.unwrap_or(x0), y.unwrap_or(y0), size.unwrap_or((w0, h0)));
        let along = |at: f64, from: f64, was: f64, now: f64| if was > 0.0 { (at - from) / was * now } else { 0.0 };
        let end = |p: (f64, f64)| format!("{},{}", points(x + along(p.0, x0, w0, w)), points(y + along(p.1, y0, h0, h)));
        shape.set_attr("", "from", end(from));
        shape.set_attr("", "to", end(to));
        return;
    }
    let mut set: Vec<(&str, String)> = Vec::new();
    let mut gone: Vec<&str> = Vec::new();
    if let Some(x) = x {
        set.push(("margin-left", points(x)));
        gone.extend(["left", "mso-position-horizontal", "mso-left-percent"]);
    }
    if let Some(y) = y {
        set.push(("margin-top", points(y)));
        gone.extend(["top", "mso-position-vertical", "mso-top-percent"]);
    }
    if let Some((w, h)) = size {
        set.extend([("width", points(w)), ("height", points(h))]);
        gone.extend(["mso-width-percent", "mso-height-percent"]);
    }
    if let Some(degrees) = turn {
        set.push(("rotation", format!("{}", (degrees * 100.0).round() / 100.0)));
    }
    let style = shape.attr("style").unwrap_or("");
    let name = |d: &str| d.split(':').next().unwrap_or("").trim().to_string();
    let kept = style.split(';').filter(|d| !d.trim().is_empty() && !gone.contains(&name(d).as_str()));
    let kept = kept.filter(|d| !set.iter().any(|(k, _)| *k == name(d))).map(str::to_string);
    let style: Vec<String> = kept.chain(set.iter().map(|(k, v)| format!("{k}:{v}"))).collect();
    shape.set_attr("", "style", style.join(";"));
}

/// Gives a shape, or each in a group, a look copied from one in DrawingML, as near as VML has it.
/// `hex` works out a color.
pub fn paint(shape: &mut Element, look: &ShapeLook, hex: &dyn Fn(&Color) -> String) {
    if shape.local == "group" {
        return shape.elements_mut().filter(|e| e.local != "shapetype").for_each(|e| paint(e, look, hex));
    }
    let outline = look.outline || shape.local == "line" || shape.child_local("imagedata").is_some();
    let themed = |name: &str| look.style.as_ref()?.child(ns::A, name).filter(|r| r.attr("idx") != Some("0"));
    let vml = |name: &str| Element::new("urn:schemas-microsoft-com:vml", name);
    let put = |shape: &mut Element, name: &str, el: Option<Element>| {
        shape.children.retain(|n| !matches!(n, Node::Element(e) if e.local == name));
        shape.children.splice(
            0..0,
            el.map(|mut e| {
                e.prefix = Some("v".into());
                Node::Element(e)
            }),
        );
    };
    let color = |el: &Element| {
        let at = el.child(ns::A, "gsLst").and_then(|l| l.elements().next()).unwrap_or(el);
        Color::in_drawingml(at)
            .or_else(|| Color::in_drawingml(el.child(ns::A, "fgClr")?))
            .map(|c| format!("#{}", hex(&c).to_ascii_lowercase()))
    };
    let faded = |el: &Element| {
        let alpha = el.descendant(ns::A, "alpha")?.attr("val")?.parse::<f64>().ok()?;
        (alpha < 100_000.0).then(|| format!("{}f", (alpha * 0.65536).round()))
    };
    if !outline {
        let own = look.props.elements().find(|e| e.local.ends_with("Fill"));
        let fill = own.or_else(|| themed("fillRef")).filter(|f| f.local != "noFill");
        let first = fill.and_then(color);
        shape.set_attr("", "filled", if first.is_some() { "t" } else { "f" });
        shape.remove_attr("", "fillcolor");
        let mut el = vml("fill");
        if let (Some(fill), Some(first)) = (fill, first) {
            shape.set_attr("", "fillcolor", first);
            if let Some(o) = faded(fill) {
                el.set_attr("", "opacity", o);
            }
            if let Some(last) = fill.child(ns::A, "gsLst").and_then(|l| l.elements().last()) {
                let angle = fill.child(ns::A, "lin").and_then(|l| l.attr("ang")?.parse::<f64>().ok()).unwrap_or(5_400_000.0) / 60_000.0;
                el.set_attr("", "color2", color(last).unwrap_or_else(|| "#ffffff".into()));
                el.set_attr("", "angle", format!("{}", (90.0 - angle).rem_euclid(360.0)));
                el.set_attr("", "focus", "100%");
                el.set_attr("", "type", "gradient");
            }
        }
        put(shape, "fill", (!el.attrs.is_empty()).then_some(el));
    }
    let own = look.props.child(ns::A, "ln");
    let drawn = own.and_then(|l| l.elements().find(|e| e.local.ends_with("Fill")));
    let ink = drawn.or_else(|| themed("lnRef")).filter(|f| f.local != "noFill").and_then(color);
    shape.set_attr("", "stroked", if ink.is_some() { "t" } else { "f" });
    for name in ["strokecolor", "strokeweight"] {
        shape.remove_attr("", name);
    }
    let mut stroke = vml("stroke");
    if let Some(ink) = ink {
        shape.set_attr("", "strokecolor", ink);
        let theme = || {
            Some(match themed("lnRef")?.attr("idx")? {
                "1" => 6350.0,
                "2" => 12_700.0,
                _ => 19_050.0,
            })
        };
        let width = own.and_then(|l| l.attr("w")?.parse::<f64>().ok()).or_else(theme).unwrap_or(9525.0);
        shape.set_attr("", "strokeweight", format!("{}pt", (width / 127.0).round() / 100.0));
        let dash = own.and_then(|l| l.child(ns::A, "prstDash")?.attr("val")).filter(|d| *d != "solid");
        if let Some(dash) = dash {
            stroke.set_attr(
                "",
                "dashstyle",
                match dash {
                    "dot" => "dot",
                    "sysDot" => "1 1",
                    _ => "dash",
                },
            );
        }
    }
    put(shape, "stroke", (!stroke.attrs.is_empty()).then_some(stroke));
    let cast = look.props.child(ns::A, "effectLst").and_then(|l| l.child(ns::A, "outerShdw"));
    let cast = cast.map(|s| {
        let n = |k: &str| s.attr(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let (far, way) = (n("dist") / 12_700.0, (n("dir") / 60_000.0).to_radians());
        let points = |v: f64| format!("{}pt", (v * 100.0).round() / 100.0);
        let mut el = vml("shadow").with_attr("", "on", "t").with_attr("", "color", color(s).unwrap_or_else(|| "#808080".into()));
        if let Some(o) = faded(s) {
            el.set_attr("", "opacity", o);
        }
        el.with_attr("", "offset", format!("{},{}", points(far * way.cos()), points(far * way.sin())))
    });
    put(shape, "shadow", cast);
}

/// A shape's box: its left, top, width and height.
fn frame(shape: &Element) -> Option<(f64, f64, f64, f64)> {
    let style = Style::of(shape);
    let first = |a: &str, b: &str| style.px(a).or_else(|| style.px(b)).unwrap_or(0.0);
    if let Some(((x1, y1), (x2, y2))) = ends(shape) {
        return Some((x1.min(x2), y1.min(y2), (x2 - x1).abs(), (y2 - y1).abs()));
    }
    Some((first("margin-left", "left"), first("margin-top", "top"), style.px("width")?, style.px("height")?))
}

/// A line's ends, which it has instead of a box.
fn ends(shape: &Element) -> Option<((f64, f64), (f64, f64))> {
    let point = |k: &str| {
        let (x, y) = shape.attr(k)?.split_once(',')?;
        Some((length(x, 1.0)?, length(y, 1.0)?))
    };
    (shape.local == "line").then(|| (point("from").unwrap_or_default(), point("to").unwrap_or_default()))
}

/// What DrawingML calls a shape of this kind, if it has a name for it.
fn preset(shape: &Element) -> Option<&'static str> {
    let kind = shape
        .attr_ns("urn:schemas-microsoft-com:office:office", "spt")
        .or_else(|| shape.attr("type")?.strip_prefix("#_x0000_t"))
        .and_then(|n| n.parse::<f64>().ok())
        .map(|n| n as u32);
    Some(match shape.local.as_str() {
        "rect" => "rect",
        "roundrect" => "roundRect",
        "oval" => "ellipse",
        "line" => "line",
        "shape" if words(shape).is_some() => "rect",
        "shape" => PRESETS.iter().find(|(n, _)| Some(*n) == kind).map(|(_, p)| *p)?,
        _ => return None,
    })
}

/// WordArt's path and text.
fn words(shape: &Element) -> Option<(&Element, &str)> {
    let path = shape.child_local("textpath")?;
    Some((path, path.attr("string")?))
}

/// Whether [`shown`] has anything to give.
fn is_shown(shape: &Element) -> bool {
    match shape.child_local("imagedata") {
        _ if shape.local == "group" => true,
        Some(data) => data.attr_ns(ns::R, "id").is_some(),
        None => preset(shape).is_some(),
    }
}

/// A shape itself, as DrawingML, `w` by `h` at the origin.
pub fn shown(shape: &Element, pict: &Element) -> Option<Element> {
    let style = Style::of(shape);
    let (_, _, w, h) = frame(shape)?;
    let flip = style.get("flip").unwrap_or("");
    let flips = match ends(shape) {
        Some(((x1, y1), (x2, y2))) => (x2 < x1, y2 < y1),
        None => (flip.contains('x'), flip.contains('y')),
    };
    let rotation = style.get("rotation").and_then(|r| match r.strip_suffix("fd") {
        Some(n) => n.parse::<f64>().ok().map(|n| n / 65536.0),
        None => r.parse::<f64>().ok(),
    });
    let mut xfrm = a("xfrm")
        .with_child(a("off").with_attr("", "x", "0").with_attr("", "y", "0"))
        .with_child(a("ext").with_attr("", "cx", emu(w)).with_attr("", "cy", emu(h)));
    if let Some(r) = rotation.filter(|r| *r != 0.0) {
        xfrm.set_attr("", "rot", ((r.rem_euclid(360.0) * 60_000.0) as i64).to_string());
    }
    for (on, k) in [(flips.0, "flipH"), (flips.1, "flipV")] {
        if on {
            xfrm.set_attr("", k, "1");
        }
    }
    if shape.local == "group" {
        Some(group(shape, pict, xfrm))
    } else {
        graphic(shape, pict, &style, xfrm)
    }
}

/// A shape as a drawing: where it goes, and what it is as [`shown`] gives it.
fn drawing(shape: &Element, pict: &Element) -> Option<Element> {
    let (x, y, w, h) = frame(shape).filter(|_| is_shown(shape))?;
    let style = Style::of(shape);
    let content = on_demand::old_shape(shape, pict);
    let graphic = a("graphic").with_child(a("graphicData").with_child(content));
    let extent = Element::new(ns::WP, "extent").with_attr("", "cx", emu(w)).with_attr("", "cy", emu(h));
    if style.get("position") != Some("absolute") {
        return Some(Element::new(ns::WP, "inline").with_child(extent).with_child(graphic));
    }
    let position = |name: &str, axis: &str, offset: f64, text: &str| {
        let from = style.get(&format!("mso-position-{axis}-relative")).unwrap_or("text");
        let from = match from {
            "text" => text,
            "char" => "character",
            "left-margin-area" => "leftMargin",
            "right-margin-area" => "rightMargin",
            "top-margin-area" => "topMargin",
            "bottom-margin-area" => "bottomMargin",
            "inner-margin-area" => "insideMargin",
            "outer-margin-area" => "outsideMargin",
            other => other,
        };
        let el = Element::new(ns::WP, name).with_attr("", "relativeFrom", from);
        match style.get(&format!("mso-position-{axis}")).filter(|p| *p != "absolute") {
            Some(align) => el.with_child(Element::new(ns::WP, "align").with_text(align)),
            None => el.with_child(Element::new(ns::WP, "posOffset").with_text(emu(offset))),
        }
    };
    let z = style.get("z-index").and_then(|z| z.parse::<i64>().ok()).unwrap_or(0);
    let around = shape.child_local("wrap");
    let mut wrap = Element::new(
        ns::WP,
        match around.and_then(|w| w.attr("type")) {
            Some("square") => "wrapSquare",
            Some("tight") => "wrapTight",
            Some("through") => "wrapThrough",
            Some("topAndBottom") => "wrapTopAndBottom",
            _ => "wrapNone",
        },
    );
    if let Some(side) = around.and_then(|w| w.attr("side")) {
        wrap.set_attr("", "wrapText", side);
    }
    if let Some(points) = shape.attr("wrapcoords") {
        let numbers: Vec<&str> = points.split([' ', ',']).filter(|n| !n.is_empty()).collect();
        let point = |p: &[&str]| Element::new(ns::WP, "lineTo").with_attr("", "x", p[0]).with_attr("", "y", p[1]);
        wrap.push(numbers.as_chunks::<2>().0.iter().map(|p| point(p)).fold(Element::new(ns::WP, "wrapPolygon"), Element::with_child));
    }
    let mut anchor = Element::new(ns::WP, "anchor");
    // How far text stays from it, which is an eighth of an inch at the sides unless it says.
    for (k, side, default) in [("distL", "left", 12.0), ("distR", "right", 12.0), ("distT", "top", 0.0), ("distB", "bottom", 0.0)] {
        let gap = style.px(&format!("mso-wrap-distance-{side}")).unwrap_or(default);
        anchor.set_attr("", k, emu(gap));
    }
    Some(
        anchor
            .with_attr("", "behindDoc", if z < 0 { "1" } else { "0" })
            .with_attr("", "relativeHeight", z.to_string())
            .with_child(position("positionH", "horizontal", x, "column"))
            .with_child(position("positionV", "vertical", y, "paragraph"))
            .with_child(extent)
            .with_child(wrap)
            .with_child(graphic),
    )
}

/// A `v:group`, whose shapes are placed in units of its own (`coordorigin`, `coordsize`).
fn group(el: &Element, pict: &Element, mut xfrm: Element) -> Element {
    let pair = |k: &str, default: f64| {
        let mut parts = el.attr(k).unwrap_or("").split(',').map(|v| v.trim().parse::<f64>().unwrap_or(0.0));
        el.attr(k).map_or((default, default), |_| (parts.next().unwrap_or(0.0), parts.next().unwrap_or(0.0)))
    };
    let (origin, size) = (pair("coordorigin", 0.0), pair("coordsize", 1000.0));
    // One unit is a pixel to the shapes' own reader; only their places are in units.
    xfrm.push(a("chOff").with_attr("", "x", emu(origin.0)).with_attr("", "y", emu(origin.1)));
    xfrm.push(a("chExt").with_attr("", "cx", emu(size.0)).with_attr("", "cy", emu(size.1)));
    let mut out = Element::new(WPS, "wgp").with_child(Element::new(WPS, "grpSpPr").with_child(xfrm));
    for child in el.elements().filter(|e| e.local != "shapetype") {
        let (Some((x, y, _, _)), Some(mut content)) = (frame(child), shown(child, pict)) else { continue };
        if content.local == "wgp" {
            content.local = "grpSp".into();
        }
        let props = content.elements_mut().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr"));
        if let Some(at) = props.and_then(|p| p.child_mut(ns::A, "xfrm")).and_then(|x| x.child_mut(ns::A, "off")) {
            at.set_attr("", "x", emu(x));
            at.set_attr("", "y", emu(y));
        }
        out.push(content);
    }
    out
}

/// A color that can be worked out from another, as VML writes a gradient's (`fill darken(118)`).
fn color_from(v: &str, from: &str) -> Option<String> {
    let Some((how, by)) = v.split_whitespace().last().and_then(|w| w.strip_suffix(')')?.split_once('(')) else { return color(v) };
    let by = by.parse::<f64>().ok()? / 255.0;
    let part = |k: usize| u8::from_str_radix(from.get(2 * k..2 * k + 2)?, 16).ok().map(f64::from);
    let made = |v: f64| match how {
        "darken" => v * by,
        "lighten" => 255.0 - (255.0 - v) * by,
        _ => v,
    };
    let made = |k: usize| part(k).map(|v| made(v).round().clamp(0.0, 255.0) as u8);
    Some(format!("{:02x}{:02x}{:02x}", made(0)?, made(1)?, made(2)?))
}

/// A fill (`v:fill`) of more than one color, or with a picture.
fn rich_fill(fill: &Element, first: &str, opacity: f64) -> Option<Element> {
    let kind = fill.attr("type")?;
    let turns = if off(fill.attr("rotate")) || fill.attr("rotate").is_none() { "0" } else { "1" };
    if matches!(kind, "frame" | "tile" | "pattern") {
        let id = fill.attr_ns(ns::R, "id").or_else(|| fill.attr_ns("urn:schemas-microsoft-com:office:office", "relid"))?;
        let place = if kind == "frame" { "stretch" } else { "tile" };
        let mut blip = a("blip").with_attr(ns::R, "embed", id);
        if opacity < 1.0 {
            blip.push(a("alphaModFix").with_attr("", "amt", ((opacity * 100_000.0) as i64).to_string()));
        }
        return Some(a("blipFill").with_attr("", "rotWithShape", turns).with_child(blip).with_child(a(place)));
    }
    if !kind.starts_with("gradient") {
        return None;
    }
    let second = fill.attr("color2").and_then(|c| color_from(c, first)).unwrap_or_else(|| "ffffff".into());
    let faded = fill.attr_ns("urn:schemas-microsoft-com:office:office", "opacity2").and_then(share).unwrap_or(1.0).clamp(0.0, 1.0);
    // The second color is where the focus is, and the first at the ends: the other way round for a
    // negative one.
    let focus = fill.attr("focus").and_then(share).unwrap_or(0.0).clamp(-1.0, 1.0);
    let (ends, middle) = ((first, opacity), (second.as_str(), faded));
    let (ends, middle) = if focus < 0.0 { (middle, ends) } else { (ends, middle) };
    let focus = focus.abs();
    let mut stops = a("gsLst");
    let before = (focus > 0.0).then_some((0.0, ends));
    let after = (focus < 1.0).then_some((1.0, ends));
    for (at, (hex, alpha)) in before.into_iter().chain([(focus, middle)]).chain(after) {
        let color = solid(hex, alpha).elements().next().cloned()?;
        stops.push(a("gs").with_attr("", "pos", ((at * 100_000.0) as i64).to_string()).with_child(color));
    }
    let gradient = a("gradFill").with_attr("", "rotWithShape", turns).with_child(stops);
    Some(if kind == "gradient" {
        // Counted from the bottom up, the other way round.
        let angle = (90.0 - fill.attr("angle").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0)).rem_euclid(360.0);
        gradient.with_child(a("lin").with_attr("", "ang", ((angle * 60_000.0) as i64).to_string()).with_attr("", "scaled", "1"))
    } else {
        let mut at = fill.attr("focusposition").unwrap_or("").split(',').map(|v| share(v).unwrap_or(0.0).clamp(0.0, 1.0));
        let (x, y) = (at.next().unwrap_or(0.0), at.next().unwrap_or(0.0));
        let to = [("l", x), ("t", y), ("r", 1.0 - x), ("b", 1.0 - y)];
        let to = to.iter().fold(a("fillToRect"), |e, (k, v)| e.with_attr("", k, ((v * 100_000.0) as i64).to_string()));
        gradient.with_child(a("path").with_attr("", "path", "rect").with_child(to))
    })
}

/// A shadow (`v:shadow`).
fn shadow(el: &Element) -> Element {
    let pair = |k: &str, unit: f64, default: (f64, f64)| {
        let mut parts = el.attr(k).unwrap_or("").split(',');
        let mut next = |d: f64| parts.next().filter(|v| !v.trim().is_empty()).and_then(|v| length(v, unit)).unwrap_or(d);
        (next(default.0), next(default.1))
    };
    let (dx, dy) = pair("offset", 1.0, (2.0 * 96.0 / 72.0, 2.0 * 96.0 / 72.0));
    let (ox, oy) = pair("origin", 1.0, (0.0, 0.0));
    let hex = el.attr("color").and_then(color).unwrap_or_else(|| "808080".into());
    let opacity = el.attr("opacity").and_then(share).unwrap_or(1.0).clamp(0.0, 1.0);
    let mut out = a("outerShdw")
        .with_attr("", "dist", emu(dx.hypot(dy)))
        .with_attr("", "dir", ((dy.atan2(dx).to_degrees().rem_euclid(360.0) * 60_000.0) as i64).to_string())
        .with_attr("", "rotWithShape", "0");
    // The point of the shape that stays, from its middle.
    let side = |v: f64, near: &'static str, far: &'static str| {
        if v < -0.25 {
            near
        } else if v > 0.25 {
            far
        } else {
            ""
        }
    };
    let align = format!("{}{}", side(oy, "t", "b"), side(ox, "l", "r"));
    out.set_attr("", "algn", if align.is_empty() { "ctr" } else { &align });
    if el.attr("type") == Some("perspective") {
        // Its size and its slant. (The last two make its far end smaller, which isn't drawn.)
        let mut m = el.attr("matrix").unwrap_or("").split(',');
        let mut next = |d: f64| m.next().filter(|v| !v.trim().is_empty()).and_then(share).unwrap_or(d);
        let (xx, xy, yx, yy) = (next(1.0), next(0.0), next(0.0), next(1.0));
        let degrees = |v: f64| ((v.atan().to_degrees() * 60_000.0) as i64).to_string();
        out.set_attr("", "sx", ((xx * 100_000.0) as i64).to_string());
        out.set_attr("", "sy", ((yy * 100_000.0) as i64).to_string());
        out.set_attr("", "kx", degrees(xy / if yy == 0.0 { 1.0 } else { yy }));
        out.set_attr("", "ky", degrees(yx / if xx == 0.0 { 1.0 } else { xx }));
    }
    let color = solid(&hex, opacity).elements().next().cloned();
    out.children.extend(color.map(Node::Element));
    a("effectLst").with_child(out)
}

/// What a VML shape is: a picture, or a shape with its text.
fn graphic(shape: &Element, pict: &Element, style: &Style, xfrm: Element) -> Option<Element> {
    if let Some(data) = shape.child_local("imagedata") {
        let id = data.attr_ns(ns::R, "id")?;
        let crop = |k: &str| ((data.attr(k).and_then(share).unwrap_or(0.0) * 100_000.0) as i64).to_string();
        let rect = [("l", "cropleft"), ("t", "croptop"), ("r", "cropright"), ("b", "cropbottom")]
            .iter()
            .fold(a("srcRect"), |el, (side, k)| el.with_attr("", side, crop(k)));
        let mut blip = a("blip").with_attr(ns::R, "embed", id);
        // Its contrast and how light its black is, which a washed out picture has.
        let light = |k: &str| data.attr(k).and_then(share);
        let (contrast, black) = (light("gain").unwrap_or(1.0), light("blacklevel").unwrap_or(0.0));
        if (contrast, black) != (1.0, 0.0) {
            let share = |v: f64| ((v.clamp(-1.0, 1.0) * 100_000.0) as i64).to_string();
            blip.push(a("lum").with_attr("", "bright", share(black * 2.0)).with_attr("", "contrast", share(contrast - 1.0)));
        }
        let fill = Element::new(ns::PIC, "blipFill").with_child(blip).with_child(rect);
        return Some(Element::new(ns::PIC, "pic").with_child(fill).with_child(Element::new(ns::PIC, "spPr").with_child(xfrm)));
    }
    let of_type = shape.attr("type").and_then(|t| t.strip_prefix('#'));
    let inherited = of_type.and_then(|id| pict.elements().find(|e| e.local == "shapetype" && e.attr("id") == Some(id)));
    let (preset, word_art) = (preset(shape)?, words(shape));
    let is_line = matches!(preset, "line" | "straightConnector1" | "bentConnector3" | "curvedConnector3");
    let attr = |k: &str| shape.attr(k).or_else(|| inherited.and_then(|t| t.attr(k)));
    let fill = shape.child_local("fill");
    let opacity = fill.and_then(|f| f.attr("opacity")).and_then(share).unwrap_or(1.0).clamp(0.0, 1.0);
    let filled = !is_line && !off(attr("filled")) && !off(fill.and_then(|f| f.attr("on")));
    let fill_color = attr("fillcolor").and_then(color).unwrap_or_else(|| "ffffff".into());
    let mut props = Element::new(WPS, "spPr").with_child(xfrm).with_child(a("prstGeom").with_attr("", "prst", preset));
    let mut shown = Element::new(WPS, "wsp");
    let stroke = shape.child_local("stroke");
    let stroked = !off(attr("stroked")) && !off(stroke.and_then(|s| s.attr("on")));
    let stroke_color = attr("strokecolor").and_then(color).unwrap_or_else(|| "000000".into());
    let weight = attr("strokeweight").and_then(|w| length(w, 1.0)).unwrap_or(1.0);
    let cast = shape.child_local("shadow").filter(|s| s.attr("on").is_some() && !off(s.attr("on"))).map(shadow);
    if let Some((path, text)) = word_art {
        // Text drawn to fill the shape: its color is the shape's fill.
        let font = Style::of(path);
        let family = font.get("font-family").map(|f| f.replace("&quot;", "").replace('"', "")).unwrap_or_default();
        let set = |k: &str, on: &str| if font.get(k) == Some(on) { "1" } else { "0" };
        shown.push(
            Element::new(WPS, "wordArt")
                .with_attr("", "text", text)
                .with_attr("", "font", family)
                .with_attr("", "bold", set("font-weight", "bold"))
                .with_attr("", "italic", set("font-style", "italic"))
                .with_child(if filled { solid(&fill_color, opacity) } else { a("noFill") }),
        );
        if stroked {
            let line = a("ln").with_attr("", "w", emu(weight)).with_child(solid(&stroke_color, 1.0));
            shown.elements_mut().for_each(|e| e.children.push(Node::Element(line.clone())));
        }
        props.push(a("noFill"));
        props.children.extend(cast.map(Node::Element));
        shown.push(props);
        return Some(shown);
    }
    let rich = fill.filter(|_| filled).and_then(|f| rich_fill(f, &fill_color, opacity));
    props.push(if filled { rich.unwrap_or_else(|| solid(&fill_color, opacity)) } else { a("noFill") });
    let line = if !stroked {
        a("ln").with_child(a("noFill"))
    } else {
        let mut ln = a("ln").with_attr("", "w", emu(weight)).with_child(solid(&stroke_color, 1.0));
        if let Some(dash) = stroke.and_then(|s| s.attr("dashstyle")) {
            let preset = match dash.to_ascii_lowercase().as_str() {
                "dot" => "dot",
                own if own == "shortdot" || own.starts_with("1 ") => "sysDot",
                _ => "dash",
            };
            ln.push(a("prstDash").with_attr("", "val", preset));
        }
        ln
    };
    props.push(line);
    props.children.extend(cast.map(Node::Element));
    shown.push(if is_line { Element::new(WPS, "cNvCnPr") } else { Element::new(WPS, "cNvSpPr") });
    shown.push(props);
    if let Some(text_box) = shape.child_local("textbox") {
        let layout = Style::of(text_box);
        let mut body = Element::new(WPS, "bodyPr");
        // Left, top, right, bottom; a tenth of an inch at the sides and half that above and below.
        let mut inset = text_box.attr("inset").unwrap_or("").split(',');
        for (k, default) in [("lIns", 9.6), ("tIns", 4.8), ("rIns", 9.6), ("bIns", 4.8)] {
            body.set_attr("", k, emu(inset.next().and_then(|v| length(v, 1.0)).unwrap_or(default)));
        }
        let anchor = match style.get("v-text-anchor") {
            Some(v) if v.starts_with("middle") => "ctr",
            Some(v) if v.starts_with("bottom") => "b",
            _ => "t",
        };
        body.set_attr("", "anchor", anchor);
        if layout.get("layout-flow").is_some_and(|f| f.starts_with("vertical")) {
            let up = layout.get("mso-layout-flow-alt") == Some("bottom-to-top");
            // Upright, for Japanese and Chinese.
            let upright = layout.get("layout-flow") == Some("vertical-ideographic");
            body.set_attr(
                "",
                "vert",
                if up {
                    "vert270"
                } else if upright {
                    "eaVert"
                } else {
                    "vert"
                },
            );
        }
        if layout.get("mso-fit-shape-to-text") == Some("t") {
            body.push(a("spAutoFit"));
        }
        if let Some(content) = text_box.child_local("txbxContent") {
            shown.push(Element::new(WPS, "txbx").with_child(content.clone()));
        }
        shown.push(body);
    }
    Some(shown)
}
