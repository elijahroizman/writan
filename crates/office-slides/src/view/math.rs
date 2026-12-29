//! Equations in slides' text, as PowerPoint keeps them: Office Math in an `a14:m`. Each is laid out by
//! `office_math` and sits in its line as one object. Nothing shows until the app has sent the math font.

#[cfg(feature = "math")]
use std::rc::Rc;

use office_core::drawing::Rgba;
#[cfg(feature = "math")]
use office_core::drawing::{Color, Rgb};
use office_core::model::RunProps;
#[cfg(feature = "math")]
use office_core::xml::Node;
use office_core::xml::{ns, Element};
#[cfg(feature = "math")]
use office_engine::display::r;
use office_engine::display::{self, Item};
use office_engine::para::{Align, Ctx};
use office_engine::pos::Path;
#[cfg(feature = "math")]
use office_engine::style::TextStyle;
#[cfg(feature = "math")]
use office_math::{CachedPaths, Layout, Prim};

use super::text::Paint;

/// Equations are laid out at this size and scaled: layout is linear in size, so one cached layout
/// serves every size an equation shows at.
#[cfg(feature = "math")]
const LAYOUT_PX: f64 = 100.0;

/// The equation in a raw inline: PowerPoint's, or one Writan put in, which has a wrapper of its own.
pub(crate) fn equation(xml: &Element) -> Option<&Element> {
    let el = if xml.is(ns::MC, "AlternateContent") { xml.child(ns::MC, "Choice")?.child(ns::A14, "m")? } else { xml };
    el.is(ns::A14, "m").then_some(el)
}

/// The formatting of an equation's text: its first run's, but for the color, as runs have their own.
pub(crate) fn run_props(equation: &Element) -> RunProps {
    let props = equation.descendant(ns::A, "rPr").map(office_core::formats::dml::read_run_props).unwrap_or_default();
    RunProps { size: props.size, ..Default::default() }
}

/// Where an equation on lines of its own goes: `m:oMathPara` says, and in the middle if it doesn't.
pub(super) fn display_align(equation: &Element) -> Option<Align> {
    let para = equation.child(ns::M, "oMathPara")?;
    Some(match para.path(ns::M, &["oMathParaPr", "jc"]).and_then(|j| j.attr_ns(ns::M, "val")) {
        Some("left") => Align::Left,
        Some("right") => Align::Right,
        _ => Align::Center,
    })
}

#[cfg(feature = "math")]
pub(super) struct Placed {
    para: Path,
    inline: u32,
    key: u64,
    layout: Rc<Layout>,
    color: String,
}

/// The equations in a text body, laid out with it, for drawing them.
#[cfg(feature = "math")]
#[derive(Default)]
pub struct Equations(Vec<Placed>);

#[cfg(feature = "math")]
pub(super) fn place_inner(
    paint: &Paint,
    (para, inline): (&Path, u32),
    equation: &Element,
    px: f64,
    room: f64,
    color: Rgba,
) -> Option<(Placed, (f64, f64, f64))> {
    let mut equation = std::borrow::Cow::Borrowed(equation);
    if equation.descendant(ns::A, "solidFill").is_some() {
        plain_colors(equation.to_mut(), paint);
    }
    let key = office_math::hash_element(&equation, 0x6131_346d);
    let layout = office_math::cached(key, || office_math::layout(&office_math::omml::read(&equation)?, LAYOUT_PX))?;
    let color = whole_color(&equation).unwrap_or_else(|| color.css());
    let k = (px / LAYOUT_PX).min(room / layout.width.max(1.0));
    let size = (layout.width * k, layout.ascent * k, layout.descent * k);
    Some((Placed { para: para.clone(), inline, key, layout, color }, size))
}

#[cfg(feature = "math")]
impl Equations {
    /// Lays out the equation at inline `inline` of the paragraph at `para`, in text `px` big and of
    /// `color`, or smaller if it's wider than `room`: PowerPoint starts another line, which isn't done
    /// here. Its width, and how far it goes above and below the line, once the math font is here.
    pub(super) fn place(
        &mut self,
        paint: &Paint,
        (para, inline): (&Path, u32),
        equation: &Element,
        px: f64,
        room: f64,
        color: Rgba,
    ) -> Option<(f64, f64, f64)> {
        let (placed, size) = super::on_demand::math_place(paint, para, inline, equation, px, room, color)?;
        self.0.push(placed);
        Some(size)
    }
}

#[cfg(feature = "math")]
impl display::Objects for &Equations {
    fn object(&mut self, ctx: &mut Ctx, para: &Path, inline: u32, rect: display::Rect, out: &mut Vec<Item>) {
        let Some(e) = self.0.iter().find(|e| e.inline == inline && e.para == *para) else { return };
        let paths = |k| super::on_demand::math_paths(e.key, k, &e.layout);
        out.push(paint_equation(ctx, &e.layout, &paths, &e.color, rect, None));
    }
}

/// Makes every color in an equation a plain one, as `office_math` doesn't know the theme's.
#[cfg(feature = "math")]
pub(super) fn plain_colors(el: &mut Element, paint: &Paint) {
    if el.is(ns::A, "solidFill") {
        if let Some(Rgba { rgb: Rgb(r, g, b), .. }) = Color::in_drawingml(el).map(|c| paint.color(&c)) {
            el.children = vec![Node::Element(Element::new(ns::A, "srgbClr").with_attr("", "val", format!("{r:02X}{g:02X}{b:02X}")))];
        }
    }
    el.elements_mut().for_each(|e| plain_colors(e, paint));
}

/// The color of an equation whose runs all have one, for its lines and marks: the first run's.
#[cfg(feature = "math")]
fn whole_color(equation: &Element) -> Option<String> {
    fn runs<'a>(el: &'a Element, out: &mut Vec<Option<&'a str>>) {
        if el.is(ns::M, "r") {
            out.push(el.path(ns::A, &["rPr", "solidFill", "srgbClr"]).and_then(|c| c.attr("val")));
        } else {
            el.elements().for_each(|e| runs(e, out));
        }
    }
    let mut colors = Vec::new();
    runs(equation, &mut colors);
    colors.into_iter().collect::<Option<Vec<_>>>()?.first().map(|c| format!("#{c}"))
}

/// Draws an equation into the box `(x, y, w, h)` it was given (its top left, width, and ascent
/// plus descent), as a group of paths `id` names for selecting. `paths` gives its outlines at a scale.
#[cfg(feature = "math")]
pub fn paint_equation(
    ctx: &mut Ctx,
    l: &Layout,
    paths: &dyn Fn(f64) -> CachedPaths,
    color: &str,
    (x, y, w, h): display::Rect,
    id: Option<String>,
) -> Item {
    let total = l.ascent + l.descent;
    let k = if total > 0.0 {
        h / total
    } else if l.width > 0.0 {
        w / l.width
    } else {
        1.0
    };
    let mut items: Vec<Item> = paths(k)
        .iter()
        .map(|(c, d)| Item::Path {
            x: 0.0,
            y: r(l.ascent * k),
            d: d.clone(),
            fill: Some(c.map(|c| format!("#{c:06X}")).unwrap_or_else(|| color.to_string())),
            stroke: None,
            sw: 0.0,
            dash: "",
            ink: true,
        })
        .collect();
    // What the math font lacks, in Office's own font for equations or whichever the system has.
    for p in &l.prims {
        let Prim::Text { x, y, w, ch, size, color: own } = *p else { continue };
        let rgb = own.map(|c| Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)).or_else(|| Rgb::parse(color.trim_start_matches('#')));
        let props = RunProps { font: Some("Cambria Math".into()), ..Default::default() };
        let mut style = TextStyle::from_props(&props, size * k, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 });
        style.color.rgb = rgb.unwrap_or(Rgb::BLACK);
        items.push(Item::Text {
            x: r(x * k),
            y: r((l.ascent + y) * k),
            w: r(w * k),
            s: ctx.styles.add(ctx.measure, style).0,
            text: ch.to_string(),
            ws: 0.0,
            link: None,
            rtl: false,
        });
    }
    Item::Group { x, y, w: r(w), h: r(h), rot: 0.0, fh: false, fv: false, clip: false, id, items }
}

#[cfg(not(feature = "math"))]
#[derive(Default)]
pub struct Equations;

#[cfg(not(feature = "math"))]
impl Equations {
    pub(super) fn place(
        &mut self,
        _paint: &Paint,
        _at: (&Path, u32),
        _equation: &Element,
        _px: f64,
        _room: f64,
        _color: Rgba,
    ) -> Option<(f64, f64, f64)> {
        None
    }
}

#[cfg(not(feature = "math"))]
impl display::Objects for &Equations {
    fn object(&mut self, _ctx: &mut Ctx, _para: &Path, _inline: u32, _rect: display::Rect, _out: &mut Vec<Item>) {}
}
