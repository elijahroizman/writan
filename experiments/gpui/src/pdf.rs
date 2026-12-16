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
        let input = office_pdf::PdfDocumentInput {
            pages,
            styles: serde_json::from_value(serde_json::to_value(&self.styles)?)?,
            metadata: Default::default(),
        };
        let media = self
            .doc
            .doc
            .media
            .iter()
            .map(|m| Ok((m.id.clone(), self.doc.doc.media_bytes(&m.id)?.to_vec())))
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
