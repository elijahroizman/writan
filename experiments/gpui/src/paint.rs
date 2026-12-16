use crate::document::{Document, Tab};
use gpui::*;
use office_engine::{
    display::Item,
    measure::{self, Measurer, Metrics},
    style::PaintStyle,
};
use std::rc::Rc;

pub struct Host(pub Rc<WindowTextSystem>);

fn face(family: &str, bold: bool, italic: bool) -> Font {
    let name = family
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['"', '\'']);
    let mut f = font(name.to_owned());
    if bold {
        f.weight = FontWeight::BOLD
    }
    if italic {
        f.style = FontStyle::Italic
    }
    f
}

fn shape(sys: &WindowTextSystem, f: Font, size: f64, text: &str, color: Rgba) -> ShapedLine {
    let text: SharedString = text.replace(['\n', '\r'], " ").into();
    let run = TextRun {
        len: text.len(),
        font: f,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    sys.shape_line(text, px(size as f32), &[run], None)
}
impl Measurer for Host {
    fn width(&mut self, f: &measure::Font, text: &str) -> f64 {
        f32::from(
            shape(
                &self.0,
                face(&f.family, f.bold, f.italic),
                f.px(),
                text,
                rgb(0),
            )
            .width,
        ) as f64
    }
    fn metrics(&mut self, f: &measure::Font) -> Metrics {
        let line = shape(
            &self.0,
            face(&f.family, f.bold, f.italic),
            f.px(),
            "Mg",
            rgb(0),
        );
        Metrics {
            ascent: f32::from(line.ascent) as f64,
            descent: f32::from(line.descent).abs() as f64,
            gap: 0.,
        }
    }
}
fn color(hex: &str) -> Rgba {
    Rgba::try_from(hex).unwrap_or(rgb(0x23252a))
}

struct Painter<'a> {
    window: &'a mut Window,
    cx: &'a mut App,
    origin: Point<Pixels>,
    scale: f64,
}
impl Painter<'_> {
    fn px(&self, n: f64) -> Pixels {
        px((n * self.scale) as f32)
    }
    fn point(&self, x: f64, y: f64) -> Point<Pixels> {
        self.origin + point(self.px(x), self.px(y))
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgba) {
        self.window.paint_quad(fill(
            Bounds::new(self.point(x, y), size(self.px(w), self.px(h))),
            c,
        ))
    }
    fn items(&mut self, items: &[Item], styles: &[PaintStyle]) {
        for item in items {
            match item {
                Item::Text {
                    x, y, s, text, w, ..
                } => {
                    let Some(style) = styles.get(*s as usize) else {
                        continue;
                    };
                    let Some((spec, family)) = style.font.split_once("px ") else {
                        continue;
                    };
                    let size = spec
                        .split_whitespace()
                        .last()
                        .and_then(|n| n.parse::<f64>().ok())
                        .unwrap_or(14.);
                    let f = face(family, spec.contains("bold"), spec.contains("italic"));
                    let ink = color(&style.color);
                    let line = shape(self.window.text_system(), f, size * self.scale, text, ink);
                    let mut pos = self.point(*x, *y - style.shift);
                    pos.y -= line.ascent;
                    if let Some(bg) = &style.background {
                        self.rect(*x, y - size, *w, size * 1.2, color(bg));
                    }
                    let _ = line.paint(
                        pos,
                        line.ascent + line.descent,
                        TextAlign::Left,
                        None,
                        self.window,
                        self.cx,
                    );
                    if let Some(deco) = &style.decoration {
                        if deco.contains("underline") {
                            self.rect(*x, y + 1., *w, 1., ink);
                        }
                        if deco.contains("line-through") {
                            self.rect(*x, y - size * 0.3, *w, 1., ink);
                        }
                    }
                }
                Item::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill: Some(c),
                } => self.rect(*x, *y, *w, *h, color(c)),
                Item::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color: c,
                    w,
                    ..
                } => {
                    let mut line = PathBuilder::stroke(self.px(*w));
                    line.move_to(self.point(*x1, *y1));
                    line.line_to(self.point(*x2, *y2));
                    if let Ok(path) = line.build() {
                        self.window.paint_path(path, color(c));
                    }
                }
                Item::Group { x, y, items, .. } => {
                    let origin = self.origin;
                    self.origin = self.point(*x, *y);
                    self.items(items, styles);
                    self.origin = origin;
                }
                Item::Image { x, y, w, h, .. } => self.rect(*x, *y, *w, *h, rgb(0xe3e6ed)),
                _ => {}
            }
        }
    }
}

pub fn cell_index(end: u32, coord: f64, pos: impl Fn(u32) -> f64) -> u32 {
    let (mut a, mut b) = (0, end);
    while a + 1 < b {
        let m = (a + b) / 2;
        if pos(m) <= coord { a = m } else { b = m }
    }
    a
}

impl Tab {
    pub fn paint(&mut self, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let mut host = Host(window.text_system().clone());
        let z = self.zoom;
        let width = f32::from(b.size.width) as f64 / z;
        let height = f32::from(b.size.height) as f64 / z;
        let mut p = Painter {
            window,
            cx,
            origin: b.origin,
            scale: z,
        };
        let select = rgba(0x4184ed50);
        let caret = rgb(0x2462cd);
        match &mut self.doc {
            Document::Word(v) => {
                v.layout(&mut host);
                let overlay = v.overlay(&mut host);
                let sizes = v.page_sizes();
                let total = sizes.iter().map(|(_, h)| h + 18.).sum::<f64>() + 18.;
                self.scroll = self.scroll.clamp(0., (total - height).max(0.));
                let mut top = 18. - self.scroll;
                for (i, (w, h)) in sizes.into_iter().enumerate() {
                    if top > height {
                        break;
                    }
                    if top + h > 0. {
                        p.origin = b.origin + point(p.px((width - w) / 2.), p.px(top));
                        p.rect(1., 2., w, h, rgb(0xcdd2d9));
                        p.rect(0., 0., w, h, rgb(0xffffff));
                        let page = v.paint(&mut host, i);
                        self.styles.extend(v.new_styles());
                        p.items(&page.items, &self.styles);
                        for &(page, x, y, w, h) in &overlay.rects {
                            if page == i {
                                p.rect(x, y, w, h, select);
                            }
                        }
                        if let Some((page, x, y, h)) = overlay.caret
                            && page == i
                        {
                            p.rect(x, y, 1.5, h, caret);
                        }
                    }
                    top += h + 18.;
                }
            }
            Document::Slides(v) => {
                let slide = v.paint(&mut host, v.selection().active);
                let (w, h) = (slide.width, slide.height);
                p.origin = p.point((width - w) / 2., (height - h) / 2.);
                p.rect(0., 0., w, h, rgb(0xffffff));
                self.styles.extend(v.new_styles());
                p.items(&slide.items, &self.styles);
                if let Some(o) = v.text_overlay(&mut host) {
                    for (x, y, w, h) in o.rects {
                        p.rect(o.x + x, o.y + y, w, h, select);
                    }
                    if let Some((x, y, h)) = o.caret {
                        p.rect(o.x + x, o.y + y, 1.5, h, caret);
                    }
                }
            }
            Document::Sheet(v) => {
                let sel = v.selection();
                let g = v.grid(sel.sheet);
                self.scroll = self.scroll.clamp(0., (g.y(g.rows) - height).max(0.));
                self.left = self.left.clamp(0., (g.x(g.cols) - width).max(0.));
                let row = |y| cell_index(g.rows, y, |r| g.y(r));
                let col = |x| cell_index(g.cols, x, |c| g.x(c));
                let (r, c) = sel.focus;
                let rect = (g.x(c), g.y(r), g.width(c), g.height(r));
                let range = (
                    row(self.scroll),
                    row(self.scroll + height) + 1,
                    col(self.left),
                    col(self.left + width) + 1,
                );
                let grid = v.paint(&mut host, sel.sheet, range.0, range.1, range.2, range.3);
                self.styles.extend(v.new_styles());
                p.rect(0., 0., width, height, rgb(0xffffff));
                p.origin = p.point(-self.left, -self.scroll);
                p.items(&grid.items, &self.styles);
                p.rect(rect.0, rect.1, rect.2, rect.3, select);
            }
            _ => {}
        }
    }
}
