//! Passes between the model's shapes: a workbook to CSV and back, and any document to plain
//! text. [`crate::Compiler::write`] runs [`to_kind`] when it's asked for a kind the body isn't.

use crate::model::*;
use crate::Result;

/// Whether a document's body is what `kind` holds.
pub fn fits(doc: &Document, kind: Kind) -> bool {
    matches!(
        (&doc.body, kind),
        (Body::Flow { .. }, Kind::Word) | (Body::Slides { .. }, Kind::Slides) | (Body::Workbook { .. }, Kind::Sheets | Kind::Csv)
    )
}

/// The document as `kind`, which its body must fit: an Excel workbook as CSV, or the other way.
/// Its pictures are loaded into memory (the package they're in doesn't come along), and its theme
/// and properties kept. A Word document, a deck and a workbook don't turn into one another.
pub fn to_kind(doc: &Document, kind: Kind) -> Result<Document> {
    if !fits(doc, kind) {
        return Err(misfit(doc, kind));
    }
    into_kind(doc.clone(), kind)
}

fn misfit(doc: &Document, kind: Kind) -> crate::Error {
    crate::Error::Invalid(format!("a {:?} document can't be written as {kind:?}", doc.kind))
}

/// [`to_kind`] for a document that isn't needed after, whose cells move instead of being copied:
/// a big workbook takes hundreds of megabytes.
pub fn into_kind(mut doc: Document, kind: Kind) -> Result<Document> {
    if !fits(&doc, kind) {
        return Err(misfit(&doc, kind));
    }
    let mut out = Document::new(kind);
    for m in &doc.media {
        let data = MediaData::Bytes(doc.media_bytes(&m.id)?);
        out.media.push(Media { id: m.id.clone(), content_type: m.content_type.clone(), data });
    }
    out.properties = std::mem::take(&mut doc.properties);
    out.theme = std::mem::take(&mut doc.theme);
    out.extensions = std::mem::take(&mut doc.extensions);
    out.body = doc.body;
    if doc.kind == Kind::Csv && kind == Kind::Sheets {
        if let Body::Workbook { sheets } = &mut out.body {
            let names = crate::formats::xlsx::generated_sheet_names(sheets)?;
            for (sheet, name) in sheets.iter_mut().zip(names) {
                sheet.name = name;
            }
        }
    }
    // A CSV file's dialect, and the text its fields had, only mean something to CSV.
    if kind != Kind::Csv {
        out.extensions.remove::<crate::formats::csv::Dialect>();
        if doc.kind == Kind::Csv {
            if let Body::Workbook { sheets } = &mut out.body {
                for cell in sheets.iter_mut().flat_map(|s| &mut s.rows).flat_map(|r| &mut r.cells) {
                    if crate::formats::csv::has_field_origin(cell) {
                        cell.origin = Origin::default();
                    }
                }
            }
        }
    }
    Ok(out)
}

/// A slide's frames in reading order: top to bottom, then left to right.
fn reading_order(frames: &[Frame]) -> Vec<&Frame> {
    let mut v: Vec<&Frame> = frames.iter().collect();
    let at = |f: &Frame| f.shape.xfrm.as_ref().map(|x| (x.y, x.x)).unwrap_or_default();
    v.sort_by_key(|f| at(f));
    v
}

enum SlideBlock<'a> {
    Paragraph(&'a Paragraph),
    Table(&'a Table),
    Picture,
    PageBreak,
}

// Plain text in the order a reader takes the slide, without cloning frames or XML.
fn visit_slide_blocks(slides: &[Slide], mut emit: impl FnMut(SlideBlock<'_>)) {
    fn visit(f: &Frame, emit: &mut impl FnMut(SlideBlock<'_>)) {
        match &f.content {
            FrameContent::Shape { text: Some(body), .. } => {
                for p in &body.paragraphs {
                    emit(SlideBlock::Paragraph(p));
                }
            }
            FrameContent::Table { table } => emit(SlideBlock::Table(table)),
            FrameContent::Picture { .. } => emit(SlideBlock::Picture),
            FrameContent::Group { frames } => {
                for child in reading_order(frames) {
                    visit(child, emit);
                }
            }
            _ => {}
        }
    }
    for (i, slide) in slides.iter().filter(|s| !s.hidden).enumerate() {
        if i > 0 {
            emit(SlideBlock::PageBreak);
        }
        for f in reading_order(&slide.frames) {
            visit(f, &mut emit);
        }
    }
}

/// Plain text in reading order, with a blank line between visible slides.
pub fn slides_text(slides: &[Slide]) -> String {
    let mut lines = Vec::new();
    visit_slide_blocks(slides, |block| match block {
        SlideBlock::Paragraph(p) => lines.push(p.plain_text()),
        SlideBlock::Table(t) => lines.extend(table_lines(t)),
        SlideBlock::Picture | SlideBlock::PageBreak => lines.push(String::new()),
    });
    lines.join("\n").replace('\u{c}', "")
}

/// The document's text: paragraphs on lines, table cells split by tabs, slides and sheets one
/// after another.
pub fn plain_text(doc: &Document) -> Result<String> {
    Ok(match &doc.body {
        Body::Flow { blocks } => blocks_text(blocks),
        Body::Slides { slides, .. } => slides_text(slides),
        Body::Workbook { sheets } => sheets
            .iter()
            .map(|s| Ok(s.to_text_rows()?.into_iter().map(|r| r.join("\t")).collect::<Vec<_>>().join("\n")))
            .collect::<Result<Vec<_>>>()?
            .join("\n\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbooks_and_csv_convert_and_other_kinds_do_not() {
        let mut csv = Document::new(Kind::Csv);
        let Body::Workbook { sheets } = &mut csv.body else { panic!() };
        sheets[0].set(CellRef::new(0, 0), Value::Text("k".into()));
        sheets[0].set(CellRef::new(1, 1), Value::Number(2.0));
        let book = to_kind(&csv, Kind::Sheets).unwrap();
        assert_eq!(book.sheet_value(CellRef::new(1, 1)), Some(&Value::Number(2.0)));
        let back = to_kind(&book, Kind::Csv).unwrap();
        assert_eq!(crate::formats::csv::write(&back).unwrap(), b"\xEF\xBB\xBFk\r\n,2\r\n");
        assert!(to_kind(&book, Kind::Word).is_err());
        assert!(to_kind(&book, Kind::Slides).is_err());
        let word = Document::new(Kind::Word);
        assert!(to_kind(&word, Kind::Slides).is_err());
        assert!(to_kind(&word, Kind::Sheets).is_err());
        assert!(to_kind(&Document::new(Kind::Slides), Kind::Word).is_err());
    }
}
