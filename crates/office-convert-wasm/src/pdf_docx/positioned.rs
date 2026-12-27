//! Legacy math fonts encode operators as ordinary letters. PDFium draws the
//! math and artwork together. Keep the prose as Word runs around that drawing.

use super::*;
use office_core::opc::{content_types::types, Package};
use office_core::Layer;

pub(super) fn write(
    input: Input,
    media_len: usize,
    mut read_media: impl FnMut(usize, usize) -> std::sync::Arc<[u8]>,
) -> office_core::Result<Vec<u8>> {
    let mut doc = Document::new(Kind::Word);
    doc.properties.title = input.title.map(|t| xml_text(&t));
    let rules = RulesByY::new(&[]);
    let mut blocks = Vec::new();
    let mut sections = Vec::new();
    for (index, page) in input.pages.into_iter().enumerate() {
        let section = Section {
            page_width: Emu::from_points(page.width),
            page_height: Emu::from_points(page.height),
            landscape: page.width > page.height,
            margin_top: Emu(0),
            margin_left: Emu(0),
            margin_right: Emu(0),
            margin_bottom: Emu(0),
            header: Emu(0),
            footer: Emu(0),
            ..Section::default()
        };
        let new_section = sections.last() != Some(&section);
        if new_section {
            if let Some(Block::Paragraph(last)) = blocks.last_mut() {
                let mut origin = last.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
                origin.child_or_insert(ns::W, "pPr").push(Element::new(ns::W, "sectPr"));
                last.origin = Origin::new(origin);
            }
            sections.push(section);
        }
        // Give each drawing its own anchor paragraph. Page breaks suppress
        // spacing before the first paragraph, so the first text follows it.
        let mut anchor = break_paragraph();
        if new_section {
            anchor.origin = Origin::default();
        }
        if let Some(pic) = page.pictures.first() {
            if pic.offset.saturating_add(pic.length) > media_len || pic.length == 0 {
                return Err(office_core::Error::Invalid("Invalid PDF artwork".into()));
            }
            anchor.content.push(Inline::Image(Image {
                media: doc.add_media(&pic.content_type, read_media(pic.offset, pic.length)),
                width: Emu::from_points(page.width),
                height: Emu::from_points(page.height),
                name: format!("Page {} artwork", index + 1),
                description: None,
                decorative: false,
                origin: Origin::default(),
            }));
        }
        blocks.push(Block::Paragraph(anchor));
        let mut pieces: Vec<_> = page.fragments.into_iter().filter_map(|f| piece_from(f, index, &rules)).collect();
        pieces.sort_by(|a, b| a.baseline.total_cmp(&b.baseline));
        let mut rest = pieces.as_mut_slice();
        let mut bottom = 20; // twips in the anchor paragraph
        while let Some(first) = rest.first() {
            // Adjacent labels in diagrams can differ by a point. A separate
            // one-point paragraph would clip the second label in Word.
            let count = rest.partition_point(|p| p.baseline <= first.baseline + first.size * 0.35);
            let (line, tail) = rest.split_at_mut(count);
            rest = tail;
            line.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
            let mut paragraph = Paragraph::default();
            let mut tabs = Vec::new();
            let size = line.iter().map(|p| p.size).fold(1.0, f64::max);
            for (i, piece) in line.iter().enumerate() {
                if i > 0 {
                    tabs.push((piece.b.x, false));
                    paragraph.content.push(Inline::Text(Run {
                        text: "\t".into(),
                        props: run_props(&piece.spans[0], piece, false),
                        ..Default::default()
                    }));
                }
                push_spans(&mut paragraph.content, piece, false);
            }
            paragraph.origin = paragraph_origin(false, &tabs);
            paragraph.props.indent_start = Some(Emu::from_points(line[0].b.x.max(0.0)));
            // Round absolute positions, not a page's worth of individual gaps.
            let end = Emu::from_points(line[0].baseline + 0.28 * size).twips().max(bottom + 20);
            let height = Emu::from_points(size * 1.2).twips().min(end - bottom);
            paragraph.props.line_spacing = Some(LineSpacing::Exactly(Emu::from_twips(height)));
            paragraph.props.space_before = Some(Emu::from_twips(end - bottom - height));
            paragraph.props.space_after = Some(Emu(0));
            bottom = end;
            blocks.push(Block::Paragraph(paragraph));
        }
    }
    doc.body = Body::Flow { blocks };
    for (i, section) in sections.iter().enumerate() {
        office_word::set_section(&mut doc, i, section);
    }
    Compiler::new().with_layer(Words).with_layer(PageArt).write(&doc, Kind::Word)
}

// Let the DOCX writer assign media relationships and picture ids, then position
// its pictures relative to the paper instead of consuming space on the line.
struct PageArt;

impl Layer for PageArt {
    fn name(&self) -> &'static str {
        "PDF artwork"
    }
    fn kinds(&self) -> &[Kind] {
        &[Kind::Word]
    }
    fn edits_before_write(&self, _: Kind) -> bool {
        false
    }
    fn write_parts(&self, _: &Document, pkg: &mut Package, _: Kind) -> office_core::Result<()> {
        let main = pkg.main_part()?;
        let mut xml = pkg.xml(&main)?;
        if let Some(body) = xml.root.child_mut(ns::W, "body") {
            for p in body.elements_mut() {
                let Some(inline) =
                    p.child_mut(ns::W, "r").and_then(|r| r.child_mut(ns::W, "drawing")).and_then(|d| d.child_mut(ns::WP, "inline"))
                else {
                    continue;
                };
                let position = |axis| {
                    Element::new(ns::WP, axis)
                        .with_attr("", "relativeFrom", "page")
                        .with_child(Element::new(ns::WP, "posOffset").with_text("0"))
                };
                let mut anchor = Element::new(ns::WP, "anchor")
                    .with_attr("", "simplePos", "0")
                    .with_attr("", "relativeHeight", "0")
                    .with_attr("", "behindDoc", "1")
                    .with_attr("", "locked", "0")
                    .with_attr("", "layoutInCell", "1")
                    .with_attr("", "allowOverlap", "1")
                    .with_child(Element::new(ns::WP, "simplePos").with_attr("", "x", "0").with_attr("", "y", "0"))
                    .with_child(position("positionH"))
                    .with_child(position("positionV"));
                for child in inline.elements() {
                    anchor.push(child.clone());
                    if child.is(ns::WP, "extent") {
                        anchor.push(Element::new(ns::WP, "wrapNone"));
                    }
                }
                *inline = anchor;
            }
        }
        pkg.put_xml(&main, &xml, types::DOCX_MAIN);
        Ok(())
    }
}
