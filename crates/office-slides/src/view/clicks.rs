//! What a click on something does in a slideshow, besides opening a link: it goes to another slide, as PowerPoint's
//! action settings have it.

use office_core::formats::common::{rel_attr, slide_ref, SLIDE_JUMP};
use office_core::model::{Frame, Origin, Slide};
use office_core::opc::Package;
use office_core::xml::{ns, Element};

use super::commands::for_each_origin;
use super::painter::shape_markup;
use super::{find_frame_mut, SlidesView};

const SHOW_JUMP: &str = "ppaction://hlinkshowjump?jump=";
/// Where in a show a click can go.
const PLACES: [&str; 6] = ["nextslide", "previousslide", "firstslide", "lastslide", "lastslideviewed", "endshow"];

fn click_of(f: &Frame) -> Option<&Element> {
    let nv = f.origin.get()?.elements().find(|e| e.local.starts_with("nv"))?;
    nv.child(ns::P, "cNvPr")?.child(ns::A, "hlinkClick")
}

/// Where a click on a frame goes in a slideshow: one of [`PLACES`], or a slide as [`slide_ref`] names it. A link the
/// frame was given since is in its place. `part` is the slide's.
pub(super) fn jump_of(pkg: Option<&Package>, part: Option<&str>, f: &Frame) -> Option<String> {
    let click = click_of(f).filter(|_| f.link.is_none())?;
    let action = click.attr("action")?;
    if action.eq_ignore_ascii_case(SLIDE_JUMP) {
        return named(pkg, part, rel_attr(click, "id")?);
    }
    action.strip_prefix(SHOW_JUMP).map(str::to_string)
}

/// The slide a jump's `r:id` names, as [`slide_ref`] does.
fn named(pkg: Option<&Package>, part: Option<&str>, id: &str) -> Option<String> {
    if office_core::formats::common::from_slide_ref(id).is_some() {
        return Some(id.to_string());
    }
    super::draw::related(pkg?, part?, id).map(|part| slide_ref(&part))
}

/// The markup of a click that goes to a place in the show.
pub(super) fn show_jump(to: &str) -> Element {
    Element::new(ns::A, "hlinkClick").with_attr(ns::R, "id", "").with_attr("", "action", format!("{SHOW_JUMP}{to}"))
}

/// Puts `click` in a frame's markup, or takes away what's there.
pub(super) fn put_click(el: &mut Element, click: Option<Element>) {
    let Some(c) = el.elements_mut().find(|e| e.local.starts_with("nv")).and_then(|nv| nv.child_mut(ns::P, "cNvPr")) else { return };
    c.clear(ns::A, &["hlinkClick"]);
    if let Some(click) = click {
        c.place(click, &[&["hlinkClick"], &["hlinkHover"], &["extLst"]]);
    }
}

/// Has every jump to a slide in a frame say which one it is, and not by a relationship of the slide it's on, so it
/// means the same on another slide. `keep` says whether to keep one, by the name it has.
pub(super) fn name_jumps(f: &mut Frame, name: &dyn Fn(&str) -> Option<String>) {
    fn walk(el: &mut Element, name: &dyn Fn(&str) -> Option<String>) {
        el.children.retain_mut(|n| {
            let office_core::xml::Node::Element(e) = n else { return true };
            let jumps = matches!(e.local.as_str(), "hlinkClick" | "hlinkMouseOver" | "hlinkHover")
                && e.attr("action").is_some_and(|a| a.eq_ignore_ascii_case(SLIDE_JUMP));
            if !jumps {
                walk(e, name);
                return true;
            }
            match rel_attr(e, "id").and_then(name) {
                Some(id) => {
                    e.set_attr(ns::R, "id", id);
                    true
                }
                None => false,
            }
        });
    }
    for_each_origin(f, &mut |o| {
        if let Some(el) = o.get().filter(|el| jumps_to_slide(el)) {
            let mut el = el.clone();
            walk(&mut el, name);
            *o = Origin::new(el);
        }
    });
}

pub(super) fn jumps_to_slide(el: &Element) -> bool {
    el.attr("action").is_some_and(|a| a.eq_ignore_ascii_case(SLIDE_JUMP)) || el.elements().any(jumps_to_slide)
}

impl SlidesView {
    /// [`name_jumps`] for a frame on `slide`.
    pub(super) fn name_jumps_by_slide(&self, slide: &Slide, f: &mut Frame) {
        name_jumps(f, &|id| named(self.doc.package.as_ref(), slide.relationship_part(), id));
    }

    /// Has a click on a shape, line or picture go somewhere in the show: one of [`PLACES`], or with `slide`, to that one.
    /// Neither takes away what a click did.
    pub fn set_jump(&mut self, id: u32, place: Option<&str>, slide: Option<usize>) -> bool {
        if place.is_some_and(|p| !PLACES.contains(&p)) || slide.is_some_and(|i| i >= self.slides().len()) {
            return false;
        }
        if self.frame(id).and_then(shape_markup).is_none() {
            return false;
        }
        self.begin_group();
        let mut click = place.map(show_jump);
        if let Some(i) = slide {
            // A new slide has no name yet, and saving would give it one too late.
            if self.slides()[i].part.is_none() {
                let part = crate::free_part_in(&self.doc, &[], self.new_part_seed().as_deref());
                self.change_slide(i, None, |s| s.part = Some(part));
            }
            let part = self.slides()[i].part.clone().unwrap_or_default();
            let el = Element::new(ns::A, "hlinkClick").with_attr(ns::R, "id", slide_ref(&part));
            click = Some(el.with_attr("", "action", SLIDE_JUMP));
        }
        self.change_slide(self.sel.active, None, |s| {
            let Some(f) = find_frame_mut(&mut s.frames, id) else { return };
            f.link = None;
            if let Some(mut el) = shape_markup(f) {
                put_click(&mut el, click);
                f.origin = Origin::new(el);
            }
        });
        self.end_group();
        true
    }

    /// What says a clipboard is from this deck, whose slides its jumps name.
    pub(super) fn clipboard_scope(&self) -> Option<[u8; 16]> {
        *self.chart_clipboard_scope.get_or_init(|| {
            let mut token = [0; 16];
            getrandom::fill(&mut token).ok().map(|()| token)
        })
    }
}

#[cfg(test)]
mod tests {
    use office_engine::measure::FixedMeasurer;

    use super::super::tests::{deck, slide_xml};
    use super::*;

    fn jump(v: &mut SlidesView, index: usize, id: u32) -> Option<String> {
        v.elements(&mut FixedMeasurer::default(), index).into_iter().find(|e| e.id == id.to_string()).unwrap().jump
    }

    #[test]
    fn a_click_goes_to_a_slide_wherever_it_moves() {
        let mut v = SlidesView::open(&deck(&[&["One"], &["Two"]])).unwrap();
        let id = v.insert_shape("actionButtonBlank", true, [false; 2]);
        // Also to one that hasn't been saved.
        v.add_slide(1, None);
        v.set_active(0);
        assert!(v.set_jump(id, None, Some(2)));
        assert!(!v.set_jump(id, None, Some(3)) && !v.set_jump(id, Some("nowhere"), None));
        let to = format!("slide:{}", v.slides()[2].part.clone().unwrap());
        assert_eq!(jump(&mut v, 0, id).as_deref(), Some(to.as_str()));
        v.move_slide(2, 1);
        let bytes = v.save().unwrap();
        assert!(slide_xml(&bytes, 0).contains(r#"action="ppaction://hlinksldjump"/></p:cNvPr>"#));
        assert!(!slide_xml(&bytes, 0).contains("slide:"));
        let mut back = SlidesView::open(&bytes).unwrap();
        let to = format!("slide:{}", back.slides()[1].part.clone().unwrap());
        assert_eq!(jump(&mut back, 0, id).as_deref(), Some(to.as_str()));
        // Copied to another slide, it still goes there, and it keeps its look.
        back.select_frames(vec![id]);
        let copied = back.copy_frames();
        back.set_active(2);
        assert!(back.paste_frames(&copied));
        let new = back.selection().frames[0];
        assert_eq!(jump(&mut back, 2, new).as_deref(), Some(to.as_str()));
        assert!(back.frame(new).unwrap().origin.get().unwrap().child(ns::P, "style").is_some());
        // In another deck it goes nowhere.
        let mut other = SlidesView::open(&deck(&[&["One"], &["Two"]])).unwrap();
        assert!(other.paste_frames(&copied));
        let new = other.selection().frames[0];
        assert_eq!(jump(&mut other, 0, new), None);
        // Nor does it once its slide is gone, and the file still opens.
        back.delete_slides(&[1]);
        let bytes = back.save().unwrap();
        assert!(!slide_xml(&bytes, 0).contains("hlinkClick") && !slide_xml(&bytes, 1).contains("hlinkClick"));
    }

    #[test]
    fn a_new_action_button_keeps_its_action_on_another_slide() {
        let mut v = SlidesView::open(&deck(&[&["One"], &["Two"]])).unwrap();
        v.insert_shape("actionButtonHome", true, [false; 2]);
        let copied = v.copy_frames();
        v.set_active(1);
        assert!(v.paste_frames(&copied));
        let id = v.selection().frames[0];
        assert_eq!(jump(&mut v, 1, id).as_deref(), Some("firstslide"));
        assert!(v.set_jump(id, None, None));
        assert_eq!(jump(&mut v, 1, id), None);
        assert!(v.undo());
        // A link takes its place, and taken away, leaves nothing.
        v.set_link(id, Some("https://example.com"));
        v.set_link(id, None);
        assert_eq!(jump(&mut v, 1, id), None);
        assert!(!slide_xml(&v.save().unwrap(), 1).contains("hlinkClick"));
    }
}
