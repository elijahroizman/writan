use crate::Tab;
use anyhow::Result;
use office_engine::measure::Measurer;
use std::collections::HashMap;
impl Tab {
    // Use the Word display list, including edits that have not been saved to disk.
    pub fn pdf(&mut self, host: &mut dyn Measurer) -> Result<Vec<u8>> {
        self.doc.layout_full(host);
        let mut pages = Vec::new();
        for i in 0..self.doc.page_count() {
            let p = self.doc.paint(host, i);
            self.styles.extend(self.doc.new_styles());
            pages.push(office_pdf::PdfPageInput {
                width_pt: p.width * 0.75,
                height_pt: p.height * 0.75,
                scale_x: 0.75,
                scale_y: 0.75,
                offset_x_pt: 0.,
                offset_y_pt: 0.,
                clip_rect_px: None,
                items: serde_json::from_value(serde_json::to_value(p.items)?)?,
                svgs: vec![],
            })
        }
        render(pages, &self.styles, &self.doc.doc)
    }
}
impl crate::File {
    pub fn export_pdf(&mut self, host: &mut dyn Measurer) -> Result<Vec<u8>> {
        use crate::Model;
        match self {
            Self::Word(t) => t.pdf(host),
            Self::Other(n) => match &mut n.model {
                Model::Sheet(v) => {
                    let mut pages = Vec::new();
                    for i in 0..v.sheets().len() {
                        if v.sheets()[i].hidden {
                            continue;
                        }
                        let g = v.grid(i);
                        let (rows, cols) = g.content;
                        let (r, c) = (rows.clamp(1, 1000), cols.clamp(1, 100));
                        if r < rows || c < cols {
                            eprintln!(
                                "writan: {} uses {rows} rows and {cols} columns. Rendering the first {r} rows and {c} columns.",
                                v.sheets()[i].name
                            );
                        }
                        let g = v.grid(i);
                        let (width, height) = (g.x(c), g.y(r));
                        let sheet = v.paint(host, i, 0, r, 0, c);
                        n.styles.extend(v.new_styles());
                        pages.push(office_pdf::PdfPageInput {
                            width_pt: width * 0.75,
                            height_pt: height * 0.75,
                            scale_x: 0.75,
                            scale_y: 0.75,
                            offset_x_pt: 0.,
                            offset_y_pt: 0.,
                            clip_rect_px: None,
                            items: serde_json::from_value(serde_json::to_value(sheet.items)?)?,
                            svgs: vec![],
                        });
                    }
                    render(pages, &n.styles, v.doc())
                }
                Model::Slides(v) => {
                    let mut pages = Vec::new();
                    for i in 0..v.slides().len() {
                        let slide = v.paint(host, i);
                        n.styles.extend(v.new_styles());
                        pages.push(office_pdf::PdfPageInput {
                            width_pt: slide.width * 0.75,
                            height_pt: slide.height * 0.75,
                            scale_x: 0.75,
                            scale_y: 0.75,
                            offset_x_pt: 0.,
                            offset_y_pt: 0.,
                            clip_rect_px: None,
                            items: serde_json::from_value(serde_json::to_value(slide.items)?)?,
                            svgs: vec![],
                        });
                    }
                    render(pages, &n.styles, &v.doc)
                }
                Model::Picture(p) if p.pdf() => p.bytes("pdf"),
                _ => anyhow::bail!("PDF export is unavailable for this format"),
            },
        }
    }
}
fn render(
    pages: Vec<office_pdf::PdfPageInput>,
    styles: &[office_engine::style::PaintStyle],
    doc: &office_core::model::Document,
) -> Result<Vec<u8>> {
    let input = office_pdf::PdfDocumentInput {
        pages,
        styles: serde_json::from_value(serde_json::to_value(styles)?)?,
        metadata: Default::default(),
    };
    let media = doc
        .media
        .iter()
        .map(|m| Ok((m.id.clone(), doc.media_bytes(&m.id)?.to_vec())))
        .collect::<Result<HashMap<_, _>>>()?;
    let mut fonts = HashMap::new();
    macro_rules! face {
        ($key:literal,$file:literal) => {
            fonts.insert(
                $key.to_string(),
                include_bytes!(concat!("../../../src/engine/fonts/", $file, ".woff2")).to_vec(),
            );
        };
    }
    face!("carlito:regular", "Carlito-Regular");
    face!("carlito:bold", "Carlito-Bold");
    face!("carlito:italic", "Carlito-Italic");
    face!("carlito:bold-italic", "Carlito-BoldItalic");
    face!("caladea:regular", "Caladea-Regular");
    face!("caladea:bold", "Caladea-Bold");
    face!("caladea:italic", "Caladea-Italic");
    face!("caladea:bold-italic", "Caladea-BoldItalic");
    face!("liberation-sans:regular", "LiberationSans-Regular");
    face!("liberation-sans:bold", "LiberationSans-Bold");
    face!("liberation-sans:italic", "LiberationSans-Italic");
    face!("liberation-sans:bold-italic", "LiberationSans-BoldItalic");
    face!("liberation-serif:regular", "LiberationSerif-Regular");
    face!("liberation-serif:bold", "LiberationSerif-Bold");
    face!("liberation-serif:italic", "LiberationSerif-Italic");
    face!("liberation-serif:bold-italic", "LiberationSerif-BoldItalic");
    face!("liberation-mono:regular", "LiberationMono-Regular");
    face!("liberation-mono:bold", "LiberationMono-Bold");
    face!("liberation-mono:italic", "LiberationMono-Italic");
    face!("liberation-mono:bold-italic", "LiberationMono-BoldItalic");
    face!("noto-sans:regular", "pdf/NotoSans-Regular");
    face!("noto-arabic:regular", "pdf/NotoSansArabic-Regular");
    face!("noto-arabic:bold", "pdf/NotoSansArabic-Bold");
    office_pdf::render_document_to_pdf(&input, &media, &fonts).map_err(anyhow::Error::msg)
}
#[test]
fn export_unsaved_document() -> Result<()> {
    let mut t = Tab::blank();
    t.doc.insert_text("Document with unsaved edits");
    t.doc.page_break();
    t.doc.insert_text("Second page");
    let bytes = t.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
    assert!(bytes.starts_with(b"%PDF-"));
    assert_eq!(t.doc.page_count(), 2);
    assert!(t.doc.is_dirty());
    Ok(())
}
