//! Drawing slides: backgrounds, the layout's and master's shapes, and each frame (its shape's
//! outline, fill and line, its text, a picture, a table, a group's frames) as display items.

use std::collections::{HashMap, HashSet};

use office_core::drawing::{Color, Fill, Line, Rgb, Rgba, Xfrm};
use office_core::formats::common::from_media_ref;
use office_core::model::{Block, Document, Frame, FrameContent, Slide, Table};
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_engine::display::{self, r, Item, Layer, NoObjects, Objects, Sink};
use office_engine::flow::{self, CellBox, Keep, Resolver, TableLook};
use office_engine::geometry::{self, PathFill};
use office_engine::para::{Ctx, ParaSpec, StyleId};
use office_engine::pos::Path;

use super::art::{Art, ArtSet};
use super::blip::{self, Found, Owner, Picture};
use super::effects::{self, Drawn, Effects};
use super::fills::{self, Area, Outline, Rich};
use super::graphics::Graphics;
use super::heads::{self, Heads};
use super::letters::{self, Ink, Lines, Looks};
use super::math::Equations;
use super::outline;
use super::solid::Solid;
use super::table_style::{self, CellFills, TableStyles};
use super::text::{self, emu_px, Body, Cascade, Paint, TextFlow};

/// A frame's box on the slide, in pixels.
#[derive(Copy, Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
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
        self.place(fx * self.w, fy * self.h)
    }

    /// Where on the slide the point `x` across and `y` down the box is, in pixels.
    pub fn place(&self, x: f64, y: f64) -> (f64, f64) {
        let at = |v: f64, size: f64, flip: bool| if flip { size / 2.0 - v } else { v - size / 2.0 };
        let (dx, dy) = (at(x, self.w, self.flip_h), at(y, self.h, self.flip_v));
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
#[derive(Default)]
pub struct Look {
    /// One color for the fill, and for the line with its width and dashes, whatever they're made of.
    pub fill: Option<String>,
    pub line: Option<(String, f64, &'static str)>,
    /// What they're drawn with when that isn't one color.
    pub(super) rich_fill: Option<Rich>,
    pub(super) rich_line: Option<Rich>,
    /// The line's arrowheads.
    pub(super) heads: Heads,
    pub(super) effects: Effects,
    pub(super) solid: Option<Solid>,
    pub text_color: Option<Color>,
}

impl Look {
    /// About the color it's filled with, if that can be told.
    fn color(&self) -> Option<Rgba> {
        if let Some(rich) = &self.rich_fill {
            return rich.average();
        }
        let css = self.fill.as_deref()?;
        if let Some(rgb) = css.strip_prefix('#').and_then(Rgb::parse) {
            return Some(Rgba { rgb, alpha: 1.0 });
        }
        let mut n = css.strip_prefix("rgba(")?.strip_suffix(')')?.split(',').filter_map(|v| v.trim().parse::<f64>().ok());
        let mut next = || n.next();
        let (red, green, blue, alpha) = (next()?, next()?, next()?, next()?);
        Some(Rgba { rgb: Rgb(red as u8, green as u8, blue as u8), alpha })
    }
}

/// How a frame looks in three dimensions, if it isn't flat: as with effects, its own scene or 3-D look goes before what
/// it inherits, and that before the theme's.
pub(super) fn solid_of(paint: &Paint, f: &Frame, c: &Cascade) -> Option<Solid> {
    let part = |name: &str| f.origin.get().and_then(|o| o.child(ns::P, name));
    let own_style = part("style").and_then(|s| s.child(ns::A, "effectRef"));
    let styled = own_style.filter(|e| e.attr("idx") != Some("0")).and_then(Color::in_drawingml).is_some();
    let own = part("spPr").into_iter().chain(c.sp_prs.iter().rev().copied().filter(|_| !styled));
    let own = |name: &str| own.clone().find_map(|s| s.child(ns::A, name));
    let (mut scene, mut look, mut with) = (own("scene3d"), own("sp3d"), None);
    if scene.is_none() && look.is_none() {
        let reference = part("style").or_else(|| c.styles.last().copied()).and_then(|s| s.child(ns::A, "effectRef"));
        if let Some(e) = reference.and_then(|e| fills::theme_look(paint, "effectStyleLst", e.attr("idx")?.parse().ok()?)) {
            (scene, look, with) = (e.child(ns::A, "scene3d"), e.child(ns::A, "sp3d"), reference.and_then(Color::in_drawingml));
        }
    }
    Solid::parse(paint, scene, look, with.as_ref())
}

/// Per-slide resolved context shared across every frame drawn on that slide.
pub(crate) struct SlideCtx<'a> {
    pub paint: Paint<'a>,
    pub art_layout: Option<&'a Art>,
    pub art_master: Option<&'a Art>,
    pub tpl_layout: Option<&'a crate::Template>,
    pub tpl_master: Option<&'a crate::Template>,
    pub animated_text: HashSet<u32>,
    /// The charts and diagrams that come in part by part.
    pub built: std::collections::HashMap<u32, crate::timing::Build>,
}

impl<'a> SlideCtx<'a> {
    pub(crate) fn new(doc: &'a Document, art: &'a ArtSet, slide: &'a Slide) -> Self {
        let (tpl_layout, tpl_master) = crate::slide_templates(doc, slide);
        let (art_layout, art_master) = art.chain(slide.layout.as_deref());
        let paint = Paint::with_templates(doc, slide, tpl_layout, tpl_master);
        let animated_text = crate::animated_text_frames(slide);
        Self { paint, art_layout, art_master, tpl_layout, tpl_master, animated_text, built: crate::timing::built(slide) }
    }
}

impl Drawer<'_, '_, '_> {
    /// Everything on a slide: background, template shapes, then the slide's own frames.
    pub fn slide(&mut self, slide: &Slide, out: &mut Vec<Item>, w: f64, h: f64) {
        let sctx = SlideCtx::new(self.doc, self.art, slide);
        let (layout, master) = (sctx.art_layout, sctx.art_master);
        let (bg, bg_part) = background_of(slide, layout, master);
        let rich = bg.and_then(|b| rich_background(&sctx.paint, b));
        // One color first, whatever the background is: it says how light the slide is.
        let flat = rich.as_ref().and_then(Rich::average).map(|c| c.css()).or_else(|| background(&sctx.paint, bg));
        out.push(Item::Rect { x: 0.0, y: 0.0, w: r(w), h: r(h), fill: Some(flat.unwrap_or_else(|| "#ffffff".into())) });
        if let Some(rich) = &rich {
            let found = self.found(rich, bg_part, master);
            let (items, past) = rich.items(&Area { w, h, ..Default::default() }, Outline::Rect, found.as_ref());
            out.extend(if past { vec![through(fills::boxed([0.0, 0.0, w, h]), w, h, items)] } else { items });
        }
        let show_master = slide.origin.get().and_then(|o| o.attr("showMasterSp")).and_then(office_core::units::parse_bool).unwrap_or(true)
            && layout.is_none_or(|l| l.show_master);
        let mut art_items = Vec::new();
        if show_master {
            // A master shown as a slide has its own shapes.
            if let Some(m) = master.filter(|m| slide.part.as_deref() != Some(m.part.as_str())) {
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

    /// The picture a fill shows, resolved against the exact part that names it. `part` is the one the
    /// fill's shape is in.
    fn found(&mut self, rich: &Rich, part: Option<&str>, master: Option<&Art>) -> Option<Found> {
        let Rich::Picture(p) = rich else { return None };
        let pkg = self.doc.package.as_ref()?;
        let media = match &p.owner {
            Owner::Shape => related(pkg, part?, &p.id),
            Owner::Part(part) => related(pkg, part, &p.id),
            Owner::Theme => related(pkg, &blip::theme_part(pkg, &master?.part)?, &p.id),
        }?;
        let size = if p.tiles() { self.graphics.picture_size(self.doc, &media) } else { None };
        Some(Found { media, size })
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
        let inherited_fill = || {
            let parts = c.sp_parts.iter().rev();
            inherited("fillRef").zip(parts).find_map(|(s, part)| Some((Fill::in_children(s)?, Owner::Part(part.to_string()))))
        };
        let (fill, rich_fill) = match f.shape.fill.clone().map(|fill| (fill, Owner::Shape)).or_else(inherited_fill) {
            Some((fill, owner)) => (fill_css(paint, &fill), rich(paint, &fill, owner)),
            None => match style_color("fillRef") {
                Some(color) => theme_paint(paint, style.and_then(|s| s.child(ns::A, "fillRef")), color),
                None => (None, None),
            },
        };
        let inherited_line = || inherited("lnRef").find_map(|s| s.child(ns::A, "ln")).map(Line::parse);
        // The theme's line the style names: what the shape's own line doesn't say comes from it.
        let line_ref = style.and_then(|s| s.child(ns::A, "lnRef")).filter(|e| e.attr("idx").is_some_and(|i| i != "0"));
        let theme_ln = line_ref.and_then(|e| fills::theme_look(paint, "lnStyleLst", e.attr("idx")?.parse().ok()?));
        let theme_line = theme_ln.map(Line::parse);
        let own_ln = f.origin.get().and_then(|o| o.child(ns::P, "spPr")?.child(ns::A, "ln"));
        let heads = Heads::of(own_ln.into_iter().chain(inherited("lnRef").filter_map(|s| s.child(ns::A, "ln"))).chain(theme_ln));
        let mut rich_line = None;
        let line = match f.shape.line.clone().or_else(inherited_line) {
            Some(l) => {
                rich_line = l.fill.as_ref().and_then(|fill| rich(paint, fill, Owner::Shape));
                let l = Line {
                    width: l.width.or(theme_line.as_ref().and_then(|t| t.width)),
                    dash: l.dash.or(theme_line.as_ref().and_then(|t| t.dash.clone())),
                    ..l
                };
                line_css(paint, &l, style_color("lnRef"))
            }
            None => line_ref.and_then(Color::in_drawingml).map(|color| {
                let themed = theme_line.as_ref();
                rich_line = themed.and_then(|t| match &t.fill {
                    Some(Fill::Other { xml }) => Rich::parse(paint, xml, Some(&color), Owner::Theme),
                    _ => None,
                });
                let width = themed.and_then(|t| t.width).map_or(1.0, emu_px);
                (paint.color(&color).css(), width, dash_name(themed.and_then(|t| t.dash.as_deref())))
            }),
        };
        let text_color = style.and_then(|s| s.child(ns::A, "fontRef")).and_then(Color::in_drawingml);
        // Its own effects, even none, before what it inherits and the theme's that its style names.
        let own_effects = f.origin.get().and_then(|o| o.child(ns::P, "spPr"));
        let effects = match own_effects
            .into_iter()
            .chain(inherited("effectRef").copied())
            .find_map(|s| s.child(ns::A, "effectLst").or_else(|| s.child(ns::A, "effectDag")))
        {
            Some(list) => Effects::parse(paint, list, None),
            None => style
                .and_then(|s| s.child(ns::A, "effectRef"))
                .and_then(|e| {
                    let look = fills::theme_look(paint, "effectStyleLst", e.attr("idx")?.parse().ok()?)?;
                    Some(Effects::parse(paint, look.child(ns::A, "effectLst")?, Color::in_drawingml(e).as_ref()))
                })
                .unwrap_or_default(),
        };
        Look { fill, line, rich_fill, rich_line, heads, effects, solid: solid_of(paint, f, c), text_color }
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
                    let filled = super::looks::group_fill(f, c);
                    self.frame::<DIAGRAM>(sctx, part, filled.as_ref().unwrap_or(c), child, None, &mut kids);
                }
                for k in &mut kids {
                    shift(k, -b.x, -b.y);
                }
                let list = f.origin.get().and_then(|o| o.child(ns::P, "grpSpPr")?.child(ns::A, "effectLst"));
                let effects = list.map(|l| Effects::parse(&sctx.paint, l, None)).unwrap_or_default();
                self.affected::<DIAGRAM>(&effects, Drawn { shape: kids, text: Vec::new(), filled: false, builds: false }, &b, &mut items);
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
                    let found = look.rich_fill.as_ref().and_then(|rich| self.found(rich, part, sctx.art_master));
                    let (mut shape, mut words) = (Vec::new(), Vec::new());
                    let tr = self.outline(f, &b, &look, *connector, found, &mut shape);
                    if let Some(body) = text {
                        self.text_with_rect::<DIAGRAM>(sctx, part, f, body, &b, &look, &c, tr, &mut words);
                    }
                    let filled = !connector && (look.fill.is_some() || look.rich_fill.is_some());
                    let builds = sctx.animated_text.contains(&f.id);
                    let mut drawn = Drawn { shape, text: words, filled, builds };
                    // Flat while its text is edited, as in PowerPoint.
                    if let Some(solid) = look.solid.as_ref().filter(|_| !connector && self.caret.is_none_or(|(id, _)| id != f.id)) {
                        let size = |s| self.ctx.styles.get(StyleId(s)).font.size as f64 / 100.0;
                        drawn = solid.draw(drawn, look.color(), &b, &size);
                    }
                    self.affected::<DIAGRAM>(&look.effects, drawn, &b, &mut items);
                }
            }
            // Most pictures, which need none of what's below.
            FrameContent::Picture { image } if plain_picture(f) => {
                let crop = f.origin.get().and_then(office_core::formats::dml::read_src_rect).filter(|c| *c != [0.0; 4]);
                items.push(Item::Image { x: 0.0, y: 0.0, w: r(b.w), h: r(b.h), media: image.media.clone(), crop, id: None });
            }
            FrameContent::Picture { image } => {
                let mut look = self.look_with(&sctx.paint, f, &text::cascade_with(self.doc, sctx.art_layout, sctx.art_master, f));
                if f.shape.line.is_none() {
                    look.line = None;
                }
                let mut shape = Vec::new();
                if f.shape.fill.is_some() {
                    // Behind the picture, where it's clear or doesn't reach.
                    let found = look.rich_fill.as_ref().and_then(|rich| self.found(rich, part, sctx.art_master));
                    let behind = Look { fill: look.fill.take(), rich_fill: look.rich_fill.take(), ..Default::default() };
                    self.outline(f, &b, &behind, false, found, &mut shape);
                }
                let own = f.origin.get().and_then(|o| Picture::parse(&sctx.paint, o.child(ns::P, "blipFill")?, None, Owner::Shape));
                let picture = own.unwrap_or_else(|| Picture::whole(f.origin.get().and_then(office_core::formats::dml::read_src_rect)));
                let size = if picture.tiles() { self.graphics.picture_size(self.doc, &image.media) } else { None };
                look.rich_fill = Some(Rich::Picture(picture));
                self.outline(f, &b, &look, false, Some(Found { media: image.media.clone(), size }), &mut shape);
                let mut drawn = Drawn { shape, text: Vec::new(), filled: true, builds: false };
                if let Some(solid) = &look.solid {
                    drawn = solid.draw(drawn, None, &b, &|_| 0.0);
                }
                self.affected::<DIAGRAM>(&look.effects, drawn, &b, &mut items);
            }
            FrameContent::Table { .. } | FrameContent::Raw { .. } if DIAGRAM => return,
            FrameContent::Table { table } => self.table(sctx, part, table, &b, &mut items),
            FrameContent::Raw { xml, chart_part, edits } => {
                let pkg = self.doc.package.as_ref();
                let target = pkg.and_then(|pkg| office_core::formats::pptx::chart_source(pkg, part, xml, chart_part.as_deref()));
                if let Some(chart) = target.and_then(|target| {
                    let picture = xml.descendant(ns::A, "blip").is_some();
                    let build = sctx.built.get(&f.id).copied();
                    if build.is_some() {
                        return super::chart::draw(self.ctx, self.doc, &sctx.paint, (&target, edits), picture, b, build);
                    }
                    self.graphics.chart(sctx, &target, edits, picture, b, || {
                        super::chart::draw(self.ctx, self.doc, &sctx.paint, (&target, edits), picture, b, None)
                    })
                }) {
                    items.push(chart);
                } else {
                    self.raw(sctx, part, xml, &b, sctx.built.contains_key(&f.id), &mut items);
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

    /// Puts what a frame draws in `out`, with its effects.
    fn affected<const DIAGRAM: bool>(&self, effects: &Effects, drawn: Drawn, b: &Boxed, out: &mut Vec<Item>) {
        if effects.none() {
            out.extend(drawn.shape);
            out.extend(drawn.text);
            return;
        }
        let size = |s| self.ctx.styles.get(StyleId(s)).font.size as f64 / 100.0;
        out.extend(if DIAGRAM { effects.draw::<false>(drawn, b, &size) } else { effects.draw::<true>(drawn, b, &size) });
    }

    /// Text with the shadows its runs have behind it.
    fn shadowed(&self, items: Vec<Item>) -> Vec<Item> {
        let styles = &self.ctx.styles;
        let mut out =
            effects::text_shadows(&items, &|s| styles.get(StyleId(s)).shadow, &|s| styles.get(StyleId(s)).font.size as f64 / 100.0);
        out.extend(items);
        out
    }

    /// A shape's outline: its geometry, filled and stroked. Returns the geometry's text rectangle
    /// so drawing text in the same shape doesn't compute the geometry a second time.
    fn outline(
        &self,
        f: &Frame,
        b: &Boxed,
        look: &Look,
        connector: bool,
        found: Option<Found>,
        out: &mut Vec<Item>,
    ) -> Option<(f64, f64, f64, f64)> {
        let own = super::shapes::geometry_of(f);
        let g = match geometry::of(&own, b.w, b.h) {
            // One Writan doesn't know shows as a box.
            None if own.is(ns::A, "prstGeom") => geometry::preset("rect", b.w, b.h, &[]),
            g => g,
        }?;
        let fill = if connector { None } else { look.fill.clone() };
        let rich = look.rich_fill.as_ref().filter(|_| !connector);
        let headed = look.heads.any() && look.line.is_some();
        // A gradient covers the box around what's filled, which can be more than the shape's.
        let runs: Vec<_> = if rich.is_some() || look.rich_line.is_some() || headed {
            g.paths.iter().map(|p| outline::parse(&p.d)).collect()
        } else {
            Vec::new()
        };
        let filled = rich.and_then(|_| {
            let filled = g.paths.iter().zip(&runs).filter(|(p, _)| p.fill != PathFill::None);
            let boxes = filled.filter_map(|(_, runs)| outline::bounds(runs));
            boxes.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
        });
        let area =
            |[x0, y0, x1, y1]: [f64; 4]| Area { x: x0, y: y0, w: x1 - x0, h: y1 - y0, rot: b.rot, flip_h: b.flip_h, flip_v: b.flip_v };
        let kind = match own.attr("prst") {
            Some("rect" | "roundRect") => Outline::Rect,
            Some("ellipse") => Outline::Ellipse,
            _ => Outline::Other,
        };
        for (i, p) in g.paths.iter().enumerate() {
            if let Some((rich, filled)) = rich.zip(filled).filter(|_| p.fill != PathFill::None) {
                let shaded = if p.fill == PathFill::Norm { None } else { Some(rich.shaded(p.fill)) };
                let (items, past) = shaded.as_ref().unwrap_or(rich).items(&area(filled), kind, found.as_ref());
                if past || !is_box(&runs[i], filled) {
                    out.push(through(p.d.clone(), b.w, b.h, items));
                } else {
                    out.extend(items);
                }
            }
            // The line, shortened to make room for its arrowheads.
            let mut line = if headed && p.stroke { runs[i].clone() } else { Vec::new() };
            let ends = look.line.as_ref().filter(|_| !line.is_empty()).map(|l| ends(&look.heads, &mut line, l.1)).unwrap_or_default();
            let path_fill = match (p.fill, &fill) {
                _ if rich.is_some() => None,
                (PathFill::None, _) | (_, None) => None,
                (PathFill::Norm, Some(f)) => Some(f.clone()),
                (mode, Some(f)) => Some(shade(f, mode)),
            };
            let stroke = if p.stroke { look.line.as_ref() } else { None };
            let mut path = |d: String, fill: Option<String>, stroke: Option<&(String, f64, &'static str)>, ink: bool| {
                if fill.is_some() || stroke.is_some() {
                    out.push(Item::Path {
                        x: 0.0,
                        y: 0.0,
                        d,
                        fill,
                        stroke: stroke.map(|s| s.0.clone()),
                        sw: stroke.map(|s| r(s.1)).unwrap_or(0.0),
                        dash: stroke.map(|s| s.2).unwrap_or("solid"),
                        ink,
                    });
                }
            };
            match (stroke, &look.rich_line) {
                (Some((_, w, dash)), Some(rich)) => {
                    path(p.d.clone(), path_fill, None, false);
                    let line = if ends.is_empty() { &runs[i] } else { &line };
                    out.extend(rich_stroke(&runs[i], line, *w, dash, &ends, |at| rich.items(&area(at), kind, None).0));
                }
                (Some(l), None) if !ends.is_empty() => {
                    path(p.d.clone(), path_fill, None, false);
                    if !line.is_empty() {
                        path(outline::write(&line, 0.0, 0.0), None, stroke, false);
                    }
                    // Lines are ink on a dark page, and so are their ends.
                    path(ends.iter().map(|e| e.0.as_str()).collect(), Some(l.0.clone()), None, true);
                }
                _ => path(p.d.clone(), path_fill, stroke, false),
            }
        }
        Some(g.text_rect)
    }

    /// The text rectangle inside a shape, in its own coordinates: its geometry's, or the box.
    pub fn text_rect(&self, f: &Frame, b: &Boxed) -> (f64, f64, f64, f64) {
        let g = geometry::of(&super::shapes::geometry_of(f), b.w, b.h);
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
        self.text_flow_with_rect::<false>(&sctx, f, body, b, look, &c, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_flow_with_rect<const DIAGRAM: bool>(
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
        let mut equations = Equations::default();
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
            Some(&mut self.graphics.looks),
            // SmartArt has none.
            (!DIAGRAM).then_some(&mut equations),
        );
        let room = bb - t - insets[1] - insets[3];
        let mut flow = TextFlow::new(flow, &settings, width, room);
        flow.equations = equations;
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
        part: Option<&str>,
        f: &Frame,
        body: &office_core::model::TextBody,
        b: &Boxed,
        look: &Look,
        c: &Cascade<'_>,
        rect: Option<(f64, f64, f64, f64)>,
        out: &mut Vec<Item>,
    ) {
        let (x, y, settings, flow) = self.text_flow_with_rect::<DIAGRAM>(sctx, f, body, b, look, c, rect);
        let space = b.for_text(settings.vertical);
        let mut items = Vec::new();
        let doc = self.doc;
        let clicked =
            |at: &Path, offset: u32| super::clicks::link_at(doc.package.as_ref(), part, body.paragraphs.get(at.block() as usize)?, offset);
        // SmartArt's text has none, and Word draws it too.
        let links: display::Links = if DIAGRAM { &|_, _| None } else { &clicked };
        // WordArt fills the whole box. The one being edited shows flat, but its outlines are asked for.
        let bent = if DIAGRAM {
            None
        } else {
            super::wordart::of(&c.bodies)
                .and_then(|w| super::wordart::draw(self.ctx, &flow, &w, space.w, space.h, &mut self.graphics.outlines))
                .filter(|_| self.caret.is_none_or(|(id, _)| id != f.id))
        };
        // Where the lines with gradients are, which SmartArt doesn't have.
        let dressed = !DIAGRAM && !self.graphics.looks.none();
        let mut lines = Lines::default();
        if let Some(bent) = bent {
            let animated = sctx.animated_text.contains(&f.id);
            for (para, path) in self.dressed(bent, part, &space) {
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
        } else if !DIAGRAM && sctx.animated_text.contains(&f.id) {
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
                let (mut words, mut lines) = (Vec::new(), Lines::default());
                for &(from, to, left) in &flow.columns {
                    let (x, y) = (x + left, -top - from.max(0.0));
                    display::paint_para(self.ctx, p, x, y, (from, to), &mut Sink { objects: &mut &flow.equations, links, out: &mut words });
                    lines.para(self.ctx, p, x, y, (from, to));
                }
                let words = self.shadowed(words);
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
                    items: lines.fill(self.ctx, &self.graphics.looks, words),
                });
            }
        } else {
            for &(from, to, left) in &flow.columns {
                let (x, y) = (x + left, y - from.max(0.0));
                // Word draws SmartArt, and whatever a `dyn` leads to is in the file it starts with.
                let objects: &mut dyn Objects = if DIAGRAM { &mut NoObjects } else { &mut &flow.equations };
                let sink = &mut Sink { objects, links, out: &mut items };
                display::paint_flow(self.ctx, &flow.flow, x, y, (from, to), sink);
                if dressed {
                    lines.flow(self.ctx, &flow.flow, x, y, (from, to));
                }
            }
            items = self.shadowed(items);
        }
        if settings.upright {
            items = super::upright::stand(self.ctx, items);
        }
        if dressed {
            items = lines.fill(self.ctx, &self.graphics.looks, items);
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

    // Out of what every frame runs, as `chart::draw` is.
    #[inline(never)]
    fn table(&mut self, sctx: &SlideCtx<'_>, part: Option<&str>, t: &Table, b: &Boxed, out: &mut Vec<Item>) {
        let style = table_style::style_for(self.tables, t);
        let (part_of_styles, looks) = (self.tables.part.as_str(), &mut self.graphics.looks);
        let mut resolver = CellText {
            paint: &sctx.paint,
            style,
            table: t,
            part: part_of_styles,
            looks,
            fills: Default::default(),
            equations: Default::default(),
        };
        let flow = flow::layout_table(self.ctx, self.cache, &mut resolver, t, Path::top(0), b.w);
        let (fills, equations) = (std::mem::take(&mut resolver.fills), std::mem::take(&mut resolver.equations));
        let found = fills.iter().filter_map(|(at, rich)| Some((*at, self.found(rich, part, sctx.art_master)?))).collect();
        let doc = self.doc;
        let links = |at: &Path, offset: u32| {
            let (_, row, col) = at.cell()?;
            match t.rows.get(row as usize)?.cells.get(col as usize)?.blocks.get(at.block() as usize)? {
                Block::Paragraph(p) => super::clicks::link_at(doc.package.as_ref(), part, p, offset),
                _ => None,
            }
        };
        let mut items = Vec::new();
        let all = (f64::MIN, f64::MAX);
        let mut cells = RichCells { fills, found, b, equations: &equations };
        display::paint_flow(self.ctx, &flow, 0.0, 0.0, all, &mut Sink { objects: &mut cells, links: &links, out: &mut items });
        if self.graphics.looks.none() {
            return out.extend(items);
        }
        let mut lines = Lines::default();
        lines.flow(self.ctx, &flow, 0.0, 0.0, all);
        out.extend(lines.fill(self.ctx, &self.graphics.looks, items));
    }

    /// Bent letters with their fills, outlines and effects, and the paragraph each is in.
    #[inline(never)]
    fn dressed(&mut self, bent: super::wordart::Bent, part: Option<&str>, space: &Boxed) -> Vec<(usize, Item)> {
        let mut out = Vec::new();
        for (para, item, look) in bent.items {
            // Out of the list while its picture is found, which needs all of this.
            let look = self.graphics.looks.get(look).cloned();
            match (look, item) {
                (Some(look), Item::Path { d, fill: Some(color), .. }) => {
                    let found = if let Ink::Rich(rich) = &look.ink { self.found(rich, part, None) } else { None };
                    let size = |s| self.ctx.styles.get(StyleId(s)).font.size as f64 / 100.0;
                    let items = letters::draw(&look, d, color, (space.w, space.h), bent.spread, found.as_ref(), &size);
                    out.extend(items.into_iter().map(|i| (para, i)));
                }
                (_, item) => out.push((para, item)),
            }
        }
        out
    }

    /// Objects the model keeps whole (charts, diagrams, embedded objects): a SmartArt diagram's
    /// shapes, else their fallback picture if they have one, else a quiet box where they are.
    #[inline(never)]
    fn raw(&mut self, sctx: &SlideCtx<'_>, part: Option<&str>, xml: &Element, b: &Boxed, built: bool, out: &mut Vec<Item>) {
        let old = xml.child(ns::MC, "Fallback").and_then(|f| f.elements().next());
        let old = old.and_then(|e| office_core::formats::pptx::shape_frame(self.doc.package.as_ref()?, part?, e));
        if let Some(mut old) = old {
            // In the box's own coordinates, which turns it.
            let child = old.shape.xfrm.and_then(|x| x.child);
            old.shape.xfrm =
                Some(Xfrm { width: super::commands::px_emu(b.w), height: super::commands::px_emu(b.h), child, ..Default::default() });
            return self.frame::<false>(sctx, part, &old, Map::IDENTITY, None, out);
        }
        let diagram = xml.path(ns::A, &["graphic", "graphicData"]).filter(|d| office_core::formats::diagram::is_diagram(d));
        if let (Some(data), Some(pkg), Some(part)) = (diagram, self.doc.package.as_ref(), part) {
            let size = xml.child(ns::P, "xfrm").map(Xfrm::parse).map(|x| (x.width, x.height)).unwrap_or_default();
            let frames = self.graphics.diagram(pkg, part, data, size);
            if !frames.is_empty() {
                let drawing = office_core::formats::diagram::drawing_part(pkg, part, data);
                if !built {
                    self.diagram(sctx, drawing.as_deref(), &frames, size, b, out);
                    return;
                }
                // Each shape on its own, with its text.
                let named = |f: &Frame| f.origin.get().and_then(|o| o.attr("modelId")).map(str::to_string);
                for same in frames.chunk_by(|a, b| named(a).is_some() && named(a) == named(b)) {
                    let mut items = Vec::new();
                    self.diagram(sctx, drawing.as_deref(), same, size, b, &mut items);
                    out.extend(super::chart::part(self.ctx, named(&same[0]).unwrap_or_default(), items, None));
                }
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
    /// own coordinates. `part` is the one with Office's drawing of it, which names its pictures.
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

/// The part the relationship `id` of `part` names, or the media it is itself, for a picture pasted here.
pub(super) fn related(pkg: &Package, part: &str, id: &str) -> Option<String> {
    if let Some(media) = from_media_ref(id) {
        return Some(media.to_string());
    }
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
    let drawing = office_core::formats::diagram::drawing_part(pkg, part, graphic_data);
    d.diagram(&sctx, drawing.as_deref(), &frames, size, &Boxed { w, h, ..Default::default() }, &mut out);
    out
}

/// Draws a whole shape of another kind of document, its text and what's grouped in it included, but
/// not a table, chart or diagram. `shape` is a slide's (`p:sp`, `p:grpSp`, `p:pic`), where its own markup
/// says, and `part` names its pictures.
pub fn paint_drawing(doc: &Document, ctx: &mut Ctx, graphics: &mut Graphics, part: &str, shape: &Element) -> Option<Vec<Item>> {
    let frame = office_core::formats::pptx::shape_frame(doc.package.as_ref()?, part, shape)?;
    let (art, tables, mut cache) = (ArtSet { parts: Default::default() }, TableStyles::default(), flow::Cache::new());
    let slide = Slide::default();
    let sctx = SlideCtx::new(doc, &art, &slide);
    let mut d = Drawer { doc, art: &art, tables: &tables, ctx, cache: &mut cache, graphics, caret: None };
    let mut out = Vec::new();
    d.frame::<true>(&sctx, Some(part), &frame, Map::IDENTITY, None, &mut out);
    Some(out)
}

/// Items that show only inside an outline, in a box `w` by `h`.
pub(super) fn through(d: String, w: f64, h: f64, items: Vec<Item>) -> Item {
    Item::Layer(Box::new(Layer { w: r(w), h: r(h), path: Some(d), items, ..Default::default() }))
}

/// Whether an outline is just the box (left, top, right, bottom).
fn is_box(runs: &[outline::Run], b: [f64; 4]) -> bool {
    let [run] = runs else { return false };
    let corner =
        |p: outline::Pt| [(p[0], b[0], b[2]), (p[1], b[1], b[3])].iter().all(|(v, a, z)| (v - a).abs() < 0.02 || (v - z).abs() < 0.02);
    let points: Vec<_> = std::iter::once(run.start).chain(run.segs.iter().map(outline::Seg::end)).collect();
    let square = points.windows(2).all(|p| (p[0][0] - p[1][0]).abs() < 0.02 || (p[0][1] - p[1][1]).abs() < 0.02);
    run.closed
        && matches!(points.len(), 4 | 5)
        && square
        && run.segs.iter().all(|s| matches!(s, outline::Seg::Line(_)))
        && points.into_iter().all(corner)
}

/// A line that isn't one color, `w` wide along `runs` (all of it is along `whole`, and `ends` are its
/// arrowheads): what `fill` draws over a box, showing only where the line is.
pub(super) fn rich_stroke(
    whole: &[outline::Run],
    runs: &[outline::Run],
    w: f64,
    dash: &'static str,
    ends: &[(String, outline::Pt, f64)],
    fill: impl FnOnce([f64; 4]) -> Vec<Item>,
) -> Vec<Item> {
    let Some([x0, y0, x1, y1]) = outline::bounds(whole) else { return Vec::new() };
    let half = w / 2.0;
    let mut over = [x0 - half, y0 - half, x1 + half, y1 + half];
    for (_, [x, y], reach) in ends {
        over = [over[0].min(x - reach), over[1].min(y - reach), over[2].max(x + reach), over[3].max(y + reach)];
    }
    // Sharp corners reach further than half the line.
    let past = w * 2.0;
    let (left, top) = (over[0] - past, over[1] - past);
    let mut items = fill(over);
    for item in &mut items {
        shift(item, -left, -top);
    }
    let at =
        Layer { x: r(left), y: r(top), w: r(over[2] - left + past), h: r(over[3] - top + past), line: true, items, ..Default::default() };
    let mut out = Vec::new();
    match (runs, dash) {
        ([], _) => {}
        // A straight line is an outline itself.
        ([outline::Run { start, segs, closed: false }], "solid") if matches!(segs[..], [outline::Seg::Line(_)]) => {
            let end = segs[0].end();
            let long = outline::dist(*start, end);
            if long > 1e-6 {
                let (nx, ny) = (-(end[1] - start[1]) / long * half, (end[0] - start[0]) / long * half);
                let [a, b, c, d] = [
                    [start[0] + nx, start[1] + ny],
                    [end[0] + nx, end[1] + ny],
                    [end[0] - nx, end[1] - ny],
                    [start[0] - nx, start[1] - ny],
                ];
                let sides = vec![outline::Seg::Line(b), outline::Seg::Line(c), outline::Seg::Line(d)];
                let path = outline::write(&[outline::Run { start: a, segs: sides, closed: true }], -left, -top);
                out.push(Item::Layer(Box::new(Layer { path: Some(path), ..at.clone() })));
            }
        }
        _ => out.push(Item::Layer(Box::new(Layer { path: Some(outline::write(runs, -left, -top)), sw: r(w), dash, ..at.clone() }))),
    }
    if !ends.is_empty() {
        let heads = outline::parse(&ends.iter().map(|e| e.0.as_str()).collect::<String>());
        out.push(Item::Layer(Box::new(Layer { path: Some(outline::write(&heads, -left, -top)), ..at })));
    }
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
    graphics.chart(&sctx, target, &[], has_picture, b, || super::chart::draw(ctx, doc, &sctx.paint, (target, &[]), has_picture, b, None))
}

/// A shape as [`paint_shape`] draws it, without its effects.
pub struct ShapeArt {
    pub items: Vec<Item>,
    /// Where text goes: left, top, right, bottom, before the text's own insets.
    pub text_rect: (f64, f64, f64, f64),
    /// The color the shape's style gives text that has none of its own.
    pub text_color: Option<Rgba>,
    /// The outline's, in pixels: 0 without one.
    pub line_width: f64,
    filled: bool,
    effects: Effects,
    solid: Option<(Solid, Option<Rgba>)>,
    b: Boxed,
}

impl ShapeArt {
    /// All the shape draws, with `text` in it: its shadow, glow, soft edges and reflection too.
    pub fn with(self, ctx: &Ctx, text: Vec<Item>) -> Vec<Item> {
        let size = |s| ctx.styles.get(StyleId(s)).font.size as f64 / 100.0;
        let mut drawn = Drawn { shape: self.items, text, filled: self.filled, builds: false };
        if let Some((solid, fill)) = &self.solid {
            drawn = solid.draw(drawn, *fill, &self.b, &size);
        }
        if self.effects.none() {
            return drawn.shape.into_iter().chain(drawn.text).collect();
        }
        self.effects.draw::<false>(drawn, &self.b, &size)
    }
}

/// What's in a group of another kind of document, drawn already in the box `b`, with the group's effects (`list`, an
/// `a:effectLst`).
pub fn paint_group(doc: &Document, ctx: &Ctx, list: &Element, b: Boxed, items: Vec<Item>) -> Vec<Item> {
    let (art, slide) = (ArtSet { parts: Default::default() }, Slide::default());
    let effects = Effects::parse(&SlideCtx::new(doc, &art, &slide).paint, list, None);
    let nothing = (0.0, 0.0, 0.0, 0.0);
    ShapeArt { items, text_rect: nothing, text_color: None, line_width: 0.0, filled: false, effects, solid: None, b }.with(ctx, Vec::new())
}

/// Draws a shape of another kind of document (`shape` is a slide's, `p:sp`) in the box `b`, unturned and unflipped:
/// whoever draws it does that. It's filled with `picture` (its media, and how it's cropped), if there's one,
/// whatever it says.
pub fn paint_shape(
    doc: &Document,
    ctx: &mut Ctx,
    graphics: &mut Graphics,
    part: &str,
    shape: &Element,
    b: Boxed,
    picture: Option<(String, Option<[f64; 4]>)>,
) -> Option<ShapeArt> {
    let frame = office_core::formats::pptx::shape_frame(doc.package.as_ref()?, part, shape)?;
    let (art, tables, mut cache) = (ArtSet { parts: Default::default() }, TableStyles::default(), flow::Cache::new());
    let slide = Slide::default();
    let sctx = SlideCtx::new(doc, &art, &slide);
    let mut d = Drawer { doc, art: &art, tables: &tables, ctx, cache: &mut cache, graphics, caret: None };
    let mut look = d.look_with(&sctx.paint, &frame, &text::cascade_with(doc, None, None, &frame));
    let connector = matches!(frame.content, FrameContent::Shape { connector: true, .. });
    let found = match picture {
        Some((media, crop)) => {
            look.rich_fill = Some(Rich::Picture(Picture::whole(crop)));
            Some(Found { media, size: None })
        }
        None => look.rich_fill.as_ref().and_then(|rich| d.found(rich, Some(part), None)),
    };
    let mut items = Vec::new();
    let rect = d.outline(&frame, &b, &look, connector, found, &mut items);
    let color = look.color();
    Some(ShapeArt {
        solid: look.solid.filter(|_| !connector).map(|s| (s, color)),
        items,
        text_rect: rect.unwrap_or_else(|| d.text_rect(&frame, &b)),
        text_color: look.text_color.map(|c| sctx.paint.color(&c)),
        line_width: look.line.map_or(0.0, |l| l.1),
        filled: !connector && (look.fill.is_some() || look.rich_fill.is_some()),
        effects: look.effects,
        b,
    })
}

/// Moves a drawn item (and, for a group, nothing inside it: children are relative).
pub(super) fn shift(item: &mut Item, dx: f64, dy: f64) {
    match item {
        Item::Text { x, y, .. }
        | Item::Image { x, y, .. }
        | Item::Path { x, y, .. }
        | Item::Group { x, y, .. }
        | Item::Tile { x, y, .. }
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
        Item::Layer(l) => {
            l.x = r(l.x + dx);
            l.y = r(l.y + dy);
        }
    }
}

/// A fill that isn't one color, if `fill` is one.
pub(super) fn rich(paint: &Paint, fill: &Fill, owner: Owner) -> Option<Rich> {
    match fill {
        Fill::Other { xml } => Rich::parse(paint, xml, None, owner),
        _ => None,
    }
}

/// The color of one of the theme's plain fills, used with `color`.
fn solid_in_theme(look: &Element, color: &Color) -> Color {
    Color::in_drawingml(look).map_or_else(|| color.clone(), |c| fills::themed(c, Some(color)))
}

/// The color of a background that's one of the theme's plain fills (`p:bgRef`).
pub(super) fn theme_background(paint: &Paint, bg: &Element) -> Option<Color> {
    let reference = bg.child(ns::P, "bgRef")?;
    let look = fills::theme_fill(paint, reference).filter(|look| look.is(ns::A, "solidFill"))?;
    Some(solid_in_theme(look, &Color::in_drawingml(reference)?))
}

/// The theme's fill that `reference` (a `fillRef` or `bgRef`) names, in the color given with it:
/// as one color, and as it's drawn when that isn't one.
fn theme_paint(paint: &Paint, reference: Option<&Element>, color: Color) -> (Option<String>, Option<Rich>) {
    match reference.and_then(|e| fills::theme_fill(paint, e)) {
        Some(look) if look.is(ns::A, "noFill") => (None, None),
        Some(look) if look.is(ns::A, "solidFill") => (Some(paint.color(&solid_in_theme(look, &color)).css()), None),
        look => (Some(paint.color(&color).css()), look.and_then(|xml| Rich::parse(paint, xml, Some(&color), Owner::Theme))),
    }
}

/// A fill as one CSS color: solid colors exactly, gradients as their middle stop's color.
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

pub(super) fn line_css(paint: &Paint, l: &Line, style: Option<Color>) -> Option<(String, f64, &'static str)> {
    let color = match &l.fill {
        Some(Fill::None) => return None,
        Some(f) => fill_css(paint, f)?,
        None => paint.color(&style?).css(),
    };
    let w = l.width.map(emu_px).unwrap_or(1.0).max(0.5);
    Some((color, w, dash_name(l.dash.as_deref())))
}

/// One of DrawingML's preset dashes, as what draws it knows it.
pub(super) fn dash_name(preset: Option<&str>) -> &'static str {
    const DASHES: [&str; 10] =
        ["dash", "lgDash", "dashDot", "lgDashDot", "lgDashDotDot", "dot", "sysDash", "sysDot", "sysDashDot", "sysDashDotDot"];
    DASHES.into_iter().find(|d| preset == Some(d)).unwrap_or("solid")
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
    let reference = bg.child(ns::P, "bgRef")?;
    theme_paint(paint, Some(reference), Color::in_drawingml(reference)?).0
}

/// A background that isn't one color.
fn rich_background(paint: &Paint, bg: &Element) -> Option<Rich> {
    if let Some(pr) = bg.child(ns::P, "bgPr") {
        return rich(paint, &Fill::in_children(pr)?, Owner::Shape);
    }
    let reference = bg.child(ns::P, "bgRef")?;
    theme_paint(paint, Some(reference), Color::in_drawingml(reference)?).1
}

/// A path's fill lightened or darkened, as DrawingML's path fill modes ask.
fn shade(css: &str, mode: PathFill) -> String {
    let Some(rgb) = css.strip_prefix('#').and_then(Rgb::parse) else { return css.to_string() };
    office_core::drawing::Rgba { rgb: shade_rgb(rgb, mode), alpha: 1.0 }.css()
}

pub(super) fn shade_rgb(rgb: Rgb, mode: PathFill) -> Rgb {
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
    Rgb(ch(rgb.0), ch(rgb.1), ch(rgb.2))
}

/// Text in table cells: the table style's text formatting for the cell's part, under the
/// paragraphs' own.
struct CellText<'a> {
    paint: &'a Paint<'a>,
    style: &'a table_style::TableStyle,
    table: &'a Table,
    /// The part table styles are in.
    part: &'a str,
    looks: &'a mut Looks,
    /// The fills it finds that aren't one color.
    fills: CellFills,
    equations: Equations,
}

/// Draws the cells' equations, and their fills that aren't one color.
struct RichCells<'a> {
    fills: CellFills,
    found: HashMap<(u32, u32), Found>,
    /// The table's box.
    b: &'a Boxed,
    equations: &'a Equations,
}

impl Objects for RichCells<'_> {
    fn object(&mut self, ctx: &mut Ctx, para: &Path, inline: u32, rect: display::Rect, out: &mut Vec<Item>) {
        self.equations.object(ctx, para, inline, rect, out);
    }

    fn cell(&mut self, cell: &CellBox, (x, y, w, h): display::Rect, out: &mut Vec<Item>) {
        let at = (cell.row, cell.col);
        let Some(rich) = self.fills.get(&at) else { return };
        let area = Area { x, y, w, h, rot: self.b.rot, flip_h: self.b.flip_h, flip_v: self.b.flip_v };
        let (items, past) = rich.items(&area, Outline::Rect, self.found.get(&at));
        if past {
            out.push(through(fills::boxed([x, y, x + w, y + h]), x + w, y + h, items));
        } else {
            out.extend(items);
        }
    }
}

impl Resolver for CellText<'_> {
    fn para(&mut self, ctx: &mut Ctx, path: &Path, p: &office_core::model::Paragraph, width: f64) -> (std::sync::Arc<ParaSpec>, Keep) {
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
        let spec = std::sync::Arc::new(text::cell_spec(
            ctx,
            self.paint,
            p,
            &resolved,
            part.color.as_ref(),
            Some(&mut *self.looks),
            (path, width),
            &mut self.equations,
            table_style::above(self.table, path),
        ));
        (spec, Keep::default())
    }

    fn table(&mut self, _: &Path, t: &Table, width: f64) -> TableLook {
        table_style::look(self.paint, t, self.style, width, self.part, &mut self.fills)
    }

    fn ephemeral_specs(&self) -> bool {
        true
    }
}

/// Puts a line's arrowheads on it, and takes away what's under them. Few lines have any, so this
/// stays out of [`Drawer::outline`], which every deck runs.
#[inline(never)]
fn ends(heads: &heads::Heads, line: &mut Vec<outline::Run>, width: f64) -> Vec<(String, [f64; 2], f64)> {
    let mut ends = Vec::new();
    for run in line.iter_mut() {
        heads.put(run, width, &mut ends);
    }
    line.retain(heads::left);
    ends
}

/// Whether a picture is only that: not cropped to a shape, repeated, recolored or see-through, and with
/// no line, fill or effects, its own or from its style or placeholder.
fn plain_picture(f: &Frame) -> bool {
    let own = |o: &Element| {
        let bare = |e: Option<&Element>, names: &[&str]| e.is_none_or(|e| names.iter().all(|n| e.child(ns::A, n).is_none()));
        let fill = o.child(ns::P, "blipFill");
        o.child(ns::P, "style").is_none()
            && bare(o.child(ns::P, "spPr"), &["custGeom", "effectLst", "effectDag", "scene3d", "sp3d"])
            && bare(fill, &["tile"])
            && bare(fill.and_then(|e| e.child(ns::A, "blip")), &["alphaModFix", "grayscl", "biLevel", "duotone", "lum"])
            && fill.is_none_or(|e| e.attr("rotWithShape").is_none())
            && fill.and_then(|e| e.path(ns::A, &["stretch", "fillRect"])).is_none_or(|e| e.attrs.is_empty())
            // Shares written with a percent sign, which `Picture` reads.
            && fill.and_then(|e| e.child(ns::A, "srcRect")).is_none_or(|e| !e.attrs.iter().any(|a| a.value.contains('%')))
    };
    f.shape.line.is_none()
        && f.shape.fill.is_none()
        && f.placeholder.is_none()
        && matches!(f.shape.preset.as_deref(), None | Some("rect"))
        && f.origin.get().is_none_or(own)
}
