//! Slides: positioned frames, the way a slide (and a Word or Excel drawing) lays things out.

use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

use super::{Align, Block, BreakKind, Cell, Fingerprint, Image, Inline, LineSpacing, Link, Origin, ParaProps, Paragraph, Row, Run, Table};
use crate::drawing::{Fill, Line, ShapeProps, Xfrm};
use crate::units::Emu;
use crate::xml::{Element, Node};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChartField {
    Title,
    Name,
    Color,
    PointColor,
    Category,
    Value,
    Size,
    /// How many times bigger the chart's text is, as after a change of slide size.
    TextScale,
    /// Where the legend goes: `right`, `bottom`, `top`, `left` or `none`.
    Legend,
    CategoryTitle,
    ValueTitle,
    /// All of its data, as the JSON of a `ChartTable`, and what kind of chart it is. It makes a new chart.
    Table,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChartEdit {
    pub field: ChartField,
    #[serde(default)]
    pub series: usize,
    #[serde(default)]
    pub point: usize,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slide {
    pub frames: Vec<Frame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The part the slide was read from, so saving writes it back there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// For duplicated slides, the part that owns the original markup's relationship ids.
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub relationship_source: Option<String>,
    /// The layout part the slide is on (`ppt/slideLayouts/slideLayout2.xml`). A new slide
    /// without one goes on the layout of the slide before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    /// The id of the section it's in, which the PowerPoint layer reads and writes. It isn't in the
    /// slide's own part.
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "crate::model::wire::off", with = "crate::model::wire::origin")]
    pub origin: Origin,
    /// [`Slide::fingerprint`] as read, so saving can leave an untouched slide's part alone
    /// without re-serializing and diffing its XML.
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub read_as: Fingerprint,
}

impl Slide {
    pub fn relationship_part(&self) -> Option<&str> {
        self.relationship_source.as_deref().or(self.part.as_deref())
    }

    /// A hash of everything that affects the slide's XML part: metadata, layout, relationship
    /// source, frames, groups, tables, paragraphs, runs, and all nested [`Origin`] identities.
    pub fn fingerprint(&self) -> u64 {
        let mut h = FxHash(0);
        self.origin.id().hash(&mut h);
        self.part.hash(&mut h);
        self.hidden.hash(&mut h);
        self.name.hash(&mut h);
        self.layout.hash(&mut h);
        self.relationship_source.hash(&mut h);
        self.frames.len().hash(&mut h);
        for frame in &self.frames {
            hash_frame(frame, &mut h);
        }
        h.finish()
    }

    /// Whether the slide is as it was read.
    pub fn untouched(&self) -> bool {
        self.read_as.0 == Some(self.fingerprint())
    }
}

/// One object on a slide: a shape (often with text), a picture, a table, a group, or something
/// the core doesn't model (a chart, SmartArt, an embedded object), kept whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// It's only decoration, so it has no alt text and screen readers pass over it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decorative: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Position, size, outline, fill and line.
    #[serde(default)]
    pub shape: ShapeProps,
    /// The layout placeholder this frame fills, which it inherits position and formatting from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<Placeholder>,
    /// A click on the frame during a slideshow opens this link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    pub content: FrameContent,
    #[serde(default, skip_serializing_if = "crate::model::wire::off", with = "crate::model::wire::origin")]
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum FrameContent {
    Shape {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<TextBody>,
        /// A connector line (`p:cxnSp`) rather than a shape.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        connector: bool,
    },
    Picture {
        image: Image,
    },
    Table {
        table: Table,
    },
    Group {
        frames: Vec<Frame>,
    },
    Raw {
        xml: Element,
        /// A copied chart's package part, independent of the destination slide's relationship ids.
        #[serde(default, skip_serializing_if = "crate::model::wire::off")]
        chart_part: Option<String>,
        /// Applied to the original part at paint and save time, so copies and undo stay independent.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edits: Vec<ChartEdit>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placeholder {
    /// `title`, `body`, `ctrTitle`, `subTitle`, `dt`, `ftr`, `sldNum`, `pic`… (`None` is body).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
}

/// The text in a shape. The body's own settings (insets, wrapping, autofit, columns) and its
/// list styles stay in `origin` for the PowerPoint layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBody {
    pub paragraphs: Vec<Paragraph>,
    #[serde(default, skip_serializing_if = "crate::model::wire::off", with = "crate::model::wire::origin")]
    pub origin: Origin,
}

/// A slide's size. PowerPoint's default is 16:9, 12 192 000 × 6 858 000 EMUs (13.33 × 7.5 in).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlideSize {
    pub width: Emu,
    pub height: Emu,
}

impl Default for SlideSize {
    fn default() -> SlideSize {
        SlideSize { width: Emu(12_192_000), height: Emu(6_858_000) }
    }
}

impl Frame {
    /// A text box: a rectangle shape at `xfrm` holding `paragraphs`.
    pub fn text_box(id: u32, xfrm: crate::drawing::Xfrm, paragraphs: Vec<Paragraph>) -> Frame {
        Frame {
            id,
            name: format!("TextBox {id}"),
            description: None,
            decorative: false,
            hidden: false,
            shape: ShapeProps { xfrm: Some(xfrm), preset: Some("rect".into()), ..Default::default() },
            placeholder: None,
            link: None,
            content: FrameContent::Shape { text: Some(TextBody { paragraphs, origin: Origin::default() }), connector: false },
            origin: Origin::default(),
        }
    }

    /// Every paragraph in the frame and, for groups, its children, in order.
    pub fn paragraphs(&self) -> Vec<&Paragraph> {
        let mut out = Vec::new();
        match &self.content {
            FrameContent::Shape { text: Some(body), .. } => out.extend(&body.paragraphs),
            FrameContent::Table { table } => {
                for cell in table.rows.iter().flat_map(|r| &r.cells) {
                    out.extend(cell.blocks.iter().filter_map(|b| match b {
                        super::Block::Paragraph(p) => Some(p),
                        _ => None,
                    }));
                }
            }
            FrameContent::Group { frames } => out.extend(frames.iter().flat_map(Frame::paragraphs)),
            _ => {}
        }
        out
    }
}

/// Fast non-cryptographic 64-bit hasher for [`Slide::fingerprint`].
struct FxHash(u64);

impl FxHash {
    const K: u64 = 0x517cc1b727220a95;

    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl Hasher for FxHash {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            self.mix(u64::from_ne_bytes(bytes[..8].try_into().unwrap()));
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            self.mix(u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64);
            bytes = &bytes[4..];
        }
        for &b in bytes {
            self.mix(b as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.mix(i as u64);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.mix(i as u64);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
}

fn hash_link(link: &Link, h: &mut FxHash) {
    link.url.hash(h);
    link.anchor.hash(h);
    link.tooltip.hash(h);
}

fn hash_element(el: &Element, h: &mut FxHash) {
    el.prefix.hash(h);
    el.local.hash(h);
    el.ns.as_deref().hash(h);
    el.attrs.len().hash(h);
    for a in &el.attrs {
        a.prefix.hash(h);
        a.local.hash(h);
        a.ns.as_deref().hash(h);
        a.value.hash(h);
    }
    el.children.len().hash(h);
    for n in &el.children {
        match n {
            Node::Element(c) => {
                0u8.hash(h);
                hash_element(c, h);
            }
            Node::Text(s) => {
                1u8.hash(h);
                s.hash(h);
            }
            Node::CData(s) => {
                2u8.hash(h);
                s.hash(h);
            }
            Node::Comment(s) => {
                3u8.hash(h);
                s.hash(h);
            }
            Node::Pi(t, d) => {
                4u8.hash(h);
                t.hash(h);
                d.hash(h);
            }
            Node::DocType(s) => {
                5u8.hash(h);
                s.hash(h);
            }
        }
    }
}

fn hash_xfrm(x: &Xfrm, h: &mut FxHash) {
    x.x.0.hash(h);
    x.y.0.hash(h);
    x.width.0.hash(h);
    x.height.0.hash(h);
    x.rotation.0.hash(h);
    x.flip_h.hash(h);
    x.flip_v.hash(h);
    match x.child {
        Some((cx, cy, cw, ch)) => {
            1u8.hash(h);
            cx.0.hash(h);
            cy.0.hash(h);
            cw.0.hash(h);
            ch.0.hash(h);
        }
        None => 0u8.hash(h),
    }
}

fn hash_fill(fill: &Fill, h: &mut FxHash) {
    match fill {
        Fill::None => 0u8.hash(h),
        Fill::Solid { color } => {
            1u8.hash(h);
            color.hash(h);
        }
        Fill::Other { xml } => {
            2u8.hash(h);
            hash_element(xml, h);
        }
    }
}

fn hash_line(line: &Line, h: &mut FxHash) {
    line.width.map(|w| w.0).hash(h);
    match &line.fill {
        Some(f) => {
            1u8.hash(h);
            hash_fill(f, h);
        }
        None => 0u8.hash(h),
    }
    line.dash.hash(h);
}

fn hash_shape(shape: &ShapeProps, h: &mut FxHash) {
    match &shape.xfrm {
        Some(x) => {
            1u8.hash(h);
            hash_xfrm(x, h);
        }
        None => 0u8.hash(h),
    }
    shape.preset.hash(h);
    match &shape.fill {
        Some(f) => {
            1u8.hash(h);
            hash_fill(f, h);
        }
        None => 0u8.hash(h),
    }
    match &shape.line {
        Some(l) => {
            1u8.hash(h);
            hash_line(l, h);
        }
        None => 0u8.hash(h),
    }
}

fn hash_image(img: &Image, h: &mut FxHash) {
    img.media.hash(h);
    img.width.0.hash(h);
    img.height.0.hash(h);
    img.name.hash(h);
    img.description.hash(h);
    img.origin.id().hash(h);
}

fn hash_para_props(pp: &ParaProps, h: &mut FxHash) {
    pp.style.hash(h);
    match pp.align {
        None => 0u8.hash(h),
        Some(Align::Left) => 1u8.hash(h),
        Some(Align::Center) => 2u8.hash(h),
        Some(Align::Right) => 3u8.hash(h),
        Some(Align::Justify) => 4u8.hash(h),
        Some(Align::Distribute) => 5u8.hash(h),
    }
    pp.level.hash(h);
    pp.indent_start.map(|e| e.0).hash(h);
    pp.indent_end.map(|e| e.0).hash(h);
    pp.indent_first_line.map(|e| e.0).hash(h);
    pp.space_before.map(|e| e.0).hash(h);
    pp.space_after.map(|e| e.0).hash(h);
    match pp.line_spacing {
        None => 0u8.hash(h),
        Some(LineSpacing::Multiple(p)) => {
            1u8.hash(h);
            p.0.hash(h);
        }
        Some(LineSpacing::Exactly(e)) => {
            2u8.hash(h);
            e.0.hash(h);
        }
        Some(LineSpacing::AtLeast(e)) => {
            3u8.hash(h);
            e.0.hash(h);
        }
    }
    pp.rtl.hash(h);
}

fn hash_run(r: &Run, h: &mut FxHash) {
    r.text.hash(h);
    r.props.hash(h);
    match &r.link {
        Some(l) => {
            1u8.hash(h);
            hash_link(l, h);
        }
        None => 0u8.hash(h),
    }
    r.tracked.hash(h);
    r.origin.id().hash(h);
}

fn hash_paragraph(p: &Paragraph, h: &mut FxHash) {
    hash_para_props(&p.props, h);
    p.mark.hash(h);
    p.origin.id().hash(h);
    p.content.len().hash(h);
    for inline in &p.content {
        match inline {
            Inline::Text(r) => {
                0u8.hash(h);
                hash_run(r, h);
            }
            Inline::Break { kind, origin } => {
                1u8.hash(h);
                match kind {
                    BreakKind::Page => 0u8.hash(h),
                    BreakKind::Column => 1u8.hash(h),
                }
                origin.id().hash(h);
            }
            Inline::Image(img) => {
                2u8.hash(h);
                hash_image(img, h);
            }
            Inline::Raw { xml } => {
                3u8.hash(h);
                hash_element(xml, h);
            }
        }
    }
}

fn hash_block(b: &Block, h: &mut FxHash) {
    match b {
        Block::Paragraph(p) => {
            0u8.hash(h);
            hash_paragraph(p, h);
        }
        Block::Table(t) => {
            1u8.hash(h);
            hash_table(t, h);
        }
        Block::Raw { xml, .. } => {
            2u8.hash(h);
            hash_element(xml, h);
        }
    }
}

fn hash_cell(c: &Cell, h: &mut FxHash) {
    c.col_span.hash(h);
    c.row_span.hash(h);
    c.covered.hash(h);
    c.fill.hash(h);
    c.origin.id().hash(h);
    c.blocks.len().hash(h);
    for b in &c.blocks {
        hash_block(b, h);
    }
}

fn hash_row(r: &Row, h: &mut FxHash) {
    r.height.map(|e| e.0).hash(h);
    r.header.hash(h);
    r.origin.id().hash(h);
    r.cells.len().hash(h);
    for c in &r.cells {
        hash_cell(c, h);
    }
}

fn hash_table(t: &Table, h: &mut FxHash) {
    t.columns.len().hash(h);
    for col in &t.columns {
        col.0.hash(h);
    }
    t.style.hash(h);
    t.origin.id().hash(h);
    t.rows.len().hash(h);
    for r in &t.rows {
        hash_row(r, h);
    }
}

fn hash_frame(f: &Frame, h: &mut FxHash) {
    f.id.hash(h);
    f.name.hash(h);
    f.description.hash(h);
    f.decorative.hash(h);
    f.hidden.hash(h);
    hash_shape(&f.shape, h);
    match &f.placeholder {
        Some(ph) => {
            1u8.hash(h);
            ph.kind.hash(h);
            ph.index.hash(h);
        }
        None => 0u8.hash(h),
    }
    match &f.link {
        Some(l) => {
            1u8.hash(h);
            hash_link(l, h);
        }
        None => 0u8.hash(h),
    }
    f.origin.id().hash(h);
    match &f.content {
        FrameContent::Shape { text, connector } => {
            0u8.hash(h);
            connector.hash(h);
            match text {
                Some(body) => {
                    1u8.hash(h);
                    body.origin.id().hash(h);
                    body.paragraphs.len().hash(h);
                    for p in &body.paragraphs {
                        hash_paragraph(p, h);
                    }
                }
                None => 0u8.hash(h),
            }
        }
        FrameContent::Picture { image } => {
            1u8.hash(h);
            hash_image(image, h);
        }
        FrameContent::Table { table } => {
            2u8.hash(h);
            hash_table(table, h);
        }
        FrameContent::Group { frames } => {
            3u8.hash(h);
            frames.len().hash(h);
            for child in frames {
                hash_frame(child, h);
            }
        }
        FrameContent::Raw { xml, chart_part, edits } => {
            edits.hash(h);
            4u8.hash(h);
            chart_part.hash(h);
            hash_element(xml, h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::{Color, Fill, Rgb, Xfrm};
    use crate::model::{Body, Document, Kind, Paragraph, Run, SlideSize};
    use crate::units::Emu;
    use crate::Compiler;

    #[test]
    fn slide_fingerprint_detects_edits_and_origin_changes() {
        let mut doc = Document::new(Kind::Slides);
        let f1 = Frame::text_box(
            2,
            Xfrm { x: Emu(100), y: Emu(200), width: Emu(1000), height: Emu(500), ..Default::default() },
            vec![Paragraph::text("Hello")],
        );
        let f2 = Frame::text_box(
            3,
            Xfrm { x: Emu(100), y: Emu(800), width: Emu(1000), height: Emu(500), ..Default::default() },
            vec![Paragraph::text("World")],
        );
        doc.body = Body::Slides {
            size: SlideSize::default(),
            slides: vec![Slide { frames: vec![f1], ..Default::default() }, Slide { frames: vec![f2], ..Default::default() }],
        };
        let bytes = Compiler::new().write(&doc, Kind::Slides).unwrap();
        let mut read = Compiler::new().read(&bytes, Some("deck.pptx")).unwrap();
        let Body::Slides { slides, .. } = &mut read.body else { panic!() };
        assert!(slides[0].untouched());
        assert!(slides[1].untouched());

        // Editing text invalidates untouched().
        let mut edited = slides[0].clone();
        if let FrameContent::Shape { text: Some(body), .. } = &mut edited.frames[0].content {
            body.paragraphs[0].content.push(Inline::Text(Run::new("!")));
        }
        assert!(!edited.untouched());

        // Editing hidden or name or layout invalidates untouched().
        let mut hidden = slides[0].clone();
        hidden.hidden = true;
        assert!(!hidden.untouched());

        let mut renamed = slides[0].clone();
        renamed.name = Some("Intro".into());
        assert!(!renamed.untouched());

        let mut relayout = slides[0].clone();
        relayout.layout = Some("ppt/slideLayouts/slideLayout2.xml".into());
        assert!(!relayout.untouched());

        // Replacing an Origin (e.g. transition/timing/crop) invalidates untouched().
        let mut new_origin = slides[0].clone();
        new_origin.origin = Origin::new(new_origin.origin.get().unwrap().clone());
        assert!(!new_origin.untouched());

        let mut new_frame_origin = slides[0].clone();
        new_frame_origin.frames[0].origin = Origin::new(new_frame_origin.frames[0].origin.get().unwrap().clone());
        assert!(!new_frame_origin.untouched());

        // Editing shape fill invalidates untouched().
        let mut filled = slides[0].clone();
        filled.frames[0].shape.fill = Some(Fill::Solid { color: Color::rgb(Rgb(255, 0, 0)) });
        assert!(!filled.untouched());

        // Saving with only slide 0 edited leaves slide 1 untouched and round-trips cleanly.
        slides[0] = edited;
        let saved = Compiler::new().write(&read, Kind::Slides).unwrap();
        let again = Compiler::new().read(&saved, Some("deck.pptx")).unwrap();
        let Body::Slides { slides: s2, .. } = &again.body else { panic!() };
        assert_eq!(s2[0].frames[0].paragraphs()[0].plain_text(), "Hello!");
        assert_eq!(s2[1].frames[0].paragraphs()[0].plain_text(), "World");
    }
}
