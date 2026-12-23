//! Drawing slides: backgrounds, the layout's and master's shapes, and each frame (its shape's
//! outline, fill and line, its text, a picture, a table, a group's frames) as display items.

use std::collections::HashSet;

use office_core::drawing::{Color, Fill, Line, Rgba, Xfrm};
use office_core::model::{Document, Frame, FrameContent, Slide, Table};
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_engine::display::{self, r, Item, NoObjects, Sink};
use office_engine::flow::{self, Keep, Resolver, TableLook};
use office_engine::geometry::{self, PathFill};
use office_engine::para::{Ctx, ParaSpec};
use office_engine::pos::Path;

use super::art::{Art, ArtSet};
use super::graphics::Graphics;
use super::table_style::{self, TableStyles};
use super::text::{self, emu_px, Body, Cascade, Paint, TextFlow};

/// A frame's box on the slide, in pixels.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Boxed {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rot: f64,
    pub flip_h: bool,
    pub flip_v: bool,
    /// A group it's in shows it mirrored.
    pub group_mirrors: bool,
}

impl Boxed {
    pub fn of(x: &Xfrm) -> Boxed {
        Boxed {
            x: emu_px(x.x),
            y: emu_px(x.y),
            w: emu_px(x.width),
            h: emu_px(x.height),
            rot: x.rotation.degrees(),
            flip_h: x.flip_h,
            flip_v: x.flip_v,
            group_mirrors: false,
        }
    }

    /// Whether the slide shows it mirrored. Flipped both ways, it's turned upside down instead.
    pub fn mirrored(&self) -> bool {
        (self.flip_h != self.flip_v) != self.group_mirrors
    }

    /// The space its text is laid out in, as a box on the slide with the text's top left as its own.
    /// Text turns with its shape and `turn` more (90, 270 or 0), and upside down in one flipped
    /// vertically, but is never mirrored.
    pub fn for_text(&self, turn: i32) -> Boxed {
        let (w, h) = if turn != 0 { (self.h, self.w) } else { (self.w, self.h) };
        let rot = self.rot + turn as f64 + if self.flip_v { 180.0 } else { 0.0 };
        Boxed { x: self.x + (self.w - w) / 2.0, y: self.y + (self.h - h) / 2.0, w, h, rot, ..Default::default() }
    }

    /// Whether a slide point is inside, taking rotation into account.
    pub fn contains(&self, px: f64, py: f64, slack: f64) -> bool {
        let (lx, ly) = self.to_local(px, py);
        lx >= -slack && ly >= -slack && lx <= self.w + slack && ly <= self.h + slack
    }

    /// Where on the slide the point `fx` across and `fy` down the box is (0 to 1).
    pub fn point(&self, fx: f64, fy: f64) -> (f64, f64) {
        let at = |f: f64, flip: bool| if flip { 0.5 - f } else { f - 0.5 };
        let (dx, dy) = (at(fx, self.flip_h) * self.w, at(fy, self.flip_v) * self.h);
        let (sin, cos) = self.rot.to_radians().sin_cos();
        (self.x + self.w / 2.0 + dx * cos - dy * sin, self.y + self.h / 2.0 + dx * sin + dy * cos)
    }

    /// A slide point in the box's own coordinates (unrotated, from its top left).
    pub fn to_local(&self, px: f64, py: f64) -> (f64, f64) {
        let (cx, cy) = (self.x + self.w / 2.0, self.y + self.h / 2.0);
        let a = -self.rot.to_radians();
        let (dx, dy) = (px - cx, py - cy);
        let (mut lx, mut ly) = (dx * a.cos() - dy * a.sin(), dx * a.sin() + dy * a.cos());
        if self.flip_h {
            lx = -lx;
        }
        if self.flip_v {
            ly = -ly;
        }
        (lx + self.w / 2.0, ly + self.h / 2.0)
    }
}

/// A group's mapping from its children's coordinates to the slide's.
#[derive(Copy, Clone, Debug)]
pub struct Map {
    pub dx: f64,
    pub dy: f64,
    pub sx: f64,
    pub sy: f64,
    /// Whether the groups show what's in them mirrored.
    pub mirrors: bool,
}

impl Map {
    pub const IDENTITY: Map = Map { dx: 0.0, dy: 0.0, sx: 1.0, sy: 1.0, mirrors: false };

    pub fn apply(&self, b: Boxed) -> Boxed {
        let group_mirrors = b.group_mirrors != self.mirrors;
        Boxed { x: self.dx + b.x * self.sx, y: self.dy + b.y * self.sy, w: b.w * self.sx, h: b.h * self.sy, group_mirrors, ..b }
    }

    /// The mapping for a group's children, from the group's own `a:xfrm`.
    pub fn child(&self, group: &Xfrm) -> Map {
        let outer = self.apply(Boxed::of(group));
        let (cx, cy, cw, ch) =
            group.child.map(|(a, b, c, d)| (emu_px(a), emu_px(b), emu_px(c), emu_px(d))).unwrap_or((outer.x, outer.y, outer.w, outer.h));
        let sx = if cw > 0.0 { outer.w / cw } else { 1.0 };
        let sy = if ch > 0.0 { outer.h / ch } else { 1.0 };
        Map { dx: outer.x - cx * sx, dy: outer.y - cy * sy, sx, sy, mirrors: outer.mirrored() }
    }
}

/// Drawing a slide needs the document, the template art, and the engine's measuring.
pub struct Drawer<'a, 'b, 'c> {
    pub doc: &'a Document,
    pub art: &'a ArtSet,
    pub tables: &'a TableStyles,
    pub ctx: &'b mut Ctx<'c>,
    pub cache: &'b mut flow::Cache,
    pub(super) graphics: &'b mut Graphics,
    /// The frame and paragraph the caret is in while editing: an empty paragraph there shows its
    /// bullet, as PowerPoint does.
    pub caret: Option<(u32, u32)>,
}

/// What a frame resolves to, for drawing and for the inspector.
pub struct Look {
    pub fill: Option<String>,
    pub line: Option<(String, f64, &'static str)>,
    pub text_color: Option<Color>,
}

/// Per-slide resolved context shared across every frame drawn on that slide.
pub(crate) struct SlideCtx<'a> {
    pub paint: Paint<'a>,
    pub art_layout: Option<&'a Art>,
    pub art_master: Option<&'a Art>,
    pub tpl_layout: Option<&'a crate::Template>,
    pub tpl_master: Option<&'a crate::Template>,
    pub animated_text: HashSet<u32>,
}

impl<'a> SlideCtx<'a> {
    pub(crate) fn new(doc: &'a Document, art: &'a ArtSet, slide: &'a Slide) -> Self {
        let (tpl_layout, tpl_master) = crate::slide_templates(doc, slide);
        let (art_layout, art_master) = art.chain(slide.layout.as_deref());
        let paint = Paint::with_templates(doc, slide, tpl_layout, tpl_master);
        let animated_text = crate::animated_text_frames(slide);
        Self { paint, art_layout, art_master, tpl_layout, tpl_master, animated_text }
    }
}

impl Drawer<'_, '_, '_> {
    /// Everything on a slide: background, template shapes, then the slide's own frames.
    pub fn slide(&mut self, slide: &Slide, out: &mut Vec<Item>, w: f64, h: f64) {
        let sctx = SlideCtx::new(self.doc, self.art, slide);
        let (layout, master) = (sctx.art_layout, sctx.art_master);
        let (bg, bg_part) = background_of(slide, layout, master);
        out.push(Item::Rect {
            x: 0.0,
            y: 0.0,
            w: r(w),
            h: r(h),
            fill: Some(background(&sctx.paint, bg).unwrap_or_else(|| "#ffffff".into())),
        });
        if let Some(pic) =
            bg.and_then(|b| b.descendant(ns::A, "blip")).and_then(|b| b.attr_ns(ns::R, "embed")).and_then(|id| self.bg_media(bg_part, id))
        {
            out.push(Item::Image { x: 0.0, y: 0.0, w: r(w), h: r(h), media: pic, crop: None, id: None });
        }
        let show_master = slide.origin.get().and_then(|o| o.attr("showMasterSp")).and_then(office_core::units::parse_bool).unwrap_or(true)
            && layout.is_none_or(|l| l.show_master);
        let mut art_items = Vec::new();
        if show_master {
            if let Some(m) = master {
                for f in &m.frames {
                    self.frame::<false>(&sctx, Some(m.part.as_str()), f, Map::IDENTITY, None, &mut art_items);
                }
            }
        }
        if let Some(l) = layout {
            for f in &l.frames {
                self.frame::<false>(&sctx, slide.layout.as_deref(), f, Map::IDENTITY, None, &mut art_items);
            }
        }
        out.extend(art_items);
        for f in &slide.frames {
            self.frame::<false>(&sctx, slide.relationship_part(), f, Map::IDENTITY, Some(f.id), out);
        }
    }

    /// The media id of a background picture: resolved against the exact part that owns `<p:bg>`.
    fn bg_media(&self, part: Option<&str>, rid: &str) -> Option<String> {
        let pkg = self.doc.package.as_ref()?;
        let part = part?;
        let rels = pkg.rels_shared(part).ok()?;
        let rel = rels.get(rid)?;
        pkg.target(part, rel)
    }

    /// A frame's resolved box.
    pub fn boxed(&self, slide: &Slide, f: &Frame, map: Map) -> Boxed {
        let x = crate::resolve_xfrm(self.doc, slide, f).unwrap_or_default();
        map.apply(Boxed::of(&x))
    }

    pub(crate) fn boxed_with(
        &self,
        tpl_layout: Option<&crate::Template>,
        tpl_master: Option<&crate::Template>,
        f: &Frame,
        map: Map,
    ) -> Boxed {
        let x = crate::resolve_xfrm_with_templates(tpl_layout, tpl_master, f).unwrap_or_default();
        map.apply(Boxed::of(&x))
    }

    /// How a frame's fill, line and text color resolve.
    pub fn look(&self, slide: &Slide, f: &Frame) -> Look {
        let paint = Paint::new(self.doc, slide);
        let c = text::cascade(self.doc, self.art, slide, f);
        self.look_with(&paint, f, &c)
    }

    pub(crate) fn look_with(&self, paint: &Paint<'_>, f: &Frame, c: &Cascade<'_>) -> Look {
        let own_style = f.origin.get().and_then(|o| o.child(ns::P, "style"));
        let style = own_style.or_else(|| c.styles.last().copied());
        let set = |e: &&Element| e.attr("idx").is_none_or(|i| i != "0");
        let style_color = |r: &str| style.and_then(|s| s.child(ns::A, r)).filter(set).and_then(Color::in_drawingml);
        // What the placeholder inherits, unless the shape's own style says, which is nearer.
        let inherited = |r: &str| {
            let styled = own_style.and_then(|s| s.child(ns::A, r)).filter(set).and_then(Color::in_drawingml).is_some();
            c.sp_prs.iter().rev().filter(move |_| !styled)
        };
        let inherited_fill = || inherited("fillRef").find_map(|s| Fill::in_children(s));
        let fill = match f.shape.fill.clone().or_else(inherited_fill) {
            Some(fill) => fill_css(paint, &fill),
            None => style_color("fillRef").map(|c| paint.color(&c).css()),
        };
        let inherited_line = || inherited("lnRef").find_map(|s| s.child(ns::A, "ln")).map(Line::parse);
        let theme_width = |idx: usize| {
            self.doc
                .theme
                .as_ref()
                .and_then(|t| t.format_scheme.as_ref())
                .and_then(|fs| fs.child(ns::A, "lnStyleLst"))
                .and_then(|l| l.children_named(ns::A, "ln").nth(idx.saturating_sub(1)))
                .and_then(|ln| ln.attr("w"))
                .and_then(|w| w.parse::<f64>().ok())
                .map(|w| w / 9525.0)
        };
        let line = match f.shape.line.clone().or_else(inherited_line) {
            Some(l) => line_css(paint, &l, style_color("lnRef")),
            None => style.and_then(|s| s.child(ns::A, "lnRef")).filter(|e| e.attr("idx").is_some_and(|i| i != "0")).and_then(|lr| {
                let color = Color::in_drawingml(lr)?;
                let idx = lr.attr("idx").and_then(|i| i.parse().ok()).unwrap_or(1);
                Some((paint.color(&color).css(), theme_width(idx).unwrap_or(1.0), "solid"))
            }),
        };
        let text_color = style.and_then(|s| s.child(ns::A, "fontRef")).and_then(Color::in_drawingml);
        Look { fill, line, text_color }
    }

    /// Draws a frame. `id` is the top-level frame it belongs to (for selecting it), if any.
    /// SmartArt contains only shapes and groups. Specialize that call so Word can
    /// draw diagrams without linking the PowerPoint chart and table renderers.
    fn frame<const DIAGRAM: bool>(
        &mut self,
        sctx: &SlideCtx<'_>,
        part: Option<&str>,
        f: &Frame,
        map: Map,
        id: Option<u32>,
        out: &mut Vec<Item>,
    ) {
        if f.hidden {
            return;
        }
        let b = self.boxed_with(sctx.tpl_layout, sctx.tpl_master, f, map);
        let mut items = Vec::new();
        match &f.content {
            FrameContent::Group { frames } => {
                let x = f.shape.xfrm.clone().unwrap_or_default();
                let child = map.child(&x);
                // The children are placed in slide coordinates; the group item only rotates.
                let mut kids = Vec::new();
                for c in frames {
                    self.frame::<DIAGRAM>(sctx, part, c, child, None, &mut kids);
                }
                for k in &mut kids {
                    shift(k, -b.x, -b.y);
                }
                items.extend(kids);
            }
            FrameContent::Shape { text, connector } => {
                let c = text::cascade_with(self.doc, sctx.art_layout, sctx.art_master, f);
                let look = self.look_with(&sctx.paint, f, &c);
                if let Some(tag) = super::commands::frame_math_tag(f) {
                    items.extend(super::commands::paint_math(tag, b.w, b.h));
                    if let Some((color, w, dash)) = look.line.filter(|_| f.shape.line.is_some()) {
                        items.push(Item::Path {
                            x: 0.0,
                            y: 0.0,
                            d: format!("M0 0H{0}V{1}H0Z", r(b.w), r(b.h)),
                            fill: None,
                            stroke: Some(color),
                            sw: r(w),
                            dash,
                            ink: false,
                        });
                    }
                } else {
                    let tr = self.outline(f, &b, &look, *connector, &mut items);
                    if let Some(body) = text {
                        self.text_with_rect::<DIAGRAM>(sctx, f, body, &b, &look, &c, tr, &mut items);
                    }
                }
            }
            FrameContent::Picture { image } => {
                let crop = f.origin.get().and_then(office_core::formats::dml::read_src_rect);
                items.push(Item::Image { x: 0.0, y: 0.0, w: r(b.w), h: r(b.h), media: image.media.clone(), crop, id: None });
                if f.shape.line.is_some() {
                    let c = text::cascade_with(self.doc, sctx.art_layout, sctx.art_master, f);
                    let look = self.look_with(&sctx.paint, f, &c);
                    if let Some((color, w, dash)) = look.line {
                        items.push(Item::Path {
                            x: 0.0,
                            y: 0.0,
                            d: format!("M0 0H{0}V{1}H0Z", r(b.w), r(b.h)),
                            fill: None,
                            stroke: Some(color),
                            sw: r(w),
                            dash,
                            ink: false,
                        });
                    }
                }
            }
            FrameContent::Table { .. } | FrameContent::Raw { .. } if DIAGRAM => return,
            FrameContent::Table { table } => self.table(&sctx.paint, table, &b, &mut items),
            FrameContent::Raw { xml, chart_part, edits } => {
                let target =
                    chart_part.clone().or_else(|| office_core::formats::pptx::chart_target(self.doc.package.as_ref()?, part?, xml));
                if let Some(chart) = target.and_then(|target| {
                    let picture = xml.descendant(ns::A, "blip").is_some();
                    self.graphics.chart(sctx, &target, edits, picture, b, || {
                        super::chart::draw(self.ctx, self.doc, &sctx.paint, &target, edits, picture, b)
                    })
                }) {
                    items.push(chart);
                } else {
                    self.raw(sctx, part, xml, &b, &mut items);
                }
            }
        }
        out.push(Item::Group {
            x: r(b.x),
            y: r(b.y),
            w: r(b.w),
            h: r(b.h),
            rot: r(b.rot),
            fh: b.flip_h,
            fv: b.flip_v,
            clip: false,
            id: id.map(|i| i.to_string()),
            items,
        });
    }

    /// A shape's outline: its geometry, filled and stroked. Returns the geometry's text rectangle
    /// so drawing text in the same shape doesn't compute the geometry a second time.
    fn outline(&self, f: &Frame, b: &Boxed, look: &Look, connector: bool, out: &mut Vec<Item>) -> Option<(f64, f64, f64, f64)> {
        let o = f.origin.get();
        let sp_pr = o.and_then(|o| o.child(ns::P, "spPr"));
        let geom = if let Some(cust) = sp_pr.and_then(|s| s.child(ns::A, "custGeom")) {
            geometry::custom(cust, b.w, b.h)
        } else {
            let name = f.shape.preset.as_deref().unwrap_or(if connector { "line" } else { "rect" });
            let adjust: Vec<(String, String)> = sp_pr
                .and_then(|s| s.path(ns::A, &["prstGeom", "avLst"]))
                .map(|av| {
                    av.children_named(ns::A, "gd")
                        .filter_map(|g| Some((g.attr("name")?.to_string(), g.attr("fmla")?.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            geometry::preset(name, b.w, b.h, &adjust).or_else(|| geometry::preset("rect", b.w, b.h, &[]))
        };
        let g = geom?;
        let has_adjust = sp_pr.and_then(|s| s.path(ns::A, &["prstGeom", "avLst"])).is_some();
        let fill = if connector { None } else { look.fill.clone() };
        for p in &g.paths {
            let path_fill = match (p.fill, &fill) {
                (PathFill::None, _) | (_, None) => None,
                (PathFill::Norm, Some(f)) => Some(f.clone()),
                (mode, Some(f)) => Some(shade(f, mode)),
            };
            let stroke = if p.stroke { look.line.as_ref() } else { None };
            if path_fill.is_none() && stroke.is_none() {
                continue;
            }
            out.push(Item::Path {
                x: 0.0,
                y: 0.0,
                d: p.d.clone(),
                fill: path_fill,
                stroke: stroke.map(|s| s.0.clone()),
                sw: stroke.map(|s| r(s.1)).unwrap_or(0.0),
                dash: stroke.map(|s| s.2).unwrap_or("solid"),
                ink: false,
            });
        }
        (!connector && !has_adjust).then_some(g.text_rect)
    }

    /// The text rectangle inside a shape, in its own coordinates: its geometry's, or the box.
    pub fn text_rect(&self, f: &Frame, b: &Boxed) -> (f64, f64, f64, f64) {
        let o = f.origin.get();
        let sp_pr = o.and_then(|o| o.child(ns::P, "spPr"));
        let g = if let Some(cust) = sp_pr.and_then(|s| s.child(ns::A, "custGeom")) {
            geometry::custom(cust, b.w, b.h)
        } else {
            geometry::preset(f.shape.preset.as_deref().unwrap_or("rect"), b.w, b.h, &[])
        };
        g.map(|g| g.text_rect).unwrap_or((0.0, 0.0, b.w, b.h))
    }

    /// Lays out a frame's text: where its flow sits in its own space ([`Boxed::for_text`]), and the flow.
    pub fn text_flow(
        &mut self,
        slide: &Slide,
        f: &Frame,
        body: &office_core::model::TextBody,
        b: &Boxed,
        look: &Look,
    ) -> (f64, f64, Body, TextFlow) {
        let sctx = SlideCtx::new(self.doc, self.art, slide);
        let c = text::cascade_with(self.doc, sctx.art_layout, sctx.art_master, f);
        self.text_flow_with_rect(&sctx, f, body, b, look, &c, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_flow_with_rect(
        &mut self,
        sctx: &SlideCtx<'_>,
        f: &Frame,
        body: &office_core::model::TextBody,
        b: &Boxed,
        look: &Look,
        c: &Cascade<'_>,
        rect: Option<(f64, f64, f64, f64)>,
    ) -> (f64, f64, Body, TextFlow) {
        let settings = c.body();
        let resolved = crate::resolve_with_templates(self.doc, sctx.tpl_layout, sctx.tpl_master, f).paragraphs;
        let (l, t, rr, bb) = settings.text_room(rect.unwrap_or_else(|| self.text_rect(f, b)), b);
        let insets = settings.text_insets();
        let width = (rr - l - insets[0] - insets[2]).max(1.0);
        let caret = self.caret.filter(|(id, _)| *id == f.id).map(|(_, i)| i as usize);
        let flow = text::layout_body(
            self.ctx,
            self.cache,
            &sctx.paint,
            c,
            &settings,
            &body.paragraphs,
            &resolved,
            look.text_color.as_ref(),
            width,
            caret,
        );
        let room = bb - t - insets[1] - insets[3];
        let flow = TextFlow::new(flow, &settings, width, room);
        let dy = match settings.anchor {
            1 => (room - flow.height()) / 2.0,
            2 => room - flow.height(),
            _ => 0.0,
        };
        (l + insets[0], t + insets[1] + dy, settings, flow)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_with_rect<const DIAGRAM: bool>(
        &mut self,
        sctx: &SlideCtx<'_>,
        f: &Frame,
        body: &office_core::model::TextBody,
        b: &Boxed,
        look: &Look,
        c: &Cascade<'_>,
        rect: Option<(f64, f64, f64, f64)>,
        out: &mut Vec<Item>,
    ) {
        let (x, y, settings, flow) = self.text_flow_with_rect(sctx, f, body, b, look, c, rect);
        let space = b.for_text(settings.vertical);
        let mut items = Vec::new();
        let links = |_: &Path, _: u32| None;
        // WordArt fills the whole box. The one being edited shows flat, but its outlines are asked for.
        let warp = if DIAGRAM { None } else { super::wordart::of(&c.bodies) };
        let bent = warp
            .and_then(|w| super::wordart::draw(self.ctx, &flow, &w, space.w, space.h, &mut self.graphics.outlines))
            .filter(|_| self.caret.is_none_or(|(id, _)| id != f.id));
        if let Some(paths) = bent {
            let animated = sctx.animated_text.contains(&f.id);
            for (para, path) in paths {
                if !animated {
                    items.push(path);
                    continue;
                }
                let id = Some(format!("p{para}"));
                match items.last_mut() {
                    Some(Item::Group { id: last, items, .. }) if *last == id => items.push(path),
                    _ => items.push(Item::Group {
                        x: 0.0,
                        y: 0.0,
                        w: r(space.w),
                        h: r(space.h),
                        rot: 0.0,
                        fh: false,
                        fv: false,
                        clip: false,
                        id,
                        items: vec![path],
                    }),
                }
            }
        } else if sctx.animated_text.contains(&f.id) {
            // Each paragraph in a group of its own, for the slideshow to build one at a time.
            for (i, block) in flow.flow.blocks.iter().enumerate() {
                let office_engine::flow::BlockBox::Para(p) = block else { continue };
                // Around its lines, wherever their columns put them.
                let rows = p.layout.lines.iter().map(|l| {
                    let y = p.y + l.top;
                    let y = y + flow.shift(y).1;
                    (y, y + l.height)
                });
                let (top, bottom) = rows.fold((f64::MAX, f64::MIN), |a, l| (a.0.min(l.0), a.1.max(l.1)));
                let mut lines = Vec::new();
                for &(from, to, left) in &flow.columns {
                    display::paint_para(
                        self.ctx,
                        p,
                        x + left,
                        -top - from.max(0.0),
                        (from, to),
                        &mut Sink { objects: &mut NoObjects, links: &links, out: &mut lines },
                    );
                }
                items.push(Item::Group {
                    x: 0.0,
                    y: r(y + top),
                    w: r(space.w),
                    h: r(bottom - top),
                    rot: 0.0,
                    fh: false,
                    fv: false,
                    clip: false,
                    id: Some(format!("p{i}")),
                    items: lines,
                });
            }
        } else {
            for &(from, to, left) in &flow.columns {
                display::paint_flow(
                    self.ctx,
                    &flow.flow,
                    x + left,
                    y - from.max(0.0),
                    (from, to),
                    &mut Sink { objects: &mut NoObjects, links: &links, out: &mut items },
                );
            }
        }
        if settings.upright {
            items = super::upright::stand(self.ctx, items);
        }
        let mirrored = b.mirrored();
        if settings.vertical != 0 || mirrored {
            out.push(Item::Group {
                x: r(space.x - b.x),
                y: r(space.y - b.y),
                w: r(space.w),
                h: r(space.h),
                // Mirrored again within its mirrored shape, it reads the right way round.
                rot: if mirrored { (360 - settings.vertical) % 360 } else { settings.vertical } as f64,
                fh: mirrored,
                fv: false,
                clip: false,
                id: None,
                items,
            });
        } else {
            out.extend(items);
        }
    }

    fn table(&mut self, paint: &Paint<'_>, t: &Table, b: &Boxed, out: &mut Vec<Item>) {
        let style = table_style::style_for(self.tables, t);
        let mut resolver = CellText { paint, style, table: t };
        let flow = flow::layout_table(self.ctx, self.cache, &mut resolver, t, Path::top(0), b.w);
        let links = |_: &Path, _: u32| None;
        display::paint_flow(self.ctx, &flow, 0.0, 0.0, (f64::MIN, f64::MAX), &mut Sink { objects: &mut NoObjects, links: &links, out });
    }

    /// Objects the model keeps whole (charts, diagrams, embedded objects): a SmartArt diagram's
    /// shapes, else their fallback picture if they have one, else a quiet box where they are.
    fn raw(&mut self, sctx: &SlideCtx<'_>, part: Option<&str>, xml: &Element, b: &Boxed, out: &mut Vec<Item>) {
        let diagram = xml.path(ns::A, &["graphic", "graphicData"]).filter(|d| office_core::formats::diagram::is_diagram(d));
        if let (Some(data), Some(pkg), Some(part)) = (diagram, self.doc.package.as_ref(), part) {
            let size = xml.child(ns::P, "xfrm").map(Xfrm::parse).map(|x| (x.width, x.height)).unwrap_or_default();
            let frames = self.graphics.diagram(pkg, part, data, size);
            if !frames.is_empty() {
                self.diagram(sctx, Some(part), &frames, size, b, out);
                return;
            }
        }
        if let (Some(pkg), Some(part)) = (self.doc.package.as_ref(), part) {
            let blip = xml.descendant(ns::A, "blip").and_then(|bl| bl.attr_ns(ns::R, "embed"));
            if let Some(media) = blip.and_then(|id| related(pkg, part, id)).or_else(|| object_preview(pkg, part, xml)) {
                out.push(Item::Image { x: 0.0, y: 0.0, w: r(b.w), h: r(b.h), media, crop: None, id: None });
                return;
            }
        }
        if b.w > 4.0 && b.h > 4.0 {
            out.push(Item::Path {
                x: 0.0,
                y: 0.0,
                d: format!("M0 0H{0}V{1}H0Z", r(b.w), r(b.h)),
                fill: Some("rgba(127,127,127,0.06)".into()),
                stroke: Some("rgba(127,127,127,0.35)".into()),
                sw: 1.0,
                dash: "dash",
                ink: false,
            });
        }
    }
}

impl Drawer<'_, '_, '_> {
    /// A diagram's frames, laid out in its `size` (EMUs), drawn inside the box `b`, in the box's
    /// own coordinates.
    fn diagram(
        &mut self,
        sctx: &SlideCtx<'_>,
        part: Option<&str>,
        frames: &[Frame],
        size: (office_core::units::Emu, office_core::units::Emu),
        b: &Boxed,
        out: &mut Vec<Item>,
    ) {
        let scale = |box_px: f64, emu: office_core::units::Emu| if emu.0 > 0 { box_px / emu_px(emu) } else { 1.0 };
        let map = Map { dx: 0.0, dy: 0.0, sx: scale(b.w, size.0), sy: scale(b.h, size.1), mirrors: b.mirrored() };
        for f in frames {
            self.frame::<true>(sctx, part, f, map, None, out);
        }
    }
}

/// The part the relationship `id` of `part` names.
fn related(pkg: &Package, part: &str, id: &str) -> Option<String> {
    pkg.rels_shared(part).ok()?.get(id).and_then(|rel| pkg.target(part, rel))
}

/// The picture of an embedded object (`p:oleObj`) in a slide PowerPoint 2007 saved. The object only
/// names a shape there, by `spid`, and the shape is in the slide's old VML drawing with the picture.
fn object_preview(pkg: &Package, part: &str, frame: &Element) -> Option<String> {
    const VML: &str = "urn:schemas-microsoft-com:vml";
    const OFFICE: &str = "urn:schemas-microsoft-com:office:office";
    let id = frame.descendant(ns::P, "oleObj")?.attr("spid")?;
    pkg.related(part, "vmlDrawing").ok()?.iter().find_map(|(_, drawing)| {
        let vml = pkg.xml_shared(drawing).ok()?;
        // `o:spid` is the shape's id where `id` holds a name someone gave it.
        let shape = vml.root.children_named(VML, "shape").find(|s| s.attr_ns(OFFICE, "spid").or(s.attr("id")) == Some(id))?;
        related(pkg, drawing, shape.child(VML, "imagedata")?.attr_ns(OFFICE, "relid")?)
    })
}

/// Draws the SmartArt diagram in `graphic_data`, which sits in `part` of `doc`'s package and is
/// `size` (EMUs) big, into a `w` by `h` pixel box at the origin. For documents other than
/// presentations: a Word drawing is laid out like a slide's shapes.
pub fn paint_diagram(
    doc: &Document,
    ctx: &mut Ctx,
    graphics: &mut Graphics,
    part: &str,
    graphic_data: &Element,
    size: (office_core::units::Emu, office_core::units::Emu),
    (w, h): (f64, f64),
) -> Vec<Item> {
    let Some(pkg) = doc.package.as_ref() else { return Vec::new() };
    let frames = graphics.diagram(pkg, part, graphic_data, size);
    let mut out = Vec::new();
    if frames.is_empty() {
        return out;
    }
    let (art, tables, mut cache) = (ArtSet { parts: Default::default() }, TableStyles::default(), flow::Cache::new());
    let slide = Slide::default();
    let sctx = SlideCtx::new(doc, &art, &slide);
    let mut d = Drawer { doc, art: &art, tables: &tables, ctx, cache: &mut cache, graphics, caret: None };
    d.diagram(&sctx, Some(part), &frames, size, &Boxed { w, h, ..Default::default() }, &mut out);
    out
}

/// Draws the chart in `target`, a part of `doc`'s package, `w` by `h` pixels big at the origin.
/// `has_picture` says the document has a picture of it to fall back on. For documents other than
/// presentations.
pub fn paint_chart(
    doc: &Document,
    ctx: &mut Ctx,
    graphics: &mut Graphics,
    target: &str,
    has_picture: bool,
    w: f64,
    h: f64,
) -> Option<Item> {
    let (art, slide) = (ArtSet { parts: Default::default() }, Slide::default());
    let sctx = SlideCtx::new(doc, &art, &slide);
    let b = Boxed { w, h, ..Default::default() };
    graphics.chart(&sctx, target, &[], has_picture, b, || super::chart::draw(ctx, doc, &sctx.paint, target, &[], has_picture, b))
}

/// A shape drawn on its own: its outline and fill at the origin, and what its text needs.
pub struct ShapeArt {
    pub items: Vec<Item>,
    /// Where text goes: left, top, right, bottom, before the text's own insets.
    pub text_rect: (f64, f64, f64, f64),
    /// The color the shape's style gives text that has none of its own.
    pub text_color: Option<Rgba>,
    /// The outline's, in pixels: 0 without one.
    pub line_width: f64,
}

/// Draws `shape` (a `p:sp` or `p:cxnSp` in `part` of `doc`'s package), `w` by `h` pixels big, without its text. For documents
/// other than presentations, whose shapes say how they look the way a slide's do.
pub fn paint_shape(doc: &Document, ctx: &mut Ctx, part: &str, shape: &Element, w: f64, h: f64) -> Option<ShapeArt> {
    let frame = office_core::formats::pptx::shape_frame(doc.package.as_ref()?, part, shape)?;
    let (art, tables, mut cache) = (ArtSet { parts: Default::default() }, TableStyles::default(), flow::Cache::new());
    let slide = Slide::default();
    let sctx = SlideCtx::new(doc, &art, &slide);
    let d = Drawer { doc, art: &art, tables: &tables, ctx, cache: &mut cache, graphics: &mut Default::default(), caret: None };
    let b = Boxed { w, h, ..Default::default() };
    let look = d.look_with(&sctx.paint, &frame, &text::cascade_with(doc, None, None, &frame));
    let mut items = Vec::new();
    let connector = matches!(frame.content, FrameContent::Shape { connector: true, .. });
    let rect = d.outline(&frame, &b, &look, connector, &mut items);
    Some(ShapeArt {
        items,
        text_rect: rect.unwrap_or_else(|| d.text_rect(&frame, &b)),
        text_color: look.text_color.map(|c| sctx.paint.color(&c)),
        line_width: look.line.map_or(0.0, |l| l.1),
    })
}

/// Moves a drawn item (and, for a group, nothing inside it: children are relative).
pub(super) fn shift(item: &mut Item, dx: f64, dy: f64) {
    match item {
        Item::Text { x, y, .. }
        | Item::Image { x, y, .. }
        | Item::Path { x, y, .. }
        | Item::Group { x, y, .. }
        | Item::Rect { x, y, .. } => {
            *x = r(*x + dx);
            *y = r(*y + dy);
        }
        Item::Line { x1, y1, x2, y2, .. } => {
            *x1 = r(*x1 + dx);
            *x2 = r(*x2 + dx);
            *y1 = r(*y1 + dy);
            *y2 = r(*y2 + dy);
        }
    }
}

/// A fill as CSS: solid colors exactly, gradients as their first stop's color.
pub fn fill_css(paint: &Paint, fill: &Fill) -> Option<String> {
    match fill {
        Fill::None => None,
        Fill::Solid { color } => Some(paint.color(color).css()),
        Fill::Other { xml } => {
            if xml.is(ns::A, "gradFill") {
                let stops: Vec<&Element> =
                    xml.descendant(ns::A, "gsLst").map(|g| g.children_named(ns::A, "gs").collect()).unwrap_or_default();
                let mid = stops.get(stops.len() / 2).copied();
                return mid.and_then(Color::in_drawingml).map(|c| paint.color(&c).css());
            }
            if xml.is(ns::A, "pattFill") {
                return xml.child(ns::A, "fgClr").and_then(Color::in_drawingml).map(|c| paint.color(&c).css());
            }
            None
        }
    }
}

fn line_css(paint: &Paint, l: &Line, style: Option<Color>) -> Option<(String, f64, &'static str)> {
    let color = match &l.fill {
        Some(Fill::None) => return None,
        Some(f) => fill_css(paint, f)?,
        None => paint.color(&style?).css(),
    };
    let w = l.width.map(emu_px).unwrap_or(1.0).max(0.5);
    Some((color, w, dash_name(l.dash.as_deref())))
}

/// The closest dash the app draws to one of DrawingML's.
pub(super) fn dash_name(preset: Option<&str>) -> &'static str {
    match preset {
        Some("dash" | "lgDash" | "sysDash" | "dashDot" | "lgDashDot" | "lgDashDotDot" | "sysDashDot" | "sysDashDotDot") => "dash",
        Some("dot" | "sysDot") => "dot",
        _ => "solid",
    }
}

/// A background's color: `p:bgPr`'s fill, or `p:bgRef`'s color.
/// A slide's `p:bg` and the part it's in: its own, else its layout's, else its master's.
pub(super) fn background_of<'a>(
    slide: &'a Slide,
    layout: Option<&'a Art>,
    master: Option<&'a Art>,
) -> (Option<&'a Element>, Option<&'a str>) {
    slide
        .origin
        .get()
        .and_then(|o| o.path(ns::P, &["cSld", "bg"]))
        .map(|b| (b, slide.relationship_part()))
        .or_else(|| layout.and_then(|l| l.background.as_ref().map(|b| (b, Some(l.part.as_str())))))
        .or_else(|| master.and_then(|m| m.background.as_ref().map(|b| (b, Some(m.part.as_str())))))
        .map_or((None, None), |(b, p)| (Some(b), p))
}

pub(super) fn background(paint: &Paint, bg: Option<&Element>) -> Option<String> {
    let bg = bg?;
    if let Some(pr) = bg.child(ns::P, "bgPr") {
        return Fill::in_children(pr).and_then(|f| fill_css(paint, &f));
    }
    bg.child(ns::P, "bgRef").and_then(Color::in_drawingml).map(|c| paint.color(&c).css())
}

/// A path's fill lightened or darkened, as DrawingML's path fill modes ask.
fn shade(css: &str, mode: PathFill) -> String {
    let Some(rgb) = css.strip_prefix('#').and_then(office_core::drawing::Rgb::parse) else { return css.to_string() };
    let k = match mode {
        PathFill::Lighten => 0.4,
        PathFill::LightenLess => 0.2,
        PathFill::Darken => -0.4,
        PathFill::DarkenLess => -0.2,
        _ => 0.0,
    };
    let ch = |v: u8| -> u8 {
        let v = v as f64;
        (if k > 0.0 { v + (255.0 - v) * k } else { v * (1.0 + k) }).round().clamp(0.0, 255.0) as u8
    };
    office_core::drawing::Rgba { rgb: office_core::drawing::Rgb(ch(rgb.0), ch(rgb.1), ch(rgb.2)), alpha: 1.0 }.css()
}

/// Text in table cells: the table style's text formatting for the cell's part, under the
/// paragraphs' own.
struct CellText<'a> {
    paint: &'a Paint<'a>,
    style: &'a table_style::TableStyle,
    table: &'a Table,
}

impl Resolver for CellText<'_> {
    fn para(&mut self, ctx: &mut Ctx, path: &Path, p: &office_core::model::Paragraph, width: f64) -> (std::sync::Arc<ParaSpec>, Keep) {
        let _ = width;
        let (row, col) = path.cell().map(|(_, r, c)| (r as usize, c as usize)).unwrap_or((0, 0));
        let part = table_style::text_for(self.table, self.style, row, col);
        let mut props = office_core::model::RunProps { size: Some(office_core::units::FontSize::from_points(18.0)), ..Default::default() };
        if let Some(b) = part.bold {
            props.bold = Some(b);
        }
        let resolved: Vec<office_core::model::RunProps> = p
            .runs()
            .map(|r| {
                let mut x = props.clone();
                x.overlay(&r.props);
                x
            })
            .collect();
        let spec = std::sync::Arc::new(text::cell_spec(ctx, self.paint, p, &resolved, part.color.as_ref()));
        (spec, Keep::default())
    }

    fn table(&mut self, _: &Path, t: &Table, width: f64) -> TableLook {
        table_style::look(self.paint, t, self.style, width)
    }

    fn ephemeral_specs(&self) -> bool {
        true
    }
}
