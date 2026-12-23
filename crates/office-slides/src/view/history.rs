//! One slide's history across saved versions of the file (the app's version history keeps whole
//! files). A slide is the same slide in every version where it's in the same part
//! (`ppt/slides/slide3.xml`), which is its id here and in shared documents: saving keeps a
//! slide in its part. A new slide has no part until it's saved, unless the presentation is
//! shared.

use std::borrow::Cow;
use std::sync::Arc;

use office_core::drawing::Fill;
use office_core::formats::common::{media_ref, names_parts};
use office_core::formats::pptx::read_single_slide;
use office_core::model::{Frame, FrameContent, Origin, Slide};
use office_core::opc::Package;
use office_core::xml::ns;
use office_core::Document;
use office_engine::Fnv;

use super::commands::{for_each_origin, for_each_picture, name_fill_pictures, strip_raw_rel_attrs};
use super::SlidesView;

/// Why a slide couldn't be restored.
#[derive(Debug, PartialEq)]
pub enum RestoreError {
    /// That version hasn't got the slide.
    NotInVersion,
    /// The presentation hasn't got it any more.
    NotInDocument,
    /// It had a chart, a diagram, a video or another object kept in a part of its own, changed
    /// since.
    HasParts,
}

fn any_picture(f: &Frame, test: &impl Fn(&str) -> bool) -> bool {
    match &f.content {
        FrameContent::Picture { image } => test(&image.media),
        FrameContent::Group { frames } => frames.iter().any(|f| any_picture(f, test)),
        _ => false,
    }
}

/// Keep the original JSON byte sequence, but feed it straight to the hash. A saved slide
/// is ours to edit. A live slide only needs a copy if a picture id has to be replaced.
fn hash_slide(mut slide: Cow<'_, Slide>, media: impl Fn(&str) -> Option<Arc<[u8]>>, pkg: Option<&Package>) -> u64 {
    if slide.frames.iter().any(fills_with_picture) {
        // The same one has another name once the slide it was pasted on is saved.
        let part = slide.relationship_part().map(str::to_string);
        for f in &mut slide.to_mut().frames {
            name_fill_pictures(f, &mut |id| {
                let found = pkg.zip(part.as_deref()).and_then(|(pkg, part)| super::draw::related(pkg, part, id));
                let mut h = Fnv::default();
                h.write_bytes(&found.and_then(|id| media(&id))?);
                Some(format!("{:016x}", h.0))
            });
        }
    }
    if slide.frames.iter().any(|f| any_picture(f, &|_| true)) {
        for f in &mut slide.to_mut().frames {
            for_each_picture(f, &mut |image| {
                let mut h = Fnv::default();
                if let Some(bytes) = media(&image.media) {
                    h.write_bytes(&bytes);
                }
                image.media = format!("{:016x}", h.0);
            });
        }
    }
    let mut h = Fnv::default();
    let value = (&slide.name, slide.hidden, &slide.layout, &slide.frames);
    if serde_json::to_writer(&mut h, &value).is_err() {
        return Fnv::default().0;
    }
    h.0
}

/// Whether a frame, or one in it, is filled with a picture.
fn fills_with_picture(f: &Frame) -> bool {
    matches!(&f.shape.fill, Some(Fill::Other { xml }) if xml.is(ns::A, "blipFill"))
        || matches!(&f.content, FrameContent::Group { frames } if frames.iter().any(fills_with_picture))
}

/// Whether a frame is something the model keeps as markup that names other parts.
fn names_other_parts(f: &Frame) -> bool {
    match &f.content {
        FrameContent::Raw { xml, .. } => names_parts(xml),
        FrameContent::Group { frames } => frames.iter().any(names_other_parts),
        _ => false,
    }
}

impl SlidesView {
    /// The slide with id `part`, by index.
    pub fn slide_index(&self, part: &str) -> Option<usize> {
        self.slides().iter().enumerate().position(|(i, slide)| match slide.part.as_deref() {
            Some(id) => id == part,
            None => self.slide_id(i).as_deref() == Some(part),
        })
    }

    /// What slide `part` shows, as a number: equal for slides that look the same. Pictures count
    /// by their bytes, which saving can move.
    pub fn slide_hash(&self, part: &str) -> Option<u64> {
        let slide = &self.slides()[self.slide_index(part)?];
        Some(hash_slide(Cow::Borrowed(slide), |id| self.media(id), self.doc.package.as_ref()))
    }

    /// The frames already compare equal, so each picture has the same id in both documents.
    fn same_pictures(&self, frame: &Frame, other: &Document) -> bool {
        !any_picture(frame, &|id| self.media(id) != other.media_bytes(id).ok())
    }

    /// Puts slide `part` back as it is in the PowerPoint file `version`, leaving the other slides
    /// as they are. It's one change, which undo takes back. Returns whether anything changed.
    pub fn restore_slide(&mut self, version: &[u8], part: &str) -> Result<bool, RestoreError> {
        let (mut old, media) =
            read_single_slide(version, part).map_err(|_| RestoreError::NotInVersion)?.ok_or(RestoreError::NotInVersion)?;
        let index = self.slide_index(part).ok_or(RestoreError::NotInDocument)?;
        for f in &mut old.frames {
            // A frame as it is now keeps its markup, if its pictures are the same pictures too.
            if let Some(same) = self.slides()[index].frames.iter().find(|c| c.id == f.id && *c == f && self.same_pictures(c, &media)) {
                *f = same.clone();
                continue;
            }
            if names_other_parts(f) {
                return Err(RestoreError::HasParts);
            }
            // Markup that points into the version's file can't come; the model is written anew.
            for_each_origin(f, &mut |o: &mut Origin| {
                if let Some(mut el) = o.get().filter(|el| names_parts(el)).cloned() {
                    // All that does so in a shape with an equation is the old picture of it.
                    el.remove_children(ns::MC, "AlternateContent");
                    *o = if names_parts(&el) { Origin::default() } else { Origin::new(el) };
                }
            });
            strip_raw_rel_attrs(f);
            let mut missing = false;
            for_each_picture(f, &mut |image| {
                let there = media.media_bytes(&image.media).ok();
                // Only a picture the presentation lists can be written; a part left in the
                // package by a deleted picture can't.
                if there.is_some() && self.doc.media_bytes(&image.media).ok() == there {
                    return;
                }
                match (there, media.media(&image.media)) {
                    (Some(bytes), Some(item)) => image.media = self.add_media(&item.content_type, bytes),
                    _ => missing = true,
                }
            });
            // The pictures shapes are filled with, which the version's own relationships name.
            name_fill_pictures(f, &mut |id| {
                let pkg = media.package.as_ref()?;
                let id = super::draw::related(pkg, part, id)?;
                let there = pkg.part_arc(&id).ok()?;
                let same = self.media(&id).is_some_and(|now| now == there);
                Some(media_ref(&if same { id } else { self.add_media(pkg.content_type(&id)?, there) }))
            });
            if missing {
                return Err(RestoreError::HasParts);
            }
        }
        let now = &self.slides()[index];
        let after = Slide {
            frames: old.frames,
            name: old.name,
            hidden: old.hidden,
            layout: old.layout.filter(|l| self.doc.package.as_ref().is_some_and(|p| p.has(l))).or_else(|| now.layout.clone()),
            part: now.part.clone(),
            relationship_source: now.relationship_source.clone(),
            origin: now.origin.clone(),
            read_as: now.read_as,
        };
        if &after == now {
            return Ok(false);
        }
        if self.sel.active == index {
            self.end_edit();
            self.sel.frames.clear();
        }
        self.change_slide(index, None, |s| *s = after);
        // Its boxes are the sizes they were then.
        self.to_fit.clear();
        Ok(true)
    }
}

/// `slide_hash` for slide `part` of the PowerPoint file `bytes`, or `None` if it hasn't got it.
pub fn slide_state(bytes: &[u8], part: &str) -> office_core::Result<Option<u64>> {
    Ok(read_single_slide(bytes, part)?
        .map(|(slide, media)| hash_slide(Cow::Owned(slide), |id| media.media_bytes(id).ok(), media.package.as_ref())))
}

#[cfg(test)]
mod tests {
    use office_core::drawing::Xfrm;
    use office_core::model::{Body, Document, Paragraph};
    use office_core::units::Emu;
    use office_core::{Compiler, Kind};
    use office_engine::measure::FixedMeasurer;

    use super::*;
    use crate::Decks;

    // A red 1x1 PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
        0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
        0xAE, 0x42, 0x60, 0x82,
    ];

    /// A deck of one text box per slide.
    fn deck(texts: &[&str]) -> Vec<u8> {
        let mut doc = Document::new(Kind::Slides);
        let box_at = Xfrm {
            x: Emu::from_inches(1.0),
            y: Emu::from_inches(1.0),
            width: Emu::from_inches(6.0),
            height: Emu::from_inches(1.0),
            ..Default::default()
        };
        let slides = texts
            .iter()
            .map(|t| Slide { frames: vec![Frame::text_box(2, box_at.clone(), vec![Paragraph::text(*t)])], ..Default::default() })
            .collect();
        doc.body = Body::Slides { size: Default::default(), slides };
        Compiler::new().with_layer(Decks).write(&doc, Kind::Slides).unwrap()
    }

    /// Types `text` at the end of frame 2 on slide `index`.
    fn type_into(v: &mut SlidesView, index: usize, text: &str) {
        let mut host = FixedMeasurer::default();
        v.set_active(index);
        assert!(v.begin_edit(&mut host, 2, None));
        v.move_caret(&mut host, "docEnd", false);
        v.insert_text(text);
        v.end_edit();
    }

    // The original history format hashed a JSON string after replacing each media path.
    fn original_hash(view: &SlidesView, slide: &Slide) -> u64 {
        let mut frames = slide.frames.clone();
        for frame in &mut frames {
            for_each_picture(frame, &mut |image| {
                let mut h = Fnv::default();
                h.write_bytes(&view.media(&image.media).unwrap_or_default());
                image.media = format!("{:016x}", h.0);
            });
        }
        let mut h = Fnv::default();
        h.write_bytes(serde_json::to_string(&(&slide.name, slide.hidden, &slide.layout, frames)).unwrap().as_bytes());
        h.0
    }

    fn check_version(bytes: &[u8]) {
        let mut full = SlidesView::open(bytes).unwrap();
        assert!(!full.slides().is_empty());
        for index in 0..full.slides().len() {
            let part = full.slide_id(index).unwrap();
            let expected = &full.slides()[index];
            let (slide, media) = read_single_slide(bytes, &part).unwrap().unwrap();
            assert_eq!(&slide, expected);
            // Equality ignores both the original markup and the fingerprint.
            let origins = |s: &Slide| office_core::model::wire::collect(|| serde_json::to_vec(s).unwrap()).1;
            assert_eq!(origins(&slide), origins(expected));
            assert_eq!(slide.untouched(), expected.untouched());
            for item in &media.media {
                assert_eq!(media.media_bytes(&item.id).unwrap(), full.media(&item.id).unwrap());
                assert_eq!(item.content_type, full.media_type(&item.id).unwrap());
            }
            let hash = Some(original_hash(&full, expected));
            assert_eq!(full.slide_hash(&part), hash);
            assert_eq!(slide_state(bytes, &part).unwrap(), hash);
            assert_eq!(full.restore_slide(bytes, &part), Ok(false));
            full.toggle_hidden(&[index]);
            assert_ne!(full.slide_hash(&part), hash);
            assert_eq!(full.restore_slide(bytes, &part), Ok(true));
            assert_eq!(full.slide_hash(&part), hash);
        }
    }

    #[test]
    fn history_matches_the_full_reader_on_saved_presentations() {
        for bytes in [
            &include_bytes!("../../../office-core/src/formats/test_data/merged.pptx")[..],
            include_bytes!("../../../office-core/src/formats/test_data/poi-SmartArt.pptx"),
            include_bytes!("../../../office-core/src/formats/test_data/poi-SmartArt-srgb-valid.pptx"),
            include_bytes!("../../../office-core/src/formats/test_data/tidewell-crop-order.pptx"),
            include_bytes!("../../assets/themes/Meridian.pptx"),
        ] {
            check_version(bytes);
        }
    }

    #[test]
    fn restored_placeholders_inherit_the_saved_layout() {
        let bytes = include_bytes!("../../assets/themes/Meridian.pptx");
        let mut view = SlidesView::open(bytes).unwrap();
        let slide = &view.slides()[0];
        let part = view.slide_id(0).unwrap();
        let layout = slide.layout.clone().unwrap();
        let placeholder = slide.frames.iter().position(|f| f.placeholder.is_some()).unwrap();
        let resolved = crate::resolve(&view.doc, slide, &slide.frames[placeholder]);
        assert!(resolved.xfrm.is_some());
        view.slides_mut()[0].layout = None;
        assert_eq!(view.restore_slide(bytes, &part), Ok(true));
        let restored = &view.slides()[0];
        assert_eq!(restored.layout.as_ref(), Some(&layout));
        assert_eq!(crate::resolve(&view.doc, restored, &restored.frames[placeholder]), resolved);
    }

    #[test]
    fn a_hidden_named_slide_restores_its_grouped_picture_and_table() {
        let mut v = SlidesView::open(&deck(&["First", "Second"])).unwrap();
        v.set_active(1);
        let picture = v.insert_image(PNG, "image/png", 10.0, 10.0, "Dot");
        v.select_frames(vec![2, picture]);
        v.group(&mut FixedMeasurer::default());
        v.insert_table(2, 3);
        v.toggle_hidden(&[1]);
        v.slides_mut()[1].name = Some("Hidden".into());
        let version = v.save().unwrap();
        check_version(&version);
        let part = v.slide_id(1).unwrap();
        let mut current = SlidesView::open(&deck(&["Updated", "Changed"])).unwrap();
        let other = current.slide_hash(&current.slide_id(0).unwrap());
        assert_eq!(current.restore_slide(&version, &part), Ok(true));
        let slide = &current.slides()[1];
        assert!(slide.hidden);
        assert_eq!(slide.name.as_deref(), Some("Hidden"));
        assert!(slide.frames.iter().any(|f| matches!(f.content, FrameContent::Table { .. })));
        assert!(slide
            .frames
            .iter()
            .any(|f| matches!(f.content, FrameContent::Group { .. }) && any_picture(f, &|id| current.media(id).as_deref() == Some(PNG))));
        assert_eq!(current.slide_hash(&part), slide_state(&version, &part).unwrap());
        assert_eq!(current.slide_hash(&current.slide_id(0).unwrap()), other);
    }

    #[test]
    fn only_listed_slides_are_read_and_only_when_requested() {
        let bytes = deck(&["First", "Second"]);
        let mut view = SlidesView::open(&bytes).unwrap();
        let first = view.slide_id(0).unwrap();
        let second = view.slide_id(1).unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        pkg.replace(&first, b"<broken".to_vec()).unwrap();
        let broken = pkg.to_bytes().unwrap();
        assert!(SlidesView::open(&broken).is_err());
        assert!(slide_state(&broken, &first).is_err());
        assert_eq!(slide_state(&broken, &second).unwrap(), view.slide_hash(&second));
        type_into(&mut view, 1, " changed");
        assert_eq!(view.restore_slide(&broken, &second), Ok(true));
        assert_eq!(view.slide_hash(&second), slide_state(&bytes, &second).unwrap());

        // Keep the broken part and its relationship, but remove the presentation's slide list.
        let main = pkg.main_part().unwrap();
        let mut pres = pkg.xml(&main).unwrap();
        pres.root.remove_children(office_core::xml::ns::P, "sldIdLst");
        pkg.replace(&main, pres.to_bytes()).unwrap();
        let empty = pkg.to_bytes().unwrap();
        assert_eq!(slide_state(&empty, &first).unwrap(), None);
        assert_eq!(view.restore_slide(&empty, &first), Err(RestoreError::NotInVersion));
        view.delete_slides(&[0]);
        assert_eq!(view.restore_slide(&bytes, &first), Err(RestoreError::NotInDocument));
    }

    #[test]
    fn a_changed_chart_still_cannot_be_restored_across_packages() {
        use office_core::xml::ns;

        let bytes = deck(&["Chart"]);
        let mut view = SlidesView::open(&bytes).unwrap();
        let part = view.slide_id(0).unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let chart = "ppt/charts/chart1.xml";
        pkg.put(
            chart,
            format!(r#"<c:chartSpace xmlns:c="{}"><c:chart/></c:chartSpace>"#, ns::C).into_bytes(),
            office_core::formats::xlsx::chart::CHART_TYPE,
        );
        let rid = pkg.relate(&part, "chart", chart).unwrap();
        let mut slide = pkg.xml(&part).unwrap();
        let tree = slide.root.child_mut(ns::P, "cSld").unwrap().child_mut(ns::P, "spTree").unwrap();
        tree.push(office_core::xml::parse_element(&format!(
            r#"<p:graphicFrame xmlns:p="{}" xmlns:a="{}" xmlns:c="{}" xmlns:r="{}"><a:graphic><a:graphicData uri="{}"><c:chart r:id="{rid}"/></a:graphicData></a:graphic></p:graphicFrame>"#,
            ns::P, ns::A, ns::C, ns::R, ns::C
        )).unwrap());
        pkg.replace(&part, slide.to_bytes()).unwrap();
        let version = pkg.to_bytes().unwrap();
        check_version(&version);
        let before = view.slide_hash(&part);
        assert_eq!(view.restore_slide(&version, &part), Err(RestoreError::HasParts));
        assert_eq!(view.slide_hash(&part), before);
    }

    #[test]
    fn a_slide_is_followed_across_saves_and_restored_alone() {
        let first = deck(&["One", "Two"]);
        let mut v = SlidesView::open(&first).unwrap();
        let part = v.slide_id(1).unwrap();
        let other = v.slide_id(0).unwrap();
        assert_eq!(v.slide_hash(&part), slide_state(&first, &part).unwrap(), "reading a slide back hashes it the same");
        type_into(&mut v, 0, " later");
        type_into(&mut v, 1, " later");
        let second = v.save().unwrap();
        assert_eq!(v.slide_hash(&part), slide_state(&second, &part).unwrap());
        assert_ne!(slide_state(&first, &part).unwrap(), slide_state(&second, &part).unwrap());
        let other_now = v.slide_hash(&other);
        assert_eq!(v.restore_slide(&first, &part), Ok(true));
        assert_eq!(v.slide_hash(&part), slide_state(&first, &part).unwrap());
        assert_eq!(v.slide_hash(&other), other_now, "the other slide stays as it is");
        assert!(v.undo());
        assert_eq!(v.slide_hash(&part), slide_state(&second, &part).unwrap());
        assert_eq!(v.restore_slide(&second, &part), Ok(false));
        assert_eq!(v.restore_slide(&first, "ppt/slides/slide99.xml"), Err(RestoreError::NotInVersion));
    }

    #[test]
    fn a_deleted_picture_comes_back_with_its_bytes() {
        let mut v = SlidesView::open(&deck(&["One"])).unwrap();
        v.set_active(0);
        v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "Dot");
        let with_picture = v.save().unwrap();
        let mut v = SlidesView::open(&with_picture).unwrap();
        let part = v.slide_id(0).unwrap();
        v.set_active(0);
        let picture = v.slides()[0].frames.iter().find(|f| matches!(f.content, FrameContent::Picture { .. })).unwrap().id;
        v.select_frames(vec![picture]);
        v.delete_frames();
        let without = v.save().unwrap();
        let mut v = SlidesView::open(&without).unwrap();
        assert_eq!(v.restore_slide(&with_picture, &part), Ok(true));
        assert_eq!(v.slide_hash(&part), slide_state(&with_picture, &part).unwrap());
        let saved = SlidesView::open(&v.save().unwrap()).unwrap();
        let image = saved.slides()[0]
            .frames
            .iter()
            .find_map(|f| if let FrameContent::Picture { image } = &f.content { Some(image.media.clone()) } else { None })
            .unwrap();
        assert_eq!(saved.media(&image).as_deref(), Some(PNG));
    }

    #[test]
    fn a_picture_changed_under_the_same_name_is_restored() {
        let mut v = SlidesView::open(&deck(&["One"])).unwrap();
        v.set_active(0);
        v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "Dot");
        let first = v.save().unwrap();
        let part = SlidesView::open(&first).unwrap().slide_id(0).unwrap();
        // Another app puts other bytes in the same picture part.
        let mut pkg = office_core::opc::Package::read(&first).unwrap();
        let media = pkg.part_names().find(|p| p.starts_with("ppt/media/")).unwrap().to_string();
        let mut other = PNG.to_vec();
        let at = other.len() - 20;
        other[at] ^= 0x55;
        pkg.replace(&media, other).unwrap();
        let second = pkg.to_bytes().unwrap();
        check_version(&first);
        check_version(&second);
        assert_ne!(slide_state(&first, &part).unwrap(), slide_state(&second, &part).unwrap());
        let mut v = SlidesView::open(&second).unwrap();
        assert_eq!(v.restore_slide(&first, &part), Ok(true));
        assert_eq!(v.slide_hash(&part), slide_state(&first, &part).unwrap());
    }

    #[test]
    fn a_new_slide_never_takes_the_part_of_one_deleted_in_the_same_save() {
        let first = deck(&["One", "Two"]);
        let mut v = SlidesView::open(&first).unwrap();
        let deleted = v.slide_id(0).unwrap();
        v.delete_slides(&[0]);
        v.add_slide(0, None);
        let saved = SlidesView::open(&v.save().unwrap()).unwrap();
        let parts: Vec<_> = (0..saved.slides().len()).map(|i| saved.slide_id(i).unwrap()).collect();
        assert_eq!(parts.len(), 2);
        assert!(!parts.contains(&deleted), "{parts:?}");
    }
}
