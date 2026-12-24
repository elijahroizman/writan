//! What a run's letters are drawn with besides a color: a gradient or a pattern, and in bent WordArt (`wordart`) any
//! fill, an outline and effects too.

use office_core::drawing::{Line, Rgba};
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};
use office_engine::flow::{BlockBox, FlowLayout, ParaBox};
use office_engine::para::{Ctx, FragKind, StyleId};

use super::blip::{Found, Owner};
use super::draw::{rich_stroke, shift, through, Boxed};
use super::effects::{Drawn, Effects};
use super::fills::{Area, Outline, Rich};
use super::outline;
use super::text::Paint;

/// What letters are filled with.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Ink {
    /// Their text style's color.
    #[default]
    Color,
    Nothing,
    Rich(Rich),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub ink: Ink,
    /// Their outline: its color, width and dashes, and what it's drawn with when that isn't one color.
    line: Option<(String, f64, &'static str, Option<Rich>)>,
    effects: Effects,
}

/// The looks a deck's text has, numbered from 1 for its styles (`TextStyle::look`).
#[derive(Default)]
pub struct Looks {
    list: Vec<Look>,
    /// [`Looks::dress`], for a deck. Word's engine goes without the code it needs, as SmartArt hardly has
    /// any such text.
    dress: Option<Dress>,
}

type Dress = fn(&mut Looks, &Paint, Option<&Element>, bool, &[&Element]) -> (u32, Option<Rgba>);

/// Past this many, more text than any deck has, letters are one color.
const MAX_LOOKS: usize = 4096;

impl Looks {
    pub fn of_deck() -> Looks {
        Looks { list: Vec::new(), dress: Some(Looks::dress) }
    }

    /// Numbers the look of a run: its `a:rPr`, whether a color was picked for it, and the properties its
    /// paragraph inherits, least specific first. Gives the color that's nearest to it too, when that isn't
    /// the run's own.
    pub fn number(&mut self, paint: &Paint, own: Option<&Element>, picked: bool, levels: &[&Element]) -> (u32, Option<Rgba>) {
        self.dress.map_or((0, None), |dress| dress(self, paint, own, picked, levels))
    }

    pub fn get(&self, look: u32) -> Option<&Look> {
        self.list.get((look as usize).checked_sub(1)?)
    }

    /// Whether no text has had one yet.
    pub fn none(&self) -> bool {
        self.list.is_empty()
    }

    fn dress(&mut self, paint: &Paint, own: Option<&Element>, picked: bool, levels: &[&Element]) -> (u32, Option<Rgba>) {
        // Nearly all text is one color and nothing more.
        if own.into_iter().chain(levels.iter().filter_map(|l| l.child(ns::A, "defRPr"))).all(is_plain) {
            return (0, None);
        }
        self.dress_up(paint, own, picked, levels)
    }

    /// A number for text with more than a color. It's apart, as browsers compile a function whole the
    /// first time it runs.
    #[inline(never)]
    fn dress_up(&mut self, paint: &Paint, own: Option<&Element>, picked: bool, levels: &[&Element]) -> (u32, Option<Rgba>) {
        let inherited = levels.iter().rev().filter_map(|l| l.child(ns::A, "defRPr"));
        let props = || own.into_iter().chain(inherited.clone());
        let mut color = None;
        let ink = if picked {
            Ink::Color
        } else {
            props().enumerate().find_map(|(i, p)| ink(paint, p, own.is_some() && i == 0)).unwrap_or_default()
        };
        let ink = match ink {
            Ink::Rich(Rich::Gradient(g)) => {
                let plain = g.plain();
                color = plain.or(Some(g.average()));
                if plain.is_some() {
                    Ink::Color
                } else {
                    Ink::Rich(Rich::Gradient(g))
                }
            }
            ink => {
                if let Ink::Rich(Rich::Pattern(p)) = &ink {
                    color = Some(p.average());
                }
                ink
            }
        };
        let line = props().find_map(|p| p.child(ns::A, "ln")).and_then(|ln| {
            let l = Line::parse(ln);
            let (color, w, dash) = super::draw::line_css(paint, &l, None)?;
            let rich = l.fill.as_ref().and_then(|f| super::draw::rich(paint, f, Owner::Shape));
            Some((color, w, dash, rich))
        });
        let effects = props().find_map(|p| p.child(ns::A, "effectLst")).map(|l| Effects::parse(paint, l, None)).unwrap_or_default();
        let look = Look { ink, line, effects };
        if look == Look::default() {
            return (0, color);
        }
        let at = self.list.iter().position(|l| *l == look).or_else(|| {
            (self.list.len() < MAX_LOOKS).then(|| {
                self.list.push(look);
                self.list.len() - 1
            })
        });
        (at.map_or(0, |i| i as u32 + 1), color)
    }
}

/// Whether run properties say no more about how letters are drawn than a color.
fn is_plain(p: &Element) -> bool {
    p.elements().all(|e| !matches!(e.local.as_str(), "ln" | "noFill" | "gradFill" | "blipFill" | "pattFill" | "effectLst"))
}

/// What run properties fill letters with, if they say. Only a run's `own` picture is one of the slide's.
fn ink(paint: &Paint, p: &Element, own: bool) -> Option<Ink> {
    p.elements().filter(|e| e.in_ns(ns::A)).find_map(|e| match e.local.as_str() {
        "solidFill" => Some(Ink::Color),
        "noFill" => Some(Ink::Nothing),
        "blipFill" if !own => Some(Ink::Color),
        "gradFill" | "pattFill" | "blipFill" => Some(Rich::parse(paint, e, None, Owner::Shape).map_or(Ink::Color, Ink::Rich)),
        _ => None,
    })
}

/// A line of text a gradient or a pattern goes over: from its bullet to its last letter, and as high as its tallest
/// font. That's what PowerPoint fills, whatever the line spacing, as measured in its PDFs by
/// https://github.com/yukiyokotani/office-open-xml-viewer.
struct LineBox {
    baseline: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// The lines with letters that aren't one color, of what `flow` draws within `rows` with its top left at
/// (`x`, `y`).
#[derive(Default)]
pub struct Lines(Vec<LineBox>);

impl Lines {
    #[inline(never)]
    pub fn flow(&mut self, ctx: &mut Ctx, flow: &FlowLayout, x: f64, y: f64, rows: (f64, f64)) {
        for b in &flow.blocks {
            match b {
                BlockBox::Para(p) => self.para(ctx, p, x, y, rows),
                BlockBox::Table(t) => {
                    t.for_each_cell_in_y_range(f64::MIN, f64::MAX, |c| {
                        self.flow(ctx, &c.content, x + t.x + c.x + c.look.margins[3], y + t.y + c.y + c.content_y, (f64::MIN, f64::MAX));
                    });
                }
                _ => {}
            }
        }
    }

    pub fn para(&mut self, ctx: &mut Ctx, p: &ParaBox, x: f64, y: f64, rows: (f64, f64)) {
        let style = |k: &FragKind| match k {
            FragKind::Text(s) | FragKind::Atomic { style: s, .. } | FragKind::Label { style: s, .. } => Some(*s),
            _ => None,
        };
        for l in &p.layout.lines {
            let top = p.y + l.top;
            if top >= rows.1 - 0.01 || top + l.height <= rows.0 + 0.01 {
                continue;
            }
            if !l.frags.iter().filter_map(|f| style(&f.kind)).any(|s| ctx.styles.get(s).look != 0) {
                continue;
            }
            let (mut x0, mut x1, mut up, mut down) = (f64::MAX, f64::MIN, 0.0_f64, 0.0_f64);
            for f in &l.frags {
                let Some(s) = style(&f.kind) else { continue };
                let mut end = f.x + f.width;
                if let FragKind::Text(_) = f.kind {
                    let text = &p.spec.text[f.start as usize..f.end as usize];
                    let shown = text.trim_end();
                    if shown.is_empty() {
                        continue;
                    }
                    if shown.len() < text.len() && !f.rtl {
                        end = end.min(f.x + ctx.width(s, shown));
                    }
                }
                let (m, _) = ctx.metrics(s);
                (x0, x1) = (x0.min(f.x), x1.max(end));
                (up, down) = (up.max(m.ascent), down.max(m.descent));
            }
            if x1 > x0 {
                let baseline = y + top + l.baseline;
                self.0.push(LineBox { baseline: r(baseline), x: x + x0, y: baseline - up, w: x1 - x0, h: up + down });
            }
        }
    }

    /// The items, with the text among them that a gradient or a pattern fills in layers that fill it.
    #[inline(never)]
    pub fn fill(&self, ctx: &Ctx, looks: &Looks, items: Vec<Item>) -> Vec<Item> {
        if self.0.is_empty() {
            return items;
        }
        let rich = |s: u32| {
            let style = ctx.styles.get(StyleId(s));
            // Highlighted text stays one color, over its highlight.
            match looks.get(style.look).filter(|_| style.highlight.is_none()).map(|l| &l.ink) {
                Some(Ink::Rich(rich @ (Rich::Gradient(_) | Rich::Pattern(_)))) => Some((rich, style.look)),
                _ => None,
            }
        };
        let mut out: Vec<Item> = Vec::with_capacity(items.len());
        let mut last = None;
        for mut item in items {
            let found = match &item {
                Item::Text { x, y, w, s, .. } => rich(*s).and_then(|(rich, look)| {
                    let at =
                        self.0.iter().position(|l| (l.baseline - y).abs() < 0.02 && *x >= l.x - 0.5 && x + w <= l.x + l.w + w.max(1.0))?;
                    Some((rich, look, at))
                }),
                _ => None,
            };
            let Some((rich, look, at)) = found else {
                last = None;
                out.push(item);
                continue;
            };
            let line = &self.0[at];
            // Room for what reaches past the line.
            let past = r(line.h * 0.3);
            shift(&mut item, past - line.x, past - line.y);
            match out.last_mut() {
                Some(Item::Layer(l)) if last == Some((look, at)) => l.items.push(item),
                _ => {
                    let mut layer = Layer {
                        x: r(line.x - past),
                        y: r(line.y - past),
                        w: r(line.w + 2.0 * past),
                        h: r(line.h + 2.0 * past),
                        items: vec![item],
                        ..Default::default()
                    };
                    match rich {
                        Rich::Gradient(g) => layer.ink = Some((g.css(line.w, line.h, past), past)),
                        Rich::Pattern(p) => p.ink(&mut layer, past),
                        Rich::Picture(_) => {}
                    }
                    out.push(Item::Layer(Box::new(layer)));
                }
            }
            last = Some((look, at));
        }
        out
    }
}

/// Letters drawn as the outline `d` in a box `w` by `h`: filled, lined and with their effects. A fill goes
/// over the whole box when they're `spread` between curves over it, and over the letters otherwise.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    look: &Look,
    d: String,
    color: String,
    (w, h): (f64, f64),
    spread: bool,
    found: Option<&Found>,
    size: &dyn Fn(u32) -> f64,
) -> Vec<Item> {
    let path = |d: String, fill: Option<String>, line: Option<(&String, f64, &'static str)>| Item::Path {
        x: 0.0,
        y: 0.0,
        d,
        fill,
        stroke: line.map(|l| l.0.clone()),
        sw: line.map_or(0.0, |l| r(l.1)),
        dash: line.map_or("solid", |l| l.2),
        ink: false,
    };
    let area = |[x0, y0, x1, y1]: [f64; 4]| Area { x: x0, y: y0, w: x1 - x0, h: y1 - y0, ..Default::default() };
    let whole = [0.0, 0.0, w, h];
    let mut shape = Vec::new();
    let plain = look.line.as_ref().filter(|l| l.3.is_none()).map(|l| (&l.0, l.1, l.2));
    match &look.ink {
        Ink::Color => shape.push(path(d.clone(), Some(color), plain)),
        ink => {
            if let Ink::Rich(rich) = ink {
                let over = if spread { Some(whole) } else { outline::bounds(&outline::parse(&d)) };
                let (items, _) = over.map(|o| rich.items(&area(o), Outline::Other, found)).unwrap_or_default();
                shape.push(through(d.clone(), w, h, items));
            }
            if plain.is_some() {
                shape.push(path(d.clone(), None, plain));
            }
        }
    }
    if let Some((_, width, dash, Some(rich))) = &look.line {
        let runs = outline::parse(&d);
        shape.extend(rich_stroke(&runs, &runs, *width, dash, &[], |at| rich.items(&area(at), Outline::Other, None).0));
    }
    if !look.effects.none() {
        let drawn = Drawn { shape, text: Vec::new(), filled: look.ink != Ink::Nothing, builds: false };
        shape = look.effects.draw::<false>(drawn, &Boxed { w, h, ..Default::default() }, size);
    }
    as_text(&mut shape);
    shape
}

/// Marks what fills letters as text, which a dark page turns light as it does lines, unlike a shape's fill.
fn as_text(items: &mut [Item]) {
    for item in items {
        match item {
            Item::Path { ink, .. } => *ink = true,
            Item::Layer(l) if l.tint.is_none() => {
                l.line |= l.path.is_some() && l.soft == 0.0 && l.tile == 0.0;
                as_text(&mut l.items);
            }
            _ => {}
        }
    }
}
