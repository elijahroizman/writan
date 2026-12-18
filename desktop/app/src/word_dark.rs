// Dark pages, as main's src/engine/pageColors.ts and pageColorMap.ts draw
// them. In dark mode a Word document's pages are drawn dark with light text,
// and the author's colors are mapped to read on them. Lightness is turned
// over and the hue kept, so white paper becomes the dark page, black text
// becomes the light ink and a dark-blue heading becomes a light-blue one.
// Then each color moves to the nearest shade that reads as well as it did on
// white paper, at most 4.5:1, WCAG's ratio for text. Pictures are never
// mapped, and charts keep their colors.
//
// Only the screen changes. Printing, PDF export, saving and sharing draw the
// document again without this, so they keep the real colors.
use gpui::{AnyWindowHandle, Rgba, Window, WindowAppearance};
use office_engine::display::Item;
use std::{cell::RefCell, collections::HashMap};

type Rgb = [f64; 3];

/// What a color paints. `Ink` is text, lines and outlines, which go light;
/// `Fill` is what they sit on (shading, highlights, shapes), which goes dark.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Role {
    Ink,
    Fill,
}

/// The page and the light text the document's black turns into: main's
/// `--page` and `--page-ink` in app.css. The GPUI app has no dark theme of
/// its own to take them from.
pub const PAGE: Rgb = [30., 30., 32.];
pub const INK: Rgb = [228., 228., 230.];

const WHITE: Rgb = [255., 255., 255.];
const BLACK: Rgb = [0., 0., 0.];
/// A color this close to white is light text or a line drawn for a dark
/// fill: it stays.
const PALE: f64 = 1.15;
/// Text reads at 4.5:1. Colors that read better than that on paper keep that
/// much on the page.
const READS: f64 = 4.5;

/// Whether the pages are drawn dark: the window is in dark mode and the
/// "Dark pages in dark mode" setting is on.
pub fn on(appearance: WindowAppearance, real_pages: bool) -> bool {
    !real_pages
        && matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        )
}

pub fn rgba(c: Rgb, alpha: f32) -> Rgba {
    Rgba {
        r: c[0] as f32 / 255.,
        g: c[1] as f32 / 255.,
        b: c[2] as f32 / 255.,
        a: alpha,
    }
}

/// Whole channels, as main writes a color in hex.
fn whole(c: Rgb) -> Rgb {
    c.map(|v| v.clamp(0., 255.).round())
}

fn luminance(c: Rgb) -> f64 {
    let [r, g, b] = c.map(|v| {
        let s = v / 255.;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast ratio, from 1 to 21.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Hue in degrees, saturation and lightness from 0 to 1.
fn to_hsl(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(|v| v / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.;
    if max == min {
        return [0., 0., l];
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2. - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6. } else { 0. }
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    [h * 60., s, l]
}

/// The color for hue `h` in degrees, `s` and `l` from 0 to 1, in whole channels.
fn hsl(h: f64, s: f64, l: f64) -> Rgb {
    let k = |n: f64| (n + h / 30.) % 12.;
    let a = s * l.min(1. - l);
    let f = |n: f64| l - a * (k(n) - 3.).min(9. - k(n)).clamp(-1., 1.);
    [f(0.), f(8.), f(4.)].map(|v| (v * 255.).round())
}

/// The color with its lightness turned over: white is the page, black the ink.
fn turn(c: Rgb) -> Rgb {
    // Adding the same amount to each channel keeps the hue and saturation;
    // this amount turns the HSL lightness over.
    let k = 255. - c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    std::array::from_fn(|i| PAGE[i] + (INK[i] - PAGE[i]) * (c[i] + k) / 255.)
}

/// The nearest shade of `c`, same hue and saturation, that passes `ok`:
/// lighter when `up`.
fn shade(c: Rgb, ok: impl Fn(Rgb) -> bool, up: bool) -> Rgb {
    let exact = whole(c);
    if ok(exact) {
        return exact;
    }
    let [h, s, l] = to_hsl(exact);
    for step in 1..=50 {
        let step = f64::from(step);
        let next = hsl(
            h,
            s,
            if up {
                l + (1. - l) * step / 50.
            } else {
                l - l * step / 50.
            },
        );
        if ok(next) {
            return next;
        }
    }
    if up { WHITE } else { BLACK }
}

/// One color, in whole channels, as the dark page shows it.
fn map_rgb(c: Rgb, role: Role) -> Rgb {
    match role {
        Role::Ink => {
            let on_paper = contrast(c, WHITE);
            if on_paper < PALE {
                return c;
            }
            let need = on_paper.min(READS);
            shade(turn(c), |x| contrast(x, PAGE) >= need, true)
        }
        Role::Fill => {
            // Dark enough that the ink reads on it: it stays, and so does
            // white text on it.
            if contrast(c, INK) >= READS {
                return c;
            }
            let need = contrast(c, BLACK).min(READS);
            shade(turn(c), |x| contrast(x, INK) >= need, false)
        }
    }
}

thread_local! {
    /// Mapped colors by role and color, as main keeps them.
    static MAPPED: RefCell<HashMap<(Role, u32), u32>> = RefCell::new(HashMap::new());
}
/// Main's limit. A document uses a few dozen colors.
const MAX_MAPPED: usize = 4096;

/// A color as the dark page shows it. A see-through color keeps its alpha.
pub fn map(c: Rgba, role: Role) -> Rgba {
    if c.a <= 0. {
        return c;
    }
    let rgb = whole([c.r, c.g, c.b].map(|v| f64::from(v) * 255.));
    let key = (rgb[0] as u32) << 16 | (rgb[1] as u32) << 8 | rgb[2] as u32;
    let out = MAPPED.with_borrow_mut(|mapped| {
        if let Some(&out) = mapped.get(&(role, key)) {
            return out;
        }
        if mapped.len() >= MAX_MAPPED {
            mapped.clear()
        }
        let [r, g, b] = map_rgb(rgb, role).map(|v| v as u32);
        let out = r << 16 | g << 8 | b;
        mapped.insert((role, key), out);
        out
    });
    rgba(
        [
            (out >> 16) as f64,
            (out >> 8 & 255) as f64,
            (out & 255) as f64,
        ],
        c.a,
    )
}

/// Whether `item` is a chart, which keeps its real colors.
pub fn chart(item: &Item) -> bool {
    matches!(item, Item::Group { id: Some(id), .. } if id == "chart")
}

/// Whether `item` is a chart or has one in it.
pub fn has_chart(item: &Item) -> bool {
    chart(item) || matches!(item, Item::Group { items, .. } if items.iter().any(has_chart))
}

thread_local! {
    static FOLLOWED: RefCell<Vec<AnyWindowHandle>> = const { RefCell::new(Vec::new()) };
}

/// Draws `window` again when the system turns dark or light, once per window.
pub fn follow_appearance(window: &mut Window) {
    let handle = window.window_handle();
    FOLLOWED.with_borrow_mut(|followed| {
        if !followed.contains(&handle) {
            followed.push(handle);
            window
                .observe_window_appearance(|window, _| window.refresh())
                .detach();
        }
    })
}

fn css(c: Rgba) -> String {
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        (c.r * 255.).round() as u8,
        (c.g * 255.).round() as u8,
        (c.b * 255.).round() as u8,
        (c.a * 255.).round() as u8
    )
}

fn map_css(c: &mut String, role: Role) {
    if let Ok(color) = Rgba::try_from(c.as_str()) {
        *c = css(map(color, role))
    }
}

/// `items` with the colors of their shapes and lines mapped, charts left as
/// they are. Text takes its color from its style, which painting maps.
pub fn recolor(items: &mut [Item]) {
    for item in items {
        if chart(item) {
            continue;
        }
        match item {
            Item::Rect { fill: Some(c), .. } => map_css(c, Role::Fill),
            Item::Line { color, .. } => map_css(color, Role::Ink),
            Item::Path {
                fill, stroke, ink, ..
            } => {
                if let Some(c) = fill {
                    map_css(c, if *ink { Role::Ink } else { Role::Fill })
                }
                if let Some(c) = stroke {
                    map_css(c, Role::Ink)
                }
            }
            Item::Group { items, .. } => recolor(items),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::File;

    fn hex(c: &str, role: Role) -> String {
        let out = map(Rgba::try_from(c).unwrap(), role);
        css(out)[..7].to_string()
    }

    /// Values from main's mapCss in src/engine/pageColorMap.ts, run with node
    /// for the page #1e1e20 and the ink #e4e4e6.
    #[test]
    fn colors_map_as_main_maps_them() {
        for (color, role, want) in [
            ("#ffffff", Role::Fill, "#1e1e20"),
            ("#ffffff", Role::Ink, "#ffffff"),
            ("#000000", Role::Ink, "#e4e4e6"),
            ("#000000", Role::Fill, "#000000"),
            ("#1F3864", Role::Ink, "#96aace"),
            ("#2F5496", Role::Ink, "#708cc2"),
            ("#0563C1", Role::Ink, "#4e97e2"),
            ("#FFF2CC", Role::Fill, "#463c20"),
            ("#D9E2F3", Role::Fill, "#272e3e"),
            ("#FFFF00", Role::Fill, "#66660c"),
            ("#C00000", Role::Ink, "#e55354"),
            ("#808080", Role::Ink, "#818183"),
            ("#4472C4", Role::Fill, "#44659f"),
            ("#E7E6E6", Role::Fill, "#313133"),
            ("#23252a", Role::Ink, "#c3c5cb"),
            ("#00B050", Role::Ink, "#5be49b"),
            ("#F2F2F2", Role::Fill, "#28282a"),
            ("#333333", Role::Fill, "#333333"),
            ("#fafafa", Role::Ink, "#fafafa"),
        ] {
            assert_eq!(hex(color, role), want, "{color} as {role:?}");
        }
        // main: rgba(255, 0, 0, 0.5) as a fill is rgba(198, 24, 26, 0.5).
        let half = map(Rgba::try_from("#ff000080").unwrap(), Role::Fill);
        assert_eq!(css(half), "#c6181a80");
    }

    #[test]
    fn charts_keep_their_colors() {
        let rect = |fill: &str| Item::Rect {
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
            fill: Some(fill.into()),
        };
        let group = |id: Option<&str>, items| Item::Group {
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
            rot: 0.,
            fh: false,
            fv: false,
            clip: false,
            id: id.map(Into::into),
            items,
        };
        let mut items = vec![group(
            None,
            vec![rect("#ffffff"), group(Some("chart"), vec![rect("#ffffff")])],
        )];
        recolor(&mut items);
        let Item::Group { items, .. } = &items[0] else {
            unreachable!()
        };
        let fill = |i: &Item| match i {
            Item::Rect { fill, .. } => fill.clone().unwrap(),
            Item::Group { items, .. } => match &items[0] {
                Item::Rect { fill, .. } => fill.clone().unwrap(),
                _ => unreachable!(),
            },
            _ => unreachable!(),
        };
        assert_eq!(fill(&items[0]), "#1e1e20ff");
        assert_eq!(fill(&items[1]), "#ffffff");
    }

    /// Print and PDF export draw the document again from its own colors:
    /// mapping them for the screen changes nothing they write.
    #[test]
    fn print_and_pdf_keep_the_real_colors() {
        let mut t = crate::document::Tab::blank();
        let mut host = office_engine::measure::FixedMeasurer::default();
        t.doc.layout(&mut host);
        t.doc.insert_text("Black text on white paper");
        let mut file = crate::File::Word(Box::new(t));
        let real = file.export_pdf(&mut host).unwrap();
        let File::Word(t) = &file else { unreachable!() };
        let styles = t.styles.clone();
        assert!(!styles.is_empty());
        for s in &styles {
            map(Rgba::try_from(s.color.as_str()).unwrap(), Role::Ink);
        }
        assert_eq!(file.export_pdf(&mut host).unwrap(), real);
        let File::Word(t) = &file else { unreachable!() };
        assert_eq!(
            t.styles.iter().map(|s| &s.color).collect::<Vec<_>>(),
            styles.iter().map(|s| &s.color).collect::<Vec<_>>()
        );
        assert!(
            styles
                .iter()
                .any(|s| s.color.eq_ignore_ascii_case("#000000"))
        );
    }

    #[test]
    fn dark_mode_and_the_setting_turn_pages_dark() {
        assert!(on(WindowAppearance::Dark, false));
        assert!(on(WindowAppearance::VibrantDark, false));
        assert!(!on(WindowAppearance::Dark, true));
        assert!(!on(WindowAppearance::Light, false));
    }
}
