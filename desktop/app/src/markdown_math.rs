// TeX math and front matter in the Markdown preview, as gpui-base plugins.
// Equations are laid out with office-math while the preview parses, off the
// UI thread, and drawn as outlines in the text's color, as main's
// markdownMath.ts draws them with the same module. An equation that doesn't
// parse shows its source in red with the reason on hover. Front matter shows
// as main's Properties table.
use crate::markdown_text::{self, Yaml};
use crate::theme::c as tc;
use gpui::{prelude::FluentBuilder, *};
use gpui_base::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast::Node,
};

/// Equations are laid out at this size and scaled to the text's.
const SIZE: f64 = 100.;
/// Body text size: display math is drawn at it, as main's `.math-display`.
pub const BODY: f32 = 15.5;

enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// An equation's outlines at `SIZE`, with the top left of its box at 0, 0.
pub struct Equation {
    tex: String,
    paths: Vec<(Option<u32>, Vec<Seg>)>,
    width: f32,
    height: f32,
    ascent: f32,
    error: Option<String>,
}

impl Equation {
    pub fn new(tex: &str, display: bool) -> Self {
        let mut eq = Equation {
            tex: tex.to_owned(),
            paths: vec![],
            width: 0.,
            height: 0.,
            ascent: 0.,
            error: None,
        };
        let math = match office_math::tex::parse(tex.trim(), display) {
            Ok(m) => m,
            Err(e) => {
                eq.error = Some(e);
                return eq;
            }
        };
        let Some(l) = office_math::layout(&math, SIZE) else {
            eq.error = Some("The math font isn't loaded.".into());
            return eq;
        };
        let pad = SIZE * 0.05;
        let top = (l.ink[1].min(-l.ascent) - pad).min(-l.ascent);
        let left = l.ink[0].min(0.);
        let width = l.ink[2].max(l.width) - left;
        let height = l.ink[3].max(l.descent) + pad - top;
        eq.width = width as f32;
        eq.height = height as f32;
        eq.ascent = -top as f32;
        eq.paths = office_math::render::paths(&l)
            .into_iter()
            .map(|(color, d)| (color, segments(&d, -left, -top)))
            .collect();
        eq
    }
    fn paint(&self, origin: Point<Pixels>, k: f32, ink: Hsla, w: &mut Window) {
        let at = |x: f32, y: f32| origin + point(px(x * k), px(y * k));
        for (color, segs) in &self.paths {
            let mut path = PathBuilder::fill();
            for s in segs {
                match *s {
                    Seg::Move(x, y) => path.move_to(at(x, y)),
                    Seg::Line(x, y) => path.line_to(at(x, y)),
                    Seg::Quad(x1, y1, x, y) => path.curve_to(at(x, y), at(x1, y1)),
                    Seg::Cubic(x1, y1, x2, y2, x, y) => {
                        path.cubic_bezier_to(at(x, y), at(x1, y1), at(x2, y2))
                    }
                    Seg::Close => path.close(),
                }
            }
            if let Ok(path) = path.build() {
                w.paint_path(path, color.map_or(ink, |c| rgb(c).into()));
            }
        }
    }
    /// The drawing at `size` pixels per em, or its source in red.
    fn element(eq: &std::sync::Arc<Self>, size: f32, ink: Hsla) -> AnyElement {
        if let Some(error) = &eq.error {
            let error = SharedString::from(error.clone());
            return div()
                .id(SharedString::from(format!("math-error-{}", eq.tex)))
                .text_color(tc().danger)
                .text_size(px(size * 0.9))
                .child(eq.tex.clone())
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(error.clone()).build(w, cx)
                })
                .into_any_element();
        }
        let k = size / SIZE as f32;
        let eq = eq.clone();
        let (width, height) = (eq.width * k, eq.height * k);
        canvas(
            |_, _, _| (),
            move |b, _, w, _| eq.paint(b.origin, k, ink, w),
        )
        .w(px(width))
        .h(px(height))
        .into_any_element()
    }
}

fn segments(d: &str, dx: f64, dy: f64) -> Vec<Seg> {
    use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
    let p = |x: f64, y: f64| ((x + dx) as f32, (y + dy) as f32);
    let mut out = Vec::new();
    for segment in SimplifyingPathParser::from(d) {
        out.push(match segment {
            Ok(MoveTo { x, y }) => {
                let (x, y) = p(x, y);
                Seg::Move(x, y)
            }
            Ok(LineTo { x, y }) => {
                let (x, y) = p(x, y);
                Seg::Line(x, y)
            }
            Ok(Quadratic { x1, y1, x, y }) => {
                let ((x1, y1), (x, y)) = (p(x1, y1), p(x, y));
                Seg::Quad(x1, y1, x, y)
            }
            Ok(CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            }) => {
                let ((x1, y1), (x2, y2), (x, y)) = (p(x1, y1), p(x2, y2), p(x, y));
                Seg::Cubic(x1, y1, x2, y2, x, y)
            }
            Ok(ClosePath) => Seg::Close,
            Err(_) => break,
        });
    }
    out
}

/// `$…$` inside a line. `$$…$$` in a line counts too; a paragraph of only
/// that is display math (see `Blocks`).
pub struct InlineMath;

/// The TeX of an inline math node, by main's rules for `$`.
fn inline_tex<'a>(node: &Node, cx: &MarkdownParseContext<'a>) -> Option<(&'a str, bool)> {
    let Node::InlineMath(_) = node else {
        return None;
    };
    let source = cx.node_source(node)?;
    if let Some(inner) = source.strip_prefix("$$").and_then(|s| s.strip_suffix("$$")) {
        return Some((inner, true));
    }
    // A price such as "$5 and $10" stays text, as on main.
    (markdown_text::inline_math(source, 0) == Some(source.len()))
        .then(|| (&source[1..source.len() - 1], false))
}

impl MarkdownPlugin for InlineMath {
    fn name(&self) -> &str {
        "math"
    }
    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let (tex, _) = inline_tex(node, cx)?;
        let source = cx.node_source(node)?;
        Some(
            MarkdownNode::new("math", std::sync::Arc::new(Equation::new(tex, false)))
                .text(source.to_owned())
                .accessibility_label(tex.to_owned()),
        )
    }
    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        let eq = node.data::<std::sync::Arc<Equation>>()?;
        let size = f32::from(context.font_size());
        let ink = context.text_style().color;
        let element = Equation::element(eq, size, ink);
        Some(if eq.error.is_none() {
            InlineElement::new(element).with_baseline(px(eq.ascent * size / SIZE as f32))
        } else {
            InlineElement::new(element)
        })
    }
}

/// Display math and front matter.
pub struct Blocks;

enum BlockData {
    Math(std::sync::Arc<Equation>),
    Matter(Option<Vec<(String, Yaml)>>, String),
}

impl MarkdownPlugin for Blocks {
    fn is_block(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "writan-block"
    }
    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let source = cx.node_source(node).unwrap_or_default().to_owned();
        let data = match node {
            Node::Math(m) => BlockData::Math(std::sync::Arc::new(Equation::new(&m.value, true))),
            Node::Paragraph(p) if p.children.len() == 1 => {
                let (tex, double) = inline_tex(&p.children[0], cx)?;
                if !double {
                    return None;
                }
                BlockData::Math(std::sync::Arc::new(Equation::new(tex, true)))
            }
            Node::Yaml(y) => BlockData::Matter(markdown_text::yaml(&y.value), y.value.clone()),
            _ => return None,
        };
        Some(MarkdownNode::new("writan-block", data).text(source))
    }
    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        match node.data::<BlockData>() {
            Some(BlockData::Math(eq)) => div()
                .id(SharedString::from(format!("math-{}", eq.tex)))
                .w_full()
                .my(px(BODY * 0.8))
                .flex()
                .justify_center()
                .overflow_x_scroll()
                .child(Equation::element(eq, BODY, tc().fg))
                .into_any_element(),
            Some(BlockData::Matter(Some(map), _)) => properties(map).into_any_element(),
            Some(BlockData::Matter(None, raw)) => div()
                .mb(px(BODY * 2.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(tc().field)
                .text_size(px(13.))
                .text_color(tc().fg_muted)
                .child(raw.clone())
                .into_any_element(),
            None => div().into_any_element(),
        }
    }
}

fn chip(text: String) -> Div {
    div()
        .px(px(8.))
        .py(px(1.))
        .mr(px(2.))
        .rounded_full()
        .border_1()
        .border_color(tc().line)
        .text_size(px(BODY * 0.9 * 0.92))
        .child(text)
}

fn value(v: &Yaml) -> AnyElement {
    match v {
        Yaml::Null => div()
            .text_color(tc().fg_faint)
            .child("—")
            .into_any_element(),
        Yaml::Text(s) if s.is_empty() => div()
            .text_color(tc().fg_faint)
            .child("—")
            .into_any_element(),
        Yaml::Text(s) => div().child(s.clone()).into_any_element(),
        Yaml::Bool(b) => div()
            .flex()
            .child(chip(if *b { "Yes" } else { "No" }.into()))
            .into_any_element(),
        Yaml::List(items)
            if items
                .iter()
                .all(|i| !matches!(i, Yaml::Map(_) | Yaml::List(_))) =>
        {
            div()
                .flex()
                .flex_wrap()
                .gap(px(2.))
                .children(items.iter().map(|i| {
                    chip(match i {
                        Yaml::Text(s) => s.clone(),
                        Yaml::Bool(b) => b.to_string(),
                        _ => String::new(),
                    })
                }))
                .into_any_element()
        }
        Yaml::List(items) => div()
            .flex()
            .flex_col()
            .children(items.iter().map(value))
            .into_any_element(),
        Yaml::Map(map) => div()
            .flex()
            .flex_col()
            .children(map.iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap(px(12.))
                    .py(px(3.))
                    .child(
                        div()
                            .text_color(tc().fg_faint)
                            .child(markdown_text::humanize(k)),
                    )
                    .child(div().flex_1().min_w_0().child(value(v)))
            }))
            .into_any_element(),
    }
}

/// Front matter as main's Properties table. Agent Skills (a name and a
/// description) lead with a Skill row instead of the title.
fn properties(map: &[(String, Yaml)]) -> Div {
    let skill = matches!(
        map.iter().find(|(k, _)| k == "name"),
        Some((_, Yaml::Text(_)))
    ) && matches!(
        map.iter().find(|(k, _)| k == "description"),
        Some((_, Yaml::Text(_)))
    );
    let rows: Vec<(String, &Yaml)> = if skill {
        let name = &map.iter().find(|(k, _)| k == "name").expect("checked").1;
        std::iter::once(("Skill".to_owned(), name))
            .chain(
                map.iter()
                    .filter(|(k, _)| k != "name")
                    .map(|(k, v)| (markdown_text::humanize(k), v)),
            )
            .collect()
    } else {
        map.iter()
            .map(|(k, v)| (markdown_text::humanize(k), v))
            .collect()
    };
    div()
        .mb(px(BODY * 2.))
        .rounded(px(12.))
        .border_1()
        .border_color(tc().line)
        .bg(tc().field)
        .overflow_hidden()
        .text_size(px(BODY * 0.9))
        .when(!skill, |d| {
            d.child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(tc().line)
                    .text_size(px(BODY * 0.9 * 0.75))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tc().fg_faint)
                    .child("PROPERTIES"),
            )
        })
        .children(rows.into_iter().enumerate().map(|(i, (k, v))| {
            div()
                .flex()
                .when(i > 0, |d| d.border_t_1().border_color(tc().line))
                .child(
                    div()
                        .w(relative(0.28))
                        .min_w(px(110.))
                        .px(px(16.))
                        .py(px(9.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tc().fg_faint)
                        .child(k),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(16.))
                        .py(px(9.))
                        .child(value(v)),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn equations_lay_out_or_report_their_error() {
        if !office_math::has_font() {
            office_math::set_font(crate::paint::math_font());
        }
        let eq = Equation::new("\\frac{1}{3} + e^{i\\pi}", false);
        assert!(eq.error.is_none());
        assert!(eq.width > 0. && eq.height > eq.ascent && eq.ascent > 0.);
        assert!(!eq.paths.is_empty());
        let bad = Equation::new("\\frac{1}{", false);
        assert!(bad.error.is_some() && bad.paths.is_empty());
    }
}
