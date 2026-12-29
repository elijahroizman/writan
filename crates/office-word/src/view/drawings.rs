//! Drawings: pictures placed on the page rather than in the text (`wp:anchor`), and text boxes and
//! shapes in either place, in the body, headers and footers and table cells. A floating one is
//! drawn with the page its anchor is on. Their markup stays as it is in the file, and their text
//! can't be edited here.
//!
//! A shape's outline and fill are drawn by the code that draws a slide's, its text by the code
//! that lays out Word's paragraphs.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use office_core::drawing::{Fill, Rgb, Rgba, Xfrm};
use office_core::formats::docx::{read_blocks_to_show, val};
use office_core::formats::{diagram, dml};
use office_core::model::{Block, Document, Inline, Paragraph, RunProps};
use office_core::sort::sort_by;
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use office_engine::display::{self, Item};
use office_engine::flow::{self, BlockBox, FlowLayout, ParaBox};
use office_engine::para::{x_in_line, Band, Ctx, Float, FragKind};
use office_engine::pos::Path;
use office_engine::style::TextStyle;
use office_engine::{pos, text};
use office_slides::view::{Boxed, Graphics, ShapeArt, ShapeText};

use super::box_text::{TextArea, Turn};
use super::drawing_edit::DrawingId;
use super::extras::Extras;
use super::floats::PageRoom;
use super::on_demand::placeholder;
use super::resolve::{emu_px, PageFields, SpecCache, WordResolver};
use super::{diagram_item, on_demand, vml, Page, PagePart, StoryId};
use crate::sections::Section;
use crate::{list_of, word};

/// A box drawings are placed against: x, y, width and height, in page pixels.
#[derive(Copy, Clone, Debug)]
struct Frame {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// What an anchored drawing can be placed against on its page.
#[derive(Copy, Clone)]
struct Place {
    /// Odd-numbered pages have their inside edge at the left.
    odd: bool,
    page: Frame,
    /// Inside the page's margins.
    margin: Frame,
    /// The text column, or the table cell, the anchor is in.
    column: Frame,
    /// The anchor's paragraph's top, and the line and the character it sits at.
    para_y: f64,
    line_y: f64,
    char_x: f64,
}

impl Place {
    /// What a drawing is placed from along one axis: where that starts, and how long it is.
    fn span(&self, position: Option<&Element>, horizontal: bool) -> (f64, f64) {
        let (page, margin, column) = (self.page, self.margin, self.column);
        let from = position.and_then(|el| el.attr("relativeFrom")).unwrap_or("");
        if horizontal {
            let left = (page.x, margin.x - page.x);
            let right = (margin.x + margin.w, page.x + page.w - margin.x - margin.w);
            match from {
                "page" => (page.x, page.w),
                "margin" => (margin.x, margin.w),
                "leftMargin" => left,
                "rightMargin" => right,
                "insideMargin" => [right, left][self.odd as usize],
                "outsideMargin" => [left, right][self.odd as usize],
                "character" => (self.char_x, 0.0),
                _ => (column.x, column.w),
            }
        } else {
            let above = (page.y, margin.y - page.y);
            let below = (margin.y + margin.h, page.y + page.h - margin.y - margin.h);
            match from {
                "page" => (page.y, page.h),
                "margin" => (margin.y, margin.h),
                "topMargin" => above,
                "bottomMargin" => below,
                "insideMargin" => [below, above][self.odd as usize],
                "outsideMargin" => [above, below][self.odd as usize],
                "line" => (self.line_y, 0.0),
                _ => (self.para_y, 0.0),
            }
        }
    }

    /// Where a drawing `size` long goes along one axis (`wp:positionH`, `wp:positionV`).
    fn along(&self, position: Option<&Element>, horizontal: bool, size: f64) -> f64 {
        let (start, extent) = self.span(position, horizontal);
        let Some(el) = position else { return start };
        if let Some(align) = el.child(ns::WP, "align").map(|a| a.text()) {
            let far = match align.trim() {
                "center" => 0.5,
                "right" | "bottom" => 1.0,
                "inside" if horizontal && !self.odd => 1.0,
                "outside" if !horizontal || self.odd => 1.0,
                _ => 0.0,
            };
            return start + (extent - size) * far;
        }
        // Word 2010's share of the length it's measured from, in thousandths of a percent.
        let share = if horizontal { "pctPosHOffset" } else { "pctPosVOffset" };
        if let Some(pct) = el.elements().find_map(|e| find(e, share)).and_then(|e| e.text().trim().parse::<f64>().ok()) {
            return start + extent * pct / 100_000.0;
        }
        start + el.child(ns::WP, "posOffset").and_then(|o| o.text().trim().parse::<f64>().ok()).unwrap_or(0.0) / 9525.0
    }
}

/// The first element named `local` in `el`, itself included, in whatever namespace.
pub(super) fn find<'a>(el: &'a Element, local: &str) -> Option<&'a Element> {
    if el.local == local {
        return Some(el);
    }
    el.elements().find_map(|e| find(e, local))
}

/// The drawings in a run, as `wp:anchor` and `wp:inline`. Of the versions Word saves for its newer
/// and older selves (`mc:AlternateContent`), the newer.
fn collect<'a>(el: &'a Element, out: &mut Vec<Cow<'a, Element>>) {
    match el.local.as_str() {
        "anchor" | "inline" if el.in_ns(ns::WP) => out.push(Cow::Borrowed(el)),
        // An embedded object (a MathType equation, a Visio drawing) shows the picture saved with it.
        "pict" | "object" => out.extend(vml::drawings(el).into_iter().map(Cow::Owned)),
        "AlternateContent" => {
            let version = el.elements().find(|e| e.local == "Choice").or_else(|| el.elements().next());
            version.into_iter().flat_map(Element::elements).for_each(|e| collect(e, out));
        }
        "txbxContent" | "rPr" => {}
        _ => el.elements().for_each(|e| collect(e, out)),
    }
}

/// A drawing in a run that sits in the text like a character, but isn't a picture the model reads.
fn inline(run: &Element) -> Option<Cow<'_, Element>> {
    if !run.is(ns::W, "r") {
        return None;
    }
    let mut found = Vec::new();
    collect(run, &mut found);
    found.into_iter().find(|d| d.is(ns::WP, "inline"))
}

/// The runs of floating drawings in some markup, without the text and other content beside them. One
/// in a tracked insertion stays in it; one that's already in a tracked deletion doesn't count.
fn floating_in(el: &Element, out: &mut Vec<Element>) {
    if !el.in_ns(ns::W) || matches!(el.local.as_str(), "del" | "moveFrom" | "rPr" | "pPr" | "sectPr") {
        return;
    }
    if !el.is(ns::W, "r") && !el.is(ns::W, "ins") {
        el.elements().for_each(|e| floating_in(e, out));
        return;
    }
    let mut kept = Vec::new();
    let mut any = false;
    for e in el.elements() {
        if el.local == "ins" {
            floating_in(e, &mut kept);
            any = !kept.is_empty();
        } else if e.is(ns::W, "rPr") || e.is(ns::W, "lastRenderedPageBreak") {
            kept.push(e.clone());
        } else {
            let mut found = Vec::new();
            collect(e, &mut found);
            if !found.is_empty() && found.iter().all(|d| d.is(ns::WP, "anchor")) {
                kept.push(e.clone());
                any = true;
            }
        }
    }
    if any {
        let mut shell = Element { children: Vec::new(), ..el.clone() };
        for e in kept {
            shell.push(e);
        }
        out.push(shell);
    }
}

/// What's left of some raw markup in the text when all but its floating drawings goes.
pub(super) fn only_floating(xml: &Element) -> Vec<Element> {
    let mut found = Vec::new();
    floating_in(xml, &mut found);
    found
}

/// Takes the floating drawings [`only_floating`] finds out of some markup.
pub(super) fn strip_floating(xml: &mut Element) {
    if !xml.in_ns(ns::W) || matches!(xml.local.as_str(), "del" | "moveFrom" | "rPr" | "pPr" | "sectPr") {
        return;
    }
    if !xml.is(ns::W, "r") {
        xml.elements_mut().for_each(strip_floating);
        return;
    }
    xml.children.retain(|n| {
        let Node::Element(e) = n else { return true };
        let mut found = Vec::new();
        collect(e, &mut found);
        found.is_empty() || !found.iter().all(|d| d.is(ns::WP, "anchor"))
    });
}

/// Whether an inline is only floating drawings, whose anchor doesn't show in the text.
pub(super) fn floating(inline: &Inline) -> bool {
    matches!(inline, Inline::Raw { xml } if only_floating(xml).first() == Some(xml))
}

/// The runs of floating drawings in some blocks, at any depth.
pub(super) fn floating_runs(blocks: &[Block], out: &mut Vec<Element>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => p.content.iter().for_each(|i| {
                if let Inline::Raw { xml } = i {
                    floating_in(xml, out);
                }
            }),
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| floating_runs(&c.blocks, out)),
            Block::Raw { xml, .. } => floating_in(xml, out),
        }
    }
}

/// Takes the runs of floating drawings out of some blocks, at any depth.
pub(super) fn drop_floating(blocks: &mut [Block]) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                p.content.retain(|i| !floating(i));
                for i in &mut p.content {
                    if let Inline::Raw { xml } = i {
                        strip_floating(xml);
                    }
                }
            }
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| drop_floating(&mut c.blocks)),
            Block::Raw { xml, preview } => {
                strip_floating(xml);
                let mut shown = preview.to_vec();
                drop_floating(&mut shown);
                *preview = shown.into();
            }
        }
    }
}

/// `offset` moved past the anchors of floating drawings right next to it.
pub(super) fn past_anchors(p: &Paragraph, offset: u32, forward: bool) -> u32 {
    let flat = text::flat(p);
    let mut at = offset;
    let mut step = |(inline, &(start, end)): (&Inline, &(u32, u32))| {
        let (near, far) = if forward { (start, end) } else { (end, start) };
        if near == at && floating(inline) {
            at = far;
        }
    };
    let spans = p.content.iter().zip(&flat.spans);
    if forward {
        spans.for_each(&mut step);
    } else {
        spans.rev().for_each(&mut step);
    }
    at
}

pub(super) fn extent(drawing: &Element) -> (Emu, Emu) {
    let size = |k: &str| Emu(drawing.child(ns::WP, "extent").and_then(|e| e.attr(k)).and_then(|v| v.parse().ok()).unwrap_or(0));
    (size("cx"), size("cy"))
}

/// The size in pixels of the drawing a run has in the text, if it has one: its width, and its
/// height above and below the line's baseline.
pub(super) fn inline_size(run: &Element) -> Option<(f64, f64, f64)> {
    let (w, h) = extent(inline(run)?.as_ref());
    // Word lowers an equation to its own baseline with the run's position, in half points.
    let raised = run.path(ns::W, &["rPr", "position"]).and_then(val).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let depth = (-raised * 96.0 / 144.0).clamp(0.0, emu_px(h).max(0.0));
    Some((emu_px(w), emu_px(h) - depth, depth))
}

/// Where a drawing is placed along one axis (`positionH`, `positionV`). Word 2010 wraps one placed by
/// a share of the page, with another for its older selves.
pub(super) fn position<'a>(drawing: &'a Element, axis: &str) -> Option<&'a Element> {
    drawing.child(ns::WP, axis).or_else(|| {
        let versions = drawing.elements().filter(|e| e.local == "AlternateContent").flat_map(Element::elements);
        versions.flat_map(Element::elements).find(|e| e.is(ns::WP, axis))
    })
}

/// How text goes around a drawing, if it does.
fn wrapping(drawing: &Element) -> Option<&Element> {
    drawing.elements().find(|e| e.local.starts_with("wrap") && e.local != "wrapNone")
}

/// The furthest or biggest a float can be for text to go around it, in pixels: Word's biggest page
/// is 22 inches.
const MAX_REACH: f64 = 10_000.0;

/// How finely an outline is followed, in pixels: much less than a line of text.
const FINE: f64 = 3.0;

/// The outline text goes around closely (`wp:wrapPolygon`), in a drawing `w` by `h`: what's inside it
/// from the top down. Text goes into the gaps in it for `wrapThrough` only. `None` without one.
fn outline(wrap: &Element, w: f64, h: f64) -> Option<Vec<Band>> {
    // Its points are in shares of the drawing: 21600 across, and 21600 down.
    let number = |e: &Element, k: &str| e.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.abs() < 1e6);
    let point = |e: &Element| Some((number(e, "x")? / 21_600.0 * w, number(e, "y")? / 21_600.0 * h));
    let points: Vec<(f64, f64)> = wrap.child(ns::WP, "wrapPolygon")?.elements().filter_map(point).collect();
    if points.len() < 3 || h <= 0.0 {
        return None;
    }
    let edges = || points.iter().zip(points.iter().cycle().skip(1));
    let (top, bottom) = points.iter().fold((f64::MAX, f64::MIN), |y, p| (y.0.min(p.1), y.1.max(p.1)));
    let count = ((bottom - top) / FINE).ceil().clamp(1.0, 1000.0);
    let step = (bottom - top) / count;
    let mut bands: Vec<Band> = Vec::new();
    // How many of them are beside each other, at the end.
    let mut row = 0;
    for k in 0..count as usize {
        let y = (top + step * k as f64, top + step * (k + 1) as f64);
        // Where the edges cross its middle, and how far they reach in all of it.
        let (mut crossings, mut reach) = (Vec::new(), (f64::MAX, f64::MIN));
        for (a, b) in edges() {
            let at = |y: f64| a.0 + (b.0 - a.0) * ((y - a.1) / (b.1 - a.1)).clamp(0.0, 1.0);
            if a.1.max(b.1) < y.0 || a.1.min(b.1) > y.1 {
                continue;
            }
            let ends = if a.1 == b.1 { (a.0, b.0) } else { (at(y.0), at(y.1)) };
            reach = (reach.0.min(ends.0.min(ends.1)), reach.1.max(ends.0.max(ends.1)));
            let middle = (y.0 + y.1) / 2.0;
            if (a.1 <= middle) != (b.1 <= middle) {
                let x = at(middle);
                crossings.insert(crossings.partition_point(|c| *c < x), x);
            }
        }
        let spans: Vec<(f64, f64)> = if wrap.local == "wrapThrough" && crossings.len() > 2 {
            crossings.as_chunks::<2>().0.iter().map(|x| (x[0], x[1])).collect()
        } else {
            vec![reach]
        };
        let before = &mut bands[..];
        let from = before.len() - row;
        let same = before[from..].len() == spans.len()
            && before[from..].iter().zip(&spans).all(|(b, s)| (b.x.0 - s.0).abs() < 0.01 && (b.x.1 - s.1).abs() < 0.01);
        if same {
            before[from..].iter_mut().for_each(|b| b.y.1 = y.1);
        } else {
            row = spans.len();
            bands.extend(spans.into_iter().map(|x| Band { y, x }));
        }
    }
    Some(bands)
}

/// Whether a drawing is placed down the page, and not from its text.
fn down_the_page(d: &Element) -> bool {
    let el = position(d, "positionV");
    let from = el.and_then(|e| e.attr("relativeFrom")).unwrap_or("paragraph");
    !matches!(from, "paragraph" | "line") || el.is_some_and(|e| e.child(ns::WP, "align").is_some())
}

/// Whether a drawing's place is only known with its page: it's placed down the page, or across it from
/// text in columns, which can be any of them.
fn needs_page(d: &Element, columns: bool) -> bool {
    let across = position(d, "positionH").and_then(|e| e.attr("relativeFrom")).unwrap_or("column");
    down_the_page(d) || columns && !matches!(across, "column" | "character")
}

/// What a drawing anchored at `at` puts in the way of text, from where `place` measures from. `None`
/// when a damaged file places it nowhere.
fn in_the_way(d: &Element, wrap: &Element, at: u32, place: &Place) -> Option<Float> {
    let (w, h) = extent(d);
    let (w, h) = (emu_px(w), emu_px(h));
    let (x, y) = (place.along(position(d, "positionH"), true, w), place.along(position(d, "positionV"), false, h));
    // Text goes around the box around a turned one.
    let props = content(d).and_then(|c| c.elements().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr")));
    let (sin, cos) = turned(props).0.to_radians().sin_cos();
    let (tall, wide) = ((w * sin).abs() + (h * cos).abs(), (w * cos).abs() + (h * sin).abs());
    let (x, y, w, h) = if sin == 0.0 { (x, y, w, h) } else { (x + (w - wide) / 2.0, y + (h - tall) / 2.0, wide, tall) };
    let gap = |k: &str| d.attr(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 9525.0;
    // Damaged files can say anything; nothing real is past Word's biggest page.
    if ![x, y, w, h, gap("distT"), gap("distB"), gap("distL"), gap("distR")].iter().all(|v| v.abs() < MAX_REACH) {
        return None;
    }
    // Text can go on both sides, on one of them, or on the wider one.
    let (left, right) = (x - gap("distL"), x + w + gap("distR"));
    let (at_left, at_right) = (left - place.column.x, place.column.x + place.column.w - right);
    let (no_left, no_right) = match wrap.attr("wrapText") {
        _ if wrap.local == "wrapTopAndBottom" => (true, true),
        Some("left") => (false, true),
        Some("right") => (true, false),
        Some("largest") => (at_left < at_right, at_left >= at_right),
        _ => (false, false),
    };
    let beside = |x: (f64, f64)| (if no_left { f64::MIN } else { x.0 }, if no_right { f64::MAX } else { x.1 });
    let outline = matches!(wrap.local.as_str(), "wrapTight" | "wrapThrough").then(|| outline(wrap, w, h)).flatten();
    let across = (left, right);
    let (left, right) = beside(across);
    let (top, bottom) = (y - gap("distT"), y + h + gap("distB"));
    let float = Float { at, top, bottom, left, right, across, ..Float::default() };
    Some(match outline {
        // (The shape's own edges count from top to bottom, without room above and below.)
        Some(bands) => {
            let bands = bands.into_iter().map(|b| Band { x: beside((x + b.x.0 - gap("distL"), x + b.x.1 + gap("distR"))), ..b });
            Float { top: y, bottom: y + h, outline: Some(bands.collect()), ..float }
        }
        None => float,
    })
}

/// Calls `f` with each drawing in a paragraph that text goes around, and where in the text it's anchored.
fn each_wrapped(p: &Paragraph, f: &mut dyn FnMut(&Element, &Element, u32)) {
    let mut offset = 0;
    for inline in &p.content {
        let at = offset;
        offset += text::inline_len(inline);
        let Inline::Raw { xml } = inline else { continue };
        let mut found = Vec::new();
        collect(xml, &mut found);
        for d in found.iter().filter(|d| d.is(ns::WP, "anchor")) {
            if let Some(wrap) = wrapping(d) {
                f(d, wrap, at);
            }
        }
    }
}

/// The boxes a paragraph's text goes around: its drawings with text wrapping. The first are placed from
/// the paragraph. The others are placed on the page, which only [`on_paper`] can do for sure once that's
/// known: here on a page with its margins as the section has them, and in its first column.
pub(super) fn floats(p: &Paragraph, in_cell: bool, width: f64, page: Option<PageRoom>) -> (Vec<Float>, Vec<Float>) {
    let mut out = (Vec::new(), Vec::new());
    let page = page.filter(|_| !in_cell);
    each_wrapped(p, &mut |d, wrap, at| {
        let column = Frame { x: 0.0, y: 0.0, w: width, h: 0.0 };
        if needs_page(d, page.is_some_and(|p| p.columns)) {
            if let Some(page) = page {
                let on = Paper {
                    odd: true,
                    size: (page.width, page.height),
                    margins: (page.left, page.top, width, page.text_height),
                    column: (page.left, width),
                    text: (page.top, page.top),
                };
                out.1.extend(in_the_way(d, wrap, at, &on.place(page.left)));
            }
            return;
        }
        let edges = page.map_or(column, |p| Frame { x: -p.left, y: 0.0, w: p.width, h: 0.0 });
        let place = Place { odd: true, page: edges, margin: column, column, para_y: 0.0, line_y: 0.0, char_x: 0.0 };
        let from_line = position(d, "positionV").and_then(|v| v.attr("relativeFrom")) == Some("line");
        out.0.extend(in_the_way(d, wrap, at, &place).map(|f| Float { from_line, ..f }));
    });
    out
}

/// A page, for the drawings placed on it: everything from the paper's top left.
#[derive(Copy, Clone, Debug)]
pub(super) struct Paper {
    /// It shows an odd number.
    pub odd: bool,
    pub size: (f64, f64),
    /// What's inside its margins, as a tall header leaves it: left, top, width and height.
    pub margins: (f64, f64, f64, f64),
    /// The column of text the anchor is in: left and width.
    pub column: (f64, f64),
    /// The top of the anchor's paragraph (of the page's text, when that goes on from the page before),
    /// and of the line it's on.
    pub text: (f64, f64),
}

impl Paper {
    fn place(&self, char_x: f64) -> Place {
        let (x, y, w, h) = self.margins;
        Place {
            odd: self.odd,
            page: Frame { x: 0.0, y: 0.0, w: self.size.0, h: self.size.1 },
            margin: Frame { x, y, w, h },
            column: Frame { x: self.column.0, y, w: self.column.1, h },
            para_y: self.text.0,
            line_y: self.text.1,
            char_x,
        }
    }
}

/// Where the drawings in [`office_engine::para::ParaSpec::on_paper`] go on the page their anchor is on, in the
/// same order, and whether each stays there when its text moves. `columns` says whether its section has
/// columns, as [`PageRoom::columns`] does.
pub(super) fn on_paper(p: &Paragraph, columns: bool, paper: &Paper) -> Vec<(Float, bool)> {
    let mut out = Vec::new();
    each_wrapped(p, &mut |d, wrap, at| {
        if needs_page(d, columns) {
            out.extend(in_the_way(d, wrap, at, &paper.place(paper.column.0)).map(|f| (f, down_the_page(d))));
        }
    });
    out
}

/// Text boxes laid out since the document last changed, by where their markup is in memory, their
/// width, their color and the page (whose number their text can show).
#[derive(Default)]
pub struct BoxCache(HashMap<BoxKey, Arc<FlowLayout>>);

/// A box's markup in memory, width, text color, its page (which its fields show) and whether it wraps.
type BoxKey = (usize, u64, u64, usize, bool);

/// Plenty for the pages on screen; exporting a long document starts over now and then.
const MAX_BOXES: usize = 256;

impl BoxCache {
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// What drawing a shape and its text takes.
pub(super) struct Shapes<'a> {
    pub doc: &'a Document,
    pub extras: &'a Extras,
    pub cache: &'a mut flow::Cache,
    pub specs: &'a mut SpecCache,
    pub boxes: &'a mut BoxCache,
    pub drawn: &'a mut Graphics,
    /// The page being drawn, by index, and what fields show there.
    pub page: usize,
    pub fields: PageFields<'a>,
    /// How tall the shape drawn last is: one that fits its text can be taller than the file says.
    pub height: f64,
    /// Where the text of the shapes drawn is, when that's asked for.
    areas: Option<Vec<TextArea>>,
}

/// The top and bottom of each line and table row in a flow.
fn lines(flow: &FlowLayout, y: f64, out: &mut Vec<(f64, f64)>) {
    for b in &flow.blocks {
        match b {
            BlockBox::Para(p) => out.extend(p.layout.lines.iter().map(|l| (y + p.y + l.top, y + p.y + l.top + l.height))),
            BlockBox::Table(t) => out.extend(t.rows.iter().map(|r| (y + t.y + r.y, y + t.y + r.y + r.height))),
            BlockBox::Preview { y: top, flow, .. } => lines(flow, y + top, out),
            BlockBox::Empty { .. } => {}
        }
    }
}

fn group(items: Vec<Item>, w: f64, h: f64, rot: f64, (fh, fv): (bool, bool)) -> Item {
    Item::Group { x: 0.0, y: 0.0, w: display::r(w), h: display::r(h), rot: display::r(rot), fh, fv, clip: false, id: None, items }
}

impl<'a> Shapes<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        doc: &'a Document,
        extras: &'a Extras,
        cache: &'a mut flow::Cache,
        specs: &'a mut SpecCache,
        boxes: &'a mut BoxCache,
        drawn: &'a mut Graphics,
        page: usize,
        fields: PageFields<'a>,
    ) -> Self {
        Shapes { doc, extras, cache, specs, boxes, drawn, page, fields, height: 0.0, areas: None }
    }

    /// Where the texts of the `nth` drawing in some markup are, with the drawing's top left at the origin.
    pub fn areas(&mut self, ctx: &mut Ctx, part: &str, story: &[Block], xml: &Element, nth: usize) -> Vec<TextArea> {
        self.areas = Some(Vec::new());
        if let Some(d) = found(xml).get(nth) {
            self.drawing(ctx, part, story, d, matches!(d, Cow::Borrowed(_)));
        }
        self.areas.take().unwrap_or_default()
    }

    /// Moves the texts found since there were `from` of them, along with the shapes they're in.
    fn turn_areas(&mut self, from: usize, f: impl Fn(Turn) -> Turn) {
        for a in self.areas.iter_mut().flat_map(|a| &mut a[from..]) {
            a.turn = f(a.turn);
        }
    }

    fn area_count(&self) -> usize {
        self.areas.as_ref().map_or(0, Vec::len)
    }

    /// Draws the drawing a run in `part` has in its text into `rect`. `kept` is as for `drawing`.
    pub fn inline(&mut self, ctx: &mut Ctx, part: &str, run: &Element, kept: bool, rect: display::Rect, out: &mut Vec<Item>) {
        if let Some(drawing) = inline(run) {
            let items = self.drawing(ctx, part, &[], &drawing, kept && matches!(drawing, Cow::Borrowed(_)));
            place(items, (rect.0, rect.1), (rect.2, rect.3), out);
        }
    }

    /// Draws a `wp:anchor` or `wp:inline`, with its top left at the origin. `kept` says its markup
    /// is the document's own, which stays where it is in memory until the document changes.
    fn drawing(&mut self, ctx: &mut Ctx, part: &str, story: &[Block], drawing: &Element, kept: bool) -> Vec<Item> {
        let size = extent(drawing);
        let (w, h) = (emu_px(size.0), emu_px(size.1));
        let Some(data) = drawing.path(ns::A, &["graphic", "graphicData"]) else { return Vec::new() };
        if diagram::is_diagram(data) {
            return on_demand::diagram(self.doc, ctx, self.drawn, part, data, size, (w, h));
        }
        self.height = h;
        let shown = data.elements().find_map(|e| match e.local.as_str() {
            "pic" => self.picture(ctx, part, e, w, h),
            "wsp" => on_demand::shape(self, ctx, part, story, e, (w, h), kept),
            "wgp" | "wpc" => Some(self.group(ctx, part, story, e, (w, h), kept)),
            "chart" => on_demand::chart(self.doc, ctx, self.drawn, part, data, w, h),
            _ => None,
        });
        shown.unwrap_or_else(|| placeholder(w, h))
    }

    /// A group's shapes and pictures (`wpg:wgp`, `wpg:grpSp`), or a drawing canvas's.
    fn group(&mut self, ctx: &mut Ctx, part: &str, story: &[Block], el: &Element, (w, h): (f64, f64), kept: bool) -> Vec<Item> {
        // What the group's own coordinates are measured in: a canvas's are pixels already.
        let props = el.elements().find(|e| e.local == "grpSpPr");
        let frame = props.and_then(|p| p.child(ns::A, "xfrm"));
        let pair = |local: &str, x: &str, y: &str| {
            let e = frame?.child(ns::A, local)?;
            Some((e.attr(x)?.parse::<f64>().ok()?, e.attr(y)?.parse::<f64>().ok()?))
        };
        let (ox, oy) = pair("chOff", "x", "y").unwrap_or_default();
        let scale = |size: f64, units: Option<f64>| units.filter(|u| *u > 0.0).map_or(1.0 / 9525.0, |u| size / u);
        let units = pair("chExt", "cx", "cy");
        let (sx, sy) = (scale(w, units.map(|u| u.0)), scale(h, units.map(|u| u.1)));
        let mut items = Vec::new();
        let all = self.area_count();
        for child in el.elements() {
            let from = self.area_count();
            let props = child.elements().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr" | "xfrm"));
            let xfrm = props.and_then(|p| if p.local == "xfrm" { Some(p) } else { p.child(ns::A, "xfrm") }).map(Xfrm::parse);
            let Some(x) = xfrm else { continue };
            let (cw, ch) = (x.width.0 as f64 * sx, x.height.0 as f64 * sy);
            let shown = match child.local.as_str() {
                "wsp" => on_demand::shape(self, ctx, part, story, child, (cw, ch), kept),
                "pic" => self.picture(ctx, part, child, cw, ch),
                "grpSp" => Some(self.group(ctx, part, story, child, (cw, ch), kept)),
                "graphicFrame" => child
                    .path(ns::A, &["graphic", "graphicData"])
                    .and_then(|data| on_demand::chart(self.doc, ctx, self.drawn, part, data, cw, ch))
                    .or_else(|| Some(placeholder(cw, ch))),
                _ => continue,
            };
            let at = ((x.x.0 as f64 - ox) * sx, (x.y.0 as f64 - oy) * sy);
            self.height = h;
            self.turn_areas(from, |t| t.moved(at.0, at.1));
            place(shown.unwrap_or_else(|| placeholder(cw, ch)), (display::r(at.0), display::r(at.1)), (cw, ch), &mut items);
        }
        let (rot, flips) = turned(props);
        self.areas.iter_mut().flat_map(|a| &mut a[all..]).for_each(|a| a.over = None);
        if let Some(list) = props.and_then(|p| p.child(ns::A, "effectLst")).filter(|l| l.elements().next().is_some()) {
            let b = Boxed { w, h, rot, flip_h: flips.0, flip_v: flips.1, ..Default::default() };
            items = on_demand::group_effects(self.doc, ctx, list, b, items);
        }
        if rot != 0.0 || flips != (false, false) {
            self.turn_areas(all, |t| t.turned(rot, (w / 2.0, h / 2.0)));
            items = vec![group(items, w, h, rot, flips)];
        }
        items
    }

    fn picture(&mut self, ctx: &mut Ctx, part: &str, pic: &Element, w: f64, h: f64) -> Option<Vec<Item>> {
        let pkg = self.doc.package.as_ref()?;
        let blip = pic.descendant(ns::A, "blip")?;
        let media = pkg.target(part, pkg.rels_shared(part).ok()?.get(blip.attr_ns(ns::R, "embed")?)?)?;
        // Lighter, or with less contrast: a watermark is. The page makes that one from the picture (see its `pictureOf`).
        let light = |k: &str| Some(blip.child(ns::A, "lum")?.attr(k)?.parse::<f64>().ok()? / 1000.0).filter(|v| v.abs() <= 100.0);
        let media = match (light("bright").unwrap_or(0.0), light("contrast").unwrap_or(0.0)) {
            (0.0, 0.0) => media,
            (bright, contrast) => format!("recolor:lum,{},{}|{media}", display::r(bright), display::r(contrast)),
        };
        let picture = Item::Image {
            x: 0.0,
            y: 0.0,
            w: display::r(w),
            h: display::r(h),
            media,
            crop: dml::read_src_rect(pic).filter(|c| c.iter().any(|v| *v != 0.0)),
            id: None,
        };
        let props = pic.elements().find(|e| e.local == "spPr");
        let (rot, flips) = turned(props);
        let items = match props.filter(|p| framed(p)) {
            Some(props) => self.cut_out(ctx, part, props, picture, (w, h), (rot, flips)),
            None => match props.and_then(|p| simple_picture_border(self.doc, p)) {
                Some((stroke, sw)) => vec![
                    picture,
                    Item::Path {
                        x: 0.0,
                        y: 0.0,
                        d: format!("M0 0H{}V{}H0Z", display::r(w), display::r(h)),
                        fill: None,
                        stroke: Some(stroke),
                        sw: display::r(sw),
                        dash: "solid",
                        ink: false,
                    },
                ],
                None => vec![picture],
            },
        };
        Some(if rot != 0.0 || flips != (false, false) { vec![group(items, w, h, rot, flips)] } else { items })
    }

    /// A picture with the outline, line and effects its `pic:spPr` gives it.
    pub fn cut_out(
        &mut self,
        ctx: &mut Ctx,
        part: &str,
        props: &Element,
        picture: Item,
        (w, h): (f64, f64),
        (rot, flips): (f64, (bool, bool)),
    ) -> Vec<Item> {
        let mut slides = Element { children: props.children.clone(), ..Element::new(ns::P, "spPr") };
        slides.children.retain(|n| !matches!(n, Node::Element(e) if e.in_ns(ns::A) && e.local.ends_with("Fill")));
        slides.push(Element::new(ns::A, "solidFill").with_child(Element::new(ns::A, "srgbClr").with_attr("", "val", "FFFFFF")));
        if slides.child(ns::A, "prstGeom").or(slides.child(ns::A, "custGeom")).is_none() {
            slides.push(Element::new(ns::A, "prstGeom").with_attr("", "prst", "rect"));
        }
        let b = Boxed { w, h, rot, flip_h: flips.0, flip_v: flips.1, ..Default::default() };
        on_demand::cut_out(self.doc, ctx, self.drawn, part, &Element::new(ns::P, "sp").with_child(slides), b, picture)
    }

    /// A shape's outline and fill, drawn the way a slide's are, with its shadow behind them.
    fn outline(&mut self, ctx: &mut Ctx, part: &str, shape: &Element, w: f64, h: f64) -> Option<ShapeArt> {
        let (rot, (flip_h, flip_v)) = turned(shape.elements().find(|e| e.local == "spPr"));
        on_demand::outline(self.doc, ctx, self.drawn, part, &as_slides(shape), Boxed { w, h, rot, flip_h, flip_v, ..Default::default() })
    }

    /// A shape (`wps:wsp`) and its text. Called through [`on_demand::shape`], and only there.
    pub(super) fn shape(
        &mut self,
        ctx: &mut Ctx,
        part: &str,
        story: &[Block],
        shape: &Element,
        (w, h): (f64, f64),
        kept: bool,
    ) -> Option<Vec<Item>> {
        let find = |local: &str| shape.elements().find(|e| e.local == local);
        let (rot, flips) = turned(find("spPr"));
        let mut art = self.outline(ctx, part, shape, w, h)?;
        if let Some(letters) = find("wordArt") {
            let lines = letters.attr("text").unwrap_or("").lines().map(|l| l.trim().to_string()).collect();
            let letters = word_art(ctx, lines, &art_style(letters), (0.0, 0.0, w, h));
            art.items.clear();
            let items = art.with(ctx, letters);
            return Some(vec![group(items, w, h, rot, (false, false))]);
        }
        let empty = Element::new("", "");
        let props = find("bodyPr").unwrap_or(&empty);
        let settings = ShapeText::of(props);
        let vertical = settings.vertical != 0;
        let before_text = self.area_count();
        let mut height = h;
        let mut text = Vec::new();
        let color = art.text_color;
        // The insets count from the inside of the outline, half of which is inside the shape.
        let edge = art.line_width / 2.0;
        // Text that continues from another box starts after what the boxes before this one hold.
        let own = find("txbx").and_then(|t| t.child(ns::W, "txbxContent")).map(Cow::Borrowed);
        let link = find("linkedTxbx").and_then(|l| Some((l.attr("id")?, l.attr("seq")?.parse::<u32>().ok()?)));
        let room = |rect: (f64, f64, f64, f64)| {
            let (l, t, r, b) = rect;
            let (w, h) = if vertical { (b - t, r - l) } else { (r - l, b - t) };
            ((w - settings.insets[0] - settings.insets[2] - 2.0 * edge).max(1.0), h - settings.insets[1] - settings.insets[3] - 2.0 * edge)
        };
        let (inner_w, inner_h) = room(art.text_rect);
        let (content, before) = match (own, link) {
            (Some(own), _) => (Some(own), Vec::new()),
            (None, Some((id, seq))) => Chain::of(story, id, seq),
            _ => (None, Vec::new()),
        };
        if let Some(content) = content {
            let kept = kept && matches!(content, Cow::Borrowed(_));
            let flow = self.text(ctx, part, &content, inner_w, (color, settings.wrap), kept);
            let linked = link.is_some() || find("txbx").is_some_and(|t| t.attr("id").is_some());
            let rows = if linked {
                let mut at = Vec::new();
                lines(&flow, 0.0, &mut at);
                // Where whole lines stop fitting in a box that starts at `from`.
                let cut = |from: f64, room: f64| {
                    let fits = at.iter().filter(|l| l.0 >= from - 0.01 && l.1 <= from + room + 0.01).map(|l| l.1).fold(from, f64::max);
                    at.iter().map(|l| l.0).find(|t| *t >= fits - 0.01).unwrap_or(f64::MAX)
                };
                let from = before.iter().fold(0.0, |from, room| cut(from, *room));
                (from, cut(from, inner_h))
            } else {
                (0.0, f64::MAX)
            };
            let over = (props.child(ns::A, "spAutoFit").is_some() && !vertical && !linked).then_some(flow.height - inner_h);
            if over.is_some_and(|o| o > 1.0) {
                // A shape that fits its text, with fonts that aren't the ones it was fitted to.
                height = h + flow.height - inner_h;
                art = self.outline(ctx, part, shape, w, height)?;
                self.height = height;
            }
            let (inner_w, inner_h) = room(art.text_rect);
            let (l, t, ..) = art.text_rect;
            let spare = (inner_h - flow.height).max(0.0);
            let dy = [0.0, spare / 2.0, spare][settings.anchor as usize % 3];
            // WordArt of Word 2010 and later: text stretched to fill its box.
            let warped = props.child(ns::A, "prstTxWarp").and_then(|w| w.attr("prst")).is_some_and(|w| w != "textNoShape");
            if let Some((lines, style)) = if warped { art_of(ctx, &flow) } else { None } {
                let (x, y) = (l + settings.insets[0] + edge, t + settings.insets[1] + edge);
                text = word_art(ctx, lines, &style, (x, y, inner_w, inner_h));
                if let Some(areas) = self.areas.as_mut() {
                    let turn = Turn::NONE.moved(x, y);
                    let content = content.into_owned();
                    areas.push(TextArea {
                        content,
                        flow: flow.clone(),
                        turn,
                        rows: (0.0, flow.height),
                        size: (inner_w, inner_h.max(1.0)),
                        over,
                    });
                }
                let items = art.with(ctx, text);
                self.turn_areas(before_text, |t| t.turned(rot, (w / 2.0, height / 2.0)));
                return Some(if rot == 0.0 { items } else { vec![group(items, w, height, rot, (false, false))] });
            }
            let (x, y) = (l + settings.insets[0] + edge, t + settings.insets[1] + edge + dy);
            // Lines that start below the shape don't show, as in Word.
            let bottom = rows.0 + inner_h + settings.insets[3] - dy;
            if let Some(areas) = self.areas.as_mut().filter(|_| link.is_none()) {
                let turn = Turn::NONE.moved(x, y - rows.0);
                areas.push(TextArea {
                    content: content.into_owned(),
                    flow: flow.clone(),
                    turn,
                    rows: (rows.0, rows.1.min(bottom)),
                    size: (inner_w, inner_h.max(1.0)),
                    over,
                });
            }
            let mut objects = super::PageObjects { doc: self.doc, story: StoryId::Body, part: Some(part.into()), shapes: self };
            // (All of the text is in one preview.)
            let links = |path: &Path, offset: u32| match flow.blocks.first() {
                Some(BlockBox::Preview { blocks, .. }) => super::link_at(blocks, &Path(path.0.get(1..)?.to_vec()), offset),
                _ => None,
            };
            display::paint_flow(
                ctx,
                &flow,
                x,
                y - rows.0,
                (rows.0, rows.1.min(bottom)),
                &mut display::Sink { objects: &mut objects, links: &links, out: &mut text },
            );
        }
        if vertical && (!text.is_empty() || self.areas.is_some()) {
            let (tw, th) = (height, w);
            let Item::Group { items, w: gw, h: gh, rot, .. } = group(text, tw, th, settings.vertical as f64, (false, false)) else {
                return None;
            };
            let (x, y) = (display::r((w - tw) / 2.0), display::r((height - th) / 2.0));
            let mut items = items;
            if props.attr("vert").is_some_and(|v| v.starts_with("ea")) {
                display::upright(ctx, &mut items);
            }
            self.turn_areas(before_text, |t| t.turned(settings.vertical as f64, (tw / 2.0, th / 2.0)).moved(x, y));
            text = vec![Item::Group { x, y, w: gw, h: gh, rot, fh: false, fv: false, clip: false, id: None, items }];
        }
        // Flipping a shape leaves its text the right way round.
        let flipped = |items: Vec<Item>| {
            if flips != (false, false) && !items.is_empty() {
                vec![group(items, w, height, 0.0, flips)]
            } else {
                items
            }
        };
        let upright = rot != 0.0 && matches!(props.attr("upright"), Some("1" | "true"));
        let inside = if upright { Vec::new() } else { flipped(std::mem::take(&mut text)) };
        let items = flipped(art.with(ctx, inside));
        if rot == 0.0 {
            return Some(items);
        }
        if !upright {
            self.turn_areas(before_text, |t| t.turned(rot, (w / 2.0, height / 2.0)));
        }
        let mut out = vec![group(items, w, height, rot, (false, false))];
        out.extend(text);
        Some(out)
    }

    /// The text of a box, laid out `width` pixels wide.
    fn text(
        &mut self,
        ctx: &mut Ctx,
        part: &str,
        content: &Element,
        width: f64,
        (color, wrap): (Option<Rgba>, bool),
        kept: bool,
    ) -> Arc<FlowLayout> {
        let shade = color.map_or(u64::MAX, |c| u64::from(c.rgb.0) << 16 | u64::from(c.rgb.1) << 8 | u64::from(c.rgb.2));
        let key = (content.children.as_ptr() as usize, width.to_bits(), shade, self.page, wrap);
        if let Some(flow) = self.boxes.0.get(&key).filter(|_| kept) {
            return flow.clone();
        }
        let blocks: Arc<[Block]> = match &self.doc.package {
            Some(pkg) => read_blocks_to_show(pkg, part, content).into(),
            None => Arc::new([]),
        };
        let lists: Vec<_> =
            blocks.iter().map(|b| if let Block::Paragraph(p) = b { crate::counted(p, list_of(self.doc, p)) } else { None }).collect();
        let labels = word(self.doc).map(|w| w.numbering.labels(lists)).unwrap_or_default();
        let labels = labels.into_iter().enumerate().filter_map(|(i, l)| Some((Path::top(i as u32), l?))).collect();
        let outside = self.specs.enter_box(color, !wrap);
        let mut resolver = WordResolver {
            doc: self.doc,
            extras: self.extras,
            story: &blocks,
            labels: &labels,
            label_prefix: &[],
            fields: Some(self.fields),
            note: None,
            // Text in a box doesn't keep to the page's line grid.
            grid: None,
            page: None,
            specs: self.specs,
        };
        let inner = flow::layout(ctx, self.cache, &mut resolver, &blocks, &[], width);
        self.specs.leave_box(outside);
        let height = inner.height;
        let flow = Arc::new(FlowLayout {
            blocks: vec![BlockBox::Preview { path: Path::top(0), y: 0.0, flow: inner, blocks, across: width, from: 0.0, parted: false }],
            height,
            ..Default::default()
        });
        if kept {
            if self.boxes.0.len() >= MAX_BOXES {
                self.boxes.clear();
            }
            self.boxes.0.insert(key, flow.clone());
        }
        flow
    }
}

/// Whether `<a:ln>` is a plain single solid line (no custom dash, compound style, arrow ends,
/// or non-solid fill) that the base module can paint directly on a rectangular picture.
pub(super) fn is_simple_solid_ln(ln: &Element) -> bool {
    if ln.child(ns::A, "solidFill").is_none() {
        return false;
    }
    if ln.attr("cmpd").is_some_and(|c| c != "sng") {
        return false;
    }
    for child in ln.elements() {
        match child.local.as_str() {
            "solidFill" => {}
            "prstDash" if child.attr("val").is_none_or(|v| v == "solid") => {}
            "headEnd" | "tailEnd" if child.attr("type").is_none_or(|t| t == "none") => {}
            "miter" | "round" | "bevel" => {}
            _ => return false,
        }
    }
    true
}

/// Paints a simple solid rectangular picture border directly in the base module so normal
/// documents with bordered screenshots/photos don't trigger `office_word_on_demand.wasm`.
pub(super) fn simple_picture_border(doc: &Document, props: &Element) -> Option<(String, f64)> {
    let ln = props.child(ns::A, "ln")?;
    if !is_simple_solid_ln(ln) {
        return None;
    }
    let solid = ln.child(ns::A, "solidFill")?;
    let color = office_core::drawing::Color::in_drawingml(solid)?;
    let css = super::resolve::paint_color(doc.theme.as_ref(), &color).css();
    // Match `office_core::drawing::shape::Line::parse` + `office_slides::view::draw::line_css`:
    // unit-suffixed lengths parse via `Emu::parse(w, 1)` and omitted `w` defaults to 1 px.
    let width = ln.attr("w").and_then(|w| Emu::parse(w, 1)).map(emu_px).unwrap_or(1.0).max(0.5);
    Some((css, width))
}

/// Whether a picture needs the on-demand shape renderer: cut to a non-rectangular outline,
/// carrying effects, or stroked with a fancy (dashed/compound/gradient/pattern/arrowed) line.
pub(super) fn framed(props: &Element) -> bool {
    let has = |list: &str| props.child(ns::A, list);
    let cut = has("prstGeom").and_then(|g| g.attr("prst")).is_some_and(|p| p != "rect") || has("custGeom").is_some();
    let cast = has("effectLst").is_some_and(|l| l.elements().next().is_some());
    let fancy_ln = has("ln").is_some_and(|l| {
        (l.child(ns::A, "solidFill").is_some() && !is_simple_solid_ln(l))
            || l.child(ns::A, "gradFill").is_some()
            || l.child(ns::A, "pattFill").is_some()
    });
    cut || cast || fancy_ln
}

/// A shape's markup as a slide's, for the code that draws those.
fn as_slides(shape: &Element) -> Element {
    let connector = shape.elements().any(|e| e.local == "cNvCnPr");
    let mut slide_shape = Element::new(ns::P, if connector { "cxnSp" } else { "sp" });
    for e in shape.elements().filter(|e| matches!(e.local.as_str(), "spPr" | "style")) {
        let mut copy = Element::new(ns::P, &e.local);
        copy.children = e.children.clone();
        slide_shape.push(copy);
    }
    slide_shape
}

/// How VML's WordArt (a watermark, mostly) says its letters look.
fn art_style(art: &Element) -> TextStyle {
    let color = |e: &Element| match Fill::in_children(e) {
        Some(Fill::Solid { color }) => Some(color.resolve(&|_| None)),
        _ => None,
    };
    let props = RunProps {
        font: art.attr("font").filter(|f| !f.is_empty()).map(str::to_string),
        bold: Some(art.attr("bold") == Some("1")),
        italic: Some(art.attr("italic") == Some("1")),
        ..Default::default()
    };
    let mut style = TextStyle::from_props(&props, 100.0, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 });
    let line = art.child(ns::A, "ln").and_then(|l| Some((color(l)?, l.attr("w")?.parse::<f64>().ok()? / 9525.0)));
    match (color(art), line) {
        (Some(fill), line) => (style.color, style.stroke) = (fill, line),
        (None, Some((c, w))) => (style.color, style.outline, style.line) = (c, true, Some(w)),
        (None, None) => style.color.alpha = 0.0,
    }
    style
}

/// The lines of text in a box, and how its first letters look, for text that fills it.
fn art_of(ctx: &Ctx, flow: &FlowLayout) -> Option<(Vec<String>, TextStyle)> {
    let Some(BlockBox::Preview { flow, .. }) = flow.blocks.first() else { return None };
    let paras = || flow.blocks.iter().filter_map(|b| if let BlockBox::Para(p) = b { Some(p) } else { None });
    let mut frags = paras().flat_map(|p| p.layout.lines.iter().flat_map(|l| &l.frags));
    let style = frags.find_map(|f| if let FragKind::Text(s) = f.kind { Some(ctx.styles.get(s).clone()) } else { None })?;
    Some((paras().map(|p| p.spec.text.trim().to_string()).collect(), style))
}

/// Text drawn to fill a box (left, top, width, height): each line is as tall as its share of it, from the
/// top of the tallest letters to the bottom of the lowest, and the longest is as wide.
fn word_art(ctx: &mut Ctx, mut lines: Vec<String>, look: &TextStyle, (x, y, w, h): (f64, f64, f64, f64)) -> Vec<Item> {
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let sized = |px: f64, scale: f64, style: &TextStyle| {
        let mut style = style.clone();
        style.font.size = (px * 100.0).round().max(1.0) as u32;
        (style.full_px, style.scale, style.letter_spacing, style.raise, style.baseline) = (px, scale, 0.0, 0.0, None);
        style
    };
    let probe = ctx.styles.add(ctx.measure, sized(100.0, 1.0, look));
    let (m, _) = ctx.metrics(probe);
    let widths: Vec<f64> = lines.iter().map(|l| ctx.text_width(probe, l)).collect();
    let widest = widths.iter().copied().fold(0.0, f64::max);
    if widest <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let step = h / lines.len() as f64;
    let px = (100.0 * step / m.height().max(1.0)).clamp(1.0, 2000.0);
    let scale = (w / widest * 100.0 / px).clamp(0.01, 100.0);
    let mut draw = |style: &TextStyle| -> Vec<Item> {
        let s = ctx.styles.add(ctx.measure, sized(px, scale, style)).0;
        let line = |(i, text): (usize, &String)| {
            let width = widths[i] * w / widest;
            Item::Text {
                x: display::r(x + (w - width) / 2.0),
                y: display::r(y + step * i as f64 + px * m.ascent / 100.0),
                w: display::r(width),
                s,
                text: text.clone(),
                ws: 0.0,
                link: None,
                rtl: false,
            }
        };
        lines.iter().enumerate().filter(|(_, t)| !t.is_empty()).map(line).collect()
    };
    let mut out = draw(look);
    out.extend(look.stroked().map(|s| draw(&s)).unwrap_or_default());
    out
}

/// A shape's rotation in degrees and its flips.
pub(super) fn turned(props: Option<&Element>) -> (f64, (bool, bool)) {
    let xfrm = props.and_then(|p| p.child(ns::A, "xfrm")).map(Xfrm::parse).unwrap_or_default();
    (xfrm.rotation.degrees(), (xfrm.flip_h, xfrm.flip_v))
}

/// The box `seq` of a chain (`wps:linkedTxbx`): the text it continues, and the height for text of each
/// box before it.
struct Chain<'a> {
    id: &'a str,
    seq: u32,
    content: Option<Cow<'static, Element>>,
    before: Vec<(u32, f64)>,
}

impl Chain<'_> {
    fn of(story: &[Block], id: &str, seq: u32) -> (Option<Cow<'static, Element>>, Vec<f64>) {
        let mut chain = Chain { id, seq, content: None, before: Vec::new() };
        chain.find(story);
        sort_by(&mut chain.before, |a, b| a.0.cmp(&b.0));
        (chain.content, chain.before.into_iter().map(|b| b.1).collect())
    }

    fn find(&mut self, blocks: &[Block]) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    for inline in &p.content {
                        if let Inline::Raw { xml } = inline {
                            found(xml).iter().for_each(|d| self.add(d));
                        }
                    }
                }
                Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| self.find(&c.blocks)),
                Block::Raw { preview, .. } => self.find(preview),
            }
        }
    }

    fn add(&mut self, d: &Element) {
        let Some(shape) = content(d).filter(|e| e.local == "wsp") else { return };
        let find = |local: &str| shape.elements().find(|e| e.local == local);
        let insets = find("bodyPr").map(ShapeText::of).unwrap_or_default().insets;
        let room = emu_px(extent(d).1) - insets[1] - insets[3];
        if let Some(t) = find("txbx").filter(|t| t.attr("id") == Some(self.id)) {
            self.content = t.child(ns::W, "txbxContent").cloned().map(Cow::Owned);
            self.before.push((0, room));
        } else if let Some(l) = find("linkedTxbx").filter(|l| l.attr("id") == Some(self.id)) {
            if let Some(n) = l.attr("seq").and_then(|n| n.parse().ok()).filter(|n| *n < self.seq) {
                self.before.push((n, room));
            }
        }
    }
}

/// Puts items drawn at the origin at (`x`, `y`) on the page.
fn place(mut items: Vec<Item>, (x, y): (f64, f64), (w, h): (f64, f64), out: &mut Vec<Item>) {
    if let [Item::Image { x: ix, y: iy, .. }] = items.as_mut_slice() {
        (*ix, *iy) = (x, y);
        out.append(&mut items);
    } else if !items.is_empty() {
        out.push(diagram_item(items, x, y, w, h));
    }
}

/// What a floating drawing's element on the page is called.
pub(super) fn drawing_name(path: &Path, inline: usize, nth: usize) -> String {
    let path: Vec<String> = path.0.iter().map(u32::to_string).collect();
    format!("d{}:{inline}:{nth}", path.join("."))
}

/// A story's floating drawings on one page: those behind its text, and those over it.
pub(super) struct Floating<'a, 'b> {
    shapes: &'a mut Shapes<'b>,
    page: &'a Page,
    /// Inside the page's margins, and the column of text.
    margin: Frame,
    column: Frame,
    story: StoryId,
    behind: Vec<(f64, Item)>,
    over: Vec<(f64, Item)>,
    /// They're only looked for, not drawn.
    found: Option<Vec<Drawn>>,
}

/// A floating drawing on a page, for selecting it.
pub(super) struct Drawn {
    pub id: DrawingId,
    /// Its box before it's turned, and by how many degrees it is.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rot: f64,
    /// What it's placed from, across and down.
    pub from: (f64, f64),
    pub behind: bool,
    pub order: f64,
    pub picture: bool,
    /// Only what's drawn around its edge is there to click: a shape with no fill and no text.
    hollow: bool,
    /// It has text, which a click goes into: the drawing itself is clicked at its edge.
    boxed: bool,
    /// A straight line, from the top left or, if this says so, the bottom left.
    line: Option<bool>,
}

/// How far from an edge or a line a click still counts, in pixels.
const NEAR: f64 = 5.0;

impl Drawn {
    /// Whether a point on it is near its edge.
    pub fn at_edge(&self, x: f64, y: f64) -> bool {
        let inner = |by: f64| (self.w - 2.0 * by, self.h - 2.0 * by);
        // (A small box has a thinner one, so there's room for its text.)
        let by = NEAR.min(self.w / 6.0).min(self.h / 6.0);
        let (sin, cos) = (-self.rot).to_radians().sin_cos();
        let (dx, dy) = (x - self.x - self.w / 2.0, y - self.y - self.h / 2.0);
        let (x, y) = (dx * cos - dy * sin, dx * sin + dy * cos);
        let (w, h) = inner(by);
        x.abs() > w / 2.0 || y.abs() > h / 2.0
    }

    /// Whether a point on the page is on it.
    pub fn has(&self, x: f64, y: f64) -> bool {
        let (sin, cos) = (-self.rot).to_radians().sin_cos();
        let (dx, dy) = (x - self.x - self.w / 2.0, y - self.y - self.h / 2.0);
        let (x, y) = (dx * cos - dy * sin + self.w / 2.0, dx * sin + dy * cos + self.h / 2.0);
        let within = |by: f64| (-by..=self.w + by).contains(&x) && (-by..=self.h + by).contains(&y);
        if self.boxed {
            return within(NEAR);
        }
        match self.line {
            Some(up) => {
                let y = if up { self.h - y } else { y };
                within(NEAR) && (x * self.h - y * self.w).abs() <= NEAR * self.w.hypot(self.h).max(1.0)
            }
            None if self.hollow => within(NEAR) && !within(-NEAR),
            None => within(0.0),
        }
    }
}

/// A drawing's shape or picture, or what it has instead of one.
pub(super) fn content(drawing: &Element) -> Option<&Element> {
    drawing.path(ns::A, &["graphic", "graphicData"])?.elements().next()
}

/// The drawings in some markup, as [`collect`] finds them.
fn found(xml: &Element) -> Vec<Cow<'_, Element>> {
    let mut found = Vec::new();
    collect(xml, &mut found);
    found
}

/// The size of the `nth` drawing in some markup, in pixels.
pub(super) fn size(xml: &Element, nth: usize) -> Option<(f64, f64)> {
    let (w, h) = extent(found(xml).get(nth)?);
    Some((emu_px(w), emu_px(h)))
}

pub(super) fn count(xml: &Element) -> usize {
    found(xml).len()
}

/// Whether the `nth` drawing in some markup floats.
pub(super) fn floats_there(xml: &Element, nth: usize) -> bool {
    found(xml).get(nth).is_some_and(|d| d.is(ns::WP, "anchor"))
}

/// Whether the `nth` drawing in some markup is placed from the text it's anchored in.
pub(super) fn from_text(xml: &Element, nth: usize) -> bool {
    let found = found(xml);
    let Some(p) = found.get(nth).and_then(|d| position(d, "positionV")) else { return true };
    matches!(p.attr("relativeFrom"), None | Some("paragraph" | "line")) && p.child(ns::WP, "align").is_none()
}

/// How far the `nth` drawing in some markup is from what it's placed from, in pixels, if it isn't aligned.
pub(super) fn offsets(xml: &Element, nth: usize) -> Option<(f64, f64)> {
    let found = found(xml);
    let offset = |axis| position(found.get(nth)?, axis)?.child(ns::WP, "posOffset")?.text().trim().parse::<f64>().ok();
    Some((offset("positionH")? / 9525.0, offset("positionV")? / 9525.0))
}

/// By how many degrees a drawing in the text is turned, and whether it's a picture.
pub(super) fn inline_look(run: &Element) -> (f64, bool) {
    let Some(d) = inline(run) else { return (0.0, false) };
    let Some(shape) = content(&d) else { return (0.0, false) };
    let props = shape.elements().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr"));
    (turned(props).0, shape.local == "pic")
}

/// Calls `f` with the raw markup in the text of some blocks, at any depth.
pub(super) fn each_raw(blocks: &mut [Block], f: &mut dyn FnMut(&mut Element)) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for i in &mut p.content {
                    if let Inline::Raw { xml } = i {
                        f(xml);
                    }
                }
            }
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| each_raw(&mut c.blocks, f)),
            Block::Raw { .. } => {}
        }
    }
}

/// [`each_raw`], to look at it only.
pub(super) fn each_raw_in(blocks: &[Block], f: &mut dyn FnMut(&Element)) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => p.content.iter().for_each(|i| match i {
                Inline::Raw { xml } => f(xml),
                Inline::Image(img) => img.origin.get().into_iter().for_each(&mut *f),
                _ => {}
            }),
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| each_raw_in(&c.blocks, f)),
            Block::Raw { xml, .. } => f(xml),
        }
    }
}

/// The highest place in the stack of drawings one in some markup has, if that's more than `top`.
pub(super) fn top_order(el: &Element, top: &mut u64) {
    if el.is(ns::WP, "anchor") {
        *top = (*top).max(el.attr("relativeHeight").and_then(|v| v.parse().ok()).unwrap_or(0));
    }
    el.elements().for_each(|e| top_order(e, top));
}

/// The highest id a drawing in some markup has, if that's higher than `last`.
pub(super) fn last_id(el: &Element, last: &mut u32) {
    if el.is(ns::WP, "docPr") {
        *last = el.attr("id").and_then(|i| i.parse().ok()).unwrap_or(0).max(*last);
    }
    el.elements().for_each(|e| last_id(e, last));
}

/// Gives the drawings in pasted markup ids of their own, after `last`: Word wants them all different.
pub(super) fn new_ids(el: &mut Element, last: &mut u32) {
    if el.is(ns::WP, "docPr") {
        *last = last.saturating_add(1);
        el.set_attr("", "id", last.to_string());
    }
    if el.is(ns::WP, "anchor") || el.is(ns::WP, "inline") {
        // (Word's own ids for them, which it makes anew.)
        el.attrs.retain(|a| !matches!(&*a.local, "anchorId" | "editId"));
    }
    el.elements_mut().for_each(|e| new_ids(e, last));
}

/// The part a story's markup is in, which its pictures' relationships belong to.
pub(super) fn story_part(doc: &Document, story: StoryId) -> Option<String> {
    let pkg = doc.package.as_ref()?;
    let main = pkg.main_part().ok()?;
    match story {
        StoryId::Body => Some(main),
        StoryId::Story(i) => Some(word(doc)?.headers.get(i)?.part.clone()),
        StoryId::Note(i) => {
            let kind = match word(doc)?.notes.get(i)?.kind {
                crate::NoteKind::Footnote => crate::stories::FOOTNOTES,
                crate::NoteKind::Endnote => crate::stories::ENDNOTES,
            };
            pkg.related(&main, kind).ok()?.into_iter().next().map(|(_, part)| part)
        }
        StoryId::Box(_) => None,
    }
}

/// The blocks of a story of the document's.
pub(super) fn story_blocks(doc: &Document, story: StoryId) -> &[Block] {
    match (story, &doc.body) {
        (StoryId::Body, office_core::model::Body::Flow { blocks }) => blocks,
        (StoryId::Story(i), _) => word(doc).and_then(|w| w.headers.get(i)).map_or(&[], |s| &s.blocks),
        (StoryId::Note(i), _) => word(doc).and_then(|w| w.notes.get(i)).map_or(&[], |n| &n.blocks),
        _ => &[],
    }
}

struct Source<'a> {
    part: String,
    story: &'a [Block],
}

impl<'a, 'b> Floating<'a, 'b> {
    /// `part` is the section's stretch of the page, for the body's.
    pub fn new(shapes: &'a mut Shapes<'b>, page: &'a Page, section: &Section, part: Option<&PagePart>, story: StoryId) -> Self {
        let top = page.part().band();
        let h = page.height - top - emu_px(section.margin_bottom);
        let mut margin = Frame { x: page.body_x, y: top, w: emu_px(section.text_width()), h };
        let mut column = margin;
        if let Some(part) = part {
            let (left, w) = section.column_boxes().get(part.column as usize).map_or((0.0, margin.w), |c| (emu_px(c.0), emu_px(c.1)));
            margin.x = part.body_x - left;
            column = Frame { x: part.body_x, w, ..margin };
        }
        Floating { shapes, page, margin, column, story, behind: Vec::new(), over: Vec::new(), found: None }
    }

    /// Finds the drawings anchored in the part of `flow` within `rows`, whose top left is at (`x`, `y`) on
    /// the page. `blocks` is the story's.
    pub fn collect(&mut self, ctx: &mut Ctx, blocks: &[Block], flow: &FlowLayout, at: (f64, f64), rows: (f64, f64)) {
        let doc = self.shapes.doc;
        let Some(part) = story_part(doc, self.story) else { return };
        self.flow(ctx, &Source { part, story: blocks }, blocks, flow, at, rows, (self.column, false));
    }

    /// [`Self::collect`], without drawing them: where they are.
    pub fn find(&mut self, ctx: &mut Ctx, blocks: &[Block], flow: &FlowLayout, at: (f64, f64), rows: (f64, f64), out: &mut Vec<Drawn>) {
        self.found = Some(std::mem::take(out));
        self.collect(ctx, blocks, flow, at, rows);
        *out = self.found.take().unwrap_or_default();
    }

    /// The drawings behind the text and over it, each from the bottom one up.
    pub fn layers(mut self) -> (Vec<Item>, Vec<Item>) {
        for list in [&mut self.behind, &mut self.over] {
            sort_by(list, |a, b| a.0.total_cmp(&b.0));
        }
        let items = |list: Vec<(f64, Item)>| list.into_iter().map(|(_, item)| item).collect();
        (items(self.behind), items(self.over))
    }

    #[allow(clippy::too_many_arguments)]
    fn flow(
        &mut self,
        ctx: &mut Ctx,
        src: &Source,
        blocks: &[Block],
        flow: &FlowLayout,
        (x, y): (f64, f64),
        rows: (f64, f64),
        column: (Frame, bool),
    ) {
        let start = flow.blocks.partition_point(|b| b.bottom_y() <= rows.0 - 0.01);
        // (A table that floats can go on on this page from one before.)
        let floats = flow.floats.iter().filter(|&&i| i < start).map(|&i| &flow.blocks[i]);
        for b in floats.chain(&flow.blocks[start..]) {
            if b.top_y() >= rows.1 - 0.01 {
                break;
            }
            match b {
                BlockBox::Para(p) => self.para(ctx, src, blocks, p, (x, y), rows, column),
                BlockBox::Table(t) => {
                    // Of one that floats, the part on this page.
                    let rows = if t.anchor.is_some() { t.piece_in(rows).unwrap_or((0.0, 0.0)) } else { rows };
                    t.for_each_cell_in_y_range(rows.0 - t.y, rows.1 - t.y, |cell| {
                        let (dx, dy) = (t.x + cell.x + cell.look.margins[3], t.y + cell.y + cell.content_y);
                        let (at, w) = cell.across(rows.0 - t.y);
                        let w = w - cell.look.margins[1] - cell.look.margins[3];
                        let area = Frame { x: x + dx + at - cell.x, y: y + t.y + cell.y, w, h: cell.height };
                        self.flow(ctx, src, blocks, &cell.content, (x + dx, y + dy), (rows.0 - dy, rows.1 - dy), (area, true));
                    })
                }
                BlockBox::Preview { y: top, flow, blocks, .. } => {
                    self.flow(ctx, src, blocks, flow, (x, y + top), (rows.0 - top, rows.1 - top), column)
                }
                BlockBox::Empty { .. } => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn para(
        &mut self,
        ctx: &mut Ctx,
        src: &Source,
        blocks: &[Block],
        pb: &ParaBox,
        (x, y): (f64, f64),
        rows: (f64, f64),
        (column, in_cell): (Frame, bool),
    ) {
        let Some(p) = pos::para(blocks, &pb.path) else { return };
        let mut offset = 0;
        for (k, inline) in p.content.iter().enumerate() {
            let at = offset;
            offset += text::inline_len(inline);
            let Inline::Raw { xml } = inline else { continue };
            // One that's marked deleted goes with the marks.
            if self.shapes.specs.hide_markup && matches!(xml.local.as_str(), "del" | "moveFrom") {
                continue;
            }
            let found = found(xml);
            if !found.iter().any(|d| d.is(ns::WP, "anchor")) {
                continue;
            }
            let on = pb.layout.line_of(at, false);
            let line = &pb.layout.lines[on];
            let page = Frame { x: 0.0, y: 0.0, w: self.page.width, h: self.page.height };
            let place = Place {
                odd: self.page.shown % 2 == 1,
                page,
                margin: self.margin,
                column,
                para_y: y + (pb.y + pb.layout.placed_from(on)).max(rows.0),
                line_y: y + pb.y + line.top + line.bar().0,
                char_x: x + x_in_line(ctx, &pb.spec, line, at),
            };
            for (nth, anchor) in found.iter().enumerate().filter(|(_, d)| d.is(ns::WP, "anchor")) {
                // Drawn on the page with the line its anchor is on, or that text went around it from.
                let from_line = position(anchor, "positionV").and_then(|v| v.attr("relativeFrom")) == Some("line");
                let own =
                    pb.spec.drawings.iter().position(|f| f.at == at && f.from_line == from_line).filter(|_| wrapping(anchor).is_some());
                let i = own.map_or(on, |k| pb.layout.float_line(k, &pb.spec.drawings[k]));
                let top = pb.y + pb.layout.anchor_top(&pb.spec, i);
                if top < rows.0 - 0.01 || top >= rows.1 - 0.01 {
                    continue;
                }
                // (Its line can have gone on on the next page since.)
                let place = match pb.layout.anchor_lines.iter().find(|l| Some(l.0) == own) {
                    Some(l) if from_line => Place { line_y: y + pb.y + l.1, ..place },
                    Some(l) => Place { para_y: y + (pb.y + l.1).max(rows.0), ..place },
                    None => place,
                };
                // A drawing laid out in its table cell takes the cell for the page.
                let off = |v: &str| matches!(v, "0" | "false" | "off");
                let place = if in_cell && !anchor.attr("layoutInCell").is_some_and(off) {
                    Place { page: column, margin: column, ..place }
                } else {
                    place
                };
                self.anchor(ctx, src, anchor, matches!(anchor, Cow::Borrowed(_)), &place, (&pb.path, k, nth));
            }
        }
    }

    fn anchor(
        &mut self,
        ctx: &mut Ctx,
        src: &Source,
        anchor: &Element,
        kept: bool,
        at: &Place,
        (path, inline, nth): (&Path, usize, usize),
    ) {
        let size = extent(anchor);
        let (w, h) = (emu_px(size.0), emu_px(size.1));
        let x = display::r(at.along(position(anchor, "positionH"), true, w));
        let y = display::r(at.along(position(anchor, "positionV"), false, h));
        let order = anchor.attr("relativeHeight").and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let behind = matches!(anchor.attr("behindDoc"), Some("1" | "true" | "on"));
        if let Some(found) = &mut self.found {
            let shape = content(anchor);
            let find = |local: &str| shape.and_then(|s| s.elements().find(|e| e.local == local));
            let props = find("spPr").or_else(|| find("grpSpPr"));
            let (rot, flips) = turned(props);
            let is = |s: &str| shape.is_some_and(|e| e.local == s);
            let preset = props.and_then(|p| p.child(ns::A, "prstGeom")).and_then(|g| g.attr("prst")).unwrap_or("");
            let straight = is("wsp") && (matches!(preset, "line" | "straightConnector1") || w.min(h) < 1.0);
            let filled = props.and_then(Fill::in_children).map(|f| !matches!(f, Fill::None));
            let styled = || find("style").and_then(|s| s.child(ns::A, "fillRef")).is_some_and(|f| f.attr("idx") != Some("0"));
            let text = ["txbx", "linkedTxbx", "wordArt"].into_iter().any(|t| find(t).is_some());
            let hollow = is("wsp") && !text && !filled.unwrap_or_else(styled);
            let mut height = h;
            if find("bodyPr").is_some_and(|b| b.child(ns::A, "spAutoFit").is_some()) {
                self.shapes.drawing(ctx, &src.part, src.story, anchor, kept);
                height = self.shapes.height;
            }
            found.push(Drawn {
                id: DrawingId { path: path.clone(), inline, nth },
                x,
                y,
                w,
                h: height,
                rot,
                from: (at.span(position(anchor, "positionH"), true).0, at.span(position(anchor, "positionV"), false).0),
                behind,
                order,
                picture: is("pic"),
                hollow,
                boxed: text && find("wordArt").is_none(),
                line: straight.then_some(flips.0 != flips.1),
            });
            return;
        }
        let items = self.shapes.drawing(ctx, &src.part, src.story, anchor, kept);
        let mut placed = Vec::new();
        place(items, (x, y), (w, h), &mut placed);
        let Some(mut item) = placed.pop() else { return };
        if let Item::Group { id, .. } | Item::Image { id, .. } = &mut item {
            // For moving it on screen as it's dragged.
            *id = Some(drawing_name(path, inline, nth));
        }
        if behind { &mut self.behind } else { &mut self.over }.push((order, item));
    }
}
