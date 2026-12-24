//! Form controls, as shapes: a check box is a square, a tick and its text. What a control is, its
//! state and its text come from the legacy drawing (`v:shape`), which every version of Excel saves.
//! They show as the file has them, and can't be used.

use office_core::formats::xlsx::drawings::{VML, VML_EXCEL};
use office_core::model::{parse_ref, CellRef, Document, Range};
use office_core::xml::{ns, Element, Node};
use office_engine::para::Ctx;

const EMU_PX: f64 = 9525.0;
/// The size of a check box's square and a radio button's circle, and where the text beside it starts.
const BOX: f64 = 12.0;
const BESIDE: f64 = 17.0;
/// How wide a list's button is, and a scroll bar's.
pub(super) const BUTTON: f64 = 16.0;
const LINE: &str = "7F7F7F";
const FACE: &str = "F0F0F0";

fn p(local: &str) -> Element {
    Element::new(ns::P, local)
}

fn a(local: &str) -> Element {
    Element::new(ns::A, local)
}

fn emu(px: f64) -> String {
    ((px * EMU_PX).round() as i64).to_string()
}

pub(super) type Rect = (f64, f64, f64, f64);

/// The shapes a control is made of.
pub(super) struct Parts(pub Vec<Element>);

impl Parts {
    fn add(&mut self, (x, y, w, h): Rect, outline: Element, fill: Option<&str>, line: Option<&str>, text: Option<Element>) {
        let paint = |c: Option<&str>| match c {
            Some(c) => a("solidFill").with_child(a("srgbClr").with_attr("", "val", c)),
            None => a("noFill"),
        };
        let xfrm = a("xfrm")
            .with_child(a("off").with_attr("", "x", emu(x)).with_attr("", "y", emu(y)))
            .with_child(a("ext").with_attr("", "cx", emu(w.max(0.0))).with_attr("", "cy", emu(h.max(0.0))));
        let props = p("spPr")
            .with_child(xfrm)
            .with_child(outline)
            .with_child(paint(fill))
            .with_child(a("ln").with_attr("", "w", emu(1.0)).with_child(paint(line)));
        let name = p("nvSpPr")
            .with_child(p("cNvPr").with_attr("", "id", "1").with_attr("", "name", ""))
            .with_child(p("cNvSpPr"))
            .with_child(p("nvPr"));
        let mut shape = p("sp").with_child(name).with_child(props);
        shape.children.extend(text.map(Node::Element));
        self.0.push(shape);
    }

    pub fn preset(&mut self, at: Rect, name: &str, fill: Option<&str>, line: Option<&str>) {
        self.add(at, preset(name), fill, line, None);
    }

    pub fn text(&mut self, at: Rect, text: Element) {
        self.add(at, preset("rect"), None, None, Some(text));
    }

    /// Lines from point to point, `Z` closing none.
    fn path(&mut self, (w, h): (f64, f64), at: Rect, points: &[(f64, f64)], line: &str) {
        let mut path = a("path").with_attr("", "w", emu(w)).with_attr("", "h", emu(h)).with_attr("", "fill", "none");
        for (i, (x, y)) in points.iter().enumerate() {
            let pt = a("pt").with_attr("", "x", emu(*x)).with_attr("", "y", emu(*y));
            path.push(a(if i == 0 { "moveTo" } else { "lnTo" }).with_child(pt));
        }
        self.add(at, a("custGeom").with_child(a("pathLst").with_child(path)), None, Some(line), None);
    }

    /// A button with an arrow on it: up (0), right (1), down (2) or left (3).
    fn arrow(&mut self, (x, y, w, h): Rect, turns: usize) {
        self.preset((x, y, w, h), "rect", Some(FACE), Some("ADADAD"));
        self.pointer((x + w / 2.0, y + h / 2.0), w.min(h) * 0.5, turns, "404040");
    }

    /// An arrow by itself, this long, about its middle.
    pub fn pointer(&mut self, (x, y): (f64, f64), long: f64, turns: usize, color: &str) {
        self.preset((x - long / 2.0, y - long / 4.0, long, long / 2.0), "triangle", Some(color), None);
        let turned = self.0.last_mut().and_then(|s| s.child_mut(ns::P, "spPr")).and_then(|s| s.child_mut(ns::A, "xfrm"));
        if let Some(xfrm) = turned {
            xfrm.set_attr("", "rot", (turns * 90 * 60_000).to_string());
        }
    }
}

fn preset(name: &str) -> Element {
    a("prstGeom").with_attr("", "prst", name).with_child(a("avLst"))
}

/// How a control's letters look.
#[derive(Clone)]
pub(super) struct Font {
    pub face: String,
    /// Points.
    pub size: f64,
    pub color: String,
    pub bold: bool,
    pub italic: bool,
}

impl Font {
    fn props(&self, local: &str) -> Element {
        let mut el = a(local).with_attr("", "sz", ((self.size * 100.0).round() as i64).to_string());
        for (on, name) in [(self.bold, "b"), (self.italic, "i")] {
            if on {
                el.set_attr("", name, "1");
            }
        }
        el.with_child(a("solidFill").with_child(a("srgbClr").with_attr("", "val", &*self.color))).with_child(a("latin").with_attr(
            "",
            "typeface",
            &*self.face,
        ))
    }
}

/// What a control says: its paragraphs' runs. A line of the markup isn't a line of the text.
fn caption(textbox: Option<&Element>) -> (Vec<Vec<(String, Font)>>, Font) {
    fn visit(el: &Element, font: &Font, out: &mut Vec<Vec<(String, Font)>>, first: &mut Option<Font>) {
        for n in &el.children {
            match n {
                Node::Text(t) | Node::CData(t) => {
                    let mut text = t.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
                    let line = out.last_mut().expect("there's always a line");
                    if t.starts_with(|c: char| c.is_ascii_whitespace()) && !line.is_empty() && !text.is_empty() {
                        text.insert(0, ' ');
                    }
                    if !text.is_empty() {
                        first.get_or_insert_with(|| font.clone());
                        line.push((text, font.clone()));
                    }
                }
                Node::Element(e) => {
                    let mut font = font.clone();
                    match e.local.as_str() {
                        "br" => out.push(Vec::new()),
                        "b" | "strong" => font.bold = true,
                        "i" | "em" => font.italic = true,
                        "font" => {
                            if let Some(face) = e.attr("face") {
                                font.face = face.to_string();
                            }
                            // Twentieths of a point.
                            if let Some(size) = e.attr("size").and_then(|s| s.parse::<f64>().ok()).filter(|s| (20.0..=8000.0).contains(s)) {
                                font.size = size / 20.0;
                            }
                            if let Some(color) = e.attr("color").and_then(hex) {
                                font.color = color;
                            }
                        }
                        _ => {}
                    }
                    visit(e, &font, out, first);
                }
                _ => {}
            }
        }
    }
    let plain = Font { face: "Segoe UI".into(), size: 8.0, color: "000000".into(), bold: false, italic: false };
    let (mut out, mut first) = (vec![Vec::new()], None);
    if let Some(textbox) = textbox {
        visit(textbox, &plain, &mut out, &mut first);
    }
    (out, first.unwrap_or(plain))
}

/// `#ff0000`, or `#ff0000 [10]` with its place in the palette.
fn hex(color: &str) -> Option<String> {
    let c = color.trim().strip_prefix('#')?.split(' ').next()?;
    (c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit())).then(|| c.to_ascii_uppercase())
}

/// Text for a shape: `align` is `l`, `ctr` or `r`, `anchor` is `t`, `ctr` or `b`, and `left` is its inset.
pub(super) fn body(lines: &[Vec<(String, Font)>], font: &Font, align: &str, anchor: &str, left: f64) -> Element {
    let mut out = p("txBody").with_child(
        a("bodyPr")
            .with_attr("", "wrap", "square")
            .with_attr("", "lIns", emu(left))
            .with_attr("", "tIns", emu(1.0))
            .with_attr("", "rIns", emu(1.0))
            .with_attr("", "bIns", emu(1.0))
            .with_attr("", "anchor", anchor),
    );
    for line in lines {
        let mut para = a("p").with_child(a("pPr").with_attr("", "algn", align));
        for (text, font) in line {
            para.push(a("r").with_child(font.props("rPr")).with_child(a("t").with_text(text.as_str())));
        }
        out.push(para.with_child(font.props("endParaRPr")));
    }
    out
}

/// The cells a list shows (`$K$4:$K$8`), as they show, at most `limit`.
fn list(doc: &Document, sheet: usize, formula: &str, limit: usize) -> Vec<String> {
    let formula = formula.trim().trim_start_matches('=');
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return Vec::new() };
    let named = parse_ref(formula).and_then(|(name, r)| Some((sheets.iter().position(|s| s.name.eq_ignore_ascii_case(&name))?, r)));
    let Some((sheet, range)) = named.or_else(|| Some((sheet, Range::parse(&formula.replace('$', ""))?))) else { return Vec::new() };
    let rows = (range.start.row..=range.end.row).take(limit);
    rows.map(|row| crate::display(doc, sheet, CellRef::new(row, range.start.col))).collect()
}

/// The control `shape` as a slide's group, `w` by `h` pixels.
pub(super) fn shape(doc: &Document, ctx: &mut Ctx, sheet: usize, shape: &Element, (w, h): (f64, f64)) -> Element {
    let data = shape.child(VML_EXCEL, "ClientData");
    let get = |name: &str| data.and_then(|d| d.child(VML_EXCEL, name)).map(|e| e.text().trim().to_string());
    let number = |name: &str| get(name).and_then(|v| v.parse::<f64>().ok());
    let kind = data.and_then(|d| d.attr("ObjectType")).unwrap_or_default();
    let (lines, font) = caption(shape.child(VML, "textbox"));
    let side = |v: Option<String>, usual: &'static str| match v.as_deref() {
        Some("Center") => "ctr",
        Some("Right" | "Bottom") => {
            if matches!(usual, "l") {
                "r"
            } else {
                "b"
            }
        }
        _ => usual,
    };
    let (align, vertical) = (get("TextHAlign"), get("TextVAlign"));
    let checked = number("Checked").unwrap_or(0.0);
    let mut parts = Parts(Vec::new());
    let own_fill = shape.attr("fillcolor").and_then(hex).filter(|_| !matches!(shape.attr("filled"), Some("f" | "false")));
    if matches!(kind, "Checkbox" | "Radio" | "Label" | "GBox") && own_fill.is_some() {
        parts.preset((0.0, 0.0, w, h), "rect", own_fill.as_deref(), None);
    }
    match kind {
        "Checkbox" | "Radio" => {
            let anchor = side(vertical, "ctr");
            let y = match anchor {
                "t" => 2.0,
                "b" => h - BOX - 2.0,
                _ => ((h - BOX) / 2.0).round(),
            };
            let at = (2.0, y, BOX, BOX);
            if kind == "Radio" {
                parts.preset(at, "ellipse", Some("FFFFFF"), Some(LINE));
                if checked != 0.0 {
                    parts.preset((5.0, y + 3.0, BOX - 6.0, BOX - 6.0), "ellipse", Some("000000"), None);
                }
            } else {
                // 2 is neither: some of what it's for is on.
                parts.preset(at, "rect", Some(if checked == 2.0 { "BFBFBF" } else { "FFFFFF" }), Some(LINE));
                if checked == 1.0 {
                    // Twice, for a line that's thick enough.
                    for down in [0.0, 1.0] {
                        parts.path((BOX, BOX), at, &[(2.5, 5.0 + down), (5.0, 7.5 + down), (9.5, 2.5 + down)], "000000");
                    }
                }
            }
            parts.text((0.0, 0.0, w, h), body(&lines, &font, side(align, "l"), anchor, BESIDE));
        }
        "Button" => {
            parts.preset((0.5, 0.5, w - 1.0, h - 1.0), "rect", Some(FACE), Some("ADADAD"));
            let align = if align.is_none() { "ctr" } else { side(align, "l") };
            parts.text((0.0, 0.0, w, h), body(&lines, &font, align, if vertical.is_none() { "ctr" } else { side(vertical, "t") }, 2.0));
        }
        "Label" => parts.text((0.0, 0.0, w, h), body(&lines, &font, side(align, "l"), side(vertical, "t"), 2.0)),
        "GBox" => {
            // Its line stops for its title.
            let title: String = lines.iter().flatten().map(|(t, _)| t.as_str()).collect();
            let mut format = crate::CellFormat::default();
            (format.font.name, format.font.size, format.font.bold) = (Some(font.face.clone()), Some(font.size), font.bold);
            let style = super::style_of(doc, ctx.styles, ctx.measure, &format);
            let end = if title.is_empty() { 8.0 } else { (ctx.text_width(style, &title) + 12.0).min(w - 2.0) };
            let top = (font.size * 0.8).round() + 0.5;
            let points = [(end, top), (w - 0.5, top), (w - 0.5, h - 0.5), (0.5, h - 0.5), (0.5, top), (8.0, top)];
            parts.path((w, h), (0.0, 0.0, w, h), &points, "BFBFBF");
            // With room for what a line needs over its letters' width.
            parts.text((8.0, 0.0, w - 8.0, top * 2.0 + 4.0), body(&lines[..1], &font, "l", "t", 2.0));
        }
        "Edit" => {
            parts.preset((0.5, 0.5, w - 1.0, h - 1.0), "rect", Some("FFFFFF"), Some(LINE));
            parts.text((0.0, 0.0, w, h), body(&lines, &font, side(align, "l"), side(vertical, "t"), 3.0));
        }
        "Drop" | "List" => {
            parts.preset((0.5, 0.5, w - 1.0, h - 1.0), "rect", Some("FFFFFF"), Some(LINE));
            let row = (font.size * 96.0 / 72.0 * 1.3).round();
            let shown = if kind == "List" { ((h - 2.0) / row).floor().clamp(0.0, 1000.0) as usize } else { 1 };
            let chosen = number("Sel").map_or(0, |n| n.max(0.0) as usize);
            let from = if kind == "List" { number("Val").map_or(0, |n| n.max(0.0) as usize) } else { chosen.saturating_sub(1) };
            let source = get("FmlaRange").unwrap_or_default();
            let mut items = list(doc, sheet, &source, from.saturating_add(shown).min(10_000));
            let items = items.split_off(from.min(items.len()));
            let line = |text: String| [vec![(text, font.clone())]];
            for (i, text) in items.into_iter().enumerate() {
                if kind == "Drop" {
                    if chosen > 0 {
                        parts.text((0.0, 0.0, w - BUTTON, h), body(&line(text), &font, "l", "ctr", 3.0));
                    }
                    continue;
                }
                let at = (1.0, 1.0 + i as f64 * row, w - BUTTON - 2.0, row);
                if from + i + 1 == chosen {
                    parts.preset(at, "rect", Some("CCE4F7"), None);
                }
                parts.text(at, body(&line(text), &font, "l", "ctr", 2.0));
            }
            if kind == "Drop" {
                parts.arrow((w - BUTTON - 0.5, 0.5, BUTTON, h - 1.0), 2);
            } else {
                bar(&mut parts, (w - BUTTON - 0.5, 0.5, BUTTON, h - 1.0), None);
            }
        }
        "Spin" => {
            let across = data.is_some_and(|d| d.child(VML_EXCEL, "Horiz").is_some());
            if across {
                parts.arrow((0.5, 0.5, w / 2.0 - 0.5, h - 1.0), 3);
                parts.arrow((w / 2.0, 0.5, w / 2.0 - 0.5, h - 1.0), 1);
            } else {
                parts.arrow((0.5, 0.5, w - 1.0, h / 2.0 - 0.5), 0);
                parts.arrow((0.5, h / 2.0, w - 1.0, h / 2.0 - 0.5), 2);
            }
        }
        "Scroll" => {
            let (min, max) = (number("Min").unwrap_or(0.0), number("Max").unwrap_or(100.0));
            let at = if max > min { ((number("Val").unwrap_or(min) - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
            bar(&mut parts, (0.5, 0.5, w - 1.0, h - 1.0), Some(at));
        }
        _ => {}
    }
    group(parts, (w, h))
}

/// The shapes as one, `w` by `h` pixels.
pub(super) fn group(parts: Parts, (w, h): (f64, f64)) -> Element {
    let xfrm = a("xfrm")
        .with_child(a("chOff").with_attr("", "x", "0").with_attr("", "y", "0"))
        .with_child(a("chExt").with_attr("", "cx", emu(w)).with_attr("", "cy", emu(h)));
    let name = p("nvGrpSpPr")
        .with_child(p("cNvPr").with_attr("", "id", "1").with_attr("", "name", ""))
        .with_child(p("cNvGrpSpPr"))
        .with_child(p("nvPr"));
    let mut group = p("grpSp").with_child(name).with_child(p("grpSpPr").with_child(xfrm));
    group.children.extend(parts.0.into_iter().map(Node::Element));
    group
}

/// A scroll bar along the longer side of its box, with its handle this far along if it has one.
pub(super) fn bar(parts: &mut Parts, (x, y, w, h): Rect, at: Option<f64>) {
    parts.preset((x, y, w, h), "rect", Some("E6E6E6"), None);
    let across = w > h;
    let (long, wide) = if across { (w, h) } else { (h, w) };
    let button = wide.min(long / 2.0);
    let along = |from: f64, len: f64| if across { (x + from, y, len, h) } else { (x, y + from, w, len) };
    parts.arrow(along(0.0, button), if across { 3 } else { 0 });
    parts.arrow(along(long - button, button), if across { 1 } else { 2 });
    let room = long - 2.0 * button;
    if let Some(at) = at.filter(|_| room > button * 1.5) {
        parts.preset(along(button + (room - button) * at, button), "rect", Some("CDCDCD"), Some("ADADAD"));
    }
}
