//! Shapes of another kind of document, on a slide of their own to be changed just as a slide's are.

use office_core::formats::pptx::{frame_markup, shape_frame};
use office_core::model::{Body, Document, Frame, Kind, Slide, SlideSize};
use office_core::opc::Package;
use office_core::xml::Element;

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

    /// A shape's markup, as a slide has it.
    pub fn markup(&self, frame: &Frame) -> Option<Element> {
        frame_markup(&self.doc, frame).ok()?
    }
}

/// Whether a shape is as it was.
pub fn same_frame(a: &Frame, b: &Frame) -> bool {
    a == b && same_origins(std::slice::from_ref(a), std::slice::from_ref(b))
}
