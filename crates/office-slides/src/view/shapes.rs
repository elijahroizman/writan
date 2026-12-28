//! Shapes: new ones, one made into another, and the handles that change how one looks.

use std::borrow::Cow;

use office_core::drawing::{Color, Fill, Line, ShapeProps, Xfrm};
use office_core::model::{Frame, FrameContent, Origin};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::geometry;
use office_engine::geometry::freeform::{self, Freeform};
use office_engine::measure::Measurer;
use serde::Serialize;

use super::clicks::{put_click, show_jump};
use super::commands::{centered_text, for_each_shape, px_emu, shape_style, xfrm_of};
use super::draw::Boxed;
use super::painter::shape_markup;
use super::{find_frame, find_frame_mut, SlidesView};

/// What a shape would be with one of its handles dragged somewhere, in its box's own pixels.
#[derive(Clone, Debug, Serialize)]
pub struct Adjusting {
    /// All its adjustments, as [`SlidesView::adjust`] takes them.
    pub values: Vec<(String, f64)>,
    /// Its outline, as an SVG path, and where its handles are.
    pub path: String,
    pub handles: Vec<(f64, f64)>,
}

/// Whether a preset is a line, which PowerPoint keeps as a connector.
pub(super) fn is_line(preset: &str) -> bool {
    preset == "line" || preset.contains("Connector") && !preset.starts_with("flowChart")
}

/// Whether a preset is only a line, though it's a shape: PowerPoint doesn't fill a new one.
fn is_open(preset: &str) -> bool {
    preset == "arc" || ["Bracket", "Brace", "bracketPair", "bracePair"].iter().any(|n| preset.contains(n))
}

/// The geometry a frame says it has, a `prstGeom` or a `custGeom`.
pub(super) fn geometry_of(f: &Frame) -> Cow<'_, Element> {
    let own = f.origin.get().and_then(|o| o.child(ns::P, "spPr"));
    let own = own.and_then(|s| s.child(ns::A, "custGeom").or_else(|| s.child(ns::A, "prstGeom")));
    let line = matches!(f.content, FrameContent::Shape { connector: true, .. });
    let preset = f.shape.preset.as_deref();
    match own.filter(|g| g.attr("prst") == preset) {
        Some(g) => Cow::Borrowed(g),
        None => Cow::Owned(Element::new(ns::A, "prstGeom").with_attr("", "prst", preset.unwrap_or(if line { "line" } else { "rect" }))),
    }
}

/// The preset a shape, line or picture is, unless its outline is its own.
pub(super) fn preset_of(f: &Frame) -> Option<String> {
    has_geometry(f).then(|| geometry_of(f).attr("prst").map(str::to_string)).flatten()
}

/// Has a new action button do what PowerPoint has it do at first.
fn act(preset: &str, origin: &mut Element) {
    let to = match preset {
        "actionButtonBackPrevious" => "previousslide",
        "actionButtonForwardNext" => "nextslide",
        "actionButtonBeginning" | "actionButtonHome" => "firstslide",
        "actionButtonEnd" => "lastslide",
        "actionButtonReturn" => "lastslideviewed",
        _ => return,
    };
    put_click(origin, Some(show_jump(to)));
}

/// The adjustments a frame's markup sets.
pub(super) fn set_adjustments(f: &Frame) -> Vec<(String, f64)> {
    let list = f.origin.get().and_then(|o| o.child(ns::P, "spPr")?.child(ns::A, "prstGeom")?.child(ns::A, "avLst"));
    let set = |g: &Element| Some((g.attr("name")?.to_string(), g.attr("fmla")?.strip_prefix("val ")?.trim().parse().ok()?));
    list.into_iter().flat_map(|l| l.elements()).filter_map(set).collect()
}

/// Changes a shape's, line's or picture's `spPr`, through `change`.
pub(super) fn change_props(f: &mut Frame, change: &mut dyn FnMut(&mut Element)) {
    let Some(mut el) = shape_markup(f) else { return };
    let was = el.clone();
    let Some(props) = el.child_mut(ns::P, "spPr") else { return };
    change(props);
    f.shape = ShapeProps::parse(props);
    if !el.same_content(&was) {
        f.origin = Origin::new(el);
    }
}

fn put_geometry(props: &mut Element, geometry: Element) {
    props.place(geometry, office_core::drawing::shape::SP_PR);
}

/// Makes a line a shape, as one whose points are its own is.
fn unconnect(f: &mut Frame) {
    let FrameContent::Shape { connector, .. } = &mut f.content else { return };
    if !std::mem::take(connector) {
        return;
    }
    let Some(mut el) = f.origin.get().cloned() else { return };
    el.local = "sp".into();
    if let Some(nv) = el.child_mut(ns::P, "nvCxnSpPr") {
        nv.local = "nvSpPr".into();
        if let Some(c) = nv.child_mut(ns::P, "cNvCxnSpPr") {
            *c = Element::new(ns::P, "cNvSpPr");
        }
    }
    f.origin = Origin::new(el);
}

impl SlidesView {
    /// A shape (a DrawingML preset: `rect`, `ellipse`, `star5`…) in the middle of the slide. `square` makes it as
    /// wide as it's high, and `ends` says which ends of a line have an arrowhead.
    pub fn insert_shape(&mut self, preset: &str, square: bool, ends: [bool; 2]) -> u32 {
        let (w, h) = self.size();
        let line = is_line(preset);
        let straight = matches!(preset, "line" | "straightConnector1");
        let (bw, bh) = match (line, straight) {
            (true, true) => (w * 0.25, 0.0),
            _ if square => (h * 0.25, h * 0.25),
            _ => (w * 0.2, h * 0.2),
        };
        let accent = Color::scheme("accent1");
        let open = is_open(preset);
        let mut markup = match line {
            true => line_markup(ends),
            false if open => Element::new(ns::P, "sp")
                .with_child(nonvisual("nvSpPr", "cNvSpPr"))
                .with_child(Element::new(ns::P, "spPr"))
                .with_child(line_style()),
            false => shape_style(self.ink_on(self.sel.active, &accent)),
        };
        act(preset, &mut markup);
        let f = Frame {
            id: 0,
            name: String::new(),
            description: None,
            decorative: false,
            hidden: false,
            shape: ShapeProps {
                xfrm: Some(Xfrm {
                    x: px_emu((w - bw) / 2.0),
                    y: px_emu((h - bh) / 2.0),
                    width: px_emu(bw),
                    height: px_emu(bh),
                    ..Default::default()
                }),
                preset: Some(preset.to_string()),
                fill: (!line && !open).then(|| Fill::Solid { color: accent.clone() }),
                line: Some(Line {
                    width: Some(Emu::from_points(if line { 2.0 } else { 1.0 })),
                    fill: Some(Fill::Solid { color: if line || open { accent } else { Color::scheme("accent1").with("shade", 50000) } }),
                    dash: None,
                }),
            },
            placeholder: None,
            link: None,
            content: FrameContent::Shape { text: (!line).then(centered_text), connector: line },
            origin: Origin::new(markup),
        };
        self.insert_frame(f)
    }

    /// A freeform someone drew, its points in the slide's pixels. A line that isn't closed isn't filled. 0 for points
    /// that aren't a shape.
    pub fn insert_freeform(&mut self, shape: &[Freeform]) -> u32 {
        let made = freeform::bounds(shape).and_then(|b| Some((b, freeform::geometry(shape, b)?)));
        let Some(([left, top, right, bottom], geometry)) = made else { return 0 };
        self.begin_group();
        let closed = shape.iter().flat_map(|p| &p.lines).all(|l| l.closed);
        let id = self.insert_shape(if closed { "rect" } else { "arc" }, false, [false; 2]);
        self.change_slide(self.sel.active, None, |s| {
            let Some(f) = find_frame_mut(&mut s.frames, id) else { return };
            change_props(f, &mut |props| put_geometry(props, geometry.clone()));
            let place = [left, top, right - left, bottom - top].map(px_emu);
            f.shape.xfrm = Some(Xfrm { x: place[0], y: place[1], width: place[2], height: place[3], ..Default::default() });
        });
        self.end_group();
        id
    }

    /// The points of a shape or line, in its box's pixels before it's flipped and turned, with where that box is.
    pub fn points(&mut self, host: &mut dyn Measurer, index: usize, id: u32) -> Option<(Vec<Freeform>, Boxed)> {
        let b = self.drawer_boxes(host, index).into_iter().find(|(of, _)| *of == id)?.1;
        let f = find_frame(&super::designs::slide_in(&self.doc, index)?.frames, id)?;
        let shape = matches!(f.content, FrameContent::Shape { .. }).then(|| freeform::points(&geometry_of(f), b.w, b.h))??;
        Some((shape, b))
    }

    /// Gives a shape on the slide shown other points, as [`Self::points`] has them. Its box goes around them, and none
    /// that stayed moves on the slide.
    pub fn set_points(&mut self, host: &mut dyn Measurer, id: u32, shape: &[Freeform]) -> bool {
        let Some((_, was)) = self.points(host, self.sel.active, id) else { return false };
        let made = freeform::bounds(shape).and_then(|b| Some((b, freeform::geometry(shape, b)?)));
        let Some(([left, top, right, bottom], geometry)) = made else { return false };
        // Where the middle of the new box is on the slide.
        let part = |v: f64, size: f64| if size > 0.0 { v / size } else { 0.5 };
        let (cx, cy) = was.point(part((left + right) / 2.0, was.w), part((top + bottom) / 2.0, was.h));
        let (w, h) = (right - left, bottom - top);
        let to = Boxed { x: cx - w / 2.0, y: cy - h / 2.0, w, h, ..was };
        self.change_slide(self.sel.active, None, |s| {
            let Some(f) = find_frame_mut(&mut s.frames, id) else { return };
            change_props(f, &mut |props| put_geometry(props, geometry.clone()));
            f.shape.xfrm = Some(xfrm_of(&to));
            unconnect(f);
        });
        true
    }

    /// Makes the selected shapes and pictures another shape, or the selected lines another line.
    pub fn change_shape(&mut self, preset: &str) {
        if !geometry::preset_names().any(|n| n == preset) {
            return;
        }
        let ids = self.sel.frames.clone();
        let to = Element::new(ns::A, "prstGeom").with_attr("", "prst", preset).with_child(Element::new(ns::A, "avLst"));
        self.change_slide(self.sel.active, None, |s| {
            for f in s.frames.iter_mut().filter(|f| ids.contains(&f.id)) {
                let mut change = |f: &mut Frame| {
                    let line = matches!(f.content, FrameContent::Shape { connector: true, .. });
                    if line == is_line(preset) && f.shape.preset.as_deref() != Some(preset) {
                        change_props(f, &mut |props| put_geometry(props, to.clone()));
                    }
                };
                if matches!(f.content, FrameContent::Picture { .. }) {
                    change(f);
                } else {
                    for_each_shape(f, &mut change);
                }
            }
        });
    }

    /// Sets some of a shape's adjustments, by name, and leaves the others as they are.
    pub fn adjust(&mut self, id: u32, values: &[(String, f64)]) -> bool {
        let Some(f) = self.frame(id) else { return false };
        let mut geometry = geometry_of(f).into_owned();
        let mut all = geometry::adjusted(&geometry, 100.0, 100.0);
        for (name, value) in values {
            let Some(at) = all.iter_mut().find(|(n, _)| n == name).filter(|_| value.is_finite()) else { return false };
            at.1 = *value;
        }
        geometry::adjust(&mut geometry, &all);
        self.change_slide(self.sel.active, None, |s| {
            if let Some(f) = find_frame_mut(&mut s.frames, id) {
                change_props(f, &mut |props| put_geometry(props, geometry.clone()));
            }
        });
        true
    }

    /// A shape's adjustments and what they are, or would be if it was the shape `preset`.
    pub fn adjustments(&self, id: u32, preset: Option<&str>) -> Vec<(String, f64)> {
        let geometry = match preset {
            Some(preset) => Some(Cow::Owned(Element::new(ns::A, "prstGeom").with_attr("", "prst", preset))),
            None => self.frame(id).filter(|f| has_geometry(f)).map(geometry_of),
        };
        geometry.map_or(Vec::new(), |g| geometry::adjusted(&g, 100.0, 100.0))
    }

    /// Where the handles of the one shape selected are, in its box's pixels before it's flipped and turned.
    pub fn adjust_handles(&mut self, host: &mut dyn Measurer) -> Vec<(f64, f64)> {
        let [id] = self.sel.frames[..] else { return Vec::new() };
        if self.sel.editing.is_some() || !self.frame(id).is_some_and(has_geometry) {
            return Vec::new();
        }
        let Some((_, b)) = self.selected_boxes(host).pop() else { return Vec::new() };
        self.frame(id).map_or(Vec::new(), |f| geometry::handles(&geometry_of(f), b.w, b.h))
    }

    /// The selected shape with its handle `handle` dragged to a point on the slide.
    pub fn adjusting(&mut self, host: &mut dyn Measurer, handle: usize, x: f64, y: f64) -> Option<Adjusting> {
        let (id, b): (u32, Boxed) = self.selected_boxes(host).pop()?;
        let mut geometry = geometry_of(self.frame(id)?).into_owned();
        let values = geometry::drag(&geometry, b.w, b.h, handle, b.to_local(x, y))?;
        geometry::adjust(&mut geometry, &values);
        let path = geometry::of(&geometry, b.w, b.h)?.paths.into_iter().map(|p| p.d).collect();
        Some(Adjusting { values, path, handles: geometry::handles(&geometry, b.w, b.h) })
    }
}

/// Whether a frame has an outline of its own to change.
fn has_geometry(f: &Frame) -> bool {
    matches!(f.content, FrameContent::Shape { .. } | FrameContent::Picture { .. })
}

/// The markup of a new line: with an arrowhead at the `ends` that have one.
fn line_markup(ends: [bool; 2]) -> Element {
    let mut ln = Element::new(ns::A, "ln");
    for (name, _) in ["headEnd", "tailEnd"].into_iter().zip(ends).filter(|(_, on)| *on) {
        ln.push(Element::new(ns::A, name).with_attr("", "type", "triangle"));
    }
    let mut props = Element::new(ns::P, "spPr");
    props.push(ln);
    Element::new(ns::P, "cxnSp").with_child(nonvisual("nvCxnSpPr", "cNvCxnSpPr")).with_child(props).with_child(line_style())
}

pub(super) fn nonvisual(name: &str, own: &str) -> Element {
    ["cNvPr", own, "nvPr"].into_iter().fold(Element::new(ns::P, name), |nv, n| nv.with_child(Element::new(ns::P, n)))
}

/// PowerPoint's own style for a new line.
fn line_style() -> Element {
    let refs = [("lnRef", "1", "accent1"), ("fillRef", "0", "accent1"), ("effectRef", "0", "accent1"), ("fontRef", "minor", "tx1")];
    refs.into_iter().fold(Element::new(ns::P, "style"), |style, (name, idx, color)| {
        let color = Element::new(ns::A, "schemeClr").with_attr("", "val", color);
        style.with_child(Element::new(ns::A, name).with_attr("", "idx", idx).with_child(color))
    })
}
