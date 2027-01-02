//! Changing the slide size, as PowerPoint does. What's on the slides keeps its proportions: it gets
//! one scale, with its text, and stays centered. The scale either fits all of the old slide in the
//! new one or fills the new one with it. Layouts' and masters' placeholders, and shapes on them that
//! reach across the slide, stretch with it, and so do titles on slides, so they stay lined up.
//!
//! The numbers in files PowerPoint has resized say the same: a 13.33-inch deck made 10 inches wide has
//! 13.5-point text and 0.075-inch margins where it had 18 points and 0.1.
//!
//! While a deck is shared, a change of size is sent as only that, and every copy resizes the deck it
//! has. So text typed at the same moment stays, and is resized too ([`Change::slide`]).

use std::sync::Arc;

use office_core::drawing::Xfrm;
use office_core::formats::pptx::{chart::NewChart, chart_part, relationship_id, PRESENTATION};
use office_core::model::{
    Block, ChartEdit, ChartField, Frame, FrameContent, Inline, LineSpacing, Origin, Paragraph, RunProps, Slide, SlideSize, Table, TextBody,
};
use office_core::opc::content_types::types;
use office_core::opc::rels::{kind, Relationship};
use office_core::units::{Emu, FontSize};
use office_core::xml::{ns, Element, XmlDoc};
use office_engine::collab::{fingerprint, send_content, take_content};
use office_engine::merge;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::designs::{LAYOUT_LIST, MASTER};
use super::{art::ArtSet, SStep, SlidesView};
use crate::Template;

/// PowerPoint's limits: 1 to 56 inches.
const SIDE: std::ops::RangeInclusive<i64> = 914_400..=51_206_400;

/// The smallest and largest text a file can say, in hundredths of a point.
const SIZES: (i64, i64) = (100, 400_000);

/// What a text box's margins are when it doesn't say.
const INSETS: [(&str, i64); 4] = [("lIns", 91_440), ("tIns", 45_720), ("rIns", 91_440), ("bIns", 45_720)];
const CELL_INSETS: [(&str, i64); 4] = [("marL", 91_440), ("marR", 91_440), ("marT", 45_720), ("marB", 45_720)];

/// A change from one slide size to another.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub from: SlideSize,
    pub to: SlideSize,
    /// What's on the slides fills the new size, and may run past its edges, instead of fitting in it.
    pub fill: bool,
}

/// What a change of size changes, as it was before or after.
#[derive(Clone, Debug)]
pub struct Deck {
    pub(super) size: SlideSize,
    /// The presentation's `defaultTextStyle`.
    text: Option<Element>,
    /// Each layout's and master's markup, by part.
    templates: Vec<(String, Arc<XmlDoc>)>,
    /// They as slides, when that's what they were here, for taking the change back.
    designs: Vec<Slide>,
    /// Charts on layouts and masters with their text resized, which `templates` name.
    charts: Vec<LayoutChart>,
    pub(super) slides: Vec<Slide>,
}

/// A layout's chart in a part of its own, and the layout's relationship to it.
#[derive(Clone, Debug)]
struct LayoutChart {
    layout: String,
    rel: Relationship,
    chart: NewChart,
}

impl Deck {
    pub(super) fn with_slides(&self, slides: Vec<Slide>) -> Deck {
        Deck { slides, ..self.clone() }
    }

    /// The deck, only with the layouts nobody changed from `made` to `now`.
    pub(super) fn unchanged(&self, made: &Deck, now: &Deck) -> Deck {
        let find = |d: &Deck, part: &str| d.templates.iter().find(|(p, _)| p == part).map(|(_, xml)| xml.clone());
        let kept = |part: &str| find(made, part).zip(find(now, part)).is_some_and(|(a, b)| same_but_list(&a, &b));
        Deck { templates: self.templates.iter().filter(|(part, _)| kept(part)).cloned().collect(), ..self.clone() }
    }

    /// Whether the layouts, masters and default text are the same in both.
    pub(super) fn same_designs(&self, other: &Deck) -> bool {
        let mut pairs = self.templates.iter().zip(&other.templates);
        self.text == other.text && pairs.all(|((_, a), (_, b))| Arc::ptr_eq(a, b) || same_markup(a, b))
    }

    /// The layout or master `part`, as a slide.
    pub(super) fn design(&self, part: &str) -> Option<&Slide> {
        self.designs.iter().find(|s| s.part.as_deref() == Some(part))
    }

    pub(super) fn approx_bytes(&self) -> usize {
        self.slides.iter().map(super::approx_slide_bytes).sum::<usize>()
            + self.templates.iter().map(|(_, xml)| xml.root.approx_bytes()).sum::<usize>()
    }
}

impl Change {
    /// The change that takes this one back.
    pub(super) fn back(self) -> Change {
        Change { from: self.to, to: self.from, fill: !self.fill }
    }

    fn stretch(&self) -> (f64, f64) {
        (self.to.width.0 as f64 / self.from.width.0 as f64, self.to.height.0 as f64 / self.from.height.0 as f64)
    }

    fn scale(&self) -> f64 {
        let (x, y) = self.stretch();
        if self.fill {
            x.max(y)
        } else {
            x.min(y)
        }
    }

    /// A slide as it is after the change.
    pub(super) fn slide(&self, slide: &Slide) -> Slide {
        // Text that was moved from where its layout has it goes with what's drawn beside it, such as
        // boxes around it, or else with the text that's still there. Titles and footers always stay with
        // other slides'.
        let drawn = slide.frames.iter().any(|f| !holds_text(f));
        let stretches = |f: &Frame| {
            let kind = f.placeholder.as_ref().and_then(|p| p.kind.as_deref()).unwrap_or("obj");
            holds_text(f) && (!drawn || matches!(crate::templates::family(kind), "title" | "other"))
        };
        let mut out = Slide { frames: slide.frames.iter().map(|f| self.frame(f, stretches(f))).collect(), ..slide.clone() };
        super::comments::resize(&mut out, self.stretch(), self.scale());
        out
    }

    /// A slide someone changed (`live`, resized already) while another copy put it back to `to` from
    /// `base`. A frame they changed too, that's in `to` only for not having rounded, isn't a change.
    fn merged(self, base: &Slide, live: &Slide, to: &Slide) -> Option<Slide> {
        let (was, again) = (self.slide(base), self.back().slide(to));
        let mut to = to.clone();
        for f in &mut to.frames {
            let find = |s: &Slide| s.frames.iter().find(|x| x.id == f.id).cloned();
            if let (Some(b), Some(a), Some(w)) = (find(base), find(&again), find(&was)) {
                let theirs = find(live).is_none_or(|l| !merge::same(&l, &w));
                if theirs && merge::same(&a, &b) {
                    *f = w;
                }
            }
        }
        super::collab::merge_slide(&was, live, &to, false)
    }

    /// A slide of an older change's after this one. `exact` is the deck around a change that put back
    /// what was, which has its frames as they are now.
    fn older(&self, slide: &Slide, exact: Option<(&Deck, &Deck)>) -> Slide {
        let mut out = self.slide(slide);
        let of = |d: &Deck| d.slides.iter().find(|s| s.part.is_some() && s.part == slide.part).cloned();
        let Some((was, now)) = exact.and_then(|(was, now)| of(was).zip(of(now))) else { return out };
        // Not one it changed more than the size of, as undoing an agent's changes does.
        let again = self.back().slide(&now);
        for (f, out) in slide.frames.iter().zip(&mut out.frames) {
            let find = |s: &Slide| s.frames.iter().find(|x| x.id == f.id).cloned();
            let only_size = |w: &Frame| merge::same(w, f) && find(&again).is_some_and(|a| merge::same(&a, w));
            if let Some(new) = find(&was).filter(only_size).and(find(&now)) {
                *out = new;
            }
        }
        out
    }

    fn slides(&self, slides: &[Slide]) -> Vec<Slide> {
        slides.iter().map(|s| self.slide(s)).collect()
    }

    fn frame(&self, frame: &Frame, stretches: bool) -> Frame {
        let k = self.scale();
        let mut f = frame.clone();
        scale_frame(&mut f, k);
        if let (Some(x), Some(was)) = (&mut f.shape.xfrm, &frame.shape.xfrm) {
            if stretches {
                *x = self.stretched(was);
            } else if f.placeholder.is_some() && matches!(f.content, FrameContent::Picture { .. }) {
                *x = self.about_middle(was, x.width, x.height);
            } else {
                x.x.0 += ((self.to.width.0 as f64 - self.from.width.0 as f64 * k) / 2.0).round() as i64;
                x.y.0 += ((self.to.height.0 as f64 - self.from.height.0 as f64 * k) / 2.0).round() as i64;
            }
        }
        f
    }

    /// A box stretched with the slide. One lying on its side is as wide as it's tall there.
    fn stretched(&self, x: &Xfrm) -> Xfrm {
        let (sx, sy) = self.stretch();
        if !lies_on_side(x) {
            return Xfrm { x: by(x.x, sx), y: by(x.y, sy), width: by(x.width, sx), height: by(x.height, sy), ..x.clone() };
        }
        self.about_middle(x, by(x.width, sy), by(x.height, sx))
    }

    /// A box with the new size, its middle where the stretched slide has it.
    fn about_middle(&self, x: &Xfrm, width: Emu, height: Emu) -> Xfrm {
        let (sx, sy) = self.stretch();
        let at =
            |start: Emu, side: Emu, s: f64, now: Emu| Emu(((start.0 as f64 + side.0 as f64 / 2.0) * s - now.0 as f64 / 2.0).round() as i64);
        Xfrm { x: at(x.x, x.width, sx, width), y: at(x.y, x.height, sy, height), width, height, ..x.clone() }
    }

    /// A layout's or master's markup after the change.
    fn template(&self, xml: &XmlDoc) -> XmlDoc {
        let k = self.scale();
        let mut xml = xml.clone();
        let master = xml.root.is(ns::P, "sldMaster");
        scale_markup(&mut xml.root, k);
        let Some(tree) = xml.root.child_mut(ns::P, "cSld").and_then(|c| c.child_mut(ns::P, "spTree")) else { return xml };
        for shape in tree.elements_mut().filter(|e| !(e.is(ns::P, "nvGrpSpPr") || e.is(ns::P, "grpSpPr") || e.is(ns::P, "extLst"))) {
            let placeholder = shape
                .elements()
                .find(|e| e.in_ns(ns::P) && e.local.starts_with("nv"))
                .is_some_and(|nv| nv.path(ns::P, &["nvPr", "ph"]).is_some());
            if (master || !placeholder) && k != 1.0 {
                each_text_body(shape, &mut |pr| own_insets(pr, &INSETS, k));
            }
            // A wrapped shape has one in each version.
            let wrapped = shape.in_ns(ns::MC);
            let versions: Vec<&mut Element> =
                if wrapped { shape.elements_mut().flat_map(|v| v.elements_mut()).collect() } else { vec![shape] };
            for shape in versions {
                let stretches = placeholder || self.stretches(shape);
                let Some(at) = shape_xfrm_mut(shape) else { continue };
                let was = Xfrm::parse(at);
                let to = if stretches { self.stretched(&was) } else { self.about_middle(&was, by(was.width, k), by(was.height, k)) };
                let new = to.to_xml(ns::A);
                (at.attrs, at.children) = (new.attrs, new.children);
            }
        }
        xml
    }

    /// Whether a shape on a layout or master that isn't a placeholder stretches with the slide, as a
    /// bar or a line does. A picture, a group or a circle (a logo, say) keeps its proportions, unless it
    /// goes all the way across.
    fn stretches(&self, shape: &Element) -> bool {
        let round =
            shape.path(ns::P, &["spPr"]).and_then(|s| s.child(ns::A, "prstGeom")).is_some_and(|g| g.attr("prst") == Some("ellipse"));
        let plain = (shape.is(ns::P, "sp") || shape.is(ns::P, "cxnSp")) && !round;
        plain
            || shape_xfrm(shape).map(Xfrm::parse).is_some_and(|x| {
                x.width.0 as f64 >= self.from.width.0 as f64 * 0.95 || x.height.0 as f64 >= self.from.height.0 as f64 * 0.95
            })
    }

    /// The presentation's default text style after the change. Without one, text is 18 points.
    fn text(&self, style: Option<&Element>) -> Option<Element> {
        let k = self.scale();
        if k == 1.0 {
            return style.cloned();
        }
        let mut style = style.cloned().unwrap_or_else(|| {
            (1..=9).fold(Element::new(ns::P, "defaultTextStyle"), |el, n| {
                let size = Element::new(ns::A, "defRPr").with_attr("", "sz", "1800");
                el.with_child(Element::new(ns::A, &format!("lvl{n}pPr")).with_child(size))
            })
        });
        scale_markup(&mut style, k);
        Some(style)
    }

    /// A layout's or master's markup of an older change's after this one, as [`Self::older`] has slides.
    pub(super) fn older_template(&self, part: &str, xml: &XmlDoc, exact: Option<(&Deck, &Deck)>) -> XmlDoc {
        let mut out = self.template(xml);
        let of = |d: &Deck| d.templates.iter().find(|(p, _)| p == part).map(|(_, xml)| xml.clone());
        let Some((was, now)) = exact.and_then(|(was, now)| of(was).zip(of(now))) else { return out };
        if same_but_list(&was, xml) {
            return (*with_list(&now, xml)).clone();
        }
        let tree =
            |xml: &XmlDoc| xml.root.path(ns::P, &["cSld", "spTree"]).map(|t| t.elements().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let (old, was, now) = (tree(xml), tree(&was), tree(&now));
        let shapes = out.root.child_mut(ns::P, "cSld").and_then(|c| c.child_mut(ns::P, "spTree"));
        for (shape, old) in shapes.into_iter().flat_map(|t| t.elements_mut()).zip(&old) {
            if let Some(new) = was.iter().position(|w| w.same_content(old)).filter(|_| was.len() == now.len()).map(|i| &now[i]) {
                *shape = new.clone();
            }
        }
        out
    }

    fn deck(&self, deck: &Deck) -> Deck {
        Deck {
            size: self.to,
            text: self.text(deck.text.as_ref()),
            templates: deck.templates.iter().map(|(part, xml)| (part.clone(), Arc::new(self.template(xml)))).collect(),
            designs: Vec::new(),
            charts: Vec::new(),
            slides: self.slides(&deck.slides),
        }
    }
}

/// Whether a frame is a placeholder for text.
fn holds_text(f: &Frame) -> bool {
    f.placeholder.is_some() && matches!(f.content, FrameContent::Shape { connector: false, .. })
}

fn by(v: Emu, k: f64) -> Emu {
    Emu((v.0 as f64 * k).round() as i64)
}

fn lies_on_side(x: &Xfrm) -> bool {
    (45.0..135.0).contains(&x.rotation.degrees().rem_euclid(180.0))
}

fn shape_xfrm(shape: &Element) -> Option<&Element> {
    shape.elements().find_map(|e| if e.local == "xfrm" { Some(e) } else { e.child(ns::A, "xfrm") })
}

fn shape_xfrm_mut(shape: &mut Element) -> Option<&mut Element> {
    shape.elements_mut().find_map(|e| if e.local == "xfrm" { Some(e) } else { e.child_mut(ns::A, "xfrm") })
}

/// Scales a frame and all that's in it, text too, about the slide's corner.
fn scale_frame(f: &mut Frame, k: f64) {
    if k == 1.0 {
        return;
    }
    if let Some(x) = &mut f.shape.xfrm {
        (x.x, x.y, x.width, x.height) = (by(x.x, k), by(x.y, k), by(x.width, k), by(x.height, k));
        if let Some((cx, cy, cw, ch)) = &mut x.child {
            (*cx, *cy, *cw, *ch) = (by(*cx, k), by(*cy, k), by(*cw, k), by(*ch, k));
        }
    }
    if let Some(w) = f.shape.line.as_mut().and_then(|l| l.width.as_mut()) {
        *w = by(*w, k);
    }
    scale_origin(&mut f.origin, k);
    let placeholder = f.placeholder.is_some();
    match &mut f.content {
        FrameContent::Shape { text: Some(body), .. } => scale_body(body, k, placeholder),
        FrameContent::Shape { text: None, .. } => {}
        FrameContent::Picture { image } => (image.width, image.height) = (by(image.width, k), by(image.height, k)),
        FrameContent::Table { table } => scale_table(table, k),
        FrameContent::Group { frames } => frames.iter_mut().for_each(|f| scale_frame(f, k)),
        // Its box is the frame's, and the writer moves what's in it along.
        FrameContent::Raw { xml, edits, .. } => {
            if office_core::formats::pptx::chart_element(xml).is_some() {
                scale_chart(edits, k);
            }
        }
    }
}

/// A chart's text is in a part of its own, so how much bigger it is is one of the frame's edits to it.
fn scale_chart(edits: &mut Vec<ChartEdit>, k: f64) {
    let is = |e: &ChartEdit| e.field == ChartField::TextScale;
    let had = edits.iter().find(|e| is(e)).and_then(|e| e.value.parse::<f64>().ok()).unwrap_or(1.0);
    edits.retain(|e| !is(e));
    let now = had * k;
    if (now - 1.0).abs() > 1e-6 {
        edits.push(ChartEdit { field: ChartField::TextScale, series: 0, point: 0, value: format!("{now:.9}") });
    }
}

fn scale_body(body: &mut TextBody, k: f64, placeholder: bool) {
    let mut origin = body.origin.get().cloned().unwrap_or_else(|| {
        Element::new(ns::P, "txBody").with_child(Element::new(ns::A, "bodyPr")).with_child(Element::new(ns::A, "lstStyle"))
    });
    scale_markup(&mut origin, k);
    if !placeholder {
        own_insets(origin.child_or_insert(ns::A, "bodyPr"), &INSETS, k);
    }
    body.origin = Origin::new(origin);
    body.paragraphs.iter_mut().for_each(|p| scale_paragraph(p, k));
}

fn scale_table(table: &mut Table, k: f64) {
    scale_origin(&mut table.origin, k);
    table.columns.iter_mut().for_each(|w| *w = by(*w, k));
    for row in &mut table.rows {
        row.height = row.height.map(|h| by(h, k));
        scale_origin(&mut row.origin, k);
        for cell in &mut row.cells {
            let mut origin = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "tc"));
            scale_markup(&mut origin, k);
            if origin.child(ns::A, "tcPr").is_none() {
                origin.place(Element::new(ns::A, "tcPr"), &[&["txBody"], &["tcPr"], &["extLst"]]);
            }
            own_insets(origin.child_or_insert(ns::A, "tcPr"), &CELL_INSETS, k);
            cell.origin = Origin::new(origin);
            for b in &mut cell.blocks {
                if let Block::Paragraph(p) = b {
                    scale_paragraph(p, k);
                }
            }
        }
    }
}

fn scale_paragraph(p: &mut Paragraph, k: f64) {
    let size = |r: &mut RunProps| r.size = r.size.map(|s| FontSize(by(Emu(s.0.into()), k).0.clamp(SIZES.0, SIZES.1) as u32));
    let props = &mut p.props;
    for v in [&mut props.indent_start, &mut props.indent_end, &mut props.indent_first_line, &mut props.space_before, &mut props.space_after]
    {
        *v = v.map(|v| by(v, k));
    }
    props.line_spacing = props.line_spacing.map(|l| match l {
        LineSpacing::Multiple(p) => LineSpacing::Multiple(p),
        LineSpacing::Exactly(e) => LineSpacing::Exactly(by(e, k)),
        LineSpacing::AtLeast(e) => LineSpacing::AtLeast(by(e, k)),
    });
    if let Some(mark) = &mut p.mark {
        size(mark);
    }
    scale_origin(&mut p.origin, k);
    for i in &mut p.content {
        match i {
            Inline::Text(r) => {
                size(&mut r.props);
                scale_origin(&mut r.origin, k);
            }
            Inline::Raw { xml } => {
                scale_markup(xml, k);
            }
            Inline::Break { .. } | Inline::Image(_) => {}
        }
    }
}

/// Scales what an origin says. One that says nothing about size stays the one it is, so that the text
/// typed in it still merges.
fn scale_origin(origin: &mut Origin, k: f64) {
    let Some(el) = origin.get() else { return };
    let mut scaled = el.clone();
    if scale_markup(&mut scaled, k) {
        *origin = Origin::new(scaled);
    }
}

/// Scales every size DrawingML gives in `el`'s markup besides boxes: text, its margins and spacing,
/// lines, table cells and effects. Returns whether there was one.
fn scale_markup(el: &mut Element, k: f64) -> bool {
    let mut changed = false;
    if k == 1.0 {
        return false;
    }
    if el.in_ns(ns::A) {
        let names: &[&str] = match el.local.as_str() {
            "rPr" | "defRPr" | "endParaRPr" => &["sz", "spc"],
            "spcPts" | "buSzPts" => &["val"],
            "tab" => &["pos"],
            "bodyPr" => &["lIns", "tIns", "rIns", "bIns", "spcCol"],
            "ln" | "lnL" | "lnR" | "lnT" | "lnB" | "lnTlToBr" | "lnBlToTr" | "uLn" | "gridCol" => &["w"],
            "tr" => &["h"],
            "tcPr" => &["marL", "marR", "marT", "marB"],
            "outerShdw" | "innerShdw" | "prstShdw" | "reflection" | "blur" => &["blurRad", "dist", "rad"],
            "glow" | "softEdge" => &["rad"],
            name if name == "pPr" || name == "defPPr" || (name.starts_with("lvl") && name.ends_with("pPr")) => {
                &["marL", "marR", "indent", "defTabSz"]
            }
            _ => &[],
        };
        for name in names {
            // Strict files can give a length with its unit.
            let Some(v) = el.attr(name).and_then(|v| Emu::parse(v, 1)) else { continue };
            let v = by(v, k).0;
            let size = *name == "sz" || el.local.as_str() == "buSzPts";
            el.set_attr("", name, if size { v.clamp(SIZES.0, SIZES.1) } else { v }.to_string());
            changed = true;
        }
    }
    for child in el.elements_mut() {
        changed |= scale_markup(child, k);
    }
    changed
}

/// Writes out the margins `pr` leaves at their defaults, scaled.
fn own_insets(pr: &mut Element, insets: &[(&str, i64)], k: f64) {
    for (name, default) in insets {
        if pr.attr(name).is_none() {
            pr.set_attr("", name, by(Emu(*default), k).0.to_string());
        }
    }
}

/// Every text body's `a:bodyPr` under `el`.
fn each_text_body(el: &mut Element, cb: &mut dyn FnMut(&mut Element)) {
    if el.is(ns::P, "txBody") {
        cb(el.child_or_insert(ns::A, "bodyPr"));
        return;
    }
    el.elements_mut().for_each(|e| each_text_body(e, cb));
}

fn same_markup(a: &XmlDoc, b: &XmlDoc) -> bool {
    a.root.same_content(&b.root)
}

/// Whether two are the same but for a master's list of layouts, which has nothing to do with its size.
fn same_but_list(a: &XmlDoc, b: &XmlDoc) -> bool {
    let bare = |xml: &XmlDoc| {
        let mut root = xml.root.clone();
        root.remove_children(ns::P, LAYOUT_LIST);
        root
    };
    same_markup(a, b) || a.root.is(ns::P, "sldMaster") && bare(a).same_content(&bare(b))
}

/// `xml` with the list of layouts `of` has.
fn with_list(xml: &Arc<XmlDoc>, of: &XmlDoc) -> Arc<XmlDoc> {
    let list = |xml: &XmlDoc| xml.root.child(ns::P, LAYOUT_LIST).cloned();
    let to = list(of);
    if to == list(xml) {
        return xml.clone();
    }
    let mut xml = (**xml).clone();
    xml.root.remove_children(ns::P, LAYOUT_LIST);
    if let Some(list) = to {
        xml.root.place(list, MASTER);
    }
    Arc::new(xml)
}

impl SlidesView {
    pub(super) fn slide_size(&self) -> SlideSize {
        match &self.doc.body {
            office_core::model::Body::Slides { size, .. } => *size,
            _ => SlideSize::default(),
        }
    }

    /// Makes the slides another size, in EMUs. With `fill`, what's on them fills the new size instead
    /// of fitting in it. Returns whether the size changed.
    pub fn set_size(&mut self, width: i64, height: i64, fill: bool) -> bool {
        let to = SlideSize { width: Emu(width.clamp(*SIDE.start(), *SIDE.end())), height: Emu(height.clamp(*SIDE.start(), *SIDE.end())) };
        let from = self.slide_size();
        if to == from || from.width.0 <= 0 || from.height.0 <= 0 {
            return false;
        }
        self.end_edit();
        self.release_caret_bullet();
        let sel = self.sel.clone();
        let step = self.resize(Change { from, to, fill });
        self.record(vec![step], sel, None);
        true
    }

    fn deck_now(&self) -> Deck {
        let pkg = self.doc.package.as_ref();
        let parts = crate::ppt(&self.doc).into_iter().flat_map(|p| &p.templates).map(|t| t.part.clone());
        Deck {
            size: self.slide_size(),
            text: self.doc.origin.get().and_then(|o| o.child(ns::P, "defaultTextStyle")).cloned(),
            templates: parts.filter_map(|part| pkg?.xml_shared(&part).ok().map(|xml| (part, xml))).collect(),
            designs: pkg.and_then(|_| crate::ppt(&self.doc)).map(|p| p.designs.clone()).unwrap_or_default(),
            charts: Vec::new(),
            slides: self.slides().to_vec(),
        }
    }

    /// The deck as it is now, and resized.
    fn resized(&self, change: Change) -> (Deck, Deck) {
        let before = self.deck_now();
        let (x, y) = change.stretch();
        if x == y {
            let mut after = change.deck(&before);
            self.resize_layout_charts(&mut after, change);
            return (before, after);
        }
        // A picture that's where its layout puts it would be stretched along, so it gets its own place.
        let mut placed = before.clone();
        for slide in &mut placed.slides {
            let was = slide.clone();
            for f in slide.frames.iter_mut().filter(|f| f.placeholder.is_some() && matches!(f.content, FrameContent::Picture { .. })) {
                f.shape.xfrm = crate::resolve_xfrm(&self.doc, &was, f);
            }
        }
        let mut after = change.deck(&placed);
        self.resize_layout_charts(&mut after, change);
        (before, after)
    }

    /// Gives layouts' charts parts with their text resized. A slide's keep that with their other changes
    /// ([`scale_chart`]).
    fn resize_layout_charts(&self, deck: &mut Deck, change: Change) {
        let Some(pkg) = self.doc.package.as_ref().filter(|_| change.scale() != 1.0) else { return };
        fn each(el: &mut Element, cb: &mut dyn FnMut(&mut Element)) {
            if (el.in_ns(ns::C) || el.in_ns(ns::CX)) && el.local.as_str() == "chart" {
                cb(el);
            }
            el.elements_mut().for_each(|e| each(e, cb));
        }
        let mut charts = Vec::new();
        for (layout, xml) in &mut deck.templates {
            let has = pkg.rels_shared(layout).is_ok_and(|rels| rels.0.iter().any(|r| r.is(kind::CHART) || r.is("chartEx")));
            if !has {
                continue;
            }
            each(&mut Arc::make_mut(xml).root, &mut |el| {
                let Some(source) = chart_part(pkg, layout, el) else { return };
                let had = el.attr_ns(ns::R, "id").and_then(|id| pkg.rels_shared(layout).ok()?.get(id).cloned());
                let Some((had, chart)) = had.zip(NewChart::scaled(pkg, &source, change.scale())) else { return };
                let target = office_core::opc::names::relative(layout, &chart.part);
                let rel = Relationship { id: relationship_id(&had.rel_type, &target), target, ..had };
                el.set_attr(ns::R, "id", &rel.id);
                charts.push(LayoutChart { layout: layout.clone(), rel, chart });
            });
        }
        deck.charts = charts;
    }

    /// Resizes the deck as it is now.
    pub(super) fn resize(&mut self, change: Change) -> SStep {
        let (before, after) = self.resized(change);
        self.put_deck(&after);
        SStep::Resize { change, before: Arc::new(before), after: Arc::new(after), exact: false }
    }

    /// The step that would make the slides `to`, without taking it.
    pub(super) fn resize_to(&self, to: SlideSize, fill: bool) -> Option<SStep> {
        let change = Change { from: self.slide_size(), to, fill };
        let (before, after) = self.resized(change);
        (change.from != to).then(|| SStep::Resize { change, before: Arc::new(before), after: Arc::new(after), exact: false })
    }

    pub(super) fn put_deck(&mut self, deck: &Deck) {
        if let office_core::model::Body::Slides { size, slides } = &mut self.doc.body {
            *size = deck.size;
            *slides = deck.slides.clone();
        }
        let now = self.doc.origin.get().and_then(|o| o.child(ns::P, "defaultTextStyle"));
        if now != deck.text.as_ref() {
            let mut pres = self.doc.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "presentation"));
            pres.remove_children(ns::P, "defaultTextStyle");
            if let Some(style) = &deck.text {
                pres.place(style.clone(), PRESENTATION);
            }
            self.doc.origin = Origin::new(pres);
        }
        crate::ppt_mut(&mut self.doc).default_text = crate::templates::levels(deck.text.as_ref());
        if let Some(pkg) = &mut self.doc.package {
            for c in &deck.charts {
                c.chart.put(pkg);
                if let Ok(mut rels) = pkg.rels(&c.layout) {
                    rels.add_as(c.rel.clone());
                    pkg.put_rels(&c.layout, &rels);
                }
            }
        }
        self.put_templates(deck.templates.iter().map(|(part, xml)| (part, xml)));
        for (part, slide) in deck.designs.iter().filter_map(|s| Some((s.part.as_deref()?, s))) {
            if let Some(at) = self.design_index(part) {
                if let Some(s) = crate::ppt_mut(&mut self.doc).designs.get_mut(at) {
                    *s = slide.clone();
                }
            }
        }
        // The page reads the size again with the theme.
        self.theme_ver += 1;
        self.touch_all();
    }

    /// Puts layouts' and masters' markup, where it isn't what they have.
    pub(super) fn put_templates<'a>(&mut self, templates: impl Iterator<Item = (&'a String, &'a Arc<XmlDoc>)>) {
        let mut changed = Vec::new();
        if let Some(pkg) = &mut self.doc.package {
            for (part, xml) in templates {
                if !pkg.has(part) || pkg.xml_shared(part).is_ok_and(|now| Arc::ptr_eq(&now, xml) || same_markup(&now, xml)) {
                    continue;
                }
                let kind = pkg.content_type(part).unwrap_or(types::PPTX_LAYOUT).to_string();
                let Ok(was) = pkg.xml_shared(part) else { continue };
                pkg.put_xml(part, xml, &kind);
                changed.push((part.clone(), was, xml.clone()));
            }
        }
        self.templates_changed(&changed);
    }

    /// Reads layouts and masters again whose markup changed.
    pub(super) fn templates_changed(&mut self, parts: &[super::footers::Changed]) {
        if parts.is_empty() {
            return;
        }
        if let Some(pkg) = self.doc.package.clone() {
            for t in &mut crate::ppt_mut(&mut self.doc).templates {
                if let Some(new) = parts.iter().any(|(part, ..)| *part == t.part).then(|| Template::read(&pkg, &t.part).ok()).flatten() {
                    *t = new;
                }
            }
        }
        self.art = ArtSet::read(&self.doc);
        self.cache.clear();
        self.designs_changed(parts);
    }

    /// The deck as `now`, where it's still as `from` says, and otherwise resized from what it is.
    /// The second is whether anything had to be.
    fn deck_back(&self, change: Change, from: &Deck, now: &Deck) -> (Deck, bool) {
        let (live, mut out) = self.resized(change);
        let mut other = false;
        if live.text == from.text {
            out.text = now.text.clone();
        }
        for ((part, is), (_, to)) in live.templates.iter().zip(&mut out.templates) {
            let find = |d: &Deck| d.templates.iter().find(|(p, _)| p == part).map(|(_, xml)| xml.clone());
            match find(from).filter(|was| Arc::ptr_eq(was, is) || same_but_list(was, is)).and(find(now)) {
                Some(xml) => *to = with_list(&xml, is),
                None => other = true,
            }
        }
        for (i, (is, to)) in live.slides.iter().zip(&mut out.slides).enumerate() {
            let of = |d: &Deck| match &is.part {
                Some(_) => d.slides.iter().position(|s| s.part == is.part),
                None => (i < d.slides.len() && live.slides.len() == d.slides.len()).then_some(i),
            };
            let Some((was, new)) = of(from).zip(of(now)).map(|(a, b)| (&from.slides[a], &now.slides[b])) else {
                other = true;
                continue;
            };
            if merge::same(was, is) {
                *to = new.clone();
                continue;
            }
            other = true;
            for (f, to) in is.frames.iter().zip(&mut to.frames) {
                let find = |s: &Slide| s.frames.iter().find(|x| x.id == f.id).cloned();
                if let Some(new) = find(was).filter(|was| merge::same(was, f)).and(find(new)) {
                    *to = new;
                }
            }
        }
        (out, other)
    }

    /// The step that takes back an agent's change of size from `was` to `made`, with `slides` where it
    /// has them.
    pub(super) fn size_without(&self, change: Change, was: &Deck, made: &Deck, slides: &[Slide]) -> SStep {
        let back = change.back();
        // The layouts as they were, unless they've changed since.
        let (mut after, _) = self.deck_back(back, made, was);
        let before = self.deck_now();
        for s in &mut after.slides {
            if let Some(old) = slides.iter().find(|x| s.part.is_some() && x.part == s.part) {
                // Its section is put back apart from it.
                *s = Slide { section: s.section.take(), ..old.clone() };
            }
        }
        SStep::Resize { change: back, before: Arc::new(before), after: Arc::new(after), exact: true }
    }

    /// Undoes or redoes a change of size, while the size is still what it made it. What's changed since
    /// is resized as it is. With `whole`, nothing may have.
    pub(super) fn resize_back(&mut self, change: Change, from: &Deck, now: &Deck, whole: bool) -> Option<SStep> {
        if self.slide_size() != change.from {
            return None;
        }
        let (after, other) = self.deck_back(change, from, now);
        if whole && other {
            return None;
        }
        let before = self.deck_now();
        self.put_deck(&after);
        Some(SStep::Resize { change, before: Arc::new(before), after: Arc::new(after), exact: true })
    }

    /// Resizing as it's sent: only what to do. Undoing one sends what it was too, since resizing back
    /// rounds.
    pub(super) fn send_resize(&self, change: &Change, before: &Deck, after: &Deck, exact: bool) -> Value {
        // A saved copy has only the charts layouts show, not the ones this goes back to.
        if self.taking_recovery && exact && !(before.charts.is_empty() && after.charts.is_empty()) {
            return Value::Null;
        }
        let mut out = json!({ "k": "resize", "change": change });
        if exact {
            let markup = |xml: &XmlDoc| xml.root.to_xml_string();
            let slides = before.slides.iter().zip(&after.slides);
            out["text"] = json!([fingerprint(&before.text), after.text.as_ref().map(Element::to_xml_string)]);
            out["templates"] = before
                .templates
                .iter()
                .zip(&after.templates)
                .filter(|((_, a), (_, b))| !Arc::ptr_eq(a, b))
                .map(|((part, was), (_, now))| json!([part, fingerprint(&markup(was)), markup(now)]))
                .collect();
            out["slides"] = slides.map(|(a, b)| json!([a.part, fingerprint(a), send_content(a, b)])).collect();
        }
        out
    }

    /// Someone who changed the size first beats a second one: resizing twice would do both.
    pub(super) fn take_resize(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        // As slides on every copy, for changes to them made meanwhile to merge with.
        self.load_designs();
        let change: Change = serde_json::from_value(step["change"].clone()).ok()?;
        let sides = [change.from.width.0, change.from.height.0, change.to.width.0, change.to.height.0];
        if self.slide_size() != change.from || sides.iter().any(|s| *s <= 0 || *s > *SIDE.end() * 4) {
            return None;
        }
        let Some(slides) = step["slides"].as_array() else { return Some(self.resize(change)) };
        let (before, mut after) = self.resized(change);
        if step["text"][0].as_str() == Some(fingerprint(&before.text).as_str()) {
            after.text = step["text"][1].as_str().and_then(|x| office_core::xml::parse_element(x).ok());
            // As a part of the presentation, which has them.
            after.text.iter_mut().for_each(super::commands::drop_ns_decls);
        }
        for t in step["templates"].as_array().into_iter().flatten() {
            let at = before.templates.iter().position(|(part, _)| t[0].as_str() == Some(part));
            let Some(at) = at.filter(|&i| t[1].as_str() == Some(fingerprint(&before.templates[i].1.root.to_xml_string()).as_str())) else {
                continue;
            };
            if let Some(root) = t[2].as_str().and_then(|x| office_core::xml::parse_element(x).ok()) {
                after.templates[at].1 = Arc::new(XmlDoc::new(root));
            }
        }
        for (i, s) in slides.iter().enumerate() {
            let at = match s[0].as_str() {
                Some(part) => before.slides.iter().position(|x| x.part.as_deref() == Some(part)),
                None => (before.slides.len() == slides.len()).then_some(i),
            };
            let Some(at) = at else { continue };
            let live = &before.slides[at];
            // What others did to the slide meanwhile merges with what this puts back.
            let base = since.into_iter().flatten().filter(|(own, _)| !own).find_map(|(_, step)| {
                let was: &[Slide] = match step {
                    SStep::Slide { before, .. } => std::slice::from_ref(&**before),
                    SStep::Deck { before, .. } => before,
                    _ => &[],
                };
                was.iter().find(|x| x.part.is_some() && x.part == live.part && !merge::same(*x, live))
            });
            let is = |slide: &Slide| s[1].as_str() == Some(fingerprint(slide).as_str());
            match base {
                None if is(live) => {
                    if let Some(slide) = take_content(live, &s[2]) {
                        after.slides[at] = slide;
                    }
                }
                Some(base) if is(base) => {
                    if let Some(merged) = take_content(base, &s[2]).and_then(|slide| change.merged(base, &after.slides[at], &slide)) {
                        after.slides[at] = merged;
                    }
                }
                _ => {}
            }
        }
        // Slides stay in the sections they're in now.
        after.slides.iter_mut().zip(&before.slides).for_each(|(s, now)| s.section.clone_from(&now.section));
        self.put_deck(&after);
        Some(SStep::Resize { change, before: Arc::new(before), after: Arc::new(after), exact: true })
    }
}

impl SStep {
    /// Has a change of size make layouts, masters and the default text what they are in `view`.
    pub(super) fn put_designs(&mut self, view: &SlidesView) {
        let SStep::Resize { after, .. } = self else { return };
        let (deck, after) = (view.deck_now(), Arc::make_mut(after));
        for (part, xml) in &mut after.templates {
            if let Some((_, was)) = deck.templates.iter().find(|(p, _)| p == part) {
                *xml = with_list(was, xml);
            }
        }
        after.text = deck.text;
        // The others still name the charts made for them.
        after.charts.retain(|c| !deck.templates.iter().any(|(p, _)| *p == c.layout));
    }

    /// Resizes what a step was before and after, past someone else's change of size, so that undo finds
    /// its slides as they are.
    pub(super) fn resize(&mut self, change: Change, exact: Option<(&Deck, &Deck)>) {
        let one = |s: &mut Arc<Slide>| *s = Arc::new(change.older(s, exact));
        let all = |list: &mut Vec<Slide>| list.iter_mut().for_each(|s| *s = change.older(s, exact));
        match self {
            SStep::Slide { before, after, .. } => [before, after].into_iter().for_each(one),
            SStep::Deck { before, after } => [before, after].into_iter().for_each(all),
            _ => {}
        }
    }
}

/// The changes of size by others in `since`: what was made without them has to be resized too.
pub(super) fn resized(since: Option<&[(bool, &SStep)]>) -> Vec<Change> {
    let others = since.into_iter().flatten().filter(|(own, _)| !own);
    others.filter_map(|(_, s)| if let SStep::Resize { change, .. } = s { Some(*change) } else { None }).collect()
}
