//! What shapes are filled with, their lines and their effects, as controls show and change them: colors as
//! `#RRGGBB`, sizes in points and shares in percent. They're read from the markup all three formats have in a
//! shape's `spPr` and written back into it, changing only what's different, so a theme's color stays the theme's
//! and what isn't here stays as it was.

use serde::{Deserialize, Serialize};

use super::shape::{LN, SP_PR};
use super::{Color, Rgb, Rgba, Theme};
use crate::formats::common::media_ref;
use crate::units::{parse_bool, Percent};
use crate::xml::{ns, Element, Node};

/// What markup needs to be read: what a color comes to, and the media a picture's id names.
pub struct Reader<'a> {
    pub color: &'a dyn Fn(&Color) -> Rgba,
    pub media: &'a dyn Fn(&str) -> Option<String>,
}

/// A fill. Colors are `#RRGGBB`, or `#RRGGBBAA` for one that's partly clear.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FillLook {
    None,
    Color { hex: String },
    Gradient(GradientLook),
    Pattern { preset: String, fore: String, back: String },
    Picture(PictureLook),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientLook {
    /// Each color, and how far along it is.
    pub stops: Vec<(f64, String)>,
    /// What it goes out in: `circle`, `rect` or `shape`. Without one it goes straight across.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Which way it goes across, clockwise from left to right.
    #[serde(default)]
    pub angle: f64,
    /// Where one that goes out starts: `center`, or a corner (`tl`, `tr`, `bl`, `br`).
    #[serde(default = "center")]
    pub from: String,
    /// Whether it turns with the shape.
    #[serde(default = "yes")]
    pub turns: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureLook {
    pub media: String,
    /// How solid it is.
    #[serde(default = "whole")]
    pub alpha: f64,
    /// How far the picture's sides are from the box's: left, top, right and bottom. For one that isn't tiled.
    #[serde(default)]
    pub offsets: [f64; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile: Option<TileLook>,
    #[serde(default = "yes")]
    pub turns: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TileLook {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Where the first one goes, as DrawingML says it: `tl`, `t`, `ctr`…
    pub align: String,
    /// `none`, `x`, `y` or `xy`.
    pub flip: String,
}

impl Default for TileLook {
    fn default() -> TileLook {
        TileLook { x: 0.0, y: 0.0, width: 100.0, height: 100.0, align: "tl".into(), flip: "none".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineLook {
    pub fill: FillLook,
    pub width: f64,
    /// `solid`, or one of DrawingML's dashes.
    pub dash: String,
    pub start: HeadLook,
    pub end: HeadLook,
}

/// An arrowhead: its kind (`none`, `triangle`, `arrow`, `stealth`, `diamond` or `oval`), and how wide and long it is
/// (`sm`, `med` or `lg`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeadLook {
    pub kind: String,
    pub width: String,
    pub length: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EffectsLook {
    pub shadow: Option<ShadowLook>,
    pub glow: Option<GlowLook>,
    /// How far in the edges are soft.
    pub soft: Option<f64>,
    pub reflection: Option<ReflectionLook>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowLook {
    #[serde(default)]
    pub inner: bool,
    pub color: String,
    pub blur: f64,
    pub distance: f64,
    pub angle: f64,
    /// Its size across and down, how far it leans, and the point of the shape it stays at.
    #[serde(default = "full")]
    pub scale: [f64; 2],
    #[serde(default)]
    pub lean: [f64; 2],
    #[serde(default = "bottom")]
    pub align: String,
    #[serde(default)]
    pub turns: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlowLook {
    pub color: String,
    pub size: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReflectionLook {
    /// How solid it is where it starts, and how much of the shape it shows.
    pub alpha: f64,
    pub size: f64,
    pub blur: f64,
    pub distance: f64,
}

/// A camera, and how far it's turned about the x, y and z axes in degrees, as LibreOffice found Office to show them
/// (`oox/source/drawingml/scene3dhelper.cxx`). The others look straight ahead.
const CAMERAS: [(&str, [f64; 3]); 36] = [
    ("isometricBottomDown", [35.4, 314.7, 299.8]),
    ("isometricBottomUp", [35.4, 45.3, 60.2]),
    ("isometricLeftDown", [35.0, 45.0, 0.0]),
    ("isometricLeftUp", [325.0, 45.0, 0.0]),
    ("isometricOffAxis1Left", [18.0, 64.0, 0.0]),
    ("isometricOffAxis1Right", [18.0, 334.0, 0.0]),
    ("isometricOffAxis1Top", [301.3, 306.5, 57.6]),
    ("isometricOffAxis2Left", [18.0, 26.0, 0.0]),
    ("isometricOffAxis2Right", [18.0, 296.0, 0.0]),
    ("isometricOffAxis2Top", [301.3, 53.5, 302.4]),
    ("isometricOffAxis3Bottom", [58.7, 306.5, 302.4]),
    ("isometricOffAxis3Left", [342.0, 64.0, 0.0]),
    ("isometricOffAxis3Right", [342.0, 334.0, 0.0]),
    ("isometricOffAxis4Bottom", [58.7, 53.5, 57.6]),
    ("isometricOffAxis4Left", [342.0, 26.0, 0.0]),
    ("isometricOffAxis4Right", [342.0, 296.0, 0.0]),
    ("isometricRightDown", [325.0, 315.0, 0.0]),
    ("isometricRightUp", [35.0, 315.0, 0.0]),
    ("isometricTopDown", [324.6, 45.3, 299.8]),
    ("isometricTopUp", [324.6, 314.7, 60.2]),
    ("perspectiveAbove", [340.0, 0.0, 0.0]),
    ("perspectiveAboveLeftFacing", [39.3, 14.3, 341.1]),
    ("perspectiveAboveRightFacing", [39.3, 345.7, 18.9]),
    ("perspectiveBelow", [20.0, 0.0, 0.0]),
    ("perspectiveContrastingLeftFacing", [10.4, 43.9, 356.4]),
    ("perspectiveContrastingRightFacing", [10.4, 316.1, 3.6]),
    ("perspectiveFront", [0.0; 3]),
    ("perspectiveHeroicExtremeLeftFacing", [8.1, 34.5, 357.1]),
    ("perspectiveHeroicExtremeRightFacing", [8.1, 325.5, 2.9]),
    ("perspectiveHeroicLeftFacing", [349.0, 14.3, 2.6]),
    ("perspectiveHeroicRightFacing", [349.0, 345.7, 357.4]),
    ("perspectiveLeft", [0.0, 20.0, 0.0]),
    ("perspectiveRelaxed", [309.6, 0.0, 0.0]),
    ("perspectiveRelaxedModerately", [324.8, 0.0, 0.0]),
    ("perspectiveRight", [0.0, 340.0, 0.0]),
    ("orthographicFront", [0.0; 3]),
];

/// How far a camera is turned about the x, y and z axes, in degrees.
pub fn camera(name: &str) -> [f64; 3] {
    CAMERAS.iter().find(|c| c.0 == name).map_or([0.0; 3], |c| c.1)
}

/// How a shape looks in three dimensions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolidLook {
    pub bevel: Option<BevelLook>,
    /// The bevel of its back.
    pub bottom: Option<BevelLook>,
    /// Where it's seen from, and how far that's turned about the x, y and z axes.
    pub camera: String,
    pub rotation: [f64; 3],
    /// How wide a camera with perspective sees: the more, the stronger the perspective.
    pub lens: f64,
    pub depth: f64,
    /// The colors of its sides and its contour, if they aren't what they'd be without saying.
    pub depth_color: Option<String>,
    pub contour: f64,
    pub contour_color: Option<String>,
    pub material: String,
    pub light: String,
    /// How far the light is turned.
    pub light_angle: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BevelLook {
    pub kind: String,
    pub width: f64,
    pub height: f64,
}

fn yes() -> bool {
    true
}
fn whole() -> f64 {
    100.0
}
fn full() -> [f64; 2] {
    [100.0; 2]
}
fn center() -> String {
    "center".into()
}
fn bottom() -> String {
    "b".into()
}

const EMU: f64 = 12_700.0;
const DEGREE: f64 = 60_000.0;
const PERCENT: f64 = 1000.0;
const FILLS: &[&str] = &["noFill", "solidFill", "gradFill", "blipFill", "pattFill", "grpFill"];
/// The children of `a:effectLst`, in schema order.
const EFFECTS: &[&[&str]] =
    &[&["blur"], &["fillOverlay"], &["glow"], &["innerShdw"], &["outerShdw"], &["prstShdw"], &["reflection"], &["softEdge"]];

/// The patterns there are (`ST_PresetPatternVal`). PowerPoint doesn't open a file with another.
const PATTERNS: &str = " pct5 pct10 pct20 pct25 pct30 pct40 pct50 pct60 pct70 pct75 pct80 pct90 horz vert ltHorz ltVert dkHorz dkVert \
    narHorz narVert dashHorz dashVert cross dnDiag upDiag ltDnDiag ltUpDiag dkDnDiag dkUpDiag wdDnDiag wdUpDiag dashDnDiag dashUpDiag \
    diagCross smCheck lgCheck smGrid lgGrid dotGrid smConfetti lgConfetti horzBrick diagBrick solidDmnd openDmnd dotDmnd plaid sphere \
    weave divot shingle wave trellis zigZag ";

fn a(name: &str) -> Element {
    Element::new(ns::A, name)
}

/// An attribute in units of `unit`, to two decimals.
fn read(el: &Element, name: &str, unit: f64, none: f64) -> f64 {
    let value = match unit {
        PERCENT => el.attr(name).and_then(Percent::parse).map(|p| p.0 as f64),
        _ => el.attr(name).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()),
    };
    value.map_or(none, |v| (v / unit * 100.0).round() / 100.0)
}

/// Sets an attribute to `value`, or takes it away when that's what none means.
fn write(el: &mut Element, name: &str, unit: f64, value: f64, none: f64) {
    if value == none || !value.is_finite() {
        el.remove_attr("", name);
    } else {
        el.set_attr("", name, ((value * unit).round() as i64).to_string());
    }
}

/// An angle from 0 to less than 360, also once it's in 60,000ths of a degree.
fn angle(degrees: f64) -> f64 {
    ((degrees * DEGREE).round() as i64).rem_euclid(360 * DEGREE as i64) as f64 / DEGREE
}

fn hex(c: Rgba) -> String {
    let alpha = (c.alpha * 100.0).round();
    if alpha >= 100.0 {
        return format!("#{}", c.rgb.hex());
    }
    format!("#{}{:02X}", c.rgb.hex(), (alpha * 255.0 / 100.0).round() as u8)
}

/// The colors in markup, and what each comes to.
struct Colors(Vec<(String, Element)>);

impl Colors {
    fn of(el: Option<&Element>, reader: &Reader) -> Colors {
        fn walk(el: &Element, reader: &Reader, out: &mut Vec<(String, Element)>) {
            match Color::from_drawingml(el) {
                Some(color) => out.push((hex((reader.color)(&color)), el.clone())),
                None => el.elements().for_each(|e| walk(e, reader, out)),
            }
        }
        let mut out = Vec::new();
        el.into_iter().for_each(|el| walk(el, reader, &mut out));
        Colors(out)
    }

    /// The markup of a color, which is what it was if it was there, only clearer or more solid if that's what changed.
    fn write(&self, hex: &str) -> Option<Element> {
        if let Some((_, el)) = self.0.iter().find(|(h, _)| h.eq_ignore_ascii_case(hex)) {
            return Some(el.clone());
        }
        let digits = hex.strip_prefix('#').unwrap_or(hex);
        let rgb = Rgb::parse(digits.get(..6)?)?;
        let alpha = match digits.get(6..) {
            Some("") => 255,
            Some(a) if a.len() == 2 => u8::from_str_radix(a, 16).ok()?,
            _ => return None,
        };
        let like = self.0.iter().find(|(h, _)| h.get(1..7).is_some_and(|h| h.eq_ignore_ascii_case(&digits[..6])));
        let mut el = like.map_or_else(|| Color::rgb(rgb).to_drawingml(), |(_, el)| el.clone());
        el.children.retain(|n| !matches!(n, Node::Element(e) if matches!(e.local.as_str(), "alpha" | "alphaMod" | "alphaOff")));
        if alpha < 255 {
            let percent = (alpha as f64 * 100.0 / 255.0).round() * PERCENT;
            el.push(a("alpha").with_attr("", "val", (percent as i64).to_string()));
        }
        Some(el)
    }
}

/// The color in an element, or black.
fn color_in(el: &Element, reader: &Reader) -> String {
    Color::in_drawingml(el).map_or_else(|| "#000000".into(), |c| hex((reader.color)(&c)))
}

/// A shape's fill among the children of its `spPr` or `ln`.
pub fn fill_in(el: &Element) -> Option<&Element> {
    el.elements().find(|e| e.in_ns(ns::A) && FILLS.contains(&e.local.as_str()))
}

impl FillLook {
    /// Reads a fill element. A group's fill (`grpFill`) isn't one of its own.
    pub fn read(el: &Element, reader: &Reader) -> Option<FillLook> {
        let color = |name: &str, none: &str| el.child(ns::A, name).map_or_else(|| none.to_string(), |e| color_in(e, reader));
        let turns = || el.attr("rotWithShape").and_then(parse_bool).unwrap_or(true);
        Some(match el.local.as_str() {
            "noFill" => FillLook::None,
            "solidFill" => FillLook::Color { hex: color_in(el, reader) },
            "gradFill" => {
                let stops = el.child(ns::A, "gsLst")?.children_named(ns::A, "gs");
                let mut stops: Vec<_> = stops.map(|g| (read(g, "pos", PERCENT, 0.0), color_in(g, reader))).collect();
                if stops.len() < 2 {
                    return None;
                }
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                let path = el.child(ns::A, "path");
                let to = path.and_then(|p| p.child(ns::A, "fillToRect"));
                let side = |k: &str| to.map_or(0.0, |t| read(t, k, PERCENT, 0.0));
                let from = match [side("l"), side("t"), side("r"), side("b")] {
                    [0.0, 0.0, 100.0, 100.0] => "tl",
                    [100.0, 0.0, 0.0, 100.0] => "tr",
                    [0.0, 100.0, 100.0, 0.0] => "bl",
                    [100.0, 100.0, 0.0, 0.0] => "br",
                    _ => "center",
                };
                FillLook::Gradient(GradientLook {
                    stops,
                    path: path.map(|p| p.attr("path").unwrap_or("shape").to_string()),
                    angle: el.child(ns::A, "lin").map_or(0.0, |l| read(l, "ang", DEGREE, 0.0)),
                    from: from.into(),
                    turns: turns(),
                })
            }
            "pattFill" => FillLook::Pattern {
                preset: el.attr("prst").unwrap_or("pct5").to_string(),
                fore: color("fgClr", "#000000"),
                back: color("bgClr", "#FFFFFF"),
            },
            "blipFill" => {
                let blip = el.child(ns::A, "blip")?;
                let sides = |e: &Element| ["l", "t", "r", "b"].map(|k| read(e, k, PERCENT, 0.0));
                FillLook::Picture(PictureLook {
                    media: (reader.media)(blip.attr_ns(ns::R, "embed")?)?,
                    alpha: blip.child(ns::A, "alphaModFix").map_or(100.0, |e| read(e, "amt", PERCENT, 100.0)),
                    offsets: el.path(ns::A, &["stretch", "fillRect"]).map(sides).unwrap_or_default(),
                    tile: el.child(ns::A, "tile").map(|t| TileLook {
                        x: read(t, "tx", EMU, 0.0),
                        y: read(t, "ty", EMU, 0.0),
                        width: read(t, "sx", PERCENT, 100.0),
                        height: read(t, "sy", PERCENT, 100.0),
                        align: t.attr("algn").unwrap_or("tl").to_string(),
                        flip: t.attr("flip").unwrap_or("none").to_string(),
                    }),
                    turns: turns(),
                })
            }
            _ => return None,
        })
    }

    /// The markup of this fill for what was filled with `was`. `None` for one that makes no sense.
    pub fn write(&self, was: Option<&Element>, reader: &Reader) -> Option<Element> {
        if let Some(was) = was.filter(|w| FillLook::read(w, reader).as_ref() == Some(self)) {
            return Some(was.clone());
        }
        let colors = Colors::of(was, reader);
        let solid = |name: &str, hex: &str| Some(a(name).with_child(colors.write(hex)?));
        let like = |name: &str| was.filter(|w| w.is(ns::A, name)).cloned();
        let turned = |el: &mut Element, turns: bool| el.set_attr("", "rotWithShape", if turns { "1" } else { "0" });
        Some(match self {
            FillLook::None => a("noFill"),
            FillLook::Color { hex } => solid("solidFill", hex)?,
            FillLook::Pattern { preset, .. } if !PATTERNS.contains(&format!(" {preset} ")) => return None,
            FillLook::Pattern { preset, fore, back } => {
                a("pattFill").with_attr("", "prst", token(preset)?).with_child(solid("fgClr", fore)?).with_child(solid("bgClr", back)?)
            }
            FillLook::Gradient(g) => {
                const ORDER: &[&[&str]] = &[&["gsLst"], &["lin", "path"], &["tileRect"]];
                // PowerPoint takes from 2 to 10 stops, and other apps' files can have more.
                if g.stops.len() < 2 || g.stops.len() > 100 {
                    return None;
                }
                let old = like("gradFill").and_then(|el| Some((FillLook::read(&el, reader)?, el)));
                let same = matches!(&old, Some((FillLook::Gradient(o), _)) if o.path == g.path && o.from == g.from);
                let mut el = old.filter(|_| same).map_or_else(|| a("gradFill").with_attr("", "flip", "none"), |o| o.1);
                turned(&mut el, g.turns);
                let mut stops: Vec<_> = g.stops.iter().collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut list = a("gsLst");
                for (at, hex) in stops {
                    let at = (at.clamp(0.0, 100.0) * PERCENT).round() as i64;
                    list.push(solid("gs", hex)?.with_attr("", "pos", at.to_string()));
                }
                el.place(list, ORDER);
                match &g.path {
                    None => {
                        let mut lin = el.child(ns::A, "lin").cloned().unwrap_or_else(|| a("lin").with_attr("", "scaled", "0"));
                        write(&mut lin, "ang", DEGREE, angle(g.angle), f64::NAN);
                        el.place(lin, ORDER);
                    }
                    Some(path) if !same => {
                        if !matches!(path.as_str(), "circle" | "rect" | "shape") {
                            return None;
                        }
                        let sides = |name: &str, sides: [(&str, i32); 4]| {
                            sides.into_iter().filter(|s| s.1 != 0).fold(a(name), |e, (k, v)| e.with_attr("", k, (v * 1000).to_string()))
                        };
                        // From a corner, to as far past it as the box is big.
                        let (to, tile) = match g.from.as_str() {
                            "tl" => ([0, 0, 100, 100], [-100, -100, 0, 0]),
                            "tr" => ([100, 0, 0, 100], [0, -100, -100, 0]),
                            "bl" => ([0, 100, 100, 0], [-100, 0, 0, -100]),
                            "br" => ([100, 100, 0, 0], [0, 0, -100, -100]),
                            _ => ([50, 50, 50, 50], [0; 4]),
                        };
                        let named = |v: [i32; 4]| [("l", v[0]), ("t", v[1]), ("r", v[2]), ("b", v[3])];
                        el.place(a("path").with_attr("", "path", path).with_child(sides("fillToRect", named(to))), ORDER);
                        el.place(sides("tileRect", named(tile)), ORDER);
                    }
                    Some(_) => {}
                }
                el
            }
            FillLook::Picture(p) => {
                let same = |el: &Element| matches!(FillLook::read(el, reader), Some(FillLook::Picture(o)) if o.media == p.media);
                let mut el = like("blipFill").filter(same).unwrap_or_else(|| {
                    let blip = a("blip").with_attr(ns::R, "embed", media_ref(&p.media));
                    a("blipFill").with_attr("", "dpi", "0").with_child(blip).with_child(a("srcRect"))
                });
                turned(&mut el, p.turns);
                let blip = el.child_mut(ns::A, "blip")?;
                blip.remove_children(ns::A, "alphaModFix");
                if p.alpha < 100.0 {
                    let amt = ((p.alpha.max(0.0) * PERCENT).round() as i64).to_string();
                    blip.children.insert(0, Node::Element(a("alphaModFix").with_attr("", "amt", amt)));
                }
                let place = match &p.tile {
                    None => {
                        let mut rect = a("fillRect");
                        for (k, v) in ["l", "t", "r", "b"].into_iter().zip(p.offsets) {
                            write(&mut rect, k, PERCENT, v, 0.0);
                        }
                        a("stretch").with_child(rect)
                    }
                    Some(t) => {
                        let mut el = a("tile");
                        for (k, unit, v) in [("tx", EMU, t.x), ("ty", EMU, t.y), ("sx", PERCENT, t.width), ("sy", PERCENT, t.height)] {
                            write(&mut el, k, unit, v, f64::NAN);
                        }
                        el.with_attr("", "flip", token(&t.flip)?).with_attr("", "algn", token(&t.align)?)
                    }
                };
                el.place(place, crate::formats::dml::BLIP_FILL);
                el
            }
        })
    }
}

/// A word of DrawingML's, and nothing that isn't one.
fn token(s: &str) -> Option<&str> {
    (!s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric())).then_some(s)
}

impl HeadLook {
    fn read(ln: &Element, name: &str) -> HeadLook {
        let el = ln.child(ns::A, name);
        let attr = |k: &str, none: &str| el.and_then(|e| e.attr(k)).unwrap_or(none).to_string();
        HeadLook { kind: attr("type", "none"), width: attr("w", "med"), length: attr("len", "med") }
    }
}

impl LineLook {
    /// Reads an `a:ln` with all it inherits in it. One that doesn't say what it's drawn with isn't drawn.
    pub fn read(ln: &Element, reader: &Reader) -> LineLook {
        LineLook {
            fill: fill_in(ln).and_then(|f| FillLook::read(f, reader)).unwrap_or(FillLook::None),
            width: read(ln, "w", EMU, 0.75),
            dash: ln.child(ns::A, "prstDash").and_then(|d| d.attr("val")).unwrap_or("solid").to_string(),
            start: HeadLook::read(ln, "headEnd"),
            end: HeadLook::read(ln, "tailEnd"),
        }
    }

    /// Has a shape's own `ln` say this where it isn't what `was`, all of the line it had, said.
    pub fn write(&self, was: &Element, ln: &mut Element, reader: &Reader) -> Option<()> {
        let old = LineLook::read(was, reader);
        if self.width != old.width {
            ln.set_attr("", "w", ((self.width.clamp(0.0, 1584.0) * EMU).round() as i64).to_string());
        }
        if self.fill != old.fill {
            // The one fill a line can't have.
            if matches!(self.fill, FillLook::Picture(_)) {
                return None;
            }
            ln.place(self.fill.write(fill_in(was), reader)?, LN);
        }
        if self.dash != old.dash {
            ln.place(a("prstDash").with_attr("", "val", token(&self.dash)?), LN);
        }
        for (name, now, then) in [("headEnd", &self.start, &old.start), ("tailEnd", &self.end, &old.end)] {
            if now != then {
                let head = a(name).with_attr("", "type", token(&now.kind)?);
                ln.place(head.with_attr("", "w", token(&now.width)?).with_attr("", "len", token(&now.length)?), LN);
            }
        }
        Some(())
    }
}

impl EffectsLook {
    pub fn read(list: &Element, reader: &Reader) -> EffectsLook {
        let get = |name: &str| list.child(ns::A, name);
        let shadow = get("outerShdw").or_else(|| get("prstShdw")).or_else(|| get("innerShdw"));
        EffectsLook {
            shadow: shadow.map(|e| ShadowLook {
                inner: e.local.as_str() == "innerShdw",
                color: color_in(e, reader),
                blur: read(e, "blurRad", EMU, 0.0),
                distance: read(e, "dist", EMU, 0.0),
                angle: read(e, "dir", DEGREE, 0.0),
                scale: ["sx", "sy"].map(|k| read(e, k, PERCENT, 100.0)),
                lean: ["kx", "ky"].map(|k| read(e, k, DEGREE, 0.0)),
                align: e.attr("algn").unwrap_or("b").to_string(),
                turns: e.attr("rotWithShape").and_then(parse_bool).unwrap_or(true),
            }),
            glow: get("glow").map(|e| GlowLook { color: color_in(e, reader), size: read(e, "rad", EMU, 0.0) }).filter(|g| g.size > 0.0),
            soft: get("softEdge").map(|e| read(e, "rad", EMU, 0.0)).filter(|v| *v > 0.0),
            reflection: get("reflection").map(|e| ReflectionLook {
                alpha: read(e, "stA", PERCENT, 100.0),
                size: read(e, "endPos", PERCENT, 100.0),
                blur: read(e, "blurRad", EMU, 0.0),
                distance: read(e, "dist", EMU, 0.0),
            }),
        }
    }

    /// The `effectLst` that says this, for a shape whose effects were `was`.
    pub fn write(&self, was: Option<&Element>, reader: &Reader) -> Option<Element> {
        let mut list = was.filter(|w| w.is(ns::A, "effectLst")).cloned().unwrap_or_else(|| a("effectLst"));
        let old = EffectsLook::read(&list, reader);
        let colors = Colors::of(Some(&list), reader);
        if self.shadow != old.shadow {
            list.clear(ns::A, &["innerShdw", "outerShdw", "prstShdw"]);
            if let Some(s) = &self.shadow {
                let mut el = a(if s.inner { "innerShdw" } else { "outerShdw" });
                write(&mut el, "blurRad", EMU, s.blur.max(0.0), 0.0);
                write(&mut el, "dist", EMU, s.distance.max(0.0), 0.0);
                write(&mut el, "dir", DEGREE, angle(s.angle), 0.0);
                if !s.inner {
                    write(&mut el, "sx", PERCENT, s.scale[0], 100.0);
                    write(&mut el, "sy", PERCENT, s.scale[1], 100.0);
                    write(&mut el, "kx", DEGREE, s.lean[0], 0.0);
                    write(&mut el, "ky", DEGREE, s.lean[1], 0.0);
                    el.set_attr("", "algn", token(&s.align)?);
                    el.set_attr("", "rotWithShape", if s.turns { "1" } else { "0" });
                }
                list.place(el.with_child(colors.write(&s.color)?), EFFECTS);
            }
        }
        if self.glow != old.glow {
            list.clear(ns::A, &["glow"]);
            if let Some(g) = self.glow.as_ref().filter(|g| g.size > 0.0) {
                let mut el = a("glow");
                write(&mut el, "rad", EMU, g.size, 0.0);
                list.place(el.with_child(colors.write(&g.color)?), EFFECTS);
            }
        }
        if self.soft != old.soft {
            list.clear(ns::A, &["softEdge"]);
            if let Some(soft) = self.soft.filter(|s| *s > 0.0) {
                let mut el = a("softEdge");
                write(&mut el, "rad", EMU, soft, 0.0);
                list.place(el, EFFECTS);
            }
        }
        if self.reflection != old.reflection {
            let was = list.child(ns::A, "reflection").cloned();
            list.clear(ns::A, &["reflection"]);
            if let Some(r) = &self.reflection {
                // Upside down under the shape, as all of Office's own are.
                let mut el = was.unwrap_or_else(|| {
                    let el = a("reflection").with_attr("", "endA", "300").with_attr("", "dir", "5400000").with_attr("", "sy", "-100000");
                    el.with_attr("", "algn", "bl").with_attr("", "rotWithShape", "0")
                });
                write(&mut el, "blurRad", EMU, r.blur.max(0.0), 0.0);
                write(&mut el, "stA", PERCENT, r.alpha.clamp(0.0, 100.0), 100.0);
                write(&mut el, "endPos", PERCENT, r.size.clamp(0.0, 100.0), 100.0);
                write(&mut el, "dist", EMU, r.distance.max(0.0), 0.0);
                list.place(el, EFFECTS);
            }
        }
        Some(list)
    }
}

/// The children of `a:sp3d`, in schema order.
const SOLID: &[&[&str]] = &[&["bevelT"], &["bevelB"], &["extrusionClr"], &["contourClr"], &["extLst"]];
const SCENE: &[&[&str]] = &[&["camera"], &["lightRig"], &["backdrop"], &["extLst"]];

impl SolidLook {
    /// Reads a shape's `scene3d` and `sp3d` among the children of its `spPr`.
    pub fn read(props: &Element, reader: &Reader) -> SolidLook {
        let look = props.child(ns::A, "sp3d");
        let part = |name: &str| props.path(ns::A, &["scene3d", name]);
        let bevel = |name: &str| {
            let el = look?.child(ns::A, name)?;
            let size = |k: &str| read(el, k, EMU, 6.0);
            let kind = el.attr("prst").unwrap_or("circle").to_string();
            Some(BevelLook { kind, width: size("w"), height: size("h") }).filter(|b| b.width > 0.0 && b.height > 0.0)
        };
        let color = |name: &str| look?.child(ns::A, name).filter(|e| Color::in_drawingml(e).is_some()).map(|e| color_in(e, reader));
        let size = |name: &str| look.map_or(0.0, |l| read(l, name, EMU, 0.0));
        let from = part("camera").and_then(|c| c.attr("prst")).unwrap_or("orthographicFront");
        let turned = part("camera").and_then(|c| c.child(ns::A, "rot"));
        let rig = part("lightRig");
        SolidLook {
            bevel: bevel("bevelT"),
            bottom: bevel("bevelB"),
            camera: from.to_string(),
            rotation: turned.map_or_else(|| camera(from), |r| ["lat", "lon", "rev"].map(|k| read(r, k, DEGREE, 0.0))),
            lens: part("camera").map_or(45.0, |c| read(c, "fov", DEGREE, 45.0)),
            depth: size("extrusionH"),
            depth_color: color("extrusionClr"),
            contour: size("contourW"),
            contour_color: color("contourClr"),
            material: look.and_then(|l| l.attr("prstMaterial")).unwrap_or("warmMatte").to_string(),
            light: rig.and_then(|r| r.attr("rig")).unwrap_or("threePt").to_string(),
            light_angle: rig.and_then(|r| r.child(ns::A, "rot")).map_or(0.0, |r| read(r, "rev", DEGREE, 0.0)),
        }
    }

    /// Whether there's nothing to it: not raised, turned, deep, outlined or see-through.
    pub fn flat(&self) -> bool {
        let none = self.bevel.is_none() && self.bottom.is_none() && self.depth == 0.0 && self.contour == 0.0;
        none && !self.turned() && !matches!(self.material.as_str(), "clear" | "translucentPowder")
    }

    /// Whether what's on it isn't where it would be on a flat shape.
    pub fn turned(&self) -> bool {
        self.rotation != [0.0; 3] || !matches!(self.camera.as_str(), "orthographicFront" | "perspectiveFront")
    }

    /// Has `props` say this, which now says all of `was`. Without anything to say, and unless it `inherits` a look, it
    /// says nothing.
    pub fn write(&self, was: &Element, props: &mut Element, inherits: bool, reader: &Reader) -> Option<()> {
        let old = SolidLook::read(was, reader);
        if *self == old {
            return Some(());
        }
        if self.flat() && !inherits {
            props.clear(ns::A, &["scene3d", "sp3d"]);
            return Some(());
        }
        let mut scene = was.child(ns::A, "scene3d").cloned().unwrap_or_else(|| {
            let light = a("lightRig").with_attr("", "rig", "threePt").with_attr("", "dir", "t");
            a("scene3d").with_child(a("camera").with_attr("", "prst", "orthographicFront")).with_child(light)
        });
        let turned = |[lat, lon, rev]: [f64; 3]| {
            [("lat", lat), ("lon", lon), ("rev", rev)]
                .into_iter()
                .fold(a("rot"), |e, (k, v)| e.with_attr("", k, ((angle(v) * DEGREE).round() as i64).to_string()))
        };
        if (&self.camera, self.rotation, self.lens) != (&old.camera, old.rotation, old.lens) {
            let mut el = a("camera").with_attr("", "prst", token(&self.camera)?);
            write(&mut el, "fov", DEGREE, self.lens.clamp(0.0, 180.0), 45.0);
            if self.rotation != camera(&self.camera) {
                el.push(turned(self.rotation));
            }
            scene.place(el, SCENE);
        }
        if (&self.light, self.light_angle) != (&old.light, old.light_angle) {
            let toward = scene.child(ns::A, "lightRig").and_then(|l| l.attr("dir")).unwrap_or("t").to_string();
            let mut el = a("lightRig").with_attr("", "rig", token(&self.light)?).with_attr("", "dir", toward);
            if self.light_angle != 0.0 {
                el.push(turned([0.0, 0.0, self.light_angle]));
            }
            scene.place(el, SCENE);
        }
        let mut look = was.child(ns::A, "sp3d").cloned().unwrap_or_else(|| a("sp3d"));
        let colors = Colors::of(Some(&look), reader);
        write(&mut look, "extrusionH", EMU, self.depth.clamp(0.0, 1584.0), 0.0);
        write(&mut look, "contourW", EMU, self.contour.clamp(0.0, 1584.0), 0.0);
        if self.material != old.material {
            look.set_attr("", "prstMaterial", token(&self.material)?);
        }
        for (name, now, then) in [("bevelT", &self.bevel, &old.bevel), ("bevelB", &self.bottom, &old.bottom)] {
            if now != then {
                look.clear(ns::A, &[name]);
                if let Some(b) = now {
                    let size = |v: f64| ((v.clamp(0.0, 1584.0) * EMU).round() as i64).to_string();
                    let el = a(name).with_attr("", "w", size(b.width)).with_attr("", "h", size(b.height));
                    look.place(el.with_attr("", "prst", token(&b.kind)?), SOLID);
                }
            }
        }
        for (name, now, then) in
            [("extrusionClr", &self.depth_color, &old.depth_color), ("contourClr", &self.contour_color, &old.contour_color)]
        {
            if now != then {
                look.clear(ns::A, &[name]);
                if let Some(hex) = now {
                    look.place(a(name).with_child(colors.write(hex)?), SOLID);
                }
            }
        }
        props.place(scene, SP_PR);
        props.place(look, SP_PR);
        Some(())
    }
}

/// Puts `color` where a theme's look has the color it's given (`phClr`), changed as it says there.
fn recolor(el: &mut Element, color: &Element) {
    if el.is(ns::A, "schemeClr") && el.attr("val") == Some("phClr") {
        let changes = std::mem::take(&mut el.children);
        *el = color.clone();
        el.children.extend(changes);
        return;
    }
    el.elements_mut().for_each(|e| recolor(e, color));
}

/// A shape's `props` (its `spPr`) with the fill, line and effects its `style` takes from the theme written out.
pub fn spelled_out(props: &Element, style: Option<&Element>, theme: &Theme) -> Element {
    let mut props = props.clone();
    let named = |reference: &str, list: &str, less: usize| {
        let reference = style?.child(ns::A, reference)?;
        let i = reference.attr("idx")?.parse::<usize>().ok()?.checked_sub(less + 1)?;
        let mut look = theme.format_scheme.as_ref()?.child(ns::A, list)?.elements().nth(i)?.clone();
        if let Some(color) = reference.elements().next() {
            recolor(&mut look, color);
        }
        Some(look)
    };
    if fill_in(&props).is_none() {
        // From 1001 on they're the theme's background fills.
        if let Some(fill) = named("fillRef", "bgFillStyleLst", 1000).or_else(|| named("fillRef", "fillStyleLst", 0)) {
            props.place(fill, SP_PR);
        }
    }
    if let Some(mut ln) = named("lnRef", "lnStyleLst", 0) {
        if let Some(own) = props.child(ns::A, "ln") {
            own.attrs.iter().filter(|a| !a.is_ns_decl()).for_each(|a| ln.set_attr("", &a.local, &a.value));
            own.elements().for_each(|e| ln.place(e.clone(), LN));
        }
        props.place(ln, SP_PR);
    }
    let has = |props: &Element, names: &[&str]| props.elements().any(|e| names.contains(&e.local.as_str()));
    if let Some(look) = named("effectRef", "effectStyleLst", 0) {
        let own = [has(&props, &["effectLst", "effectDag"]), has(&props, &["scene3d", "sp3d"])];
        for (name, own) in [("effectLst", own[0]), ("scene3d", own[1]), ("sp3d", own[1])] {
            if let Some(e) = look.child(ns::A, name).filter(|_| !own) {
                props.place(e.clone(), SP_PR);
            }
        }
    }
    props
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse_element;

    fn el(xml: &str) -> Element {
        parse_element(&xml.replacen('>', &format!(" xmlns:a=\"{}\" xmlns:r=\"{}\">", ns::A, ns::R), 1)).unwrap()
    }

    fn reader<T>(f: impl FnOnce(&Reader) -> T) -> T {
        let theme = Theme::office();
        f(&Reader { color: &|c| c.resolve(&|s| theme.scheme_color(s)), media: &|id| id.strip_prefix("media:").map(str::to_string) })
    }

    /// Reads `xml`, changes it, writes it, and gives the markup, which has to read back the same.
    fn fill(xml: &str, change: impl FnOnce(&mut FillLook)) -> String {
        reader(|r| {
            let was = el(xml);
            let mut look = FillLook::read(&was, r).unwrap();
            assert!(look.write(Some(&was), r).unwrap().same_content(&was), "unchanged, it stays as it was");
            change(&mut look);
            let now = look.write(Some(&was), r).unwrap();
            assert_eq!(FillLook::read(&now, r).as_ref(), Some(&look));
            now.to_xml_string()
        })
    }

    const GRADIENT: &str = r#"<a:gradFill flip="x"><a:gsLst><a:gs pos="0"><a:schemeClr val="accent1"><a:tint val="50000"/></a:schemeClr></a:gs><a:gs pos="100000"><a:schemeClr val="accent2"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="1"/></a:gradFill>"#;

    #[test]
    fn a_changed_gradient_keeps_the_themes_colors_and_the_rest() {
        let xml = fill(GRADIENT, |f| {
            let FillLook::Gradient(g) = f else { panic!() };
            g.angle = 45.0;
            g.stops.push((50.0, "#FF000080".into()));
            g.stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        });
        for part in [
            r#"flip="x""#,
            r#"<a:gs pos="0"><a:schemeClr val="accent1"><a:tint val="50000"/></a:schemeClr></a:gs>"#,
            r#"<a:gs pos="50000"><a:srgbClr val="FF0000"><a:alpha val="50000"/></a:srgbClr></a:gs>"#,
            r#"<a:schemeClr val="accent2"/>"#,
            r#"ang="2700000" scaled="1""#,
        ] {
            assert!(xml.contains(part), "{part} in {xml}");
        }
        // Half as solid, the theme's color is still the theme's.
        let xml = fill(GRADIENT, |f| {
            let FillLook::Gradient(g) = f else { panic!() };
            g.stops[1].1 += "80";
        });
        assert!(xml.contains(r#"<a:schemeClr val="accent2"><a:alpha val="50000"/></a:schemeClr>"#), "{xml}");
    }

    #[test]
    fn angles_are_whole_numbers_and_never_all_the_way_around() {
        reader(|r| {
            let xml = |angle: f64| {
                let FillLook::Gradient(mut g) = FillLook::read(&el(GRADIENT), r).unwrap() else { panic!() };
                g.angle = angle;
                FillLook::Gradient(g).write(None, r).unwrap().child(ns::A, "lin").unwrap().attr("ang").unwrap().to_string()
            };
            for i in 0..2000 {
                let angle = i as f64 * 0.37 - 180.0;
                assert!(xml(angle).parse::<i64>().is_ok_and(|v| (0..21_600_000).contains(&v)), "{angle}: {}", xml(angle));
            }
            assert_eq!([xml(359.999_999), xml(-90.0), xml(49.0 / 60_000.0)], ["0", "16200000", "49"]);
        });
    }

    #[test]
    fn gradients_out_from_a_corner_and_pictures_in_tiles() {
        let xml = fill(GRADIENT, |f| {
            let FillLook::Gradient(g) = f else { panic!() };
            (g.path, g.from, g.angle) = (Some("circle".into()), "br".into(), 0.0);
        });
        assert!(
            xml.contains(r#"<a:path path="circle"><a:fillToRect l="100000" t="100000"/></a:path><a:tileRect r="-100000" b="-100000"/>"#),
            "{xml}"
        );
        let picture = r#"<a:blipFill><a:blip r:embed="media:1"><a:grayscl/></a:blip><a:srcRect l="10000"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"#;
        let xml = fill(picture, |f| {
            let FillLook::Picture(p) = f else { panic!() };
            p.alpha = 40.0;
            p.tile = Some(TileLook { x: 2.0, width: 50.0, ..Default::default() });
        });
        for part in [
            r#"<a:alphaModFix amt="40000"/><a:grayscl/>"#,
            r#"<a:srcRect l="10000"/><a:tile tx="25400" ty="0" sx="50000" sy="100000" flip="none" algn="tl"/>"#,
        ] {
            assert!(xml.contains(part), "{part} in {xml}");
        }
    }

    #[test]
    fn a_line_says_only_what_changed() {
        reader(|r| {
            let was = el(
                r#"<a:ln w="25400"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:prstDash val="solid"/><a:tailEnd type="triangle"/></a:ln>"#,
            );
            let mut look = LineLook::read(&was, r);
            look.dash = "sysDot".into();
            look.end.length = "lg".into();
            let mut own = el(r#"<a:ln cap="rnd"></a:ln>"#);
            look.write(&was, &mut own, r).unwrap();
            let xml = own.to_xml_string();
            assert!(
                xml.contains(r#"<a:prstDash val="sysDot"/><a:tailEnd type="triangle" w="med" len="lg"/>"#) && xml.contains(r#"cap="rnd""#),
                "{xml}"
            );
            assert!(!xml.contains("solidFill") && !xml.contains(" w=\"25400\""), "{xml}");
        });
    }

    #[test]
    fn a_shape_becomes_solid_and_flat_again() {
        reader(|r| {
            let mut props = el(r#"<a:spPr><a:effectLst/><a:extLst/></a:spPr>"#);
            let flat = SolidLook::read(&props, r);
            assert!(flat.flat());
            let bevel = Some(BevelLook { kind: "angle".into(), width: 4.0, height: 3.0 });
            let look = SolidLook {
                bevel,
                camera: "isometricLeftDown".into(),
                rotation: camera("isometricLeftDown"),
                depth: 20.0,
                depth_color: Some("#112233".into()),
                material: "metal".into(),
                light_angle: 45.0,
                ..flat.clone()
            };
            look.write(&props.clone(), &mut props, false, r).unwrap();
            let xml = props.to_xml_string();
            assert!(xml.contains(r#"<a:effectLst/><a:scene3d><a:camera prst="isometricLeftDown"/><a:lightRig rig="threePt" dir="t"><a:rot lat="0" lon="0" rev="2700000"/></a:lightRig></a:scene3d><a:sp3d extrusionH="254000" prstMaterial="metal"><a:bevelT w="50800" h="38100" prst="angle"/><a:extrusionClr><a:srgbClr val="112233"/></a:extrusionClr></a:sp3d><a:extLst/>"#), "{xml}");
            assert_eq!(SolidLook::read(&props, r), look);
            // Turned by hand, it says how far.
            SolidLook { rotation: [35.0, 50.0, 0.0], ..look }.write(&props.clone(), &mut props, false, r).unwrap();
            assert!(props
                .to_xml_string()
                .contains(r#"<a:camera prst="isometricLeftDown"><a:rot lat="2100000" lon="3000000" rev="0"/></a:camera>"#));
            flat.write(&props.clone(), &mut props, false, r).unwrap();
            assert!(props.child(ns::A, "scene3d").is_none() && props.child(ns::A, "sp3d").is_none());
        });
    }

    #[test]
    fn effects_change_one_by_one() {
        reader(|r| {
            let was = el(
                r#"<a:effectLst><a:blur rad="5"/><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0"><a:prstClr val="black"><a:alpha val="40000"/></a:prstClr></a:outerShdw></a:effectLst>"#,
            );
            let mut look = EffectsLook::read(&was, r);
            let shadow = look.shadow.clone().unwrap();
            assert_eq!((shadow.color.as_str(), shadow.blur, shadow.distance, shadow.angle), ("#00000066", 4.0, 3.0, 45.0));
            assert!(look.write(Some(&was), r).unwrap().same_content(&was));
            look.glow = Some(GlowLook { color: "#FF0000".into(), size: 5.0 });
            look.reflection = Some(ReflectionLook { alpha: 52.0, size: 35.0, blur: 0.5, distance: 0.0 });
            let now = look.write(Some(&was), r).unwrap();
            assert_eq!(EffectsLook::read(&now, r), look);
            let names: Vec<_> = now.elements().map(|e| e.local.to_string()).collect();
            assert_eq!(names, ["blur", "glow", "outerShdw", "reflection"]);
            assert!(now.elements().nth(2).unwrap().same_content(was.elements().nth(1).unwrap()));
            // The tight reflection of Office's gallery, attribute for attribute.
            let tight = el(
                r#"<a:reflection blurRad="6350" stA="52000" endA="300" endPos="35000" dir="5400000" sy="-100000" algn="bl" rotWithShape="0"></a:reflection>"#,
            );
            let attrs = |e: &Element| {
                let mut v: Vec<_> =
                    e.attrs.iter().filter(|a| !a.is_ns_decl()).map(|a| (a.local.to_string(), a.value.to_string())).collect();
                v.sort();
                v
            };
            assert_eq!(attrs(now.elements().nth(3).unwrap()), attrs(&tight));
            look.shadow.as_mut().unwrap().inner = true;
            look.shadow.as_mut().unwrap().angle = 359.999_999;
            let inner = look.write(Some(&now), r).unwrap();
            let shadow = inner.child(ns::A, "innerShdw").unwrap();
            assert!(shadow.attr("algn").is_none() && shadow.attr("dir").is_none() && shadow.child(ns::A, "prstClr").is_some());
        });
    }
}
