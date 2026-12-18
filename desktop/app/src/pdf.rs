use crate::Tab;
use anyhow::Result;
use office_engine::display::Item;
use office_engine::measure::Measurer;
use office_engine::style::PaintStyle;
use office_pdf::{PaintItemInput, PaintStyleInput};
use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;
impl Tab {
    // Use the Word display list, including edits that have not been saved to disk.
    pub fn pdf(&mut self, host: &mut dyn Measurer) -> Result<Vec<u8>> {
        self.progressive = crate::document::Progressive::Off;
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
                items: items(p.items),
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
                    let (pages, styles, media) = crate::sheet_pdf::pages(v, &mut n.styles, host)?;
                    render_with(pages, &styles, media)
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
                            items: items(slide.items),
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
    styles: &[PaintStyle],
    doc: &office_core::model::Document,
) -> Result<Vec<u8>> {
    // Only the pictures these pages draw, shared with the document rather than copied.
    let mut media: HashMap<String, Arc<[u8]>> = HashMap::new();
    for page in &pages {
        each_media(&page.items, &mut |id| {
            if !media.contains_key(id) {
                media.insert(id.to_string(), doc.media_bytes(id)?);
            }
            Ok(())
        })?;
    }
    render_with(pages, styles, media)
}

/// Calls `f` with the media id of every picture in `items`, groups included.
fn each_media(items: &[PaintItemInput], f: &mut dyn FnMut(&str) -> Result<()>) -> Result<()> {
    for item in items {
        match item {
            PaintItemInput::Image { media, .. } => f(media)?,
            PaintItemInput::Group { items, .. } => each_media(items, f)?,
            _ => {}
        }
    }
    Ok(())
}

/// Renders pages whose pictures name the keys of `media`.
pub(crate) fn render_with<K: Borrow<str> + Eq + Hash, V: AsRef<[u8]>>(
    pages: Vec<office_pdf::PdfPageInput>,
    styles: &[PaintStyle],
    media: HashMap<K, V>,
) -> Result<Vec<u8>> {
    let input = office_pdf::PdfDocumentInput {
        pages,
        styles: styles.iter().map(style).collect(),
        metadata: Default::default(),
    };
    office_pdf::render_pdf(&input, &media, &fonts()).map_err(anyhow::Error::msg)
}

fn style(s: &PaintStyle) -> PaintStyleInput {
    PaintStyleInput {
        font: s.font.clone(),
        color: s.color.clone(),
        decoration: s.decoration.clone(),
        background: s.background.clone(),
        small_caps: s.small_caps,
        shift: (s.shift != 0.).then_some(s.shift),
        ascent: None,
        descent: None,
    }
}

/// The display list as `office_pdf` reads it. Zero widths, solid dashes and no
/// rotation become `None`, as they are left out of the list's JSON.
pub(crate) fn items(list: Vec<Item>) -> Vec<PaintItemInput> {
    fn some(v: f64) -> Option<f64> {
        (v != 0.).then_some(v)
    }
    fn dash(d: &str) -> Option<String> {
        (!d.is_empty() && d != "solid").then(|| d.to_string())
    }
    list.into_iter()
        .map(|item| match item {
            Item::Text {
                x,
                y,
                w,
                s,
                text,
                ws,
                link,
                rtl,
            } => PaintItemInput::Text {
                x,
                y,
                w,
                s: s as usize,
                text,
                ws: some(ws),
                link,
                rtl,
                invisible: false,
            },
            Item::Rect { x, y, w, h, fill } => PaintItemInput::Rect { x, y, w, h, fill },
            Item::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                w,
                dash: d,
            } => PaintItemInput::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                w,
                dash: dash(d),
            },
            Item::Image {
                x,
                y,
                w,
                h,
                media,
                crop,
                id,
            } => PaintItemInput::Image {
                x,
                y,
                w,
                h,
                media,
                crop,
                id,
            },
            Item::Path {
                x,
                y,
                d,
                fill,
                stroke,
                sw,
                dash: dd,
                ink: _,
            } => PaintItemInput::Path {
                x,
                y,
                d,
                fill,
                stroke,
                sw: some(sw),
                dash: dash(dd),
                fill_rule: None,
            },
            Item::Group {
                x,
                y,
                w,
                h,
                rot,
                fh,
                fv,
                clip,
                id,
                items: inner,
            } => PaintItemInput::Group {
                x,
                y,
                w,
                h,
                rot: some(rot),
                fh,
                fv,
                clip,
                id,
                items: items(inner),
            },
        })
        .collect()
}

/// The fonts Writan's PDFs embed: the document faces and Noto for other
/// scripts. The map borrows the bytes built into the app.
pub(crate) fn fonts() -> HashMap<&'static str, &'static [u8]> {
    macro_rules! faces {
        ($(($key:literal, $file:literal)),* $(,)?) => {
            HashMap::from([$(
                ($key, &include_bytes!(concat!("../../../src/engine/fonts/", $file, ".woff2"))[..]),
            )*])
        };
    }
    faces![
        ("carlito:regular", "Carlito-Regular"),
        ("carlito:bold", "Carlito-Bold"),
        ("carlito:italic", "Carlito-Italic"),
        ("carlito:bold-italic", "Carlito-BoldItalic"),
        ("caladea:regular", "Caladea-Regular"),
        ("caladea:bold", "Caladea-Bold"),
        ("caladea:italic", "Caladea-Italic"),
        ("caladea:bold-italic", "Caladea-BoldItalic"),
        ("liberation-sans:regular", "LiberationSans-Regular"),
        ("liberation-sans:bold", "LiberationSans-Bold"),
        ("liberation-sans:italic", "LiberationSans-Italic"),
        ("liberation-sans:bold-italic", "LiberationSans-BoldItalic"),
        ("liberation-serif:regular", "LiberationSerif-Regular"),
        ("liberation-serif:bold", "LiberationSerif-Bold"),
        ("liberation-serif:italic", "LiberationSerif-Italic"),
        ("liberation-serif:bold-italic", "LiberationSerif-BoldItalic"),
        ("liberation-mono:regular", "LiberationMono-Regular"),
        ("liberation-mono:bold", "LiberationMono-Bold"),
        ("liberation-mono:italic", "LiberationMono-Italic"),
        ("liberation-mono:bold-italic", "LiberationMono-BoldItalic"),
        ("noto-sans:regular", "pdf/NotoSans-Regular"),
        ("noto-arabic:regular", "pdf/NotoSansArabic-Regular"),
        ("noto-arabic:bold", "pdf/NotoSansArabic-Bold"),
    ]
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
pub fn combine_pdfs(files: impl IntoIterator<Item = Result<Vec<u8>>>) -> Result<Vec<u8>> {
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

#[test]
fn items_match_the_display_list_json() -> Result<()> {
    let text = |ws: f64, rtl: bool| Item::Text {
        x: 1.,
        y: 2.,
        w: 3.,
        s: 4,
        text: "Hi".into(),
        ws,
        link: Some("https://example.com".into()),
        rtl,
    };
    let list = vec![
        text(0., false),
        text(1.5, true),
        Item::Rect {
            x: 0.,
            y: 0.,
            w: 5.,
            h: 6.,
            fill: None,
        },
        Item::Line {
            x1: 0.,
            y1: 1.,
            x2: 2.,
            y2: 3.,
            color: "#000".into(),
            w: 1.,
            dash: "solid",
        },
        Item::Line {
            x1: 0.,
            y1: 1.,
            x2: 2.,
            y2: 3.,
            color: "#000".into(),
            w: 0.,
            dash: "dash",
        },
        Item::Image {
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
            media: "word/media/a.png".into(),
            crop: Some([0.1, 0., 0., 0.2]),
            id: Some("p0".into()),
        },
        Item::Path {
            x: 0.,
            y: 0.,
            d: "M0 0L1 1".into(),
            fill: Some("red".into()),
            stroke: None,
            sw: 0.,
            dash: "",
            ink: true,
        },
        Item::Group {
            x: 0.,
            y: 0.,
            w: 9.,
            h: 9.,
            rot: 45.,
            fh: true,
            fv: false,
            clip: true,
            id: None,
            items: vec![
                text(0., false),
                Item::Rect {
                    x: 0.,
                    y: 0.,
                    w: 1.,
                    h: 1.,
                    fill: Some("#fff".into()),
                },
            ],
        },
    ];
    let json: Vec<PaintItemInput> = serde_json::from_value(serde_json::to_value(&list)?)?;
    assert_eq!(format!("{:?}", items(list)), format!("{json:?}"));
    let style = PaintStyle {
        font: "12px Carlito".into(),
        color: "#111".into(),
        decoration: Some("underline".into()),
        background: None,
        small_caps: true,
        shift: -2.,
    };
    let json: PaintStyleInput = serde_json::from_value(serde_json::to_value(&style)?)?;
    assert_eq!(format!("{:?}", self::style(&style)), format!("{json:?}"));
    Ok(())
}
