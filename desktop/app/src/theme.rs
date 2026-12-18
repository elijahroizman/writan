// The app's colors, as main's color roles (src/lib/themeRuntime.ts, the
// custom properties in src/styles/app.css, src/lib/themes.ts and
// src/lib/omarchy.ts). Every piece of chrome reads its colors from `c()`, so
// a theme or dark mode changes them all at once. Documents keep their own
// colors; dark pages are `word_dark.rs`, which takes `page` and `page_ink`.
//
// A theme is an accent plus two tones, one for the light appearance and one
// for the dark. `settle` works out every role from the tone, then moves what
// breaks the contrast rules to the nearest shade that doesn't, as main does.
// Writan's own theme keeps app.css's colors.
use gpui::{Hsla, Rgba};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, collections::BTreeMap};

/// One appearance's colors. Field names follow main's roles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub dark: bool,
    /// Behind documents and Home.
    pub canvas: Hsla,
    /// The tab bar and the window around everything.
    pub chrome: Hsla,
    /// Sidebars, the inspector and Settings.
    pub panel: Hsla,
    /// Menus, cards, dialogs and popovers.
    pub raised: Hsla,
    pub tab_active: Hsla,
    /// A block inside a panel, like an inspector card.
    pub block: Hsla,
    /// Text boxes, buttons and pickers.
    pub field: Hsla,
    pub field_hover: Hsla,
    /// A row or icon under the pointer.
    pub hover: Hsla,
    pub press: Hsla,
    pub selected: Hsla,
    pub fg: Hsla,
    pub fg_muted: Hsla,
    pub fg_faint: Hsla,
    pub line: Hsla,
    pub line_soft: Hsla,
    pub scrollbar: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub accent_soft: Hsla,
    /// The accent as text or an icon.
    pub accent_ink: Hsla,
    pub focus_strong: Hsla,
    pub danger: Hsla,
    pub menu_danger: Hsla,
    pub success: Hsla,
    pub md_paper: Hsla,
    pub md_code_bg: Hsla,
    pub md_code: Hsla,
    pub txt_paper: Hsla,
    /// Word, PowerPoint, Excel and PDF pages in dark mode, and the light text
    /// the documents' black turns into.
    pub page: Hsla,
    pub page_ink: Hsla,
    /// Behind a dialog or a menu that takes the window.
    pub scrim: Hsla,
    /// The logo's four sheets, from the accent.
    pub logo: [Hsla; 4],
}

fn hex(v: u32) -> Hsla {
    gpui::rgb(v).into()
}
fn hexa(v: u32) -> Hsla {
    gpui::rgba(v).into()
}

/// The brand's logo sheets: left, front, back and right.
const LOGO: [u32; 4] = [0x7faaff, 0x4f8cff, 0x3b74ea, 0x2f66d8];

/// app.css's `:root[data-theme='light']`.
pub fn light() -> Colors {
    Colors {
        dark: false,
        canvas: hex(0xf7f7f7),
        chrome: hex(0xececec),
        panel: hex(0xf7f7f7),
        raised: hex(0xffffff),
        tab_active: hex(0xf7f7f7),
        block: hex(0xffffff),
        field: hex(0xf1f1f2),
        field_hover: hex(0xe9e9eb),
        hover: hexa(0x0000000a),
        press: hexa(0x00000011),
        selected: hexa(0x00000011),
        fg: hex(0x18181a),
        fg_muted: hex(0x66666d),
        fg_faint: hex(0x8b8b91),
        line: hexa(0x00000012),
        line_soft: hexa(0x0000000c),
        scrollbar: hexa(0x00000033),
        accent: hex(0x4f8cff),
        accent_fg: hex(0xffffff),
        accent_soft: hexa(0x2f6fec1a),
        accent_ink: hex(0x3762b3),
        focus_strong: hex(0x3b69bf),
        danger: hex(0xf2555a),
        menu_danger: hex(0xc4282d),
        success: hex(0x3ecf8e),
        md_paper: hex(0xffffff),
        md_code_bg: hex(0xf1f1f2),
        md_code: hex(0x18181a),
        txt_paper: hex(0xffffff),
        page: hex(0xffffff),
        page_ink: hex(0x000000),
        scrim: hexa(0x00000040),
        logo: LOGO.map(hex),
    }
}

/// app.css's `:root[data-theme='dark']`.
pub fn dark() -> Colors {
    Colors {
        dark: true,
        canvas: hex(0x111112),
        chrome: hex(0x000000),
        panel: hex(0x111112),
        raised: hex(0x1c1c1f),
        tab_active: hex(0x111112),
        block: hex(0x18181a),
        field: hex(0x202023),
        field_hover: hex(0x26262a),
        hover: hexa(0xffffff0b),
        press: hexa(0xffffff13),
        selected: hexa(0xffffff13),
        fg: hex(0xededee),
        fg_muted: hex(0x9a9aa0),
        fg_faint: hex(0x75757c),
        line: hexa(0xffffff11),
        line_soft: hexa(0xffffff0b),
        scrollbar: hexa(0xffffff33),
        accent: hex(0x4f8cff),
        accent_fg: hex(0xffffff),
        accent_soft: hexa(0x4f8cff24),
        accent_ink: hex(0x84afff),
        focus_strong: hex(0x7ba9ff),
        danger: hex(0xf2555a),
        menu_danger: hex(0xff6b6f),
        success: hex(0x3ecf8e),
        md_paper: hex(0x18181a),
        md_code_bg: hex(0x222225),
        md_code: hex(0xededee),
        txt_paper: hex(0x18181a),
        page: hex(0x1e1e20),
        page_ink: hex(0xe4e4e6),
        scrim: hexa(0x00000073),
        logo: LOGO.map(hex),
    }
}

thread_local! {
    // GPUI draws on one thread. A theme change leaks one small copy, which
    // happens only when someone picks a theme or the system turns dark.
    static CURRENT: Cell<&'static Colors> = Cell::new(Box::leak(Box::new(light())));
}

/// The colors in use.
pub fn c() -> &'static Colors {
    CURRENT.with(Cell::get)
}

/// Changes the colors in use. Returns whether they changed.
pub fn set(colors: Colors) -> bool {
    if *c() == colors {
        return false;
    }
    CURRENT.with(|cell| cell.set(Box::leak(Box::new(colors))));
    true
}

/// A color as GPUI's `Rgba`, for code that paints with it.
pub fn rgba_of(color: Hsla) -> Rgba {
    color.to_rgb()
}

// ── Themes

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    Dark,
}

/// Colors a theme sets by hand for one appearance, by main's role keys
/// (`canvas`, `fgMuted` and the rest).
pub type RoleColors = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Variants {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub light: RoleColors,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dark: RoleColors,
}
impl Variants {
    pub fn get(&self, mode: Appearance) -> &RoleColors {
        match mode {
            Appearance::Light => &self.light,
            Appearance::Dark => &self.dark,
        }
    }
    pub fn get_mut(&mut self, mode: Appearance) -> &mut RoleColors {
        match mode {
            Appearance::Light => &mut self.light,
            Appearance::Dark => &mut self.dark,
        }
    }
    fn is_empty(&self) -> bool {
        self.light.is_empty() && self.dark.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemeDef {
    pub id: String,
    pub name: String,
    /// #rrggbb. Buttons, selections and focus rings.
    pub accent: String,
    /// #rrggbb. Tints the light appearance's surfaces.
    pub light: String,
    /// #rrggbb. Tints the dark appearance's surfaces.
    pub dark: String,
    #[serde(default, skip_serializing_if = "Variants::is_empty")]
    pub variants: Variants,
    /// CSS from main's theme files. The GPUI app has no CSS, so it is kept
    /// for export and not applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
    /// The user's own: it can be edited and deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub custom: bool,
    /// From the themes folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub published: bool,
    /// Omarchy's theme in use: it follows Omarchy and can't be edited.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub omarchy: bool,
}

pub const DEFAULT_THEME_ID: &str = "workspace";
pub const OMARCHY_THEME_ID: &str = "omarchy:live";
/// Built-in themes Writan had before these; someone using one moves to Writan's own.
pub const RETIRED_THEME_IDS: [&str; 5] = ["iris", "rose", "grove", "ocean", "ember"];

fn preset(id: &str, name: &str, accent: &str, light: &str, dark: &str) -> ThemeDef {
    ThemeDef {
        id: id.into(),
        name: name.into(),
        accent: accent.into(),
        light: light.into(),
        dark: dark.into(),
        variants: Variants::default(),
        css: None,
        custom: false,
        published: false,
        omarchy: false,
    }
}

/// Writan's own, then five in one hue each, as main's PRESET_THEMES.
pub fn presets() -> Vec<ThemeDef> {
    vec![
        preset(DEFAULT_THEME_ID, "Writan", "#4f8cff", "#e6e6e6", "#1c1c1c"),
        preset("clay", "Clay", "#d9572e", "#f0e1db", "#281a15"),
        preset("saffron", "Saffron", "#b97a12", "#f0e9db", "#282215"),
        preset("fern", "Fern", "#18935f", "#ddeee6", "#16271f"),
        preset("tide", "Tide", "#1a8fc4", "#dbeaf0", "#152328"),
        preset("lilac", "Lilac", "#8257e5", "#e3dbf0", "#1c1528"),
    ]
}

/// Main's color roles: key, label, group and where each shows, for the
/// theme editor. `page` is used in dark mode only.
pub const ROLES: [(&str, &str, &str, &str); 27] = [
    (
        "canvas",
        "Background",
        "Surfaces",
        "Behind documents and Home",
    ),
    (
        "chrome",
        "Title bar",
        "Surfaces",
        "The tab bar and the window around everything",
    ),
    (
        "panel",
        "Sidebars",
        "Surfaces",
        "Sidebars, the inspector and Settings",
    ),
    (
        "raised",
        "Raised",
        "Surfaces",
        "Menus, cards, dialogs and popovers",
    ),
    (
        "tabActive",
        "Active tab",
        "Surfaces",
        "The tab you\u{2019}re on",
    ),
    (
        "field",
        "Fields",
        "Surfaces",
        "Text boxes, buttons and pickers",
    ),
    (
        "fieldHover",
        "Fields on hover",
        "Surfaces",
        "A field or button under the pointer",
    ),
    (
        "hover",
        "Hover",
        "Surfaces",
        "A row or icon under the pointer",
    ),
    (
        "press",
        "Pressed",
        "Surfaces",
        "A row or icon being clicked",
    ),
    ("fg", "Text", "Text", "Most text and icons"),
    (
        "fgMuted",
        "Secondary text",
        "Text",
        "Hints, labels and quieter icons",
    ),
    (
        "fgFaint",
        "Faint text",
        "Text",
        "Placeholders and the quietest details",
    ),
    ("line", "Borders", "Lines", "Dividers and outlines"),
    (
        "lineSoft",
        "Soft borders",
        "Lines",
        "Lighter dividers inside panels",
    ),
    ("scrollbar", "Scrollbars", "Lines", "Scrollbar thumbs"),
    (
        "accent",
        "Accent",
        "Accent",
        "Primary buttons, switches and focus rings",
    ),
    (
        "accentFg",
        "Text on accent",
        "Accent",
        "Text on primary buttons",
    ),
    (
        "accentSoft",
        "Selection",
        "Accent",
        "Selected rows and selected text",
    ),
    (
        "focusStrong",
        "Strong focus",
        "Accent",
        "Focus rings in menus and on light fills",
    ),
    (
        "danger",
        "Danger",
        "Status",
        "Errors and destructive buttons",
    ),
    (
        "menuDanger",
        "Danger in menus",
        "Status",
        "Delete and similar menu items",
    ),
    ("success", "Success", "Status", "Done and connected"),
    (
        "mdPaper",
        "Markdown page",
        "Documents",
        "The page behind Markdown text",
    ),
    (
        "mdCodeBg",
        "Markdown code",
        "Documents",
        "Code blocks in Markdown",
    ),
    (
        "mdCode",
        "Markdown code text",
        "Documents",
        "Text in Markdown code blocks",
    ),
    (
        "txtPaper",
        "Text page",
        "Documents",
        "The page behind plain text files",
    ),
    (
        "page",
        "Dark page",
        "Documents",
        "Word, PowerPoint, Excel and PDF pages in dark mode",
    ),
];

pub fn is_role(key: &str) -> bool {
    ROLES.iter().any(|r| r.0 == key)
}

/// A published theme's id: lowercase letters, digits and hyphens, not a
/// built-in's or an appearance's.
pub fn is_theme_id(id: &str) -> bool {
    writan_services::themes::valid_id(id) && !presets().iter().any(|t| t.id == id)
}

// ── Colors

type Rgb = [f64; 3];

pub fn is_hex(v: &str) -> bool {
    v.len() == 7 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// A color a role may hold: hex, or rgb() and hsl() with plain numbers.
pub fn is_color(v: &str) -> bool {
    v.len() <= 64 && parse_color(v).is_some()
}

/// `#rrggbb` from `#rgb` or `#rrggbb`.
pub fn to_hex6(value: &str) -> Option<String> {
    let v = value.trim().to_ascii_lowercase();
    if is_hex(&v) {
        return Some(v);
    }
    if v.len() == 4 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(format!(
            "#{}",
            v[1..].chars().flat_map(|c| [c, c]).collect::<String>()
        ));
    }
    None
}

fn rgb(hex: &str) -> Rgb {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    [
        ((n >> 16) & 255) as f64,
        ((n >> 8) & 255) as f64,
        (n & 255) as f64,
    ]
}

fn to_hsl(hex: &str) -> (f64, f64, f64) {
    let [r, g, b] = rgb(hex).map(|v| v / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.;
    if max == min {
        return (0., 0., l);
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
    (h * 60., s, l)
}

/// h in degrees, s and l from 0 to 1, as `#rrggbb`.
fn hsl(h: f64, s: f64, l: f64) -> String {
    let k = |n: f64| (n + h / 30.) % 12.;
    let a = s * l.min(1. - l);
    let f = |n: f64| l - a * (-1f64).max((k(n) - 3.).min(9. - k(n)).min(1.));
    hex_of([f(0.) * 255., f(8.) * 255., f(4.) * 255.])
}

fn hex_of(c: Rgb) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        c[0].round().clamp(0., 255.) as u8,
        c[1].round().clamp(0., 255.) as u8,
        c[2].round().clamp(0., 255.) as u8
    )
}

/// A tone for the other appearance, in the same hue.
pub fn other_tone(tone: &str, mode: Appearance) -> String {
    let (h, s, _) = to_hsl(tone);
    match mode {
        Appearance::Dark => hsl(h, (s + 0.15).min(0.75), 0.88),
        Appearance::Light => hsl(h, (s * 0.6).min(0.5), 0.13),
    }
}

/// A color's channels (0 to 255) and alpha (0 to 1).
pub fn parse_color(value: &str) -> Option<[f64; 4]> {
    let v = value.trim().to_ascii_lowercase();
    if let Some(h) = v.strip_prefix('#') {
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let h: String = match h.len() {
            3 | 4 => h.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => h.to_owned(),
            _ => return None,
        };
        let n = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap() as f64;
        let a = if h.len() == 8 { n(6) / 255. } else { 1. };
        return Some([n(0), n(2), n(4), a]);
    }
    let open = v.find('(')?;
    let name = &v[..open];
    if !matches!(name, "rgb" | "rgba" | "hsl" | "hsla") || !v.ends_with(')') {
        return None;
    }
    let inner = &v[open + 1..v.len() - 1];
    if !inner
        .chars()
        .all(|c| c.is_ascii_digit() || " .,%/+-\t".contains(c))
    {
        return None;
    }
    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let num = |p: &str, whole: f64| -> f64 {
        match p.strip_suffix('%') {
            Some(p) => p.parse::<f64>().map_or(f64::NAN, |x| x / 100. * whole),
            None => p.parse::<f64>().unwrap_or(f64::NAN),
        }
    };
    let alpha = parts.get(3).map_or(1., |p| num(p, 1.).clamp(0., 1.));
    let channels: Rgb = if name.starts_with("rgb") {
        [
            num(parts[0], 255.),
            num(parts[1], 255.),
            num(parts[2], 255.),
        ]
    } else {
        rgb(&hsl(
            parts[0].parse::<f64>().unwrap_or(f64::NAN),
            (num(parts[1], 100.) / 100.).min(1.),
            (num(parts[2], 100.) / 100.).min(1.),
        ))
    };
    if channels.iter().chain([&alpha]).any(|c| !c.is_finite()) {
        return None;
    }
    let [r, g, b] = channels.map(|c| c.clamp(0., 255.));
    Some([r, g, b, alpha])
}

/// `color` as it shows over `below`.
fn over(color: &str, below: Rgb) -> Rgb {
    let Some(c) = parse_color(color) else {
        return below;
    };
    [0, 1, 2].map(|i| (c[i] * c[3] + below[i] * (1. - c[3])).round())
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

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The nearest shade of `exact`, same hue and saturation, that passes `ok`.
fn shift(exact: Rgb, ok: impl Fn(Rgb) -> bool, up: bool, floor: f64) -> Rgb {
    let color = rgb(&hex_of(exact));
    if ok(color) {
        return color;
    }
    let (h, s, l) = to_hsl(&hex_of(color));
    for step in 1..=200 {
        let step = step as f64;
        let next = if up {
            l + (1. - l) * step / 200.
        } else {
            l - (l - floor) * step / 200.
        };
        let c = rgb(&hsl(h, s, next));
        if ok(c) {
            return c;
        }
    }
    rgb(&hsl(h, s, if up { 1. } else { floor }))
}

fn step(base: Rgb, ratio: f64, up: bool, floor: f64) -> Rgb {
    shift(base, |c| contrast(c, base) >= ratio, up, floor)
}

fn min_contrast(c: Rgb, surfaces: &[Rgb]) -> f64 {
    surfaces
        .iter()
        .map(|s| contrast(c, *s))
        .fold(f64::INFINITY, f64::min)
}

const C_FG: f64 = 7.;
const C_ON_CONTROLS: f64 = 4.5;
const C_MUTED: f64 = 4.5;
const C_FAINT: f64 = 3.;
const C_ACCENT: f64 = 3.;
const C_ON_ACCENT: f64 = 4.5;
const MARGIN: f64 = 0.04;

/// The logo's four sheets from an accent, as main's `logoShades`.
fn logo_shades(accent: &str) -> [String; 4] {
    let (h, s, l0) = to_hsl(accent);
    let l = l0.clamp(0.5, 0.72);
    [
        hsl(h, s, l + (1. - l) * 0.27),
        hsl(h, s, l),
        hsl(h, s * 0.8, l * 0.878),
        hsl(h, s * 0.69, l * 0.788),
    ]
}

/// Every role main's `settle` sets for one appearance, by custom property
/// name without the dashes, as `[r, g, b, a]`.
fn settle(
    theme: &ThemeDef,
    mode: Appearance,
    own: &RoleColors,
) -> BTreeMap<&'static str, [f64; 4]> {
    let dark = mode == Appearance::Dark;
    let (h, s, _) = to_hsl(if dark { &theme.dark } else { &theme.light });
    let tint = if s < 0.02 {
        0.
    } else if dark {
        (s * 1.15 + 0.08).min(1.) * 0.5
    } else {
        (s * 1.1 + 0.1).min(1.) * 0.6
    };
    let at = |l: f64, sat: f64| rgb(&hsl(h, (tint * sat).min(1.), l));
    let set = |role: &str| -> Option<String> {
        own.get(role)
            .filter(|c| is_color(c))
            .map(|c| c.trim().to_owned())
    };
    let white: Rgb = [255.; 3];
    let black: Rgb = [0.; 3];
    let mut out: BTreeMap<&'static str, [f64; 4]> = BTreeMap::new();
    let solid = |c: Rgb| [c[0], c[1], c[2], 1.];
    let put = |out: &mut BTreeMap<&'static str, [f64; 4]>, name: &'static str, c: Rgb| {
        out.insert(name, solid(c));
    };
    let parse = |v: &str| parse_color(v).unwrap_or([0., 0., 0., 1.]);
    type Bounds = (f64, f64);
    let (b_panel, b_page, b_control): (Bounds, Bounds, Bounds) = if dark {
        ((0.0035, 0.045), (0., 0.06), (0., 0.1))
    } else {
        ((0.6, 0.93), (0.6, 1.), (0.5, 1.))
    };
    let within = |c: Rgb, (lo, hi): Bounds| luminance(c) >= lo && luminance(c) <= hi;
    let clamp = |c: Rgb, (lo, hi): Bounds| {
        if luminance(c) < lo {
            shift(c, |x| luminance(x) >= lo, true, 0.)
        } else {
            shift(c, |x| luminance(x) <= hi, false, 0.)
        }
    };

    let panel_given = set("panel").or_else(|| set("canvas"));
    let panel = clamp(
        match &panel_given {
            Some(g) => over(g, if dark { black } else { white }),
            None => at(if dark { 0.085 } else { 0.965 }, 1.),
        },
        b_panel,
    );
    put(&mut out, "panel", panel);
    let mut canvas = panel;
    let mut tab = panel;
    for (role, name) in [("canvas", "canvas"), ("tabActive", "tab-active")] {
        let given = set(role);
        let c = match given {
            Some(g) if Some(&g) != panel_given.as_ref() => clamp(over(&g, panel), b_page),
            _ => panel,
        };
        put(&mut out, name, c);
        if role == "canvas" {
            canvas = c
        } else {
            tab = c
        }
    }

    let chrome_own = set("chrome").map(|g| over(&g, black));
    let tinted = step(
        panel,
        if dark { 1.2 } else { 1.1 },
        false,
        if dark { 0.03 } else { 0. },
    );
    let chrome = match chrome_own {
        Some(c)
            if within(c, b_control)
                && luminance(c) < luminance(panel)
                && contrast(c, panel) >= 1.06 =>
        {
            c
        }
        _ if contrast(tinted, panel) >= 1.07 => tinted,
        _ => step(panel, 1.1, false, 0.),
    };
    put(&mut out, "chrome", chrome);

    let block = step(panel, 1.07, true, 0.);
    put(&mut out, "block", block);

    let raised_own = set("raised").map(|g| over(&g, panel));
    let raised = match raised_own {
        Some(c)
            if within(c, b_control)
                && if dark {
                    luminance(c) > luminance(panel) && contrast(c, panel) >= 1.04
                } else {
                    luminance(c) >= luminance(panel)
                } =>
        {
            c
        }
        _ if dark => step(panel, 1.12, true, 0.),
        _ => block,
    };
    put(&mut out, "raised", raised);

    let field_own = set("field").map(|g| over(&g, block));
    let under = |c: Rgb, ratio: f64| {
        let (ch, cs, cl) = to_hsl(&hex_of(c));
        shift(
            rgb(&hsl(ch, cs * 0.4, cl)),
            |x| contrast(x, block) >= ratio,
            false,
            0.,
        )
    };
    let field = match field_own {
        Some(c) if within(c, b_control) && (1.05..=1.3).contains(&contrast(c, block)) => c,
        _ if dark => step(block, 1.09, true, 0.),
        _ => under(panel, 1.09),
    };
    put(&mut out, "field", field);
    let hover_own = set("fieldHover").map(|g| over(&g, block));
    let field_hover = match hover_own {
        Some(c) if within(c, b_control) && contrast(c, field) >= 1.04 => c,
        _ => step(field, 1.07, luminance(field) >= luminance(block), 0.),
    };
    put(&mut out, "field-hover", field_hover);

    let veil = if dark { 255. } else { 0. };
    let see = |a: f64| [veil, veil, veil, a];
    out.insert(
        "line",
        set("line").map_or(see(if dark { 0.075 } else { 0.08 }), |v| parse(&v)),
    );
    out.insert(
        "line-soft",
        set("lineSoft").map_or(see(0.05), |v| parse(&v)),
    );
    out.insert(
        "hover",
        set("hover").map_or(see(if dark { 0.05 } else { 0.04 }), |v| parse(&v)),
    );
    out.insert(
        "press",
        set("press").map_or(see(if dark { 0.08 } else { 0.065 }), |v| parse(&v)),
    );
    let selected_css = format!(
        "rgba({veil},{veil},{veil},{})",
        if dark { 0.08 } else { 0.065 }
    );
    out.insert("selected", parse(&selected_css));
    if let Some(sb) = set("scrollbar") {
        out.insert("scrollbar", parse(&sb));
    }
    let selected = over(&selected_css, block);

    let up = luminance(panel) < 0.18;
    let mut paper: Vec<Rgb> = vec![];
    for (role, name) in [("mdPaper", "md-paper"), ("txtPaper", "txt-paper")] {
        if let Some(g) = set(role) {
            let page = clamp(over(&g, panel), b_page);
            put(&mut out, name, page);
            paper.push(page);
        }
    }

    let accent_src = set("accent").unwrap_or_else(|| theme.accent.clone());
    let accent = shift(
        over(&accent_src, panel),
        |c| min_contrast(c, &[panel, block]) >= MARGIN + C_ACCENT,
        up,
        0.,
    );
    put(&mut out, "accent", accent);
    let fg_start = match set("fg") {
        Some(g) => over(&g, panel),
        None => at(if up { 0.93 } else { 0.11 }, if up { 0.4 } else { 0.5 }),
    };
    let soft_css = match set("accentSoft") {
        Some(g)
            if within(over(&g, panel), b_control)
                && within(over(&g, block), b_control)
                && contrast(over(&g, panel), fg_start) >= MARGIN + C_ON_CONTROLS
                && contrast(over(&g, panel), panel) >= 1.08 =>
        {
            g
        }
        _ => format!(
            "rgba({},{},{},{})",
            accent[0].round(),
            accent[1].round(),
            accent[2].round(),
            if dark { 0.16 } else { 0.12 }
        ),
    };
    out.insert("accent-soft", parse(&soft_css));
    let softs = [over(&soft_css, panel), over(&soft_css, block)];

    let on_accent = |c: Rgb| contrast(c, accent);
    let ink = rgb(&hsl(to_hsl(&hex_of(accent)).0, 0.45, 0.1));
    let accent_fg = match set("accentFg").map(|g| over(&g, accent)) {
        Some(c) if on_accent(c) >= MARGIN + C_ON_ACCENT => c,
        _ if on_accent(white) >= 3. => white,
        _ if on_accent(ink) >= MARGIN + C_ON_ACCENT => ink,
        _ => black,
    };
    put(&mut out, "accent-fg", accent_fg);

    let mut strong = vec![panel, block, canvas, tab];
    strong.extend(&paper);
    let mut weak = vec![chrome, raised, field, field_hover, selected];
    weak.extend(softs);
    let fg = shift(
        fg_start,
        |c| {
            min_contrast(c, &strong) >= MARGIN + C_FG
                && min_contrast(c, &weak) >= MARGIN + C_ON_CONTROLS
        },
        up,
        0.,
    );
    put(&mut out, "fg", fg);
    let all: Vec<Rgb> = strong.iter().chain(&weak).copied().collect();
    let muted = shift(
        set("fgMuted").map_or_else(
            || at(if up { 0.66 } else { 0.4 }, 0.35),
            |g| over(&g, panel),
        ),
        |c| min_contrast(c, &all) >= MARGIN + C_MUTED,
        up,
        0.,
    );
    put(&mut out, "fg-muted", muted);
    let faint = shift(
        set("fgFaint").map_or_else(
            || at(if up { 0.53 } else { 0.55 }, 0.3),
            |g| over(&g, panel),
        ),
        |c| min_contrast(c, &[panel, block, canvas, field, raised]) >= MARGIN + C_FAINT,
        up,
        0.,
    );
    put(&mut out, "fg-faint", faint);
    let mut ink_on: Vec<Rgb> = softs.to_vec();
    ink_on.extend([panel, block]);
    put(
        &mut out,
        "accent-ink",
        shift(
            accent,
            |c| min_contrast(c, &ink_on) >= MARGIN + C_ON_CONTROLS,
            up,
            0.,
        ),
    );
    if let Some(f) = set("focusStrong") {
        out.insert("focus-strong", parse(&f));
    }

    let danger = shift(
        over(&set("danger").unwrap_or_else(|| "#f2555a".into()), panel),
        |c| min_contrast(c, &[panel, block]) >= MARGIN + C_MUTED,
        up,
        0.,
    );
    put(&mut out, "danger", danger);
    let menu_danger_base = if dark { "#ff6b6f" } else { "#c4282d" };
    let menu_danger = shift(
        over(
            &set("menuDanger").unwrap_or_else(|| menu_danger_base.into()),
            raised,
        ),
        |c| contrast(c, raised) >= MARGIN + C_MUTED,
        up,
        0.,
    );
    put(&mut out, "menu-danger", menu_danger);
    let success = shift(
        over(&set("success").unwrap_or_else(|| "#3ecf8e".into()), panel),
        |c| min_contrast(c, &[panel, block]) >= MARGIN + C_ACCENT,
        up,
        0.,
    );
    put(&mut out, "success", success);

    out.entry("txt-paper").or_insert(solid(block));
    let code_bg = match set("mdCodeBg") {
        Some(g) => over(&g, block),
        None if dark => step(block, 1.12, true, 0.),
        None => under(panel, 1.06),
    };
    put(&mut out, "md-code-bg", code_bg);
    let code = shift(
        set("mdCode").map_or(fg, |g| over(&g, code_bg)),
        |c| contrast(c, code_bg) >= MARGIN + C_MUTED,
        luminance(code_bg) < 0.18,
        0.,
    );
    put(&mut out, "md-code", code);

    if dark {
        let page = clamp(
            match set("page") {
                Some(g) => over(&g, canvas),
                None => step(canvas, 1.13, true, 0.),
            },
            b_page,
        );
        put(&mut out, "page", page);
        put(
            &mut out,
            "page-ink",
            shift(fg, |c| contrast(c, page) >= MARGIN + C_FG, true, 0.),
        );
    }
    let logo = logo_shades(&hex_of(accent));
    for (name, shade) in ["logo-left", "logo-front", "logo-back", "logo-right"]
        .into_iter()
        .zip(logo)
    {
        put(&mut out, name, rgb(&shade));
    }
    out
}

fn hsla_of(c: [f64; 4]) -> Hsla {
    Rgba {
        r: (c[0] / 255.) as f32,
        g: (c[1] / 255.) as f32,
        b: (c[2] / 255.) as f32,
        a: c[3] as f32,
    }
    .into()
}

/// The logo's shapes in a 200 by 200 box, as main's LOGO_PATHS.
const LOGO_PATHS: [&str; 5] = [
    "M45 56 H67 L93 148 H71 Z",
    "M133 56 H155 L129 148 H107 Z",
    "M71 148 L89 88 H111 L129 148 H107 L100 124.7 L93 148 Z",
    "M71 148 L89 88 H100 V124.7 L93 148 Z",
    "M100 88 H111 L129 148 H107 L100 124.7 Z",
];

/// The app icon in a theme's colors on a 512 px canvas, as main's `drawIcon`, or None
/// when the theme keeps the brand's blue and the bundled icons already show it. On a
/// Mac the tile sits inset for the macOS icon grid with a soft shadow under it.
pub fn app_icon_svg(
    theme: &ThemeDef,
    mode: Appearance,
    variant: &str,
    mac: bool,
) -> Option<String> {
    if theme.id == DEFAULT_THEME_ID && theme.variants.get(mode).is_empty() {
        return None;
    }
    let a = *settle(theme, mode, theme.variants.get(mode)).get("accent")?;
    let accent = hex_of([a[0], a[1], a[2]]);
    if accent == presets()[0].accent {
        return None;
    }
    let [left, front, back, right] = logo_shades(&accent);
    let (h, s, l0) = to_hsl(&accent);
    let base = rgb(&hsl(h, s, l0.clamp(0.5, 0.72)));
    // main's mix: a share of the color over white.
    let pale = |share: f64| hex_of(base.map(|v| v * share + 255. * (1. - share)));
    let (tile, sheets, ring) = match variant {
        "blue" => (
            front.clone(),
            ["#FFFFFF".to_owned(), pale(0.25), pale(0.07), pale(0.35)],
            "",
        ),
        "light" => (
            "#F5F5F7".to_owned(),
            [left, right, front, back],
            r##"stroke="#CFCFD4" stroke-width="2""##,
        ),
        _ => (
            "#1C1C1C".to_owned(),
            [left, right, front, back],
            r##"stroke="#FFFFFF" stroke-opacity="0.12""##,
        ),
    };
    let [p_left, p_right, p_gap, p_front, p_back] = LOGO_PATHS;
    let sheet = |d: &str, color: &str, width: u32| {
        format!(r#"<path d="{d}" fill="{color}" stroke="{color}" stroke-width="{width}"/>"#)
    };
    let (at, side) = if mac { (50, 412) } else { (16, 480) };
    let shadow = if mac {
        r##"<filter id="s" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="8" stdDeviation="12" flood-color="#000" flood-opacity="0.3"/></filter>"##
    } else {
        ""
    };
    let filter = if mac { r#" filter="url(#s)""# } else { "" };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512"><defs>{shadow}</defs><g{filter}><svg x="{at}" y="{at}" width="{side}" height="{side}" viewBox="0 0 200 200"><rect x="0.5" y="0.5" width="199" height="199" rx="43.5" fill="{tile}" {ring}/><g transform="translate(100 102) scale(1.12) translate(-100 -102)" stroke-linejoin="round">{}{}{}{}{}</g></svg></g></svg>"#,
        sheet(p_left, &sheets[0], 4),
        sheet(p_right, &sheets[1], 4),
        sheet(p_gap, &tile, 9),
        sheet(p_front, &sheets[2], 3),
        sheet(p_back, &sheets[3], 3),
    ))
}

/// One appearance's colors from a theme, as main's `themeVars` over app.css.
pub fn colors(theme: &ThemeDef, mode: Appearance) -> Colors {
    let base = match mode {
        Appearance::Light => light(),
        Appearance::Dark => dark(),
    };
    let own = theme.variants.get(mode);
    // Writan's own keeps app.css's colors, as on main.
    if theme.id == DEFAULT_THEME_ID && own.is_empty() {
        return base;
    }
    let vars = settle(theme, mode, own);
    let get = |name: &str, fallback: Hsla| vars.get(name).copied().map_or(fallback, hsla_of);
    let mut c = base;
    c.canvas = get("canvas", c.canvas);
    c.chrome = get("chrome", c.chrome);
    c.panel = get("panel", c.panel);
    c.raised = get("raised", c.raised);
    c.tab_active = get("tab-active", c.tab_active);
    c.block = get("block", c.block);
    c.field = get("field", c.field);
    c.field_hover = get("field-hover", c.field_hover);
    c.hover = get("hover", c.hover);
    c.press = get("press", c.press);
    c.selected = get("selected", c.selected);
    c.fg = get("fg", c.fg);
    c.fg_muted = get("fg-muted", c.fg_muted);
    c.fg_faint = get("fg-faint", c.fg_faint);
    c.line = get("line", c.line);
    c.line_soft = get("line-soft", c.line_soft);
    c.scrollbar = get("scrollbar", c.scrollbar);
    c.accent = get("accent", c.accent);
    c.accent_fg = get("accent-fg", c.accent_fg);
    c.accent_soft = get("accent-soft", c.accent_soft);
    c.accent_ink = get("accent-ink", c.accent_ink);
    // app.css mixes the strong focus from the accent: 75% with black or white.
    let accent = rgba_of(c.accent);
    let toward = if mode == Appearance::Dark { 1. } else { 0. };
    c.focus_strong = get(
        "focus-strong",
        Rgba {
            r: accent.r * 0.75 + toward * 0.25,
            g: accent.g * 0.75 + toward * 0.25,
            b: accent.b * 0.75 + toward * 0.25,
            a: 1.,
        }
        .into(),
    );
    c.danger = get("danger", c.danger);
    c.menu_danger = get("menu-danger", c.menu_danger);
    c.success = get("success", c.success);
    c.md_paper = get("md-paper", c.block);
    c.md_code_bg = get("md-code-bg", c.md_code_bg);
    c.md_code = get("md-code", c.md_code);
    c.txt_paper = get("txt-paper", c.txt_paper);
    c.page = get("page", c.page);
    c.page_ink = get("page-ink", c.page_ink);
    c.logo = [
        get("logo-left", c.logo[0]),
        get("logo-front", c.logo[1]),
        get("logo-back", c.logo[2]),
        get("logo-right", c.logo[3]),
    ];
    c
}

/// A theme's look in one appearance for its swatch in Settings: its tone
/// and its accent, as main's orbs.
pub fn swatch(theme: &ThemeDef, mode: Appearance) -> (Hsla, Hsla) {
    let own = theme.variants.get(mode);
    let tone = own
        .get("panel")
        .and_then(|v| to_hex6(v))
        .or_else(|| own.get("canvas").and_then(|v| to_hex6(v)))
        .unwrap_or_else(|| match mode {
            Appearance::Light => theme.light.clone(),
            Appearance::Dark => theme.dark.clone(),
        });
    let accent = own
        .get("accent")
        .and_then(|v| to_hex6(v))
        .unwrap_or_else(|| theme.accent.clone());
    (
        hsla_of(parse_color(&tone).unwrap()),
        hsla_of(parse_color(&accent).unwrap()),
    )
}

// ── Theme files

/// A theme as a file: what Export saves, and what the themes folder holds.
pub fn theme_file(theme: &ThemeDef) -> serde_json::Value {
    let mut file = serde_json::json!({
        "version": 1,
        "name": theme.name,
        "accent": theme.accent,
        "light": theme.light,
        "dark": theme.dark,
    });
    if !theme.variants.is_empty() {
        file["variants"] = serde_json::to_value(&theme.variants).unwrap();
    }
    if let Some(css) = theme.css.as_ref().filter(|c| !c.trim().is_empty()) {
        file["css"] = css.clone().into();
    }
    file
}

/// T3 Code's color roles that mean the same as one of Writan's.
const T3_ROLES: [(&str, &str); 17] = [
    ("canvas", "panel"),
    ("chrome", "chrome"),
    ("toolbar", "chrome"),
    ("surfaceRaised", "raised"),
    ("surfaceOverlay", "raised"),
    ("text", "fg"),
    ("textMuted", "fgMuted"),
    ("mutedForeground", "fgMuted"),
    ("placeholder", "fgFaint"),
    ("border", "line"),
    ("input", "field"),
    ("accent", "accent"),
    ("accentForeground", "accentFg"),
    ("focus", "focusStrong"),
    ("error", "danger"),
    ("codeBackground", "mdCodeBg"),
    ("codeForeground", "mdCode"),
];

const VSCODE_ROLES: [(&str, &[&str]); 12] = [
    ("panel", &["editor.background"]),
    (
        "chrome",
        &[
            "titleBar.activeBackground",
            "editorGroupHeader.tabsBackground",
            "activityBar.background",
        ],
    ),
    (
        "raised",
        &[
            "editorWidget.background",
            "menu.background",
            "quickInput.background",
            "dropdown.background",
        ],
    ),
    ("field", &["input.background", "dropdown.background"]),
    (
        "fg",
        &["editor.foreground", "foreground", "sideBar.foreground"],
    ),
    (
        "fgMuted",
        &[
            "descriptionForeground",
            "tab.inactiveForeground",
            "sideBarSectionHeader.foreground",
        ],
    ),
    (
        "fgFaint",
        &["input.placeholderForeground", "editorLineNumber.foreground"],
    ),
    ("scrollbar", &["scrollbarSlider.background"]),
    (
        "accentSoft",
        &[
            "list.activeSelectionBackground",
            "editor.selectionBackground",
        ],
    ),
    ("danger", &["editorError.foreground", "errorForeground"]),
    (
        "success",
        &[
            "testing.iconPassed",
            "gitDecoration.addedResourceForeground",
        ],
    ),
    ("mdCodeBg", &["textCodeBlock.background"]),
];

const VSCODE_ACCENTS: [&str; 8] = [
    "activityBarBadge.background",
    "button.background",
    "focusBorder",
    "textLink.foreground",
    "progressBar.background",
    "tab.activeBorder",
    "badge.background",
    "statusBarItem.remoteBackground",
];

fn opaque_hex(v: &serde_json::Value) -> Option<String> {
    let v = v.as_str()?.trim();
    let ok = v.len() == 7 || (v.len() == 9 && u8::from_str_radix(&v[7..], 16).ok()? >= 128);
    (ok && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| v[..7].to_ascii_lowercase())
}

fn vscode_accent(colors: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let found: Vec<String> = VSCODE_ACCENTS
        .iter()
        .filter_map(|k| colors.get(*k).and_then(opaque_hex))
        .collect();
    found
        .iter()
        .find(|h| {
            let (_, s, l) = to_hsl(h);
            s >= 0.3 && (0.2..=0.85).contains(&l)
        })
        .or(found.first())
        .cloned()
}

/// `#rrggbbaa` and `#rgba` as rgba(), and other colors as they are.
fn vscode_color(value: &serde_json::Value) -> Option<String> {
    let v = value.as_str()?.trim();
    if v.len() == 9 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        let [r, g, b] = rgb(&v[..7]);
        let a = u8::from_str_radix(&v[7..], 16).ok()? as f64 / 255.;
        return Some(format!(
            "rgba({r}, {g}, {b}, {})",
            (a * 100.).round() / 100.
        ));
    }
    if v.len() == 5 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        let long: String = v[1..].chars().flat_map(|c| [c, c]).collect();
        return vscode_color(&serde_json::Value::String(format!("#{long}")));
    }
    is_color(v).then(|| v.to_owned())
}

/// JSON with comments and trailing commas, as VS Code writes it, made plain.
pub fn strip_json_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1
                }
                i += 1
            }
            out.extend(&chars[start..(i + 1).min(chars.len())]);
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1
            }
            out.push('\n');
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1
            }
            if i + 1 >= chars.len() {
                break;
            }
            i += 1;
        } else {
            out.push(c)
        }
        i += 1;
    }
    // Trailing commas before } or ].
    let mut clean = String::with_capacity(out.len());
    let bytes: Vec<char> = out.chars().collect();
    let mut in_string = false;
    let mut j = 0;
    while j < bytes.len() {
        let c = bytes[j];
        if c == '"' && (j == 0 || bytes[j - 1] != '\\') {
            in_string = !in_string
        }
        if c == ',' && !in_string {
            let next = bytes[j + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                j += 1;
                continue;
            }
        }
        clean.push(c);
        j += 1;
    }
    clean
}

fn role_colors(value: Option<&serde_json::Value>, what: &str) -> Result<RoleColors, String> {
    let Some(value) = value else {
        return Ok(RoleColors::new());
    };
    let map = value
        .as_object()
        .ok_or_else(|| format!("{what} should be an object of colors."))?;
    let mut out = RoleColors::new();
    for (key, color) in map {
        if !is_role(key) {
            return Err(format!(
                "{what}: Writan has no color \u{201c}{key}\u{201d}."
            ));
        }
        let Some(c) = color.as_str().filter(|c| is_color(c)) else {
            return Err(format!(
                "{what}.{key}: \u{201c}{color}\u{201d} isn\u{2019}t a color. Use hex like \"#1f4e79\", or rgb() or hsl()."
            ));
        };
        out.insert(key.clone(), c.trim().to_owned());
    }
    Ok(out)
}

fn name_of(v: Option<&serde_json::Value>, fallback: &str) -> String {
    let n: String = v
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(48).collect())
        .unwrap_or_default();
    if n.is_empty() { fallback.to_owned() } else { n }
}

fn hex6(v: Option<&serde_json::Value>, what: &str) -> Result<String, String> {
    v.and_then(|v| v.as_str())
        .and_then(to_hex6)
        .ok_or_else(|| format!("{what} should be a hex color like \"#4f8cff\"."))
}

/// Reads a theme from JSON: Writan's own files, T3 Code's or a VS Code color
/// theme, as main's `parseThemeFile`. The id is left empty for the caller.
pub fn parse_theme_file(text: &str, fallback_name: &str) -> Result<ThemeDef, String> {
    let data: serde_json::Value = serde_json::from_str(text)
        .or_else(|_| serde_json::from_str(&strip_json_comments(text)))
        .map_err(|_| "That isn\u{2019}t JSON.".to_owned())?;
    let d = data
        .as_object()
        .ok_or_else(|| "A theme file is a JSON object.".to_owned())?;
    let new = |name: String,
               accent: String,
               light: String,
               dark: String,
               variants: Variants,
               css: Option<String>| ThemeDef {
        id: String::new(),
        name,
        accent,
        light,
        dark,
        variants,
        css: css.filter(|c| !c.trim().is_empty()),
        custom: false,
        published: false,
        omarchy: false,
    };
    let css = d.get("css").and_then(|c| c.as_str()).map(str::to_owned);

    // Writan's own.
    if d.contains_key("light") || d.contains_key("dark") {
        let accent = hex6(d.get("accent"), "accent")?;
        let light = d.get("light").map(|v| hex6(Some(v), "light")).transpose()?;
        let dark = d.get("dark").map(|v| hex6(Some(v), "dark")).transpose()?;
        let v = d.get("variants");
        if v.is_some_and(|v| !v.is_object()) {
            return Err("variants should be an object with light and dark.".into());
        }
        let variants = Variants {
            light: role_colors(v.and_then(|v| v.get("light")), "variants.light")?,
            dark: role_colors(v.and_then(|v| v.get("dark")), "variants.dark")?,
        };
        let light2 = light
            .clone()
            .unwrap_or_else(|| other_tone(dark.as_ref().unwrap(), Appearance::Dark));
        let dark2 = dark.unwrap_or_else(|| other_tone(light.as_ref().unwrap(), Appearance::Light));
        return Ok(new(
            name_of(d.get("name"), fallback_name),
            accent,
            light2,
            dark2,
            variants,
            css,
        ));
    }

    // VS Code: colors keyed like "editor.background".
    if let Some(colors) = d.get("colors").and_then(|c| c.as_object())
        && colors.keys().any(|k| k.contains('.'))
    {
        let kind = d
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mode = if kind.contains("light") {
            Appearance::Light
        } else if kind.contains("dark") || kind.contains("black") {
            Appearance::Dark
        } else {
            match colors
                .get("editor.background")
                .and_then(|v| v.as_str())
                .and_then(|v| to_hex6(&v[..7.min(v.len())]))
            {
                Some(bg) if to_hsl(&bg).2 >= 0.5 => Appearance::Light,
                _ => Appearance::Dark,
            }
        };
        let mut mapped = RoleColors::new();
        for (role, keys) in VSCODE_ROLES {
            if let Some(c) = keys
                .iter()
                .find_map(|k| colors.get(*k).and_then(vscode_color))
            {
                mapped.insert(role.into(), c);
            }
        }
        let tone = mapped
            .get("panel")
            .and_then(|p| to_hex6(p))
            .unwrap_or_else(|| {
                if mode == Appearance::Dark {
                    "#1e1e1e"
                } else {
                    "#f3f3f3"
                }
                .into()
            });
        let accent = vscode_accent(colors).unwrap_or_else(|| presets()[0].accent.clone());
        let (light, dark) = match mode {
            Appearance::Light => (tone.clone(), other_tone(&tone, Appearance::Dark)),
            Appearance::Dark => (other_tone(&tone, Appearance::Light), tone.clone()),
        };
        let mut variants = Variants::default();
        *variants.get_mut(mode) = mapped;
        return Ok(new(
            name_of(d.get("name"), fallback_name),
            accent,
            light,
            dark,
            variants,
            None,
        ));
    }

    // T3 Code: one appearance, a canvas and an accent, and its own roles.
    if let Some(mode) = d
        .get("appearance")
        .and_then(|a| a.as_str())
        .and_then(|a| match a {
            "light" => Some(Appearance::Light),
            "dark" => Some(Appearance::Dark),
            _ => None,
        })
    {
        let t3 = |value: Option<&serde_json::Value>| -> RoleColors {
            let mut out = RoleColors::new();
            if let Some(map) = value.and_then(|v| v.as_object()) {
                for (key, color) in map {
                    if let Some((_, role)) = T3_ROLES.iter().find(|(k, _)| k == key)
                        && let Some(c) = color.as_str().filter(|c| is_color(c))
                        && !out.contains_key(*role)
                    {
                        out.insert((*role).into(), c.trim().to_owned());
                    }
                }
            }
            out
        };
        let own = t3(d.get("colors"));
        let given = d
            .get("canvas")
            .and_then(|c| c.as_str())
            .and_then(to_hex6)
            .or_else(|| own.get("panel").and_then(|p| to_hex6(p)));
        let base = &presets()[0];
        let canvas = given.clone().unwrap_or_else(|| match mode {
            Appearance::Dark => base.dark.clone(),
            Appearance::Light => base.light.clone(),
        });
        let accent = d
            .get("accent")
            .and_then(|c| c.as_str())
            .and_then(to_hex6)
            .or_else(|| own.get("accent").and_then(|a| to_hex6(a)))
            .unwrap_or_else(|| base.accent.clone());
        let vs = d.get("variants");
        let other = match mode {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        };
        let key = |m: Appearance| {
            if m == Appearance::Dark {
                "dark"
            } else {
                "light"
            }
        };
        let other_colors = t3(vs.and_then(|v| v.get(key(other))));
        let other_canvas = other_colors.get("panel").and_then(|p| to_hex6(p));
        let other_tone_value = other_canvas.unwrap_or_else(|| {
            if given.is_some() {
                other_tone(&canvas, mode)
            } else {
                match other {
                    Appearance::Dark => base.dark.clone(),
                    Appearance::Light => base.light.clone(),
                }
            }
        });
        let mut mine = RoleColors::new();
        if let Some(g) = &given {
            mine.insert("panel".into(), g.clone());
        }
        mine.extend(own);
        mine.extend(t3(vs.and_then(|v| v.get(key(mode)))));
        let mut variants = Variants::default();
        *variants.get_mut(mode) = mine;
        *variants.get_mut(other) = other_colors;
        let (light, dark) = match mode {
            Appearance::Light => (canvas, other_tone_value),
            Appearance::Dark => (other_tone_value, canvas),
        };
        return Ok(new(
            name_of(d.get("name"), fallback_name),
            accent,
            light,
            dark,
            variants,
            css,
        ));
    }
    Err("This isn\u{2019}t a Writan, T3 Code or VS Code theme. A Writan theme has accent, light and dark colors.".into())
}

// ── Omarchy

/// The Omarchy theme from its palette, as main's lib/omarchy.ts, or None
/// when the palette has no background or text color.
pub fn omarchy_theme(colors: &BTreeMap<String, String>, light_mode_file: bool) -> Option<ThemeDef> {
    let aliases = |key: &str| -> &'static [&'static str] {
        match key {
            "background" => &["background", "bg", "color0"],
            "foreground" => &["foreground", "fg", "color7"],
            "dark_background" => &["dark_background", "dark_bg"],
            "dark_foreground" => &["dark_foreground", "dark_fg", "color8"],
            "accent" => &["accent", "color4", "blue"],
            "muted" => &["muted", "color8", "dark_foreground", "dark_fg"],
            "selection" => &["selection", "selection_background", "color8"],
            "red" => &["red", "color1"],
            "green" => &["green", "color2"],
            _ => &[],
        }
    };
    let pick = |key: &str| {
        aliases(key)
            .iter()
            .find_map(|n| colors.get(*n).and_then(|v| to_hex6(v)))
    };
    let background = pick("background")?;
    let foreground = pick("foreground")?;
    let said = colors
        .get("mode")
        .or_else(|| colors.get("theme_type"))
        .map(|m| m.to_ascii_lowercase());
    let mode = match said.as_deref() {
        Some("light") => Appearance::Light,
        Some("dark") => Appearance::Dark,
        _ if light_mode_file => Appearance::Light,
        _ if rgb(&background).iter().sum::<f64>() > 382. => Appearance::Light,
        _ => Appearance::Dark,
    };
    let accent = pick("accent").unwrap_or_else(|| presets()[0].accent.clone());
    let on = |share: f64| {
        let (x, y) = (rgb(&background), rgb(&foreground));
        hex_of([0, 1, 2].map(|i| (x[i] * (1. - share) + y[i] * share).round()))
    };
    let mut roles = RoleColors::new();
    for (role, value) in [
        ("panel", background.clone()),
        ("canvas", background.clone()),
        ("raised", on(0.04)),
        ("field", on(0.08)),
        ("fieldHover", on(0.12)),
        ("fg", foreground.clone()),
        ("line", on(0.12)),
        ("lineSoft", on(0.08)),
        ("accent", accent.clone()),
        ("focusStrong", accent.clone()),
    ] {
        roles.insert(role.into(), value);
    }
    for (role, key) in [
        ("chrome", "dark_background"),
        ("fgMuted", "dark_foreground"),
        ("fgFaint", "muted"),
        ("scrollbar", "muted"),
        ("accentSoft", "selection"),
        ("danger", "red"),
        ("menuDanger", "red"),
        ("success", "green"),
        ("mdCodeBg", "dark_background"),
    ] {
        if let Some(hex) = pick(key) {
            roles.insert(role.into(), hex);
        }
    }
    let other = other_tone(&background, mode);
    let mut variants = Variants::default();
    *variants.get_mut(mode) = roles;
    Some(ThemeDef {
        id: OMARCHY_THEME_ID.into(),
        name: "Omarchy".into(),
        accent,
        light: if mode == Appearance::Light {
            background.clone()
        } else {
            other.clone()
        },
        dark: if mode == Appearance::Dark {
            background
        } else {
            other
        },
        variants,
        css: None,
        custom: false,
        published: false,
        omarchy: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_changes_the_colors_once() {
        let before = *c();
        assert!(set(dark()) || before == dark());
        assert!(c().dark);
        assert!(!set(dark()));
        assert!(set(light()));
        assert!(!c().dark);
    }

    #[test]
    fn color_math_matches_main() {
        assert_eq!(hsl(0., 1., 0.5), "#ff0000");
        assert_eq!(hsl(210., 0.5, 0.5), "#4080bf");
        assert_eq!(to_hex6("#ABC"), Some("#aabbcc".into()));
        assert_eq!(parse_color("rgba(0, 0, 0, 0.08)"), Some([0., 0., 0., 0.08]));
        assert_eq!(parse_color("hsl(0 100% 50%)"), Some([255., 0., 0., 1.]));
        assert_eq!(parse_color("url(x)"), None);
        assert_eq!(other_tone("#1c1c1c", Appearance::Light), "#212121");
        assert!((contrast([0.; 3], [255.; 3]) - 21.).abs() < 1e-9);
    }

    #[test]
    fn every_preset_reads_in_both_appearances() {
        for theme in presets() {
            for mode in [Appearance::Light, Appearance::Dark] {
                let vars = settle(&theme, mode, theme.variants.get(mode));
                let rgb3 = |n: &str| {
                    let c = vars[n];
                    [c[0], c[1], c[2]]
                };
                let fg = rgb3("fg");
                for surface in ["panel", "block", "canvas"] {
                    assert!(
                        contrast(fg, rgb3(surface)) >= 7.,
                        "{} {mode:?} fg on {surface}",
                        theme.id
                    );
                }
                assert!(contrast(rgb3("fg-muted"), rgb3("panel")) >= 4.5);
                assert!(contrast(rgb3("accent"), rgb3("panel")) >= 3.);
                assert_eq!(vars.contains_key("page"), mode == Appearance::Dark);
            }
        }
        // Writan's own keeps app.css's colors.
        assert_eq!(colors(&presets()[0], Appearance::Dark), dark());
    }

    #[test]
    fn reads_writan_t3_and_vscode_theme_files() {
        let writan = parse_theme_file(
            r##"{"name":"Sea","accent":"#1a8fc4","light":"#dbeaf0","variants":{"dark":{"fg":"#ffffff"}}}"##,
            "x",
        )
        .unwrap();
        assert_eq!(writan.name, "Sea");
        assert_eq!(writan.dark, other_tone("#dbeaf0", Appearance::Light));
        assert_eq!(writan.variants.dark["fg"], "#ffffff");
        let vscode = parse_theme_file(
            "// a comment\n{\"name\":\"Night\",\"type\":\"dark\",\"colors\":{\"editor.background\":\"#101020\",\"button.background\":\"#e05050\",},}",
            "x",
        )
        .unwrap();
        assert_eq!(vscode.dark, "#101020");
        assert_eq!(vscode.accent, "#e05050");
        let t3 = parse_theme_file(
            r##"{"appearance":"light","canvas":"#fafafa","accent":"#00aa55"}"##,
            "Mine",
        )
        .unwrap();
        assert_eq!((t3.name.as_str(), t3.light.as_str()), ("Mine", "#fafafa"));
        assert!(parse_theme_file("{\"accent\":\"#fff\"}", "x").is_err());
        assert!(
            parse_theme_file(
                r##"{"accent":"#4f8cff","light":"#eeeeee","variants":{"light":{"nope":"#000"}}}"##,
                "x"
            )
            .is_err()
        );
        let back = theme_file(&writan);
        assert_eq!(
            parse_theme_file(&back.to_string(), "x").unwrap().light,
            writan.light
        );
    }

    #[test]
    fn omarchy_palette_becomes_a_theme() {
        let colors: BTreeMap<String, String> = [
            ("background", "#1a1b26"),
            ("foreground", "#a9b1d6"),
            ("accent", "#7aa2f7"),
            ("red", "#f7768e"),
        ]
        .into_iter()
        .map(|(a, b)| (a.into(), b.into()))
        .collect();
        let theme = omarchy_theme(&colors, false).unwrap();
        assert_eq!(theme.dark, "#1a1b26");
        assert_eq!(theme.variants.dark["danger"], "#f7768e");
        assert!(omarchy_theme(&BTreeMap::new(), false).is_none());
    }
}
