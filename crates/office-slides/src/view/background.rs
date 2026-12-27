//! What's behind everything on a slide, a layout or a master: a color, a gradient, a pattern or a picture
//! of its own (`p:bg`), or what it inherits. And whether the master's shapes show on it.

use std::sync::Arc;

use office_core::drawing::{Color, Fill, Rgb};
use office_core::formats::common::{from_media_ref, media_ref};
use office_core::model::Slide;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use serde::{Deserialize, Serialize};

use super::designs::origin_mut;
use super::{pattern, SlidesView, DESIGNS};

/// A background, with its colors as `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Background {
    Color {
        hex: String,
    },
    /// From one color to another, `angle` degrees clockwise from left to right.
    Gradient {
        from: String,
        to: String,
        angle: f64,
    },
    Pattern {
        preset: String,
        fore: String,
        back: String,
    },
    Picture {
        media: String,
    },
}

/// What a slide, layout or master shows behind everything.
#[derive(Clone, Debug, Serialize)]
pub struct Behind {
    /// Whether it has a background of its own.
    own: bool,
    /// The color it shows, or about what it comes to.
    color: Option<String>,
    fill: Option<Background>,
    /// Whether the master's shapes show.
    master: bool,
}

const PLACES: &[&[&str]] = &[&["bg"], &["spTree"], &["custDataLst"], &["controls"], &["extLst"]];

fn solid(hex: &str) -> Option<Element> {
    Some(Color::rgb(Rgb::parse(hex.trim_start_matches('#'))?).to_drawingml())
}

impl Background {
    fn to_xml(&self) -> Option<Element> {
        let a = |name: &str| Element::new(ns::A, name);
        Some(match self {
            Background::Color { hex } => a("solidFill").with_child(solid(hex)?),
            Background::Gradient { from, to, angle } => {
                let stop = |at: &str, hex: &str| Some(a("gs").with_attr("", "pos", at).with_child(solid(hex)?));
                let angle = (angle.rem_euclid(360.0) * 60_000.0).round() as i64;
                a("gradFill")
                    .with_attr("", "rotWithShape", "1")
                    .with_child(a("gsLst").with_child(stop("0", from)?).with_child(stop("100000", to)?))
                    .with_child(a("lin").with_attr("", "ang", angle.to_string()).with_attr("", "scaled", "0"))
            }
            Background::Pattern { preset, fore, back } => a("pattFill")
                .with_attr("", "prst", pattern::names().find(|n| n == preset)?)
                .with_child(a("fgClr").with_child(solid(fore)?))
                .with_child(a("bgClr").with_child(solid(back)?)),
            Background::Picture { media } => a("blipFill")
                .with_attr("", "dpi", "0")
                .with_attr("", "rotWithShape", "1")
                .with_child(a("blip").with_attr(ns::R, "embed", media_ref(media)))
                .with_child(a("srcRect"))
                .with_child(a("stretch").with_child(a("fillRect"))),
        })
    }
}

impl SlidesView {
    /// Gives slides, layouts or masters a background, or for `None`, lets them have the one they're on.
    pub fn set_background(&mut self, indexes: &[usize], to: Option<&Background>) {
        let fill = to.map(|b| b.to_xml().filter(|_| !matches!(b, Background::Picture { media } if self.doc.media(media).is_none())));
        // One that makes no sense.
        if matches!(fill, Some(None)) {
            return;
        }
        let fill = fill.flatten().map(|fill| {
            let pr = Element::new(ns::P, "bgPr").with_child(fill).with_child(Element::new(ns::A, "effectLst"));
            Element::new(ns::P, "bg").with_child(pr)
        });
        let change = |s: &mut Slide| {
            origin_mut(s, |root| {
                let c = root.child_or_insert(ns::P, "cSld");
                c.remove_children(ns::P, "bg");
                if let Some(fill) = &fill {
                    c.place(fill.clone(), PLACES);
                }
            });
        };
        self.begin_group();
        for &i in indexes {
            // A master has to have one.
            if to.is_none() && self.slide(i).is_some_and(|s| i >= DESIGNS && s.part == s.layout) {
                continue;
            }
            self.change_slide(i, None, change);
        }
        self.end_group();
    }

    /// [`Self::set_background`] with a picture.
    pub fn set_background_picture(&mut self, indexes: &[usize], bytes: impl Into<Arc<[u8]>>, content_type: &str) {
        let media = self.add_media(content_type, bytes);
        self.set_background(indexes, Some(&Background::Picture { media }));
    }

    /// Shows or hides the master's shapes on slides and layouts.
    pub fn show_master_shapes(&mut self, indexes: &[usize], show: bool) {
        self.begin_group();
        for &i in indexes {
            // A master has none behind it.
            if self.slide(i).is_none_or(|s| i >= DESIGNS && s.part == s.layout) {
                continue;
            }
            self.change_slide(i, None, |s| {
                origin_mut(s, |root| match show {
                    true => _ = root.remove_attr("", "showMasterSp"),
                    false => root.set_attr("", "showMasterSp", "0"),
                });
            });
        }
        self.end_group();
    }

    /// What the slide, layout or master at `index` shows behind everything.
    pub fn background(&self, index: usize) -> Option<Behind> {
        let slide = self.slide(index)?;
        let root = slide.origin.get();
        let own = root.and_then(|o| o.path(ns::P, &["cSld", "bg"])).is_some();
        let (layout, master) = self.art.chain(slide.layout.as_deref());
        let (bg, part) = super::draw::background_of(slide, layout, master);
        let paint = super::text::Paint::new(&self.doc, slide);
        let css = |c: &Color| format!("#{}", crate::color(&self.doc, slide, c).rgb.hex());
        let of = |el: &Element| Color::in_drawingml(el).map(|c| css(&c));
        let fill = bg.and_then(|b| Fill::in_children(b.child(ns::P, "bgPr")?)).and_then(|fill| match fill {
            Fill::Solid { color } => Some(Background::Color { hex: css(&color) }),
            Fill::Other { xml } => match xml.local.as_str() {
                "gradFill" => {
                    let stops: Vec<_> = xml.child(ns::A, "gsLst")?.elements().filter_map(of).collect();
                    let angle = xml.child(ns::A, "lin").and_then(|l| l.attr("ang")?.parse::<f64>().ok()).unwrap_or(0.0) / 60_000.0;
                    Some(Background::Gradient { from: stops.first()?.clone(), to: stops.last()?.clone(), angle })
                }
                "pattFill" => Some(Background::Pattern {
                    preset: xml.attr("prst").unwrap_or("pct5").to_string(),
                    fore: xml.child(ns::A, "fgClr").and_then(of).unwrap_or_else(|| "#000000".into()),
                    back: xml.child(ns::A, "bgClr").and_then(of).unwrap_or_else(|| "#ffffff".into()),
                }),
                "blipFill" => {
                    let id = xml.child(ns::A, "blip")?.attr_ns(ns::R, "embed")?;
                    let named = from_media_ref(id).map(str::to_string);
                    let media = named.or_else(|| super::draw::related(self.doc.package.as_ref()?, part?, id))?;
                    Some(Background::Picture { media })
                }
                _ => None,
            },
            Fill::None => None,
        });
        let shows = root.and_then(|o| o.attr("showMasterSp")).and_then(parse_bool).unwrap_or(true);
        Some(Behind { own, color: super::draw::background(&paint, bg), fill, master: shows })
    }
}

/// The media a slide's own background is, if it was given one here.
pub(super) fn picture(slide: &Slide) -> Option<String> {
    let blip = slide.origin.get()?.path(ns::P, &["cSld", "bg", "bgPr"])?.path(ns::A, &["blipFill", "blip"])?;
    from_media_ref(blip.attr_ns(ns::R, "embed")?).map(str::to_string)
}
