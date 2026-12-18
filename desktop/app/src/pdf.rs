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
                    // Hidden slides stay out of the PDF, as on main.
                    for i in 0..v.slides().len() {
                        if v.slides()[i].hidden {
                            continue;
                        }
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
                Model::Picture(p) => p.image_pdf(),
                _ => anyhow::bail!("PDF export is unavailable for this format"),
            },
        }
    }
}
pub(crate) fn render(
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
    let fonts = fonts();
    office_pdf::render_document_to_pdf(&input, &media, &fonts).map_err(anyhow::Error::msg)
}

/// The fonts Writan's PDFs embed: the document faces and Noto for other
/// scripts.
pub(crate) fn fonts() -> HashMap<String, Vec<u8>> {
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
    fonts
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

// Make the original page trees children of a new root. Copying only leaf
// pages loses inherited media boxes, rotation and font resources.
fn combine_pdfs(files: impl IntoIterator<Item = Result<Vec<u8>>>) -> Result<Vec<u8>> {
    use lopdf::{Document, Object, dictionary};
    let mut output = Document::with_version("1.7");
    let root = output.new_object_id();
    let mut kids = Vec::new();
    let mut count = 0usize;
    for source in files {
        let mut doc = Document::load_mem(&source?)?;
        anyhow::ensure!(!doc.is_encrypted(), "Encrypted PDF in bundle");
        anyhow::ensure!(
            !doc.catalog()?.has(b"AcroForm"),
            "Export a flattened copy of forms before bundling"
        );
        let pages = doc.get_pages().len();
        anyhow::ensure!(pages > 0, "Empty PDF in bundle");
        doc.renumber_objects_with(output.max_id + 1);
        let id = doc.catalog()?.get(b"Pages")?.as_reference()?;
        doc.get_object_mut(id)?.as_dict_mut()?.set("Parent", root);
        kids.push(Object::Reference(id));
        count += pages;
        output.max_id = doc.max_id;
        output.objects.append(&mut doc.objects);
    }
    anyhow::ensure!(count > 0, "Open a document to bundle");
    output.objects.insert(
        root,
        dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => count as i64,
        }
        .into(),
    );
    let catalog = output.add_object(dictionary! {"Type" => "Catalog", "Pages" => root});
    output.trailer.set("Root", catalog);
    output.prune_objects();
    let mut bytes = Vec::new();
    output.save_to(&mut bytes)?;
    Ok(bytes)
}

impl crate::Workspace {
    pub fn bundle_pdf(&mut self, w: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> Result<()> {
        use anyhow::Context as _;
        let mut host = crate::paint::Host(w.text_system().clone());
        let data = combine_pdfs(self.tabs.iter_mut().map(|tab| {
            if let crate::File::Other(n) = tab
                && matches!(n.model, crate::Model::Source { .. })
            {
                let name = n.name.clone();
                let data = tab.bytes(cx)?;
                return source_pdf(&name, &data, &mut host);
            }
            tab.export_pdf(&mut host)
                .with_context(|| format!("Cannot bundle {}", tab.name()))
        }))?;
        let mut file = crate::File::from_bytes(None, "Bundle.pdf", Some(data.into()), w, cx)?;
        file.require_save_as();
        self.show(file, w, cx);
        Ok(())
    }
}

pub fn source_pdf(name: &str, bytes: &[u8], host: &mut dyn Measurer) -> Result<Vec<u8>> {
    let word = office_convert_wasm::convert_inner(bytes, name, "docx")?;
    Tab::from_bytes(std::path::Path::new("Export.docx"), word.into())?.pdf(host)
}

#[test]
fn bundle_keeps_page_order_and_originals_dirty() -> Result<()> {
    let mut tabs = [Tab::blank(), Tab::blank()];
    tabs[0].doc.insert_text("First");
    tabs[0].doc.page_break();
    tabs[0].doc.insert_text("Second");
    tabs[1].doc.insert_text("Third");
    let bytes = combine_pdfs(
        tabs.iter_mut()
            .map(|tab| tab.pdf(&mut office_engine::measure::FixedMeasurer::default())),
    )?;
    let output = lopdf::Document::load_mem(&bytes)?;
    assert_eq!(output.get_pages().len(), 3);
    for (index, expected) in ["First", "Second", "Third"].iter().enumerate() {
        assert!(output.extract_text(&[index as u32 + 1])?.contains(expected));
    }
    assert!(tabs.iter().all(|tab| tab.doc.is_dirty()));
    Ok(())
}
