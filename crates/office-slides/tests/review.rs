use office_core::drawing::Xfrm;
use office_core::model::{Body, Frame, FrameContent, Origin, Paragraph, Slide};
use office_core::opc::Package;
use office_core::xml::{self, ns};
use office_core::{Compiler, Document, Kind};
fn deck() -> Document {
    let mut d = Document::new(Kind::Slides);
    if let Body::Slides { slides, .. } = &mut d.body {
        *slides = vec![Slide::default()];
    }
    d
}

fn slide_with_text() -> Slide {
    let mut f = Frame::text_box(2, Xfrm::default(), vec![Paragraph::text("Hello")]);
    f.shape.xfrm = None;
    f.placeholder = Some(office_core::model::Placeholder { kind: Some("obj".into()), index: None });
    Slide { frames: vec![f], layout: Some("layout".into()), ..Default::default() }
}

fn template() -> office_slides::Template {
    office_slides::Template {
        part: "layout".into(),
        name: String::new(),
        layout_type: Some("obj".into()),
        master: None,
        placeholders: vec![],
        color_map: vec![],
        title: vec![],
        body: vec![],
        other: vec![],
        theme: None,
    }
}
