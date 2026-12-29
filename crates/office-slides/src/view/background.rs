//! What's behind everything on a slide, a layout or a master: a color, a gradient, a pattern or a picture
//! of its own (`p:bg`), or what it inherits. And whether the master's shapes show on it.

use office_core::drawing::color::say;
use office_core::drawing::look::{fill_in, FillLook};
use office_core::formats::common::{from_media_ref, media_ref, name_pictures};
use office_core::model::Slide;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use serde::Serialize;

use super::designs::origin_mut;
use super::{SlidesView, DESIGNS};

/// What a slide, layout or master shows behind everything.
#[derive(Clone, Debug, Serialize)]
pub struct Behind {
    /// Whether it has a background of its own.
    own: bool,
    /// The color it shows, or about what it comes to.
    color: Option<String>,
    fill: Option<FillLook>,
    /// Whether the master's shapes show.
    master: bool,
}

const PLACES: &[&[&str]] = &[&["bg"], &["spTree"], &["custDataLst"], &["controls"], &["extLst"]];

impl SlidesView {
    /// Gives slides, layouts or masters a background, or for `None`, lets them have the one they're on.
    pub fn set_background(&mut self, indexes: &[usize], to: Option<&FillLook>) {
        if matches!(to, Some(FillLook::Picture(p)) if self.doc.media(&p.media).is_none() && !self.doc.package.as_ref().is_some_and(|k| k.has(&p.media)))
        {
            return;
        }
        self.begin_group();
        for &i in indexes {
            // A master has to have one.
            if to.is_none() && self.slide(i).is_some_and(|s| i >= DESIGNS && s.part == s.layout) {
                continue;
            }
            let mut bg = None;
            if let Some(to) = to {
                // What it is now, whoever's it is: colors that stay the same stay the theme's.
                let fill = self.slide(i).and_then(|s| {
                    let was = self.behind(s);
                    self.reading(s, was.as_ref().and_then(|w| w.1.as_deref()), |reader, _| {
                        let mut fill = to.write(was.as_ref().map(|w| &w.0), reader)?;
                        name_pictures(&mut fill, &mut |id| (reader.media)(id).map(|m| media_ref(&m)));
                        Some(fill)
                    })
                });
                let Some(fill) = fill else { continue };
                let pr = Element::new(ns::P, "bgPr").with_child(fill).with_child(Element::new(ns::A, "effectLst"));
                bg = Some(Element::new(ns::P, "bg").with_child(pr));
            }
            self.change_slide(i, None, |s| {
                origin_mut(s, |root| {
                    let c = root.child_or_insert(ns::P, "cSld");
                    c.remove_children(ns::P, "bg");
                    if let Some(bg) = &bg {
                        c.place(bg.clone(), PLACES);
                    }
                });
            });
        }
        self.end_group();
    }

    /// The fill a slide shows behind everything, and the part it's in.
    fn behind(&self, slide: &Slide) -> Option<(Element, Option<String>)> {
        let (layout, master) = self.art.chain(slide.layout.as_deref());
        let (bg, part) = super::draw::background_of(slide, layout, master);
        Some((fill_in(bg?.child(ns::P, "bgPr")?)?.clone(), part.map(str::to_string)))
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

    /// What the slide, layout or master at `index` shows behind everything, as JSON. Plain solid or
    /// theme backgrounds avoid loading `office_core::drawing::look` on demand.
    pub fn background_json(&self, index: usize) -> String {
        let Some(slide) = self.slide(index) else { return "null".into() };
        let (layout, master) = self.art.chain(slide.layout.as_deref());
        let (bg, _) = super::draw::background_of(slide, layout, master);
        let bg_pr = bg.and_then(|b| b.child(ns::P, "bgPr"));
        let is_rich = bg_pr.is_some_and(|pr| {
            pr.child(ns::A, "gradFill").is_some() || pr.child(ns::A, "pattFill").is_some() || pr.child(ns::A, "blipFill").is_some()
        });
        if is_rich {
            if let Some(json) = super::on_demand::read_rich_background(self, index) {
                return json;
            }
        }
        let root = slide.origin.get();
        let own = root.and_then(|o| o.path(ns::P, &["cSld", "bg"])).is_some();
        let paint = super::text::Paint::new(&self.doc, slide);
        let themes = bg.and_then(|b| super::draw::theme_background(&paint, b));
        let color = themes.map(|c| say(&c, paint.color(&c))).or_else(|| super::draw::background(&paint, bg));
        let fill = bg_pr.and_then(|pr| {
            if pr.child(ns::A, "noFill").is_some() {
                Some(serde_json::json!({ "kind": "none" }))
            } else {
                pr.child(ns::A, "solidFill")
                    .and_then(office_core::drawing::Color::in_drawingml)
                    .map(|c| serde_json::json!({ "kind": "color", "hex": say(&c, paint.color(&c)) }))
            }
        });
        let shows = root.and_then(|o| o.attr("showMasterSp")).and_then(parse_bool).unwrap_or(true);
        serde_json::to_string(&serde_json::json!({ "own": own, "color": color, "fill": fill, "master": shows }))
            .unwrap_or_else(|_| "null".into())
    }

    /// What the slide, layout or master at `index` shows behind everything.
    pub fn background(&self, index: usize) -> Option<Behind> {
        let slide = self.slide(index)?;
        let root = slide.origin.get();
        let own = root.and_then(|o| o.path(ns::P, &["cSld", "bg"])).is_some();
        let (layout, master) = self.art.chain(slide.layout.as_deref());
        let (bg, _) = super::draw::background_of(slide, layout, master);
        let paint = super::text::Paint::new(&self.doc, slide);
        let themes = bg.and_then(|b| super::draw::theme_background(&paint, b));
        let color = themes.map(|c| say(&c, paint.color(&c))).or_else(|| super::draw::background(&paint, bg));
        let fill = self.behind(slide).and_then(|(el, part)| self.reading(slide, part.as_deref(), |reader, _| FillLook::read(&el, reader)));
        let shows = root.and_then(|o| o.attr("showMasterSp")).and_then(parse_bool).unwrap_or(true);
        Some(Behind { own, color, fill, master: shows })
    }
}

/// The media a slide's own background is, if it was given one here.
pub(super) fn picture(slide: &Slide) -> Option<String> {
    let blip = slide.origin.get()?.path(ns::P, &["cSld", "bg", "bgPr"])?.path(ns::A, &["blipFill", "blip"])?;
    from_media_ref(blip.attr_ns(ns::R, "embed")?).map(str::to_string)
}
