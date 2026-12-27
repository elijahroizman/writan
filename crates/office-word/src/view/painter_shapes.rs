//! What the format painter does with drawings: a shape's fill, line and effects on others, and a picture's
//! line and effects. The version of a shape for older Words changes with it.

use office_core::drawing::Color;
use office_core::model::{Inline, Origin};
use office_core::xml::{ns, Element};
use office_engine::edit;
use office_engine::painter::ShapeLook;
use office_engine::pos;

use super::drawing_edit::{at, at_mut, places_in};
use super::{drawings, on_demand, vml, StoryId, WordView};

/// The children of a shape (`wps:wsp`) and of a picture (`pic:pic`), in schema order.
const SHAPE: &[&[&str]] =
    &[&["cNvPr", "nvPicPr"], &["cNvSpPr", "cNvCnPr", "blipFill"], &["spPr"], &["style"], &["extLst"], &["txbx", "linkedTxbx"], &["bodyPr"]];

/// Whether only an outline and effects make sense for a shape: a line's, or a picture's.
fn outline_only(el: &Element) -> bool {
    el.local == "pic" || el.child_local("cNvCnPr").is_some()
}

/// What's in a drawing (`wp:anchor`, `wp:inline`).
fn content(drawing: &Element) -> Option<&Element> {
    drawing.path(ns::A, &["graphic", "graphicData"])?.elements().next()
}

/// The first shape or picture in a drawing's content that has a look to copy.
fn first(el: &Element) -> Option<ShapeLook> {
    match el.local.as_str() {
        "wsp" | "pic" if el.child_local("wordArt").is_none() => ShapeLook::of(el, outline_only(el)),
        "wgp" | "grpSp" | "wpc" => el.elements().find_map(first),
        _ => None,
    }
}

/// Every shape and picture in a drawing.
fn each(el: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    match el.local.as_str() {
        "wsp" | "pic" => f(el),
        "anchor" | "inline" | "graphic" | "graphicData" | "wgp" | "grpSp" | "wpc" => el.elements_mut().for_each(|e| each(e, f)),
        _ => {}
    }
}

impl WordView {
    /// The look of the selected drawing, or picture in the text, and the part it's in, whose pictures its
    /// fill can name.
    pub(super) fn copy_shape(&self) -> Option<(ShapeLook, Option<String>)> {
        let part = drawings::story_part(&self.doc, self.story);
        if let Some((.., img)) = self.selected_image() {
            // One put in here has no markup of its own until it's saved, and no look to speak of.
            let props = img.origin.get().and_then(|o| o.descendant(ns::PIC, "spPr")).cloned();
            let pic = Element::new(ns::PIC, "pic").with_child(props.unwrap_or_else(|| Element::new(ns::PIC, "spPr")));
            return Some((first(&pic)?, part));
        }
        let id = self.selected_drawing()?;
        let Inline::Raw { xml } = pos::para(self.blocks(self.story), &id.path)?.content.get(id.inline)? else { return None };
        let place = places_in(xml).into_iter().nth(id.nth)?;
        let el = at(xml, &place.at)?;
        let look = match el.in_ns(ns::WP) {
            true => first(content(el)?),
            false => first(&on_demand::old_shape(el, at(xml, &place.at[..place.at.len() - 1])?)),
        };
        Some((look?, part))
    }

    /// Gives the selected drawing or picture a copied look. False with neither selected.
    pub(super) fn paint_shape(&mut self, look: &ShapeLook) -> bool {
        // A picture's markup has no place for a style.
        let on_picture = look.spelled_out(&self.theme());
        if self.selected_image().is_some() {
            self.change_image(&|img| {
                let mut r = img.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "r"));
                if r.descendant(ns::PIC, "spPr").is_none() {
                    // It waits there until the picture is saved, as a crop does.
                    office_core::formats::docx::object_in_mut(&mut r).push(Element::new(ns::PIC, "spPr"));
                }
                if let Some(props) = super::commands::find_mut(&mut r, ns::PIC, "spPr") {
                    let mut pic = Element::new(ns::PIC, "pic").with_child(std::mem::replace(props, Element::new(ns::PIC, "spPr")));
                    on_picture.paint(&mut pic, true, SHAPE);
                    *props = pic.child(ns::PIC, "spPr").cloned().unwrap_or_else(|| Element::new(ns::PIC, "spPr"));
                    img.origin = Origin::new(r);
                }
            });
            return true;
        }
        let Some(id) = self.selected_drawing() else { return false };
        let theme = self.theme();
        let hex = |c: &Color| c.resolve(&|n| theme.scheme_color(n)).rgb.hex();
        let root = self.blocks_mut(self.story);
        let splice = edit::change_para(root, &id.path, |p| {
            let Some(Inline::Raw { xml }) = p.content.get_mut(id.inline) else { return };
            let Some(place) = places_in(xml).into_iter().nth(id.nth) else { return };
            for path in [Some(place.at), place.twin].into_iter().flatten() {
                match at_mut(xml, &path) {
                    Some(el) if el.in_ns(ns::WP) => each(el, &mut |shape| {
                        let look = if shape.local == "pic" { &on_picture } else { look };
                        let outline = outline_only(shape);
                        look.paint(shape, outline, SHAPE);
                    }),
                    Some(el) => vml::paint(el, look, &hex),
                    None => {}
                }
            }
        });
        if let Some(s) = splice {
            self.record(vec![s], None, None);
        }
        true
    }

    /// Whether pictures a copied look names are in the part being edited.
    pub(super) fn same_part(&self, part: Option<&str>) -> bool {
        part.is_some() && drawings::story_part(&self.doc, self.story).as_deref() == part && !matches!(self.story, StoryId::Box(_))
    }
}
