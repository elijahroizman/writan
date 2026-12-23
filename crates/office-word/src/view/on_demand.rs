//! Drawing that only some documents need. In the app its code is a WebAssembly file of its own,
//! loaded when a document that needs it opens, so starting Writan doesn't download it.
//!
//! `scripts/engine.mjs` splits the module after it's built: whatever can only be reached through
//! the functions below goes in the second file. Both share one memory, so nothing is copied
//! between them. Calling a function that hasn't loaded would end the document, so the only way in
//! is [`on_demand!`], which checks first. A closure passed as `&dyn Fn` stays in the first file, with
//! all it calls, so this code shouldn't have any that call much.
//!
//! Only layout and drawing belong here. What a command, undo, a save or someone else's edit does
//! to the document must never depend on what has loaded: people editing together would end up with
//! different documents.

use std::cell::Cell;
use std::rc::Rc;

use office_core::formats::{diagram, pptx};
use office_core::model::{Block, Body, Document, Inline};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};
use office_engine::para::Ctx;
use office_slides::view::{through, Area, Graphics, ShapeArt};

use super::border_art;
use super::commands::image_size;
use super::drawings::Shapes;
use super::resolve::resolved_latex_spec;
use super::vml;

thread_local! {
    /// Whether the second file is here. Everywhere but in the app the code is all in one.
    static HERE: Cell<bool> = const { Cell::new(cfg!(not(target_arch = "wasm32"))) };
    static WANTED: Cell<bool> = const { Cell::new(false) };
}

/// The app has loaded the second file into this module.
pub fn arrived() {
    HERE.set(true);
    WANTED.set(false);
}

pub fn is_here() -> bool {
    HERE.get()
}

/// Whether something was drawn without the second file: the app then loads it, and lays the
/// document out again.
pub fn wanted() -> bool {
    WANTED.get()
}

fn here() -> bool {
    HERE.get() || {
        WANTED.set(true);
        false
    }
}

/// Functions whose code loads on demand. Each gives what follows `else` until it has.
macro_rules! on_demand {
    ($($(#[$doc:meta])* fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty, else $without:expr; $body:block)*) => {
        $($(#[$doc])* pub(super) fn $name($($arg: $ty),*) -> $ret {
            if here() { split::$name($($arg),*) } else { $without }
        })*
        /// `scripts/engine.mjs` knows these by this module's name.
        mod split {
            use super::*;
            $(#[inline(never)] pub(super) fn $name($($arg: $ty),*) -> $ret $body)*
        }
    };
}

on_demand! {
    /// The shapes of the SmartArt diagram `data`, which sits in `part`.
    fn diagram(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, data: &Element, size: (Emu, Emu), box_size: (f64, f64)
    ) -> Vec<Item>, else placeholder(box_size.0, box_size.1);
    {
        office_slides::view::paint_diagram(doc, ctx, drawn, part, data, size, box_size)
    }

    /// The chart in `data`, which sits in `part`; `None` for one that can't be read.
    fn chart(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, data: &Element, w: f64, h: f64
    ) -> Option<Vec<Item>>, else Some(placeholder(w, h));
    {
        let chart = data.elements().find(|e| e.local == "chart")?;
        let target = pptx::chart_part(doc.package.as_ref()?, part, chart)?;
        Some(vec![office_slides::view::paint_chart(doc, ctx, drawn, &target, false, w, h)?])
    }

    /// A shape or text box (`wps:wsp`) and its text. `kept` is as for [`Shapes::drawing`].
    fn shape(
        shapes: &mut Shapes<'_>, ctx: &mut Ctx, part: &str, story: &[Block], shape: &Element, size: (f64, f64), kept: bool
    ) -> Option<Vec<Item>>, else Some(placeholder(size.0, size.1));
    {
        shapes.shape(ctx, part, story, shape, size, kept)
    }

    /// A shape in Word 2007's markup, in today's. Until then, one with nothing to show.
    fn old_shape(shape: &Element, pict: &Element) -> Element, else Element::new(vml::WPS, "wsp");
    {
        vml::shown(shape, pict).unwrap_or_else(|| Element::new(vml::WPS, "wsp"))
    }

    /// The outline and fill of `shape`, a picture's say, drawn the way a slide's are.
    fn outline(doc: &Document, ctx: &mut Ctx, part: &str, shape: &Element, area: Area) -> Option<ShapeArt>, else None;
    {
        let size = |media: &str| {
            let (w, h) = image_size(doc.package.as_ref()?.part(media).ok()?)?;
            Some((f64::from(w), f64::from(h)))
        };
        office_slides::view::paint_shape(doc, ctx, part, shape, area, &size)
    }

    /// A picture that's more than a rectangle: cut to `shape`'s outline, with that one's shadow and line.
    fn cut_out(doc: &Document, ctx: &mut Ctx, part: &str, shape: &Element, area: Area, picture: Item) -> Vec<Item>, else vec![picture];
    {
        // (Drawn as if it were filled, for its outline and the shadow of all of it.)
        let Some(art) = outline(doc, ctx, part, shape, area) else { return vec![picture] };
        let mut out = Vec::new();
        for mut item in art.items {
            if let Item::Path { d, fill, stroke, .. } = &mut item {
                if fill.take().is_some() {
                    out.push(through(d.clone(), area.w, area.h, vec![picture.clone()]));
                }
                if stroke.is_none() {
                    continue;
                }
            }
            out.push(item);
        }
        out
    }

    /// An equation laid out, from its LaTeX or its Office Math (`eq`). `None` without the math font too.
    fn equation(raw: &Element, eq: &Element, px: f64) -> Option<office_math::Layout>, else None;
    {
        let math = resolved_latex_spec(raw)
            .and_then(|(latex, display, _)| office_math::tex::parse(&latex, display).ok())
            .or_else(|| office_math::omml::read(eq))?;
        office_math::layout(&math, px)
    }

    /// The outlines of an equation, by its key in the layout cache.
    fn equation_paths(key: u64, scale: f64, layout: &office_math::Layout) -> office_math::CachedPaths, else Rc::new([]);
    {
        office_math::cached_paths(key, scale, layout)
    }

    /// A page's borders when they're made of pictures. `None` for a name that isn't one's.
    fn border_art(
        sides: &[Option<border_art::Art>; 4], edges: (f64, f64, f64, f64)
    ) -> Option<Vec<Item>>, else Some(Vec::new());
    {
        border_art::paint(sides, edges)
    }

    /// The LaTeX of an equation in Office Math, and whether it's on a line of its own.
    fn equation_tex(eq: &Element) -> Option<(String, bool)>, else None;
    {
        let math = office_math::omml::read(eq)?;
        Some((office_math::omml::to_tex(&math), math.display))
    }

    /// Takes the math font. The app sends it once this code is here.
    fn math_font(bytes: Vec<u8>) -> bool, else false;
    {
        office_math::set_font(bytes)
    }
}

/// For the app, which has the font's bytes.
pub fn set_math_font(bytes: Vec<u8>) -> bool {
    math_font(bytes)
}

/// A quiet box where something is that isn't drawn, or not yet.
pub(super) fn placeholder(w: f64, h: f64) -> Vec<Item> {
    if w <= 4.0 || h <= 4.0 {
        return Vec::new();
    }
    vec![Item::Path {
        x: 0.0,
        y: 0.0,
        d: format!("M0 0H{0}V{1}H0Z", r(w), r(h)),
        fill: Some("rgba(127,127,127,0.06)".into()),
        stroke: Some("rgba(127,127,127,0.35)".into()),
        sw: 1.0,
        dash: "dash",
        ink: false,
    }]
}

/// Whether `doc` shows anything drawn from here, so the app can load it before the first layout.
/// It may say yes to a document that turns out not to.
pub fn needed(doc: &Document) -> bool {
    let body = match &doc.body {
        Body::Flow { blocks } => any(blocks) || blocks.iter().any(|b| matches!(b, Block::Paragraph(p) if framed(p.origin.get(), "pPr"))),
        _ => false,
    } || framed(doc.origin.get(), "body");
    body || crate::word(doc).is_some_and(|w| w.headers.iter().any(|s| any(&s.blocks)) || w.notes.iter().any(|n| any(&n.blocks)))
}

/// Whether the section that `inside` of an element ends has pictures around its pages.
fn framed(el: Option<&Element>, inside: &str) -> bool {
    let borders = el.and_then(|e| e.path(ns::W, &[inside, "sectPr", "pgBorders"]));
    borders.is_some_and(|b| b.elements().any(|side| super::extras::art(side).is_some()))
}

fn any(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if draws(xml))),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).any(|c| any(&c.blocks)),
        Block::Raw { preview, .. } => any(preview),
    })
}

fn draws(el: &Element) -> bool {
    let this = match el.local.as_str() {
        "graphicData" => diagram::is_diagram(el),
        "wsp" | "wgp" | "wpc" | "chart" | "pict" | "object" | "oMath" | "oMathPara" => true,
        // A picture's border, its shadow, or a shape it's cut to.
        "ln" => el.child(ns::A, "solidFill").is_some(),
        "outerShdw" | "prstShdw" | "glow" => el.in_ns(ns::A),
        "prstGeom" => el.attr("prst").is_some_and(|p| p != "rect"),
        _ => false,
    };
    this || el.elements().any(draws)
}

#[cfg(test)]
pub fn set_here(here: bool) {
    HERE.set(here);
    WANTED.set(false);
}
