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
use gpui::Rgba;
use office_engine::display::Item;

type Rgb = [f64; 3];

/// What a color paints. `Ink` is text, lines and outlines, which go light;
/// `Fill` is what they sit on (shading, highlights, shapes), which goes dark.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Role {
    Ink,
    Fill,
}

/// The page and the light text the document's black turns into: the
/// theme's `page` and `page_ink`, main's `--page` and `--page-ink`.
/// Light themes have no dark page of their own, so they take Writan's.
fn dark_colors() -> crate::theme::Colors {
    let c = crate::theme::c();
    if c.dark { *c } else { crate::theme::dark() }
}
pub fn page() -> Rgb {
    channels(dark_colors().page)
}
pub fn ink() -> Rgb {
    channels(dark_colors().page_ink)
}
fn channels(c: gpui::Hsla) -> Rgb {
    let c = c.to_rgb();
    [c.r, c.g, c.b].map(|v| (f64::from(v) * 255.).round())
}

const WHITE: Rgb = [255., 255., 255.];
const BLACK: Rgb = [0., 0., 0.];
/// A color this close to white is light text or a line drawn for a dark
/// fill: it stays.
const PALE: f64 = 1.15;
/// Text reads at 4.5:1. Colors that read better than that on paper keep that
/// much on the page.
const READS: f64 = 4.5;

/// Whether the pages are drawn dark: the app is in dark mode and the
/// "Dark pages in dark mode" setting is on.
pub fn on(dark: bool, real_pages: bool) -> bool {
    dark && !real_pages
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

/// Each channel's share of light, by its whole value. Every color measured
/// here is in whole channels, so 256 values cover them, and painting doesn't
/// raise a number to a power for every color of every frame.
static LINEAR: std::sync::LazyLock<[f64; 256]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| {
        let s = i as f64 / 255.;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    })
});

fn luminance(c: Rgb) -> f64 {
    let [r, g, b] = c.map(|v| LINEAR[v.clamp(0., 255.).round() as usize]);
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
    let (page, ink) = (page(), ink());
    let k = 255. - c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    std::array::from_fn(|i| page[i] + (ink[i] - page[i]) * (c[i] + k) / 255.)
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
            shade(turn(c), |x| contrast(x, page()) >= need, true)
        }
        Role::Fill => {
            // Dark enough that the ink reads on it: it stays, and so does
            // white text on it.
            if contrast(c, ink()) >= READS {
                return c;
            }
            let need = contrast(c, BLACK).min(READS);
            shade(turn(c), |x| contrast(x, ink()) >= need, false)
        }
    }
}

/// A color as the dark page shows it. A see-through color keeps its alpha.
/// Main keeps mapped colors in a cache. Here a cache of 4,096 colors saved
/// no measurable paint time, even on a page where every word has its own
/// color, so each color is mapped as it's drawn.
pub fn map(c: Rgba, role: Role) -> Rgba {
    if c.a <= 0. {
        return c;
    }
    let rgb = whole([c.r, c.g, c.b].map(|v| f64::from(v) * 255.));
    rgba(map_rgb(rgb, role), c.a)
}

/// Whether a slide is drawn for a dark page, as main's slidePaper: its first
/// item is a solid background light enough that black text was meant to read
/// on it, with no picture laid over it. A dark slide, or one on a picture,
/// keeps its colors.
pub fn light_slide(items: &[Item]) -> bool {
    let Some(Item::Rect {
        x,
        y,
        fill: Some(fill),
        ..
    }) = items.first()
    else {
        return false;
    };
    if *x != 0. || *y != 0. {
        return false;
    }
    if matches!(items.get(1), Some(Item::Image { x, y, .. }) if *x == 0. && *y == 0.) {
        return false;
    }
    Rgba::try_from(fill.as_str())
        .is_ok_and(|c| c.a >= 1. && luminance([c.r, c.g, c.b].map(|v| f64::from(v) * 255.)) > 0.4)
}

/// PDF pages on screen: their page and ink colors while they're drawn dark,
/// and a count that goes up each time that changes, so the page viewer drops
/// bitmaps drawn in the old colors. Pages are drawn on background threads.
static PDF_DARK: std::sync::RwLock<Option<(Rgb, Rgb)>> = std::sync::RwLock::new(None);
static PDF_COLORS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Sets the colors PDF pages are drawn in: dark ones, or None for real pages.
pub fn set_pdf_dark(colors: Option<(Rgb, Rgb)>) {
    let Ok(mut now) = PDF_DARK.write() else {
        return;
    };
    if *now != colors {
        *now = colors;
        PDF_COLORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether documents' pages show dark now: dark mode, and Settings doesn't
/// keep real pages. Set with the theme, read where pages are painted.
static PAGES_DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_pages_dark(on: bool) {
    PAGES_DARK.store(on, std::sync::atomic::Ordering::Relaxed)
}

pub fn pages_dark() -> bool {
    PAGES_DARK.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn pdf_dark() -> Option<(Rgb, Rgb)> {
    PDF_DARK.read().ok().and_then(|c| *c)
}

pub fn pdf_colors() -> u64 {
    PDF_COLORS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A drawn PDF page, RGBA on opaque white, turned dark: each pixel's
/// lightness turned over and its hue kept, white becoming the page and
/// black the ink. Pictures in the page turn too; main keeps them, but
/// hayro draws the page as one picture.
pub fn turn_pixels(data: &mut [u8], (page, ink): (Rgb, Rgb)) {
    let (page, ink) = (page.map(|v| v as f32), ink.map(|v| v as f32));
    for px in data.as_chunks_mut::<4>().0 {
        let c = [px[0] as f32, px[1] as f32, px[2] as f32];
        let k = 255. - c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        for i in 0..3 {
            px[i] = (page[i] + (ink[i] - page[i]) * (c[i] + k) / 255.)
                .round()
                .clamp(0., 255.) as u8;
        }
    }
}

/// Whether `item` is a chart, which keeps its real colors.
pub fn chart(item: &Item) -> bool {
    matches!(item, Item::Group { id: Some(id), .. } if id == "chart")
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
    fn pdf_pixels_turn_over() {
        let page = [30., 30., 32.];
        let ink = [228., 228., 230.];
        let mut px = [255, 255, 255, 255, 0, 0, 0, 255];
        turn_pixels(&mut px, (page, ink));
        assert_eq!(px, [30, 30, 32, 255, 228, 228, 230, 255]);
    }

    #[test]
    fn only_light_slides_turn_dark() {
        let bg = |fill: &str| Item::Rect {
            x: 0.,
            y: 0.,
            w: 960.,
            h: 540.,
            fill: Some(fill.into()),
        };
        assert!(light_slide(&[bg("#ffffff")]));
        assert!(light_slide(&[bg("#f0f0f0")]));
        assert!(!light_slide(&[bg("#1f2937")]));
        assert!(!light_slide(&[]));
    }

    #[test]
    fn dark_mode_and_the_setting_turn_pages_dark() {
        assert!(on(true, false));
        assert!(!on(true, true));
        assert!(!on(false, false));
    }
}
