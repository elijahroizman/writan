//! Shapes of another kind of document, on a slide of their own to be changed just as a slide's are.

use office_core::formats::pptx::{frame_markup, shape_frame};
use office_core::model::{Body, Document, Frame, Kind, RunProps, Slide, SlideSize};
use office_core::opc::Package;
use office_core::xml::Element;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::commands::same_origins;
use super::SlidesView;

impl SlidesView {
    /// A slide with `shapes`, back to front, which are as a slide has them
    /// ([`office_core::formats::diagram::as_slide_shape`]) and name their pictures themselves. `doc` has those
    /// pictures and the theme.
    pub fn of_shapes(doc: &Document, shapes: &[Element]) -> SlidesView {
        let mut own = Document::new(Kind::Slides);
        own.theme.clone_from(&doc.theme);
        own.package.clone_from(&doc.package);
        doc.media.iter().for_each(|m| own.push_media(m.clone()));
        let none = Package::default();
        let pkg = own.package.as_ref().unwrap_or(&none);
        let frames = shapes.iter().filter_map(|el| shape_frame(pkg, "", el)).collect();
        own.body = Body::Slides { size: SlideSize::default(), slides: vec![Slide { frames, ..Slide::default() }] };
        SlidesView::from_document(own)
    }

    /// The shapes on it.
    pub fn frames(&self) -> &[Frame] {
        self.slides().first().map_or(&[], |s| &s.frames)
    }

    /// The one being written in, with `held`'s place in its text, or the nearest that's still there.
    pub fn resume(&mut self, held: &Held) -> bool {
        let Some(blocks) = self.frames().iter().find(|f| f.id == held.id).map(super::commands::frame_blocks) else { return false };
        // Someone may have taken out some of the text since.
        let [anchor, focus] = [&held.anchor, &held.focus].map(|(path, offset)| {
            let path = Path(path.clone());
            let Some(path) = pos::para(&blocks, &path).map(|_| path).or_else(|| pos::last_para_upto(&blocks, &[], u32::MAX)) else {
                return Pos::start();
            };
            let text = pos::para(&blocks, &path).map(|p| text::flat(p).text).unwrap_or_default();
            let offset = (0..=(*offset as usize).min(text.len())).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
            Pos::new(path, offset as u32)
        });
        if !self.select_text(held.id, Selection { anchor, focus }) {
            return false;
        }
        (self.goal_x, self.pending) = (held.goal_x, held.pending.clone());
        true
    }

    /// Where the one being written in is at, for [`Self::resume`].
    pub fn held(&self) -> Option<Held> {
        let e = self.sel.editing.as_ref()?;
        let at = |p: &Pos| (p.path.0.clone(), p.offset);
        Some(Held { id: e.frame, anchor: at(&e.sel.anchor), focus: at(&e.sel.focus), goal_x: self.goal_x, pending: self.pending.clone() })
    }

    /// A shape's markup, as a slide has it.
    pub fn markup(&self, frame: &Frame) -> Option<Element> {
        frame_markup(&self.doc, frame).ok()?
    }
}

/// Someone's place in a shape's text, between changes to it: each is made on a slide made anew.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    pub id: u32,
    anchor: (Vec<u32>, u32),
    focus: (Vec<u32>, u32),
    /// Where the up and down arrows aim.
    #[serde(default)]
    goal_x: Option<f64>,
    /// Formatting picked for the next text typed.
    #[serde(default)]
    pending: Option<RunProps>,
}

/// Whether a shape is as it was.
pub fn same_frame(a: &Frame, b: &Frame) -> bool {
    a == b && same_origins(std::slice::from_ref(a), std::slice::from_ref(b))
}
