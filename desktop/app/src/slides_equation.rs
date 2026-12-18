// The equation editor for slides, as main's LatexMathModal: a LaTeX field
// with snippets, inline or display style, size and color, and a live preview.
// Ctrl+Enter (Command+Enter on macOS) inserts or updates, Escape closes.
use super::*;
use anyhow::{Result, anyhow, bail, ensure};
use gpui_component::input::{Textarea, TextareaState};
use office_slides::view::SlidesView;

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

/// What an equation is: its LaTeX, style, size and color.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub latex: String,
    pub display: bool,
    pub font_size_pt: f64,
    /// `#RRGGBB`.
    pub color: String,
}

impl Spec {
    /// Main's starting point for a new equation on a slide.
    pub fn new_slide() -> Spec {
        Spec {
            latex: String::new(),
            display: true,
            font_size_pt: 28.,
            color: "#000000".into(),
        }
    }
    /// The spec in a slide equation's `writan:latex:` tag.
    pub fn parse(tag: &str) -> Option<Spec> {
        let raw = tag
            .strip_prefix(office_slides::view::LATEX_MATH_PREFIX)?
            .trim();
        let v: serde_json::Value = serde_json::from_str(raw).ok()?;
        Some(Spec {
            latex: v["latex"].as_str()?.to_owned(),
            display: v["display"].as_bool().unwrap_or(true),
            font_size_pt: v["fontSizePt"]
                .as_f64()
                .filter(|n| n.is_finite() && *n > 0.)
                .unwrap_or(28.),
            color: color_of(v["color"].as_str().unwrap_or("#000000")),
        })
    }
}

/// Main's normalizeHexColor: `#RRGGBB` in capitals, from six or three digits, or black.
pub fn color_of(s: &str) -> String {
    let hex = s.trim().trim_start_matches('#');
    let hex: String = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        _ => hex.to_owned(),
    };
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{}", hex.to_ascii_uppercase())
    } else {
        "#000000".into()
    }
}

/// The selected equation's id and spec.
pub fn selected(v: &SlidesView) -> Option<(u32, Spec)> {
    let &[id] = v.selection().frames.as_slice() else {
        return None;
    };
    Some((id, Spec::parse(v.frame(id)?.description.as_deref()?)?))
}

/// Inserts the equation, or replaces the selected one, as one change.
pub fn apply(v: &mut SlidesView, spec: &Spec) -> Result<()> {
    if spec.latex.trim().is_empty() {
        bail!("Enter a LaTeX expression")
    }
    ensure!(
        (6.0..=144.).contains(&spec.font_size_pt),
        "Enter a size from 6 to 144"
    );
    if !office_math::has_font() {
        office_math::set_font(crate::paint::math_font());
    }
    let math = office_math::tex::parse(&spec.latex, spec.display).map_err(anyhow::Error::msg)?;
    let color = u32::from_str_radix(spec.color.trim_start_matches('#'), 16).unwrap_or(0);
    let eq = office_math::omml::write(
        &math,
        office_math::OmmlTarget::Slides,
        spec.font_size_pt,
        color,
    );
    let layout = office_math::layout(&math, spec.font_size_pt * 96. / 72.)
        .ok_or_else(|| anyhow!("Unable to lay out equation"))?;
    let (w, h) = (layout.width + 12., layout.ascent + layout.descent + 12.);
    let json = serde_json::json!({
        "v": 1,
        "latex": spec.latex,
        "display": spec.display,
        "fontSizePt": spec.font_size_pt,
        "color": spec.color,
        "w": w,
        "h": h,
        "fingerprint": eq.fingerprint,
    });
    let tag = format!("{}{json}", office_slides::view::LATEX_MATH_PREFIX);
    if let Some((id, _)) = selected(v) {
        ensure!(
            v.update_math(id, &tag, &eq.xml, &eq.linear, w, h),
            "Cannot update equation"
        );
    } else if v.insert_math(&tag, &eq.xml, &eq.linear, w, h) == 0 {
        bail!("Cannot insert equation")
    }
    Ok(())
}

/// An open equation editor.
pub struct Editor {
    pub latex: Entity<TextareaState>,
    pub size: Entity<InputState>,
    pub color: Entity<InputState>,
    pub display: bool,
    pub edit: bool,
    pub error: Option<String>,
}

impl Editor {
    fn spec(&self, cx: &App) -> Spec {
        Spec {
            latex: self.latex.read(cx).value().to_string(),
            display: self.display,
            font_size_pt: self.size.read(cx).value().trim().parse().unwrap_or(28.),
            color: color_of(&self.color.read(cx).value()),
        }
    }
}

/// The equation as the preview draws it: outline paths with their origin at
/// the top left, and the size in pixels; or why it can't be drawn.
fn preview(spec: &Spec) -> Result<Option<Drawn>, String> {
    if spec.latex.trim().is_empty() {
        return Ok(None);
    }
    if !office_math::has_font() {
        office_math::set_font(crate::paint::math_font());
    }
    let math = office_math::tex::parse(spec.latex.trim(), spec.display)?;
    let size = spec.font_size_pt.clamp(6., 144.) * 96. / 72.;
    let l = office_math::layout(&math, size).ok_or("The math font isn't loaded.")?;
    let pad = (size * 0.05).max(1.);
    let [x0, y0, x1, y1] = l.ink;
    let (left, top) = (x0.min(0.) - pad, y0.min(-l.ascent) - pad);
    let (width, height) = (x1.max(l.width) + pad - left, y1.max(l.descent) + pad - top);
    Ok(Some(
        (office_math::render::paths(&l), width, height).map_paths(-left, -top),
    ))
}

/// Outline paths with their colors, and the width and height in pixels.
type Drawn = (Vec<(Option<u32>, String)>, f64, f64);

trait MapPaths {
    fn map_paths(self, dx: f64, dy: f64) -> Self;
}
impl MapPaths for Drawn {
    /// Moves every path by `(dx, dy)`, with the box as it is.
    fn map_paths(self, dx: f64, dy: f64) -> Self {
        let (paths, w, h) = self;
        let m = crate::paint_transform::Affine::translate(dx, dy);
        (
            paths
                .into_iter()
                .map(|(c, d)| (c, crate::paint_transform::map_path(&d, &m)))
                .collect(),
            w,
            h,
        )
    }
}

/// Whether a color is so light that the preview needs a dark background, as on main.
fn light(hex: &str) -> bool {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let (r, g, b) = ((n >> 16) & 255, (n >> 8) & 255, n & 255);
    (0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64) / 255. > 0.72
}

const MUTED: u32 = 0x6b6b70;
const FIELD: u32 = 0xf1f1f2;
const BLUE: u32 = 0x2f66d8;

impl Workspace {
    /// Opens the equation editor on the selected equation, or for a new one.
    pub fn open_slide_equation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &n.model else { return };
        let existing = selected(v).map(|(_, s)| s);
        let edit = existing.is_some();
        let spec = existing.unwrap_or_else(Spec::new_slide);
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
        n.slides.equation = Some(Box::new(Editor {
            latex,
            size,
            color,
            display: spec.display,
            edit,
            error: None,
        }));
        cx.notify()
    }

    fn close_slide_equation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) {
            n.slides.equation = None;
        }
        self.focus.focus(w, cx);
        self.redraw(w, cx)
    }

    fn commit_slide_equation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Some(e) = &n.slides.equation else { return };
        let spec = e.spec(cx);
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        match apply(v, &spec) {
            Ok(()) => self.close_slide_equation(w, cx),
            Err(err) => {
                if let Some(e) = &mut n.slides.equation {
                    e.error = Some(err.to_string());
                }
                cx.notify()
            }
        }
    }

    /// Keys for the open equation editor, before anything else sees them.
    /// Answers whether the editor took the key.
    pub fn slide_equation_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let open = matches!(self.tabs.get(self.active), Some(File::Other(n)) if n.slides.equation.is_some());
        if !open {
            return false;
        }
        let primary = if cfg!(target_os = "macos") {
            key.modifiers.platform
        } else {
            key.modifiers.control
        };
        match key.key.as_str() {
            "escape" => self.close_slide_equation(w, cx),
            "enter" if primary => self.commit_slide_equation(w, cx),
            _ => return false,
        }
        true
    }

    fn slide_equation_edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Editor)) {
        if let Some(e) = self
            .tabs
            .get_mut(self.active)
            .and_then(File::native)
            .and_then(|n| n.slides.equation.as_deref_mut())
        {
            f(e);
            e.error = None;
        }
        cx.notify()
    }

    /// The equation editor over the window, while it is open.
    pub fn slide_equation_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return None;
        };
        let e = n.slides.equation.as_deref()?;
        let spec = e.spec(cx);
        let drawn = preview(&spec);
        let can = matches!(drawn, Ok(Some(_)));
        let primary = if cfg!(target_os = "macos") {
            "⌘↩"
        } else {
            "Ctrl+Enter"
        };
        let row = || div().flex().flex_row().items_center();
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
            let latex = e.latex.clone();
            snippets = snippets.child(
                chip(SharedString::from(format!("snippet {label}")), label.into())
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
                    .on_click(cx.listener(move |_, _, w, cx| {
                        latex.update(cx, |s, cx| s.insert(insert, w, cx));
                        latex.focus_handle(cx).focus(w, cx);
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
                .on_click(cx.listener(move |a, _, _, cx| {
                    a.slide_equation_edit(cx, |e| e.display = display)
                }))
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
                        a.slide_equation_edit(cx, |_| {})
                    })),
            );
        }
        colors = colors.child(
            row()
                .gap(px(2.))
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child("#")
                .child(div().w(px(72.)).child(Input::new(&e.color))),
        );
        let ink = rgb(u32::from_str_radix(spec.color.trim_start_matches('#'), 16).unwrap_or(0));
        let shown = match drawn {
            Ok(None) => div()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child("Live equation preview"),
            Err(msg) => div()
                .text_size(px(12.))
                .text_color(rgb(0xdc2626))
                .child(msg),
            Ok(Some((paths, width, height))) => {
                // Shrink an equation too big for the box.
                let k = (488. / width).min(172. / height).min(1.);
                div()
                    .w(px((width * k) as f32))
                    .h(px((height * k) as f32))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, _| {
                                let m = crate::paint_transform::Affine::scale(k, k).then(
                                    crate::paint_transform::Affine::translate(
                                        f32::from(b.origin.x) as f64,
                                        f32::from(b.origin.y) as f64,
                                    ),
                                );
                                for (c, d) in &paths {
                                    crate::paint_transform::fill_path(
                                        w,
                                        &m,
                                        d,
                                        c.map(rgb).unwrap_or(ink),
                                    )
                                }
                            },
                        )
                        .size_full(),
                    )
            }
        };
        let title = if e.edit {
            "Edit LaTeX equation"
        } else {
            "Insert LaTeX math into Slides"
        };
        let action = |label: &'static str, primary: bool, enabled: bool| {
            div()
                .id(label)
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .text_size(px(13.))
                .bg(rgb(if primary { BLUE } else { FIELD }))
                .text_color(if primary {
                    white()
                } else {
                    rgb(0x18181a).into()
                })
                .when(!enabled, |d| d.opacity(0.5))
                .when(enabled, |d| d.cursor_pointer())
                .child(label)
        };
        let dialog =
            div()
                .flex()
                .flex_col()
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
                        .child(crate::icons::icon("Sigma"))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().flex_1())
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
                                .child(crate::icons::icon("X").text_color(rgb(MUTED)))
                                .on_click(cx.listener(|a, _, w, cx| a.close_slide_equation(w, cx))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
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
                                .child(div().flex_1())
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
                                .min_h(px(72.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(0x00000014))
                                .bg(rgb(if light(&spec.color) {
                                    0x27272a
                                } else {
                                    0xfafafa
                                }))
                                .p(px(10.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(shown),
                        )
                        .when_some(e.error.clone(), |d, err| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0xdc2626))
                                    .child(err),
                            )
                        })
                        .child(
                            row()
                                .gap(px(8.))
                                .child(div().flex_1())
                                .child(action("Cancel", false, true).on_click(
                                    cx.listener(|a, _, w, cx| a.close_slide_equation(w, cx)),
                                ))
                                .child(
                                    action(if e.edit { "Update" } else { "Insert" }, true, can)
                                        .when(can, |d| {
                                            d.on_click(cx.listener(|a, _, w, cx| {
                                                a.commit_slide_equation(w, cx)
                                            }))
                                        }),
                                ),
                        ),
                );
        Some(
            deferred(
                div()
                    .absolute()
                    .size_full()
                    .top_0()
                    .left_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x00000033))
                    .id("slide-equation-layer")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|a, _, w, cx| a.close_slide_equation(w, cx)),
                    )
                    .child(dialog),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn an_equation_keeps_its_style_size_and_color_and_updates_in_place() -> Result<()> {
        let mut v = SlidesView::blank();
        let spec = Spec {
            latex: "x^2".into(),
            display: false,
            font_size_pt: 40.,
            color: color_of("1e40af"),
        };
        apply(&mut v, &spec)?;
        let id = v.slides()[0].frames.last().unwrap().id;
        v.select_frames(vec![id]);
        assert_eq!(selected(&v).map(|s| s.1), Some(spec.clone()));
        let count = v.slides()[0].frames.len();
        apply(
            &mut v,
            &Spec {
                latex: "y^3".into(),
                ..spec.clone()
            },
        )?;
        assert_eq!(v.slides()[0].frames.len(), count);
        let back = SlidesView::open(&v.save()?)?;
        let id2 = back.slides()[0].frames.last().unwrap().id;
        let mut back = back;
        back.select_frames(vec![id2]);
        assert_eq!(selected(&back).map(|s| s.1.latex), Some("y^3".into()));
        assert!(
            apply(
                &mut v,
                &Spec {
                    latex: " ".into(),
                    ..spec.clone()
                }
            )
            .is_err()
        );
        assert!(
            apply(
                &mut v,
                &Spec {
                    font_size_pt: 400.,
                    ..spec
                }
            )
            .is_err()
        );
        assert_eq!(color_of("#abc"), "#AABBCC");
        assert!(matches!(preview(&Spec::new_slide()), Ok(None)));
        assert!(
            preview(&Spec {
                latex: "\\frac{".into(),
                ..Spec::new_slide()
            })
            .is_err()
        );
        assert!(matches!(
            preview(&Spec {
                latex: "a+b".into(),
                ..Spec::new_slide()
            }),
            Ok(Some(_))
        ));
        Ok(())
    }
}
