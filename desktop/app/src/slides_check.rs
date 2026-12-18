// The layout check for a presentation, as main's src/check/slides.ts. It reads
// what the engine drew (each slide's display list, laid out with the real
// fonts) and the shapes' boxes, so what it finds is what shows: text past its
// box, text hard to read on its background, fonts missing here or used for a
// little of the text, shapes a few pixels off lining up, titles that jump
// between slides and titles in another size. Each problem selects its shape,
// and most have a fix that is one undo step.
use office_engine::display::Item;
use office_engine::measure::Measurer;
use office_engine::style::PaintStyle;
use office_slides::view::{Boxed, Element, SlidesView, TextPatch};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
enum Fix {
    Grow {
        id: u32,
        by: f64,
    },
    Shrink {
        id: u32,
    },
    Color {
        id: u32,
        hex: &'static str,
    },
    Font {
        places: Vec<(usize, u32)>,
        family: String,
    },
    Move {
        id: u32,
        dx: f64,
        dy: f64,
    },
    Box {
        id: u32,
        to: (f64, f64, f64, f64),
    },
    Size {
        id: u32,
        pt: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub id: String,
    /// Where it is, for people: "Slide 3", "2 slides".
    pub place: String,
    pub text: String,
    /// The fix, as its button says it.
    pub fix_label: Option<String>,
    slide: usize,
    shape: Option<u32>,
    fix: Option<Fix>,
}

/// Whether two lists name the same problems, so a fix never fixes something else.
pub fn same(a: &[Problem], b: &[Problem]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.id == y.id && x.text == y.text)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}
const WHITE: Rgba = Rgba {
    r: 255.,
    g: 255.,
    b: 255.,
    a: 1.,
};
const BLACK: Rgba = Rgba {
    r: 0.,
    g: 0.,
    b: 0.,
    a: 1.,
};

fn parse_color(css: &str) -> Option<Rgba> {
    let s = css.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        let h: String = if hex.len() == 3 || hex.len() == 4 {
            hex.chars().flat_map(|c| [c, c]).collect()
        } else {
            hex.to_owned()
        };
        if !(h.len() == 6 || h.len() == 8) || !h.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let n = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).map(f64::from).ok();
        return Some(Rgba {
            r: n(0)?,
            g: n(2)?,
            b: n(4)?,
            a: if h.len() == 8 { n(6)? / 255. } else { 1. },
        });
    }
    if let Some(inner) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() < 3 {
            return None;
        }
        let channel = |v: &str| {
            v.strip_suffix('%').map_or_else(
                || v.parse().ok(),
                |p| p.parse::<f64>().ok().map(|p| p * 255. / 100.),
            )
        };
        let a = match parts.get(3) {
            None => 1.,
            Some(v) => v.strip_suffix('%').map_or_else(
                || v.parse().ok(),
                |p| p.parse::<f64>().ok().map(|p| p / 100.),
            )?,
        };
        return Some(Rgba {
            r: channel(parts[0])?,
            g: channel(parts[1])?,
            b: channel(parts[2])?,
            a,
        });
    }
    match s.as_str() {
        "white" => Some(WHITE),
        "black" => Some(BLACK),
        _ => None,
    }
}

/// `top` laid over `under`.
fn over(top: Rgba, under: Rgba) -> Rgba {
    let a = top.a.clamp(0., 1.);
    Rgba {
        r: top.r * a + under.r * (1. - a),
        g: top.g * a + under.g * (1. - a),
        b: top.b * a + under.b * (1. - a),
        a: 1.,
    }
}

fn luminance(c: Rgba) -> f64 {
    let lin = |v: f64| {
        let s = v / 255.;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// From 1 (the same) to 21 (black on white).
fn contrast(a: Rgba, b: Rgba) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// 3:1 for large text (18 pt, or 14 pt bold), 4.5:1 otherwise.
fn needed_contrast(px: f64, bold: bool) -> f64 {
    if px >= 24. || (bold && px >= 18.6) {
        3.
    } else {
        4.5
    }
}

/// Fonts whose widths Writan's shipped fonts match exactly.
const SAME_WIDTHS: [&str; 12] = [
    "calibri",
    "calibri light",
    "cambria",
    "cambria math",
    "arial",
    "helvetica",
    "helvetica neue",
    "arial nova",
    "times new roman",
    "times",
    "courier new",
    "courier",
];
/// The fonts Writan ships.
const SHIPPED: [&str; 7] = [
    "carlito",
    "caladea",
    "liberation sans",
    "liberation serif",
    "liberation mono",
    "noto sans",
    "inter",
];
const GENERIC: [&str; 6] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
];

/// The first family in a CSS font: `bold 24px "Gill Sans", "Carlito", sans-serif` gives `Gill Sans`.
fn first_family(font: &str) -> Option<String> {
    let list = font.split_once("px ").map_or(font, |(_, f)| f);
    let first = list.split(',').next()?.trim().trim_matches(['"', '\'']);
    (!first.is_empty() && !GENERIC.contains(&first.to_ascii_lowercase().as_str()))
        .then(|| first.to_owned())
}

/// The size in a CSS font, in pixels.
fn font_px(font: &str) -> Option<f64> {
    font.split_once("px ")?
        .0
        .split_whitespace()
        .last()?
        .parse()
        .ok()
}

fn missing_font(family: &str, installed: &HashSet<String>) -> bool {
    let key = family.to_ascii_lowercase();
    !SAME_WIDTHS.contains(&key.as_str())
        && !SHIPPED.contains(&key.as_str())
        && !installed.contains(&key)
}

/// An Office font of the same kind as `family`, to use instead of it.
fn replacement_font(family: &str) -> &'static str {
    let f = family.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| f.contains(w));
    if has(&["mono", "courier", "consolas", "menlo", "code", "typewriter"]) {
        "Courier New"
    } else if (f.contains("serif") && !f.contains("sans"))
        || has(&[
            "times",
            "georgia",
            "garamond",
            "cambria",
            "book",
            "palatino",
            "baskerville",
            "minion",
            "caladea",
        ])
    {
        "Times New Roman"
    } else {
        "Arial"
    }
}

#[derive(Clone, Copy, Debug)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// A piece of text as drawn, in slide pixels.
#[derive(Clone, Debug)]
struct Run {
    x: f64,
    /// The baseline.
    y: f64,
    w: f64,
    ascent: f64,
    descent: f64,
    color: String,
    font: String,
    px: f64,
    bold: bool,
    text: String,
    chars: usize,
    /// Inside a turned group, where boxes on the slide don't say where it is.
    turned: bool,
    order: usize,
}

/// Something drawn under text: a color, or a picture (`None`), whose colors aren't known.
struct Fill {
    area: Area,
    color: Option<Rgba>,
    order: usize,
}

struct Frame {
    area: Area,
    turned: bool,
    runs: Vec<Run>,
}

#[derive(Default)]
struct Drawn {
    fills: Vec<Fill>,
    frames: BTreeMap<u32, Frame>,
}

/// Each style's ascent and descent, measured once per check.
struct Metrics<'a> {
    host: &'a mut dyn Measurer,
    known: HashMap<u32, (f64, f64)>,
}

impl Metrics<'_> {
    fn of(&mut self, s: u32, style: &PaintStyle) -> (f64, f64) {
        if let Some(&m) = self.known.get(&s) {
            return m;
        }
        let spec = style.font.split_once("px ").map_or("", |(a, _)| a);
        let font = office_engine::measure::Font {
            family: style
                .font
                .split_once("px ")
                .map_or("", |(_, f)| f)
                .to_owned(),
            bold: spec.contains("bold"),
            italic: spec.contains("italic"),
            size: (font_px(&style.font).unwrap_or(16.) * 100.).round() as u32,
        };
        let m = self.host.metrics(&font);
        let out = (m.ascent, m.descent);
        self.known.insert(s, out);
        out
    }
}

fn frame_id(id: &Option<String>) -> Option<u32> {
    id.as_deref()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))?
        .parse()
        .ok()
}

fn drawn(
    v: &mut SlidesView,
    host: &mut dyn Measurer,
    styles: &mut Vec<PaintStyle>,
    index: usize,
) -> Drawn {
    let scene = v.paint(host, index);
    styles.extend(v.new_styles());
    let (w, h) = v.size();
    let mut out = Drawn::default();
    let mut metrics = Metrics {
        host,
        known: HashMap::new(),
    };
    let mut order = 0;
    #[allow(clippy::too_many_arguments)]
    fn walk(
        items: &[Item],
        (ox, oy): (f64, f64),
        frame: Option<u32>,
        area: Area,
        turned: bool,
        styles: &[PaintStyle],
        metrics: &mut Metrics,
        order: &mut usize,
        out: &mut Drawn,
    ) {
        for it in items {
            *order += 1;
            match it {
                Item::Text {
                    x, y, w, s, text, ..
                } => {
                    let Some(style) = styles.get(*s as usize) else {
                        continue;
                    };
                    let (ascent, descent) = metrics.of(*s, style);
                    let spec = style.font.split_once("px ").map_or("", |(a, _)| a);
                    let run = Run {
                        x: ox + x,
                        y: oy + y - style.shift,
                        w: *w,
                        ascent,
                        descent,
                        color: style.color.clone(),
                        font: style.font.clone(),
                        px: font_px(&style.font).unwrap_or(16.),
                        bold: spec.split_whitespace().any(|t| t == "bold"),
                        text: text.clone(),
                        chars: text.chars().filter(|c| !c.is_whitespace()).count(),
                        turned,
                        order: *order,
                    };
                    if run.chars == 0 {
                        continue;
                    }
                    if let Some(f) = frame.and_then(|f| out.frames.get_mut(&f)) {
                        f.runs.push(run);
                    }
                }
                Item::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill: Some(fill),
                } => out.fills.push(Fill {
                    area: Area {
                        x: ox + x,
                        y: oy + y,
                        w: *w,
                        h: *h,
                    },
                    color: parse_color(fill),
                    order: *order,
                }),
                Item::Path {
                    fill: Some(fill), ..
                } if fill != "none" => out.fills.push(Fill {
                    area,
                    color: parse_color(fill),
                    order: *order,
                }),
                Item::Image { x, y, w, h, .. } => out.fills.push(Fill {
                    area: Area {
                        x: ox + x,
                        y: oy + y,
                        w: *w,
                        h: *h,
                    },
                    color: None,
                    order: *order,
                }),
                Item::Group {
                    x,
                    y,
                    w,
                    h,
                    rot,
                    fh,
                    fv,
                    id,
                    items,
                    ..
                } => {
                    let at = (ox + x, oy + y);
                    let b = Area {
                        x: at.0,
                        y: at.1,
                        w: *w,
                        h: *h,
                    };
                    let own = frame_id(id);
                    if let Some(own) = own {
                        out.frames.insert(
                            own,
                            Frame {
                                area: b,
                                turned: turned || *rot != 0.,
                                runs: Vec::new(),
                            },
                        );
                    }
                    walk(
                        items,
                        at,
                        own.or(frame),
                        if own.is_some() { b } else { area },
                        turned || *rot != 0. || *fh || *fv,
                        styles,
                        metrics,
                        order,
                        out,
                    );
                }
                _ => {}
            }
        }
    }
    walk(
        &scene.items,
        (0., 0.),
        None,
        Area { x: 0., y: 0., w, h },
        false,
        styles,
        &mut metrics,
        &mut order,
        &mut out,
    );
    out.fills.sort_by_key(|f| f.order);
    out
}

/// How far a frame's text runs past its box, side by side: positive is past it.
struct Spill {
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

fn spill(f: &Frame) -> Option<Spill> {
    if f.runs.is_empty() {
        return None;
    }
    let top = f
        .runs
        .iter()
        .map(|r| r.y - r.ascent)
        .fold(f64::MAX, f64::min);
    let bottom = f
        .runs
        .iter()
        .map(|r| r.y + r.descent)
        .fold(f64::MIN, f64::max);
    let left = f.runs.iter().map(|r| r.x).fold(f64::MAX, f64::min);
    let right = f.runs.iter().map(|r| r.x + r.w).fold(f64::MIN, f64::max);
    let a = f.area;
    Some(Spill {
        top: a.y - top,
        bottom: bottom - (a.y + a.h),
        left: a.x - left,
        right: right - (a.x + a.w),
    })
}

fn line_height(f: &Frame) -> f64 {
    f.runs
        .iter()
        .map(|r| r.ascent + r.descent)
        .fold(0., f64::max)
}

/// The color under the middle of `run`, from what was drawn before it; `None` over a picture.
fn background(run: &Run, fills: &[Fill]) -> Option<Rgba> {
    let px = run.x + run.w / 2.;
    let py = run.y - run.ascent / 2.;
    let mut color = Some(WHITE);
    for f in fills {
        if f.order > run.order {
            break;
        }
        let b = f.area;
        if px < b.x || px > b.x + b.w || py < b.y || py > b.y + b.h {
            continue;
        }
        color = match f.color {
            None => None,
            Some(c) if c.a >= 0.999 => Some(c),
            Some(c) => color.map(|under| over(c, under)),
        };
    }
    color
}

fn flat(els: &[Element]) -> Vec<&Element> {
    let mut out = Vec::new();
    fn go<'a>(list: &'a [Element], out: &mut Vec<&'a Element>) {
        for e in list {
            out.push(e);
            go(&e.children, out);
        }
    }
    go(els, &mut out);
    out
}

fn named(el: Option<&Element>, id: u32) -> String {
    match el {
        Some(e) if !e.name.is_empty() => format!("\u{201c}{}\u{201d}", e.name),
        _ => format!("shape {id}"),
    }
}
fn is_title(e: &Element) -> bool {
    matches!(e.placeholder.as_deref(), Some("title" | "ctrTitle"))
}
/// Footers, dates and slide numbers sit where the layout puts them.
fn is_chrome(e: &Element) -> bool {
    matches!(e.placeholder.as_deref(), Some("dt" | "ftr" | "sldNum"))
}
fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// A font family, how many characters use it, and where: slide and frame.
type FontUse = (String, usize, Vec<(usize, u32)>);
/// A title box rounded to whole pixels, how many titles have it, and the box.
type BoxCount = ((i64, i64, i64, i64), usize, (f64, f64, f64, f64));

/// Every layout problem in the presentation, in slide order.
pub fn check(
    v: &mut SlidesView,
    host: &mut dyn Measurer,
    styles: &mut Vec<PaintStyle>,
    installed: &[String],
) -> Vec<Problem> {
    let installed: HashSet<String> = installed.iter().map(|f| f.to_ascii_lowercase()).collect();
    let theme = v
        .doc
        .theme
        .clone()
        .unwrap_or_else(office_core::drawing::Theme::office);
    let (heading, body) = (
        theme.fonts.major.latin.clone(),
        theme.fonts.minor.latin.clone(),
    );
    let allowed: HashSet<String> = [&heading, &body]
        .into_iter()
        .filter(|f| !f.is_empty())
        .map(|f| f.to_ascii_lowercase())
        .collect();
    let (slide_w, slide_h) = v.size();
    let mut problems: Vec<Problem> = Vec::new();
    let mut titles: Vec<(usize, Element)> = Vec::new();
    // Characters in each font family, and where it's used, in first-seen order.
    let mut families: Vec<FontUse> = Vec::new();
    for i in 0..v.slides().len() {
        let place = format!("Slide {}", i + 1);
        let els = v.elements(host, i);
        let all: HashMap<u32, &Element> = flat(&els)
            .into_iter()
            .filter_map(|e| Some((e.id.parse().ok()?, e)))
            .collect();
        let d = drawn(v, host, styles, i);
        for e in &els {
            if is_title(e) {
                titles.push((i, e.clone()));
            }
        }
        for (&id, frame) in &d.frames {
            let Some(&el) = all.get(&id) else { continue };
            if el.math_tag.is_some() {
                continue;
            }
            // Text past its box.
            if let Some(s) = matches!(el.kind, "text" | "shape")
                .then(|| spill(frame))
                .flatten()
            {
                let tolerance = (line_height(frame) * 0.25).max(2.);
                let down = s.bottom.max(s.top);
                let across = s.left.max(s.right);
                if down > tolerance || across > tolerance {
                    let name = named(Some(el), id);
                    let past = if down > tolerance {
                        format!(
                            "{} px past the {}",
                            down.round(),
                            if s.bottom >= s.top { "bottom" } else { "top" }
                        )
                    } else {
                        format!(
                            "{} px past the {} side",
                            across.round(),
                            if s.right >= s.left { "right" } else { "left" }
                        )
                    };
                    let grow = down > tolerance
                        && across <= tolerance
                        && s.top <= tolerance
                        && el.rotation == 0.
                        && el.y + el.height + down + 4. <= slide_h;
                    problems.push(Problem {
                        id: format!("overflow:{}:{id}", i + 1),
                        place: place.clone(),
                        text: format!("The text in {name} runs {past} of its box."),
                        fix_label: Some(
                            if grow {
                                "Make the box taller"
                            } else {
                                "Shrink the text to fit"
                            }
                            .into(),
                        ),
                        slide: i,
                        shape: Some(id),
                        fix: Some(if grow {
                            Fix::Grow { id, by: down }
                        } else {
                            Fix::Shrink { id }
                        }),
                    });
                }
            }
            // Hard to read on what's behind it.
            if !frame.turned {
                let mut worst: Option<(f64, f64)> = None;
                for run in frame.runs.iter().filter(|r| !r.turned) {
                    let (Some(ink), Some(under)) =
                        (parse_color(&run.color), background(run, &d.fills))
                    else {
                        continue;
                    };
                    let ratio = contrast(over(ink, under), under);
                    let needed = needed_contrast(run.px, run.bold);
                    if ratio < needed && worst.is_none_or(|(r, n)| ratio / needed < r / n) {
                        worst = Some((ratio, needed));
                    }
                }
                if let Some((ratio, needed)) = worst {
                    let unders: Vec<Option<(Rgba, f64)>> = frame
                        .runs
                        .iter()
                        .map(|r| {
                            (!r.turned)
                                .then(|| background(r, &d.fills))
                                .flatten()
                                .map(|u| (u, needed_contrast(r.px, r.bold)))
                        })
                        .collect();
                    let known = unders.iter().all(Option::is_some);
                    let reads = |c: Rgba| {
                        unders
                            .iter()
                            .all(|u| u.is_some_and(|(u, n)| contrast(c, u) >= n))
                    };
                    let to = if !known {
                        None
                    } else if reads(BLACK) {
                        Some("#000000")
                    } else if reads(WHITE) {
                        Some("#FFFFFF")
                    } else {
                        None
                    };
                    problems.push(Problem {
                        id: format!("contrast:{}:{id}", i + 1),
                        place: place.clone(),
                        text: format!(
                            "The text in {} is hard to read on its background: its contrast is {:.1} to 1, and {} to 1 is easy to read.",
                            named(Some(el), id),
                            ratio,
                            needed
                        ),
                        fix_label: to.map(|t| {
                            if t == "#000000" { "Make the text black" } else { "Make the text white" }.into()
                        }),
                        slide: i,
                        shape: Some(id),
                        fix: to.map(|hex| Fix::Color { id, hex }),
                    });
                }
            }
            // Fonts, for mixed and missing fonts once every slide is read.
            for run in &frame.runs {
                let Some(family) = first_family(&run.font) else {
                    continue;
                };
                // A bullet is drawn in its own font, which isn't the text's.
                if !run.text.chars().any(char::is_alphanumeric) {
                    continue;
                }
                let at = match families.iter().position(|f| f.0 == family) {
                    Some(at) => at,
                    None => {
                        families.push((family, 0, Vec::new()));
                        families.len() - 1
                    }
                };
                let use_ = &mut families[at];
                use_.1 += run.chars;
                if !use_.2.contains(&(i, id)) {
                    use_.2.push((i, id));
                }
            }
        }
        problems.extend(nearly_aligned(i, &els, slide_w * slide_h));
    }
    problems.extend(moving_titles(&titles));
    problems.extend(title_sizes(&titles));
    // Fonts the theme doesn't name, used for a little of the text.
    let total: usize = families.iter().map(|f| f.1).sum();
    let main = families.iter().max_by_key(|f| f.1).map(|f| f.0.clone());
    for (family, chars, places) in &families {
        let key = family.to_ascii_lowercase();
        if missing_font(family, &installed) {
            let to = replacement_font(family);
            let mut slides: Vec<usize> = places.iter().map(|p| p.0 + 1).collect();
            slides.dedup();
            problems.push(Problem {
                id: format!("missing-font:{family}"),
                place: if slides.len() == 1 {
                    format!("Slide {}", slides[0])
                } else {
                    plural(slides.len(), "slide")
                },
                text: format!(
                    "{family} isn\u{2019}t on this computer, so its text shows in another font here and may break into lines differently."
                ),
                fix_label: Some(format!("Use {to}")),
                slide: places[0].0,
                shape: Some(places[0].1),
                fix: Some(Fix::Font {
                    places: places.clone(),
                    family: to.into(),
                }),
            });
            continue;
        }
        let mono = ["mono", "courier", "consolas", "menlo", "code"]
            .iter()
            .any(|w| key.contains(w));
        if allowed.contains(&key)
            || main.as_deref().is_none_or(|m| m == family)
            || *chars as f64 > total as f64 * 0.2
            || mono
        {
            continue;
        }
        for &(slide, frame) in places {
            let els = v.elements(host, slide);
            let Some(el) = flat(&els)
                .into_iter()
                .find(|e| e.id == frame.to_string())
                .cloned()
            else {
                continue;
            };
            let to = if is_title(&el) && !heading.is_empty() {
                heading.clone()
            } else if !body.is_empty() {
                body.clone()
            } else {
                main.clone().unwrap_or_default()
            };
            problems.push(Problem {
                id: format!("mixed-font:{}:{frame}", slide + 1),
                place: format!("Slide {}", slide + 1),
                text: format!(
                    "{} is in {family}, and the rest of the presentation uses {to}.",
                    named(Some(&el), frame)
                ),
                fix_label: Some(format!("Use {to}")),
                slide,
                shape: Some(frame),
                fix: Some(Fix::Font {
                    places: vec![(slide, frame)],
                    family: to,
                }),
            });
        }
    }
    // In slide order; problems found across the deck come after each slide's own.
    problems.sort_by_key(|p| p.slide);
    problems
}

/// Shapes a few pixels off lining up with another, which reads as a mistake.
fn nearly_aligned(i: usize, els: &[Element], area: f64) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut pairs = HashSet::new();
    let shapes: Vec<&Element> = els
        .iter()
        .filter(|e| {
            !is_chrome(e)
                && e.rotation == 0.
                && e.width * e.height < area * 0.8
                && e.width > 0.
                && e.height > 0.
        })
        .collect();
    let edges = |e: &Element, x: bool| -> [(&'static str, f64); 3] {
        if x {
            [
                ("left edge", e.x),
                ("middle", e.x + e.width / 2.),
                ("right edge", e.x + e.width),
            ]
        } else {
            [
                ("top", e.y),
                ("middle", e.y + e.height / 2.),
                ("bottom", e.y + e.height),
            ]
        }
    };
    for (n, a) in shapes.iter().enumerate() {
        for x in [true, false] {
            let mut best: Option<(f64, &'static str, &Element)> = None;
            let mut lined = false;
            for (m, b) in shapes.iter().enumerate() {
                if m == n {
                    continue;
                }
                let (ea, eb) = (edges(a, x), edges(b, x));
                for k in 0..3 {
                    let by = eb[k].1 - ea[k].1;
                    if by.abs() < 0.5 {
                        lined = true
                    } else if by.abs() <= 4. && best.is_none_or(|(d, _, _)| by.abs() < d.abs()) {
                        best = Some((by, ea[k].0, b))
                    }
                }
            }
            let Some((by, edge, other)) = best.filter(|_| !lined) else {
                continue;
            };
            let mut pair = [a.id.clone(), other.id.clone()];
            pair.sort();
            if !pairs.insert(format!("{}-{}{x}", pair[0], pair[1])) {
                continue;
            }
            let way = match (x, by > 0.) {
                (true, true) => "left of",
                (true, false) => "right of",
                (false, true) => "above",
                (false, false) => "below",
            };
            let (Ok(id), Ok(oid)) = (a.id.parse::<u32>(), other.id.parse::<u32>()) else {
                continue;
            };
            out.push(Problem {
                id: format!("near-align:{}:{id}:{}", i + 1, if x { "x" } else { "y" }),
                place: format!("Slide {}", i + 1),
                text: format!(
                    "{} is {} {way} lining up its {edge} with {}.",
                    named(Some(a), id),
                    plural((by.abs().round() as usize).max(1), "pixel"),
                    named(Some(other), oid)
                ),
                fix_label: Some("Line it up".into()),
                slide: i,
                shape: Some(id),
                fix: Some(Fix::Move {
                    id,
                    dx: if x { by } else { 0. },
                    dy: if x { 0. } else { by },
                }),
            });
        }
    }
    out.truncate(6);
    out
}

/// The box most slides' titles share, when most do.
fn common_box(titles: &[&(usize, Element)]) -> Option<(f64, f64, f64, f64)> {
    if titles.len() < 3 {
        return None;
    }
    let mut counts: Vec<BoxCount> = Vec::new();
    for (_, e) in titles {
        let key = (
            e.x.round() as i64,
            e.y.round() as i64,
            e.width.round() as i64,
            e.height.round() as i64,
        );
        match counts.iter_mut().find(|c| c.0 == key) {
            Some(c) => c.1 += 1,
            None => counts.push((key, 1, (e.x, e.y, e.width, e.height))),
        }
    }
    let best = counts.iter().max_by_key(|c| c.1)?;
    (best.1 >= 2 && best.1 * 2 > titles.len()).then_some(best.2)
}

/// Titles that sit somewhere else than on the other slides, so they jump when the slide changes.
fn moving_titles(all: &[(usize, Element)]) -> Vec<Problem> {
    let titles: Vec<&(usize, Element)> = all
        .iter()
        .filter(|t| t.1.placeholder.as_deref() == Some("title"))
        .collect();
    let Some((bx, by, bw, bh)) = common_box(&titles) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (slide, e) in titles {
        let (dx, dy, dw, dh) = (e.x - bx, e.y - by, e.width - bw, e.height - bh);
        if dx.abs().max(dy.abs()).max(dw.abs()).max(dh.abs()) < 1.5 {
            continue;
        }
        let mut moves = Vec::new();
        if dy.abs() >= 1.5 {
            moves.push(format!(
                "{} px {}",
                dy.abs().round(),
                if dy > 0. { "lower" } else { "higher" }
            ));
        }
        if dx.abs() >= 1.5 {
            moves.push(format!(
                "{} px further {}",
                dx.abs().round(),
                if dx > 0. { "right" } else { "left" }
            ));
        }
        let Ok(id) = e.id.parse::<u32>() else {
            continue;
        };
        out.push(Problem {
            id: format!("title-moves:{}:{id}", slide + 1),
            place: format!("Slide {}", slide + 1),
            text: if moves.is_empty() {
                "The title\u{2019}s box is a different size than on the other slides, so its text can jump when the slide changes.".into()
            } else {
                format!(
                    "The title is {} than on the other slides, so it jumps when the slide changes.",
                    moves.join(" and ")
                )
            },
            fix_label: Some("Line it up with the others".into()),
            slide: *slide,
            shape: Some(id),
            fix: Some(Fix::Box { id, to: (bx, by, bw, bh) }),
        });
    }
    out
}

/// Titles in another size than most slides' titles.
fn title_sizes(all: &[(usize, Element)]) -> Vec<Problem> {
    let titles: Vec<(usize, &Element, f64)> = all
        .iter()
        .filter(|t| t.1.placeholder.as_deref() == Some("title") && !t.1.text.trim().is_empty())
        .filter_map(|(i, e)| Some((*i, e, e.text_style.as_ref()?.font_size?)))
        .collect();
    if titles.len() < 3 {
        return Vec::new();
    }
    let mut counts: Vec<(f64, usize)> = Vec::new();
    for t in &titles {
        match counts.iter_mut().find(|c| c.0 == t.2) {
            Some(c) => c.1 += 1,
            None => counts.push((t.2, 1)),
        }
    }
    let Some(&(size, n)) = counts.iter().max_by_key(|c| c.1) else {
        return Vec::new();
    };
    if n < 2 || n * 2 <= titles.len() {
        return Vec::new();
    }
    titles
        .into_iter()
        .filter(|t| (t.2 - size).abs() >= 1.)
        .filter_map(|(slide, e, pt)| {
            let id = e.id.parse::<u32>().ok()?;
            Some(Problem {
                id: format!("mixed-size:{}:{id}", slide + 1),
                place: format!("Slide {}", slide + 1),
                text: format!(
                    "The title is {pt} pt, and the other slides\u{2019} titles are {size} pt."
                ),
                fix_label: Some(format!("Make it {size} pt")),
                slide,
                shape: Some(id),
                fix: Some(Fix::Size { id, pt: size }),
            })
        })
        .collect()
}

/// Picks shapes on slide `i`, as clicking them does.
fn pick(v: &mut SlidesView, i: usize, ids: Vec<u32>) {
    if v.selection().active != i {
        v.set_active(i)
    }
    if v.selection().editing.is_some() {
        v.end_edit();
    }
    v.select_frames(ids)
}

fn element(v: &mut SlidesView, host: &mut dyn Measurer, i: usize, id: u32) -> Option<Element> {
    let els = v.elements(host, i);
    flat(&els)
        .into_iter()
        .find(|e| e.id == id.to_string())
        .cloned()
}

impl Problem {
    /// Shows the problem: its slide, with its shape selected.
    pub fn select(&self, v: &mut SlidesView) {
        pick(v, self.slide, self.shape.into_iter().collect())
    }

    /// Makes the fix, as one undo step.
    pub fn fix(&self, v: &mut SlidesView, host: &mut dyn Measurer, styles: &mut Vec<PaintStyle>) {
        let Some(fix) = &self.fix else { return };
        let i = self.slide;
        v.begin_group();
        match fix {
            Fix::Grow { id, by } => {
                pick(v, i, vec![*id]);
                if let Some(b) = v.selected_boxes(host).first().map(|b| b.1) {
                    v.set_box(
                        host,
                        *id,
                        Boxed {
                            h: (b.h + by + 4.).ceil(),
                            ..b
                        },
                    )
                }
            }
            Fix::Shrink { id } => {
                pick(v, i, vec![*id]);
                let fits = |v: &mut SlidesView,
                            host: &mut dyn Measurer,
                            styles: &mut Vec<PaintStyle>| {
                    let d = drawn(v, host, styles, i);
                    let Some(f) = d.frames.get(id) else {
                        return true;
                    };
                    let Some(s) = spill(f) else { return true };
                    s.top.max(s.bottom).max(s.left).max(s.right) <= (line_height(f) * 0.25).max(2.)
                };
                let start = element(v, host, i, *id)
                    .and_then(|e| e.text_style?.font_size)
                    .unwrap_or(18.)
                    .floor();
                let mut size = start - 1.;
                let mut n = 0;
                while size >= 8. && n < 40 && !fits(v, host, styles) {
                    v.text_style(&TextPatch {
                        font_size: Some(size),
                        ..Default::default()
                    });
                    size -= 1.;
                    n += 1;
                }
            }
            Fix::Color { id, hex } => {
                pick(v, i, vec![*id]);
                v.text_style(&TextPatch {
                    color: Some((*hex).into()),
                    ..Default::default()
                })
            }
            Fix::Font { places, family } => {
                for &(slide, frame) in places {
                    pick(v, slide, vec![frame]);
                    v.text_style(&TextPatch {
                        font_family: Some(family.clone()),
                        ..Default::default()
                    })
                }
            }
            Fix::Move { id, dx, dy } => {
                pick(v, i, vec![*id]);
                v.move_frames(host, &[*id], *dx, *dy)
            }
            Fix::Box {
                id,
                to: (x, y, w, h),
            } => {
                pick(v, i, vec![*id]);
                if let Some(b) = v.selected_boxes(host).first().map(|b| b.1) {
                    v.set_box(
                        host,
                        *id,
                        Boxed {
                            x: *x,
                            y: *y,
                            w: *w,
                            h: *h,
                            ..b
                        },
                    )
                }
            }
            Fix::Size { id, pt } => {
                pick(v, i, vec![*id]);
                v.text_style(&TextPatch {
                    font_size: Some(*pt),
                    ..Default::default()
                })
            }
        }
        v.end_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    #[::core::prelude::v1::test]
    fn colors_parse_and_contrast_as_wcag_says() {
        assert_eq!(parse_color("#fff"), Some(WHITE));
        assert_eq!(parse_color("rgba(0, 0, 0, 0.5)").map(|c| c.a), Some(0.5));
        assert!((contrast(BLACK, WHITE) - 21.).abs() < 1e-9);
        assert_eq!(
            first_family("bold 24px \"Gill Sans\", \"Carlito\", sans-serif").as_deref(),
            Some("Gill Sans")
        );
        assert_eq!(font_px("italic bold 13.5px Arial"), Some(13.5));
        assert_eq!(replacement_font("Fira Code"), "Courier New");
        assert_eq!(replacement_font("Georgia"), "Times New Roman");
        assert!(!missing_font("Calibri", &HashSet::new()));
    }

    #[::core::prelude::v1::test]
    fn problems_are_found_and_fixed_in_one_undo_step() {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let mut styles = Vec::new();
        // Two shapes three pixels off lining up their left edges.
        let a = v.insert_shape("rect");
        let b = v.insert_shape("rect");
        v.select_frames(vec![a]);
        let ba = v.selected_boxes(host)[0].1;
        v.set_box(
            host,
            b,
            Boxed {
                x: ba.x + 3.,
                y: ba.y + ba.h + 40.,
                ..ba
            },
        );
        // White text on white: hard to read.
        let t = v.insert_text_box();
        assert!(v.begin_edit(host, t, None));
        v.insert_text("Pale words");
        v.end_edit();
        v.select_frames(vec![t]);
        v.text_style(&TextPatch {
            color: Some("#FFFFFF".into()),
            ..Default::default()
        });
        let found = check(&mut v, host, &mut styles, &[]);
        let near = found
            .iter()
            .position(|p| p.id.starts_with("near-align"))
            .expect("near alignment");
        let pale = found
            .iter()
            .find(|p| p.id.starts_with("contrast"))
            .expect("contrast");
        assert_eq!(pale.fix_label.as_deref(), Some("Make the text black"));
        found[near].fix(&mut v, host, &mut styles);
        let again = check(&mut v, host, &mut styles, &[]);
        assert!(!again.iter().any(|p| p.id.starts_with("near-align")));
        assert!(v.undo());
        assert!(
            check(&mut v, host, &mut styles, &[])
                .iter()
                .any(|p| p.id.starts_with("near-align"))
        );
        let pale = check(&mut v, host, &mut styles, &[])
            .into_iter()
            .find(|p| p.id.starts_with("contrast"))
            .unwrap();
        pale.fix(&mut v, host, &mut styles);
        assert!(
            !check(&mut v, host, &mut styles, &[])
                .iter()
                .any(|p| p.id.starts_with("contrast"))
        );
        assert!(same(&again, &again.clone()));
    }
}

#[cfg(test)]
mod samples {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    // Real and hostile decks from tests/: every check fix, a crop, a chart
    // edit, a transition, a table and a slide restored from an older copy,
    // and the deck still saves and reopens. WRITAN_ROUNDTRIP_OUT keeps the
    // saved decks, to open them in LibreOffice.
    #[::core::prelude::v1::test]
    fn the_new_slide_features_round_trip_on_the_sample_decks() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/stress");
        let keep = std::env::var_os("WRITAN_ROUNDTRIP_OUT").map(std::path::PathBuf::from);
        let mut paths: Vec<_> = std::fs::read_dir(root.join("samples"))
            .unwrap()
            .filter_map(|e| Some(e.ok()?.path()))
            .collect();
        if let Ok(dir) = std::fs::read_dir(root.join("perf/generated")) {
            paths.extend(dir.filter_map(|e| Some(e.ok()?.path())));
        }
        let mut done = 0;
        for path in paths {
            if path.extension().is_none_or(|e| e != "pptx") {
                continue;
            }
            let Ok(original) = std::fs::read(&path) else {
                continue;
            };
            let Ok(mut v) = SlidesView::open(&original) else {
                continue;
            };
            let host = &mut FixedMeasurer::default();
            let mut styles = Vec::new();
            let count = v.slides().len();
            // Large decks: their first slides are enough.
            let found = check(&mut v, host, &mut styles, &[]);
            for p in found.iter().take(20) {
                p.fix(&mut v, host, &mut styles);
            }
            for i in 0..count.min(6) {
                v.set_active(i);
                let els = v.elements(host, i);
                for e in flat(&els) {
                    let Ok(id) = e.id.parse::<u32>() else {
                        continue;
                    };
                    if e.kind == "image"
                        && e.rotation == 0.
                        && !e.flip_horizontal
                        && !e.flip_vertical
                    {
                        v.select_frames(vec![id]);
                        if let Ok(mut c) = crate::slides_crop::Crop::start(&mut v, host) {
                            let f = c.frame;
                            c.press((f.x + f.w, f.y + f.h / 2.), 1.);
                            c.drag((f.x + f.w * 0.8, f.y), 1.);
                            c.finish(&mut v);
                        }
                    }
                    if e.chart.is_some() {
                        v.select_frames(vec![id]);
                        let _ = crate::slides::edit_chart(
                            &mut v,
                            id,
                            0,
                            crate::slides::ChartCell::Title,
                            "",
                            "Edited",
                        );
                        let _ = crate::slides::edit_chart(
                            &mut v,
                            id,
                            0,
                            crate::slides::ChartCell::Value(0),
                            "",
                            "42",
                        );
                    }
                }
                let kind = ["push", "circle", "dissolve", "flip", "cube"][i % 5];
                crate::slides::tests::exec(&mut v, crate::slides::SlideCmd::Transition(kind))
                    .unwrap();
            }
            v.set_active(0);
            v.select_frames(vec![]);
            crate::slides::tests::exec(
                &mut v,
                crate::slides::SlideCmd::InsertTableOf { rows: 4, cols: 3 },
            )
            .unwrap();
            // Slide 1 back as it was in the file.
            if let Some(part) = v.slide_id(0) {
                let _ = v.restore_slide(&original, &part);
            }
            let bytes = v
                .save()
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let back =
                SlidesView::open(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(back.slides().len(), count, "{}", path.display());
            if let Some(dir) = &keep {
                std::fs::create_dir_all(dir).unwrap();
                std::fs::write(dir.join(path.file_name().unwrap()), &bytes).unwrap();
            }
            done += 1;
        }
        assert!(done >= 4, "{done}");
    }
}
