//! A chart's text. The axes, legend, titles and data labels each have a `txPr` of their own, over
//! the whole chart's.
use super::*;
use office_core::formats::dml::read_run_props;
use office_core::units::FontSize;
use office_engine::display::{paint_line, NoObjects, Sink};
use office_engine::flow::{Keep, ParaBox};
use office_engine::para::{self, Align, ItemKind, ParaSpec};
use office_engine::pos::Path;

/// The size of chart text when the file sets none, whatever the chart's own size.
const DEFAULT_PT: f64 = 10.0;

pub(super) struct Texts<'a> {
    paint: &'a Paint<'a>,
    map: Option<&'a Element>,
    base: RunProps,
}

/// Laid out text, ready to place.
pub(super) struct Block {
    para: ParaBox,
    /// The width it was laid out in, and what its longest line takes of that.
    pub width: f64,
    pub w: f64,
    pub h: f64,
}

impl<'a> Texts<'a> {
    pub fn new(paint: &'a Paint<'a>, root: &Element, map: Option<&'a Element>) -> Self {
        let base = RunProps {
            font: Some(paint.body_font()),
            color: Some(Color::scheme("tx1")),
            size: Some(FontSize::from_points(DEFAULT_PT)),
            ..Default::default()
        };
        let mut texts = Self { paint, map, base };
        texts.base = texts.of(Some(root));
        texts
    }

    /// The properties of a part's text: its own `txPr` over the chart's.
    fn of(&self, part: Option<&Element>) -> RunProps {
        let own = part.and_then(|p| p.elements().find(|e| e.local == "txPr" && (e.in_ns(ns::C) || e.in_ns(ns::CX))));
        self.over(&self.base, own.and_then(|t| t.descendant(ns::A, "defRPr")))
    }

    fn over(&self, base: &RunProps, own: Option<&Element>) -> RunProps {
        let mut props = base.clone();
        let Some(own) = own else { return props };
        let mut own = read_run_props(own);
        if let Some(name) = own.font.as_deref().filter(|f| f.starts_with('+')) {
            own.font = self.paint.theme().and_then(|t| t.font(name)).filter(|f| !f.is_empty()).map(str::to_string);
        }
        props.overlay(&own);
        props
    }

    fn add(&self, ctx: &mut Ctx, props: &RunProps) -> StyleId {
        let style = TextStyle::from_props(props, 0., &|c| self.paint.color_with_override(c, self.map));
        ctx.styles.add(ctx.measure, style)
    }

    pub fn style(&self, ctx: &mut Ctx, part: Option<&Element>) -> StyleId {
        self.add(ctx, &self.of(part))
    }

    /// The look of one part over another's: a point's label over its series'.
    pub fn style_over(&self, ctx: &mut Ctx, under: &Element, part: &Element) -> StyleId {
        let props = self.within(&[Some(under), Some(part)]);
        self.add(ctx, &props)
    }

    fn within(&self, parts: &[Option<&Element>]) -> RunProps {
        parts.iter().flatten().fold(self.base.clone(), |props, part| {
            let own = part.child(ns::C, "txPr").and_then(|t| t.descendant(ns::A, "defRPr"));
            self.over(&props, own)
        })
    }

    /// The runs of a part's own text (`rich`), over the look of the `parts` it's in. `field` gives
    /// what a field shows, or `None` for the text saved in it.
    pub fn runs(
        &self,
        ctx: &mut Ctx,
        rich: &Element,
        parts: &[Option<&Element>],
        field: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<(String, StyleId)> {
        self.rich(ctx, rich, &self.within(parts), field)
    }

    fn rich(&self, ctx: &mut Ctx, rich: &Element, base: &RunProps, field: &dyn Fn(&str) -> Option<String>) -> Vec<(String, StyleId)> {
        let mut runs: Vec<(String, StyleId)> = Vec::new();
        let mut last = None;
        for p in rich.children_named(ns::A, "p") {
            let props = self.over(base, p.child(ns::A, "pPr").and_then(|p| p.child(ns::A, "defRPr")));
            if let Some(style) = last {
                runs.push(("\n".into(), style));
            }
            for run in p.elements() {
                let saved = || run.child(ns::A, "t").map(Element::text).unwrap_or_default();
                let text = match run.local.as_str() {
                    "r" => saved(),
                    "fld" => run.attr("type").and_then(field).unwrap_or_else(saved),
                    "br" => "\n".into(),
                    _ => continue,
                };
                let style = self.add(ctx, &self.over(&props, run.child(ns::A, "rPr")));
                runs.push((text, style));
            }
            last = runs.last().map(|(_, s)| *s).or_else(|| Some(self.add(ctx, &props)));
        }
        runs
    }

    /// How an axis or its gridlines are ruled, or `None` if they aren't. With no color of their own,
    /// they're the text color's middle gray.
    pub fn rule(&self, part: &Element) -> Option<Rule> {
        let line = part.child(ns::C, "spPr").and_then(|p| p.child(ns::A, "ln"));
        if line.is_some_and(|l| l.child(ns::A, "noFill").is_some()) {
            return None;
        }
        self.outline(Some(part)).or_else(|| {
            let ink = self.paint.color_with_override(&Color::scheme("tx1"), self.map).rgb;
            let soft = |v: u8| (f64::from(v) + (255. - f64::from(v)) * 0.525).round() as u8;
            let css = office_core::drawing::Rgba { rgb: office_core::drawing::Rgb(soft(ink.0), soft(ink.1), soft(ink.2)), alpha: 1. }.css();
            let width = line.and_then(|l| l.attr("w")?.parse::<f64>().ok()).map_or(1., |w| w / 9525.);
            Some(Rule(css, width.clamp(0.25, 50.), dash(line)))
        })
    }

    /// A part's own outline, if it has one with a color.
    pub fn outline(&self, part: Option<&Element>) -> Option<Rule> {
        let line = part?.child(ns::C, "spPr")?.child(ns::A, "ln")?;
        let color = self.paint.color_with_override(&solid(Some(line))?, self.map).css();
        let width = line.attr("w").and_then(|w| w.parse::<f64>().ok()).map_or(1., |w| w / 9525.);
        Some(Rule(color, width.clamp(0.25, 50.), dash(Some(line))))
    }

    /// The fill and outline a part of the chart sits on.
    pub fn frame(&self, part: Option<&Element>, at: Boxed, out: &mut Vec<Item>) {
        let props = part.and_then(|p| p.child(ns::C, "spPr"));
        let css = |c: Color| self.paint.color_with_override(&c, self.map).css();
        let line = props.and_then(|p| p.child(ns::A, "ln"));
        let (fill, stroke) = (area(props).map(css), solid(line).map(css));
        if fill.is_some() || stroke.is_some() {
            let sw = if stroke.is_some() { line.and_then(|l| l.attr("w")?.parse::<f64>().ok()).map_or(1., |w| w / 9525.) } else { 0. };
            let d = format!("M0 0H{0}V{1}H0Z", r(at.w), r(at.h));
            out.push(Item::Path { x: r(at.x), y: r(at.y), d, fill, stroke, sw: r(sw), dash: dash(line), ink: false });
        }
    }

    /// The chart's title or an axis's, whose runs can each look different. PowerPoint makes both
    /// bold, and the chart's title a fifth larger than the rest, unless the title says otherwise.
    pub fn title(&self, ctx: &mut Ctx, title: Option<&Element>, text: &str, main: bool, width: f64) -> Option<Block> {
        let mut base = RunProps { bold: Some(true), ..self.base.clone() };
        if let Some(size) = base.size.as_mut().filter(|_| main) {
            let chart_sets_it = size.points() != DEFAULT_PT;
            *size = FontSize::from_points(if chart_sets_it { size.points() * 1.2 } else { 18. });
        }
        let own = title.and_then(|t| t.elements().find(|e| e.local == "txPr"));
        let base = self.over(&base, own.and_then(|t| t.descendant(ns::A, "defRPr")));
        let rich = title.and_then(|t| t.elements().find(|e| e.local == "tx")?.elements().find(|e| e.local == "rich"));
        let mut runs = rich.map(|r| self.rich(ctx, r, &base, &|_| None)).unwrap_or_default();
        if runs.iter().all(|(t, _)| t.trim().is_empty()) {
            runs = vec![(text.to_string(), self.add(ctx, &base))];
        }
        block(ctx, &runs, Align::Center, width)
    }
}

/// Lays out `runs` in at most `width` pixels, on as many lines as that takes.
pub(super) fn block(ctx: &mut Ctx, runs: &[(String, StyleId)], align: Align, width: f64) -> Option<Block> {
    let text: String = runs.iter().map(|(t, _)| t.as_str()).collect();
    if text.trim().is_empty() || text.len() > 2048 || width <= 0. {
        return None;
    }
    let mut spec = ParaSpec::plain(&text, runs[0].1);
    if runs.len() > 1 {
        spec.items.clear();
        let mut at = 0;
        for (text, style) in runs {
            for mut item in ParaSpec::plain(text, *style).items {
                item.start += at;
                item.end += at;
                spec.items.push(item);
            }
            at += text.len() as u32;
        }
    }
    // Tabs align to nothing here: they read as spaces.
    for item in &mut spec.items {
        if let ItemKind::Tab(style) = item.kind {
            item.kind = ItemKind::Text(style);
        }
    }
    spec.text = spec.text.replace('\t', " ");
    spec.align = align;
    spec.rtl = para::first_strong_rtl(&spec.text) == Some(true);
    spec.line_gap = false;
    let layout = para::layout(ctx, &spec, width);
    let h = layout.height;
    let w = layout.lines.iter().map(|l| l.frags.iter().map(|f| f.width).sum::<f64>()).fold(0., f64::max);
    let para = ParaBox { path: Path::top(0), spec: spec.into(), layout: layout.into(), keep: Keep::default(), y: 0., wrapped: false };
    Some(Block { para, width, w, h })
}

impl Block {
    pub fn lines(&self) -> usize {
        self.para.layout.lines.len().max(1)
    }

    /// The text of the first `rows` lines.
    pub fn text_through(&self, rows: usize) -> &str {
        let end = self.para.layout.lines.get(rows - 1).map_or(self.para.spec.text.len(), |l| l.end as usize);
        &self.para.spec.text[..end]
    }

    /// Draws the text with the layout's own left edge at `x` and its top at `y`.
    pub fn draw(&self, ctx: &mut Ctx, x: f64, y: f64, out: &mut Vec<Item>) {
        for line in &self.para.layout.lines {
            paint_line(ctx, &self.para, line, x, y + line.top, &mut Sink { objects: &mut NoObjects, links: &|_, _| None, out });
        }
    }
}
