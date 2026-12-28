//! What shapes, lines, pictures and groups are filled with, their lines and their effects, for controls to show
//! and change ([`office_core::drawing::look`]).

use office_core::drawing::look::{fill_in, spelled_out, EffectsLook, FillLook, LineLook, Reader, SolidLook};
use office_core::drawing::shape::SP_PR;
use office_core::drawing::{Color, Rgb, ShapeProps, Theme};
use office_core::formats::common::{media_ref, name_pictures};
use office_core::model::{Frame, FrameContent, Origin, Slide};
use office_core::xml::{ns, Element};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::commands::set_style_ink;
use super::shapes::{change_props, nonvisual};
use super::text::{self, Paint};
use super::{draw, SlidesView};

/// What's selected looks like. What it can't have, or doesn't have alike, isn't there.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Looks {
    pub fill: Option<FillLook>,
    pub line: Option<LineLook>,
    pub effects: Option<EffectsLook>,
    pub solid: Option<SolidLook>,
}

/// A change to how what's selected looks: all of its fill, and what's different about the rest.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct LooksPatch {
    #[serde(default)]
    pub fill: Option<FillLook>,
    #[serde(default)]
    pub line: Option<Value>,
    #[serde(default)]
    pub effects: Option<Value>,
    #[serde(default)]
    pub solid: Option<Value>,
}

/// `look` with the fields `patch` has.
fn patched<T: Serialize + serde::de::DeserializeOwned>(look: &T, patch: &Value) -> Option<T> {
    let mut value = serde_json::to_value(look).ok()?;
    for (key, to) in patch.as_object()? {
        value[key] = to.clone();
    }
    serde_json::from_value(value).ok()
}

/// Whether a frame has a fill, a line, effects and three dimensions.
fn has(f: &Frame) -> [bool; 4] {
    match f.content {
        FrameContent::Shape { connector, .. } => [!connector, true, true, !connector],
        FrameContent::Picture { .. } => [true; 4],
        FrameContent::Group { .. } => [false, false, true, false],
        _ => [false; 4],
    }
}

impl SlidesView {
    /// Gives `then` what reads a frame's markup on `slide`.
    pub(super) fn reading<T>(&self, slide: &Slide, part: Option<&str>, then: impl FnOnce(&Reader, &Paint) -> T) -> T {
        let paint = Paint::new(&self.doc, slide);
        let media = |id: &str| draw::related(self.doc.package.as_ref()?, part?, id);
        let named = |id: &str| office_core::formats::common::from_media_ref(id).map(str::to_string).or_else(|| media(id));
        then(&Reader { color: &|c: &Color| paint.color(c), media: &named }, &paint)
    }

    /// A frame's `spPr` with all it takes from its layout, its master and `theme`.
    fn full_props(&self, slide: &Slide, f: &Frame, theme: Option<&Theme>) -> Element {
        let own = f.origin.get().and_then(|o| o.child(ns::P, "spPr").or_else(|| o.child(ns::P, "grpSpPr")));
        let mut props = own.cloned().unwrap_or_else(|| Element::new(ns::P, "spPr"));
        f.shape.patch(&mut props);
        let c = text::cascade(&self.doc, &self.art, slide, f);
        let own_style = f.origin.get().and_then(|o| o.child(ns::P, "style"));
        for (from, part) in c.sp_prs.iter().zip(&c.sp_parts).rev() {
            for (slot, reference) in
                [(SP_PR[2], "fillRef"), (SP_PR[3], "lnRef"), (SP_PR[4], "effectRef"), (SP_PR[5], "effectRef"), (SP_PR[6], "effectRef")]
            {
                // The shape's own style is nearer.
                let styled = own_style.and_then(|s| s.child(ns::A, reference)).is_some_and(|e| e.attr("idx") != Some("0"));
                let is = |e: &&Element| e.in_ns(ns::A) && slot.contains(&e.local.as_str());
                if styled || props.elements().any(|e| is(&e)) {
                    continue;
                }
                if let Some(mut el) = from.elements().find(is).cloned() {
                    name_pictures(&mut el, &mut |id| Some(media_ref(&draw::related(self.doc.package.as_ref()?, part, id)?)));
                    props.place(el, SP_PR);
                }
            }
        }
        match theme {
            Some(theme) => spelled_out(&props, own_style.or_else(|| c.styles.last().copied()), theme),
            None => props,
        }
    }

    /// How a frame looks in three dimensions.
    pub(super) fn solid_look(&self, index: usize, id: u32) -> Option<SolidLook> {
        let slide = self.slide(index)?;
        let f = super::find_frame(&slide.frames, id).filter(|f| has(f)[3])?;
        self.reading(slide, None, |reader, paint| Some(SolidLook::read(&self.full_props(slide, f, paint.theme()), reader)))
    }

    fn looks_of(&self, slide: &Slide, f: &Frame) -> Looks {
        self.reading(slide, slide.relationship_part(), |reader, paint| {
            let props = self.full_props(slide, f, paint.theme());
            let [fill, line, effects, solid] = has(f);
            let list = props.child(ns::A, "effectLst");
            Looks {
                fill: fill.then(|| fill_in(&props).map_or(Some(FillLook::None), |el| FillLook::read(el, reader))).flatten(),
                line: line.then(|| LineLook::read(props.child(ns::A, "ln").unwrap_or(&Element::new(ns::A, "ln")), reader)),
                effects: effects.then(|| list.map_or_else(EffectsLook::default, |l| EffectsLook::read(l, reader))),
                solid: solid.then(|| SolidLook::read(&props, reader)),
            }
        })
    }

    /// How what's selected looks, where all of it looks alike.
    pub fn selected_looks(&self) -> Looks {
        fn walk<'a>(f: &'a Frame, top: bool, out: &mut Vec<(&'a Frame, bool)>) {
            out.push((f, top));
            if let FrameContent::Group { frames } = &f.content {
                frames.iter().for_each(|f| walk(f, false, out));
            }
        }
        let Some(slide) = self.shown() else { return Looks::default() };
        let mut frames = Vec::new();
        slide.frames.iter().filter(|f| self.sel.frames.contains(&f.id)).for_each(|f| walk(f, true, &mut frames));
        let looks: Vec<_> = frames.into_iter().map(|(f, top)| (self.looks_of(slide, f), has(f), top)).collect();
        fn alike<'a, T: PartialEq + Clone + 'a>(all: impl Iterator<Item = &'a Option<T>>) -> Option<T> {
            let mut all = all;
            let first = all.next()?;
            all.all(|t| t == first).then(|| first.clone()).flatten()
        }
        Looks {
            fill: alike(looks.iter().filter(|l| l.1[0]).map(|l| &l.0.fill)),
            line: alike(looks.iter().filter(|l| l.1[1]).map(|l| &l.0.line)),
            // A group's effects are the group's, and not of what's in it.
            effects: alike(looks.iter().filter(|l| l.1[2] && l.2).map(|l| &l.0.effects)),
            solid: alike(looks.iter().filter(|l| l.1[3]).map(|l| &l.0.solid)),
        }
    }

    /// Changes how what's selected looks. Text in the shape style's own light or dark color follows a new fill, so it
    /// stays readable.
    pub fn set_looks(&mut self, patch: &LooksPatch) -> bool {
        let Some(slide) = self.shown().cloned() else { return false };
        if matches!(&patch.fill, Some(FillLook::Picture(p)) if self.doc.media(&p.media).is_none() && !self.doc.package.as_ref().is_some_and(|k| k.has(&p.media)))
        {
            return false;
        }
        let mut frames = slide.frames.clone();
        let mut done = true;
        for f in frames.iter_mut().filter(|f| self.sel.frames.contains(&f.id)) {
            done &= self
                .reading(&slide, slide.relationship_part(), |reader, paint| self.dress(&slide, f, patch, true, reader, paint))
                .is_some();
        }
        if done {
            self.change_slide(self.sel.active, None, |s| s.frames = frames);
        }
        done
    }

    /// Changes how a frame, and what's in it, looks. `None` when it can't be what `patch` says.
    fn dress(&self, slide: &Slide, f: &mut Frame, patch: &LooksPatch, top: bool, reader: &Reader, paint: &Paint) -> Option<()> {
        let [fills, lines, effects, solids] = has(f);
        let full = self.full_props(slide, f, paint.theme());
        let fill = match &patch.fill {
            Some(look) if fills => Some(look.write(fill_in(&full), reader)?),
            _ => None,
        };
        let mut line = None;
        if let Some(patch) = patch.line.as_ref().filter(|_| lines) {
            let was = full.child(ns::A, "ln").cloned().unwrap_or_else(|| Element::new(ns::A, "ln"));
            // A line of its own takes the place of all its layout says, but not of the theme's.
            let own = self.full_props(slide, f, None).child(ns::A, "ln").cloned();
            let mut ln = own.unwrap_or_else(|| Element::new(ns::A, "ln"));
            patched(&LineLook::read(&was, reader), patch)?.write(&was, &mut ln, reader)?;
            line = Some(ln);
        }
        let mut list = None;
        if let Some(patch) = patch.effects.as_ref().filter(|_| effects && top) {
            let was = full.child(ns::A, "effectLst");
            let look = was.map_or_else(EffectsLook::default, |l| EffectsLook::read(l, reader));
            list = Some(patched(&look, patch)?.write(was, reader)?);
        }
        let solid = match patch.solid.as_ref().filter(|_| solids) {
            Some(patch) => {
                let look = patched(&SolidLook::read(&full, reader), patch)?;
                // What it would have without a look of its own.
                let mut bare = f.clone();
                change_props(&mut bare, &mut |props| props.clear(ns::A, &["scene3d", "sp3d"]));
                let given = self.full_props(slide, &bare, paint.theme());
                let inherits = given.elements().any(|e| matches!(e.local.as_str(), "scene3d" | "sp3d"));
                look.write(&full, &mut full.clone(), inherits, reader)?;
                Some((look, inherits))
            }
            None => None,
        };
        let ink = patch.fill.as_ref().filter(|_| fills).and_then(|fill| self.ink_over(fill));
        let put = |props: &mut Element| {
            for el in [&fill, &line, &list].into_iter().flatten() {
                props.place(el.clone(), SP_PR);
            }
            if let Some((look, inherits)) = &solid {
                look.write(&full, props, *inherits, reader);
            }
        };
        if let FrameContent::Group { frames } = &mut f.content {
            for f in frames {
                self.dress(slide, f, patch, false, reader, paint)?;
            }
            if let Some(list) = list {
                let new = || {
                    let nv = nonvisual("nvGrpSpPr", "cNvGrpSpPr");
                    Element::new(ns::P, "grpSp").with_child(nv).with_child(Element::new(ns::P, "grpSpPr"))
                };
                let mut el = f.origin.get().cloned().unwrap_or_else(new);
                el.child_or_insert(ns::P, "grpSpPr").place(list, SP_PR);
                f.origin = Origin::new(el);
            }
            return Some(());
        }
        change_props(f, &mut |props| put(props));
        if let Some(ink) = ink {
            set_style_ink(f, ink);
        }
        Some(())
    }

    /// The theme color that text in a shape style's own should have over a fill, if that can be told: not over a
    /// picture.
    fn ink_over(&self, fill: &FillLook) -> Option<&'static str> {
        let active = self.sel.active;
        let rgb = |hex: &str| Rgb::parse(hex.trim_start_matches('#').get(..6)?);
        let color = match fill {
            FillLook::None => return Some(self.ink_on(active, &self.background_color(active)?)),
            FillLook::Color { hex } => rgb(hex)?,
            FillLook::Gradient(g) => {
                let colors: Vec<Rgb> = g.stops.iter().filter_map(|s| rgb(&s.1)).collect();
                let n = colors.len().max(1) as u32;
                let mean = |of: fn(&Rgb) -> u8| (colors.iter().map(|c| of(c) as u32).sum::<u32>() / n) as u8;
                Rgb(mean(|c| c.0), mean(|c| c.1), mean(|c| c.2))
            }
            FillLook::Pattern { back, .. } => rgb(back)?,
            FillLook::Picture(_) => return None,
        };
        Some(self.ink_on(active, &Color::rgb(color)))
    }

    /// Adds a picture to fill something with, and gives its media id.
    pub fn add_picture(&mut self, bytes: impl Into<std::sync::Arc<[u8]>>, content_type: &str) -> String {
        self.add_media(content_type, bytes)
    }

    /// The selected shapes' fill: a color (`rrggbb`), or none.
    pub fn set_fill(&mut self, hex: Option<&str>) {
        let fill = hex.map_or(FillLook::None, |h| FillLook::Color { hex: format!("#{}", h.trim_start_matches('#')) });
        self.set_looks(&LooksPatch { fill: Some(fill), ..Default::default() });
    }

    /// The selected shapes' outline: a color and a width in points (0 for none).
    pub fn set_line(&mut self, hex: Option<&str>, width_pt: Option<f64>) {
        let drawn = self.selected_looks().line.is_some_and(|l| l.fill != FillLook::None);
        let mut patch = serde_json::Map::new();
        let color = hex.or_else(|| (!drawn && width_pt.is_some_and(|w| w > 0.0)).then_some("000000"));
        if let Some(hex) = color {
            patch.insert("fill".into(), serde_json::json!({ "kind": "color", "hex": format!("#{}", hex.trim_start_matches('#')) }));
        }
        match width_pt {
            Some(w) if w <= 0.0 => _ = patch.insert("fill".into(), serde_json::json!({ "kind": "none" })),
            Some(w) => _ = patch.insert("width".into(), w.into()),
            None => {}
        }
        self.set_looks(&LooksPatch { line: Some(patch.into()), ..Default::default() });
    }
}

/// What a group's children with its fill (`a:grpFill`) are filled with, if any are.
pub(super) fn group_fill(group: &Frame, child: &Frame) -> Option<Frame> {
    let is = |fill: &Option<office_core::drawing::Fill>| matches!(fill, Some(office_core::drawing::Fill::Other { xml }) if xml.local.as_str() == "grpFill");
    is(&child.shape.fill).then(|| Frame { shape: ShapeProps { fill: group.shape.fill.clone(), ..child.shape.clone() }, ..child.clone() })
}
