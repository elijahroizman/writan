//! Pictures, text boxes, shapes and charts on a sheet.

use std::fmt::Write;

use office_legacy::package::Relations;
use office_legacy::xml::escape;

use super::super::book::*;
use super::super::chart::{self, solid, NO_FILL, NO_LINE};
use super::super::place::{Corner, Grid};
use super::formula::Names;
use super::{area_of, repeat};
use crate::odf::{color, emu, percent, points, Element, File, Styles};

/// The most things to draw on one sheet.
const MOST: u32 = 20_000;

struct Writer<'a, 'p> {
    styles: &'a Styles<'a>,
    names: &'a Names,
    file: &'p mut File,
    parts: &'p mut Parts,
    relations: Relations,
    grid: Grid,
    last_id: u32,
}

/// Where something is and how large, in DrawingML's units.
#[derive(Clone, Copy)]
struct Place {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    /// Mirrored across, and down.
    flipped: (bool, bool),
}

pub fn read<'a>(
    s: &mut Sheet,
    table: &'a Element,
    styles: &'a Styles<'a>,
    names: &'a Names,
    file: &mut File,
    digit: f64,
    parts: &mut Parts,
) {
    let grid = Grid::new(s, digit);
    let mut writer = Writer { styles, names, file, parts, relations: Relations::default(), grid, last_id: 0 };
    let mut out = String::new();
    // Those held to the page, then those to cells.
    for shape in table.child("table:shapes").into_iter().flat_map(|l| l.elements()) {
        writer.shape(&mut out, shape, (0, 0), None);
    }
    let mut row = 0u32;
    for (r, _) in super::lines(table, true) {
        if row >= ROWS {
            break;
        }
        let mut col = 0u32;
        for c in r.elements().filter(|c| matches!(c.name.as_str(), "table:table-cell" | "table:covered-table-cell")) {
            if col >= COLS {
                break;
            }
            for shape in c.elements().filter(|e| e.name.starts_with("draw:") || e.name.starts_with("dr3d:")) {
                let corner = writer.grid.at(&Corner { col, x: 0, row, y: 0 });
                writer.shape(&mut out, shape, corner, Some((row, col)));
            }
            col = col.saturating_add(repeat(c, "table:number-columns-repeated"));
        }
        row = row.saturating_add(repeat(r, "table:number-rows-repeated"));
    }
    if !out.is_empty() {
        s.drawing = Some(Linked { xml: out, relations: writer.relations });
    }
}

impl<'a> Writer<'a, '_> {
    fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id + 1
    }

    fn graphic(&self, e: &Element, p: &str) -> Option<&'a str> {
        self.styles.property("graphic", e.attr("draw:style-name").unwrap_or(""), "style:graphic-properties", p)
    }

    fn shape(&mut self, out: &mut String, e: &Element, from: (i64, i64), cell: Option<(u32, u32)>) {
        if self.last_id >= MOST {
            return;
        }
        // Groups are written out: their shapes are where they'd be anyway.
        if e.name == "draw:g" || e.name == "draw:a" {
            for c in e.elements().filter(|c| c.name.starts_with("draw:")) {
                // A group in a group, and so on, is as deep as the file, which has a limit.
                self.shape(out, c, from, cell);
            }
            return;
        }
        let Some(place) = place(e, from) else { return };
        let mut inside = String::new();
        self.content(&mut inside, e, place);
        if inside.is_empty() {
            return;
        }
        let first = self.grid.corner(place.x, place.y);
        // It ends in a cell too, where it changes with those it's over.
        let end = e.attr("table:end-cell-address").and_then(|a| area_of(a, self.names)).filter(|_| cell.is_some());
        let last = match end {
            Some((_, a)) if a.top >= first.row && a.left >= first.col => {
                let at = |name: &str| e.attr(name).and_then(emu).unwrap_or(0).max(0);
                Corner { col: a.left, x: at("table:end-x"), row: a.top, y: at("table:end-y") }
            }
            _ => self.grid.corner(place.x + place.w, place.y + place.h),
        };
        let moves = match (cell, end_is(e)) {
            (None, _) => " editAs=\"absolute\"",
            (_, false) => " editAs=\"oneCell\"",
            _ => "",
        };
        self.grid.anchor(out, moves, &[first, last], &inside);
    }

    fn content(&mut self, out: &mut String, e: &Element, at: Place) {
        let turn = e.attr("draw:transform").and_then(rotated).unwrap_or(0.0);
        let mut xfrm = String::from("<a:xfrm");
        if turn != 0.0 {
            let _ = write!(xfrm, " rot=\"{:.0}\"", (turn.rem_euclid(360.0) * 60_000.0).min(21_599_999.0));
        }
        for (name, on) in [("flipH", at.flipped.0), ("flipV", at.flipped.1)] {
            if on {
                let _ = write!(xfrm, " {name}=\"1\"");
            }
        }
        let _ = write!(xfrm, "><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>", at.x, at.y, at.w, at.h);
        if e.name == "draw:frame" {
            // The best of what the frame has: others stand in for programs that can't show it.
            for c in e.elements() {
                let done = match c.name.as_str() {
                    "draw:object" => self.chart(out, c, e),
                    "draw:image" => self.image(out, c, e, &xfrm),
                    "draw:text-box" => {
                        self.plain(out, e, Some(c), &preset("rect"), &xfrm, true);
                        Some(())
                    }
                    _ => None,
                };
                if done.is_some() {
                    return;
                }
            }
            return;
        }
        let outline = match e.name.as_str() {
            "draw:rect" => preset("rect"),
            "draw:ellipse" | "draw:circle" => preset("ellipse"),
            "draw:line" | "draw:connector" => preset("line"),
            "draw:custom-shape" => custom(e.child("draw:enhanced-geometry").and_then(|g| g.attr("draw:type")).unwrap_or(""), at),
            _ => return,
        };
        self.plain(out, e, Some(e), &outline, &xfrm, false);
    }

    fn name(&mut self, out: &mut String, e: &Element, other: &str) {
        let id = self.next_id();
        let name = e.attr("draw:name").filter(|n| !n.is_empty()).map_or_else(|| format!("{other} {}", id - 1), str::to_string);
        let _ = write!(out, "<xdr:cNvPr id=\"{id}\" name=\"{}\"", escape(&name));
        let words = ["svg:desc", "svg:title"].iter().find_map(|n| e.child(n)).map(|d| d.text()).filter(|t| !t.is_empty());
        if let Some(words) = words {
            let _ = write!(out, " descr=\"{}\"", escape(&words));
        }
        out.push_str("/>");
    }

    fn chart(&mut self, out: &mut String, object: &Element, frame: &Element) -> Option<()> {
        let folder = object.attr("xlink:href")?.trim_start_matches("./").trim_end_matches('/').to_string();
        let part = self.file.part(&format!("{folder}/content.xml"))?;
        let part = crate::odf::xml::parse(&part).ok()?;
        let chart = super::chart::read(&part, self.names)?;
        let target = chart.keep(self.parts);
        let id = self.next_id();
        let name = frame.attr("draw:name").filter(|n| !n.is_empty()).map_or_else(|| format!("Chart {}", id - 1), str::to_string);
        out.push_str(&chart::frame(&mut self.relations, &target, id, &name, ""));
        Some(())
    }

    fn image(&mut self, out: &mut String, image: &Element, frame: &Element, xfrm: &str) -> Option<()> {
        let data = self.file.part(image.attr("xlink:href")?)?;
        let extension = match &data[..] {
            [0x89, b'P', b'N', b'G', ..] => "png",
            [0xFF, 0xD8, ..] => "jpeg",
            [b'G', b'I', b'F', b'8', ..] => "gif",
            [b'B', b'M', ..] => "bmp",
            [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => "tiff",
            [0xD7, 0xCD, 0xC6, 0x9A, ..] => "wmf",
            [1, 0, 0, 0, ..] if data.get(40..44) == Some(b" EMF") => "emf",
            _ => return None,
        };
        let same = image.attr("xlink:href")?.to_string();
        let name = match self.parts.pictures.get(&same) {
            Some(name) => name.clone(),
            None => {
                let name = format!("image{}.{extension}", self.parts.pictures.len() + 1);
                self.parts.package.media(&name, extension, &data).ok()?;
                self.parts.pictures.insert(same, name.clone());
                name
            }
        };
        let id = self.relations.to("image", &format!("../media/{name}"));
        out.push_str("<xdr:pic><xdr:nvPicPr>");
        self.name(out, frame, "Picture");
        let _ = write!(
            out,
            "<xdr:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=\"{id}\"/>\
             <a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr>{xfrm}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>"
        );
        Some(())
    }

    /// A shape with its fill, its line and its text, or a text box.
    fn plain(&mut self, out: &mut String, e: &Element, words: Option<&Element>, outline: &str, xfrm: &str, is_box: bool) {
        out.push_str("<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr>");
        self.name(out, e, if is_box { "Text Box" } else { "Shape" });
        let _ = write!(out, "<xdr:cNvSpPr{}/></xdr:nvSpPr><xdr:spPr>{xfrm}{outline}", if is_box { " txBox=\"1\"" } else { "" });
        let is_line = ["\"line\"", "Connector"].iter().any(|n| outline.contains(n));
        if !is_line {
            out.push_str(&fill(&|p| self.graphic(e, p)).unwrap_or_else(|| if is_box { NO_FILL.into() } else { solid([0x72, 0x9F, 0xCF]) }));
        }
        let mut edge =
            line(&|p| self.graphic(e, p))
                .unwrap_or_else(|| if is_box { NO_LINE.into() } else { chart::line(9525, [0x34, 0x65, 0xA4], "") });
        for (end, tag) in [("draw:marker-start", "headEnd"), ("draw:marker-end", "tailEnd")] {
            if is_line && edge != NO_LINE && self.graphic(e, end).is_some_and(|m| !m.is_empty()) {
                edge.insert_str(edge.len() - "</a:ln>".len(), &format!("<a:{tag} type=\"triangle\"/>"));
            }
        }
        out.push_str(&edge);
        out.push_str("</xdr:spPr>");
        let paragraphs: Vec<&Element> =
            words.into_iter().flat_map(|w| w.elements()).filter(|p| matches!(p.name.as_str(), "text:p" | "text:h")).collect();
        if paragraphs.iter().any(|p| !p.text().trim().is_empty()) {
            let anchor = match self.graphic(e, "draw:textarea-vertical-align") {
                Some("middle") => "ctr",
                Some("bottom") => "b",
                _ => "t",
            };
            let _ = write!(out, "<xdr:txBody><a:bodyPr wrap=\"square\" anchor=\"{anchor}\"/><a:lstStyle/>");
            for p in paragraphs {
                self.paragraph(out, p, e);
            }
            out.push_str("</xdr:txBody>");
        }
        out.push_str("</xdr:sp>");
    }

    fn paragraph(&self, out: &mut String, p: &Element, shape: &Element) {
        let own = p.attr("text:style-name").unwrap_or("");
        let base = shape.attr("draw:style-name").unwrap_or("");
        let align = self
            .styles
            .chain("paragraph", own)
            .into_iter()
            .chain(self.styles.chain("graphic", base))
            .find_map(|s| s.child("style:paragraph-properties")?.attr("fo:text-align"));
        let align = match align {
            Some("center") => "ctr",
            Some("end" | "right") => "r",
            Some("justify") => "just",
            _ => "l",
        };
        let _ = write!(out, "<a:p><a:pPr algn=\"{align}\"/>");
        let mut words = super::Words::default();
        words.paragraph(p, None);
        for (text, style) in &words.pieces {
            let spans = style.map(|s| self.styles.chain("text", s)).unwrap_or_default();
            let all: Vec<&Element> =
                spans.into_iter().chain(self.styles.chain("paragraph", own)).chain(self.styles.chain("graphic", base)).collect();
            let get = |p: &str| all.iter().find_map(|s| s.child("style:text-properties")?.attr(p));
            for (n, line) in text.split('\n').enumerate() {
                if n > 0 {
                    out.push_str("<a:br/>");
                }
                if line.is_empty() {
                    continue;
                }
                let size = get("fo:font-size").and_then(points).unwrap_or(10.0);
                let bold = get("fo:font-weight").is_some_and(|w| w == "bold" || w.parse::<u32>().is_ok_and(|w| w >= 600));
                let italic = get("fo:font-style").is_some_and(|s| s != "normal");
                let _ = write!(
                    out,
                    "<a:r><a:rPr lang=\"en-US\" sz=\"{}\" b=\"{}\" i=\"{}\">{}</a:rPr><a:t>{}</a:t></a:r>",
                    (size * 100.0).round().clamp(100.0, 400_000.0),
                    bold as u8,
                    italic as u8,
                    get("fo:color").and_then(color).map(solid).unwrap_or_default(),
                    escape(line)
                );
            }
        }
        out.push_str("</a:p>");
    }
}

fn end_is(e: &Element) -> bool {
    e.attr("table:end-cell-address").is_some()
}

/// Where a shape is. Lines have their two ends, and shapes that were turned say so in one attribute.
fn place(e: &Element, from: (i64, i64)) -> Option<Place> {
    let get = |name: &str| e.attr(name).and_then(emu);
    let fit = |v: i64| v.clamp(-(1 << 40), 1 << 40);
    if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (get("svg:x1"), get("svg:y1"), get("svg:x2"), get("svg:y2")) {
        let (x, y) = (fit(x1.min(x2)), fit(y1.min(y2)));
        return Some(Place { x: from.0 + x, y: from.1 + y, w: fit((x1 - x2).abs()), h: fit((y1 - y2).abs()), flipped: (x1 > x2, y1 > y2) });
    }
    let mirrored = |name: &str| e.child("draw:enhanced-geometry").and_then(|g| g.attr(name)) == Some("true");
    let flipped = (mirrored("draw:mirror-horizontal"), mirrored("draw:mirror-vertical"));
    let (w, h) = (fit(get("svg:width")?.max(0)), fit(get("svg:height").unwrap_or(0).max(0)));
    let (mut x, mut y) = (get("svg:x").unwrap_or(0), get("svg:y").unwrap_or(0));
    if let Some(t) = e.attr("draw:transform") {
        let moved = t.split("translate").nth(1).and_then(|t| t.split(['(', ')']).nth(1)).unwrap_or("");
        let mut list = moved.split([' ', ',']).filter(|p| !p.is_empty()).filter_map(emu);
        let (dx, dy) = (list.next().unwrap_or(0) as f64, list.next().unwrap_or(0) as f64);
        // It's turned about its own corner, and DrawingML's about its middle.
        let turn = rotated(t).unwrap_or(0.0).to_radians();
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        x = (dx + cx * turn.cos() - cy * turn.sin() - cx) as i64;
        y = (dy + cx * turn.sin() + cy * turn.cos() - cy) as i64;
    }
    Some(Place { x: (from.0 + fit(x)).max(0), y: (from.1 + fit(y)).max(0), w, h, flipped })
}

/// How far `rotate (0.5)` turns, in degrees to the right.
fn rotated(transform: &str) -> Option<f64> {
    let n: f64 = transform.split("rotate").nth(1)?.split(['(', ')']).nth(1)?.trim().parse().ok()?;
    Some(-n.to_degrees()).filter(|v| v.is_finite())
}

fn preset(name: &str) -> String {
    format!("<a:prstGeom prst=\"{name}\"><a:avLst/></a:prstGeom>")
}

/// Shapes other programs' files brought with DrawingML's own names.
const NAMED: &str =
    " line straightConnector1 bentConnector2 bentConnector3 bentConnector4 bentConnector5 curvedConnector2 curvedConnector3 \
     curvedConnector4 curvedConnector5 rect roundRect ellipse triangle rtTriangle diamond parallelogram trapezoid pentagon hexagon octagon \
     plus donut chevron homePlate rightArrow leftArrow upArrow downArrow leftRightArrow upDownArrow bentArrow uturnArrow notchedRightArrow \
     stripedRightArrow star4 star5 star6 star8 star12 star16 star24 star32 heart sun moon cloud lightningBolt wedgeRectCallout \
     wedgeRoundRectCallout wedgeEllipseCallout cloudCallout borderCallout1 leftBrace rightBrace leftBracket rightBracket bracePair \
     bracketPair round1Rect round2SameRect snip1Rect snip2SameRect frame bevel can cube arc blockArc wave ribbon ribbon2 flowChartProcess \
     flowChartDecision flowChartTerminator flowChartDocument flowChartInputOutput flowChartConnector ";

/// A custom shape's outline: one of DrawingML's, or a box where there's none like it.
fn custom(kind: &str, at: Place) -> String {
    if let Some(n) = kind.strip_prefix("mso-spt").and_then(|n| n.parse::<u16>().ok()).filter(|n| *n > 0) {
        return office_legacy::geometry::geometry(n, &Default::default(), at.w as f64, at.h as f64);
    }
    if let Some(name) = kind.strip_prefix("ooxml-") {
        return preset(if NAMED.contains(&format!(" {name} ")) { name } else { "rect" });
    }
    preset(match kind {
        "ellipse" => "ellipse",
        "round-rectangle" => "roundRect",
        "isosceles-triangle" => "triangle",
        "right-triangle" => "rtTriangle",
        "diamond" => "diamond",
        "parallelogram" => "parallelogram",
        "trapezoid" => "trapezoid",
        "pentagon" => "pentagon",
        "hexagon" => "hexagon",
        "octagon" => "octagon",
        "cross" => "plus",
        "can" => "can",
        "cube" => "cube",
        "ring" => "donut",
        "right-arrow" => "rightArrow",
        "left-arrow" => "leftArrow",
        "up-arrow" => "upArrow",
        "down-arrow" => "downArrow",
        "left-right-arrow" => "leftRightArrow",
        "up-down-arrow" => "upDownArrow",
        "chevron" => "chevron",
        "pentagon-right" => "homePlate",
        "star5" => "star5",
        "star8" => "star8",
        "star24" => "star24",
        "smiley" => "smileyFace",
        "heart" => "heart",
        "sun" => "sun",
        "moon" => "moon",
        "cloud" => "cloud",
        "lightning" => "lightningBolt",
        "rectangular-callout" => "wedgeRectCallout",
        "round-rectangular-callout" => "wedgeRoundRectCallout",
        "round-callout" => "wedgeEllipseCallout",
        "cloud-callout" => "cloudCallout",
        "flowchart-process" => "flowChartProcess",
        "flowchart-decision" => "flowChartDecision",
        "flowchart-terminator" => "flowChartTerminator",
        "flowchart-document" => "flowChartDocument",
        "flowchart-data" => "flowChartInputOutput",
        _ => "rect",
    })
}

/// A fill from a style's properties. `None` when it says nothing.
pub fn fill<'a>(get: &dyn Fn(&str) -> Option<&'a str>) -> Option<String> {
    let paint = get("draw:fill-color").and_then(color);
    Some(match (get("draw:fill")?, paint) {
        ("none", _) => NO_FILL.into(),
        (_, Some([r, g, b])) => match get("draw:opacity").and_then(percent).filter(|p| *p < 100.0) {
            Some(p) => format!(
                "<a:solidFill><a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"><a:alpha val=\"{:.0}\"/></a:srgbClr></a:solidFill>",
                p.max(0.0) * 1000.0
            ),
            None => solid([r, g, b]),
        },
        _ => return None,
    })
}

pub fn line<'a>(get: &dyn Fn(&str) -> Option<&'a str>) -> Option<String> {
    let kind = get("draw:stroke")?;
    if kind == "none" {
        return Some(NO_LINE.into());
    }
    let width = get("svg:stroke-width").and_then(emu).unwrap_or(0).clamp(0, 20_000_000) as u32;
    let paint = get("svg:stroke-color").and_then(color).unwrap_or_default();
    Some(chart::line(width.max(3175), paint, if kind == "dash" { "dash" } else { "" }))
}
