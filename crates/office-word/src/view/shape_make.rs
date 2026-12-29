//! What's changed about a drawing from the inspector: how text goes around it, its fill, line and effects, and new
//! shapes and text boxes. The app loads this when it's asked for (see [`super::on_demand`]).

use office_core::drawing::look::{fill_in, spelled_out, EffectsLook, FillLook, LineLook, Reader};
use office_core::drawing::shape::SP_PR;
use office_core::drawing::{Color, Rgb};
use office_core::formats::common::media_ref;
use office_core::formats::docx::{read_inlines_in, write_blocks};
use office_core::model::{Block, Inline, MediaData, Origin, Paragraph};
use office_core::opc::content_types::types;
use office_core::opc::rels::{kind, Relationship};
use office_core::xml::{ns, Element, Node};
use office_engine::edit;
use office_engine::geometry;
use office_engine::measure::Measurer;
use office_engine::pos::{self, Pos, Selection};
use office_engine::text;
use office_slides::view::{Looks, LooksPatch};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::drawing_edit::{
    at, at_mut, change_drawing, children, drop_older, each_relation, places_in, relation_id, sum, turn, units_of, Change, DrawingBox,
    DrawingId,
};
use super::drawings;
use super::{StoryId, WordView};

/// A change to the selected drawing, or a new one, as the app asks for it.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum ShapeDraft {
    /// How text goes around it, and on which side of it (`bothSides`, `left`, `right` or `largest`).
    Wrap {
        to: Wrap,
        side: Option<String>,
    },
    Looks {
        patch: LooksPatch,
    },
    /// A new shape at the caret, or without a preset, a text box.
    Insert {
        preset: Option<String>,
        #[serde(default)]
        square: bool,
        /// Which ends of a line have an arrowhead.
        ends: Option<[bool; 2]>,
    },
    /// Another preset for the same shape.
    Change {
        preset: String,
    },
    /// Goes to a shape's text, with a place made for it when there's none.
    Text,
    /// Picks one shape or picture in a group, by its number from the back.
    Pick {
        part: usize,
    },
    /// Puts what's picked in a group at a place on its page and gives it a size, both before it's turned.
    Place {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Wrap {
    /// It's in the text, like a character.
    Inline,
    Square,
    Tight,
    Through,
    TopAndBottom,
    Behind,
    InFront,
}

/// What's selected, for the app's controls.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShapeInfo {
    kind: &'static str,
    /// How text goes around it, when that can be changed.
    wrap: Option<Wrap>,
    side: Option<String>,
    preset: Option<String>,
    /// It could have text, and has none.
    empty: bool,
    /// How many shapes and pictures a group has.
    parts: usize,
    looks: Looks,
    /// The color of a new look.
    accent: String,
}

/// The drawing the controls are for: the selected one, or the one whose text is being edited.
struct Target {
    story: StoryId,
    id: DrawingId,
    /// Where in a group the shape is that's picked, from its content.
    inside: Vec<usize>,
}

// (Inlined, as it comes out the same as one every start downloads.)
#[inline(always)]
fn child<'a>(el: &'a Element, local: &str) -> Option<&'a Element> {
    el.elements().find(|e| e.local == local)
}

/// Where a drawing's content (`wps:wsp` and the like) is in it.
fn content_at(drawing: &Element) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    let mut el = drawing;
    for local in ["graphic", "graphicData", ""] {
        let k = el.children.iter().position(|n| matches!(n, Node::Element(e) if local.is_empty() || e.local == local))?;
        let Node::Element(e) = &el.children[k] else { return None };
        out.push(k);
        el = e;
    }
    Some(out)
}

fn is_group(el: &Element) -> bool {
    matches!(el.local.as_str(), "wgp" | "wpc" | "grpSp")
}

fn props(el: &Element) -> Option<&Element> {
    el.elements().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr"))
}

fn preset(el: &Element) -> Option<&str> {
    props(el)?.child(ns::A, "prstGeom")?.attr("prst")
}

/// Whether it's a line, which has no fill and no text.
fn is_line(el: &Element) -> bool {
    child(el, "cNvCnPr").is_some() || preset(el).is_some_and(|p| p == "line" || p.contains("Connector"))
}

/// The shapes and pictures in a drawing's content.
fn leaves<'a>(el: &'a Element, out: &mut Vec<&'a Element>) {
    if is_group(el) {
        el.elements().for_each(|e| leaves(e, out));
    } else if matches!(el.local.as_str(), "wsp" | "pic") {
        out.push(el);
    }
}

/// Where they are, for a group.
fn leaf_paths(el: &Element, at: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    for (k, n) in el.children.iter().enumerate().filter(|_| is_group(el)) {
        let Node::Element(e) = n else { continue };
        at.push(k);
        if matches!(e.local.as_str(), "wsp" | "pic") {
            out.push(at.clone());
        } else {
            leaf_paths(e, at, out);
        }
        at.pop();
    }
}

/// (Not as `dyn`: what a closure like that calls can't load on demand.)
fn each_leaf<F: FnMut(&mut Element)>(el: &mut Element, f: &mut F) {
    if is_group(el) {
        el.elements_mut().for_each(|e| each_leaf(e, f));
    } else if matches!(el.local.as_str(), "wsp" | "pic") {
        f(el);
    }
}

/// `look` with the fields `patch` has.
fn patched<T: Serialize + serde::de::DeserializeOwned>(look: &T, patch: &Value) -> Option<T> {
    let mut value = serde_json::to_value(look).ok()?;
    for (key, to) in patch.as_object()? {
        value[key] = to.clone();
    }
    serde_json::from_value(value).ok()
}

fn alike<T: PartialEq>(all: impl IntoIterator<Item = Option<T>>) -> Option<T> {
    let mut all = all.into_iter();
    let first = all.next()?;
    all.all(|t| t == first).then_some(first).flatten()
}

fn full(shape: &Element, theme: &office_core::drawing::Theme) -> Element {
    let none = Element::new(ns::A, "spPr");
    spelled_out(props(shape).unwrap_or(&none), child(shape, "style"), theme)
}

fn looks_of(shape: &Element, theme: &office_core::drawing::Theme, reader: &Reader) -> Looks {
    let props = full(shape, theme);
    let fills = shape.local == "wsp" && !is_line(shape);
    Looks {
        fill: fills.then(|| fill_in(&props).map_or(Some(FillLook::None), |el| FillLook::read(el, reader))).flatten(),
        line: Some(LineLook::read(props.child(ns::A, "ln").unwrap_or(&Element::new(ns::A, "ln")), reader)),
        effects: Some(props.child(ns::A, "effectLst").map_or_else(EffectsLook::default, |l| EffectsLook::read(l, reader))),
    }
}

/// The theme color for text over a fill, when a shape's text is in its style's own. Not over a picture.
fn ink(fill: &FillLook) -> Option<&'static str> {
    let rgb = |hex: &str| Rgb::parse(hex.trim_start_matches('#').get(..6)?);
    let color = match fill {
        FillLook::None => return Some("dk1"),
        FillLook::Color { hex } => rgb(hex)?,
        FillLook::Gradient(g) => rgb(&g.stops.first()?.1)?,
        FillLook::Pattern { back, .. } => rgb(back)?,
        FillLook::Picture(_) => return None,
    };
    let light = 0.299 * f64::from(color.0) + 0.587 * f64::from(color.1) + 0.114 * f64::from(color.2);
    Some(if light > 150.0 { "dk1" } else { "lt1" })
}

/// Changes how a shape or picture looks, with what isn't its own written out. `None` when it can't be what
/// `patch` says.
fn dress(shape: &mut Element, patch: &LooksPatch, effects: bool, theme: &office_core::drawing::Theme, reader: &Reader) -> Option<()> {
    let was = full(shape, theme);
    let mut new = Vec::new();
    if let Some(fill) = patch.fill.as_ref().filter(|_| shape.local == "wsp" && !is_line(shape)) {
        new.push(fill.write(fill_in(&was), reader)?);
        if let (Some(ink), Some(style)) = (ink(fill), shape.elements_mut().find(|e| e.local == "style")) {
            if let Some(font) = style.child_mut(ns::A, "fontRef") {
                font.children = vec![Node::Element(Element::new(ns::A, "schemeClr").with_attr("", "val", ink))];
            }
        }
    }
    if let Some(patch) = &patch.line {
        let theirs = was.child(ns::A, "ln").cloned().unwrap_or_else(|| Element::new(ns::A, "ln"));
        let own = props(shape).and_then(|p| p.child(ns::A, "ln")).cloned();
        let mut ln = own.unwrap_or_else(|| Element::new(ns::A, "ln"));
        patched(&LineLook::read(&theirs, reader), patch)?.write(&theirs, &mut ln, reader)?;
        new.push(ln);
    }
    if let Some(patch) = patch.effects.as_ref().filter(|_| effects) {
        new.push(effects_after(&was, patch, reader)?);
    }
    if props(shape).is_none() {
        let own = shape.ns.as_deref().unwrap_or(ns::PIC).to_string();
        shape.push(Element::new(&own, "spPr"));
    }
    let props = shape.elements_mut().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr"))?;
    new.into_iter().for_each(|el| props.place(el, SP_PR));
    Some(())
}

fn effects_after(props: &Element, patch: &Value, reader: &Reader) -> Option<Element> {
    let was = props.child(ns::A, "effectLst");
    let look = was.map_or_else(EffectsLook::default, |l| EffectsLook::read(l, reader));
    patched(&look, patch)?.write(was, reader)
}

// ---- wrapping ----

/// The outline text goes around closely, in shares of the drawing (21600 across and down): the shape's own, or
/// the box a picture is in.
fn polygon(content: &Element, (w, h): (f64, f64)) -> Element {
    let own = props(content).and_then(|p| p.child(ns::A, "prstGeom").or(p.child(ns::A, "custGeom")));
    let own = own.filter(|_| preset(content) != Some("rect")).and_then(|g| geometry::of(g, w, h));
    let path = own.and_then(|g| Some(points(&g.paths.first()?.d))).filter(|p| p.len() > 2);
    let points: Vec<(f64, f64)> = path.map_or_else(
        || vec![(0.0, 0.0), (0.0, 21600.0), (21600.0, 21600.0), (21600.0, 0.0)],
        |p| p.into_iter().map(|(x, y)| (x / w.max(1.0) * 21600.0, y / h.max(1.0) * 21600.0)).collect(),
    );
    let mut out = Element::new(ns::WP, "wrapPolygon").with_attr("", "edited", "0");
    for (i, (x, y)) in points.iter().chain(points.first()).enumerate() {
        let point = Element::new(ns::WP, if i == 0 { "start" } else { "lineTo" });
        out.push(point.with_attr("", "x", (x.round() as i64).to_string()).with_attr("", "y", (y.round() as i64).to_string()));
    }
    out
}

/// The points an outline goes through, those of its curves too. Only its first closed part.
fn points(path: &str) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut rest = path;
    while let Some(command) = rest.chars().next() {
        rest = &rest[command.len_utf8()..];
        let end = rest.find(|c: char| c.is_ascii_alphabetic() && c != 'e').unwrap_or(rest.len());
        let numbers: Vec<f64> = rest[..end].split([' ', ',']).filter_map(|n| n.parse().ok()).collect();
        rest = &rest[end..];
        if matches!(command, 'Z' | 'z') || (command == 'M' && !out.is_empty()) {
            break;
        }
        let pairs: Vec<(f64, f64)> = numbers.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect();
        match (command, &pairs[..]) {
            ('C', all) => {
                for c in all.as_chunks::<3>().0 {
                    let from = out.last().copied().unwrap_or_default();
                    for k in 1..=6 {
                        let t = f64::from(k) / 6.0;
                        let u = 1.0 - t;
                        let at = |f: fn(&(f64, f64)) -> f64| {
                            u * u * u * f(&from) + 3.0 * u * u * t * f(&c[0]) + 3.0 * u * t * t * f(&c[1]) + t * t * t * f(&c[2])
                        };
                        out.push((at(|p| p.0), at(|p| p.1)));
                    }
                }
            }
            ('Q', all) => {
                for c in all.as_chunks::<2>().0 {
                    let from = out.last().copied().unwrap_or_default();
                    for k in 1..=6 {
                        let t = f64::from(k) / 6.0;
                        let u = 1.0 - t;
                        let at = |f: fn(&(f64, f64)) -> f64| u * u * f(&from) + 2.0 * u * t * f(&c[0]) + t * t * f(&c[1]);
                        out.push((at(|p| p.0), at(|p| p.1)));
                    }
                }
            }
            ('A', _) => numbers.as_chunks::<7>().0.iter().for_each(|a| arc(a, &mut out)),
            ('M' | 'L', all) => out.extend(all),
            _ => return Vec::new(),
        }
    }
    out
}

/// Adds points along an arc of an ellipse, as an SVG path has it: its radii, turn, which of the two arcs, and end.
fn arc([rx, ry, _, large, sweep, x, y]: &[f64; 7], out: &mut Vec<(f64, f64)>) {
    let from = out.last().copied().unwrap_or_default();
    if *rx <= 0.0 || *ry <= 0.0 || from == (*x, *y) {
        return out.push((*x, *y));
    }
    // On a circle of radius 1, its middle is beside the middle of its ends.
    let (a, b) = ((from.0 / rx, from.1 / ry), (x / rx, y / ry));
    let (dx, dy) = ((b.0 - a.0) / 2.0, (b.1 - a.1) / 2.0);
    let half = dx.hypot(dy);
    let aside = (1.0 - half * half).max(0.0).sqrt() * if (*large != 0.0) == (*sweep != 0.0) { 1.0 } else { -1.0 };
    let middle = (a.0 + dx + aside * dy / half, a.1 + dy - aside * dx / half);
    let angle = |p: (f64, f64)| (p.1 - middle.1).atan2(p.0 - middle.0);
    let (start, mut by) = (angle(a), angle(b) - angle(a));
    let round = std::f64::consts::TAU;
    if *sweep != 0.0 && by <= 0.0 {
        by += round;
    } else if *sweep == 0.0 && by >= 0.0 {
        by -= round;
    }
    let steps = (by.abs() / (round / 24.0)).ceil().clamp(1.0, 24.0) as u32;
    let size = half.max(1.0);
    out.extend((1..=steps).map(|k| {
        let (sin, cos) = (start + by * f64::from(k) / f64::from(steps)).sin_cos();
        ((middle.0 + cos * size) * rx, (middle.1 + sin * size) * ry)
    }));
}

/// The children of an anchor that say where it is and how text goes around it, before and after its size.
const PLACING: [&str; 3] = ["simplePos", "positionH", "positionV"];

fn wraps(e: &Element) -> bool {
    e.in_ns(ns::WP) && e.local.starts_with("wrap")
}

fn wrap_of(drawing: &Element) -> Wrap {
    if drawing.local == "inline" {
        return Wrap::Inline;
    }
    match drawing.elements().find(|e| wraps(e)).map(|e| e.local.as_str()) {
        Some("wrapSquare") => Wrap::Square,
        Some("wrapTight") => Wrap::Tight,
        Some("wrapThrough") => Wrap::Through,
        Some("wrapTopAndBottom") => Wrap::TopAndBottom,
        _ if matches!(drawing.attr("behindDoc"), Some("1" | "true" | "on")) => Wrap::Behind,
        _ => Wrap::InFront,
    }
}

/// How big a drawing is, in pixels.
fn size_of(drawing: &Element) -> (f64, f64) {
    let extent = drawing.child(ns::WP, "extent");
    let size = |k: &str| extent.and_then(|e| e.attr(k)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 9525.0;
    (size("cx"), size("cy"))
}

/// Sets how text goes around an anchored drawing.
fn set_wrapping(anchor: &mut Element, to: Wrap, side: &str) {
    let name = match to {
        Wrap::Square => "wrapSquare",
        Wrap::Tight => "wrapTight",
        Wrap::Through => "wrapThrough",
        Wrap::TopAndBottom => "wrapTopAndBottom",
        _ => "wrapNone",
    };
    let mut wrap = Element::new(ns::WP, name);
    if matches!(to, Wrap::Square | Wrap::Tight | Wrap::Through) {
        wrap.set_attr("", "wrapText", side);
    }
    if matches!(to, Wrap::Tight | Wrap::Through) {
        // One it has already, which can follow what's in a picture, is kept.
        let content = content_at(anchor).and_then(|p| at(anchor, &p));
        let had = anchor.elements().find(|e| wraps(e)).and_then(|w| w.child(ns::WP, "wrapPolygon")).cloned();
        let made = || content.map(|c| polygon(c, size_of(anchor)));
        wrap.children.extend(had.or_else(made).map(Node::Element));
    }
    anchor.set_attr("", "behindDoc", if to == Wrap::Behind { "1" } else { "0" });
    anchor.children.retain(|n| !matches!(n, Node::Element(e) if wraps(e)));
    let before = |n: &Node| matches!(n, Node::Element(e) if e.local != "docPr") || !matches!(n, Node::Element(_));
    let k = anchor.children.iter().take_while(|n| before(n)).count();
    anchor.children.insert(k, Node::Element(wrap));
}

/// A drawing in the text as one that's anchored there, at the start of its paragraph's column.
fn to_anchor(inline: &Element, order: u64) -> Element {
    let mut out = Element { children: Vec::new(), attrs: inline.attrs.clone(), ..Element::new(ns::WP, "anchor") };
    out.prefix.clone_from(&inline.prefix);
    let order = order.to_string();
    let set = [
        ("distT", "0"),
        ("distB", "0"),
        ("distL", "114300"),
        ("distR", "114300"),
        ("simplePos", "0"),
        ("relativeHeight", &order),
        ("behindDoc", "0"),
        ("locked", "0"),
        ("layoutInCell", "1"),
        ("allowOverlap", "1"),
    ];
    set.into_iter().for_each(|(k, v)| out.set_attr("", k, v));
    out.push(Element::new(ns::WP, "simplePos").with_attr("", "x", "0").with_attr("", "y", "0"));
    for (axis, from) in [("positionH", "column"), ("positionV", "paragraph")] {
        let offset = Element::new(ns::WP, "posOffset").with_text("0");
        out.push(Element::new(ns::WP, axis).with_attr("", "relativeFrom", from).with_child(offset));
    }
    out.children.extend(inline.children.iter().cloned());
    out
}

fn to_inline(anchor: &Element) -> Element {
    let mut out = Element { children: Vec::new(), ..Element::new(ns::WP, "inline") };
    out.prefix.clone_from(&anchor.prefix);
    // (What names it is kept.)
    out.attrs = anchor.attrs.iter().filter(|a| a.is_ns_decl() || a.ns.is_some()).cloned().collect();
    ["distT", "distB", "distL", "distR"].into_iter().for_each(|k| out.set_attr("", k, "0"));
    let kept = |n: &&Node| matches!(n, Node::Element(e) if !PLACING.contains(&e.local.as_str()) && !wraps(e) && !matches!(e.local.as_str(), "sizeRelH" | "sizeRelV" | "AlternateContent"));
    out.children = anchor.children.iter().filter(kept).cloned().collect();
    out
}

// ---- new shapes ----

const NAMESPACES: &str = concat!(
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" "#,
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape""#,
);

const BODY: &str = r#"rot="0" vert="horz" wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720""#;

/// A new shape's run, as Word writes one: `None` for a text box.
fn new_shape(kind: Option<&str>, ends: [bool; 2], (w, h): (i64, i64), (id, order): (u32, u64), x: i64) -> Element {
    let geometry = |p: &str| format!(r#"<a:prstGeom prst="{p}"><a:avLst/></a:prstGeom>"#);
    let frame = format!(r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>"#);
    let style = |line: &str, fill: u8, font: &str| {
        format!(
            concat!(
                r#"<wps:style>{}<a:fillRef idx="{}"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef>"#,
                r#"<a:fontRef idx="minor"><a:schemeClr val="{}"/></a:fontRef></wps:style>"#
            ),
            line, fill, font
        )
    };
    let (name, shape) = match kind {
        None => (
            "Text Box",
            format!(
                concat!(
                    r#"<wps:cNvSpPr txBox="1"/><wps:spPr>{frame}{geometry}<a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>"#,
                    r#"<a:ln w="6350"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></wps:spPr>"#,
                    r#"<wps:txbx><w:txbxContent><w:p/></w:txbxContent></wps:txbx><wps:bodyPr {body} anchor="t" anchorCtr="0"><a:spAutoFit/></wps:bodyPr>"#
                ),
                frame = frame,
                geometry = geometry("rect"),
                body = BODY
            ),
        ),
        Some(line) if line == "line" || line.contains("Connector") => {
            let head = |on: bool, end: &str| if on { format!(r#"<a:{end} type="triangle"/>"#) } else { String::new() };
            let heads = head(ends[0], "headEnd") + &head(ends[1], "tailEnd");
            let ln = if heads.is_empty() { heads } else { format!("<a:ln>{heads}</a:ln>") };
            let style = style(r#"<a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef>"#, 0, "tx1");
            ("Connector", format!("<wps:cNvCnPr/><wps:spPr>{frame}{}{ln}</wps:spPr>{style}<wps:bodyPr/>", geometry(line)))
        }
        Some(preset) => {
            let line = r#"<a:lnRef idx="2"><a:schemeClr val="accent1"><a:shade val="50000"/></a:schemeClr></a:lnRef>"#;
            let text = r#"<wps:txbx><w:txbxContent><w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p></w:txbxContent></wps:txbx>"#;
            let body = format!(r#"<wps:bodyPr {BODY} anchor="ctr" anchorCtr="0"><a:noAutofit/></wps:bodyPr>"#);
            let geometry = geometry(preset);
            ("Shape", format!("<wps:cNvSpPr/><wps:spPr>{frame}{geometry}</wps:spPr>{}{text}{body}", style(line, 1, "lt1")))
        }
    };
    // Text goes around a new box, and a shape goes over it, until that's changed.
    let wrap = if kind.is_none() { r#"<wp:wrapSquare wrapText="bothSides"/>"# } else { "<wp:wrapNone/>" };
    office_core::xml::word_markup(&format!(
        concat!(
            r#"<w:r><w:rPr><w:noProof/></w:rPr><mc:AlternateContent {ns}><mc:Choice Requires="wps"><w:drawing>"#,
            r#"<wp:anchor distT="45720" distB="45720" distL="114300" distR="114300" simplePos="0" relativeHeight="{order}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">"#,
            r#"<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>{x}</wp:posOffset></wp:positionH>"#,
            r#"<wp:positionV relativeFrom="paragraph"><wp:posOffset>274320</wp:posOffset></wp:positionV>"#,
            r#"<wp:extent cx="{w}" cy="{h}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}<wp:docPr id="{id}" name="{name} {id}"/><wp:cNvGraphicFramePr/>"#,
            r#"<a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp>{shape}</wps:wsp></a:graphicData></a:graphic>"#,
            r#"</wp:anchor></w:drawing></mc:Choice></mc:AlternateContent></w:r>"#
        ),
        ns = NAMESPACES,
        order = order,
        x = x,
        w = w,
        h = h,
        wrap = wrap,
        id = id,
        name = name,
        shape = shape
    ))
}

fn xfrm_mut(el: &mut Element) -> Option<&mut Element> {
    let own = el.elements_mut().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr" | "xfrm"))?;
    if own.local == "xfrm" {
        Some(own)
    } else {
        own.child_mut(ns::A, "xfrm")
    }
}

/// Sets two of an `a:xfrm`'s measures, to the nearest whole one.
fn measure(xfrm: &mut Element, local: &str, [x, y]: [&str; 2], to: (f64, f64)) {
    let el = xfrm.child_or_insert(ns::A, local);
    el.set_attr("", x, (to.0.round() as i64).to_string());
    el.set_attr("", y, (to.1.round() as i64).to_string());
}

/// Puts the shape at `path` in a group, whose box is `size`, around `center` in that box, `new` in size. A group is
/// as big as what's in it, so it's made to fit again: this says its new box, from the corner of the old one.
fn put_inside(
    group: &mut Element,
    size: (f64, f64),
    mirrored: (bool, bool),
    path: &[usize],
    mut center: (f64, f64),
    mut new: (f64, f64),
) -> Option<[f64; 4]> {
    let (k, rest) = path.split_first()?;
    let (all, flipped) = children(group, size, mirrored);
    let [x, y, w, h, rot] = all.into_iter().find(|c| c.0 == *k)?.2;
    let [ox, oy, sx, sy] = units_of(group, size);
    let Some(Node::Element(child)) = group.children.get_mut(*k) else { return None };
    if !rest.is_empty() {
        let middle = (x + w / 2.0, y + h / 2.0);
        let to = turn(center, middle, -rot);
        let [l, t, nw, nh] = put_inside(child, (w, h), flipped, rest, (to.0 - x, to.1 - y), new)?;
        center = turn((x + l + nw / 2.0, y + t + nh / 2.0), middle, rot);
        new = (nw, nh);
    }
    // From the other side in a group that's flipped.
    let along = |at: f64, long: f64, all: f64, flipped: bool| if flipped { all - at - long } else { at };
    let left = along(center.0 - new.0 / 2.0, new.0, size.0, flipped.0);
    let top = along(center.1 - new.1 / 2.0, new.1, size.1, flipped.1);
    let xfrm = xfrm_mut(child)?;
    measure(xfrm, "off", ["x", "y"], (left / sx + ox, top / sy + oy));
    measure(xfrm, "ext", ["cx", "cy"], (new.0 / sx, new.1 / sy));

    let mut fit = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (_, _, [x, y, w, h, rot]) in children(group, size, mirrored).0 {
        let (sin, cos) = rot.to_radians().sin_cos();
        let (across, down) = ((w * cos).abs() + (h * sin).abs(), (w * sin).abs() + (h * cos).abs());
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        fit[0] = fit[0].min(cx - across / 2.0);
        fit[1] = fit[1].min(cy - down / 2.0);
        fit[2] = fit[2].max(cx + across / 2.0);
        fit[3] = fit[3].max(cy + down / 2.0);
    }
    let [l, t, r, b] = fit;
    let (w, h) = ((r - l).max(1.0), (b - t).max(1.0));
    let whole = [0.0, 0.0, size.0, size.1];
    // A canvas keeps its size.
    let own = xfrm_mut(group).filter(|x| x.child(ns::A, "chExt").is_some());
    let Some(own) = own.filter(|_| [l, t, w, h].iter().zip(whole).any(|(a, b)| (a - b).abs() > 0.5)) else { return Some(whole) };
    measure(own, "chOff", ["x", "y"], (along(l, w, size.0, flipped.0) / sx + ox, along(t, h, size.1, flipped.1) / sy + oy));
    measure(own, "chExt", ["cx", "cy"], (w / sx, h / sy));
    Some([l, t, w, h])
}

/// Text that goes closely around a drawing goes around the outline it has now, unless someone drew their own.
fn follow_outline(drawing: &mut Element) -> Option<()> {
    let around = content_at(drawing).and_then(|p| at(drawing, &p)).map(|c| polygon(c, size_of(drawing)))?;
    let old = drawing.elements_mut().find(|e| wraps(e))?.child_mut(ns::WP, "wrapPolygon")?;
    if matches!(old.attr("edited"), Some("1" | "true" | "on")) {
        return None;
    }
    *old = around;
    Some(())
}

/// In place of which drawing of some markup it is, for one in the text of its boxes.
const IN_BOX: usize = usize::MAX;

/// Calls `f` with each drawing in the text of some markup's boxes, in the version for older Words too.
fn each_in_boxes<F: FnMut(&mut Element)>(el: &mut Element, inside: bool, f: &mut F) {
    let inside = inside || el.local == "txbxContent";
    if inside && el.in_ns(ns::WP) && matches!(el.local.as_str(), "inline" | "anchor") {
        f(el);
    }
    el.elements_mut().for_each(|e| each_in_boxes(e, inside, f));
}

impl WordView {
    /// Makes the change `draft` says, as one change. Says whether it could.
    pub(super) fn save_shape(&mut self, host: &mut dyn Measurer, draft: &ShapeDraft) -> bool {
        self.history.seal();
        self.begin_group();
        let done = match draft {
            ShapeDraft::Wrap { to, side } => self.set_wrap(host, *to, side.as_deref()),
            ShapeDraft::Looks { patch } => self.set_shape_looks(patch),
            ShapeDraft::Insert { preset, square, ends } => self.insert_shape(host, preset.as_deref(), *square, ends.unwrap_or_default()),
            ShapeDraft::Change { preset } => self.change_preset(preset),
            ShapeDraft::Text => self.go_to_text(),
            ShapeDraft::Pick { part } => self.pick_part(*part),
            ShapeDraft::Place { x, y, w, h } => self.place_inside(host, (*x, *y), (*w, *h)),
        };
        self.end_group();
        self.history.seal();
        self.stale = true;
        done.is_some()
    }

    fn drawing_xml(&self, story: StoryId, id: &DrawingId) -> Option<&Element> {
        match pos::para(self.blocks(story), &id.path)?.content.get(id.inline)? {
            Inline::Raw { xml } => Some(xml),
            _ => None,
        }
    }

    fn shape_target(&self) -> Option<Target> {
        if let Some(id) = self.selected_drawing() {
            return Some(Target { story: self.story, id, inside: self.picked_in.clone() });
        }
        let place = &self.open.as_ref()?.place;
        let inside = self.box_inside(place).unwrap_or_default();
        Some(Target { story: place.story, id: place.id.clone(), inside })
    }

    /// The shape, picture or group the controls are for.
    fn target_shape(&self, target: &Target) -> Option<(&Element, &Element)> {
        let xml = self.drawing_xml(target.story, &target.id)?;
        let drawing = at(xml, &places_in(xml).into_iter().nth(target.id.nth)?.at)?;
        let content = at(drawing, &content_at(drawing).filter(|_| drawing.in_ns(ns::WP))?)?;
        Some((drawing, at(content, &target.inside).unwrap_or(content)))
    }

    /// Gives `then` what reads a drawing's colors and pictures.
    fn reading_shapes<T>(&self, story: StoryId, then: impl FnOnce(&Reader, &office_core::drawing::Theme) -> T) -> T {
        let theme = self.theme();
        let part = drawings::story_part(&self.doc, story);
        let media = |id: &str| {
            let (pkg, part) = (self.doc.package.as_ref()?, part.as_ref()?);
            pkg.target(part, pkg.rels_shared(part).ok()?.get(id)?)
        };
        then(&Reader { color: &|c: &Color| c.resolve(&|n| theme.scheme_color(n)), media: &media }, &theme)
    }

    /// The markup of the picture in the text that's selected, as far as it has any.
    fn picture_props(&self) -> Option<Element> {
        let (.., img) = self.selected_image()?;
        let props = img.origin.get().and_then(|o| o.descendant(ns::PIC, "spPr")).cloned();
        Some(Element::new(ns::PIC, "pic").with_child(props.unwrap_or_else(|| Element::new(ns::PIC, "spPr"))))
    }

    /// What's selected, as JSON.
    pub(super) fn shape_info(&self) -> Option<String> {
        let accent = format!("#{}", self.theme().scheme_color("accent1").unwrap_or(Rgb(0x44, 0x72, 0xC4)).hex());
        let info = if let Some(pic) = self.picture_props() {
            let looks = self.reading_shapes(self.story, |reader, theme| looks_of(&pic, theme, reader));
            ShapeInfo { kind: "picture", wrap: Some(Wrap::Inline), side: None, preset: None, empty: false, parts: 0, looks, accent }
        } else {
            let target = self.shape_target()?;
            let (drawing, shape) = self.target_shape(&target)?;
            let mut all = Vec::new();
            leaves(shape, &mut all);
            if all.is_empty() {
                // A chart, a diagram or an equation has only its place.
                let looks = Looks::default();
                let (wrap, side) = (Some(wrap_of(drawing)), side_of(drawing));
                return serde_json::to_string(&ShapeInfo {
                    kind: "other",
                    wrap,
                    side,
                    preset: None,
                    empty: false,
                    parts: 0,
                    looks,
                    accent,
                })
                .ok();
            }
            let group = is_group(shape);
            let looks = self.reading_shapes(target.story, |reader, theme| {
                let looks: Vec<Looks> = all.iter().map(|s| looks_of(s, theme, reader)).collect();
                // A group's effects are its own, and not of what's in it. A canvas has none.
                let list = |p: &Element| p.child(ns::A, "effectLst").map_or_else(EffectsLook::default, |l| EffectsLook::read(l, reader));
                let own = child(shape, "grpSpPr").map(list);
                Looks {
                    fill: alike(looks.iter().zip(&all).filter(|(_, s)| s.local == "wsp" && !is_line(s)).map(|(l, _)| l.fill.clone())),
                    line: alike(looks.iter().map(|l| l.line.clone())),
                    effects: own.or_else(|| alike(looks.iter().map(|l| l.effects.clone()))),
                }
            });
            let line = !group && is_line(shape);
            ShapeInfo {
                kind: if group {
                    "group"
                } else if line {
                    "line"
                } else if shape.local == "pic" {
                    "picture"
                } else {
                    "shape"
                },
                // One in a group goes where the group goes.
                wrap: target.inside.is_empty().then(|| wrap_of(drawing)),
                side: side_of(drawing),
                preset: (!group).then(|| preset(shape)).flatten().map(str::to_string),
                empty: shape.local == "wsp" && !line && !["txbx", "linkedTxbx", "wordArt"].iter().any(|t| child(shape, t).is_some()),
                parts: if group { all.len() } else { 0 },
                looks,
                accent,
            }
        };
        serde_json::to_string(&info).ok()
    }

    /// Changes the markup of the drawing the controls are for. It stays selected, or its text being edited.
    fn change_shape(&mut self, target: &Target, xml: Element) {
        let root = self.blocks_mut(target.story);
        let splice = edit::change_para(root, &target.id.path, |p| p.content[target.id.inline] = Inline::Raw { xml });
        self.record_as(target.story, splice.into_iter().collect(), (self.story, self.sel.clone()), None);
        if self.open.is_some() {
            self.settle_box();
        }
    }

    /// The same for the shape itself, in the version for newer Words.
    fn edit_shape(&mut self, f: impl FnOnce(&Self, &mut Element) -> Option<()>) -> Option<()> {
        let target = self.shape_target()?;
        let mut xml = self.drawing_xml(target.story, &target.id)?.clone();
        let drawing = places_in(&xml).into_iter().nth(target.id.nth)?.at;
        let mut path = drawing.clone();
        path.extend(content_at(at(&xml, &path).filter(|d| d.in_ns(ns::WP))?)?);
        path.extend(&target.inside);
        f(self, at_mut(&mut xml, &path)?)?;
        drop_older(&mut xml, &drawing);
        self.change_shape(&target, xml);
        Some(())
    }

    fn set_shape_looks(&mut self, patch: &LooksPatch) -> Option<()> {
        if let Some(mut pic) = self.picture_props() {
            self.reading_shapes(self.story, |reader, theme| dress(&mut pic, patch, true, theme, reader))?;
            let new = pic.child(ns::PIC, "spPr")?.clone();
            self.change_image(&|img| {
                let mut r = img.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "r"));
                if r.descendant(ns::PIC, "spPr").is_none() {
                    // It waits there until the picture is saved, as a crop does.
                    office_core::formats::docx::object_in_mut(&mut r).push(Element::new(ns::PIC, "spPr"));
                }
                if let Some(props) = super::commands::find_mut(&mut r, ns::PIC, "spPr") {
                    props.clone_from(&new);
                }
                img.origin = Origin::new(r);
            });
            return Some(());
        }
        let story = self.shape_target()?.story;
        let picture = match &patch.fill {
            Some(FillLook::Picture(p)) => {
                let part = drawings::story_part(&self.doc, story)?;
                Some((media_ref(&p.media), self.relate_picture(&part, &p.media)?))
            }
            _ => None,
        };
        self.edit_shape(|view, shape| {
            view.reading_shapes(story, |reader, theme| {
                let own = shape.elements_mut().find(|e| e.local == "grpSpPr");
                let group = own.is_some();
                if let Some((own, effects)) = own.zip(patch.effects.as_ref()) {
                    let list = effects_after(own, effects, reader)?;
                    own.place(list, SP_PR);
                }
                let mut done = Some(());
                each_leaf(shape, &mut |s| done = done.and(dress(s, patch, !group, theme, reader)));
                if let Some((new, id)) = &picture {
                    each_relation(shape, &mut |r| {
                        if r == new {
                            r.clone_from(id);
                        }
                    });
                }
                done
            })
        })
    }

    fn change_preset(&mut self, to: &str) -> Option<()> {
        geometry::preset(to, 100.0, 100.0, &[])?;
        self.edit_shape(|_, shape| {
            if shape.local != "wsp" || is_line(shape) {
                return None;
            }
            let props = shape.elements_mut().find(|e| e.local == "spPr")?;
            props.remove_children(ns::A, "custGeom");
            let geometry = Element::new(ns::A, "prstGeom").with_attr("", "prst", to).with_child(Element::new(ns::A, "avLst"));
            props.place(geometry, SP_PR);
            Some(())
        })?;
        let target = self.shape_target()?;
        if !target.inside.is_empty() {
            return Some(());
        }
        let mut xml = self.drawing_xml(target.story, &target.id)?.clone();
        let place = places_in(&xml).into_iter().nth(target.id.nth)?.at;
        if follow_outline(at_mut(&mut xml, &place)?).is_some() {
            self.change_shape(&target, xml);
        }
        Some(())
    }

    /// Goes to a shape's text, or makes room for some.
    fn go_to_text(&mut self) -> Option<()> {
        if self.open_picked() {
            return Some(());
        }
        self.edit_shape(|_, shape| {
            if shape.local != "wsp" || is_line(shape) || child(shape, "txbx").is_some() {
                return None;
            }
            let own = shape.ns.as_deref()?.to_string();
            let p = office_core::xml::word_markup(r#"<w:txbxContent><w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p></w:txbxContent>"#);
            let k =
                shape.children.iter().position(|n| matches!(n, Node::Element(e) if e.local == "bodyPr")).unwrap_or(shape.children.len());
            shape.children.insert(k, Node::Element(Element::new(&own, "txbx").with_child(p)));
            Some(())
        })?;
        self.open_picked().then_some(())
    }

    /// Picks the `part`th shape in the selected group, or without one the whole.
    fn pick_part(&mut self, part: usize) -> Option<()> {
        let mut target = self.shape_target()?;
        target.inside.clear();
        let (_, group) = self.target_shape(&target)?;
        let mut all = Vec::new();
        leaf_paths(group, &mut Vec::new(), &mut all);
        self.picked_in = all.into_iter().nth(part)?;
        Some(())
    }

    /// Moves and sizes what's picked in a group, which goes on fitting what's in it.
    fn place_inside(&mut self, host: &mut dyn Measurer, (x, y): (f64, f64), (w, h): (f64, f64)) -> Option<()> {
        let target = self.shape_target().filter(|t| !t.inside.is_empty() && self.open.is_none())?;
        let DrawingBox(_, x0, y0, w0, h0, ..) = self.selected_drawing_box(host)?;
        let same = |a: f64, b: f64| (a - b).abs() <= 0.5;
        if [x, y, w, h].iter().any(|v| !v.is_finite()) || same(x, x0) && same(y, y0) && same(w, w0) && same(h, h0) {
            return None;
        }
        // (A line can have no height.)
        let new = (if same(w, w0) { w0 } else { w.max(1.0) }, if same(h, h0) { h0 } else { h.max(1.0) });
        self.picked_in.clear();
        let whole = self.selected_drawing_box(host);
        let from = self.selected_floating().and_then(|id| self.drawn(host, &id)).map(|(_, d)| d.from);
        self.picked_in.clone_from(&target.inside);
        let DrawingBox(_, gx, gy, gw, gh, rot, _) = whole?;

        let mut xml = self.drawing_xml(target.story, &target.id)?.clone();
        let place = places_in(&xml).into_iter().nth(target.id.nth)?.at;
        let drawing = at_mut(&mut xml, &place).filter(|d| d.in_ns(ns::WP))?;
        let content = at_mut(drawing, &content_at(drawing)?)?;
        let middle = (gx + gw / 2.0, gy + gh / 2.0);
        let to = turn((x + new.0 / 2.0, y + new.1 / 2.0), middle, -rot);
        let [l, t, w, h] = put_inside(content, (gw, gh), (false, false), &target.inside, (to.0 - gx, to.1 - gy), new)?;
        let to = turn((gx + l + w / 2.0, gy + t + h / 2.0), middle, rot);
        let (left, top) = (to.0 - w / 2.0, to.1 - h / 2.0);
        let change = Change {
            x: from.filter(|_| (left - gx).abs() > 0.01).map(|f| left - f.0),
            y: from.filter(|_| (top - gy).abs() > 0.01).map(|f| top - f.1),
            size: (w != gw || h != gh).then_some((w, h)),
            ..Change::default()
        };
        change_drawing(drawing, change);
        follow_outline(drawing);
        drop_older(&mut xml, &place);
        self.change_shape(&target, xml);
        Some(())
    }

    /// The relationship from a story's part to a picture, made when there's none. A picture put in since the file was
    /// opened has no part there yet: it gets one that every copy names alike.
    fn relate_picture(&mut self, part: &str, media: &str) -> Option<String> {
        let name = self.picture_part(media)?;
        let new = self.doc.media(media).filter(|m| !matches!(m.data, MediaData::InPackage)).map(|m| m.content_type.clone());
        if let Some(kind) = new {
            let bytes = self.doc.media_bytes(media).ok()?;
            self.put_part(&name, &bytes, &kind);
        }
        let pkg = self.doc.package.as_ref().filter(|p| p.has(&name))?;
        let rels = pkg.rels_shared(part).ok()?;
        if let Some(r) = rels.of_kind(kind::IMAGE).find(|r| pkg.target(part, r).as_deref() == Some(name.as_str())) {
            return Some(r.id.clone());
        }
        let target = office_core::opc::names::relative(part, &name);
        let mut r = Relationship { id: String::new(), rel_type: kind::uri(kind::IMAGE), target, external: false };
        r.id = relation_id(&r);
        let id = r.id.clone();
        self.share_relation(part, &r);
        self.relate(part, r);
        Some(id)
    }

    /// The part a picture beside the text is in, whether that's been made yet or not.
    fn picture_part(&self, media: &str) -> Option<String> {
        match self.doc.media(media).filter(|m| !matches!(m.data, MediaData::InPackage)) {
            Some(new) => {
                let bytes = self.doc.media_bytes(media).ok()?;
                Some(format!("word/media/picture{:x}.{}", sum(&bytes), types::extension_for(&new.content_type)?))
            }
            None => Some(media.to_string()),
        }
    }

    /// The pictures put in since the file was opened that a copy beside the text has in the part `name`.
    pub(super) fn copies_in_text(&self, name: &str) -> Vec<String> {
        let new = self.doc.media.iter().filter(|m| !matches!(m.data, MediaData::InPackage));
        new.filter(|m| self.picture_part(&m.id).as_deref() == Some(name)).map(|m| m.id.clone()).collect()
    }

    /// Whether a drawing in the part `part` is a picture that shows the part `media`.
    fn shows(&self, part: &str, drawing: &Element, media: &str) -> bool {
        let pic = drawings::content(drawing).filter(|c| drawing.in_ns(ns::WP) && c.is(ns::PIC, "pic"));
        pic.and_then(|pic| self.picture_media(part, pic)).is_some_and(|shown| shown == media)
    }

    /// Where the pictures are that show `media` beside the text. For one in the text of a box it's the box, with an
    /// `nth` of [`IN_BOX`].
    pub(super) fn pictures_beside(&self, media: &str) -> Vec<(StoryId, DrawingId)> {
        let Some(name) = self.picture_part(media) else { return Vec::new() };
        let mut out = Vec::new();
        for story in self.stories() {
            let Some(part) = drawings::story_part(&self.doc, story) else { continue };
            for (path, inline) in super::commands::find_inlines(self.blocks(story), &|i| matches!(i, Inline::Raw { .. })) {
                let id = DrawingId { path, inline, nth: 0 };
                let Some(xml) = self.drawing_xml(story, &id) else { continue };
                for (nth, place) in places_in(xml).into_iter().enumerate() {
                    if at(xml, &place.at).is_some_and(|drawing| self.shows(&part, drawing, &name)) {
                        out.push((story, DrawingId { nth, ..id.clone() }));
                    }
                }
                let mut boxed = false;
                if drawings::find(xml, "txbxContent").is_some() {
                    each_in_boxes(&mut xml.clone(), false, &mut |drawing| boxed |= self.shows(&part, drawing, &name));
                }
                if boxed {
                    out.push((story, DrawingId { nth: IN_BOX, ..id }));
                }
            }
        }
        out
    }

    /// Puts the picture `media` in place of `old` in those, and says which part it's in. With `reshape`, each keeps its
    /// width, takes that height over width and loses its crop.
    pub(super) fn swap_beside(&mut self, found: &[(StoryId, DrawingId)], old: &str, media: &str, reshape: Option<f64>) -> Option<String> {
        let was = self.story;
        let old = self.picture_part(old)?;
        for (story, id) in found {
            let part = drawings::story_part(&self.doc, *story)?;
            let relation = self.relate_picture(&part, media)?;
            let swap = |drawing: &mut Element| {
                if let Some(blip) = super::commands::find_mut(drawing, ns::A, "blip") {
                    office_core::formats::dml::show_picture(blip, &relation);
                }
                let Some(ratio) = reshape else { return };
                let (w, _) = size_of(drawing);
                change_drawing(drawing, Change { size: Some((w, (w * ratio).max(1.0))), ..Change::default() });
                if let Some(fill) = super::commands::find_mut(drawing, ns::PIC, "blipFill").filter(|f| f.child(ns::A, "srcRect").is_some())
                {
                    office_core::formats::dml::write_src_rect(fill, [0.0; 4]);
                }
            };
            if id.nth == IN_BOX {
                // The box can be open, and is read again then.
                let mut xml = self.drawing_xml(*story, id)?.clone();
                each_in_boxes(&mut xml, false, &mut |drawing| {
                    if self.shows(&part, drawing, &old) {
                        swap(drawing);
                    }
                });
                self.change_shape(&Target { story: *story, id: id.clone(), inside: Vec::new() }, xml);
                continue;
            }
            self.story = *story;
            self.edit_drawing(id, swap);
            self.story = was;
        }
        self.picture_part(media)
    }

    // ---- wrapping ----

    /// The highest place in the stack of drawings.
    fn top_order(&self) -> u64 {
        // (Where Word starts.)
        let mut top = 251_658_240;
        for story in self.stories() {
            drawings::each_raw_in(self.blocks(story), &mut |xml| drawings::top_order(xml, &mut top));
        }
        (top + 1024).min(u64::from(u32::MAX))
    }

    /// The picture in the text that's selected as markup of its own, its bytes in the file.
    fn picture_markup(&mut self) -> Option<Element> {
        let (path, inline, img) = self.selected_image()?;
        let img = img.clone();
        let part = drawings::story_part(&self.doc, self.story)?;
        let mut pkg = self.doc.package.clone()?;
        let before = pkg.rels(&part).ok()?;
        let of = Block::Paragraph(Paragraph { content: vec![Inline::Image(img.clone())], ..Default::default() });
        let written = write_blocks(&self.doc, &mut pkg, &part, &[of]).ok()?;
        let mut run = written.into_iter().next()?.elements().find(|e| !e.is(ns::W, "pPr"))?.clone();
        drawings::new_ids(&mut run, &mut self.last_drawing_id());
        let blip = super::commands::find_mut(&mut run, ns::A, "blip")?;
        let id = blip.attr_ns(ns::R, "embed")?.to_string();
        if before.get(&id).is_none() {
            blip.set_attr(ns::R, "embed", self.relate_picture(&part, &img.media)?);
        }
        let root = self.blocks_mut(self.story);
        let splice = edit::change_para(root, &path, |p| p.content[inline] = Inline::Raw { xml: run.clone() });
        self.record(splice.into_iter().collect(), None, None);
        self.pick(DrawingId { path, inline, nth: 0 });
        Some(run)
    }

    fn set_wrap(&mut self, host: &mut dyn Measurer, to: Wrap, side: Option<&str>) -> Option<()> {
        // (While its text is edited, it's the box around that.)
        if let Some(open) = self.open.as_ref().filter(|_| self.editing_box()).map(|o| o.place.clone()) {
            let caret = self.sel.clone();
            self.leave_box(true);
            self.picked_in.clear();
            let done = self.set_wrap(host, to, side);
            if self.enter_box(open) {
                self.set_selection(caret);
            }
            return done;
        }
        let picture = self.selected_image().map(|(path, i, _)| (path, i));
        if picture.is_some() && to == Wrap::Inline {
            return Some(());
        }
        self.layout(host);
        let was = match &picture {
            Some((path, i)) => self.object_box(host, path, *i),
            None => self.selected_drawing_box(host).map(|DrawingBox(page, x, y, w, h, ..)| (page, x, y, w, h)),
        };
        if picture.is_some() {
            self.picture_markup()?;
        }
        let id = self.selected_drawing()?;
        let mut xml = self.drawing_xml(self.story, &id)?.clone();
        let place = places_in(&xml).into_iter().nth(id.nth)?;
        let drawing = at(&xml, &place.at).filter(|d| d.in_ns(ns::WP))?.clone();
        let now = wrap_of(&drawing);
        let known = |s: &&str| matches!(*s, "bothSides" | "left" | "right" | "largest");
        let side = side.filter(known).map(str::to_string).or_else(|| side_of(&drawing)).unwrap_or_else(|| "bothSides".into());
        let new = match to {
            Wrap::Inline if now == Wrap::Inline => return Some(()),
            Wrap::Inline => to_inline(&drawing),
            _ => {
                let mut anchor = if now == Wrap::Inline { to_anchor(&drawing, self.top_order()) } else { drawing };
                set_wrapping(&mut anchor, to, &side);
                anchor
            }
        };
        *at_mut(&mut xml, &place.at)? = new;
        drop_older(&mut xml, &place.at);
        if to == Wrap::Inline {
            return self.put_in_text(id, xml);
        }
        let root = self.blocks_mut(self.story);
        let splice = edit::change_para(root, &id.path, |p| p.content[id.inline] = Inline::Raw { xml });
        self.record(splice.into_iter().collect(), None, None);
        self.pick(id);
        if let (Wrap::Inline, Some((page, x, y, w, h))) = (now, was) {
            // Where it was in the text.
            self.place_drawing(host, page, (x, y), (w, h));
        }
        Some(())
    }

    /// Puts a drawing that's in the text now back, a picture as one the text has.
    fn put_in_text(&mut self, id: DrawingId, xml: Element) -> Option<()> {
        let part = drawings::story_part(&self.doc, self.story)?;
        let holder = Element::new(ns::W, "p").with_child(xml.clone());
        let read = read_inlines_in(&mut self.doc, &part, &holder).ok()?;
        let new = match <[Inline; 1]>::try_from(read) {
            Ok([img @ Inline::Image(_)]) => img,
            _ => Inline::Raw { xml },
        };
        let raw = matches!(new, Inline::Raw { .. });
        let root = self.blocks_mut(self.story);
        let splice = edit::change_para(root, &id.path, |p| p.content[id.inline] = new);
        self.record(splice.into_iter().collect(), None, None);
        if raw {
            self.pick(id);
        } else {
            let p = pos::para(self.blocks(self.story), &id.path)?;
            let (from, to) = text::flat(p).spans[id.inline];
            let at = |o| Pos::new(id.path.clone(), o);
            self.set_selection(Selection { anchor: at(from), focus: at(to) });
        }
        Some(())
    }

    // ---- new shapes ----

    fn insert_shape(&mut self, host: &mut dyn Measurer, preset: Option<&str>, square: bool, ends: [bool; 2]) -> Option<()> {
        if self.editing_box() {
            self.leave_box(false);
        }
        if matches!(self.story, StoryId::Note(_)) {
            return None;
        }
        if let Some(preset) = preset {
            geometry::preset(preset, 100.0, 100.0, &[])?;
        }
        self.layout(host);
        let inch = 914_400;
        let (w, h) = match preset {
            None => (5 * inch / 2, inch / 2),
            Some("line" | "straightConnector1") => (2 * inch, 0),
            Some(_) if square => (inch, inch),
            Some(_) => (3 * inch / 2, inch),
        };
        let at = self.sel.end().clone();
        let run = new_shape(preset, ends, (w, h), (self.last_drawing_id() + 1, self.top_order()), 0);
        self.set_selection(Selection::caret(at));
        self.put_inline(Paragraph { content: vec![Inline::Raw { xml: run }], ..Default::default() }, true);
        self.pick_pasted();
        if preset.is_none() {
            self.open_selected();
        }
        Some(())
    }
}

fn side_of(drawing: &Element) -> Option<String> {
    drawing.elements().find(|e| wraps(e))?.attr("wrapText").map(str::to_string)
}
