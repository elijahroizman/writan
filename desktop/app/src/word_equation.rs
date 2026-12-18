// The equation editor, as main's LatexMathModal: a LaTeX field with
// snippets, inline or display style, size and color, and a live preview.
// Ctrl+Enter (Command+Enter on macOS) inserts or updates, Escape closes.
use super::*;
use crate::word_commands::Spec;
use gpui_component::input::{Textarea, TextareaState};

/// Main's color swatches.
const SWATCHES: [&str; 6] = [
    "#000000", "#FFFFFF", "#1E40AF", "#DC2626", "#15803D", "#7C3AED",
];

/// Main's snippets: label, what goes in, and the tip.
const SNIPPETS: [(&str, &str, &str); 10] = [
    ("a/b", "\\frac{a}{b}", "Fraction"),
    ("√x", "\\sqrt{x}", "Square root"),
    ("xⁿ", "x^{n}", "Superscript / power"),
    ("xᵢ", "x_{i}", "Subscript"),
    ("∑", "\\sum_{i=1}^{n} x_i", "Summation"),
    ("∫", "\\int_{a}^{b} f(x)\\,dx", "Integral"),
    ("lim", "\\lim_{x \\to \\infty}", "Limit"),
    (
        "[ ]",
        "\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}",
        "2×2 Matrix",
    ),
    ("±", "\\pm", "Plus-minus"),
    ("α β", "\\alpha + \\beta", "Greek letters"),
];

/// An open equation editor.
pub struct Editor {
    pub latex: Entity<TextareaState>,
    pub size: Entity<InputState>,
    /// The color as six hex digits, which the swatches also set.
    pub color: Entity<InputState>,
    pub display: bool,
    /// Editing the selected equation rather than inserting a new one.
    pub edit: bool,
    pub error: Option<String>,
}

/// The equation as the preview draws it.
#[derive(Debug, PartialEq)]
pub enum Preview {
    Empty,
    Error(String),
    /// Outline paths with their origin at the top left, their color, and the size in pixels.
    Drawn {
        paths: Vec<(Option<u32>, String)>,
        width: f64,
        height: f64,
    },
}

/// Draws `spec` as main's preview does: `fontSizePt` at 96 dpi, with a
/// little padding round the ink. Answers the paths offset to the top left.
pub fn preview(spec: &Spec) -> Preview {
    let source = spec.latex.trim();
    if source.is_empty() {
        return Preview::Empty;
    }
    if !office_math::has_font() {
        office_math::set_font(crate::paint::math_font());
    }
    let math = match office_math::tex::parse(source, spec.display) {
        Ok(m) => m,
        Err(e) => return Preview::Error(e),
    };
    let size = spec.size() * 96. / 72.;
    let Some(l) = office_math::layout(&math, size) else {
        return Preview::Error("The math font isn't loaded.".into());
    };
    let pad = (size * 0.05).max(1.);
    let [x0, y0, x1, y1] = l.ink;
    let left = x0.min(0.) - pad;
    let top = y0.min(-l.ascent) - pad;
    let width = x1.max(l.width) + pad - left;
    let height = y1.max(l.descent) + pad - top;
    let paths = office_math::render::paths(&l)
        .into_iter()
        .map(|(c, d)| (c, translate(&d, -left, -top)))
        .collect();
    Preview::Drawn {
        paths,
        width,
        height,
    }
}

/// Moves every point of SVG path data by `(dx, dy)`.
fn translate(d: &str, dx: f64, dy: f64) -> String {
    use std::fmt::Write;
    use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
    let mut out = String::with_capacity(d.len() + 16);
    for segment in SimplifyingPathParser::from(d) {
        let _ = match segment {
            Ok(MoveTo { x, y }) => write!(out, "M{} {}", x + dx, y + dy),
            Ok(LineTo { x, y }) => write!(out, "L{} {}", x + dx, y + dy),
            Ok(Quadratic { x1, y1, x, y }) => {
                write!(out, "Q{} {} {} {}", x1 + dx, y1 + dy, x + dx, y + dy)
            }
            Ok(CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            }) => write!(
                out,
                "C{} {} {} {} {} {}",
                x1 + dx,
                y1 + dy,
                x2 + dx,
                y2 + dy,
                x + dx,
                y + dy
            ),
            Ok(ClosePath) => write!(out, "Z"),
            Err(_) => break,
        };
    }
    out
}

/// Whether a color is so light that the preview needs a dark background, as on main.
fn light(hex: &str) -> bool {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let (r, g, b) = ((n >> 16) & 255, (n >> 8) & 255, n & 255);
    (0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64) / 255. > 0.72
}

impl Editor {
    pub fn spec(&self, cx: &App) -> Spec {
        Spec {
            latex: self.latex.read(cx).value().to_string(),
            display: self.display,
            font_size_pt: self.size.read(cx).value().trim().parse().unwrap_or(12.),
            color: Spec::color_of(&self.color.read(cx).value()),
        }
    }
}

impl Workspace {
    /// Opens the equation editor: the selected equation, or a new one from
    /// the selected text. `edit_only` (a double-click, the inspector's Edit)
    /// opens nothing when no equation is selected.
    pub fn open_equation(&mut self, edit_only: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        let s = t.doc.state();
        let existing = s.math_tag.as_deref().and_then(Spec::parse);
        if existing.is_none() && edit_only {
            return;
        }
        let edit = existing.is_some();
        let spec = existing.unwrap_or_else(|| Spec {
            latex: crate::word_commands::equation_source(&mut t.doc),
            display: false,
            font_size_pt: s.size.map_or(12., |n| (n as f64 / 2. * 10.).round() / 10.),
            color: Spec::color_of(s.color.as_deref().unwrap_or("000000")),
        });
        let end = spec.latex.len();
        let latex = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(3, 8)
                .placeholder("e.g. \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}")
                .default_value(spec.latex.clone())
        });
        latex.update(cx, |s, cx| s.set_selected_range(end..end, cx));
        let size =
            cx.new(|cx| InputState::new(w, cx).default_value(format!("{}", spec.font_size_pt)));
        let color = cx.new(|cx| {
            InputState::new(w, cx).default_value(spec.color.trim_start_matches('#').to_owned())
        });
        latex.focus_handle(cx).focus(w, cx);
        t.equation = Some(Editor {
            latex,
            size,
            color,
            display: spec.display,
            edit,
            error: None,
        });
        cx.notify();
    }

    pub fn close_equation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.equation = None;
        }
        self.focus.focus(w, cx);
        self.redraw(w, cx);
    }

    /// Inserts the equation, or updates the selected one, then closes.
    pub fn commit_equation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        let Some(e) = &t.equation else { return };
        let spec = e.spec(cx);
        let edit = e.edit;
        t.stamp();
        match crate::word_commands::equation(&mut t.doc, &spec, edit) {
            Ok(()) => self.close_equation(w, cx),
            Err(err) => {
                if let Some(e) = &mut t.equation {
                    e.error = Some(err.to_string());
                }
                cx.notify()
            }
        }
    }

    /// Keys for the open equation editor, before anything else sees them.
    /// Answers whether the editor took the key.
    pub fn equation_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .tabs
            .get(self.active)
            .and_then(File::word)
            .is_some_and(|t| t.equation.is_some())
        {
            return false;
        }
        let primary = if cfg!(target_os = "macos") {
            key.modifiers.platform
        } else {
            key.modifiers.control
        };
        match key.key.as_str() {
            "escape" => self.close_equation(w, cx),
            "enter" if primary => self.commit_equation(w, cx),
            _ => return false,
        }
        true
    }

    fn equation_edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Editor)) {
        if let Some(e) = self
            .tabs
            .get_mut(self.active)
            .and_then(File::word_mut)
            .and_then(|t| t.equation.as_mut())
        {
            f(e);
            e.error = None;
        }
        cx.notify()
    }

    /// The equation editor over the window, while it is open.
    pub fn equation_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let e = self
            .tabs
            .get(self.active)
            .and_then(File::word)?
            .equation
            .as_ref()?;
        let spec = e.spec(cx);
        let drawn = preview(&spec);
        let can = !spec.latex.trim().is_empty() && matches!(drawn, Preview::Drawn { .. });
        let primary = if cfg!(target_os = "macos") {
            "⌘↩"
        } else {
            "Ctrl+Enter"
        };
        let chip = |id: SharedString, label: SharedString| {
            div()
                .id(id)
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgba(0x0000001f))
                .bg(rgb(FIELD))
                .text_size(px(11.5))
                .cursor_pointer()
                .child(label)
        };
        let mut snippets = div().flex().flex_wrap().gap(px(5.));
        for (label, insert, title) in SNIPPETS {
            snippets = snippets.child(
                chip(SharedString::from(format!("snippet {label}")), label.into())
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
                    .on_click(cx.listener(move |a, _, w, cx| {
                        if let Some(e) = a
                            .tabs
                            .get(a.active)
                            .and_then(File::word)
                            .and_then(|t| t.equation.as_ref())
                        {
                            let latex = e.latex.clone();
                            latex.update(cx, |s, cx| s.insert(insert, w, cx));
                            latex.focus_handle(cx).focus(w, cx);
                        }
                        cx.notify()
                    })),
            );
        }
        let style = |display: bool, label: &'static str| {
            let on = e.display == display;
            div()
                .id(label)
                .px(px(9.))
                .py(px(3.))
                .rounded(px(5.))
                .text_size(px(11.5))
                .cursor_pointer()
                .when(on, |d| d.bg(rgb(BLUE)).text_color(white()))
                .child(label)
                .on_click(
                    cx.listener(move |a, _, _, cx| a.equation_edit(cx, |e| e.display = display)),
                )
        };
        let mut colors = row().gap(px(5.)).child(
            div()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child("Color"),
        );
        for sw in SWATCHES {
            let on = spec.color.eq_ignore_ascii_case(sw);
            let field = e.color.clone();
            colors = colors.child(
                div()
                    .id(SharedString::from(format!("Color {sw}")))
                    .size(px(18.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(rgb(u32::from_str_radix(&sw[1..], 16).unwrap_or(0)))
                    .border_2()
                    .border_color(if on { rgb(BLUE) } else { rgba(0x00000026) })
                    .on_click(cx.listener(move |a, _, w, cx| {
                        field.update(cx, |s, cx| s.set_value(&sw[1..], w, cx));
                        a.equation_edit(cx, |_| {})
                    })),
            );
        }
        // A color of the person's own, as six hex digits, where main has the system picker.
        colors = colors.child(
            row()
                .gap(px(2.))
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child("#")
                .child(div().w(px(72.)).child(Input::new(&e.color))),
        );
        let dark = light(&spec.color);
        let ink = rgb(u32::from_str_radix(spec.color.trim_start_matches('#'), 16).unwrap_or(0));
        let canvas_box = match drawn {
            Preview::Empty => div()
                .text_size(px(12.))
                .text_color(rgb(if dark { 0xa1a1aa } else { 0x71717a }))
                .child("Live equation preview"),
            Preview::Error(msg) => row()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(rgb(0xdc2626))
                .child(msg),
            Preview::Drawn {
                paths,
                width,
                height,
            } => {
                // Shrink an equation too big for the box, as scrolling would on main.
                let k = (488. / width).min(172. / height).min(1.);
                div()
                    .w(px((width * k) as f32))
                    .h(px((height * k) as f32))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, _| {
                                for (c, d) in &paths {
                                    let fill = c.map(rgb).unwrap_or(ink);
                                    paint_svg_path(w, b.origin, k, d, fill)
                                }
                            },
                        )
                        .size_full(),
                    )
            }
        };
        let title = if e.edit {
            "Edit LaTeX equation".to_string()
        } else {
            "Insert LaTeX math into Word".to_string()
        };
        let dialog =
            col()
                .w(px(520.))
                .rounded(px(12.))
                .bg(white())
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    row()
                        .px(px(16.))
                        .py(px(12.))
                        .border_b_1()
                        .border_color(rgba(0x00000014))
                        .gap(px(8.))
                        .child(icon("Sigma"))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(spacer())
                        .child(
                            div()
                                .id("Close equation")
                                .size(px(26.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x0000000d)))
                                .child(icon("X").text_color(rgb(MUTED)))
                                .on_click(cx.listener(|a, _, w, cx| a.close_equation(w, cx))),
                        ),
                )
                .child(
                    col()
                        .p(px(16.))
                        .gap(px(12.))
                        .child(
                            row()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .child("LaTeX expression"),
                                )
                                .child(spacer())
                                .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(
                                    format!(
                                        "{primary} to {}",
                                        if e.edit { "update" } else { "insert" }
                                    ),
                                )),
                        )
                        .child(
                            div()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(rgba(0x0000001f))
                                .bg(rgb(FIELD))
                                .font_family("monospace")
                                .child(
                                    Textarea::new(&e.latex)
                                        .appearance(false)
                                        .bordered(false)
                                        .px(px(10.))
                                        .py(px(8.))
                                        .text_size(px(12.5)),
                                ),
                        )
                        .child(snippets)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    row()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(rgb(MUTED))
                                                .child("Style"),
                                        )
                                        .child(
                                            row()
                                                .p(px(2.))
                                                .rounded(px(7.))
                                                .border_1()
                                                .border_color(rgba(0x0000001f))
                                                .bg(rgb(FIELD))
                                                .child(style(false, "Inline ($…$)"))
                                                .child(style(true, "Display ($$…$$)")),
                                        ),
                                )
                                .child(
                                    row()
                                        .gap(px(6.))
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .child("Size")
                                        .child(div().w(px(56.)).child(Input::new(&e.size)))
                                        .child("pt"),
                                )
                                .child(colors),
                        )
                        .child(
                            div()
                                .min_h(px(82.))
                                .max_h(px(200.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(0x0000001f))
                                .bg(rgb(if dark { 0x18181b } else { 0xffffff }))
                                .flex()
                                .items_center()
                                .justify_center()
                                .p(px(14.))
                                .child(canvas_box),
                        )
                        .when_some(e.error.clone(), |d, msg| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0xdc2626))
                                    .child(msg),
                            )
                        }),
                )
                .child(
                    row()
                        .justify_end()
                        .gap(px(8.))
                        .px(px(16.))
                        .py(px(10.))
                        .border_t_1()
                        .border_color(rgba(0x00000014))
                        .child(
                            div()
                                .id("Cancel equation")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(rgba(0x0000001f))
                                .cursor_pointer()
                                .child("Cancel")
                                .on_click(cx.listener(|a, _, w, cx| a.close_equation(w, cx))),
                        )
                        .child(
                            div()
                                .id("Commit equation")
                                .px(px(14.))
                                .py(px(6.))
                                .rounded(px(7.))
                                .map(|d| {
                                    if can {
                                        d.bg(rgb(BLUE)).text_color(white()).cursor_pointer()
                                    } else {
                                        d.bg(rgba(0x0000001f)).text_color(rgb(MUTED))
                                    }
                                })
                                .child(if e.edit {
                                    "Update equation"
                                } else {
                                    "Insert equation"
                                })
                                .when(can, |d| {
                                    d.on_click(cx.listener(|a, _, w, cx| a.commit_equation(w, cx)))
                                }),
                        ),
                );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_center()
                .items_center()
                .bg(rgba(0x00000020))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|a, _, w, cx| a.close_equation(w, cx)),
                )
                .child(dialog),
        )
    }
}

/// Fills SVG path data drawn at `origin`, `k` times as big.
fn paint_svg_path(w: &mut Window, origin: Point<Pixels>, k: f64, d: &str, fill: Rgba) {
    use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
    let at = |a: f64, b: f64| origin + point(px((a * k) as f32), px((b * k) as f32));
    let mut path = PathBuilder::fill();
    for segment in SimplifyingPathParser::from(d) {
        match segment {
            Ok(MoveTo { x, y }) => path.move_to(at(x, y)),
            Ok(LineTo { x, y }) => path.line_to(at(x, y)),
            Ok(Quadratic { x1, y1, x, y }) => path.curve_to(at(x, y), at(x1, y1)),
            Ok(CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            }) => path.cubic_bezier_to(at(x, y), at(x1, y1), at(x2, y2)),
            Ok(ClosePath) => path.close(),
            Err(_) => break,
        }
    }
    if let Ok(path) = path.build() {
        w.paint_path(path, fill);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn spec(latex: &str) -> Spec {
        Spec {
            latex: latex.into(),
            display: false,
            font_size_pt: 12.,
            color: "#000000".into(),
        }
    }

    #[test]
    fn the_preview_draws_shows_errors_and_waits_for_text() {
        assert_eq!(preview(&spec("  ")), Preview::Empty);
        assert!(matches!(preview(&spec("\\frac{")), Preview::Error(_)));
        let Preview::Drawn {
            paths,
            width,
            height,
        } = preview(&spec("\\frac{a}{b}"))
        else {
            panic!("no drawing")
        };
        assert!(!paths.is_empty() && width > 0. && height > 0.);
        // Display style draws a bigger sum than inline.
        let size = |display| match preview(&Spec {
            display,
            ..spec("\\sum_{i=1}^n x_i")
        }) {
            Preview::Drawn { height, .. } => height,
            _ => 0.,
        };
        assert!(size(true) > size(false));
    }

    #[test]
    fn light_colors_get_a_dark_preview() {
        assert!(light("#FFFFFF"));
        assert!(!light("#000000"));
        assert!(!light("#1E40AF"));
    }

    #[test]
    fn paths_move_with_the_offset() {
        assert_eq!(translate("M0 0L1 2Z", 3., 4.), "M3 4L4 6Z");
    }
}
