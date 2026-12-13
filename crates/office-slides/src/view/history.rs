//! One slide's history across saved versions of the file (the app's version history keeps whole
//! files). A slide is the same slide in every version where it's in the same part
//! (`ppt/slides/slide3.xml`), which is its id here and in shared documents: saving keeps a
//! slide in its part. A new slide has no part until it's saved.

use office_core::formats::common::names_parts;
use office_core::model::{Frame, FrameContent, Origin, Slide};

use super::commands::{for_each_origin, for_each_picture, strip_raw_rel_attrs};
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

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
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
        (0..self.slides().len()).find(|&i| self.slide_id(i).as_deref() == Some(part))
    }

    /// What slide `part` shows, as a number: equal for slides that look the same. Pictures count
    /// by their bytes, which saving can move.
    pub fn slide_hash(&self, part: &str) -> Option<u64> {
        let slide = &self.slides()[self.slide_index(part)?];
        let mut frames = slide.frames.clone();
        for f in &mut frames {
            for_each_picture(f, &mut |image| {
                let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                if let Some(bytes) = self.media(&image.media) {
                    fnv(&mut h, &bytes);
                }
                image.media = format!("{h:016x}");
            });
        }
        let json = serde_json::to_string(&(&slide.name, slide.hidden, &slide.layout, &frames)).unwrap_or_default();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        fnv(&mut h, json.as_bytes());
        Some(h)
    }

    /// Whether frame `here` shows the same picture bytes as frame `there` of `other`: a picture
    /// can change under the same name.
    fn same_pictures(&self, here: &Frame, other: &SlidesView, there: &Frame) -> bool {
        let (mut a, mut b) = (here.clone(), there.clone());
        let mut mine = Vec::new();
        let mut theirs = Vec::new();
        for_each_picture(&mut a, &mut |image| mine.push(self.media(&image.media)));
        for_each_picture(&mut b, &mut |image| theirs.push(other.media(&image.media)));
        mine == theirs
    }

    /// Puts slide `part` back as it is in the PowerPoint file `version`, leaving the other slides
    /// as they are. It's one change, which undo takes back. Returns whether anything changed.
    pub fn restore_slide(&mut self, version: &[u8], part: &str) -> Result<bool, RestoreError> {
        let old_view = SlidesView::open(version).map_err(|_| RestoreError::NotInVersion)?;
        let old: Slide = old_view.slide_index(part).map(|i| old_view.slides()[i].clone()).ok_or(RestoreError::NotInVersion)?;
        let index = self.slide_index(part).ok_or(RestoreError::NotInDocument)?;
        let now = self.slides()[index].clone();
        let mut frames = Vec::with_capacity(old.frames.len());
        for f in &old.frames {
            // A frame as it is now keeps its markup, if its pictures are the same pictures too.
            if let Some(same) = now.frames.iter().find(|c| c.id == f.id && *c == f && self.same_pictures(c, &old_view, f)) {
                frames.push(same.clone());
                continue;
            }
            if names_other_parts(f) {
                return Err(RestoreError::HasParts);
            }
            let mut f = f.clone();
            // Markup that points into the version's file can't come; the model is written anew.
            for_each_origin(&mut f, &mut |o: &mut Origin| {
                if o.get().is_some_and(names_parts) {
                    *o = Origin::default();
                }
            });
            strip_raw_rel_attrs(&mut f);
            let mut missing = false;
            for_each_picture(&mut f, &mut |image| {
                let there = old_view.media(&image.media);
                // Only a picture the presentation lists can be written; a part left in the
                // package by a deleted picture can't.
                if there.is_some() && self.doc.media_bytes(&image.media).ok() == there {
                    return;
                }
                match (there, old_view.media_type(&image.media)) {
                    (Some(bytes), Some(kind)) => image.media = self.add_media(&kind, bytes),
                    _ => missing = true,
                }
            });
            if missing {
                return Err(RestoreError::HasParts);
            }
            frames.push(f);
        }
        let layout = old.layout.clone().filter(|l| self.doc.package.as_ref().is_some_and(|p| p.has(l))).or(now.layout.clone());
        let mut after = now.clone();
        after.frames = frames;
        after.name = old.name.clone();
        after.hidden = old.hidden;
        after.layout = layout;
        if after == now {
            return Ok(false);
        }
        if self.sel.active == index {
            self.end_edit();
            self.sel.frames.clear();
        }
        self.change_slide(index, None, |s| *s = after);
        Ok(true)
    }
}

/// `slide_hash` for slide `part` of the PowerPoint file `bytes`, or `None` if it hasn't got it.
pub fn slide_state(bytes: &[u8], part: &str) -> office_core::Result<Option<u64>> {
    Ok(SlidesView::open(bytes)?.slide_hash(part))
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
