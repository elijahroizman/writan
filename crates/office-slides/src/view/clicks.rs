//! What a click on something does in a slideshow, besides opening a link: it goes to another slide, as PowerPoint's
//! action settings have it.

use office_core::formats::common::{rel_attr, slide_ref, SLIDE_JUMP};
use office_core::model::{Frame, FrameContent, Inline, Origin, Paragraph, Slide};
use office_core::opc::Package;
use office_core::xml::{ns, Element, Node};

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
    place_of(pkg, part, click_of(f).filter(|_| f.link.is_none())?)
}

/// Where a click's markup goes in a slideshow, as [`jump_of`] says it.
fn place_of(pkg: Option<&Package>, part: Option<&str>, click: &Element) -> Option<String> {
    let action = click.attr("action")?;
    if action.eq_ignore_ascii_case(SLIDE_JUMP) {
        return named(pkg, part, rel_attr(click, "id")?);
    }
    action.strip_prefix(SHOW_JUMP).map(str::to_string)
}

/// Where a click on the text at `offset` goes in a slideshow: an address, or `jump:` and a place as [`jump_of`] says it.
pub(super) fn link_at(pkg: Option<&Package>, part: Option<&str>, p: &Paragraph, offset: u32) -> Option<String> {
    let (i, _) = office_engine::text::inline_at(p, offset)?;
    let Inline::Text(r) = &p.content[i] else { return None };
    if let Some(link) = &r.link {
        return link.url.clone();
    }
    let click = r.origin.get()?.path(ns::A, &["rPr", "hlinkClick"])?;
    place_of(pkg, part, click).map(|to| format!("jump:{to}"))
}

/// The slide a jump's `r:id` names, as [`slide_ref`] does.
pub(super) fn named(pkg: Option<&Package>, part: Option<&str>, id: &str) -> Option<String> {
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
    if !el.elements().any(|e| e.local.starts_with("nv")) {
        // A picture put in this session, which has none yet.
        let locks = Element::new(ns::A, "picLocks").with_attr("", "noChangeAspect", "1");
        let nv = Element::new(ns::P, "nvPicPr").with_child(Element::new(ns::P, "cNvPr"));
        let nv = nv.with_child(Element::new(ns::P, "cNvPicPr").with_child(locks)).with_child(Element::new(ns::P, "nvPr"));
        el.children.insert(0, Node::Element(nv));
    }
    let Some(c) = el.elements_mut().find(|e| e.local.starts_with("nv")).map(|nv| nv.child_or_insert(ns::P, "cNvPr")) else { return };
    c.clear(ns::A, &["hlinkClick"]);
    if let Some(click) = click {
        c.place(click, &[&["hlinkClick"], &["hlinkHover"], &["extLst"]]);
    }
}

/// Takes away what a click does in a frame's markup, for one that was given a link or lost it: all of it without a link,
/// and with one, what isn't a link too.
pub(super) fn drop_action(f: &mut Frame) {
    if !click_of(f).is_some_and(|c| f.link.is_none() || c.attr("action").is_some()) {
        return;
    }
    if let Some(mut el) = f.origin.get().cloned() {
        put_click(&mut el, None);
        f.origin = Origin::new(el);
    }
}

/// Where a click on each of these frames, and the ones in them, goes.
pub(super) fn jumps(pkg: Option<&Package>, part: Option<&str>, frames: &[Frame]) -> Vec<Option<String>> {
    let mut out = Vec::new();
    for f in frames {
        out.push(jump_of(pkg, part, f));
        if let FrameContent::Group { frames } = &f.content {
            out.extend(jumps(pkg, part, frames));
        }
    }
    out
}

/// Has every jump to a slide in a frame say which one it is, and not by a relationship of the slide it's on, so it
/// means the same on another slide. `keep` says whether to keep one, by the name it has.
pub(super) fn name_jumps(f: &mut Frame, name: &dyn Fn(&str) -> Option<String>) {
    for_each_origin(f, &mut |o| {
        if let Some(el) = o.get().filter(|el| jumps_to_slide(el)) {
            let mut el = el.clone();
            name_jumps_in(&mut el, name);
            *o = Origin::new(el);
        }
    });
}

/// [`name_jumps`] for the jumps in a piece of markup.
pub(super) fn name_jumps_in(el: &mut Element, name: &dyn Fn(&str) -> Option<String>) {
    el.children.retain_mut(|n| {
        let Node::Element(e) = n else { return true };
        let jumps = matches!(e.local.as_str(), "hlinkClick" | "hlinkMouseOver" | "hlinkHover")
            && e.attr("action").is_some_and(|a| a.eq_ignore_ascii_case(SLIDE_JUMP));
        if !jumps {
            name_jumps_in(e, name);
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
        // A layout's or master's can't go to a slide: it would be left with nowhere to go once that's deleted.
        let to = slide.is_none_or(|i| i < self.slides().len() && self.sel.active < super::DESIGNS);
        if place.is_some_and(|p| !PLACES.contains(&p)) || !to {
            return false;
        }
        if self.frame(id).and_then(shape_markup).is_none() {
            return false;
        }
        self.begin_group();
        let mut click = place.map(show_jump);
        if let Some(i) = slide {
            // A new slide has no name yet, and saving would give it one too late. Two people naming one at once come to
            // the same.
            if self.slides()[i].part.is_none() {
                let part = crate::free_part_in(&self.doc, &[], self.notes_part_seed(i).as_deref());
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
    use office_engine::display::Item;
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
    fn a_new_pictures_click_is_saved_and_the_picture_whole() {
        for cropped in [false, true] {
            let mut v = SlidesView::open(&deck(&[&["One"], &["Two"]])).unwrap();
            let id = v.insert_image(vec![0x89, 0x50, 0x4E, 0x47, 1], "image/png", 10.0, 10.0, "Picture");
            assert!(v.set_jump(id, None, Some(1)));
            if cropped {
                v.crop_picture(id, [0.0, 0.0, 0.5, 0.0], super::super::Boxed { w: 5.0, h: 10.0, ..Default::default() });
            }
            let bytes = v.save().unwrap();
            let xml = slide_xml(&bytes, 0);
            let parts = ["<a:picLocks noChangeAspect=\"1\"/>", "<a:stretch><a:fillRect/></a:stretch>", "ppaction://hlinksldjump"];
            assert!(parts.iter().all(|p| xml.contains(p)) && xml.contains("r=\"50000\"") == cropped, "{xml}");
            let mut back = SlidesView::open(&bytes).unwrap();
            assert!(jump(&mut back, 0, id).unwrap().starts_with("slide:"));
        }
    }

    #[test]
    fn linked_words_say_where_they_go() {
        fn links(items: &[Item], out: &mut Vec<(String, String)>) {
            for i in items {
                match i {
                    Item::Text { text, link: Some(to), .. } => out.push((text.clone(), to.clone())),
                    Item::Group { items, .. } => links(items, out),
                    _ => {}
                }
            }
        }
        let bytes = deck(&[&["Go on, end, web"], &["Two"]]);
        let mut pkg = Package::read(&bytes).unwrap();
        let part = "ppt/slides/slide1.xml";
        let second = pkg.relate(part, "slide", "ppt/slides/slide2.xml").unwrap();
        let web = pkg.relate_external(part, "hyperlink", "https://example.com/").unwrap();
        let run = |text: &str, id: &str, action: &str| {
            format!(
                r#"<a:r><a:rPr><a:hlinkClick xmlns:r="{}" r:id="{id}"{action}/></a:rPr><a:t>{text}</a:t></a:r><a:r><a:t>, </a:t></a:r>"#,
                ns::R
            )
        };
        let text = [
            run("Go on", &second, r#" action="ppaction://hlinksldjump""#),
            run("end", "", r#" action="ppaction://hlinkshowjump?jump=endshow""#),
            run("web", &web, ""),
        ]
        .concat();
        let cell = format!(r#"<a:tc><a:txBody><a:bodyPr/><a:p>{text}</a:p></a:txBody><a:tcPr/></a:tc>"#);
        let table = format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="20" name="Table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="6000000" cy="400000"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="6000000"/></a:tblGrid><a:tr h="400000">{cell}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>"#
        );
        let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
        let at = (xml.find("<a:r>").unwrap(), xml.rfind("</a:r>").unwrap() + 6);
        let xml = format!("{}{text}{}", &xml[..at.0], &xml[at.1..]).replace("</p:spTree>", &table);
        pkg.replace(part, xml.into_bytes()).unwrap();
        let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
        let mut found = Vec::new();
        links(&v.paint(&mut FixedMeasurer::default(), 0).items, &mut found);
        let to = [("Go on", "jump:slide:ppt/slides/slide2.xml"), ("end", "jump:endshow"), ("web", "https://example.com/")];
        let to: Vec<_> = to.iter().chain(&to).map(|(text, to)| (text.to_string(), to.to_string())).collect();
        assert_eq!(found, to);
    }

    #[test]
    fn a_slides_history_has_its_clicks() {
        let mut v = SlidesView::open(&deck(&[&["One"], &["Two"]])).unwrap();
        let id = v.insert_shape("actionButtonBlank", true, [false; 2]);
        assert!(v.set_jump(id, None, Some(1)));
        let version = v.save().unwrap();
        let mut v = SlidesView::open(&version).unwrap();
        let part = v.slides()[0].part.clone().unwrap();
        let was = v.slide_hash(&part);
        assert_eq!(super::super::history::slide_state(&version, &part).unwrap(), was);
        assert!(v.set_jump(id, Some("endshow"), None));
        assert_ne!(v.slide_hash(&part), was);
        assert_eq!(v.restore_slide(&version, &part), Ok(true));
        assert!(jump(&mut v, 0, id).unwrap().starts_with("slide:"));
        assert!(v.frame(id).unwrap().origin.get().unwrap().child(ns::P, "style").is_some());
        assert_eq!(v.restore_slide(&version, &part), Ok(false));
    }

    #[test]
    fn layouts_have_no_clicks_to_slides_that_can_go() {
        let mut v = super::super::tests::themed();
        v.set_active(0);
        let id = v.insert_shape("actionButtonBlank", true, [false; 2]);
        assert!(v.set_jump(id, None, Some(1)));
        let copied = v.copy_frames();
        v.set_active(super::super::DESIGNS);
        assert!(v.paste_frames(&copied));
        let id = v.selection().frames[0];
        assert_eq!(jump(&mut v, super::super::DESIGNS, id), None);
        assert!(!v.set_jump(id, None, Some(1)) && v.set_jump(id, Some("nextslide"), None));
        // One a file has goes with its slide.
        let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let slide = v.slides()[1].part.clone().unwrap();
        let layout = v.slides()[0].layout.clone().unwrap();
        let rid = pkg.relate(&layout, "slide", &slide).unwrap();
        let xml = String::from_utf8(pkg.part(&layout).unwrap().to_vec()).unwrap();
        let at = xml
            .find("</p:cNvPr>")
            .map(|i| (i, ""))
            .or_else(|| xml.rfind("<p:cNvPr ").map(|i| (i + xml[i..].find("/>").unwrap(), ">")))
            .unwrap();
        let click = format!(r#"{}<a:hlinkClick r:id="{rid}" action="ppaction://hlinksldjump"/>"#, at.1);
        let rest = if at.1.is_empty() { xml[at.0..].to_string() } else { format!("</p:cNvPr>{}", &xml[at.0 + 2..]) };
        pkg.replace(&layout, format!("{}{click}{rest}", &xml[..at.0]).into_bytes()).unwrap();
        let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
        v.delete_slides(&[1]);
        let saved = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        assert!(!String::from_utf8(saved.part(&layout).unwrap().to_vec()).unwrap().contains("hlinksldjump"));
        assert!(saved.rels(&layout).unwrap().get(&rid).is_none());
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
